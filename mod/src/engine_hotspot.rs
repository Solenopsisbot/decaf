//! The HotSpot engine (`--cfg decaf_hotspot`): the pack's Java runs on an embedded JVM with the real
//! JDK, game and loader classes are generated shims answered by Decaf's models
//! (`crates/decaf-hotspot`, compiled into this crate as [`crate::hotspot`] by
//! `tools/vendor_hotspot.py`; docs/hotspot/README.md), and the host the models wrote into comes
//! back here as this crate's own `StdHost`, so its registrations take the interpreter's content
//! path.
//!
//! This is H10's skeleton (docs/hotspot/mod-integration.md). What it does:
//!
//! * **Selection.** `DECAF_ENGINE` is `auto` (the default: HotSpot when it can take the pack, else
//!   the interpreter), `hotspot` (HotSpot or nothing: a pack it cannot take is refused, never
//!   quietly interpreted) or `interpreter`. HotSpot takes a pack when a Java 25 runtime and
//!   generated shims with their facts are configured, the pack is one Fabric jar, Decaf's
//!   resolver accepts it, and the JVM starts.
//! * **Thread.** Everything runs on one owner thread this module starts (`decaf-jvm`, 32 MiB of
//!   native stack like the CLI's): the JVM's creation, the real Fabric Loader's selection of the
//!   pack (`embed::select_fabric`, attached, before any mod class loader exists), then, detached
//!   again, the interpreter-side bootstrap (`embed::prepare_fabric`), then the attachment, the
//!   bridge session, every Java call and the shutdown. The game thread waits for it with a
//!   deadline.
//! * **Start.** `embed::start_prepared` runs the jar's `main` and `server` entrypoints. The verdict
//!   is the interpreter's rule over the same counts. A start that outlives [`START_BUDGET`] is
//!   refused and the game goes on; a panic on the owner thread refuses the jar and the JVM is
//!   still destroyed at shutdown.
//! * **Signals.** The JVM starts with `-Xrs`, so Ctrl-C, `SIGTERM` and `SIGHUP` stay Sunrise's
//!   (mod-integration.md, "Signals").
//! * **Shutdown.** [`shutdown`] runs `Vm::destroy` on the owner thread with HotSpot's five-second
//!   deadline. A `ShutdownTimeout` is logged and the game goes on; nothing kills the process.
//!
//! What it does not do yet, and counts instead: anything after the start. A recorded listener, a
//! game-class Mixin hook, a block or item part, a component codec or an attachment type would run
//! the jar's Java on Decaf's interpreter against objects that live in the JVM, which is a silent
//! wrong answer waiting to happen. So none of them is bound: each one the start recorded is counted
//! in the jar's host (`bridge: hotspot: ...`), and the content code skips the jar for parts,
//! component types and attachment types ([`runs_on_interpreter`]). A jar that recorded none of
//! them and made no counted call reads `ran-clean`, honestly: nothing of it was left unbound.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::hotspot::embed::{self, FabricLaunch, FabricStart};
use crate::hotspot::vm::{Vm, VmConfig, VmError};

use crate::engine::{Declined, Engine, JarFile};
use crate::runtime::{self, NativeJar, StdHost};
use crate::{JarRow, LOG, LoadedJar, State, game_hooks};

/// Selects the engine: `interpreter` never uses HotSpot; `auto` (or unset) uses it when it can;
/// `hotspot` requires it.
const ENGINE: &str = "DECAF_ENGINE";
/// The class path the JVM starts with: Decaf's runtime classes (`decaf.rt`), the generated shim
/// jar and the game's libraries, `:`-separated (docs/hotspot/fabric.md, "Reproduction").
const CLASS_PATH: &str = "DECAF_HOTSPOT_CP";
/// The facts file those shims were generated from (route ids are positions in it).
const FACTS: &str = "DECAF_HOTSPOT_FACTS";
/// The real Fabric Loader the pack's mods are selected with: the pinned
/// `fabric-loader-0.20.1.jar`, then ASM 9.10.1, `:`-separated, never on the JVM's class path
/// (`embed::select_fabric`; docs/hotspot/fabric.md, "The real resolver").
const RESOLVER: &str = "DECAF_FABRIC_RESOLVER_CP";
/// The JVM's flag profile and extra options, as the CLI reads them (`VmConfig::from_env`).
const PROFILE: &str = "DECAF_JVM_PROFILE";
const OPTIONS: &str = "DECAF_JVM_OPTS";
/// The owner thread's native stack: HotSpot, JNI and the interpreter's callbacks (bootstrap
/// Mixins, config plugins) share it, as on the CLI's `decaf-jvm` worker.
const OWNER_STACK: usize = 32 * 1024 * 1024;
/// How long the game waits for a pack's start: the interpreter's per-jar bound for the jar's own
/// code ([`crate::JAR_BUDGET`]), plus room for the resolver, JVM creation and class loading on a
/// cold archive. Past it the jar is refused (see [`Owner::wedged`]).
const START_BUDGET: Duration = crate::JAR_BUDGET.saturating_add(Duration::from_secs(30));
/// How long [`shutdown`] waits for the owner thread: `Vm::destroy`'s own five seconds, plus room.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(10);

/// The HotSpot engine. Stateless: the JVM it starts is process-wide ([`OWNER`]).
pub(crate) struct HotSpot;

/// What `DECAF_ENGINE` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Never HotSpot.
    Interpreter,
    /// HotSpot when it can take the pack, else the interpreter.
    Auto,
    /// HotSpot or nothing: a pack HotSpot cannot take is refused.
    Required,
}

/// The process environment, or a test's.
type Env<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// `key`'s value as text, `None` when unset.
fn text(env: Env<'_>, key: &str) -> Result<Option<String>, String> {
    env(key)
        .map(|value| {
            value
                .into_string()
                .map_err(|_| format!("{key} is not Unicode"))
        })
        .transpose()
}

/// What `DECAF_ENGINE` selects. An unknown value is an error: the engine declines with it.
fn mode_in(env: Env<'_>) -> Result<Mode, String> {
    match text(env, ENGINE)?.as_deref() {
        Some("interpreter") => Ok(Mode::Interpreter),
        None | Some("auto" | "") => Ok(Mode::Auto),
        Some("hotspot") => Ok(Mode::Required),
        Some(other) => Err(format!(
            "{ENGINE}={other:?} is neither interpreter, hotspot nor auto"
        )),
    }
}

/// What the engine needs before it may take a pack.
struct Config {
    vm: VmConfig,
    facts: PathBuf,
    resolver: String,
}

impl Config {
    /// Everything [`HotSpot`] reads, from `env` alone, or why it declines. No JVM is touched, and
    /// nothing else of the process is read: the runtime is the one found here (never `java` on
    /// `PATH`), and the JVM profile and options are `env`'s too.
    fn discover_in(env: Env<'_>) -> Result<Self, String> {
        // Provisioning (fetching and linking a pinned Temurin, vm.md) is not in the skeleton: the
        // runtime must be configured.
        let home = ["DECAF_JAVA_HOME", "JAVA_HOME"]
            .into_iter()
            .find_map(|key| env(key).filter(|home| !home.is_empty()))
            .map(PathBuf::from)
            .ok_or("no Java runtime configured (DECAF_JAVA_HOME or JAVA_HOME)")?;
        if !home.join("release").is_file() {
            return Err(format!("{} is not a Java runtime image", home.display()));
        }
        let class_path = text(env, CLASS_PATH)?
            .ok_or_else(|| format!("no generated shims configured ({CLASS_PATH})"))?;
        let facts = env(FACTS)
            .map(PathBuf::from)
            .ok_or_else(|| format!("no shim facts configured ({FACTS})"))?;
        if !facts.is_file() {
            return Err(format!("{FACTS}={} is not a file", facts.display()));
        }
        // Checked against the pins when the pack is selected, in the JVM.
        let resolver = text(env, RESOLVER)?.ok_or_else(|| {
            format!("no Fabric Loader configured to select the pack ({RESOLVER})")
        })?;
        let profile = text(env, PROFILE)?.unwrap_or_default();
        let options = text(env, OPTIONS)?.unwrap_or_default();
        let mut vm = VmConfig::with_settings(home, &class_path, &profile, &options)
            .map_err(|e| e.to_string())?;
        // HotSpot in someone else's process: leave SIGINT, SIGTERM and SIGHUP (and SIGQUIT's
        // thread dumps) to the game, so a Ctrl-C or a service stop reaches Sunrise's own
        // shutdown instead of running Java shutdown hooks and `exit()` behind the world save.
        // Last, so no option before it turns it off again.
        vm.options.push("-Xrs".into());
        Ok(Self {
            vm,
            facts,
            resolver,
        })
    }
}

impl Engine for HotSpot {
    fn name(&self) -> &'static str {
        "hotspot"
    }

    fn start_pack(
        &mut self,
        state: &mut State,
        files: Vec<JarFile>,
        owned: &[String],
        game_version: Option<&str>,
    ) -> Result<(), Declined> {
        let env = |key: &str| std::env::var_os(key);
        start_within(state, files, owned, game_version, &env, START_BUDGET)
    }
}

/// [`HotSpot::start_pack`] over an injected environment and budget, for the tests.
fn start_within(
    state: &mut State,
    files: Vec<JarFile>,
    owned: &[String],
    game_version: Option<&str>,
    env: Env<'_>,
    budget: Duration,
) -> Result<(), Declined> {
    let deadline = Instant::now() + budget;
    let mode = match mode_in(env) {
        Ok(Mode::Interpreter) => {
            return Err(Declined {
                files,
                reason: format!("{ENGINE}=interpreter"),
            });
        }
        Ok(mode) => mode,
        Err(reason) => return Err(Declined { files, reason }),
    };
    // Before any Java of the pack runs on HotSpot, a pack the engine cannot take goes to the
    // interpreter under `auto`, and is refused under `hotspot`.
    let give_up = |state: &mut State, files: Vec<JarFile>, reason: String| match mode {
        Mode::Required => {
            refuse_pack(state, files, &reason);
            Ok(())
        }
        _ => Err(Declined { files, reason }),
    };
    let config = match Config::discover_in(env) {
        Ok(config) => config,
        Err(reason) => return give_up(state, files, reason),
    };
    if let Err(reason) = supported_pack(&files) {
        return give_up(state, files, reason);
    }
    let (file, bytes) = &files[0];
    let id = NativeJar::from_bytes(bytes)
        .map(|jar| crate::jar_id(&jar, file))
        .unwrap_or_else(|_| file.trim_end_matches(".jar").to_owned());
    let launched = Owner::launch(
        config.vm,
        file,
        bytes,
        &config.facts,
        &config.resolver,
        game_version,
    );
    let (mut owner, ready, started) = match launched {
        Ok(launched) => launched,
        Err(reason) => return give_up(state, files, format!("HotSpot did not start: {reason}")),
    };
    match ready.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(())) => {}
        // The resolver refused the pack, or the JVM did not start: no Java of the pack has run on
        // HotSpot, and the interpreter-side bootstrap wrote only into the host it dropped.
        Ok(Err(reason)) => {
            owner.ended();
            return give_up(state, files, reason);
        }
        Err(RecvTimeoutError::Disconnected) => {
            owner.ended();
            return give_up(state, files, "the JVM owner thread ended".into());
        }
        // Still in the resolver's bootstrap, or in JVM creation: the jar's code may be running,
        // so the pack is HotSpot's and refused.
        Err(RecvTimeoutError::Timeout) => {
            owner.wedged = true;
            *OWNER.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(owner);
            not_interpreted().insert(file.clone());
            refuse(
                state,
                file,
                id,
                format!(
                    "HotSpot: {}",
                    over_budget(budget, "before the JVM was ready")
                ),
            );
            return Ok(());
        }
    }
    log::info!(
        "{LOG}: the pack runs on HotSpot ({})",
        config.facts.display()
    );
    // From here the pack is HotSpot's, whatever happens: a failed start is a refused jar, never a
    // replay on the interpreter.
    not_interpreted().insert(file.clone());
    let start = match started.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(start) => start,
        Err(RecvTimeoutError::Disconnected) => {
            Err("the JVM owner thread ended during the start".into())
        }
        Err(RecvTimeoutError::Timeout) => {
            owner.wedged = true;
            Err(over_budget(budget, "in the entrypoints"))
        }
    };
    *OWNER.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(owner);
    match start {
        Ok(start) => match loaded(file.clone(), id, start, owned) {
            Ok(jar) => {
                log::info!("{LOG}: {} (on HotSpot)", jar.row);
                state.jars.push(jar);
            }
            Err(row) => {
                log::info!("{LOG}: {row} (on HotSpot)");
                state.refused.push(row);
            }
        },
        Err(reason) => refuse(state, file, id, format!("HotSpot: {reason}")),
    }
    Ok(())
}

/// The refusal reason for a start that outlived its budget.
fn over_budget(budget: Duration, where_: &str) -> String {
    format!(
        "the start exceeded its {} s budget {where_}; the jar's code may still be \
         running on the JVM's owner thread",
        budget.as_secs()
    )
}

/// One refused row for `file`.
fn refuse(state: &mut State, file: &str, id: String, reason: String) {
    let row = JarRow::refused(file, id, reason);
    log::warn!("{LOG}: {row}");
    state.refused.push(row);
}

/// `DECAF_ENGINE=hotspot` and HotSpot cannot take the pack: every jar is refused with the reason,
/// so the report says why nothing ran instead of the interpreter running it unasked.
fn refuse_pack(state: &mut State, files: Vec<JarFile>, reason: &str) {
    log::error!("{LOG}: {ENGINE}=hotspot, and the HotSpot engine cannot take the pack: {reason}");
    for (file, bytes) in files {
        let id = NativeJar::from_bytes(&bytes)
            .map(|jar| crate::jar_id(&jar, &file))
            .unwrap_or_else(|_| file.trim_end_matches(".jar").to_owned());
        refuse(
            state,
            &file,
            id,
            format!("{ENGINE}=hotspot, and HotSpot cannot run the pack: {reason}"),
        );
    }
}

/// The packs the skeleton takes: exactly one Fabric jar with a server-side entrypoint. A bigger
/// pack is the interpreter's until the start hands back one host per root (mod-integration.md).
/// Decaf's resolver then checks the jar itself, before the JVM ([`Owner::launch`]).
fn supported_pack(files: &[JarFile]) -> Result<(), String> {
    let [(file, bytes)] = files else {
        return Err(format!(
            "the skeleton runs exactly one jar on HotSpot, the pack has {}",
            files.len()
        ));
    };
    let jar = NativeJar::from_bytes(bytes).map_err(|e| format!("{file}: {e}"))?;
    if !jar.has_fabric_metadata() || !jar.neoforge_entrypoints.is_empty() {
        return Err(format!("{file}: the skeleton runs Fabric jars only"));
    }
    if jar.role_entrypoints(false).is_empty() {
        return Err(format!("{file}: no main or server entrypoint"));
    }
    Ok(())
}

/// A finished start as the interpreter's `run_prepared` would have left it, minus everything that
/// would run the jar's Java on the interpreter later (see the module docs): each such binding is
/// counted instead, so the verdict says the jar leaned on something Decaf did not do. The content
/// it declares outside `owned` is reported as the interpreter's path reports it.
#[allow(clippy::result_large_err)]
fn loaded(
    file: String,
    id: String,
    start: FabricStart,
    owned: &[String],
) -> Result<LoadedJar, JarRow> {
    let FabricStart {
        jar,
        mut host,
        ran,
        failures,
        host_calls,
        ..
    } = start;
    let jar = Arc::new(jar);
    let mut row = JarRow::refused(&file, id, String::new());
    row.host_calls = usize::try_from(host_calls).unwrap_or(usize::MAX);
    if ran == 0 {
        row.unknown_host_calls = host.unknown_host_call_count();
        row.reason = Some(failures.join("; "));
        return Err(row);
    }
    // lazyparse: the jar's classes were dropped after resolve, so these reads may parse one
    // again from the jar on disk. A jar that changed since the start refuses that, counted in
    // the host, and the jar is refused: nothing it would bind is known.
    let hooks = match embed::read_jar(&mut host, |host| withhold(&jar, host)) {
        Ok(hooks) => hooks,
        Err(refused) => {
            row.unknown_host_calls = host.unknown_host_call_count();
            row.reason = Some(refused);
            return Err(row);
        }
    };
    row.unknown_host_calls = host.unknown_host_call_count();
    row.verdict = runtime::verdict::verdict(ran, failures.len(), row.unknown_host_calls);
    row.reason =
        (!failures.is_empty()).then(|| format!("entrypoint(s) failed: {}", failures.join("; ")));
    row.game_hooks = hooks;
    row.start_counting(&host);
    let mut loaded = LoadedJar {
        row,
        jar,
        host,
        listeners: Vec::new(),
        orderings: Vec::new(),
        commands: Vec::new(),
        native_commands: Vec::new(),
        commands_registered: false,
        stages_ran: ran,
        failures,
        hooks: runtime::GameHookRegistrations::default(),
        hook_state: runtime::GameHookState::default(),
    };
    crate::content::note_unowned_content(&mut loaded, owned);
    Ok(loaded)
}

/// Count every binding of the start the skeleton does not make, once each, under
/// `bridge: hotspot: ...`. Answers the jar's game-hook tally for its row: what registration
/// found, with every hook a bound site would take counted as unbound, because here none is.
fn withhold(jar: &NativeJar, host: &mut StdHost) -> game_hooks::Tally {
    let mut withheld: Vec<String> = Vec::new();
    for listener in host.game_listeners(jar, true).listeners {
        withheld.push(format!(
            "listener for {} not dispatched",
            listener.event.name()
        ));
    }
    let mut tally = game_hooks::Tally::default();
    let hooks = game_hooks::register(jar, &mut tally);
    for hook in hooks.hooks() {
        withheld.push(format!("game hook {hook} not bound"));
    }
    tally.unbound += std::mem::take(&mut tally.bound);
    for entry in host.registrations() {
        match entry.registry.as_str() {
            "minecraft:block" => {
                withheld.push(format!("block {} parts and shapes not bound", entry.id))
            }
            "minecraft:item" => withheld.push(format!("item {} parts not bound", entry.id)),
            "minecraft:menu" => withheld.push(format!("menu {} not bound", entry.id)),
            _ => {}
        }
    }
    for kind in host.jar_component_types() {
        if kind.persistent {
            withheld.push(format!("component type {} not declared", kind.id));
        }
    }
    for kind in host.attachment_store_types() {
        withheld.push(format!("attachment type {} not declared", kind.id));
    }
    for what in withheld {
        host.note_unknown_game_hook(&format!("hotspot: {what}"));
    }
    tally
}

/// Files of jars HotSpot started this process. The JVM is process-wide, so this is too.
static NOT_INTERPRETED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn not_interpreted() -> std::sync::MutexGuard<'static, BTreeSet<String>> {
    NOT_INTERPRETED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// Whether the jar in `file` was started by the interpreter, so its Java may run there later.
pub(crate) fn runs_on_interpreter(file: &str) -> bool {
    !not_interpreted().contains(file)
}

/// The process's JVM owner, once a pack started on it.
static OWNER: Mutex<Option<Owner>> = Mutex::new(None);

/// Stop the JVM if this process started one: drop the bridge sessions and detach on the owner
/// thread, then `Vm::destroy` with HotSpot's deadline. Never waits longer than [`SHUTDOWN_WAIT`],
/// never kills the process, and is safe to call more than once.
pub(crate) fn shutdown() {
    let owner = OWNER
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take();
    let Some(owner) = owner else { return };
    match owner.shutdown() {
        Ok(()) => log::info!("{LOG}: HotSpot stopped"),
        // HotSpot is still shutting down on its worker (a live non-daemon thread or a stuck
        // hook), or the owner thread is still running a start past its budget. The game goes
        // on; the JVM stays in the process until it exits.
        Err(error) => log::warn!("{LOG}: HotSpot did not stop cleanly: {error}"),
    }
}

/// A job for the owner thread once the start is done.
enum Job {
    Shutdown { reply: Sender<Result<(), String>> },
}

/// The owner thread's handle, and the private folder the pack's jars are copied to (the JVM's
/// class loader reads them lazily for its whole life).
struct Owner {
    jobs: Sender<Job>,
    thread: Option<std::thread::JoinHandle<()>>,
    folder: PathBuf,
    /// The start outlived its budget and the owner thread may still be running the jar's code.
    /// Java offers no safe way to stop a thread from outside, so the JVM is left running: no job
    /// is sent, shutdown does not wait, and the folder stays (the class loader may still read
    /// it). It costs the core that thread spins on until the process exits.
    wedged: bool,
}

/// What the owner thread reports: `ready` once, when the JVM is up, the real Fabric Loader and
/// Decaf accepted the pack and the thread is attached (or why not); `started` once, with the
/// start.
type Ready = Receiver<Result<(), String>>;
type Started = Receiver<Result<FabricStart, String>>;

impl Owner {
    /// Copy the jar to a private folder and start the owner thread on it. The thread creates the
    /// JVM, has the real Fabric Loader select the pack and prepares it, destroying the JVM again
    /// if either refuses; the caller waits on [`Ready`] and [`Started`] with its deadline.
    fn launch(
        config: VmConfig,
        file: &str,
        bytes: &[u8],
        facts: &Path,
        resolver: &str,
        game_version: Option<&str>,
    ) -> Result<(Self, Ready, Started), String> {
        let folder = private_folder()?;
        // A file name from `config/horizon_java/java-mods/` never names a path here.
        let jar = folder.join(format!("0-{}", file.replace(['/', '\\'], "_")));
        if let Err(e) = std::fs::write(&jar, bytes) {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(format!("{}: {e}", jar.display()));
        }
        let launch = Launch {
            jar,
            facts: facts.to_owned(),
            resolver: resolver.to_owned(),
            game_version: game_version.map(str::to_owned),
        };
        let (jobs, inbox) = mpsc::channel();
        let (ready_tx, ready) = mpsc::channel();
        let (started_tx, started) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("decaf-jvm".into())
            .stack_size(OWNER_STACK)
            .spawn(move || owner_main(config, launch, ready_tx, started_tx, inbox));
        match thread {
            Ok(thread) => Ok((
                Self {
                    jobs,
                    thread: Some(thread),
                    folder,
                    wedged: false,
                },
                ready,
                started,
            )),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&folder);
                Err(format!("owner thread: {e}"))
            }
        }
    }

    /// The owner thread reported that it ended before the JVM was up: join it and clean up.
    fn ended(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }

    fn shutdown(mut self) -> Result<(), String> {
        if self.wedged {
            // Dropping the handle detaches the thread; the job channel closes with `self`.
            drop(self.thread.take());
            return Err(
                "a start that exceeded its budget may still be running on the JVM's \
                        owner thread; the JVM is left running until the process exits"
                    .into(),
            );
        }
        let (reply, answer) = mpsc::channel();
        if self.jobs.send(Job::Shutdown { reply }).is_err() {
            return Err("the JVM owner thread is gone".into());
        }
        let result = match answer.recv_timeout(SHUTDOWN_WAIT) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                drop(self.thread.take());
                return Err(format!(
                    "the JVM owner thread did not answer within {} s",
                    SHUTDOWN_WAIT.as_secs()
                ));
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err("the JVM owner thread ended during shutdown".into())
            }
        };
        // A timed-out destroy returns too; the owner thread itself always ends.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
        result
    }
}

/// The pack the owner thread starts.
struct Launch {
    jar: PathBuf,
    facts: PathBuf,
    resolver: String,
    game_version: Option<String>,
}

/// The owner thread: create the JVM, have the real Fabric Loader select the pack's mods, prepare
/// them with the thread detached, then attach, start the pack and serve jobs until shutdown.
fn owner_main(
    config: VmConfig,
    launch: Launch,
    ready: Sender<Result<(), String>>,
    started: Sender<Result<FabricStart, String>>,
    inbox: Receiver<Job>,
) {
    let jars = [launch.jar.display().to_string()];
    let facts = launch.facts.display().to_string();
    let fabric = FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: &facts,
        resolver: &launch.resolver,
        game_version: launch.game_version.as_deref(),
    };
    let vm = match Vm::create(&config) {
        Ok(vm) => vm,
        Err(error) => {
            let _ = ready.send(Err(format!("HotSpot did not start: {error}")));
            return;
        }
    };
    // The real Fabric Loader selects the pack's mods in this JVM, attached, before any mod code
    // (`embed::select_fabric`); then this thread detaches, and the interpreter-side bootstrap runs
    // on a thread HotSpot has not attached (`loader::fabric::prepare`). A refusal of either is the
    // engine's decline; the JVM it started stays until shutdown, like any other decline after
    // creation. A declined pack's JVM is destroyed here once this thread has detached; after a
    // failed attach or detach it is left running, as `serve` leaves it.
    let prepared = match select_and_prepare(&vm, &fabric) {
        Ok(prepared) => prepared,
        Err((reason, detached)) => {
            if detached {
                // SAFETY: this thread is detached and made no JNI reference that outlives
                // `select_and_prepare`; no native worker of ours exists yet.
                if let Err(error) = unsafe { vm.destroy() } {
                    log::warn!("{LOG}: HotSpot shutdown after a declined pack: {error}");
                }
            }
            let _ = ready.send(Err(reason));
            return;
        }
    };
    // Every bridge session and the attachment are dropped inside `serve`, on this thread.
    match serve(&vm, prepared, &facts, &ready, &started, &inbox) {
        // Attaching or detaching failed. The first reaches the engine as a decline; after a
        // detach failure the JVM is left running rather than destroyed with this thread attached.
        Err(error) => {
            let _ = ready.send(Err(error));
        }
        // The engine went away without asking: the process is ending, or the start was given up.
        Ok(None) => {}
        Ok(Some(reply)) => {
            // SAFETY: `serve` released every JNI reference this module made and detached this
            // thread; no native worker of ours remains, and we are outside any Java frame.
            let result = unsafe { vm.destroy() }.map_err(|error| match error {
                VmError::ShutdownTimeout => "HotSpot shutdown exceeded its five-second deadline; \
                                             it continues in the background"
                    .to_owned(),
                other => other.to_string(),
            });
            let _ = reply.send(result);
        }
    }
}

/// The real selection on a short attachment of this thread, then the preparation detached.
/// `Err` carries whether this thread is detached again (so the JVM may be destroyed).
fn select_and_prepare(
    vm: &Vm,
    fabric: &FabricLaunch<'_>,
) -> Result<embed::Prepared, (String, bool)> {
    let mut attachment = vm.attach().map_err(|e| (e.to_string(), false))?;
    let selection = {
        // SAFETY: the environment and every reference derived from it stay inside this block,
        // on this thread, before the attachment is detached.
        let mut env = unsafe { attachment.raw_env() };
        crate::caught("the Fabric resolver", || {
            embed::select_fabric(&mut env, fabric)
        })
        .unwrap_or_else(|panic| Err(format!("the Fabric resolver panicked: {panic}")))
    };
    attachment.detach().map_err(|e| (e.to_string(), false))?;
    let selection = selection.map_err(|reason| (reason, true))?;
    crate::caught("the HotSpot resolver", || {
        embed::prepare_fabric(fabric, selection)
    })
    .unwrap_or_else(|panic| Err(format!("the resolver panicked: {panic}")))
    .map_err(|reason| (reason, true))
}

/// Start the prepared pack on the attached owner thread, then serve jobs. `Ok(Some(reply))` is a
/// shutdown request whose reply waits for `Vm::destroy`; `Ok(None)` means the job channel closed.
fn serve(
    vm: &Vm,
    prepared: embed::Prepared,
    facts: &str,
    ready: &Sender<Result<(), String>>,
    started: &Sender<Result<FabricStart, String>>,
    inbox: &Receiver<Job>,
) -> Result<Option<Sender<Result<(), String>>>, String> {
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    let _ = ready.send(Ok(()));
    let mut sessions: Vec<embed::Session> = Vec::new();
    let shutdown = {
        // SAFETY: the environment and every reference derived from it stay on this thread and
        // inside this attachment's borrow.
        let mut env = unsafe { attachment.raw_env() };
        // A panic in the start (Decaf's Rust, not the jar's Java) refuses the jar; this thread
        // goes on serving, so shutdown still destroys the JVM.
        let start = crate::caught("the HotSpot start", || {
            embed::start_prepared(&mut env, prepared, facts)
        })
        .unwrap_or_else(|panic| Err(format!("the start panicked: {panic}")))
        .map(|(start, session)| {
            sessions.push(session);
            start
        });
        let _ = started.send(start);
        match inbox.recv() {
            Ok(Job::Shutdown { reply }) => Some(reply),
            Err(_) => None,
        }
    };
    // The installations release their global references while this thread is attached.
    drop(sessions);
    attachment.detach().map_err(|e| e.to_string())?;
    Ok(shutdown)
}

/// A new private folder for the pack's jar copies.
fn private_folder() -> Result<PathBuf, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("decaf-pack-{}-{n}", std::process::id()));
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::io::Write;

    /// A jar holding only `fabric.mod.json` (and no classes), with `extra` JSON members after the
    /// entrypoints: enough for the pack check and Decaf's resolver.
    fn fabric_jar_with(entrypoints: &str, extra: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(
            zip,
            r#"{{"schemaVersion":1,"id":"probe","version":"1.0.0","entrypoints":{entrypoints}{extra}}}"#
        )
        .unwrap();
        zip.finish().unwrap().into_inner()
    }

    fn fabric_jar(entrypoints: &str) -> Vec<u8> {
        fabric_jar_with(entrypoints, "")
    }

    fn empty_jar() -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("a.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.finish().unwrap().into_inner()
    }

    /// A fake runtime image (a `release` file and nothing else: no JVM can start from it) and an
    /// empty facts file, in a fresh folder the guard removes.
    struct Scratch {
        root: PathBuf,
        home: String,
        facts: String,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("decaf-h10-{name}-{}", std::process::id()));
            let home = root.join("jdk");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::write(home.join("release"), "JAVA_VERSION=\"25.0.5\"\n").unwrap();
            let facts = root.join("facts.txt");
            std::fs::write(&facts, "").unwrap();
            Self {
                home: home.to_str().unwrap().to_owned(),
                facts: facts.to_str().unwrap().to_owned(),
                root,
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn env_of(pairs: &[(&str, &str)]) -> BTreeMap<String, OsString> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), OsString::from(value)))
            .collect()
    }

    #[test]
    fn the_skeleton_takes_one_fabric_jar_with_a_server_side_entrypoint() {
        let main = fabric_jar(r#"{"main":["probe.Main"]}"#);
        assert_eq!(supported_pack(&[("a.jar".into(), main.clone())]), Ok(()));
        let none: Vec<JarFile> = Vec::new();
        assert!(supported_pack(&none).unwrap_err().contains("has 0"));
        let two = [("a.jar".into(), main.clone()), ("b.jar".into(), main)];
        assert!(supported_pack(&two).unwrap_err().contains("has 2"));
        let client = fabric_jar(r#"{"client":["probe.Client"]}"#);
        assert!(
            supported_pack(&[("c.jar".into(), client)])
                .unwrap_err()
                .contains("no main or server entrypoint")
        );
        assert!(
            supported_pack(&[("d.jar".into(), empty_jar())])
                .unwrap_err()
                .contains("Fabric jars only")
        );
    }

    #[test]
    fn decaf_engine_selects_auto_required_or_interpreter() {
        let mode = |pairs: &[(&str, &str)]| {
            let env = env_of(pairs);
            mode_in(&|key| env.get(key).cloned())
        };
        assert_eq!(mode(&[]), Ok(Mode::Auto));
        assert_eq!(mode(&[(ENGINE, "")]), Ok(Mode::Auto));
        assert_eq!(mode(&[(ENGINE, "auto")]), Ok(Mode::Auto));
        assert_eq!(mode(&[(ENGINE, "hotspot")]), Ok(Mode::Required));
        assert_eq!(mode(&[(ENGINE, "interpreter")]), Ok(Mode::Interpreter));
        assert!(
            mode(&[(ENGINE, "jvm")])
                .unwrap_err()
                .contains("neither interpreter, hotspot nor auto")
        );
    }

    /// Every way discovery fails before any JVM exists, with the reason the log shows. Reads only
    /// the injected environment: the machine's `JAVA_HOME`, `PATH` and JVM options never matter.
    #[test]
    fn the_engine_declines_without_a_runtime_or_shims() {
        let scratch = Scratch::new("discover");
        let discover = |pairs: &[(&str, &str)]| {
            let env = env_of(pairs);
            Config::discover_in(&|key| env.get(key).cloned())
        };
        let declined = |pairs: &[(&str, &str)]| match discover(pairs) {
            Ok(_) => "taken".to_owned(),
            Err(reason) => reason,
        };
        let (home, facts) = (scratch.home.as_str(), scratch.facts.as_str());
        assert!(declined(&[]).contains("no Java runtime configured"));
        // An empty home is no home, and `java` on PATH is never asked.
        assert!(declined(&[("DECAF_JAVA_HOME", "")]).contains("no Java runtime configured"));
        assert!(declined(&[("JAVA_HOME", "")]).contains("no Java runtime configured"));
        let nowhere = scratch.root.join("nowhere");
        assert!(
            declined(&[("JAVA_HOME", nowhere.to_str().unwrap())])
                .contains("is not a Java runtime image")
        );
        assert!(declined(&[("DECAF_JAVA_HOME", home)]).contains("no generated shims"));
        assert!(
            declined(&[("JAVA_HOME", home), (CLASS_PATH, "shims.jar")]).contains("no shim facts")
        );
        let missing = scratch.root.join("missing.txt");
        assert!(
            declined(&[
                ("JAVA_HOME", home),
                (CLASS_PATH, "shims.jar"),
                (FACTS, missing.to_str().unwrap()),
            ])
            .contains("is not a file")
        );
        assert!(
            declined(&[
                ("JAVA_HOME", home),
                (CLASS_PATH, "shims.jar"),
                (FACTS, facts)
            ])
            .contains("no Fabric Loader configured")
        );
        let full = [
            ("JAVA_HOME", home),
            (CLASS_PATH, "shims.jar"),
            (FACTS, facts),
            (RESOLVER, "fabric-loader-0.20.1.jar"),
        ];
        assert_eq!(declined(&full), "taken");
        let unknown = [&full[..], &[(PROFILE, "turbo")]].concat();
        assert!(declined(&unknown).contains("unknown DECAF_JVM_PROFILE"));

        // The configuration is the injected one, with `-Xrs` last.
        let config =
            discover(&[&full[..], &[(PROFILE, "lowmem"), (OPTIONS, "-Xmx640m")]].concat()).unwrap();
        assert_eq!(config.vm.java_home, PathBuf::from(home));
        assert_eq!(config.vm.class_path, "shims.jar");
        assert!(config.vm.options.iter().any(|o| o == "-Xss512k"));
        assert!(config.vm.options.iter().any(|o| o == "-Xmx640m"));
        assert_eq!(config.vm.options.last().map(String::as_str), Some("-Xrs"));
        assert_eq!(discover(&full).unwrap().vm.options, ["-Xrs"]);
    }

    /// `DECAF_ENGINE=hotspot` refuses a pack HotSpot cannot take; `auto` hands it back.
    #[test]
    fn a_required_hotspot_refuses_instead_of_falling_back() {
        let start = |pairs: &[(&str, &str)], files: Vec<JarFile>| {
            let env = env_of(pairs);
            let mut state = State::default();
            let result = start_within(
                &mut state,
                files,
                &[],
                None,
                &|key| env.get(key).cloned(),
                Duration::from_secs(5),
            );
            (result, state)
        };
        let main = || vec![("a.jar".to_owned(), fabric_jar(r#"{"main":["probe.Main"]}"#))];

        let (result, state) = start(&[], main());
        let declined = result.expect_err("auto declines without a runtime");
        assert_eq!(declined.files.len(), 1);
        assert!(declined.reason.contains("no Java runtime configured"));
        assert!(state.refused.is_empty() && state.jars.is_empty());

        let (result, state) = start(&[(ENGINE, "hotspot")], main());
        assert!(result.is_ok());
        assert_eq!(state.refused.len(), 1);
        let reason = state.refused[0].reason.as_deref().unwrap_or_default();
        assert!(reason.contains("DECAF_ENGINE=hotspot"), "{reason}");
        assert!(reason.contains("no Java runtime configured"), "{reason}");

        // Every jar of a pack it cannot take gets the refusal.
        let two = [main(), vec![("b.jar".to_owned(), empty_jar())]].concat();
        let (result, state) = start(&[(ENGINE, "hotspot")], two);
        assert!(result.is_ok());
        assert_eq!(state.refused.len(), 2);

        let (result, _) = start(&[(ENGINE, "interpreter")], main());
        assert_eq!(
            result.err().map(|d| d.reason),
            Some("DECAF_ENGINE=interpreter".into())
        );
    }

    /// The real Fabric Loader selects the pack inside the JVM (`embed::select_fabric`), so no
    /// selection happens without one: under `auto`, a pack Fabric would refuse (a missing
    /// dependency) and a pack it would accept are both declined with the JVM's own failure on the
    /// fake runtime, and nothing of either runs or is recorded. The selection's own refusals are
    /// `crates/decaf-hotspot`'s tests (`loader::real`, `loader::fabric`).
    #[test]
    fn the_pack_is_selected_in_the_jvm() {
        let scratch = Scratch::new("resolver");
        let env = env_of(&[
            ("JAVA_HOME", scratch.home.as_str()),
            (CLASS_PATH, "shims.jar"),
            (FACTS, scratch.facts.as_str()),
            (RESOLVER, "fabric-loader-0.20.1.jar"),
        ]);
        let declined = |bytes: Vec<u8>| {
            let mut state = State::default();
            let result = start_within(
                &mut state,
                vec![("probe.jar".into(), bytes)],
                &[],
                None,
                &|key| env.get(key).cloned(),
                Duration::from_secs(30),
            );
            assert!(state.refused.is_empty() && state.jars.is_empty());
            result.expect_err("declined").reason
        };
        let missing = declined(fabric_jar_with(
            r#"{"main":["probe.Main"]}"#,
            r#","depends":{"no-such-mod":"*"}"#,
        ));
        let plain = declined(fabric_jar(r#"{"main":["probe.Main"]}"#));
        for reason in [&missing, &plain] {
            assert!(reason.contains("HotSpot did not start"), "{reason}");
        }
        assert!(OWNER.lock().unwrap().is_none());
        assert!(runs_on_interpreter("probe.jar"));
    }

    #[test]
    fn hotspot_is_tried_before_the_interpreter() {
        let names: Vec<_> = crate::engine::preference()
            .iter()
            .map(|engine| engine.name())
            .collect();
        assert_eq!(names, ["hotspot", "interpreter"]);
    }

    /// The registrations a host recorded, as H8's parity tool compares them: registry, id and
    /// declaration type, in order.
    fn registration_rows(host: &StdHost) -> serde_json::Value {
        serde_json::Value::Array(runtime::verdict::registration_facts(host))
    }

    /// An input the JVM tests need; they are `#[ignore]`d, so being run means the inputs were meant
    /// to be there: a missing one fails the test.
    fn required(key: &str) -> OsString {
        std::env::var_os(key).unwrap_or_else(|| {
            panic!("{key} is unset (docs/hotspot/mod-integration.md, \"Smoke test\")")
        })
    }

    /// The process's HotSpot configuration, or a failure naming what is missing.
    fn configured() {
        if let Err(reason) = Config::discover_in(&|key| std::env::var_os(key)) {
            panic!("the HotSpot engine would decline: {reason}");
        }
    }

    /// The handler `sigaction` reports for `signal`: the first word of glibc's 64-bit
    /// `struct sigaction` (152 bytes) is `sa_handler`.
    #[cfg(target_os = "linux")]
    fn signal_handler(signal: i32) -> usize {
        unsafe extern "C" {
            fn sigaction(signal: i32, act: *const u8, old: *mut u8) -> i32;
        }
        let mut old = [0usize; 32];
        // SAFETY: a query (no new action) into a buffer larger than the struct.
        let rc = unsafe { sigaction(signal, std::ptr::null(), old.as_mut_ptr().cast()) };
        assert_eq!(rc, 0);
        old[0]
    }

    /// H10's headless smoke test: the same Runes jar started by the interpreter engine and by the
    /// HotSpot engine, through `Engine::start_pack` as the content phase calls it. Needs the
    /// release jar and a configured runtime and shim set (docs/hotspot/mod-integration.md,
    /// "Smoke test"): `DECAF_RUNES_JAR`, `JAVA_HOME`, `DECAF_HOTSPOT_CP`, `DECAF_HOTSPOT_FACTS`.
    /// Starts the process's one JVM: run it alone.
    #[test]
    #[ignore = "requires the Runes jar, a Java 25 runtime and generated shims"]
    fn runes_starts_on_hotspot_with_the_interpreters_registrations() {
        let bytes = std::fs::read(required("DECAF_RUNES_JAR")).unwrap();
        configured();
        let version = Some("26.3");
        #[cfg(target_os = "linux")]
        let shutdown_signals = [1, 2, 15].map(signal_handler);

        // Runes carries a Mixin (`runes.mixins.json`), so the interpreter's start refuses it
        // (`content::pack_mixin_refusal`); waived here to keep comparing the two engines'
        // registrations on a real mod.
        let mut interpreted = State {
            mixin_rule_waived: true,
            ..State::default()
        };
        crate::engine::Interpreter
            .start_pack(
                &mut interpreted,
                vec![("runes-interpreter.jar".into(), bytes.clone())],
                &[],
                version,
            )
            .unwrap_or_else(|_| unreachable!());
        let mut on_hotspot = State::default();
        if let Err(declined) = HotSpot.start_pack(
            &mut on_hotspot,
            vec![("runes-hotspot.jar".into(), bytes)],
            &[],
            version,
        ) {
            panic!("the HotSpot engine declined Runes: {}", declined.reason);
        }

        assert_eq!(interpreted.refused.len(), 0, "{}", interpreted.refused[0]);
        assert_eq!(on_hotspot.refused.len(), 0, "{}", on_hotspot.refused[0]);
        let (interpreted, on_hotspot) = (&interpreted.jars[0], &on_hotspot.jars[0]);
        for jar in [interpreted, on_hotspot] {
            eprintln!("{}", serde_json::to_string(&jar.row.json()).unwrap());
        }
        for (key, count) in &on_hotspot.row.counted_at_start {
            eprintln!("counted on hotspot: {count} x {key}");
        }
        let rows = registration_rows(&interpreted.host);
        eprintln!("registrations: {rows}");
        assert_eq!(rows.as_array().map(Vec::len), Some(17), "{rows}");
        assert_eq!(registration_rows(&on_hotspot.host), rows);
        // The content path reads them the same way: blocks and items, ids and kinds in order.
        let declared = |jar: &LoadedJar| -> Vec<(String, bool)> {
            runtime::content::declarations(jar.host.registrations())
                .iter()
                .map(|d| (d.id().to_owned(), d.is_block()))
                .collect()
        };
        assert_eq!(declared(on_hotspot), declared(interpreted));
        assert!(!declared(interpreted).is_empty());
        // Owning no namespace, both report every block and item as skipped, the same way.
        assert!(!interpreted.row.content_skipped.is_empty());
        assert_eq!(
            on_hotspot.row.content_skipped,
            interpreted.row.content_skipped
        );
        // Hook registration is reported, with nothing bound on HotSpot.
        eprintln!(
            "game hooks on hotspot: {}",
            on_hotspot.row.game_hooks.json()
        );
        assert_eq!(on_hotspot.row.game_hooks.bound, 0);

        // Runes's blocks and items are withheld and counted, so it does not read clean, and the
        // content code keeps the jar's Java off the interpreter. The HotSpot start also stops
        // early: it runs the entrypoints of the nested bundle-api jar too
        // (`com.github.theredbrain.fabric.FabricMod`), which the interpreter's root-only start
        // never reaches, and that entrypoint synchronizes on the counted placeholder for
        // `ContainerComponentManipulators#ALL_MANIPULATORS`, which H2's load-time guard refuses
        // (`monitorenter`, #705, docs/hotspot/bridge.md "Placeholders"), as the interpreter
        // refuses `monitorenter` on an unknown value. So the start is partial, as #705 wants;
        // the verdict differs from the interpreter's because the two select different
        // entrypoints, not because of #705.
        assert_eq!(on_hotspot.row.verdict, "ran-partial");
        assert!(on_hotspot.listeners.is_empty());
        assert!(
            on_hotspot
                .row
                .counted_at_start
                .keys()
                .any(|key| key.starts_with("bridge: hotspot: block "))
        );
        assert!(!runs_on_interpreter("runes-hotspot.jar"));
        assert!(runs_on_interpreter("runes-interpreter.jar"));

        // `-Xrs`: the JVM left SIGHUP, SIGINT and SIGTERM as they were.
        #[cfg(target_os = "linux")]
        assert_eq!([1, 2, 15].map(signal_handler), shutdown_signals);

        // Shutdown goes through `Vm::destroy` on the owner thread and leaves nothing behind.
        shutdown();
        assert!(OWNER.lock().unwrap().is_none());
        shutdown();
    }

    /// A jar whose entrypoint never returns is refused once the budget runs out, and the game
    /// thread gets control back; shutdown does not wait for the wedged JVM. Needs
    /// `DECAF_SPIN_JAR`: a Fabric jar whose `main` entrypoint loops forever (the smoke test's
    /// harness builds it). Starts the process's one JVM and leaves it spinning: run it alone.
    #[test]
    #[ignore = "requires a Java 25 runtime, generated shims and the spinning jar"]
    fn an_entrypoint_that_never_returns_is_refused_at_the_budget() {
        let bytes = std::fs::read(required("DECAF_SPIN_JAR")).unwrap();
        configured();
        let budget = Duration::from_secs(5);
        let mut state = State::default();
        let begun = Instant::now();
        let result = start_within(
            &mut state,
            vec![("spin.jar".into(), bytes)],
            &[],
            Some("26.3"),
            &|key| std::env::var_os(key),
            budget,
        );
        let waited = begun.elapsed();
        eprintln!("refused after {waited:?}");
        assert!(result.is_ok(), "the pack is HotSpot's once it started");
        assert!(waited < budget + Duration::from_secs(2), "{waited:?}");
        assert!(state.jars.is_empty());
        let reason = state.refused[0].reason.as_deref().unwrap_or_default();
        eprintln!("{reason}");
        assert!(reason.contains("exceeded its 5 s budget"), "{reason}");
        assert!(!runs_on_interpreter("spin.jar"));
        let begun = Instant::now();
        shutdown();
        assert!(begun.elapsed() < Duration::from_secs(1));
        assert!(OWNER.lock().unwrap().is_none());
    }
}

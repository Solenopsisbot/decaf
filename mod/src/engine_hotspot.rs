//! The HotSpot engine (`--cfg decaf_hotspot`): the pack's Java runs on an embedded JVM with the real
//! JDK, game and loader classes are generated shims answered by Decaf's models
//! (`crates/decaf-hotspot`, compiled into this crate as [`crate::hotspot`] by
//! `tools/vendor_hotspot.py`; docs/hotspot/README.md), and the host the models wrote into comes
//! back here as this crate's own `StdHost`, so its registrations take the interpreter's content
//! path.
//!
//! This is H10 (docs/hotspot/mod-integration.md), in-game round 1. What it does:
//!
//! * **Selection.** `DECAF_ENGINE` is `auto` (the default: HotSpot when it can take the pack, else
//!   the interpreter), `hotspot` (HotSpot or nothing: a pack it cannot take is refused, never
//!   quietly interpreted) or `interpreter`. HotSpot takes a pack when a Java 25 runtime and
//!   generated shims with their facts are configured, every jar of the pack is a Fabric jar (no
//!   NeoForge entrypoint), one of them has a server-side entrypoint, the real Fabric Loader and
//!   Decaf's resolver accept the pack, and the JVM starts.
//! * **One pack, one host.** Every jar of the pack is on one mod class loader, as Fabric puts
//!   them, and the bridge's models write into one host. So the pack is one [`LoadedJar`] (the
//!   first root Fabric selected), and each other jar Fabric selected is a [`crate::PackMember`]
//!   whose report row is the pack's row under its own file and id: its verdict and counts are
//!   the pack's, and never read cleaner. A jar Fabric did not select for the server is refused.
//! * **Thread.** Everything runs on one owner thread this module starts (`decaf-jvm`, 32 MiB of
//!   native stack like the CLI's): the JVM's creation, the real Fabric Loader's selection of the
//!   pack (`embed::select_fabric`, attached, before any mod class loader exists), then, detached
//!   again, the interpreter-side bootstrap (`embed::prepare_fabric`), then the attachment, the
//!   bridge session, every Java call and the shutdown. The game thread waits for it with a
//!   deadline.
//! * **Start.** `embed::start_prepared` runs the pack's `main` and `server` entrypoints. The
//!   verdict is the interpreter's rule over the same counts. A start that outlives
//!   [`START_BUDGET`] is refused and the game goes on; a panic on the owner thread refuses the
//!   pack and the JVM is still destroyed at shutdown.
//! * **Listeners.** The bridge session stays open after the start. The server lifecycle
//!   (`SERVER_STARTING`, `SERVER_STARTED`, `SERVER_STOPPING`, `SERVER_STOPPED`) and the server and
//!   level ticks (`START/END_SERVER_TICK`, `START/END_WORLD_TICK`) run their Fabric listeners on
//!   the owner thread, each through its own Java object ([`run_listeners`],
//!   `embed::run_listeners`): the game thread hands the pack's host and the firing to the owner
//!   thread, which runs the listeners in the loaders' order with the host in the session and hands
//!   both back. A firing has [`crate::JAR_BUDGET`]; past it the pack is refused (its host is on
//!   the owner thread, which Java cannot stop), and every later firing of it is counted as not
//!   dispatched. A tick listener runs only when vanilla runs `MinecraftServer.tickServer`'s body
//!   (`EventContext::server_ticks`): an integrated server with nobody on its player list skips
//!   it, and so do its Fabric tick events. The model session's collection point runs once per
//!   tick (after `END_SERVER_TICK`, or [`tick_ended`]), or after every firing with
//!   `DECAF_HOTSPOT_COLLECT=firing`.
//! * **Signals.** The JVM starts with `-Xrs`, so Ctrl-C, `SIGTERM` and `SIGHUP` stay Sunrise's
//!   (mod-integration.md, "Signals").
//! * **Shutdown.** [`shutdown`] closes the bridge session and runs `Vm::destroy` on the owner
//!   thread with HotSpot's five-second deadline. A `ShutdownTimeout` is logged and the game goes
//!   on; nothing kills the process. The dedicated server's `SERVER_STOPPED` listeners run before
//!   it (`server_stopped` in `lib.rs`).
//!
//! What it does not do yet, and counts instead: every other listener, a game-class Mixin hook, a
//! block or item part, a component codec or an attachment type. Each would run the pack's Java on
//! Decaf's interpreter against objects that live in the JVM, which is a silent wrong answer
//! waiting to happen. So none of them is bound: each one the start recorded is counted in the
//! pack's host (`bridge: hotspot: ...`), and the content code skips the pack for parts,
//! component types and attachment types ([`runs_on_interpreter`]). A pack that recorded none of
//! them and made no counted call reads `ran-clean`, honestly: nothing of it was left unbound.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::hotspot::embed::{self, FabricLaunch, FabricStart, ListenerOutcome};
use crate::hotspot::vm::{Vm, VmConfig, VmError};

use crate::engine::{Declined, Engine, JarFile};
use crate::runtime::events::{EventFiring, GameEvent, GameListener, ListenerRun};
use crate::runtime::{self, NativeJar, StdHost};
use crate::{JarRow, LOG, LoadedJar, PackMember, State, game_hooks};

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
/// When the model session's collection point runs: `tick` (the default: once per server tick)
/// or `firing` (after every firing the engine dispatches: store-and-reopen, for measuring).
const COLLECT: &str = "DECAF_HOTSPOT_COLLECT";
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

/// When the model session's collection point runs ([`COLLECT`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Collect {
    /// Once per server tick: after `END_SERVER_TICK`'s listeners, or alone at the tick's end
    /// ([`tick_ended`]) when a firing of the tick ran listeners and none of `END_SERVER_TICK`.
    Tick,
    /// After every firing the engine dispatches.
    Firing,
}

impl Collect {
    /// What `env`'s [`COLLECT`] asks for. An unknown value is an error: the engine declines.
    fn from_env(env: Env<'_>) -> Result<Self, String> {
        match text(env, COLLECT)?.as_deref() {
            None | Some("tick" | "") => Ok(Self::Tick),
            Some("firing") => Ok(Self::Firing),
            Some(other) => Err(format!("{COLLECT}={other:?} is neither tick nor firing")),
        }
    }

    /// Whether the collection point runs right after a firing of `event`: the tick's last
    /// firing and every lifecycle firing, or every firing under [`Collect::Firing`].
    fn after(self, event: GameEvent) -> bool {
        self == Self::Firing
            || !matches!(
                event,
                GameEvent::ServerTickStart | GameEvent::LevelTickStart | GameEvent::LevelTickEnd
            )
    }
}

/// What the engine needs before it may take a pack.
struct Config {
    vm: VmConfig,
    facts: PathBuf,
    resolver: String,
    collect: Collect,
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
        let collect = Collect::from_env(env)?;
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
            collect,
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
    let pack = match supported_pack(&files) {
        Ok(pack) => pack,
        Err(reason) => return give_up(state, files, reason),
    };
    let launched = Owner::launch(
        config.vm,
        &files,
        &config.facts,
        &config.resolver,
        game_version,
    );
    let (mut owner, ready, started) = match launched {
        Ok(launched) => launched,
        Err(reason) => return give_up(state, files, format!("HotSpot did not start: {reason}")),
    };
    owner.collect = config.collect;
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
        // Still in the resolver's bootstrap, or in JVM creation: the pack's code may be running,
        // so the pack is HotSpot's and refused.
        Err(RecvTimeoutError::Timeout) => {
            owner.wedged = true;
            *owner_slot() = Some(owner);
            not_interpreted().extend(pack.members.iter().map(|m| m.file.clone()));
            let reason = format!(
                "HotSpot: {}",
                over_budget(budget, "before the JVM was ready")
            );
            for member in &pack.members {
                refuse(state, &member.file, member.id.clone(), reason.clone());
            }
            return Ok(());
        }
    }
    log::info!(
        "{LOG}: the pack ({} jar(s)) runs on HotSpot ({})",
        pack.members.len(),
        config.facts.display()
    );
    // From here the pack is HotSpot's, whatever happens: a failed start is a refused pack, never
    // a replay on the interpreter.
    not_interpreted().extend(pack.members.iter().map(|m| m.file.clone()));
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
    match start {
        Ok(start) => match loaded(&pack, &files, start, owned) {
            Ok(Ran {
                jar,
                members,
                refused,
            }) => {
                log::info!("{LOG}: {} (on HotSpot)", jar.row);
                owner.listeners = Arc::from(jar.listeners.clone());
                state.jars.push(jar);
                for member in &members {
                    log::info!(
                        "{LOG}: {} runs on HotSpot with {}",
                        member.file,
                        member.pack
                    );
                }
                state.pack_members.extend(members);
                for row in refused {
                    log::info!("{LOG}: {row} (on HotSpot)");
                    state.refused.push(row);
                }
            }
            Err(rows) => {
                for row in rows {
                    log::info!("{LOG}: {row} (on HotSpot)");
                    state.refused.push(row);
                }
            }
        },
        Err(reason) => {
            let reason = format!("HotSpot: {reason}");
            for member in &pack.members {
                refuse(state, &member.file, member.id.clone(), reason.clone());
            }
        }
    }
    *owner_slot() = Some(owner);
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

/// One jar of a pack HotSpot takes, as [`supported_pack`] read it.
struct Member {
    file: String,
    id: String,
}

/// A pack HotSpot takes: its jars, in the pack's order, and the game-class Mixin hooks they
/// declare, none of which the engine binds yet (each is counted at the start).
struct Pack {
    members: Vec<Member>,
    /// `game hook <site> not bound`, once per hook a jar registers.
    hooks: Vec<String>,
    /// Every jar's game-hook registration, as the interpreter's row reports it.
    tally: game_hooks::Tally,
}

/// The packs HotSpot takes: every jar a Fabric jar with no NeoForge entrypoint (one pack, one
/// loader), and at least one with a server-side entrypoint. Decaf's resolver and the real Fabric
/// Loader then check the pack itself, in the JVM, before any of its code ([`Owner::launch`]).
///
/// Each jar is read once here, before any Java runs: its id, and the game-class Mixins it
/// declares (`game_hooks::register`), which the start counts as not bound.
fn supported_pack(files: &[JarFile]) -> Result<Pack, String> {
    if files.is_empty() {
        return Err("the pack has no jar".into());
    }
    let mut members = Vec::with_capacity(files.len());
    let mut hooks = Vec::new();
    let mut tally = game_hooks::Tally::default();
    let mut server_side = false;
    for (file, bytes) in files {
        let jar = NativeJar::from_bytes(bytes).map_err(|e| format!("{file}: {e}"))?;
        if !jar.has_fabric_metadata() || !jar.neoforge_entrypoints.is_empty() {
            return Err(format!(
                "{file}: not a Fabric jar; HotSpot runs a pack of Fabric jars only"
            ));
        }
        server_side |= !jar.role_entrypoints(false).is_empty();
        let registered = game_hooks::register(&jar, &mut tally);
        hooks.extend(
            registered
                .hooks()
                .map(|hook| format!("game hook {hook} not bound")),
        );
        members.push(Member {
            file: file.clone(),
            id: crate::jar_id(&jar, file),
        });
    }
    if !server_side {
        return Err("no jar of the pack has a main or server entrypoint".into());
    }
    tally.unbound += std::mem::take(&mut tally.bound);
    Ok(Pack {
        members,
        hooks,
        tally,
    })
}

/// A pack whose start ran at least one entrypoint: the pack's [`LoadedJar`] (its first root
/// Fabric selected), every other jar Fabric selected, and a refused row for each one it did not.
struct Ran {
    jar: LoadedJar,
    members: Vec<PackMember>,
    refused: Vec<JarRow>,
}

/// What the owner thread hands back once the start is done.
struct Started {
    start: FabricStart,
    /// The pack's host, out of the bridge session (`embed::Session::hand_over`).
    host: StdHost,
    /// The bridge's calls so far, answered or refused.
    host_calls: u64,
}

/// A finished start as the interpreter's `run_prepared` would have left it, minus everything that
/// would run the pack's Java on the interpreter later (see the module docs): each such binding is
/// counted instead, so the verdict says the pack leaned on something Decaf did not do. The
/// listeners the engine runs itself are kept ([`run_listeners`]). The content it declares outside
/// `owned` is reported as the interpreter's path reports it.
///
/// `Err` refuses every jar of the pack: no entrypoint ran, or its listeners could not be read.
fn loaded(
    pack: &Pack,
    files: &[JarFile],
    started: Started,
    owned: &[String],
) -> Result<Ran, Vec<JarRow>> {
    let Started {
        start,
        mut host,
        host_calls,
    } = started;
    let FabricStart {
        jar,
        selected_roots,
        ran,
        failures,
        ..
    } = start;
    let selected: BTreeSet<usize> = selected_roots.iter().copied().collect();
    let primary = selected_roots.first().copied().unwrap_or(0);
    let Some(first) = pack.members.get(primary) else {
        return Err(refuse_all(pack, "the start named no jar of the pack"));
    };
    let jar = Arc::new(jar);
    let mut row = JarRow::refused(&first.file, first.id.clone(), String::new());
    row.host_calls = usize::try_from(host_calls).unwrap_or(usize::MAX);
    if ran == 0 {
        row.unknown_host_calls = host.unknown_host_call_count();
        let reason = failures.join("; ");
        let mut rows = vec![row];
        rows.extend(
            pack.members
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != primary)
                .map(|(_, member)| {
                    JarRow::refused(
                        &member.file,
                        member.id.clone(),
                        format!("its HotSpot pack ran no entrypoint: {reason}"),
                    )
                }),
        );
        rows[0].reason = Some(reason);
        return Err(rows);
    }
    // lazyparse: the root jar's classes were dropped after resolve, so this read may parse one
    // again from the jar on disk. A jar that changed since the start refuses that, counted in
    // the host, and the pack is refused: nothing it would bind is known.
    let listeners = match embed::read_jar(&mut host, |host| withhold(&jar, host, pack)) {
        Ok(listeners) => listeners,
        Err(refused) => {
            row.unknown_host_calls = host.unknown_host_call_count();
            row.reason = Some(refused.clone());
            let mut rows = vec![row];
            rows.extend(
                pack.members
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| *index != primary)
                    .map(|(_, member)| {
                        JarRow::refused(
                            &member.file,
                            member.id.clone(),
                            format!("its HotSpot pack was refused: {refused}"),
                        )
                    }),
            );
            return Err(rows);
        }
    };
    row.unknown_host_calls = host.unknown_host_call_count();
    row.verdict = runtime::verdict::verdict(ran, failures.len(), row.unknown_host_calls);
    row.reason =
        (!failures.is_empty()).then(|| format!("entrypoint(s) failed: {}", failures.join("; ")));
    row.game_hooks = pack.tally.clone();
    row.start_counting(&host);
    let mut members = Vec::new();
    let mut refused = Vec::new();
    for (index, member) in pack.members.iter().enumerate() {
        if index == primary {
            continue;
        }
        if !selected.contains(&index) {
            refused.push(JarRow::refused(
                &member.file,
                member.id.clone(),
                "the real Fabric Loader did not select it for the server; none of its code ran"
                    .into(),
            ));
            continue;
        }
        members.push(PackMember {
            file: member.file.clone(),
            id: member.id.clone(),
            pack: first.file.clone(),
            failures: declared_failures(&failures, &files[index].1),
        });
    }
    let mut loaded = LoadedJar {
        row,
        jar,
        host,
        listeners: listeners.listeners,
        orderings: listeners.phase_orderings,
        commands: Vec::new(),
        native_commands: Vec::new(),
        commands_registered: false,
        stages_ran: ran,
        failures,
        hooks: runtime::GameHookRegistrations::default(),
        hook_state: runtime::GameHookState::default(),
    };
    crate::content::note_unowned_content(&mut loaded, owned);
    Ok(Ran {
        jar: loaded,
        members,
        refused,
    })
}

/// One refused row per jar of `pack`, with `reason`.
fn refuse_all(pack: &Pack, reason: &str) -> Vec<JarRow> {
    pack.members
        .iter()
        .map(|member| JarRow::refused(&member.file, member.id.clone(), reason.to_owned()))
        .collect()
}

/// The entrypoint class a start failure names: its text is `<stage> <class>: <why>` or
/// `<class>: <why>` (`embed::start_prepared`). `None` for a failure of the bootstrap.
fn failure_class(failure: &str) -> Option<&str> {
    let (head, _) = failure.split_once(": ")?;
    let class = head.rsplit(' ').next()?;
    (class.contains('.') && !class.contains('/')).then_some(class)
}

/// The start failures whose entrypoint class the jar in `bytes` declares: a pack member's own.
fn declared_failures(failures: &[String], bytes: &[u8]) -> Vec<String> {
    failures
        .iter()
        .filter(|failure| failure_class(failure).is_some_and(|class| declares(bytes, class)))
        .cloned()
        .collect()
}

/// Whether the jar in `bytes` holds `class` (a binary name) at its top level. A class of a jar
/// nested in it is not attributed to it.
fn declares(bytes: &[u8], class: &str) -> bool {
    let entry = format!("{}.class", class.replace('.', "/"));
    zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .is_ok_and(|zip| zip.index_for_name(&entry).is_some())
}

/// Count every binding of the start the engine does not make, once each, under
/// `bridge: hotspot: ...`, and answer the listeners it does run ([`run_listeners`]): every
/// listener the start recorded is read as it lives in the JVM (`game_listeners_in_jvm`: its
/// object, whichever of the pack's jars declares its class), and those `embed::dispatched` does
/// not take are counted.
fn withhold(jar: &NativeJar, host: &mut StdHost, pack: &Pack) -> runtime::events::GameListeners {
    let mut registered = host.game_listeners_in_jvm(jar, true);
    let mut withheld: Vec<String> = Vec::new();
    registered.listeners.retain(|listener| {
        let runs = embed::dispatched(listener);
        if !runs {
            withheld.push(format!(
                "listener for {} not dispatched",
                listener.event.name()
            ));
        }
        runs
    });
    withheld.extend(pack.hooks.iter().cloned());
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
    registered
}

/// Files of jars HotSpot started this process. The JVM is process-wide, so this is too.
static NOT_INTERPRETED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn not_interpreted() -> MutexGuard<'static, BTreeSet<String>> {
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

fn owner_slot() -> MutexGuard<'static, Option<Owner>> {
    OWNER.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Stop the JVM if this process started one: close the bridge session and detach on the owner
/// thread, then `Vm::destroy` with HotSpot's deadline. Never waits longer than [`SHUTDOWN_WAIT`],
/// never kills the process, and is safe to call more than once.
pub(crate) fn shutdown() {
    let owner = owner_slot().take();
    let Some(owner) = owner else { return };
    if let Some(summary) = owner.stats.summary(owner.collect) {
        log::info!("{LOG}: {summary}");
    }
    match owner.shutdown() {
        Ok(()) => log::info!("{LOG}: HotSpot stopped"),
        // HotSpot is still shutting down on its worker (a live non-daemon thread or a stuck
        // hook), or the owner thread is still running a start or listener past its budget. The
        // game goes on; the JVM stays in the process until it exits.
        Err(error) => log::warn!("{LOG}: HotSpot did not stop cleanly: {error}"),
    }
}

/// What the engine's listener dispatch did this process, for the log at shutdown and the
/// report's measurements (docs/hotspot/mod-integration.md, "Measurements").
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DispatchStats {
    /// Firings handed to the owner thread (collection-only windows included).
    pub(crate) windows: u64,
    /// Listener calls made on the owner thread, and those of them that failed.
    pub(crate) dispatched: u64,
    pub(crate) failed: u64,
    /// Tick listeners not run because vanilla skips `tickServer`'s body that tick.
    pub(crate) skipped: u64,
    /// Listener calls not made because the pack's host was lost (see [`run_listeners`]).
    pub(crate) not_dispatched: u64,
    /// Calls counted in the pack's host during the windows.
    pub(crate) counted: u64,
    /// Collection points run.
    pub(crate) collections: u64,
    /// The game thread's wait for every window, the owner thread's time in the listeners, and
    /// its time in the collection points.
    pub(crate) round_trip: Duration,
    pub(crate) listeners: Duration,
    pub(crate) collecting: Duration,
}

impl DispatchStats {
    /// One log line, `None` when nothing was dispatched or skipped.
    fn summary(&self, collect: Collect) -> Option<String> {
        if self.windows == 0 && self.skipped == 0 && self.not_dispatched == 0 {
            return None;
        }
        let per = |total: Duration, n: u64| total.as_secs_f64() * 1e6 / n.max(1) as f64;
        Some(format!(
            "HotSpot listeners: {} window(s), {} call(s), {} failed, {} skipped as vanilla \
             skips tickServer, {} not dispatched, {} call(s) counted; {:.1} us round trip and \
             {:.1} us in the listeners per window; {} collection point(s) of {:.1} us (collect \
             per {})",
            self.windows,
            self.dispatched,
            self.failed,
            self.skipped,
            self.not_dispatched,
            self.counted,
            per(self.round_trip, self.windows),
            per(self.listeners, self.windows),
            self.collections,
            per(self.collecting, self.collections),
            match collect {
                Collect::Tick => "tick",
                Collect::Firing => "firing",
            },
        ))
    }
}

/// The dispatch measurements so far, `None` when no pack runs on HotSpot.
#[cfg(test)]
fn dispatch_stats() -> Option<DispatchStats> {
    owner_slot().as_ref().map(|owner| owner.stats)
}

/// [`dispatch_stats`] as one log line, `None` when nothing was dispatched.
pub(crate) fn dispatch_summary() -> Option<String> {
    owner_slot()
        .as_ref()
        .and_then(|owner| owner.stats.summary(owner.collect))
}

/// Whether vanilla fires `event` for this firing: a server or level tick's Fabric events fire
/// inside `MinecraftServer.tickServer`'s body (`START_SERVER_TICK` at its `tickChildren` call,
/// `END_SERVER_TICK` at its tail, the level ticks inside `tickChildren`), which
/// `IntegratedServer.tickServer` skips while the game is paused or nobody is on the player list.
/// The hook says so in `EventContext::server_ticks`; a tick firing that does not say (a client
/// level's tick) is not a server's.
fn vanilla_fires(event: GameEvent, server_ticks: Option<bool>) -> bool {
    match event {
        GameEvent::ServerTickStart
        | GameEvent::ServerTickEnd
        | GameEvent::LevelTickStart
        | GameEvent::LevelTickEnd => server_ticks == Some(true),
        _ => true,
    }
}

/// Run the pack's listeners in `slots` (indices into `loaded.listeners`, in the loaders' order)
/// for `firing`, on the JVM's owner thread, and answer each one's outcome in `slots`' order.
/// `lib.rs`'s `run_listeners_with_sounds` calls it for a jar [`runs_on_interpreter`] refuses.
///
/// The pack's host and the firing go to the owner thread and come back (what the listeners did
/// to the firing, its sounds, is in it). A tick firing vanilla would not fire runs nothing
/// ([`vanilla_fires`]). When the owner thread does not answer within [`crate::JAR_BUDGET`], or
/// ends without answering, the host is lost with it: the pack's row is refused, and this and
/// every later call of it fail, counted as not dispatched.
pub(crate) fn run_listeners(
    loaded: &mut LoadedJar,
    slots: &[usize],
    firing: &mut EventFiring,
) -> Vec<ListenerOutcome> {
    run_listeners_within(loaded, slots, firing, crate::JAR_BUDGET)
}

/// [`run_listeners`] with an injected budget, for the tests.
fn run_listeners_within(
    loaded: &mut LoadedJar,
    slots: &[usize],
    firing: &mut EventFiring,
    budget: Duration,
) -> Vec<ListenerOutcome> {
    let event = firing.event;
    let collect = {
        let mut guard = owner_slot();
        let Some(owner) = guard.as_mut() else {
            return failed_all(slots, "the pack's JVM is not running");
        };
        if let Some(lost) = &owner.lost {
            owner.stats.not_dispatched += slots.len() as u64;
            return failed_all(slots, &format!("not dispatched: {lost}"));
        }
        if !vanilla_fires(event, firing.context.server_ticks) {
            owner.stats.skipped += slots.len() as u64;
            return slots.iter().map(|_| Ok(ListenerRun::default())).collect();
        }
        owner.collect.after(event)
    };
    let mut outcomes = window(loaded, slots, firing, collect, budget);
    // Every slot gets its outcome, whatever the owner thread answered.
    outcomes.resize_with(slots.len(), || {
        Err("the JVM's owner thread answered no outcome".into())
    });
    for (slot, outcome) in slots.iter().zip(&outcomes) {
        if let Err(reason) = outcome
            && let Some(listener) = loaded.listeners.get(*slot)
        {
            log_failure_once(&loaded.row.id, event, &listener.source, reason);
        }
    }
    outcomes
}

/// The tick is over: when a firing of it ran listeners and its collection point has not run
/// yet (no listener of `END_SERVER_TICK`), run it alone, on the owner thread. `lib.rs` calls it
/// after each server tick's end for a jar [`runs_on_interpreter`] refuses.
pub(crate) fn tick_ended(loaded: &mut LoadedJar) {
    tick_ended_within(loaded, crate::JAR_BUDGET);
}

fn tick_ended_within(loaded: &mut LoadedJar, budget: Duration) {
    let pending = owner_slot()
        .as_ref()
        .is_some_and(|owner| owner.dirty && owner.lost.is_none());
    if pending {
        let mut firing = EventFiring::new(
            GameEvent::ServerTickEnd,
            Arc::default(),
            runtime::events::EventContext::default(),
        );
        window(loaded, &[], &mut firing, true, budget);
    }
}

/// One dispatch window: the host and `firing` to the owner thread, which runs `slots` and, when
/// `collect`, the collection point, and back. Updates the measurements; on a lost host, the
/// pack's row (see [`run_listeners`]).
fn window(
    loaded: &mut LoadedJar,
    slots: &[usize],
    firing: &mut EventFiring,
    collect: bool,
    budget: Duration,
) -> Vec<ListenerOutcome> {
    let Some((jobs, listeners)) = owner_slot()
        .as_ref()
        .map(|owner| (owner.jobs.clone(), Arc::clone(&owner.listeners)))
    else {
        return failed_all(slots, "the pack's JVM is not running");
    };
    let event = firing.event;
    let counted_before = loaded.host.unknown_host_call_count();
    let (reply, answer) = mpsc::channel();
    // The firing travels; what stays here is an empty one of the same event, which a lost
    // window leaves behind.
    let stay = EventFiring::new(event, Arc::clone(&firing.facade), firing.context.clone());
    let fire = Fire {
        host: std::mem::take(&mut loaded.host),
        listeners,
        slots: slots.to_vec(),
        firing: std::mem::replace(firing, stay),
        collect,
        reply,
    };
    let begun = Instant::now();
    if let Err(mpsc::SendError(job)) = jobs.send(Job::Fire(fire)) {
        if let Job::Fire(fire) = job {
            loaded.host = fire.host;
            *firing = fire.firing;
        }
        return lose(
            loaded,
            slots,
            "the JVM's owner thread is gone".into(),
            false,
        );
    }
    match answer.recv_timeout(budget) {
        Ok(fired) => {
            loaded.host = fired.host;
            *firing = fired.firing;
            loaded.row.host_calls = usize::try_from(fired.host_calls).unwrap_or(usize::MAX);
            let counted = loaded
                .host
                .unknown_host_call_count()
                .saturating_sub(counted_before);
            if let Some(owner) = owner_slot().as_mut() {
                owner.dirty = !collect && (owner.dirty || !slots.is_empty());
                let stats = &mut owner.stats;
                stats.windows += 1;
                stats.dispatched += slots.len() as u64;
                stats.failed += fired.outcomes.iter().filter(|o| o.is_err()).count() as u64;
                stats.counted += counted as u64;
                stats.round_trip += begun.elapsed();
                stats.listeners += fired.listeners;
                if collect {
                    stats.collections += 1;
                    stats.collecting += fired.collecting;
                }
            }
            fired.outcomes
        }
        Err(RecvTimeoutError::Timeout) => {
            let why = format!(
                "a {} firing exceeded its {} s budget; the pack's Java may still be running on \
                 the JVM's owner thread, which holds the pack's host",
                event.name(),
                budget.as_secs_f64()
            );
            lose(loaded, slots, why, true)
        }
        Err(RecvTimeoutError::Disconnected) => lose(
            loaded,
            slots,
            format!(
                "the JVM's owner thread ended during a {} firing, with the pack's host",
                event.name()
            ),
            false,
        ),
    }
}

/// The pack's host did not come back: refuse the pack's row with `why`, and fail every later
/// firing of it. `wedged`: the owner thread may still be running the pack's Java, so shutdown
/// does not wait for it.
fn lose(
    loaded: &mut LoadedJar,
    slots: &[usize],
    why: String,
    wedged: bool,
) -> Vec<ListenerOutcome> {
    log::error!("{LOG}: {}: HotSpot: {why}", loaded.row.id);
    loaded.row.verdict = "refused";
    loaded.row.reason = Some(format!("HotSpot: {why}"));
    if let Some(owner) = owner_slot().as_mut() {
        owner.lost = Some(why.clone());
        owner.wedged |= wedged;
        owner.stats.not_dispatched += slots.len() as u64;
    }
    failed_all(slots, &why)
}

/// `why` for every slot.
fn failed_all(slots: &[usize], why: &str) -> Vec<ListenerOutcome> {
    slots.iter().map(|_| Err(why.to_owned())).collect()
}

/// Log a listener's failure the first time it fails with this reason: a tick listener that
/// fails fails every tick, and the report counts each one (`callbacks.failed`).
fn log_failure_once(id: &str, event: GameEvent, source: &str, reason: &str) {
    static LOGGED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let key = format!("{id} {source} {reason}");
    let mut logged = LOGGED.lock().unwrap_or_else(|poison| poison.into_inner());
    if logged.len() < 4096 && logged.insert(key) {
        log::warn!(
            "{LOG}: {id}: {} listener from {source} failed (on HotSpot; logged once): {reason}",
            event.name()
        );
    }
}

/// A job for the owner thread once the start is done.
enum Job {
    Fire(Fire),
    Shutdown { reply: Sender<Result<(), String>> },
}

/// One dispatch window ([`window`]).
struct Fire {
    host: StdHost,
    listeners: Arc<[GameListener]>,
    slots: Vec<usize>,
    firing: EventFiring,
    collect: bool,
    reply: Sender<Fired>,
}

/// The owner thread's answer to a [`Fire`].
struct Fired {
    host: StdHost,
    firing: EventFiring,
    outcomes: Vec<ListenerOutcome>,
    host_calls: u64,
    listeners: Duration,
    collecting: Duration,
}

/// The owner thread's handle, the private folder the pack's jars are copied to (the JVM's class
/// loader reads them lazily for its whole life), and the pack's dispatch state.
struct Owner {
    jobs: Sender<Job>,
    thread: Option<std::thread::JoinHandle<()>>,
    folder: PathBuf,
    /// The start or a firing outlived its budget and the owner thread may still be running the
    /// pack's code. Java offers no safe way to stop a thread from outside, so the JVM is left
    /// running: shutdown does not wait for it, and the folder stays (the class loader may still
    /// read it). It costs the core that thread spins on until the process exits.
    wedged: bool,
    /// The listeners the pack's [`LoadedJar`] holds, shared with the owner thread.
    listeners: Arc<[GameListener]>,
    collect: Collect,
    /// A window ran listeners since the last collection point ([`tick_ended`]).
    dirty: bool,
    /// Why the pack's host did not come back from a window, once it did not.
    lost: Option<String>,
    stats: DispatchStats,
}

/// What the owner thread reports: `ready` once, when the JVM is up, the real Fabric Loader and
/// Decaf accepted the pack and the thread is attached (or why not); `started` once, with the
/// start.
type Ready = Receiver<Result<(), String>>;
type StartedRx = Receiver<Result<Started, String>>;

impl Owner {
    /// Copy the pack's jars to a private folder and start the owner thread on them. The thread
    /// creates the JVM, has the real Fabric Loader select the pack and prepares it, destroying
    /// the JVM again if either refuses; the caller waits on [`Ready`] and [`StartedRx`] with its
    /// deadline.
    fn launch(
        config: VmConfig,
        files: &[JarFile],
        facts: &Path,
        resolver: &str,
        game_version: Option<&str>,
    ) -> Result<(Self, Ready, StartedRx), String> {
        let folder = private_folder()?;
        let mut jars = Vec::with_capacity(files.len());
        for (index, (file, bytes)) in files.iter().enumerate() {
            // A file name from `config/horizon_java/java-mods/` never names a path here; the
            // index keeps the pack's order and two names apart.
            let jar = folder.join(format!("{index}-{}", file.replace(['/', '\\'], "_")));
            if let Err(e) = std::fs::write(&jar, bytes) {
                let _ = std::fs::remove_dir_all(&folder);
                return Err(format!("{}: {e}", jar.display()));
            }
            jars.push(jar);
        }
        let launch = Launch {
            jars,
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
            Ok(thread) => Ok((Self::new(jobs, Some(thread), folder), ready, started)),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&folder);
                Err(format!("owner thread: {e}"))
            }
        }
    }

    fn new(
        jobs: Sender<Job>,
        thread: Option<std::thread::JoinHandle<()>>,
        folder: PathBuf,
    ) -> Self {
        Self {
            jobs,
            thread,
            folder,
            wedged: false,
            listeners: Arc::from(Vec::new()),
            collect: Collect::Tick,
            dirty: false,
            lost: None,
            stats: DispatchStats::default(),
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
                "the pack's code may still be running on the JVM's owner thread past its \
                 budget; the JVM is left running until the process exits"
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
    jars: Vec<PathBuf>,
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
    started: Sender<Result<Started, String>>,
    inbox: Receiver<Job>,
) {
    let jars: Vec<String> = launch
        .jars
        .iter()
        .map(|jar| jar.display().to_string())
        .collect();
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
    // The bridge session and the attachment are closed inside `serve`, on this thread.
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
    started: &Sender<Result<Started, String>>,
    inbox: &Receiver<Job>,
) -> Result<Option<Sender<Result<(), String>>>, String> {
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    let _ = ready.send(Ok(()));
    let shutdown = {
        // SAFETY: the environment and every reference derived from it stay on this thread and
        // inside this attachment's borrow.
        let mut env = unsafe { attachment.raw_env() };
        // A panic in the start (Decaf's Rust, not the pack's Java) refuses the pack; this thread
        // goes on serving, so shutdown still destroys the JVM.
        let start = crate::caught("the HotSpot start", || {
            embed::start_prepared(&mut env, prepared, facts)
        })
        .unwrap_or_else(|panic| Err(format!("the start panicked: {panic}")));
        match start {
            Err(error) => {
                let _ = started.send(Err(error));
                wait_for_shutdown(inbox)
            }
            Ok((start, mut session)) => {
                let shutdown = dispatch(&mut env, start, &mut session, started, inbox);
                // The installation releases its global references while this thread is
                // attached, and the bridge's Java side stops.
                session.close(&mut env);
                shutdown
            }
        }
    };
    attachment.detach().map_err(|e| e.to_string())?;
    Ok(shutdown)
}

/// Serve the started pack until shutdown: hand the host to the game thread with the start, then,
/// for each [`Job::Fire`], take the host back in, run the listeners and the collection point,
/// and hand both back (`embed::Session::hand_over`: the session's lock is held while the host is
/// out). Answers the shutdown request, `None` when the job channel closed.
fn dispatch(
    env: &mut jni::JNIEnv<'_>,
    start: FabricStart,
    session: &mut embed::Session,
    started: &Sender<Result<Started, String>>,
    inbox: &Receiver<Job>,
) -> Option<Sender<Result<(), String>>> {
    /// A window's answer, sent when the host goes out again.
    type Answer = (
        Sender<Fired>,
        EventFiring,
        Vec<ListenerOutcome>,
        Duration,
        Duration,
    );
    let mut start = Some(start);
    let mut answer: Option<Answer> = None;
    loop {
        let mut shutdown = None;
        let next = session.hand_over(
            |host, host_calls, _| {
                if let Some(start) = start.take() {
                    let _ = started.send(Ok(Started {
                        start,
                        host,
                        host_calls,
                    }));
                } else if let Some((reply, firing, outcomes, listeners, collecting)) = answer.take()
                {
                    let _ = reply.send(Fired {
                        host,
                        firing,
                        outcomes,
                        host_calls,
                        listeners,
                        collecting,
                    });
                }
            },
            || match inbox.recv() {
                Ok(Job::Fire(fire)) => Some((
                    fire.host,
                    (
                        fire.listeners,
                        fire.slots,
                        fire.firing,
                        fire.collect,
                        fire.reply,
                    ),
                )),
                Ok(Job::Shutdown { reply }) => {
                    shutdown = Some(reply);
                    None
                }
                Err(_) => None,
            },
        );
        match next {
            Ok(Some((listeners, slots, mut firing, collect, reply))) => {
                let begun = Instant::now();
                let outcomes = crate::caught("the HotSpot listeners", || {
                    embed::run_listeners(
                        env,
                        slots.iter().filter_map(|&slot| listeners.get(slot)),
                        &mut firing,
                    )
                })
                .unwrap_or_else(|panic| {
                    slots
                        .iter()
                        .map(|_| Err(format!("panicked: {panic}")))
                        .collect()
                });
                let ran = begun.elapsed();
                let begun = Instant::now();
                if collect && let Err(error) = session.collection_point() {
                    log::warn!("{LOG}: HotSpot collection point: {error}");
                }
                answer = Some((reply, firing, outcomes, ran, begun.elapsed()));
            }
            Ok(None) => return shutdown,
            Err(error) => {
                // The session would not hand the host over: nothing more runs. A waiting
                // window's reply is dropped with `answer`, which the game thread sees.
                log::error!("{LOG}: HotSpot: the bridge session failed: {error}");
                if start.is_some() {
                    let _ = started.send(Err(error));
                }
                return wait_for_shutdown(inbox);
            }
        }
    }
}

/// Wait for the shutdown request, answering nothing else. `None` when the job channel closed.
fn wait_for_shutdown(inbox: &Receiver<Job>) -> Option<Sender<Result<(), String>>> {
    loop {
        match inbox.recv() {
            Ok(Job::Shutdown { reply }) => return Some(reply),
            // Its reply is dropped unanswered: the game thread sees the host lost.
            Ok(Job::Fire(_)) => {}
            Err(_) => return None,
        }
    }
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

    /// A pack of Fabric jars is taken when one of them has a server-side entrypoint; a pack with
    /// any other jar, or with no server side, is not (a skeleton took exactly one jar).
    #[test]
    fn a_pack_of_fabric_jars_with_a_server_side_entrypoint_is_taken() {
        let main = fabric_jar(r#"{"main":["probe.Main"]}"#);
        let client = fabric_jar(r#"{"client":["probe.Client"]}"#);
        let pack = supported_pack(&[("a.jar".into(), main.clone())]).unwrap();
        assert_eq!(pack.members.len(), 1);
        assert_eq!(
            (pack.members[0].file.as_str(), pack.members[0].id.as_str()),
            ("a.jar", "probe")
        );
        let two = [
            ("a.jar".into(), main.clone()),
            ("b.jar".into(), client.clone()),
        ];
        let pack = supported_pack(&two).unwrap();
        let files: Vec<_> = pack.members.iter().map(|m| m.file.as_str()).collect();
        assert_eq!(files, ["a.jar", "b.jar"]);
        assert!(pack.hooks.is_empty());
        let none: Vec<JarFile> = Vec::new();
        assert!(supported_pack(&none).err().unwrap().contains("no jar"));
        assert!(
            supported_pack(&[("c.jar".into(), client)])
                .err()
                .unwrap()
                .contains("no jar of the pack has a main or server entrypoint")
        );
        let mixed = [("a.jar".into(), main), ("d.jar".into(), empty_jar())];
        let refused = supported_pack(&mixed).err().unwrap();
        assert!(refused.contains("d.jar: not a Fabric jar"), "{refused}");
    }

    /// A start failure names its entrypoint class, and the member whose jar holds the class is
    /// told; a nested jar's class, or a failure of the bootstrap, is the pack's alone.
    #[test]
    fn a_start_failure_is_attributed_to_the_jar_declaring_its_class() {
        assert_eq!(
            failure_class("main probe.Main: java.lang.IllegalStateException: no"),
            Some("probe.Main")
        );
        assert_eq!(
            failure_class("probe.Main: adapter kotlin not supported"),
            Some("probe.Main")
        );
        assert_eq!(failure_class("Mixin selection failed: mixins.json"), None);
        assert_eq!(failure_class("bootstrap a/b/C: refused"), None);
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("probe/Main.class", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"\xCA\xFE").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        assert!(declares(&bytes, "probe.Main"));
        assert!(!declares(&bytes, "probe.Other"));
        assert!(!declares(&fabric_jar("{}"), "probe.Main"));
        // A member's row carries its own entrypoints' failures, and no other jar's or the
        // bootstrap's.
        let failures = [
            "main probe.Main: java.lang.IllegalStateException: no".to_owned(),
            "main other.Init: java.lang.IllegalStateException: also no".to_owned(),
            "bootstrap a/b/C: refused".to_owned(),
        ];
        assert_eq!(declared_failures(&failures, &bytes), [failures[0].clone()]);
        assert!(declared_failures(&failures, &fabric_jar("{}")).is_empty());
    }

    /// `DECAF_HOTSPOT_COLLECT`: once per tick by default, after every firing when asked, and an
    /// unknown value declines the engine.
    #[test]
    fn the_collection_point_runs_once_per_tick_unless_asked_per_firing() {
        let collect = |pairs: &[(&str, &str)]| {
            let env = env_of(pairs);
            Collect::from_env(&|key| env.get(key).cloned())
        };
        assert_eq!(collect(&[]), Ok(Collect::Tick));
        assert_eq!(collect(&[(COLLECT, "tick")]), Ok(Collect::Tick));
        assert_eq!(collect(&[(COLLECT, "firing")]), Ok(Collect::Firing));
        assert!(
            collect(&[(COLLECT, "never")])
                .unwrap_err()
                .contains("neither tick nor firing")
        );
        for event in [
            GameEvent::ServerTickStart,
            GameEvent::LevelTickStart,
            GameEvent::LevelTickEnd,
        ] {
            assert!(!Collect::Tick.after(event), "{event:?}");
            assert!(Collect::Firing.after(event), "{event:?}");
        }
        for event in [
            GameEvent::ServerTickEnd,
            GameEvent::ServerStarting,
            GameEvent::ServerStopped,
        ] {
            assert!(Collect::Tick.after(event), "{event:?}");
        }
    }

    /// A server or level tick's Fabric listeners run only when vanilla runs `tickServer`'s body:
    /// not on an integrated server's skipped tick, nor on a firing that does not say (a client
    /// level). The lifecycle always fires.
    #[test]
    fn tick_events_fire_only_inside_tick_server() {
        for event in [
            GameEvent::ServerTickStart,
            GameEvent::ServerTickEnd,
            GameEvent::LevelTickStart,
            GameEvent::LevelTickEnd,
        ] {
            assert!(vanilla_fires(event, Some(true)), "{event:?}");
            assert!(!vanilla_fires(event, Some(false)), "{event:?}");
            assert!(!vanilla_fires(event, None), "{event:?}");
        }
        for event in [GameEvent::ServerStarted, GameEvent::ServerStopped] {
            assert!(vanilla_fires(event, None), "{event:?}");
        }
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
        let _serial = serial();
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
        assert!(owner_slot().is_none());
        assert!(runs_on_interpreter("probe.jar"));
    }

    /// The tests that install the process's one owner ([`OWNER`]) run one at a time.
    fn serial() -> MutexGuard<'static, ()> {
        static SERIAL: Mutex<()> = Mutex::new(());
        SERIAL.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    /// An owner thread without a JVM, installed as the process's: each window it is handed is
    /// logged (`<event> <slots> collect=<bool>`), and, when `answer`, the host comes back with a
    /// counted call noted in it and every listener ran. Without `answer` it keeps the window
    /// and never replies, as a listener that never returns would.
    fn install_mock(listeners: Vec<GameListener>, answer: bool) -> Arc<Mutex<Vec<String>>> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&log);
        let thread = std::thread::spawn(move || {
            let mut kept = Vec::new();
            while let Ok(job) = inbox.recv() {
                match job {
                    Job::Fire(fire) => {
                        seen.lock().unwrap().push(format!(
                            "{} {:?} collect={}",
                            fire.firing.event.name(),
                            fire.slots,
                            fire.collect
                        ));
                        if !answer {
                            kept.push(fire);
                            continue;
                        }
                        let Fire {
                            mut host,
                            slots,
                            firing,
                            reply,
                            ..
                        } = fire;
                        host.note_unknown_game_hook("hotspot: mock window");
                        let _ = reply.send(Fired {
                            host,
                            firing,
                            outcomes: slots
                                .iter()
                                .map(|_| {
                                    Ok(ListenerRun {
                                        ran: true,
                                        stop: false,
                                    })
                                })
                                .collect(),
                            host_calls: 7,
                            listeners: Duration::from_micros(3),
                            collecting: Duration::ZERO,
                        });
                    }
                    Job::Shutdown { reply } => {
                        seen.lock().unwrap().push("shutdown".into());
                        let _ = reply.send(Ok(()));
                        break;
                    }
                }
            }
            drop(kept);
        });
        let mut owner = Owner::new(jobs, Some(thread), private_folder().unwrap());
        owner.listeners = Arc::from(listeners);
        *owner_slot() = Some(owner);
        log
    }

    /// The pack's `LoadedJar` as [`loaded`] leaves it, with `listeners`, for a file HotSpot
    /// started.
    fn pack_jar(file: &str, listeners: Vec<GameListener>) -> LoadedJar {
        let bytes = fabric_jar(r#"{"main":["probe.Main"]}"#);
        not_interpreted().insert(file.to_owned());
        let mut row = JarRow::refused(file, "probe".into(), String::new());
        row.verdict = "ran-clean";
        row.reason = None;
        LoadedJar {
            row,
            jar: Arc::new(NativeJar::from_bytes(&bytes).unwrap()),
            host: StdHost::default(),
            listeners,
            orderings: Vec::new(),
            commands: Vec::new(),
            native_commands: Vec::new(),
            commands_registered: false,
            stages_ran: 1,
            failures: Vec::new(),
            hooks: runtime::GameHookRegistrations::default(),
            hook_state: runtime::GameHookState::default(),
        }
    }

    fn listener(event: GameEvent) -> GameListener {
        GameListener::fabric_in_jvm(event, runtime::Value::Int(0)).unwrap()
    }

    fn firing(event: GameEvent, server_ticks: Option<bool>) -> EventFiring {
        EventFiring::new(
            event,
            Arc::default(),
            runtime::events::EventContext {
                server_ticks,
                ..runtime::events::EventContext::default()
            },
        )
    }

    fn counted(host: &StdHost, key: &str) -> usize {
        host.unknown_host_calls()
            .into_iter()
            .find(|(site, _)| site == key)
            .map_or(0, |(_, count)| count)
    }

    /// A firing's listeners run on the owner thread with the pack's host, which comes back with
    /// what they did to it; the tick's collection point runs once, after its last firing, or
    /// alone at its end when that firing had no listener.
    #[test]
    fn listeners_run_on_the_owner_thread_and_the_host_comes_back() {
        let _serial = serial();
        let listeners = vec![
            listener(GameEvent::LevelTickStart),
            listener(GameEvent::ServerTickEnd),
        ];
        let log = install_mock(listeners.clone(), true);
        let mut jar = pack_jar("owner-thread.jar", listeners);
        let key = "bridge: hotspot: mock window";

        let mut tick = firing(GameEvent::LevelTickStart, Some(true));
        let outcomes = run_listeners_within(&mut jar, &[0], &mut tick, Duration::from_secs(5));
        assert_eq!(
            outcomes,
            [Ok(ListenerRun {
                ran: true,
                stop: false
            })]
        );
        assert_eq!(counted(&jar.host, key), 1, "the host came back");
        assert_eq!(jar.row.host_calls, 7);
        assert_eq!(tick.event, GameEvent::LevelTickStart);
        // No listener of END_SERVER_TICK ran: the tick's collection point runs alone.
        tick_ended_within(&mut jar, Duration::from_secs(5));
        // Nothing ran since: no second one.
        tick_ended_within(&mut jar, Duration::from_secs(5));
        let mut end = firing(GameEvent::ServerTickEnd, Some(true));
        run_listeners_within(&mut jar, &[1], &mut end, Duration::from_secs(5));
        tick_ended_within(&mut jar, Duration::from_secs(5));
        assert_eq!(counted(&jar.host, key), 3);
        let stats = dispatch_stats().unwrap();
        assert_eq!((stats.windows, stats.dispatched, stats.failed), (3, 2, 0));
        assert_eq!(stats.collections, 2);
        assert_eq!(stats.counted, 3);
        shutdown();
        assert_eq!(
            *log.lock().unwrap(),
            [
                "level_tick_start [0] collect=false",
                "server_tick_end [] collect=true",
                "server_tick_end [1] collect=true",
                "shutdown",
            ]
        );
    }

    /// A tick vanilla would not run (`tickServer` skipped, or a firing that does not say) runs
    /// none of the pack's tick listeners, and nothing reaches the owner thread.
    #[test]
    fn tick_listeners_do_not_run_when_vanilla_skips_tick_server() {
        let _serial = serial();
        let listeners = vec![listener(GameEvent::ServerTickStart)];
        let log = install_mock(listeners.clone(), true);
        let mut jar = pack_jar("skipped.jar", listeners);
        for server_ticks in [Some(false), None] {
            let mut tick = firing(GameEvent::ServerTickStart, server_ticks);
            let outcomes = run_listeners_within(&mut jar, &[0], &mut tick, Duration::from_secs(5));
            assert_eq!(outcomes, [Ok(ListenerRun::default())]);
        }
        let stats = dispatch_stats().unwrap();
        assert_eq!((stats.windows, stats.skipped), (0, 2));
        let mut tick = firing(GameEvent::ServerTickStart, Some(true));
        run_listeners_within(&mut jar, &[0], &mut tick, Duration::from_secs(5));
        shutdown();
        assert_eq!(
            *log.lock().unwrap(),
            ["server_tick_start [0] collect=false", "shutdown"]
        );
    }

    /// A firing whose listeners never return refuses the pack at its budget, and the game thread
    /// gets control back; every later firing fails, counted as not dispatched, without reaching
    /// the owner thread; shutdown does not wait for it.
    #[test]
    fn a_firing_past_its_budget_refuses_the_pack() {
        let _serial = serial();
        let listeners = vec![listener(GameEvent::ServerStarted)];
        let log = install_mock(listeners.clone(), false);
        let mut jar = pack_jar("wedged.jar", listeners);
        let budget = Duration::from_millis(200);
        let begun = Instant::now();
        let mut started = firing(GameEvent::ServerStarted, None);
        let outcomes = run_listeners_within(&mut jar, &[0], &mut started, budget);
        assert!(begun.elapsed() < budget + Duration::from_secs(2));
        let reason = outcomes[0].as_ref().unwrap_err();
        assert!(reason.contains("exceeded its 0.2 s budget"), "{reason}");
        assert_eq!(jar.row.verdict, "refused");
        assert!(jar.row.reason.as_deref().unwrap().contains("budget"));
        let mut again = firing(GameEvent::ServerStarted, None);
        let outcomes = run_listeners_within(&mut jar, &[0], &mut again, budget);
        assert!(
            outcomes[0]
                .as_ref()
                .unwrap_err()
                .starts_with("not dispatched")
        );
        assert_eq!(dispatch_stats().unwrap().not_dispatched, 2);
        let begun = Instant::now();
        shutdown();
        assert!(begun.elapsed() < Duration::from_secs(1));
        assert_eq!(*log.lock().unwrap(), ["server_started [0] collect=true"]);
    }

    /// The dedicated server's `SERVER_STOPPED` listeners run on the JVM before `server_stopped`
    /// shuts it down.
    #[test]
    fn server_stopped_listeners_run_before_the_jvm_shuts_down() {
        let _serial = serial();
        let listeners = vec![listener(GameEvent::ServerStopped)];
        let log = install_mock(listeners.clone(), true);
        let java = Arc::new(crate::HorizonJava::default());
        {
            let mut state = java.state.lock().unwrap();
            state.loaded = true;
            state.jars.push(pack_jar("stopped.jar", listeners));
        }
        struct Stopped(Arc<crate::HorizonJava>);
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for Stopped {
            fn server_stopped(
                &self,
                host: &mut dyn mod_api::ServerHost,
                event: &mut mod_api::ServerStoppedEvent,
            ) {
                mod_api::Hooks::server_stopped(&*self.0, host, event);
            }
        }
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "horizon_java",
            Box::new(Stopped(Arc::clone(&java))),
        )]
        .into();
        mod_api::testing::with_mods(mods, || {
            let mut host = mod_api::testing::FakeHost::new();
            mod_api::dispatch_server_stopped(&mut host, true);
        });
        assert_eq!(
            *log.lock().unwrap(),
            ["server_stopped [0] collect=true", "shutdown"]
        );
        assert!(owner_slot().is_none());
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

        let mut interpreted = State::default();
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
        // Only the listeners the engine runs itself are kept (`embed::dispatched`).
        assert!(on_hotspot.listeners.iter().all(embed::dispatched));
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
        assert!(owner_slot().is_none());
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
        assert!(owner_slot().is_none());
    }
}

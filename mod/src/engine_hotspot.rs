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
//!   NeoForge entrypoint), one of them has an entrypoint for the selected side, the real Fabric Loader and
//!   Decaf's resolver accept the pack, any declared client version and install view fit it, and the
//!   JVM starts.
//! * **One pack, one host.** Every jar of the pack is on one mod class loader, as Fabric puts
//!   them, and the bridge's models write into one host. So the pack is one [`LoadedJar`] (the
//!   first root Fabric selected), and each other jar Fabric selected is a [`crate::PackMember`]
//!   whose report row is the pack's row under its own file and id: its verdict and counts are
//!   the pack's, and never read cleaner. A jar Fabric did not select for this side is refused.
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

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::hotspot::embed::{self, FabricLaunch, FabricStart, ListenerOutcome};
use crate::hotspot::fabric_config::{ClientVersion, FabricConfig, InstallView};
use crate::hotspot::vm::{OwnedAttachment, RawVm, Vm, VmConfig, VmError};

use crate::engine::{Declined, Engine, JarFile};
use crate::runtime::brigadier::{ArgumentKind, CommandTree, NodeKind, Requirement};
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
/// Opt-in switch (`0` default, `1` enabled): attach Sunrise's server thread directly to HotSpot
/// as a non-daemon `"Server thread"` for play-time dispatch windows instead of hopping through
/// `decaf-jvm`'s channel.
const DIRECT_ATTACH: &str = "DECAF_HOTSPOT_DIRECT_ATTACH";
/// Minimum remaining usable native stack required on the calling thread before direct-attaching
/// it to HotSpot (Step 1 stack-floor rule; matches `vm.rs`'s `-Xss4m` in debug builds and stays
/// comfortably above HotSpot's 1 MiB default `-Xss` plus JNI/Rust headroom in release builds).
/// Threads below this floor fall back transparently to `decaf-jvm`'s 32 MiB stack.
const DIRECT_ATTACH_STACK_FLOOR: usize = if cfg!(debug_assertions) {
    4 * 1024 * 1024
} else {
    1536 * 1024
};
/// The owner thread's native stack: HotSpot, JNI and the interpreter's callbacks (bootstrap
/// Mixins, config plugins) share it, as on the CLI's `decaf-jvm` worker.
const OWNER_STACK: usize = 32 * 1024 * 1024;
/// An explicit per-pack start deadline in seconds. No effect on later listener or shutdown waits.
const START_SECONDS: &str = "DECAF_HOTSPOT_START_SECONDS";
/// Only an explicit per-pack override may wait this long. Large cold starts can exceed five
/// minutes on the game thread even while entrypoints are still progressing.
const MAX_START_SECONDS: u64 = 600;
/// Opt-in: while the game waits for a pack's start, log how far it is every this many seconds.
const START_PROGRESS_SECONDS: &str = "DECAF_HOTSPOT_START_PROGRESS_SECONDS";
/// How long the game normally waits for a pack's start: the interpreter's per-jar bound for the jar's own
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

/// Keep the default for ordinary packs. Large packs can opt in to a longer, still bounded wait.
fn start_budget(env: Env<'_>, default: Duration) -> Result<Duration, String> {
    let Some(value) = text(env, START_SECONDS)? else {
        return Ok(default);
    };
    match value.parse::<u64>() {
        Ok(seconds @ 1..=MAX_START_SECONDS) => Ok(Duration::from_secs(seconds)),
        _ => Err(format!(
            "{START_SECONDS} must be a whole number of seconds from 1 to {MAX_START_SECONDS}"
        )),
    }
}

/// How often the wait for a start logs its progress, `None` (the default) for never.
fn progress_interval(env: Env<'_>) -> Result<Option<Duration>, String> {
    let Some(value) = text(env, START_PROGRESS_SECONDS)? else {
        return Ok(None);
    };
    match value.parse::<u64>() {
        Ok(seconds @ 1..=60) => Ok(Some(Duration::from_secs(seconds))),
        _ => Err(format!(
            "{START_PROGRESS_SECONDS} must be a whole number of seconds from 1 to 60"
        )),
    }
}

/// `answer.recv_timeout` until `deadline`, calling `report` each time `every` passes without an
/// answer. The deadline is the same with and without reports.
fn wait_reporting<T>(
    answer: &Receiver<T>,
    deadline: Instant,
    every: Option<Duration>,
    mut report: impl FnMut(),
) -> Result<T, RecvTimeoutError> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let wait = every.map_or(left, |every| every.min(left));
        match answer.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) if wait < left => report(),
            answered => return answered,
        }
    }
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
    /// firing and every lifecycle firing, or every firing under [`Collect::Firing`]. A firing
    /// inside the tick (a level tick, a player's use or attack, `embed::DECIDING_EVENTS`)
    /// leaves it to the tick's end ([`tick_ended`]).
    fn after(self, event: GameEvent) -> bool {
        self == Self::Firing
            || matches!(
                event,
                GameEvent::ServerStarting
                    | GameEvent::ServerStarted
                    | GameEvent::ServerStopping
                    | GameEvent::ServerStopped
                    | GameEvent::ServerTickEnd
            )
    }
}

const PRODUCTION_CLIENT: &str = "DECAF_FABRIC_PRODUCTION_CLIENT";
const CLIENT_GAME_CWD: &str = "DECAF_FABRIC_CLIENT_GAME_CWD";
const LOAD_LATE: &str = "DECAF_FABRIC_LOAD_LATE";
const CONFIG_FILES: &str = "DECAF_FABRIC_CONFIG";
const SESSION_CONFIG_FILES: &str = "DECAF_FABRIC_SESSION_CONFIG";
const SESSION_FOLDERS: &str = "DECAF_FABRIC_SESSION_FOLDERS";
/// The CLI's `--fabric-client-version-jar` and `--fabric-install-view`, one absolute path each
/// (docs/hotspot/fabric.md, "Embedded client recipe"). Unset, nothing changes.
const CLIENT_VERSION_JAR: &str = "DECAF_FABRIC_CLIENT_VERSION_JAR";
const INSTALL_VIEW: &str = "DECAF_FABRIC_INSTALL_VIEW";

/// The same explicit inputs as the CLI, without inventing dedicated-server argv for Sunrise.
/// A JSON array keeps newlines, additional equals signs and duplicate names intact for validation.
fn fabric_inputs(env: Env<'_>) -> Result<FabricConfig, String> {
    let mut config = FabricConfig::default();
    config.withheld_folders = vec![crate::server_facts::WORLDS_DIR];
    config.production_client = match text(env, PRODUCTION_CLIENT)?.as_deref() {
        None | Some("0") => false,
        Some("1") => true,
        Some("play") => {
            config.play_client = true;
            true
        }
        Some(_) => return Err(format!("{PRODUCTION_CLIENT} expects 0, 1 or play")),
    };
    config.client_game_cwd = match text(env, CLIENT_GAME_CWD)?.as_deref() {
        None | Some("0") => false,
        Some("1") if config.production_client => true,
        Some("1") => {
            return Err(format!(
                "{CLIENT_GAME_CWD} requires {PRODUCTION_CLIENT}=1 or play"
            ));
        }
        Some(_) => return Err(format!("{CLIENT_GAME_CWD} expects 0 or 1")),
    };
    config.load_late = text(env, LOAD_LATE)?;
    if let Some(raw) = text(env, CONFIG_FILES)? {
        let files: Vec<String> = serde_json::from_str(&raw)
            .map_err(|_| format!("{CONFIG_FILES} expects a JSON array of NAME=TEXT strings"))?;
        for file in files {
            config
                .add(&file)
                .map_err(|e| format!("{CONFIG_FILES}: {e}"))?;
        }
    }
    if let Some(raw) = text(env, SESSION_CONFIG_FILES)? {
        let files: Vec<String> = serde_json::from_str(&raw).map_err(|_| {
            format!("{SESSION_CONFIG_FILES} expects a JSON array of NAME=TEXT strings")
        })?;
        for file in files {
            config
                .add_session_file(&file)
                .map_err(|e| format!("{SESSION_CONFIG_FILES}: {e}"))?;
        }
    }
    if let Some(raw) = text(env, SESSION_FOLDERS)? {
        let names: Vec<String> = serde_json::from_str(&raw)
            .map_err(|_| format!("{SESSION_FOLDERS} expects a JSON array of folder names"))?;
        for name in names {
            config
                .add_session_folder(&name)
                .map_err(|e| format!("{SESSION_FOLDERS}: {e}"))?;
        }
    }
    let client = text(env, CLIENT_VERSION_JAR)?;
    let view = text(env, INSTALL_VIEW)?;
    if client.is_some() && !config.production_client {
        return Err(format!(
            "{CLIENT_VERSION_JAR} requires {PRODUCTION_CLIENT}=1 or play"
        ));
    }
    if view.is_some() && client.is_none() {
        return Err(format!("{INSTALL_VIEW} requires {CLIENT_VERSION_JAR}"));
    }
    if let Some(path) = client {
        let input = ClientVersion::read(&path).map_err(|e| format!("{CLIENT_VERSION_JAR}: {e}"))?;
        config.client_version = Some(input);
    }
    if let Some(path) = view {
        let input = InstallView::read(&path).map_err(|e| format!("{INSTALL_VIEW}: {e}"))?;
        config.install_view = Some(input);
    }
    config
        .check_session_folders()
        .map_err(|e| format!("{SESSION_FOLDERS}: {e}"))?;
    Ok(config)
}

/// The file names of the pack's private copies, in the pack's order. A file name from
/// `config/horizon_java/java-mods/` never names a path here; the index keeps the pack's order and
/// two names apart. An install view is compared with the launch by file name, so with one each
/// copy keeps the name its jar has in the pack.
fn copy_names(files: &[JarFile], install_view: bool) -> Result<Vec<String>, String> {
    let mut seen = BTreeSet::new();
    files
        .iter()
        .enumerate()
        .map(|(index, (file, _))| {
            if !install_view {
                return Ok(format!("{index}-{}", file.replace(['/', '\\'], "_")));
            }
            if Path::new(file).file_name() != Some(OsStr::new(file))
                || file.contains('\\')
                || !seen.insert(file)
            {
                return Err(format!(
                    "{INSTALL_VIEW} needs a plain file name of its own for each jar: {file:?}"
                ));
            }
            Ok(file.clone())
        })
        .collect()
}

/// What the engine needs before it may take a pack.
struct Config {
    fabric: FabricConfig,
    vm: VmConfig,
    facts: PathBuf,
    resolver: String,
    collect: Collect,
    direct_attach: bool,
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
        let direct_attach = match text(env, DIRECT_ATTACH)?.as_deref() {
            None | Some("0") => false,
            Some("1") => true,
            Some(_) => return Err(format!("{DIRECT_ATTACH} expects 0 or 1")),
        };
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
            fabric: fabric_inputs(env)?,
            vm,
            facts,
            resolver,
            collect,
            direct_attach,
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
    let began = Instant::now();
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
    // Under `hotspot` the refused pack stays HotSpot's: the client pass does not run it on the
    // interpreter either. Under `auto` a reservation ([`reserve`]) is given back with it.
    let give_up = |state: &mut State, files: Vec<JarFile>, reason: String| match mode {
        Mode::Required => {
            not_interpreted().extend(files.iter().map(|(file, _)| file.clone()));
            refuse_pack(state, files, &reason);
            Ok(())
        }
        _ => {
            release(&files);
            Err(Declined { files, reason })
        }
    };
    let budget = match start_budget(env, budget) {
        Ok(duration) => duration,
        Err(reason) => return give_up(state, files, reason),
    };
    let deadline = began + budget;
    // Only a diagnostic: a bad value turns it off and leaves the pack alone.
    let every = progress_interval(env).unwrap_or_else(|reason| {
        log::warn!("{LOG}: no start progress: {reason}");
        None
    });
    let config = match Config::discover_in(env) {
        Ok(config) => config,
        Err(reason) => return give_up(state, files, reason),
    };
    let pack = match supported_pack(&files, config.fabric.production_client) {
        Ok(pack) => pack,
        Err(reason) => return give_up(state, files, reason),
    };
    if let Err(reason) = reserve(&files) {
        return give_up(state, files, reason);
    }
    let launched = Owner::launch(
        config.vm,
        config.fabric,
        &files,
        &config.facts,
        &config.resolver,
        game_version,
        deadline,
        config.direct_attach,
    );
    let (mut owner, ready, started) = match launched {
        Ok(launched) => launched,
        Err(reason) => return give_up(state, files, format!("HotSpot did not start: {reason}")),
    };
    owner.collect = config.collect;
    // Logged from this thread, which only waits: a slot that hangs is still reported.
    let progress = owner.progress.clone();
    let report = || {
        log::info!(
            "{LOG}: HotSpot start in progress: {} elapsed={}s (completed counts failed and \
             refused entrypoints too)",
            progress.point(),
            began.elapsed().as_secs()
        );
    };
    match wait_reporting(&ready, deadline, every, report) {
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
    let start = match wait_reporting(&started, deadline, every, report) {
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
        Ok(mut start) => {
            owner.direct = start.direct.take();
            match loaded(&pack, &files, start, owned) {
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
            }
        }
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
    /// `game hook <site> not bound`, once per hook the jar registers, and its registration
    /// tally. Counted only for roots selected by Fabric Loader on this side.
    /// A client-only root runs nothing on a server (H10 in-game review m2).
    hooks: Vec<String>,
    tally: game_hooks::Tally,
}

/// A pack HotSpot takes: its jars, in the pack's order, with the game-class Mixin hooks each
/// declares, none of which the engine binds yet (each selected jar's are counted at the start).
struct Pack {
    client: bool,
    members: Vec<Member>,
}

impl Pack {
    /// The game hooks of the members at `selected` (indices into `members`), and their
    /// registrations as the interpreter's row reports them: every callback unbound.
    fn hooks_of(&self, selected: &BTreeSet<usize>) -> (Vec<String>, game_hooks::Tally) {
        let mut hooks = Vec::new();
        let mut tally = game_hooks::Tally::default();
        for (_, member) in self
            .members
            .iter()
            .enumerate()
            .filter(|(index, _)| selected.contains(index))
        {
            hooks.extend(member.hooks.iter().cloned());
            let one = &member.tally;
            tally.unbound += one.bound + one.unbound;
            tally.refused += one.refused;
            for (failure, count) in &one.failures {
                *tally.failures.entry(failure.clone()).or_default() += count;
            }
        }
        (hooks, tally)
    }
}

/// The packs HotSpot takes: every jar a Fabric jar (one pack, one loader), and at least one with
/// an entrypoint for the requested side. A jar is a Fabric jar when it has a `fabric.mod.json`: a jar built
/// for several loaders (FallingTree: `fabric.mod.json` beside `neoforge.mods.toml` and `@Mod`
/// classes) is one too, as on a real Fabric launch, where Fabric Loader reads only
/// `fabric.mod.json` and never runs the NeoForge side (H10 in-game round 2: the smoke run's
/// 188-mod pack was refused whole for it). Decaf's resolver and the real Fabric
/// Loader then check the pack itself, in the JVM, before any of its code ([`Owner::launch`]).
///
/// Each jar is read once here, before any Java runs: its id, and the game-class Mixins it
/// declares (`game_hooks::register`), which the start counts as not bound. A dual-loader jar is
/// read as Fabric reads it (`fabric_view`, H10 in-game r4 B5): the Mixins its NeoForge or Forge
/// metadata names never run on a Fabric launch, so they are no game hook of the pack.
fn supported_pack(files: &[JarFile], client: bool) -> Result<Pack, String> {
    if files.is_empty() {
        return Err("the pack has no jar".into());
    }
    let mut members = Vec::with_capacity(files.len());
    let mut has_entrypoint = false;
    for (file, bytes) in files {
        let view = crate::hotspot::fabric_view::fabric_view(bytes);
        let read = match &view {
            Ok(Some(view)) => view.as_slice(),
            _ => bytes,
        };
        let jar = NativeJar::from_bytes(read).map_err(|e| format!("{file}: {e}"))?;
        // A jar the view could not read is refused (after the parse's own error, if any).
        view.map_err(|e| format!("{file}: {e}"))?;
        if !jar.has_fabric_metadata() {
            return Err(format!(
                "{file}: not a Fabric jar; HotSpot runs a pack of Fabric jars only"
            ));
        }
        has_entrypoint |= !jar.role_entrypoints(client).is_empty();
        let mut tally = game_hooks::Tally::default();
        let registered = game_hooks::register(&jar, &mut tally);
        members.push(Member {
            file: file.clone(),
            id: crate::jar_id(&jar, file),
            hooks: registered
                .hooks()
                .map(|hook| format!("game hook {hook} not bound"))
                .collect(),
            tally,
        });
    }
    if !has_entrypoint {
        let side = if client { "client" } else { "server" };
        return Err(format!(
            "no jar of the pack has a main or {side} entrypoint"
        ));
    }
    Ok(Pack { client, members })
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
    reviewed_roofs: bool,
    start: FabricStart,
    /// The pack's host, out of the bridge session (`embed::Session::hand_over`).
    host: StdHost,
    /// The bridge's calls so far, answered or refused.
    host_calls: u64,
    /// Shared direct-attach play handle when `DECAF_HOTSPOT_DIRECT_ATTACH=1`.
    direct: Option<Arc<DirectHub>>,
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
        reviewed_roofs,
        start,
        mut host,
        host_calls,
        direct: _,
    } = started;
    let FabricStart {
        jar,
        selected_roots,
        ran,
        failures,
        causes,
        ..
    } = start;
    // H10 in-game round 2: what each start failure traces to, once per start.
    if !causes.is_empty() {
        let mut by_cause = BTreeMap::<&str, usize>::new();
        for cause in &causes {
            *by_cause.entry(cause.key()).or_default() += 1;
        }
        log::info!(
            "{LOG}: HotSpot start: {ran} entrypoint(s) ran, {} failed, by cause {by_cause:?}",
            failures.len()
        );
        for (failure, cause) in failures.iter().zip(&causes) {
            if matches!(cause, embed::FailureCause::Untraced { .. }) {
                log::info!("{LOG}: HotSpot start failure, {}: {failure}", cause.key());
            }
        }
    }
    let mut selected: BTreeSet<usize> = selected_roots.iter().copied().collect();
    let primary = selected_roots.first().copied().unwrap_or(0);
    selected.insert(primary);
    let (hooks, tally) = pack.hooks_of(&selected);
    let Some(first) = pack.members.get(primary) else {
        return Err(refuse_all(pack, "the start named no jar of the pack"));
    };
    let jar = Arc::new(jar);
    let mut row = JarRow::refused(&first.file, first.id.clone(), String::new());
    row.filtered_game_mixins = Some(Arc::new(start.filtered_game_mixins));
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
    let (listeners, omissions) =
        match embed::read_jar(&mut host, |host| withhold(&jar, host, &hooks, pack.client)) {
            Ok(listeners) => listeners,
            Err(refused) => {
                row.unknown_host_calls = host.unknown_host_call_count();
                row.reason = Some(refused.clone());
                let mut rows = vec![row];
                rows.extend(refuse_others(pack, primary, &refused));
                return Err(rows);
            }
        };
    row.listener_omissions = Some(Arc::new(omissions));
    // The block each registered `BlockItem` places. It reads the items' classes, as the listeners
    // above were read; those it cannot name are counted before the row's verdict. The blocks'
    // classes are read with them: [`withhold`] counted every block as unbound, and the row
    // names the Java that leaves out.
    match embed::read_jar(&mut host, |host| {
        jar.link_block_items(host);
        jar.undelivered_block_code(host)
    }) {
        Ok(code) => {
            if !code.is_empty() {
                log::warn!(
                    "{LOG}: HotSpot: {} declared block(s) have Java of their own that does not \
                     run; they behave as their templates (content.java_not_run in the report)",
                    code.iter().map(|class| class.blocks.len()).sum::<usize>()
                );
            }
            row.block_code_not_run = Some(code);
        }
        Err(refused) => {
            row.unknown_host_calls = host.unknown_host_call_count();
            row.reason = Some(refused.clone());
            let mut rows = vec![row];
            rows.extend(refuse_others(pack, primary, &refused));
            return Err(rows);
        }
    }
    row.unknown_host_calls = host.unknown_host_call_count();
    row.client_tasks = ClientTasks::queued(host.pending_client_tasks());
    // A task that has not run leaves the start hollow until it has ([`client_tick`]).
    let waiting = row.client_tasks.as_ref().map_or(0, |tasks| tasks.pending);
    row.verdict = runtime::verdict::verdict(ran, failures.len(), row.unknown_host_calls + waiting);
    row.reason =
        (!failures.is_empty()).then(|| format!("entrypoint(s) failed: {}", failures.join("; ")));
    row.game_hooks = tally;
    row.placement = crate::placement::select(
        selected.iter().filter_map(|&index| {
            let (member, (file, bytes)) = (pack.members.get(index)?, files.get(index)?);
            Some(crate::placement::Member {
                id: &member.id,
                file,
                bytes,
            })
        }),
        host.registrations(),
    );
    if let Some(placement) = &mut row.placement {
        placement.confirm_loaded(reviewed_roofs, &host);
    }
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
                format!(
                    "the real Fabric Loader did not select it for the {}; none of its code ran",
                    if pack.client { "client" } else { "server" }
                ),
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

/// One refused row per jar of `pack` but its `primary`, whose own row carries `refused`.
fn refuse_others(pack: &Pack, primary: usize, refused: &str) -> Vec<JarRow> {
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
        })
        .collect()
}

/// One refused row per jar of `pack`, with `reason`.
fn refuse_all(pack: &Pack, reason: &str) -> Vec<JarRow> {
    pack.members
        .iter()
        .map(|member| JarRow::refused(&member.file, member.id.clone(), reason.to_owned()))
        .collect()
}

/// Extract the declaring class of an entrypoint or a named launch hook.
/// Pack-wide failures without a class have no individual owner.
fn failure_class(failure: &str) -> Option<&str> {
    let (head, _) = failure.split_once(": ")?;
    let site = head.rsplit(' ').next()?;
    let class = if head.starts_with("bootstrap ") || head.starts_with("launch main ") {
        site.split_once('#')?.0
    } else {
        site
    };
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
fn withhold(
    jar: &NativeJar,
    host: &mut StdHost,
    hooks: &[String],
    client: bool,
) -> (runtime::events::GameListeners, serde_json::Value) {
    // Client entrypoints may register client events. They are not fired by
    // the embedded dispatcher, so retain them for the withholding count.
    let mut registered = host.game_listeners_in_jvm(jar, !client);
    let mut withheld: Vec<String> = Vec::new();
    let omissions = filter_listeners(&mut registered, &mut withheld);
    withheld.extend(hooks.iter().cloned());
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
    // wave-1220 P2: a mod's write to `Blocks.FIRE`'s Fabric flammable registry is answered
    // exactly (`fabric_flammable.rs`), but only Fabric's `FireBlockMixin` hooks would read it,
    // when fire spreads, and Sunrise runs fire without them. Sealing counts each entry held now
    // once, and (integration 1220a, review P2-1) every write a later listener window makes on
    // this same host, since the session outlives the start.
    host.seal_fabric_flammable();
    (registered, omissions)
}

/// Keep field names separate from the counted keys. Several Fabric fields can supply one
/// event, and registration counts cannot tell us how often a player joined or left.
fn filter_listeners(
    registered: &mut runtime::events::GameListeners,
    withheld: &mut Vec<String>,
) -> serde_json::Value {
    let mut skipped = BTreeMap::<(String, String), usize>::new();
    registered.listeners.retain(|listener| {
        let runs = embed::dispatched(listener);
        if !runs {
            *skipped
                .entry((listener.event.name().to_owned(), listener.source.clone()))
                .or_default() += 1;
            withheld.push(format!(
                "listener for {} not dispatched",
                listener.event.name()
            ));
        }
        runs
    });
    serde_json::json!({
        "withheld": skipped.into_iter().map(|((event, source), registrations)| {
            serde_json::json!({"event": event, "source": source, "registrations": registrations})
        }).collect::<Vec<_>>(),
        // The runtime keeps the first 64 distinct unsupported sources. They never
        // reached the dispatch filter, so do not charge another withheld call here.
        "unsupported_by_source": registered.unsupported,
    })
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

/// Files the client pass ran on the interpreter this process ([`client_claim`]). Locked only
/// while [`NOT_INTERPRETED`] is held, so a claim and a HotSpot start never cross.
static CLIENT_INTERPRETED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// The client pass asks to run `file` on the interpreter (H10 in-game review M1): refused for a
/// jar HotSpot holds, started or starting; otherwise claimed, and a HotSpot start that would
/// take it declines ([`reserve`]).
pub(crate) fn client_claim(file: &str) -> bool {
    client_claim_in(file, &|key| std::env::var_os(key))
}

/// [`client_claim`] over an injected environment, for the tests.
///
/// Under `DECAF_ENGINE=hotspot` (H10 in-game r4 M3) every jar of the pack is HotSpot's, started
/// or refused ([`start_within`]'s `give_up` keeps a refused pack off the interpreter too), so the
/// client pass refuses it whenever it runs: before the server's start as well as after. Without
/// this, a client pass that ran first (a client-first hook order) claimed the jar, ran its
/// `main` and `client` entrypoints on the interpreter, and the HotSpot start then refused the
/// whole pack ([`reserve`]). Nothing is claimed, so that start still takes the pack. An unknown
/// `DECAF_ENGINE` value makes the server's start decline to the interpreter, so here too it is
/// not `hotspot`.
fn client_claim_in(file: &str, env: Env<'_>) -> bool {
    let hotspot = not_interpreted();
    if hotspot.contains(file) || mode_in(env) == Ok(Mode::Required) {
        return false;
    }
    CLIENT_INTERPRETED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(file.to_owned());
    true
}

/// Reserve the pack's files for HotSpot before any of its Java runs, unless the client pass
/// already ran one of them on the interpreter: then `Err` names it, and the pack is the
/// interpreter's (or refused, under `DECAF_ENGINE=hotspot`). A reservation a start gives back
/// is released with [`release`].
fn reserve(files: &[JarFile]) -> Result<(), String> {
    let mut hotspot = not_interpreted();
    let client = CLIENT_INTERPRETED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some((file, _)) = files.iter().find(|(file, _)| client.contains(file)) {
        return Err(format!(
            "the client pass already ran {file} on the interpreter; one pack never runs on two \
             engines"
        ));
    }
    hotspot.extend(files.iter().map(|(file, _)| file.clone()));
    Ok(())
}

/// Give back what [`reserve`] took, for a pack that goes to the interpreter.
fn release(files: &[JarFile]) {
    let mut hotspot = not_interpreted();
    for (file, _) in files {
        hotspot.remove(file);
    }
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
    // Detach the calling thread first if it is directly attached so `DestroyJavaVM` never waits
    // on a live non-daemon server thread.
    detach_current_direct_thread();
    // A tree no `commands` call took is this session's: dropped with it (H10 in-game r4
    // review M1).
    walked().take();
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
    /// Level tick listener calls Fabric would have made for a level Sunrise left idle that
    /// tick ([`tick_ended`]), each counted in the pack's host.
    pub(crate) idle_levels: u64,
    /// Calls counted in the pack's host during the windows.
    pub(crate) counted: u64,
    /// Collection points run.
    pub(crate) collections: u64,
    /// The game thread's wait for every window, the owner thread's time in the listeners, and
    /// its time in the collection points.
    pub(crate) round_trip: Duration,
    pub(crate) listeners: Duration,
    pub(crate) collecting: Duration,
    /// The rest of every window, by leg ([`Legs`]), and the hop back to the game thread.
    pub(crate) queued: Duration,
    pub(crate) before: Duration,
    pub(crate) handing_back: Duration,
    pub(crate) returning: Duration,
}

impl DispatchStats {
    /// One log line, `None` when nothing was dispatched or skipped.
    fn summary(&self, collect: Collect) -> Option<String> {
        if self.windows == 0
            && self.skipped == 0
            && self.not_dispatched == 0
            && self.idle_levels == 0
        {
            return None;
        }
        let per = |total: Duration, n: u64| total.as_secs_f64() * 1e6 / n.max(1) as f64;
        Some(format!(
            "HotSpot listeners: {} window(s), {} call(s), {} failed, {} skipped as vanilla \
             skips tickServer, {} not dispatched, {} not run for levels Sunrise left idle, {} \
             call(s) counted; {:.1} us round trip and \
             {:.1} us in the listeners per window; {} collection point(s) of {:.1} us (collect \
             per {}); the rest of a window: {:.1} us queued, {:.1} us before the listeners, \
             {:.1} us handing back, {:.1} us returning, {:.1} us on the game thread",
            self.windows,
            self.dispatched,
            self.failed,
            self.skipped,
            self.not_dispatched,
            self.idle_levels,
            self.counted,
            per(self.round_trip, self.windows),
            per(self.listeners, self.windows),
            self.collections,
            per(self.collecting, self.collections),
            match collect {
                Collect::Tick => "tick",
                Collect::Firing => "firing",
            },
            per(self.queued, self.windows),
            per(self.before, self.windows),
            per(self.handing_back, self.windows),
            per(self.returning, self.windows),
            per(self.game_thread(), self.windows),
        ))
    }

    /// The round trips' time none of the measured legs account for: the game thread's own work
    /// inside the window (taking the host back, reading its counts).
    fn game_thread(&self) -> Duration {
        self.round_trip.saturating_sub(
            self.listeners
                + self.collecting
                + self.queued
                + self.before
                + self.handing_back
                + self.returning,
        )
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
        // A firing vanilla would not fire runs nothing whatever became of the JVM: it is no
        // listener the pack lost (review m3).
        if !vanilla_fires(event, firing.context.server_ticks) {
            if let Some(owner) = guard.as_mut() {
                owner.stats.skipped += slots.len() as u64;
            }
            return slots.iter().map(|_| Ok(ListenerRun::default())).collect();
        }
        let Some(owner) = guard.as_mut() else {
            drop(guard);
            return stopped(loaded, slots, event);
        };
        if matches!(event, GameEvent::LevelTickStart | GameEvent::LevelTickEnd)
            && let Some(level) = &firing.context.level
        {
            owner.ticked_levels.insert((event, level.clone()));
        }
        if let Some(lost) = owner.lost.clone().or_else(|| owner.blocked.clone()) {
            owner.stats.not_dispatched += slots.len() as u64;
            drop(guard);
            count_not_dispatched(loaded, event, slots.len(), LOST);
            return failed_all(slots, &format!("not dispatched: {lost}"));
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
///
/// `facade` is the tick's own (`lib.rs`'s, the server's kind with it): the window runs no
/// listener, but it is a firing of this server's tick, never one of a made-up server (H10
/// in-game r4 review B2: `EventFacade::default()` named an integrated server on a dedicated
/// one).
pub(crate) fn tick_ended(
    loaded: &mut LoadedJar,
    levels: Option<&[String]>,
    facade: &Arc<runtime::events::EventFacade>,
) {
    tick_ended_within(loaded, levels, facade, crate::JAR_BUDGET);
}

fn tick_ended_within(
    loaded: &mut LoadedJar,
    levels: Option<&[String]>,
    facade: &Arc<runtime::events::EventFacade>,
    budget: Duration,
) {
    count_idle_levels(loaded, levels);
    let pending = owner_slot()
        .as_ref()
        .is_some_and(|owner| owner.dirty && owner.lost.is_none());
    if pending {
        let mut firing = EventFiring::new(
            GameEvent::ServerTickEnd,
            Arc::clone(facade),
            runtime::events::EventContext::default(),
        );
        window(loaded, &[], &mut firing, true, budget);
    }
}

/// Release the integrated world's handles and command roots on its owner thread once all
/// STOPPED batches and java_server_stopped have returned. Even a pack without listeners
/// gets this explicit final window. A dedicated server shuts down its whole session.
pub(crate) fn server_stopped(loaded: &mut LoadedJar, dedicated: bool) {
    server_stopped_within(loaded, dedicated, crate::JAR_BUDGET);
}

fn server_stopped_within(loaded: &mut LoadedJar, dedicated: bool, budget: Duration) {
    if dedicated {
        detach_current_direct_thread();
        return;
    }
    // r5 re-review B3: a tree the stopped world's registration read and no `commands` call
    // took is that world's, never the next one's (the owner thread's `SERVER_STOPPED` window
    // forgets the dispatcher it came from: `embed::server_boundary`).
    walked().take();
    let live = owner_slot()
        .as_ref()
        .is_some_and(|owner| owner.lost.is_none());
    if live {
        boundary_within(loaded, embed::ServerBoundary::EndIntegrated, budget);
    }
    detach_current_direct_thread();
}

pub(crate) fn server_boundary(loaded: &mut LoadedJar, edge: embed::ServerBoundary) {
    boundary_within(loaded, edge, crate::JAR_BUDGET);
}

fn boundary_within(loaded: &mut LoadedJar, edge: embed::ServerBoundary, budget: Duration) {
    let event = match &edge {
        embed::ServerBoundary::Start { .. } | embed::ServerBoundary::Levels(_) => {
            GameEvent::ServerStarting
        }
        embed::ServerBoundary::PlayerLeft(_) => GameEvent::PlayerLeave,
        embed::ServerBoundary::PlayerCloned { .. } => GameEvent::PlayerCopy,
        _ => GameEvent::ServerStopped,
    };
    let mut firing = EventFiring::new(
        event,
        Arc::default(),
        runtime::events::EventContext::default(),
    );
    let before = loaded.host.unknown_host_call_count();
    let available = owner_slot()
        .as_ref()
        .is_some_and(|owner| owner.lost.is_none());
    if available {
        window_kind(
            loaded,
            &[],
            &mut firing,
            false,
            budget,
            Some(edge),
            None,
            None,
        );
    }
    let mut owner = owner_slot();
    let error = match owner.as_mut() {
        Some(o) => o.lost.clone().or_else(|| o.boundary_error.take()),
        None => Some("the JVM's owner is unavailable at a server boundary".to_string()),
    };
    if let Some(error) = error {
        if let Some(o) = owner.as_mut() {
            o.blocked = Some(error.clone());
        }
        loaded.row.verdict = "refused";
        loaded.row.reason = Some(format!("HotSpot: {error}"));
        log::error!("{LOG}: HotSpot server boundary: {error}");
        if loaded.host.unknown_host_call_count() == before {
            loaded
                .host
                .note_unknown_game_hook("hotspot: server boundary failed");
        }
    }
}

/// Count the level tick listener calls Fabric would have made this tick but Sunrise gave no
/// hook for. Vanilla's `tickChildren` ticks every level of the server, and Fabric fires
/// `START_WORLD_TICK` and `END_WORLD_TICK` around each. Sunrise ticks only the levels with a
/// player, forced chunks, a portal arrival and the like (`select_tick_levels`, at the SDK pin
/// 814d486), and runs the rest as idle levels, without the level tick hooks. A Sunrise
/// departure Decaf can't fix (Sunrise PRs are paused), so it's counted: for each server level
/// (`levels`, the list `getAllLevels()` answers) whose event didn't fire, one
/// `listener for <event> not dispatched: Sunrise left the level <id> idle` per pack listener
/// of that event. `levels` is `None` for a tick vanilla doesn't run the body of, where nothing
/// would have fired. The record of the levels that ticked starts over either way.
fn count_idle_levels(loaded: &mut LoadedJar, levels: Option<&[String]>) {
    let Some(ticked) = owner_slot()
        .as_mut()
        .map(|owner| std::mem::take(&mut owner.ticked_levels))
    else {
        return;
    };
    let Some(levels) = levels else { return };
    let mut missed = 0;
    for event in [GameEvent::LevelTickStart, GameEvent::LevelTickEnd] {
        let listeners = loaded
            .listeners
            .iter()
            .filter(|listener| listener.event == event)
            .count();
        if listeners == 0 {
            continue;
        }
        for level in levels {
            if !ticked.contains(&(event, level.clone())) {
                count_not_dispatched(
                    loaded,
                    event,
                    listeners,
                    &format!("{IDLE_LEVEL} {level} idle"),
                );
                missed += listeners as u64;
            }
        }
    }
    if let Some(owner) = owner_slot().as_mut() {
        owner.stats.idle_levels += missed;
    }
}

/// What the pack's entrypoints handed to `Minecraft.submit`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClientTasks {
    /// The tasks waiting when the start ended.
    pub(crate) queued: usize,
    /// The tasks that ran to their end and those that failed, with any a task submitted itself.
    pub(crate) ran: usize,
    pub(crate) failed: usize,
    /// The tasks still waiting.
    pub(crate) pending: usize,
    /// The tasks a lost window held: whether they ran is not known.
    pub(crate) lost: usize,
    failures: Vec<String>,
}

/// Whether some pack's tasks wait for the first client tick.
static CLIENT_TASKS: AtomicBool = AtomicBool::new(false);

impl ClientTasks {
    /// The start left `queued` tasks: the next client tick is to run them. `None` for none.
    fn queued(queued: usize) -> Option<Self> {
        (queued > 0).then(|| {
            CLIENT_TASKS.store(true, Ordering::Release);
            Self {
                queued,
                pending: queued,
                ..Self::default()
            }
        })
    }

    pub(crate) fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "queued": self.queued,
            "ran": self.ran,
            "failed": self.failed,
            "pending": self.pending,
            "outcome_unknown": self.lost,
            "failures": self.failures,
        })
    }
}

pub(crate) fn client_tasks_waiting() -> bool {
    CLIENT_TASKS.load(Ordering::Acquire)
}

/// The first client tick is here: no later one drains again.
pub(crate) fn client_tick_begins() {
    CLIENT_TASKS.store(false, Ordering::Release);
}

/// Run the pack's submitted client tasks on its owner thread, in a window of their own, while
/// the client's tick waits. The row's verdict stops counting them only once none waits.
pub(crate) fn client_tick(loaded: &mut LoadedJar) {
    client_tick_within(loaded, crate::JAR_BUDGET);
}

fn client_tick_within(loaded: &mut LoadedJar, budget: Duration) {
    let live = || {
        owner_slot()
            .as_ref()
            .is_some_and(|owner| owner.lost.is_none() && owner.blocked.is_none())
    };
    let Some(mut tasks) = loaded.row.client_tasks.take_if(|tasks| tasks.pending > 0) else {
        return;
    };
    if !live() {
        log::warn!(
            "{LOG}: {}: HotSpot: {} Minecraft.submit task(s) not run: the pack's JVM is not \
             serving",
            loaded.row.id,
            tasks.pending
        );
        loaded.row.client_tasks = Some(tasks);
        return;
    }
    let mut firing = EventFiring::new(
        GameEvent::ClientTickStart,
        Arc::default(),
        runtime::events::EventContext::default(),
    );
    let outcomes = window(loaded, &[], &mut firing, false, budget);
    if live() {
        let expected = tasks.pending;
        tasks.pending = loaded.host.pending_client_tasks();
        tasks.lost += expected.saturating_sub(tasks.pending + outcomes.len());
        for outcome in outcomes {
            match outcome {
                Ok(run) if run.ran => tasks.ran += 1,
                Ok(_) => tasks.lost += 1,
                Err(why) => {
                    log::warn!(
                        "{LOG}: {}: HotSpot: a Minecraft.submit task failed: {why}",
                        loaded.row.id
                    );
                    tasks.failed += 1;
                    tasks.failures.push(why);
                }
            }
        }
        if loaded.row.verdict != "refused" {
            loaded.row.verdict = runtime::verdict::verdict(
                loaded.stages_ran,
                loaded.failures.len() + tasks.failed,
                loaded.row.unknown_host_calls + tasks.pending + tasks.lost,
            );
        }
        log::info!(
            "{LOG}: {}: HotSpot: first client tick: {} Minecraft.submit task(s) ran, {} failed, \
             {} still waiting",
            loaded.row.id,
            tasks.ran,
            tasks.failed,
            tasks.pending
        );
    } else {
        // The host went with the window ([`lose`] refused the row), and the empty one left here
        // knows nothing of the queue.
        tasks.lost = std::mem::take(&mut tasks.pending);
    }
    loaded.row.client_tasks = Some(tasks);
    crate::log_stdout(&loaded.row.id, &mut loaded.host);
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
    window_kind(loaded, slots, firing, collect, budget, None, None, None)
}

fn window_kind(
    loaded: &mut LoadedJar,
    slots: &[usize],
    firing: &mut EventFiring,
    collect: bool,
    budget: Duration,
    boundary: Option<embed::ServerBoundary>,
    command: Option<Box<command_dispatch::CommandJob>>,
    placement: Option<Box<placement::PlacementJob>>,
) -> Vec<ListenerOutcome> {
    let event = firing.event;
    let counted_before = loaded.host.unknown_host_call_count();
    let Some((jobs, listeners, direct)) = owner_slot().as_mut().map(|owner| {
        if owner
            .kept
            .as_ref()
            .is_none_or(|(total, _)| *total != counted_before)
        {
            owner.kept = Some((counted_before, loaded.host.unknown_calls_mark()));
        }
        (
            owner.jobs.clone(),
            Arc::clone(&owner.listeners),
            owner.direct.clone(),
        )
    }) else {
        // The JVM shut down between the caller's check and this window.
        return stopped(loaded, slots, event);
    };
    let is_client_tasks = event == GameEvent::ClientTickStart
        && slots.is_empty()
        && boundary.is_none()
        && command.is_none()
        && placement.is_none();
    if !is_client_tasks
        && let Some(hub) = direct
        && has_direct_attach_stack()
        && ensure_direct_attachment(&hub).is_ok()
    {
        return window_direct(
            hub,
            loaded,
            slots,
            firing,
            collect,
            budget,
            boundary,
            command,
            placement,
            listeners,
            counted_before,
        );
    }
    let (reply, answer) = mpsc::channel();
    // The firing travels; what stays here is an empty one of the same event, which a lost
    // window leaves behind.
    let stay = EventFiring::new(event, Arc::clone(&firing.facade), firing.context.clone());
    // One instant starts both the round trip and the owner thread's `queued` leg, so the legs
    // sum within the round trip: `queued` holds building the `Fire` and `jobs.send` (H10
    // in-game r4 review m4).
    let begun = Instant::now();
    let fire = Fire {
        boundary,
        command,
        placement,
        host: std::mem::take(&mut loaded.host),
        listeners,
        slots: slots.to_vec(),
        firing: std::mem::replace(firing, stay),
        collect,
        reply,
        sent: begun,
    };
    if let Err(mpsc::SendError(job)) = jobs.send(Job::Fire(fire)) {
        if let Job::Fire(fire) = job {
            loaded.host = fire.host;
            *firing = fire.firing;
        }
        // The host never left: nothing to put back.
        return lose(
            loaded,
            slots,
            event,
            "the JVM's owner thread is gone".into(),
            false,
            false,
        );
    }
    match answer.recv_timeout(budget) {
        Ok(fired) => {
            let returning = fired.sent.elapsed();
            loaded.host = fired.host;
            *firing = fired.firing;
            loaded.row.host_calls = usize::try_from(fired.host_calls).unwrap_or(usize::MAX);
            let counted = loaded
                .host
                .unknown_host_call_count()
                .saturating_sub(counted_before);
            if let Some(owner) = owner_slot().as_mut() {
                if fired.boundary_error.is_some() {
                    owner.boundary_error = fired.boundary_error;
                }
                owner.dirty =
                    !collect && (owner.dirty || !slots.is_empty() || !fired.outcomes.is_empty());
                let stats = &mut owner.stats;
                stats.windows += 1;
                stats.dispatched += slots.len() as u64;
                stats.failed += fired.outcomes.iter().filter(|o| o.is_err()).count() as u64;
                stats.counted += counted as u64;
                stats.round_trip += begun.elapsed();
                stats.listeners += fired.listeners;
                stats.queued += fired.legs.queued;
                stats.before += fired.legs.before;
                stats.handing_back += fired.legs.handing_back;
                stats.returning += returning;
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
            lose(loaded, slots, event, why, true, true)
        }
        Err(RecvTimeoutError::Disconnected) => lose(
            loaded,
            slots,
            event,
            format!(
                "the JVM's owner thread ended during a {} firing, with the pack's host",
                event.name()
            ),
            false,
            true,
        ),
    }
}

/// The pack's host did not come back: refuse the pack's row with `why`, and fail every later
/// firing of it. `wedged`: the owner thread may still be running the pack's Java, so shutdown
/// does not wait for it. `host_gone`: the host went with the window, and the game thread holds
/// the empty one [`window`] left: the counts kept when it left go back into that one (review
/// B2), so nothing counted before the loss is lost, and the lost window's listeners are
/// counted in it, like every later firing's ([`count_not_dispatched`]).
fn lose(
    loaded: &mut LoadedJar,
    slots: &[usize],
    event: GameEvent,
    why: String,
    wedged: bool,
    host_gone: bool,
) -> Vec<ListenerOutcome> {
    log::error!("{LOG}: {}: HotSpot: {why}", loaded.row.id);
    loaded.row.verdict = "refused";
    loaded.row.reason = Some(format!("HotSpot: {why}"));
    let kept = owner_slot().as_mut().and_then(|owner| {
        owner.lost = Some(why.clone());
        owner.wedged |= wedged;
        owner.stats.not_dispatched += slots.len() as u64;
        owner.kept.take()
    });
    if host_gone {
        if let Some((_, kept)) = kept {
            loaded.host.rewind_unknown_calls(kept);
        }
        // What the lost window itself did is gone with the host: one count per listener it
        // held, or one for a window of the collection point alone.
        count_not_dispatched(loaded, event, slots.len().max(1), LOST_IN_WINDOW);
    } else {
        // The window never left (the owner thread was gone before it was sent): the host is
        // back, and the firing's listeners are counted in it, as every later firing's are (H10
        // in-game r4 review m2).
        count_not_dispatched(loaded, event, slots.len(), LOST);
    }
    failed_all(slots, &why)
}

/// [`count_not_dispatched`]'s reasons: a window that never answered, a firing after that, and
/// one after the JVM shut down.
const LOST_IN_WINDOW: &str = "the window was lost with the pack's host";
const LOST: &str = "the pack's host was lost";
const STOPPED: &str = "the pack's JVM has shut down";
/// [`count_idle_levels`]'s reason, before the level's id.
const IDLE_LEVEL: &str = "Sunrise left the level";

/// Count `n` listener calls of `event` the pack did not get, in its host: the report's
/// `counted_since_start` reads it, so a pack that lost listeners never reads clean.
fn count_not_dispatched(loaded: &mut LoadedJar, event: GameEvent, n: usize, why: &str) {
    let key = format!(
        "hotspot: listener for {} not dispatched: {why}",
        event.name()
    );
    for _ in 0..n {
        loaded.host.note_unknown_game_hook(&key);
    }
}

/// A firing with listeners came after [`shutdown`]: each is counted and the pack's row refused
/// (mod-integration.md, "Shutdown": "a hook that would reach a HotSpot jar is refused and
/// counted"). A firing with none touches nothing.
fn stopped(loaded: &mut LoadedJar, slots: &[usize], event: GameEvent) -> Vec<ListenerOutcome> {
    let why = "the pack's JVM is not running";
    if !slots.is_empty() {
        count_not_dispatched(loaded, event, slots.len(), STOPPED);
        if loaded.row.verdict != "refused" {
            loaded.row.verdict = "refused";
            loaded.row.reason = Some(format!(
                "HotSpot: a {} firing came after the JVM shut down",
                event.name()
            ));
        }
    }
    failed_all(slots, why)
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
    command: Option<Box<command_dispatch::CommandJob>>,
    placement: Option<Box<placement::PlacementJob>>,
    boundary: Option<embed::ServerBoundary>,
    host: StdHost,
    listeners: Arc<[GameListener]>,
    slots: Vec<usize>,
    firing: EventFiring,
    collect: bool,
    reply: Sender<Fired>,
    /// When the game thread sent it, for [`Legs::queued`].
    sent: Instant,
}

/// The owner thread's answer to a [`Fire`].
struct Fired {
    boundary_error: Option<String>,
    host: StdHost,
    firing: EventFiring,
    outcomes: Vec<ListenerOutcome>,
    host_calls: u64,
    listeners: Duration,
    collecting: Duration,
    /// Where the rest of the window's time went on the owner thread, and when it sent this.
    legs: Legs,
    sent: Instant,
}

/// A window's legs outside the listeners and the collection point (H10 in-game round 3,
/// measured only): the job's wait in the owner thread's queue (the hop from the game thread,
/// with the owner thread's wake-up), the owner thread's work between taking the job and the
/// first listener, and its work between the collection point and sending the answer (the
/// session's drain of the bridge's counts and the host swap, `Session::hand_over`). The hop
/// back is measured on the game thread, from [`Fired::sent`].
#[derive(Clone, Copy, Debug, Default)]
struct Legs {
    queued: Duration,
    before: Duration,
    handing_back: Duration,
}

/// State shared between the direct-attached server thread and the parked startup thread
/// (`decaf-jvm`, used for fallback windows and session close) when `DECAF_HOTSPOT_DIRECT_ATTACH=1`.
struct DirectState {
    play: embed::DirectPlay,
    command_tree: Option<embed::commands::JvmCommands>,
    bound_thread: Option<std::thread::ThreadId>,
}

/// Shared handle allowing Sunrise's server thread to attach directly to the live JVM.
struct DirectHub {
    vm: RawVm,
    vm_alive: AtomicBool,
    attached: AtomicUsize,
    state: Mutex<Option<DirectState>>,
}

/// Thread-local non-daemon attachment for a direct-attached server thread. Detaches on explicit
/// `server_stopped`/`shutdown` or when the OS thread exits.
struct DirectThreadSlot {
    attachment: Option<OwnedAttachment>,
    hub: Arc<DirectHub>,
}

impl DirectThreadSlot {
    fn detach(&mut self) {
        let Some(mut attachment) = self.attachment.take() else {
            return;
        };
        if !self.hub.vm_alive.load(Ordering::Acquire) {
            // The VM has already begun destruction; do not call JNI on a dead VM.
            std::mem::forget(attachment);
            self.hub.attached.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        let tid = std::thread::current().id();
        {
            let mut guard = self
                .hub
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if let Some(state) = guard.as_mut()
                && state.bound_thread == Some(tid)
            {
                // SAFETY: `attachment` is live on this thread and `vm_alive` is true.
                let mut env = unsafe { attachment.raw_env() };
                if let Err(err) = state.play.unbind_thread(&mut env) {
                    log::warn!("{LOG}: HotSpot direct-attach unbind: {err}");
                }
                state.bound_thread = None;
            }
        }
        if let Err(err) = attachment.detach() {
            log::warn!("{LOG}: HotSpot direct-attach detach: {err}");
        }
        self.hub.attached.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Drop for DirectThreadSlot {
    fn drop(&mut self) {
        self.detach();
    }
}

thread_local! {
    static DIRECT_SLOT: RefCell<Option<DirectThreadSlot>> = const { RefCell::new(None) };
    static STACK_LOW: std::cell::Cell<Option<Option<usize>>> = const { std::cell::Cell::new(None) };
}

fn remaining_stack_bytes() -> Option<usize> {
    let here_var = 0usize;
    let here = (&raw const here_var) as usize;
    let low = STACK_LOW.with(|cached| {
        cached.get().unwrap_or_else(|| {
            let low = stack_low_bound();
            cached.set(Some(low));
            low
        })
    })?;
    here.checked_sub(low)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn stack_low_bound() -> Option<usize> {
    // SAFETY: `attr` is initialized by `pthread_getattr_np` and destroyed once; pointers are valid.
    unsafe {
        let mut attr: libc::pthread_attr_t = std::mem::zeroed();
        if libc::pthread_getattr_np(libc::pthread_self(), &mut attr) != 0 {
            return None;
        }
        let mut address: *mut libc::c_void = std::ptr::null_mut();
        let mut size: libc::size_t = 0;
        let mut guard: libc::size_t = 0;
        let stack = libc::pthread_attr_getstack(&attr, &mut address, &mut size);
        let guarded = libc::pthread_attr_getguardsize(&attr, &mut guard);
        libc::pthread_attr_destroy(&mut attr);
        (stack == 0 && guarded == 0 && !address.is_null()).then(|| address as usize + guard)
    }
}

#[cfg(target_os = "macos")]
fn stack_low_bound() -> Option<usize> {
    // SAFETY: read-only pthread stack queries for the calling thread.
    unsafe {
        let thread = libc::pthread_self();
        let top = libc::pthread_get_stackaddr_np(thread) as usize;
        let size = libc::pthread_get_stacksize_np(thread);
        top.checked_sub(size)?.checked_add(16 << 10)
    }
}

#[cfg(windows)]
fn stack_low_bound() -> Option<usize> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
    }
    let (mut low, mut high) = (0usize, 0usize);
    // SAFETY: valid out-pointers for the calling thread's stack bounds.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    (low != 0).then(|| low + (64 << 10))
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
fn stack_low_bound() -> Option<usize> {
    None
}

fn has_direct_attach_stack() -> bool {
    remaining_stack_bytes().is_some_and(|rem| rem >= DIRECT_ATTACH_STACK_FLOOR)
}

fn ensure_direct_attachment(hub: &Arc<DirectHub>) -> Result<(), String> {
    if !hub.vm_alive.load(Ordering::Acquire) {
        return Err("the JVM is shutting down".into());
    }
    DIRECT_SLOT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(existing) = slot.as_ref()
            && Arc::ptr_eq(&existing.hub, hub)
            && existing.attachment.is_some()
        {
            return Ok(());
        }
        if let Some(mut old) = slot.take() {
            old.detach();
        }
        // SAFETY: `hub.vm_alive` is checked above and `DirectThreadSlot` detaches on
        // `server_stopped`, `shutdown`, and TLS drop before `Vm::destroy`.
        let attachment = unsafe { hub.vm.attach_named("Server thread") }
            .map_err(|e| format!("direct-attach failed: {e}"))?;
        hub.attached.fetch_add(1, Ordering::AcqRel);
        *slot = Some(DirectThreadSlot {
            attachment: Some(attachment),
            hub: Arc::clone(hub),
        });
        Ok(())
    })
}

fn detach_current_direct_thread() {
    let _ = DIRECT_SLOT.try_with(|slot| {
        if let Some(mut current) = slot.borrow_mut().take() {
            current.detach();
        }
    });
}

fn with_direct_env<R>(
    hub: &Arc<DirectHub>,
    f: impl FnOnce(&mut jni::JNIEnv<'_>) -> R,
) -> Result<R, String> {
    DIRECT_SLOT.with(|slot| {
        let mut slot = slot.borrow_mut();
        let entry = slot
            .as_mut()
            .filter(|e| Arc::ptr_eq(&e.hub, hub))
            .ok_or_else(|| "direct-attached thread slot missing".to_owned())?;
        let attachment = entry
            .attachment
            .as_mut()
            .ok_or_else(|| "direct-attached thread already detached".to_owned())?;
        // SAFETY: environment and local references stay within this borrow on the attached thread.
        let mut env = unsafe { attachment.raw_env() };
        Ok(f(&mut env))
    })
}

/// Run one dispatch window directly on the attached calling thread (zero channel hops, zero
/// extra `StdHost::default()` allocation).
fn window_direct(
    hub: Arc<DirectHub>,
    loaded: &mut LoadedJar,
    slots: &[usize],
    firing: &mut EventFiring,
    collect: bool,
    budget: Duration,
    boundary: Option<embed::ServerBoundary>,
    command: Option<Box<command_dispatch::CommandJob>>,
    placement: Option<Box<placement::PlacementJob>>,
    listeners: Arc<[GameListener]>,
    counted_before: usize,
) -> Vec<ListenerOutcome> {
    let event = firing.event;
    let begun = Instant::now();
    let detach_after = matches!(boundary, Some(embed::ServerBoundary::EndIntegrated));
    let tid = std::thread::current().id();
    let mut state_guard = hub
        .state
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = state_guard.as_mut() else {
        drop(state_guard);
        return lose(
            loaded,
            slots,
            event,
            "the JVM's owner thread is gone".into(),
            false,
            false,
        );
    };
    let taken = Instant::now();
    let env_result = with_direct_env(&hub, |env| -> Result<_, (String, bool)> {
        if state.bound_thread != Some(tid) {
            state
                .play
                .bind_thread(env)
                .map_err(|why| (format!("bridge session: {why}"), false))?;
            state.bound_thread = Some(tid);
        }
        state
            .play
            .enter_host(&mut loaded.host)
            .map_err(|why| (why, false))?;
        let listeners_begun = Instant::now();
        let before = listeners_begun.saturating_duration_since(taken);
        let mut boundary_error = None;
        let running_command = command.is_some();
        let outcomes = env
            .with_local_frame(32, |env| {
                let outcomes = if let Some(job) = command {
                    job.execute_direct(
                        &state.play,
                        env,
                        state.command_tree.as_ref(),
                        Arc::clone(&firing.facade),
                    );
                    Vec::new()
                } else if let Some(job) = placement {
                    job.execute(env, Arc::clone(&firing.facade));
                    Vec::new()
                } else if let Some(edge) = boundary {
                    if matches!(
                        edge,
                        embed::ServerBoundary::EndIntegrated
                            | embed::ServerBoundary::BeforeStopped { .. }
                            | embed::ServerBoundary::FailedBeforeStart { .. }
                    ) {
                        state.command_tree = None;
                    }
                    boundary_error = crate::caught("the HotSpot server boundary", || {
                        embed::server_boundary(env, edge)
                    })
                    .and_then(|r| r)
                    .err();
                    Vec::new()
                } else {
                    crate::caught("the HotSpot listeners", || {
                        embed::run_listeners(
                            env,
                            slots.iter().filter_map(|&slot| listeners.get(slot)),
                            firing,
                        )
                    })
                    .unwrap_or_else(|panic| {
                        slots
                            .iter()
                            .map(|_| Err(format!("panicked: {panic}")))
                            .collect()
                    })
                };
                if !running_command
                    && firing.event == GameEvent::RegisterCommands
                    && slots.is_empty()
                {
                    state.command_tree = None;
                    let dedicated = firing.facade.dedicated;
                    let read = crate::caught("the HotSpot command tree", || {
                        embed::commands::walk(env, dedicated)
                    })
                    .and_then(|read| read)
                    .map(|jvm| {
                        let read = embed::commands::CommandsRead {
                            tree: jvm.tree.clone(),
                            gaps: jvm.gaps.clone(),
                        };
                        state.command_tree = Some(jvm);
                        read
                    });
                    *walked() = Some(read);
                }
                Ok::<_, jni::errors::Error>(outcomes)
            })
            .unwrap_or_else(|err| {
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                slots
                    .iter()
                    .map(|_| Err(format!("JNI local frame failed: {err}")))
                    .collect()
            });
        let ran = listeners_begun.elapsed();
        let collect_begun = Instant::now();
        if collect && let Err(error) = state.play.collection_point() {
            log::warn!("{LOG}: HotSpot collection point: {error}");
        }
        let collecting = collect_begun.elapsed();
        let hand_back_begun = Instant::now();
        let (host_calls, _) = state
            .play
            .leave_host(&mut loaded.host)
            .map_err(|why| (why, true))?;
        let handing_back = hand_back_begun.elapsed();
        Ok((
            boundary_error,
            outcomes,
            host_calls,
            ran,
            collecting,
            Legs {
                queued: Duration::ZERO,
                before,
                handing_back,
            },
        ))
    });
    drop(state_guard);
    if detach_after {
        detach_current_direct_thread();
    }
    match env_result {
        Ok(Ok((boundary_error, outcomes, host_calls, listeners_dur, collecting, legs))) => {
            loaded.row.host_calls = usize::try_from(host_calls).unwrap_or(usize::MAX);
            let elapsed = begun.elapsed();
            let counted = loaded
                .host
                .unknown_host_call_count()
                .saturating_sub(counted_before);
            if let Some(owner) = owner_slot().as_mut() {
                if boundary_error.is_some() {
                    owner.boundary_error = boundary_error;
                }
                owner.dirty =
                    !collect && (owner.dirty || !slots.is_empty() || !outcomes.is_empty());
                let stats = &mut owner.stats;
                stats.windows += 1;
                stats.dispatched += slots.len() as u64;
                stats.failed += outcomes.iter().filter(|o| o.is_err()).count() as u64;
                stats.counted += counted as u64;
                stats.round_trip += elapsed;
                stats.listeners += listeners_dur;
                stats.queued += legs.queued;
                stats.before += legs.before;
                stats.handing_back += legs.handing_back;
                stats.returning += Duration::ZERO;
                if collect {
                    stats.collections += 1;
                    stats.collecting += collecting;
                }
            }
            if elapsed > budget {
                let why = format!(
                    "a {} firing exceeded its {} s budget on the direct-attached server thread",
                    event.name(),
                    budget.as_secs_f64()
                );
                return lose(loaded, slots, event, why, false, false);
            }
            outcomes
        }
        Ok(Err((why, host_gone))) => lose(loaded, slots, event, why, false, host_gone),
        Err(why) => lose(loaded, slots, event, why, false, false),
    }
}

/// The owner thread's handle, the private folder the pack's jars are copied to (the JVM's class
/// loader reads them lazily for its whole life), and the pack's dispatch state.
struct Owner {
    jobs: Sender<Job>,
    direct: Option<Arc<DirectHub>>,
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
    /// How far the pack's start is, written by the owner thread.
    progress: Arc<embed::StartProgress>,
    /// A window ran listeners since the last collection point ([`tick_ended`]).
    dirty: bool,
    /// Why the pack's host did not come back from a window, once it did not.
    lost: Option<String>,
    // Fail closed for listener dispatch but allow final cleanup on the live owner.
    blocked: Option<String>,
    boundary_error: Option<String>,
    /// The pack's counted calls as they stood when its host last left for the owner thread,
    /// with their total (review B2). A window that never answers keeps the host, and the counts
    /// in it, so [`lose`] puts these back into the host the game thread is left with: the
    /// report's `counted_since_start` keeps every call counted before the loss. Refreshed only
    /// when the total moved: on this path counts only grow (nothing rewinds a HotSpot pack's
    /// host), so an unchanged total is an unchanged record.
    kept: Option<(usize, runtime::UnknownCallsMark)>,
    /// The levels whose `START_WORLD_TICK` and `END_WORLD_TICK` fired this server tick, inside
    /// `tickServer`'s body ([`tick_ended`] compares them with the server's levels).
    ticked_levels: BTreeSet<(GameEvent, String)>,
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
        fabric: FabricConfig,
        files: &[JarFile],
        facts: &Path,
        resolver: &str,
        game_version: Option<&str>,
        deadline: Instant,
        direct_attach: bool,
    ) -> Result<(Self, Ready, StartedRx), String> {
        use std::io::Write as _;
        let names = copy_names(files, fabric.install_view.is_some())?;
        let folder = private_folder()?;
        let mut jars = Vec::with_capacity(files.len());
        for (name, (_, bytes)) in names.iter().zip(files) {
            let jar = folder.join(name);
            // The folder is new: a file already there is another jar whose name differs in case.
            let copied = std::fs::File::create_new(&jar).and_then(|mut copy| copy.write_all(bytes));
            if let Err(e) = copied {
                let _ = std::fs::remove_dir_all(&folder);
                return Err(format!("{}: {e}", jar.display()));
            }
            jars.push(jar);
        }
        let progress = Arc::<embed::StartProgress>::default();
        let launch = Launch {
            fabric,
            deadline,
            progress: progress.clone(),
            jars,
            facts: facts.to_owned(),
            resolver: resolver.to_owned(),
            game_version: game_version.map(str::to_owned),
            direct_attach,
        };
        let (jobs, inbox) = mpsc::channel();
        let (ready_tx, ready) = mpsc::channel();
        let (started_tx, started) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("decaf-jvm".into())
            .stack_size(OWNER_STACK)
            .spawn(move || owner_main(config, launch, ready_tx, started_tx, inbox));
        match thread {
            Ok(thread) => {
                let mut owner = Self::new(jobs, Some(thread), folder);
                owner.progress = progress;
                Ok((owner, ready, started))
            }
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
            direct: None,
            thread,
            folder,
            wedged: false,
            listeners: Arc::from(Vec::new()),
            collect: Collect::Tick,
            progress: Arc::default(),
            dirty: false,
            lost: None,
            blocked: None,
            boundary_error: None,
            kept: None,
            ticked_levels: BTreeSet::new(),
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
    fabric: FabricConfig,
    deadline: Instant,
    progress: Arc<embed::StartProgress>,
    jars: Vec<PathBuf>,
    facts: PathBuf,
    resolver: String,
    game_version: Option<String>,
    direct_attach: bool,
}

fn launch_kind(config: &FabricConfig) -> &'static str {
    if config.production_client {
        "fabric-client"
    } else {
        "fabric"
    }
}

/// Check the actual VM before Fabric selection. A value of "false" is
/// still present. VM startup options can also come from JAVA_TOOL_OPTIONS.
fn check_production_properties(
    env: &mut jni::JNIEnv<'_>,
    config: &FabricConfig,
) -> Result<(), String> {
    for &key in config.client_unset() {
        let name = env.new_string(key).map_err(|e| e.to_string())?;
        let value = env
            .call_static_method(
                "java/lang/System",
                "getProperty",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[jni::objects::JValue::Object(&name)],
            )
            .and_then(|value| value.l())
            .map_err(|e| format!("checking {key}: {e}"))?;
        if !value.is_null() {
            return Err(format!("{PRODUCTION_CLIENT} requires {key} to be absent"));
        }
    }
    Ok(())
}

/// The owner thread: create the JVM, have the real Fabric Loader select the pack's mods, prepare
/// them with the thread detached, then attach, start the pack and serve jobs until shutdown.
fn owner_main(
    mut config: VmConfig,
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
        kind: launch_kind(&launch.fabric),
        facts: &facts,
        resolver: &launch.resolver,
        game_version: launch.game_version.as_deref(),
    };
    // The owner persists across worlds, but starts exactly one pack. This is
    // a fresh VM and no other pack can inherit these parent definitions.
    let mut overlay = None;
    config.class_path = match embed::single_pack_class_path(&config.class_path, &mut overlay) {
        Ok(cp) => cp,
        Err(reason) => {
            let _ = ready.send(Err(reason));
            return;
        }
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
    // A detached owner, panic or timed-out destroy can leave Java running.
    // Never delete its class path until DestroyJavaVM has actually succeeded.
    if let Some(dir) = &mut overlay {
        dir.disable_cleanup(true);
    }
    let prepared = match select_and_prepare(&vm, &fabric, &launch.fabric, overlay.as_ref()) {
        Ok(prepared) => prepared
            .with_start_deadline(launch.deadline)
            .with_start_progress(launch.progress.clone()),
        Err((reason, detached)) => {
            if detached {
                // SAFETY: this thread is detached and made no JNI reference that outlives
                // `select_and_prepare`; no native worker of ours exists yet.
                match unsafe { vm.destroy() } {
                    Ok(()) => release_overlay(overlay),
                    Err(error) => {
                        log::warn!("{LOG}: HotSpot shutdown after a declined pack: {error}")
                    }
                }
            }
            let _ = ready.send(Err(reason));
            return;
        }
    };
    // The bridge session and the attachment are closed inside `serve`, on this thread.
    match serve(
        &vm,
        prepared,
        &facts,
        launch.direct_attach,
        &ready,
        &started,
        &inbox,
    ) {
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
            if result.is_ok() {
                release_overlay(overlay);
            }
            let _ = reply.send(result);
        }
    }
}

fn release_overlay(overlay: Option<tempfile::TempDir>) {
    if let Some(dir) = overlay
        && let Err(error) = dir.close()
    {
        log::warn!("{LOG}: removing the pack's private shim directory: {error}");
    }
}

/// The real selection on a short attachment of this thread, then the preparation detached, then,
/// for a declared client version or install view, its checks on another short attachment: a wrong
/// one declines the pack here, before it is HotSpot's.
/// `Err` carries whether this thread is detached again (so the JVM may be destroyed).
fn select_and_prepare(
    vm: &Vm,
    fabric: &FabricLaunch<'_>,
    config: &FabricConfig,
    overlay: Option<&tempfile::TempDir>,
) -> Result<embed::Prepared, (String, bool)> {
    let mut attachment = vm.attach().map_err(|e| (e.to_string(), false))?;
    let selection = {
        // SAFETY: the environment and every reference derived from it stay inside this block,
        // on this thread, before the attachment is detached.
        let mut env = unsafe { attachment.raw_env() };
        crate::caught("the Fabric resolver", || {
            if config.production_client {
                check_production_properties(&mut env, config)?;
            }
            let selection = embed::select_fabric(&mut env, fabric)?;
            embed::reserve_game_access(&mut env, overlay)?;
            Ok(selection)
        })
        .unwrap_or_else(|panic| Err(format!("the Fabric resolver panicked: {panic}")))
    };
    attachment.detach().map_err(|e| (e.to_string(), false))?;
    let selection = selection.map_err(|reason| (reason, true))?;
    let prepared = crate::caught("the HotSpot resolver", || {
        let prepared = embed::prepare_fabric_with_config(fabric, selection, config)?;
        if config.production_client {
            let key = config.cache_key().ok_or("missing production client cache key")?;
            let (roots, main, client) = prepared.production_client_plan(&key, config.load_late.as_deref())?;
            let plan = format!(
                "HotSpot Fabric CLIENT prepared {roots} roots, {main} main then {client} client declarations, production config {key}, late {:?}",
                config.load_late
            );
            #[cfg(test)]
            eprintln!("Embedded production plan: {plan}");
            log::info!("{LOG}: {plan}");
        }
        Ok(prepared)
    })
    .unwrap_or_else(|panic| Err(format!("the resolver panicked: {panic}")))
    .map_err(|reason| (reason, true))?;
    if config.client_version.is_some() {
        let mut attachment = vm.attach().map_err(|e| (e.to_string(), false))?;
        let checked = {
            // SAFETY: as for the selection above.
            let mut env = unsafe { attachment.raw_env() };
            crate::caught("the client input check", || {
                prepared.check_client_inputs(&mut env)
            })
            .unwrap_or_else(|panic| Err(format!("the client input check panicked: {panic}")))
        };
        attachment.detach().map_err(|e| (e.to_string(), false))?;
        let supplied = checked.map_err(|reason| (reason, true))?;
        let mut inputs = serde_json::json!({});
        config.annotate(&mut inputs);
        let version = if supplied {
            "supplied"
        } else {
            "not used by this pack"
        };
        log::info!("{LOG}: HotSpot Fabric CLIENT inputs {inputs}, client version {version}");
    } else if config.has_session_files() {
        let mut inputs = serde_json::json!({});
        config.annotate(&mut inputs);
        log::info!("{LOG}: HotSpot Fabric CLIENT inputs {inputs}");
    }
    Ok(prepared)
}

/// Start the prepared pack on the attached owner thread, then serve jobs. `Ok(Some(reply))` is a
/// shutdown request whose reply waits for `Vm::destroy`; `Ok(None)` means the job channel closed.
fn serve(
    vm: &Vm,
    prepared: embed::Prepared,
    facts: &str,
    direct_attach: bool,
    ready: &Sender<Result<(), String>>,
    started: &Sender<Result<Started, String>>,
    inbox: &Receiver<Job>,
) -> Result<Option<Sender<Result<(), String>>>, String> {
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    let shutdown = start_if_awaited(ready, || {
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
                let (shutdown, direct_hub) = if direct_attach {
                    dispatch_direct(vm, &mut env, start, &mut session, started, inbox)
                } else {
                    (
                        dispatch(&mut env, start, &mut session, started, inbox),
                        None,
                    )
                };
                // The installation releases its global references while this thread is
                // attached, and the bridge's Java side stops. The pack's supervised workers
                // stop here too, not after the entrypoints (docs/hotspot/threads.md §7.6):
                // daemon ones are abandoned as the JVM abandons them, and a non-daemon one that
                // outlives the shutdown budget is counted and named in the note.
                if let Some(note) = session.close(&mut env) {
                    log::warn!("{LOG}: HotSpot mod threads at shutdown: {note}");
                }
                if let Some(hub) = direct_hub {
                    hub.vm_alive.store(false, Ordering::Release);
                }
                shutdown
            }
        }
    });
    attachment.detach().map_err(|e| e.to_string())?;
    // `None` from `start_if_awaited`: the start was given up, nothing ran.
    Ok(shutdown.flatten())
}

/// Serve a started pack in direct-attach mode (`DECAF_HOTSPOT_DIRECT_ATTACH=1`): hand the
/// initial host and a shared [`DirectHub`] back to the engine so play-time windows run directly
/// on Sunrise's attached server thread, while this owner thread stays parked to handle fallback
/// windows (e.g. `ClientTickStart` task drains or low-stack threads) and orderly shutdown.
fn dispatch_direct(
    vm: &Vm,
    env: &mut jni::JNIEnv<'_>,
    start: FabricStart,
    session: &mut embed::Session,
    started: &Sender<Result<Started, String>>,
    inbox: &Receiver<Job>,
) -> (Option<Sender<Result<(), String>>>, Option<Arc<DirectHub>>) {
    let taken = session.take_direct_play(env);
    let (direct_play, host, host_calls, _) = match taken {
        Ok(parts) => parts,
        Err(error) => {
            log::error!("{LOG}: HotSpot: the bridge session failed: {error}");
            let _ = started.send(Err(error));
            return (wait_for_shutdown(inbox), None);
        }
    };
    let reviewed_roofs = host
        .registrations()
        .iter()
        .any(|entry| entry.registry == "minecraft:block" && entry.id.starts_with("mcwroofs:"))
        && crate::placement::loaded_sources_match(env);
    let hub = Arc::new(DirectHub {
        vm: vm.raw_handle(),
        vm_alive: AtomicBool::new(true),
        attached: AtomicUsize::new(0),
        state: Mutex::new(Some(DirectState {
            play: direct_play,
            command_tree: None,
            bound_thread: None,
        })),
    });
    let _ = started.send(Ok(Started {
        reviewed_roofs,
        start,
        host,
        host_calls,
        direct: Some(Arc::clone(&hub)),
    }));
    loop {
        match inbox.recv() {
            Ok(Job::Fire(mut fire)) => {
                let queued = fire.sent.elapsed();
                let taken = Instant::now();
                let mut guard = hub
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                let Some(state) = guard.as_mut() else {
                    break;
                };
                if state.bound_thread.is_some() {
                    if let Err(err) = session.restore_startup_dispatch(env) {
                        log::error!("{LOG}: HotSpot restore startup dispatch: {err}");
                        break;
                    }
                    state.bound_thread = None;
                }
                if let Err(err) = state.play.enter_host(&mut fire.host) {
                    log::error!("{LOG}: HotSpot fallback enter_host: {err}");
                    break;
                }
                let begun = Instant::now();
                let before = begun.saturating_duration_since(taken);
                let mut boundary_error = None;
                let running_command = fire.command.is_some();
                let outcomes = if let Some(job) = fire.command {
                    job.execute_direct(
                        &state.play,
                        env,
                        state.command_tree.as_ref(),
                        Arc::clone(&fire.firing.facade),
                    );
                    Vec::new()
                } else if let Some(job) = fire.placement {
                    job.execute(env, Arc::clone(&fire.firing.facade));
                    Vec::new()
                } else if let Some(edge) = fire.boundary {
                    if matches!(
                        edge,
                        embed::ServerBoundary::EndIntegrated
                            | embed::ServerBoundary::BeforeStopped { .. }
                            | embed::ServerBoundary::FailedBeforeStart { .. }
                    ) {
                        state.command_tree = None;
                    }
                    boundary_error = crate::caught("the HotSpot server boundary", || {
                        embed::server_boundary(env, edge)
                    })
                    .and_then(|r| r)
                    .err();
                    Vec::new()
                } else if fire.firing.event == GameEvent::ClientTickStart && fire.slots.is_empty() {
                    crate::caught("the HotSpot client tasks", || embed::run_client_tasks(env))
                        .unwrap_or_else(|panic| vec![Err(format!("panicked: {panic}"))])
                } else {
                    crate::caught("the HotSpot listeners", || {
                        embed::run_listeners(
                            env,
                            fire.slots
                                .iter()
                                .filter_map(|&slot| fire.listeners.get(slot)),
                            &mut fire.firing,
                        )
                    })
                    .unwrap_or_else(|panic| {
                        fire.slots
                            .iter()
                            .map(|_| Err(format!("panicked: {panic}")))
                            .collect()
                    })
                };
                if !running_command
                    && fire.firing.event == GameEvent::RegisterCommands
                    && fire.slots.is_empty()
                {
                    state.command_tree = None;
                    let dedicated = fire.firing.facade.dedicated;
                    let read = crate::caught("the HotSpot command tree", || {
                        embed::commands::walk(env, dedicated)
                    })
                    .and_then(|read| read)
                    .map(|jvm| {
                        let read = embed::commands::CommandsRead {
                            tree: jvm.tree.clone(),
                            gaps: jvm.gaps.clone(),
                        };
                        state.command_tree = Some(jvm);
                        read
                    });
                    *walked() = Some(read);
                }
                let ran = begun.elapsed();
                let collect_begun = Instant::now();
                if fire.collect
                    && let Err(error) = state.play.collection_point()
                {
                    log::warn!("{LOG}: HotSpot collection point: {error}");
                }
                let collecting = collect_begun.elapsed();
                let hand_back_begun = Instant::now();
                let host_calls = match state.play.leave_host(&mut fire.host) {
                    Ok((calls, _)) => calls,
                    Err(err) => {
                        log::error!("{LOG}: HotSpot fallback leave_host: {err}");
                        break;
                    }
                };
                let handing_back = hand_back_begun.elapsed();
                drop(guard);
                let _ = fire.reply.send(Fired {
                    boundary_error,
                    host: fire.host,
                    firing: fire.firing,
                    outcomes,
                    host_calls,
                    listeners: ran,
                    collecting,
                    legs: Legs {
                        queued,
                        before,
                        handing_back,
                    },
                    sent: Instant::now(),
                });
            }
            Ok(Job::Shutdown { reply }) => {
                if let Some(mut state) = hub
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .take()
                {
                    state.command_tree = None;
                    let _ = session.restore_startup_dispatch(env);
                    session.return_direct_play(state.play);
                }
                return (Some(reply), Some(hub));
            }
            Err(_) => {
                if let Some(mut state) = hub
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .take()
                {
                    state.command_tree = None;
                    let _ = session.restore_startup_dispatch(env);
                    session.return_direct_play(state.play);
                }
                return (None, Some(hub));
            }
        }
    }
    if let Some(mut state) = hub
        .state
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take()
    {
        state.command_tree = None;
        let _ = session.restore_startup_dispatch(env);
        session.return_direct_play(state.play);
    }
    (wait_for_shutdown(inbox), Some(hub))
}

/// Tell the game thread the JVM is ready and run `start`, unless the game thread stopped
/// waiting: past `START_BUDGET` it refused the pack and dropped its receiver, and then no
/// entrypoint may run (H10 in-game review M3). `None` when it did not run.
fn start_if_awaited<T>(ready: &Sender<Result<(), String>>, start: impl FnOnce() -> T) -> Option<T> {
    ready.send(Ok(())).ok()?;
    Some(start())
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
    /// A window's answer, sent when the host goes out again: with its legs so far, and when it
    /// was ready (the start of [`Legs::handing_back`]).
    type Answer = (
        Sender<Fired>,
        Option<String>,
        EventFiring,
        Vec<ListenerOutcome>,
        Duration,
        Duration,
        Legs,
        Instant,
    );
    let mut start = Some(start);
    let mut answer: Option<Answer> = None;
    let mut command_tree = None;
    loop {
        let mut shutdown = None;
        let next = session.hand_over(
            |host, host_calls, _| {
                if let Some(start) = start.take() {
                    // Inspect only the loader's existing digest table, on its owner thread.
                    let reviewed_roofs = host.registrations().iter().any(|entry| {
                        entry.registry == "minecraft:block" && entry.id.starts_with("mcwroofs:")
                    }) && crate::placement::loaded_sources_match(env);
                    let _ = started.send(Ok(Started {
                        reviewed_roofs,
                        start,
                        host,
                        host_calls,
                        direct: None,
                    }));
                } else if let Some((
                    reply,
                    boundary_error,
                    firing,
                    outcomes,
                    listeners,
                    collecting,
                    legs,
                    ready,
                )) = answer.take()
                {
                    let legs = Legs {
                        handing_back: ready.elapsed(),
                        ..legs
                    };
                    let _ = reply.send(Fired {
                        boundary_error,
                        host,
                        firing,
                        outcomes,
                        host_calls,
                        listeners,
                        collecting,
                        legs,
                        sent: Instant::now(),
                    });
                }
            },
            || match inbox.recv() {
                Ok(Job::Fire(fire)) => Some((
                    fire.host,
                    (
                        fire.boundary,
                        fire.command,
                        fire.placement,
                        fire.listeners,
                        fire.slots,
                        fire.firing,
                        fire.collect,
                        fire.reply,
                        (fire.sent.elapsed(), Instant::now()),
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
            Ok(Some((
                boundary,
                command,
                placement,
                listeners,
                slots,
                mut firing,
                collect,
                reply,
                (queued, taken),
            ))) => {
                let begun = Instant::now();
                let legs = Legs {
                    queued,
                    before: begun.saturating_duration_since(taken),
                    handing_back: Duration::ZERO,
                };
                let mut boundary_error = None;
                let running_command = command.is_some();
                let outcomes = if let Some(job) = command {
                    job.execute(
                        session,
                        env,
                        command_tree.as_ref(),
                        Arc::clone(&firing.facade),
                    );
                    Vec::new()
                } else if let Some(job) = placement {
                    job.execute(env, Arc::clone(&firing.facade));
                    Vec::new()
                } else if let Some(edge) = boundary {
                    if matches!(
                        edge,
                        embed::ServerBoundary::EndIntegrated
                            | embed::ServerBoundary::BeforeStopped { .. }
                            | embed::ServerBoundary::FailedBeforeStart { .. }
                    ) {
                        command_tree = None;
                    }
                    boundary_error = crate::caught("the HotSpot server boundary", || {
                        embed::server_boundary(env, edge)
                    })
                    .and_then(|r| r)
                    .err();
                    Vec::new()
                } else if firing.event == GameEvent::ClientTickStart && slots.is_empty() {
                    // The client's tasks have this window of their own ([`client_tick`]).
                    crate::caught("the HotSpot client tasks", || embed::run_client_tasks(env))
                        .unwrap_or_else(|panic| vec![Err(format!("panicked: {panic}"))])
                } else {
                    crate::caught("the HotSpot listeners", || {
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
                    })
                };
                // The tree gets a window of its own ([`read_tree_alone`]), after every listener
                // that can register: `CommandRegistrationCallback`'s, then `SERVER_STARTING`'s.
                // It is read while the host is in the session: an argument type the bridge
                // handed out is read as its host value (H10 in-game round 4).
                if !running_command
                    && firing.event == GameEvent::RegisterCommands
                    && slots.is_empty()
                {
                    // Keep global references on this attached thread. Only the usage data
                    // leaves it. A failed replacement must invalidate the old tree too.
                    command_tree = None;
                    // The vanilla names a root literal may not take are this side's (r5
                    // re-review B4).
                    let dedicated = firing.facade.dedicated;
                    let read = crate::caught("the HotSpot command tree", || {
                        embed::commands::walk(env, dedicated)
                    })
                    .and_then(|read| read)
                    .map(|jvm| {
                        let read = embed::commands::CommandsRead {
                            tree: jvm.tree.clone(),
                            gaps: jvm.gaps.clone(),
                        };
                        command_tree = Some(jvm);
                        read
                    });
                    *walked() = Some(read);
                }
                let ran = begun.elapsed();
                let begun = Instant::now();
                if collect && let Err(error) = session.collection_point() {
                    log::warn!("{LOG}: HotSpot collection point: {error}");
                }
                let collecting = begun.elapsed();
                answer = Some((
                    reply,
                    boundary_error,
                    firing,
                    outcomes,
                    ran,
                    collecting,
                    legs,
                    Instant::now(),
                ));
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

/// The tree the last tree window read ([`dispatch`]), until [`commands`] takes it or
/// [`shutdown`] drops it (a session's tree is never a later session's). It holds no Java
/// reference (`CommandsRead`): [`dispatch`] drops the `Command` objects on the owner thread
/// (H10 in-game r4 review M1).
fn walked() -> std::sync::MutexGuard<'static, Option<Result<embed::commands::CommandsRead, String>>>
{
    static WALKED: Mutex<Option<Result<embed::commands::CommandsRead, String>>> = Mutex::new(None);
    WALKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The usages of the pack's commands, read from its JVM's Brigadier tree (H10 in-game round
/// 4), and how many usages were left out. Called once, after the pack's registration listeners
/// and its `SERVER_STARTING` ones ran: it reads the tree they built, in a window of its own on
/// `facade`, the registration's, and takes it.
///
/// Every gap the walk counted (a predicate it can't evaluate, a custom suggestion provider, an
/// argument type it doesn't model, a mod's own node class) is counted on the pack's row, once
/// per node, under `hotspot: command tree: …`. A usage is left out, and counted, where Sunrise's
/// usages can't hold what vanilla would send ([`usages`]).
///
/// A pack without a registration listener can have registered all the same
/// (`Commands#getDispatcher`, `embed::commands::server_dispatcher`). A tree nobody could read,
/// or one registered out of the game's order (`embed::commands::walk`), publishes nothing and
/// is counted.
pub(crate) fn commands(
    loaded: &mut LoadedJar,
    facade: &Arc<runtime::events::EventFacade>,
) -> (Vec<crate::Command>, usize) {
    let unread = walked().is_none() && embed::commands::unread();
    read_tree_alone(loaded, facade, unread, crate::JAR_BUDGET);
    let read = match walked().take() {
        Some(Ok(read)) => read,
        Some(Err(error)) => {
            log::warn!(
                "{LOG}: {}: the HotSpot command tree: {error}",
                loaded.row.id
            );
            loaded
                .host
                .note_unknown_game_hook("hotspot: command tree: not read");
            return (Vec::new(), 0);
        }
        // No window read it (the JVM stopped first).
        None => {
            if embed::commands::unread() {
                loaded
                    .host
                    .note_unknown_game_hook("hotspot: command tree: not read");
            }
            return (Vec::new(), 0);
        }
    };
    for (gap, count) in &read.gaps {
        for _ in 0..*count {
            loaded
                .host
                .note_unknown_game_hook(&format!("hotspot: command tree: {gap}"));
        }
    }
    let (usages, refused) = usages(&read.tree);
    for command in &usages {
        if command.usage.starts_with("kiwi ") {
            log::info!("{LOG}: {}: translated /{}", loaded.row.id, command.usage);
        }
    }
    for (usage, why) in &refused {
        log::warn!("{LOG}: {}: /{usage} is left out: {why}", loaded.row.id);
        loaded
            .host
            .note_unknown_game_hook(&format!("hotspot: command usage left out: {why}"));
    }
    (usages, refused.len())
}

/// The registration window without a listener, when the tree is `unread`: the owner thread walks
/// it ([`dispatch`]). Nothing when the JVM is lost.
fn read_tree_alone(
    loaded: &mut LoadedJar,
    facade: &Arc<runtime::events::EventFacade>,
    unread: bool,
    budget: Duration,
) {
    let live = owner_slot()
        .as_ref()
        .is_some_and(|owner| owner.lost.is_none() && owner.blocked.is_none());
    if unread && live {
        let mut firing = EventFiring::new(
            GameEvent::RegisterCommands,
            Arc::clone(facade),
            runtime::events::EventContext::default(),
        );
        window(loaded, &[], &mut firing, false, budget);
    }
}

/// The usages a Brigadier tree executes at, as Sunrise registers them (`Command`): the words
/// and `<name:kind>` arguments of the path to each node with a command, in the tree's order,
/// with the highest operator level a node on the path requires. Left out, with why, and the
/// rest of the subtree with it: a path through a redirect or a fork (Sunrise's usages have
/// none), a requirement that is not a level, a level no source has ([`runtime::brigadier::NOBODY`]), an
/// argument whose type has no usage kind of the same client parser ([`usage_kind`]), a path
/// deeper than [`MAX_USAGE_DEPTH`], and a usage Sunrise's parser would refuse ([`grammar`]).
fn usages(tree: &CommandTree) -> (Vec<crate::Command>, Vec<(String, String)>) {
    struct Walk<'t> {
        tree: &'t CommandTree,
        usages: Vec<crate::Command>,
        refused: Vec<(String, String)>,
        /// The nodes from the root to the one being read: a child among them is a cycle.
        on_path: Vec<usize>,
    }
    /// What the path to a node holds that its children's words depend on.
    #[derive(Clone, Copy)]
    struct Reach {
        level: u8,
        depth: usize,
        /// The path holds a `text` (greedy) argument: nothing may follow it.
        greedy: bool,
    }
    impl Walk<'_> {
        fn node(&mut self, id: usize, words: &mut Vec<String>, path: Reach) {
            let Some(node) = self.tree.nodes.get(id) else {
                return;
            };
            let shown = || {
                let mut shown = words.join(" ");
                if !node.kind.name().is_empty() {
                    if !shown.is_empty() {
                        shown.push(' ');
                    }
                    shown.push_str(node.kind.name());
                }
                shown
            };
            let mut refuse = |why: String| self.refused.push((shown(), why));
            // A cycle of children (`addChild` on an ancestor) never ends: refused where it
            // closes, counted once, never unrolled into usages down to the depth limit (r5
            // re-review m3). A node reached twice by two paths (a shared child) is no cycle.
            if self.on_path.contains(&id) {
                return refuse(
                    "a cycle back to a node on its own path, which a usage can't end".into(),
                );
            }
            // A tree's depth is its registrations': a deep chain is counted, never cut off
            // silently (H10 in-game r4 review m5).
            if path.depth > MAX_USAGE_DEPTH {
                return refuse(format!("a path deeper than {MAX_USAGE_DEPTH} nodes"));
            }
            let mut level = path.level;
            match &node.requirement {
                None => {}
                // A level no source has: in the game nobody may run it; a usage would let an
                // owner (H10 in-game r4 review B4).
                Some(Requirement::Level(at)) if *at >= runtime::brigadier::NOBODY => {
                    return refuse("a permission level no source has (NOBODY)".into());
                }
                Some(Requirement::Level(at)) => level = level.max(*at),
                Some(Requirement::Predicate(_)) => {
                    return refuse("a requires predicate Decaf can't evaluate".into());
                }
            }
            if node.redirect.is_some() || node.modifier || node.fork {
                return refuse("a redirect or fork, which a usage can't hold".into());
            }
            let word = match &node.kind {
                NodeKind::Root => None,
                NodeKind::Literal(name) => Some(name.clone()),
                NodeKind::Argument { name, kind } => match usage_kind(kind) {
                    Some(kind) => Some(format!("<{name}:{kind}>")),
                    None => {
                        return refuse(format!(
                            "an argument of a type with no usage kind ({kind:?})"
                        ));
                    }
                },
            };
            if let Some(why) = grammar(&node.kind, words.is_empty(), path.greedy) {
                return refuse(why);
            }
            let pushed = word.is_some();
            if let Some(word) = word {
                words.push(word);
            }
            if node.command.is_some() && !words.is_empty() {
                let usage = words.join(" ");
                self.usages.push(if level == 0 {
                    crate::Command::new(&usage)
                } else {
                    crate::Command::op(&usage, level)
                });
            }
            let path = Reach {
                level,
                depth: path.depth + 1,
                greedy: path.greedy
                    || matches!(
                        node.kind,
                        NodeKind::Argument {
                            kind: ArgumentKind::Greedy,
                            ..
                        }
                    ),
            };
            self.on_path.push(id);
            for &child in &node.children {
                self.node(child, words, path);
            }
            self.on_path.pop();
            if pushed {
                words.pop();
            }
        }
    }
    let mut walk = Walk {
        tree,
        usages: Vec::new(),
        refused: Vec::new(),
        on_path: Vec::new(),
    };
    if !tree.nodes.is_empty() {
        walk.node(
            0,
            &mut Vec::new(),
            Reach {
                level: 0,
                depth: 0,
                greedy: false,
            },
        );
    }
    (walk.usages, walk.refused)
}

/// Sunrise's own root commands beside vanilla's (`is_session_tool` in
/// `crates/sunrise-command/src/vanilla.rs` at the SDK pin 814d486), which a mod usage never
/// merges into ([`grammar`]).
const SESSION_TOOLS: [&str; 2] = ["modprofile", "pregen"];

/// How deep a path [`usages`] follows before it leaves the rest out, counted.
const MAX_USAGE_DEPTH: usize = 64;

/// Why Sunrise's parser of a usage would refuse the word `kind` adds, `None` if it takes it
/// (H10 in-game r4 review B4). `first`: the word starts the usage; `after_text`: a `text`
/// argument came before it.
///
/// Mirrors `usage_nodes` in `crates/sunrise-gameplay-common/src/game/modding/native_server.rs`
/// at the SDK pin 814d486, which drops a usage it refuses with only a warning in the log
/// (`command_tree_for`), so each is left out and counted here instead:
///
/// - nothing after a `text` argument ("a text argument must be last");
/// - a literal must be a `command_word` (`native_server/argument_kinds.rs`): non-empty, of
///   `[a-z0-9_-]` only, with one leading `/` allowed on the first word. Brigadier's literals
///   (`pingwheel:server`, `Foo`) can hold anything;
/// - a usage starts with a literal ("a command starts with its name"): an argument directly
///   under the root is refused;
/// - an argument's name is the text before `:` inside `<...>`, and the usage is split on
///   whitespace: a name with `:` or whitespace in it would read as another kind or word. An
///   empty name (`<:word>`) splits as `("", "word")`, which `usage_nodes` takes, so it is taken
///   here too (r5 re-review m1; Brigadier takes one as well);
/// - an `integer(min,max)` or `long(min,max)` with the maximum below the minimum
///   (`bounded_parser` → `declared_bounds` in `native_server/argument_kinds.rs`: "the maximum is
///   below the minimum"). Brigadier 1.3.11's `IntegerArgumentType.integer(10, 5)` and
///   `LongArgumentType.longArg(10, 5)` check nothing (r5 re-review B4);
/// - a root named `modprofile` or `pregen`: Sunrise's own session tools. `base_root` in
///   `native_server.rs` refuses a mod usage under either root ("/{root} is the game's own
///   command", `sunrise_command::vanilla::is_session_tool`, `crates/sunrise-command/src/
///   vanilla.rs:613`), `pregen` only on a server that turned it on (`sunrise-pregen=true`,
///   `--pregen`), which Decaf can't see: left out either way (r5 re-review B4);
/// - a `resource:`/`resource_or_tag:` registry must be a `namespace:path` resource location
///   (`resource_parser`); [`usage_kind`] makes neither today, so it is not checked here.
///
/// Not refused there, so not here: a literal after a mandatory argument. `usage_nodes` refuses a
/// literal only after an *optional* (`[...]`) argument, which Decaf never writes; the SDK's
/// docs (`sunrise-mod-vocab/src/command/types.rs`) say words come first, but the parser at the
/// pin takes `decafa <n:integer(0,9)> more`.
fn grammar(kind: &NodeKind, first: bool, after_text: bool) -> Option<String> {
    let command_word = |word: &str| {
        let word = if first {
            word.strip_prefix('/').unwrap_or(word)
        } else {
            word
        };
        !word.is_empty()
            && word
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(c))
    };
    match kind {
        NodeKind::Root => None,
        _ if after_text => Some("a word after a text argument, which must be last".into()),
        NodeKind::Literal(word) if !command_word(word) => Some(format!(
            "a literal Sunrise's usages can't spell (`{word}`: a-z, 0-9, _ and - only)"
        )),
        NodeKind::Literal(word)
            if first && SESSION_TOOLS.contains(&word.strip_prefix('/').unwrap_or(word)) =>
        {
            Some(format!(
                "a root named as Sunrise's own /{} (a session tool no mod command merges into)",
                word.strip_prefix('/').unwrap_or(word)
            ))
        }
        NodeKind::Literal(_) => None,
        NodeKind::Argument { .. } if first => {
            Some("an argument as the command's name (a usage starts with a literal)".into())
        }
        NodeKind::Argument { name, .. }
            if name.contains(':') || name.contains(char::is_whitespace) =>
        {
            Some(format!(
                "an argument name Sunrise's usages can't spell (`{name}`)"
            ))
        }
        NodeKind::Argument {
            kind: ArgumentKind::Integer { min, max },
            ..
        } if min > max => Some(format!(
            "an integer argument whose maximum is below its minimum ({min} > {max})"
        )),
        NodeKind::Argument {
            kind: ArgumentKind::Long { min, max },
            ..
        } if min > max => Some(format!(
            "a long argument whose maximum is below its minimum ({min} > {max})"
        )),
        NodeKind::Argument { .. } => None,
    }
}

/// The usage kind (`sunrise_mod_vocab::Command`) that parses an argument as vanilla's client
/// would read its node: the same Brigadier parser with the same bounds. `None` where Sunrise
/// has no such kind, or its kind would send the client a different parser.
fn usage_kind(kind: &ArgumentKind) -> Option<String> {
    fn bounds<T: PartialEq + std::fmt::Display>(min: T, max: T, lowest: T, highest: T) -> String {
        match (min == lowest, max == highest) {
            (true, true) => String::new(),
            (low, high) => format!(
                "({},{})",
                if low { String::new() } else { min.to_string() },
                if high { String::new() } else { max.to_string() }
            ),
        }
    }
    Some(match kind {
        ArgumentKind::Bool => "boolean".into(),
        ArgumentKind::Integer { min, max } => {
            format!("integer{}", bounds(*min, *max, i32::MIN, i32::MAX))
        }
        ArgumentKind::Long { min, max } => {
            format!("long{}", bounds(*min, *max, i64::MIN, i64::MAX))
        }
        // `number` is an unbounded double (`DoubleArgumentType.doubleArg()`).
        ArgumentKind::Double { min, max } if *min == -f64::MAX && *max == f64::MAX => {
            "number".into()
        }
        ArgumentKind::Word => "word".into(),
        ArgumentKind::Quoted => "string".into(),
        ArgumentKind::Greedy => "text".into(),
        ArgumentKind::Entity {
            single: true,
            players: true,
        } => "player".into(),
        ArgumentKind::Entity {
            single: false,
            players: true,
        } => "players".into(),
        ArgumentKind::Entity {
            single: true,
            players: false,
        } => "entity".into(),
        ArgumentKind::Entity {
            single: false,
            players: false,
        } => "entities".into(),
        ArgumentKind::BlockPos => "block_pos".into(),
        // `vec3` is `Vec3Argument.vec3()`, which centres; `vec3_uncentered` is `vec3(false)`,
        // the same client parser.
        ArgumentKind::Vec3 { center: true } => "vec3".into(),
        ArgumentKind::Vec3 { center: false } => "vec3_uncentered".into(),
        ArgumentKind::GameProfile => "game_profile".into(),
        ArgumentKind::ColumnPos => "column_pos".into(),
        ArgumentKind::Dimension => "dimension".into(),
        ArgumentKind::Identifier => "id".into(),
        ArgumentKind::Item => "item".into(),
        // Vanilla's `ResourceArgument` (`minecraft:resource`) and `ResourceOrTagArgument`
        // (`minecraft:resource_or_tag`) check the id against the registry as they parse;
        // Sunrise's `resource:` and `resource_or_tag:` are the unchecked key parsers
        // (`minecraft:resource_key`, `minecraft:resource_or_tag_key`, `resource_parser` at the
        // pin 814d486). Another parser: no kind (H10 in-game r4 review m6). `Vec2` is left out
        // too: the interpreter's kind doesn't say whether it centres.
        _ => return None,
    })
}

mod command_dispatch;
pub(crate) use command_dispatch::run_command;
pub(crate) mod placement;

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
    use std::sync::atomic::AtomicU64;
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
thread_local! {
    static STOP_ORDER: std::cell::RefCell<Option<Arc<Mutex<Vec<String>>>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn trace_stop_hook() {
    STOP_ORDER.with_borrow(|log| {
        if let Some(log) = log {
            log.lock().unwrap().push("java_server_stopped".into());
        }
    });
}

#[cfg(test)]
mod tests {
    mod lifecycle;
    mod pack_roofs;
    mod placement;
    use super::*;

    use crate::runtime::brigadier::TreeNode;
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

    /// A pack of Fabric jars is taken when one of them has an entrypoint for the selected side; a pack with
    /// any other jar, or with no entrypoints for that side, is not.
    #[test]
    fn a_pack_of_fabric_jars_with_a_server_side_entrypoint_is_taken() {
        let main = fabric_jar(r#"{"main":["probe.Main"]}"#);
        let client = fabric_jar(r#"{"client":["probe.Client"]}"#);
        let pack = supported_pack(&[("a.jar".into(), main.clone())], false).unwrap();
        assert_eq!(pack.members.len(), 1);
        assert_eq!(
            (pack.members[0].file.as_str(), pack.members[0].id.as_str()),
            ("a.jar", "probe")
        );
        let two = [
            ("a.jar".into(), main.clone()),
            ("b.jar".into(), client.clone()),
        ];
        let pack = supported_pack(&two, false).unwrap();
        let files: Vec<_> = pack.members.iter().map(|m| m.file.as_str()).collect();
        assert_eq!(files, ["a.jar", "b.jar"]);
        assert!(pack.members.iter().all(|member| member.hooks.is_empty()));
        let none: Vec<JarFile> = Vec::new();
        assert!(
            supported_pack(&none, false)
                .err()
                .unwrap()
                .contains("no jar")
        );
        assert!(
            supported_pack(&[("c.jar".into(), client)], false)
                .err()
                .unwrap()
                .contains("no jar of the pack has a main or server entrypoint")
        );
        // A jar built for Fabric and NeoForge is a Fabric jar here, as Fabric Loader reads it.
        let dual = [("a.jar".into(), main.clone()), ("e.jar".into(), dual_jar())];
        assert!(
            !NativeJar::from_bytes(&dual[1].1)
                .unwrap()
                .neoforge_entrypoints
                .is_empty()
        );
        // Real Fabric Loader reads only `fabric.mod.json`: a jar that also ships NeoForge
        // entrypoints is taken (FallingTree, in greedy-188).
        let taken = supported_pack(&dual, false);
        assert!(
            taken.is_ok(),
            "a dual-loader jar is refused: {:?}",
            taken.as_ref().err()
        );
        let pack = taken.unwrap();
        let files: Vec<_> = pack.members.iter().map(|m| m.file.as_str()).collect();
        assert_eq!(files, ["a.jar", "e.jar"]);
        let mixed = [("a.jar".into(), main), ("d.jar".into(), empty_jar())];
        let refused = supported_pack(&mixed, false).err().unwrap();
        assert!(refused.contains("d.jar: not a Fabric jar"), "{refused}");
    }

    /// A multi-loader jar: Fabric metadata with no entrypoint of its own, NeoForge metadata, and
    /// a class annotated `@net.neoforged.fml.common.Mod` (FallingTree's shape).
    fn dual_jar() -> Vec<u8> {
        // The smallest annotated class: `dual/Entry`, public, extending `Object`, with no members
        // and one `RuntimeVisibleAnnotations` attribute holding `@Mod` with no elements. The jar
        // reader takes a NeoForge entrypoint from the class annotation, not from the pool.
        fn utf8(pool: &mut Vec<u8>, text: &str) {
            pool.push(1);
            pool.extend_from_slice(&(text.len() as u16).to_be_bytes());
            pool.extend_from_slice(text.as_bytes());
        }
        let mut pool = Vec::new();
        utf8(&mut pool, "dual/Entry"); // #1
        pool.extend_from_slice(&[7, 0, 1]); // #2 class #1
        utf8(&mut pool, "java/lang/Object"); // #3
        pool.extend_from_slice(&[7, 0, 3]); // #4 class #3
        utf8(&mut pool, "Lnet/neoforged/fml/common/Mod;"); // #5
        utf8(&mut pool, "RuntimeVisibleAnnotations"); // #6
        let mut class = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 52, 0, 7];
        class.extend_from_slice(&pool);
        // Public super class #2 extends #4; no interfaces, fields or methods; one attribute.
        class.extend_from_slice(&[0, 0x21, 0, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 1]);
        // #6, 6 bytes: one annotation of type #5 with no element-value pairs.
        class.extend_from_slice(&[0, 6, 0, 0, 0, 6, 0, 1, 0, 5, 0, 0]);
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("fabric.mod.json", options).unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"dual","version":"1.0.0"}"#)
            .unwrap();
        zip.start_file("META-INF/neoforge.mods.toml", options)
            .unwrap();
        zip.write_all(b"modLoader=\"javafml\"\nloaderVersion=\"[1,)\"\nlicense=\"MIT\"\n[[mods]]\nmodId=\"dual\"\n")
            .unwrap();
        zip.start_file("dual/Entry.class", options).unwrap();
        zip.write_all(&class).unwrap();
        zip.finish().unwrap().into_inner()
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
        // Retain the complete site in the report for the jar that declares the mixin.
        let failures = [
            "main probe.Main: java.lang.IllegalStateException: no".to_owned(),
            "bootstrap probe.Main#load: missing game class".to_owned(),
            "launch main probe.Main#start: missing game class".to_owned(),
            "main other.Init: java.lang.IllegalStateException: also no".to_owned(),
            "bootstrap a/b/C: refused".to_owned(),
            "bootstrap other.Init#load: refused".to_owned(),
        ];
        assert_eq!(declared_failures(&failures, &bytes), failures[..3]);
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
        // A player's use or attack fires inside the tick too (H10 in-game round 3).
        for event in [
            GameEvent::ServerTickStart,
            GameEvent::LevelTickStart,
            GameEvent::LevelTickEnd,
        ]
        .into_iter()
        .chain(embed::DECIDING_EVENTS)
        {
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

    #[test]
    fn embedded_fabric_inputs_preserve_loader_property_and_virtual_file_bytes() {
        use crate::runtime::Host;
        let scratch = Scratch::new("fabric-inputs");
        let discover = |extra: &[(&str, &str)]| {
            let mut env = env_of(&[
                ("JAVA_HOME", &scratch.home),
                (CLASS_PATH, "shims.jar"),
                (FACTS, &scratch.facts),
                (RESOLVER, "fabric-loader-0.20.1.jar"),
            ]);
            env.extend(env_of(extra));
            Config::discover_in(&|key| env.get(key).cloned()).map(|config| config.fabric)
        };
        assert!(discover(&[]).unwrap().is_empty());
        let raw = "core, c2me-base,core";
        let config = discover(&[
            (LOAD_LATE, raw),
            (
                CONFIG_FILES,
                r#"["vmp.properties=use_async_logging=false\n","c2me.toml=version = 3\n"]"#,
            ),
        ])
        .unwrap();
        assert_eq!(config.load_late.as_deref(), Some(raw));
        assert!(!config.use_server_arguments);
        let mut host = StdHost::default();
        config.seed(&mut host).unwrap();
        // The player's worlds are there and none of their files is supplied.
        assert!(host.io_file_unknown("/horizon/game/saves/New World/level.dat"));
        assert!(!host.io_file_unknown("/horizon/game/config/vmp.properties"));
        let bytes = host.persistent_io_state().2;
        assert_eq!(
            bytes["/horizon/game/config/vmp.properties"],
            b"use_async_logging=false\n"
        );
        assert_eq!(bytes["/horizon/game/config/c2me.toml"], b"version = 3\n");
        for bad in ["", "{}", r#"["../a=b"]"#, r#"["a=x","a=y"]"#] {
            assert!(discover(&[(CONFIG_FILES, bad)]).is_err(), "{bad}");
            assert!(discover(&[(SESSION_CONFIG_FILES, bad)]).is_err(), "{bad}");
        }
        // A folder needs an install view, which `fabric_config`'s own tests give it.
        for bad in [
            "",
            "{}",
            "packs",
            r#"["a/b"]"#,
            r#"["a","a"]"#,
            r#"["packs"]"#,
        ] {
            assert!(discover(&[(SESSION_FOLDERS, bad)]).is_err(), "{bad}");
        }
        let seed = r#"["one.toml=a=b"]"#;
        assert!(discover(&[(CONFIG_FILES, seed), (SESSION_CONFIG_FILES, seed)]).is_err());
        let config = discover(&[(SESSION_CONFIG_FILES, seed)]).unwrap();
        let mut host = StdHost::default();
        config.seed(&mut host).unwrap();
        assert_eq!(host.unknown_host_call_count(), 1);
        assert_eq!(
            host.persistent_io_state().2["/horizon/game/config/one.toml"],
            b"a=b"
        );
    }

    #[test]
    fn embedded_production_client_selects_the_same_side_before_and_after_resolution() {
        let client = [(
            "client.jar".into(),
            fabric_jar(r#"{"client":["probe.Client"]}"#),
        )];
        let server = [(
            "server.jar".into(),
            fabric_jar(r#"{"server":["probe.Server"]}"#),
        )];
        let config = |raw: &str| {
            let vars = env_of(&[(PRODUCTION_CLIENT, raw)]);
            fabric_inputs(&|key| vars.get(key).cloned())
        };
        let production = config("1").unwrap();
        assert_eq!(launch_kind(&production), "fabric-client");
        assert!(!production.use_server_arguments);
        assert!(supported_pack(&client, production.production_client).is_ok());
        assert!(supported_pack(&server, production.production_client).is_err());
        assert!(config("true").is_err());
        let play = config("play").unwrap();
        assert!(play.play_client && play.production_client);
        assert_eq!(
            production.client_unset(),
            &["fabric.development", "fabric.client.gametest"]
        );
        assert_eq!(
            play.client_unset(),
            &[
                "fabric.development",
                "fabric.client.gametest",
                "fabric-api.datagen",
                "fabric-api.datagen.output-dir",
                "fabric.client.gametest.testModResourcesPath",
                "fabric.client.gametest.disableJoinAsyncStackTraces"
            ]
        );
        assert!(config("0").unwrap().client_unset().is_empty());
        assert_eq!(launch_kind(&play), "fabric-client");
        assert_ne!(production.cache_key(), play.cache_key());
        let ordinary = config("0").unwrap();
        assert_eq!(launch_kind(&ordinary), "fabric");
        assert!(supported_pack(&client, ordinary.production_client).is_err());
        assert_ne!(production.cache_key(), ordinary.cache_key());
    }

    #[test]
    fn embedded_client_game_cwd_requires_a_client_and_an_explicit_declaration() {
        let read = |pairs: &[(&str, &str)]| {
            let vars = env_of(pairs);
            fabric_inputs(&|key| vars.get(key).cloned())
        };
        assert!(!read(&[]).unwrap().client_game_cwd);
        assert!(!read(&[(CLIENT_GAME_CWD, "0")]).unwrap().client_game_cwd);
        assert!(read(&[(CLIENT_GAME_CWD, "1")]).is_err());
        assert!(read(&[(PRODUCTION_CLIENT, "0"), (CLIENT_GAME_CWD, "1")]).is_err());
        for profile in ["1", "play"] {
            let client = (PRODUCTION_CLIENT, profile);
            let default = read(&[client]).unwrap();
            let off = read(&[client, (CLIENT_GAME_CWD, "0")]).unwrap();
            let on = read(&[client, (CLIENT_GAME_CWD, "1")]).unwrap();
            assert!(!default.client_game_cwd && !off.client_game_cwd && on.client_game_cwd);
            assert_eq!(default.cache_key(), off.cache_key());
            assert_ne!(default.cache_key(), on.cache_key());
            assert_eq!(default.client_unset(), on.client_unset());
            assert_eq!(launch_kind(&on), "fabric-client");
            for bad in ["", "true", "/horizon/game", " 1"] {
                assert!(read(&[client, (CLIENT_GAME_CWD, bad)]).is_err());
            }
        }
    }

    /// The CLI's rules under the embedded names. Every wrong input is an error before any JVM.
    #[test]
    fn embedded_client_version_and_install_view_need_the_production_client() {
        let scratch = Scratch::new("client-inputs");
        let at = |name: &str, bytes: &[u8]| {
            let path = scratch.root.join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_str().unwrap().to_owned()
        };
        let other = at("client.jar", &empty_jar());
        let view = at("install.txt", b"decaf-fabric-install 1\ndir .\ndir mods\n");
        let missing = scratch.root.join("missing").to_str().unwrap().to_owned();
        let read = |pairs: &[(&str, &str)]| {
            let env = env_of(pairs);
            fabric_inputs(&|key| env.get(key).cloned())
        };
        let refused = |pairs: &[(&str, &str)]| read(pairs).err().expect("an error");

        // A profile alone is what it was.
        for profile in ["0", "1", "play"] {
            let config = read(&[(PRODUCTION_CLIENT, profile)]).unwrap();
            assert!(config.client_version.is_none() && config.install_view.is_none());
        }
        let servers: [&[(&str, &str)]; 2] = [&[], &[(PRODUCTION_CLIENT, "0")]];
        for server in servers {
            let pairs = [server, &[(CLIENT_VERSION_JAR, other.as_str())]].concat();
            let error = refused(&pairs);
            assert!(error.contains("=1 or play"), "{error}");
        }
        for profile in ["1", "play"] {
            let client = (PRODUCTION_CLIENT, profile);
            let error = refused(&[client, (INSTALL_VIEW, &view)]);
            assert_eq!(
                error,
                format!("{INSTALL_VIEW} requires {CLIENT_VERSION_JAR}")
            );
            // The digest check is the CLI's: only the pinned client jar passes.
            let error = refused(&[client, (CLIENT_VERSION_JAR, &other), (INSTALL_VIEW, &view)]);
            assert!(
                error.starts_with(CLIENT_VERSION_JAR) && error.contains("pinned Fabric 26.3"),
                "{error}"
            );
            for path in ["", missing.as_str()] {
                assert!(refused(&[client, (CLIENT_VERSION_JAR, path)]).contains("(os error"));
            }
        }
    }

    /// A bad client input gives the pack back under `auto` and refuses it under `hotspot`.
    #[test]
    fn a_bad_client_input_declines_the_pack_before_the_jvm() {
        let scratch = Scratch::new("client-decline");
        for engine in ["auto", "hotspot"] {
            let name = format!("client-decline-{engine}.jar");
            let env = env_of(&[
                (ENGINE, engine),
                ("JAVA_HOME", &scratch.home),
                (CLASS_PATH, "shims.jar"),
                (FACTS, &scratch.facts),
                (RESOLVER, "fabric-loader-0.20.1.jar"),
                (PRODUCTION_CLIENT, "play"),
                (CLIENT_VERSION_JAR, &scratch.facts),
            ]);
            let mut state = State::default();
            let result = start_within(
                &mut state,
                vec![(name.clone(), fabric_jar(r#"{"client":["probe.Client"]}"#))],
                &[],
                Some("26.3"),
                &|key| env.get(key).cloned(),
                Duration::from_secs(5),
            );
            let auto = engine == "auto";
            let reason = match result {
                Err(declined) if auto => {
                    assert_eq!(declined.files.len(), 1);
                    assert!(state.refused.is_empty());
                    declined.reason
                }
                Ok(()) if !auto => state.refused[0].reason.clone().unwrap(),
                _ => panic!("{engine}: the wrong side took the pack"),
            };
            assert!(reason.contains(CLIENT_VERSION_JAR), "{reason}");
            assert_eq!(runs_on_interpreter(&name), auto);
            assert!(state.jars.is_empty());
        }
    }

    /// The names an install view is compared with. Without one, the copies are named as before.
    #[test]
    fn an_install_view_keeps_the_packs_own_file_names() {
        let named = |names: &[&str], view: bool| {
            let files: Vec<JarFile> = names.iter().map(|n| (n.to_string(), Vec::new())).collect();
            copy_names(&files, view)
        };
        assert_eq!(
            named(&["b.jar", "a.jar", "a.jar", "x/..\\y.jar"], false).unwrap(),
            ["0-b.jar", "1-a.jar", "2-a.jar", "3-x_.._y.jar"]
        );
        let own = ["b.jar", "0-a.jar", "with space+26.3.jar"];
        assert_eq!(named(&own, true).unwrap(), own);
        for bad in [
            &["a.jar", "a.jar"][..],
            &["x/a.jar"],
            &["/a.jar"],
            &["x\\a.jar"],
            &["a.jar/"],
            &[".."],
            &[""],
        ] {
            assert!(
                named(bad, true).unwrap_err().contains(INSTALL_VIEW),
                "{bad:?}"
            );
        }
    }

    /// One client jar through the real JVM with the pinned client and a listing whose `mods` holds
    /// `listed`: whether the pack was given back, and the reason it did not run.
    fn start_with_view(name: &str, listed: &str) -> (bool, String) {
        use sha2::{Digest, Sha256};
        let jar = fabric_jar(r#"{"client":["probe.Client"]}"#);
        let scratch = Scratch::new("install-view");
        let view = scratch.root.join("install.txt");
        let digest = format!("{:x}", Sha256::digest(&jar));
        let text =
            format!("decaf-fabric-install 1\ndir .\ndir mods\nfile {digest} mods/{listed}\n");
        std::fs::write(&view, text).unwrap();
        let client = required("DECAF_FABRIC_CLIENT_JAR");
        let env = |key: &str| match key {
            ENGINE => Some("auto".into()),
            PRODUCTION_CLIENT => Some("play".into()),
            CLIENT_VERSION_JAR => Some(client.clone()),
            INSTALL_VIEW => Some(view.clone().into_os_string()),
            _ => std::env::var_os(key),
        };
        let mut state = State::default();
        let files = vec![(name.to_owned(), jar)];
        let result = start_within(&mut state, files, &[], Some("26.3"), &env, START_BUDGET);
        shutdown();
        assert!(state.jars.is_empty());
        match result {
            Err(declined) => {
                assert!(state.refused.is_empty() && declined.files[0].0 == name);
                (true, declined.reason)
            }
            Ok(()) => (false, state.refused[0].reason.clone().unwrap()),
        }
    }

    /// Run in its own process: the check is `decaf.rt.FabricInstall`'s, in the JVM.
    #[test]
    #[ignore = "requires the configured HotSpot runtime, release shims, Fabric Loader, 26.3 client jar and Java 25"]
    fn auto_declines_an_install_view_of_another_pack_before_owning_it() {
        let name = "view-other.jar";
        let (given_back, reason) = start_with_view(name, "0-view-other.jar");
        assert!(given_back, "{reason}");
        assert!(
            reason.contains("Fabric install view: no line for launch jar mods/view-other.jar"),
            "{reason}"
        );
        assert!(runs_on_interpreter(name));
    }

    /// Run in its own process. The jar has no `probe.Client`, so the pack is HotSpot's and its one
    /// entrypoint fails.
    #[test]
    #[ignore = "requires the configured HotSpot runtime, release shims, Fabric Loader, 26.3 client jar and Java 25"]
    fn an_install_view_of_the_pack_lets_hotspot_own_it() {
        let name = "view-own.jar";
        let (given_back, reason) = start_with_view(name, name);
        assert!(!given_back, "{reason}");
        assert!(
            reason.contains("probe.Client") && !reason.contains("install view"),
            "{reason}"
        );
        assert!(!runs_on_interpreter(name));
    }

    /// Run in its own process. The VM is started but the pack never reaches the resolver.
    #[test]
    #[ignore = "requires the configured HotSpot runtime, release shims, Fabric Loader and Java 25"]
    fn auto_declines_play_property_conflicts_before_owning_the_pack() {
        let env = |key: &str| match key {
            ENGINE => Some("auto".into()),
            PRODUCTION_CLIENT => Some("play".into()),
            OPTIONS => Some("-Dfabric-api.datagen=".into()),
            _ => std::env::var_os(key),
        };
        let mut state = State::default();
        let name = "play-property-conflict.jar";
        let jars = vec![(
            name.to_owned(),
            fabric_jar(r#"{"client":["probe.Client"]}"#),
        )];
        let declined = start_within(&mut state, jars, &[], Some("26.3"), &env, START_BUDGET)
            .expect_err("auto must return the pack for interpretation");
        assert!(
            declined
                .reason
                .contains("requires fabric-api.datagen to be absent"),
            "{}",
            declined.reason
        );
        assert_eq!(declined.files.len(), 1);
        assert_eq!(declined.files[0].0, name);
        assert!(state.refused.is_empty() && state.jars.is_empty());
        assert!(runs_on_interpreter(name));
    }

    #[test]
    #[ignore = "requires the configured 198 client roots, production shims and Java 25"]
    fn configured_client_runs_on_the_embedded_owner() {
        configured_pack(true);
    }

    #[test]
    #[ignore = "requires the configured 198 server inputs, production shims and Java 25"]
    fn configured_server_runs_on_the_embedded_owner() {
        configured_pack(false);
    }

    fn start_configured_pack() -> State {
        configured();
        let paths = std::fs::read_to_string(required("DECAF_PACK_LIST")).unwrap();
        let files: Vec<JarFile> = paths
            .lines()
            .map(|file| {
                let path = Path::new(file);
                (
                    path.file_name().unwrap().to_str().unwrap().into(),
                    std::fs::read(path).unwrap(),
                )
            })
            .collect();
        assert_eq!(files.len(), 198);
        let mut state = State::default();
        if let Err(declined) = HotSpot.start_pack(&mut state, files, &[], Some("26.3")) {
            panic!("{}", declined.reason);
        }
        state
    }

    fn configured_pack(client: bool) {
        let state = start_configured_pack();
        shutdown();
        if let Some(property) = std::env::var_os("DECAF_EXPECT_PRESENT_PROPERTY") {
            let key = property.to_str().unwrap();
            assert_eq!(state.refused.len(), 198);
            assert!(state.refused.iter().all(|row| {
                row.reason
                    .as_deref()
                    .unwrap_or("")
                    .contains(&format!("requires {key} to be absent"))
            }));
            return;
        }
        let (side, selected, entries) = if client {
            ("CLIENT", 198, 383)
        } else {
            ("SERVER", 186, 229)
        };
        assert_eq!(
            state.refused.len(),
            198 - selected,
            "first refusal: {:?}",
            state.refused.first().and_then(|r| r.reason.as_ref())
        );
        assert_eq!(state.jars.len() + state.pack_members.len(), selected);
        let jar = &state.jars[0];
        // Worker and bootstrap failures have no entrypoint slot. Count them separately
        // and keep every failure visible, including a failed hook followed by a partial start.
        let worker_failures = jar
            .failures
            .iter()
            .filter(|f| f.starts_with("mod-thread "))
            .count();
        let bootstrap_failures = jar
            .failures
            .iter()
            .filter(|f| f.starts_with("bootstrap "))
            .count();
        let freeze_failures = jar
            .failures
            .iter()
            .filter(|f| f.starts_with("registry freeze: "))
            .count();
        let entry_failures =
            jar.failures.len() - worker_failures - bootstrap_failures - freeze_failures;
        assert_eq!(
            jar.stages_ran + entry_failures,
            entries,
            "failures: {}",
            serde_json::json!(&jar.failures)
        );
        assert_eq!(
            jar.failures.iter().any(|f| f.starts_with("client ")),
            client
        );
        assert_eq!(
            jar.failures.iter().any(|f| f.starts_with("server ")),
            !client
        );
        eprintln!(
            "Embedded {side}: {selected} roots, {} returned, {} failed ({worker_failures} mod-thread rows, {bootstrap_failures} bootstrap rows, {freeze_failures} freeze rows), {} unknown, {} registrations",
            jar.stages_ran,
            entry_failures,
            jar.host.unknown_host_call_count(),
            jar.host.registrations().len()
        );
        // These classes override a final method and extend a final class on
        // the shared surface. Neither can link without the selected access rows.
        if std::env::var_os("DECAF_ARCHIVE_MODE").is_none() {
            let blocked: Vec<_> = jar.failures.iter().filter(|f| {
                f.starts_with("main net.tslat.smartbrainlib.SmartBrainLib: ")
                    || f.starts_with("client de.ambertation.wover.entrypoint.client.LibWoverWorldGeneratorClient: ")
            }).collect();
            assert!(
                blocked.is_empty(),
                "selected class tweaker failed: {blocked:?}"
            );
        }
        eprintln!("Embedded failures: {}", serde_json::json!(&jar.failures));
        eprintln!(
            "Embedded counts: {}",
            serde_json::json!(jar.host.unknown_host_calls())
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

    #[test]
    fn pack_start_wait_is_explicit_and_bounded() {
        assert_eq!(
            start_budget(&|_| None, START_BUDGET),
            Ok(Duration::from_secs(60))
        );
        let read = |value: &str| {
            start_budget(
                &|key| (key == START_SECONDS).then(|| value.into()),
                START_BUDGET,
            )
        };
        for (text, seconds) in [
            ("1", 1),
            ("180", 180),
            ("300", 300),
            ("301", 301),
            ("600", 600),
        ] {
            assert_eq!(read(text), Ok(Duration::from_secs(seconds)));
        }
        for bad in ["", "0", "-1", "1.2", "601", "18446744073709551616"] {
            assert!(read(bad).unwrap_err().contains(START_SECONDS), "{bad}");
        }
    }

    #[test]
    fn start_progress_is_opt_in_and_bounded() {
        assert_eq!(progress_interval(&|_| None), Ok(None));
        let read = |value: &str| {
            progress_interval(&|key| (key == START_PROGRESS_SECONDS).then(|| value.into()))
        };
        for (text, seconds) in [("1", 1), ("10", 10), ("60", 60)] {
            assert_eq!(read(text), Ok(Some(Duration::from_secs(seconds))));
        }
        for bad in ["", "0", "-1", "1.5", "61", "on"] {
            assert!(
                read(bad).unwrap_err().contains(START_PROGRESS_SECONDS),
                "{bad}"
            );
        }
    }

    /// Reports are at least the interval apart and change neither the answer nor the deadline.
    #[test]
    fn a_reporting_wait_keeps_its_answer_and_deadline() {
        let every = Duration::from_millis(20);
        let budget = Duration::from_millis(110);

        let (sender, answer) = mpsc::channel::<u8>();
        let began = Instant::now();
        let mut reports = Vec::new();
        let late = wait_reporting(&answer, began + budget, Some(every), || {
            reports.push(began.elapsed());
        });
        assert_eq!(late, Err(RecvTimeoutError::Timeout));
        assert!(began.elapsed() >= budget);
        assert!((1..=5).contains(&reports.len()), "{reports:?}");
        assert!(reports[0] >= every, "{reports:?}");

        // Without the setting, the same wait and no report.
        let began = Instant::now();
        let quiet = wait_reporting(&answer, began + budget, None, || panic!("a report"));
        assert_eq!(quiet, Err(RecvTimeoutError::Timeout));
        assert!(began.elapsed() >= budget);

        // An answer that is there is taken with no report, even past the deadline.
        sender.send(7).unwrap();
        let ready = wait_reporting(&answer, Instant::now(), Some(every), || panic!("a report"));
        assert_eq!(ready, Ok(7));

        // One that comes after a report ends the wait.
        let far = Instant::now() + Duration::from_secs(60);
        let mut reported = 0;
        let answered = wait_reporting(&answer, far, Some(every), || {
            reported += 1;
            if reported == 2 {
                sender.send(8).unwrap();
            }
        });
        assert_eq!((answered, reported), (Ok(8), 2));

        drop(sender);
        let ended = wait_reporting(&answer, far, Some(every), || panic!("a report"));
        assert_eq!(ended, Err(RecvTimeoutError::Disconnected));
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

        let (result, state) = start(&[(START_SECONDS, "0")], main());
        assert!(
            result
                .expect_err("auto declines a bad wait")
                .reason
                .contains(START_SECONDS)
        );
        assert!(state.refused.is_empty() && state.jars.is_empty());
        let (result, state) = start(&[(ENGINE, "hotspot"), (START_SECONDS, "601")], main());
        assert!(result.is_ok());
        assert_eq!(state.refused.len(), 1);
        assert!(
            state.refused[0]
                .reason
                .as_deref()
                .unwrap()
                .contains(START_SECONDS)
        );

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
        install_mock_answering(listeners, if answer { usize::MAX } else { 0 })
    }

    /// [`install_mock`] that answers the first `answers` windows and keeps every later one.
    fn install_mock_answering(
        listeners: Vec<GameListener>,
        answers: usize,
    ) -> Arc<Mutex<Vec<String>>> {
        install_mock_with_stop_failure(listeners, answers, false)
    }

    fn install_mock_with_stop_failure(
        listeners: Vec<GameListener>,
        answers: usize,
        fail_first_stop: bool,
    ) -> Arc<Mutex<Vec<String>>> {
        install_mock_edges(listeners, answers, fail_first_stop, false)
    }

    fn install_mock_edges(
        listeners: Vec<GameListener>,
        answers: usize,
        fail_first_stop: bool,
        fail_before: bool,
    ) -> Arc<Mutex<Vec<String>>> {
        install_mock_observed(listeners, answers, fail_first_stop, fail_before, |_| {})
    }

    fn install_mock_observed(
        listeners: Vec<GameListener>,
        answers: usize,
        fail_first_stop: bool,
        fail_before: bool,
        mut observe: impl FnMut(&mut Fire) + Send + 'static,
    ) -> Arc<Mutex<Vec<String>>> {
        let mut answers = answers;
        let (jobs, inbox) = mpsc::channel::<Job>();
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&log);
        let thread = std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut seen_server = false;
            while let Ok(job) = inbox.recv() {
                match job {
                    Job::Fire(mut fire) => {
                        let waiting = fire.host.pending_client_tasks();
                        observe(&mut fire);
                        let drained = waiting.saturating_sub(fire.host.pending_client_tasks());
                        if let Some(edge) = &fire.boundary {
                            assert!(fire.slots.is_empty());
                            let snapshot = |levels: &Option<Arc<runtime::events::ServerLevels>>| {
                                format!("{:?}", levels.as_ref().map(|s| (s.epoch, &s.ordered)))
                            };
                            let label = match edge {
                                embed::ServerBoundary::Start { dedicated } => {
                                    format!("Start {{ dedicated: {dedicated} }}")
                                }
                                embed::ServerBoundary::Levels(levels) => {
                                    format!("Levels {}", snapshot(levels))
                                }
                                embed::ServerBoundary::BeforeStopped { dedicated, levels } => {
                                    format!(
                                        "BeforeStopped {{ dedicated: {dedicated}, levels: {} }}",
                                        snapshot(levels)
                                    )
                                }
                                embed::ServerBoundary::FailedBeforeStart { dedicated } => {
                                    format!("FailedBeforeStart {{ dedicated: {dedicated} }}")
                                }
                                embed::ServerBoundary::PlayerLeft(uuid) => {
                                    format!("PlayerLeft {uuid}")
                                }
                                embed::ServerBoundary::PlayerCloned {
                                    uuid,
                                    from,
                                    to,
                                    death,
                                } => format!("PlayerCloned {uuid} {from:?}->{to:?} {death}"),
                                embed::ServerBoundary::EndIntegrated => "EndIntegrated".to_owned(),
                            };
                            seen.lock().unwrap().push(label);
                        } else {
                            // A dedicated server's firing says so (H10 in-game r4 review B2).
                            seen.lock().unwrap().push(format!(
                                "{} {:?} collect={}{}",
                                fire.firing.event.name(),
                                fire.slots,
                                fire.collect,
                                if fire.firing.facade.dedicated {
                                    " dedicated"
                                } else {
                                    ""
                                }
                            ));
                        }
                        if answers == 0 {
                            kept.push(fire);
                            continue;
                        }
                        answers -= 1;
                        let Fire {
                            mut host,
                            slots,
                            mut firing,
                            reply,
                            ..
                        } = fire;
                        let mut boundary_error = None;
                        if let Some(edge) = fire.boundary {
                            if fail_before
                                && matches!(
                                    &edge,
                                    embed::ServerBoundary::BeforeStopped { .. }
                                        | embed::ServerBoundary::FailedBeforeStart { .. }
                                )
                            {
                                boundary_error = Some("test boundary failed".to_owned());
                                host.note_unknown_game_hook("hotspot: test boundary failed");
                            }
                            if matches!(edge, embed::ServerBoundary::Start { .. }) {
                                // Mirror the one real bridge count (proved in embed_ticks).
                                // Count starts even if the first server missed its stop.
                                if seen_server {
                                    host.note_unknown_game_hook(&format!(
                                        "hotspot: {}",
                                        runtime::SECOND_SERVER
                                    ));
                                }
                                seen_server = true;
                            } else if matches!(edge, embed::ServerBoundary::EndIntegrated) {
                                seen_server = true;
                            }
                        } else {
                            host.note_unknown_game_hook("hotspot: mock window");
                        }
                        // What a listener did to the firing comes back with it: one sound.
                        firing.sounds.push(runtime::SoundRecord::SeedDrawn {
                            dimension: "minecraft:overworld".into(),
                        });
                        // A firing whose answer decides: the first listener answers `SUCCESS`
                        // and stops the batch, as `embed::run_listeners` does.
                        let deciding = embed::DECIDING_EVENTS.contains(&firing.event);
                        let fail = fail_first_stop && firing.event == GameEvent::ServerStopped;
                        if deciding {
                            firing.interaction = Some("SUCCESS".into());
                            firing.cancelled = true;
                        }
                        let _ = reply.send(Fired {
                            boundary_error,
                            host,
                            firing,
                            outcomes: (0..slots.len() + drained)
                                .map(|at| {
                                    if fail && at == 0 {
                                        return Err("test STOPPED listener failed".to_owned());
                                    }
                                    Ok(match (deciding, at) {
                                        (true, 0) => ListenerRun {
                                            ran: true,
                                            stop: true,
                                        },
                                        (true, _) => ListenerRun::default(),
                                        _ => ListenerRun {
                                            ran: true,
                                            stop: false,
                                        },
                                    })
                                })
                                .collect(),
                            host_calls: 7,
                            listeners: Duration::from_micros(3),
                            collecting: Duration::ZERO,
                            legs: Legs::default(),
                            sent: Instant::now(),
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

    #[test]
    fn listener_omissions_distinguish_join_fields_and_preserve_charges() {
        let join = listener(GameEvent::PlayerJoin);
        let mut player = join.clone();
        player.source = "ServerPlayerEvents.JOIN".into();
        let start = listener(GameEvent::ServerStarting);
        let mut registered = runtime::events::GameListeners {
            listeners: vec![join.clone(), start.clone(), player, join],
            unsupported: BTreeMap::from([("Other.EVENT".into(), 4)]),
            ..Default::default()
        };
        let mut withheld = Vec::new();
        let mut row = JarRow::refused("probe.jar", "probe".into(), String::new());
        assert!(row.json().get("listener_omissions").is_none());
        row.listener_omissions = Some(Arc::new(filter_listeners(&mut registered, &mut withheld)));
        assert_eq!(registered.listeners, vec![start]);
        assert_eq!(withheld, ["listener for player_join not dispatched"; 3]);
        assert_eq!(
            row.json()["listener_omissions"],
            serde_json::json!({
                "withheld": [
                    {"event":"player_join", "source":"ServerPlayConnectionEvents.JOIN", "registrations":2},
                    {"event":"player_join", "source":"ServerPlayerEvents.JOIN", "registrations":1}
                ],
                "unsupported_by_source":{"Other.EVENT":4}
            })
        );
        let member = PackMember {
            file: "second.jar".into(),
            id: "second".into(),
            pack: "probe.jar".into(),
            failures: Vec::new(),
        };
        assert!(member.row(&row).json().get("listener_omissions").is_none());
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

    /// A pack whose entrypoints left `queued` tasks, with the host that holds them.
    fn pack_with_client_tasks(file: &str, queued: usize) -> LoadedJar {
        use crate::runtime::{Host, MethodRef};
        const CLIENT: &str = "net/minecraft/client/Minecraft";
        let method = |name: &str, descriptor: &str| MethodRef {
            owner: CLIENT.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let mut jar = pack_jar(file, Vec::new());
        jar.host.begin_client_entrypoints();
        jar.host.accept_client_tasks();
        let client = jar
            .host
            .invoke(&method("getInstance", &format!("()L{CLIENT};")), &[])
            .unwrap();
        let submit = method(
            "submit",
            "(Ljava/lang/Runnable;)Ljava/util/concurrent/CompletableFuture;",
        );
        for _ in 0..queued {
            jar.host
                .invoke_instance(&submit, &client, &[runtime::Value::Int(1)])
                .unwrap();
        }
        jar.host.finish_client_entrypoints();
        assert_eq!(jar.host.pending_client_tasks(), queued);
        jar.row.client_tasks = ClientTasks::queued(queued);
        jar.row.verdict = runtime::verdict::verdict(1, 0, queued);
        jar
    }

    /// `HorizonJava::client_tick_pre`'s body: a test has no `ClientHost`.
    fn client_tick_hook(java: &crate::HorizonJava) {
        if crate::engine::client_tasks_waiting() {
            crate::engine::client_tick(&mut java.lock().jars);
        }
    }

    /// The first client tick runs the queue in one window; no later one opens another. Until
    /// then the row is not clean and says what waits.
    #[test]
    fn the_first_client_tick_drains_submitted_tasks_once() {
        let _serial = serial();
        // The mock's owner thread runs no Java: it takes the queue as the drain would.
        let log = install_mock_observed(Vec::new(), usize::MAX, false, false, |fire| {
            while fire.host.take_client_task().is_some() {}
        });
        let java = crate::HorizonJava::default();
        java.lock()
            .jars
            .push(pack_with_client_tasks("tasks.jar", 2));
        {
            let state = java.lock();
            let row = &state.jars[0].row;
            assert_eq!(row.summary(), "ran-hollow, 2 client tasks not run");
            assert_eq!(row.json()["client_tasks"]["pending"], 2);
        }
        client_tick_hook(&java);
        client_tick_hook(&java);
        {
            let state = java.lock();
            let row = &state.jars[0].row;
            assert_eq!(row.verdict, "ran-clean");
            let tasks = row.client_tasks.as_ref().unwrap();
            assert_eq!(
                (tasks.queued, tasks.ran, tasks.pending, tasks.lost),
                (2, 2, 0, 0)
            );
        }
        shutdown();
        assert_eq!(
            *log.lock().unwrap(),
            ["client_tick_start [] collect=false", "shutdown"]
        );
    }

    /// A window that ends with tasks still queued leaves them pending, and one that never comes
    /// back leaves their outcome unknown on a refused row.
    #[test]
    fn a_client_tick_that_does_not_drain_is_never_clean() {
        let _serial = serial();
        install_mock(Vec::new(), true);
        let mut jar = pack_with_client_tasks("kept.jar", 1);
        client_tick_begins();
        client_tick(&mut jar);
        assert_eq!(jar.row.verdict, "ran-hollow");
        assert_eq!(jar.row.client_tasks.as_ref().unwrap().pending, 1);
        shutdown();

        install_mock(Vec::new(), false);
        let mut jar = pack_with_client_tasks("lost.jar", 1);
        client_tick_begins();
        client_tick_within(&mut jar, Duration::from_millis(20));
        assert_eq!(jar.row.verdict, "refused");
        let tasks = jar.row.client_tasks.as_ref().unwrap();
        assert_eq!((tasks.ran, tasks.pending, tasks.lost), (0, 0, 1));
        shutdown();

        // No JVM at all: nothing is sent, and the task is still reported.
        let mut jar = pack_with_client_tasks("gone.jar", 1);
        client_tick_begins();
        client_tick(&mut jar);
        assert_eq!(jar.row.verdict, "ran-hollow");
        assert_eq!(jar.row.client_tasks.as_ref().unwrap().pending, 1);
    }

    #[test]
    fn logout_retires_the_login_even_without_a_java_listener() {
        let _serial = serial();
        let log = install_mock(Vec::new(), true);
        let java = crate::HorizonJava::default();
        {
            let mut state = java.state.lock().unwrap();
            state.loaded = true;
            state.jars.push(pack_jar("leaving.jar", Vec::new()));
        }
        java.fire_bridged(
            None,
            crate::Lifecycle::Left(42),
            GameEvent::PlayerLeave,
            false,
            runtime::events::EventContext::default(),
            |_| true,
        );
        shutdown();
        assert_eq!(*log.lock().unwrap(), ["PlayerLeft 42", "shutdown"]);
    }

    /// Exercise the dispatch boundary as well as the isolated SDK and JVM reads.
    #[test]
    fn a_break_delivers_the_current_mode_and_snapshot_without_inventory() {
        use crate::live_menu_tests::{UUID, breaking_player_host};
        use runtime::events::{ClickedState, EventContext};
        use std::collections::BTreeSet;
        let _serial = serial();
        let event = GameEvent::BlockBreakBefore;
        let listeners = vec![listener(event)];
        let seen = Arc::new(Mutex::new(Vec::new()));
        let received = Arc::clone(&seen);
        install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
            if fire.boundary.is_none() {
                let ctx = &fire.firing.context;
                received.lock().unwrap().push((
                    ctx.player,
                    ctx.break_creative,
                    ctx.break_crouching,
                    ctx.break_tags.clone(),
                    ctx.break_snapshot.clone(),
                    ctx.held.is_some() || ctx.clicked.is_some(),
                ));
            }
        });
        let java = crate::HorizonJava::default();
        {
            let mut state = java.state.lock().unwrap();
            state.loaded = true;
            state.jars.push(pack_jar("break.jar", listeners));
        }
        let mut expected = Vec::new();
        for (player, mode, answer, text) in [
            (UUID, Some(true), Some(true), "minecraft:iron_block"),
            (UUID, Some(false), Some(false), "minecraft:oak_log[axis=y]"),
            (UUID, None, None, "minecraft:iron_block"),
            (UUID + 1, Some(true), None, "minecraft:iron_block"),
        ] {
            let pose = mode.map(|v| !v);
            let tags: Option<&[&str]> = match mode {
                Some(true) => Some(&["fallingtree-disabled"]),
                Some(false) => Some(&[]),
                None => None,
            };
            let mut host = breaking_player_host(mode, pose, tags);
            let snapshot = ClickedState::parse(text).unwrap();
            expected.push((
                Some(player),
                answer,
                answer.map(|v| !v),
                answer.and(tags).map(|tags| {
                    tags.iter()
                        .map(ToString::to_string)
                        .collect::<BTreeSet<_>>()
                }),
                Some(snapshot.clone()),
                false,
            ));
            java.fire_bridged(
                Some(&mut host),
                crate::Lifecycle::None,
                event,
                false,
                EventContext {
                    player: Some(player),
                    pos: Some([2, 65, 4]),
                    level: Some("minecraft:overworld".into()),
                    block: Some(snapshot.block.clone()),
                    break_snapshot: Some(snapshot),
                    ..EventContext::default()
                },
                |_| true,
            );
        }
        shutdown();
        assert_eq!(*seen.lock().unwrap(), expected);
    }

    /// The main hand travels as the break's own fact. `held`, which any listener's reads would
    /// answer from, stays empty.
    #[test]
    fn a_break_delivers_the_main_hand_apart_from_the_held_items() {
        use crate::live_menu_tests::{UUID, breaking_axe_host};
        use runtime::events::{Durability, EventContext};
        let _serial = serial();
        let event = GameEvent::BlockBreakBefore;
        let listeners = vec![listener(event)];
        let seen = Arc::new(Mutex::new(Vec::new()));
        let received = Arc::clone(&seen);
        install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
            if fire.boundary.is_none() {
                let ctx = &fire.firing.context;
                let hand = ctx.break_hand.as_ref();
                received.lock().unwrap().push((
                    hand.map(|hand| (hand.stack.item.clone(), hand.durability)),
                    ctx.held.is_some(),
                ));
            }
        });
        let java = crate::HorizonJava::default();
        {
            let mut state = java.state.lock().unwrap();
            state.loaded = true;
            state.jars.push(pack_jar("axe.jar", listeners));
        }
        for player in [UUID, UUID + 1] {
            java.fire_bridged(
                Some(&mut breaking_axe_host()),
                crate::Lifecycle::None,
                event,
                false,
                EventContext {
                    player: Some(player),
                    pos: Some([2, 65, 4]),
                    level: Some("minecraft:overworld".into()),
                    block: Some("minecraft:oak_log".into()),
                    ..EventContext::default()
                },
                |_| true,
            );
        }
        shutdown();
        let worn = Durability::Worn {
            max: 250,
            damage: 7,
        };
        assert_eq!(
            *seen.lock().unwrap(),
            [
                (Some(("minecraft:iron_axe".to_owned(), worn)), false),
                (None, false)
            ]
        );
    }

    /// JourneyMap asks every online player's `isShiftKeyDown()` at the tick's start, so the firing
    /// the pack receives carries both players' flags, read again for each tick.
    #[test]
    fn a_tick_start_carries_every_online_players_shift_key() {
        use crate::live_menu_tests::{GUEST, UUID, two_player_host};
        let _serial = serial();
        let listeners = vec![listener(GameEvent::ServerTickStart)];
        let seen = Arc::new(Mutex::new(Vec::new()));
        let keys = Arc::clone(&seen);
        install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
            if fire.boundary.is_none() {
                let facade = &fire.firing.facade;
                keys.lock().unwrap().push(facade.player_shift_keys.clone());
            }
        });
        let java = crate::HorizonJava::default();
        {
            let mut state = java.state.lock().unwrap();
            state.loaded = true;
            state.jars.push(pack_jar("shift.jar", listeners));
        }
        for flags in [
            [Some(true), Some(false)],
            [Some(false), Some(true)],
            [None, Some(true)],
        ] {
            let mut host = two_player_host(flags);
            java.fire_bridged(
                Some(&mut host),
                crate::Lifecycle::None,
                GameEvent::ServerTickStart,
                false,
                runtime::events::EventContext {
                    server_ticks: Some(true),
                    ..runtime::events::EventContext::default()
                },
                |_| true,
            );
        }
        shutdown();
        assert_eq!(
            *seen.lock().unwrap(),
            [
                BTreeMap::from([(UUID, true), (GUEST, false)]),
                BTreeMap::from([(UUID, false), (GUEST, true)]),
                BTreeMap::from([(GUEST, true)]),
            ]
        );
    }

    /// LibWoverStory asks every online player's `blockPosition()` as a tick ends, so the firing the
    /// pack receives carries both players' blocks, read again for each tick.
    #[test]
    fn a_tick_end_carries_every_online_players_block() {
        use crate::live_menu_tests::{GUEST, UUID, two_player_host_in};
        let _serial = serial();
        let listeners = vec![listener(GameEvent::ServerTickEnd)];
        let seen = Arc::new(Mutex::new(Vec::new()));
        let blocks = Arc::clone(&seen);
        install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
            if fire.boundary.is_none() {
                let facade = &fire.firing.facade;
                blocks
                    .lock()
                    .unwrap()
                    .push(facade.player_block_positions.clone());
            }
        });
        let java = crate::HorizonJava::default();
        {
            let mut state = java.state.lock().unwrap();
            state.loaded = true;
            state.jars.push(pack_jar("blocks.jar", listeners));
        }
        for blocks in [
            [Some([1, 2, 3]), Some([-4, -5, -6])],
            [Some([1, 2, 4]), Some([-4, -5, -6])],
            [None, Some([7, 8, 9])],
        ] {
            let mut host = two_player_host_in(blocks);
            java.fire_bridged(
                Some(&mut host),
                crate::Lifecycle::None,
                GameEvent::ServerTickEnd,
                false,
                runtime::events::EventContext {
                    server_ticks: Some(true),
                    ..runtime::events::EventContext::default()
                },
                |_| true,
            );
        }
        shutdown();
        assert_eq!(
            *seen.lock().unwrap(),
            [
                BTreeMap::from([(UUID, [1, 2, 3]), (GUEST, [-4, -5, -6])]),
                BTreeMap::from([(UUID, [1, 2, 4]), (GUEST, [-4, -5, -6])]),
                BTreeMap::from([(GUEST, [7, 8, 9])]),
            ]
        );
    }

    /// JourneyMap's next question of the same tick, `isInvisibleTo`: the firing the pack receives
    /// carries both players' own flags, read again for each tick.
    #[test]
    fn a_tick_start_carries_every_online_players_visibility() {
        use crate::live_menu_tests::{GUEST, UUID, invisible_players_host};
        let _serial = serial();
        let listeners = vec![listener(GameEvent::ServerTickStart)];
        let seen = Arc::new(Mutex::new(Vec::new()));
        let flags = Arc::clone(&seen);
        install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
            if fire.boundary.is_none() {
                let facts = &fire.firing.facade.player_visibility;
                let own = |uuid| facts.get(&uuid).map(|v| (v.spectator, v.invisible));
                flags.lock().unwrap().push([own(UUID), own(GUEST)]);
            }
        });
        let java = crate::HorizonJava::default();
        {
            let mut state = java.state.lock().unwrap();
            state.loaded = true;
            state.jars.push(pack_jar("visibility.jar", listeners));
        }
        let ticks = [
            [Some(true), Some(false)],
            [Some(false), Some(true)],
            [None, Some(true)],
        ];
        for invisible in ticks {
            let mut host = invisible_players_host(invisible);
            java.fire_bridged(
                Some(&mut host),
                crate::Lifecycle::None,
                GameEvent::ServerTickStart,
                false,
                runtime::events::EventContext {
                    server_ticks: Some(true),
                    ..runtime::events::EventContext::default()
                },
                |_| true,
            );
        }
        shutdown();
        let expected = ticks.map(|own| own.map(|invisible| Some((Some(false), invisible))));
        assert_eq!(*seen.lock().unwrap(), expected);
    }

    /// LibWoverStory asks `isSpectator()` as a tick ends: the firing the pack receives carries
    /// each online player's own mode, read again for each tick, and an unread one stays unread.
    #[test]
    fn a_tick_end_carries_every_online_players_spectator_mode() {
        use crate::live_menu_tests::{GUEST, UUID, spectating_players_host};
        let _serial = serial();
        let listeners = vec![listener(GameEvent::ServerTickEnd)];
        let seen = Arc::new(Mutex::new(Vec::new()));
        let modes = Arc::clone(&seen);
        install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
            if fire.boundary.is_none() {
                let facts = &fire.firing.facade.player_visibility;
                let own = |uuid| facts.get(&uuid).map(|v| v.spectator);
                modes.lock().unwrap().push([own(UUID), own(GUEST)]);
            }
        });
        let java = crate::HorizonJava::default();
        {
            let mut state = java.state.lock().unwrap();
            state.loaded = true;
            state.jars.push(pack_jar("spectator.jar", listeners));
        }
        let ticks = [
            [Some(true), Some(false)],
            [Some(false), Some(true)],
            [None, Some(true)],
        ];
        for spectators in ticks {
            let mut host = spectating_players_host(spectators);
            java.fire_bridged(
                Some(&mut host),
                crate::Lifecycle::None,
                GameEvent::ServerTickEnd,
                false,
                runtime::events::EventContext {
                    server_ticks: Some(true),
                    ..runtime::events::EventContext::default()
                },
                |_| true,
            );
        }
        shutdown();
        assert_eq!(*seen.lock().unwrap(), ticks.map(|own| own.map(Some)));
    }

    /// Wave 1220 P11: a clone hands each HotSpot jar Fabric's attachment transfer
    /// (`AttachmentTargetImpl.transfer` at `AFTER_RESPAWN`), from the life before the clone to
    /// the new one `cloned_life` already counted, and whether it was a death. A player with no
    /// earlier life in this session (life 0) has nothing to hand over, so no boundary.
    #[test]
    fn a_clone_hands_the_attachment_transfer_to_hotspot() {
        struct NoOriginal;
        impl crate::attachments::OriginalEntries for NoOriginal {
            fn entries(
                &self,
                _: &str,
                _: &[String],
            ) -> Result<BTreeMap<String, runtime::neoforge_attachments::StoreEntry>, String>
            {
                Ok(BTreeMap::new())
            }
        }
        let _serial = serial();
        let log = install_mock(Vec::new(), true);
        let java = crate::HorizonJava::default();
        {
            let mut state = java.state.lock().unwrap();
            state.loaded = true;
            state.jars.push(pack_jar("cloning.jar", Vec::new()));
            state.lives.insert(42, (2, 0));
        }
        let clone = |death| {
            java.fire_bridged(
                None,
                crate::Lifecycle::Cloned(42, death, &NoOriginal),
                GameEvent::PlayerCopy,
                false,
                runtime::events::EventContext::default(),
                |_| true,
            );
        };
        clone(true);
        java.state.lock().unwrap().lives.insert(42, (2, 1));
        clone(false);
        java.state.lock().unwrap().lives.insert(42, (2, 2));
        clone(true);
        shutdown();
        assert_eq!(
            *log.lock().unwrap(),
            [
                "PlayerCloned 42 (2, 0)->(2, 1) false",
                "PlayerCloned 42 (2, 1)->(2, 2) true",
                "shutdown"
            ]
        );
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
        tick_ended_within(&mut jar, None, &Arc::default(), Duration::from_secs(5));
        // Nothing ran since: no second one.
        tick_ended_within(&mut jar, None, &Arc::default(), Duration::from_secs(5));
        let mut end = firing(GameEvent::ServerTickEnd, Some(true));
        run_listeners_within(&mut jar, &[1], &mut end, Duration::from_secs(5));
        tick_ended_within(&mut jar, None, &Arc::default(), Duration::from_secs(5));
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

    /// H10 in-game r4 review B2: on a dedicated server, the collection point a tick's end runs
    /// alone (no listener of `END_SERVER_TICK`) is a firing of that server: the window carries
    /// the tick's facade, never `EventFacade::default()`'s integrated server, which
    /// `embed::run_listeners` read as a change of server and counted every tick.
    #[test]
    fn a_dedicated_ticks_lone_collection_point_names_the_dedicated_server() {
        let _serial = serial();
        let listeners = vec![listener(GameEvent::LevelTickStart)];
        let log = install_mock(listeners.clone(), true);
        let mut jar = pack_jar("dedicated-tick.jar", listeners);
        let facade = Arc::new(runtime::events::EventFacade {
            dedicated: true,
            ..runtime::events::EventFacade::default()
        });
        let mut tick = EventFiring::new(
            GameEvent::LevelTickStart,
            Arc::clone(&facade),
            runtime::events::EventContext {
                server_ticks: Some(true),
                ..runtime::events::EventContext::default()
            },
        );
        let outcomes = run_listeners_within(&mut jar, &[0], &mut tick, Duration::from_secs(5));
        assert!(outcomes.iter().all(Result::is_ok), "{outcomes:?}");
        tick_ended_within(&mut jar, None, &facade, Duration::from_secs(5));
        shutdown();
        assert_eq!(
            *log.lock().unwrap(),
            [
                "level_tick_start [0] collect=false dedicated",
                "server_tick_end [] collect=true dedicated",
                "shutdown",
            ]
        );
    }

    /// H10 in-game review m6: `lib.rs` hands a run of consecutive listeners of the HotSpot pack
    /// to the engine as one window, and what they did to the firing (its sounds) comes back
    /// recorded for the pack's jar.
    #[test]
    fn consecutive_listeners_of_the_pack_run_in_one_window_and_their_sounds_come_back() {
        let _serial = serial();
        let listeners = vec![
            listener(GameEvent::LevelTickStart),
            listener(GameEvent::LevelTickStart),
        ];
        let log = install_mock(listeners.clone(), true);
        let mut jars = vec![pack_jar("batched.jar", listeners)];
        let mut tick = firing(GameEvent::LevelTickStart, Some(true));
        let (counts, sounds) =
            crate::run_listeners_with_sounds(&mut jars, &[(0, 0), (0, 1)], &mut tick, &mut |_| {
                Err(None)
            });
        assert_eq!(counts, [(2, 0)]);
        assert_eq!(sounds.len(), 1);
        assert_eq!(sounds[0].0, 0);
        shutdown();
        assert_eq!(
            *log.lock().unwrap(),
            ["level_tick_start [0, 1] collect=false", "shutdown"]
        );
    }

    /// Listeners of an attack on an item frame run one window each. The mock's each answer
    /// `SUCCESS`; the first one's stands only when the game took what it wrote, and otherwise the
    /// next listener runs and decides.
    #[test]
    fn a_frame_write_the_game_did_not_take_does_not_cancel_the_attack() {
        use runtime::events::{EventContext, FacadeEntity, FacadeFrame, FrameWrite};
        let _serial = serial();
        let (plain, glow) = ("minecraft:item_frame", "minecraft:glow_item_frame");
        for (kind, write, taken, windows) in [
            (plain, FrameWrite::None, false, 1),
            (plain, FrameWrite::Invisible(true), true, 1),
            (plain, FrameWrite::Invisible(true), false, 2),
            (plain, FrameWrite::Refused, true, 2),
            (glow, FrameWrite::Invisible(true), true, 1),
            (glow, FrameWrite::Invisible(true), false, 2),
            (glow, FrameWrite::Refused, true, 2),
        ] {
            let listeners = vec![
                listener(GameEvent::AttackEntity),
                listener(GameEvent::AttackEntity),
            ];
            let log = install_mock(listeners.clone(), true);
            let mut jars = vec![pack_jar("frame-write.jar", listeners)];
            let mut attack = EventFiring::new(
                GameEvent::AttackEntity,
                Arc::default(),
                EventContext {
                    entity: Some(FacadeEntity {
                        id: 9,
                        kind: kind.into(),
                        level: None,
                    }),
                    frame: Some(FacadeFrame {
                        invisible: Some(false),
                        writable: true,
                        ..FacadeFrame::default()
                    }),
                    ..EventContext::default()
                },
            );
            // What the first listener leaves; the mock hands the firing back with it.
            attack.frame_write = write;
            let mut delivered = Vec::new();
            let (counts, _) = crate::run_listeners_with_sounds(
                &mut jars,
                &[(0, 0), (0, 1)],
                &mut attack,
                &mut |on| {
                    delivered.push(on);
                    if taken { Ok(()) } else { Err(Some(false)) }
                },
            );
            let expected: &[bool] = match write {
                FrameWrite::Invisible(_) => &[true],
                _ => &[],
            };
            assert_eq!(delivered, expected, "{write:?}");
            assert_eq!(counts, [(windows, 0)], "{write:?} {taken}");
            // The last listener that ran wrote nothing the game refused: its answer stands.
            assert!(attack.cancelled);
            assert_eq!(attack.interaction.as_deref(), Some("SUCCESS"));
            assert_eq!(attack.frame_write, FrameWrite::None);
            shutdown();
            let log = log.lock().unwrap();
            let seen = [
                "attack_entity [0] collect=false",
                "attack_entity [1] collect=false",
            ];
            assert_eq!(log[..windows], seen[..windows], "{write:?} {taken}");
            assert_eq!(log[windows..], ["shutdown"]);
        }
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

    /// H10 in-game review m6: the pack's row is the first root the real Fabric Loader selected,
    /// not the pack's first jar; every other selected jar is a member of it, and a root it did
    /// not select is refused. A start that ran nothing refuses every jar.
    #[test]
    fn the_packs_row_is_its_first_selected_root() {
        let files: Vec<JarFile> = vec![
            ("client.jar".into(), fabric_jar(r#"{"client":["c.C"]}"#)),
            ("a.jar".into(), fabric_jar(r#"{"main":["a.A"]}"#)),
            ("b.jar".into(), fabric_jar(r#"{"main":["b.B"]}"#)),
        ];
        let pack = supported_pack(&files, false).unwrap();
        let started = |ran| Started {
            reviewed_roofs: false,
            start: FabricStart {
                jar: NativeJar::from_bytes(&files[1].1).unwrap(),
                selected_roots: vec![1, 2],
                entrypoints: Vec::new(),
                ran,
                failures: vec!["main b.B: java.lang.IllegalStateException: no".into()],
                causes: vec![embed::FailureCause::Refused],
                nested_entrypoints: false,
                filtered_game_mixins: serde_json::Value::Null,
            },
            host: StdHost::default(),
            host_calls: 3,
            direct: None,
        };
        let Ok(Ran {
            jar,
            members,
            refused,
        }) = loaded(&pack, &files, started(1), &[])
        else {
            panic!("the pack ran");
        };
        assert_eq!(jar.row.file, "a.jar");
        assert_eq!(jar.row.host_calls, 3);
        assert!(jar.row.reason.as_deref().unwrap().contains("main b.B"));
        let members: Vec<_> = members
            .iter()
            .map(|m| (m.file.as_str(), m.pack.as_str()))
            .collect();
        assert_eq!(members, [("b.jar", "a.jar")]);
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].file, "client.jar");
        assert!(
            refused[0]
                .reason
                .as_deref()
                .unwrap()
                .contains("did not select it for the server")
        );
        let Err(rows) = loaded(&pack, &files, started(0), &[]) else {
            panic!("nothing ran");
        };
        let files: Vec<_> = rows.iter().map(|row| row.file.as_str()).collect();
        assert_eq!(files, ["a.jar", "client.jar", "b.jar"]);
        assert!(rows.iter().all(|row| row.verdict == "refused"));
    }

    /// H10 in-game review m6: a pack member's row is its pack's row as it stands when read,
    /// under its own file and id, and the report names its pack.
    #[test]
    fn a_pack_members_row_is_the_packs_as_it_stands() {
        let mut state = State::default();
        let mut jar = pack_jar("member-pack.jar", Vec::new());
        jar.row.reason = Some("entrypoint(s) failed: main b.B: no".into());
        let accepted = std::sync::Arc::make_mut(&mut jar.row.accepted);
        accepted.blocks.push("b:post".into());
        accepted.items.extend(["a:tool".into(), "b:post".into()]);
        accepted.item_fuels.push("b:post".into());
        jar.row.item_fuels.proven(1);
        jar.row.item_fuels.delivered();
        state.jars.push(jar);
        state.pack_members.push(PackMember {
            file: "member-b.jar".into(),
            id: "b".into(),
            pack: "member-pack.jar".into(),
            failures: vec!["main b.B: no".into()],
        });
        // A later change to the pack's row reaches the member's.
        state.jars[0].row.verdict = "refused";
        let rows: Vec<_> = state.member_rows().map(|(row, _)| row).collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].file.as_str(), rows[0].id.as_str()),
            ("member-b.jar", "b")
        );
        assert_eq!(rows[0].verdict, "refused");
        let reason = rows[0].reason.as_deref().unwrap();
        assert!(
            reason.contains("in one pack with member-pack.jar"),
            "{reason}"
        );
        assert!(
            reason.contains("its own entrypoint(s) failed: main b.B: no"),
            "{reason}"
        );
        assert!(
            reason.contains("the pack: entrypoint(s) failed"),
            "{reason}"
        );
        let report = crate::report_json(&state, &crate::client::State::default());
        let member = report["jars"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["file"] == "member-b.jar")
            .unwrap();
        assert_eq!(member["pack"], "member-pack.jar");
        assert_eq!(member["verdict"], "refused");
        assert_eq!(member["content"]["blocks"], 1);
        assert_eq!(member["content"]["items"], 2);
        assert!(member["content"].get("accepted").is_none());
        let primary = &report["jars"][0];
        assert_eq!(primary["file"], member["pack"]);
        assert_eq!(
            primary["content"]["accepted"],
            serde_json::json!({
                "blocks": ["b:post"],
                "items": ["a:tool", "b:post"],
                "item_fuels": ["b:post"]
            })
        );
        // A member whose pack is gone has no row.
        state.jars.clear();
        assert_eq!(state.member_rows().count(), 0);
    }

    /// H10 in-game review m2: only the jars the real Fabric Loader selected for the server have
    /// their game hooks counted; a client-only root runs nothing there.
    #[test]
    fn only_selected_jars_count_their_game_hooks() {
        let member = |file: &str, hooks: &[&str]| {
            let tally = game_hooks::Tally {
                bound: 1,
                unbound: hooks.len() - 1,
                ..game_hooks::Tally::default()
            };
            Member {
                file: file.into(),
                id: file.into(),
                hooks: hooks.iter().map(|hook| (*hook).to_owned()).collect(),
                tally,
            }
        };
        let pack = Pack {
            client: false,
            members: vec![
                member("server.jar", &["game hook a not bound"]),
                member(
                    "client.jar",
                    &["game hook b not bound", "game hook c not bound"],
                ),
            ],
        };
        let (hooks, tally) = pack.hooks_of(&BTreeSet::from([0]));
        assert_eq!(hooks, ["game hook a not bound"]);
        assert_eq!((tally.bound, tally.unbound), (0, 1));
        let (hooks, tally) = pack.hooks_of(&BTreeSet::from([0, 1]));
        assert_eq!(hooks.len(), 3);
        assert_eq!(tally.unbound, 3);
    }

    /// H10 in-game r4 M2: an integrated server's stop always reaches the owner thread, as a
    /// `SERVER_STOPPED` window, so the bridge lets that server's Java object go
    /// (`embed::server_boundary` → `bridge::State::end_server`) even when the pack has no listener
    /// of it. A dedicated server's stop sends none: its process ends.
    #[test]
    fn an_integrated_server_stop_always_reaches_the_owner_thread() {
        let _serial = serial();
        let log = install_mock(Vec::new(), true);
        let mut jar = pack_jar("server-stopped.jar", Vec::new());
        server_stopped_within(&mut jar, true, Duration::from_secs(5));
        server_stopped_within(&mut jar, false, Duration::from_secs(5));
        shutdown();
        assert_eq!(*log.lock().unwrap(), ["EndIntegrated", "shutdown"]);
        // No JVM: nothing to send, and nothing fails.
        server_stopped_within(&mut jar, false, Duration::from_secs(5));
        assert_eq!(jar.row.verdict, "ran-clean", "{}", jar.row);
    }

    /// H10 in-game review M1: the client pass runs no Java of a jar HotSpot holds; it refuses it.
    #[test]
    fn the_client_pass_runs_no_java_of_a_pack_on_hotspot() {
        not_interpreted().insert("client-on-hotspot.jar".into());
        let mut client = crate::client::State::default();
        client.set_fixture_files(vec![(
            "client-on-hotspot.jar".into(),
            fabric_jar(r#"{"main":["probe.Main"],"client":["probe.Client"]}"#),
        )]);
        client.ensure_loaded_with_version(None);
        let rows: Vec<_> = client.report_rows().collect();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["verdict"], "refused", "{rows:?}");
        assert_eq!(
            rows[0]["reason"],
            crate::client::CLIENT_ON_HOTSPOT,
            "{rows:?}"
        );
    }

    /// H10 in-game r4 M3: under `DECAF_ENGINE=hotspot` the client pass claims no jar, even when
    /// it runs before the server's start (a client-first hook order): it refuses it as a jar of
    /// a HotSpot pack, and the start that follows still takes the pack (nothing is reserved for
    /// the interpreter). Under `auto` a client pass that runs first claims the jar, as before.
    #[test]
    fn under_decaf_engine_hotspot_a_client_pass_that_runs_first_claims_nothing() {
        let _serial = serial();
        let required = env_of(&[(ENGINE, "hotspot")]);
        let required = |key: &str| required.get(key).cloned();
        let files = vec![(
            "client-first-required.jar".to_owned(),
            fabric_jar(r#"{"main":["probe.Main"],"client":["probe.Client"]}"#),
        )];
        assert!(!client_claim_in("client-first-required.jar", &required));
        assert!(runs_on_interpreter("client-first-required.jar"));
        // Nothing claimed: the HotSpot start's reservation goes through.
        assert_eq!(reserve(&files), Ok(()));
        release(&files);
        // `auto` (and an unknown value, which declines HotSpot) leaves the claim as it was.
        for engine in ["auto", "nonsense"] {
            let auto = env_of(&[(ENGINE, engine)]);
            assert!(client_claim_in(
                &format!("client-first-{engine}.jar"),
                &|key| auto.get(key).cloned()
            ));
        }
    }

    /// H10 in-game review M1: a pack whose jar the client pass already ran on the interpreter is
    /// not started on HotSpot: the engine declines it before any of its Java runs there, and the
    /// jar stays the interpreter's.
    #[test]
    fn hotspot_does_not_take_a_pack_the_client_pass_ran() {
        let _serial = serial();
        assert!(client_claim("client-first.jar"));
        let scratch = Scratch::new("client-first");
        let env = env_of(&[
            ("JAVA_HOME", scratch.home.as_str()),
            (CLASS_PATH, "shims.jar"),
            (FACTS, scratch.facts.as_str()),
            (RESOLVER, "fabric-loader-0.20.1.jar"),
        ]);
        let mut state = State::default();
        let result = start_within(
            &mut state,
            vec![(
                "client-first.jar".into(),
                fabric_jar(r#"{"main":["probe.Main"]}"#),
            )],
            &[],
            None,
            &|key| env.get(key).cloned(),
            Duration::from_secs(30),
        );
        let reason = result.expect_err("declined").reason;
        assert!(
            reason.contains("the client pass already ran client-first.jar"),
            "{reason}"
        );
        assert!(owner_slot().is_none());
        assert!(runs_on_interpreter("client-first.jar"));
        // And the other way round: a jar HotSpot holds is not the client pass's.
        not_interpreted().insert("hotspot-first.jar".into());
        assert!(!client_claim("hotspot-first.jar"));
    }

    /// H10 in-game review M3: once the game thread stopped waiting for `ready` (the start's
    /// budget passed, the pack is refused), the owner thread starts nothing.
    #[test]
    fn nothing_starts_once_the_game_thread_stopped_waiting() {
        let (ready, answer) = mpsc::channel();
        let ran = start_if_awaited(&ready, || "started");
        assert_eq!(ran, Some("started"));
        assert_eq!(answer.try_recv(), Ok(Ok(())));
        drop(answer);
        let mut started = false;
        assert_eq!(start_if_awaited(&ready, || started = true), None);
        assert!(!started);
    }

    /// `dispatcher.register(Commands.literal(name).executes(…))` in `host`, as a jar's
    /// registration callback records it: the dispatcher is the one the event hands its listeners.
    fn register_test_command(host: &mut StdHost, name: &str) {
        let mut firing = EventFiring::new(
            GameEvent::RegisterCommands,
            Arc::default(),
            runtime::events::EventContext::default(),
        );
        let listener =
            GameListener::fabric_in_jvm(GameEvent::RegisterCommands, runtime::Value::Int(0))
                .unwrap();
        let call = listener.enter(&mut firing, host).unwrap().unwrap();
        let dispatcher = call.arguments[0].clone();
        let method = |owner: &str, name: &str, descriptor: &str| runtime::MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let builder = "com/mojang/brigadier/builder/LiteralArgumentBuilder";
        let literal = host
            .brigadier_invoke(
                &method(
                    "net/minecraft/commands/Commands",
                    "literal",
                    "(Ljava/lang/String;)Lcom/mojang/brigadier/builder/LiteralArgumentBuilder;",
                ),
                &[runtime::Value::Ref(Some(name.into()))],
            )
            .unwrap()
            .unwrap();
        host.brigadier_call(
            &method(
                builder,
                "executes",
                "(Lcom/mojang/brigadier/Command;)Lcom/mojang/brigadier/builder/ArgumentBuilder;",
            ),
            &literal,
            &[runtime::callback_test_token("run")],
        )
        .unwrap()
        .unwrap();
        host.brigadier_call(
            &method(
                "com/mojang/brigadier/CommandDispatcher",
                "register",
                "(Lcom/mojang/brigadier/builder/LiteralArgumentBuilder;)\
                 Lcom/mojang/brigadier/tree/LiteralCommandNode;",
            ),
            &dispatcher,
            &[literal],
        )
        .unwrap()
        .unwrap();
        listener.leave(call, &mut firing, host);
    }

    /// H10 in-game review m4: `register_commands` translates no command of a HotSpot pack for
    /// the interpreter, though its host holds a command tree; the same jar on the interpreter
    /// would have its command translated.
    #[test]
    fn a_hotspot_packs_commands_are_never_translated_for_the_interpreter() {
        let _serial = serial();
        let mut jar = pack_jar("commands.jar", Vec::new());
        register_test_command(&mut jar.host, "demo");
        assert_eq!(jar.host.command_tree().roots().count(), 1);
        let (native, commands, refused) = crate::interpreter_commands(&mut jar);
        assert_eq!((native.len(), commands.len(), refused), (0, 0, 0));
        not_interpreted().remove("commands.jar");
        let (native, _, refused) = crate::interpreter_commands(&mut jar);
        assert!(
            native.len() + refused > 0,
            "the interpreter translates the tree"
        );
    }

    /// H10 in-game round 3: Sunrise fires the level tick hooks only for the levels it doesn't
    /// leave idle (`select_tick_levels`), where vanilla's tick body ticks every level and Fabric
    /// fires around each. Every level the pack's listeners missed is counted, one per listener
    /// and event; a tick vanilla doesn't run counts none, and each tick starts its record over.
    #[test]
    fn a_level_sunrise_left_idle_counts_its_tick_listeners() {
        let _serial = serial();
        let listeners = vec![
            listener(GameEvent::LevelTickStart),
            listener(GameEvent::LevelTickStart),
            listener(GameEvent::LevelTickEnd),
        ];
        let _log = install_mock(listeners.clone(), true);
        let mut jar = pack_jar("idle.jar", listeners);
        let budget = Duration::from_secs(5);
        let levels = [
            "minecraft:overworld",
            "minecraft:the_nether",
            "minecraft:the_end",
        ]
        .map(String::from);
        let fire = |jar: &mut LoadedJar, event, slots: &[usize], level: &str| {
            let mut tick = firing(event, Some(true));
            tick.context.level = Some(level.to_owned());
            let outcomes = run_listeners_within(jar, slots, &mut tick, budget);
            assert!(outcomes.iter().all(Result::is_ok), "{outcomes:?}");
        };
        let key = |event: &str, level: &str| {
            format!(
                "bridge: hotspot: listener for {event} not dispatched: Sunrise left the level \
                 {level} idle"
            )
        };
        // Sunrise ticked the Overworld; the End's START fired too, but not its END.
        fire(&mut jar, GameEvent::LevelTickStart, &[0, 1], &levels[0]);
        fire(&mut jar, GameEvent::LevelTickEnd, &[2], &levels[0]);
        fire(&mut jar, GameEvent::LevelTickStart, &[0, 1], &levels[2]);
        tick_ended_within(&mut jar, Some(&levels), &Arc::default(), budget);
        assert_eq!(counted(&jar.host, &key("level_tick_start", &levels[0])), 0);
        assert_eq!(counted(&jar.host, &key("level_tick_start", &levels[1])), 2);
        assert_eq!(counted(&jar.host, &key("level_tick_start", &levels[2])), 0);
        assert_eq!(counted(&jar.host, &key("level_tick_end", &levels[1])), 1);
        assert_eq!(counted(&jar.host, &key("level_tick_end", &levels[2])), 1);
        assert_eq!(dispatch_stats().unwrap().idle_levels, 4);
        // A tick vanilla doesn't run the body of counts nothing.
        tick_ended_within(&mut jar, None, &Arc::default(), budget);
        assert_eq!(dispatch_stats().unwrap().idle_levels, 4);
        // The next tick starts over: what ticked last tick is no tick of this one.
        fire(&mut jar, GameEvent::LevelTickStart, &[0, 1], &levels[0]);
        fire(&mut jar, GameEvent::LevelTickEnd, &[2], &levels[0]);
        tick_ended_within(&mut jar, Some(&levels), &Arc::default(), budget);
        assert_eq!(counted(&jar.host, &key("level_tick_start", &levels[1])), 4);
        assert_eq!(counted(&jar.host, &key("level_tick_start", &levels[2])), 2);
        assert_eq!(counted(&jar.host, &key("level_tick_end", &levels[2])), 2);
        assert_eq!(dispatch_stats().unwrap().idle_levels, 10);
        shutdown();
    }

    /// H10 in-game round 3: a HotSpot listener whose answer decides stops the firing there:
    /// the rest of its batch doesn't run, and neither does any later listener of another jar
    /// (`lib.rs`'s `run_listeners`), as Fabric's invoker stops at the first deciding answer. The
    /// answer comes back in the firing.
    #[test]
    fn a_deciding_hotspot_listener_stops_the_whole_firing() {
        let _serial = serial();
        let listeners = vec![listener(GameEvent::UseBlock), listener(GameEvent::UseBlock)];
        let log = install_mock(listeners.clone(), true);
        let pack = pack_jar("deciding.jar", listeners);
        // A jar the interpreter runs, whose listener would fail if it ran: its receiver is no
        // object.
        let mut later = pack_jar("later.jar", vec![listener(GameEvent::UseBlock)]);
        not_interpreted().remove("later.jar");
        later.row.id = "later".into();
        let mut jars = vec![pack, later];
        let mut use_block = firing(GameEvent::UseBlock, None);
        let counts = crate::run_listeners(&mut jars, &[(0, 0), (0, 1), (1, 0)], &mut use_block);
        assert_eq!(counts, [(1, 0), (0, 0)]);
        assert!(use_block.cancelled);
        assert_eq!(use_block.interaction.as_deref(), Some("SUCCESS"));
        assert_eq!(*log.lock().unwrap(), ["use_block [0, 1] collect=false"]);
        shutdown();
    }

    /// H10 in-game review B2: a window that never answers keeps the host on the owner thread.
    /// What the pack counted before it stays counted in the host the game thread keeps (the
    /// report's `counted_since_start`), the lost window's listener is counted, and so is every
    /// later one, after the loss and after shutdown. A tick vanilla skips counts nothing, lost
    /// JVM or not (review m3).
    #[test]
    fn a_lost_host_keeps_its_counts_and_counts_what_the_pack_did_not_get() {
        let _serial = serial();
        let listeners = vec![listener(GameEvent::LevelTickStart)];
        let log = install_mock_answering(listeners.clone(), 1);
        let mut jar = pack_jar("lost.jar", listeners);
        let budget = Duration::from_millis(200);
        let mut tick = firing(GameEvent::LevelTickStart, Some(true));
        let outcomes = run_listeners_within(&mut jar, &[0], &mut tick, budget);
        assert!(outcomes[0].is_ok(), "{outcomes:?}");
        // The second tick's window never answers.
        let mut tick = firing(GameEvent::LevelTickStart, Some(true));
        let outcomes = run_listeners_within(&mut jar, &[0], &mut tick, budget);
        assert!(outcomes[0].is_err());
        assert_eq!(jar.row.verdict, "refused");
        let key = |why: &str| {
            format!("bridge: hotspot: listener for level_tick_start not dispatched: {why}")
        };
        assert_eq!(counted(&jar.host, "bridge: hotspot: mock window"), 1);
        assert_eq!(counted(&jar.host, &key(LOST_IN_WINDOW)), 1);
        // A tick vanilla skips is no lost listener.
        let mut skipped = firing(GameEvent::LevelTickStart, Some(false));
        let outcomes = run_listeners_within(&mut jar, &[0], &mut skipped, budget);
        assert_eq!(outcomes, [Ok(ListenerRun::default())]);
        assert_eq!(dispatch_stats().unwrap().not_dispatched, 1);
        let mut tick = firing(GameEvent::LevelTickStart, Some(true));
        run_listeners_within(&mut jar, &[0], &mut tick, budget);
        assert_eq!(counted(&jar.host, &key(LOST)), 1);
        assert_eq!(dispatch_stats().unwrap().not_dispatched, 2);
        shutdown();
        let mut tick = firing(GameEvent::LevelTickStart, Some(true));
        run_listeners_within(&mut jar, &[0], &mut tick, budget);
        assert_eq!(counted(&jar.host, &key(STOPPED)), 1);
        // The report's view: every count since the start, the one before the loss included.
        let since = crate::counted_since(&jar.host, &jar.row.counted_baseline);
        assert_eq!(
            since.get("bridge: hotspot: mock window"),
            Some(&1),
            "{since:?}"
        );
        assert_eq!(since.len(), 4, "{since:?}");
        assert_eq!(
            *log.lock().unwrap(),
            [
                "level_tick_start [0] collect=false",
                "level_tick_start [0] collect=false"
            ]
        );
    }

    /// H10 in-game review B2: a pack that read clean and gets a firing after the JVM shut down
    /// is refused and the listener counted (mod-integration.md, "Shutdown"); a firing with no
    /// listener of the pack changes nothing.
    #[test]
    fn a_firing_after_shutdown_refuses_the_pack_and_is_counted() {
        let _serial = serial();
        let listeners = vec![listener(GameEvent::ServerStopping)];
        install_mock(listeners.clone(), true);
        let mut jar = pack_jar("after-shutdown.jar", listeners);
        shutdown();
        let mut none = firing(GameEvent::ServerStopping, None);
        run_listeners_within(&mut jar, &[], &mut none, Duration::from_secs(5));
        assert_eq!(jar.row.verdict, "ran-clean");
        let mut stopping = firing(GameEvent::ServerStopping, None);
        let outcomes = run_listeners_within(&mut jar, &[0], &mut stopping, Duration::from_secs(5));
        assert!(outcomes[0].is_err());
        assert_eq!(jar.row.verdict, "refused");
        assert!(
            jar.row
                .reason
                .as_deref()
                .unwrap()
                .contains("after the JVM shut down")
        );
        assert_eq!(
            jar.host.unknown_host_calls(),
            [(
                format!("bridge: hotspot: listener for server_stopping not dispatched: {STOPPED}"),
                1
            )]
        );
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
            // A dedicated server's firing (`dispatch_server_stopped(_, true)`), as the mock
            // logs one since r4 review B2.
            [
                "FailedBeforeStart { dedicated: true }",
                "server_stopped [0] collect=true dedicated",
                "shutdown"
            ]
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

    #[test]
    fn direct_attach_switch_defaults_off_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("jdk");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("release"), "JAVA_VERSION=\"25.0.5\"\n").unwrap();
        let facts = dir.path().join("facts.txt");
        std::fs::write(&facts, "").unwrap();
        let base = |override_val: Option<&'static str>| {
            let home = home.clone();
            let facts = facts.clone();
            move |key: &str| -> Option<OsString> {
                match key {
                    "DECAF_JAVA_HOME" => Some(home.clone().into_os_string()),
                    CLASS_PATH => Some(OsString::from("rt.jar")),
                    FACTS => Some(facts.clone().into_os_string()),
                    RESOLVER => Some(OsString::from("loader.jar")),
                    DIRECT_ATTACH => override_val.map(OsString::from),
                    _ => None,
                }
            }
        };
        assert!(!Config::discover_in(&base(None)).unwrap().direct_attach);
        assert!(!Config::discover_in(&base(Some("0"))).unwrap().direct_attach);
        assert!(Config::discover_in(&base(Some("1"))).unwrap().direct_attach);
        assert!(Config::discover_in(&base(Some("true"))).is_err());
    }

    #[test]
    fn direct_attach_stack_floor_guards_small_stacks() {
        let small = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(has_direct_attach_stack)
            .unwrap()
            .join()
            .unwrap();
        assert!(!small, "512 KiB stack must fall back to decaf-jvm");
        let large = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(has_direct_attach_stack)
            .unwrap()
            .join()
            .unwrap();
        assert!(large, "8 MiB stack must satisfy DIRECT_ATTACH_STACK_FLOOR");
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
    /// release jars, Fabric resolver and full release shim set documented in the smoke test.
    /// Run alone because the test starts the process's one JVM.
    #[test]
    #[ignore = "requires Runes, Fabric API, Fabric Loader, Java 25 and release shims"]
    fn runes_starts_on_hotspot_with_the_interpreters_registrations() {
        let bytes = std::fs::read(required("DECAF_RUNES_JAR")).unwrap();
        // The interpreter starts a single root. The embedded JVM resolves the
        // actual pack, including the mandatory fabric-api dependency of Runes.
        let api = std::fs::read(required("DECAF_FABRIC_API_JAR")).unwrap();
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
            vec![
                ("runes-hotspot.jar".into(), bytes),
                ("fabric-api.jar".into(), api),
            ],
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
        // content code keeps the jar's Java off the interpreter. The HotSpot start also runs the
        // entrypoint of the nested bundle-api jar (`com.github.theredbrain.fabric.FabricMod`),
        // which the interpreter's root-only start never reaches. That one locks
        // `ContainerComponentManipulators#ALL_MANIPULATORS` and puts a row in it: two counted
        // reads and a counted write (docs/hotspot/bridge.md, "The container manipulator map").
        assert_eq!(on_hotspot.row.verdict, "ran-hollow");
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

    /// H10 in-game round 3, item 4 (measure only): where a dispatch window's time goes outside
    /// the listeners. Starts a real pack (`DECAF_PACK_LIST`, a file of jar paths, one per line)
    /// through `HotSpot::start_pack`, as the content phase does, then runs `DECAF_COST_TICKS`
    /// ticks (default 200) the way `lib.rs` fires them on a Sunrise server with one ticked
    /// level: START_SERVER_TICK, START_WORLD_TICK and END_WORLD_TICK for the Overworld,
    /// END_SERVER_TICK, then the tick's end with three server levels. Prints the dispatch
    /// summary, whose legs [`Legs`] splits. The firings carry an empty façade, so listeners that
    /// read the server meet misses the game would answer: the listener time differs from the
    /// game's, the legs around it don't. Starts the process's one JVM: run it alone, on a
    /// release build.
    #[test]
    #[ignore = "requires a Java 25 runtime, generated shims and a real pack"]
    fn a_real_packs_dispatch_windows_by_leg() {
        let list = std::fs::read_to_string(required("DECAF_PACK_LIST")).unwrap();
        let ticks: u64 = std::env::var("DECAF_COST_TICKS")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(200);
        configured();
        let files: Vec<JarFile> = list
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|path| {
                let path = Path::new(path.trim());
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read(path).unwrap())
            })
            .collect();
        let jars = files.len();
        let mut state = State::default();
        let begun = Instant::now();
        if let Err(declined) = HotSpot.start_pack(&mut state, files, &[], Some("26.3")) {
            panic!("the HotSpot engine declined the pack: {}", declined.reason);
        }
        eprintln!(
            "started {jars} jar(s) in {:?}: {} row(s), {} refused",
            begun.elapsed(),
            state.jars.len(),
            state.refused.len()
        );
        let jar = &mut state.jars[0];
        let slots = |jar: &LoadedJar, event: GameEvent| -> Vec<usize> {
            (0..jar.listeners.len())
                .filter(|&slot| jar.listeners[slot].event == event)
                .collect()
        };
        let budget = crate::JAR_BUDGET;
        let fire = |jar: &mut LoadedJar, event, level: Option<&str>, ticks: Option<bool>| {
            let slots = slots(jar, event);
            if slots.is_empty() {
                return;
            }
            let mut firing = firing(event, ticks);
            firing.context.level = level.map(str::to_owned);
            run_listeners_within(jar, &slots, &mut firing, budget);
        };
        let levels = [
            "minecraft:overworld",
            "minecraft:the_nether",
            "minecraft:the_end",
        ]
        .map(String::from);
        let membership = Arc::new(runtime::events::ServerLevels {
            epoch: 1,
            ordered: levels.iter().map(|id| (id.clone(), 0)).collect(),
        });
        server_boundary(jar, embed::ServerBoundary::Start { dedicated: false });
        server_boundary(jar, embed::ServerBoundary::Levels(Some(membership.clone())));
        for event in [GameEvent::ServerStarting, GameEvent::ServerStarted] {
            fire(jar, event, None, None);
        }
        let begun = Instant::now();
        for _ in 0..ticks {
            fire(jar, GameEvent::ServerTickStart, None, Some(true));
            fire(jar, GameEvent::LevelTickStart, Some(&levels[0]), Some(true));
            fire(jar, GameEvent::LevelTickEnd, Some(&levels[0]), Some(true));
            fire(jar, GameEvent::ServerTickEnd, None, Some(true));
            tick_ended_within(jar, Some(&levels), &Arc::default(), budget);
        }
        let ticking = begun.elapsed();
        let stats = dispatch_stats().unwrap();
        eprintln!(
            "{ticks} tick(s) in {ticking:?} ({:.1} us a tick); listeners per event: {:?}",
            ticking.as_secs_f64() * 1e6 / ticks as f64,
            embed::DISPATCHED_EVENTS
                .iter()
                .map(|&event| (event.name(), slots(jar, event).len()))
                .collect::<Vec<_>>()
        );
        eprintln!("{stats:?}");
        eprintln!("{}", dispatch_summary().unwrap());
        fire(jar, GameEvent::ServerStopping, None, None);
        server_boundary(
            jar,
            embed::ServerBoundary::BeforeStopped {
                dedicated: false,
                levels: Some(membership),
            },
        );
        fire(jar, GameEvent::ServerStopped, None, None);
        server_stopped_within(jar, false, budget);
        shutdown();
        assert!(stats.dispatched > 0);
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

    /// A node of a hand-built tree: `kind`, its children, whether it executes.
    fn node(kind: NodeKind, children: Vec<usize>, command: bool) -> TreeNode {
        TreeNode {
            kind,
            children,
            command: command.then_some(runtime::Value::Int(0)),
            requirement: None,
            redirect: None,
            modifier: false,
            fork: false,
            suggests: None,
        }
    }

    fn literal(name: &str) -> NodeKind {
        NodeKind::Literal(name.into())
    }

    fn argument(name: &str, kind: ArgumentKind) -> NodeKind {
        NodeKind::Argument {
            name: name.into(),
            kind,
        }
    }

    /// H10 in-game round 4: a HotSpot pack's Brigadier tree becomes Sunrise usages in the
    /// tree's order, words and arguments interleaved as the path has them, each argument the
    /// usage kind of the same client parser with the same bounds, and the highest level the path
    /// requires. A path Sunrise's usages can't hold as vanilla sends it is left out, with why: a
    /// predicate, a redirect, a type without a kind (a `float`, which `number` is not).
    #[test]
    fn a_brigadier_tree_becomes_the_usages_vanilla_would_send() {
        let mut nodes = vec![
            node(NodeKind::Root, vec![1, 7, 8, 11], false),
            // 1: decafa, and what it reaches.
            node(literal("decafa"), vec![2, 3, 5, 6], false),
            node(
                argument("n", ArgumentKind::Integer { min: 0, max: 9 }),
                vec![4],
                true,
            ),
            node(literal("own"), vec![], true),
            node(literal("more"), vec![], true),
            node(
                argument(
                    "who",
                    ArgumentKind::Entity {
                        single: true,
                        players: true,
                    },
                ),
                vec![],
                true,
            ),
            node(
                argument(
                    "f",
                    ArgumentKind::Float {
                        min: f32::MIN,
                        max: f32::MAX,
                    },
                ),
                vec![],
                true,
            ),
            // 7: da, a redirect to decafa.
            node(literal("da"), vec![], false),
            // 8: shared, merged from two mods.
            node(literal("shared"), vec![9, 10], true),
            node(literal("a"), vec![], true),
            node(
                argument(
                    "big",
                    ArgumentKind::Long {
                        min: 0,
                        max: i64::MAX,
                    },
                ),
                vec![],
                true,
            ),
            // 11: an operator command.
            node(literal("op"), vec![12], true),
            node(argument("text", ArgumentKind::Quoted), vec![], true),
        ];
        nodes[3].requirement = Some(Requirement::Predicate(runtime::Value::Ref(Some(
            "cma.A$$Lambda".into(),
        ))));
        nodes[7].redirect = Some(1);
        nodes[11].requirement = Some(Requirement::Level(2));
        let (usages, refused) = usages(&CommandTree { nodes });
        let usages: Vec<(String, u8)> = usages
            .into_iter()
            .map(|command| (command.usage, command.level))
            .collect();
        assert_eq!(
            usages,
            [
                ("decafa <n:integer(0,9)>".to_owned(), 0),
                ("decafa <n:integer(0,9)> more".to_owned(), 0),
                ("decafa <who:player>".to_owned(), 0),
                ("shared".to_owned(), 0),
                ("shared a".to_owned(), 0),
                ("shared <big:long(0,)>".to_owned(), 0),
                ("op".to_owned(), 2),
                ("op <text:string>".to_owned(), 2),
            ]
        );
        assert_eq!(
            refused,
            [
                (
                    "decafa own".to_owned(),
                    "a requires predicate Decaf can't evaluate".to_owned()
                ),
                (
                    "decafa f".to_owned(),
                    format!(
                        "an argument of a type with no usage kind ({:?})",
                        ArgumentKind::Float {
                            min: f32::MIN,
                            max: f32::MAX
                        }
                    )
                ),
                (
                    "da".to_owned(),
                    "a redirect or fork, which a usage can't hold".to_owned()
                ),
            ]
        );
    }

    /// H10 in-game r4 review B4: a usage Sunrise would refuse or answer otherwise than vanilla
    /// is left out, counted with why, never registered: a level no source has (`NOBODY`, never
    /// an owner's 4), a literal Sunrise's parser can't spell (`usage_nodes`' `command_word`), a
    /// word after a `text` argument, an argument as the command's name, an argument name with
    /// `:`, and a path deeper than the walk follows (m5). A literal after a mandatory argument
    /// is Sunrise's to take, so it is registered.
    ///
    /// r5 re-review: B4's integer and long bounds with the maximum below the minimum, and a root
    /// named as Sunrise's session tools `modprofile` and `/pregen`, are left out; m1's empty
    /// argument name is taken, as `usage_nodes` takes it; m3's cycle is refused once where it
    /// closes, never unrolled to the depth limit.
    #[test]
    fn a_usage_sunrise_would_refuse_is_left_out_and_counted() {
        let mut nodes = vec![
            node(
                NodeKind::Root,
                vec![1, 2, 3, 5, 6, 8, 9, 14, 17, 19, 20, 22],
                false,
            ),
            // 1: nobody may run it.
            node(literal("forbidden"), vec![], true),
            // 2, 3: literals Sunrise's usages can't spell.
            node(literal("pingwheel:server"), vec![], true),
            node(literal("Upper"), vec![4], true),
            node(literal("sub"), vec![], true),
            // 5: an argument as a command's name.
            node(argument("x", ArgumentKind::Word), vec![], true),
            // 6: a word after a text argument; the text's own usage stays.
            node(literal("say"), vec![7], false),
            node(
                argument("message", ArgumentKind::Greedy),
                vec![10, 11],
                true,
            ),
            // 8: an argument name with `:`.
            node(literal("named"), vec![12], false),
            // 9: a cycle: `loop` is its own child.
            node(literal("deep"), vec![13], false),
            node(literal("more"), vec![], true),
            node(argument("n", ArgumentKind::Bool), vec![], true),
            node(argument("a:b", ArgumentKind::Word), vec![], true),
            node(literal("loop"), vec![13], true),
            // 14: bounds Brigadier takes and Sunrise's `declared_bounds` refuses.
            node(literal("inverted"), vec![15, 16], false),
            node(
                argument("n", ArgumentKind::Integer { min: 10, max: 5 }),
                vec![],
                true,
            ),
            node(
                argument("l", ArgumentKind::Long { min: 10, max: 5 }),
                vec![],
                true,
            ),
            // 17, 19: Sunrise's session tools, with or without the leading slash.
            node(literal("modprofile"), vec![18], true),
            node(literal("start"), vec![], true),
            node(literal("/pregen"), vec![], true),
            // 20: an empty argument name, which Sunrise takes.
            node(literal("emptyarg"), vec![21], false),
            node(argument("", ArgumentKind::Word), vec![], true),
            // 22: a chain deeper than the walk follows.
            node(literal("chain"), vec![23], false),
        ];
        // `chain` at depth 1, each `c` one deeper: one past the limit.
        for depth in 0..=MAX_USAGE_DEPTH {
            let next = nodes.len() + 1;
            let children = if depth < MAX_USAGE_DEPTH {
                vec![next]
            } else {
                vec![]
            };
            nodes.push(node(literal("c"), children, true));
        }
        nodes[1].requirement = Some(Requirement::Level(runtime::brigadier::NOBODY));
        let (usages, refused) = usages(&CommandTree { nodes });
        let mut usages: Vec<(String, u8)> = usages
            .into_iter()
            .map(|command| (command.usage, command.level))
            .collect();
        let chain = usages
            .iter()
            .filter(|(usage, _)| usage.starts_with("chain c"))
            .count();
        usages.retain(|(usage, _)| !usage.starts_with("chain c"));
        assert_eq!(
            usages,
            [
                ("say <message:text>".to_owned(), 0),
                ("deep loop".to_owned(), 0),
                ("emptyarg <:word>".to_owned(), 0),
            ]
        );
        // `chain` at depth 1, each `c` one deeper: those up to the limit are usages.
        assert_eq!(
            chain,
            MAX_USAGE_DEPTH - 1,
            "the chain's usages up to the depth"
        );
        let refused: Vec<(&str, &str)> = refused
            .iter()
            .map(|(usage, why)| (usage.as_str(), why.as_str()))
            .collect();
        let chain_path = format!("chain{}", " c".repeat(MAX_USAGE_DEPTH));
        assert_eq!(
            refused,
            [
                ("forbidden", "a permission level no source has (NOBODY)"),
                (
                    "pingwheel:server",
                    "a literal Sunrise's usages can't spell (`pingwheel:server`: a-z, 0-9, _ and \
                     - only)"
                ),
                (
                    "Upper",
                    "a literal Sunrise's usages can't spell (`Upper`: a-z, 0-9, _ and - only)"
                ),
                (
                    "x",
                    "an argument as the command's name (a usage starts with a literal)"
                ),
                (
                    "say <message:text> more",
                    "a word after a text argument, which must be last"
                ),
                (
                    "say <message:text> n",
                    "a word after a text argument, which must be last"
                ),
                (
                    "named a:b",
                    "an argument name Sunrise's usages can't spell (`a:b`)"
                ),
                (
                    "deep loop loop",
                    "a cycle back to a node on its own path, which a usage can't end"
                ),
                (
                    "inverted n",
                    "an integer argument whose maximum is below its minimum (10 > 5)"
                ),
                (
                    "inverted l",
                    "a long argument whose maximum is below its minimum (10 > 5)"
                ),
                (
                    "modprofile",
                    "a root named as Sunrise's own /modprofile (a session tool no mod command \
                     merges into)"
                ),
                (
                    "/pregen",
                    "a root named as Sunrise's own /pregen (a session tool no mod command merges \
                     into)"
                ),
                (chain_path.as_str(), "a path deeper than 64 nodes"),
            ]
        );
    }

    /// r5 re-review M2 (r5's m2): a window the owner thread was gone for never left. The host
    /// stays the game thread's, the row is refused, and the firing's listeners are counted in
    /// that host, one each, as every later firing's are: never a lost firing that reads clean.
    #[test]
    fn a_window_that_never_left_counts_its_listeners() {
        let _serial = serial();
        let (jobs, inbox) = mpsc::channel::<Job>();
        drop(inbox);
        let mut owner = Owner::new(jobs, None, private_folder().unwrap());
        let event = GameEvent::ServerTickEnd;
        let listener = || GameListener::fabric_in_jvm(event, runtime::Value::Int(0)).unwrap();
        owner.listeners = Arc::from(vec![listener(), listener()]);
        *owner_slot() = Some(owner);
        let mut jar = pack_jar("never-left.jar", Vec::new());
        jar.host.note_unknown_game_hook("before the window");
        let mut firing = EventFiring::new(
            event,
            Arc::default(),
            runtime::events::EventContext::default(),
        );
        let outcomes = window(
            &mut jar,
            &[0, 1],
            &mut firing,
            false,
            Duration::from_secs(5),
        );
        if let Some(owner) = owner_slot().take() {
            owner.ended();
        }
        let why = "the JVM's owner thread is gone";
        assert_eq!(outcomes, [Err(why.to_owned()), Err(why.to_owned())]);
        assert_eq!(jar.row.verdict, "refused", "{}", jar.row);
        assert_eq!(
            jar.host.unknown_host_calls(),
            [
                // `note_unknown_game_hook` keys each count under `bridge: `.
                ("bridge: before the window".to_owned(), 1),
                (
                    format!(
                        "bridge: hotspot: listener for {} not dispatched: {LOST}",
                        event.name()
                    ),
                    2
                ),
            ]
        );
    }

    /// r5 re-review B3: a tree a world's registration window read and nobody took goes with
    /// that world's integrated server; a dedicated server's stop leaves it (its process ends).
    #[test]
    fn an_integrated_server_stop_drops_a_tree_nobody_took() {
        let _serial = serial();
        let mut jar = pack_jar("server-stopped-tree.jar", Vec::new());
        *walked() = Some(Ok(embed::commands::CommandsRead::default()));
        server_stopped_within(&mut jar, true, Duration::from_secs(5));
        assert!(walked().is_some());
        server_stopped_within(&mut jar, false, Duration::from_secs(5));
        assert!(walked().is_none());
    }

    /// A pack without a registration listener can register through `Commands#getDispatcher`: its
    /// tree gets a window of its own, on the registration's facade, and only when it is unread.
    #[test]
    fn a_tree_without_a_registration_listener_gets_its_own_window() {
        let _serial = serial();
        let log = install_mock(Vec::new(), true);
        let mut jar = pack_jar("late-commands.jar", Vec::new());
        let facade = Arc::new(runtime::events::EventFacade {
            dedicated: true,
            ..Default::default()
        });
        let budget = Duration::from_secs(5);
        read_tree_alone(&mut jar, &facade, false, budget);
        assert!(log.lock().unwrap().is_empty());
        read_tree_alone(&mut jar, &facade, true, budget);
        assert_eq!(
            *log.lock().unwrap(),
            ["register_commands [] collect=false dedicated"]
        );
        shutdown();
        read_tree_alone(&mut jar, &facade, true, budget);
        assert_eq!(log.lock().unwrap().len(), 2, "one window, one shutdown");
        not_interpreted().remove("late-commands.jar");
    }

    /// H10 in-game r4 review M1: the tree a registration window read is the session's. A tree
    /// no `commands` call took is dropped at shutdown, never a later session's.
    #[test]
    fn shutdown_drops_a_tree_nobody_took() {
        let _serial = serial();
        *walked() = Some(Ok(embed::commands::CommandsRead::default()));
        shutdown();
        assert!(walked().is_none());
    }

    /// Each usage kind is the client parser vanilla sends for the node: bounds at a type's
    /// extremes are left out (as vanilla's argument info leaves them), a `double` is `number`
    /// only unbounded, and `vec3` only centred.
    #[test]
    fn a_usage_kind_is_the_parser_vanilla_sends() {
        let kind = |k: ArgumentKind| usage_kind(&k);
        assert_eq!(
            kind(ArgumentKind::Integer {
                min: i32::MIN,
                max: i32::MAX
            }),
            Some("integer".into())
        );
        assert_eq!(
            kind(ArgumentKind::Integer {
                min: i32::MIN,
                max: 5
            }),
            Some("integer(,5)".into())
        );
        assert_eq!(
            kind(ArgumentKind::Double {
                min: -f64::MAX,
                max: f64::MAX
            }),
            Some("number".into())
        );
        assert_eq!(
            kind(ArgumentKind::Double {
                min: 0.0,
                max: f64::MAX
            }),
            None
        );
        assert_eq!(
            kind(ArgumentKind::Vec3 { center: false }),
            Some("vec3_uncentered".into())
        );
        assert_eq!(kind(ArgumentKind::Vec2), None, "centred or not, unknown");
        assert_eq!(kind(ArgumentKind::GameProfile), Some("game_profile".into()));
        assert_eq!(kind(ArgumentKind::ColumnPos), Some("column_pos".into()));
        assert_eq!(kind(ArgumentKind::Dimension), Some("dimension".into()));
        assert_eq!(kind(ArgumentKind::Greedy), Some("text".into()));
        assert_eq!(kind(ArgumentKind::Bool), Some("boolean".into()));
        // H10 in-game r4 review m6: vanilla's resource arguments check the registry as they
        // parse; Sunrise's resource kinds are the unchecked key parsers. No kind for either.
        for tag in [false, true] {
            assert_eq!(
                kind(ArgumentKind::Resource {
                    registry: "minecraft:worldgen/biome".into(),
                    tag
                }),
                None
            );
        }
        assert_eq!(kind(ArgumentKind::Unmodelled("a/B".into())), None);
    }

    /// The registration window's tree is read once: its gaps and left-out usages are counted on
    /// the pack's row, and a usage's run is counted and fails with why, never run with a
    /// stand-in source.
    #[test]
    fn a_packs_command_gaps_and_runs_are_counted() {
        let _serial = serial();
        let mut jar = pack_jar("commands-r4.jar", Vec::new());
        let mut nodes = vec![
            node(NodeKind::Root, vec![1, 2], false),
            node(literal("ok"), vec![], true),
            node(literal("own"), vec![], true),
        ];
        nodes[2].requirement = Some(Requirement::Predicate(runtime::Value::Ref(Some(
            "cma.A$$Lambda".into(),
        ))));
        let gap = "a requires predicate Decaf can't evaluate (cma.A$$Lambda)";
        *walked() = Some(Ok(embed::commands::CommandsRead {
            tree: CommandTree { nodes },
            gaps: [(gap.to_owned(), 1)].into(),
        }));
        let (usages, refused) = commands(&mut jar, &Arc::default());
        assert_eq!(
            usages.iter().map(|c| c.usage.as_str()).collect::<Vec<_>>(),
            ["ok"]
        );
        assert_eq!(refused, 1);
        assert_eq!(
            counted(&jar.host, &format!("bridge: hotspot: command tree: {gap}")),
            1
        );
        assert_eq!(
            counted(
                &jar.host,
                "bridge: hotspot: command usage left out: a requires predicate Decaf can't evaluate"
            ),
            1
        );
        // Taken: a second read finds nothing.
        assert!(commands(&mut jar, &Arc::default()).0.is_empty());
        let before = jar.host.unknown_host_call_count();
        let why =
            embed::commands::EvalRequest::checked("ok", &["ok".to_owned()], None, 4).unwrap_err();
        let failure = command_dispatch::account(&mut jar, before, Err(why));
        assert!(matches!(
            failure.outcome,
            runtime::brigadier::CommandOutcome::Refused(_)
        ));
        assert_eq!(jar.row.commands_refused, 1);
        assert_eq!(
            counted(&jar.host, "bridge: hotspot: command run refused"),
            1
        );
        not_interpreted().remove("commands-r4.jar");
    }
}

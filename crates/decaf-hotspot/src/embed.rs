//! The launcher as a library, for an embedder that owns the game process: Decaf's Sunrise mod
//! (`mod/`, built with `--cfg decaf_hotspot`, docs/hotspot/mod-integration.md). The CLI's `run`
//! command and this module run the same steps; this one hands the seeded host back instead of
//! printing a report, so the embedder feeds the registrations through its own interpreter path.
//!
//! What it adds over `loader::run` is ownership, not behaviour:
//!
//! * the launch is split in three: [`select_fabric`] asks the real Fabric Loader 0.20.1 which
//!   mods load (`loader::real`, in the embedder's JVM, on its attached owner thread, before any
//!   mod class loader exists), so a pack Fabric refuses is declined with Fabric's own message
//!   before any mod code runs; [`prepare_fabric`] is the interpreter-side bootstrap over that
//!   selection, run once the owner thread has detached again (`loader::fabric::prepare`'s own
//!   rule); [`start_prepared`] is the rest, on the attached thread that owns the
//!   [`Vm`](crate::vm::Vm);
//! * the bridge session **stays open** after the start (H10's in-game round 1,
//!   docs/hotspot/mod-integration.md, "Hosts stay with their session"): the JNI global references
//!   it holds for model-kept Java objects (listeners, lambdas, deferred work) stay valid, so the
//!   embedder can later run the listeners the start recorded ([`run_listeners`]) on the thread
//!   that owns the [`Session`];
//! * the host travels between the embedder and the session ([`Session::hand_over`]). The
//!   embedder holds it between dispatch windows (its content declarations, report and counts
//!   read it there), and gives it back for each window. While the host is out, the session's lock
//!   is held, so nothing else reaches the session's placeholder host: Java's handle reaper,
//!   which releases a collected handle's host hold from a thread of its own, waits for the next
//!   window instead of releasing into the placeholder, which would have lost the release;
//! * every bridge refusal and every constructor the bridge counted on its own side is moved
//!   into the host's counted calls before the host goes out, so the embedder's verdict (which
//!   reads `StdHost::unknown_host_call_count`) sees them.
//!
//! **H7.** Mixin's launch handshake is inside `Plan::open`, and a failed open or selection
//! arrives in `bootstrap_failures`, which [`start_prepared`] already honours.

use crate::{bridge, facts, loader::fabric};
use horizon_native_java::events::{EventFiring, EventLoader, GameEvent, GameListener};
use horizon_native_java::{NativeJar, StdHost};
use jni::JNIEnv;
use std::sync::{Arc, Mutex, PoisonError};

pub mod command_source;
pub mod commands;
pub mod placement;
pub mod vanilla_commands;

// The vendored Sunrise owner dedicates a fresh VM to one Fabric pack.
// Keep this opt-in internal. Generic embed callers may reuse their VM.
#[allow(unused_imports)]
pub(crate) use crate::loader::{reserve_game_access, single_pack_class_path};

/// One Fabric launch: the pack's root jars on one class loader, as `decaf-hotspot run` takes them.
pub struct FabricLaunch<'a> {
    /// The root jars, as files. Nested jars are selected and copied by the loader.
    pub jars: &'a [String],
    /// `fabric` runs main then server, `fabric-client` main then client.
    pub kind: &'a str,
    /// The facts file the shims on the VM's class path were generated from. Route ids are
    /// positions in it, so it must be the one that generated those shims.
    pub facts: &'a str,
    /// The real Fabric Loader's class path for [`select_fabric`]: the pinned
    /// `fabric-loader-0.20.1.jar`, then ASM 9.10.1 (`DECAF_FABRIC_RESOLVER_CP`'s form, checked
    /// against the pins). Never on the VM's class path.
    pub resolver: &'a str,
    /// The running game's Minecraft version, which answers `minecraft`'s mod container and
    /// `SharedConstants.getCurrentVersion()` as the interpreter's `StdHost::with_game_version`
    /// does. `loader::fabric::prepare` seeds its host without one, so it is set after the
    /// resolver: bootstrap Mixin callbacks and config plugins that read it count instead.
    pub game_version: Option<&'a str>,
}

/// What a launch left behind. The interpreter's verdict rules apply to it unchanged. The host
/// the models wrote into (registrations, listeners, counted calls) stays in the [`Session`];
/// [`Session::hand_over`] hands it out.
pub struct FabricStart {
    /// The primary root jar, as Decaf read it.
    pub jar: NativeJar,
    /// The launch's root jars the real Fabric Loader selected on this side, by their index in
    /// [`FabricLaunch::jars`]. A root it left out (a client-only mod on a server) ran nothing.
    pub selected_roots: Vec<usize>,
    /// Every entrypoint declaration in invocation order, as `(stage, class)`.
    pub entrypoints: Vec<(String, String)>,
    /// Entrypoint declarations that returned normally.
    pub ran: usize,
    /// Every declaration, bootstrap callback or loader check that failed, with its reason.
    pub failures: Vec<String>,
    /// What each of [`Self::failures`] traces back to, in the same order (H10 in-game round 2:
    /// vanilla boots the pack with no failed entrypoint, so every failure is Decaf's, and each
    /// must trace to a Decaf count or refusal).
    pub causes: Vec<FailureCause>,
    /// Whether a selected nested jar contributed an entrypoint (H8's field).
    pub nested_entrypoints: bool,
    /// As in the CLI mixin summary, keyed by provider, then mixin class.
    pub filtered_game_mixins: serde_json::Value,
}

/// What one start failure traces back to ([`FabricStart::causes`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FailureCause {
    /// Decaf did not run the entrypoint, and said why: the bootstrap or the loader's checks
    /// failed, its plan refused it, or its language adapter is not supported.
    NotRun,
    /// A refusal was raised to Java while it ran (`State::raised`): a `decaf.rt.Refused`, the
    /// use of a counted call's placeholder, a counted opaque result.
    Refused,
    /// The late event recorded a worker count. The Java call may also have thrown.
    WorkerCount,
    /// The failure's cause chain roots in a `decaf.rt.Refused` raised before the entrypoint
    /// ran ([`refused_in_chain`]). The usual shape: a library's class initializer was refused
    /// in an earlier entrypoint, and the JVM answers every later user of the class with
    /// `NoClassDefFoundError: Could not initialize class X`, whose cause keeps the original
    /// refusal (`ExceptionInInitializerError: Exception decaf.rt.Refused: ...`). Greedy-188 has
    /// 13: 11 under Puzzles Lib's `ProxyImpl`, Farmer's Delight's `ModBlocks` and libjf-web's
    /// `JfWeb`.
    RefusedEarlier,
    /// A `LinkageError` that names a member of a shim class, a class the shims should hold, or
    /// was thrown inside a shim or Decaf's runtime: the shims lack what the real game has. It
    /// is counted in the host under `bridge: hotspot: shim gap: <error>` ([`shim_gap`]).
    ShimGap(String),
    /// Neither: nothing ties the failure to a Decaf count. `counted` says whether the host
    /// counted calls while it ran (an unknown call answered nothing, say), which may be its
    /// cause but is not shown to be.
    Untraced { counted: bool },
}

impl FailureCause {
    /// The cause's name in a report: `not_run`, `refused`, `worker_count`, `refused_earlier`, `shim_gap` or `untraced`
    /// (`untraced_after_counts` when the host counted calls during the entrypoint).
    pub fn key(&self) -> &'static str {
        match self {
            Self::NotRun => "not_run",
            Self::Refused => "refused",
            Self::WorkerCount => "worker_count",
            Self::RefusedEarlier => "refused_earlier",
            Self::ShimGap(_) => "shim_gap",
            Self::Untraced { counted: false } => "untraced",
            Self::Untraced { counted: true } => "untraced_after_counts",
        }
    }
}

/// The `LinkageError`s the JVM throws when a class lacks what its user was compiled against.
/// `ExceptionInInitializerError` is not one here: `Driver.describe` reports its cause.
const LINKAGE_ERRORS: &[&str] = &[
    "java.lang.LinkageError",
    "java.lang.NoSuchMethodError",
    "java.lang.NoSuchFieldError",
    "java.lang.NoClassDefFoundError",
    "java.lang.AbstractMethodError",
    "java.lang.IncompatibleClassChangeError",
    "java.lang.IllegalAccessError",
    "java.lang.InstantiationError",
    "java.lang.VerifyError",
    "java.lang.ClassFormatError",
    "java.lang.ClassCircularityError",
    "java.lang.BootstrapMethodError",
    "java.lang.UnsatisfiedLinkError",
];

/// The namespaces the shims stand in for (the game, Mojang's libraries, Fabric Loader and
/// Fabric API): a class of one of them that the JVM cannot find is one the shims lack.
const SHIM_NAMESPACES: &[&str] = &[
    "net/minecraft/",
    "com/mojang/",
    "net/fabricmc/loader/",
    "net/fabricmc/fabric/",
    "net/fabricmc/api/",
];

/// The shim gap a start failure's text (`Driver.describe`: `class: message (at frame)`, then
/// ` <- caused by ` and its root cause the same way) shows, if any: a `LinkageError` whose
/// missing member's owner is a shim class (`is_shim`), whose missing class is in one of
/// [`SHIM_NAMESPACES`], or which was thrown inside a shim or Decaf's runtime (`decaf.rt.`).
/// The answer is the error's own text, which names the member. A mod's own class that lacks a
/// member of its own is not a shim gap.
pub fn shim_gap(text: &str, is_shim: impl Fn(&str) -> bool) -> Option<String> {
    let internal = |name: &str| {
        name.trim_matches(|c| c == '.' || c == '\'')
            .replace('.', "/")
    };
    let shimmed = |name: &str| {
        let name = internal(name);
        !name.is_empty() && is_shim(&name)
    };
    for part in text.split(" <- caused by ") {
        let Some((class, rest)) = part.split_once(": ") else {
            continue;
        };
        if !LINKAGE_ERRORS.contains(&class) {
            continue;
        }
        let (message, frame) = match rest.rsplit_once(" (at ") {
            Some((message, frame)) => (message, Some(frame.trim_end_matches(')'))),
            None => (rest, None),
        };
        let owners: Vec<String> = match class {
            // `'void net.minecraft.Foo.<init>(java.lang.String)'`: the owner of the member.
            "java.lang.NoSuchMethodError" => message
                .split_once('(')
                .and_then(|(head, _)| head.rsplit(' ').next())
                .and_then(|member| member.rsplit_once('.'))
                .map(|(owner, _)| vec![owner.to_owned()])
                .unwrap_or_default(),
            // `Class net.minecraft.Foo does not have member field 'int x'`.
            "java.lang.NoSuchFieldError" => message
                .strip_prefix("Class ")
                .and_then(|rest| rest.split(' ').next())
                .map(|owner| vec![owner.to_owned()])
                .unwrap_or_default(),
            // `Receiver class R does not define or inherit an implementation of the resolved
            // method '...' of interface I.`: the receiver and the method's owner.
            "java.lang.AbstractMethodError" => {
                let receiver = message
                    .strip_prefix("Receiver class ")
                    .and_then(|rest| rest.split(' ').next());
                let owner = message
                    .rsplit(' ')
                    .next()
                    .map(|owner| owner.trim_end_matches('.'));
                receiver
                    .into_iter()
                    .chain(owner)
                    .map(str::to_owned)
                    .collect()
            }
            // `net/minecraft/Foo`: a class the shims would hold, missing.
            "java.lang.NoClassDefFoundError" => {
                let missing = internal(message.split(' ').next().unwrap_or(""));
                if SHIM_NAMESPACES.iter().any(|ns| missing.starts_with(ns)) {
                    return Some(format!("{class}: {message}"));
                }
                Vec::new()
            }
            _ => Vec::new(),
        };
        if owners.iter().any(|owner| shimmed(owner)) {
            return Some(format!("{class}: {message}"));
        }
        // `[loader/][module/]decaf.rt.Bridge.call(Bridge.java:12)`: the frame's class.
        let thrown_in = frame
            .and_then(|frame| frame.split_once('('))
            .and_then(|(at, _)| at.rsplit('/').next())
            .and_then(|at| at.rsplit_once('.'))
            .map(|(class, _)| class);
        if let Some(thrown_in) = thrown_in
            && (thrown_in.starts_with("decaf.rt.") || shimmed(thrown_in))
        {
            return Some(format!("{class}: {message} (at {})", frame.unwrap_or("")));
        }
    }
    None
}

/// Whether a start failure's text (`Driver.describe`, as [`shim_gap`] reads it) has a
/// `decaf.rt.Refused` in its cause chain: the throwable itself or its root cause is one, or
/// the root is the `ExceptionInInitializerError` the JVM keeps for a failed class initializer,
/// whose message is `Exception <the original throwable> [in thread "T"]`. Raising a refusal
/// records it (`State::raised`), so a chain that holds one traces to a Decaf refusal even
/// when it was raised before this entrypoint ran.
pub fn refused_in_chain(text: &str) -> bool {
    const REFUSED: &str = "decaf.rt.Refused: ";
    text.split(" <- caused by ").any(|part| {
        part.starts_with(REFUSED)
            || part
                .strip_prefix("java.lang.ExceptionInInitializerError: Exception ")
                .is_some_and(|original| original.starts_with(REFUSED))
    })
}

/// One started launch: its open bridge session and the class path's private archive copies.
///
/// It belongs to the attached thread that started the launch (the bridge's installation is
/// thread-bound). Close it with [`Session::close`] on that thread, before `Vm::destroy`: the mod
/// class loader reads its jars from the copies. Dropping without `close` also ends the
/// session and shuts down its reaper, but cannot clear the Java command roots.
pub struct Session {
    installation: Option<bridge::Embedded>,
    /// The bridge session's id, for its shutdown note after [`Self::close`].
    session_id: u64,
    moved: Moved,
    /// The empty host the session holds while its own is out ([`Self::hand_over`]), kept for
    /// the next hand-over: a new `StdHost` is a few hundred fields and maps to build and drop.
    spare: Option<StdHost>,
    _plan: fabric::Plan,
}

/// What [`Session::drain_counts`] already moved into the host, so a later drain moves only what
/// the bridge counted since.
#[derive(Default)]
struct Moved {
    /// Per counted-call key: the bridge's own count (constructors, poisonings) moved so far.
    per_key: std::collections::BTreeMap<String, usize>,
    /// `bridge::State::refusals` moved so far (an index: the bridge never shrinks it).
    refusals: usize,
    outside_context: usize,
    reentrant: usize,
    late: usize,
}

/// The real Fabric Loader's selection for one launch ([`select_fabric`]). Holds no JNI state:
/// the extracted nested jars it names are files, removed when it is dropped.
pub struct Selection(crate::loader::real::Selection);

/// Ask the real Fabric Loader 0.20.1 which of the launch's jars and their nested jars load on
/// this side (`loader::real::select_in_vm`), on the attached calling thread of a JVM whose class
/// path has Decaf's runtime classes. [`FabricLaunch::resolver`] must name the pinned loader and
/// ASM jars. `Err` is Fabric's own refusal ("Some of your mods are incompatible ..."), a set
/// Decaf cannot run as Fabric selected it, or a missing or unpinned loader jar.
///
/// The real resolver's `minecraft` builtin is [`crate::loader::real::MINECRAFT`]: a launch whose
/// [`FabricLaunch::game_version`] names another version refuses before the resolver runs, since
/// Fabric would have selected that game's mods against that game's version. `None` selects
/// for the builtin version but leaves the embedded host's game version unset. The Fabric
/// CLI commands `run` and `ticks` both seed the builtin version after bootstrap.
pub fn select_fabric(env: &mut JNIEnv<'_>, launch: &FabricLaunch<'_>) -> Result<Selection, String> {
    resolvable_game_version(launch.game_version)?;
    crate::loader::real::select_in_vm(env, launch.resolver, launch.jars, fabric::side(launch.kind))
        .map(Selection)
        .map_err(String::from)
}

/// `Ok` when the real resolver's `minecraft` builtin is the running game's version.
fn resolvable_game_version(game_version: Option<&str>) -> Result<(), String> {
    match game_version {
        Some(version) if version != crate::loader::real::MINECRAFT => Err(format!(
            "the real Fabric Loader selects for Minecraft {}; Decaf does not resolve a pack \
             against Minecraft {version}",
            crate::loader::real::MINECRAFT
        )),
        _ => Ok(()),
    }
}

/// How far a start has got: what [`StartProgress`] holds. Not a result. `completed` counts every
/// entrypoint slot the start is past, whether it ran, failed or was refused; what ran is
/// [`FabricStart::ran`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartPoint {
    /// `preparing` before [`start_prepared`], `loading` while it opens the mod class loader, then
    /// the kind of the current entrypoint slot, then `finishing` once no slot is left to run.
    pub stage: &'static str,
    pub completed: usize,
    /// The slots of the launch, `None` until [`start_prepared`] has them.
    pub total: Option<usize>,
}

impl std::fmt::Display for StartPoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "stage={} completed={} total=",
            self.stage, self.completed
        )?;
        match self.total {
            Some(total) => write!(f, "{total}"),
            None => f.write_str("unknown"),
        }
    }
}

/// A start's [`StartPoint`], written by the thread that runs it and read by one that waits for
/// it. It touches neither the JVM nor the host.
pub struct StartProgress(Mutex<StartPoint>);

impl Default for StartProgress {
    fn default() -> Self {
        Self(Mutex::new(StartPoint {
            stage: "preparing",
            completed: 0,
            total: None,
        }))
    }
}

impl StartProgress {
    pub fn point(&self) -> StartPoint {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, stage: &'static str, completed: usize, total: usize) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = StartPoint {
            stage,
            completed,
            total: Some(total),
        };
    }
}

/// An entrypoint kind as a [`StartPoint::stage`].
fn entrypoint_stage(kind: &str) -> &'static str {
    match kind {
        "preLaunch" => "preLaunch",
        "main" => "main",
        "client" => "client",
        "server" => "server",
        _ => "other",
    }
}

/// The part of a launch that runs after the real selection and before the mod class loader:
/// the facts, the seeded host, and the interpreter-side bootstrap (`loader::fabric::prepare`).
/// Holds no JNI state.
pub struct Prepared {
    start_deadline: Option<std::time::Instant>,
    progress: Arc<StartProgress>,
    jar: NativeJar,
    host: StdHost,
    plan: fabric::Plan,
    facts: facts::Facts,
    selected_roots: Vec<usize>,
}

impl Prepared {
    /// Check what the resolver actually prepared before the owner starts it.
    pub fn production_client_plan(
        &self,
        config_key: &str,
        load_late: Option<&str>,
    ) -> Result<(usize, usize, usize), String> {
        let entries = &self.plan.entries;
        let main = entries
            .iter()
            .take_while(|(stage, _)| stage == "main")
            .count();
        if !self.plan.matches_production_client(config_key, load_late)
            || entries[main..].iter().any(|(stage, _)| stage != "client")
        {
            return Err("unexpected embedded Fabric production client plan".into());
        }
        Ok((self.selected_roots.len(), main, entries.len() - main))
    }

    /// Check the declared client version and install view before the owner commits to the pack
    /// ([`start_prepared`] checks them again). Needs an attached thread and runs no mod code.
    /// `Ok` says whether the pack has the mod that reads the client version.
    pub fn check_client_inputs(&self, env: &mut JNIEnv<'_>) -> Result<bool, String> {
        self.plan.check_client_inputs(env, &self.facts)
    }

    /// Use the same deadline for supervision as for selection and entrypoint dispatch.
    pub fn with_start_deadline(mut self, deadline: std::time::Instant) -> Self {
        self.start_deadline = Some(deadline);
        self
    }

    /// Record how far the start is in `progress`, for a thread that waits for it.
    pub fn with_start_progress(mut self, progress: Arc<StartProgress>) -> Self {
        self.progress = progress;
        self
    }
}

/// Prepare one Fabric launch from the real loader's `selection` of it ([`select_fabric`]): read
/// the facts, seed one host with the selected jars (`loader::fabric::prepare`), and set the
/// game version.
///
/// `Err` is Decaf's refusal of the selected set (no Fabric mod for this side, no entrypoint for
/// it, a MixinExtras other than the loader's own) or an unreadable jar or facts file. Run it on
/// a thread HotSpot has not attached (detach after [`select_fabric`]): the bootstrap injectors
/// and config plugins it runs are Decaf's interpreter.
pub fn prepare_fabric(launch: &FabricLaunch<'_>, selection: Selection) -> Result<Prepared, String> {
    prepare_fabric_with_config(launch, selection, &Default::default())
}

pub(crate) fn prepare_fabric_with_config(
    launch: &FabricLaunch<'_>,
    selection: Selection,
    config: &crate::fabric_config::FabricConfig,
) -> Result<Prepared, String> {
    let facts = facts::Facts::read(launch.facts)?;
    // A stale shim surface throws where it should count (r21 review F5): refused before any
    // of the pack is seeded, as `decaf-hotspot run` refuses it.
    if let Some(release) = facts.stale_release() {
        return Err(format!("refused: {}", facts::stale_surface_reason(release)));
    }
    let selected_roots = selection.0.roots.iter().map(|(index, ..)| *index).collect();
    let game_classes = facts.minecraft_classes();
    let loader_exact = crate::loader::exact::loader_exact_shims_present(&facts);
    let game_jar = crate::loader::builtin_roots::server_game_jar(&facts);
    let (jar, mut host, plan) = fabric::prepare(
        launch.jars,
        launch.kind,
        &game_classes,
        loader_exact,
        game_jar,
        selection.0,
        config,
    )?;
    horizon_native_java::release_unused_pool_text();
    crate::scale::trim_malloc();
    if let Some(version) = launch.game_version {
        host = host.with_game_version(version);
    }
    Ok(Prepared {
        start_deadline: None,
        progress: Arc::default(),
        jar,
        host,
        plan,
        facts,
        selected_roots,
    })
}

/// Run one Fabric launch on the attached calling thread: [`select_fabric`], [`prepare_fabric`],
/// then [`start_prepared`]. For an embedder that does not need to decline between them.
pub fn start_fabric(
    env: &mut JNIEnv<'_>,
    launch: &FabricLaunch<'_>,
) -> Result<(FabricStart, Session), String> {
    let selection = select_fabric(env, launch)?;
    start_prepared(env, prepare_fabric(launch, selection)?, launch.facts)
}

/// Run a prepared launch on the attached calling thread: the shims' natives go to the prepared
/// host through the bridge, and every selected entrypoint runs in Decaf's order. `facts` is the
/// path [`prepare_fabric`] read.
///
/// The bridge session opens here and stays open in the returned [`Session`], with the host in
/// it: take the host out with [`Session::hand_over`].
///
/// `Err` means the launch stopped before or while opening the mod class loader (the loader
/// failed), or a panic or mutated `facts.bin` cache poisoned the bridge session
/// (`bridge::State::poison` / `bridge::State::verify_facts`, e.g. a pack jar or `facts.bin`
/// changed on disk after resolve): nothing of the result is usable, and the session is closed.
/// Entrypoint failures are not errors; they are in [`FabricStart::failures`].
///
/// It registers H6's sandbox natives and the bridge's own.
pub fn start_prepared(
    env: &mut JNIEnv<'_>,
    prepared: Prepared,
    facts: &str,
) -> Result<(FabricStart, Session), String> {
    // Steps 2-3 of `loader::run`, without its report. Keep the two in step.
    let Prepared {
        start_deadline,
        progress,
        jar,
        host,
        mut plan,
        facts: read,
        selected_roots,
    } = prepared;
    let entries = std::mem::take(&mut plan.entries);
    progress.set("loading", 0, entries.len());
    crate::sandbox::register(env)?;
    // `bridge::scope` closes its session when its closure returns; this one outlives the start,
    // so it is opened the way `scope` opens one and closed by `Session::close` the way `scope`
    // closes it.
    let installation =
        bridge::open_embedded(env, bridge::State::try_new(host, read)?, start_deadline)?;
    let mut session = Session {
        installation: Some(installation),
        session_id: bridge::active_session_id(),
        moved: Moved::default(),
        spare: None,
        _plan: plan,
    };
    let plan = &mut session._plan;
    let body = (|| -> Result<_, String> {
        let jfacts = env.new_string(facts).map_err(|e| e.to_string())?;
        let opened = plan.open(env, &jfacts);
        // w1220 P5 review (P1-1), as `loader::run`: the bootstrap pass's file epoch and
        // registrations, held across selection, are accounted now (this path settles no Mixin
        // hooks, so every game member stays hooked).
        bridge::try_with(|s| {
            let mut context = s.backend.model_context();
            context.apply_deferred_file_epoch();
            context.account_pending_registration_effects();
        })
        .map_err(|e| format!("{e:?}"))?;
        opened?;

        let mut ran = 0;
        let mut failures = std::mem::take(&mut plan.bootstrap_failures);
        let mut causes = vec![FailureCause::NotRun; failures.len()];
        let booted = failures.is_empty();
        // The launch class's `main` runs once, after `preLaunch`, as in `loader::run`.
        let mut launched = false;
        // The slots the loop gets past, for `progress` only.
        let mut completed = if booted { entries.len() } else { 0 };
        for (index, (kind, entry)) in entries.iter().enumerate().filter(|_| booted) {
            progress.set(entrypoint_stage(kind), index, entries.len());
            if kind != "preLaunch" && !std::mem::replace(&mut launched, true) {
                let before = marks();
                if let Some(text) = fabric::launch_main_hooks(env)?.run(env)? {
                    causes.push(failure_cause(hook_exception(&text), before));
                    failures.push(text);
                    completed = index;
                    break;
                }
                // Then the end of the game's bootstrap, as in `loader::run`.
                // Its failure does not stop the launch (`fabric::BootstrapTail`).
                let before = marks();
                let failure = fabric::bootstrap_tail_hooks(env, &plan.bootstrap_left)?.run(env)?;
                if let Some(text) = failure {
                    causes.push(failure_cause(hook_exception(&text), before));
                    failures.push(text);
                }
            }
            bridge::try_with(|s| s.note_launch_failures(&failures))
                .map_err(|e| format!("{e:?}"))?;
            if let Some(reason) = plan.entry_failures.get(&index) {
                failures.push(format!("{kind} {}: {reason}", entry.class));
                causes.push(FailureCause::NotRun);
                continue;
            }
            if let Some(adapter) = &entry.adapter {
                failures.push(format!("{}: adapter {adapter} not supported", entry.class));
                causes.push(FailureCause::NotRun);
                continue;
            }
            if matches!(kind.as_str(), "main" | "client") {
                // Inside `Minecraft.<init>`, as in `loader::run`.
                bridge::try_with(|s| s.begin_client_entrypoints()).map_err(|e| format!("{e:?}"))?;
            }
            let before = marks();
            let class = env.new_string(&entry.class).map_err(|e| e.to_string())?;
            let outcome = fabric::invoke(env, &class, entry, kind, plan.slots[index]);
            let text = match outcome.and_then(|v| v.l().map_err(|e| e.to_string())) {
                Ok(thrown) if thrown.is_null() => {
                    ran += 1;
                    continue;
                }
                Ok(thrown) => env
                    .get_string((&thrown).into())
                    .map(Into::into)
                    .unwrap_or_default(),
                Err(e) => e,
            };
            causes.push(failure_cause(&text, before));
            failures.push(format!("{kind} {}: {text}", entry.class));
        }
        progress.set("finishing", completed, entries.len());
        // The game freezes its registries here, as in `loader::run`.
        let (unregistered, counted) = bridge::try_with(|s| {
            let unregistered = s.freeze_entity_types();
            (unregistered, s.unknown_count() > 0)
        })
        .map_err(|e| format!("{e:?}"))?;
        if let Some(text) = unregistered {
            failures.push(text);
            // A counted call may have been the registration.
            causes.push(FailureCause::Untraced { counted });
        }
        bridge::try_with(|s| s.backend.host().finish_client_entrypoints())
            .map_err(|e| format!("{e:?}"))?;
        // Every mod has registered its config by now, and the declarations are read after this.
        bridge::mining_speed::measure(env)?;
        fabric::record_refused_loads(env, plan)?;
        fabric::record_missing_loads(env)?;
        env.call_static_method("decaf/rt/Driver", "releaseStartupCaches", "()V", &[])
            .map_err(|_| crate::java_error(env))?;
        bridge::verify_rewrite_cache(env)?;
        crate::scale::trim_malloc();
        // Seal just the worker window. Dispatch and its pinned Java listeners
        // stay installed. Never wait for workers while borrowing bridge state.
        // The entrypoint boundary closes attribution windows only (threads.md
        // §7.6): finish_window counts every worker unobserved here, and the
        // report is cut, but nothing is torn down. This is the process's only
        // session, so no pool has to quiesce for a later one; the workers keep
        // running, supervised, until `Session::close` stops them at shutdown.
        bridge::finish_window(env)?;
        let sid = bridge::try_with(|state| {
            bridge::seal_report(state, &mut failures);
            state.session_id
        })
        .map_err(|fail| format!("bridge session: {fail:?}"))?;
        // seal_report appended only refusals. One late event may have
        // several owners, each with a separate failure but one shared count.
        // Later ones reach the host through `hand_over` (`drain_counts`).
        causes.resize(failures.len(), FailureCause::Refused);
        for event in bridge::session_late_events(sid) {
            bridge::append_failures(&mut failures, &event);
            let cause = if event.counted {
                FailureCause::WorkerCount
            } else {
                FailureCause::Refused
            };
            causes.resize(failures.len(), cause);
        }
        // The checks a closing session makes, for one that stays open: a changed facts cache
        // poisons it, and a poisoned session's model is not handed on to run again.
        let poisoned = bridge::try_with(|state| {
            let _ = state.verify_facts();
            state.poisoned().map(str::to_owned)
        })
        .map_err(|fail| format!("bridge session: {fail:?}"))?;
        if let Some(why) = poisoned {
            return Err(format!("bridge session poisoned: {why}"));
        }
        let filtered = crate::mixin::summary(env)?
            .and_then(|mut summary| {
                summary
                    .get_mut("filtered_game_mixins")
                    .map(serde_json::Value::take)
            })
            .unwrap_or_default();
        Ok((ran, failures, causes, filtered))
    })();
    let (ran, failures, causes, filtered_game_mixins) = match body {
        Ok(answer) => answer,
        Err(error) => {
            session.close(env);
            return Err(error);
        }
    };
    let start = FabricStart {
        jar,
        selected_roots,
        entrypoints: entries
            .iter()
            .map(|(kind, entry)| (kind.clone(), entry.class.clone()))
            .collect(),
        ran,
        failures,
        causes,
        nested_entrypoints: session._plan.nested_entrypoints,
        filtered_game_mixins,
    };
    Ok((start, session))
}

impl Session {
    /// Hand the host out and take the next one in, with the session's lock held from before the
    /// host leaves until the next one is in (see the module docs): `give` receives the session's
    /// host, with everything the bridge counted since the last hand-over moved into it
    /// ([`Self::drain_counts`]), the calls the bridge answered (or refused) so far, and how many
    /// counts this drain moved; the session holds an empty placeholder. Then `next` waits
    /// for the host to put back. `next` answering `None` (the embedder is shutting down) leaves
    /// the placeholder in, and the answer is `Ok(None)`.
    ///
    /// Call it on the session's thread, outside any Java call. `give` and `next` must not call
    /// into the JVM or the bridge: the session's lock is held, and a native would wait for it
    /// for ever. Neither may panic; a panic would poison the session.
    pub fn hand_over<T>(
        &mut self,
        give: impl FnOnce(StdHost, u64, usize),
        next: impl FnOnce() -> Option<(StdHost, T)>,
    ) -> Result<Option<T>, String> {
        self.installation.as_ref().ok_or("closed bridge session")?;
        let moved = &mut self.moved;
        let spare = &mut self.spare;
        bridge::transfer_host(|state| {
            // The next reader of the host knows nothing of its worker writes' order.
            state.settle_file_order();
            let counted = Self::drain_counts(moved, state);
            let mut out = spare.take().unwrap_or_default();
            std::mem::swap(state.backend.host(), &mut out);
            give(out, state.backend.host_calls, counted);
            let (mut host, answer) = next()?;
            std::mem::swap(state.backend.host(), &mut host);
            // `host` is the placeholder again: nothing ran on it while it was in.
            *spare = Some(host);
            Some(answer)
        })
        .map_err(|fail| format!("bridge session: {fail:?}"))
    }

    /// Move everything the bridge counted on its own side since the last drain into the
    /// session's host: its refusals, the constructors it counted, the calls a poisoning
    /// refused, and the natives it refused outside a call or re-entrantly. The embedder reads
    /// the host alone, so they land in it, each under its own key: `bridge: hotspot: <what the
    /// bridge counted>`. Answers how many it moved.
    fn drain_counts(moved: &mut Moved, state: &mut bridge::State) -> usize {
        let mut extra: Vec<String> = Vec::new();
        // The bridge's own counts only: reading them through `unknown_calls` copied every key the
        // host counted, twice, on every hand-over (about 100 µs on a 188-mod pack).
        for (key, own) in state.bridge_counts() {
            let done = moved.per_key.entry(key.to_owned()).or_default();
            extra.extend(std::iter::repeat_n(
                key.to_owned(),
                own.saturating_sub(*done),
            ));
            *done = (*done).max(own);
        }
        extra.extend(state.refusals.iter().skip(moved.refusals).cloned());
        moved.refusals = state.refusals.len();
        let outside = bridge::outside_context_refusals();
        extra.extend(std::iter::repeat_n(
            "native call outside the bridge context".to_owned(),
            outside.saturating_sub(moved.outside_context),
        ));
        moved.outside_context = moved.outside_context.max(outside);
        let reentrant = bridge::reentrant_refusals();
        extra.extend(std::iter::repeat_n(
            "re-entrant bridge call".to_owned(),
            reentrant.saturating_sub(moved.reentrant),
        ));
        moved.reentrant = moved.reentrant.max(reentrant);
        // A survivor may publish after the first snapshot. Move each late
        // diagnostic once, even across repeated listener hand-overs.
        {
            let ledger = state.ledger.lock().unwrap_or_else(|e| e.into_inner());
            for event in ledger.late_events.iter().skip(moved.late) {
                state
                    .backend
                    .host()
                    .note_unknown_game_hook(&bridge::late_event_hook(event));
            }
            let delta = ledger.late_events.len().saturating_sub(moved.late);
            moved.late = ledger.late_events.len();
            for what in &extra {
                state
                    .backend
                    .host()
                    .note_unknown_game_hook(&format!("hotspot: {what}"));
            }
            extra.len() + delta
        }
    }

    /// Run `read` on the host in the session, on the session's thread, outside any Java call:
    /// for an embedder that keeps the host in between its dispatch windows (the
    /// `decaf-hotspot ticks` command) and reads it there.
    pub fn with_host<R>(&mut self, read: impl FnOnce(&mut StdHost) -> R) -> Result<R, String> {
        self.installation.as_ref().ok_or("closed bridge session")?;
        bridge::try_with(|state| read(state.backend.host()))
            .map_err(|fail| format!("bridge session: {fail:?}"))
    }

    /// The model session's tick boundary (`bridge::collection_point`, H4's
    /// `HostSession::collection_point`): its state is stored into the host, the interpreter's
    /// collection check runs, and the next calls adopt what survives. Call it inside a dispatch
    /// window (the host in), between ticks, on the session's thread.
    pub fn collection_point(&mut self) -> Result<(), String> {
        self.installation.as_ref().ok_or("closed bridge session")?;
        bridge::collection_point()
    }

    /// End the bridge session on its attached thread, as `bridge::scope` ends one: the
    /// session's state is stored and dropped with its global references, Java's handle table is
    /// reset, and the bridge's Java side (its reaper) is shut down. Whatever host is in the
    /// session is dropped with it.
    ///
    /// This is also where the session's supervised workers stop (threads.md §7.6,
    /// `bridge::owner_shutdown`), within [`bridge::owner_shutdown::SHUTDOWN_BUDGET`]: daemon
    /// workers are abandoned as the JVM abandons them, the rest are shut down, and a non-daemon
    /// worker that outlives the budget is counted. The answer is what that left running, or why
    /// it failed, for the embedder's log: `None` when nothing had to be left, and on a second
    /// call.
    pub fn close(&mut self, env: &mut JNIEnv<'_>) -> Option<String> {
        let installation = self.installation.take()?;
        commands::forget(env);
        commands::session_over();
        drop(installation);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        bridge::owner_shutdown::shutdown_note(self.session_id)
    }
}

/// A session dropped without [`Session::close`] still drops what its commands hold (H10 in-game
/// r4 review m1): the session's dispatcher and build context are statics, which a later session
/// would otherwise find and hand its own listeners. Without a `JNIEnv` here the sandbox keeps
/// naming the old dispatcher until the next one names its own
/// (`commands::drop_references`).
impl Drop for Session {
    fn drop(&mut self) {
        if self.installation.is_some() {
            commands::drop_references();
            commands::session_over();
        }
    }
}

/// What one listener did when [`run_listeners`] ran it: its run (it ran, or a cancellation it
/// does not receive skipped it), or why it failed.
pub type ListenerOutcome = Result<horizon_native_java::events::ListenerRun, String>;

/// The events a HotSpot pack's listeners are run for (H10's in-game round 1,
/// docs/hotspot/mod-integration.md, "Listeners"): the server lifecycle, and the server and
/// level ticks. Every Fabric field of these returns nothing and is handed the server or one
/// level, so no listener's answer decides anything another sees ([`dispatched`]).
pub const DISPATCHED_EVENTS: [GameEvent; 8] = [
    GameEvent::ServerStarting,
    GameEvent::ServerStarted,
    GameEvent::ServerStopping,
    GameEvent::ServerStopped,
    GameEvent::ServerTickStart,
    GameEvent::ServerTickEnd,
    GameEvent::LevelTickStart,
    GameEvent::LevelTickEnd,
];

/// The Fabric events whose listeners answer, run since H10's in-game round 3 (the greedy-188
/// pack registers these most among the answering ones): `UseBlockCallback`, `UseItemCallback`,
/// `UseEntityCallback`, `AttackBlockCallback` and `AttackEntityCallback` answer an
/// `InteractionResult`, `PlayerBlockBreakEvents.BEFORE` a `boolean`. Fabric's invoker stops at
/// the first answer that decides (not `PASS`, or `false`), and that answer is the event's;
/// [`run_listeners`] reads each answer exactly ([`interaction_name`]) or counts it.
pub const DECIDING_EVENTS: [GameEvent; 6] = [
    GameEvent::UseBlock,
    GameEvent::UseItem,
    GameEvent::UseEntity,
    GameEvent::AttackBlock,
    GameEvent::AttackEntity,
    GameEvent::BlockBreakBefore,
];

/// Whether `listener` is on Fabric's `ServerPlayerEvents.LEAVE`, the one field of a login or a
/// logout that is run: Fabric fires it at `PlayerList.remove` HEAD, where Sunrise tells
/// `player_logged_out`. The event alone does not say: `ServerPlayConnectionEvents.DISCONNECT` is
/// a `PlayerLeave` too, and Fabric fires it from the connection, at another time.
fn fabric_leave(listener: &GameListener) -> bool {
    listener.loader == EventLoader::Fabric
        && listener.event == GameEvent::PlayerLeave
        && listener.source == "ServerPlayerEvents.LEAVE"
        && listener.fabric_interface_method()
            == Some(("onLeave", "(Lnet/minecraft/server/level/ServerPlayer;)V"))
}

/// Whether [`run_listeners`] runs `listener`: a Fabric listener of one of
/// [`DISPATCHED_EVENTS`] that returns nothing and is handed the server or one level, one of
/// `ServerPlayerEvents.LEAVE` (each firing must still prove its leaver,
/// `EventFiring::unproven_leaver`), or a
/// Fabric listener of one of [`DECIDING_EVENTS`] whose callback answers a `boolean` or an
/// `InteractionResult`. An embedder counts every other listener the start recorded as not
/// dispatched.
pub fn dispatched(listener: &GameListener) -> bool {
    (listener.fabric_void_server_or_level() && DISPATCHED_EVENTS.contains(&listener.event))
        || fabric_leave(listener)
        || (listener.loader == EventLoader::Fabric
            && listener.event == GameEvent::RegisterCommands
            && answer_of(listener) == Some(Answer::Nothing))
        || (listener.loader == EventLoader::Fabric
            && DECIDING_EVENTS.contains(&listener.event)
            && matches!(
                answer_of(listener),
                Some(Answer::Allow | Answer::Interaction)
            ))
}

/// What a Fabric callback answers, by its interface method's return type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    /// `void`
    Nothing,
    /// `boolean`: `false` stops the invoker and cancels.
    Allow,
    /// `InteractionResult`: anything but `PASS` stops the invoker and is the event's result.
    Interaction,
}

/// The internal name of `InteractionResult`, and its descriptor.
const INTERACTION_RESULT: &str = "net/minecraft/world/InteractionResult";
const INTERACTION_RESULT_TYPE: &str = "Lnet/minecraft/world/InteractionResult;";

fn answer_of(listener: &GameListener) -> Option<Answer> {
    let (_, descriptor) = listener.fabric_interface_method()?;
    match descriptor.rsplit_once(')')?.1 {
        "V" => Some(Answer::Nothing),
        "Z" => Some(Answer::Allow),
        INTERACTION_RESULT_TYPE => Some(Answer::Interaction),
        _ => None,
    }
}

/// What one listener's Java answer was, read exactly ([`call_listener`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decided {
    Nothing,
    Allow(bool),
    /// The `InteractionResult` constant's name (`SUCCESS`, `PASS`...).
    Interaction(&'static str),
    /// An `InteractionResult` [`interaction_name`] can't read, counted. It is not the `PASS`
    /// constant, so Fabric's invoker stops at it and the event is cancelled with it; which
    /// result the game then gets is not known, so the firing names none (the game reads that as
    /// `PASS`).
    Unread,
}

impl Decided {
    /// What the answer does to the firing, as Fabric's invoker and the interpreter's
    /// `GameListener::decide` take it: `false` cancels, an `InteractionResult` other than
    /// `PASS` cancels and is the event's result; either stops the invoker.
    fn apply(self, firing: &mut EventFiring) -> horizon_native_java::events::ListenerRun {
        let stop = match self {
            Self::Nothing | Self::Allow(true) | Self::Interaction("PASS") => false,
            Self::Allow(false) | Self::Unread => true,
            Self::Interaction(name) => {
                firing.interaction = Some(name.to_owned());
                true
            }
        };
        if stop {
            firing.cancelled = true;
        }
        horizon_native_java::events::ListenerRun { ran: true, stop }
    }
}

/// Run `listeners` for `firing`, in order, on the attached thread that owns the open session,
/// with the host in the session (inside a [`Session::hand_over`] window). Each one is the Java
/// object the bridge pinned when its Fabric `register` call crossed (`pinned_object_for`),
/// called through its field's interface method with the event's arguments, which
/// `GameListener::enter` builds exactly as the interpreter's run does (`fabric_arguments`) and
/// the bridge hands over as the game objects' shims (`bridge::java_for`).
///
/// Only listeners [`dispatched`] accepts are run; any other is refused, counted. A listener
/// whose answer decides stops the batch, as Fabric's invoker stops: the ones after it don't run
/// (`ListenerRun::default()`), and the embedder runs no later listener of the firing either.
/// An answer that can't be read exactly is counted, and stops as Fabric's invoker stops at it
/// ([`Decided::Unread`]). A listener that cannot be reached
/// (its object was not pinned, an argument has no shim object) is counted in the host as
/// `bridge: hotspot: ...` and fails; a Java exception out of it fails it, as on the
/// interpreter.
pub fn run_listeners<'a>(
    env: &mut JNIEnv<'_>,
    listeners: impl IntoIterator<Item = &'a GameListener>,
    firing: &mut EventFiring,
) -> Vec<ListenerOutcome> {
    run_batch(listeners, firing, |listener, arguments| {
        env.with_local_frame(16, |env| {
            Ok::<_, jni::errors::Error>(bridge::weapon_files::during(env, |env| {
                call_listener(env, listener, arguments)
            }))
        })
        .unwrap_or_else(|error| Err(format!("{error}: {}", crate::java_error(env))))
    })
}

/// The host's drain of submitted client tasks, ended however the drain ends.
struct ClientDrain;

impl Drop for ClientDrain {
    fn drop(&mut self) {
        let _ = bridge::try_with(|state| state.backend.host().end_client_task_drain());
    }
}

/// Run the tasks the entrypoints handed to `Minecraft.submit`, oldest first, until none waits:
/// `Minecraft.runAllTasks`, called on the first client tick. One outcome per task. An exception
/// completes the task's own future, where vanilla leaves it unseen, and is its failure here too.
pub fn run_client_tasks(env: &mut JNIEnv<'_>) -> Vec<ListenerOutcome> {
    if let Err(fail) = bridge::try_with(|state| state.backend.host().begin_client_task_drain()) {
        return vec![Err(format!("bridge session: {fail:?}"))];
    }
    let _drain = ClientDrain;
    let mut outcomes = Vec::new();
    loop {
        let pin = match bridge::try_with(|state| state.take_client_task()) {
            Ok(Some(pin)) => pin,
            Ok(None) => return outcomes,
            Err(fail) => {
                outcomes.push(Err(format!("bridge session: {fail:?}")));
                return outcomes;
            }
        };
        let Some(pin) = pin else {
            outcomes.push(Err(count("Minecraft.submit task has no runner".into())));
            continue;
        };
        let run = bridge::mod_call(|| {
            env.call_static_method(
                "decaf/rt/neoforge/Lifecycle",
                "runWork",
                "(Ljava/lang/Runnable;Ljava/util/concurrent/CompletableFuture;)V",
                &[pin.runner.as_obj().into(), pin.future.as_obj().into()],
            )
        })
        .map(|_| horizon_native_java::events::ListenerRun {
            ran: true,
            stop: false,
        })
        .map_err(|_| crate::java_error(env));
        outcomes.push(run);
    }
}

/// Only an explicit owner job changes the world lifetime. An empty firing is still a firing.
pub enum ServerBoundary {
    Start {
        dedicated: bool,
    },
    Levels(Option<std::sync::Arc<horizon_native_java::events::ServerLevels>>),
    BeforeStopped {
        dedicated: bool,
        levels: Option<std::sync::Arc<horizon_native_java::events::ServerLevels>>,
    },
    /// An SDK retirement for an attempt which never delivered about-to-start.
    FailedBeforeStart {
        dedicated: bool,
    },
    /// After all logout listeners, even when no listener was registered.
    PlayerLeft(u128),
    /// A player was cloned into a new `ServerPlayer` (`PlayerList#respawn`), from life `from` to
    /// life `to` (`(session, life)`, the façade's counts), `death` unless it was the End exit:
    /// Fabric's attachment transfer runs here (`bridge::player_cloned`), once per clone.
    PlayerCloned {
        uuid: u128,
        from: (u32, u32),
        to: (u32, u32),
        death: bool,
    },
    EndIntegrated,
}

/// Run with this session's host installed, before its next hand_over drains bridge counts.
pub fn server_boundary(env: &mut JNIEnv<'_>, edge: ServerBoundary) -> Result<(), String> {
    let status = match edge {
        ServerBoundary::Start { dedicated } => {
            // A server that never stopped here left a tree nobody read. This one's `Commands`
            // is a new object, and starts empty.
            if commands::unread() {
                commands::forget(env);
            }
            bridge::try_with(|state| state.start_server(dedicated))
                .map_err(|fail| format!("bridge session: {fail:?}"))
                .and_then(|result| result)
        }
        // These view functions own the bridge borrow. They can drop it to initialize a
        // level class and then retry the update on the same attached thread.
        ServerBoundary::Levels(levels) => bridge::set_server_levels(env, levels.as_deref()),
        ServerBoundary::BeforeStopped { levels, .. } => {
            // `stopServer` saved and removed every player before `SERVER_STOPPED`
            // (`PlayerList#removeAll`): their attachments' save points. If the state can't be
            // entered here (no session, or a re-entrant borrow), the lives stay unretired and
            // `drop_attachment_lives` counts them when the server's state is released
            // (`end_server`, `release_server_models`); the stop itself goes on as before.
            let _ = bridge::try_with(|state| state.attachments_server_stopping());
            bridge::begin_server_stopped(env, levels.as_deref())
        }
        ServerBoundary::FailedBeforeStart { .. } => bridge::begin_failed_server_stopped(env),
        ServerBoundary::PlayerLeft(uuid) => bridge::try_with(|state| {
            state.player_left(uuid);
        })
        .map_err(|fail| format!("bridge session: {fail:?}")),
        ServerBoundary::PlayerCloned {
            uuid,
            from,
            to,
            death,
        } => bridge::player_cloned(env, uuid, from, to, death),
        ServerBoundary::EndIntegrated => {
            let released = bridge::try_with(|state| state.end_server());
            commands::forget(env);
            released
                .map(|_| ())
                .map_err(|fail| format!("bridge session: {fail:?}"))
        }
    };
    // A failed JNI update can leave an exception pending. No further Java runs for this
    // pack. Keep the owner usable for its final cleanup without recounting the refusal.
    if status.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    status
}

/// [`run_listeners`]' batch: each listener [`dispatched`] accepts entered, `call`ed with its
/// arguments and left ([`run_one`]), in order, until one decides. `call` is the Java call; a
/// unit test hands in its own (r5 re-review M2: the per-listener catch below has a test).
fn run_batch<'a>(
    listeners: impl IntoIterator<Item = &'a GameListener>,
    firing: &mut EventFiring,
    mut call: impl FnMut(&GameListener, &[horizon_native_java::Value]) -> Result<Decided, String>,
) -> Vec<ListenerOutcome> {
    let mut listeners = listeners.into_iter().peekable();
    let server = server_class(firing, listeners.peek().is_some());
    let mut stopped = false;
    let mut noted = false;
    listeners
        .map(|listener| {
            if stopped {
                return Ok(horizon_native_java::events::ListenerRun::default());
            }
            if let Err(why) = &server {
                return Err(why.clone());
            }
            if !dispatched(listener) {
                return Err(count(format!(
                    "listener for {} not dispatched (not an event Decaf runs on HotSpot)",
                    listener.source
                )));
            }
            // A logout whose player may be another login's reaches no Java, counted for each
            // listener that would have had it.
            if fabric_leave(listener)
                && let Some(why) = firing.unproven_leaver()
            {
                return Err(count(format!(
                    "listener for {} not dispatched: {why}",
                    listener.source
                )));
            }
            // w1220 P5 re-check 2 (R2-P2-1): once per firing, before its first listener runs,
            // the firing is a hooked answer: the game code that reaches it on a real server
            // may be woven, and the host built the listener's objects without it.
            if !std::mem::replace(&mut noted, true) {
                let event = firing.event;
                let _ = bridge::try_with(|state| state.note_firing_hooks(event));
            }
            // A panic in one listener's crossing fails that listener, counted, and the batch
            // goes on: the listeners before it keep what they answered (H10 in-game r4 review
            // m3; the embedder's own catch around the batch is the backstop). `Leave` has put
            // the firing back by the time the panic is caught.
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_one(listener, firing, |arguments| call(listener, arguments))
            }))
            .unwrap_or_else(|payload| {
                let why = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_else(|| "a panic without a message".to_owned());
                // Even dropping a panic payload may unwind.
                crate::native::catch(|| drop(payload));
                Err(count(format!(
                    "listener for {} panicked in Decaf: {why}",
                    listener.source
                )))
            });
            stopped = run.as_ref().is_ok_and(|run| run.stop);
            run
        })
        .collect()
}

/// The firing says which server runs, so the server's handle crosses as the exact
/// `IntegratedServer` or `DedicatedServer` (`State::set_server_class`). A session whose server
/// changed kind runs nothing of the firing: the object it handed out is of the other class.
/// Counted once.
///
/// A firing that runs no listener (`any` false: the mod's collect-only window at a tick's end,
/// `engine_hotspot::tick_ended`) hands out no server, so it says nothing about the class (H10
/// in-game r4 review B2: that window once named an `IntegratedServer` on a dedicated server
/// and counted a conflict every tick).
fn server_class(firing: &EventFiring, any: bool) -> Result<(), String> {
    if !any {
        return Ok(());
    }
    bridge::try_with(|state| state.set_server_class(firing.facade.dedicated))
        .map_err(|fail| format!("bridge session: {fail:?}"))
        .and_then(|said| said.map_err(count))
}

/// One listener of [`run_listeners`]: `GameListener::enter`, then `call` with its arguments,
/// then `GameListener::leave`, which a [`Leave`] guard runs even when `call` unwinds (H10
/// in-game review M2). The embedder catches a panic and goes on serving the session, so a
/// skipped `leave` would leave the firing installed in the host (`game_event`) and the host's
/// call log unrewound for every later firing.
fn run_one(
    listener: &GameListener,
    firing: &mut EventFiring,
    call: impl FnOnce(&[horizon_native_java::Value]) -> Result<Decided, String>,
) -> ListenerOutcome {
    let entered = bridge::try_with(|state| listener.enter(firing, state.backend.host()))
        .map_err(|fail| format!("bridge session: {fail:?}"))?
        .map_err(|error| error.to_string())?;
    let Some(entered) = entered else {
        return Ok(horizon_native_java::events::ListenerRun::default());
    };
    let leave = Leave {
        listener,
        firing: &mut *firing,
        call: Some(entered),
    };
    let arguments = &leave.call.as_ref().expect("entered").arguments;
    let result = bridge::mod_call(|| call(arguments));
    drop(leave);
    // After `leave`, which puts back what the call did to the host's copy of the firing: the
    // interpreter decides after it too (`run_game_listener`).
    result.map(|decided| decided.apply(firing))
}

/// Runs `GameListener::leave` for an entered listener call when dropped ([`run_one`]).
struct Leave<'l, 'f> {
    listener: &'l GameListener,
    firing: &'f mut EventFiring,
    call: Option<horizon_native_java::events::ListenerCall>,
}

impl Drop for Leave<'_, '_> {
    fn drop(&mut self) {
        if let Some(call) = self.call.take() {
            let _ = bridge::try_with(|state| {
                self.listener.leave(call, self.firing, state.backend.host())
            });
        }
    }
}

/// What the dispatch thread's code has raised and counted so far: a failure traces to them.
fn marks() -> (usize, usize) {
    bridge::try_with(|state| {
        (
            state.context_refusal_count(bridge::current_exec_context()),
            state.backend.host().unknown_host_call_count(),
        )
    })
    .unwrap_or_default()
}

/// Hook runners include the injection site in the report. Match linkage errors
/// against the JVM exception itself, just as for an ordinary entrypoint.
fn hook_exception(report: &str) -> &str {
    report.split_once(": ").map_or(report, |(_, error)| error)
}

/// What `text`, the failure of code that started at `before` ([`marks`]), traces back to.
fn failure_cause(text: &str, before: (usize, usize)) -> FailureCause {
    let after = marks();
    if after.0 > before.0 {
        FailureCause::Refused
    } else if refused_in_chain(text) {
        FailureCause::RefusedEarlier
    } else if let Some(gap) = shim_gap(text, bridge::is_shim_class) {
        // H10 round 2: a shim gap is counted, so the failure traces to a count.
        count(format!("shim gap: {gap}"));
        FailureCause::ShimGap(gap)
    } else {
        FailureCause::Untraced {
            counted: after.1 > before.1,
        }
    }
}

/// Count `what` in the session's host as a binding Decaf did not make (`bridge: hotspot: ...`),
/// and answer it as the failure's reason.
fn count(what: String) -> String {
    let _ = bridge::try_with(|state| {
        state
            .backend
            .host()
            .note_unknown_game_hook(&format!("hotspot: {what}"))
    });
    what
}

/// One listener's Java call (see [`run_listeners`]), and its answer.
fn call_listener(
    env: &mut JNIEnv<'_>,
    listener: &GameListener,
    arguments: &[horizon_native_java::Value],
) -> Result<Decided, String> {
    let (Some(registered), Some((name, descriptor))) =
        (listener.registered(), listener.fabric_interface_method())
    else {
        return Err(count(format!(
            "listener for {} has no registered object",
            listener.source
        )));
    };
    let Some(object) = bridge::try_with(|state| state.pinned_object_for(registered))
        .ok()
        .flatten()
    else {
        return Err(count(format!(
            "listener for {} not pinned by the bridge",
            listener.source
        )));
    };
    let Some(types) = parameter_types(descriptor) else {
        return Err(count(format!(
            "listener for {} takes a primitive or array argument ({descriptor})",
            listener.source
        )));
    };
    if types.len() != arguments.len() {
        return Err(count(format!(
            "listener for {} takes {} arguments, the event passes {}",
            listener.source,
            types.len(),
            arguments.len()
        )));
    }
    let mut objects = Vec::with_capacity(arguments.len());
    for (value, ty) in arguments.iter().zip(&types) {
        // The dispatcher and build context a `CommandRegistrationCallback` is handed: the
        // session's one each, as vanilla's one `Commands` hands every listener its own.
        let kind = match value {
            horizon_native_java::Value::Host(handle) => Some(handle.kind()),
            _ => None,
        };
        let crossed = match kind {
            Some(horizon_native_java::HostKind::BrigadierDispatcher)
                if value == &horizon_native_java::server_dispatcher() =>
            {
                commands::callback_dispatcher(env)
            }
            Some(horizon_native_java::HostKind::CommandBuildContext)
                if value == &horizon_native_java::server_build_context() =>
            {
                commands::build_context(env, value.clone(), ty)
            }
            Some(
                horizon_native_java::HostKind::BrigadierDispatcher
                | horizon_native_java::HostKind::CommandBuildContext,
            ) => Err("not a server command argument".into()),
            _ => bridge::java_for_or_why(env, value.clone(), ty),
        };
        match crossed {
            Ok(object) => objects.push(object),
            Err(why) => {
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                // The count's key stays one per listener and type; the failure says why.
                let what = count(format!(
                    "listener for {}: no {ty} to hand it",
                    listener.source
                ));
                return Err(format!("{what} ({why})"));
            }
        }
    }
    let args: Vec<jni::objects::JValue<'_, '_>> = objects
        .iter()
        .map(|object| jni::objects::JValue::Object(object.as_obj()))
        .collect();
    let window = bridge::stack_window::open(env, listener.event, object.as_obj());
    let answer = env
        .call_method(object.as_obj(), name, descriptor, &args)
        .map_err(|_| {
            // The exception first, then the class whose listener threw it: the text alone
            // doesn't say which mod's listener failed.
            let error = crate::java_error(env);
            match callback_class(env, object.as_obj()) {
                Some(class) => format!("{class}: {error}"),
                None => error,
            }
        })?;
    drop(window);
    match answer_of(listener) {
        Some(Answer::Allow) => answer.z().map(Decided::Allow).map_err(|_| {
            count(format!(
                "listener for {} answered no boolean",
                listener.source
            ))
        }),
        Some(Answer::Interaction) => {
            let result = answer.l().ok();
            match result.and_then(|result| interaction_name(env, &result)) {
                Some(name) => Ok(Decided::Interaction(name)),
                None => {
                    count(format!(
                        "listener for {} answered an InteractionResult Decaf can't read",
                        listener.source
                    ));
                    Ok(Decided::Unread)
                }
            }
        }
        Some(Answer::Nothing) | None => Ok(Decided::Nothing),
    }
}

/// The name of the `InteractionResult` a listener answered, exactly, or `None`.
///
/// Fabric's invoker compares the answer with `InteractionResult.PASS` by identity and hands any
/// other object on as the event's result, so only identity names a constant here: the answer
/// is the object the bridge handed out for one of five fields (`SUCCESS`, `SUCCESS_SERVER`,
/// `CONSUME`, `FAIL`, `PASS`), or a `Fail` made anew (a record with no components: every one is
/// the same answer as `FAIL`). The bridge says which object it is: a shim's own static fields
/// are never filled, its routed getters answer them. Anything else is `None`: a `Success` made
/// anew carries a swing source and an item the firing can't hold, a `Pass` made anew stops the
/// invoker where `PASS` doesn't, `TRY_WITH_EMPTY_HAND` has no name a firing can hold, and `null`
/// is no answer. A Java exception on the way is cleared and reads as `None` too.
pub(crate) fn interaction_name(
    env: &mut JNIEnv<'_>,
    result: &jni::objects::JObject<'_>,
) -> Option<&'static str> {
    if result.is_null() {
        return None;
    }
    let constant = match bridge::linked_value(env, result) {
        Ok(Some(horizon_native_java::Value::Host(handle))) => handle.interaction_constant(),
        _ => None,
    };
    let named = match constant {
        Some("TRY_WITH_EMPTY_HAND") => None,
        Some(name) => Some(name),
        None => env
            .is_instance_of(result, format!("{INTERACTION_RESULT}$Fail"))
            .unwrap_or(false)
            .then_some("FAIL"),
    };
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    named
}

/// The class of a listener's callback object, for its failures (H10 in-game round 3). A
/// lambda's hidden class is named `Owner$$Lambda/0x…`, an address that changes from run to run,
/// so the name stops at `$$Lambda`: the `ticks` report keys failures by their text. `None` when
/// Java can't say (the call's own exception is already cleared).
fn callback_class(env: &mut JNIEnv<'_>, object: &jni::objects::JObject<'_>) -> Option<String> {
    let class = env.get_object_class(object).ok()?;
    let name = env
        .call_method(&class, "getName", "()Ljava/lang/String;", &[])
        .ok()?
        .l()
        .ok()?;
    let name: String = env.get_string((&name).into()).ok()?.into();
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    Some(lambda_owner(&name).to_owned())
}

/// A class name up to `$$Lambda` (a lambda's hidden class), or the whole name.
fn lambda_owner(name: &str) -> &str {
    match name.find("$$Lambda") {
        Some(at) => &name[..at + "$$Lambda".len()],
        None => name,
    }
}

/// The parameter types of a method descriptor whose parameters are all references
/// (`(Lnet/minecraft/server/MinecraftServer;)V`), as field descriptors. `None` for any other:
/// a primitive or array parameter is not among the events [`run_listeners`] runs, and a
/// descriptor that is not one refuses too (H10 in-game review m5: the list used to end at the
/// first such parameter, so `(Lx;I)V` read as one reference).
fn parameter_types(descriptor: &str) -> Option<Vec<String>> {
    let (params, _) = descriptor.strip_prefix('(')?.split_once(')')?;
    let mut out = Vec::new();
    let mut rest = params;
    while !rest.is_empty() {
        let (class, tail) = rest.strip_prefix('L')?.split_once(';')?;
        out.push(format!("L{class};"));
        rest = tail;
    }
    Some(out)
}

/// lazyparse: run an embedder's `read` of a started jar ([`FabricStart::jar`]: its listeners,
/// its game hooks) after the session closed.
///
/// The root jar's classes were dropped after resolve. A read that needs all of one parses it
/// again from the jar on disk, and a jar that changed on disk since the start refuses that
/// re-parse with a panic (`horizon_native_java::jar_bytes`). Here that panic is caught: it is
/// counted in `host` under `bridge: hotspot: ` + [`bridge::POISONED_BY_JAR`] (once, however
/// many reads were refused), and `Err` gives the refusal's text. The embedder refuses the jar
/// with it: nothing it would bind from those reads is known. Any other panic goes on
/// unwinding.
pub fn read_jar<R>(host: &mut StdHost, read: impl FnOnce(&mut StdHost) -> R) -> Result<R, String> {
    let payload = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(host))) {
        Ok(answer) => return Ok(answer),
        Err(payload) if horizon_native_java::is_jar_source_refusal(&*payload) => payload,
        Err(payload) => std::panic::resume_unwind(payload),
    };
    let why = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_else(|| "a panic without a message".to_owned());
    // Even dropping a panic payload may unwind.
    crate::native::catch(|| drop(payload));
    let what = format!("hotspot: {}", bridge::POISONED_BY_JAR);
    let key = format!("bridge: {what}");
    if !host
        .unknown_host_calls()
        .iter()
        .any(|(site, _)| *site == key)
    {
        host.note_unknown_game_hook(&what);
    }
    Err(format!("{}: {why}", bridge::POISONED_BY_JAR))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    /// The total is unknown until the start has the launch's slots, and a point names a stage
    /// and counts slots without claiming that any of them worked.
    #[test]
    fn start_progress_reads_as_a_position() {
        let progress = StartProgress::default();
        let line = || progress.point().to_string();
        assert_eq!(line(), "stage=preparing completed=0 total=unknown");
        progress.set("loading", 0, 383);
        assert_eq!(line(), "stage=loading completed=0 total=383");
        progress.set(entrypoint_stage("main"), 212, 383);
        assert_eq!(line(), "stage=main completed=212 total=383");
        progress.set(entrypoint_stage("client"), 213, 383);
        assert_eq!(line(), "stage=client completed=213 total=383");
        progress.set("finishing", 383, 383);
        assert_eq!(line(), "stage=finishing completed=383 total=383");
        assert_eq!(entrypoint_stage("modmenu"), "other");
    }

    /// H10 in-game round 2: a `LinkageError` is a shim gap when what it misses is the shims'
    /// (a member of a shim class, a class of the shims' namespaces) or it was thrown in a shim
    /// or Decaf's runtime; a mod's own missing member, or any other error, is not.
    #[test]
    fn a_linkage_error_in_the_shims_is_a_shim_gap() {
        let shims = [
            "net/minecraft/resources/IdentifierException",
            "net/minecraft/Foo",
        ];
        let gap = |text: &str| shim_gap(text, |class| shims.contains(&class));
        let ctor = "java.lang.NoSuchMethodError: 'void net.minecraft.resources.IdentifierException.<init>(java.lang.String)'";
        assert_eq!(
            gap(&format!("{ctor} (at a.A.onInitialize(A.java:5))")).as_deref(),
            Some(ctor)
        );
        for hook in ["bootstrap demo.Mixin#init", "launch main demo.Mixin#start"] {
            let report = format!("{hook}: {ctor} (at a.A.onInitialize(A.java:5))");
            assert_eq!(gap(hook_exception(&report)).as_deref(), Some(ctor));
        }
        // The mod's own class lacks the method: a shim type among its parameters is no gap.
        assert_eq!(
            gap(
                "java.lang.NoSuchMethodError: 'void a.Helper.run(net.minecraft.Foo)' (at a.A.b(A.java:1))"
            ),
            None
        );
        assert!(
            gap("java.lang.NoClassDefFoundError: net/minecraft/world/Gone (at a.A.x(A.java:1))")
                .is_some()
        );
        assert_eq!(
            gap("java.lang.NoClassDefFoundError: org/other/Lib (at a.A.x(A.java:1))"),
            None
        );
        // Thrown inside the runtime, whatever it names.
        assert!(
            gap("java.lang.IncompatibleClassChangeError: Expected static method (at app//decaf.rt.Bridge.call(Bridge.java:3))")
                .is_some()
        );
        // A wrapper's root cause.
        assert!(
            gap("java.lang.RuntimeException: wrapped (at a.A.b(A.java:2)) <- caused by \
                 java.lang.NoSuchFieldError: Class net.minecraft.Foo does not have member field 'int x' (at a.A.c(A.java:3))")
                .is_some()
        );
        assert!(
            gap("java.lang.AbstractMethodError: Receiver class a.Impl does not define or inherit an \
                 implementation of the resolved method 'abstract void run()' of interface net.minecraft.Foo.")
                .is_some()
        );
        // Not a linkage error, even in the runtime.
        assert_eq!(
            gap("java.lang.NullPointerException: x (at decaf.rt.Bridge.y(Bridge.java:1))"),
            None
        );
    }

    /// H10 in-game review m6: `dispatched` takes the eight void server and level events, and
    /// since round 3 the six Fabric events whose answer decides that it reads
    /// (`DECIDING_EVENTS`), and nothing else: not another answering event (`ALLOW_DAMAGE`),
    /// not a void event outside the eight (`JOIN`), not the same event on another loader.
    #[test]
    fn only_the_events_run_on_hotspot_are_dispatched() {
        let fabric =
            |event| GameListener::fabric_in_jvm(event, horizon_native_java::Value::Int(0)).unwrap();
        for event in DISPATCHED_EVENTS.into_iter().chain(DECIDING_EVENTS) {
            assert!(dispatched(&fabric(event)), "{event:?}");
        }
        assert_eq!(
            answer_of(&fabric(GameEvent::UseBlock)),
            Some(Answer::Interaction)
        );
        assert_eq!(
            answer_of(&fabric(GameEvent::BlockBreakBefore)),
            Some(Answer::Allow)
        );
        assert_eq!(
            answer_of(&fabric(GameEvent::ServerStarted)),
            Some(Answer::Nothing)
        );
        assert!(!dispatched(&fabric(GameEvent::LivingAllowDamage)));
        assert!(!dispatched(&fabric(GameEvent::PlayerJoin)));
        for event in [GameEvent::ServerStarted, GameEvent::UseBlock] {
            let mut neoforge = fabric(event);
            neoforge.loader = horizon_native_java::events::EventLoader::NeoForge;
            assert!(!dispatched(&neoforge), "{event:?}");
        }
        // Of the four Fabric fields of a login and a logout, one.
        let field = |source: &str| {
            GameListener::fabric_source_in_jvm(source, horizon_native_java::Value::Int(0)).unwrap()
        };
        for withheld in [
            "ServerPlayConnectionEvents.DISCONNECT",
            "ServerPlayConnectionEvents.JOIN",
            "ServerPlayerEvents.JOIN",
        ] {
            assert!(!dispatched(&field(withheld)), "{withheld}");
        }
        let leave = field("ServerPlayerEvents.LEAVE");
        assert!(dispatched(&leave));
        let mut neoforge = leave.clone();
        neoforge.loader = horizon_native_java::events::EventLoader::NeoForge;
        assert!(!dispatched(&neoforge));
        // DISCONNECT's callback under LEAVE's name.
        let mut renamed = field("ServerPlayConnectionEvents.DISCONNECT");
        renamed.source = leave.source;
        assert!(!dispatched(&renamed));
    }

    /// A proven logout hands each `LEAVE` listener its login's player. Any other calls none of
    /// them, each counted; a `DISCONNECT` listener of the same firing is never called.
    #[test]
    fn a_leave_listener_gets_its_logins_player_or_nothing() {
        use horizon_native_java::Value;
        use horizon_native_java::events::{EventContext, EventFacade, FacadePlayer};
        let _installing = bridge::installing();
        let facts = crate::facts::Facts::read("facts/fabric.txt").unwrap();
        let state = bridge::State::try_new(StdHost::default(), facts).unwrap();
        let _installation = bridge::install(state);
        let field = |source: &str| GameListener::fabric_source_in_jvm(source, Value::Int(0));
        let listeners = [
            field("ServerPlayerEvents.LEAVE").unwrap(),
            field("ServerPlayConnectionEvents.DISCONNECT").unwrap(),
            field("ServerPlayerEvents.LEAVE").unwrap(),
        ];
        let withheld = || {
            let calls = bridge::try_with(|state| state.backend.host().unknown_host_calls());
            (calls.unwrap().into_iter())
                .filter(|(call, _)| call.contains("LEAVE not dispatched"))
                .map(|(_, n)| n)
                .sum::<usize>()
        };
        let fire = |leaver| {
            let row = FacadePlayer {
                uuid: 42,
                level: Some("minecraft:the_nether".into()),
                entity_id: Some(7),
                session: 3,
                life: 1,
                ..FacadePlayer::default()
            };
            let facade = EventFacade {
                players: vec![row],
                ..EventFacade::default()
            };
            let context = EventContext {
                player: Some(42),
                leaver,
                ..EventContext::default()
            };
            let mut firing = EventFiring::new(GameEvent::PlayerLeave, facade.into(), context);
            let mut handed = Vec::new();
            let (ok, counted) = bridge::admitted(|| {
                let before = withheld();
                let outcomes = run_batch(&listeners, &mut firing, |_, arguments| {
                    let [Value::Host(player)] = arguments else {
                        panic!("{arguments:?}")
                    };
                    handed.push(player.key().to_owned());
                    Ok(Decided::Nothing)
                });
                let ok: Vec<bool> = outcomes.iter().map(Result::is_ok).collect();
                (ok, withheld() - before)
            });
            (ok, handed, counted)
        };
        let player = format!("game/player/{:032x}/3.1/7", 42);
        assert_eq!(
            fire(Some(Ok((3, 7)))),
            (vec![true, false, true], vec![player.clone(), player], 0)
        );
        // Not said, refused by the embedder, another login's row, another body.
        for leaver in [
            None,
            Some(Err("overlap")),
            Some(Ok((2, 7))),
            Some(Ok((3, 6))),
        ] {
            assert_eq!(fire(leaver), (vec![false; 3], vec![], 2), "{leaver:?}");
        }
    }

    /// H10 in-game round 3: an answer decides the firing as Fabric's invoker and the
    /// interpreter's `GameListener::decide` take it: `false` and any `InteractionResult` but
    /// `PASS` stop and cancel, the result naming the event's; an unread answer stops and cancels
    /// naming none; `true`, `PASS` and `void` change nothing.
    #[test]
    fn an_answer_decides_the_firing_as_fabric_does() {
        let decide = |decided: Decided| {
            let mut firing = EventFiring::new(
                GameEvent::UseBlock,
                std::sync::Arc::default(),
                horizon_native_java::events::EventContext::default(),
            );
            let run = decided.apply(&mut firing);
            assert!(run.ran);
            (run.stop, firing.cancelled, firing.interaction)
        };
        assert_eq!(decide(Decided::Nothing), (false, false, None));
        assert_eq!(decide(Decided::Allow(true)), (false, false, None));
        assert_eq!(decide(Decided::Interaction("PASS")), (false, false, None));
        assert_eq!(decide(Decided::Allow(false)), (true, true, None));
        assert_eq!(decide(Decided::Unread), (true, true, None));
        for name in ["SUCCESS", "SUCCESS_SERVER", "CONSUME", "FAIL"] {
            assert_eq!(
                decide(Decided::Interaction(name)),
                (true, true, Some(name.to_owned())),
                "{name}"
            );
        }
    }

    /// H10 in-game round 3 (review m6): a drain moves into the host only what the bridge
    /// refused since the last one, each refusal once however many hand-overs follow.
    #[test]
    fn a_drain_moves_only_what_was_refused_since_the_last() {
        let facts = crate::facts::Facts::read("facts/fabric.txt").unwrap();
        let mut state = bridge::State::try_new(StdHost::default(), facts).unwrap();
        let mut moved = Moved::default();
        state.refusals.push("first".into());
        Session::drain_counts(&mut moved, &mut state);
        Session::drain_counts(&mut moved, &mut state);
        state.refusals.push("second".into());
        Session::drain_counts(&mut moved, &mut state);
        Session::drain_counts(&mut moved, &mut state);
        // The host's keys, not the drains' totals: those also move the process-wide refusals
        // outside the bridge context, which other tests may raise meanwhile.
        let counted = state.backend.host().unknown_host_calls();
        let count = |key: &str| {
            counted
                .iter()
                .find(|(site, _)| site == key)
                .map_or(0, |(_, n)| *n)
        };
        assert_eq!(count("bridge: hotspot: first"), 1, "{counted:?}");
        assert_eq!(count("bridge: hotspot: second"), 1, "{counted:?}");
    }

    /// H10 in-game round 3 (review m6): a read refused because the jar changed on disk answers
    /// `Err`, counted once in the host however many reads were refused; an answer passes, and
    /// any other panic goes on unwinding.
    #[test]
    fn a_refused_jar_read_is_counted_once() {
        let refusal = || "refused to read probe.jar: it changed on disk".to_owned();
        let payload: Box<dyn std::any::Any + Send> = Box::new(refusal());
        assert!(horizon_native_java::is_jar_source_refusal(&*payload));
        let mut host = StdHost::default();
        for _ in 0..2 {
            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                read_jar(&mut host, |_| -> usize { std::panic::panic_any(refusal()) })
            }));
            assert!(answer.is_ok(), "a refused jar read unwound past read_jar");
            let why = answer.unwrap().unwrap_err();
            assert!(why.starts_with(bridge::POISONED_BY_JAR), "{why}");
        }
        let key = format!("bridge: hotspot: {}", bridge::POISONED_BY_JAR);
        let counted = host.unknown_host_calls();
        assert_eq!(
            counted
                .iter()
                .find(|(site, _)| *site == key)
                .map(|(_, n)| *n),
            Some(1),
            "{counted:?}"
        );
        assert_eq!(read_jar(&mut host, |_| 7), Ok(7));
        let other = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            read_jar(&mut host, |_| -> usize { panic!("another panic") })
        }));
        assert!(other.is_err());
    }

    /// H10 in-game round 3: a listener's failure names its callback's class, a lambda's without
    /// the run's address.
    #[test]
    fn a_lambda_callback_is_named_by_its_owner() {
        assert_eq!(
            lambda_owner("journeymap.common.Fabric$$Lambda/0x00007f3c1c4a2b10"),
            "journeymap.common.Fabric$$Lambda"
        );
        assert_eq!(lambda_owner("a.b.Handler"), "a.b.Handler");
    }

    /// H10 in-game review m5: only an all-reference descriptor has parameter types.
    #[test]
    fn parameter_types_take_only_reference_parameters() {
        assert_eq!(
            parameter_types("(Lnet/minecraft/server/MinecraftServer;)V"),
            Some(vec!["Lnet/minecraft/server/MinecraftServer;".to_owned()])
        );
        assert_eq!(parameter_types("()V"), Some(vec![]));
        assert_eq!(parameter_types("(La/B;I)V"), None);
        assert_eq!(parameter_types("(La/B;[La/C;)V"), None);
        assert_eq!(parameter_types("(La/B)V"), None);
        assert_eq!(parameter_types("La/B;"), None);
    }

    /// H10 in-game review M2: a listener call that unwinds still leaves. `leave` takes the
    /// firing back out of the host, with what the call did to it: here a cancellation the call
    /// makes in the host's copy before it panics.
    #[test]
    fn a_listener_that_panics_still_leaves_the_host() {
        let _installing = bridge::installing();
        let facts = crate::facts::Facts::read("facts/fabric.txt").unwrap();
        let state = bridge::State::try_new(StdHost::default(), facts).unwrap();
        let _installation = bridge::install(state);
        let event = GameEvent::ServerTickStart;
        let listener =
            GameListener::fabric_in_jvm(event, horizon_native_java::Value::Int(0)).unwrap();
        let new_firing = || {
            EventFiring::new(
                event,
                std::sync::Arc::default(),
                horizon_native_java::events::EventContext::default(),
            )
        };
        // What the call does to the host's copy of the firing.
        let cancel_in_host = || {
            let mut cancelled = new_firing();
            cancelled.cancelled = true;
            bridge::try_with(|state| state.backend.host().set_game_event_firing(Some(cancelled)))
                .unwrap();
        };
        // The session's thread is admitted, as `Session` admits it around `run_listeners`.
        let mut firing = new_firing();
        let ran = bridge::admitted(|| {
            run_one(&listener, &mut firing, |_| {
                cancel_in_host();
                Ok(Decided::Nothing)
            })
        });
        assert!(ran.is_ok() && firing.cancelled, "{ran:?}");
        let mut firing = new_firing();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            bridge::admitted(|| {
                run_one(&listener, &mut firing, |_| {
                    cancel_in_host();
                    panic!("a panic in Decaf's Rust");
                })
            })
        }));
        assert!(panicked.is_err(), "the call never ran");
        assert!(
            firing.cancelled,
            "the panicked call never left: its firing stayed in the host"
        );
    }

    /// r5 re-review M2 (r5's m3): a panic in one listener's crossing fails that listener,
    /// counted, and the batch goes on. The listener before it keeps the `Ok` it answered, and
    /// the one after it runs.
    #[test]
    fn a_listener_that_panics_fails_alone_and_is_counted() {
        let _installing = bridge::installing();
        let facts = crate::facts::Facts::read("facts/fabric.txt").unwrap();
        let state = bridge::State::try_new(StdHost::default(), facts).unwrap();
        let _installation = bridge::install(state);
        let event = GameEvent::ServerTickStart;
        let listener =
            || GameListener::fabric_in_jvm(event, horizon_native_java::Value::Int(0)).unwrap();
        let listeners = [listener(), listener(), listener()];
        let mut firing = EventFiring::new(
            event,
            std::sync::Arc::default(),
            horizon_native_java::events::EventContext::default(),
        );
        let mut calls = 0;
        // Each listener's run is a `mod_call` of its own: what one answered is out of its hands.
        let mut runs = Vec::new();
        // The counts are read inside `admitted`: the bridge answers only a thread it let in.
        let (outcomes, counted) = bridge::admitted(|| {
            let outcomes = run_batch(&listeners, &mut firing, |_, _| {
                calls += 1;
                runs.push(bridge::running_mod_call());
                if calls == 2 {
                    panic!("a panic in Decaf's Rust");
                }
                Ok(Decided::Nothing)
            });
            let counted =
                bridge::try_with(|state| state.backend.host().unknown_host_calls()).unwrap();
            (outcomes, counted)
        });
        let ran = horizon_native_java::events::ListenerRun {
            ran: true,
            stop: false,
        };
        assert_eq!(calls, 3, "the batch went on after the panic");
        assert!(
            runs[0] > 0 && runs[0] < runs[1] && runs[1] < runs[2],
            "{runs:?}"
        );
        assert_eq!(bridge::running_mod_call(), 0);
        assert_eq!(outcomes.len(), 3);
        assert_eq!(outcomes[0], Ok(ran), "{outcomes:?}");
        let why = outcomes[1].clone().unwrap_err();
        assert!(
            why.ends_with("panicked in Decaf: a panic in Decaf's Rust"),
            "{why}"
        );
        assert_eq!(outcomes[2], Ok(ran), "{outcomes:?}");
        // `count` keys it under `hotspot: `, and the host's game-hook count under `bridge: `.
        assert_eq!(
            counted,
            [(format!("bridge: hotspot: {why}"), 1)],
            "{counted:?}"
        );
    }

    /// w1220 P5 re-check 2 (R2-P2-1): a firing whose listener runs sets the file epoch, the
    /// firing as its cause, when some selected Mixin may hook game code (`changes` `None`:
    /// never settled), and leaves the root known when the selection targets no game class.
    /// A firing that runs no listener notes nothing. Revert: dropping the note in `run_batch`
    /// leaves the first case's root known.
    #[test]
    fn a_firing_that_runs_a_listener_is_a_hooked_answer() {
        let cause = |changes: Option<Vec<String>>, listeners: usize| {
            let _installing = bridge::installing();
            let facts = crate::facts::Facts::read("facts/fabric.txt").unwrap();
            let mut state =
                bridge::State::try_new(StdHost::default().with_real_fabric_selection(), facts)
                    .unwrap();
            state
                .backend
                .model_context()
                .settle_game_mixin_hooks(changes);
            let _installation = bridge::install(state);
            let event = GameEvent::ServerTickStart;
            let listeners: Vec<_> = (0..listeners)
                .map(|_| {
                    GameListener::fabric_in_jvm(event, horizon_native_java::Value::Int(0)).unwrap()
                })
                .collect();
            let mut firing = EventFiring::new(
                event,
                std::sync::Arc::default(),
                horizon_native_java::events::EventContext::default(),
            );
            bridge::admitted(|| {
                let outcomes = run_batch(&listeners, &mut firing, |_, _| Ok(Decided::Nothing));
                assert!(outcomes.iter().all(Result::is_ok), "{outcomes:?}");
                bridge::try_with(|state| match state.backend.model_context().file_epoch() {
                    (false, _) => None,
                    (true, cause) => Some(
                        cause.map_or_else(String::new, |(m, _)| format!("{}#{}", m.owner, m.name)),
                    ),
                })
                .unwrap()
            })
        };
        assert_eq!(
            cause(None, 2).as_deref(),
            Some("net/minecraft/server/MinecraftServer#<firing ServerTickStart>"),
            "a firing under unsettled hooks"
        );
        assert_eq!(cause(Some(Vec::new()), 2), None, "no game target at all");
        assert_eq!(cause(None, 0), None, "no listener ran");
    }

    /// H10 in-game round 2: a class initializer refused in one entrypoint fails every later
    /// user of the class with `Could not initialize class`, and the JVM keeps the refusal as
    /// the root cause. The text is the smoke run's, from the greedy-188 pack in game.
    #[test]
    fn a_class_initializer_refused_earlier_traces_to_the_refusal() {
        let cascade = "java.lang.NoClassDefFoundError: Could not initialize class \
            fuzs.puzzleslib.common.impl.core.proxy.ProxyImpl (at fuzs.puzzleslib.common.api.core.v1.\
            ModConstructor.construct(ModConstructor.java:37)) <- caused by \
            java.lang.ExceptionInInitializerError: Exception decaf.rt.Refused: encoding an answer: \
            Host(HostRef { kind: JarObject, key: \"fuzs/puzzleslib/fabric/impl/core/FabricCommonProxy#552\" }) \
            declared Ljava/lang/Object;: no shim class [in thread \"Thread-2\"] \
            (at decaf.rt.Bridge.call(Native Method))";
        assert!(refused_in_chain(cascade));
        // Not a shim gap: the class that failed to initialize is the mod's own.
        assert_eq!(shim_gap(cascade, |_| false), None);
        // A refusal thrown straight, or as a wrapper's root cause.
        assert!(refused_in_chain(
            "decaf.rt.Refused: host: unknown native host call a/B#c()V (at decaf.rt.Bridge.call(Native Method))"
        ));
        assert!(refused_in_chain(
            "java.lang.RuntimeException: boom (at a.A.b(A.java:1)) <- caused by decaf.rt.Refused: x (at y.Z.w(Z.java:1))"
        ));
        // A class initializer that failed on its own, or a message that only mentions one.
        assert!(!refused_in_chain(
            "java.lang.NoClassDefFoundError: Could not initialize class a.B (at a.A.b(A.java:1)) <- caused by \
             java.lang.ExceptionInInitializerError: Exception java.lang.NullPointerException: x [in thread \"main\"] \
             (at a.B.<clinit>(B.java:2))"
        ));
        assert!(!refused_in_chain(
            "java.lang.IllegalStateException: saw decaf.rt.Refused: earlier (at a.A.b(A.java:1))"
        ));
    }

    /// A `@Mixin` class with no members, padded by one large pool string so its jar entry is
    /// big and compressible: a lazy read keeps its bytes on disk.
    fn mixin_class(padding: &str) -> Vec<u8> {
        fn utf8(pool: &mut Vec<u8>, text: &str) {
            pool.push(1);
            pool.extend_from_slice(&(text.len() as u16).to_be_bytes());
            pool.extend_from_slice(text.as_bytes());
        }
        let mut pool = Vec::new();
        utf8(&mut pool, "m/HookMixin"); // #1
        pool.extend_from_slice(&[7, 0, 1]); // #2 class #1
        utf8(&mut pool, "java/lang/Object"); // #3
        pool.extend_from_slice(&[7, 0, 3]); // #4 class #3
        utf8(&mut pool, padding); // #5
        utf8(&mut pool, "RuntimeInvisibleAnnotations"); // #6
        utf8(&mut pool, "Lorg/spongepowered/asm/mixin/Mixin;"); // #7
        let mut out = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 52, 0, 8];
        out.extend_from_slice(&pool);
        // public super, this #2, super #4, no interfaces, fields or methods.
        out.extend_from_slice(&[0, 0x21, 0, 2, 0, 4, 0, 0, 0, 0, 0, 0]);
        // One attribute: `@Mixin`, invisible, with no element values.
        out.extend_from_slice(&[0, 1, 0, 6, 0, 0, 0, 6, 0, 1, 0, 7, 0, 0]);
        out
    }

    fn write_jar(path: &std::path::Path, padding: &str) {
        let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"hooks","version":"1"}"#)
            .unwrap();
        zip.start_file("m/HookMixin.class", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&mixin_class(&padding.repeat(400))).unwrap();
        std::fs::write(path, zip.finish().unwrap().into_inner()).unwrap();
    }

    /// An embedder's reads of a started jar whose file changed on disk after the start: the
    /// game-hook scan (which parses the `@Mixin` classes resolve dropped again) is refused,
    /// counted once in the host, and never unwinds into the embedder; a read that parses
    /// nothing (the listeners of a host that recorded none) still answers.
    #[test]
    fn only_the_resolvers_minecraft_version_selects() {
        assert_eq!(crate::loader::real::MINECRAFT, "26.3");
        assert!(resolvable_game_version(None).is_ok());
        assert!(resolvable_game_version(Some("26.3")).is_ok());
        for other in ["26.2", "26.3.1", "1.21.11", "26.3 "] {
            let refused = resolvable_game_version(Some(other)).unwrap_err();
            assert!(refused.contains(&format!("Minecraft {other}")), "{refused}");
        }
    }

    #[test]
    fn a_jar_changed_after_the_start_refuses_the_embedders_reads_counted_once() {
        let dir = std::env::temp_dir().join(format!("decaf-embed-read-jar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hooks.jar");
        write_jar(&path, "lazyparse embed ");
        let mut jar = NativeJar::from_path_lazy(&path).unwrap();
        // As resolve leaves the root jar: every parse dropped, `@Mixin` classes too.
        assert_eq!(jar.make_classes_dormant(), 1);
        write_jar(&path, "changed on disk! ");

        let mut host = StdHost::default();
        let listeners = read_jar(&mut host, |host| host.game_listeners(&jar, true)).unwrap();
        assert!(listeners.listeners.is_empty());
        let key = format!("bridge: hotspot: {}", bridge::POISONED_BY_JAR);
        let counted = |host: &StdHost| {
            host.unknown_host_calls()
                .into_iter()
                .find(|(site, _)| *site == key)
                .map_or(0, |(_, count)| count)
        };
        assert_eq!(counted(&host), 0);

        for _ in 0..2 {
            let refused = read_jar(&mut host, |_| {
                jar.plan_load_time_weave_with_game_hooks(horizon_native_java::MixinSide::Server)
                    .skipped
                    .len()
            })
            .unwrap_err();
            assert!(refused.starts_with(bridge::POISONED_BY_JAR), "{refused}");
            assert_eq!(counted(&host), 1, "one changed jar, one count");
        }
        let other = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            read_jar(&mut host, |_| -> () { panic!("not a jar refusal") })
        }));
        assert!(
            other.is_err(),
            "a panic that is not a refusal goes on unwinding"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// H10 in-game r4 review B2: a firing that runs no listener says nothing about the
    /// server's class. On a dedicated server the mod's collect-only window at a tick's end (no
    /// listener of `END_SERVER_TICK`) once named an `IntegratedServer` and counted a conflict
    /// every tick; it now names none, and a firing with a listener still checks.
    #[test]
    fn a_firing_with_no_listener_names_no_server_class() {
        let _installing = bridge::installing();
        let facts = crate::facts::Facts::read("facts/fabric.txt").unwrap();
        let mut state = bridge::State::try_new(StdHost::default(), facts).unwrap();
        // A START_LEVEL_TICK listener ran on the dedicated server.
        state.set_server_class(true).unwrap();
        let _installation = bridge::install(state);
        let firing = |dedicated| {
            EventFiring::new(
                GameEvent::ServerTickEnd,
                std::sync::Arc::new(horizon_native_java::events::EventFacade {
                    dedicated,
                    ..Default::default()
                }),
                horizon_native_java::events::EventContext::default(),
            )
        };
        let counted =
            || bridge::try_with(|state| state.backend.host().unknown_host_calls()).unwrap();
        bridge::admitted(|| {
            assert_eq!(server_class(&firing(false), false), Ok(()));
            assert_eq!(counted(), [], "no listener, no class named");
            assert_eq!(server_class(&firing(true), true), Ok(()));
            assert_eq!(counted(), []);
            // A listener of an integrated server's firing in a dedicated session: counted.
            assert!(server_class(&firing(false), true).is_err());
            assert_eq!(counted().len(), 1, "{:?}", counted());
        });
    }
}

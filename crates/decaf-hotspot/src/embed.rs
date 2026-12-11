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
use horizon_native_java::events::{EventFiring, GameEvent, GameListener};
use horizon_native_java::{NativeJar, StdHost};
use jni::JNIEnv;

/// One Fabric launch: the pack's root jars on one class loader, as `decaf-hotspot run` takes them.
pub struct FabricLaunch<'a> {
    /// The root jars, as files. Nested jars are selected and copied by the loader.
    pub jars: &'a [String],
    /// The stages to run: `fabric` is `main` then `server`; see `loader::fabric::stages`.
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
    /// Whether a selected nested jar contributed an entrypoint (H8's field).
    pub nested_entrypoints: bool,
}

/// One started launch: its open bridge session and the class path's private archive copies.
///
/// It belongs to the attached thread that started the launch (the bridge's installation is
/// thread-bound). Close it with [`Session::close`] on that thread, before `Vm::destroy`: the mod
/// class loader reads its jars from the copies. Dropping it without `close` still ends the
/// bridge session, but leaves the bridge's Java side (its reaper) running.
pub struct Session {
    installation: Option<bridge::Installation>,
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
/// Fabric would have selected that game's mods against that game's version. `None` (the
/// `decaf-hotspot run` launches, which have no running game) selects for that version.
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

/// The part of a launch that runs after the real selection and before the mod class loader:
/// the facts, the seeded host, and the interpreter-side bootstrap (`loader::fabric::prepare`).
/// Holds no JNI state.
pub struct Prepared {
    jar: NativeJar,
    host: StdHost,
    plan: fabric::Plan,
    facts: facts::Facts,
    selected_roots: Vec<usize>,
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
    let facts = facts::Facts::read(launch.facts)?;
    let selected_roots = selection.0.roots.iter().map(|(index, ..)| *index).collect();
    let game_classes = facts.minecraft_classes();
    let loader_exact = crate::loader::exact::loader_exact_shims_present(&facts);
    let (jar, mut host, plan) = fabric::prepare(
        launch.jars,
        launch.kind,
        &game_classes,
        loader_exact,
        selection.0,
    )?;
    horizon_native_java::release_unused_pool_text();
    crate::scale::trim_malloc();
    if let Some(version) = launch.game_version {
        host = host.with_game_version(version);
    }
    Ok(Prepared {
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
        jar,
        host,
        mut plan,
        facts: read,
        selected_roots,
    } = prepared;
    let entries = std::mem::take(&mut plan.entries);
    crate::sandbox::register(env)?;
    // `bridge::scope` closes its session when its closure returns; this one outlives the start,
    // so it is opened the way `scope` opens one and closed by `Session::close` the way `scope`
    // closes it.
    bridge::register(env)?;
    let installation = bridge::install(bridge::State::try_new(host, read)?);
    let mut session = Session {
        installation: Some(installation),
        moved: Moved::default(),
        spare: None,
        _plan: plan,
    };
    let plan = &mut session._plan;
    let body = (|| -> Result<_, String> {
        let jfacts = env.new_string(facts).map_err(|e| e.to_string())?;
        plan.open(env, &jfacts)?;

        let mut ran = 0;
        let mut failures = std::mem::take(&mut plan.bootstrap_failures);
        let booted = failures.is_empty();
        for (index, (kind, entry)) in entries.iter().enumerate().filter(|_| booted) {
            if let Some(reason) = plan.entry_failures.get(&index) {
                failures.push(format!("{kind} {}: {reason}", entry.class));
                continue;
            }
            if let Some(adapter) = &entry.adapter {
                failures.push(format!("{}: adapter {adapter} not supported", entry.class));
                continue;
            }
            let class = env.new_string(&entry.class).map_err(|e| e.to_string())?;
            let outcome = fabric::invoke(env, &class, entry, kind, plan.slots[index]);
            match outcome.and_then(|v| v.l().map_err(|e| e.to_string())) {
                Ok(thrown) if thrown.is_null() => ran += 1,
                Ok(thrown) => {
                    let text: String = env
                        .get_string((&thrown).into())
                        .map(Into::into)
                        .unwrap_or_default();
                    failures.push(format!("{kind} {}: {text}", entry.class));
                }
                Err(e) => failures.push(format!("{kind} {}: {e}", entry.class)),
            }
        }
        fabric::record_refused_loads(env, plan)?;
        fabric::record_missing_loads(env)?;
        env.call_static_method("decaf/rt/Driver", "releaseStartupCaches", "()V", &[])
            .map_err(|_| crate::java_error(env))?;
        bridge::verify_rewrite_cache(env)?;
        crate::scale::trim_malloc();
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
        Ok((ran, failures))
    })();
    let (ran, failures) = match body {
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
        nested_entrypoints: session._plan.nested_entrypoints,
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
        let moved = &mut self.moved;
        let spare = &mut self.spare;
        bridge::try_with(|state| {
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
        for what in &extra {
            state
                .backend
                .host()
                .note_unknown_game_hook(&format!("hotspot: {what}"));
        }
        extra.len()
    }

    /// Run `read` on the host in the session, on the session's thread, outside any Java call:
    /// for an embedder that keeps the host in between its dispatch windows (the
    /// `decaf-hotspot ticks` command) and reads it there.
    pub fn with_host<R>(&mut self, read: impl FnOnce(&mut StdHost) -> R) -> Result<R, String> {
        bridge::try_with(|state| read(state.backend.host()))
            .map_err(|fail| format!("bridge session: {fail:?}"))
    }

    /// The model session's tick boundary (`bridge::collection_point`, H4's
    /// `HostSession::collection_point`): its state is stored into the host, the interpreter's
    /// collection check runs, and the next calls adopt what survives. Call it inside a dispatch
    /// window (the host in), between ticks, on the session's thread.
    pub fn collection_point(&mut self) -> Result<(), String> {
        bridge::collection_point()
    }

    /// End the bridge session on its attached thread, as `bridge::scope` ends one: the
    /// session's state is stored and dropped with its global references, Java's handle table is
    /// reset, and the bridge's Java side (its reaper) is shut down. Whatever host is in the
    /// session is dropped with it.
    pub fn close(&mut self, env: &mut JNIEnv<'_>) {
        if self.installation.take().is_none() {
            return;
        }
        if let Ok(carriers) = env.find_class("decaf/rt/Carriers") {
            let _ = env.call_static_method(&carriers, "reset", "()V", &[]);
            let _ = env.delete_local_ref(carriers);
        }
        if let Ok(class) = env.find_class("decaf/rt/Bridge") {
            let _ = env.call_static_method(&class, "shutdown", "()V", &[]);
            let _ = env.delete_local_ref(class);
        }
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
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

/// Whether [`run_listeners`] runs `listener`: a Fabric listener of one of
/// [`DISPATCHED_EVENTS`] that returns nothing and is handed the server or one level. An
/// embedder counts every other listener the start recorded as not dispatched.
pub fn dispatched(listener: &GameListener) -> bool {
    listener.fabric_void_server_or_level() && DISPATCHED_EVENTS.contains(&listener.event)
}

/// Run `listeners` for `firing`, in order, on the attached thread that owns the open session,
/// with the host in the session (inside a [`Session::hand_over`] window). Each one is the Java
/// object the bridge pinned when its Fabric `register` call crossed (`pinned_object_for`),
/// called through its field's interface method with the event's arguments, which
/// `GameListener::enter` builds exactly as the interpreter's run does (`fabric_arguments`) and
/// the bridge hands over as the game objects' shims (`bridge::java_for`).
///
/// Only listeners [`dispatched`] accepts are run: nothing they return decides anything. Any
/// other is refused, counted. A listener that cannot be reached
/// (its object was not pinned, an argument has no shim object) is counted in the host as
/// `bridge: hotspot: ...` and fails; a Java exception out of it fails it, as on the
/// interpreter.
pub fn run_listeners<'a>(
    env: &mut JNIEnv<'_>,
    listeners: impl IntoIterator<Item = &'a GameListener>,
    firing: &mut EventFiring,
) -> Vec<ListenerOutcome> {
    listeners
        .into_iter()
        .map(|listener| {
            if !dispatched(listener) {
                return Err(count(format!(
                    "listener for {} not dispatched (not a void server or level event)",
                    listener.source
                )));
            }
            let call = bridge::try_with(|state| listener.enter(firing, state.backend.host()))
                .map_err(|fail| format!("bridge session: {fail:?}"))?
                .map_err(|error| error.to_string())?;
            let Some(call) = call else {
                return Ok(horizon_native_java::events::ListenerRun::default());
            };
            let result = env
                .with_local_frame(16, |env| {
                    Ok::<_, jni::errors::Error>(call_listener(env, listener, &call.arguments))
                })
                .unwrap_or_else(|error| Err(format!("{error}: {}", crate::java_error(env))));
            let _ = bridge::try_with(|state| listener.leave(call, firing, state.backend.host()));
            result.map(|()| horizon_native_java::events::ListenerRun {
                ran: true,
                stop: false,
            })
        })
        .collect()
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

/// One listener's Java call (see [`run_listeners`]).
fn call_listener(
    env: &mut JNIEnv<'_>,
    listener: &GameListener,
    arguments: &[horizon_native_java::Value],
) -> Result<(), String> {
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
    let types = parameter_types(descriptor);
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
        match bridge::java_for(env, value.clone(), ty) {
            Some(object) => objects.push(object),
            None => {
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                return Err(count(format!(
                    "listener for {}: no {ty} to hand it",
                    listener.source
                )));
            }
        }
    }
    let args: Vec<jni::objects::JValue<'_, '_>> = objects
        .iter()
        .map(|object| jni::objects::JValue::Object(object.as_obj()))
        .collect();
    env.call_method(object.as_obj(), name, descriptor, &args)
        .map(|_| ())
        .map_err(|_| crate::java_error(env))
}

/// The parameter types of a method descriptor whose parameters are all references
/// (`(Lnet/minecraft/server/MinecraftServer;)V`), as field descriptors. A primitive or array
/// parameter is not among the events [`run_listeners`] runs, so it ends the list (and the
/// argument count then refuses the call).
fn parameter_types(descriptor: &str) -> Vec<String> {
    let inner = descriptor
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .map_or("", |(params, _)| params);
    let mut out = Vec::new();
    let mut rest = inner;
    while let Some(after) = rest.strip_prefix('L') {
        let Some((class, tail)) = after.split_once(';') else {
            break;
        };
        out.push(format!("L{class};"));
        rest = tail;
    }
    out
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
}

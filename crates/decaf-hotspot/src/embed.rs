//! The launcher as a library, for an embedder that owns the game process: Decaf's Sunrise mod
//! (`mod/`, built with `--cfg decaf_hotspot`, docs/hotspot/mod-integration.md). The CLI's `run`
//! command and this module run the same steps; this one hands the seeded host back instead of
//! printing a report, so the embedder feeds the registrations through its own interpreter path.
//!
//! What it adds over `loader::run` is ownership, not behaviour:
//!
//! * the launch is split at the JVM: [`prepare_fabric`] is Decaf's resolver and the
//!   interpreter-side bootstrap, before any JVM exists, so an embedder can decline a pack the
//!   resolver refuses without starting one, and runs it on a thread HotSpot has not attached
//!   yet (`loader::fabric::prepare`'s own rule); [`start_prepared`] is the rest, on the attached
//!   thread that owns the [`Vm`](crate::vm::Vm);
//! * the host comes back in [`FabricStart`], with every bridge refusal and every constructor the
//!   bridge counted on its own side moved into the host's counted calls, so the embedder's
//!   verdict (which reads `StdHost::unknown_host_call_count`) sees them;
//! * the bridge session opens and closes inside [`start_prepared`], through `bridge::scope` as
//!   `loader::run` does; the [`Session`] keeps only the mod class path's private archive copies,
//!   until the embedder drops it.
//!
//! **The bridge session ends with the start.** The host leaves the bridge's model session
//! (`bridge::close_with_host`) once the entrypoints have run, and the session then closes: the
//! JNI global references it held for model-kept Java objects (listeners, lambdas, deferred
//! work) are released on the calling thread, and any native a mod's own thread calls after that
//! refuses. Every bridge use of this module is in two functions: `in_session` opens the session
//! around the launch's body and closes it, and `take_host` moves the bridge's own counts into the
//! host on the way out. **H7.** Mixin's launch handshake is inside `Plan::open`, and a failed open
//! or selection arrives in `bootstrap_failures`, which [`start_prepared`] already honours.
//!
//! **What the embedder may not do yet.** The host records listeners and deferred work whose Java
//! side lives in this VM, and the session that could reach them has closed. Firing a recorded
//! listener later needs the host to go back into a session on the owner thread; until that
//! exists (H10's next step) an embedder must not run anything the start recorded on Decaf's
//! interpreter.

use crate::{bridge, facts, loader::fabric};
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
    /// The running game's Minecraft version, which answers `minecraft`'s mod container and
    /// `SharedConstants.getCurrentVersion()` as the interpreter's `StdHost::with_game_version`
    /// does. `loader::fabric::prepare` seeds its host without one, so it is set after the
    /// resolver: bootstrap Mixin callbacks and config plugins that read it count instead.
    pub game_version: Option<&'a str>,
}

/// What a launch left behind. The interpreter's verdict rules apply to it unchanged.
pub struct FabricStart {
    /// The primary root jar, as Decaf read it.
    pub jar: NativeJar,
    /// The host the models wrote into: registrations, listeners and counted calls.
    pub host: StdHost,
    /// Every entrypoint declaration in invocation order, as `(stage, class)`.
    pub entrypoints: Vec<(String, String)>,
    /// Entrypoint declarations that returned normally.
    pub ran: usize,
    /// Every declaration, bootstrap callback or loader check that failed, with its reason.
    pub failures: Vec<String>,
    /// Calls the bridge answered (or refused), for the embedder's report.
    pub host_calls: u64,
    /// Calls the bridge counted on its own side, now also in `host`'s counted calls.
    pub bridge_counted: usize,
    /// Whether a selected nested jar contributed an entrypoint (H8's field).
    pub nested_entrypoints: bool,
}

/// The class path's private archive copies of one launch. The bridge session itself has closed
/// by the time [`start_prepared`] returns.
///
/// Drop it before `Vm::destroy`: the mod class loader reads its jars from these copies.
pub struct Session {
    _plan: fabric::Plan,
}

/// The part of a launch that runs before the JVM: the facts, Decaf's resolver, the seeded host,
/// and the interpreter-side bootstrap (`loader::fabric::prepare`). Holds no JNI state.
pub struct Prepared {
    jar: NativeJar,
    host: StdHost,
    plan: fabric::Plan,
    facts: facts::Facts,
}

/// Resolve and prepare one Fabric launch without a JVM: read the facts, select the jars and seed
/// one host (`loader::fabric::prepare`), and set the game version.
///
/// `Err` is the resolver's refusal (a client-only mod on the server, a missing dependency, no
/// entrypoint for this side) or an unreadable jar or facts file. Run it on a thread HotSpot has
/// not attached: the bootstrap injectors and config plugins it runs are Decaf's interpreter on
/// this thread's native stack.
pub fn prepare_fabric(launch: &FabricLaunch<'_>) -> Result<Prepared, String> {
    let facts = facts::Facts::read(launch.facts)?;
    let game_classes: Vec<&str> = facts
        .classes
        .keys()
        .filter(|name| name.starts_with("net/minecraft/"))
        .map(String::as_str)
        .collect();
    let (jar, mut host, plan) = fabric::prepare(launch.jars, launch.kind, &game_classes)?;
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
    })
}

/// Run one Fabric launch on the attached calling thread: [`prepare_fabric`], then
/// [`start_prepared`]. For an embedder that does not need to decline between the two.
pub fn start_fabric(
    env: &mut JNIEnv<'_>,
    launch: &FabricLaunch<'_>,
) -> Result<(FabricStart, Session), String> {
    start_prepared(env, prepare_fabric(launch)?, launch.facts)
}

/// Run a prepared launch on the attached calling thread: the shims' natives go to the prepared
/// host through the bridge, and every selected entrypoint runs in Decaf's order. `facts` is the
/// path [`prepare_fabric`] read.
///
/// `Err` means the launch stopped before or while opening the mod class loader (the loader
/// failed), or a panic poisoned the bridge session (`bridge::State::poison`, e.g. a pack jar
/// changed on disk after resolve): nothing of the result is usable. Entrypoint failures are not errors; they are in
/// [`FabricStart::failures`].
///
/// It registers H6's sandbox natives; the bridge registers its own each time its session opens.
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
    } = prepared;
    let entries = std::mem::take(&mut plan.entries);
    let ((ran, failures), host, host_calls, bridge_counted) = in_session(env, host, read, |env| {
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
        fabric::record_refused_loads(env, &plan)?;
        fabric::record_missing_loads(env)?;
        env.call_static_method("decaf/rt/Driver", "releaseStartupCaches", "()V", &[])
            .map_err(|_| crate::java_error(env))?;
        crate::scale::trim_malloc();
        Ok((ran, failures))
    })?;

    let start = FabricStart {
        jar,
        host,
        entrypoints: entries
            .iter()
            .map(|(kind, entry)| (kind.clone(), entry.class.clone()))
            .collect(),
        ran,
        failures,
        host_calls,
        bridge_counted,
        nested_entrypoints: plan.nested_entrypoints,
    };
    Ok((start, Session { _plan: plan }))
}

/// Run `body` in one bridge session over `host`, then close the session and take the host back
/// out of it: `(body's answer, host, host calls, calls moved)`. One of the two bridge uses of
/// this module.
///
/// H6's sandbox natives are registered first; the bridge registers its own as the session
/// opens (`bridge::scope`). The session closes before this returns, whether `body` succeeded or
/// not, so nothing a mod's thread calls later reaches the host.
fn in_session<'l, T>(
    env: &mut JNIEnv<'l>,
    host: StdHost,
    facts: facts::Facts,
    body: impl FnOnce(&mut JNIEnv<'l>) -> Result<T, String>,
) -> Result<(T, StdHost, u64, usize), String> {
    crate::sandbox::register(env)?;
    bridge::scope(env, |env| {
        let _installation = bridge::install(bridge::State::try_new(host, facts)?);
        let answer = body(env)?;
        let ((host_calls, moved), host) = bridge::close_with_host(take_host)?;
        Ok((answer, host, host_calls, moved))
    })
}

/// Move everything the bridge counted on its own side into the session's host, before it leaves
/// the session: `(host calls, calls moved)`. The other bridge use of this module.
fn take_host(state: &mut bridge::State) -> (u64, usize) {
    // The CLI's verdict adds the bridge's refusals, its constructor counts and the natives it
    // refused outside a call or re-entrantly to the host's count. The embedder reads the host
    // alone, so they move into it here, each under its own key: `bridge: hotspot: <what the
    // bridge counted>`.
    let host_keys: std::collections::BTreeMap<_, _> = state
        .backend
        .host()
        .unknown_host_calls()
        .into_iter()
        .collect();
    let mut extra: Vec<String> = Vec::new();
    for (key, count) in state.unknown_calls() {
        let in_host = host_keys.get(&key).copied().unwrap_or(0);
        extra.extend(std::iter::repeat_n(key, count.saturating_sub(in_host)));
    }
    extra.extend(state.refusals.iter().cloned());
    extra.extend(std::iter::repeat_n(
        "native call outside the bridge context".to_owned(),
        bridge::outside_context_refusals(),
    ));
    extra.extend(std::iter::repeat_n(
        "re-entrant bridge call".to_owned(),
        bridge::reentrant_refusals(),
    ));
    for what in &extra {
        state
            .backend
            .host()
            .note_unknown_game_hook(&format!("hotspot: {what}"));
    }
    (state.backend.host_calls, extra.len())
}

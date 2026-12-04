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
//! * the [`Session`] keeps the bridge installation and the mod class path's private archive
//!   copies alive until the embedder drops it, on the same attached thread, before destroying the
//!   VM.
//!
//! **Coordination with H2.** `hotspot-bridge` replaces `bridge::install` with `bridge::scope`,
//! moves native registration into the bridge and makes `State::host` a method. Every bridge use
//! of this module is in two functions, `open_session` and `take_host`, so that port touches
//! nothing else here. **H7.** Mixin's launch handshake is inside `Plan::open`, and a failed open
//! or selection arrives in `bootstrap_failures`, which [`start_prepared`] already honours.
//!
//! **What the embedder may not do yet.** The bridge state keeps the Java objects a model holds
//! (listeners, lambdas, deferred work), but the host they belong to moves out to the embedder.
//! Firing a recorded listener later therefore needs the host to go back into a session on the
//! owner thread; until that exists (H10's next step) an embedder must not run anything the start
//! recorded on Decaf's interpreter, because the Java side of those objects lives in this VM.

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

/// The bridge installation and the class path's private archive copies of one launch.
///
/// Drop it on the thread that called [`start_fabric`], while that thread is still attached, and
/// before `Vm::destroy`: the installation releases JNI global references when dropped.
pub struct Session {
    _installation: bridge::Installation,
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
/// failed): nothing of the result is usable. Entrypoint failures are not errors; they are in
/// [`FabricStart::failures`].
///
/// Call it once per VM: it registers the bridge and sandbox natives.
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
    let installation = open_session(env, host, read)?;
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

    let (host, host_calls, bridge_counted) = take_host();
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
    Ok((
        start,
        Session {
            _installation: installation,
            _plan: plan,
        },
    ))
}

/// Register the natives and install the bridge session over `host`. One of the two bridge uses
/// of this module (H2 ports it to `bridge::scope`).
fn open_session(
    env: &mut JNIEnv<'_>,
    host: StdHost,
    facts: facts::Facts,
) -> Result<bridge::Installation, String> {
    crate::register(env)?;
    Ok(bridge::install(bridge::State::new(host, facts)))
}

/// Take the host out of the bridge session, with everything the bridge counted on its own side
/// moved into it: `(host, host calls, calls moved)`. The other bridge use of this module.
fn take_host() -> (StdHost, u64, usize) {
    bridge::with(|state| {
        // The CLI's verdict adds the bridge's refusals and its constructor counts to the
        // host's count. The embedder reads the host alone, so they move into it here, each
        // under its own key: `bridge: hotspot: <what the bridge counted>`.
        let host_keys: std::collections::BTreeMap<_, _> =
            state.host.unknown_host_calls().into_iter().collect();
        let mut extra: Vec<String> = Vec::new();
        for (key, count) in state.unknown_calls() {
            let in_host = host_keys.get(&key).copied().unwrap_or(0);
            extra.extend(std::iter::repeat_n(key, count.saturating_sub(in_host)));
        }
        extra.extend(state.refusals.iter().cloned());
        let outside = bridge::outside_context_refusals();
        extra.extend(std::iter::repeat_n(
            "native call outside the bridge context".to_owned(),
            outside,
        ));
        for what in &extra {
            state
                .host
                .note_unknown_game_hook(&format!("hotspot: {what}"));
        }
        (
            std::mem::take(&mut state.host),
            state.host_calls,
            extra.len(),
        )
    })
}

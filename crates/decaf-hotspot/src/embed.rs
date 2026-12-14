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
    start_deadline: Option<std::time::Instant>,
    jar: NativeJar,
    host: StdHost,
    plan: fabric::Plan,
    facts: facts::Facts,
}

impl Prepared {
    /// Use the same deadline for supervision as for selection and entrypoint dispatch.
    pub fn with_start_deadline(mut self, deadline: std::time::Instant) -> Self {
        self.start_deadline = Some(deadline);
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
    let facts = facts::Facts::read(launch.facts)?;
    // A stale shim surface throws where it should count (r21 review F5): refused before any
    // of the pack is seeded, as `decaf-hotspot run` refuses it.
    if let Some(release) = facts.stale_release() {
        return Err(format!("refused: {}", facts::stale_surface_reason(release)));
    }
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
        start_deadline: None,
        jar,
        host,
        plan,
        facts,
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
/// `Err` means the launch stopped before or while opening the mod class loader (the loader
/// failed), or a panic or mutated `facts.bin` cache poisoned the bridge session
/// (`bridge::State::poison` / `bridge::State::verify_facts`, e.g. a pack jar or `facts.bin`
/// changed on disk after resolve): nothing of the result is usable. Entrypoint failures are not
/// errors; they are in [`FabricStart::failures`].
///
/// It registers H6's sandbox natives; the bridge registers its own each time its session opens.
pub fn start_prepared(
    env: &mut JNIEnv<'_>,
    prepared: Prepared,
    facts: &str,
) -> Result<(FabricStart, Session), String> {
    // Steps 2-3 of `loader::run`, without its report. Keep the two in step.
    let Prepared {
        start_deadline,
        jar,
        host,
        mut plan,
        facts: read,
    } = prepared;
    let entries = std::mem::take(&mut plan.entries);
    let ((ran, failures), host, host_calls, bridge_counted) =
        in_session(env, host, read, start_deadline, |env| {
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
            bridge::verify_rewrite_cache(env)?;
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

type LaunchOutcome = (usize, Vec<String>);

/// Run `body` in one bridge session over `host`, then close the session and take the host back
/// out of it: `(body's answer, host, host calls, calls moved)`. One of the two bridge uses of
/// this module.
///
/// H6's sandbox natives are registered first; the bridge registers its own as the session
/// opens (`bridge::scope`). The session closes before this returns, whether `body` succeeded or
/// not, so nothing a mod's thread calls later reaches the host.
fn in_session<'l>(
    env: &mut JNIEnv<'l>,
    host: StdHost,
    facts: facts::Facts,
    start_deadline: Option<std::time::Instant>,
    body: impl FnOnce(&mut JNIEnv<'l>) -> Result<LaunchOutcome, String>,
) -> Result<(LaunchOutcome, StdHost, u64, usize), String> {
    crate::sandbox::register(env)?;
    bridge::scope(env, |env| {
        let installation = bridge::try_install(bridge::State::try_new(host, facts)?)?;
        if let Some(deadline) = start_deadline {
            installation.set_start_deadline(deadline);
        }
        let session_id = bridge::active_session_id();
        let (ran, mut failures) = body(env)?;
        let _ = bridge::finish_window(env)?;
        let ((host_calls, mut moved), mut host) = bridge::close_with_host(|s| {
            bridge::seal_report(s, &mut failures);
            take_host(s)
        })?;
        bridge::teardown_threads(env, session_id, false)?;
        let late = bridge::fold_session_late_events(session_id, &mut host);
        moved += late.len();
        for event in &late {
            bridge::append_failures(&mut failures, event);
        }
        Ok(((ran, failures), host, host_calls, moved))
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

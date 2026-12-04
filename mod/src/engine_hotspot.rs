//! The HotSpot engine (`--cfg decaf_hotspot`): the pack's Java runs on an embedded JVM with the real
//! JDK, game and loader classes are generated shims answered by Decaf's models
//! (`crates/decaf-hotspot`, compiled into this crate as [`crate::hotspot`] by
//! `tools/vendor_hotspot.py`; docs/hotspot/README.md), and the host the models wrote into comes
//! back here as this crate's own `StdHost`, so its registrations take the interpreter's content
//! path.
//!
//! This is H10's skeleton (docs/hotspot/mod-integration.md). What it does:
//!
//! * **Selection.** It takes the pack only when `DECAF_ENGINE` allows it, a Java 25 runtime is
//!   configured, generated shims and their facts are configured, the pack is one Fabric jar, and the
//!   JVM starts. Otherwise it declines and the interpreter runs the pack, as in the default build.
//! * **Thread.** The JVM lives on one owner thread this module starts (`decaf-jvm`, 32 MiB of
//!   native stack like the CLI's): creation, the attachment, the bridge session, every Java call
//!   and the shutdown happen there. Game threads send it jobs and wait for the answer.
//! * **Start.** `crate::hotspot::embed::start_fabric` runs the jar's `main` and `server`
//!   entrypoints. The verdict is the interpreter's rule over the same counts.
//! * **Shutdown.** [`shutdown`] runs `Vm::destroy` on the owner thread with HotSpot's five-second
//!   deadline. A `ShutdownTimeout` is logged and the game goes on; nothing kills the process.
//!
//! What it does not do yet, and counts instead: anything after the start. A recorded listener, a
//! game-class Mixin hook, a block or item part, a component codec or an attachment type would run
//! the jar's Java on Decaf's interpreter against objects that live in the JVM, which is a silent
//! wrong answer waiting to happen. So none of them is bound: each one the start recorded is counted
//! in the jar's host (`bridge: hotspot: ...`), the content code skips the jar for parts, component
//! types and attachment types ([`runs_on_interpreter`]), and the verdict can never read clean.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::hotspot::embed::{self, FabricLaunch, FabricStart};
use crate::hotspot::vm::{Vm, VmConfig, VmError};

use crate::engine::{Declined, Engine, JarFile};
use crate::runtime::{self, NativeJar, StdHost};
use crate::{JarRow, LOG, LoadedJar, State, game_hooks};

/// Selects the engine: `interpreter` never uses HotSpot; `hotspot` or unset (`auto`) uses it when
/// everything below is present.
const ENGINE: &str = "DECAF_ENGINE";
/// The class path the JVM starts with: Decaf's runtime classes (`decaf.rt`), the generated shim
/// jar and the game's libraries, `:`-separated (docs/hotspot/fabric.md, "Reproduction").
const CLASS_PATH: &str = "DECAF_HOTSPOT_CP";
/// The facts file those shims were generated from (route ids are positions in it).
const FACTS: &str = "DECAF_HOTSPOT_FACTS";
/// The owner thread's native stack: HotSpot, JNI and the interpreter's callbacks (bootstrap
/// Mixins, config plugins) share it, as on the CLI's `decaf-jvm` worker.
const OWNER_STACK: usize = 32 * 1024 * 1024;

/// The HotSpot engine. Stateless: the JVM it starts is process-wide ([`OWNER`]).
pub(crate) struct HotSpot;

/// What the engine needs before it may take a pack.
struct Config {
    vm: VmConfig,
    facts: PathBuf,
}

impl Config {
    /// Everything [`HotSpot`] reads from the environment, or why it declines. No JVM is touched.
    fn discover() -> Result<Self, String> {
        Self::discover_in(&|key| std::env::var_os(key))
    }

    /// [`Config::discover`] over an injected environment, so the decline paths are testable.
    /// `VmConfig::from_env` still reads the JVM profile and options (`DECAF_JVM_PROFILE`,
    /// `DECAF_JVM_OPTS`) from the process; the runtime is the one this lookup found.
    fn discover_in(env: &dyn Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        let text = |key: &str| {
            env(key)
                .map(|value| {
                    value
                        .into_string()
                        .map_err(|_| format!("{key} is not Unicode"))
                })
                .transpose()
        };
        match text(ENGINE)?.as_deref() {
            Some("interpreter") => return Err(format!("{ENGINE}=interpreter")),
            None | Some("hotspot" | "auto" | "") => {}
            Some(other) => {
                return Err(format!(
                    "{ENGINE}={other:?} is neither interpreter, hotspot nor auto"
                ));
            }
        }
        // Provisioning (fetching and linking a pinned Temurin, vm.md) is not in the skeleton: the
        // runtime must be configured, and `java` on PATH is never asked.
        let home = ["DECAF_JAVA_HOME", "JAVA_HOME"]
            .into_iter()
            .find_map(|key| env(key).filter(|home| !home.is_empty()))
            .map(PathBuf::from)
            .ok_or("no Java runtime configured (DECAF_JAVA_HOME or JAVA_HOME)")?;
        if !home.join("release").is_file() {
            return Err(format!("{} is not a Java runtime image", home.display()));
        }
        let class_path = text(CLASS_PATH)?
            .ok_or_else(|| format!("no generated shims configured ({CLASS_PATH})"))?;
        let facts = env(FACTS)
            .map(PathBuf::from)
            .ok_or_else(|| format!("no shim facts configured ({FACTS})"))?;
        if !facts.is_file() {
            return Err(format!("{FACTS}={} is not a file", facts.display()));
        }
        let mut vm = VmConfig::from_env(&class_path).map_err(|e| e.to_string())?;
        vm.java_home = home;
        Ok(Self { vm, facts })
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
        _owned: &[String],
        game_version: Option<&str>,
    ) -> Result<(), Declined> {
        let decline = |files, reason: String| Err(Declined { files, reason });
        let config = match Config::discover() {
            Ok(config) => config,
            Err(reason) => return decline(files, reason),
        };
        if let Err(reason) = supported_pack(&files) {
            return decline(files, reason);
        }
        let owner = match Owner::start(config.vm) {
            Ok(owner) => owner,
            Err(reason) => return decline(files, format!("HotSpot did not start: {reason}")),
        };
        log::info!(
            "{LOG}: the pack runs on HotSpot ({})",
            config.facts.display()
        );
        // From here the pack is HotSpot's, whatever happens: no Java has run yet, but the JVM
        // has, and a failed start is a refused jar, never a replay on the interpreter.
        let (file, bytes) = files.into_iter().next().expect("supported_pack: one jar");
        let start = owner.start_fabric(&file, &bytes, &config.facts, game_version);
        *OWNER.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(owner);
        let id = NativeJar::from_bytes(&bytes)
            .map(|jar| crate::jar_id(&jar, &file))
            .unwrap_or_else(|_| file.trim_end_matches(".jar").to_owned());
        not_interpreted().insert(file.clone());
        match start {
            Ok(start) => match loaded(file, id, start) {
                Ok(jar) => {
                    log::info!("{LOG}: {} (on HotSpot)", jar.row);
                    state.jars.push(jar);
                }
                Err(row) => {
                    log::info!("{LOG}: {row} (on HotSpot)");
                    state.refused.push(row);
                }
            },
            Err(reason) => {
                let row = JarRow::refused(&file, id, format!("HotSpot: {reason}"));
                log::info!("{LOG}: {row}");
                state.refused.push(row);
            }
        }
        Ok(())
    }
}

/// The packs the skeleton takes: exactly one Fabric jar with a server-side entrypoint. A bigger
/// pack is the interpreter's until the start hands back one host per root (mod-integration.md).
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
/// counted instead, so the verdict says the jar leaned on something Decaf did not do.
#[allow(clippy::result_large_err)]
fn loaded(file: String, id: String, start: FabricStart) -> Result<LoadedJar, JarRow> {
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
    withhold(&jar, &mut host);
    row.unknown_host_calls = host.unknown_host_call_count();
    row.verdict = runtime::verdict::verdict(ran, failures.len(), row.unknown_host_calls);
    row.reason =
        (!failures.is_empty()).then(|| format!("entrypoint(s) failed: {}", failures.join("; ")));
    row.start_counting(&host);
    Ok(LoadedJar {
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
    })
}

/// Count every binding of the start the skeleton does not make, once each, under
/// `bridge: hotspot: ...`.
fn withhold(jar: &NativeJar, host: &mut StdHost) {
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
/// thread, then `Vm::destroy` with HotSpot's deadline. Safe to call more than once.
pub(crate) fn shutdown() {
    let owner = OWNER
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take();
    let Some(owner) = owner else { return };
    match owner.shutdown() {
        Ok(()) => log::info!("{LOG}: HotSpot stopped"),
        // HotSpot is still shutting down on its worker (a live non-daemon thread or a stuck
        // hook). The game goes on; the JVM's library stays loaded for the rest of the process.
        Err(error) => log::warn!("{LOG}: HotSpot did not stop cleanly: {error}"),
    }
}

/// A job for the owner thread.
enum Job {
    Start {
        jar: PathBuf,
        facts: PathBuf,
        game_version: Option<String>,
        reply: Sender<Result<FabricStart, String>>,
    },
    Shutdown {
        reply: Sender<Result<(), String>>,
    },
}

/// The owner thread's handle, and the private folder the pack's jars are copied to (the JVM's
/// class loader reads them lazily for its whole life).
struct Owner {
    jobs: Sender<Job>,
    thread: Option<std::thread::JoinHandle<()>>,
    folder: PathBuf,
}

impl Owner {
    /// Start the owner thread and the JVM on it. `Err` means no JVM is running (creation failed
    /// before or inside JNI); in the second case this process cannot start another one.
    fn start(config: VmConfig) -> Result<Self, String> {
        let folder = private_folder()?;
        let (jobs, inbox) = mpsc::channel();
        let (ready_tx, ready) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("decaf-jvm".into())
            .stack_size(OWNER_STACK)
            .spawn(move || owner_main(config, ready_tx, inbox))
            .map_err(|e| format!("owner thread: {e}"))?;
        match ready.recv() {
            Ok(Ok(())) => Ok(Self {
                jobs,
                thread: Some(thread),
                folder,
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                let _ = std::fs::remove_dir_all(&folder);
                Err(error)
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(&folder);
                Err("the JVM owner thread ended before it reported".into())
            }
        }
    }

    fn start_fabric(
        &self,
        file: &str,
        bytes: &[u8],
        facts: &Path,
        game_version: Option<&str>,
    ) -> Result<FabricStart, String> {
        // A file name from `config/horizon_java/java-mods/` never names a path here.
        let jar = self
            .folder
            .join(format!("0-{}", file.replace(['/', '\\'], "_")));
        std::fs::write(&jar, bytes).map_err(|e| format!("{}: {e}", jar.display()))?;
        let (reply, answer) = mpsc::channel();
        self.jobs
            .send(Job::Start {
                jar,
                facts: facts.to_owned(),
                game_version: game_version.map(str::to_owned),
                reply,
            })
            .map_err(|_| "the JVM owner thread is gone".to_owned())?;
        answer
            .recv()
            .map_err(|_| "the JVM owner thread ended during the start".to_owned())?
    }

    fn shutdown(mut self) -> Result<(), String> {
        let (reply, answer) = mpsc::channel();
        let sent = self.jobs.send(Job::Shutdown { reply }).is_ok();
        let result = if sent {
            answer
                .recv()
                .unwrap_or_else(|_| Err("the JVM owner thread ended during shutdown".into()))
        } else {
            Err("the JVM owner thread is gone".into())
        };
        // A timed-out destroy returns too; the owner thread itself always ends.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
        result
    }
}

/// The owner thread: create the JVM, attach, then serve jobs until shutdown.
fn owner_main(config: VmConfig, ready: Sender<Result<(), String>>, inbox: Receiver<Job>) {
    let vm = match Vm::create(&config) {
        Ok(vm) => vm,
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    // Every bridge session and the attachment are dropped inside `serve`, on this thread.
    match serve(&vm, &ready, &inbox) {
        // Attaching or detaching failed. The first reaches `Owner::start`; after a detach failure
        // the JVM is left running rather than destroyed with this thread still attached.
        Err(error) => {
            let _ = ready.send(Err(error));
        }
        // The engine went away without asking: the process is ending.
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

/// Serve jobs on the attached owner thread. `Ok(Some(reply))` is a shutdown request whose reply
/// waits for `Vm::destroy`; `Ok(None)` means the job channel closed.
fn serve(
    vm: &Vm,
    ready: &Sender<Result<(), String>>,
    inbox: &Receiver<Job>,
) -> Result<Option<Sender<Result<(), String>>>, String> {
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    let _ = ready.send(Ok(()));
    let mut sessions: Vec<embed::Session> = Vec::new();
    let shutdown = {
        // SAFETY: the environment and every reference derived from it stay on this thread and
        // inside this attachment's borrow.
        let mut env = unsafe { attachment.raw_env() };
        loop {
            match inbox.recv() {
                Ok(Job::Start {
                    jar,
                    facts,
                    game_version,
                    reply,
                }) => {
                    let jars = [jar.display().to_string()];
                    let facts = facts.display().to_string();
                    let launch = FabricLaunch {
                        jars: &jars,
                        kind: "fabric",
                        facts: &facts,
                        game_version: game_version.as_deref(),
                    };
                    let started = embed::start_fabric(&mut env, &launch).map(|(start, session)| {
                        sessions.push(session);
                        start
                    });
                    let _ = reply.send(started);
                }
                Ok(Job::Shutdown { reply }) => break Some(reply),
                Err(_) => break None,
            }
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

    /// A jar holding only `fabric.mod.json` (and no classes): enough for the pack check.
    fn fabric_jar(entrypoints: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(
            zip,
            r#"{{"schemaVersion":1,"id":"probe","version":"1.0.0","entrypoints":{entrypoints}}}"#
        )
        .unwrap();
        zip.finish().unwrap().into_inner()
    }

    fn empty_jar() -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("a.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.finish().unwrap().into_inner()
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

    /// Every way the engine declines before any JVM exists, with the reason the log shows.
    #[test]
    fn the_engine_declines_without_a_runtime_or_shims() {
        let scratch = std::env::temp_dir().join(format!("decaf-h10-{}", std::process::id()));
        let home = scratch.join("jdk");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("release"), "JAVA_VERSION=\"25.0.5\"\n").unwrap();
        let facts = scratch.join("facts.txt");
        std::fs::write(&facts, "").unwrap();
        let declined = |pairs: &[(&str, &str)]| {
            let env: BTreeMap<String, OsString> = pairs
                .iter()
                .map(|(key, value)| (key.to_string(), OsString::from(value)))
                .collect();
            match Config::discover_in(&|key| env.get(key).cloned()) {
                Ok(_) => "taken".to_owned(),
                Err(reason) => reason,
            }
        };
        let home_text = home.to_str().unwrap();
        let facts_text = facts.to_str().unwrap();
        assert_eq!(
            declined(&[(ENGINE, "interpreter")]),
            "DECAF_ENGINE=interpreter"
        );
        assert!(declined(&[(ENGINE, "jvm")]).contains("neither interpreter, hotspot nor auto"));
        assert!(declined(&[]).contains("no Java runtime configured"));
        assert!(declined(&[("JAVA_HOME", "")]).contains("no Java runtime configured"));
        assert!(
            declined(&[("JAVA_HOME", scratch.join("nowhere").to_str().unwrap())])
                .contains("is not a Java runtime image")
        );
        assert!(declined(&[("DECAF_JAVA_HOME", home_text)]).contains("no generated shims"));
        assert!(
            declined(&[("JAVA_HOME", home_text), (CLASS_PATH, "shims.jar")])
                .contains("no shim facts")
        );
        assert!(
            declined(&[
                ("JAVA_HOME", home_text),
                (CLASS_PATH, "shims.jar"),
                (FACTS, scratch.join("missing.txt").to_str().unwrap()),
            ])
            .contains("is not a file")
        );
        assert_eq!(
            declined(&[
                (ENGINE, "auto"),
                ("JAVA_HOME", home_text),
                (CLASS_PATH, "shims.jar"),
                (FACTS, facts_text),
            ]),
            "taken"
        );
        std::fs::remove_dir_all(&scratch).unwrap();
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

    /// H10's headless smoke test: the same Runes jar started by the interpreter engine and by the
    /// HotSpot engine, through `Engine::start_pack` as the content phase calls it. Needs the
    /// release jar and a configured runtime and shim set (docs/hotspot/mod-integration.md,
    /// "Smoke test"): `DECAF_RUNES_JAR`, `JAVA_HOME`, `DECAF_HOTSPOT_CP`, `DECAF_HOTSPOT_FACTS`.
    #[test]
    #[ignore = "requires the Runes jar, a Java 25 runtime and generated shims"]
    fn runes_starts_on_hotspot_with_the_interpreters_registrations() {
        let Some(path) = std::env::var_os("DECAF_RUNES_JAR") else {
            eprintln!("skipped: DECAF_RUNES_JAR is unset");
            return;
        };
        if let Err(reason) = Config::discover() {
            eprintln!("skipped: the HotSpot engine would decline: {reason}");
            return;
        }
        let bytes = std::fs::read(&path).unwrap();
        let version = Some("26.3");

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

        // The HotSpot start counts what it did not bind, so it can never read clean, and the
        // content code keeps the jar's Java off the interpreter.
        assert_eq!(on_hotspot.row.verdict, "ran-hollow");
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

        // Shutdown goes through `Vm::destroy` on the owner thread and leaves nothing behind.
        shutdown();
        assert!(OWNER.lock().unwrap().is_none());
        shutdown();
    }
}

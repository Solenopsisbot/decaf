//! The real startup (`--fabric-real-startup`, docs/hotspot/real-startup.md): one process that runs
//! real Fabric Loader, real Mixin and the game's own classes from the user's own jar, past
//! the last `server` entrypoint and the freeze of the registries to where the game would read its
//! `server.properties`, and there hands the main thread to Rust for good.
//!
//! It shares nothing with the modelled launch but the command line, the JVM options and the
//! report's field names: no shim, no host model, no sandbox, no Decaf class on the class path.
//! What Decaf adds is in `java/decaf/rt/real/launch`: one method of Fabric Loader and one of the
//! game get calls into `Gate` as the JVM defines them ([`jvmti`]), and the game's never returns.
//!
//! Game names here are facts of one game version. They hold for [`GAME`] alone, which the launch
//! checks by SHA-256 before the JVM exists.

mod data;
mod files;
mod game;
mod jvm;
mod jvmti;
mod options;
mod record;
mod report;
mod stop;

pub(crate) use options::unsupported;

use crate::hotspot::Args;
use record::Event;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// The main class of a Fabric dedicated server, and what `sun.java.command` then says.
const LAUNCHER: &str = "net.fabricmc.loader.impl.launch.knot.KnotServer";

/// How long the JVM's shutdown hooks may take once the report has what it needs.
const SHUTDOWN: Duration = Duration::from_secs(20);

/// One game version's names, valid for one game jar.
pub(super) struct Game {
    pub version: &'static str,
    /// The class whose `main` Knot calls, internal name.
    pub main: &'static str,
    /// The class whose `new` in that `main` is the stop: the settings, whose constructor is the
    /// first to read `server.properties`. By then Loader's entrypoint hook, Fabric API's freeze of
    /// the registries and what mods hang on the game's start have run
    /// (docs/hotspot/real-startup.md, "The stop").
    pub stop: &'static str,
    /// Classes that only code after the stop may name in that `main`: the server settings, the
    /// EULA, the services lookup, the world and the server itself.
    pub after: &'static [&'static str],
}

/// Minecraft 26.3's dedicated server, the game jar `game::check` accepts.
pub(super) const GAME: Game = Game {
    version: "26.3",
    main: "net/minecraft/server/Main",
    stop: "net/minecraft/server/dedicated/DedicatedServerSettings",
    after: &[
        "net/minecraft/server/dedicated/DedicatedServerSettings",
        "net/minecraft/server/Eula",
        "com/mojang/authlib/services/MinecraftServicesDiscoveryService",
        "net/minecraft/server/Services",
        "net/minecraft/server/notifications/NotificationManager",
        "net/minecraft/server/jsonrpc/JsonRpc",
        "net/minecraft/world/level/storage/LevelStorageSource",
        "net/minecraft/server/WorldLoader",
        "net/minecraft/server/MinecraftServer",
        "net/minecraft/server/dedicated/DedicatedServer",
    ],
};

/// What the launch runs with, settled before the JVM exists.
struct Launch {
    java_home: PathBuf,
    /// `-Djava.class.path`: the pinned loader libraries, without Decaf's runtime jar.
    class_path: String,
    options: Vec<String>,
    game_jar: game::Checked,
    folder: PathBuf,
    /// Decaf's launch classes: binary name and bytes.
    classes: Vec<(String, Vec<u8>)>,
    keys: Option<String>,
    data_packs: Option<data::Measure>,
}

/// The whole command. The process ends here: what is left of the JVM (its threads, among them the
/// main thread in Rust) must not run on after the report.
pub(crate) fn command(args: &Args) -> std::process::ExitCode {
    let started = Instant::now();
    if let Some(path) = &args.report_file {
        // A JVM that dies without a word must not leave an empty or an old report.
        let unfinished = json!({"status": "error", "runtime": "hotspot", "mode": "real-startup",
            "verdict": "real-startup-failed", "error": "the process ended before its report"});
        if let Err(e) = std::fs::write(path, format!("{unfinished}\n")) {
            eprintln!("opening report {}: {e}", path.display());
            return std::process::ExitCode::FAILURE;
        }
    }
    let (report, status) = match launch(args, started) {
        Ok(done) => done,
        Err(e) => {
            let refused = json!({"status": "error", "runtime": "hotspot", "mode": "real-startup",
                "verdict": "real-startup-failed", "error": e});
            (refused, 1)
        }
    };
    let wrote = match &args.report_file {
        Some(path) => std::fs::write(path, format!("{report}\n")),
        None => {
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            writeln!(out, "{report}").and_then(|()| out.flush())
        }
    };
    if let Err(e) = &wrote {
        eprintln!("writing the report: {e}");
    }
    // SAFETY: `_exit` ends the process at once. No Java thread may run again and no exit handler
    // of the C library may run under them.
    unsafe { libc::_exit(if wrote.is_ok() { status } else { 1 }) }
}

fn launch(args: &Args, started: Instant) -> Result<(Value, i32), String> {
    let launch = options::prepare(args)?;
    let before = files::scan(&launch.folder)?;
    let prepared = started.elapsed();
    let events = record::start(started);
    let stack = jvm::main_stack(&launch.options);
    let main = jvm::Main {
        java_home: launch.java_home.clone(),
        options: jvm::launcher_options(&launch.class_path, &launch.options, LAUNCHER),
        classes: launch.classes.clone(),
        keys: launch.keys.clone(),
        data_packs: launch.data_packs,
    };
    // The process has no Java thread and no second Rust thread yet.
    // SAFETY: nothing else reads or writes the environment at this point.
    unsafe { options::hide_environment() };
    std::thread::Builder::new()
        // The `java` command's own main thread has the command's name.
        .name("java".into())
        .stack_size(stack)
        .spawn(move || main.run())
        .map_err(|e| format!("starting the main thread: {e}"))?;
    let ended = events
        .recv()
        .map_err(|_| "the main thread ended without a word".to_owned())?;
    let mut report = report::Report::new(&launch, prepared);
    report.ended(&ended);
    match ended {
        Event::Refused(_) | Event::NoJvm(_) | Event::Exited(_) => (),
        Event::Stopped(_) | Event::Returned | Event::Threw(_) => {
            report.files_at_end(&before, &files::scan(&launch.folder)?, "files_at_stop");
            report.shutdown(shut_down(&events));
        }
    }
    report.files_at_end(&before, &files::scan(&launch.folder)?, "files");
    Ok(report.finish(started.elapsed()))
}

/// Run the JVM's shutdown sequence, as the end of a real launch does, and wait for the exit hook.
/// The hook keeps the JVM at its last safepoint, so no Java code runs after it.
fn shut_down(events: &Receiver<Event>) -> Value {
    let started = Instant::now();
    jvm::exit_from_a_new_thread();
    loop {
        match events.recv_timeout(SHUTDOWN.saturating_sub(started.elapsed())) {
            Ok(Event::Exited(code)) => {
                return json!({"completed": true, "exit_code": code,
                    "ms": started.elapsed().as_secs_f64() * 1e3});
            }
            Ok(_) => (),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                return json!({"completed": false, "limit_s": SHUTDOWN.as_secs(),
                    "ms": started.elapsed().as_secs_f64() * 1e3});
            }
        }
    }
}

/// `path` as text, or an error that names it.
fn text(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{}: not Unicode", path.display()))
}

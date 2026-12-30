//! Spike: run mod jars on an embedded HotSpot JVM (the real JDK), with every Minecraft,
//! Fabric and NeoForge class they reference replaced by a generated shim whose methods call
//! Decaf's Rust `StdHost`. No Mojang code, no Minecraft or loader bootstrap.
//!
//! See `docs/spikes/decaf-on-hotspot.md` for what was measured and what it means.
//!
//! ```text
//! decaf-hotspot bare
//! decaf-hotspot run --facts F --cp CP --kind fabric|fabric-client|STAGES|neoforge [--facts-json] [--bench-listener S]
//!     [--crossings] [--tick-loop TICKS,CALLS,KIB,RETAIN,RING] [--mixin-selection CLASS,...] JAR
//! decaf-hotspot copies --facts F --cp CP --n N JAR...
//! decaf-hotspot ticks --facts F --cp CP [--kind fabric] [--n TICKS] [--collect-per-firing]
//!     [--gc-between] JAR...
//! ```
//! JVM options come from `DECAF_JVM_OPTS` (space separated). Pass --report-file PATH for a dedicated JSON
//! report. By default the CLI prints the report to stdout alongside Java output.

// H10: this file is the library root (`Cargo.toml` `[lib]`), and `src/bin/launcher.rs` only calls
// [`main`]. `decaf_hotspot::` paths below and in the modules keep working through the alias.
extern crate self as decaf_hotspot;
mod archive;
pub mod embed;
pub(crate) mod fabric_config;
mod file_digest;
mod first_touch;
mod game_file_effects;
mod game_init_trace;
pub mod native;
#[doc(hidden)]
pub mod threads_test_support;
pub mod vm;

mod bridge;
mod call_site;
/// Realpack-r20: the audited Fabric API entrypoints (docs/hotspot/fabric-api-audit.md).
mod declared_launch;
mod fabric_api_audit;
mod facts;
mod loader;
/// The loader classes HotSpot hands out exactly, for `tests/fabric_modmeta.rs`.
pub use loader::exact::{ExactShim, LOADER_EXACT_SHIMS};
/// H10 in-game r4 B5: a dual-loader jar as a Fabric launch reads its Mixin configs, for the mod's
/// pack check (`engine_hotspot::supported_pack`).
pub use loader::fabric_view;
/// H7: Mixin on HotSpot (docs/hotspot/mixin.md).
mod mixin;
#[path = "bin/parity.rs"]
mod parity;
/// `--fabric-real-startup`: real Fabric Loader and the game's own classes, past the last
/// entrypoint to the freeze of the registries (docs/hotspot/real-startup.md). Off by default;
/// nothing else here uses it.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod real;
mod sandbox;
/// H9: pack-scale measurements (docs/hotspot/scale.md).
mod scale;

use decaf_hotspot::vm::{Vm, VmConfig, VmError};
use horizon_native_java::{StdHost, Value};
use jni::JNIEnv;
use jni::objects::{JObject, JObjectArray, JValue};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// (VmRSS, VmHWM) of this process, KiB.
fn rss() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let read = |key: &str| {
        status
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    (read("VmRSS:"), read("VmHWM:"))
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

struct Args {
    cmd: String,
    report_file: Option<PathBuf>,
    facts: String,
    cp: String,
    kind: String,
    facts_json: bool,
    bench_listener: Option<String>,
    crossings: bool,
    /// `--mixin-selection CLASS,...`: report the host's Mixin selection of these classes (binary
    /// names; `mixin.host_index.selection`, docs/hotspot/mixin.md).
    mixin_selection: Vec<String>,
    tick_loop: Option<Vec<i32>>,
    n: i32,
    /// `ticks --collect-per-firing`: a collection point after every firing (`loader::ticks`).
    collect_per_firing: bool,
    /// `ticks --gc-between`: Java collects while the host is out (`loader::ticks`).
    gc_between: bool,
    /// `ticks --use-block`: a player's `UseBlockCallback` firing every tick (`loader::ticks`).
    use_block: bool,
    /// `ticks --clicked STATE`: the clicked block's state in the live world (`loader::ticks`).
    clicked: Option<String>,
    /// `ticks --player`: one online player in every firing's façade (`loader::ticks`).
    player: bool,
    /// `ticks --respawn death@T|alive@T` (repeatable): the player is cloned before tick `T`,
    /// after a death or by the End exit (`loader::ticks`).
    respawns: Vec<(i32, bool)>,
    /// `ticks --leave T`: the player logs out before tick `T` (`loader::ticks`).
    leave: Option<i32>,
    /// `ticks --join T`: the player logs in again, a new session, before tick `T`
    /// (`loader::ticks`).
    join: Option<i32>,
    jars: Vec<String>,
    /// Repeatable `--link JAR`: sibling metadata for a NeoForge run (`loader::neoforge`).
    links: Vec<String>,
    fabric_config: fabric_config::FabricConfig,
    config_error: Option<String>,
}

fn parse_args() -> Args {
    parse(std::env::args().skip(1))
}

fn parse(words: impl Iterator<Item = String>) -> Args {
    let mut it = words.peekable();
    let mut a = Args {
        cmd: it.next().unwrap_or_default(),
        report_file: None,
        facts: String::new(),
        cp: String::new(),
        kind: "main".into(),
        facts_json: false,
        bench_listener: None,
        crossings: false,
        mixin_selection: Vec::new(),
        tick_loop: None,
        n: 1,
        collect_per_firing: false,
        gc_between: false,
        use_block: false,
        clicked: None,
        player: false,
        respawns: Vec::new(),
        leave: None,
        join: None,
        jars: Vec::new(),
        links: Vec::new(),
        fabric_config: Default::default(),
        config_error: None,
    };
    while let Some(x) = it.next() {
        match x.as_str() {
            "--report-file" => a.report_file = Some(it.next().unwrap_or_default().into()),
            "--fabric-load-late" => match it.next_if(|v| !v.starts_with("--")) {
                Some(raw) if a.fabric_config.load_late.is_none() => {
                    a.fabric_config.load_late = Some(raw)
                }
                Some(_) => a.config_error = Some("duplicate --fabric-load-late".into()),
                None => {
                    a.config_error =
                        Some("--fabric-load-late expects comma-separated mod ids".into())
                }
            },
            "--fabric-game-file-effects" => {
                let path = it.next_if(|v| !v.starts_with("--"));
                if a.fabric_config.game_effects.is_some() || path.is_none() {
                    a.config_error = Some("--fabric-game-file-effects expects one file".into());
                } else {
                    match game_file_effects::Proofs::read(path.as_deref().unwrap_or_default()) {
                        Ok(proofs) => a.fabric_config.game_effects = Some(proofs),
                        Err(error) => a.config_error = Some(error),
                    }
                }
            }
            "--fabric-tmpdir" => {
                if a.fabric_config.declared_tmpdir || it.next().as_deref() != Some("/tmp") {
                    a.config_error = Some("--fabric-tmpdir expects /tmp exactly once".into());
                }
                a.fabric_config.declared_tmpdir = true;
            }
            "--fabric-epoch-ladder" => {
                if a.fabric_config.epoch_ladder {
                    a.config_error = Some("duplicate --fabric-epoch-ladder".into());
                }
                a.fabric_config.epoch_ladder = true;
            }
            "--fabric-undeclared" => {
                if a.fabric_config.undeclared {
                    a.config_error = Some("duplicate --fabric-undeclared".into());
                }
                a.fabric_config.undeclared = true;
            }
            "--fabric-play-client" => {
                if a.fabric_config.production_client {
                    a.config_error = Some("duplicate Fabric client profile".into());
                }
                a.fabric_config.production_client = true;
                a.fabric_config.play_client = true;
            }
            "--fabric-production-client" => {
                if a.fabric_config.production_client {
                    a.config_error = Some("duplicate --fabric-production-client".into());
                }
                a.fabric_config.production_client = true;
            }
            "--fabric-client-game-cwd" => {
                if a.fabric_config.client_game_cwd {
                    a.config_error = Some("duplicate --fabric-client-game-cwd".into());
                }
                a.fabric_config.client_game_cwd = true;
            }
            "--fabric-real-startup" => {
                if a.fabric_config.real_startup {
                    a.config_error = Some("duplicate --fabric-real-startup".into());
                }
                a.fabric_config.real_startup = true;
            }
            "--fabric-server-game-jar" => match it.next_if(|v| !v.starts_with("--")) {
                Some(path) if a.fabric_config.server_game_jar.is_none() => {
                    a.fabric_config.server_game_jar = Some(path.into());
                }
                _ => a.config_error = Some("--fabric-server-game-jar expects one file".into()),
            },
            "--fabric-client-version-jar" => match it.next_if(|v| !v.starts_with("--")) {
                Some(path) if a.fabric_config.client_version.is_none() => {
                    match fabric_config::ClientVersion::read(&path) {
                        Ok(input) => a.fabric_config.client_version = Some(input),
                        Err(e) => {
                            a.config_error = Some(format!("--fabric-client-version-jar: {e}"))
                        }
                    }
                }
                _ => a.config_error = Some("--fabric-client-version-jar expects one file".into()),
            },
            "--fabric-install-view" => match it.next_if(|v| !v.starts_with("--")) {
                Some(path) if a.fabric_config.install_view.is_none() => {
                    match fabric_config::InstallView::read(&path) {
                        Ok(view) => a.fabric_config.install_view = Some(view),
                        Err(e) => a.config_error = Some(format!("--fabric-install-view: {e}")),
                    }
                }
                _ => a.config_error = Some("--fabric-install-view expects one file".into()),
            },
            "--fabric-session-config" => {
                if let Err(error) = a
                    .fabric_config
                    .add_session_file(&it.next_if(|v| !v.starts_with("--")).unwrap_or_default())
                {
                    a.config_error = Some(error);
                }
            }
            "--fabric-session-folder" => {
                if let Err(error) = a
                    .fabric_config
                    .add_session_folder(&it.next_if(|v| !v.starts_with("--")).unwrap_or_default())
                {
                    a.config_error = Some(error);
                }
            }
            "--fabric-config" => {
                if let Err(error) = a
                    .fabric_config
                    .add(&it.next_if(|v| !v.starts_with("--")).unwrap_or_default())
                {
                    a.config_error = Some(error);
                }
            }
            "--facts-json" => a.facts_json = true,
            "--link" => a.links.push(it.next().unwrap_or_default()),
            "--facts" => a.facts = it.next().unwrap_or_default(),
            "--cp" => a.cp = it.next().unwrap_or_default(),
            "--kind" => a.kind = it.next().unwrap_or_default(),
            "--bench-listener" => a.bench_listener = it.next(),
            "--crossings" => a.crossings = true,
            "--mixin-selection" => {
                let classes = it.next().unwrap_or_default();
                a.mixin_selection = classes.split(',').map(str::to_owned).collect();
            }
            "--tick-loop" => {
                a.tick_loop = it
                    .next()
                    .map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect())
            }
            "--n" => a.n = it.next().and_then(|v| v.parse().ok()).unwrap_or(1),
            "--collect-per-firing" => a.collect_per_firing = true,
            "--gc-between" => a.gc_between = true,
            "--use-block" => a.use_block = true,
            "--clicked" => a.clicked = it.next(),
            "--player" => a.player = true,
            "--respawn" => {
                let spec = it.next().unwrap_or_default();
                match spec
                    .split_once('@')
                    .map(|(kind, tick)| (kind, tick.parse::<i32>()))
                {
                    Some(("death", Ok(tick))) => a.respawns.push((tick, true)),
                    Some(("alive", Ok(tick))) => a.respawns.push((tick, false)),
                    _ => a.config_error = Some("--respawn expects death@TICK or alive@TICK".into()),
                }
            }
            "--leave" => a.leave = it.next().and_then(|v| v.parse().ok()),
            "--join" => a.join = it.next().and_then(|v| v.parse().ok()),
            _ => a.jars.push(x),
        }
    }
    if a.fabric_config.real_startup {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        let refused = real::unsupported(&a);
        #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
        let refused = Some("--fabric-real-startup runs on Linux only".to_owned());
        // A word that could not be read has its own error. Nothing below describes this launch.
        a.config_error = a.config_error.or(refused);
        return a;
    }
    if a.fabric_config.server_game_jar.is_some() {
        a.config_error.get_or_insert_with(|| {
            "--fabric-server-game-jar requires --fabric-real-startup".into()
        });
    }
    if !a.fabric_config.is_empty()
        && (!matches!(a.cmd.as_str(), "run" | "ticks")
            || a.kind.starts_with("neoforge")
            || a.facts_json)
    {
        a.config_error =
            Some("--fabric-config and --fabric-load-late require Fabric run or ticks without --facts-json".into());
    }
    if a.fabric_config.install_view.is_some() && a.fabric_config.client_version.is_none() {
        // A bad client jar has its own error.
        a.config_error.get_or_insert_with(|| {
            "--fabric-install-view requires --fabric-client-version-jar".into()
        });
    }
    if let Err(error) = a.fabric_config.check_session_folders() {
        // A list that could not be read has its own error.
        a.config_error.get_or_insert(error);
    }
    if a.fabric_config.client_version.is_some()
        && (!a.fabric_config.production_client || std::env::var_os("DECAF_RESOLVE_ONLY").is_some())
    {
        a.config_error = Some(
            "--fabric-client-version-jar requires --fabric-production-client with a real JVM"
                .into(),
        );
    }
    if a.fabric_config.production_client
        && (a.cmd != "run" || a.kind != "fabric-client" || a.facts_json)
    {
        a.config_error = Some(
            "--fabric-production-client requires run --kind fabric-client without --facts-json"
                .into(),
        );
    }
    if a.fabric_config.client_game_cwd
        && (!a.fabric_config.production_client || a.cmd != "run" || a.kind != "fabric-client")
    {
        // A wrong command or kind for the profile itself has its own error.
        a.config_error.get_or_insert_with(|| {
            "--fabric-client-game-cwd requires run --kind fabric-client with --fabric-production-client or --fabric-play-client"
                .into()
        });
    }
    // The full standalone Fabric dedicated-server command uses the game provider
    // from selection. Stage probes and embedders have no such argv contract.
    a.fabric_config.use_server_arguments = matches!(a.cmd.as_str(), "run" | "ticks")
        && declared_launch::server_launch(&a.kind)
        && !a.facts_json;
    if a.fabric_config.game_effects.is_some()
        && (a.cmd != "run"
            || a.kind != "fabric"
            || !a.fabric_config.use_server_arguments
            || std::env::var_os("DECAF_RESOLVE_ONLY").is_some())
    {
        a.config_error =
            Some("--fabric-game-file-effects requires run --kind fabric with a real JVM".into());
    }
    // The ladder alone declares no launch input, on a client either.
    if a.fabric_config.epoch_ladder
        && (a.cmd != "run"
            || !(declared_launch::server_launch(&a.kind) || a.kind == "fabric-client")
            || a.facts_json)
    {
        a.config_error = Some(
            "--fabric-epoch-ladder requires run --kind fabric, preLaunch,main,server or fabric-client without --facts-json"
                .into(),
        );
    }
    // w1220 P5 stage 1.1: a configured launch is declared unless it cannot be or asks not to
    // be (`declared_launch.rs`). `--fabric-tmpdir /tmp` insists on it, and is the only way to
    // declare a client.
    let ineligible = declared_launch::ineligible(
        cfg!(target_os = "linux"),
        &a.cmd,
        &a.kind,
        a.fabric_config.use_server_arguments,
        std::env::var_os("DECAF_RESOLVE_ONLY").is_some(),
        std::env::var_os("TMPDIR").is_some(),
    );
    if a.fabric_config.declared_tmpdir {
        let refused = if a.kind == "fabric-client" {
            declared_launch::client_ineligible(
                cfg!(target_os = "linux"),
                &a.cmd,
                &a.kind,
                a.fabric_config.production_client,
                std::env::var_os("DECAF_RESOLVE_ONLY").is_some(),
                std::env::var_os("TMPDIR").is_some(),
            )
        } else {
            ineligible
        };
        if let Some(reason) = refused {
            a.config_error = Some(format!(
                "--fabric-tmpdir requires Linux run --kind fabric or preLaunch,main,server, or run \
                 --kind fabric-client with a client profile, with a real JVM and TMPDIR unset: \
                 {reason}"
            ));
        } else if a.fabric_config.undeclared {
            a.config_error = Some("--fabric-tmpdir and --fabric-undeclared conflict".into());
        }
    } else if a.fabric_config.undeclared {
        a.fabric_config.undeclared_reason = Some("--fabric-undeclared");
    } else if let Some(reason) = ineligible {
        a.fabric_config.undeclared_reason = a.fabric_config.use_server_arguments.then_some(reason);
    } else {
        a.fabric_config.declared_tmpdir = true;
    }
    a
}

/// Register the natives of the bridge and of the sandbox, and admit the calling
/// thread, for a fixture that drives Java itself. A session opened through
/// `bridge::scope` registers the bridge itself.
#[cfg(test)]
fn register(env: &mut JNIEnv) -> Result<(), String> {
    bridge::register(env)?;
    sandbox::register(env)
}

/// Keep the owner in the command dispatcher so every return path reaches shutdown.
fn create_vm<'a>(owner: &'a mut Option<Vm>, cp: &str) -> Result<(&'a Vm, f64), String> {
    create_vm_with_tmpdir(owner, cp, false)
}

fn create_vm_with_tmpdir<'a>(
    owner: &'a mut Option<Vm>,
    cp: &str,
    declared: bool,
) -> Result<(&'a Vm, f64), String> {
    let mut config = VmConfig::from_env(cp).map_err(|e| e.to_string())?;
    if declared {
        // Verify the effective properties inside the VM as well. A later option
        // overriding this one must cause a refusal before any plugin is run.
        declared_launch::declare_options(&mut config.options);
    }
    let t = Instant::now();
    let vm = owner.insert(Vm::create(&config).map_err(|e| e.to_string())?);
    Ok((vm, ms(t)))
}

fn attached<T>(vm: &Vm, run: impl FnOnce(&mut JNIEnv) -> Result<T, String>) -> Result<T, String> {
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    // SAFETY: the command keeps its JNI handles within this attachment.
    let result = run(&mut unsafe { attachment.raw_env() });
    if let Err(e) = attachment.detach() {
        eprintln!("Decaf: {e}");
        std::process::exit(1);
    }
    result
}

fn with_bridge<T>(
    vm: &Vm,
    run: impl FnOnce(&mut JNIEnv) -> Result<T, String>,
) -> Result<T, String> {
    attached(vm, |env| {
        // `Refused` logs itself through the sandbox's natives.
        sandbox::register(env)?;
        bridge::scope(env, run)
    })
}

/// A pending Java exception as text (and cleared).
fn java_error(env: &mut JNIEnv) -> String {
    if !env.exception_check().unwrap_or(false) {
        return "no Java exception".into();
    }
    let ex = env.exception_occurred().ok();
    let _ = env.exception_clear();
    ex.and_then(|ex| {
        let s = env
            .call_method(&ex, "toString", "()Ljava/lang/String;", &[])
            .ok()?
            .l()
            .ok()?;
        env.get_string((&s).into()).ok().map(Into::into)
    })
    .unwrap_or_else(|| "unprintable Java exception".into())
}

fn jstrings<'l>(env: &mut JNIEnv<'l>, items: &[String]) -> Result<JObjectArray<'l>, String> {
    let arr = env
        .new_object_array(items.len() as i32, "java/lang/String", JObject::null())
        .map_err(|e| e.to_string())?;
    for (i, s) in items.iter().enumerate() {
        let js = env.new_string(s).map_err(|e| e.to_string())?;
        env.set_object_array_element(&arr, i as i32, js)
            .map_err(|e| e.to_string())?;
    }
    Ok(arr)
}

/// The jar's nested jars (`META-INF/jars/*.jar`, recursively) as files beside it, for the
/// mod class loader: Decaf's host loads the same nested jars into the same host.
fn extract_nested(jar: &Path, out: &Path, found: &mut Vec<String>) -> Result<(), String> {
    let file = std::fs::File::open(jar).map_err(|e| format!("{}: {e}", jar.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        if name.starts_with("META-INF/jars/") && name.ends_with(".jar") {
            std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
            let path = out.join(name.rsplit('/').next().unwrap_or("nested.jar"));
            let mut f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
            drop(f);
            found.push(path.display().to_string());
            extract_nested(&path, out, found)?;
        }
    }
    Ok(())
}

/// The `decaf-hotspot` command (`src/bin/launcher.rs`).
#[doc(hidden)]
pub fn main() -> std::process::ExitCode {
    let args = parse_args();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if args.fabric_config.real_startup && args.config_error.is_none() {
        return real::command(&args);
    }
    use std::io::Write;
    let mut output: Box<dyn Write> = match args.report_file {
        Some(ref path) => match std::fs::File::create(path) {
            Ok(file) => Box::new(file),
            Err(e) => {
                eprintln!("opening report {}: {e}", path.display());
                return std::process::ExitCode::FAILURE;
            }
        },
        None => Box::new(std::io::stdout()),
    };
    // A platform thread's JNI detach needs its public Thread monitor. A
    // surviving mod worker can hold it indefinitely. Hand off only owned
    // report data and keep both the attachment and the VM on their owner.
    let (publish, reports) = std::sync::mpsc::sync_channel(0);
    let (detached, done) = std::sync::mpsc::sync_channel(0);
    let worker = std::thread::Builder::new()
        .name("decaf-jvm".to_owned())
        .stack_size(32 * 1024 * 1024)
        .spawn(move || driver(args, publish, detached))
        .expect("start JVM worker");
    let mut wrote = false;
    if let Ok(report) = reports.recv() {
        wrote = writeln!(output, "{report}")
            .and_then(|_| output.flush())
            .is_ok();
        drop(output);
        if matches!(
            done.recv_timeout(std::time::Duration::from_secs(5)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            eprintln!("Decaf: JNI detach timed out");
            shutdown_timeout();
        }
    }
    let status = worker
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    std::process::ExitCode::from(if wrote { status } else { 1 })
}

fn shutdown_timeout() -> ! {
    // The report has been flushed. Calling JVM shutdown under a live
    // attachment, or waiting for process cleanup hooks, is unsafe here.
    unsafe extern "C" {
        fn _exit(status: i32) -> !;
    }
    // SAFETY: _exit takes a status code and terminates this CLI process.
    unsafe { _exit(124) }
}

fn driver(
    args: Args,
    publish: std::sync::mpsc::SyncSender<serde_json::Value>,
    detached: std::sync::mpsc::SyncSender<()>,
) -> u8 {
    let mut owner = None;
    let mut attachment = None;
    // The private class path entry must survive session close, late class loads
    // and the VM's shutdown hooks. It belongs only to this one-shot command.
    let mut game_overlay = None;
    let result = if let Some(error) = args.config_error.as_ref() {
        Err(error.clone())
    } else {
        match args.cmd.as_str() {
            "bare" => bare(&args, &mut owner),
            "bridge-bench" => create_vm(&mut owner, &args.cp)
                .and_then(|(vm, _)| with_bridge(vm, |env| bridge::bench::measure(env, args.n))),
            "run" if args.kind.starts_with("neoforge") => loader::neoforge::run(&args, &mut owner),
            "run" if !args.links.is_empty() => Err("--link requires --kind neoforge".into()),
            "run" => loader::run(&args, &mut owner, &mut attachment, &mut game_overlay),
            "ticks" => loader::ticks(&args, &mut owner, &mut attachment, &mut game_overlay),
            "copies" => copies(&args, &mut owner),
            other => Err(format!("unknown command {other:?}")),
        }
    };
    let (mut report, status) = match result {
        Ok(report) => (report, 0),
        Err(e) => (json!({"status": "error", "error": e}), 1),
    };
    if args.config_error.is_none() {
        args.fabric_config.annotate(&mut report);
    }
    publish.send(report).expect("CLI report receiver");
    if let Err(e) = attachment.map(vm::ThreadAttachment::detach).transpose() {
        eprintln!("Decaf: {e}");
        return 1;
    }
    // The rendezvous also ensures the report is flushed before destroy.
    detached.send(()).expect("CLI detach receiver");
    if let Some(vm) = owner {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        if !bridge::is_quiesced() {
            eprintln!("Decaf: bridge shutdown incomplete");
            std::process::exit(1);
        }
        // SAFETY: all command attachments have left scope. The bridge's
        // references and reaper have been released. Late Java hooks can only
        // receive a refusal from the closed native gate.
        if let Err(e) = unsafe { vm.destroy() } {
            if matches!(e, VmError::ShutdownTimeout) {
                shutdown_timeout();
            }
            eprintln!("Decaf: {e}");
            return 1;
        }
    }
    status
}

fn bare(args: &Args, owner: &mut Option<Vm>) -> Result<serde_json::Value, String> {
    let before = rss();
    let (vm, create_ms) = create_vm(owner, &args.cp)?;
    let after = rss();
    attached(vm, |env| {
        let t = Instant::now();
        if args.facts_json {
            return parity::warm(args, Some(env));
        }
        env.find_class("java/util/ArrayList")
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "status": "ok", "cmd": "bare", "jvm_create_ms": create_ms, "first_find_class_ms": ms(t),
            "rss_before_kib": before.0, "rss_after_create_kib": after.0, "hwm_kib": rss().1,
        }))
    })
}

fn copies(args: &Args, owner: &mut Option<Vm>) -> Result<serde_json::Value, String> {
    let (vm, create_ms) = create_vm(owner, &args.cp)?;
    with_bridge(vm, |env| {
        sandbox::register(env)?;
        let facts = facts::Facts::read(&args.facts)?;
        if let Some(release) = facts.stale_release() {
            return Err(format!("refused: {}", facts::stale_surface_reason(release)));
        }
        let _session = bridge::try_install(bridge::State::try_new(
            StdHost::new().with_environment_type("SERVER"),
            facts,
        )?)?;
        let rss0 = rss();
        let jars = jstrings(env, &args.jars)?;
        let facts = env.new_string(&args.facts).map_err(|e| e.to_string())?;
        let t = Instant::now();
        let out = env
            .call_static_method(
                "decaf/rt/Driver",
                "loadCopies",
                "([Ljava/lang/String;Ljava/lang/String;I)[J",
                &[
                    JValue::Object(&jars),
                    JValue::Object(&facts),
                    JValue::Int(args.n),
                ],
            )
            .map_err(|_| java_error(env))?
            .l()
            .map_err(|e| e.to_string())?;
        let load_ms = ms(t);
        let rss1 = rss();
        let mut counts = [0i64; 3];
        env.get_long_array_region(jni::objects::JLongArray::from(out), 0, &mut counts)
            .map_err(|e| e.to_string())?;
        let metaspace = env
            .call_static_method("decaf/rt/Driver", "metaspaceUsed", "()J", &[])
            .and_then(|v| v.j())
            .map_err(|e| format!("{e}: {}", java_error(env)))?;
        let heap = env
            .call_static_method("decaf/rt/Driver", "heapUsedAfterGc", "()J", &[])
            .and_then(|v| v.j())
            .map_err(|e| format!("{e}: {}", java_error(env)))?;
        Ok(json!({
            "status": "ok", "cmd": "copies", "n": args.n, "jvm_create_ms": create_ms,
            "classes_loaded": counts[0], "classes_failed": counts[1], "class_bytes": counts[2],
            "load_link_ms": load_ms, "rss_before_kib": rss0.0, "rss_after_kib": rss1.0, "hwm_kib": rss1.1,
            "metaspace_used_bytes": metaspace, "heap_used_after_gc_bytes": heap,
        }))
    })
}

/// A mod's tick listener on warm HotSpot, the way `docs/spikes/embedded-jvm.md` §3b timed
/// Collective's: cold = first 1,000 calls; warm = median of 7 rounds of 100,000 calls after
/// 50,000 warm-up calls. Then the same listener fired from Rust (one JNI crossing per call),
/// and optionally a tick loop for GC pauses.
fn tick_bench(
    env: &mut JNIEnv,
    substr: &str,
    tick_loop: Option<&[i32]>,
) -> Result<serde_json::Value, String> {
    let counted_tick = std::env::var_os("DECAF_COUNTED_TICK").is_some();
    let level_value = if counted_tick {
        // Reproduce the spike's unmodelled receiver and counted long result.
        Value::Host(horizon_native_java::HostRef::new(
            horizon_native_java::HostKind::JarObject,
            "net/minecraft/server/level/ServerLevel#900000000",
        ))
    } else {
        use horizon_native_java::events::{
            EventContext, EventFacade, EventFiring, FacadeLevel, GameEvent,
        };
        use std::sync::Arc;
        let dimension = "minecraft:overworld";
        let facade = EventFacade {
            levels: vec![FacadeLevel {
                id: dimension.into(),
                game_time: 1,
                day_time: 1,
                ..FacadeLevel::default()
            }],
            ..EventFacade::default()
        };
        let context = EventContext {
            level: Some(dimension.into()),
            ..EventContext::default()
        };
        let firing = EventFiring::new(GameEvent::LevelTickStart, Arc::new(facade), context);
        bridge::with(|s| s.backend.host().set_game_event_firing(Some(firing)));
        StdHost::server_level_handle(dimension)
    };
    let level = bridge::java_for(env, level_value, "Lnet/minecraft/server/level/ServerLevel;")
        .ok_or("no ServerLevel shim")?;
    if !counted_tick {
        let actual = env
            .call_method(level.as_obj(), "getGameTime", "()J", &[])
            .map_err(|_| java_error(env))?
            .j()
            .map_err(|e| e.to_string())?;
        if actual != 1 {
            return Err(format!("event facade game time was {actual}, expected 1"));
        }
    }
    let (listener_name, listener_source, invoker) =
        if let Some((owner, name)) = substr.split_once('#') {
            let owner = env.new_string(owner).map_err(|e| e.to_string())?;
            let name = env.new_string(name).map_err(|e| e.to_string())?;
            let invoker = env.call_static_method(
            "decaf/rt/Driver",
            "staticTickInvoker",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;)Ljava/util/function/Consumer;",
            &[JValue::Object(&owner), JValue::Object(&name), JValue::Object(level.as_obj())],
        ).map_err(|_| java_error(env))?.l().map_err(|e| e.to_string())?;
            (substr.to_owned(), "direct_mod_method", invoker)
        } else {
            let listener = bridge::with(|s| s.model_object(substr)).ok_or_else(|| {
                // Name what did cross, so a caller can pick the listener it meant.
                let crossed = bridge::with(|s| {
                    s.live_lambda_keys()
                        .take(40)
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                });
                format!("no pinned lambda crossed matching {substr}; crossed: {crossed:?}")
            })?;
            let invoker = env
                .call_static_method(
                    "decaf/rt/Driver",
                    "invoker",
                    "(Ljava/lang/Object;)Ljava/util/function/Consumer;",
                    &[JValue::Object(listener.as_obj())],
                )
                .map_err(|_| java_error(env))?
                .l()
                .map_err(|e| e.to_string())?;
            (substr.to_owned(), "registered_listener", invoker)
        };
    let (calls0, unknown0) = bridge::with(|s| {
        (
            s.backend.host_calls,
            s.backend.host().unknown_host_call_count(),
        )
    });
    let out = env
        .call_static_method(
            "decaf/rt/Driver",
            "bench",
            "(Ljava/util/function/Consumer;Ljava/lang/Object;III)[J",
            &[
                JValue::Object(&invoker),
                JValue::Object(level.as_obj()),
                JValue::Int(50_000),
                JValue::Int(7),
                JValue::Int(100_000),
            ],
        )
        .map_err(|_| java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    let mut v = [0i64; 8];
    env.get_long_array_region(jni::objects::JLongArray::from(out), 0, &mut v)
        .map_err(|e| e.to_string())?;
    let mut rounds: Vec<f64> = v[1..].iter().map(|&ns| ns as f64 / 100_000.0).collect();
    rounds.sort_by(f64::total_cmp);
    let (calls1, unknown1) = bridge::with(|s| {
        (
            s.backend.host_calls,
            s.backend.host().unknown_host_call_count(),
        )
    });
    let java_calls = 1000 + 50_000 + 7 * 100_000;

    // Fired from Rust: the per-tick shape inside Sunrise (Rust → Java → mod code).
    let class = env
        .find_class("decaf/rt/Driver")
        .map_err(|e| e.to_string())?;
    let mid = env
        .get_static_method_id(
            &class,
            "fire",
            "(Ljava/util/function/Consumer;Ljava/lang/Object;)V",
        )
        .map_err(|e| e.to_string())?;
    let fire = |env: &mut JNIEnv, n: u32| -> Result<f64, String> {
        let t = Instant::now();
        for _ in 0..n {
            // SAFETY: `mid` is `fire`'s id on `class`, called with its exact argument types.
            unsafe {
                env.call_static_method_unchecked(
                    &class,
                    mid,
                    jni::signature::ReturnType::Primitive(jni::signature::Primitive::Void),
                    &[
                        JValue::Object(&invoker).as_jni(),
                        JValue::Object(level.as_obj()).as_jni(),
                    ],
                )
            }
            .map_err(|e| e.to_string())?;
        }
        Ok(t.elapsed().as_nanos() as f64 / f64::from(n))
    };
    fire(env, 100_000)?;
    let mut from_rust: Vec<f64> = (0..7)
        .map(|_| fire(env, 100_000))
        .collect::<Result<_, _>>()?;
    from_rust.sort_by(f64::total_cmp);

    // The shape a server has: one fired tick, then the model session's tick boundary.
    let tick = |env: &mut JNIEnv| -> Result<(), String> {
        fire(env, 1)?;
        bridge::collection_point()
    };
    for _ in 0..10_000 {
        tick(env)?;
    }
    let start = Instant::now();
    for _ in 0..10_000 {
        tick(env)?;
    }
    let boundary = start.elapsed().as_nanos() as f64 / 10_000.0;

    // One full shim call (two String arguments in, an Identifier value out) per get().
    let shim_ns = shim_call_ns(env).unwrap_or(-1.0);
    // The listener's one host call alone, and which adapter its site linked to.
    let link = |env: &mut JNIEnv| -> Result<String, String> {
        let text = env
            .call_static_method("decaf/rt/Driver", "lastLink", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        let text: String = env
            .get_string((&text).into())
            .map_err(|e| e.to_string())?
            .into();
        Ok(text)
    };
    let link_after_listener = link(env)?;
    let clocks = env
        .call_static_method(
            "decaf/rt/Driver",
            "clock",
            "(Ljava/lang/Object;I)[D",
            &[JValue::Object(level.as_obj()), JValue::Int(200_000)],
        )
        .and_then(|v| v.l())
        .map_err(|_| java_error(env))?;
    let mut clock_ns = [0.0; 7];
    env.get_double_array_region(jni::objects::JDoubleArray::from(clocks), 0, &mut clock_ns)
        .map_err(|e| e.to_string())?;
    let clock_link = link(env)?;

    let mut out = json!({
        "listener": listener_name,
        "listener_source": listener_source,
        "level_clock": if counted_tick { "counted" } else { "event_facade" },
        "cold_ms_per_1000": v[0] as f64 / 1e6,
        "warm_ns_per_call_median": rounds[3],
        "warm_ns_per_call_min_max": [rounds[0], rounds[6]],
        "host_calls_per_listener_call": (calls1 - calls0) as f64 / java_calls as f64,
        "unknown_calls_during_bench": unknown1 - unknown0,
        "fired_from_rust_ns_per_call_median": from_rust[3],
        "fired_from_rust_with_tick_boundary_ns_per_call": boundary,
        "shim_static_call_2_strings_ns": shim_ns,
        "clock_call_ns": {
            "through_the_adapter": clock_ns[0],
            "stub_called_directly": clock_ns[1],
            "native_with_cached_handle_declared_route": clock_ns[2],
            "native_with_cached_handle_alias_route": clock_ns[3],
            "boxed_native_with_a_cached_argument_array": clock_ns[4],
        },
        "listener_last_link": link_after_listener,
        "clock_last_link": clock_link,
    });
    if let Some(&[ticks, calls, kib, retain, ring]) = tick_loop {
        let epoch_ms = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .map_err(|e| e.to_string())
        };
        let start_ms = epoch_ms()?;
        let t = env
            .call_static_method(
                "decaf/rt/Driver",
                "tickLoop",
                "(Ljava/util/function/Consumer;Ljava/lang/Object;IIIII)[J",
                &[
                    JValue::Object(&invoker),
                    JValue::Object(level.as_obj()),
                    JValue::Int(ticks),
                    JValue::Int(calls),
                    JValue::Int(kib),
                    JValue::Int(retain),
                    JValue::Int(ring),
                ],
            )
            .map_err(|_| java_error(env))?
            .l()
            .map_err(|e| e.to_string())?;
        let end_ms = epoch_ms()?;
        let mut ns = vec![0i64; ticks as usize];
        env.get_long_array_region(jni::objects::JLongArray::from(t), 0, &mut ns)
            .map_err(|e| e.to_string())?;
        ns.sort_unstable();
        let pct = |p: f64| ns[((ns.len() as f64 - 1.0) * p) as usize] as f64 / 1e6;
        out["tick_loop"] = json!({
            "epoch_ms": [start_ms, end_ms],
            "ticks": ticks, "listener_calls_per_tick": calls, "garbage_kib_per_tick": kib,
            "tick_ms_p50": pct(0.5), "tick_ms_p99": pct(0.99), "tick_ms_max": pct(1.0),
        });
    }
    Ok(out)
}

fn shim_call_ns(env: &mut JNIEnv) -> Result<f64, String> {
    let args = env
        .new_object_array(2, "java/lang/Object", JObject::null())
        .map_err(|e| e.to_string())?;
    let a = env.new_string("spike").map_err(|e| e.to_string())?;
    let b = env.new_string("probe").map_err(|e| e.to_string())?;
    env.set_object_array_element(&args, 0, a)
        .map_err(|e| e.to_string())?;
    env.set_object_array_element(&args, 1, b)
        .map_err(|e| e.to_string())?;
    let owner = env
        .new_string("net/minecraft/resources/Identifier")
        .map_err(|e| e.to_string())?;
    let name = env
        .new_string("fromNamespaceAndPath")
        .map_err(|e| e.to_string())?;
    let desc = env
        .new_string("(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;")
        .map_err(|e| e.to_string())?;
    let supplier = env
        .call_static_method(
            "decaf/rt/Driver",
            "shimSupplier",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[Ljava/lang/Object;)Ljava/util/function/Supplier;",
            &[JValue::Object(&owner), JValue::Object(&name), JValue::Object(&desc), JValue::Object(&args)],
        )
        .map_err(|_| java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    env.call_static_method(
        "decaf/rt/Driver",
        "timeSupplier",
        "(Ljava/util/function/Supplier;I)D",
        &[JValue::Object(&supplier), JValue::Int(200_000)],
    )
    .map_err(|_| java_error(env))?
    .d()
    .map_err(|e| e.to_string())
}

/// Java → Rust natives timed in a Java loop, and Rust → Java (a static `void()` through a
/// cached method id) timed in Rust.
fn crossings(env: &mut JNIEnv) -> Result<serde_json::Value, String> {
    let out = env
        .call_static_method(
            "decaf/rt/Driver",
            "crossings",
            "(I)[D",
            &[JValue::Int(5_000_000)],
        )
        .map_err(|_| java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    let mut v = [0f64; 3];
    env.get_double_array_region(jni::objects::JDoubleArray::from(out), 0, &mut v)
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "java_to_rust_native_void_ns": v[0],
        "java_to_rust_native_long_long_ns": v[1],
        "java_static_call_baseline_ns": v[2],
    }))
}

//! What the mode accepts, and the launch it prepares from it.

use super::{Launch, game};
use crate::hotspot::Args;
use crate::hotspot::loader::real::PINNED;
use std::io::Read;
use std::path::{Path, PathBuf};

/// `sponge-mixin`, which the class path holds beside [`PINNED`]'s loader and ASM jars
/// (`scripts/fetch_mixin.sh`).
const MIXIN: (&str, &str) = (
    "sponge-mixin-0.17.5+mixin.0.8.7.jar",
    "03f0065023bfc3045d71bfb99872451d9ad5a0800a5a0dac34ab8c7d5c134f5d",
);

/// Where Decaf's launch classes lie in its runtime jar.
const CLASSES: &str = "decaf/rt/real/launch/";
/// The one that calls nothing before its natives are bound.
pub(super) const GATE: &str = "decaf/rt/real/launch/Gate";

/// Why the real startup cannot take these arguments, or `None`. Everything a modelled launch is
/// told about its files, the real one reads itself from the game folder, so such an option is an
/// error and never ignored.
pub(crate) fn unsupported(args: &Args) -> Option<String> {
    let config = &args.fabric_config;
    let why = if !cfg!(all(target_os = "linux", target_env = "gnu")) {
        "runs on Linux only"
    } else if config.production_client || config.play_client || args.kind.contains("client") {
        "runs a dedicated server; a client is not supported"
    } else if args.cmd != "run" || args.kind != "preLaunch,main,server" || args.facts_json {
        "requires run --kind preLaunch,main,server: the real loader always runs all three stages"
    } else if config.server_game_jar.is_none() {
        "requires --fabric-server-game-jar with the user's own server.jar"
    } else if !args.jars.is_empty() || !args.links.is_empty() {
        "takes no mod jars: the real loader reads the mods folder of the game folder, which is the \
         working directory"
    } else if !config.is_only_a_real_startup() {
        "takes no other --fabric option: the real loader reads the game folder itself"
    } else if !args.facts.is_empty()
        || args.bench_listener.is_some()
        || args.crossings
        || args.tick_loop.is_some()
        || !args.mixin_selection.is_empty()
    {
        "models nothing: --facts, --mixin-selection and the measurements of the modelled launch do \
         not apply"
    } else {
        return None;
    };
    Some(format!("--fabric-real-startup {why}"))
}

/// Settle the launch: the game jar, the class path, Decaf's own classes, the options and the game
/// folder. Nothing Java has started yet, so every error here is a plain refusal.
pub(super) fn prepare(args: &Args) -> Result<Launch, String> {
    for name in [
        "TMPDIR",
        "JAVA_TOOL_OPTIONS",
        "_JAVA_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "DECAF_RESOLVE_ONLY",
        "DECAF_ARCHIVE_MODE",
    ] {
        if std::env::var_os(name).is_some_and(|v| !v.is_empty()) {
            return Err(format!(
                "--fabric-real-startup refuses to run with {name} set"
            ));
        }
    }
    let game_jar = args.fabric_config.server_game_jar.as_deref();
    let game_jar = game::check(game_jar.ok_or("no game jar")?)?;
    let mut entries = std::env::split_paths(&args.cp);
    let runtime = entries.next().unwrap_or_default();
    let classes = launch_classes(&runtime)?;
    let libraries: Vec<PathBuf> = entries.collect();
    check_libraries(&libraries)?;
    let class_path = std::env::join_paths(&libraries)
        .map_err(|e| format!("--cp: {e}"))?
        .into_string()
        .map_err(|_| "--cp: not Unicode")?;
    let config = crate::hotspot::vm::VmConfig::from_env(&class_path).map_err(|e| e.to_string())?;
    crate::hotspot::vm::check_runtime(&config.java_home).map_err(|e| e.to_string())?;
    let mut options = config.options;
    if let Some(bad) = options
        .iter()
        .find(|o| o.starts_with("-Djava.class.path=") || o.starts_with("-Dfabric."))
    {
        return Err(format!("--fabric-real-startup sets {bad} itself"));
    }
    crate::hotspot::declared_launch::declare_options(&mut options);
    options.push(format!(
        "-Dfabric.gameJarPath={}",
        super::text(&game_jar.path)?
    ));
    let folder = std::env::current_dir().map_err(|e| format!("the game folder: {e}"))?;
    if !folder.join("mods").is_dir() {
        return Err(format!(
            "{}: no mods folder; start in the game folder",
            folder.display()
        ));
    }
    let keys = std::env::var("DECAF_REAL_REGISTRY_KEYS")
        .ok()
        .filter(|path| !path.is_empty());
    let data_packs = std::env::var("DECAF_REAL_DATA_PACKS").ok();
    let data_packs = super::data::Measure::asked(data_packs.as_deref())?;
    Ok(Launch {
        java_home: config.java_home,
        class_path,
        options,
        game_jar,
        folder,
        classes,
        keys,
        data_packs,
    })
}

/// The class path must be the pinned loader, ASM and Mixin jars, each once and nothing else: the
/// method Decaf changes in it, and where it puts its hook, are facts of that loader build.
fn check_libraries(libraries: &[PathBuf]) -> Result<(), String> {
    let mut missing: Vec<(&str, &str)> = PINNED.iter().copied().chain([MIXIN]).collect();
    for path in libraries {
        let file =
            std::fs::File::open(path).map_err(|e| format!("--cp {}: {e}", path.display()))?;
        let found = game::sha256(file).map_err(|e| format!("--cp {}: {e}", path.display()))?;
        let Some(at) = missing.iter().position(|(_, sha256)| *sha256 == found) else {
            return Err(format!(
                "--cp {}: not one of the loader's pinned libraries",
                path.display()
            ));
        };
        missing.remove(at);
    }
    match missing.first() {
        Some((name, _)) => Err(format!("--cp lacks {name}")),
        None => Ok(()),
    }
}

/// Decaf's launch classes out of its runtime jar, which `--cp` names first as every launch does.
/// Rust reads it; the JVM is never told where it is.
fn launch_classes(runtime: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let fail = |e: &dyn std::fmt::Display| {
        format!(
            "--cp must begin with Decaf's runtime jar: {}: {e}",
            runtime.display()
        )
    };
    let file = std::fs::File::open(runtime).map_err(|e| fail(&e))?;
    let mut jar = zip::ZipArchive::new(file).map_err(|e| fail(&e))?;
    let mut classes = Vec::new();
    for i in 0..jar.len() {
        let mut entry = jar.by_index(i).map_err(|e| fail(&e))?;
        let name = entry.name().map_err(|e| fail(&e))?.into_owned();
        if let Some(name) = name
            .strip_suffix(".class")
            .filter(|n| n.starts_with(CLASSES))
        {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).map_err(|e| fail(&e))?;
            classes.push((name.to_owned(), bytes));
        }
    }
    if !classes.iter().any(|(name, _)| name == GATE) {
        return Err(fail(&"it has no launch classes"));
    }
    Ok(classes)
}

/// Take Decaf's own settings out of the environment the launch's Java code reads.
///
/// # Safety
/// No other thread may read or write the environment meanwhile.
pub(super) unsafe fn hide_environment() {
    let ours: Vec<_> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| name.to_str().is_some_and(|name| name.starts_with("DECAF_")))
        .collect();
    for name in ours {
        // SAFETY: the caller's contract.
        unsafe { std::env::remove_var(name) };
    }
}

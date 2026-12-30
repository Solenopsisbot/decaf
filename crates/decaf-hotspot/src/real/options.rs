//! What the mode accepts, and the launch it prepares from it.

use super::{Launch, game};
use crate::Args;
use crate::loader::real::PINNED;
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
    let config = crate::vm::VmConfig::from_env(&class_path).map_err(|e| e.to_string())?;
    crate::vm::check_runtime(&config.java_home).map_err(|e| e.to_string())?;
    let mut options = config.options;
    if let Some(bad) = options
        .iter()
        .find(|o| o.starts_with("-Djava.class.path=") || o.starts_with("-Dfabric."))
    {
        return Err(format!("--fabric-real-startup sets {bad} itself"));
    }
    crate::declared_launch::declare_options(&mut options);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(words: &[&str]) -> Args {
        crate::parse(words.iter().map(|w| w.to_string()))
    }

    /// The good command line, then `more`.
    fn with(more: &[&str]) -> Option<String> {
        let mut words = vec![
            "run",
            "--kind",
            "preLaunch,main,server",
            "--fabric-real-startup",
            "--fabric-server-game-jar",
            "server.jar",
            "--cp",
            "rt.jar",
        ];
        words.extend(more);
        asked(&words).config_error
    }

    #[test]
    fn the_flag_is_off_by_default_and_takes_only_its_own_launch() {
        assert!(
            !asked(&["run", "--kind", "preLaunch,main,server"])
                .fabric_config
                .real_startup
        );
        assert_eq!(with(&[]), None);
        for (more, says) in [
            (&["--fabric-real-startup"][..], "duplicate"),
            (&["--fabric-server-game-jar", "b.jar"], "expects one file"),
            (&["--kind", "fabric"], "all three stages"),
            (&["--kind", "fabric-client"], "a client is not supported"),
            (&["--fabric-play-client"], "client"),
            (&["--fabric-production-client"], "client"),
            (&["mod.jar"], "takes no mod jars"),
            (&["--fabric-config", "a.toml=b"], "no other --fabric option"),
            (&["--fabric-load-late", "a"], "no other --fabric option"),
            (&["--fabric-undeclared"], "no other --fabric option"),
            (&["--facts", "facts.txt"], "models nothing"),
        ] {
            let why = with(more).unwrap_or_default();
            assert!(why.contains(says), "{more:?}: {why}");
        }
        let kind = ["--kind", "preLaunch,main,server"];
        let no_jar = asked(&["run", kind[0], kind[1], "--fabric-real-startup"]).config_error;
        assert!(
            no_jar
                .unwrap()
                .contains("requires --fabric-server-game-jar")
        );
        let ticks = ["ticks", kind[0], kind[1], "--fabric-real-startup"];
        assert!(asked(&ticks).config_error.is_some());
    }

    /// Without the flag the jar has no use in this build, so it is an error and not ignored.
    #[test]
    fn a_game_jar_alone_is_refused() {
        let args = asked(&[
            "run",
            "--kind",
            "fabric",
            "--fabric-server-game-jar",
            "s.jar",
        ]);
        assert!(args.config_error.unwrap().contains("--fabric-real-startup"));
    }

    #[test]
    fn the_class_path_is_decafs_jar_then_exactly_the_pinned_libraries() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("rt.jar");
        let write = |names: &[&str]| {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
            for name in names {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(name.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        };
        write(&["decaf/rt/Driver.class", "decaf/rt/real/launch/Gate.class"]);
        let found = launch_classes(&jar).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, GATE);
        write(&["decaf/rt/Driver.class"]);
        assert!(
            launch_classes(&jar)
                .unwrap_err()
                .contains("no launch classes")
        );
        assert!(launch_classes(&dir.path().join("none")).is_err());

        assert!(check_libraries(&[]).unwrap_err().contains("fabric-loader"));
        let other = check_libraries(std::slice::from_ref(&jar)).unwrap_err();
        assert!(other.contains("not one of the loader's pinned"), "{other}");
    }
}

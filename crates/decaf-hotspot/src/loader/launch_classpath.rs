//! What the reference launch's class path may hold besides the mods' jars, by name only.
//!
//! A mod's `getResource` answers null on real Fabric only when no jar of the launch has the name:
//! not a mod's, not the server game jar, not a library Knot searches, not the JDK and not the
//! launcher's own jars. Decaf has the mods' jars and the JDK. For the rest
//! `decaf/rt/sandbox/ClassResources.java` asks here, and answers null only where the answer is
//! "none". The game jar's names are exact ([`super::builtin_roots`]). The libraries' are each
//! directory and, at a jar's root and below `META-INF/`, each file (`tools/launch_classpath.py`):
//! a file elsewhere may be in any of its directory's jars. Loader's own nested MixinExtras is a
//! mod of the launch, searched among the mods, so its jar's entries are listed one by one.
//!
//! The index describes one launch: its header names the server and client game jars, which are the
//! pinned Fabric surface's, the launcher's jars, and the server jar whose libraries it lists. It
//! proves that a name is absent only for that launch: `ClassResources` reads it as proof on the
//! pinned surface when [`proves`] holds, and as a hint otherwise. Its client libraries are one
//! operating system's: on another, a client's names are only maybe known.
//!
//! This is the one list of those names. `ClassResources.holders` is the one reader of it.

use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::Path;

/// Libraries Knot searches before the mods.
const EARLY: i32 = 1;
/// The server's other libraries, searched after the mods.
const LATE: i32 = 2;
/// The launcher's class path: the application class loader's.
const APP: i32 = 4;
/// The client's libraries.
const CLIENT: i32 = 8;
/// The server game jar has exactly this entry.
const GAME: i32 = 16;
/// A client's game jar may have it: Decaf keeps no list of that jar's names.
const GAME_AREA: i32 = 32;
/// Loader's nested MixinExtras has exactly this entry.
const LOADER_MOD: i32 = 64;

/// The operating system whose client libraries the index lists.
const INDEXED_CLIENT_OS: &str = "linux";

/// A name Decaf cannot read may be anywhere.
pub(crate) const UNREADABLE: i32 = EARLY | LATE | APP | CLIENT | GAME | GAME_AREA | LOADER_MOD;

const INDEX: &str = include_str!("../../data/launch-26.3-classpath.txt");

/// The digest the header gives the jar it names `what` (`# <what> ... sha256 <hex>`).
fn header_digest(what: &str) -> &'static str {
    INDEX
        .lines()
        .take_while(|line| line.starts_with('#'))
        .find_map(|line| {
            let (name, digest) = line.strip_prefix("# ")?.split_once(" sha256 ")?;
            (name == what || name.strip_prefix(what).is_some_and(|v| v.starts_with('-')))
                .then_some(digest)
        })
        .unwrap_or_else(|| panic!("the launch class path index names no {what}"))
}

/// The SHA-256 of the sponge-mixin jar the reference launch has beside Loader and ASM.
pub(crate) fn mixin_sha256() -> &'static str {
    header_digest("app sponge-mixin")
}

/// The class whose first holder on the class path is the Mixin that runs.
const MIXIN_CLASS: &str = "org/spongepowered/asm/launch/MixinBootstrap.class";

/// Whether the jars of this launch are the ones the index describes, so that a name it does not
/// hold is absent from the reference launch. The game jar is the pinned shim surface's
/// (`ClassResources` asks for that too), and Loader and ASM are pinned at resolve
/// ([`super::real::PINNED`]). Left are the Mixin jar, which must be the first holder of Mixin on
/// `class_path` (the JVM's), and, where the launch names a server jar, that jar: its digest pins
/// its libraries.
pub(crate) fn proves(server_jar_sha256: Option<&str>, class_path: &str) -> bool {
    server_jar_sha256.is_none_or(|sha| sha == header_digest("server.jar"))
        && first_mixin(class_path).is_some_and(|sha| sha == mixin_sha256())
}

/// The SHA-256 of the first entry of `class_path` holding [`MIXIN_CLASS`], or None where no jar
/// does or the first holder is a folder.
fn first_mixin(class_path: &str) -> Option<String> {
    for entry in std::env::split_paths(class_path) {
        if entry.as_os_str().is_empty() {
            continue;
        }
        if entry.is_dir() {
            if entry.join(MIXIN_CLASS).exists() {
                return None;
            }
        } else if holds_mixin(&entry) {
            let bytes = std::fs::read(&entry).ok()?;
            return Some(format!("{:x}", Sha256::digest(bytes)));
        }
    }
    None
}

fn holds_mixin(jar: &Path) -> bool {
    std::fs::File::open(jar)
        .ok()
        .and_then(|file| zip::ZipArchive::new(std::io::BufReader::new(file)).ok())
        .is_some_and(|mut zip| zip.by_name(MIXIN_CLASS).is_ok())
}

struct Index {
    groups: [HashSet<&'static str>; 4],
    loader_mod: HashSet<&'static str>,
    game: HashSet<&'static str>,
}

static INDEXED: std::sync::LazyLock<Index> = std::sync::LazyLock::new(|| {
    let mut groups: [HashSet<&'static str>; 4] = Default::default();
    let mut loader_mod = HashSet::new();
    for line in INDEX.lines().filter(|line| !line.starts_with('#')) {
        let (group, name) = line
            .split_once(' ')
            .expect("launch class path index: `group name`");
        if group == "M" {
            loader_mod.insert(name);
            continue;
        }
        let group = match group {
            "E" => 0,
            "L" => 1,
            "A" => 2,
            "C" => 3,
            _ => panic!("launch class path index: group {group:?}"),
        };
        groups[group].insert(name);
    }
    Index {
        groups,
        loader_mod,
        game: super::builtin_roots::server_entries().collect(),
    }
});

/// Whether `set` holds `name`, or the directory `name`: `JarFile` finds a directory's entry with
/// or without its trailing slash.
fn entry(set: &HashSet<&str>, name: &str) -> bool {
    set.contains(name) || (!name.ends_with('/') && set.contains(format!("{name}/").as_str()))
}

/// Which of the launch's jars besides the mods' may hold `name`: the bits above.
pub(crate) fn sources(name: &str) -> i32 {
    sources_on(name, std::env::consts::OS)
}

/// [`sources`] on the operating system `os`.
fn sources_on(name: &str, os: &str) -> i32 {
    if name.is_empty() {
        return 0;
    }
    let index = &*INDEXED;
    let mut bits = 0;
    for (group, bit) in index.groups.iter().zip([EARLY, LATE, APP, CLIENT]) {
        // A file in a listed directory may be that directory's jar's. `META-INF/` is in nearly
        // every jar, so there each name is listed.
        let inside = !name.ends_with('/')
            && !name.starts_with("META-INF/")
            && name
                .rfind('/')
                .is_some_and(|slash| group.contains(&name[..=slash]));
        if inside || entry(group, name) {
            bits |= bit;
        }
    }
    if entry(&index.loader_mod, name) {
        bits |= LOADER_MOD;
    }
    if entry(&index.game, name) {
        bits |= GAME;
    }
    // Another system's client has other libraries, which the index does not list: any name may be
    // one of theirs. A server's libraries are the same everywhere.
    if os != INDEXED_CLIENT_OS {
        bits |= CLIENT;
    }
    if name.starts_with("net/minecraft")
        || name.starts_with("com/mojang")
        || name == "assets"
        || name.starts_with("assets/")
        || name == "data"
        || name.starts_with("data/")
        || name.starts_with("META-INF")
        || !name.contains('/')
    {
        bits |= GAME_AREA;
    }
    bits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_the_reference_class_path() {
        // The server jar's own entries, and its directories with and without the slash.
        assert_eq!(sources("net/minecraft/server/Main.class") & GAME, GAME);
        assert_eq!(sources("net/minecraft/") & GAME, GAME);
        assert_eq!(sources("net/minecraft") & GAME, GAME);
        assert_eq!(sources("version.json") & GAME, GAME);
        assert_eq!(sources("net/minecraft/Missing.class") & GAME, 0);
        // Libraries before and after the mods, and the launcher's jars.
        assert_eq!(
            sources("com/google/gson/Gson.class") & (EARLY | LATE),
            EARLY
        );
        assert_eq!(sources("com/google/gson/Missing.class") & EARLY, EARLY);
        assert_eq!(
            sources("com/google/common/base/Strings.class") & (EARLY | LATE),
            LATE
        );
        assert_eq!(
            sources("META-INF/MANIFEST.MF") & (EARLY | LATE | APP),
            EARLY | LATE | APP
        );
        assert_eq!(sources("module-info.class") & EARLY, EARLY);
        assert_eq!(
            sources("net/fabricmc/loader/api/FabricLoader.class") & APP,
            APP
        );
        assert_eq!(
            sources("org/spongepowered/asm/mixin/Mixin.class") & APP,
            APP
        );
        assert_eq!(sources("log4j2.xml") & EARLY, EARLY);
        assert_eq!(
            sources("org/lwjgl/system/MemoryUtil.class") & (LATE | CLIENT),
            CLIENT
        );
    }

    /// MixinExtras is a mod of the launch, not a library after the mods, and its entries are exact.
    #[test]
    fn the_loaders_nested_mod_is_listed_entry_by_entry() {
        for name in [
            "fabric.mod.json",
            "LICENSE_MixinExtras",
            "mixinextras.init.mixins.json",
            "com/llamalad7/mixinextras/platform/fabric/MixinExtrasConfigPlugin.class",
            "com/llamalad7/mixinextras/platform",
            "com/llamalad7/mixinextras/platform/",
            "META-INF/services/javax.annotation.processing.Processor",
        ] {
            assert_eq!(sources(name) & LOADER_MOD, LOADER_MOD, "{name}");
        }
        for name in [
            "com/llamalad7/mixinextras/Missing.class",
            "com/llamalad7/mixinextras/platform/fabric/missing.txt",
            "com/google/gson/Gson.class",
            "LICENSE_Missing",
        ] {
            assert_eq!(sources(name) & LOADER_MOD, 0, "{name}");
        }
        // Not after the mods: no server library has these.
        assert_eq!(sources("LICENSE_MixinExtras") & LATE, 0);
        assert_eq!(
            sources("com/llamalad7/mixinextras/MixinExtrasBootstrap.class") & LATE,
            0
        );
    }

    /// The index's client libraries are one system's: elsewhere a client's names stay open.
    #[test]
    fn another_systems_client_libraries_are_unknown() {
        for name in ["no/such/Missing.class", "org/lwjgl/system/MemoryUtil.class"] {
            assert_eq!(sources_on(name, "windows") & CLIENT, CLIENT, "{name}");
            assert_eq!(sources_on(name, "macos") & CLIENT, CLIENT, "{name}");
        }
        assert_eq!(sources_on("no/such/Missing.class", "linux") & CLIENT, 0);
        assert!(
            INDEX
                .lines()
                .any(|line| line == format!("# client os {INDEXED_CLIENT_OS}"))
        );
    }

    /// The header names the launch the index describes: the pinned Fabric surface's two game
    /// jars, whose surface is the one `ClassResources` reads the index on
    /// (`ModClassLoader.FABRIC_26_3`). A new index or a new surface has to move these together.
    #[test]
    fn the_index_describes_the_pinned_fabric_surface() {
        let digest = |jar: &str| {
            let prefix = format!("# {jar} sha256 ");
            INDEX
                .lines()
                .find_map(|line| line.strip_prefix(prefix.as_str()))
                .unwrap_or_else(|| panic!("the header names no {jar}"))
        };
        let sources: Vec<(String, String)> =
            serde_json::from_str(include_str!("../../facts/26.3-fabric-sources.json")).unwrap();
        let pinned = |name: &str| {
            let row = sources.iter().find(|(file, _)| file == name);
            row.map(|(_, sha)| sha.as_str()).unwrap()
        };
        assert_eq!(digest("server-game.jar"), pinned("server-game.jar"));
        assert_eq!(
            digest("server-game.jar"),
            super::super::builtin_roots::INDEX_GAME_JAR_SHA256
        );
        assert_eq!(digest("client.jar"), pinned("client.jar"));
        // The first quoted digest after `marker`.
        let surface = |source: &'static str, marker: &str| {
            let at = source.find(marker).expect(marker);
            source[at..]
                .split('"')
                .find(|part| part.len() == 64 && part.bytes().all(|b| b.is_ascii_hexdigit()))
                .unwrap()
        };
        assert_eq!(
            surface(
                include_str!("../../java/decaf/rt/ModClassLoader.java"),
                "String FABRIC_26_3 ="
            ),
            surface(include_str!("../facts.rs"), "fn pinned_fabric_surface"),
        );
    }

    /// A launch is the indexed one when its Mixin jar is the pinned one and, where it names a
    /// server jar, that jar is the pinned one too.
    #[test]
    fn only_the_indexed_jars_prove_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let jar = |name: &str, entries: &[&str]| {
            let file = dir.path().join(name);
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
            for entry in entries {
                zip.start_file(*entry, zip::write::SimpleFileOptions::default())
                    .unwrap();
            }
            zip.finish().unwrap();
            file.to_str().unwrap().to_owned()
        };
        let other = jar("other.jar", &["a.txt"]);
        let wrong = jar("wrong.jar", &[MIXIN_CLASS]);
        // No Mixin, another Mixin, and a folder of classes first.
        assert!(!proves(None, &other));
        assert!(!proves(None, &wrong));
        let folder = dir.path().join("classes");
        std::fs::create_dir_all(folder.join(MIXIN_CLASS).parent().unwrap()).unwrap();
        std::fs::write(folder.join(MIXIN_CLASS), b"").unwrap();
        assert!(!proves(None, folder.to_str().unwrap()));
        // The header's own rows, which `tools/launch_classpath.py` wrote from the launch's jars.
        assert_eq!(mixin_sha256().len(), 64);
        assert_eq!(header_digest("server.jar").len(), 64);
        assert_ne!(
            header_digest("server.jar"),
            header_digest("server-game.jar")
        );
    }

    /// The pinned Mixin jar, where the build fetched it, is the one the index proves with.
    #[test]
    fn the_pinned_mixin_jar_proves_the_index() {
        let Some(cp) = std::env::var_os("DECAF_FABRIC_CP").and_then(|cp| cp.into_string().ok())
        else {
            eprintln!("skipped: needs DECAF_FABRIC_CP");
            return;
        };
        assert!(proves(None, &cp), "{cp}");
        assert!(proves(Some(header_digest("server.jar")), &cp));
        assert!(!proves(Some(&"0".repeat(64)), &cp));
    }

    #[test]
    fn a_name_no_jar_has() {
        for name in [
            "",
            "no/such/Missing.class",
            "optifine/Installer.class",
            "/java/lang/String.class",
            "/com/google/gson/Gson.class",
            "com//google/gson/Gson.class",
            "./com/google/gson/Gson.class",
            "com/google/gson/../gson/Gson.class",
            "com/google/gson/Gson.class/",
            "META-INF/nothing.txt",
            "nothing.txt",
        ] {
            assert_eq!(sources(name) & !GAME_AREA, 0, "{name}");
        }
    }
}

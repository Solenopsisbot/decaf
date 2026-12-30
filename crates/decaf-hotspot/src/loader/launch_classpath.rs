//! What the reference launch's class path may hold besides the mods' jars, by name only.
//!
//! A mod's `getResource` answers null on real Fabric only when no jar of the launch has the name:
//! not a mod's, not the server game jar, not a library Knot searches, not the JDK and not the
//! launcher's own jars. Decaf has the mods' jars and the JDK. For the rest
//! `decaf/rt/sandbox/ClassResources.java` asks here, and answers null only where the answer is
//! "none". The game jar's names are exact ([`super::builtin_roots`]). The libraries' are each
//! directory and, at a jar's root and below `META-INF/`, each file (`tools/launch_classpath.py`):
//! a file elsewhere may be in any of its directory's jars.

use std::collections::HashSet;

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

/// A name Decaf cannot read may be anywhere.
pub(crate) const UNREADABLE: i32 = EARLY | LATE | APP | CLIENT | GAME | GAME_AREA;

const INDEX: &str = include_str!("../../data/launch-26.3-classpath.txt");

struct Index {
    groups: [HashSet<&'static str>; 4],
    game: HashSet<&'static str>,
}

static INDEXED: std::sync::LazyLock<Index> = std::sync::LazyLock::new(|| {
    let mut groups: [HashSet<&'static str>; 4] = Default::default();
    for line in INDEX.lines().filter(|line| !line.starts_with('#')) {
        let (group, name) = line
            .split_once(' ')
            .expect("launch class path index: `group name`");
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
    if entry(&index.game, name) {
        bits |= GAME;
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

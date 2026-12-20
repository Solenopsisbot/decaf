//! wave-1220 P2: the roots of Fabric Loader 0.20.1's built-in containers (`docs/hotspot/fabric.md`,
//! "Mod roots").
//!
//! Real 0.20.1 gives every container, the built-ins included, a `Collections.singletonList` of
//! roots (`ModContainerImpl.obtainRootPath`: a read-only JDK zip file system over a code source
//! jar, the path itself for a folder), and `ModContainer#findPath` resolves a name under each.
//! A probe mod on the real 26.3 server (pinned JDK 25.0.5, no network) printed the built-ins'
//! roots (`hj-scratch/w1220-p2/builtin-roots-oracle.out`):
//!
//! | Container | Root | Here |
//! |---|---|---|
//! | `fabricloader` | the loader jar on the class path | [`FabricJarKind::Unplaced`] over the pinned jar's own bytes |
//! | `mixinextras` | `<gameDir>/.fabric/processedMods/mixinextras-0.5.5-<hash>.jar`, `copyToDir`'s copy | [`FabricJarKind::Placed`] over Fabric's own copy, under that name |
//! | `minecraft` (server) | `versions/26.3/server-26.3.jar`, the bundler's extracted game jar | [`FabricJarKind::NamesOnly`] over a zip of its entry names |
//! | `java` | `Paths.get(java.home)`, a folder | [`FabricJarKind::JavaHome`]: `findPath` of an absent name |
//!
//! Moog's Structure Lib calls `findPath` on every container of `getAllMods()`, and Balm (Crafting
//! Tweaks) on every primary mod id, so a counted built-in root failed both entrypoints.
//!
//! **The game jar's names.** The 26.3 server's game jar never leaves the maintainer's machine. Its
//! entry names, in its central directory's order and with its directory entries, are committed
//! (`data/server-26.3-entries.txt`). [`write_names_zip`] writes a zip holding exactly those
//! entries, all empty, and the bridge opens a JDK zip file system over it: zipfs then answers
//! every question about names (existence, `..` and `//` normalisation, implicit folders, the kind
//! of each path, listing order) from the names alone, as it does over the real jar. The unit test
//! below walks that zip with the JDK and compares a digest of every path and kind, in walk order,
//! with the digest the same program printed over the real jar ([`REAL_JAR_WALK`]). Bytes and
//! sizes are not the game's, so `JarRoots` counts every member that reads them.
//!
//! **Where a jar lies.** The presented install places a mod jar (`/horizon/game/mods/<file>`) and a
//! nested copy (`/horizon/game/.fabric/processedMods/<name>`); it does not place the loader jar or
//! the game jar, whose folders are the launcher's layout (the installer's `fabric-server-launch.jar`
//! puts the loader in `libraries/...`, other launchers elsewhere). Those two roots print a
//! placeholder path that no answer shows: `JarRoots` counts `Path#toUri` and `Path#getFileSystem`
//! on them.

use super::fabric::Refusal;
use horizon_native_java::{FabricExactJar, FabricExactMod, FabricJarKind};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The 26.3 server game jar's entry names (the file's header says how they were taken).
const SERVER_26_3_ENTRIES: &str = include_str!("../../data/server-26.3-entries.txt");

/// What `tests/roots/NameWalk.java` printed over the real 26.3 server game jar
/// (`versions/26.3/server-26.3.jar`, SHA-256
/// `a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6`) on JDK 25.0.5+8: the
/// number of paths a walk from `/` meets and the SHA-256 of their lines (path and kind).
#[cfg(test)]
const REAL_JAR_WALK: &str =
    "entries 18558 sha256 c7a35aa6a05c49adbfe75da6837d071b43ed293fa78c3b802053776c20fff2ac";

/// The placeholder archive paths of the two roots the presented install does not place. No
/// uncounted answer prints them (`JarRoots.permits`); they only give the zip file system a path.
const UNPLACED_LOADER: &str = "/horizon/unplaced/fabric-loader-0.20.1.jar";
const UNPLACED_GAME: &str = "/horizon/unplaced/server-26.3.jar";

/// `FabricLoaderImpl.setup`'s `processedMods` folder in the presented install (as
/// `loader::fabric`'s own constant).
const PROCESSED_MODS: &str = "/horizon/game/.fabric/processedMods";

/// The built-in containers' roots for one launch.
#[derive(Debug, Default)]
pub(super) struct BuiltinRoots {
    /// `fabricloader`'s and `mixinextras`' jars, which go on their exact mods ([`Self::attach`]).
    on_exact: Vec<(&'static str, FabricExactJar)>,
    /// `java`'s and, on a server launch, `minecraft`'s
    /// (`StdHost::set_fabric_builtin_roots`).
    pub(super) others: BTreeMap<String, FabricExactJar>,
}

impl BuiltinRoots {
    /// Put `fabricloader`'s and `mixinextras`' jars on their exact mods (`exact_fabric_mods`
    /// always holds both).
    pub(super) fn attach(&self, exact: &mut BTreeMap<String, FabricExactMod>) {
        for (id, jar) in &self.on_exact {
            if let Some(found) = exact.remove(*id) {
                exact.insert((*id).to_owned(), found.with_jar(jar.clone()));
            }
        }
    }
}

/// The built-in roots of a launch whose selection left `loader_jar` (the resolver's verified
/// private copy of the pinned loader) and `mixinextras` (Fabric's own `copyToDir` copy) in its
/// folder, which is dropped after resolve: both move into `dir`, the launch's archive folder.
/// `client` launches have another game jar, so their `minecraft` root stays counted.
pub(super) fn builtin_roots(
    loader_jar: Option<&Path>,
    mixinextras: Option<&Path>,
    dir: &Path,
    client: bool,
) -> Result<BuiltinRoots, Refusal> {
    let refuse = |e: String| Refusal::at("resolve", format!("built-in container roots: {e}"));
    let mut roots = BuiltinRoots::default();
    if let Some(src) = loader_jar {
        let file = dir.join("builtin-fabric-loader-0.20.1.jar");
        move_file(src, &file).map_err(refuse)?;
        roots.on_exact.push((
            "fabricloader",
            FabricExactJar {
                file: text(&file).map_err(refuse)?,
                shown: UNPLACED_LOADER.to_owned(),
                kind: FabricJarKind::Unplaced,
            },
        ));
    }
    if let Some(src) = mixinextras {
        let name = src
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| refuse(format!("{}: no UTF-8 file name", src.display())))?;
        let file = dir.join(format!("builtin-{name}"));
        move_file(src, &file).map_err(refuse)?;
        roots.on_exact.push((
            "mixinextras",
            FabricExactJar {
                file: text(&file).map_err(refuse)?,
                shown: format!("{PROCESSED_MODS}/{name}"),
                kind: FabricJarKind::Placed,
            },
        ));
    }
    roots.others.insert(
        "java".to_owned(),
        FabricExactJar {
            file: String::new(),
            shown: String::new(),
            kind: FabricJarKind::JavaHome,
        },
    );
    if !client {
        let file = dir.join("builtin-minecraft-26.3-names.zip");
        write_names_zip(&file).map_err(refuse)?;
        roots.others.insert(
            "minecraft".to_owned(),
            FabricExactJar {
                file: text(&file).map_err(refuse)?,
                shown: UNPLACED_GAME.to_owned(),
                kind: FabricJarKind::NamesOnly,
            },
        );
    }
    Ok(roots)
}

/// The committed entry names, header lines (`#`) left out. No entry of the jar starts with `#`.
fn server_entries() -> impl Iterator<Item = &'static str> {
    SERVER_26_3_ENTRIES
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
}

/// A zip at `file` holding exactly the 26.3 server game jar's entries by name, in its order, each
/// empty: a directory entry (name ending in `/`) as a directory, every other as a stored file.
fn write_names_zip(file: &Path) -> Result<(), String> {
    use zip::write::SimpleFileOptions;
    let out = fs::File::create_new(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(out));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for name in server_entries() {
        if name.ends_with('/') {
            zip.add_directory(name, options)
        } else {
            zip.start_file(name, options)
        }
        .map_err(|e| format!("{}: {name}: {e}", file.display()))?;
    }
    let mut out = zip
        .finish()
        .map_err(|e| format!("{}: {e}", file.display()))?;
    std::io::Write::flush(&mut out).map_err(|e| format!("{}: {e}", file.display()))
}

/// Move `src` to `dst` (same temp file system: a rename), copying where a rename fails.
fn move_file(src: &Path, dst: &Path) -> Result<(), String> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    fs::copy(src, dst)
        .map(drop)
        .map_err(|e| format!("{} -> {}: {e}", src.display(), dst.display()))
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{}: not UTF-8", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The index is the jar's: as many entries as the header says, none repeated, the root
    /// folders the oracle listed (`/` held `META-INF`, `version.json`, `assets`, `data`, `net`,
    /// `com` and `META-INF`'s files), and `data/minecraft/` among the directory entries.
    #[test]
    fn the_committed_index_is_the_whole_name_list() {
        let names: Vec<&str> = server_entries().collect();
        assert_eq!(names.len(), 18557);
        let unique: std::collections::BTreeSet<&str> = names.iter().copied().collect();
        assert_eq!(unique.len(), names.len(), "a name is repeated");
        assert_eq!(names.iter().filter(|n| n.ends_with('/')).count(), 902);
        for name in [
            "version.json",
            "META-INF/MANIFEST.MF",
            "assets/minecraft/lang/en_us.json",
            "net/minecraft/server/Main.class",
            "data/minecraft/",
        ] {
            assert!(unique.contains(name), "{name}");
        }
        assert!(!unique.contains("fabric.mod.json"));
    }

    /// The name-only zip answers the JDK's zip file system as the real game jar does: the same
    /// paths, kinds and order in a walk from `/` ([`REAL_JAR_WALK`], printed by the same program
    /// over the real jar). Needs a JDK 25 `java` (`DECAF_JAVA_HOME`, `JAVA_HOME` or the path).
    #[test]
    fn the_names_zip_walks_as_the_real_game_jar() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("names.zip");
        write_names_zip(&zip).unwrap();
        let java = std::env::var_os("DECAF_JAVA_HOME")
            .or_else(|| std::env::var_os("JAVA_HOME"))
            .map(|home| Path::new(&home).join("bin").join("java"))
            .filter(|java| java.exists())
            .unwrap_or_else(|| "java".into());
        let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/roots/NameWalk.java");
        let out = std::process::Command::new(java)
            .arg(program)
            .arg(&zip)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), REAL_JAR_WALK);
    }

    /// The four built-ins: the loader jar and Fabric's MixinExtras copy move into the archive
    /// folder, `java` is the `java.home` kind, and only a server launch has a `minecraft` root.
    #[test]
    fn builtin_roots_by_side() {
        let selection = tempfile::tempdir().unwrap();
        let loader = selection.path().join("0-fabric-loader-0.20.1.jar");
        let extras = selection
            .path()
            .join("mixinextras-0.5.5-cd81fe35163f5828.jar");
        let archives = tempfile::tempdir().unwrap();
        for client in [false, true] {
            fs::write(&loader, b"loader").unwrap();
            fs::write(&extras, b"extras").unwrap();
            let out = archives
                .path()
                .join(if client { "client" } else { "server" });
            fs::create_dir(&out).unwrap();
            let roots = builtin_roots(Some(&loader), Some(&extras), &out, client).unwrap();
            let fabric_loader = &roots.on_exact[0];
            assert_eq!(fabric_loader.0, "fabricloader");
            assert_eq!(fabric_loader.1.kind, FabricJarKind::Unplaced);
            assert_eq!(fs::read(&fabric_loader.1.file).unwrap(), b"loader");
            let mixinextras = &roots.on_exact[1];
            assert_eq!(mixinextras.0, "mixinextras");
            assert_eq!(mixinextras.1.kind, FabricJarKind::Placed);
            assert_eq!(
                mixinextras.1.shown,
                "/horizon/game/.fabric/processedMods/mixinextras-0.5.5-cd81fe35163f5828.jar"
            );
            assert_eq!(fs::read(&mixinextras.1.file).unwrap(), b"extras");
            assert_eq!(roots.others["java"].kind, FabricJarKind::JavaHome);
            assert_eq!(roots.others.contains_key("minecraft"), !client);
            if !client {
                assert_eq!(roots.others["minecraft"].kind, FabricJarKind::NamesOnly);
                assert!(Path::new(&roots.others["minecraft"].file).is_file());
            }
            let mut exact = BTreeMap::from([
                ("fabricloader".to_owned(), FabricExactMod::fabric_loader()),
                ("mixinextras".to_owned(), FabricExactMod::mixinextras()),
            ]);
            roots.attach(&mut exact);
            assert_eq!(exact["fabricloader"].jar, Some(fabric_loader.1.clone()));
            assert_eq!(exact["mixinextras"].jar, Some(mixinextras.1.clone()));
        }
    }
}

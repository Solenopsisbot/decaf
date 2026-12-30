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
//! | `minecraft` (server) | `versions/26.3/server-26.3.jar`, the bundler's extracted game jar | [`FabricJarKind::NamesOnly`] over a zip of its entry names, or [`FabricJarKind::GameJar`] over a copy of that jar (`--fabric-server-game-jar`) |
//! | `minecraft` (client) | the client jar | [`FabricJarKind::NamesOnly`], only with `--fabric-client-version-jar` |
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
//! **Only for that game jar** (integration 1220a, the P2 review's P3-2 and the coordinator's
//! condition). The index answers for exactly one jar, the one its header names
//! ([`INDEX_GAME_JAR_SHA256`]). A launch's game is the shim surface it runs on, so the launcher
//! passes [`server_game_jar`] of the launch's facts: the pinned Fabric surface
//! (`Facts::pinned_fabric_surface`) is the one `facts/26.3-fabric-sources.json` records as
//! generated from that server jar; any other surface has no proven game jar. [`builtin_roots`]
//! attaches the names root only when that hash is the index's. Otherwise `minecraft` has no root,
//! so every root member on it is counted (`StdHost::exact_root` answers nothing).
//! `Plan::open` then withdraws the root again unless the bridge's stronger proof of the
//! pinned server (route table and shim bytes, `pinnedServerShims`) also holds. Neither step
//! guesses: a launch on any other game jar is never told 26.3's names.
//!
//! **The game jar's bytes.** A server launch may name its game jar, or the `server.jar` that
//! bundles it (`--fabric-server-game-jar`): the real launch has that jar, and its bytes are what
//! Fabric answers from. [`copy_game_jar`] takes it only when the game jar in it is the pinned one
//! by SHA-256, and only where the names root would be attached; the root is then a private copy
//! of exactly that jar, and `JarRoots` hands out the contents of its data files alone (class
//! bytes stay counted). Any other jar, and no option at all, leave the names root as it is. The
//! option changes no answer but this root's.
//!
//! **A client launch** has another game jar, and the committed index never answers for it. The
//! launcher can name that jar (`--fabric-client-version-jar`), which `ClientVersion::read` accepts
//! only when its bytes are the pinned 26.3 client's (the `client.jar` row of the same facts). Its
//! entry names, read from that verified file, make the same kind of names zip. `Plan::open` keeps
//! the root only on the pinned Fabric surface. Without that input the root stays counted.
//! In that zip the 21 `data/minecraft/worldgen/structure_set/*.json` entries hold their real bytes
//! (`ClientVersion::data`), and `JarRoots` lets `Files.readString` and `Files.newInputStream` alone
//! read them: Moog's Structure Lib and Cristel Lib read the game's structure sets so. They are
//! deflated, as in the real jar, so zipfs opens the same kind of stream over them. A read of any
//! other entry is counted.
//!
//! **Where a jar lies.** The presented install places a mod jar (`/horizon/game/mods/<file>`) and a
//! nested copy (`/horizon/game/.fabric/processedMods/<name>`); it does not place the loader jar or
//! the game jar, whose folders are the launcher's layout (the installer's `fabric-server-launch.jar`
//! puts the loader in `libraries/...`, other launchers elsewhere). Those two roots print a
//! placeholder path that no answer shows: `JarRoots` counts `Path#toUri` and `Path#getFileSystem`
//! on them.

use super::fabric::Refusal;
use horizon_native_java::{FabricExactJar, FabricExactMod, FabricJarKind};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek};
use std::path::Path;

/// The 26.3 server game jar's entry names (the file's header says how they were taken).
const SERVER_26_3_ENTRIES: &str = include_str!("../../data/server-26.3-entries.txt");

/// The 26.3 server game jar's entry names, directories with their trailing slash.
pub(super) fn server_entries() -> impl Iterator<Item = &'static str> {
    SERVER_26_3_ENTRIES
        .lines()
        .filter(|line| !line.starts_with('#'))
}

/// Whether the 26.3 server's game jar holds the class `name` (`net/minecraft/...`). Its names are
/// the launch's own only on the surface that [`server_game_jar`] knows.
pub(crate) fn server_class(name: &str) -> bool {
    static CLASSES: std::sync::LazyLock<std::collections::HashSet<&'static str>> =
        std::sync::LazyLock::new(|| {
            SERVER_26_3_ENTRIES
                .lines()
                .filter_map(|line| line.strip_suffix(".class"))
                .collect()
        });
    CLASSES.contains(name)
}

/// SHA-256 of the one game jar [`SERVER_26_3_ENTRIES`] was taken from, as the index's header
/// names it (`versions/26.3/server-26.3.jar`, the bundler's extracted 26.3 server game jar).
/// The names root is attached for this jar only ([`builtin_roots`]).
pub(crate) const INDEX_GAME_JAR_SHA256: &str =
    "a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6";

/// SHA-256 of the server game jar the pinned Fabric shim surface was generated from: the
/// `server-game.jar` row of `facts/26.3-fabric-sources.json`, the inputs `shimgen/build.py`
/// recorded for the surface whose `# decaf-shims 1` digest `Facts::pinned_fabric_surface` pins.
const PINNED_SURFACE_SERVER_GAME_JAR: &str =
    "a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6";

/// The SHA-256 of the server game jar a launch on `facts` runs, where Decaf can prove it: the
/// pinned Fabric surface's ([`PINNED_SURFACE_SERVER_GAME_JAR`]). `None` for any other surface,
/// whose game jar is unknown, so nothing keyed by a game jar's hash answers for it.
pub(crate) fn server_game_jar(facts: &crate::facts::Facts) -> Option<&'static str> {
    facts
        .pinned_fabric_surface()
        .then_some(PINNED_SURFACE_SERVER_GAME_JAR)
}

/// What `tests/roots/NameWalk.java` printed over the real 26.3 server game jar
/// (`versions/26.3/server-26.3.jar`, SHA-256
/// `a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6`) on JDK 25.0.5+8: the
/// number of paths a walk from `/` meets and the SHA-256 of their lines (path and kind).
#[cfg(test)]
const REAL_JAR_WALK: &str =
    "entries 18558 sha256 c7a35aa6a05c49adbfe75da6837d071b43ed293fa78c3b802053776c20fff2ac";

/// Where a bundled `server.jar` holds the 26.3 game jar it extracts and runs.
const BUNDLED_GAME_JAR: &str = "META-INF/versions/26.3/server-26.3.jar";

/// A bound on what is read of a game jar given by the launcher (the pinned one has 26,652,008
/// bytes).
const GAME_JAR_LIMIT: u64 = 64 << 20;

/// Copy to `out` the game jar `input` names, which is that jar itself or the `server.jar` that
/// bundles it, if its SHA-256 is `expected`. Nothing of it is kept otherwise.
fn copy_game_jar(input: &Path, out: &Path, expected: &str) -> Result<(), String> {
    let mut file = fs::File::open(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let copy = |from: &mut dyn Read| -> Result<String, String> {
        let mut to = fs::File::create_new(out).map_err(|e| format!("{}: {e}", out.display()))?;
        let mut hash = Sha256::new();
        let mut from = from.take(GAME_JAR_LIMIT + 1);
        let mut buffer = vec![0; 1 << 16];
        let mut length = 0;
        loop {
            let n = from
                .read(&mut buffer)
                .map_err(|e| format!("{}: {e}", input.display()))?;
            if n == 0 {
                break;
            }
            length += n as u64;
            hash.update(&buffer[..n]);
            std::io::Write::write_all(&mut to, &buffer[..n])
                .map_err(|e| format!("{}: {e}", out.display()))?;
        }
        if length > GAME_JAR_LIMIT {
            return Err(format!("{}: too large for a game jar", input.display()));
        }
        Ok(format!("{:x}", hash.finalize()))
    };
    let mut bundled = None;
    if let Ok(mut jar) = zip::ZipArchive::new(&mut file)
        && let Ok(mut entry) = jar.by_name(BUNDLED_GAME_JAR)
    {
        bundled = Some(copy(&mut entry));
    }
    let copied = match bundled {
        Some(copied) => copied,
        None => {
            file.seek(std::io::SeekFrom::Start(0))
                .map_err(|e| format!("{}: {e}", input.display()))?;
            copy(&mut file)
        }
    };
    let refused = match copied {
        Ok(sha256) if sha256 == expected => return Ok(()),
        Ok(sha256) => format!(
            "{}: its game jar has SHA-256 {sha256}, not the pinned {expected}",
            input.display()
        ),
        Err(why) => why,
    };
    let _ = fs::remove_file(out);
    Err(refused)
}

/// The placeholder archive paths of the two roots the presented install does not place. No
/// uncounted answer prints them (`JarRoots.permits`); they only give the zip file system a path.
const UNPLACED_LOADER: &str = "/horizon/unplaced/fabric-loader-0.20.1.jar";
const UNPLACED_GAME: &str = "/horizon/unplaced/server-26.3.jar";
const UNPLACED_CLIENT_GAME: &str = "/horizon/unplaced/26.3.jar";

/// `FabricLoaderImpl.setup`'s `processedMods` folder in the presented install (as
/// `loader::fabric`'s own constant).
const PROCESSED_MODS: &str = "/horizon/game/.fabric/processedMods";

/// Entry names with the real jar's bytes for them.
type EntryData = [(String, Vec<u8>)];

/// The built-in containers' roots for one launch.
#[derive(Debug, Default)]
pub(super) struct BuiltinRoots {
    /// `fabricloader`'s and `mixinextras`' jars, which go on their exact mods ([`Self::attach`]).
    on_exact: Vec<(&'static str, FabricExactJar)>,
    /// `java`'s and, where the game jar is proven, `minecraft`'s
    /// (`StdHost::set_fabric_builtin_roots`).
    pub(super) others: BTreeMap<String, FabricExactJar>,
    /// What became of the launcher's game jar: `None` without one, `Ok` when `minecraft`'s root
    /// is its copy, else why it is not.
    pub(super) server_jar: Option<Result<(), String>>,
}

impl BuiltinRoots {
    /// The loader's own jars that Fabric puts in the game folder.
    pub(super) fn placed(&self) -> impl Iterator<Item = &FabricExactJar> {
        self.on_exact
            .iter()
            .map(|(_, jar)| jar)
            .filter(|jar| jar.kind == FabricJarKind::Placed)
    }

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
/// A `client` launch has another game jar: its `minecraft` gets a names root only from
/// `client_game`, the verified client jar's own names and readable entries
/// (`ClientVersion::names` and `data`). A server
/// launch gets the names root only when `game_jar` ([`server_game_jar`] of its facts) is the jar
/// the index was taken from ([`INDEX_GAME_JAR_SHA256`]); for any other game jar, or an unknown
/// one, `minecraft` has no root and every root member on it is counted. `server_jar`
/// (`--fabric-server-game-jar`) replaces that names root with a copy of the pinned game jar's own
/// bytes ([`copy_game_jar`]).
pub(super) fn builtin_roots(
    loader_jar: Option<&Path>,
    mixinextras: Option<&Path>,
    dir: &Path,
    client: bool,
    game_jar: Option<&str>,
    client_game: Option<(&str, &EntryData)>,
    server_jar: Option<&Path>,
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
    let proven = !client && game_jar == Some(INDEX_GAME_JAR_SHA256);
    if let Some(input) = server_jar {
        let file = dir.join("builtin-minecraft-26.3-server.jar");
        let used = if proven {
            copy_game_jar(input, &file, INDEX_GAME_JAR_SHA256)
        } else {
            Err("this launch is not the pinned 26.3 server".to_owned())
        };
        if used.is_ok() {
            roots.others.insert(
                "minecraft".to_owned(),
                FabricExactJar {
                    file: text(&file).map_err(refuse)?,
                    shown: UNPLACED_GAME.to_owned(),
                    kind: FabricJarKind::GameJar,
                },
            );
        }
        roots.server_jar = Some(used);
    }
    let game = if client {
        client_game.map(|(names, data)| (names, data, UNPLACED_CLIENT_GAME))
    } else {
        (proven && !roots.others.contains_key("minecraft")).then_some((
            SERVER_26_3_ENTRIES,
            &[] as &EntryData,
            UNPLACED_GAME,
        ))
    };
    if let Some((names, data, shown)) = game {
        let file = dir.join("builtin-minecraft-26.3-names.zip");
        write_names_zip(&file, entries(names), data).map_err(refuse)?;
        roots.others.insert(
            "minecraft".to_owned(),
            FabricExactJar {
                file: text(&file).map_err(refuse)?,
                shown: shown.to_owned(),
                kind: FabricJarKind::NamesOnly,
            },
        );
    }
    Ok(roots)
}

/// The entry names in `text`, header lines (`#`) left out. No entry of either jar starts with `#`.
fn entries(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
}

/// A zip at `file` holding exactly the entries `names`, in that order: a directory entry (name
/// ending in `/`) as a directory, every other as a stored file. Each is empty, which `JarRoots`
/// takes as unknown bytes, but for those in `data`, which hold the bytes given there, deflated.
fn write_names_zip<'a>(
    file: &Path,
    names: impl Iterator<Item = &'a str>,
    data: &EntryData,
) -> Result<(), String> {
    use zip::write::SimpleFileOptions;
    let out = fs::File::create_new(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(out));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut filled = 0;
    for name in names {
        let known = data.iter().find(|(entry, _)| entry == name);
        if name.ends_with('/') {
            zip.add_directory(name, options)
        } else if known.is_some() {
            zip.start_file(
                name,
                options.compression_method(zip::CompressionMethod::Deflated),
            )
        } else {
            zip.start_file(name, options)
        }
        .map_err(|e| format!("{}: {name}: {e}", file.display()))?;
        if let Some((_, bytes)) = known {
            std::io::Write::write_all(&mut zip, bytes)
                .map_err(|e| format!("{}: {name}: {e}", file.display()))?;
            filled += 1;
        }
    }
    if filled != data.len() {
        return Err(format!("{}: bytes for an unlisted entry", file.display()));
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
        let names: Vec<&str> = entries(SERVER_26_3_ENTRIES).collect();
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
        write_names_zip(&zip, entries(SERVER_26_3_ENTRIES), &[]).unwrap();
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
    /// folder, `java` is the `java.home` kind, and only a server launch has a `minecraft` root
    /// without the client jar.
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
            let roots = builtin_roots(
                Some(&loader),
                Some(&extras),
                &out,
                client,
                Some(INDEX_GAME_JAR_SHA256),
                None,
                None,
            )
            .unwrap();
            let fabric_loader = &roots.on_exact[0];
            assert_eq!(fabric_loader.0, "fabricloader");
            assert_eq!(fabric_loader.1.kind, FabricJarKind::Unplaced);
            assert_eq!(fs::read(&fabric_loader.1.file).unwrap(), b"loader");
            let mixinextras = &roots.on_exact[1];
            assert_eq!(mixinextras.0, "mixinextras");
            assert_eq!(mixinextras.1.kind, FabricJarKind::Placed);
            assert_eq!(roots.placed().collect::<Vec<_>>(), [&mixinextras.1]);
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

    /// The index's header names the jar [`INDEX_GAME_JAR_SHA256`] says it was taken from, and the
    /// pinned shim surface was generated from that same jar (`facts/26.3-fabric-sources.json`).
    /// A new index or a new surface has to move these together, or the names root is never
    /// attached.
    #[test]
    fn the_index_and_the_pinned_surface_name_one_game_jar() {
        let header: Vec<&str> = SERVER_26_3_ENTRIES
            .lines()
            .take_while(|line| line.starts_with('#'))
            .collect();
        assert!(
            header
                .iter()
                .any(|line| line.contains(&format!("(SHA-256 {INDEX_GAME_JAR_SHA256})"))),
            "the index header does not name {INDEX_GAME_JAR_SHA256}"
        );
        let sources: Vec<(String, String)> =
            serde_json::from_str(include_str!("../../facts/26.3-fabric-sources.json")).unwrap();
        let game = sources
            .iter()
            .find(|(name, _)| name == "server-game.jar")
            .map(|(_, sha)| sha.as_str());
        assert_eq!(game, Some(PINNED_SURFACE_SERVER_GAME_JAR));
        assert_eq!(PINNED_SURFACE_SERVER_GAME_JAR, INDEX_GAME_JAR_SHA256);
    }

    /// Facts that are not the pinned Fabric surface have no proven game jar.
    #[test]
    fn only_the_pinned_surface_has_a_game_jar() {
        assert_eq!(server_game_jar(&crate::facts::Facts::default()), None);
    }

    /// A server launch on any other game jar, or on one Decaf cannot name, gets no `minecraft`
    /// root at all: it refuses (every root member counted) rather than answering 26.3's names.
    /// Only the index's own jar gets the names root.
    #[test]
    fn the_names_root_is_only_for_the_indexed_game_jar() {
        let other = "0000000000000000000000000000000000000000000000000000000000000000";
        let archives = tempfile::tempdir().unwrap();
        for (i, (game_jar, attached)) in [
            (Some(INDEX_GAME_JAR_SHA256), true),
            (Some(other), false),
            (None, false),
        ]
        .into_iter()
        .enumerate()
        {
            let out = archives.path().join(i.to_string());
            fs::create_dir(&out).unwrap();
            let roots = builtin_roots(None, None, &out, false, game_jar, None, None).unwrap();
            assert_eq!(
                roots.others.contains_key("minecraft"),
                attached,
                "{game_jar:?}"
            );
            assert_eq!(
                out.join("builtin-minecraft-26.3-names.zip").exists(),
                attached,
                "{game_jar:?}: the names zip is written only for the indexed jar"
            );
            assert_eq!(roots.others["java"].kind, FabricJarKind::JavaHome);
        }
        // A client launch never gets it, even naming the indexed jar.
        let out = archives.path().join("client");
        fs::create_dir(&out).unwrap();
        let game_jar = Some(INDEX_GAME_JAR_SHA256);
        let roots = builtin_roots(None, None, &out, true, game_jar, None, None).unwrap();
        assert!(!roots.others.contains_key("minecraft"));
    }

    /// A client's names root holds the verified client jar's names, in order, the bytes given for
    /// one entry, and nothing of the server index. A server launch ignores them.
    #[test]
    fn a_client_names_root_comes_from_the_client_jar() {
        let names = "version.json\nassets/\nassets/.mcassetsroot\ndata/set.json\n";
        let data = [("data/set.json".to_owned(), b"{\"a\":1}".to_vec())];
        let archives = tempfile::tempdir().unwrap();
        for client in [true, false] {
            let out = archives.path().join(client.to_string());
            fs::create_dir(&out).unwrap();
            let game = Some((names, &data[..]));
            let roots = builtin_roots(None, None, &out, client, None, game, None).unwrap();
            let Some(jar) = roots.others.get("minecraft") else {
                assert!(!client);
                continue;
            };
            assert!(client);
            assert_eq!(jar.kind, FabricJarKind::NamesOnly);
            assert_eq!(jar.shown, UNPLACED_CLIENT_GAME);
            let mut zip = zip::ZipArchive::new(fs::File::open(&jar.file).unwrap()).unwrap();
            let mut found = String::new();
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).unwrap();
                let name = entry.name().unwrap().into_owned();
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                let known = data.iter().find(|(entry, _)| *entry == name);
                assert_eq!(
                    entry.compression() == zip::CompressionMethod::Deflated,
                    known.is_some(),
                    "{name}"
                );
                assert_eq!(
                    bytes,
                    known.map_or(&[][..], |(_, bytes)| bytes.as_slice()),
                    "{name}"
                );
                found.push_str(&name);
                found.push('\n');
            }
            assert_eq!(found, names);
        }
        let file = archives.path().join("unlisted.zip");
        assert!(write_names_zip(&file, entries("version.json\n"), &data).is_err());
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zip, bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// The launcher's jar is taken only by the game jar's SHA-256: the jar itself, or the one a
    /// `server.jar` bundles. Anything else leaves no copy behind.
    #[test]
    fn a_game_jar_is_copied_only_by_its_digest() {
        let dir = tempfile::tempdir().unwrap();
        let game = zip_of(&[("data/a.json", b"{}"), ("net/A.class", b"class")]);
        let expected = format!("{:x}", Sha256::digest(&game));
        let bundle = zip_of(&[("META-INF/x", b"x"), (BUNDLED_GAME_JAR, &game)]);
        let other = zip_of(&[("data/a.json", b"{ }")]);
        for (i, (input, taken)) in [
            (game.clone(), true),
            (bundle, true),
            (other.clone(), false),
            (zip_of(&[(BUNDLED_GAME_JAR, &other)]), false),
            (b"not a zip".to_vec(), false),
        ]
        .into_iter()
        .enumerate()
        {
            let path = dir.path().join(format!("in{i}.jar"));
            let out = dir.path().join(format!("out{i}.jar"));
            fs::write(&path, input).unwrap();
            let copied = copy_game_jar(&path, &out, &expected);
            assert_eq!(copied.is_ok(), taken, "{i}: {copied:?}");
            assert_eq!(out.exists(), taken, "{i}");
            if taken {
                assert_eq!(fs::read(&out).unwrap(), game, "{i}");
            }
        }
        let missing = dir.path().join("missing.jar");
        assert!(copy_game_jar(&missing, &dir.path().join("none"), &expected).is_err());
    }

    /// A jar that is not the pinned game jar changes nothing: the names root stays, and the
    /// launch says why. Off the pinned server the jar is not even read, and there is no root.
    #[test]
    fn another_game_jar_leaves_the_names_root() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("server.jar");
        fs::write(&input, zip_of(&[("data/a.json", b"{}")])).unwrap();
        for (i, (client, game_jar, root)) in [
            (
                false,
                Some(INDEX_GAME_JAR_SHA256),
                Some(FabricJarKind::NamesOnly),
            ),
            (false, None, None),
            (true, Some(INDEX_GAME_JAR_SHA256), None),
        ]
        .into_iter()
        .enumerate()
        {
            let out = dir.path().join(i.to_string());
            fs::create_dir(&out).unwrap();
            let roots =
                builtin_roots(None, None, &out, client, game_jar, None, Some(&input)).unwrap();
            assert_eq!(
                roots.others.get("minecraft").map(|jar| jar.kind),
                root,
                "{i}"
            );
            assert!(matches!(roots.server_jar, Some(Err(_))), "{i}");
            assert!(
                !out.join("builtin-minecraft-26.3-server.jar").exists(),
                "{i}"
            );
        }
    }
}

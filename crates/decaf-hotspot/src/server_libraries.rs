//! The libraries a declared Fabric server launch has (`--fabric-server-jar`).
//!
//! In a real launch of the bundled server jar, Fabric's `BundlerProcessor` unpacks every
//! library `META-INF/libraries.list` names into `<game folder>/libraries/` and adds them to
//! Knot, the loader that also defines the mods. The list and the jars are read from the server
//! jar on the user's machine: nothing here names a library or a version.
//!
//! Each jar goes where Decaf's loaders would look for its classes: names that are parent-first
//! (`FabricClassLoader.PARENT_FIRST_PREFIXES`) on the JVM's class path, every other jar on the mod
//! loader, after the mods, in the list's order. A library's code there is rewritten and held to
//! the sandbox as a mod's own is, so it reaches nothing a mod cannot.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};

/// `FabricClassLoader.PARENT_FIRST_PREFIXES`, as internal names (a test reads the Java source).
const PARENT_FIRST: &[&str] = &[
    "java/",
    "decaf/",
    "net/minecraft/",
    "com/mojang/",
    "net/fabricmc/api/",
    "net/fabricmc/loader/",
    "net/fabricmc/fabric/",
    "com/google/gson/",
    "com/google/common/",
    "com/google/thirdparty/",
    "com/google/errorprone/",
    "org/slf4j/",
    "it/unimi/dsi/fastutil/",
    "io/netty/",
    "org/apache/",
    "org/joml/",
    "org/lwjgl/",
    "org/objectweb/asm/",
    "org/spongepowered/",
    "com/llamalad7/mixinextras/",
];

/// The SHA-256 of `sponge-mixin-0.17.5+mixin.0.8.7.jar` (`scripts/fetch_mixin.sh`'s pin), which
/// the real launch has on the launcher's class path beside Loader and ASM.
const MIXIN_SHA256: &str = "03f0065023bfc3045d71bfb99872451d9ad5a0800a5a0dac34ab8c7d5c134f5d";

/// A modular jar's descriptor, at its root. It names no class that is ever defined, the JVM does
/// not read it of a class path jar, and nearly every modular jar has one, so two holders of it
/// refuse nothing.
const MODULE_DESCRIPTOR: &str = "module-info.class";

/// The entries `McLibrary.LOGGING` names, one row per constant (Loader 0.20.1's bytecode).
/// `MinecraftGameProvider` adds the first jar holding one of a row to Knot before any mod.
const BEFORE_MODS: &[&[&str]] = &[
    &["org/apache/logging/log4j/LogManager.class"],
    &[
        "META-INF/services/org.apache.logging.log4j.spi.Provider",
        "META-INF/log4j-provider.properties",
    ],
    &["log4j2.xml"],
    &["com/mojang/util/UUIDTypeAdapter.class"],
    &["com/mojang/patchy/LegacyXMLLayout.class"],
    &["net/minecrell/terminalconsole/util/LoggerNamePatternSelector.class"],
    &["com/google/gson/TypeAdapter.class"],
    &["org/slf4j/Logger.class"],
    &["META-INF/services/org.slf4j.spi.SLF4JServiceProvider"],
];

/// Where a launch puts its libraries, as the real launch's game folder holds them.
const PRESENTED: &str = "/horizon/game/libraries";

/// No server library is near this; a jar entry that claims to be larger is refused.
const MAX_JAR: u64 = 256 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// The JVM's class path: the mod loader asks it first for these names.
    Parent,
    /// The mod loader only.
    Mods,
    /// A jar with names of both kinds.
    Both,
    /// The same jar is already on the given class path.
    Present,
}

impl Placement {
    fn name(self) -> &'static str {
        match self {
            Self::Parent => "class-path",
            Self::Mods => "mod-loader",
            Self::Both => "both",
            Self::Present => "given-class-path",
        }
    }

    fn on_class_path(self) -> bool {
        matches!(self, Self::Parent | Self::Both)
    }

    fn on_mod_loader(self) -> bool {
        matches!(self, Self::Mods | Self::Both)
    }
}

#[derive(Clone, Debug)]
pub struct Library {
    /// The list's coordinates, `group:artifact:version[:classifier]`.
    pub name: String,
    pub sha256: String,
    /// The list's path below `libraries/`.
    pub path: String,
    /// The verified jar on this machine.
    pub file: PathBuf,
    pub placement: Placement,
}

#[derive(Clone, Debug)]
pub struct ServerLibraries {
    pub server_sha256: String,
    pub game_sha256: String,
    /// The list's order, which is Knot's.
    pub libraries: Vec<Library>,
    /// The verified game jar on this machine. Nothing loads from it: its entry names say what
    /// the declared launch has.
    pub game: PathBuf,
    /// The Mixin jar `--cp` gave. Without it the launcher's names are not known.
    pub mixin: Option<PathBuf>,
}

/// (CRC-32, size) of each class in a jar or folder, by internal name.
type Classes = HashMap<String, (u32, u64)>;

struct Listed {
    sha256: String,
    name: String,
    path: String,
}

impl ServerLibraries {
    /// Read the bundled server jar, unpack its libraries under `cache` and compare them with
    /// `class_path`, the launch's `--cp`.
    pub fn read(server_jar: &Path, class_path: &str, cache: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(server_jar)
            .map_err(|e| format!("reading {}: {e}", server_jar.display()))?;
        let server_sha256 = digest(&bytes);
        let mut bundle = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| format!("{}: {e}", server_jar.display()))?;
        let listed = list(&mut bundle, "libraries")?;
        let versions = list(&mut bundle, "versions")?;
        let [game] = versions.as_slice() else {
            return Err("the server jar must list exactly one game jar".into());
        };
        if game.name != crate::loader::real::MINECRAFT {
            return Err(format!(
                "the server jar is Minecraft {}, not {}",
                game.name,
                crate::loader::real::MINECRAFT
            ));
        }

        let mut given = Vec::new();
        for entry in std::env::split_paths(class_path) {
            if !entry.as_os_str().is_empty() {
                given.push(Given::read(&entry)?);
            }
        }

        let game_jar = entry_bytes(&mut bundle, &format!("META-INF/versions/{}", game.path))?;
        verify(&game_jar, &game.sha256, &game.path)?;
        let game_file = unpack(cache, game, &game_jar)?;

        let mut libraries = Vec::with_capacity(listed.len());
        for library in listed {
            let jar = entry_bytes(&mut bundle, &format!("META-INF/libraries/{}", library.path))?;
            verify(&jar, &library.sha256, &library.path)?;
            let (own, natives) = classes(&jar, &library.path)?;
            let present = given
                .iter()
                .any(|g| g.sha256.as_deref() == Some(library.sha256.as_str()));
            // Another version of the same classes would answer for this one, where the library
            // itself is on `--cp` too.
            for given in &given {
                if given.sha256.as_deref() == Some(library.sha256.as_str()) {
                    continue;
                }
                for (name, identity) in &own {
                    if given.classes.get(name).is_some_and(|c| c != identity) {
                        return Err(format!(
                            "{} holds another {name} than the server's {}",
                            given.path.display(),
                            library.name
                        ));
                    }
                }
            }
            let parent = own.keys().filter(|name| parent_first(name)).count();
            let placement = if present {
                Placement::Present
            } else if parent == 0 {
                Placement::Mods
            } else if parent == own.len() {
                Placement::Parent
            } else {
                Placement::Both
            };
            // Code on the class path runs as the game's: its natives would run unproven.
            if placement.on_class_path() && natives {
                return Err(format!(
                    "{} has native code and classes the class path would define",
                    library.name
                ));
            }
            let file = unpack(cache, &library, &jar)?;
            libraries.push(Library {
                name: library.name,
                sha256: library.sha256,
                path: library.path,
                file,
                placement,
            });
        }
        Ok(Self {
            server_sha256,
            game_sha256: game.sha256.clone(),
            libraries,
            game: game_file,
            mixin: given
                .iter()
                .find(|g| g.sha256.as_deref() == Some(MIXIN_SHA256))
                .map(|g| g.path.clone()),
        })
    }

    /// The jars to append to the JVM's class path.
    pub fn class_path(&self) -> impl Iterator<Item = &Path> {
        self.libraries
            .iter()
            .filter(|l| l.placement.on_class_path())
            .map(|l| l.file.as_path())
    }

    /// The jars whose entries the declared launch has, whether or not Decaf holds them.
    pub fn declared(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(self.game.as_path()).chain(self.libraries.iter().map(|l| l.file.as_path()))
    }

    /// (jar, path the real launch has it at) for the mod loader, in order.
    pub fn mod_jars(&self) -> Result<Vec<(String, String)>, String> {
        self.libraries
            .iter()
            .filter(|l| l.placement.on_mod_loader())
            .map(|l| {
                let file = l.file.to_str().ok_or("non-Unicode library cache path")?;
                Ok((file.to_owned(), format!("{PRESENTED}/{}", l.path)))
            })
            .collect()
    }

    /// What a launch's answers depend on.
    pub fn key(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(&self.game_sha256);
        for l in &self.libraries {
            hash.update(format!("\n{} {} {}", l.sha256, l.path, l.placement.name()));
        }
        format!("{:x}", hash.finalize())
    }

    pub fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "server_jar_sha256": self.server_sha256,
            "game_jar_sha256": self.game_sha256,
            "libraries": self.libraries.iter().map(|l| serde_json::json!({
                "name": l.name, "sha256": l.sha256, "placement": l.placement.name(),
            })).collect::<Vec<_>>(),
        })
    }
}

/// Refuse a launch in which `class_path` (the JVM's, asked before the mod loader for parent-first
/// names) defines a class that a mod's jar holds too: real Fabric's Knot holds the mods before
/// every library but the logging ones, and before the game, so it defines the mod's copy. A file
/// that is not a class is refused the same way, where the jar is one of Knot's libraries.
///
/// `stand_in` says that a name is a shim: Decaf's answer by design for a Fabric API class. A
/// game class is not one, since the mod's copy is before the game.
pub fn refuse_shadowed_mods(
    class_path: &[PathBuf],
    mods: &[String],
    stand_in: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let mut classes: HashMap<String, &str> = HashMap::new();
    let mut files: HashMap<String, &str> = HashMap::new();
    for path in mods {
        for name in entry_names(Path::new(path))? {
            if let Some(class) = any_release(&name) {
                if parent_first(class) {
                    classes.entry(class.to_owned()).or_insert(path);
                }
            } else if !name.ends_with('/')
                && !name.starts_with("META-INF/")
                && name != MODULE_DESCRIPTOR
            {
                files.entry(name).or_insert(path);
            }
        }
    }
    let mut early = [false; BEFORE_MODS.len()];
    for jar in class_path {
        if !jar.exists() {
            continue;
        }
        let names = entry_names(jar)?;
        // The first holder of each logging entry comes before the mods in the real launch too.
        let mut before = false;
        for (row, seen) in BEFORE_MODS.iter().zip(&mut early) {
            if !*seen && row.iter().any(|entry| names.iter().any(|n| n == entry)) {
                (*seen, before) = (true, true);
            }
        }
        if before {
            continue;
        }
        for name in &names {
            let Some(class) = any_release(name) else {
                continue;
            };
            if !parent_first(class) {
                continue;
            }
            let game = class.starts_with("net/minecraft/") || class.starts_with("com/mojang/");
            if let Some(holder) = classes.get(class)
                && (game || !stand_in(class))
            {
                return Err(format!(
                    "{} and {} both hold {class}: real Fabric defines the mod's copy, Decaf \
                     the class path's",
                    holder,
                    jar.display()
                ));
            }
        }
        // Loader, ASM and Mixin are on the launcher's class path, whose code never sees a mod's
        // file. A jar with mod metadata takes its place among the mods.
        if jar.is_file()
            && !launcher_jar(jar)?
            && !names.iter().any(|n| n == "fabric.mod.json")
            && let Some((name, holder)) = names
                .iter()
                .find_map(|n| files.get(n.as_str()).map(|holder| (n, holder)))
        {
            return Err(format!(
                "{holder} and {} both hold {name}: the library would read the mod's copy in real \
                 Fabric",
                jar.display()
            ));
        }
    }
    Ok(())
}

fn launcher_jar(jar: &Path) -> Result<bool, String> {
    let bytes = std::fs::read(jar).map_err(|e| format!("{}: {e}", jar.display()))?;
    let found = digest(&bytes);
    Ok(found == MIXIN_SHA256
        || crate::loader::real::PINNED
            .iter()
            .any(|(_, pinned)| found == *pinned))
}

/// The entries of a jar, or the files below a folder of the class path.
fn entry_names(path: &Path) -> Result<Vec<String>, String> {
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    if path.is_dir() {
        let mut names = Vec::new();
        let mut folders = vec![path.to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).map_err(|e| at(&e))? {
                let file = entry.map_err(|e| at(&e))?.path();
                if file.is_dir() {
                    folders.push(file);
                } else if let Some(name) = file.strip_prefix(path).ok().and_then(Path::to_str) {
                    names.push(name.to_owned());
                }
            }
        }
        return Ok(names);
    }
    let file = std::fs::File::open(path).map_err(|e| at(&e))?;
    let jar = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| at(&e))?;
    jar.file_names()
        .map(|name| name.map(|n| n.into_owned()).map_err(|e| at(&e)))
        .collect()
}

/// The internal name an entry defines on some Java release: a multi-release copy's too.
fn any_release(entry: &str) -> Option<&str> {
    let entry = entry
        .strip_prefix("META-INF/versions/")
        .and_then(|rest| rest.split_once('/'))
        .map_or(entry, |(_, rest)| rest);
    class_name(entry)
}

/// Where unpacked libraries are kept: they are inputs of the launch, on this machine only.
pub fn cache_dir() -> Result<PathBuf, String> {
    let root = std::env::var_os("DECAF_CACHE_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/decaf/hotspot")))
        .ok_or("neither DECAF_CACHE_DIR nor HOME names a place for the server's libraries")?;
    Ok(root.join("server-libraries"))
}

fn parent_first(name: &str) -> bool {
    PARENT_FIRST.iter().any(|prefix| name.starts_with(prefix))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn verify(bytes: &[u8], sha256: &str, what: &str) -> Result<(), String> {
    let found = digest(bytes);
    if found == sha256 {
        Ok(())
    } else {
        Err(format!("{what}: SHA-256 {found}, the list says {sha256}"))
    }
}

fn entry_bytes<R: Read + std::io::Seek>(
    jar: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<Vec<u8>, String> {
    let entry = jar
        .by_name(name)
        .map_err(|e| format!("the server jar's {name}: {e}"))?;
    let mut bytes = Vec::new();
    entry
        .take(MAX_JAR + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("the server jar's {name}: {e}"))?;
    if bytes.len() as u64 > MAX_JAR {
        return Err(format!("the server jar's {name} is too large"));
    }
    Ok(bytes)
}

/// `META-INF/<kind>.list`: `sha256 \t name \t path` per line.
fn list<R: Read + std::io::Seek>(
    bundle: &mut zip::ZipArchive<R>,
    kind: &str,
) -> Result<Vec<Listed>, String> {
    let name = format!("META-INF/{kind}.list");
    let text = String::from_utf8(entry_bytes(bundle, &name)?)
        .map_err(|_| format!("the server jar's {name} is not text"))?;
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let mut fields = line.split('\t');
            let (Some(sha256), Some(coords), Some(path), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return Err(format!("the server jar's {name}: {line:?}"));
            };
            let plain = Path::new(path)
                .components()
                .all(|c| matches!(c, Component::Normal(_)));
            if sha256.len() != 64
                || !sha256.bytes().all(|b| b.is_ascii_hexdigit())
                || !plain
                || !path.ends_with(".jar")
                || path.contains('\\')
            {
                return Err(format!("the server jar's {name}: {line:?}"));
            }
            Ok(Listed {
                sha256: sha256.to_ascii_lowercase(),
                name: coords.to_owned(),
                path: path.to_owned(),
            })
        })
        .collect()
}

/// The classes a jar gives its loader, and whether it carries native code.
fn classes(jar: &[u8], what: &str) -> Result<(Classes, bool), String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(jar)).map_err(|e| format!("{what}: {e}"))?;
    let mut classes = Classes::new();
    let mut natives = false;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(|e| format!("{what}: {e}"))?;
        let name = entry.name().map_err(|e| format!("{what}: {e}"))?;
        natives |= [".so", ".dll", ".dylib", ".jnilib", ".a"]
            .iter()
            .any(|suffix| name.ends_with(suffix));
        if let Some(class) = class_name(&name) {
            classes.insert(class.to_owned(), (entry.crc32(), entry.size()));
        }
    }
    Ok((classes, natives))
}

/// The internal name a jar entry defines. `META-INF` holds resources and other releases'
/// versions of classes the jar also has at the top.
fn class_name(entry: &str) -> Option<&str> {
    let name = entry.strip_suffix(".class")?;
    (!name.starts_with("META-INF/")
        && name.rsplit('/').next() != Some("module-info")
        && !name.is_empty())
    .then_some(name)
}

struct Given {
    path: PathBuf,
    /// None for a folder.
    sha256: Option<String>,
    classes: Classes,
}

impl Given {
    fn read(path: &Path) -> Result<Self, String> {
        let at = |e: std::io::Error| format!("--cp entry {}: {e}", path.display());
        let mut given = Self {
            path: path.to_owned(),
            sha256: None,
            classes: Classes::new(),
        };
        if path.is_dir() {
            let mut folders = vec![path.to_owned()];
            while let Some(folder) = folders.pop() {
                for entry in std::fs::read_dir(&folder).map_err(at)? {
                    let file = entry.map_err(at)?.path();
                    if file.is_dir() {
                        folders.push(file);
                        continue;
                    }
                    let relative = file.strip_prefix(path).ok().and_then(Path::to_str);
                    if let Some(name) = relative.and_then(class_name) {
                        // Never equal to a jar's own: a folder's copy is another copy.
                        given.classes.insert(name.to_owned(), (0, u64::MAX));
                    }
                }
            }
        } else if path.exists() {
            let bytes = std::fs::read(path).map_err(at)?;
            given.classes = classes(&bytes, &path.display().to_string())?.0;
            given.sha256 = Some(digest(&bytes));
        }
        Ok(given)
    }
}

/// The jar as a file under `cache`, named by its digest. A file there with other bytes is
/// replaced.
fn unpack(cache: &Path, library: &Listed, jar: &[u8]) -> Result<PathBuf, String> {
    let folder = cache.join(&library.sha256);
    let file = folder.join(
        Path::new(&library.path)
            .file_name()
            .ok_or("a library path without a name")?,
    );
    let at = |e: std::io::Error| format!("unpacking {} to {}: {e}", library.name, file.display());
    std::fs::create_dir_all(&folder).map_err(at)?;
    if std::fs::read(&file).is_ok_and(|found| digest(&found) == library.sha256) {
        return std::path::absolute(&file).map_err(at);
    }
    let mut staged = tempfile::NamedTempFile::new_in(&folder).map_err(at)?;
    staged.write_all(jar).map_err(at)?;
    staged.persist(&file).map_err(|e| at(e.error))?;
    std::path::absolute(&file).map_err(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// A bundled server jar: `libraries` as (path, jar), and a game jar.
    fn bundle(dir: &Path, libraries: &[(&str, Vec<u8>)], game: &[u8]) -> PathBuf {
        let mut list = String::new();
        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        for (path, bytes) in libraries {
            list += &format!("{}\ttest:{path}:1\t{path}\n", digest(bytes));
            entries.push((format!("META-INF/libraries/{path}"), bytes.clone()));
        }
        entries.push(("META-INF/libraries.list".into(), list.into_bytes()));
        entries.push((
            "META-INF/versions.list".into(),
            format!("{}\t26.3\tg/game.jar\n", digest(game)).into_bytes(),
        ));
        entries.push(("META-INF/versions/g/game.jar".into(), game.to_vec()));
        let entries: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .collect();
        let file = dir.join("server.jar");
        std::fs::write(&file, jar(&entries)).unwrap();
        file
    }

    fn placements(read: &ServerLibraries) -> Vec<Placement> {
        read.libraries.iter().map(|l| l.placement).collect()
    }

    #[test]
    fn each_library_goes_where_its_names_are_looked_up() {
        let dir = tempfile::tempdir().unwrap();
        let own = jar(&[("third/party/A.class", b"a"), ("META-INF/x.class", b"x")]);
        let shared = jar(&[("io/netty/B.class", b"b"), ("module-info.class", b"m")]);
        let both = jar(&[("org/apache/C.class", b"c"), ("third/other/D.class", b"d")]);
        let native = jar(&[("META-INF/native/libn.so", b"\x7fELF")]);
        let given = dir.path().join("given.jar");
        let same = jar(&[("com/mojang/E.class", b"e")]);
        std::fs::write(&given, &same).unwrap();
        let server = bundle(
            dir.path(),
            &[
                ("a/own.jar", own.clone()),
                ("a/shared.jar", shared),
                ("a/both.jar", both),
                ("a/native.jar", native),
                ("a/same.jar", same),
            ],
            &jar(&[("net/minecraft/G.class", b"g")]),
        );
        let cache = dir.path().join("cache");
        let read = ServerLibraries::read(&server, given.to_str().unwrap(), &cache).unwrap();
        use Placement::*;
        assert_eq!(placements(&read), [Mods, Parent, Both, Mods, Present]);
        assert_eq!(read.class_path().count(), 2);
        let mods = read.mod_jars().unwrap();
        assert_eq!(
            mods.iter()
                .map(|(_, shown)| shown.as_str())
                .collect::<Vec<_>>(),
            [
                "/horizon/game/libraries/a/own.jar",
                "/horizon/game/libraries/a/both.jar",
                "/horizon/game/libraries/a/native.jar",
            ]
        );
        assert_eq!(std::fs::read(&mods[0].0).unwrap(), own);
        // Every jar the real launch has names what it has, the one already given too.
        assert_eq!(read.declared().count(), 6);

        // A damaged copy in the cache is written again, not used.
        std::fs::write(&mods[0].0, b"damaged").unwrap();
        ServerLibraries::read(&server, given.to_str().unwrap(), &cache).unwrap();
        assert_eq!(std::fs::read(&mods[0].0).unwrap(), own);
    }

    #[test]
    fn another_version_and_natives_beside_shared_classes_refuse_the_launch() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let game = jar(&[]);
        let server = bundle(
            dir.path(),
            &[("a/own.jar", jar(&[("third/party/A.class", b"a")]))],
            &game,
        );
        let other = dir.path().join("other.jar");
        std::fs::write(&other, jar(&[("third/party/A.class", b"older")])).unwrap();
        let error = ServerLibraries::read(&server, other.to_str().unwrap(), &cache).unwrap_err();
        assert!(error.contains("another third/party/A"), "{error}");

        let folder = dir.path().join("classes");
        std::fs::create_dir_all(folder.join("third/party")).unwrap();
        std::fs::write(folder.join("third/party/A.class"), b"a").unwrap();
        assert!(ServerLibraries::read(&server, folder.to_str().unwrap(), &cache).is_err());

        let server = bundle(
            dir.path(),
            &[(
                "a/both.jar",
                jar(&[("io/netty/B.class", b"b"), ("native/libn.so", b"\x7fELF")]),
            )],
            &game,
        );
        let error = ServerLibraries::read(&server, "", &cache).unwrap_err();
        assert!(error.contains("native code"), "{error}");
    }

    fn put(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let file = dir.join(name);
        std::fs::write(&file, jar(entries)).unwrap();
        file
    }

    fn shadowed(class_path: &[&PathBuf], mods: &[&PathBuf]) -> Result<(), String> {
        let class_path: Vec<PathBuf> = class_path.iter().map(|p| (*p).clone()).collect();
        let mods: Vec<String> = mods
            .iter()
            .map(|p| p.to_str().unwrap().to_owned())
            .collect();
        refuse_shadowed_mods(&class_path, &mods, |name| {
            name.starts_with("net/fabricmc/fabric/") || name.starts_with("net/minecraft/")
        })
    }

    #[test]
    fn a_mods_class_that_the_class_path_would_define_refuses_the_launch() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        let library = put(at, "library.jar", &[("io/netty/A.class", b"l")]);
        let game = put(at, "game.jar", &[("net/minecraft/G.class", b"g")]);
        let shim = put(at, "shim.jar", &[("net/fabricmc/fabric/S.class", b"s")]);
        for (held, path) in [
            ("io/netty/A.class", &library),
            // Another release's copy is the class that release defines.
            ("META-INF/versions/21/io/netty/A.class", &library),
            // The real launch has the mods before the game: a shim of the name is no answer.
            ("net/minecraft/G.class", &game),
        ] {
            let own = put(at, "mod.jar", &[(held, b"m")]);
            let error = shadowed(&[path], &[&own]).unwrap_err();
            assert!(error.contains("both hold"), "{held}: {error}");
        }
        // A Fabric API stand-in is Decaf's answer by design, and a name that is not parent-first
        // is looked for among the mods first.
        let own = put(at, "mod.jar", &[("net/fabricmc/fabric/S.class", b"m")]);
        assert_eq!(shadowed(&[&shim], &[&own]), Ok(()));
        let library = put(at, "third.jar", &[("third/party/A.class", b"l")]);
        let own = put(at, "mod.jar", &[("third/party/A.class", b"m")]);
        assert_eq!(shadowed(&[&library], &[&own]), Ok(()));
    }

    #[test]
    fn the_first_logging_jar_is_before_the_mods() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        // `McLibrary.SLF4J_API` is the first jar with `org/slf4j/Logger.class`.
        let entries: [(&str, &[u8]); 2] = [
            ("org/slf4j/Logger.class", b"l"),
            ("org/slf4j/Extra.class", b"l"),
        ];
        let logging = put(at, "slf4j.jar", &entries);
        let second = put(at, "again.jar", &entries);
        let own = put(at, "mod.jar", &[("org/slf4j/Extra.class", b"m")]);
        assert_eq!(shadowed(&[&logging], &[&own]), Ok(()));
        let error = shadowed(&[&logging, &second], &[&own]).unwrap_err();
        assert!(error.contains("again.jar"), "{error}");
    }

    #[test]
    fn a_resource_a_library_and_a_mod_both_hold_refuses_the_launch() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        let library = put(
            at,
            "library.jar",
            &[
                ("data.txt", b"l"),
                ("META-INF/MANIFEST.MF", b"l"),
                ("module-info.class", b"l"),
            ],
        );
        let own = put(at, "mod.jar", &[("data.txt", b"m")]);
        let error = shadowed(&[&library], &[&own]).unwrap_err();
        assert!(error.contains("would read the mod's copy"), "{error}");
        // `META-INF` and a module descriptor are in many jars, and a jar with mod metadata is one
        // of the mods.
        let manifest = put(
            at,
            "manifest.jar",
            &[("META-INF/MANIFEST.MF", b"m"), ("module-info.class", b"m")],
        );
        assert_eq!(shadowed(&[&library], &[&manifest]), Ok(()));
        let as_mod = put(
            at,
            "as-mod.jar",
            &[("data.txt", b"l"), ("fabric.mod.json", b"{}")],
        );
        assert_eq!(shadowed(&[&as_mod], &[&own]), Ok(()));
    }

    #[test]
    fn a_server_jar_of_another_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let game = jar(&[]);
        let file = put(
            dir.path(),
            "server.jar",
            &[
                ("META-INF/libraries.list", b""),
                (
                    "META-INF/versions.list",
                    format!("{}\t26.2\tg/game.jar\n", digest(&game)).as_bytes(),
                ),
                ("META-INF/versions/g/game.jar", &game),
            ],
        );
        let error = ServerLibraries::read(&file, "", &dir.path().join("cache")).unwrap_err();
        assert!(error.contains("Minecraft 26.2, not 26.3"), "{error}");
    }

    #[test]
    fn a_library_on_the_class_path_is_still_compared_with_the_rest_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let library = jar(&[("third/party/A.class", b"a")]);
        let server = bundle(dir.path(), &[("a/own.jar", library.clone())], &jar(&[]));
        let same = dir.path().join("same.jar");
        std::fs::write(&same, &library).unwrap();
        let other = put(
            dir.path(),
            "other.jar",
            &[("third/party/A.class", b"older")],
        );
        let class_path = std::env::join_paths([&same, &other]).unwrap();
        let error = ServerLibraries::read(
            &server,
            class_path.to_str().unwrap(),
            &dir.path().join("cache"),
        )
        .unwrap_err();
        assert!(error.contains("another third/party/A"), "{error}");
    }

    #[test]
    fn a_list_that_does_not_describe_its_jar_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let library = jar(&[("third/party/A.class", b"a")]);
        for (line, why) in [
            (
                format!("{}\tt:a:1\ta/own.jar\n", "0".repeat(64)),
                "the list says",
            ),
            (
                format!("{}\tt:a:1\t../own.jar\n", digest(&library)),
                "libraries.list",
            ),
            (format!("{}\tt:a:1\n", digest(&library)), "libraries.list"),
        ] {
            let game = jar(&[]);
            let file = dir.path().join("server.jar");
            std::fs::write(
                &file,
                jar(&[
                    ("META-INF/libraries.list", line.as_bytes()),
                    ("META-INF/libraries/a/own.jar", &library),
                    (
                        "META-INF/versions.list",
                        format!("{}\t26.3\tg/game.jar\n", digest(&game)).as_bytes(),
                    ),
                    ("META-INF/versions/g/game.jar", &game),
                ]),
            )
            .unwrap();
            let error = ServerLibraries::read(&file, "", &cache).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn the_parent_first_names_are_the_mod_loaders() {
        let java = include_str!("../java/decaf/rt/fabric/FabricClassLoader.java");
        let list = java
            .split_once("PARENT_FIRST_PREFIXES = {")
            .and_then(|(_, rest)| rest.split_once("};"))
            .expect("the list")
            .0;
        let there: Vec<String> = list
            .lines()
            .map(|line| line.split("//").next().unwrap_or_default())
            .flat_map(|line| line.split('"').skip(1).step_by(2))
            .map(|prefix| prefix.replace('.', "/"))
            .collect();
        assert_eq!(there, PARENT_FIRST);
    }
}

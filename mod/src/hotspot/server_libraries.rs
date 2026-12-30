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
        if game.name != crate::hotspot::loader::real::MINECRAFT {
            return Err(format!(
                "the server jar is Minecraft {}, not {}",
                game.name,
                crate::hotspot::loader::real::MINECRAFT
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
        || crate::hotspot::loader::real::PINNED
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

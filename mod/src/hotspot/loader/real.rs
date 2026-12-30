//! The real Fabric Loader 0.20.1 selects a Fabric launch's mods (docs/hotspot/fabric.md, "The
//! real resolver"). Decaf does not model Fabric's resolver any more: `decaf.rt.fabric.RealResolver`
//! runs the loader's own `ModDiscoverer` and `ModResolver.resolve` over exactly the launch's jars
//! and the builtins (`minecraft 26.3`, `java`, `fabricloader 0.20.1` and its nested MixinExtras),
//! and [`Selection`] is its answer: the launch jars it selects, the nested jars it selects
//! (extracted by Fabric's own `copyToDir`), or Fabric's own refusal message. `loader::fabric`
//! launches exactly that set.
//!
//! **Pinned.** The loader and the ASM jars its constructor links come from
//! `DECAF_FABRIC_RESOLVER_CP` (a path list, the loader first; `scripts/fetch_loader.sh` fetches
//! them). Every entry must have one of the SHA-256s in [`PINNED`], and the first must be the
//! loader's. Each is read into memory once, hashed there, and written to the selection's private
//! folder (mode 0700), and `RealResolver` opens only those copies, so the bytes it runs are the
//! bytes that were checked: a jar swapped on disk after the check is never loaded (review
//! round 3, B3). They are never on the JVM's class path: `RealResolver` opens them in its own
//! class loader (parent: the platform loader), so the real `net.fabricmc.loader.impl.*` never
//! meets Decaf's shims of the same names, and nothing of it is reachable from a mod.
//!
//! **Two transports, one program.** A launch with a JVM (`decaf-hotspot run`, the embedder) calls
//! `RealResolver.resolve` in that JVM ([`select_in_vm`]), before the mod class loader exists. One
//! without a JVM yet (the unit tests, `DECAF_RESOLVE_ONLY`) runs the same class as its own `java`
//! process ([`select_in_process`]).

use super::fabric::Refusal;
use jni::JNIEnv;
use jni::objects::{JObject, JString, JValue};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The class path variable: the loader jar, then the ASM jars.
pub const CLASS_PATH: &str = "DECAF_FABRIC_RESOLVER_CP";

/// The SHA-256 of `fabric-loader-0.20.1.jar` (maven.fabricmc.net), the loader the 26.3 server
/// runs and every oracle in this crate was checked against.
pub const LOADER_SHA256: &str = "d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad";

/// Every jar the resolver's class path may hold: the loader, then ASM 9.10.1 as
/// `scripts/fetch_mixin.sh` pins it (the 26.3 server's own `libraries/`).
pub const PINNED: &[(&str, &str)] = &[
    ("fabric-loader-0.20.1.jar", LOADER_SHA256),
    (
        "asm-9.10.1.jar",
        "ed825d10ab1399c8c0cb669e688cf0c8c82629b4c8399b58352b68e92ca10fcb",
    ),
    (
        "asm-analysis-9.10.1.jar",
        "dede75a21306b65974ecd8f87114ff6970f09fb794157a4ca09ab25c888c2bfc",
    ),
    (
        "asm-commons-9.10.1.jar",
        "6d0abefb7cbf972ea16edb37ec14835372505063a45f976ab7ea889ed9497895",
    ),
    (
        "asm-tree-9.10.1.jar",
        "3dfb0d5b6a106cd40b5b250e39935fbf2f927f4477546a5369a3ac609cf0506b",
    ),
    (
        "asm-util-9.10.1.jar",
        "1bb99d091fba2597dc6d51193e9bbcf0d8447e7ed96bd8f0198b18152f09655c",
    ),
];

/// The game version the builtin `minecraft` mod has, as `RealResolver` gives it. A launch that
/// names another game version is refused (`embed::select_fabric`): the selection would be
/// for a game it does not run.
pub const MINECRAFT: &str = "26.3";
/// The Java version the builtin `java` mod must have: the JVM the 26.3 server runs on, and the
/// one `RealResolver`'s `minecraft` depends on (`>=25`, as `MinecraftGameProvider` derives it
/// from the game's class file version 69).
const JAVA: &str = "25";
/// The one dependency of the real 26.3 server's builtin `minecraft`, as `RealResolver` reports
/// it (`kind target ranges`).
const MINECRAFT_DEPENDS: &str = "depends java >=25";
/// The loader version the pinned jar is.
const FABRIC_LOADER: &str = "0.20.1";

/// One nested jar the real loader selected.
#[derive(Debug, Clone)]
pub struct Nested {
    /// Fabric's own extracted copy (`ModCandidateImpl.copyToDir`), under the selection's folder.
    pub file: PathBuf,
    pub id: String,
    pub version: String,
    /// The chain of jar entries it came from, through its first selected parent by id.
    pub origin: String,
    /// The ids of its selected parents, sorted: Fabric's own `getParentMods()` after
    /// `ModResolver.resolve` took every candidate it left out of it. A `ModContainerImpl`'s
    /// `NESTED` origin names the first of these, so hotspot-modmeta answers that origin only when
    /// there is exactly one (`loader::fabric::nested_origin`).
    pub parents: Vec<String>,
    /// Its `ModCandidateImpl.getLocalPath()`: the jar entry its parents nest it under, the
    /// second half of a `NESTED` origin.
    pub entry: String,
    /// Whether [`Self::entry`] is the same in every run. Discovery keeps one candidate per
    /// nested jar's bytes across its scanning threads, so the entry is the name of whichever
    /// parent scanned it first, and resolution never changes it. `RealResolver.entryCertain`
    /// says it is certain only when every parent discovery found nests those bytes under that
    /// one name (review round 4).
    pub entry_certain: bool,
}

/// The real loader's selected set for one launch.
#[derive(Debug)]
pub struct Selection {
    /// The launch jars it selected, as `(index into the launch's jars, id, version)`, in launch
    /// order. A launch jar that is not here does not load on this side, or Fabric left it out.
    pub roots: Vec<(usize, String, String)>,
    /// The nested jars it selected, in Fabric's order (by id).
    pub nested: Vec<Nested>,
    /// The builtins it selected, `(id, version)`: Decaf's host supplies these. `parse` has
    /// checked them; kept for reports and the tests.
    #[allow(dead_code)]
    pub builtins: Vec<(String, String)>,
    /// The pinned loader's child id lists, including empty lists. The values preserve
    /// candidate order and duplicates. An absent row cannot answer getContainedMods.
    pub children: BTreeMap<String, Vec<String>>,
    /// Each selected candidate's `ModContainerImpl.parentModId`: the first of its
    /// `getParentMods()` in discovery order, or `None` for a mod nested in none.
    /// [`Nested::parents`] is sorted and cannot say which is first. An absent row cannot
    /// answer getContainingMod.
    pub containing: BTreeMap<String, Option<String>>,
    /// Both raw and sanitized arrays were verified empty by the pinned server provider.
    pub empty_server_arguments: bool,
    /// wave-1220 P2: the private copy of the pinned loader jar the resolver ran (its class path's
    /// first entry, whose SHA-256 [`verified`] checked), under the selection's folder. The
    /// builtin `fabricloader` container's one root is a zip file system over this jar's bytes.
    /// `None` where the folder holds no class path (the parser's unit tests).
    pub loader_jar: Option<PathBuf>,
    /// wave-1220 P2: the loader's nested MixinExtras as Fabric's own `ModCandidateImpl.copyToDir`
    /// extracted it (`builtin-file mixinextras FILE`), under the selection's folder: the file name
    /// is the one 0.20.1 gives it in `<gameDir>/.fabric/processedMods`.
    pub mixinextras_file: Option<PathBuf>,
    /// Holds the extracted nested jars until the selection is dropped (the plan copies them).
    _folder: tempfile::TempDir,
}

#[cfg(test)]
impl Selection {
    /// The set of a launch with no mods.
    pub(crate) fn empty() -> Self {
        Self {
            roots: Vec::new(),
            nested: Vec::new(),
            builtins: Vec::new(),
            children: BTreeMap::new(),
            containing: BTreeMap::new(),
            empty_server_arguments: false,
            loader_jar: None,
            mixinextras_file: None,
            _folder: tempfile::tempdir().unwrap(),
        }
    }
}

/// [`CLASS_PATH`]'s value, unchecked: for a caller that hands it to [`select_in_vm`], which
/// checks each jar once as it makes its private copy (review round 4, NB4: no second read).
pub fn class_path_value() -> Result<String, String> {
    std::env::var(CLASS_PATH).map_err(|_| {
        format!(
            "{CLASS_PATH} is not set: Decaf launches only the mod set the real Fabric Loader \
             {FABRIC_LOADER} selects, and needs its pinned jar (scripts/fetch_loader.sh)"
        )
    })
}

/// Each entry of the class path `value` (a path list, `std::env::split_paths`) with its bytes,
/// read once and hashed in memory, if every one is pinned and the loader is first.
fn verified(value: &str) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let entries: Vec<PathBuf> = std::env::split_paths(value)
        .filter(|e| !e.as_os_str().is_empty())
        .collect();
    if entries.is_empty() {
        return Err(format!("{CLASS_PATH} is empty"));
    }
    let mut jars = Vec::new();
    for (i, entry) in entries.into_iter().enumerate() {
        let shown = entry.display().to_string();
        let bytes = std::fs::read(&entry).map_err(|e| format!("{CLASS_PATH}: {shown}: {e}"))?;
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let pinned = PINNED.iter().find(|(_, sha)| *sha == hex);
        match (i, pinned) {
            (0, Some((_, sha))) if *sha == LOADER_SHA256 => {}
            (0, _) => {
                return Err(format!(
                    "{CLASS_PATH}: the first entry {shown} is not the pinned \
                     fabric-loader-{FABRIC_LOADER}.jar (SHA-256 {hex})"
                ));
            }
            (_, Some(_)) => {}
            (_, None) => {
                return Err(format!(
                    "{CLASS_PATH}: {shown} is not a pinned jar (SHA-256 {hex})"
                ));
            }
        }
        jars.push((entry, bytes));
    }
    Ok(jars)
}

/// The pinned jars of `value`, as private copies under `folder`: the bytes [`verified`] hashed,
/// written to files only this process's user can reach, and their class path. `RealResolver`
/// opens these, never the caller's paths. On unix the modes are set at creation, whatever the
/// umask (review round 4): the folder ([`folder`]) and `resolver-cp/` are 0700, each copy is
/// 0600 and created new, so nothing already at that name is written through.
fn private_class_path(value: &str, folder: &Path) -> Result<String, String> {
    use std::io::Write;
    let dir = folder.join("resolver-cp");
    let mut dirs = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dirs, 0o700);
    dirs.create(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut copies = Vec::new();
    for (i, (entry, bytes)) in verified(value)?.into_iter().enumerate() {
        let name = entry
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "entry.jar".to_owned());
        let copy = dir.join(format!("{i}-{name}"));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
            .open(&copy)
            .and_then(|mut file| file.write_all(&bytes))
            .map_err(|e| format!("{}: {e}", copy.display()))?;
        copies.push(copy);
    }
    let joined = std::env::join_paths(&copies).map_err(|e| format!("{CLASS_PATH}: {e}"))?;
    Ok(joined.to_string_lossy().into_owned())
}

/// The selection's private folder: the resolver class path's copies, Fabric's extracted nested
/// jars and the answer's files. On unix it is created 0700 (`mkdir` with that mode, so no
/// umask widens it and no other user can reach anything under it).
fn folder() -> Result<tempfile::TempDir, Refusal> {
    let mut builder = tempfile::Builder::new();
    // Not `decaf-fabric-`: that prefix is the plan's archive folder, whose appearance the
    // changed-jar tests read as "resolve is done".
    builder.prefix("decaf-select-");
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    builder
        .tempdir()
        .map_err(|e| Refusal::at("resolve", format!("the resolver's folder: {e}")))
}

fn absolute(jars: &[String]) -> Result<Vec<String>, Refusal> {
    jars.iter()
        .map(|jar| {
            std::path::absolute(jar)
                .map(|p| p.to_string_lossy().into_owned())
                .map_err(|e| Refusal::at("load", format!("{jar}: {e}")))
        })
        .collect()
}

/// Run the real selection in this attached JVM. `decaf.rt.fabric.RealResolver` must be on its
/// class path (it is part of Decaf's runtime classes); call it before the mod class loader exists.
///
/// `class_path` is the resolver's class path ([`CLASS_PATH`]'s form); it is checked against the
/// pins here.
pub fn select_in_vm(
    env: &mut JNIEnv,
    class_path: &str,
    jars: &[String],
    side: &str,
) -> Result<Selection, Refusal> {
    let jars = absolute(jars)?;
    let folder = folder()?;
    let cp =
        private_class_path(class_path, folder.path()).map_err(|e| Refusal::at("resolve", e))?;
    let text = (|| -> Result<String, String> {
        let jcp = env.new_string(&cp).map_err(|e| e.to_string())?;
        let jjars = crate::hotspot::jstrings(env, &jars)?;
        let jside = env.new_string(side).map_err(|e| e.to_string())?;
        let jout = env
            .new_string(folder.path().to_string_lossy())
            .map_err(|e| e.to_string())?;
        let answer = env.call_static_method(
            "decaf/rt/fabric/RealResolver",
            "resolve",
            "(Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[
                JValue::Object(&jcp),
                JValue::Object(&jjars),
                JValue::Object(&jside),
                JValue::Object(&jout),
            ],
        );
        let answer = match answer {
            Ok(value) => value.l().map_err(|e| e.to_string())?,
            Err(_) => return Err(crate::hotspot::java_error(env)),
        };
        let answer = JString::from(answer);
        let text: String = env.get_string(&answer).map_err(|e| e.to_string())?.into();
        let _ = env.delete_local_ref(JObject::from(answer));
        Ok(text)
    })()
    .map_err(|e| Refusal::at("resolve", format!("the real Fabric resolver failed: {e}")))?;
    parse(&text, jars.len(), folder)
}

/// How [`select_in_process`] starts `RealResolver`.
pub enum Program<'a> {
    /// `java -cp CP decaf.rt.fabric.RealResolver`: Decaf's compiled runtime classes.
    ClassPath(&'a str),
    /// `java FILE`: the source file, compiled by the launcher (the unit tests).
    #[cfg_attr(not(test), allow(dead_code))]
    Source(&'a Path),
}

/// Run the real selection in its own `java` process, for a launch with no JVM yet. Same
/// program, same answer as [`select_in_vm`]: the same JVM (`DECAF_JAVA_HOME`, then `JAVA_HOME`,
/// as `vm.rs` chooses it, else `java` on the path), and no JVM options from the caller's
/// environment (`fabric.*` properties are cleared inside `RealResolver` in both transports).
pub fn select_in_process(
    program: Program<'_>,
    jars: &[String],
    side: &str,
) -> Result<Selection, Refusal> {
    select_in_process_with(program, &[], jars, side)
}

/// The variables a resolver process never inherits: each adds JVM options (`-D`, agents) the
/// in-process resolver's JVM would not have, so the two transports could answer differently.
const DROPPED_JAVA_ENV: &[&str] = &["JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS"];

/// The `java` a resolver process runs: the JVM `vm.rs` starts for a launch (`DECAF_JAVA_HOME`,
/// then `JAVA_HOME`), else `java` on the path.
fn java_binary(
    decaf_java_home: Option<std::ffi::OsString>,
    java_home: Option<std::ffi::OsString>,
) -> PathBuf {
    decaf_java_home
        .filter(|home| !home.is_empty())
        .or_else(|| java_home.filter(|home| !home.is_empty()))
        .map(|home| PathBuf::from(home).join("bin").join("java"))
        .filter(|java| java.exists())
        .unwrap_or_else(|| PathBuf::from("java"))
}

/// [`select_in_process`] with `jvm_args` before the program (the tests' only use: to show a
/// `-D` option cannot change the answer).
fn select_in_process_with(
    program: Program<'_>,
    jvm_args: &[&str],
    jars: &[String],
    side: &str,
) -> Result<Selection, Refusal> {
    let value = class_path_value().map_err(|e| Refusal::at("resolve", e))?;
    let jars = absolute(jars)?;
    let folder = folder()?;
    let cp = private_class_path(&value, folder.path()).map_err(|e| Refusal::at("resolve", e))?;
    let java = java_binary(
        std::env::var_os("DECAF_JAVA_HOME"),
        std::env::var_os("JAVA_HOME"),
    );
    let mut command = std::process::Command::new(java);
    command.args(jvm_args);
    for name in DROPPED_JAVA_ENV {
        command.env_remove(name);
    }
    match program {
        Program::ClassPath(classes) => {
            command.args(["-cp", classes, "decaf.rt.fabric.RealResolver"])
        }
        Program::Source(file) => command.arg(file),
    };
    let output = command
        .arg(&cp)
        .arg(side)
        .arg(folder.path())
        .args(&jars)
        .output()
        .map_err(|e| {
            Refusal::at(
                "resolve",
                format!("the real Fabric resolver did not start: {e}"),
            )
        })?;
    if !output.status.success() {
        return Err(Refusal::at(
            "resolve",
            format!(
                "the real Fabric resolver failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|e| Refusal::at("resolve", format!("the real Fabric resolver's answer: {e}")))?;
    parse(&text, jars.len(), folder)
}

/// One field of `RealResolver`'s answer, unescaped: it writes `\\`, `\t`, `\n` and `\r` for a
/// backslash, tab, line feed and carriage return, so no field can split a line or a field.
/// `None` for any other escape, which `RealResolver` never writes.
fn unescape(field: &str) -> Option<String> {
    let mut out = String::with_capacity(field.len());
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next()? {
            '\\' => '\\',
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            _ => return None,
        });
    }
    Some(out)
}

/// Read `RealResolver`'s answer (its class comment has the format). `error` is Fabric's refusal,
/// verbatim; `decaf` a set Fabric selected that Decaf cannot run (another `fabricloader`); `fail`
/// the resolver failing for a reason that is not Fabric's refusal (Decaf's own proxies, an
/// I/O error, memory). A builtin other than the ones Decaf's host supplies at the versions it
/// supplies them refuses: Decaf would run a different set. Lines end at `\n` only, and every
/// field is unescaped ([`unescape`]).
fn parse(text: &str, launch: usize, folder: tempfile::TempDir) -> Result<Selection, Refusal> {
    let (status, rest) = text.split_once('\n').unwrap_or((text, ""));
    match status {
        "ok" => {}
        "error" => {
            return Err(Refusal::at(
                "resolve",
                format!(
                    "Fabric Loader {FABRIC_LOADER} refuses the mod set: {}",
                    rest.trim_end()
                ),
            ));
        }
        "decaf" => {
            return Err(Refusal::at(
                "resolve",
                format!(
                    "Decaf cannot run the set Fabric selected: {}",
                    rest.trim_end()
                ),
            ));
        }
        "fail" => {
            return Err(Refusal::at(
                "resolve",
                format!("the real Fabric resolver failed: {}", rest.trim_end()),
            ));
        }
        other => {
            return Err(Refusal::at(
                "resolve",
                format!("the real Fabric resolver answered {other:?}"),
            ));
        }
    }
    let bad = |line: &str| {
        Refusal::at(
            "resolve",
            format!("the real Fabric resolver's answer has a line Decaf cannot read: {line:?}"),
        )
    };
    let (mut roots, mut nested, mut builtins) = (Vec::new(), Vec::new(), Vec::new());
    let mut children = BTreeMap::new();
    let mut containing = BTreeMap::new();
    let mut minecraft_dependencies = Vec::new();
    let mut empty_server_arguments = false;
    let mut mixinextras_file = None;
    for line in rest.split('\n').filter(|line| !line.is_empty()) {
        let fields = line
            .split('\t')
            .map(unescape)
            .collect::<Option<Vec<String>>>()
            .ok_or_else(|| bad(line))?;
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        match fields.as_slice() {
            ["server-arguments", "0", "0"] if !empty_server_arguments => {
                empty_server_arguments = true;
            }
            ["children", id, ids @ ..] => {
                if id.is_empty()
                    || ids.iter().any(|child| child.is_empty())
                    || children
                        .insert(id.to_string(), ids.iter().map(|s| s.to_string()).collect())
                        .is_some()
                {
                    return Err(bad(line));
                }
            }
            ["parent", id, parent @ ..] => {
                let parent = match parent {
                    [] => None,
                    [parent] if !parent.is_empty() => Some(parent.to_string()),
                    _ => return Err(bad(line)),
                };
                if id.is_empty() || containing.insert(id.to_string(), parent).is_some() {
                    return Err(bad(line));
                }
            }
            ["builtin", id, version] => builtins.push((id.to_string(), version.to_string())),
            // wave-1220 P2: the loader's nested MixinExtras, extracted by Fabric's own
            // `copyToDir`. It is the only builtin with a parent, so the only one extracted.
            ["builtin-file", "mixinextras", file] if mixinextras_file.is_none() => {
                let file = PathBuf::from(file);
                if !file.starts_with(folder.path()) {
                    return Err(bad(line));
                }
                mixinextras_file = Some(file);
            }
            ["dependency", "minecraft", kind, target, ranges] => {
                minecraft_dependencies.push(format!("{kind} {target} {ranges}"));
            }
            // Another builtin's own dependencies (MixinExtras on `fabricloader`): Fabric has
            // checked them, and they come from the pinned loader jar.
            ["dependency", _, _, _, _] => {}
            ["root", index, id, version] => {
                let index: usize = index.parse().map_err(|_| bad(line))?;
                if index >= launch {
                    return Err(bad(line));
                }
                roots.push((index, id.to_string(), version.to_string()));
            }
            ["nested", file, id, version, origin, parents, entry, certain] => {
                let entry_certain = match *certain {
                    "entry" => true,
                    "raced" => false,
                    _ => return Err(bad(line)),
                };
                let file = PathBuf::from(file);
                if !file.starts_with(folder.path()) {
                    return Err(bad(line));
                }
                nested.push(Nested {
                    file,
                    id: id.to_string(),
                    version: version.to_string(),
                    origin: origin.to_string(),
                    parents: parents
                        .split(',')
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    entry: entry.to_string(),
                    entry_certain,
                });
            }
            _ => return Err(bad(line)),
        }
    }
    for (row, id) in children
        .keys()
        .map(|id| ("children", id))
        .chain(containing.keys().map(|id| ("parent", id)))
    {
        if !roots.iter().any(|(_, root, _)| root == id)
            && !nested.iter().any(|nested| &nested.id == id)
            && !builtins.iter().any(|(builtin, _)| builtin == id)
        {
            return Err(bad(&format!("{row} of unselected candidate {id}")));
        }
    }
    for (id, version) in &builtins {
        let expected = match id.as_str() {
            "minecraft" => MINECRAFT,
            "fabricloader" => FABRIC_LOADER,
            "mixinextras" => crate::hotspot::mixin::MIXINEXTRAS_VERSION,
            // The JVM the resolver ran on, which is the JVM Decaf runs the game on (the same
            // JVM in-process; the same `DECAF_JAVA_HOME`/`JAVA_HOME` as a process).
            "java" => JAVA,
            _ => {
                return Err(Refusal::at(
                    "resolve",
                    format!(
                        "Fabric selected {id} {version} from the loader itself; Decaf's host \
                         supplies only minecraft, java, fabricloader and its MixinExtras"
                    ),
                ));
            }
        };
        if expected != version {
            return Err(Refusal::at(
                "resolve",
                format!(
                    "Fabric selected the builtin {id} {version}; Decaf's host supplies {expected}"
                ),
            ));
        }
    }
    // The host serves all four whatever the set: the game, the JVM, its own `FabricLoader`, and
    // MixinExtras 0.5.5 on the parent class path. Fabric's own MixinExtras is a nested mod of
    // the loader, so Fabric can leave it out: a `breaks` on it, or another provider of
    // `mixinextras` or its alias that Fabric chose instead (a root `mixinextras` 0.9.0 does).
    // Decaf would still serve 0.5.5 to that set, so it refuses.
    for id in ["minecraft", "java", "fabricloader", "mixinextras"] {
        if !builtins.iter().any(|(builtin, _)| builtin == id) {
            return Err(Refusal::at(
                "resolve",
                format!(
                    "Fabric selected the set without its builtin {id}, which Decaf's host \
                     always supplies"
                ),
            ));
        }
    }
    // The builtin `minecraft` must be the real server's: `MinecraftGameProvider` gives it one
    // dependency, `java >=25` (26.3's class file version 69, minus 44). A resolver that built
    // it otherwise would answer for a different game.
    if minecraft_dependencies != [MINECRAFT_DEPENDS] {
        return Err(Refusal::at(
            "resolve",
            format!(
                "the real Fabric resolver's builtin minecraft has the dependencies \
                 {minecraft_dependencies:?}, not the 26.3 server's [{MINECRAFT_DEPENDS:?}]"
            ),
        ));
    }
    roots.sort_by_key(|(index, _, _)| *index);
    roots.dedup_by_key(|(index, _, _)| *index);
    // `private_class_path` names its copies `<index>-<file name>` in `resolver-cp`, and checked
    // that index 0 is the pinned loader.
    let loader_jar = std::fs::read_dir(folder.path().join("resolver-cp"))
        .ok()
        .and_then(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("0-"))
                })
        });
    Ok(Selection {
        roots,
        nested,
        builtins,
        empty_server_arguments,
        children,
        containing,
        loader_jar,
        mixinextras_file,
        _folder: folder,
    })
}

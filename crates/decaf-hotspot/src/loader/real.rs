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
        let jjars = crate::jstrings(env, &jars)?;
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
            Err(_) => return Err(crate::java_error(env)),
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
            "mixinextras" => crate::mixin::MIXINEXTRAS_VERSION,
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The pinned class path from [`CLASS_PATH`](super::CLASS_PATH), each entry checked against [`PINNED`](super::PINNED). The tests'
    /// way in; a launch hands [`class_path_value`](super::class_path_value) to [`select_in_vm`](super::select_in_vm), which checks it once.
    pub(crate) fn class_path() -> Result<String, String> {
        checked(&class_path_value()?)
    }

    /// `value` as a resolver class path, if every entry is pinned and the loader is first.
    pub(crate) fn checked(value: &str) -> Result<String, String> {
        let entries = verified(value)?;
        let joined = std::env::join_paths(entries.iter().map(|(path, _)| path))
            .map_err(|e| format!("{CLASS_PATH}: {e}"))?;
        Ok(joined.to_string_lossy().into_owned())
    }

    /// The unit tests' transport: the resolver's source, run by `java` in its own process.
    pub(crate) fn select(jars: &[String], side: &str) -> Result<Selection, Refusal> {
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt/fabric/RealResolver.java");
        select_in_process(Program::Source(&source), jars, side)
    }

    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    /// A jar holding only `metadata` as its `fabric.mod.json`, written under `dir`.
    fn mod_jar(dir: &Path, name: &str, metadata: &str) -> String {
        use std::io::Write;
        let path = dir.join(format!("{name}.jar"));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(metadata.as_bytes()).unwrap();
        zip.finish().unwrap();
        path.to_string_lossy().into_owned()
    }

    /// The well-formed answer every `parse` test builds on: the four builtins as the real
    /// server has them, then `lines`.
    fn answer(lines: &str) -> String {
        format!(
            "ok\nbuiltin\tfabricloader\t0.20.1\nbuiltin\tjava\t25\nbuiltin\tminecraft\t26.3\n\
             dependency\tminecraft\tdepends\tjava\t>=25\nbuiltin\tmixinextras\t0.5.5\n\
             dependency\tmixinextras\tdepends\tfabricloader\t>=0.14.25\n{lines}"
        )
    }

    #[test]
    fn only_a_single_pair_of_verified_empty_server_views_enables_arguments() {
        let check = |line: &str| parse(&answer(line), 0, folder());
        assert!(!check("").unwrap().empty_server_arguments);
        let views = "server-arguments\t0\t0\n";
        assert!(check(views).unwrap().empty_server_arguments);
        for bad in [
            "server-arguments\t0",
            "server-arguments\t0\t1",
            "server-arguments\t2\t0",
            "server-arguments\t0\t0\t0",
            &views.repeat(2),
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn resolver_child_lists_distinguish_missing_empty_and_ordered_rows() {
        let selection = parse(
            &answer("children\tfabricloader\tz\ta\tz\nchildren\tjava\n"),
            0,
            folder(),
        )
        .unwrap();
        assert_eq!(selection.children["fabricloader"], ["z", "a", "z"]);
        assert!(selection.children["java"].is_empty());
        assert!(!selection.children.contains_key("minecraft"));
        for bad in [
            "children\tjava\nchildren\tjava\n",
            "children\tunknown\tjava\n",
            "children\tjava\t\n",
        ] {
            assert!(parse(&answer(bad), 0, folder()).is_err());
        }
    }

    #[test]
    fn resolver_parent_rows_distinguish_missing_root_and_nested() {
        let selection = parse(
            &answer("parent\tjava\nparent\tmixinextras\tfabricloader\n"),
            0,
            folder(),
        )
        .unwrap();
        assert_eq!(selection.containing["java"], None);
        assert_eq!(
            selection.containing["mixinextras"].as_deref(),
            Some("fabricloader")
        );
        assert!(!selection.containing.contains_key("minecraft"));
        for bad in [
            "parent\tjava\nparent\tjava\n",
            "parent\tjava\nparent\tjava\tfabricloader\n",
            "parent\tunknown\n",
            "parent\tjava\t\n",
            "parent\tjava\tfabricloader\tminecraft\n",
            "parent\t\tfabricloader\n",
            "parent\n",
        ] {
            assert!(parse(&answer(bad), 0, folder()).is_err(), "{bad}");
        }
    }

    /// Review round 3, B4: every field is escaped, so a carriage return in a version and a
    /// tab or line feed in a path or entry name read back whole, and lines end at `\n` only.
    #[test]
    fn escaped_fields_read_back_whole() {
        let dir = folder();
        let file = dir.path().join("nested/0/a.jar");
        let file_field = file.to_string_lossy().replace('\\', "\\\\");
        let selection = parse(
            &answer(&format!(
                "root\t0\tcrmod\t1.0\\r\n\
                 nested\t{file_field}\tinner\t2\t/x\\ty.jar!/META-INF/jars/a\\nb.jar\tcrmod\tMETA-INF/jars/a\\nb.jar\tentry\n"
            )),
            1,
            dir,
        )
        .unwrap();
        assert_eq!(
            selection.roots,
            [(0, "crmod".to_owned(), "1.0\r".to_owned())]
        );
        assert_eq!(
            selection.nested[0].origin,
            "/x\ty.jar!/META-INF/jars/a\nb.jar"
        );
        assert_eq!(selection.nested[0].entry, "META-INF/jars/a\nb.jar");
        assert!(selection.nested[0].entry_certain);
        // The certainty field is `entry` or `raced`, and nothing else; it is not optional.
        for (tail, certain) in [("\traced", Some(false)), ("\tmaybe", None), ("", None)] {
            let dir = folder();
            let file = dir.path().join("nested/0/a.jar");
            let text = answer(&format!(
                "nested\t{}\tinner\t2\to\tcrmod\tMETA-INF/jars/a.jar{tail}\n",
                file.to_string_lossy().replace('\\', "\\\\")
            ));
            let parsed = parse(&text, 1, dir);
            assert_eq!(
                parsed.as_ref().ok().map(|s| s.nested[0].entry_certain),
                certain,
                "{text}"
            );
        }
        // An escape `RealResolver` never writes.
        assert_eq!(
            parse(&answer("root\t0\taa\t1\\x\n"), 1, folder())
                .unwrap_err()
                .stage,
            "resolve"
        );
    }

    /// Review round 3, non-blocking 1: a failure that is not Fabric's refusal is never
    /// reported as one.
    #[test]
    fn a_resolver_failure_is_not_fabrics_refusal() {
        let refusal = parse(
            "fail\njava.lang.UnsupportedOperationException: Decaf's Fabric resolver does not answer x",
            1,
            folder(),
        )
        .unwrap_err();
        assert_eq!(refusal.stage, "resolve");
        assert!(
            refusal
                .reason
                .starts_with("the real Fabric resolver failed: "),
            "{}",
            refusal.reason
        );
        assert!(!refusal.reason.contains("refuses"));
    }

    /// Review round 3, B2: the builtins are the real 26.3 server's, on Java 25. Another `java`,
    /// or a `minecraft` without the `java >=25` dependency `MinecraftGameProvider` gives it,
    /// refuses.
    #[test]
    fn the_builtins_are_the_real_servers() {
        assert!(parse(&answer("root\t0\taa\t1\n"), 1, folder()).is_ok());
        let java27 = answer("root\t0\taa\t1\n").replace("java\t25", "java\t27");
        assert!(
            parse(&java27, 1, folder())
                .unwrap_err()
                .reason
                .contains("builtin java 27; Decaf's host supplies 25")
        );
        let no_dependency =
            answer("root\t0\taa\t1\n").replace("dependency\tminecraft\tdepends\tjava\t>=25\n", "");
        assert!(
            parse(&no_dependency, 1, folder())
                .unwrap_err()
                .reason
                .contains("builtin minecraft has the dependencies")
        );
        // The real loader's own answer, through `RealResolver`.
        let dir = folder();
        let jar = mod_jar(
            dir.path(),
            "aa",
            r#"{"schemaVersion":1,"id":"aa","version":"1"}"#,
        );
        let selection = select(std::slice::from_ref(&jar), "SERVER").unwrap();
        assert!(selection.empty_server_arguments);
        assert!(!select(&[jar], "CLIENT").unwrap().empty_server_arguments);
        assert!(
            selection
                .builtins
                .contains(&("minecraft".to_owned(), MINECRAFT.to_owned()))
        );
        // wave-1220 P2: the built-in roots' files. Fabric's own `copyToDir` names the loader's
        // MixinExtras as the real server's `processedMods` held it
        // (`hj-scratch/w1220-p2/builtin-roots-oracle.out`), and the loader jar is the checked copy.
        let extras = selection
            .mixinextras_file
            .as_ref()
            .expect("Fabric's MixinExtras copy");
        assert_eq!(
            extras.file_name().unwrap(),
            "mixinextras-0.5.5-cd81fe35163f5828.jar"
        );
        assert!(extras.is_file());
        let loader = selection
            .loader_jar
            .as_ref()
            .expect("the private loader copy");
        let pinned = class_path().unwrap();
        let pinned_loader = std::env::split_paths(&pinned).next().unwrap();
        assert_eq!(
            std::fs::read(loader).unwrap(),
            std::fs::read(pinned_loader).unwrap()
        );
    }

    /// Review round 3, B2: no `fabric.*` system property reaches the loader. With
    /// `fabric.debug.disableModIds=breaker` the real loader would drop `breaker` and run
    /// `victim`; the 26.3 server sets none, so Fabric refuses the pair.
    #[test]
    fn fabric_system_properties_do_not_reach_the_loader() {
        let dir = folder();
        let victim = mod_jar(
            dir.path(),
            "victim",
            r#"{"schemaVersion":1,"id":"victim","version":"1"}"#,
        );
        let breaker = mod_jar(
            dir.path(),
            "breaker",
            r#"{"schemaVersion":1,"id":"breaker","version":"1","breaks":{"victim":"*"}}"#,
        );
        // Fabric would also read the game as `minecraft 99.0` and select this one.
        let future = mod_jar(
            dir.path(),
            "future",
            r#"{"schemaVersion":1,"id":"future","version":"1","depends":{"minecraft":">=99"}}"#,
        );
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt/fabric/RealResolver.java");
        for (property, jars) in [
            (
                "-Dfabric.debug.disableModIds=breaker",
                vec![victim, breaker],
            ),
            ("-Dfabric.debug.replaceVersion=minecraft:99.0", vec![future]),
        ] {
            let refusal =
                select_in_process_with(Program::Source(&source), &[property], &jars, "SERVER")
                    .unwrap_err();
            assert!(
                refusal
                    .reason
                    .starts_with("Fabric Loader 0.20.1 refuses the mod set"),
                "{property}: {}",
                refusal.reason
            );
        }
    }

    /// Review round 3, B2: a resolver process runs the JVM a launch runs, `DECAF_JAVA_HOME`
    /// first, and inherits no JVM options from the environment.
    #[test]
    fn a_resolver_process_runs_the_launchs_jvm() {
        let dir = folder();
        let decaf = dir.path().join("decaf");
        let plain = dir.path().join("plain");
        for home in [&decaf, &plain] {
            std::fs::create_dir_all(home.join("bin")).unwrap();
            std::fs::write(home.join("bin/java"), b"").unwrap();
        }
        let java = |decaf: Option<&Path>, plain: Option<&Path>| {
            java_binary(
                decaf.map(|p| p.as_os_str().to_owned()),
                plain.map(|p| p.as_os_str().to_owned()),
            )
        };
        assert_eq!(java(Some(&decaf), Some(&plain)), decaf.join("bin/java"));
        assert_eq!(java(None, Some(&plain)), plain.join("bin/java"));
        assert_eq!(java(None, None), PathBuf::from("java"));
        for name in ["JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS"] {
            assert!(DROPPED_JAVA_ENV.contains(&name), "{name}");
        }
    }

    /// Review round 3, B3: the resolver runs private copies of the bytes that were hashed. Once
    /// `private_class_path` has copied the pinned jars, replacing them on disk changes nothing
    /// the resolver opens.
    #[test]
    fn the_resolver_opens_the_bytes_that_were_checked() {
        let pinned = class_path().expect("the pinned Fabric resolver (DECAF_FABRIC_RESOLVER_CP)");
        let staged = folder();
        let mut originals = Vec::new();
        for (i, entry) in std::env::split_paths(&pinned).enumerate() {
            let copy = staged.path().join(format!("{i}.jar"));
            std::fs::copy(&entry, &copy).unwrap();
            originals.push(copy);
        }
        let value = std::env::join_paths(&originals).unwrap();
        let selection = folder();
        let private = private_class_path(value.to_str().unwrap(), selection.path()).unwrap();
        for original in &originals {
            std::fs::write(original, b"replaced after the check").unwrap();
        }
        for entry in std::env::split_paths(&private) {
            assert!(entry.starts_with(selection.path()), "{}", entry.display());
        }
        assert_eq!(checked(&private).unwrap(), private);
        assert!(checked(value.to_str().unwrap()).is_err());
    }

    /// Review round 4 (B3 permissions, NB1): through the real call path
    /// (`select_in_process_with`), the program is handed only private copies under the
    /// selection's folder, and the folder, `resolver-cp/` and each copy are private even under
    /// a umask of 0. A spy stands in for `RealResolver`: it answers `error` with the class path
    /// and folder it was given and their POSIX modes, read while they exist.
    #[test]
    #[cfg(unix)]
    fn the_resolver_is_handed_private_copies_whatever_the_umask() {
        let pinned = class_path().expect("the pinned Fabric resolver (DECAF_FABRIC_RESOLVER_CP)");
        let dir = folder();
        let spy = dir.path().join("Spy.java");
        std::fs::write(
            &spy,
            r#"import java.nio.file.*;
import java.nio.file.attribute.PosixFilePermissions;
public class Spy {
    static String mode(Path p) throws Exception {
        if (!Files.exists(p, LinkOption.NOFOLLOW_LINKS)) return "missing";
        return PosixFilePermissions.toString(Files.getPosixFilePermissions(p, LinkOption.NOFOLLOW_LINKS));
    }
    public static void main(String[] a) throws Exception {
        // A blank first line: the refusal prefixes it ("... refuses the mod set: ").
        StringBuilder o = new StringBuilder("error\n\n");
        Path out = Path.of(a[2]);
        o.append("folder ").append(mode(out)).append(' ').append(out).append('\n');
        Path cp = out.resolve("resolver-cp");
        o.append("resolver-cp ").append(mode(cp)).append(' ').append(cp).append('\n');
        for (String e : a[0].split(java.io.File.pathSeparator)) {
            o.append("copy ").append(mode(Path.of(e))).append(' ').append(e).append('\n');
        }
        System.out.print(o);
    }
} // Spy: never a bare `}` at column 0 here, where tools/vendor_hotspot.py ends a test module
"#,
        )
        .unwrap();
        // Only where `libc` is a dependency; elsewhere the default umask (usually 022) would
        // already make the old code's modes wider than these.
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        let old = unsafe { libc::umask(0) };
        let answer = select_in_process_with(Program::Source(&spy), &[], &[], "SERVER");
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        unsafe {
            libc::umask(old);
        }
        let reason = answer.expect_err("the spy answers `error`").reason;
        let rows: Vec<(&str, &str, &str)> = reason
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, ' ');
                let kind = parts.next()?;
                ["folder", "resolver-cp", "copy"]
                    .contains(&kind)
                    .then(|| (kind, parts.next().unwrap(), parts.next().unwrap()))
            })
            .collect();
        let folder = rows.iter().find(|r| r.0 == "folder").expect(&reason).2;
        assert!(folder.contains("decaf-select-"), "{reason}");
        let originals: Vec<PathBuf> = std::env::split_paths(&pinned).collect();
        let copies: Vec<_> = rows.iter().filter(|r| r.0 == "copy").collect();
        assert_eq!(copies.len(), originals.len(), "{reason}");
        // Where the program was pointed first (NB1), then the modes.
        for (_, _, path) in &copies {
            assert!(
                !originals.iter().any(|o| o == Path::new(path)),
                "{path} is the caller's own jar: {reason}"
            );
            assert!(Path::new(path).starts_with(folder), "{path}: {reason}");
        }
        for (kind, mode, path) in &rows {
            let expected = if *kind == "copy" {
                "rw-------"
            } else {
                "rwx------"
            };
            assert_eq!(*mode, expected, "{kind} {path}: {reason}");
        }
    }

    #[test]
    fn an_error_answer_is_fabrics_refusal_verbatim() {
        let refusal = parse(
            "error\nSome of your mods are incompatible\n\t - x",
            1,
            folder(),
        )
        .unwrap_err();
        assert_eq!(refusal.stage, "resolve");
        assert!(
            refusal
                .reason
                .ends_with("refuses the mod set: Some of your mods are incompatible\n\t - x")
        );
    }

    #[test]
    fn a_builtin_decaf_does_not_supply_refuses() {
        for text in [
            "ok\nbuiltin\tfabricloader\t0.19.5\n",
            "ok\nbuiltin\tminecraft\t26.2\n",
            "ok\nbuiltin\tmixinextras\t0.5.4\n",
            "ok\nbuiltin\tother\t1\n",
        ] {
            assert_eq!(
                parse(text, 1, folder()).unwrap_err().stage,
                "resolve",
                "{text}"
            );
        }
        let ok = parse(
            "ok\nroot\t0\taa\t1\nbuiltin\tfabricloader\t0.20.1\nbuiltin\tjava\t25\nbuiltin\tminecraft\t26.3\ndependency\tminecraft\tdepends\tjava\t>=25\nbuiltin\tmixinextras\t0.5.5\n",
            1,
            folder(),
        )
        .unwrap();
        assert_eq!(ok.roots, vec![(0, "aa".to_owned(), "1".to_owned())]);
        assert_eq!(ok.builtins.len(), 4);
        let without_mixinextras = parse(
            "ok\nroot\t0\taa\t1\nbuiltin\tfabricloader\t0.20.1\nbuiltin\tjava\t25\nbuiltin\tminecraft\t26.3\n",
            1,
            folder(),
        )
        .unwrap_err();
        assert!(
            without_mixinextras
                .reason
                .contains("without its builtin mixinextras")
        );
    }

    #[test]
    fn a_line_out_of_shape_refuses() {
        for text in [
            "maybe\n",
            "ok\nroot\t1\taa\t1\n",
            "ok\nroot\tx\taa\t1\n",
            // A copy outside the selection's folder.
            "ok\nnested\t/elsewhere/x.jar\tid\t1\to\tp\tMETA-INF/jars/x.jar\tentry\n",
            // No entry field.
            "ok\nnested\t/elsewhere/x.jar\tid\t1\to\tp\n",
            // wave-1220 P2: a built-in copy outside the folder, or of a built-in with no parent.
            "ok\nbuiltin-file\tmixinextras\t/elsewhere/x.jar\n",
            "ok\nbuiltin-file\tjava\t/elsewhere/x.jar\n",
            "ok\nsomething\n",
        ] {
            assert_eq!(
                parse(text, 1, folder()).unwrap_err().stage,
                "resolve",
                "{text}"
            );
        }
    }

    #[test]
    fn an_unpinned_class_path_refuses() {
        let dir = folder();
        let fake = dir.path().join("fabric-loader-0.20.1.jar");
        std::fs::write(&fake, b"not the loader").unwrap();
        let fake = fake.to_string_lossy().into_owned();
        assert!(checked(&fake).unwrap_err().contains("is not the pinned"));
        assert!(checked("").unwrap_err().contains("is empty"));
        // The pinned loader, then a jar that is not pinned. Every unit test that selects needs
        // the pinned class path; this one fails without it too, rather than skip.
        let pinned = class_path().expect("the pinned Fabric resolver (DECAF_FABRIC_RESOLVER_CP)");
        let entries: Vec<PathBuf> = std::env::split_paths(&pinned).collect();
        let with_fake = std::env::join_paths([entries[0].clone(), PathBuf::from(&fake)]).unwrap();
        assert!(
            checked(with_fake.to_str().unwrap())
                .unwrap_err()
                .contains("is not a pinned jar")
        );
        // ASM alone is pinned but is not the loader.
        let asm = entries.get(1).expect("ASM after the loader");
        assert!(
            checked(asm.to_str().unwrap())
                .unwrap_err()
                .contains("is not the pinned")
        );
    }

    /// M2 regression: `EntryCertainChecker` caches per-parent entry-hash sets. When a parent jar
    /// declares two `jars` entries with identical bytes (same SHA-256), `entryCertain` must mark
    /// the extracted child uncertain (`certain == false`), while two distinct nested entries in
    /// the same parent stay certain (`certain == true`, exercising the cached parent map).
    #[test]
    fn entry_certain_checker_caches_parent_and_marks_duplicate_hash_entries_raced() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let dir = folder();
        let make_jar = |meta: &str, extra: &[(&str, &[u8])]| -> Vec<u8> {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let opts = SimpleFileOptions::default();
            zip.start_file("fabric.mod.json", opts).unwrap();
            zip.write_all(meta.as_bytes()).unwrap();
            for (name, data) in extra {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap().into_inner()
        };

        // 1) Parent with two byte-identical declared nested jars -> child must be `raced` (!certain).
        let child_bytes = make_jar(
            r#"{"schemaVersion":1,"id":"dupchild","version":"1.0.0"}"#,
            &[],
        );
        let dup_parent = dir.path().join("dup-parent.jar");
        std::fs::write(
            &dup_parent,
            make_jar(
                r#"{"schemaVersion":1,"id":"dupparent","version":"1.0.0","jars":[{"file":"META-INF/jars/a.jar"},{"file":"META-INF/jars/b.jar"}]}"#,
                &[
                    ("META-INF/jars/a.jar", &child_bytes),
                    ("META-INF/jars/b.jar", &child_bytes),
                ],
            ),
        )
        .unwrap();
        let dup_sel = select(&[dup_parent.to_string_lossy().into_owned()], "SERVER").unwrap();
        let dup_child = dup_sel
            .nested
            .iter()
            .find(|n| n.id == "dupchild")
            .expect("dupchild selected");
        assert!(
            !dup_child.entry_certain,
            "duplicate-hash nested entries in same parent must be marked raced (!entry_certain)"
        );

        // 2) Parent with two distinct nested jars -> both certain (second hits parent scan cache).
        let child1 = make_jar(r#"{"schemaVersion":1,"id":"c1","version":"1.0.0"}"#, &[]);
        let child2 = make_jar(r#"{"schemaVersion":1,"id":"c2","version":"1.0.0"}"#, &[]);
        let ok_parent = dir.path().join("ok-parent.jar");
        std::fs::write(
            &ok_parent,
            make_jar(
                r#"{"schemaVersion":1,"id":"okparent","version":"1.0.0","jars":[{"file":"META-INF/jars/c1.jar"},{"file":"META-INF/jars/c2.jar"}]}"#,
                &[
                    ("META-INF/jars/c1.jar", &child1),
                    ("META-INF/jars/c2.jar", &child2),
                ],
            ),
        )
        .unwrap();
        let ok_sel = select(&[ok_parent.to_string_lossy().into_owned()], "SERVER").unwrap();
        assert_eq!(ok_sel.nested.len(), 2);
        assert!(
            ok_sel.nested.iter().all(|n| n.entry_certain),
            "distinct nested jars in same parent must stay certain: {:?}",
            ok_sel
                .nested
                .iter()
                .map(|n| (&n.id, n.entry_certain))
                .collect::<Vec<_>>()
        );
    }
}

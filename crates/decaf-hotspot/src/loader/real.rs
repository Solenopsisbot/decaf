//! The real Fabric Loader 0.20.1 selects a Fabric launch's mods (docs/hotspot/fabric.md, "The
//! real resolver"). Decaf does not model Fabric's resolver any more: `decaf.rt.fabric.RealResolver`
//! runs the loader's own `ModDiscoverer` and `ModResolver.resolve` over exactly the launch's jars
//! and the builtins (`minecraft 26.3`, `java`, `fabricloader 0.20.1` and its nested MixinExtras),
//! and [`Selection`] is its answer: the launch jars it selects, the nested jars it selects
//! (extracted by Fabric's own `copyToDir`), or Fabric's own refusal message. `loader::fabric`
//! launches exactly that set.
//!
//! **Pinned.** The loader and the ASM jars its constructor links come from
//! `DECAF_FABRIC_RESOLVER_CP` (`:`-separated, the loader first; `scripts/fetch_loader.sh` fetches
//! them). Every entry must have one of the SHA-256s in [`PINNED`], and the first must be the
//! loader's. They are never on the JVM's class path: `RealResolver` opens them in its own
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

/// The game version the builtin `minecraft` mod has, as `RealResolver` gives it.
const MINECRAFT: &str = "26.3";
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
    /// Holds the extracted nested jars until the selection is dropped (the plan copies them).
    _folder: tempfile::TempDir,
}

/// The pinned class path from [`CLASS_PATH`], each entry checked against [`PINNED`].
pub fn class_path() -> Result<String, String> {
    let value = std::env::var(CLASS_PATH).map_err(|_| {
        format!(
            "{CLASS_PATH} is not set: Decaf launches only the mod set the real Fabric Loader \
             {FABRIC_LOADER} selects, and needs its pinned jar (scripts/fetch_loader.sh)"
        )
    })?;
    checked(&value)
}

/// `value` as a resolver class path, if every entry is pinned and the loader is first.
pub fn checked(value: &str) -> Result<String, String> {
    let entries: Vec<&str> = value.split(':').filter(|e| !e.is_empty()).collect();
    for (i, entry) in entries.iter().enumerate() {
        let file = std::fs::File::open(entry).map_err(|e| format!("{CLASS_PATH}: {entry}: {e}"))?;
        let digest =
            crate::file_digest::hash(file).map_err(|e| format!("{CLASS_PATH}: {entry}: {e}"))?;
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let pinned = PINNED.iter().find(|(_, sha)| *sha == hex);
        match (i, pinned) {
            (0, Some((_, sha))) if *sha == LOADER_SHA256 => {}
            (0, _) => {
                return Err(format!(
                    "{CLASS_PATH}: the first entry {entry} is not the pinned \
                     fabric-loader-{FABRIC_LOADER}.jar (SHA-256 {hex})"
                ));
            }
            (_, Some(_)) => {}
            (_, None) => {
                return Err(format!(
                    "{CLASS_PATH}: {entry} is not a pinned jar (SHA-256 {hex})"
                ));
            }
        }
    }
    if entries.is_empty() {
        return Err(format!("{CLASS_PATH} is empty"));
    }
    Ok(entries.join(":"))
}

fn folder() -> Result<tempfile::TempDir, Refusal> {
    tempfile::Builder::new()
        // Not `decaf-fabric-`: that prefix is the plan's archive folder, whose appearance the
        // changed-jar tests read as "resolve is done".
        .prefix("decaf-select-")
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
    let cp = checked(class_path).map_err(|e| Refusal::at("resolve", e))?;
    let jars = absolute(jars)?;
    let folder = folder()?;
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

/// Run the real selection in its own `java` process (`$JAVA_HOME/bin/java`, else `java`), for a
/// launch with no JVM yet. Same program, same answer as [`select_in_vm`].
pub fn select_in_process(
    program: Program<'_>,
    jars: &[String],
    side: &str,
) -> Result<Selection, Refusal> {
    let cp = class_path().map_err(|e| Refusal::at("resolve", e))?;
    let jars = absolute(jars)?;
    let folder = folder()?;
    let java = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin").join("java"))
        .filter(|java| java.exists())
        .unwrap_or_else(|| PathBuf::from("java"));
    let mut command = std::process::Command::new(java);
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
        // The loader's own options never come from the caller's environment.
        .env_remove("JAVA_TOOL_OPTIONS")
        .env_remove("JDK_JAVA_OPTIONS")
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

/// Read `RealResolver`'s answer (its class comment has the format). `error` is Fabric's refusal,
/// verbatim; `decaf` a set Fabric selected that Decaf cannot run (another `fabricloader`). A builtin other than the ones Decaf's host supplies at the versions it supplies
/// them refuses: Decaf would run a different set.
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
    for line in rest.lines().filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["builtin", id, version] => builtins.push((id.to_string(), version.to_string())),
            ["root", index, id, version] => {
                let index: usize = index.parse().map_err(|_| bad(line))?;
                if index >= launch {
                    return Err(bad(line));
                }
                roots.push((index, id.to_string(), version.to_string()));
            }
            ["nested", file, id, version, origin, parents, entry] => {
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
                });
            }
            _ => return Err(bad(line)),
        }
    }
    for (id, version) in &builtins {
        let expected = match id.as_str() {
            "minecraft" => Some(MINECRAFT),
            "fabricloader" => Some(FABRIC_LOADER),
            "mixinextras" => Some(crate::mixin::MIXINEXTRAS_VERSION),
            // The JVM's own version: Decaf runs the game on this JVM.
            "java" => None,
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
        if expected.is_some_and(|expected| expected != version) {
            return Err(Refusal::at(
                "resolve",
                format!(
                    "Fabric selected the builtin {id} {version}; Decaf's host supplies {}",
                    expected.unwrap_or_default()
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
    roots.sort_by_key(|(index, _, _)| *index);
    roots.dedup_by_key(|(index, _, _)| *index);
    Ok(Selection {
        roots,
        nested,
        builtins,
        _folder: folder,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The unit tests' transport: the resolver's source, run by `java` in its own process.
    pub(crate) fn select(jars: &[String], side: &str) -> Result<Selection, Refusal> {
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt/fabric/RealResolver.java");
        select_in_process(Program::Source(&source), jars, side)
    }

    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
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
            "ok\nroot\t0\taa\t1\nbuiltin\tfabricloader\t0.20.1\nbuiltin\tjava\t25\nbuiltin\tminecraft\t26.3\nbuiltin\tmixinextras\t0.5.5\n",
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
            "ok\nnested\t/elsewhere/x.jar\tid\t1\to\tp\tMETA-INF/jars/x.jar\n",
            // No entry field.
            "ok\nnested\t/elsewhere/x.jar\tid\t1\to\tp\n",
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
        // The pinned loader, then a jar that is not pinned.
        if let Ok(pinned) = class_path() {
            let loader = pinned.split(':').next().unwrap().to_owned();
            assert!(
                checked(&format!("{loader}:{fake}"))
                    .unwrap_err()
                    .contains("is not a pinned jar")
            );
            // ASM alone is pinned but is not the loader.
            if let Some(asm) = pinned.split(':').nth(1) {
                assert!(checked(asm).unwrap_err().contains("is not the pinned"));
            }
        }
    }
}

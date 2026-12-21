//! Wave 1220 I2: the game-class island in a launch (docs/hotspot/island.md, "Launch
//! integration").
//!
//! A launch that declares the player's game jar (`--fabric-game-jar`, [`GameJar`]) hands the
//! island its inputs before the mod loader opens ([`declare`]): the declaration
//! (`data/island/shapes-26.3.txt`), the jar, the player's cache directory, the pinned resolver
//! class path (Fabric's own class-tweaker reader) and the declared config files with the launch's
//! config key. `decaf.rt.island.LaunchIsland` then prepares the island where `FabricClassLoader`
//! opens Mixin (so the weaver keeps the selected Mixins on island classes), builds it after
//! Mixin's config selection and before entrypoint slot 0 (`Entrypoints.open`), and publishes its
//! status, key, classes and open entries to the host once (`Bridge.islandReport`). [`summary`]
//! reads the outcome back for the report.
//!
//! Only a server launch has an island: the declaration pins the 26.3 server jar, and a client
//! launch runs the client jar, whose classes nothing has compared. A launch without a declared
//! jar declares nothing, and the island stays absent: every shape call counts as P9 counts it.

use crate::fabric_config::GameJar;
use jni::JNIEnv;
use jni::objects::{JObject, JString, JValue};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The island declaration the launch hands over (names only, no game code).
const DECLARATION: &str = include_str!("../../data/island/shapes-26.3.txt");

const LAUNCH_ISLAND: &str = "decaf/rt/island/LaunchIsland";

/// What a launch declares for its island ([`declare`]).
#[derive(Clone, Debug)]
pub(crate) struct Inputs {
    pub game_jar: GameJar,
    /// `Declared.configInputs`: `config/NAME`, SHA-256 pairs (`FabricConfig::config_inputs`).
    pub config_inputs: Vec<String>,
}

/// The player's island cache: the bundler's inner jar is copied there once (`GameJar`), on the
/// player's machine only. `DECAF_CACHE_DIR/island`, else `~/.cache/decaf/hotspot/island`, as the
/// facts cache (`facts::cache_dir`).
fn cache_dir() -> Option<String> {
    let dir = match std::env::var_os("DECAF_CACHE_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => std::path::PathBuf::from(dir).join("island"),
        None => {
            std::path::PathBuf::from(std::env::var_os("HOME")?).join(".cache/decaf/hotspot/island")
        }
    };
    dir.to_str().map(str::to_owned)
}

/// Hand the island its inputs before `Entrypoints.open`, or reset it when this launch has none
/// (a server launch without a declared jar, or any client launch). Never refuses the launch: a
/// missing cache directory or resolver class path closes the island, with the reason.
pub(crate) fn declare(
    env: &mut JNIEnv,
    inputs: Option<&Inputs>,
    side: &str,
    config_key: Option<&str>,
) -> Result<(), String> {
    let Some(inputs) = inputs.filter(|_| side == "SERVER") else {
        return env
            .call_static_method(LAUNCH_ISLAND, "reset", "()V", &[])
            .map(drop)
            .map_err(|_| crate::java_error(env));
    };
    let declaration = jstring(env, Some(DECLARATION))?;
    let jar = jstring(env, Some(&inputs.game_jar.path))?;
    let cache = jstring(env, cache_dir().as_deref())?;
    let resolver = jstring(env, std::env::var(super::real::CLASS_PATH).ok().as_deref())?;
    let configs = crate::jstrings(env, &inputs.config_inputs)?;
    // The JVM's options join the config key: a flag can change what island code answers (assertions,
    // a system property), and the island's caches must miss then.
    let options = crate::vm::started_options();
    let key = launch_key(config_key, options);
    let key = jstring(env, Some(&key))?;
    // The running host joins the island's launch key by content, so a Decaf update misses the
    // island's caches (`LaunchIsland`, "Caches"). Unknown, or with unknown JVM options: nothing
    // is cached.
    let host = options.and(std::env::current_exe().ok());
    let host = jstring(env, host.as_deref().and_then(Path::to_str))?;
    env.call_static_method(
        LAUNCH_ISLAND,
        "declare",
        concat!(
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;",
            "[Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"
        ),
        &[
            JValue::Object(&declaration),
            JValue::Object(&jar),
            JValue::Object(&cache),
            JValue::Object(&resolver),
            JValue::Object(&configs),
            JValue::Object(&key),
            JValue::Object(&host),
        ],
    )
    .map(drop)
    .map_err(|_| crate::java_error(env))
}

/// The config key as the island's launch key takes it, with the JVM options' digest.
fn launch_key(config_key: Option<&str>, options: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    let options = options.map_or_else(
        || "unknown".to_owned(),
        |options| format!("{:x}", Sha256::digest(options)),
    );
    format!("{} jvm-options {options}", config_key.unwrap_or(""))
}

/// SHA-256 (lowercase hex) of each of `paths`, in order, for the island's launch key
/// (`Bridge.fileSha256s`, `LaunchIsland.keys`): the class-path jars, Decaf's runtime jar and
/// host binary, the resolver class path. `None` for a file that cannot be read.
///
/// About 730 MB on the 198-jar pack, on every server start with a declared game jar, so it is
/// done here rather than in Java (whose SHA-256 runs interpreted this early in the launch) and on
/// a few threads. Large files go through the host's digest memo ([`crate::file_digest::cached`],
/// with its guards against a reused inode) in `<island cache>/digests`. Fabric's and the
/// selection's per-launch copies of nested jars ([`launch_copy`]) are new files each time: they
/// are hashed directly, so the memo does not grow by a file per start.
pub(crate) fn file_sha256s(paths: &[String]) -> Vec<Option<String>> {
    let memo = cache_dir()
        .map(|dir| Path::new(&dir).join("digests"))
        .filter(|dir| std::fs::create_dir_all(dir).is_ok());
    sha256s(memo.as_deref(), paths)
}

/// [`file_sha256s`] with the digest memo's directory given (`None`: hash every file).
fn sha256s(memo: Option<&Path>, paths: &[String]) -> Vec<Option<String>> {
    let digest = |path: &str| -> Option<String> {
        let path = Path::new(path);
        let sha = match memo {
            Some(dir) if !launch_copy(path) => crate::file_digest::cached(dir, path),
            _ => std::fs::File::open(path).and_then(crate::file_digest::hash),
        };
        sha.ok()
            .map(|sha| sha.iter().map(|b| format!("{b:02x}")).collect())
    };
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, 4)
        .min(paths.len().max(1));
    let mut out = vec![None; paths.len()];
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(i) else {
                            return done;
                        };
                        done.push((i, digest(path)));
                    }
                })
            })
            .collect();
        for worker in workers {
            // A panicking worker leaves its files `None`: the launch key is then unknown.
            for (i, sha) in worker.join().unwrap_or_default() {
                out[i] = sha;
            }
        }
    });
    out
}

/// Whether `path` lies in a per-launch folder of this launcher: the plan's archive folder
/// (`loader::fabric`, `decaf-fabric-`) or the selection's (`loader::real`, `decaf-select-`).
fn launch_copy(path: &Path) -> bool {
    path.components().any(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|c| c.starts_with("decaf-fabric-") || c.starts_with("decaf-select-"))
    })
}

/// A Java string, or null for `None`.
fn jstring<'l>(env: &mut JNIEnv<'l>, s: Option<&str>) -> Result<JObject<'l>, String> {
    match s {
        Some(s) => env
            .new_string(s)
            .map(JObject::from)
            .map_err(|e| e.to_string()),
        None => Ok(JObject::null()),
    }
}

/// The island's outcome for the report (`island`): `None` when the launch declared no game jar;
/// for a client launch, a closed island with the reason; otherwise what
/// `LaunchIsland.summary` says (status, key, classes, open entries, reasons, timing).
pub(crate) fn summary(
    env: &mut JNIEnv,
    inputs: Option<&Inputs>,
    side: &str,
) -> Result<Option<Value>, String> {
    if inputs.is_none() {
        return Ok(None);
    }
    if side != "SERVER" {
        return Ok(Some(json!({
            "status": "CLOSED",
            "reasons": ["the declaration pins the 26.3 server jar; a client launch runs the client jar"],
        })));
    }
    let text = env
        .call_static_method(LAUNCH_ISLAND, "summary", "()Ljava/lang/String;", &[])
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    if text.is_null() {
        return Ok(Some(
            json!({"status": "CLOSED", "reasons": ["the island was never built"]}),
        ));
    }
    let text = JString::from(text);
    let text: String = env.get_string(&text).map_err(|e| e.to_string())?.into();
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| format!("island summary: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Another flag is another launch, and so is not knowing the flags.
    #[test]
    fn the_launch_key_names_the_jvm_options() {
        let key = |options| launch_key(Some("config"), options);
        assert_eq!(key(Some("-Xmx512m\n")), key(Some("-Xmx512m\n")));
        assert_ne!(key(Some("-Xmx512m\n")), key(Some("-Xmx512m\n-ea\n")));
        assert_ne!(key(Some("")), key(None));
        assert_ne!(launch_key(Some("other"), None), key(None));
    }

    /// Per-launch copies are recognised by their folder, and by nothing else.
    #[test]
    fn a_launch_copy_is_known_by_its_folder() {
        assert!(launch_copy(Path::new("/tmp/decaf-fabric-1-0/a.jar")));
        assert!(launch_copy(Path::new("/tmp/decaf-select-x9/nested/b.jar")));
        assert!(!launch_copy(Path::new("/home/p/mods/decaf-fabric.jar")));
        assert!(!launch_copy(Path::new("/home/p/mods/a.jar")));
    }

    /// Order, content and missing files: each answer is its own file's digest, whatever thread
    /// hashed it, and an unreadable path answers `None` without disturbing the rest.
    #[test]
    fn file_sha256s_answers_each_path_in_order() {
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        let mut want = Vec::new();
        for i in 0..20u8 {
            let bytes = vec![i; 1000 + i as usize];
            let path = dir.path().join(format!("{i}.jar"));
            std::fs::write(&path, &bytes).unwrap();
            paths.push(path.to_str().unwrap().to_owned());
            want.push(Some(format!("{:x}", Sha256::digest(&bytes))));
        }
        paths.insert(7, dir.path().join("missing").to_str().unwrap().to_owned());
        want.insert(7, None);
        let big = dir.path().join("big.jar");
        let bytes = vec![3u8; (2 << 20) + 1];
        std::fs::write(&big, &bytes).unwrap();
        paths.push(big.to_str().unwrap().to_owned());
        want.push(Some(format!("{:x}", Sha256::digest(&bytes))));
        let memo = dir.path().join("memo");
        std::fs::create_dir(&memo).unwrap();
        let copy = dir.path().join("decaf-fabric-1-0");
        std::fs::create_dir(&copy).unwrap();
        let copy = copy.join("big.jar");
        std::fs::copy(&big, &copy).unwrap();
        let copy = vec![copy.to_str().unwrap().to_owned()];
        // `file_digest` remembers no file changed in the last two seconds (its racy-git rule).
        std::thread::sleep(std::time::Duration::from_millis(2100));
        for _ in 0..2 {
            assert_eq!(sha256s(Some(&memo), &paths), want);
        }
        assert_eq!(
            std::fs::read_dir(&memo).unwrap().count(),
            1,
            "only the large file is remembered"
        );
        assert_eq!(sha256s(None, &paths), want);
        assert_eq!(sha256s(None, &[]), Vec::<Option<String>>::new());

        // A per-launch copy is hashed each time and never remembered.
        assert_eq!(sha256s(Some(&memo), &copy), want[want.len() - 1..]);
        assert_eq!(std::fs::read_dir(&memo).unwrap().count(), 1);
    }
}

//! The stop: the main thread is in Rust, below the game's own `main`, and stays there.

use super::jvmti;
use jni::JNIEnv;
use jni::objects::{JObject, JValue};
use std::time::Instant;

const READER: &str = "decaf/rt/real/launch/AtStop";

/// One registry as its own object answers: how many keys, and the SHA-256 of the keys in the
/// registry's order and sorted.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Registry {
    pub name: String,
    pub size: u64,
    pub ordered: String,
    pub sorted: String,
}

/// What the stop reads of the JVM.
#[derive(Clone, Debug, Default)]
pub(super) struct AtStop {
    pub reached_ms: f64,
    pub read_ms: f64,
    /// `VmRSS`, `VmHWM` and `VmSwap` before anything was read, KiB.
    pub memory_kib: [u64; 3],
    pub heap: Option<crate::vm::HeapUsage>,
    pub registries: Vec<Registry>,
    pub classes: Vec<(String, u64)>,
    /// Classes of `GAME.after` the JVM has loaded all the same.
    pub after_loaded: Vec<String>,
    pub threads: Vec<String>,
    pub stack: Vec<String>,
    /// [`super::data`]'s measurement, when asked for.
    pub data_packs: Option<serde_json::Value>,
}

/// **The seam for what comes next.** Every entrypoint has returned and the registries are frozen
/// (when Fabric API is there to delay the freeze; else they were before the first entrypoint of
/// `main`). `env` is the main thread's
/// environment inside `Gate.stop`, and `game` is Knot's class loader. The caller never returns to
/// Java, so whatever is built from here on (the world in Rust, ticks) runs on this thread instead
/// of the game's `main`. This milestone only reads.
pub(super) fn at_stop(
    env: &mut JNIEnv,
    game: &JObject,
    keys: Option<&str>,
    data_packs: Option<super::data::Measure>,
    reached_ms: f64,
) -> Result<AtStop, String> {
    let begun = Instant::now();
    let (rss, peak) = crate::rss();
    let mut read = AtStop {
        reached_ms,
        memory_kib: [rss, peak, swap()],
        heap: Some(crate::vm::heap_usage(env).map_err(|e| e.to_string())?),
        ..AtStop::default()
    };
    env.with_local_frame(64, |env| {
        read.stack = rows(env, READER, "stack", "()[Ljava/lang/String;", &[])?;
        read.threads = rows(env, READER, "threads", "()[Ljava/lang/String;", &[])?;
        let loaded = jvmti::loaded_classes(env)?;
        let counts = rows(
            env,
            READER,
            "classes",
            "([Ljava/lang/Class;)[Ljava/lang/String;",
            &[JValue::Object(&loaded)],
        )?;
        read.classes = counts
            .iter()
            .map(|row| count(row))
            .collect::<Result<_, _>>()?;
        let after: Vec<String> = super::GAME
            .after
            .iter()
            .map(|n| n.replace('/', "."))
            .collect();
        let after = crate::jstrings(env, &after)?;
        read.after_loaded = rows(
            env,
            READER,
            "loaded",
            "([Ljava/lang/Class;[Ljava/lang/String;)[Ljava/lang/String;",
            &[JValue::Object(&loaded), JValue::Object(&after)],
        )?;
        let keys = match keys {
            Some(path) => env.new_string(path).map_err(|e| e.to_string())?.into(),
            None => JObject::null(),
        };
        let found = rows(
            env,
            READER,
            "registries",
            "(Ljava/lang/ClassLoader;Ljava/lang/String;)[Ljava/lang/String;",
            &[JValue::Object(game), JValue::Object(&keys)],
        )?;
        read.registries = found
            .iter()
            .map(|row| registry(row))
            .collect::<Result<_, _>>()?;
        Ok::<_, Failed>(())
    })
    .map_err(|e| e.0)?;
    read.read_ms = begun.elapsed().as_secs_f64() * 1e3;
    if let Some(what) = data_packs {
        read.data_packs = Some(super::data::measure(env, game, what)?);
    }
    Ok(read)
}

/// An error `with_local_frame` can carry.
struct Failed(String);

impl From<String> for Failed {
    fn from(e: String) -> Self {
        Self(e)
    }
}

impl From<jni::errors::Error> for Failed {
    fn from(e: jni::errors::Error) -> Self {
        Self(e.to_string())
    }
}

/// The `String[]` that `class.method` answers.
pub(super) fn rows(
    env: &mut JNIEnv,
    class: &str,
    method: &str,
    sig: &str,
    args: &[JValue],
) -> Result<Vec<String>, String> {
    let found = env
        .call_static_method(class, method, sig, args)
        .and_then(|v| v.l())
        .map_err(|_| format!("{method} at the stop: {}", crate::java_error(env)))?;
    jvmti::strings(env, found)
}

fn count(row: &str) -> Result<(String, u64), String> {
    row.split_once('\t')
        .and_then(|(name, n)| Some((name.to_owned(), n.parse().ok()?)))
        .ok_or_else(|| format!("a class count reads {row:?}"))
}

fn registry(row: &str) -> Result<Registry, String> {
    let mut parts = row.split('\t');
    let read = (|| {
        let one = Registry {
            name: parts.next()?.to_owned(),
            size: parts.next()?.parse().ok()?,
            ordered: parts.next()?.to_owned(),
            sorted: parts.next()?.to_owned(),
        };
        parts.next().is_none().then_some(one)
    })();
    read.ok_or_else(|| format!("a registry reads {row:?}"))
}

/// `VmSwap` of this process, KiB.
fn swap() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|line| line.strip_prefix("VmSwap:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_read_whole_or_not_at_all() {
        assert_eq!(count("mods\t12"), Ok(("mods".into(), 12)));
        assert!(count("mods").is_err() && count("mods\tx").is_err());
        let one = registry("a:b\t2\tff\tee").unwrap();
        assert_eq!((one.name.as_str(), one.size), ("a:b", 2));
        assert_eq!((one.ordered.as_str(), one.sorted.as_str()), ("ff", "ee"));
        for bad in [
            "",
            "a:b",
            "a:b\tx\tff\tee",
            "a:b\t2\tff",
            "a:b\t2\tff\tee\tmore",
        ] {
            assert!(registry(bad).is_err(), "{bad}");
        }
    }
}

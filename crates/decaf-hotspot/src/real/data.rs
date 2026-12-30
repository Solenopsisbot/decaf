//! A measurement at the stop, off unless `DECAF_REAL_DATA_PACKS` asks for it: what the JVM needs
//! once the game's own data pack load has run (docs/hotspot/real-startup.md). It is no part of the
//! launch, and nothing it loads is used.

use super::{jvmti, stop::rows};
use jni::JNIEnv;
use jni::objects::{JObject, JValue};
use serde_json::{Map, Value, json};
use std::time::Instant;

const LOADER: &str = "decaf/rt/real/launch/DataPacks";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Measure {
    /// `1`: the load and the numbers around it.
    Load,
    /// `owners`: also which classes keep the heap's byte arrays, a walk of the whole heap.
    Owners,
}

impl Measure {
    pub fn asked(value: Option<&str>) -> Result<Option<Self>, String> {
        match value {
            None | Some("") => Ok(None),
            Some("1") => Ok(Some(Self::Load)),
            Some("owners") => Ok(Some(Self::Owners)),
            Some(other) => Err(format!(
                "DECAF_REAL_DATA_PACKS is 1 or owners, not {other:?}"
            )),
        }
    }
}

/// Load, collect, read. A load that throws is a result too; only Decaf's own failure is an error.
pub(super) fn measure(env: &mut JNIEnv, game: &JObject, what: Measure) -> Result<Value, String> {
    let packs = std::env::temp_dir().join("decaf-data-packs");
    std::fs::create_dir_all(&packs).map_err(|e| format!("{}: {e}", packs.display()))?;
    let packs = env
        .new_string(super::text(&packs)?)
        .map_err(|e| e.to_string())?;
    let mut read = json!({"stop": point(env)?});
    collect(env)?;
    read["stop_collected"] = point(env)?;
    let begun = Instant::now();
    let loaded = rows(
        env,
        LOADER,
        "load",
        "(Ljava/lang/ClassLoader;Ljava/lang/String;)[Ljava/lang/String;",
        &[JValue::Object(game), JValue::Object(&packs)],
    );
    read["load_ms"] = json!(begun.elapsed().as_secs_f64() * 1e3);
    match loaded {
        Ok(rows) => read["loaded"] = json!(rows),
        Err(e) => read["failed"] = json!(e),
    }
    read["after_load"] = point(env)?;
    collect(env)?;
    read["after_load_collected"] = point(env)?;
    // Whatever follows needs memory of its own, so every number is read by now.
    read["histogram"] = json!(rows(
        env,
        LOADER,
        "histogram",
        "()[Ljava/lang/String;",
        &[]
    )?);
    if what == Measure::Owners {
        read["byte_array_owners"] = jvmti::byte_array_owners(env)?
            .into_iter()
            .take(60)
            .map(|(owner, text, count, bytes)| {
                json!({"owner": owner, "in_strings": text, "count": count, "bytes": bytes})
            })
            .collect();
    }
    Ok(read)
}

fn collect(env: &mut JNIEnv) -> Result<(), String> {
    env.call_static_method("java/lang/System", "gc", "()V", &[])
        .map(|_| ())
        .map_err(|_| crate::java_error(env))
}

fn point(env: &mut JNIEnv) -> Result<Value, String> {
    let heap = crate::vm::heap_usage(env).map_err(|e| e.to_string())?;
    let (rss, peak) = crate::rss();
    let mut pools = Map::new();
    for row in rows(env, LOADER, "pools", "()[Ljava/lang/String;", &[])? {
        let mut parts = row.split('\t');
        let name = parts.next().unwrap_or_default().to_owned();
        let mut size = || parts.next().and_then(|n| n.parse::<u64>().ok());
        let (used, committed) = (size(), size());
        pools.insert(name, json!({"used": used, "committed": committed}));
    }
    Ok(
        json!({"rss_kib": rss, "hwm_kib": peak, "heap_used_bytes": heap.used,
        "heap_committed_bytes": heap.committed, "pools": pools}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_measurement_runs_only_when_asked_for_by_name() {
        assert_eq!(Measure::asked(None), Ok(None));
        assert_eq!(Measure::asked(Some("")), Ok(None));
        assert_eq!(Measure::asked(Some("1")), Ok(Some(Measure::Load)));
        assert_eq!(Measure::asked(Some("owners")), Ok(Some(Measure::Owners)));
        assert!(Measure::asked(Some("yes")).is_err());
    }
}

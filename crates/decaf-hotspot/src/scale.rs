//! H9: pack-scale measurements (docs/hotspot/scale.md).
//!
//! `decaf-hotspot run` adds a `scale` object to its ordinary report (never to the `--facts-json`
//! census, so H8's parity board cannot change): Java's class-loading phases from
//! `decaf.rt.Scale`, the JVM's memory pools, and with `DECAF_SCALE_GC=1` the heap after a full
//! collection. `tools/hotspot_pack_bench.py` reads it.
use jni::JNIEnv;
use jni::objects::JLongArray;
use serde_json::{Value, json};

/// The phases in `decaf.rt.Scale`'s order, as the report names them.
const PHASES: [&str; 10] = [
    "loader",
    "mixin_open",
    "mixin_select",
    "parent",
    "missing",
    "lookup",
    "read",
    "weave",
    "rewrite",
    "define",
];

/// `decaf.rt.Scale.report()` as JSON, plus the heap after a full collection when
/// `DECAF_SCALE_GC` is set. Call it last: the collection clears weak references.
pub fn snapshot(env: &mut JNIEnv) -> Result<Value, String> {
    let raw = env
        .call_static_method("decaf/rt/Scale", "report", "()[J", &[])
        .and_then(|v| v.l())
        .map_err(|e| format!("{e}: {}", crate::java_error(env)))?;
    let array = JLongArray::from(raw);
    let len = env.get_array_length(&array).map_err(|e| e.to_string())? as usize;
    let mut v = vec![0i64; len];
    env.get_long_array_region(&array, 0, &mut v)
        .map_err(|e| e.to_string())?;
    let kinds = PHASES.len();
    if len != 2 * kinds + 10 {
        return Err(format!(
            "decaf.rt.Scale.report has {len} values, expected {}",
            2 * kinds + 10
        ));
    }
    let phases: serde_json::Map<String, Value> = PHASES
        .iter()
        .enumerate()
        .map(|(k, name)| {
            (
                (*name).to_owned(),
                json!({"ms": v[k] as f64 / 1e6, "count": v[kinds + k]}),
            )
        })
        .collect();
    let at = 2 * kinds;
    let mut out = json!({
        "phases": phases,
        "heap_used_bytes": v[at],
        "heap_committed_bytes": v[at + 1],
        "metaspace_used_bytes": v[at + 2],
        "metaspace_committed_bytes": v[at + 3],
        "class_space_used_bytes": v[at + 4],
        "code_cache_used_bytes": v[at + 5],
        "code_cache_committed_bytes": v[at + 6],
        "classes_loaded": v[at + 7],
        "classes_loaded_total": v[at + 8],
        "classes_unloaded": v[at + 9],
    });
    // The mod loader's rewrite-cache hits: a warm launch should hit for every class it loads.
    let hits = env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .and_then(|l| l.l())
        .and_then(|l| env.get_field(&l, "cacheHits", "I"))
        .and_then(|v| v.i())
        .map_err(|e| format!("{e}: {}", crate::java_error(env)))?;
    out["rewrite_cache_hits"] = hits.into();
    // Scale-2: the mod loader's jar index (`decaf.rt.JarIndex`); null when it is off.
    out["loader_index"] = loader_index(env)?;
    // Bytes the process holds through malloc (Rust's allocations and HotSpot's own C heap;
    // HotSpot's NMT summary separates the two). Java heap, metaspace and code cache are mmap.
    if let Some(bytes) = malloc_in_use() {
        out["malloc_in_use_bytes"] = bytes.into();
    }
    if std::env::var_os("DECAF_SCALE_GC").is_some() {
        let heap = env
            .call_static_method("decaf/rt/Scale", "heapAfterGc", "()J", &[])
            .and_then(|v| v.j())
            .map_err(|e| format!("{e}: {}", crate::java_error(env)))?;
        out["heap_after_gc_bytes"] = heap.into();
        out["rss_after_gc_kib"] = crate::rss().0.into();
    }
    Ok(out)
}

/// `ModClassLoader.indexStats()` as JSON: lookups the index answered, lookups compared with
/// `URLClassLoader` under `-Ddecaf.loader.index=check` and how many differed, jars, packages.
fn loader_index(env: &mut JNIEnv) -> Result<Value, String> {
    let stats = env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .and_then(|l| l.l())
        .and_then(|l| env.call_method(&l, "indexStats", "()[J", &[]))
        .and_then(|v| v.l())
        .map_err(|e| format!("{e}: {}", crate::java_error(env)))?;
    if stats.is_null() {
        return Ok(Value::Null);
    }
    let array = JLongArray::from(stats);
    let mut v = [0i64; 5];
    env.get_long_array_region(&array, 0, &mut v)
        .map_err(|e| e.to_string())?;
    Ok(
        json!({"answered": v[0], "checked": v[1], "mismatches": v[2], "jars": v[3], "packages": v[4]}),
    )
}

/// glibc's in-use malloc bytes, looked up at run time as `bin/parity.rs` does, so a system
/// whose glibc predates `mallinfo2` still loads the library.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn malloc_in_use() -> Option<u64> {
    // SAFETY: malloc.h declares this symbol with precisely this C ABI; it only reads counters.
    unsafe {
        let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"mallinfo2".as_ptr());
        if symbol.is_null() {
            return None;
        }
        let get: unsafe extern "C" fn() -> libc::mallinfo2 = std::mem::transmute(symbol);
        let info = get();
        Some((info.uordblks + info.hblkhd) as u64)
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub(crate) fn malloc_in_use() -> Option<u64> {
    None
}

/// H9/scale-2: the steps of `fabric::prepare` (resolve), each with its wall time and the
/// malloc bytes in use when it ended, in order. `decaf-hotspot run` reports them as
/// `timing.resolve_steps`; the pack harness splits resolve with them.
#[derive(Debug)]
pub struct Steps {
    at: std::time::Instant,
    pub steps: Vec<(&'static str, f64, Option<u64>)>,
}

impl Default for Steps {
    fn default() -> Self {
        Self {
            at: std::time::Instant::now(),
            steps: Vec::new(),
        }
    }
}

impl Steps {
    /// Close the step that started at the previous mark (or at construction).
    pub fn mark(&mut self, name: &'static str) {
        let now = std::time::Instant::now();
        let ms = now.duration_since(self.at).as_secs_f64() * 1e3;
        self.steps.push((name, ms, malloc_in_use()));
        self.at = now;
    }

    pub fn json(&self) -> Value {
        Value::Array(
            self.steps
                .iter()
                .map(|(name, ms, malloc)| json!({"step": name, "ms": ms, "malloc_bytes": malloc}))
                .collect(),
        )
    }
}

/// Scale-2: give the pages of freed malloc chunks back to the system (glibc `malloc_trim`),
/// after resolve dropped the pack's parsed classes, so RSS shows what is still in use.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn trim_malloc() {
    // SAFETY: malloc_trim only walks the allocator's own free lists.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub(crate) fn trim_malloc() {}

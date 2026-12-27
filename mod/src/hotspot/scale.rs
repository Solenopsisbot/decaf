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
        .map_err(|e| format!("{e}: {}", crate::hotspot::java_error(env)))?;
    let array = JLongArray::from(raw);
    let len = env.get_array_length(&array).map_err(|e| e.to_string())? as usize;
    let mut v = vec![0i64; len];
    env.get_long_array_region(&array, 0, &mut v)
        .map_err(|e| e.to_string())?;
    let kinds = PHASES.len();
    if len != 2 * kinds + 12 {
        return Err(format!(
            "decaf.rt.Scale.report has {len} values, expected {}",
            2 * kinds + 12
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
        "heap_peak_used_bytes": v[at + 10],
        "heap_peak_committed_bytes": v[at + 11],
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
        .map_err(|e| format!("{e}: {}", crate::hotspot::java_error(env)))?;
    out["rewrite_cache_hits"] = hits.into();
    // Scale-2: the mod loader's jar index (`decaf.rt.JarIndex`); null when it is off.
    out["loader_index"] = loader_index(env)?;
    // Bytes the process holds through malloc (Rust's allocations and HotSpot's own C heap;
    // HotSpot's NMT summary separates the two). Java heap, metaspace and code cache are mmap.
    if let Some(bytes) = malloc_in_use() {
        out["malloc_in_use_bytes"] = bytes.into();
    }
    if std::env::var_os("DECAF_SCALE_SMAPS").is_some() {
        out["smaps_at_ready"] = memory_breakdown();
    }
    if let Some(prof) = bridge_prof::snapshot() {
        out["bridge_profile"] = prof;
    }
    if std::env::var_os("DECAF_SCALE_GC").is_some() {
        let heap = env
            .call_static_method("decaf/rt/Scale", "heapAfterGc", "()J", &[])
            .and_then(|v| v.j())
            .map_err(|e| format!("{e}: {}", crate::hotspot::java_error(env)))?;
        out["heap_after_gc_bytes"] = heap.into();
        out["rss_after_gc_kib"] = crate::hotspot::rss().0.into();
        if std::env::var_os("DECAF_SCALE_SMAPS").is_some() {
            out["smaps_after_gc"] = memory_breakdown();
        }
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
        .map_err(|e| format!("{e}: {}", crate::hotspot::java_error(env)))?;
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

/// lazyparse: where the resident memory is, for `DECAF_RESOLVE_ONLY` with
/// `DECAF_RESOLVE_SMAPS=1`: `/proc/self/smaps` RSS by kind of mapping (KiB), and glibc's own
/// arena counters (`mallinfo2`, bytes), so RSS minus malloc can be split into free chunks
/// the arenas keep, the binary and libraries, and stacks.
pub(crate) fn memory_breakdown() -> Value {
    let mut kinds: std::collections::BTreeMap<String, u64> = Default::default();
    let mut largest_anon: Vec<(u64, String)> = Vec::new();
    if let Ok(text) = std::fs::read_to_string("/proc/self/smaps") {
        let exe = std::env::current_exe()
            .ok()
            .map(|p| p.display().to_string());
        let mut kind = String::new();
        let mut range = String::new();
        for line in text.lines() {
            let mut fields = line.split_whitespace();
            let first = fields.next().unwrap_or_default();
            if first.contains('-') && first.chars().next().is_some_and(|c| c.is_ascii_hexdigit()) {
                let name = line.split_whitespace().nth(5).unwrap_or_default();
                range = first.to_owned();
                kind = if name.is_empty() {
                    "anon".into()
                } else if Some(name.to_owned()) == exe {
                    "exe".into()
                } else if name.starts_with('[') {
                    name.into()
                } else if name.contains(".so") {
                    "libs".into()
                } else if name.ends_with(".jar") {
                    "jars".into()
                } else if name.ends_with(".factsbin") {
                    "factsbin".into()
                } else if name.ends_with(".jarcache") {
                    "jarcache".into()
                } else if name.ends_with("/lib/modules") {
                    "jimage".into()
                } else if name.ends_with(".jsa") {
                    "cds".into()
                } else {
                    "file".into()
                };
            } else if first == "Rss:" {
                let kib: u64 = fields.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                *kinds.entry(kind.clone()).or_default() += kib;
                if kind == "anon" && kib > 0 {
                    largest_anon.push((kib, range.clone()));
                }
            }
        }
    }
    largest_anon.sort_by(|a, b| b.cmp(a));
    largest_anon.truncate(12);
    json!({"rss_kib": kinds, "largest_anon_kib": largest_anon, "mallinfo2": mallinfo()})
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn mallinfo() -> Value {
    // SAFETY: as in `malloc_in_use`.
    unsafe {
        let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"mallinfo2".as_ptr());
        if symbol.is_null() {
            return Value::Null;
        }
        let get: unsafe extern "C" fn() -> libc::mallinfo2 = std::mem::transmute(symbol);
        let i = get();
        json!({"arena": i.arena, "ordblks": i.ordblks, "hblkhd": i.hblkhd,
               "uordblks": i.uordblks, "fordblks": i.fordblks, "keepcost": i.keepcost})
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn mallinfo() -> Value {
    Value::Null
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

    pub fn rehome(self) -> Self {
        Self {
            at: self.at,
            steps: self.steps.to_vec(),
        }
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

/// Opt-in (`DECAF_PROFILE_BRIDGE=1`) wall-time and call-count counters for bridge upcalls,
/// direct `StdHost` answers, H4 model calls, and sandbox I/O/model natives. Zero `Instant::now()`
/// overhead when unset.
pub(crate) mod bridge_prof {
    use serde_json::{Value, json};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};

    static ENABLED: OnceLock<bool> = OnceLock::new();
    static UPCALL_COUNT: AtomicU64 = AtomicU64::new(0);
    static UPCALL_NS: AtomicU64 = AtomicU64::new(0);
    static HOST_DIRECT_COUNT: AtomicU64 = AtomicU64::new(0);
    static HOST_DIRECT_NS: AtomicU64 = AtomicU64::new(0);
    static MODEL_COUNT: AtomicU64 = AtomicU64::new(0);
    static MODEL_NS: AtomicU64 = AtomicU64::new(0);
    static SANDBOX_IO_COUNT: AtomicU64 = AtomicU64::new(0);
    static SANDBOX_IO_NS: AtomicU64 = AtomicU64::new(0);
    static SANDBOX_MODEL_COUNT: AtomicU64 = AtomicU64::new(0);
    static SANDBOX_MODEL_NS: AtomicU64 = AtomicU64::new(0);
    static SANDBOX_COUNT_COUNT: AtomicU64 = AtomicU64::new(0);
    static SANDBOX_COUNT_NS: AtomicU64 = AtomicU64::new(0);

    #[inline]
    pub(crate) fn enabled() -> bool {
        *ENABLED.get_or_init(|| std::env::var_os("DECAF_PROFILE_BRIDGE").is_some())
    }

    pub(crate) fn reset() {
        if !enabled() {
            return;
        }
        for c in [
            &UPCALL_COUNT,
            &UPCALL_NS,
            &HOST_DIRECT_COUNT,
            &HOST_DIRECT_NS,
            &MODEL_COUNT,
            &MODEL_NS,
            &SANDBOX_IO_COUNT,
            &SANDBOX_IO_NS,
            &SANDBOX_MODEL_COUNT,
            &SANDBOX_MODEL_NS,
            &SANDBOX_COUNT_COUNT,
            &SANDBOX_COUNT_NS,
        ] {
            c.store(0, Ordering::Relaxed);
        }
    }

    #[inline]
    pub(crate) fn record_upcall(ns: u64) {
        UPCALL_COUNT.fetch_add(1, Ordering::Relaxed);
        UPCALL_NS.fetch_add(ns, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn record_host_direct(ns: u64) {
        HOST_DIRECT_COUNT.fetch_add(1, Ordering::Relaxed);
        HOST_DIRECT_NS.fetch_add(ns, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn record_model(ns: u64) {
        MODEL_COUNT.fetch_add(1, Ordering::Relaxed);
        MODEL_NS.fetch_add(ns, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn record_sandbox_io(ns: u64) {
        SANDBOX_IO_COUNT.fetch_add(1, Ordering::Relaxed);
        SANDBOX_IO_NS.fetch_add(ns, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn record_sandbox_model(ns: u64) {
        SANDBOX_MODEL_COUNT.fetch_add(1, Ordering::Relaxed);
        SANDBOX_MODEL_NS.fetch_add(ns, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn record_sandbox_count(ns: u64) {
        SANDBOX_COUNT_COUNT.fetch_add(1, Ordering::Relaxed);
        SANDBOX_COUNT_NS.fetch_add(ns, Ordering::Relaxed);
    }

    pub(crate) fn snapshot() -> Option<Value> {
        if !enabled() {
            return None;
        }
        let pair = |count: &AtomicU64, ns: &AtomicU64| {
            json!({
                "count": count.load(Ordering::Relaxed),
                "ms": ns.load(Ordering::Relaxed) as f64 / 1e6,
            })
        };
        Some(json!({
            "bridge_upcalls": pair(&UPCALL_COUNT, &UPCALL_NS),
            "host_direct": pair(&HOST_DIRECT_COUNT, &HOST_DIRECT_NS),
            "model_calls": pair(&MODEL_COUNT, &MODEL_NS),
            "sandbox_io": pair(&SANDBOX_IO_COUNT, &SANDBOX_IO_NS),
            "sandbox_model": pair(&SANDBOX_MODEL_COUNT, &SANDBOX_MODEL_NS),
            "sandbox_count": pair(&SANDBOX_COUNT_COUNT, &SANDBOX_COUNT_NS),
        }))
    }
}

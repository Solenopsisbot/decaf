//! 10,000-tick leak check and quiet/busy tick benchmark for `bridge::collection_point()`
//! under a real HotSpot JVM (`lowmem` profile + `-XX:NativeMemoryTracking=summary`).
//!
//! Measures across 10,000 ticks:
//! - Java handle table size (`Bridge.identityEntries()`),
//! - Rust host retained-value count, freed object ranges, resident heap collections,
//! - Java live heap (`vm::heap_usage` after `System.gc()`),
//! - HotSpot NMT `JNI` / `GlobalRef` & `Internal` memory (via `DiagnosticCommand` `vmNativeMemory`).
//!
//! Also measures quiet-tick and busy-tick `bridge::collection_point()` latency (3 runs each).
use decaf_hotspot::threads_test_support as s1;
use decaf_hotspot::vm::{Vm, VmConfig};
use horizon_native_java::hotspot_api::Access;
use horizon_native_java::{Host, MethodRef, StdHost, Value};
use jni::objects::{JString, JValue};
use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::time::Instant;

const PROBE: &str = r#"package decaf.rt;

import java.lang.management.ManagementFactory;
import javax.management.ObjectName;

public final class CollectionPointLeakProbe {
    private static final Object RETAINED = new Object();

    public static long quietTick() {
        return Bridge.linkHandle(RETAINED);
    }

    public static long busyTick(int tick) {
        long last = Bridge.linkHandle(RETAINED);
        for (int i = 0; i < 8; i++) {
            Object ephemeral = new Object();
            last ^= Bridge.linkHandle(ephemeral);
        }
        return last;
    }

    public static int identityEntries() {
        return Bridge.identityEntries();
    }

    public static int waitReap(int target, long maxMs) throws Exception {
        long deadline = System.nanoTime() + maxMs * 1_000_000L;
        while (System.nanoTime() < deadline) {
            System.gc();
            if (Bridge.identityEntries() <= target) {
                return Bridge.identityEntries();
            }
            Thread.sleep(10);
        }
        return Bridge.identityEntries();
    }

    public static String nmtJniSummary() {
        try {
            Object out = ManagementFactory.getPlatformMBeanServer().invoke(
                    new ObjectName("com.sun.management:type=DiagnosticCommand"),
                    "vmNativeMemory",
                    new Object[] { new String[] { "summary" } },
                    new String[] { "[Ljava.lang.String;" });
            String text = String.valueOf(out);
            StringBuilder sb = new StringBuilder();
            for (String line : text.split("\n")) {
                String trimmed = line.trim();
                if (trimmed.startsWith("Total:")
                        || trimmed.startsWith("- ")
                        && (trimmed.contains("Internal")
                            || trimmed.contains("Other")
                            || trimmed.contains("JNI")
                            || trimmed.contains("Object Monitors")
                            || trimmed.contains("Java Heap"))) {
                    if (sb.length() > 0) sb.append(" | ");
                    sb.append(trimmed);
                }
            }
            return sb.toString();
        } catch (Throwable t) {
            return "nmt-error: " + t;
        }
    }
}
"#;

fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
    MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

fn seed_pack_host() -> StdHost {
    let mut host = StdHost::new();
    let mut statics = BTreeMap::new();
    let mut inits = BTreeSet::new();
    for i in 0..300 {
        statics.insert(
            format!("com/example/Mod{i}#INSTANCE Ljava/lang/Object;"),
            Value::Ref(Some(format!("com/example/Mod{i}#0"))),
        );
    }
    for i in 0..200 {
        inits.insert(format!("com/example/Mod{i}"));
    }
    host.store_persistent_class_state(statics, inits).unwrap();

    let (mut paths, mut files, mut bytes, mut dirs) = host.persistent_io_state();
    dirs.insert("/horizon/game/config".into());
    for i in 0..20 {
        dirs.insert(format!("/horizon/game/config/mod_{i}"));
    }
    for i in 0..40 {
        let p = format!("/horizon/game/config/mod_{i}.toml");
        let text = format!("# config for mod {i}\nenabled = true\n");
        files.insert(p.clone(), text.clone());
        bytes.insert(p, text.into_bytes());
    }
    paths.insert(
        "?unknown-file:/horizon/game/logs/latest.log".into(),
        "/horizon/game/logs/latest.log".into(),
    );
    host.store_persistent_io_state(paths, files, bytes, dirs)
        .unwrap();
    host
}

#[test]
fn ten_thousand_ticks_stay_flat_and_measure_collection_point() {
    let tmp = tempfile::tempdir().unwrap();
    let classes =
        s1::compile_runtime_with_probe(tmp.path(), "decaf/rt/CollectionPointLeakProbe.java", PROBE);
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config.options = VmConfig::with_settings(
        config.java_home.clone(),
        &classes.to_string_lossy(),
        "lowmem",
        "",
    )
    .unwrap()
    .options;
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    config
        .options
        .push("-XX:NativeMemoryTracking=summary".into());
    let vm = Vm::create(&config).unwrap();

    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: all local JNI refs stay within this attachment's frames.
        let mut env = unsafe { thread.raw_env() };
        s1::register_sandbox(&mut env).unwrap();

        s1::scope(&mut env, |env| {
            let host = seed_pack_host();
            let _inst = s1::try_install_host(host)?;

            // Seed 500 live java/io/File objects (io_paths) + 3,000 retained host objects
            // so resident heap and io_paths match a 188-jar pack.
            let file_init = member("java/io/File", "<init>", "(Ljava/lang/String;)V");
            s1::with_model_context(|ctx| {
                for i in 0..500 {
                    let f = ctx.allocate("java/io/File").unwrap();
                    let p = Value::Ref(Some(format!("config/mod_{i}.toml")));
                    ctx.call_member(Access::Constructor, file_init.clone(), Some(&f), &[p])
                        .unwrap();
                    ctx.retain(&f);
                }
                for _ in 0..3_000 {
                    let obj = ctx.allocate("java/lang/Object").unwrap();
                    ctx.retain(&obj);
                }
            })?;
            s1::collection_point()?;
            let (_, _, _, live_io_paths) = s1::host_leak_stats()?;
            assert!(
                live_io_paths >= 500,
                "expected >= 500 live io_paths, got {live_io_paths}"
            );

            let probe = "decaf/rt/CollectionPointLeakProbe";
            let out_cls = "java/io/FileOutputStream";
            let open_m = member(out_cls, "<init>", "(Ljava/lang/String;)V");
            let write_m = member(out_cls, "write", "(I)V");
            let close_m = member(out_cls, "close", "()V");
            let path_val = Value::Ref(Some("config/tick_scratch.bin".into()));

            // ---- Quiet tick timing (3 runs x 2,000 ticks) ----
            for _ in 0..200 {
                let _ = env
                    .call_static_method(probe, "quietTick", "()J", &[])
                    .map_err(|e| e.to_string())?;
                s1::collection_point()?;
            }
            let mut quiet_runs = Vec::new();
            for run in 1..=3 {
                let mut cp_ns: u128 = 0;
                for _ in 0..2_000 {
                    let v = env
                        .call_static_method(probe, "quietTick", "()J", &[])
                        .map_err(|e| e.to_string())?
                        .j()
                        .map_err(|e| e.to_string())?;
                    black_box(v);
                    let t0 = Instant::now();
                    s1::collection_point()?;
                    cp_ns += t0.elapsed().as_nanos();
                }
                let us = cp_ns as f64 / 2_000.0 / 1_000.0;
                eprintln!("JVM quiet run {run}: collection_point = {us:.2} us/tick");
                quiet_runs.push(us);
            }
            quiet_runs.sort_by(|a, b| a.total_cmp(b));
            eprintln!("JVM quiet median: {:.2} us/tick", quiet_runs[1]);

            // ---- Busy tick timing (3 runs x 1,000 ticks) ----
            let mut busy_runs = Vec::new();
            for run in 1..=3 {
                let mut cp_ns: u128 = 0;
                for tick in 0..1_000i32 {
                    let v = env
                        .call_static_method(probe, "busyTick", "(I)J", &[JValue::Int(tick)])
                        .map_err(|e| e.to_string())?
                        .j()
                        .map_err(|e| e.to_string())?;
                    black_box(v);
                    s1::with_model_context(|ctx| {
                        let arr = ctx.array("[I", vec![Value::Int(tick), Value::Int(1)]).unwrap();
                        ctx.retain(&arr);
                        ctx.release(&arr);
                        if tick % 10 == 0 {
                            let out = ctx.allocate(out_cls).unwrap();
                            ctx.retain(&out);
                            ctx.call_member(
                                Access::Constructor,
                                open_m.clone(),
                                Some(&out),
                                std::slice::from_ref(&path_val),
                            )
                            .unwrap();
                            ctx.call_member(
                                Access::Virtual,
                                write_m.clone(),
                                Some(&out),
                                &[Value::Int(tick & 0x7f)],
                            )
                            .unwrap();
                            ctx.call_member(Access::Virtual, close_m.clone(), Some(&out), &[])
                                .unwrap();
                            ctx.forget_stream(&out);
                            ctx.release(&out);
                        }
                    })?;
                    let t0 = Instant::now();
                    s1::collection_point()?;
                    cp_ns += t0.elapsed().as_nanos();
                }
                let us = cp_ns as f64 / 1_000.0 / 1_000.0;
                eprintln!("JVM busy  run {run}: collection_point = {us:.2} us/tick");
                busy_runs.push(us);
            }
            busy_runs.sort_by(|a, b| a.total_cmp(b));
            eprintln!("JVM busy  median: {:.2} us/tick", busy_runs[1]);

            struct LeakSample {
                java_handles: i32,
                rust_retained: usize,
                jvm_used: u64,
            }
            // ---- 10,000-tick leak check ----
            let sample = |env: &mut jni::JNIEnv<'_>,
                          tick: usize,
                          target_entries: i32|
             -> Result<LeakSample, String> {
                let entries = env
                    .call_static_method(
                        probe,
                        "waitReap",
                        "(IJ)I",
                        &[JValue::Int(target_entries), JValue::Long(2_000)],
                    )
                    .map_err(|e| e.to_string())?
                    .i()
                    .map_err(|e| e.to_string())?;
                // Run one collection point after GC+reap so released handles are swept.
                s1::collection_point()?;
                let (retained, freed_ranges, colls, io_paths_len) = s1::host_leak_stats()?;
                let heap = decaf_hotspot::vm::heap_usage(env).map_err(|e| format!("{e:?}"))?;
                let nmt_obj = env
                    .call_static_method(probe, "nmtJniSummary", "()Ljava/lang/String;", &[])
                    .map_err(|e| e.to_string())?
                    .l()
                    .map_err(|e| e.to_string())?;
                let nmt: String = env
                    .get_string(&JString::from(nmt_obj))
                    .map_err(|e| e.to_string())?
                    .into();
                eprintln!(
                    "LEAK tick={tick:5} | java_handles={entries} | rust_retained={retained} | freed_ranges={freed_ranges} | heap_colls={colls} | io_paths={io_paths_len} | jvm_used={} KiB / committed={} KiB | {nmt}",
                    heap.used / 1024,
                    heap.committed / 1024
                );
                Ok(LeakSample {
                    java_handles: entries,
                    rust_retained: retained,
                    jvm_used: heap.used,
                })
            };

            let s0 = sample(env, 0, 2)?;
            let mut s2000: Option<LeakSample> = None;
            for tick in 1..=10_000usize {
                let v = env
                    .call_static_method(probe, "busyTick", "(I)J", &[JValue::Int(tick as i32)])
                    .map_err(|e| e.to_string())?
                    .j()
                    .map_err(|e| e.to_string())?;
                black_box(v);
                s1::with_model_context(|ctx| {
                    let arr = ctx.array("[I", vec![Value::Int(tick as i32)]).unwrap();
                    ctx.retain(&arr);
                    ctx.release(&arr);
                })?;
                s1::collection_point()?;
                if tick % 2_000 == 0 {
                    let snap = sample(env, tick, s0.java_handles)?;
                    if tick == 2_000 {
                        s2000 = Some(snap);
                    } else if tick == 10_000 {
                        let base = s2000.as_ref().unwrap();
                        assert!(
                            snap.java_handles <= base.java_handles + 4,
                            "Java handle table grew from {} to {}",
                            base.java_handles,
                            snap.java_handles
                        );
                        assert!(
                            snap.rust_retained <= base.rust_retained + 4,
                            "Rust retained_count grew from {} to {}",
                            base.rust_retained,
                            snap.rust_retained
                        );
                        assert!(
                            snap.jvm_used <= base.jvm_used + 2 * 1024 * 1024,
                            "JVM live heap grew from {} to {} bytes",
                            base.jvm_used,
                            snap.jvm_used
                        );
                    }
                }
            }
            Ok(())
        })
        .unwrap();
        thread.detach().unwrap();
    }
    // SAFETY: session closed and thread detached.
    unsafe { vm.destroy() }.unwrap();
}

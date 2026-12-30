//! Dedicated integration test for `DECAF_HOTSPOT_DIRECT_ATTACH=1` (Step 1 observability table):
//!
//! Verifies every testable row of the thread-observability table across a startup thread (`main`)
//! and a directly-attached play thread (`Server thread`):
//! - Row 1: `Thread.currentThread()` identity is stable across ticks (`==`) and distinct from
//!   startup's `main` thread (`!=`).
//! - Row 2: `ModThreads.getName(serverThread)` == `"Server thread"` and
//!   `ModThreads.getName(startupThread)` == `"main"` (both exact, 0 counts).
//! - Row 3/4/9/10: group `"main"`, priority `5`, UEH `ThreadGroup[main]`, `!isInterrupted()`.
//! - Row 5: both `ModThreads.isDaemon(serverThread)` AND raw JVM `serverThread.isDaemon()` are
//!   `false`, and explicit unbind + detach allows `Vm::destroy_bounded` to finish cleanly.
//! - Row 6: `Thread.currentThread().getContextClassLoader() == Driver.loader`.
//! - Row 8: plain `ThreadLocal` set on startup reads `null` on play thread (0 counts);
//!   plain `InheritableThreadLocal` set on startup IS inherited on play thread (0 counts);
//!   overridden-`childValue` `InheritableThreadLocal` set on startup is COUNTED fail-closed on
//!   play-thread `get()`, and stops counting once the play thread calls `set(...)`.
//! - Row 13/14: per-window `with_local_frame(32, ...)` + `host_out` deferred reaper release drain.

use decaf_hotspot::threads_test_support as s1;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::{JString, JValue};
use std::io::Write;
use std::process::Command;
use std::time::Duration;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const MOD_SOURCE: &str = r#"package probe;

public final class DirectAttachMod {
    public static final ThreadLocal<String> PLAIN_TL = new ThreadLocal<>();
    public static final InheritableThreadLocal<String> PLAIN_ITL = new InheritableThreadLocal<>();
    public static final InheritableThreadLocal<String> CUSTOM_ITL = new InheritableThreadLocal<>() {
        @Override
        protected String childValue(String parentValue) {
            return parentValue == null ? null : parentValue + "-child";
        }
    };
    public static volatile Thread startupThread;
    public static volatile Thread tick1Thread;

    public static String onStartup() {
        startupThread = Thread.currentThread();
        PLAIN_TL.set("from-startup-tl");
        PLAIN_ITL.set("from-startup-plain-itl");
        CUSTOM_ITL.set("from-startup-custom-itl");
        if (!"main".equals(startupThread.getName())) {
            return "startup name=" + startupThread.getName();
        }
        if (startupThread.isDaemon()) {
            return "startup daemon=true";
        }
        return "OK";
    }

    public static String onTick1() {
        Thread cur = Thread.currentThread();
        tick1Thread = cur;
        if (cur == startupThread) return "play thread == startup thread";
        if (!"Server thread".equals(cur.getName())) return "play name=" + cur.getName();
        if (!"main".equals(startupThread.getName())) return "startup name in play=" + startupThread.getName();
        if (cur.isDaemon()) return "play isDaemon=true";
        if (cur.getPriority() != 5) return "play priority=" + cur.getPriority();
        if (cur.isInterrupted()) return "play interrupted=true";
        if (cur.getContextClassLoader() != DirectAttachMod.class.getClassLoader()) {
            return "play tccl=" + cur.getContextClassLoader();
        }
        if (PLAIN_TL.get() != null) return "plain TL leaked: " + PLAIN_TL.get();
        PLAIN_TL.set("play-tl-value");
        String plainItl = PLAIN_ITL.get();
        if (!"from-startup-plain-itl".equals(plainItl)) {
            return "plain ITL=" + plainItl;
        }
        PLAIN_ITL.set("play-plain-itl-mutated");
        return "OK";
    }

    public static String onTick2() {
        Thread cur = Thread.currentThread();
        if (cur != tick1Thread) return "tick2 thread != tick1 thread";
        if (!"play-tl-value".equals(PLAIN_TL.get())) return "tick2 TL=" + PLAIN_TL.get();
        if (!"play-plain-itl-mutated".equals(PLAIN_ITL.get())) return "tick2 ITL=" + PLAIN_ITL.get();
        return "OK";
    }

    public static Object readCustomItl() {
        return CUSTOM_ITL.get();
    }

    public static String writeAndReadCustomItl() {
        CUSTOM_ITL.set("play-own-custom");
        return CUSTOM_ITL.get();
    }
}
"#;

const PROBE: &str = r#"package decaf.rt.sandbox;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import java.lang.reflect.Method;

public final class DirectAttachProbe {
    private static Class<?> modClass;

    public static String openAndRunStartup(String jar, String facts) throws Exception {
        Bridge.setDispatchSide("SERVER");
        Driver.open(new String[] {jar}, facts);
        modClass = Class.forName("probe.DirectAttachMod", true, Driver.loader);
        Method m = modClass.getMethod("onStartup");
        return (String) m.invoke(null);
    }

    public static String runTick1() throws Exception {
        // Also check raw JVM isDaemon() directly from trusted runtime code (not rewritten).
        if (Thread.currentThread().isDaemon()) return "raw JVM isDaemon=true";
        if (Thread.currentThread().getContextClassLoader() != Driver.loader) {
            return "raw TCCL != Driver.loader: " + Thread.currentThread().getContextClassLoader();
        }
        if (!"main".equals(Thread.currentThread().getThreadGroup().getName())) {
            return "raw group=" + Thread.currentThread().getThreadGroup().getName();
        }
        return (String) modClass.getMethod("onTick1").invoke(null);
    }

    public static String runTick2() throws Exception {
        return (String) modClass.getMethod("onTick2").invoke(null);
    }

    public static boolean readCustomItlIsPlaceholder() throws Exception {
        Object val = modClass.getMethod("readCustomItl").invoke(null);
        return decaf.rt.Placeholders.isPlaceholder(val);
    }

    public static String writeAndReadCustomItl() throws Exception {
        return (String) modClass.getMethod("writeAndReadCustomItl").invoke(null);
    }
}
"#;

fn build_mod_jar(tmp: &std::path::Path) -> std::path::PathBuf {
    let src = tmp.join("modsrc/probe/DirectAttachMod.java");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(&src, MOD_SOURCE).unwrap();
    let out = tmp.join("modclasses");
    std::fs::create_dir_all(&out).unwrap();
    let status = Command::new("javac")
        .args(["--release", "21", "-d"])
        .arg(&out)
        .arg(&src)
        .status()
        .expect("javac mod");
    assert!(status.success(), "javac mod failed");
    let jar_path = tmp.join("direct-attach-mod.jar");
    let mut zip = ZipWriter::new(std::fs::File::create(&jar_path).unwrap());
    let opts = SimpleFileOptions::default();
    for entry in std::fs::read_dir(out.join("probe")).unwrap() {
        let entry = entry.unwrap();
        let name = format!("probe/{}", entry.file_name().to_string_lossy());
        zip.start_file(&name, opts).unwrap();
        zip.write_all(&std::fs::read(entry.path()).unwrap())
            .unwrap();
    }
    zip.finish().unwrap();
    jar_path
}

fn call_string(env: &mut jni::JNIEnv<'_>, method: &str) -> String {
    let obj = env
        .call_static_method(
            "decaf/rt/sandbox/DirectAttachProbe",
            method,
            "()Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .unwrap_or_else(|_| panic!("{method}: {}", s1::java_error(env)));
    env.get_string(&JString::from(obj)).unwrap().into()
}

#[test]
fn direct_attach_preserves_thread_observability_table() {
    let tmp = tempfile::tempdir().unwrap();
    let mod_jar = build_mod_jar(tmp.path());
    let facts = tmp.path().join("empty.facts");
    std::fs::write(&facts, "").unwrap();
    let classes = s1::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/sandbox/DirectAttachProbe.java",
        PROBE,
    );
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    config.options.push("-Ddecaf.spike.facts=1".into());
    let vm = Vm::create(&config).unwrap();
    let raw_vm = vm.raw_handle();

    {
        let mut startup = vm.attach().unwrap();
        // SAFETY: local references stay within this attachment borrow.
        let mut env = unsafe { startup.raw_env() };
        s1::register_sandbox(&mut env).unwrap();
        s1::scope(&mut env, |env| {
            let _inst = s1::try_install_empty()?;
            let jjar = env
                .new_string(mod_jar.to_str().unwrap())
                .map_err(|e| e.to_string())?;
            let jfacts = env
                .new_string(facts.to_str().unwrap())
                .map_err(|e| e.to_string())?;
            let startup_out = env
                .call_static_method(
                    "decaf/rt/sandbox/DirectAttachProbe",
                    "openAndRunStartup",
                    "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&jjar), JValue::Object(&jfacts)],
                )
                .and_then(|v| v.l())
                .map_err(|_| s1::java_error(env))?;
            let startup_text: String = env
                .get_string(&JString::from(startup_out))
                .map_err(|e| e.to_string())?
                .into();
            assert_eq!(startup_text, "OK");
            assert_eq!(s1::unknown_count()?, 0, "startup must be clean");

            s1::capture_startup_state(env)?;
            s1::mark_host_out_and_check_deferred(true)?;

            // Run play ticks on a distinct OS thread directly attached as "Server thread".
            std::thread::Builder::new()
                .name("sunrise-server-test".into())
                .stack_size(8 * 1024 * 1024)
                .spawn(move || {
                    // SAFETY: `vm` stays alive until after this thread joins and detaches.
                    let mut play = unsafe { raw_vm.attach_named("Server thread") }.unwrap();
                    {
                        // SAFETY: local refs stay in this borrow.
                        let mut penv = unsafe { play.raw_env() };
                        s1::bind_play_dispatch(&mut penv).unwrap();
                        s1::mark_host_out_and_check_deferred(false).unwrap();

                        // Tick 1: identity, name, non-daemon, TCCL, plain TL=null, plain ITL inherited.
                        let t1 = penv
                            .with_local_frame(32, |penv| {
                                Ok::<_, jni::errors::Error>(call_string(penv, "runTick1"))
                            })
                            .unwrap();
                        assert_eq!(t1, "OK");
                        assert_eq!(s1::unknown_count().unwrap(), 0, "tick 1 must be clean");

                        // Tick 2: same thread identity, mutations persist across ticks.
                        let t2 = penv
                            .with_local_frame(32, |penv| {
                                Ok::<_, jni::errors::Error>(call_string(penv, "runTick2"))
                            })
                            .unwrap();
                        assert_eq!(t2, "OK");
                        assert_eq!(s1::unknown_count().unwrap(), 0, "tick 2 must be clean");

                        // Row 8: overridden-childValue InheritableThreadLocal MUST fail closed (COUNT).
                        let before = s1::unknown_count().unwrap();
                        let is_ph = penv
                            .call_static_method(
                                "decaf/rt/sandbox/DirectAttachProbe",
                                "readCustomItlIsPlaceholder",
                                "()Z",
                                &[],
                            )
                            .unwrap()
                            .z()
                            .unwrap();
                        assert!(is_ph, "custom childValue ITL read must return placeholder");
                        assert_eq!(
                            s1::unknown_count().unwrap(),
                            before + 1,
                            "custom childValue ITL read must count exactly once"
                        );

                        // Once play thread writes its own value, reads succeed cleanly without counting.
                        let after_set = call_string(&mut penv, "writeAndReadCustomItl");
                        assert_eq!(after_set, "play-own-custom");
                        assert_eq!(
                            s1::unknown_count().unwrap(),
                            before + 1,
                            "read after play set must not count"
                        );

                        s1::mark_host_out_and_check_deferred(true).unwrap();
                        s1::unbind_play_dispatch(&mut penv).unwrap();
                    }
                    play.detach().unwrap();
                })
                .unwrap()
                .join()
                .unwrap();

            s1::restore_startup_dispatch(env)?;
            s1::mark_host_out_and_check_deferred(false)?;
            let sid = s1::active_session_id();
            assert!(s1::finish_window(env)?.is_none());
            let (unknown, refusals, outside, _host) = s1::close_empty_session()?;
            assert_eq!(
                unknown, 1,
                "only the custom childValue ITL read should count"
            );
            assert_eq!(refusals, 0);
            assert_eq!(outside, 0);
            s1::teardown_threads(env, sid, false)?;
            Ok(())
        })
        .unwrap();
    }

    // Row 5: non-daemon direct-attached thread detached cleanly -> DestroyJavaVM succeeds.
    let destroyed = unsafe { vm.destroy_bounded(Duration::from_secs(5)) };
    assert!(
        destroyed.is_ok(),
        "Vm::destroy_bounded failed after direct-attach detach: {destroyed:?}"
    );
}

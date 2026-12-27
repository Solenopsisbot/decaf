//! `Util.make` on HotSpot (gamemodels r21): 26.3's two `Util.make` statics only run the mod's
//! own lambda, and the bridge runs it in Java (`util_make`). Before, the lambda went to the
//! host's model, which cannot run Java, and every puzzleslib mod's `ProxyImpl.<clinit>`
//! failed on an object of the interpreter's heap.
//!
//! A real JVM. A stand-in `Util` shim calls `Bridge.call` with the two routes, as a generated
//! boxed stub does. A probe class then checks each of these:
//!
//! * the supplier's own object comes back, the same object;
//! * the lambda's own shim calls re-enter the bridge;
//! * the consumer runs on the object, and that object comes back;
//! * the lambda's exception propagates unchanged;
//! * a null lambda throws the NullPointerException the real 26.3 method throws;
//! * an alias route (`Bridge.alias`, another owner) runs the same trampoline;
//! * once the session is poisoned, the call is refused and counted, and the lambda never runs
//!   (r21 review F6.4).
//!
//! One HotSpot VM per process, so the test runs itself in a child process.

use super::{Facts, State, install, with};
use crate::facts::Shim;
use horizon_native_java::StdHost;
use jni::objects::JString;
use std::path::{Path, PathBuf};
use std::process::Command;

fn java_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.ends_with("mixin/impl") || path.ends_with("logging/impl") {
                continue;
            }
            java_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "java") {
            out.push(path);
        }
    }
}

fn write_java(base: &Path, rel: &str, content: &str) -> PathBuf {
    let path = base.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, content).unwrap();
    path
}

/// A boxed stub for each `Util.make`, on routes 0 and 1 (the order `facts` pushes them).
const UTIL: &str = r#"package net.minecraft.util;

import java.util.function.Consumer;
import java.util.function.Supplier;

public final class Util {
    private Util() {}

    @SuppressWarnings("unchecked")
    public static <T> T make(Supplier<T> factory) {
        return (T) decaf.rt.Bridge.call(0, null, new Object[] { decaf.rt.Bridge.arg(factory) });
    }

    @SuppressWarnings("unchecked")
    public static <T> T make(T t, Consumer<? super T> consumer) {
        return (T) decaf.rt.Bridge.call(1, null,
                new Object[] { decaf.rt.Bridge.arg(t), decaf.rt.Bridge.arg(consumer) });
    }
} // Util
"#;

const OPTIONULL: &str = r#"package net.minecraft;

public final class Optionull {
    @SuppressWarnings("unchecked")
    public static <T, R> R mapOrDefault(T value, java.util.function.Function<T, R> map, R fallback) {
        return (R) decaf.rt.Bridge.call(2, null, new Object[] { value, map, fallback });
    }
}
"#;

/// Each check's outcome, one line each.
const PROBE: &str = r#"package demo;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;
import java.util.function.Supplier;
import net.minecraft.util.Util;
import net.minecraft.Optionull;

public final class Probe {
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    public @interface Label {
        String value();
        String translation() default "default";
    }

    @Label("field") public static int labeled;

    public static int closed(Object level) {
        int[] calls = { 0 };
        try {
            Optionull.mapOrDefault(level, value -> { calls[0]++; return value; }, null);
            throw new AssertionError("accepted closed input");
        } catch (decaf.rt.Refused expected) {}
        try {
            Optionull.mapOrDefault(null, null, level);
            throw new AssertionError("accepted closed fallback");
        } catch (decaf.rt.Refused expected) {}
        try {
            Optionull.mapOrDefault("live", value -> { calls[0]++; return level; }, null);
            throw new AssertionError("accepted closed result");
        } catch (decaf.rt.Refused expected) {}
        return calls[0];
    }

    public static String opaque() {
        Object unknown = decaf.rt.Placeholders.forCall(Object.class, "demo/Source", "read", "()Ljava/lang/Object;");
        try {
            return Optionull.mapOrDefault(unknown, value -> "ran", "fallback");
        } catch (decaf.rt.Refused refusal) {
            return refusal.getMessage();
        }
    }

    public static String run() {
        StringBuilder out = new StringBuilder();
        Object mine = new Object();
        out.append("same=").append(Util.make(() -> mine) == mine).append('\n');
        out.append("nested=").append(Util.<String>make(() -> Util.make(() -> "inner"))).append('\n');
        List<String> list = new ArrayList<>();
        List<String> made = Util.make(list, l -> l.add("a"));
        out.append("consumer=").append(made == list).append(',').append(list).append('\n');
        IllegalStateException boom = new IllegalStateException("boom");
        try {
            Util.make(() -> { throw boom; });
            out.append("thrown=none\n");
        } catch (IllegalStateException e) {
            out.append("thrown=").append(e == boom).append('\n');
        }
        try {
            Util.make((Supplier<Object>) null);
        } catch (NullPointerException e) {
            out.append("npe-supplier=").append(e.getMessage()).append('\n');
        }
        try {
            Util.make("x", (Consumer<Object>) null);
        } catch (NullPointerException e) {
            out.append("npe-consumer=").append(e.getMessage()).append('\n');
        }
        try {
            Label label = Probe.class.getField("labeled").getAnnotation(Label.class);
            out.append("label=").append(Optionull.mapOrDefault(label, Label::value, "missing"))
                    .append(',').append(Optionull.mapOrDefault(label, Label::translation, "missing")).append('\n');
        } catch (NoSuchFieldException e) {
            throw new AssertionError(e);
        }
        out.append("map=").append(Optionull.mapOrDefault(null, null, mine) == mine)
                .append(',').append(Optionull.mapOrDefault(mine, v -> Util.make(() -> v), null) == mine)
                .append(',').append(Optionull.mapOrDefault(mine, v -> null, mine) == null).append('\n');
        try {
            Optionull.mapOrDefault(mine, null, mine);
        } catch (NullPointerException e) {
            out.append("npe-map=").append(e.getMessage()).append('\n');
        }
        int[] calls = { 0 };
        try {
            Optionull.mapOrDefault(mine, v -> { calls[0]++; throw boom; }, null);
        } catch (IllegalStateException e) {
            out.append("map-threw=").append(e == boom).append(',').append(calls[0]).append('\n');
        }
        // A route `Bridge.alias` links for another owner (a mod's subclass of the non-final
        // `Util` calling `make` through its own name) runs the same trampoline.
        int alias = decaf.rt.Bridge.alias(0, "demo/SubUtil");
        Supplier<Object> factory = () -> mine;
        out.append("alias=").append(alias != 0).append('|')
                .append(decaf.rt.Bridge.call(alias, null, new Object[] { decaf.rt.Bridge.arg(factory) }) == mine)
                .append('\n');
        return out.toString();
    }

    /** `Util.make` once the session is poisoned: refused, and the lambda never runs. */
    public static String poisoned() {
        boolean[] ran = { false };
        try {
            Util.make(() -> { ran[0] = true; return "x"; });
            return "answered ran=" + ran[0];
        } catch (Throwable e) {
            return e.getClass().getName() + " ran=" + ran[0];
        }
    }
} // Probe
"#;

#[test]
fn util_make_runs_the_mods_own_lambda_in_java() {
    if std::env::var_os("DECAF_UTIL_MAKE_CHILD").is_none() {
        let name = "bridge::util_make_tests::util_make_runs_the_mods_own_lambda_in_java";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("DECAF_UTIL_MAKE_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = crate_dir.join(format!("../../scratch/util-make-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let src = out.join("src");
    let classes = out.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let mut sources = Vec::new();
    java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    sources.push(write_java(&src, "net/minecraft/util/Util.java", UTIL));
    sources.push(write_java(&src, "net/minecraft/Optionull.java", OPTIONULL));
    sources.push(write_java(&src, "demo/Probe.java", PROBE));
    let javac = Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(&classes)
        .args(&sources)
        .output()
        .unwrap();
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );

    use decaf_hotspot::vm::{Vm, VmConfig};
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: every JNI reference the test makes is released before detaching.
    let mut env = unsafe { attachment.raw_env() };
    let result = super::scope(&mut env, |env| -> Result<(), String> {
        crate::sandbox::register(env)?;
        let mut facts = Facts::default();
        facts.insert_class("net/minecraft/util/Util", Shim::default());
        facts.push_member(
            false,
            true,
            "net/minecraft/util/Util",
            "make",
            "(Ljava/util/function/Supplier;)Ljava/lang/Object;",
        );
        facts.push_member(
            false,
            true,
            "net/minecraft/util/Util",
            "make",
            "(Ljava/lang/Object;Ljava/util/function/Consumer;)Ljava/lang/Object;",
        );
        facts.insert_class("net/minecraft/Optionull", Shim::default());
        facts.push_member(
            false,
            true,
            "net/minecraft/Optionull",
            "mapOrDefault",
            "(Ljava/lang/Object;Ljava/util/function/Function;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let state = State::try_new(StdHost::with_counted_history(), facts)?;
        let session = install(state);

        let ran = env
            .call_static_method("demo/Probe", "run", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l());
        assert!(ran.is_ok(), "Probe.run threw: {}", crate::java_error(env));
        let report: String = env.get_string(&JString::from(ran.unwrap())).unwrap().into();
        assert_eq!(
            report,
            "same=true\n\
             nested=inner\n\
             consumer=true,[a]\n\
             thrown=true\n\
             npe-supplier=Cannot invoke \"java.util.function.Supplier.get()\" because \"factory\" is null\n\
             npe-consumer=Cannot invoke \"java.util.function.Consumer.accept(Object)\" because \"consumer\" is null\n\
             label=field,default\n\
             map=true,true,true\n\
             npe-map=Cannot invoke \"java.util.function.Function.apply(Object)\" because \"map\" is null\n\
             map-threw=true,1\n\
             alias=true|true\n",
        );
        // Nothing reached the host: no call counted, no refusal raised.
        assert_eq!(
            with(|s| s.backend.host().unknown_host_call_count()),
            0,
            "the host counted a call"
        );
        assert!(
            with(|s| s.raised.is_empty()),
            "refusals raised: {:?}",
            with(|s| s.raised.clone())
        );
        let opaque = env
            .call_static_method("demo/Probe", "opaque", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .unwrap();
        let refusal: String = env.get_string(&JString::from(opaque)).unwrap().into();
        assert!(
            refusal.contains("demo/Source#read()Ljava/lang/Object;"),
            "{refusal}"
        );
        assert!(with(|s| s.raised.contains(&refusal)));
        // Keep a Java reference after the level it represents has closed. No model
        // reads are necessary: admission must refuse on either side of the mapper.
        let level = env.new_object("java/lang/Object", "()V", &[]).unwrap();
        let before = with(|s| {
            let value = super::Value::Host(super::HostRef::new(
                super::HostKind::GameLevel,
                "game/level/minecraft:overworld",
            ));
            s.adopt(env, &level, value).unwrap();
            s.backend.host().begin_server_stopped(None);
            s.refusals.len()
        });
        let calls = env
            .call_static_method(
                "demo/Probe",
                "closed",
                "(Ljava/lang/Object;)I",
                &[super::JValue::Object(&level)],
            )
            .and_then(|v| v.i())
            .unwrap();
        assert_eq!(calls, 1);
        with(|s| {
            let failures = &s.refusals[before..];
            assert_eq!(failures.len(), 3, "{failures:?}");
            assert!(
                failures
                    .iter()
                    .all(|text| text.contains("closed server level"))
            );
        });
        // A poisoned session refuses every call, counted (r21 review F6.4): the trampoline
        // must not answer past it, so the lambda never runs.
        let _ = with(|s| s.poison(Box::new(String::from("a test panic"))));
        let before = with(|s| s.poison_count());
        let poisoned = env
            .call_static_method("demo/Probe", "poisoned", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l());
        assert!(
            poisoned.is_ok(),
            "Probe.poisoned threw: {}",
            crate::java_error(env)
        );
        let poisoned: String = env
            .get_string(&JString::from(poisoned.unwrap()))
            .unwrap()
            .into();
        assert_eq!(poisoned, "decaf.rt.Refused ran=false");
        assert!(
            with(|s| s.poison_count()) > before,
            "the poisoned call was not counted"
        );
        drop(session);
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the test's only attachment is detached.
    unsafe { vm.destroy() }.unwrap();
    let _ = std::fs::remove_dir_all(&out);
    result.unwrap();
}

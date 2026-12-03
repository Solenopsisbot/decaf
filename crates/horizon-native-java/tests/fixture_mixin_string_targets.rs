//! Runtime-built Mixin fixture for `@Mixin(targets = {...})` string targets.
//!
//! Real sponge-mixin stores `@Mixin(value = {Foo.class})` as JVM class
//! descriptors (`LFoo;`) and `@Mixin(targets = {"..."})` as string constants
//! containing internal names (`net/minecraft/core/AxisCycle$2`), dotted binary
//! names (`net.minecraft.core.AxisCycle$2`), or descriptor strings.  All
//! scanners and runtime application paths must treat `targets` strings
//! identically to `value` descriptors and emit the same diagnostics when a
//! target cannot be resolved.

#[path = "support/scratch.rs"]
mod scratch;

use horizon_native_java::{MethodRef, MixinSide, MixinSkipReason, NativeJar, StdHost, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use zip::write::SimpleFileOptions;

fn javac() -> Option<PathBuf> {
    let javac = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into());
    Command::new(&javac)
        .arg("-version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|_| javac)
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files_under(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

fn mixin_annotation_stubs() -> BTreeMap<&'static str, &'static str> {
    let mut sources = BTreeMap::new();
    sources.insert(
        "org/spongepowered/asm/mixin/Mixin.java",
        r#"package org.spongepowered.asm.mixin;
import java.lang.annotation.*;
@Retention(RetentionPolicy.CLASS)
@Target(ElementType.TYPE)
public @interface Mixin {
    Class<?>[] value() default {};
    String[] targets() default {};
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/Overwrite.java",
        r#"package org.spongepowered.asm.mixin;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
public @interface Overwrite {}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/gen/Accessor.java",
        r#"package org.spongepowered.asm.mixin.gen;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
public @interface Accessor {
    String value() default "";
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/gen/Invoker.java",
        r#"package org.spongepowered.asm.mixin.gen;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
public @interface Invoker {
    String value() default "";
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/injection/At.java",
        r#"package org.spongepowered.asm.mixin.injection;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target({})
public @interface At {
    String value() default "";
    String target() default "";
    int ordinal() default -1;
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/injection/Inject.java",
        r#"package org.spongepowered.asm.mixin.injection;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
public @interface Inject {
    String[] method();
    At[] at();
    boolean cancellable() default false;
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/injection/Redirect.java",
        r#"package org.spongepowered.asm.mixin.injection;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
public @interface Redirect {
    String[] method();
    At at();
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/injection/ModifyArg.java",
        r#"package org.spongepowered.asm.mixin.injection;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
public @interface ModifyArg {
    String[] method();
    At at();
    int index() default 0;
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/injection/ModifyVariable.java",
        r#"package org.spongepowered.asm.mixin.injection;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
public @interface ModifyVariable {
    String[] method();
    At at();
    int index() default -1;
    int ordinal() default -1;
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/injection/callback/CallbackInfo.java",
        r#"package org.spongepowered.asm.mixin.injection.callback;
public class CallbackInfo {
    public void cancel() {}
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
        r#"package org.spongepowered.asm.mixin.injection.callback;
public class CallbackInfoReturnable<R> extends CallbackInfo {
    public void setReturnValue(R value) {}
}
"#,
    );
    sources.insert(
        "demo/Probe.java",
        r#"package demo;
public final class Probe {
    public static int bump(int value) { return value + 1; }
    public static void mark(String tag, int value) {}
}
"#,
    );
    sources
}

fn build_jar(
    name: &str,
    sources: BTreeMap<&str, &str>,
    resources: &[(&str, &[u8])],
    exclude_classes: &[&str],
) -> (scratch::Scratch, PathBuf) {
    let root = scratch::Scratch::new(&format!("mixin-string-targets-{name}"));
    let src = root.join("src");
    let classes = root.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let mut paths = Vec::new();
    for (relative, body) in sources {
        let path = src.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, body).unwrap();
        paths.push(path);
    }
    let output = Command::new(javac().expect("build_jar called after javac() check"))
        .arg("--release")
        .arg("17")
        .arg("-d")
        .arg(&classes)
        .args(paths)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "javac failed for {name}:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let jar_path = root.join(format!("{name}.jar"));
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar_path).unwrap());
    for (path, bytes) in resources {
        zip.start_file(*path, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    for class in files_under(&classes) {
        let entry = class
            .strip_prefix(&classes)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if entry == "demo/Probe.class"
            || entry.starts_with("org/spongepowered/asm/mixin/")
            || exclude_classes.iter().any(|excluded| *excluded == entry)
        {
            continue;
        }
        zip.start_file(entry, SimpleFileOptions::default()).unwrap();
        zip.write_all(&fs::read(class).unwrap()).unwrap();
    }
    zip.finish().unwrap();
    (root, jar_path)
}

fn probe_calls(host: &StdHost) -> Vec<(String, Vec<Value>)> {
    host.invocations()
        .iter()
        .filter(|invocation| invocation.method.owner == "demo/Probe")
        .map(|invocation| (invocation.method.name.clone(), invocation.args.clone()))
        .collect()
}

fn parity_target_sources() -> BTreeMap<&'static str, &'static str> {
    let mut sources = mixin_annotation_stubs();
    sources.insert(
        "demo/InternalTarget.java",
        r#"package demo;
public final class InternalTarget {
    public static int injectMe(int x) {
        Probe.mark("orig-internal", x);
        return x + 1;
    }
    public static int overwriteMe(int x) {
        Probe.mark("orig-internal-ow", x);
        return x;
    }
}
"#,
    );
    sources.insert(
        "demo/DottedTarget.java",
        r#"package demo;
public final class DottedTarget {
    public static int injectMe(int x) {
        Probe.mark("orig-dotted", x);
        return x + 2;
    }
    public static int overwriteMe(int x) {
        Probe.mark("orig-dotted-ow", x);
        return x;
    }
}
"#,
    );
    sources.insert(
        "demo/Outer.java",
        r#"package demo;
public final class Outer {
    public static final class Inner {
        public static int injectMe(int x) {
            Probe.mark("orig-inner", x);
            return x + 3;
        }
        public static int overwriteMe(int x) {
            Probe.mark("orig-inner-ow", x);
            return x;
        }
    }
    public static final class Deep {
        public static final class Leaf {
            public static int injectMe(int x) {
                Probe.mark("orig-leaf", x);
                return x + 4;
            }
            public static int overwriteMe(int x) {
                Probe.mark("orig-leaf-ow", x);
                return x;
            }
        }
    }
}
"#,
    );
    sources.insert(
        "demo/PrimaryTarget.java",
        r#"package demo;
public final class PrimaryTarget {
    public static int injectMe(int x) {
        Probe.mark("orig-primary", x);
        return x + 5;
    }
    public static int overwriteMe(int x) {
        Probe.mark("orig-primary-ow", x);
        return x;
    }
}
"#,
    );
    sources.insert(
        "demo/SecondaryTarget.java",
        r#"package demo;
public final class SecondaryTarget {
    public static int injectMe(int x) {
        Probe.mark("orig-secondary", x);
        return x + 6;
    }
    public static int overwriteMe(int x) {
        Probe.mark("orig-secondary-ow", x);
        return x;
    }
}
"#,
    );
    sources
}

fn parity_resources() -> [(&'static str, &'static [u8]); 2] {
    [
        (
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"string-targets","version":"1.0","mixins":["demo.mixins.json"]}"#,
        ),
        (
            "demo.mixins.json",
            br#"{
  "required": true,
  "package": "demo.mixin",
  "mixins": [
    "InternalMixin",
    "DottedMixin",
    "NestedInternalMixin",
    "NestedDottedMixin",
    "MixedMixin"
  ]
}"#,
        ),
    ]
}

#[test]
fn string_targets_match_value_targets_in_plans_and_execution() {
    if javac().is_none() {
        return;
    }
    let mut string_sources = parity_target_sources();
    string_sources.insert(
        "demo/mixin/InternalMixin.java",
        r#"package demo.mixin;
import demo.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(targets = {"demo/InternalTarget"})
public abstract class InternalMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-internal", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-internal", x);
        return x + 100;
    }
}
"#,
    );
    string_sources.insert(
        "demo/mixin/DottedMixin.java",
        r#"package demo.mixin;
import demo.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(targets = {"demo.DottedTarget"})
public abstract class DottedMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-dotted", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-dotted", x);
        return x + 200;
    }
}
"#,
    );
    string_sources.insert(
        "demo/mixin/NestedInternalMixin.java",
        r#"package demo.mixin;
import demo.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(targets = {"demo/Outer$Inner"})
public abstract class NestedInternalMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-inner", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-inner", x);
        return x + 300;
    }
}
"#,
    );
    string_sources.insert(
        "demo/mixin/NestedDottedMixin.java",
        r#"package demo.mixin;
import demo.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(targets = {"demo.Outer$Deep$Leaf"})
public abstract class NestedDottedMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-leaf", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-leaf", x);
        return x + 400;
    }
}
"#,
    );
    string_sources.insert(
        "demo/mixin/MixedMixin.java",
        r#"package demo.mixin;
import demo.PrimaryTarget;
import demo.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(value = {PrimaryTarget.class}, targets = {"demo.SecondaryTarget"})
public abstract class MixedMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-mixed", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-mixed", x);
        return x + 500;
    }
}
"#,
    );

    let mut value_sources = parity_target_sources();
    value_sources.insert(
        "demo/mixin/InternalMixin.java",
        r#"package demo.mixin;
import demo.InternalTarget;
import demo.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(value = {InternalTarget.class})
public abstract class InternalMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-internal", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-internal", x);
        return x + 100;
    }
}
"#,
    );
    value_sources.insert(
        "demo/mixin/DottedMixin.java",
        r#"package demo.mixin;
import demo.DottedTarget;
import demo.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(value = {DottedTarget.class})
public abstract class DottedMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-dotted", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-dotted", x);
        return x + 200;
    }
}
"#,
    );
    value_sources.insert(
        "demo/mixin/NestedInternalMixin.java",
        r#"package demo.mixin;
import demo.Outer;
import demo.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(value = {Outer.Inner.class})
public abstract class NestedInternalMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-inner", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-inner", x);
        return x + 300;
    }
}
"#,
    );
    value_sources.insert(
        "demo/mixin/NestedDottedMixin.java",
        r#"package demo.mixin;
import demo.Outer;
import demo.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(value = {Outer.Deep.Leaf.class})
public abstract class NestedDottedMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-leaf", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-leaf", x);
        return x + 400;
    }
}
"#,
    );
    value_sources.insert(
        "demo/mixin/MixedMixin.java",
        r#"package demo.mixin;
import demo.PrimaryTarget;
import demo.Probe;
import demo.SecondaryTarget;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(value = {PrimaryTarget.class, SecondaryTarget.class})
public abstract class MixedMixin {
    @Inject(method = "injectMe(I)I", at = @At("RETURN"))
    public static void onInject(int x, CallbackInfoReturnable<Integer> cir) {
        Probe.mark("inj-mixed", x);
    }

    @Overwrite
    public static int overwriteMe(int x) {
        Probe.mark("ow-mixed", x);
        return x + 500;
    }
}
"#,
    );

    let resources = parity_resources();
    let (_root_s, string_jar_path) = build_jar("string-parity", string_sources, &resources, &[]);
    let (_root_v, value_jar_path) = build_jar("value-parity", value_sources, &resources, &[]);

    let string_jar = NativeJar::from_path(&string_jar_path).unwrap();
    let value_jar = NativeJar::from_path(&value_jar_path).unwrap();

    let expected_owners = vec![
        "demo/DottedTarget",
        "demo/InternalTarget",
        "demo/Outer$Deep$Leaf",
        "demo/Outer$Inner",
        "demo/PrimaryTarget",
        "demo/SecondaryTarget",
    ];

    let string_injects = string_jar.mixin_injection_plans();
    let value_injects = value_jar.mixin_injection_plans();
    assert_eq!(
        string_injects
            .iter()
            .map(|p| p.target.owner.as_str())
            .collect::<Vec<_>>(),
        expected_owners,
        "every string/mixed target must produce an @Inject plan"
    );
    assert_eq!(string_injects, value_injects);

    let string_overwrites = string_jar.mixin_overwrite_plans();
    let value_overwrites = value_jar.mixin_overwrite_plans();
    assert_eq!(
        string_overwrites
            .iter()
            .map(|p| p.target.owner.as_str())
            .collect::<Vec<_>>(),
        expected_owners,
        "every string/mixed target must produce an @Overwrite plan"
    );
    assert_eq!(string_overwrites, value_overwrites);

    // Direct execution parity for both @Inject and @Overwrite across all 6 targets.
    for owner in &expected_owners {
        for method_name in ["injectMe", "overwriteMe"] {
            let target = MethodRef {
                owner: (*owner).to_owned(),
                name: method_name.to_owned(),
                descriptor: "(I)I".to_owned(),
            };
            let mut host_s = StdHost::new();
            let report_s = string_jar
                .execute_discovered_mixins(&target, None, &[Value::Int(10)], &mut host_s)
                .unwrap();
            let mut host_v = StdHost::new();
            let report_v = value_jar
                .execute_discovered_mixins(&target, None, &[Value::Int(10)], &mut host_v)
                .unwrap();
            assert_eq!(
                report_s.target_result, report_v.target_result,
                "result mismatch on {owner}#{method_name}"
            );
            assert_eq!(
                report_s.callback_results, report_v.callback_results,
                "callback_results mismatch on {owner}#{method_name}"
            );
            assert_eq!(
                probe_calls(&host_s),
                probe_calls(&host_v),
                "probe calls mismatch on {owner}#{method_name}"
            );
        }
    }

    // Load-time weave parity across all 6 targets.
    let weave_s = string_jar.plan_load_time_weave(MixinSide::Server);
    let weave_v = value_jar.plan_load_time_weave(MixinSide::Server);
    assert!(
        weave_s.skipped.is_empty(),
        "unexpected skipped plans: {:?}",
        weave_s.skipped
    );
    assert_eq!(weave_s.woven.len(), 12);
    assert_eq!(weave_s.woven, weave_v.woven);

    let woven_s = string_jar.with_woven_classes(&weave_s.classes).unwrap();
    let woven_v = value_jar.with_woven_classes(&weave_v.classes).unwrap();
    for owner in &expected_owners {
        for method_name in ["injectMe", "overwriteMe"] {
            let mut host_s = StdHost::new();
            let result_s = woven_s
                .invoke_method_with_args(
                    owner,
                    method_name,
                    "(I)I",
                    None,
                    &[Value::Int(7)],
                    &mut host_s,
                )
                .unwrap();
            let mut host_v = StdHost::new();
            let result_v = woven_v
                .invoke_method_with_args(
                    owner,
                    method_name,
                    "(I)I",
                    None,
                    &[Value::Int(7)],
                    &mut host_v,
                )
                .unwrap();
            assert_eq!(
                result_s, result_v,
                "woven result mismatch on {owner}#{method_name}"
            );
            assert_eq!(
                probe_calls(&host_s),
                probe_calls(&host_v),
                "woven probe calls mismatch on {owner}#{method_name}"
            );
        }
    }
}

#[test]
fn string_targets_cover_every_scanner_and_deduplicate_with_value() {
    if javac().is_none() {
        return;
    }
    let mut sources = mixin_annotation_stubs();
    sources.insert(
        "demo/AccessTarget.java",
        r#"package demo;
public final class AccessTarget {
    public static final class Inner {
        private int secret = 42;
        private int compute(int x) { return x + secret; }
    }
}
"#,
    );
    sources.insert(
        "demo/ScanTarget.java",
        r#"package demo;
public final class ScanTarget {
    public static int run(int x) {
        int local = x + 1;
        return Probe.bump(local);
    }
}
"#,
    );
    sources.insert(
        "demo/DedupeTarget.java",
        r#"package demo;
public final class DedupeTarget {
    public static int ping(int x) { return x; }
}
"#,
    );
    sources.insert(
        "demo/TagInterface.java",
        r#"package demo;
public interface TagInterface {
    int tagValue();
}
"#,
    );
    sources.insert(
        "demo/BrokenTarget.java",
        r#"package demo;
public final class BrokenTarget {
    public static int value() { return 1; }
}
"#,
    );
    sources.insert(
        "demo/mixin/AccessMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(targets = {"demo.AccessTarget$Inner"})
public interface AccessMixin {
    @Accessor("secret")
    int getSecret();

    @Invoker("compute")
    int invokeCompute(int x);
}
"#,
    );
    sources.insert(
        "demo/mixin/AnchorMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(targets = {"demo.ScanTarget"})
public abstract class AnchorMixin {
    @Redirect(method = "run(I)I", at = @At(value = "INVOKE", target = "Ldemo/Probe;bump(I)I"))
    private static int redirectBump(int x) {
        return x + 10;
    }
}
"#,
    );
    sources.insert(
        "demo/mixin/ModifyMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;
import org.spongepowered.asm.mixin.injection.ModifyVariable;

@Mixin(targets = {"demo/ScanTarget"})
public abstract class ModifyMixin {
    @ModifyArg(method = "run(I)I", at = @At(value = "INVOKE", target = "Ldemo/Probe;bump(I)I"), index = 0)
    private static int tweakArg(int x) {
        return x + 2;
    }

    @ModifyVariable(method = "run(I)I", at = @At("STORE"), ordinal = 0)
    private static int tweakLocal(int x) {
        return x + 3;
    }
}
"#,
    );
    sources.insert(
        "demo/mixin/DedupeMixin.java",
        r#"package demo.mixin;
import demo.DedupeTarget;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(
    value = {DedupeTarget.class},
    targets = {"demo.DedupeTarget", "demo/DedupeTarget", "Ldemo/DedupeTarget;"}
)
public abstract class DedupeMixin {
    @Inject(method = "ping(I)I", at = @At("HEAD"))
    public static void onPing(int x, CallbackInfoReturnable<Integer> cir) {}

    @Overwrite
    public static int ping(int x) { return x + 1; }
}
"#,
    );
    sources.insert(
        "demo/mixin/InterfaceMixin.java",
        r#"package demo.mixin;
import demo.TagInterface;
import org.spongepowered.asm.mixin.Mixin;

@Mixin(targets = {"net.minecraft.world.entity.LivingEntity"})
public abstract class InterfaceMixin implements TagInterface {
    @Override
    public int tagValue() { return 9; }
}
"#,
    );
    sources.insert(
        "demo/mixin/InvalidRequiredMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;

@Mixin(targets = {"demo.BrokenTarget"})
public abstract class InvalidRequiredMixin {
    public static int forbiddenNonPrivateStatic = 7;
}
"#,
    );

    let resources: [(&str, &[u8]); 2] = [
        (
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"string-scanners","version":"1.0","mixins":["scanners.mixins.json"]}"#,
        ),
        (
            "scanners.mixins.json",
            br#"{
  "required": true,
  "package": "demo.mixin",
  "mixins": [
    "AccessMixin",
    "AnchorMixin",
    "ModifyMixin",
    "DedupeMixin",
    "InterfaceMixin",
    "InvalidRequiredMixin"
  ]
}"#,
        ),
    ];

    let (_root, jar_path) = build_jar("all-scanners", sources, &resources, &[]);
    let jar = NativeJar::from_path(&jar_path).unwrap();

    // 1. @Accessor / @Invoker
    let accessors = jar.mixin_accessor_plans();
    assert_eq!(accessors.len(), 2, "accessor/invoker plans: {accessors:#?}");
    assert!(
        accessors
            .iter()
            .all(|plan| plan.target.owner == "demo/AccessTarget$Inner"),
        "expected normalized nested target owner: {accessors:#?}"
    );

    // 2. @Redirect / anchor
    let anchors = jar.mixin_anchor_plans();
    assert_eq!(anchors.len(), 1, "anchor plans: {anchors:#?}");
    assert_eq!(anchors[0].target.owner, "demo/ScanTarget");

    // 3. @ModifyArg
    let modify_args = jar.mixin_modify_arg_plans();
    assert_eq!(modify_args.len(), 1, "modify_arg plans: {modify_args:#?}");
    assert_eq!(modify_args[0].target.owner, "demo/ScanTarget");

    // 4. @ModifyVariable
    let modify_vars = jar.mixin_modify_variable_plans();
    assert_eq!(
        modify_vars.len(),
        1,
        "modify_variable plans: {modify_vars:#?}"
    );
    assert_eq!(modify_vars[0].target.owner, "demo/ScanTarget");

    // 5. Interface mixin targeting a host-modelled game class via dotted string
    let interfaces = jar.mixin_interface_plans();
    assert_eq!(interfaces.len(), 1, "interface plans: {interfaces:#?}");
    assert_eq!(
        interfaces[0].target,
        "net/minecraft/world/entity/LivingEntity"
    );

    // 6. Deduplication across value + dotted + internal + descriptor forms
    let dedupe_injects: Vec<_> = jar
        .mixin_injection_plans()
        .into_iter()
        .filter(|plan| plan.callback.owner == "demo/mixin/DedupeMixin")
        .collect();
    assert_eq!(
        dedupe_injects.len(),
        1,
        "deduped injects: {dedupe_injects:#?}"
    );
    let dedupe_overwrites: Vec<_> = jar
        .mixin_overwrite_plans()
        .into_iter()
        .filter(|plan| plan.callback.owner == "demo/mixin/DedupeMixin")
        .collect();
    assert_eq!(
        dedupe_overwrites.len(),
        1,
        "deduped overwrites: {dedupe_overwrites:#?}"
    );

    // 7. Required invalid mixin targeting via string targets refuses target load
    let weave = jar.plan_load_time_weave(MixinSide::Server);
    assert!(
        weave.skipped.iter().any(|row| {
            row.target.owner == "demo/BrokenTarget"
                && row.callback.owner == "demo/mixin/InvalidRequiredMixin"
                && matches!(row.reason, MixinSkipReason::RequiredMixinFailed(_))
        }),
        "expected RequiredMixinFailed for string-targeted invalid mixin: {:#?}",
        weave.skipped
    );
    let mut host = StdHost::new();
    let err = jar
        .invoke_method_with_args("demo/BrokenTarget", "value", "()I", None, &[], &mut host)
        .expect_err("required invalid string-targeted mixin must fail target class load");
    assert!(
        err.to_string().contains("demo/BrokenTarget"),
        "unexpected error: {err}"
    );
}

#[test]
fn unresolvable_string_target_matches_unresolvable_value_target_diagnostic() {
    if javac().is_none() {
        return;
    }
    let stub_sources = |sources: &mut BTreeMap<&'static str, &'static str>| {
        sources.insert(
            "demo/MissingTarget.java",
            r#"package demo;
public final class MissingTarget {
    public static void tick() {}
    public static int value() { return 0; }
}
"#,
        );
        sources.insert(
            "demo/MissingOuter.java",
            r#"package demo;
public final class MissingOuter {
    public static final class Inner {
        public static void tick() {}
        public static int value() { return 0; }
    }
}
"#,
        );
    };

    let mut string_sources = mixin_annotation_stubs();
    stub_sources(&mut string_sources);
    string_sources.insert(
        "demo/mixin/MissingMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(targets = {"demo.MissingTarget", "demo/MissingOuter$Inner"})
public abstract class MissingMixin {
    @Inject(method = "tick()V", at = @At("HEAD"))
    public static void onTick(CallbackInfo ci) {}

    @Overwrite
    public static int value() { return 1; }
}
"#,
    );

    let mut value_sources = mixin_annotation_stubs();
    stub_sources(&mut value_sources);
    value_sources.insert(
        "demo/mixin/MissingMixin.java",
        r#"package demo.mixin;
import demo.MissingOuter;
import demo.MissingTarget;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(value = {MissingTarget.class, MissingOuter.Inner.class})
public abstract class MissingMixin {
    @Inject(method = "tick()V", at = @At("HEAD"))
    public static void onTick(CallbackInfo ci) {}

    @Overwrite
    public static int value() { return 1; }
}
"#,
    );

    let resources: [(&str, &[u8]); 2] = [
        (
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"missing-targets","version":"1.0","mixins":["missing.mixins.json"]}"#,
        ),
        (
            "missing.mixins.json",
            br#"{"required":true,"package":"demo.mixin","mixins":["MissingMixin"]}"#,
        ),
    ];
    let excluded = [
        "demo/MissingTarget.class",
        "demo/MissingOuter.class",
        "demo/MissingOuter$Inner.class",
    ];

    let (_root_s, string_jar_path) =
        build_jar("missing-string", string_sources, &resources, &excluded);
    let (_root_v, value_jar_path) =
        build_jar("missing-value", value_sources, &resources, &excluded);

    let string_jar = NativeJar::from_path(&string_jar_path).unwrap();
    let value_jar = NativeJar::from_path(&value_jar_path).unwrap();

    assert_eq!(
        string_jar.mixin_injection_plans(),
        value_jar.mixin_injection_plans(),
        "unresolvable targets= must produce identical injection plans to value="
    );
    assert_eq!(
        string_jar.mixin_overwrite_plans(),
        value_jar.mixin_overwrite_plans(),
        "unresolvable targets= must produce identical overwrite plans to value="
    );
    assert_eq!(string_jar.mixin_injection_plans().len(), 2);
    assert_eq!(string_jar.mixin_overwrite_plans().len(), 2);

    let weave_s = string_jar.plan_load_time_weave(MixinSide::Server);
    let weave_v = value_jar.plan_load_time_weave(MixinSide::Server);
    assert_eq!(
        weave_s.skipped, weave_v.skipped,
        "unresolvable targets= must emit the exact same diagnostics as value="
    );
    assert_eq!(weave_s.skipped.len(), 4);
    assert!(
        weave_s
            .skipped
            .iter()
            .all(|row| row.reason == MixinSkipReason::TargetOutsideJar),
        "expected TargetOutsideJar diagnostics: {:#?}",
        weave_s.skipped
    );
}

#[test]
fn lithium_jar_string_targets_counts() {
    let Ok(path) = std::env::var("DECAF_LITHIUM_JAR") else {
        eprintln!("skipping lithium_jar_string_targets_counts: DECAF_LITHIUM_JAR is unset");
        return;
    };
    let jar = NativeJar::from_path(Path::new(&path)).unwrap();
    let five_classes = [
        "net/minecraft/world/level/block/ComposterBlock$InputContainer",
        "net/minecraft/world/level/block/ComposterBlock$EmptyContainer",
        "net/minecraft/world/level/block/ComposterBlock$OutputContainer",
        "net/minecraft/core/AxisCycle$2",
        "net/minecraft/core/AxisCycle$3",
    ];

    let overwrites = jar.mixin_overwrite_plans();
    let unresolved_overwrites = jar.unresolved_overwrite_plans();
    let injects = jar.mixin_injection_plans();
    let unresolved_injects = jar.unresolved_invoke_plans();
    let anchors = jar.mixin_anchor_plans();
    let unresolved_anchors = jar.unresolved_anchor_plans();
    let accessors = jar.mixin_accessor_plans();
    let modify_vars = jar.mixin_modify_variable_plans();
    let unresolved_modify_vars = jar.unresolved_modify_variable_plans();
    let extras = jar.mixin_extras_plans();

    let five_overwrites: Vec<_> = overwrites
        .iter()
        .filter(|plan| five_classes.contains(&plan.target.owner.as_str()))
        .collect();
    let five_injects: Vec<_> = injects
        .iter()
        .filter(|plan| five_classes.contains(&plan.target.owner.as_str()))
        .collect();

    eprintln!(
        "LITHIUM_COUNTS: overwrites={} (unresolved={}) five_overwrites={} injects={} (unresolved={}) five_injects={} anchors={} (unresolved={}) accessors={} modify_vars={} (unresolved={}) extras={}",
        overwrites.len(),
        unresolved_overwrites.len(),
        five_overwrites.len(),
        injects.len(),
        unresolved_injects.len(),
        five_injects.len(),
        anchors.len(),
        unresolved_anchors.len(),
        accessors.len(),
        modify_vars.len(),
        unresolved_modify_vars.len(),
        extras.len(),
    );
    for plan in &five_overwrites {
        eprintln!(
            "  FIVE_OVERWRITE: {}#{} <- {}#{}",
            plan.target.owner, plan.target.name, plan.callback.owner, plan.callback.name
        );
    }
    for plan in &five_injects {
        eprintln!(
            "  FIVE_INJECT: {}#{} <- {}#{}",
            plan.target.owner, plan.target.name, plan.callback.owner, plan.callback.name
        );
    }

    assert_eq!(
        overwrites.len(),
        97,
        "Lithium has 97 @Overwrite methods, got {}",
        overwrites.len()
    );
    assert_eq!(
        five_overwrites.len(),
        5,
        "expected 5 @Overwrite plans on the 5 targets= classes, got {}",
        five_overwrites.len()
    );
    assert_eq!(
        five_injects.len(),
        1,
        "expected 1 @Inject plan on the 5 targets= classes (ComposterBlock$InputContainer), got {}",
        five_injects.len()
    );
}

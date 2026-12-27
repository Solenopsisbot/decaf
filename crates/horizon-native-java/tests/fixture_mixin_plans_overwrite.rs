//! End-to-end `--mixin-plans` JSON probe fixtures for `@Overwrite` mixins.
//!
//! Each fixture compiles synthetic SpongePowered Mixin annotations and mixin
//! classes with `javac` (keeping `@Mixin` at `CLASS` retention and `@Overwrite`
//! at `RUNTIME` retention, matching real sponge-mixin) and runs the
//! `horizon-native-java --json --mixin-plans` binary against the built jar.

#[path = "support/scratch.rs"]
mod scratch;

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
public @interface Overwrite {
    boolean remap() default true;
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
    String[] method() default {};
    At[] at() default {};
}
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/injection/callback/CallbackInfo.java",
        r#"package org.spongepowered.asm.mixin.injection.callback;
public class CallbackInfo {}
"#,
    );
    sources
}

fn build_jar(
    name: &str,
    sources: BTreeMap<&str, &str>,
    exclude_classes: &[&str],
    mixin_classes: &[&str],
) -> (scratch::Scratch, PathBuf) {
    let root = scratch::Scratch::new(&format!("mixin-plans-overwrite-{name}"));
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
    let status = Command::new(javac().expect("build_jar is only called after javac()"))
        .arg("--release")
        .arg("17")
        .arg("-d")
        .arg(&classes)
        .args(paths)
        .status()
        .unwrap();
    assert!(status.success(), "javac failed for {name}");

    let jar_path = root.join(format!("{name}.jar"));
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar_path).unwrap());
    let options = SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", options).unwrap();
    zip.write_all(
        br#"{"schemaVersion":1,"id":"overwrite_probe_fixture","version":"1.0","mixins":["demo.mixins.json"]}"#,
    )
    .unwrap();
    let config = serde_json::json!({
        "required": true,
        "package": "demo.mixin",
        "mixins": mixin_classes,
    });
    zip.start_file("demo.mixins.json", options).unwrap();
    zip.write_all(config.to_string().as_bytes()).unwrap();
    for class in files_under(&classes) {
        let entry = class
            .strip_prefix(&classes)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if exclude_classes.contains(&entry.as_str()) {
            continue;
        }
        zip.start_file(entry, options).unwrap();
        zip.write_all(&fs::read(class).unwrap()).unwrap();
    }
    zip.finish().unwrap();
    (root, jar_path)
}

fn run_mixin_plans_probe(jar_path: &Path) -> serde_json::Value {
    let probe = env!("CARGO_BIN_EXE_horizon-native-java");
    let output = Command::new(probe)
        .args(["--json", "--mixin-plans", jar_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "probe failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn mixin_plans_json_reports_overwrite_members_for_external_target() {
    if javac().is_none() {
        eprintln!("skipping mixin_plans overwrite fixture: no JDK");
        return;
    }
    let mut sources = mixin_annotation_stubs();
    sources.insert(
        "demo/game/BlockPos.java",
        "package demo.game;\npublic class BlockPos {}\n",
    );
    sources.insert(
        "demo/game/BlockState.java",
        "package demo.game;\npublic class BlockState {}\n",
    );
    sources.insert(
        "demo/game/FluidState.java",
        "package demo.game;\npublic class FluidState {}\n",
    );
    sources.insert(
        "demo/game/RegionTarget.java",
        r#"package demo.game;
public class RegionTarget {
    public RegionTarget(BlockPos minPos, BlockPos maxPos) {}
    public BlockState getBlockState(BlockPos pos) { return null; }
    public FluidState getFluidState(BlockPos pos) { return null; }
}
"#,
    );
    sources.insert(
        "demo/mixin/RegionMixin.java",
        r#"package demo.mixin;
import demo.game.BlockPos;
import demo.game.BlockState;
import demo.game.FluidState;
import demo.game.RegionTarget;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(RegionTarget.class)
public abstract class RegionMixin {
    @Inject(method = "<init>(Ldemo/game/BlockPos;Ldemo/game/BlockPos;)V", at = @At("RETURN"))
    private void init(BlockPos minPos, BlockPos maxPos, CallbackInfo ci) {}

    @Overwrite
    public BlockState getBlockState(BlockPos pos) {
        return null;
    }

    @Overwrite
    public FluidState getFluidState(BlockPos pos) {
        return null;
    }
}
"#,
    );
    // Keep the target class outside the jar, matching a real mod mixing into a game class.
    let (root, jar_path) = build_jar(
        "external-target",
        sources,
        &["demo/game/RegionTarget.class"],
        &["RegionMixin"],
    );

    let report = run_mixin_plans_probe(&jar_path);
    assert_eq!(report["status"], "ok");

    let plans = report["plans"].as_array().unwrap();
    assert_eq!(plans.len(), 1, "only @Inject stays in plans: {plans:#?}");
    assert_eq!(plans[0]["method"], "<init>");

    let overwrites = report["overwrite_plans"].as_array().unwrap();
    assert_eq!(
        overwrites,
        &vec![
            serde_json::json!({
                "target": "demo/game/RegionTarget",
                "method": "getBlockState",
                "descriptor": "(Ldemo/game/BlockPos;)Ldemo/game/BlockState;",
                "method_descriptor": "(Ldemo/game/BlockPos;)Ldemo/game/BlockState;",
                "mixin": "demo/mixin/RegionMixin",
                "callback": "demo/mixin/RegionMixin#getBlockState",
                "callback_descriptor": "(Ldemo/game/BlockPos;)Ldemo/game/BlockState;",
            }),
            serde_json::json!({
                "target": "demo/game/RegionTarget",
                "method": "getFluidState",
                "descriptor": "(Ldemo/game/BlockPos;)Ldemo/game/FluidState;",
                "method_descriptor": "(Ldemo/game/BlockPos;)Ldemo/game/FluidState;",
                "mixin": "demo/mixin/RegionMixin",
                "callback": "demo/mixin/RegionMixin#getFluidState",
                "callback_descriptor": "(Ldemo/game/BlockPos;)Ldemo/game/FluidState;",
            }),
        ]
    );
    assert!(
        report["unresolved_overwrite_plans"]
            .as_array()
            .unwrap()
            .is_empty(),
        "unexpected unresolved overwrites: {:#?}",
        report["unresolved_overwrite_plans"]
    );

    let _ = fs::remove_dir_all(root);
}

#[test]
fn mixin_plans_json_reports_unresolved_overwrite_members_with_reasons() {
    if javac().is_none() {
        eprintln!("skipping mixin_plans unresolved overwrite fixture: no JDK");
        return;
    }
    let mut sources = mixin_annotation_stubs();
    sources.insert(
        "demo/InJarTarget.java",
        r#"package demo;
public class InJarTarget {
    public int compute(int x) { return x; }
    public int contested() { return 1; }
    public void bodiless() {}
}
"#,
    );
    sources.insert(
        "demo/mixin/MixedOverwriteMixin.java",
        r#"package demo.mixin;
import demo.InJarTarget;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;

@Mixin(InJarTarget.class)
public abstract class MixedOverwriteMixin {
    @Overwrite
    public int compute(int x) {
        return x + 1;
    }

    @Overwrite
    public void missing() {}

    @Overwrite
    public int compute(String wrong) {
        return 0;
    }

    @Overwrite
    public abstract void bodiless();

    @Overwrite
    public int contested() {
        return 2;
    }
}
"#,
    );
    sources.insert(
        "demo/mixin/CompetingOverwriteMixin.java",
        r#"package demo.mixin;
import demo.InJarTarget;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;

@Mixin(InJarTarget.class)
public abstract class CompetingOverwriteMixin {
    @Overwrite
    public int contested() {
        return 3;
    }
}
"#,
    );
    let (root, jar_path) = build_jar(
        "unresolved-overwrites",
        sources,
        &[],
        &["MixedOverwriteMixin", "CompetingOverwriteMixin"],
    );

    let report = run_mixin_plans_probe(&jar_path);
    assert_eq!(report["status"], "ok");

    let overwrites = report["overwrite_plans"].as_array().unwrap();
    assert_eq!(
        overwrites,
        &vec![serde_json::json!({
            "target": "demo/InJarTarget",
            "method": "compute",
            "descriptor": "(I)I",
            "method_descriptor": "(I)I",
            "mixin": "demo/mixin/MixedOverwriteMixin",
            "callback": "demo/mixin/MixedOverwriteMixin#compute",
            "callback_descriptor": "(I)I",
        })]
    );

    let unresolved = report["unresolved_overwrite_plans"].as_array().unwrap();
    assert_eq!(
        unresolved.len(),
        5,
        "unexpected unresolved: {unresolved:#?}"
    );
    assert!(unresolved.iter().any(|row| {
        row["target"] == "demo/InJarTarget"
            && row["method"] == "missing"
            && row["descriptor"] == "()V"
            && row["mixin"] == "demo/mixin/MixedOverwriteMixin"
            && row["callback"] == "demo/mixin/MixedOverwriteMixin#missing"
            && row["reason"]
                .as_str()
                .is_some_and(|r| r.contains("has no method named missing"))
    }));
    assert!(unresolved.iter().any(|row| {
        row["target"] == "demo/InJarTarget"
            && row["method"] == "compute"
            && row["mixin"] == "demo/mixin/MixedOverwriteMixin"
            && row["callback_descriptor"] == "(Ljava/lang/String;)I"
            && row["reason"]
                .as_str()
                .is_some_and(|r| r.contains("does not match any target"))
    }));
    assert!(unresolved.iter().any(|row| {
        row["target"] == "demo/InJarTarget"
            && row["method"] == "bodiless"
            && row["descriptor"] == "()V"
            && row["mixin"] == "demo/mixin/MixedOverwriteMixin"
            && row["reason"]
                .as_str()
                .is_some_and(|r| r.contains("has no body"))
    }));
    let contested = unresolved
        .iter()
        .filter(|row| row["method"] == "contested")
        .collect::<Vec<_>>();
    assert_eq!(contested.len(), 2, "both competing overwrites are reported");
    assert!(contested.iter().all(|row| {
        row["target"] == "demo/InJarTarget"
            && row["descriptor"] == "()I"
            && row["reason"]
                .as_str()
                .is_some_and(|r| r.contains("2 @Overwrite methods"))
    }));

    let _ = fs::remove_dir_all(root);
}

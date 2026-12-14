//! A generated two-level JiJ with a private static custom method, a repeated declaration,
//! an inherited initializer, and a side stage. Each step checks what the previous one did.
//! The tests after it pin three loads the loader must never answer silently.
use horizon_native_java::{MixinSide, MixinSkipReason, NativeJar, StdHost};
use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn work(name: &str) -> Work {
    let dir = std::env::temp_dir().join(format!("decaf-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    Work(dir)
}

fn jar(metadata: Value, files: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", opts).unwrap();
    zip.write_all(metadata.to_string().as_bytes()).unwrap();
    for (name, data) in files {
        zip.start_file(name, opts).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn write(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.to_path_buf()
}

fn class(dir: &Path, name: &str) -> Vec<u8> {
    fs::read(dir.join(name)).unwrap()
}

/// `javac` of `sources` into `out`, with the compiler's output on failure.
fn javac(flags: &[&str], sources: &[PathBuf], out: &Path) {
    let compiled = Command::new("javac")
        .args(flags)
        .arg("-d")
        .arg(out)
        .args(sources)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

/// The decaf runtime (`Entrypoints` and what it pulls in, H6's sandbox package included)
/// over stand-ins for the loader API, plus the directories a launch reads.
struct Runtime {
    /// The parent class path: runtime classes and the library shadows a mod may bundle.
    classes: PathBuf,
    /// Stand-in classes compiled for the fixture mods, in `classes` or in a jar.
    fixture: PathBuf,
    facts: PathBuf,
    tmp: PathBuf,
}

fn runtime(work: &Work) -> Runtime {
    let classes = work.0.join("rt");
    let fixture = work.0.join("fixture");
    fs::create_dir(&classes).unwrap();
    fs::create_dir(&fixture).unwrap();
    // The runtime compiles as scripts/build.sh does: the loader, H6's sandbox package and
    // the Fabric entrypoints, with the sandbox's own probe fixtures left out.
    let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt");
    let mut sources: Vec<PathBuf> = ["", "sandbox", "fabric", "mixin", "logging"]
        .into_iter()
        .flat_map(|dir| fs::read_dir(rt.join(dir)).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "java"))
        .collect();
    for (name, text) in [
        (
            "net/fabricmc/api/DedicatedServerModInitializer",
            "package net.fabricmc.api; public interface DedicatedServerModInitializer { void onInitializeServer(); }",
        ),
        (
            "net/fabricmc/loader/api/FabricLoader",
            r#"package net.fabricmc.loader.api;
          public interface FabricLoader {
            // One loader, as Fabric's `FabricLoaderImpl.INSTANCE` is: `Entrypoints` answers
            // only the loader `getInstance()` returns (realpack-r6).
            FabricLoader INSTANCE = new FabricLoader() {};
            static FabricLoader getInstance() { return INSTANCE; }
            default <T> java.util.List<T> getEntrypoints(String kind, Class<T> type) {
                throw new AssertionError("entrypoint query was not routed");
            }
          }"#,
        ),
        (
            "com/google/gson/Shadow",
            "package com.google.gson; public class Shadow {}",
        ),
        (
            "com/electronwill/nightconfig/core/Shadow",
            "package com.electronwill.nightconfig.core; public class Shadow {}",
        ),
        (
            "net/fabricmc/fabric/impl/Shadow",
            "package net.fabricmc.fabric.impl; public class Shadow {}",
        ),
    ] {
        sources.push(write(&work.0.join(format!("{name}.java")), text));
    }
    javac(&["--release", "25"], &sources, &classes);
    let facts = work.0.join("facts.txt");
    fs::write(&facts, "").unwrap();
    let tmp = work.0.join("tmp");
    fs::create_dir(&tmp).unwrap();
    Runtime {
        classes,
        fixture,
        facts,
        tmp,
    }
}

/// One `decaf-hotspot run`; `census` selects the `--facts-json` report.
fn launch(rt: &Runtime, jars: &[&Path], stage: &str, census: bool) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .env("TMPDIR", &rt.tmp)
        .args(["run", "--kind", stage, "--cp"])
        .arg(&rt.classes)
        .arg("--facts")
        .arg(&rt.facts)
        .env("DECAF_SPIKE_FACTS", "1")
        .args(jars);
    if census {
        command.arg("--facts-json");
    }
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !fs::read_dir(&rt.tmp)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("decaf-fabric-"))
    );
    serde_json::from_slice::<Value>(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
}

/// The census phase named `stage`.
fn phase<'a>(report: &'a Value, stage: &str) -> &'a Value {
    report["phases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["stage"] == stage)
        .unwrap_or_else(|| panic!("no {stage} phase: {report}"))
}

#[test]
fn selected_libraries_and_entrypoint_receivers_share_one_vm() {
    let work = work("entrypoint-fixture");
    let rt = runtime(&work);
    let classes = &rt.classes;
    let fixture = &rt.fixture;
    let stages = write(
        &work.0.join("Stages.java"),
        r#"
import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.loader.api.FabricLoader;
public class Stages {
    static Object queried;
    static int step;
    public static class Library {
        private Library() { throw new AssertionError("static target constructed"); }
        private static void start() {
            queried = FabricLoader.getInstance().getEntrypoints("server", DedicatedServerModInitializer.class).getFirst();
            if (queried != FabricLoader.getInstance().getEntrypoints("server", DedicatedServerModInitializer.class).getFirst())
                throw new AssertionError("second query constructed another receiver");
            // H6 answers a mod's resource lookups from its host model, so which loader
            // defined a class is checked by identity, never by the URL of its resource.
            for (Class<?> parent : new Class<?>[]{com.google.gson.Shadow.class, net.fabricmc.fabric.impl.Shadow.class})
                if (parent.getClassLoader() != FabricLoader.class.getClassLoader())
                    throw new AssertionError("mod shadowed host " + parent);
            // Night-config is no game library: a copy the mod bundles wins over the parent's.
            if (com.electronwill.nightconfig.core.Shadow.class.getClassLoader() != Library.class.getClassLoader())
                throw new AssertionError("parent shadowed a bundled library");
            if (++step != 1) throw new AssertionError();
        }
    }
    public static class Base {
        final int previous = step++;
        public void onInitialize() {
            if (previous != step - 1 || previous < 1 || previous > 2) throw new AssertionError();
        }
    }
    public static class Main extends Base {}
    public static class Side implements DedicatedServerModInitializer {
        public void onInitializeServer() { if (this != queried || ++step != 4) throw new AssertionError(); }
    }
    // A refused JDK call: H6 records the refusal even though the mod catches what it throws.
    public static void sandbox() { try { System.loadLibrary("decaf-fixture-absent"); } catch (Throwable ignored) {} }
    public static void custom() { if (++step != 5) throw new AssertionError(); }
}"#,
    );
    javac(&["-cp", classes.to_str().unwrap()], &[stages], fixture);
    // A regular selected mod wins over its parent shadow. Game libraries and Fabric API use the parent.
    fs::copy(
        fixture.join("Stages$Library.class"),
        classes.join("Stages$Library.class"),
    )
    .unwrap();
    let callback = write(
        &work.0.join("TargetMixin.java"),
        r#"
package hooks;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(demo.Target.class)
public class TargetMixin {
    @Inject(method = "run()V", at = @At("HEAD"))
    private static void before(CallbackInfo ci) { throw new IllegalStateException("woven callback"); }
}"#,
    );
    let annotations = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../horizon-native-java/tests/fixtures/host_values/p7/stubs");
    javac(
        &["-sourcepath", annotations.to_str().unwrap()],
        &[
            annotations.parent().unwrap().join("demo/Target.java"),
            callback,
        ],
        fixture,
    );
    let cross = write(
        &work.0.join("Cross.java"),
        "public class Cross { public static void run() { demo.Target.run(); } }",
    );
    javac(&["-cp", fixture.to_str().unwrap()], &[cross], fixture);
    let lib = jar(
        // realpack-r6: the mod declares the adapter its entrypoint names, as 0.20.1's setup needs.
        json!({"schemaVersion":1,"id":"lib","version":"1","languageAdapters":{"kotlin":"lib.KotlinAdapter"},
               "entrypoints":{"main":[{"value":"Stages$Library::start","adapter":"kotlin"}]}}),
        vec![(
            "Stages$Library.class",
            class(fixture, "Stages$Library.class"),
        )],
    );
    let middle = jar(
        json!({"schemaVersion":1,"id":"middle","version":"1","jars":[{"file":"shared/lib.jar"}]}),
        vec![("shared/lib.jar", lib)],
    );
    let root = jar(
        json!({"schemaVersion":1,"id":"root","version":"1","jars":[{"file":"inner/lib.jar"}],"depends":{"lib":"*"},
        "mixins":["hooks.json"], "entrypoints":{"main":["Stages$Main","Stages$Main"],
        "server":["Stages$Side"],"check":["Stages::custom"],"guard":["demo.Target::run"],"blocked":["Stages::sandbox"]}}),
        vec![
            ("inner/lib.jar", middle),
            ("Stages.class", class(fixture, "Stages.class")),
            (
                "com/google/gson/Shadow.class",
                class(classes, "com/google/gson/Shadow.class"),
            ),
            (
                "net/fabricmc/fabric/impl/Shadow.class",
                class(classes, "net/fabricmc/fabric/impl/Shadow.class"),
            ),
            (
                "com/electronwill/nightconfig/core/Shadow.class",
                class(classes, "com/electronwill/nightconfig/core/Shadow.class"),
            ),
            ("Stages$Main.class", class(fixture, "Stages$Main.class")),
            ("Stages$Base.class", class(fixture, "Stages$Base.class")),
            ("Stages$Side.class", class(fixture, "Stages$Side.class")),
            ("demo/Target.class", class(fixture, "demo/Target.class")),
            (
                "hooks/TargetMixin.class",
                class(fixture, "hooks/TargetMixin.class"),
            ),
            (
                "hooks.json",
                br#"{"package":"hooks","mixins":["TargetMixin"]}"#.to_vec(),
            ),
        ],
    );
    let path = work.0.join("root.jar");
    fs::write(&path, root).unwrap();
    let model = NativeJar::from_path(&path)
        .unwrap()
        .plan_load_time_weave(MixinSide::Server);
    assert!(
        model.classes.classes.contains_key("demo/Target"),
        "{model:?}"
    );
    let run = |jars: &[&Path], stage, census| launch(&rt, jars, stage, census);
    let report = run(&[&path], "main,server,check", false);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(
        report["entrypoint_stages"],
        json!(["main", "main", "main", "server", "check"])
    );
    let guard = run(&[&path], "guard", false);
    assert_eq!(guard["verdict"], "refused", "{guard}");
    assert_eq!(
        guard["unknown_host_calls"],
        json!([["demo/Target#<load>()V", 1]]),
        "{guard}"
    );
    assert_eq!(report["nested_entrypoints"], true);
    let census = run(&[&path], "guard", true);
    assert_eq!(census["nested_entrypoints"], false);
    assert_eq!(
        census["counted_calls"]["demo/Target#<load>()V"], 1,
        "{census}"
    );
    let blocked = run(&[&path], "blocked", false);
    assert_eq!(blocked["verdict"], "refused", "{blocked}");
    assert!(
        blocked["failed"][0]
            .as_str()
            .unwrap()
            .contains("java/lang/System#loadLibrary")
    );

    // The declaring jar and its nested target share no class bytes. Decaf identifies
    // the external weave explicitly. HotSpot permits the original class with a load count.
    let target = jar(
        json!({"schemaVersion":1,"id":"target","version":"1"}),
        vec![("demo/Target.class", class(fixture, "demo/Target.class"))],
    );
    let sibling = work.0.join("sibling.jar");
    fs::write(&sibling, &target).unwrap();
    let external = jar(
        json!({"schemaVersion":1,"id":"external","version":"1","mixins":["hooks.json"],
        "jars":[{"file":"target.jar"}],"entrypoints":{"check":["Cross::run"]}}),
        vec![
            ("target.jar", target),
            ("Cross.class", class(fixture, "Cross.class")),
            (
                "hooks/TargetMixin.class",
                class(fixture, "hooks/TargetMixin.class"),
            ),
            (
                "hooks.json",
                br#"{"package":"hooks","mixins":["TargetMixin"]}"#.to_vec(),
            ),
        ],
    );
    let external = {
        let p = work.0.join("external.jar");
        fs::write(&p, external).unwrap();
        p
    };
    let runner = NativeJar::from_path(&external).unwrap();
    assert!(
        runner
            .plan_load_time_weave(MixinSide::Server)
            .skipped
            .iter()
            .any(|row| row.target.owner == "demo/Target"
                && row.reason == MixinSkipReason::TargetOutsideJar)
    );
    let mut native_host = runner
        .try_seed_host(StdHost::with_counted_history())
        .unwrap();
    let native = runner.execute("Cross", Some("run"), "main", &mut native_host);
    assert!(native.is_ok(), "{native:?}");
    // #714: the interpreter weaves no mixin into a mod class, so a target in another jar
    // runs unwoven. Since `hotspot-gamemodels-r20` it counts that once, at the target's
    // first initialization, naming the config (`docs/hotspot/mixin.md`); HotSpot counts the
    // load below.
    assert_eq!(
        native_host.unknown_host_calls(),
        [("demo/Target#<mixin hooks.json>()V".to_owned(), 1)]
    );
    for roots in [
        &[external.as_path()][..],
        &[external.as_path(), sibling.as_path()][..],
    ] {
        let census = run(roots, "check", true);
        assert_eq!(census["verdict"], "hollow", "{census}");
        assert_eq!(
            census["counted_calls"]["demo/Target#<load>()V"], 1,
            "{census}"
        );
    }
}

/// A class on no path: the JVM raises `NoClassDefFoundError` where the bytecode resolves
/// it, and a mod may catch that. The absence is Decaf's, not necessarily the pack's, so
/// every such lookup counts one load of the missing class, caught or not, from a mod
/// package and from a parent-first game package alike.
#[test]
fn caught_no_class_def_found_error_counts_the_missing_class() {
    let work = work("ncdfe-fixture");
    let rt = runtime(&work);
    let stubs = work.0.join("stubs");
    fs::create_dir(&stubs).unwrap();
    let absent = [
        write(
            &work.0.join("com/example/missing/Api.java"),
            "package com.example.missing; public class Api { public static int call() { return 7; } }",
        ),
        write(
            &work.0.join("net/minecraft/world/level/NotInShims.java"),
            "package net.minecraft.world.level; public class NotInShims { public static int call() { return 7; } }",
        ),
    ];
    javac(&[], &absent, &stubs);
    let main = write(
        &work.0.join("n/Main.java"),
        r#"package n;
public class Main {
    public static int caught;
    public static void lib() {
        try { com.example.missing.Api.call(); }
        catch (NoClassDefFoundError e) { caught++; }
    }
    public static void game() {
        try { net.minecraft.world.level.NotInShims.call(); }
        catch (NoClassDefFoundError e) { caught++; }
    }
    public static void forname() {
        try { Class.forName("com.example.missing.Other", false, Main.class.getClassLoader()); }
        catch (ClassNotFoundException e) { caught++; }
    }
    public static void uncaught() { com.example.missing.Api.call(); }
}"#,
    );
    javac(&["-cp", stubs.to_str().unwrap()], &[main], &rt.fixture);
    // Only the mod's own class goes into the jars: the stand-ins stay the absent classes.
    let main_class = ("n/Main.class", class(&rt.fixture, "n/Main.class"));
    let caught = work.0.join("caught.jar");
    fs::write(
        &caught,
        jar(
            json!({"schemaVersion":1,"id":"ncdfe","version":"1","entrypoints":{"main":
                ["n.Main::lib", "n.Main::game", "n.Main::forname"]}}),
            vec![main_class.clone()],
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&caught], "main", true);
    assert_eq!(census["verdict"], "hollow", "{census}");
    assert_eq!(
        phase(&census, "entrypoints")["failures"],
        json!([]),
        "{census}"
    );
    assert_eq!(
        census["counted_calls"],
        json!({
            "com/example/missing/Api#<load>()V": 1,
            "net/minecraft/world/level/NotInShims#<load>()V": 1,
            "com/example/missing/Other#<load>()V": 1,
        }),
        "{census}"
    );
    // Uncaught, the same lookup fails the entrypoint; the load still counts.
    let uncaught = work.0.join("uncaught.jar");
    fs::write(
        &uncaught,
        jar(
            json!({"schemaVersion":1,"id":"ncdfe","version":"1","entrypoints":{"main":["n.Main::uncaught"]}}),
            vec![main_class],
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&uncaught], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    assert!(
        census["reason"]
            .as_str()
            .unwrap()
            .contains("java.lang.NoClassDefFoundError"),
        "{census}"
    );
    assert_eq!(
        census["counted_calls"],
        json!({"com/example/missing/Api#<load>()V": 1}),
        "{census}"
    );
}

/// A mixin config plugin's `onLoad` sets a static the entrypoint reads. The launcher
/// evaluates the plugin on the interpreter's host, so that static exists there and Java
/// initializes a second copy without it. The copy's load counts.
#[test]
fn mixin_config_plugin_state_counts_the_second_java_initialization() {
    let work = work("plugin-fixture");
    let rt = runtime(&work);
    let stubs = work.0.join("stubs");
    fs::create_dir(&stubs).unwrap();
    let api = [
        write(
            &work.0.join("org/objectweb/asm/tree/ClassNode.java"),
            "package org.objectweb.asm.tree; public class ClassNode {}",
        ),
        write(
            &work
                .0
                .join("org/spongepowered/asm/mixin/extensibility/IMixinInfo.java"),
            "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo {}",
        ),
        write(
            &work
                .0
                .join("org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin.java"),
            r#"package org.spongepowered.asm.mixin.extensibility;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
public interface IMixinConfigPlugin {
    void onLoad(String mixinPackage);
    String getRefMapperConfig();
    boolean shouldApplyMixin(String targetClassName, String mixinClassName);
    void acceptTargets(Set<String> myTargets, Set<String> otherTargets);
    List<String> getMixins();
    void preApply(String targetClassName, ClassNode targetClass, String mixinClassName, IMixinInfo mixinInfo);
    void postApply(String targetClassName, ClassNode targetClass, String mixinClassName, IMixinInfo mixinInfo);
}"#,
        ),
    ];
    javac(&[], &api, &stubs);
    let demo = [
        write(
            &work.0.join("demo/Main.java"),
            r#"package demo;
public final class Main {
    public static String CONFIG;
    public static void run() {
        if (CONFIG == null) throw new IllegalStateException("The mixin plugin did not initialize the config!");
    }
}"#,
        ),
        write(
            &work.0.join("demo/InitPlugin.java"),
            r#"package demo;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class InitPlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) { Main.CONFIG = "loaded " + mixinPackage; }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
        ),
    ];
    javac(&["-cp", stubs.to_str().unwrap()], &demo, &rt.fixture);
    let plugin = work.0.join("plugin.jar");
    fs::write(
        &plugin,
        jar(
            json!({"schemaVersion":1,"id":"plugdemo","version":"1","mixins":["init.mixins.json"],
                "entrypoints":{"main":["demo.Main::run"]}}),
            vec![
                ("demo/Main.class", class(&rt.fixture, "demo/Main.class")),
                (
                    "demo/InitPlugin.class",
                    class(&rt.fixture, "demo/InitPlugin.class"),
                ),
                (
                    "init.mixins.json",
                    br#"{"required":true,"package":"demo.mixin","plugin":"demo.InitPlugin","mixins":["LeaveMixin"]}"#.to_vec(),
                ),
            ],
        ),
    )
    .unwrap();
    // The plugin class is in the jar, so the launcher runs it before the entrypoint.
    let census = launch(&rt, &[&plugin], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    assert!(
        census["reason"]
            .as_str()
            .unwrap()
            .contains("mixin plugin did not initialize"),
        "{census}"
    );
    assert_eq!(
        census["counted_calls"],
        json!({"demo/Main#<load>()V": 1}),
        "{census}"
    );
}

/// A mixin the bounded weaver cannot weave targets a class of its own jar. Real Mixin
/// applies it, so loading the original class runs the wrong bytecode: that load counts
/// until H7 supplies the transformed bytes.
#[test]
fn rejected_weave_on_a_provider_class_counts_the_unwoven_load() {
    let work = work("unwoven-fixture");
    let rt = runtime(&work);
    let annotations = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../horizon-native-java/tests/fixtures/host_values/p7/stubs");
    let sources = [
        write(
            &work.0.join("demo/Target.java"),
            "package demo; public class Target { public static int count() { return 5; } }",
        ),
        write(
            &work.0.join("hooks2/CountMixin.java"),
            r#"package hooks2;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.Target.class)
public class CountMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
        write(
            &work.0.join("Cross2.java"),
            "public class Cross2 { public static int seen; public static void run() { seen = demo.Target.count(); } }",
        ),
    ];
    javac(
        &["-sourcepath", annotations.to_str().unwrap()],
        &sources,
        &rt.fixture,
    );
    let own = work.0.join("own.jar");
    fs::write(
        &own,
        jar(
            json!({"schemaVersion":1,"id":"own","version":"1","mixins":["h2.json"],"entrypoints":{"main":["Cross2::run"]}}),
            vec![
                ("demo/Target.class", class(&rt.fixture, "demo/Target.class")),
                ("Cross2.class", class(&rt.fixture, "Cross2.class")),
                (
                    "hooks2/CountMixin.class",
                    class(&rt.fixture, "hooks2/CountMixin.class"),
                ),
                (
                    "h2.json",
                    br#"{"package":"hooks2","mixins":["CountMixin"]}"#.to_vec(),
                ),
            ],
        ),
    )
    .unwrap();
    // A cancellable injection at the head of a value-returning method has no woven shape,
    // and nothing else in the jar needs a weave.
    let weave = NativeJar::from_path(&own)
        .unwrap()
        .plan_load_time_weave(MixinSide::Server);
    assert!(
        weave
            .skipped
            .iter()
            .any(|row| row.target.owner == "demo/Target"
                && row.reason == MixinSkipReason::Cancellable),
        "{weave:?}"
    );
    assert!(weave.classes.classes.is_empty(), "{weave:?}");
    let census = launch(&rt, &[&own], "main", true);
    assert_eq!(census["verdict"], "hollow", "{census}");
    assert_eq!(
        phase(&census, "entrypoints")["failures"],
        json!([]),
        "{census}"
    );
    assert_eq!(
        census["counted_calls"],
        json!({"demo/Target#<load>()V": 1}),
        "{census}"
    );
}

/// Fabric Loader resolves dependencies before it registers an entrypoint, so a mod whose
/// `depends` nothing answers stops the whole launch (`FabricLoaderImpl.load` ->
/// `ModResolver.resolve` -> `ModResolutionException`). The census must say so, with the
/// resolver's stage and the missing id, and not read as an absent entrypoint. This is the
/// shape of nine 7 December board jars (midnightlib, moreculling, lithium, ...).
#[test]
fn a_missing_dependency_refuses_with_its_stage_and_reason() {
    let work = work("missing-dependency");
    let rt = runtime(&work);
    let needy = work.0.join("needy.jar");
    // The mod declares the entrypoint the launch asks for, so "no entrypoint" would be wrong.
    fs::write(
        &needy,
        jar(
            json!({"schemaVersion":1,"id":"needy","version":"1","depends":{"cloth-config":"*"},
            "entrypoints":{"main":["Nothing"]}}),
            vec![],
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&needy], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    assert_eq!(census["stage"], "resolve", "{census}");
    // Fabric Loader 0.20.1's own message (`loader::real`).
    let reason = census["reason"].as_str().unwrap_or_default();
    assert!(
        reason.starts_with("Fabric Loader 0.20.1 refuses the mod set: ")
            && reason.contains(
                "Mod 'needy' (needy) 1 requires any version of cloth-config, which is missing!"
            ),
        "{census}"
    );
    assert_eq!(census["phases"], json!([]), "{census}");
    // The non-census report names the same stage and text.
    let report = launch(&rt, &[&needy], "main", false);
    assert_eq!(report["stage"], "resolve", "{report}");
    assert_eq!(report["error"], census["reason"], "{report}");

    // The resolver is satisfied by a sibling and the mod runs: dependencies a jar in the set
    // answers are not refusals.
    let lib = work.0.join("cloth.jar");
    fs::write(
        &lib,
        jar(
            json!({"schemaVersion":1,"id":"cloth-config","version":"1"}),
            vec![],
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&needy, &lib], "main", true);
    assert_eq!(census["stage"], Value::Null, "{census}");
    assert_ne!(census["reason"], "needy requires cloth-config", "{census}");

    // A set that resolves but names nothing for the side is the discovery refusal.
    let quiet = work.0.join("quiet.jar");
    fs::write(
        &quiet,
        jar(
            json!({"schemaVersion":1,"id":"quiet","version":"1","entrypoints":{"client":["Nothing"]}}),
            vec![],
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&quiet], "server", true);
    assert_eq!(census["stage"], "discover", "{census}");
    assert_eq!(census["reason"], "no server entrypoint", "{census}");
}

/// Realpack-r13: a facts file without the `# decaf-shims 1 <digest>` header is spike mode,
/// which rewrites every shim field to a `$g$` getter, listed or not. It loads only with the
/// explicit opt-in (`DECAF_SPIKE_FACTS=1`, which every other launch in this file sets for its
/// empty facts file). Without it the loader refuses at load, naming the file and the opt-in,
/// instead of a launch that later stops on `NoSuchMethodError` (`fabric_runes`, r11 and r12).
#[test]
fn headerless_facts_load_only_with_the_spike_opt_in() {
    let work = work("spike-opt-in");
    let rt = runtime(&work);
    let plain = work.0.join("plain.jar");
    fs::write(
        &plain,
        jar(
            json!({"schemaVersion":1,"id":"plain","version":"1","entrypoints":{"main":["Nothing"]}}),
            vec![],
        ),
    )
    .unwrap();
    // Opted in: the launch gets past the loader and runs (its one entrypoint class is missing).
    let census = launch(&rt, &[&plain], "main", true);
    assert_eq!(census["stage"], Value::Null, "{census}");

    // The same launch without the opt-in.
    let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .env("TMPDIR", &rt.tmp)
        .env_remove("DECAF_SPIKE_FACTS")
        .args(["run", "--kind", "main", "--cp"])
        .arg(&rt.classes)
        .arg("--facts")
        .arg(&rt.facts)
        .arg(&plain)
        .arg("--facts-json")
        .output()
        .unwrap();
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("has no '# decaf-shims 1 <digest>' header")
            && text.contains("DECAF_SPIKE_FACTS=1")
            && text.contains(&rt.facts.display().to_string()),
        "{text}"
    );
    let report = serde_json::from_slice::<Value>(&out.stdout).ok();
    assert!(
        !out.status.success() || report.is_some_and(|r| r["verdict"] == "refused"),
        "a headerless facts file without the opt-in must not launch: {text}"
    );
}

/// One census launch (`--facts-json`) with `DECAF_LAZY_JARS` set to `lazy`, answering the
/// report, whether or not the launch succeeded.
fn census_with(rt: &Runtime, jars: &[&Path], stage: &str, lazy: &str) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .env("TMPDIR", &rt.tmp)
        .env("DECAF_LAZY_JARS", lazy)
        .args(["run", "--kind", stage, "--cp"])
        .arg(&rt.classes)
        .arg("--facts")
        .arg(&rt.facts)
        .env("DECAF_SPIKE_FACTS", "1")
        .args(jars)
        .arg("--facts-json")
        .output()
        .unwrap();
    let mut report = serde_json::from_slice::<Value>(&out.stdout).unwrap_or_else(
        |e| json!({"unparsable": e.to_string(), "stderr": String::from_utf8_lossy(&out.stderr)}),
    );
    // Wall times differ from launch to launch; nothing else may.
    if let Some(report) = report.as_object_mut() {
        report.remove("timings_ms");
        report.remove("peak_rss_kib");
    }
    report
}

/// lazyjars: resolve keeps the pack's bytes on disk (`NativeJar::from_path_lazy`, and a nested
/// jar read again from its private copy with `NativeJar::from_bytes_on_disk`). A launch must
/// report exactly what the in-memory read reports: the same nested selection, the same
/// resources, the same refusal and, for a pack with broken jars, the same first error.
#[test]
fn a_lazy_pack_reports_what_an_in_memory_pack_reports() {
    let work = work("lazy-jars");
    let rt = runtime(&work);
    let filler = "lazyjars ".repeat(300).into_bytes();
    let library = jar(
        json!({"schemaVersion":1,"id":"lazylib","version":"1"}),
        vec![
            ("assets/lazylib/lang/en_us.json", filler.clone()),
            ("data/lazylib/tags/x.json", filler.clone()),
        ],
    );
    let root = work.0.join("root.jar");
    fs::write(
        &root,
        jar(
            json!({"schemaVersion":1,"id":"lazyroot","version":"1","depends":{"lazylib":"*"},
                "jars":[{"file":"META-INF/jars/lazylib.jar"}],
                "entrypoints":{"main":["Nothing"]}}),
            vec![
                ("META-INF/jars/lazylib.jar", library),
                ("assets/lazyroot/textures/a.png", filler.clone()),
            ],
        ),
    )
    .unwrap();
    let eager = census_with(&rt, &[&root], "main", "off");
    let lazy = census_with(&rt, &[&root], "main", "on");
    assert!(eager.get("unparsable").is_none(), "{eager}");
    // The nested library resolved (no "requires lazylib" refusal) on both.
    assert_ne!(eager["stage"], "resolve", "{eager}");
    assert_eq!(lazy, eager);

    // Two jars that fail to read: the first in path order is reported, lazily or not, and
    // a jar's own first bad class is the one named.
    let mut bad_magic = vec![0u8; 400];
    bad_magic[..4].copy_from_slice(&[0xCA, 0xFE, 0xBA, 0xBF]);
    let mut short = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 52];
    short.extend_from_slice(&filler[..300]);
    let first = work.0.join("first.jar");
    let second = work.0.join("second.jar");
    fs::write(
        &first,
        jar(
            json!({"schemaVersion":1,"id":"first","version":"1","entrypoints":{"main":["Nothing"]}}),
            vec![
                ("a/Short.class", short),
                ("a/Magic.class", bad_magic.clone()),
            ],
        ),
    )
    .unwrap();
    fs::write(
        &second,
        jar(
            json!({"schemaVersion":1,"id":"second","version":"1","entrypoints":{"main":["Nothing"]}}),
            vec![("b/Magic.class", bad_magic)],
        ),
    )
    .unwrap();
    for order in [[&first, &second], [&second, &first]] {
        let jars: Vec<&Path> = order.iter().map(|p| p.as_path()).collect();
        let eager = census_with(&rt, &jars, "main", "off");
        let lazy = census_with(&rt, &jars, "main", "on");
        assert_eq!(eager["verdict"], "refused", "{eager}");
        assert!(
            eager["reason"]
                .as_str()
                .is_some_and(|r| r.starts_with(&order[0].display().to_string())),
            "{eager}"
        );
        assert_eq!(lazy, eager);
    }
}

/// One `decaf-hotspot run` (`census` selects `--facts-json`) during which `change` runs once
/// resolve has read every root jar and before the JVM runs any entrypoint: resolve's last
/// disk write, the private archive directory in the launch's `TMPDIR`, marks the point, and
/// creating the JVM takes far longer than `change` does.
fn launch_changing(
    rt: &Runtime,
    jars: &[&Path],
    stage: &str,
    census: bool,
    change: impl FnOnce(),
) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .env("TMPDIR", &rt.tmp)
        .args(["run", "--kind", stage, "--cp"])
        .arg(&rt.classes)
        .arg("--facts")
        .arg(&rt.facts)
        .env("DECAF_SPIKE_FACTS", "1")
        .args(jars)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if census {
        command.arg("--facts-json");
    }
    let mut child = command.spawn().unwrap();
    let started = std::time::Instant::now();
    loop {
        let resolved = fs::read_dir(&rt.tmp)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("decaf-fabric-"));
        if resolved {
            break;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "the launch ended before resolve was seen"
        );
        assert!(started.elapsed().as_secs() < 120, "resolve never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    change();
    assert!(
        child.try_wait().unwrap().is_none(),
        "the change landed after the launch ended"
    );
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice::<Value>(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
}

/// lazyjars fix round (#1, #2, #8): a real entrypoint reads a disk-backed resource of its own
/// jar, then one of a library jar that changed on disk after resolve read it, and catches
/// `Throwable` around that. The read is refused, not answered with the new bytes; the
/// refusal poisons the bridge session, so the entrypoint's next model read is refused too;
/// and however much the mod catches, the launch is not clean: both reports count the
/// refusals under their own keys and the stage guard fails the entrypoint that met them.
/// The same pack, unchanged, runs clean, so none of that is the fixture's own doing.
#[test]
fn a_jar_changed_on_disk_mid_launch_is_refused_and_counted_even_when_caught() {
    let work = work("lazy-changed");
    let rt = runtime(&work);
    let text = "lazyjars-resource ".repeat(40); // 720 bytes: kept on disk, not in memory
    let main = write(
        &work.0.join("m/Main.java"),
        r#"package m;
public class Main {
    static final String EXPECTED = "lazyjars-resource ".repeat(40);
    static String read(String path) throws Exception {
        try (var in = Main.class.getResourceAsStream(path)) {
            return in == null ? null : new String(in.readAllBytes(), java.nio.charset.StandardCharsets.UTF_8);
        }
    }
    public static void own() throws Exception {
        String text = read("/assets/lazymain/big.txt");
        if (!EXPECTED.equals(text)) throw new IllegalStateException("own resource: " + text);
    }
    public static void library() {
        try { read("/assets/lazylib/big.txt"); } catch (Throwable caught) {}
        try { read("/assets/lazymain/big.txt"); } catch (Throwable caught) {}
    }
}"#,
    );
    javac(&["--release", "21"], &[main], &rt.fixture);
    let main_jar = work.0.join("main.jar");
    fs::write(
        &main_jar,
        jar(
            json!({"schemaVersion":1,"id":"lazymain","version":"1",
                "entrypoints":{"main":["m.Main::own", "m.Main::library"]}}),
            vec![
                ("m/Main.class", class(&rt.fixture, "m/Main.class")),
                ("assets/lazymain/big.txt", text.clone().into_bytes()),
            ],
        ),
    )
    .unwrap();
    // The library's resource is stored (not deflated), so the change below can find it.
    let lib_bytes = {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"lazylib","version":"1"}"#)
            .unwrap();
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("assets/lazylib/big.txt", stored).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    };
    let lib = work.0.join("lib.jar");
    // Rewrite `lib.jar` in place at the same length, its resource's stored bytes changed, and
    // its modification time moved (a same-tick write may not move it; the CRC-32 check would
    // still refuse, this just keeps the test independent of the file system's clock).
    let change = || {
        let mut changed = lib_bytes.clone();
        let at = changed
            .windows(8)
            .rposition(|w| w == b"resource")
            .expect("the resource is stored, not deflated");
        changed[at] ^= 0x20;
        let mut file = fs::File::options().write(true).open(&lib).unwrap();
        file.write_all(&changed).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(7))
            .unwrap();
    };
    let jars: [&Path; 2] = [&main_jar, &lib];

    // Unchanged: clean, nothing counted.
    fs::write(&lib, &lib_bytes).unwrap();
    let census = launch(&rt, &jars, "main", true);
    assert_eq!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");

    // Changed mid-launch, census report.
    fs::write(&lib, &lib_bytes).unwrap();
    let census = launch_changing(&rt, &jars, "main", true, change);
    assert_ne!(census["verdict"], "ran-clean", "{census}");
    let counted = &census["counted_calls"];
    assert_eq!(
        counted["decaf: jar file changed on disk after resolve; bridge session poisoned"], 1,
        "{census}"
    );
    assert_eq!(
        counted["decaf: call refused, bridge session poisoned by an earlier panic"], 1,
        "the next model read in the session is refused and counted: {census}"
    );
    // The stage guard fails the entrypoint that caught the refusal (failures name the class,
    // not the method), and only that one: `own` read its own unchanged jar.
    let failures = phase(&census, "entrypoints")["failures"]
        .as_array()
        .unwrap();
    assert_eq!(failures.len(), 1, "{census}");
    let failure = failures[0].as_str().unwrap();
    assert!(
        failure.starts_with("main m.Main: decaf: jar file changed on disk after resolve")
            && failure.contains("lib.jar"),
        "{census}"
    );

    // Changed mid-launch, the CLI's own report.
    fs::write(&lib, &lib_bytes).unwrap();
    let report = launch_changing(&rt, &jars, "main", false, change);
    assert_ne!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(report["timing"]["jar_source_refusals"], 1, "{report}");
    assert!(
        report["bridge_poisoned"]
            .as_str()
            .is_some_and(|why| why.contains("lib.jar")),
        "{report}"
    );
}

/// hotspot-compat: the charset members `Policy` passes (JEI's config library asks
/// `StandardCharsets.UTF_8.newEncoder().canEncode(s)`, NoChatReports logs
/// `Charset.defaultCharset().displayName()`) answer what JDK 25 answers, with nothing counted.
/// The expected answers come from running the same class on the plain JDK first, which also
/// checks that every JDK charset's `displayName` is its `name()` in every locale (so the
/// answer does not depend on the host's locale). The members that stay counted are counted,
/// and a counted call that would hand a mod a `Charset` or an encoder refuses at return.
#[test]
fn charset_transcoding_answers_the_jdk_and_provider_reads_still_count() {
    let work = work("charset-fixture");
    let rt = runtime(&work);
    let answers = write(
        &work.0.join("n/Charsets.java"),
        r#"package n;
import java.nio.charset.*;
public class Charsets {
    public static String answers() {
        Charset utf8 = StandardCharsets.UTF_8, ascii = StandardCharsets.US_ASCII;
        CharsetEncoder encoder = utf8.newEncoder(), narrow = ascii.newEncoder();
        CharsetDecoder decoder = StandardCharsets.UTF_16.newDecoder();
        return Charset.defaultCharset().displayName() + "|" + utf8.displayName()
                + "|" + StandardCharsets.ISO_8859_1.displayName(java.util.Locale.GERMAN)
                + "|" + encoder.canEncode("héllo ☃") + "|" + encoder.canEncode('\ud800')
                + "|" + narrow.canEncode("héllo") + "|" + narrow.canEncode('a')
                + "|" + encoder.isLegalReplacement(new byte[] {63})
                + "|" + narrow.isLegalReplacement(new byte[] {(byte) 0xff})
                + "|" + (encoder.malformedInputAction() == CodingErrorAction.REPORT)
                + "|" + (decoder.unmappableCharacterAction() == CodingErrorAction.REPORT)
                + "|" + decoder.isAutoDetecting() + "|" + utf8.contains(ascii) + "|" + ascii.contains(utf8)
                + "|" + utf8.canEncode() + "|" + utf8.name() + "|" + ascii.isRegistered()
                + "|" + utf8.aliases().contains("UTF8");
    }
    public static void main(String[] args) {
        int checked = 0;
        for (Charset charset : Charset.availableCharsets().values()) {
            if (!charset.displayName().equals(charset.name())) throw new AssertionError(charset.name());
            for (java.util.Locale locale : java.util.Locale.getAvailableLocales()) {
                if (!charset.displayName(locale).equals(charset.name())) {
                    throw new AssertionError(charset.name() + " in " + locale);
                }
                checked++;
            }
        }
        System.out.println(checked);
        System.out.println(answers());
    }
}"#,
    );
    javac(&["--release", "25"], &[answers], &rt.fixture);
    let oracle = Command::new("java")
        .arg("-cp")
        .arg(&rt.fixture)
        .arg("n.Charsets")
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let oracle = String::from_utf8(oracle.stdout).unwrap();
    let mut lines = oracle.lines();
    let checked: usize = lines.next().unwrap().parse().unwrap();
    assert!(
        checked > 10_000,
        "displayName checked in only {checked} pairs"
    );
    let expected = lines.next().unwrap().to_string();
    // The JDK's own answers, not this test's guesses: pin a few so a wrong oracle shows.
    assert!(
        expected.starts_with("UTF-8|UTF-8|ISO-8859-1|true|false|false|true|true|false|true|"),
        "{expected}"
    );
    let main = write(
        &work.0.join("n/Main.java"),
        &format!(
            r#"package n;
import java.nio.charset.*;
public class Main {{
    public static Object kept;
    public static boolean supported;
    public static void run() {{
        String answers = Charsets.answers();
        if (!answers.equals({expected:?})) throw new AssertionError(answers);
    }}
    public static void counted() {{
        supported = Charset.isSupported("UTF-8");
        kept = Charset.availableCharsets();
        kept = StandardCharsets.UTF_8.compareTo(StandardCharsets.US_ASCII) + "|"
                + StandardCharsets.UTF_8.newEncoder().maxBytesPerChar();
    }}
    public static void forName() {{ kept = Charset.forName("UTF-8"); }}
    public static void reset() {{ kept = StandardCharsets.UTF_8.newEncoder().reset(); }}
}}"#
        ),
    );
    javac(&["-cp", rt.fixture.to_str().unwrap()], &[main], &rt.fixture);
    let classes = || {
        vec![
            ("n/Main.class", class(&rt.fixture, "n/Main.class")),
            ("n/Charsets.class", class(&rt.fixture, "n/Charsets.class")),
        ]
    };
    let mod_jar = |file: &str, entry: &str| {
        let path = work.0.join(file);
        fs::write(
            &path,
            jar(
                json!({"schemaVersion":1,"id":"charsets","version":"1","entrypoints":{"main":[entry]}}),
                classes(),
            ),
        )
        .unwrap();
        path
    };

    let exact = mod_jar("exact.jar", "n.Main::run");
    let census = launch(&rt, &[&exact], "main", true);
    assert_eq!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");

    // Provider reads and the members outside the allow-list stay counted.
    let counted = mod_jar("counted.jar", "n.Main::counted");
    let census = launch(&rt, &[&counted], "main", true);
    assert_eq!(census["verdict"], "hollow", "{census}");
    assert_eq!(
        census["counted_calls"],
        json!({
            "java/nio/charset/Charset#isSupported(Ljava/lang/String;)Z": 1,
            "java/nio/charset/Charset#availableCharsets()Ljava/util/SortedMap;": 1,
            "java/nio/charset/Charset#compareTo(Ljava/nio/charset/Charset;)I": 1,
            "java/nio/charset/CharsetEncoder#maxBytesPerChar()F": 1,
        }),
        "{census}"
    );

    // A counted call declared to return a Charset or an encoder has no placeholder (both
    // types have instance fields and final methods), so it refuses at return: the passed
    // members never see anything but a real JDK object.
    for (file, entry, call) in [
        (
            "forname.jar",
            "n.Main::forName",
            "java/nio/charset/Charset#forName(Ljava/lang/String;)Ljava/nio/charset/Charset;",
        ),
        (
            "reset.jar",
            "n.Main::reset",
            "java/nio/charset/CharsetEncoder#reset()Ljava/nio/charset/CharsetEncoder;",
        ),
    ] {
        let refused = mod_jar(file, entry);
        let census = launch(&rt, &[&refused], "main", true);
        assert_eq!(census["verdict"], "refused", "{census}");
        let mut only = serde_json::Map::new();
        only.insert(call.to_string(), json!(1));
        assert_eq!(census["counted_calls"], Value::Object(only), "{census}");
        assert!(
            census["reason"]
                .as_str()
                .is_some_and(|why| why.contains(&format!(
                    "unknown value from counted host call {call} was used"
                ))),
            "{census}"
        );
    }
}

/// Realpack-r14 (docs/hotspot/parity.md, "Charset transcoding"): nightconfig 3.6's
/// `WriteAsyncFileConfig.save` (Iceberg, GlitchCore, c2me...) encodes its text with
/// `charset.encode(CharBuffer.wrap(chars))`, which zfastnoise's Mixin plugin reaches through
/// zconfig. On a JDK charset that is the JDK's encoder (malformed and unmappable input replaced)
/// over a JDK buffer, so `Boundary` passes it. A mod `Charset` subclass, whose coders would be
/// the mod's, is refused at its constructor, and the `String` overload stays counted. The expected bytes come from
/// running the same class on the plain JDK first: wrapped strings, arrays, a `StringBuilder` and
/// a mod `CharSequence` (nightconfig's `CharsWrapper` shape), each through UTF-8, UTF-16,
/// US-ASCII, ISO-8859-1 and UTF-16LE, with a lone surrogate and characters ASCII cannot map.
#[test]
fn charset_encode_of_a_char_buffer_answers_the_jdk_on_jdk_charsets() {
    let work = work("charset-encode-fixture");
    let rt = runtime(&work);
    let chars = write(
        &work.0.join("n/Chars.java"),
        r#"package n;
/** A mod CharSequence over a char array, as nightconfig's CharsWrapper. */
public class Chars implements CharSequence {
    private final char[] chars;
    public Chars(String text) { chars = text.toCharArray(); }
    public int length() { return chars.length; }
    public char charAt(int index) { return chars[index]; }
    public CharSequence subSequence(int start, int end) {
        return new Chars(new String(chars, start, end - start));
    }
    public String toString() { return new String(chars); }
}"#,
    );
    let encodes = write(
        &work.0.join("n/Encodes.java"),
        r#"package n;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.*;
public class Encodes {
    static String hex(ByteBuffer bytes) {
        StringBuilder out = new StringBuilder();
        out.append(bytes.position()).append('/').append(bytes.limit()).append(':');
        while (bytes.hasRemaining()) out.append(String.format("%02x", bytes.get() & 0xff));
        return out.toString();
    }
    public static String answers() {
        Charset[] charsets = {StandardCharsets.UTF_8, StandardCharsets.UTF_16, StandardCharsets.US_ASCII,
                StandardCharsets.ISO_8859_1, StandardCharsets.UTF_16LE};
        String[] texts = {"", "key = \"value\"\n# comment\n", "héllo ☃ 😀", "lone \ud800 end"};
        StringBuilder out = new StringBuilder();
        for (Charset charset : charsets) {
            for (String text : texts) {
                out.append(hex(charset.encode(CharBuffer.wrap(text)))).append('|');
                out.append(hex(charset.encode(CharBuffer.wrap(text.toCharArray())))).append('|');
                out.append(hex(charset.encode(CharBuffer.wrap(new StringBuilder(text))))).append('|');
                out.append(hex(charset.encode(CharBuffer.wrap(new Chars(text))))).append('|');
                CharBuffer partial = CharBuffer.wrap(text + "tail");
                partial.position(Math.min(2, text.length()));
                ByteBuffer bytes = charset.encode(partial);
                out.append(partial.remaining()).append(',').append(bytes.isDirect())
                        .append(',').append(bytes.isReadOnly()).append(',').append(hex(bytes)).append(';');
            }
        }
        return out.toString();
    }
    public static void main(String[] args) { System.out.println(answers()); }
}"#,
    );
    javac(&["--release", "25"], &[chars, encodes], &rt.fixture);
    let oracle = Command::new("java")
        .arg("-cp")
        .arg(&rt.fixture)
        .arg("n.Encodes")
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let expected = String::from_utf8(oracle.stdout).unwrap().trim().to_string();
    // The JDK's own answers, not this test's guesses: an empty UTF-8 text is no bytes, UTF-16
    // writes its byte-order mark, and US-ASCII replaces what it cannot map with '?' (3f).
    assert!(expected.starts_with("0/0:|0/0:|0/0:|0/0:|"), "{expected}");
    // UTF-16's encoding of "key = ..." starts with the mark, then big-endian "key".
    assert!(expected.contains(":feff006b00650079"), "{expected}");
    assert!(expected.contains("683f6c6c6f203f203f"), "{expected}");
    let main = write(
        &work.0.join("n/Main.java"),
        &format!(
            r#"package n;
import java.nio.CharBuffer;
import java.nio.charset.*;
public class Main {{
    public static Object kept;
    public static void run() {{
        String answers = Encodes.answers();
        if (!answers.equals({expected:?})) throw new AssertionError(answers);
    }}
    /** A mod charset: its coders are the mod's. HotSpot refuses its constructor. */
    static final class Rot extends Charset {{
        Rot() {{ super("x-decaf-rot", new String[0]); }}
        public boolean contains(Charset other) {{ return other == this; }}
        public CharsetDecoder newDecoder() {{ return StandardCharsets.ISO_8859_1.newDecoder(); }}
        public CharsetEncoder newEncoder() {{ return StandardCharsets.ISO_8859_1.newEncoder(); }}
    }}
    public static void modCharset() {{ kept = new Rot().encode(CharBuffer.wrap("abc")); }}
    public static void string() {{ kept = StandardCharsets.UTF_8.encode("abc"); }}
}}"#
        ),
    );
    javac(&["-cp", rt.fixture.to_str().unwrap()], &[main], &rt.fixture);
    let classes = || {
        [
            "n/Main.class",
            "n/Main$Rot.class",
            "n/Encodes.class",
            "n/Chars.class",
        ]
        .into_iter()
        .map(|name| (name, class(&rt.fixture, name)))
        .collect::<Vec<_>>()
    };
    let mod_jar = |file: &str, entry: &str| {
        let path = work.0.join(file);
        fs::write(
            &path,
            jar(
                json!({"schemaVersion":1,"id":"encodes","version":"1","entrypoints":{"main":[entry]}}),
                classes(),
            ),
        )
        .unwrap();
        path
    };

    let exact = mod_jar("exact.jar", "n.Main::run");
    let census = launch(&rt, &[&exact], "main", true);
    assert_eq!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");

    // A mod `Charset` subclass never reaches `encode`: its constructor is refused, so the
    // guard's mod-receiver branch is a backstop (nightconfig's own `CharsetUnicodeBom` is such a
    // subclass).
    let modded = mod_jar("mod-charset.jar", "n.Main::modCharset");
    let census = launch(&rt, &[&modded], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");
    assert!(
        census["bridge_diagnostics"]
            .to_string()
            .contains("java/nio/charset/Charset#<init>(Ljava/lang/String;[Ljava/lang/String;)V"),
        "{census}"
    );

    // The String overload stays counted.
    let string = mod_jar("string.jar", "n.Main::string");
    let census = launch(&rt, &[&string], "main", true);
    assert_ne!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(
        census["counted_calls"],
        json!({"java/nio/charset/Charset#encode(Ljava/lang/String;)Ljava/nio/ByteBuffer;": 1}),
        "{census}"
    );
}

/// The nightconfig classes of `DECAF_NIGHTCONFIG_JAR`, byte for byte, or None when it is unset.
/// It is a path list: `scripts/fetch_nightconfig.sh` sets nightconfig 3.6.5's `core` and `toml`
/// jars from Maven Central (their classes are byte-identical to the copy the pack's Iceberg
/// 1.4.3.1 ships); a single jar such as Iceberg's works too.
fn nightconfig_classes() -> Option<Vec<(String, Vec<u8>)>> {
    let Some(paths) = std::env::var_os("DECAF_NIGHTCONFIG_JAR") else {
        // Review F2: `scripts/build.sh` sets it (`fetch_nightconfig.sh`), so under the
        // REQUIRE flags a missing jar is a failure, not a skip.
        assert!(
            std::env::var_os("DECAF_REQUIRE_MIXIN").is_none()
                && std::env::var_os("DECAF_REQUIRE_NIGHTCONFIG").is_none(),
            "DECAF_NIGHTCONFIG_JAR is unset; source scripts/build.sh"
        );
        eprintln!("skipped: DECAF_NIGHTCONFIG_JAR is unset");
        return None;
    };
    let mut classes = Vec::new();
    for path in std::env::split_paths(&paths) {
        let mut archive = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if name.starts_with("com/electronwill/nightconfig/") && name.ends_with(".class") {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                classes.push((name, bytes));
            }
        }
    }
    assert!(
        classes
            .iter()
            .any(|(name, _)| name.ends_with("WriteAsyncFileConfig$WriteCompletedHandler.class")),
        "no nightconfig 3.6 in DECAF_NIGHTCONFIG_JAR"
    );
    Some(classes)
}

/// Realpack-r16 (docs/hotspot/sandbox.md, "Asynchronous file writes"): nightconfig 3.6's
/// `WriteAsyncFileConfig.save` writes through `AsynchronousFileChannel`, as zfastnoise's Mixin
/// plugin does through zconfig. `open` answers a stand-in over the file model, the bytes reach
/// the model at `write`, and nightconfig's own completion handler is deferred until the calling
/// thread holds nothing it needs: never inside the caller's `synchronized (channelGuard)`.
///
/// The expected answers come from the same class on the plain JDK first (the suite runs under
/// `unshare -rn`): `open`'s two option sets (a missing file created, contents kept, truncated),
/// a missing parent, a directory and a file as the parent, `size`, `close` twice, `size` after `close`, and
/// nightconfig's REPLACE and APPEND saves read back. The last line is the ordering: inside the
/// block, after `save`, the caller still sees the channel `save` opened, and swaps the field for
/// another channel; the handler, which runs after the block, closes that one. A handler run
/// inline (before `write` returns) would see neither.
#[test]
fn nightconfig_async_save_defers_its_handler_past_the_callers_lock() {
    let Some(nightconfig) = nightconfig_classes() else {
        return;
    };
    let work = work("async-files");
    let rt = runtime(&work);
    let lib = work.0.join("nightconfig");
    for (name, bytes) in &nightconfig {
        let path = lib.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let answers = write(
        &work.0.join("n/Async.java"),
        r#"package n;
import com.electronwill.nightconfig.core.file.CommentedFileConfig;
import com.electronwill.nightconfig.core.io.WritingMode;
import com.electronwill.nightconfig.toml.TomlFormat;
import java.lang.reflect.Field;
import java.nio.channels.AsynchronousFileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import static java.nio.file.StandardOpenOption.*;
public class Async {
    static String failure(Throwable e) { return e.getClass().getName() + ": " + e.getMessage(); }
    static Field field(Object owner, String name) throws ReflectiveOperationException {
        Field f = owner.getClass().getDeclaredField(name);
        f.setAccessible(true);
        return f;
    }
    /** The `WriteAsyncFileConfig` a `CommentedFileConfig` builder wraps. */
    static Object inner(CommentedFileConfig c) throws ReflectiveOperationException {
        return field(c, "fileConfig").get(c);
    }
    /**
     * After `close()`: on the JDK the pool thread may still be closing the channel (it sets
     * `currentlyWriting` false before it takes the guard). Decaf has run the handler already.
     */
    static void settle(Object inner) throws Exception {
        Field channel = field(inner, "channel");
        for (int i = 0; i < 5000 && channel.get(inner) != null; i++) Thread.sleep(1);
    }
    static CommentedFileConfig config(Path path, WritingMode mode) {
        return CommentedFileConfig.builder(path, TomlFormat.instance()).writingMode(mode).build();
    }
    /** What `answers` has written so far, for a failure's message. */
    public static StringBuilder partial;
    public static String answers() throws Exception {
        StringBuilder out = partial = new StringBuilder();
        Path dir = Path.of("asyncfiles");
        Files.createDirectories(dir);
        Path raw = dir.resolve("raw.txt");
        AsynchronousFileChannel ch = AsynchronousFileChannel.open(raw, WRITE, CREATE);
        out.append("created size=").append(ch.size()).append(" open=").append(ch.isOpen())
                .append(" exists=").append(Files.exists(raw)).append(" text=[").append(Files.readString(raw)).append("]\n");
        ch.close();
        ch.close();
        out.append("closed twice open=").append(ch.isOpen()).append('\n');
        try {
            out.append("size after close=").append(ch.size()).append('\n');
        } catch (java.io.IOException e) {
            out.append(failure(e)).append('\n');
        }
        Files.writeString(raw, "hello");
        ch = AsynchronousFileChannel.open(raw, CREATE, WRITE);
        out.append("kept size=").append(ch.size()).append(" text=[").append(Files.readString(raw)).append("]\n");
        ch.close();
        ch = AsynchronousFileChannel.open(raw, TRUNCATE_EXISTING, WRITE, CREATE, WRITE);
        out.append("truncated size=").append(ch.size()).append(" text=[").append(Files.readString(raw)).append("]\n");
        ch.close();
        for (Path bad : new Path[] {dir.resolve("missing/x.toml"), dir, raw.resolve("x")}) {
            try {
                AsynchronousFileChannel.open(bad, WRITE, CREATE).close();
                out.append("opened ").append(bad).append('\n');
            } catch (java.io.IOException e) {
                out.append(failure(e)).append('\n');
            }
        }
        Path toml = dir.resolve("replace.toml");
        CommentedFileConfig c = config(toml, WritingMode.REPLACE);
        c.set("name", "decaf");
        c.setComment("name", " who");
        c.set("n", 3);
        c.save();
        c.close();
        settle(inner(c));
        out.append("replace:\n").append(Files.readString(toml));
        CommentedFileConfig d = config(toml, WritingMode.REPLACE);
        d.load();
        out.append("loaded name=").append((Object) d.get("name")).append(" n=").append((Object) d.get("n")).append('\n');
        d.set("n", 4);
        d.remove("name");
        d.save();
        d.close();
        settle(inner(d));
        out.append(Files.readString(toml));
        Path log = dir.resolve("append.toml");
        for (int i = 0; i < 2; i++) {
            CommentedFileConfig a = config(log, WritingMode.APPEND);
            a.set("round" + i, i);
            a.save();
            a.close();
            settle(inner(a));
        }
        out.append("append:\n").append(Files.readString(log));
        out.append(ordering(dir));
        return out.toString();
    }
    static String ordering(Path dir) throws Exception {
        CommentedFileConfig c = config(dir.resolve("order.toml"), WritingMode.REPLACE);
        Object inner = inner(c);
        Object guard = field(inner, "channelGuard").get(inner);
        Field channel = field(inner, "channel");
        c.set("k", "v");
        AsynchronousFileChannel first, second;
        boolean sawOpen;
        synchronized (guard) {
            c.save();
            // The handler's close needs this guard: on the JDK it waits for the block.
            first = (AsynchronousFileChannel) channel.get(inner);
            sawOpen = first != null && first.isOpen();
            // State the caller changes after `write`, inside the block: the handler closes
            // whatever channel the field holds when it runs.
            second = AsynchronousFileChannel.open(dir.resolve("other.bin"), WRITE, CREATE);
            channel.set(inner, second);
        }
        c.close();
        settle(inner);
        String line = "order: sawOpen=" + sawOpen + " firstOpen=" + (first != null && first.isOpen())
                + " secondOpen=" + second.isOpen() + " field=" + channel.get(inner) + "\n";
        if (first != null) first.close();
        return line;
    }
    /** Review B2: the channel holds the file it opened; a file recreated at its path is another. */
    public static String moved() throws Exception {
        Path p = Path.of("asyncfiles/moved.txt");
        Files.createDirectories(p.getParent());
        Files.writeString(p, "12345");
        AsynchronousFileChannel ch = AsynchronousFileChannel.open(p, WRITE, CREATE);
        Files.delete(p);
        Files.writeString(p, "abc");
        long size = ch.size();
        ch.close();
        return "moved size=" + size + "\n";
    }
    /** Review B1: `getClass()` on an answered channel. */
    public static Object channelClass() throws Exception {
        Path p = Path.of("asyncfiles/class.bin");
        Files.createDirectories(p.getParent());
        AsynchronousFileChannel ch = AsynchronousFileChannel.open(p, WRITE, CREATE);
        Object type = ch.getClass();
        ch.close();
        return type;
    }
    static final Object M = new Object();
    static final java.util.concurrent.locks.ReentrantLock L = new java.util.concurrent.locks.ReentrantLock();
    /** Review B3: `save` then `close` under a mod monitor, a `ReentrantLock`, and in a `<clinit>`. */
    public static String locked() throws Exception {
        StringBuilder out = new StringBuilder();
        Path dir = Path.of("asyncfiles");
        Files.createDirectories(dir);
        Path a = dir.resolve("monitor.toml");
        CommentedFileConfig c = config(a, WritingMode.REPLACE);
        synchronized (M) {
            c.set("k", 1);
            c.save();
            c.close();
        }
        out.append("monitor: ").append(Files.readString(a).trim()).append('\n');
        Path b = dir.resolve("lock.toml");
        CommentedFileConfig d = config(b, WritingMode.REPLACE);
        L.lock();
        try {
            d.set("k", 2);
            d.save();
            d.close();
        } finally {
            L.unlock();
        }
        out.append("lock: ").append(Files.readString(b).trim()).append('\n');
        out.append("clinit: ").append(Holder.TEXT).append('\n');
        // Inside one config's `channelGuard`, another's `close()`: only that one's handler may
        // run (the first's would block on the held guard), so the first's channel is still open.
        CommentedFileConfig e = config(dir.resolve("outer.toml"), WritingMode.REPLACE);
        CommentedFileConfig f = config(dir.resolve("inner.toml"), WritingMode.REPLACE);
        Object outer = inner(e);
        String held;
        synchronized (field(outer, "channelGuard").get(outer)) {
            e.set("k", 4);
            e.save();
            f.set("k", 5);
            f.save();
            f.close();
            held = "held: outerOpen=" + (field(outer, "channel").get(outer) != null) + "\n";
        }
        e.close();
        out.append(held);
        return out.toString();
    }
    static final class Holder {
        static final String TEXT;
        static {
            try {
                Path p = Path.of("asyncfiles/clinit.toml");
                CommentedFileConfig c = config(p, WritingMode.REPLACE);
                c.set("k", 3);
                c.save();
                c.close();
                TEXT = Files.readString(p).trim();
            } catch (Exception e) {
                throw new ExceptionInInitializerError(e);
            }
        }
    }
    /**
     * Review F1: a save whose open fails (missing parent) leaves the config writing, with no
     * handler coming; `close()` then waits for ever (on the JDK too, so not in the oracle).
     */
    public static void failedOpen() throws Exception {
        CommentedFileConfig c = config(Path.of("asyncfiles/missing/f.toml"), WritingMode.REPLACE);
        c.set("k", 1);
        try {
            c.save();
        } catch (RuntimeException expected) {
            // nightconfig's WritingException, from its handler's `failed`.
        }
        c.close();
    }
    public static void main(String[] args) throws Exception {
        if (args.length > 0) {
            System.out.print(moved() + "class=" + ((Class<?>) channelClass()).getName() + "\n" + locked());
        } else {
            System.out.print(answers());
        }
    }
}"#,
    );
    let cp = format!("{}:{}", lib.display(), rt.fixture.display());
    javac(&["--release", "25", "-cp", &cp], &[answers], &rt.fixture);
    let cwd = work.0.join("oracle");
    fs::create_dir(&cwd).unwrap();
    let oracle = Command::new("java")
        .current_dir(&cwd)
        .arg("-cp")
        .arg(&cp)
        .arg("n.Async")
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let expected = String::from_utf8(oracle.stdout).unwrap();
    // Review B1-B3: the channel's class, a file recreated under an open channel, and `close()`
    // under other locks and in a class initialiser, on the JDK.
    let probed = Command::new("timeout")
        .current_dir(&cwd)
        .arg("120")
        .arg("java")
        .arg("-cp")
        .arg(&cp)
        .arg("n.Async")
        .arg("probes")
        .output()
        .unwrap();
    assert!(
        probed.status.success(),
        "{}",
        String::from_utf8_lossy(&probed.stderr)
    );
    let probed = String::from_utf8(probed.stdout).unwrap();
    for line in [
        "moved size=5\n",
        "class=sun.nio.ch.SimpleAsynchronousFileChannelImpl\n",
        "monitor: k = 1\n",
        "lock: k = 2\n",
        "clinit: k = 3\n",
        "held: outerOpen=true\n",
    ] {
        assert!(probed.contains(line), "{line:?} not in {probed}");
    }
    let locked: String = probed
        .lines()
        .filter(|line| {
            line.starts_with("monitor: ")
                || line.starts_with("lock: ")
                || line.starts_with("clinit: ")
                || line.starts_with("held: ")
        })
        .map(|line| format!("{line}\n"))
        .collect();
    // The JDK's own answers, not this test's guesses.
    for line in [
        "created size=0 open=true exists=true text=[]\n",
        "closed twice open=false\n",
        "java.nio.channels.ClosedChannelException: null\n",
        "kept size=5 text=[hello]\n",
        "truncated size=0 text=[]\n",
        "java.nio.file.NoSuchFileException: asyncfiles/missing/x.toml\n",
        "java.nio.file.FileSystemException: asyncfiles: Is a directory\n",
        "java.nio.file.FileSystemException: asyncfiles/raw.txt/x: Not a directory\n",
        "order: sawOpen=true firstOpen=true secondOpen=false field=null\n",
    ] {
        assert!(expected.contains(line), "{line:?} not in {expected}");
    }
    let main = write(
        &work.0.join("n/Main.java"),
        &format!(
            r#"package n;
import com.electronwill.nightconfig.core.file.CommentedFileConfig;
import com.electronwill.nightconfig.core.io.WritingMode;
import java.lang.reflect.Field;
import java.nio.ByteBuffer;
import java.nio.channels.AsynchronousFileChannel;
import java.nio.channels.CompletionHandler;
import java.nio.file.Files;
import java.nio.file.Path;
import static java.nio.file.StandardOpenOption.*;
public class Main {{
    public static Object kept;
    static Object held;
    static Field heldChannel;
    public static void run() throws Exception {{
        String answers;
        try {{
            answers = Async.answers();
        }} catch (Throwable t) {{
            throw new AssertionError("after:\n" + Async.partial + "threw " + t, t);
        }}
        if (!answers.equals({expected:?})) throw new AssertionError(answers);
    }}
    public static void locked() throws Exception {{
        String got = Async.locked();
        if (!got.equals({locked:?})) throw new AssertionError(got);
    }}
    public static void moved() throws Exception {{
        Async.moved();
    }}
    public static void klass() throws Exception {{
        Async.channelClass();
    }}
    public static void failedOpen() throws Exception {{
        Async.failedOpen();
    }}
    /**
     * A second save while the first is in flight: the handler would save again from the pool.
     * That is counted and not run, so the config stays mid-write, and `close()`, which waits
     * for the write to end, is refused instead of spinning on a counted `wait` for ever. (The
     * count sets the file epoch, so the file is not read back here: that read is counted.)
     */
    public static void again() throws Exception {{
        Path path = Path.of("asyncfiles/again.toml");
        Files.createDirectories(path.getParent());
        CommentedFileConfig c = Async.config(path, WritingMode.REPLACE);
        Object inner = Async.inner(c);
        synchronized (Async.field(inner, "channelGuard").get(inner)) {{
            c.set("k", 1);
            c.save();
            c.set("k", 2);
            c.save();
        }}
        c.close();
    }}
    /** The entrypoint ends right after `save`: its handler runs at the step's end. */
    public static void pending() throws Exception {{
        Path path = Path.of("asyncfiles/pending.toml");
        Files.createDirectories(path.getParent());
        CommentedFileConfig c = Async.config(path, WritingMode.REPLACE);
        held = Async.inner(c);
        heldChannel = Async.field(held, "channel");
        c.set("k", "v");
        c.save();
    }}
    public static void after() throws Exception {{
        Object channel = heldChannel.get(held);
        if (channel != null) throw new AssertionError("the handler had not run at the step's end: " + channel);
    }}
    /**
     * A save after a counted file call (the file epoch): the open's own model steps are counted
     * and answer placeholders, not the file, so the open is counted and answers a placeholder
     * channel, whose first use (`size()`) refuses.
     */
    public static void epoch() throws Exception {{
        Path path = Path.of("asyncfiles/epoch.toml");
        Files.createDirectories(path.getParent());
        // Counted, and not read-only: every later file call is counted (the epoch).
        Files.setAttribute(path.getParent(), "posix:permissions", null);
        CommentedFileConfig c = Async.config(path, WritingMode.REPLACE);
        c.set("k", "v");
        c.save();
    }}
    /** Members and handlers outside the model: each counted. */
    public static void others() throws Exception {{
        Path path = Path.of("asyncfiles/others.bin");
        Files.createDirectories(path.getParent());
        AsynchronousFileChannel ch = AsynchronousFileChannel.open(path, WRITE, CREATE);
        kept = ch.write(ByteBuffer.wrap(new byte[] {{1}}), 0);
        ch.write(ByteBuffer.wrap(new byte[] {{1}}), 0, null, new CompletionHandler<Integer, Object>() {{
            public void completed(Integer n, Object attachment) {{ kept = n; }}
            public void failed(Throwable e, Object attachment) {{ kept = e; }}
        }});
        ch.force(true);
        ch.close();
        kept = AsynchronousFileChannel.open(path, READ);
    }}
}}"#
        ),
    );
    javac(&["--release", "25", "-cp", &cp], &[main], &rt.fixture);
    let mod_jar = |file: &str, entrypoints: &[&str]| {
        let mut files: Vec<(&str, Vec<u8>)> = [
            "n/Main.class",
            "n/Main$1.class",
            "n/Async.class",
            "n/Async$Holder.class",
        ]
        .into_iter()
        .map(|name| (name, class(&rt.fixture, name)))
        .collect();
        files.extend(
            nightconfig
                .iter()
                .map(|(name, bytes)| (name.as_str(), bytes.clone())),
        );
        let path = work.0.join(file);
        fs::write(
            &path,
            jar(
                json!({"schemaVersion":1,"id":"asyncfiles","version":"1","entrypoints":{"main":entrypoints}}),
                files,
            ),
        )
        .unwrap();
        path
    };

    // nightconfig's `FormatDetector.<clinit>` tries `Class.forName` on the formats it knows;
    // Iceberg ships only TOML, so three loads no path supplies are counted (a
    // `NoClassDefFoundError` the detector catches). Nothing else is.
    let probes = |extra: Value| {
        let mut counted = json!({
            "com/electronwill/nightconfig/hocon/HoconFormat#<load>()V": 1,
            "com/electronwill/nightconfig/json/JsonFormat#<load>()V": 1,
            "com/electronwill/nightconfig/yaml/YamlFormat#<load>()V": 1,
        });
        counted
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        counted
    };
    let ran = |census: &Value| {
        assert_eq!(census["bridge_diagnostics"], json!([]), "{census}");
        for phase in census["phases"].as_array().unwrap() {
            assert_eq!(phase["failures"], json!([]), "{census}");
        }
    };

    // The oracle's answers, with nothing counted but the format probes: every `wait` and
    // `notify` nightconfig made was answered.
    let exact = mod_jar("exact.jar", &["n.Main::run"]);
    let census = launch(&rt, &[&exact], "main", true);
    ran(&census);
    assert_eq!(census["counted_calls"], probes(json!({})), "{census}");

    // The step's end runs what the entrypoint left queued, before the next one.
    let pending = mod_jar("pending.jar", &["n.Main::pending", "n.Main::after"]);
    let census = launch(&rt, &[&pending], "main", true);
    ran(&census);
    assert_eq!(census["counted_calls"], probes(json!({})), "{census}");

    // A handler about to save again would run the config's writer on the pool thread, outside
    // the allow-listed bytecode: counted and not run. The config stays mid-write, so its
    // `close()` waits on a write that never ends: refused, not a counted `wait` spinning.
    let again = mod_jar("again.jar", &["n.Main::again"]);
    let census = launch(&rt, &[&again], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    assert_eq!(
        census["counted_calls"]["com/electronwill/nightconfig/core/file/WriteAsyncFileConfig$WriteCompletedHandler#completed(Ljava/lang/Integer;Ljava/lang/Object;)V"],
        1,
        "{census}"
    );
    let failures = phase(&census, "entrypoints")["failures"]
        .as_array()
        .unwrap();
    assert_eq!(failures.len(), 1, "{census}");
    assert!(
        failures[0]
            .as_str()
            .unwrap()
            .contains("channelGuard whose deferred write was counted"),
        "{census}"
    );

    // After the file epoch the open's model steps answer placeholders (`exists` a `false`):
    // the open is counted, as before r16, rather than answering a missing parent from them.
    let epoch = mod_jar("epoch.jar", &["n.Main::epoch"]);
    let census = launch(&rt, &[&epoch], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    assert_eq!(
        census["counted_calls"]["java/nio/channels/AsynchronousFileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/AsynchronousFileChannel;"],
        1,
        "{census}"
    );
    let failures = phase(&census, "entrypoints")["failures"]
        .as_array()
        .unwrap();
    assert_eq!(failures.len(), 1, "{census}");
    assert!(
        failures[0].as_str().unwrap().contains(
            "unknown value from counted host call java/nio/channels/AsynchronousFileChannel#open("
        ),
        "{census}"
    );

    // Review B3: `close()` under a mod monitor, a `ReentrantLock` and in a mod's `<clinit>`
    // completes, as on the JDK, with nothing counted.
    let locked = mod_jar("locked.jar", &["n.Main::locked"]);
    let census = launch(&rt, &[&locked], "main", true);
    ran(&census);
    assert_eq!(census["counted_calls"], probes(json!({})), "{census}");

    // Review B2: after the file is deleted and recreated at its path, the open channel's `size`
    // is the old file's (the JDK's 5): counted, not the new file's 3.
    let moved = mod_jar("moved.jar", &["n.Main::moved"]);
    let census = launch(&rt, &[&moved], "main", true);
    assert_eq!(
        census["counted_calls"],
        json!({"java/nio/channels/AsynchronousFileChannel#size()J": 1}),
        "{census}"
    );

    // Review B1: `getClass()` on the stand-in is counted, not Decaf's class (`Class` is final,
    // so the count may refuse where its answer is used, as for the channel streams).
    let klass = mod_jar("klass.jar", &["n.Main::klass"]);
    let census = launch(&rt, &[&klass], "main", true);
    assert_eq!(
        census["counted_calls"],
        json!({"java/lang/Object#getClass()Ljava/lang/Class;": 1}),
        "{census}"
    );

    // Review F1: no handler is coming after a failed open, so `close()`'s wait is refused.
    let failed = mod_jar("failed.jar", &["n.Main::failedOpen"]);
    let census = launch(&rt, &[&failed], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    let failures = phase(&census, "entrypoints")["failures"]
        .as_array()
        .unwrap();
    assert_eq!(failures.len(), 1, "{census}");
    assert!(
        failures[0]
            .as_str()
            .unwrap()
            .contains("no write of the config is pending"),
        "{census}"
    );

    let others = mod_jar("others.jar", &["n.Main::others"]);
    let census = launch(&rt, &[&others], "main", true);
    assert_eq!(
        census["counted_calls"],
        json!({
            "java/nio/channels/AsynchronousFileChannel#write(Ljava/nio/ByteBuffer;J)Ljava/util/concurrent/Future;": 1,
            "java/nio/channels/AsynchronousFileChannel#write(Ljava/nio/ByteBuffer;JLjava/lang/Object;Ljava/nio/channels/CompletionHandler;)V": 1,
            "java/nio/channels/AsynchronousFileChannel#force(Z)V": 1,
            "java/nio/channels/AsynchronousFileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/AsynchronousFileChannel;": 1,
        }),
        "{census}"
    );
}

/// Realpack-r16: the allow-list is the bytes, not the name. Classes named as nightconfig's
/// `WriteAsyncFileConfig` and its `WriteCompletedHandler`, with the fields the handler check
/// reads, but compiled here: their `write` is counted and the handler never runs.
#[test]
fn a_handler_named_as_nightconfigs_but_not_its_bytes_is_counted() {
    let work = work("async-files-fake");
    let rt = runtime(&work);
    let fake = write(
        &work
            .0
            .join("com/electronwill/nightconfig/core/file/WriteAsyncFileConfig.java"),
        r#"package com.electronwill.nightconfig.core.file;
public final class WriteAsyncFileConfig {
    public static Object completed;
    final Object channelGuard = new Object();
    final java.util.concurrent.atomic.AtomicBoolean mustWriteAgain = new java.util.concurrent.atomic.AtomicBoolean();
    public final class WriteCompletedHandler implements java.nio.channels.CompletionHandler<Integer, Object> {
        // Reads the outer instance, so javac keeps `this$0` (it drops an unused one), as
        // nightconfig's handler does: the check that tells them apart is the bytes.
        public void completed(Integer n, Object attachment) { completed = channelGuard == null ? null : n; }
        public void failed(Throwable e, Object attachment) { completed = e; }
    }
}"#,
    );
    let main = write(
        &work.0.join("n/Fake.java"),
        r#"package n;
import com.electronwill.nightconfig.core.file.WriteAsyncFileConfig;
import java.nio.ByteBuffer;
import java.nio.channels.AsynchronousFileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import static java.nio.file.StandardOpenOption.*;
public class Fake {
    public static void run() throws Exception {
        Path path = Path.of("asyncfiles/fake.toml");
        Files.createDirectories(path.getParent());
        AsynchronousFileChannel ch = AsynchronousFileChannel.open(path, WRITE, CREATE);
        ch.write(ByteBuffer.wrap(new byte[] {1}), ch.size(), null, new WriteAsyncFileConfig().new WriteCompletedHandler());
        ch.close();
        if (WriteAsyncFileConfig.completed != null) throw new AssertionError("ran " + WriteAsyncFileConfig.completed);
    }
}"#,
    );
    javac(&["--release", "25"], &[fake, main], &rt.fixture);
    let files = [
        "n/Fake.class",
        "com/electronwill/nightconfig/core/file/WriteAsyncFileConfig.class",
        "com/electronwill/nightconfig/core/file/WriteAsyncFileConfig$WriteCompletedHandler.class",
    ]
    .into_iter()
    .map(|name| (name, class(&rt.fixture, name)))
    .collect();
    let path = work.0.join("fake.jar");
    fs::write(
        &path,
        jar(
            json!({"schemaVersion":1,"id":"fakeasync","version":"1","entrypoints":{"main":["n.Fake::run"]}}),
            files,
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&path], "main", true);
    // The fake's handler never ran (`run` throws if it did).
    assert_eq!(
        phase(&census, "entrypoints")["failures"],
        json!([]),
        "{census}"
    );
    assert_eq!(
        census["counted_calls"],
        json!({"java/nio/channels/AsynchronousFileChannel#write(Ljava/nio/ByteBuffer;JLjava/lang/Object;Ljava/nio/channels/CompletionHandler;)V": 1}),
        "{census}"
    );
}

/// Exact-descriptor boot-loader-guarded `CharsetDecoder` methods (NightConfig 3.8.4's
/// `InputStreamReader(in, charset.newDecoder().onMalformedInput(...))`) and pure `CoderResult`
/// / `CodingErrorAction` value types answer identically to the plain JDK 25 oracle with zero
/// counts; a mod `CharsetDecoder` subclass is still refused at `<init>`.
#[test]
fn charset_decoder_transcoding_and_config_pass_on_jdk_decoders() {
    let work = work("charset-decoder-fixture");
    let rt = runtime(&work);
    let decodes = write(
        &work.0.join("n/Decodes.java"),
        r#"package n;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.*;
public class Decodes {
    public static String answers() throws Exception {
        StringBuilder out = new StringBuilder();
        byte[] good = "key = \"héllo ☃\"\n".getBytes(StandardCharsets.UTF_8);
        byte[] bad = new byte[] { 'a', (byte) 0xff, 'b' };

        CharsetDecoder d = StandardCharsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPLACE)
                .onUnmappableCharacter(CodingErrorAction.IGNORE)
                .replaceWith("?");
        out.append(d.charset().name()).append('|')
                .append(d.replacement()).append('|')
                .append(d.averageCharsPerByte()).append('|')
                .append(d.maxCharsPerByte()).append('|');
        out.append(d.decode(ByteBuffer.wrap(good)).toString()).append('|');
        d.reset();
        out.append(d.decode(ByteBuffer.wrap(bad)).toString()).append('|');

        // Incremental decode + flush + CoderResult inspection.
        d.reset();
        CharBuffer cb = CharBuffer.allocate(4);
        ByteBuffer bb = ByteBuffer.wrap(good);
        StringBuilder inc = new StringBuilder();
        while (true) {
            CoderResult r = d.decode(bb, cb, true);
            cb.flip();
            inc.append(cb);
            cb.clear();
            if (r.isUnderflow()) break;
            if (!r.isOverflow()) throw new AssertionError("unexpected " + r);
        }
        CoderResult fl = d.flush(cb);
        cb.flip();
        inc.append(cb);
        out.append(fl.isUnderflow()).append(':').append(inc).append('|');

        // REPORT mode catches MalformedInputException and verifies CoderResult error state.
        CharsetDecoder strict = StandardCharsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT);
        CharBuffer small = CharBuffer.allocate(16);
        CoderResult err = strict.decode(ByteBuffer.wrap(bad), small, true);
        out.append(err.isError()).append(',').append(err.isMalformed()).append(',')
                .append(err.length()).append(',').append(err.toString()).append('|');

        // NightConfig 3.8.4 pattern: InputStreamReader(in, decoder).
        CharsetDecoder readerDec = StandardCharsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPLACE)
                .onUnmappableCharacter(CodingErrorAction.REPLACE);
        try (BufferedReader br = new BufferedReader(
                new InputStreamReader(new ByteArrayInputStream(good), readerDec))) {
            out.append(br.readLine());
        }
        return out.toString();
    }
    public static void main(String[] args) throws Exception { System.out.println(answers()); }
}"#,
    );
    javac(&["--release", "25"], &[decodes], &rt.fixture);
    let oracle = Command::new("java")
        .env("LC_ALL", "C.UTF-8")
        .args(["-Dfile.encoding=UTF-8", "-Dsun.stdout.encoding=UTF-8"])
        .arg("-cp")
        .arg(&rt.fixture)
        .arg("n.Decodes")
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let expected = String::from_utf8(oracle.stdout).unwrap().trim().to_string();
    assert!(expected.starts_with("UTF-8|?|1.0|1.0|"), "{expected}");
    assert!(expected.contains("|a?b|"), "{expected}");
    assert!(
        expected.contains("|true,true,1,MALFORMED[1]|"),
        "{expected}"
    );

    let main = write(
        &work.0.join("n/Main.java"),
        &format!(
            r#"package n;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.*;
public class Main {{
    public static Object kept;
    public static void run() throws Exception {{
        String got = Decodes.answers();
        if (!got.equals({expected:?})) throw new AssertionError(got);
    }}
    static final class ModDecoder extends CharsetDecoder {{
        ModDecoder() {{ super(StandardCharsets.UTF_8, 1.0f, 1.0f); }}
        @Override protected CoderResult decodeLoop(ByteBuffer in, CharBuffer out) {{
            return CoderResult.UNDERFLOW;
        }}
    }}
    public static void modDecoder() {{ kept = new ModDecoder(); }}
}}"#
        ),
    );
    javac(&["-cp", rt.fixture.to_str().unwrap()], &[main], &rt.fixture);
    let classes = || {
        ["n/Main.class", "n/Main$ModDecoder.class", "n/Decodes.class"]
            .into_iter()
            .map(|name| (name, class(&rt.fixture, name)))
            .collect::<Vec<_>>()
    };
    let mod_jar = |file: &str, entry: &str| {
        let path = work.0.join(file);
        fs::write(
            &path,
            jar(
                json!({"schemaVersion":1,"id":"decoders","version":"1","entrypoints":{"main":[entry]}}),
                classes(),
            ),
        )
        .unwrap();
        path
    };

    let exact = mod_jar("exact.jar", "n.Main::run");
    let census = launch(&rt, &[&exact], "main", true);
    assert_eq!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");

    let modded = mod_jar("mod-decoder.jar", "n.Main::modDecoder");
    let census = launch(&rt, &[&modded], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");
    assert!(
        census["bridge_diagnostics"]
            .to_string()
            .contains("java/nio/charset/CharsetDecoder#<init>(Ljava/nio/charset/Charset;FF)V"),
        "{census}"
    );
}

/// B1/M1 of the Stage 0 follow-up review: the dispatch thread is named `"main"` at session
/// open, which is what Fabric Loader 0.20.1 answers through every phase of a server-role launch.
/// On a client-role launch MC 26.3's `Main.main` renames the thread `"Render thread"` before
/// `new Minecraft(...)`, where Fabric runs the `main` and `client` entrypoints, so there a mod's
/// read counts (a `String` has no placeholder: it refuses at return), directly and through
/// reflection; a method handle on it is refused. String concatenation hands the thread to the
/// JDK's `Thread#toString`, whose name and id differ from real Java on every kind, so Stage 1's
/// string post-check (`ModThreads.checkString`) counts it as that `toString` even on a server
/// launch. Reverting the count in `ModThreads.getName` makes the client launch read clean.
#[test]
fn the_dispatch_thread_name_is_exact_on_a_server_launch_and_counted_on_a_client_launch() {
    let work = work("thread-name-fixture");
    let rt = runtime(&work);
    let main = write(
        &work.0.join("n/Name.java"),
        r#"package n;
public class Name {
    public static Object kept;
    public static void direct() {
        String name = Thread.currentThread().getName();
        if (!"main".equals(name)) throw new AssertionError("name " + name);
    }
    public static void reflective() {
        try {
            kept = Thread.class.getMethod("getName").invoke(Thread.currentThread());
        } catch (ReflectiveOperationException e) {
            throw new RuntimeException(e);
        }
    }
    public static void handle() {
        try {
            kept = java.lang.invoke.MethodHandles.lookup().findVirtual(Thread.class, "getName",
                    java.lang.invoke.MethodType.methodType(String.class)).invoke(Thread.currentThread());
        } catch (Throwable e) {
            throw new RuntimeException(e);
        }
    }
    public static void concat() {
        kept = "on " + Thread.currentThread();
    }
    public static void id() {
        kept = Thread.currentThread().threadId();
    }
    @SuppressWarnings("deprecation")
    public static void legacyId() {
        kept = Thread.currentThread().getId();
    }
    public static void stack() {
        kept = Thread.currentThread().getStackTrace();
    }
    public static void loader() {
        // Knot sets the thread context class loader to the loader that defines mod classes;
        // Decaf's FabricClassLoader is that loader too (Class#getClassLoader is PASS).
        ClassLoader context = Thread.currentThread().getContextClassLoader();
        if (context != Name.class.getClassLoader()) throw new AssertionError("context " + context);
    }
}"#,
    );
    javac(&["--release", "25"], &[main], &rt.fixture);
    let mod_jar = |file: &str, entry: &str| {
        let path = work.0.join(file);
        fs::write(
            &path,
            jar(
                json!({"schemaVersion":1,"id":"namer","version":"1","entrypoints":{"main":[entry]}}),
                vec![("n/Name.class", class(&rt.fixture, "n/Name.class"))],
            ),
        )
        .unwrap();
        path
    };
    let get_name = "java/lang/Thread#getName()Ljava/lang/String;";

    let direct = mod_jar("direct.jar", "n.Name::direct");
    let server = launch(&rt, &[&direct], "main", true);
    assert_eq!(server["verdict"], "ran-clean", "{server}");
    assert_eq!(server["counted_calls"], json!({}), "{server}");

    let client = launch(&rt, &[&direct], "main-client", true);
    assert_ne!(client["verdict"], "ran-clean", "{client}");
    assert_eq!(client["counted_calls"][get_name], 1, "{client}");

    // Reflection reaches the same member: a non-PASS member's reflective call counts.
    let reflective = mod_jar("reflective.jar", "n.Name::reflective");
    let client = launch(&rt, &[&reflective], "main-client", true);
    assert_ne!(client["verdict"], "ran-clean", "{client}");
    assert!(
        client["counted_calls"]
            .as_object()
            .is_some_and(|calls| calls
                .keys()
                .any(|k| k.starts_with("java/lang/reflect/Method#invoke"))),
        "{client}"
    );

    // A method handle on a non-PASS member is refused at lookup.
    let handle = mod_jar("handle.jar", "n.Name::handle");
    let client = launch(&rt, &[&handle], "main-client", true);
    assert_ne!(client["verdict"], "ran-clean", "{client}");

    // The dispatch thread's id, legacy id and stack trace differ from real Java on every kind
    // (an attached thread, and Decaf's frames under the entrypoint): each counts once.
    for (entry, key) in [
        ("n.Name::id", "java/lang/Thread#threadId()J"),
        ("n.Name::legacyId", "java/lang/Thread#getId()J"),
        (
            "n.Name::stack",
            "java/lang/Thread#getStackTrace()[Ljava/lang/StackTraceElement;",
        ),
    ] {
        let file = format!("{}.jar", entry.rsplit(':').next().unwrap());
        let jar = mod_jar(&file, entry);
        let server = launch(&rt, &[&jar], "main", true);
        assert_ne!(server["verdict"], "ran-clean", "{entry}: {server}");
        assert_eq!(server["counted_calls"][key], 1, "{entry}: {server}");
    }

    // The context class loader is exact: the loader that defines the mod's classes, as Knot's
    // is, on both roles. Its class name is the documented residue (docs/hotspot/fabric.md).
    let loader = mod_jar("loader.jar", "n.Name::loader");
    for kind in ["main", "main-client"] {
        let report = launch(&rt, &[&loader], kind, true);
        assert_eq!(report["verdict"], "ran-clean", "{kind}: {report}");
        assert_eq!(report["counted_calls"], json!({}), "{kind}: {report}");
    }

    // Concatenation reaches Thread#toString inside the JDK: counted on a server launch too.
    let concat = mod_jar("concat.jar", "n.Name::concat");
    let server = launch(&rt, &[&concat], "main", true);
    assert_ne!(server["verdict"], "ran-clean", "{server}");
    assert_eq!(
        server["counted_calls"]["java/lang/Thread#toString()Ljava/lang/String;"], 1,
        "{server}"
    );
}

/// `ScheduledThreadPoolExecutor` policy flag getters/setters pass on the exact JDK class (0
/// counts); mod subclasses stay counted, and task scheduling (`schedule`) stays counted.
#[test]
fn scheduled_thread_pool_executor_policy_accessors_pass_on_exact_class() {
    let work = work("stpe-policy-fixture");
    let rt = runtime(&work);
    let main = write(
        &work.0.join("n/Stpe.java"),
        r#"package n;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
public class Stpe {
    public static Object kept;
    public static void exact() {
        ScheduledThreadPoolExecutor pool = new ScheduledThreadPoolExecutor(1);
        if (!pool.getExecuteExistingDelayedTasksAfterShutdownPolicy()) throw new AssertionError("delayed default");
        if (pool.getContinueExistingPeriodicTasksAfterShutdownPolicy()) throw new AssertionError("periodic default");
        if (pool.getRemoveOnCancelPolicy()) throw new AssertionError("remove default");
        pool.setExecuteExistingDelayedTasksAfterShutdownPolicy(false);
        pool.setContinueExistingPeriodicTasksAfterShutdownPolicy(true);
        pool.setRemoveOnCancelPolicy(true);
        if (pool.getExecuteExistingDelayedTasksAfterShutdownPolicy()) throw new AssertionError("delayed false");
        if (!pool.getContinueExistingPeriodicTasksAfterShutdownPolicy()) throw new AssertionError("periodic true");
        if (!pool.getRemoveOnCancelPolicy()) throw new AssertionError("remove true");
    }
    static final class SubPool extends ScheduledThreadPoolExecutor {
        SubPool() { super(1); }
    }
    public static void subclass() {
        SubPool pool = new SubPool();
        pool.setRemoveOnCancelPolicy(true);
        kept = pool.getRemoveOnCancelPolicy();
    }
    public static void schedule() {
        ScheduledThreadPoolExecutor pool = new ScheduledThreadPoolExecutor(1);
        kept = pool.schedule(() -> {}, 1L, TimeUnit.SECONDS);
    }
}"#,
    );
    javac(&["--release", "25"], &[main], &rt.fixture);
    let classes = || {
        ["n/Stpe.class", "n/Stpe$SubPool.class"]
            .into_iter()
            .map(|name| (name, class(&rt.fixture, name)))
            .collect::<Vec<_>>()
    };
    let mod_jar = |file: &str, entry: &str| {
        let path = work.0.join(file);
        fs::write(
            &path,
            jar(
                json!({"schemaVersion":1,"id":"stpe","version":"1","entrypoints":{"main":[entry]}}),
                classes(),
            ),
        )
        .unwrap();
        path
    };

    let exact = mod_jar("exact.jar", "n.Stpe::exact");
    let census = launch(&rt, &[&exact], "main", true);
    assert_eq!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");

    // A mod subclass does not match `receiver.getClass() == ScheduledThreadPoolExecutor.class`,
    // so both policy calls stay counted.
    let sub = mod_jar("sub.jar", "n.Stpe::subclass");
    let census = launch(&rt, &[&sub], "main", true);
    assert_eq!(census["verdict"], "hollow", "{census}");
    assert_eq!(
        census["counted_calls"],
        json!({
            "java/util/concurrent/ScheduledThreadPoolExecutor#setRemoveOnCancelPolicy(Z)V": 1,
            "java/util/concurrent/ScheduledThreadPoolExecutor#getRemoveOnCancelPolicy()Z": 1,
        }),
        "{census}"
    );

    // Scheduling a task on the exact class still counts.
    let sched = mod_jar("sched.jar", "n.Stpe::schedule");
    let census = launch(&rt, &[&sched], "main", true);
    assert_eq!(census["verdict"], "hollow", "{census}");
    assert_eq!(
        census["counted_calls"],
        json!({
            "java/util/concurrent/ScheduledThreadPoolExecutor#schedule(Ljava/lang/Runnable;JLjava/util/concurrent/TimeUnit;)Ljava/util/concurrent/ScheduledFuture;": 1,
        }),
        "{census}"
    );
}

/// A Java 6 (`majorVersion = 50`) classfile with ZERO `invokedynamic` / `MethodHandle` entries
/// (such as `typetools-0.6.3` in GlitchCore) whose rewrite introduces `invokedynamic` must be
/// upgraded to Java 7 (`majorVersion = 51`) with StackMapTables regenerated on both rewritten and
/// unrewritten methods, avoiding `ClassFormatError: Invalid constant pool entry type 15`.
#[test]
fn java_6_classfile_rewritten_with_invokedynamic_loads_cleanly() {
    let work = work("java6-classfile-fixture");
    let rt = runtime(&work);
    // Write a strictly indy-free Java 6-compatible class (no string concat, no lambdas) with one
    // method containing a rewritten call (`System.lineSeparator`) and another branchy unrewritten
    // method (no StackMapTable after downgrade).
    let target = write(
        &work.0.join("n/Java6.java"),
        r#"package n;
public class Java6 {
    public static int branchy(int n) {
        int sum = 0;
        for (int i = 0; i < n; i++) {
            if ((i & 1) == 0) sum += i;
            else sum += i * 2;
        }
        return sum;
    }
    public static void run() {
        String sep = System.lineSeparator();
        if (sep == null || sep.isEmpty()) throw new AssertionError("lineSeparator");
        if (branchy(6) != 24) throw new AssertionError("branchy");
    }
}"#,
    );
    // Helper that verifies n/Java6.class has ZERO InvokeDynamic / MethodHandle / BootstrapMethods
    // entries (m4), then rewrites it to major version 50 with StackMapTable attributes stripped,
    // reproducing a javac -target 6 classfile (typetools-0.6.3).
    let downgrade = write(
        &work.0.join("n/Downgrade.java"),
        r#"package n;
import java.lang.classfile.*;
import java.lang.classfile.attribute.*;
import java.lang.classfile.constantpool.*;
import java.nio.file.*;
public class Downgrade {
    public static void main(String[] args) throws Exception {
        Path path = Path.of(args[0]);
        ClassFile cf = ClassFile.of(ClassFile.StackMapsOption.DROP_STACK_MAPS);
        ClassModel cm = cf.parse(Files.readAllBytes(path));
        ConstantPool cp = cm.constantPool();
        for (int i = 1; i < cp.size(); ) {
            PoolEntry e = cp.entryByIndex(i);
            if (e instanceof InvokeDynamicEntry || e instanceof MethodHandleEntry || e instanceof MethodTypeEntry) {
                throw new AssertionError("fixture already contains Java 7+ CP entry: " + e);
            }
            i += e.width();
        }
        if (cm.findAttribute(Attributes.bootstrapMethods()).isPresent()) {
            throw new AssertionError("fixture already contains BootstrapMethods");
        }
        byte[] out = cf.transformClass(cm, (clb, ce) -> {
            if (ce instanceof ClassFileVersion) {
                clb.withVersion(50, 0);
            } else if (ce instanceof MethodModel mm && mm.code().isPresent()) {
                clb.transformMethod(mm, (mb, me) -> {
                    if (me instanceof CodeModel code) {
                        mb.transformCode(code, (cob, coe) -> {
                            if (!(coe instanceof StackMapTableAttribute)) cob.with(coe);
                        });
                    } else {
                        mb.with(me);
                    }
                });
            } else {
                clb.with(ce);
            }
        });
        Files.write(path, out);
    }
}"#,
    );
    javac(&["--release", "25"], &[target, downgrade], &rt.fixture);
    let class_path = rt.fixture.join("n/Java6.class");
    let status = Command::new("java")
        .arg("-cp")
        .arg(&rt.fixture)
        .arg("n.Downgrade")
        .arg(&class_path)
        .status()
        .unwrap();
    assert!(status.success());
    let bytes = fs::read(&class_path).unwrap();
    // Verify the classfile really is Java 6 (major = 50, bytes 6..8).
    assert_eq!(u16::from_be_bytes([bytes[6], bytes[7]]), 50);

    let mod_path = work.0.join("java6.jar");
    fs::write(
        &mod_path,
        jar(
            json!({"schemaVersion":1,"id":"java6","version":"1","entrypoints":{"main":["n.Java6::run"]}}),
            vec![("n/Java6.class", bytes)],
        ),
    )
    .unwrap();

    let census = launch(&rt, &[&mod_path], "main", true);
    assert_eq!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");
}

/// M2 (calls-r1 review): a pre-Java-7 (`majorVersion < 51`) classfile containing `jsr`/`ret`
/// whose rewrite triggers the Java 7 upgrade must fail closed as a recorded refusal attributed
/// to the class (not a raw `IllegalArgumentException` that mod code could catch and swallow).
#[test]
fn pre_java_7_classfile_with_jsr_ret_is_recorded_refusal() {
    let work = work("java6-jsr-ret-fixture");
    let rt = runtime(&work);
    let caller = write(
        &work.0.join("n/Caller.java"),
        r#"package n;
public class Caller {
    public static void run() {
        try {
            Class.forName("n.JsrHolder", true, Caller.class.getClassLoader());
        } catch (Throwable ignored) {
            // A mod catching Throwable around an optional class must not hide a refusal.
        }
    }
}"#,
    );
    let generator = write(
        &work.0.join("n/GenJsr.java"),
        r#"package n;
import java.lang.classfile.*;
import java.lang.classfile.instruction.DiscontinuedInstruction;
import java.lang.constant.*;
import java.nio.file.*;
public class GenJsr {
    public static void main(String[] args) throws Exception {
        byte[] bytes = ClassFile.of(ClassFile.StackMapsOption.DROP_STACK_MAPS).build(
            ClassDesc.of("n.JsrHolder"),
            cb -> {
                cb.withVersion(49, 0);
                cb.withFlags(ClassFile.ACC_PUBLIC);
                cb.withMethodBody("sub", MethodTypeDesc.of(ConstantDescs.CD_void),
                    ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, code -> {
                        Label sub = code.newLabel();
                        Label end = code.newLabel();
                        code.invokestatic(ClassDesc.of("java.lang.System"), "lineSeparator",
                            MethodTypeDesc.of(ConstantDescs.CD_String));
                        code.pop();
                        code.with(DiscontinuedInstruction.JsrInstruction.of(sub));
                        code.goto_(end);
                        code.labelBinding(sub);
                        code.astore(0);
                        code.with(DiscontinuedInstruction.RetInstruction.of(0));
                        code.labelBinding(end);
                        code.return_();
                    });
            });
        Files.write(Path.of(args[0]), bytes);
    }
}"#,
    );
    javac(&["--release", "25"], &[caller, generator], &rt.fixture);
    let jsr_path = rt.fixture.join("n/JsrHolder.class");
    let status = Command::new("java")
        .arg("-cp")
        .arg(&rt.fixture)
        .arg("n.GenJsr")
        .arg(&jsr_path)
        .status()
        .unwrap();
    assert!(status.success());
    let jsr_bytes = fs::read(&jsr_path).unwrap();
    assert_eq!(u16::from_be_bytes([jsr_bytes[6], jsr_bytes[7]]), 49);

    let mod_path = work.0.join("jsr-mod.jar");
    fs::write(
        &mod_path,
        jar(
            json!({"schemaVersion":1,"id":"jsrmod","version":"1","entrypoints":{"main":["n.Caller::run"]}}),
            vec![
                (
                    "n/Caller.class",
                    fs::read(rt.fixture.join("n/Caller.class")).unwrap(),
                ),
                ("n/JsrHolder.class", jsr_bytes),
            ],
        ),
    )
    .unwrap();

    let census = launch(&rt, &[&mod_path], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    let refusals = census["bridge_diagnostics"].to_string();
    assert!(
        refusals.contains("n/JsrHolder") && refusals.contains("jsr/ret"),
        "expected recorded refusal attributed to n/JsrHolder in {census}"
    );
}

/// M2 (calls-r1 review): when regenerating StackMapTables for a pre-Java-7 classfile produces a
/// frame that fails verification (for example, merging two missing optional subclasses that fall
/// back to `Object` before a typed call), the failure must be a recorded refusal attributed to
/// the class rather than an unrecorded lazy `VerifyError`.
#[test]
fn pre_java_7_regenerated_frame_verify_error_is_recorded_refusal() {
    let work = work("java6-verify-error-fixture");
    let rt = runtime(&work);
    let caller = write(
        &work.0.join("n/Caller.java"),
        r#"package n;
public class Caller {
    public static void run() {
        try {
            Class<?> c = Class.forName("n.BadMerge", false, Caller.class.getClassLoader());
            c.getDeclaredMethods();
        } catch (Throwable ignored) {
            // Even when mod code catches VerifyError/Throwable, the refusal must stay recorded.
        }
    }
}"#,
    );
    let generator = write(
        &work.0.join("n/GenBadMerge.java"),
        r#"package n;
import java.lang.classfile.*;
import java.lang.constant.*;
import java.nio.file.*;
public class GenBadMerge {
    public static void main(String[] args) throws Exception {
        ClassDesc subA = ClassDesc.of("opt.SubA");
        ClassDesc subB = ClassDesc.of("opt.SubB");
        ClassDesc number = ClassDesc.of("java.lang.Number");
        byte[] bytes = ClassFile.of(ClassFile.StackMapsOption.DROP_STACK_MAPS).build(
            ClassDesc.of("n.BadMerge"),
            cb -> {
                cb.withVersion(50, 0);
                cb.withFlags(ClassFile.ACC_PUBLIC);
                cb.withMethodBody("triggerRewrite", MethodTypeDesc.of(ConstantDescs.CD_String),
                    ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, code -> {
                        code.invokestatic(ClassDesc.of("java.lang.System"), "lineSeparator",
                            MethodTypeDesc.of(ConstantDescs.CD_String));
                        code.areturn();
                    });
                cb.withMethodBody("pick",
                    MethodTypeDesc.of(ConstantDescs.CD_int, ConstantDescs.CD_boolean, subA, subB),
                    ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, code -> {
                        Label lElse = code.newLabel();
                        Label lMerge = code.newLabel();
                        code.iload(0);
                        code.ifeq(lElse);
                        code.aload(1);
                        code.goto_(lMerge);
                        code.labelBinding(lElse);
                        code.aload(2);
                        code.labelBinding(lMerge);
                        code.invokevirtual(number, "intValue", MethodTypeDesc.of(ConstantDescs.CD_int));
                        code.ireturn();
                    });
            });
        Files.write(Path.of(args[0]), bytes);
    }
}"#,
    );
    javac(&["--release", "25"], &[caller, generator], &rt.fixture);
    let bad_path = rt.fixture.join("n/BadMerge.class");
    let status = Command::new("java")
        .arg("-cp")
        .arg(&rt.fixture)
        .arg("n.GenBadMerge")
        .arg(&bad_path)
        .status()
        .unwrap();
    assert!(status.success());
    let bad_bytes = fs::read(&bad_path).unwrap();
    assert_eq!(u16::from_be_bytes([bad_bytes[6], bad_bytes[7]]), 50);

    let mod_path = work.0.join("bad-merge.jar");
    fs::write(
        &mod_path,
        jar(
            json!({"schemaVersion":1,"id":"badmerge","version":"1","entrypoints":{"main":["n.Caller::run"]}}),
            vec![
                (
                    "n/Caller.class",
                    fs::read(rt.fixture.join("n/Caller.class")).unwrap(),
                ),
                ("n/BadMerge.class", bad_bytes),
            ],
        ),
    )
    .unwrap();

    let census = launch(&rt, &[&mod_path], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    let refusals = census["bridge_diagnostics"].to_string();
    assert!(
        refusals.contains("n/BadMerge") && refusals.contains("VerifyError"),
        "expected recorded VerifyError refusal attributed to n/BadMerge in {census}"
    );
}

/// `Module#addReads` passes on the mod loader's own unnamed module (matching Fabric Knot, where
/// all mod/JiJ classes share one unnamed module and JDK 25 `addReads` is a no-op after
/// `requireNonNull`), including dazzleconf's `addReads` + `privateLookupIn` + `unreflectSpecial`
/// default-method pattern. Named modules, shim/parent unnamed modules (as receiver OR target),
/// stand-in modules, and `addOpens`/`addExports` must stay refused.
#[test]
fn module_add_reads_allows_own_unnamed_module_and_refuses_shims_and_named_modules() {
    let work = work("module-addreads-fixture");
    let rt = runtime(&work);
    let src = write(
        &work.0.join("n/ModReads.java"),
        r#"package n;
import java.io.FileInputStream;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import net.fabricmc.loader.api.FabricLoader;
public class ModReads {
    public interface Cfg {
        default String greeting() { return "hello-dazzle"; }
    }
    public static Object kept;
    public static void allowed() throws Throwable {
        Module mine = ModReads.class.getModule();
        if (mine.addReads(Cfg.class.getModule()) != mine) throw new AssertionError("self");
        if (mine.addReads(Object.class.getModule()) != mine) throw new AssertionError("java.base");
        // Null target throws JDK NullPointerException.
        try {
            mine.addReads(null);
            throw new AssertionError("expected NPE");
        } catch (NullPointerException expected) {}
        // Dazzleconf Java11DefaultMethodProvider pattern on a mod config interface.
        Method m = Cfg.class.getMethod("greeting");
        Class<?> decl = m.getDeclaringClass();
        mine.addReads(decl.getModule());
        MethodHandle mh = MethodHandles.privateLookupIn(decl, MethodHandles.lookup())
                .unreflectSpecial(m, decl);
        Cfg proxy = (Cfg) Proxy.newProxyInstance(
                Cfg.class.getClassLoader(),
                new Class<?>[] { Cfg.class },
                (p, method, args) -> mh.bindTo(p).invokeWithArguments(args));
        if (!"hello-dazzle".equals(proxy.greeting())) throw new AssertionError("greeting");
    }
    public static void namedReceiver() {
        kept = Object.class.getModule().addReads(ModReads.class.getModule());
    }
    public static void shimReceiver() {
        kept = FabricLoader.class.getModule().addReads(ModReads.class.getModule());
    }
    public static void shimTarget() {
        kept = ModReads.class.getModule().addReads(FabricLoader.class.getModule());
    }
    public static void standInReceiver() throws Exception {
        // FileInputStream is replaced by a FileStreams stand-in; its getClass() maps to JDK FileInputStream (java.base).
        try (FileInputStream in = new FileInputStream("missing-addreads-test.txt")) {
            kept = in.getClass().getModule().addReads(ModReads.class.getModule());
        } catch (java.io.FileNotFoundException expected) {
            kept = FileInputStream.class.getModule().addReads(ModReads.class.getModule());
        }
    }
    public static void addOpensRefused() {
        kept = ModReads.class.getModule().addOpens("n", Object.class.getModule());
    }
}"#,
    );
    javac(
        &[
            "--release",
            "25",
            "-cp",
            &format!("{}:{}", rt.fixture.display(), rt.classes.display()),
        ],
        &[src],
        &rt.fixture,
    );
    let classes = || {
        ["n/ModReads.class", "n/ModReads$Cfg.class"]
            .into_iter()
            .map(|name| (name, class(&rt.fixture, name)))
            .collect::<Vec<_>>()
    };
    let mod_jar = |file: &str, entry: &str| {
        let path = work.0.join(file);
        fs::write(
            &path,
            jar(
                json!({"schemaVersion":1,"id":"modreads","version":"1","entrypoints":{"main":[entry]}}),
                classes(),
            ),
        )
        .unwrap();
        path
    };

    let ok = mod_jar("ok.jar", "n.ModReads::allowed");
    let census = launch(&rt, &[&ok], "main", true);
    assert_eq!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");

    for (file, entry, expected) in [
        (
            "named.jar",
            "n.ModReads::namedReceiver",
            "java/lang/Module#addReads(Ljava/lang/Module;)Ljava/lang/Module;",
        ),
        (
            "shim-recv.jar",
            "n.ModReads::shimReceiver",
            "java/lang/Module#addReads(Ljava/lang/Module;)Ljava/lang/Module;",
        ),
        (
            "shim-tgt.jar",
            "n.ModReads::shimTarget",
            "java/lang/Module#addReads(Ljava/lang/Module;)Ljava/lang/Module;",
        ),
        (
            "standin.jar",
            "n.ModReads::standInReceiver",
            "java/lang/Module#addReads(Ljava/lang/Module;)Ljava/lang/Module;",
        ),
        (
            "opens.jar",
            "n.ModReads::addOpensRefused",
            "java/lang/Module#addOpens(Ljava/lang/String;Ljava/lang/Module;)Ljava/lang/Module;",
        ),
    ] {
        let refused = mod_jar(file, entry);
        let census = launch(&rt, &[&refused], "main", true);
        assert_eq!(census["verdict"], "refused", "{file}: {census}");
        assert!(
            census["bridge_diagnostics"].to_string().contains(expected),
            "{file}: {census}"
        );
    }
}

/// B1 regression: `LinkedClassTable` intentionally skips `PLATFORM_CLASS_ROOTS` (`kotlin/`,
/// `net/fabricmc/`, `org/slf4j/`, `org/apache/logging/log4j/`). When a non-primary jar's Mixin
/// config plugin initializes a shaded unrelocated `kotlin/...` class on the interpreter host,
/// the JVM still loads that class child-first and runs its `<clinit>` a second time, so the load
/// must stay counted (never silently `ran-clean`).
#[test]
fn non_primary_jar_plugin_initializing_kotlin_class_is_counted() {
    let work = work("b1-kotlin-plugin");
    let rt = runtime(&work);
    let stubs = work.0.join("stubs");
    fs::create_dir(&stubs).unwrap();
    let api = [
        write(
            &work.0.join("org/objectweb/asm/tree/ClassNode.java"),
            "package org.objectweb.asm.tree; public class ClassNode {}",
        ),
        write(
            &work
                .0
                .join("org/spongepowered/asm/mixin/extensibility/IMixinInfo.java"),
            "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo {}",
        ),
        write(
            &work
                .0
                .join("org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin.java"),
            r#"package org.spongepowered.asm.mixin.extensibility;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
public interface IMixinConfigPlugin {
    void onLoad(String mixinPackage);
    String getRefMapperConfig();
    boolean shouldApplyMixin(String targetClassName, String mixinClassName);
    void acceptTargets(Set<String> myTargets, Set<String> otherTargets);
    List<String> getMixins();
    void preApply(String targetClassName, ClassNode targetClass, String mixinClassName, IMixinInfo mixinInfo);
    void postApply(String targetClassName, ClassNode targetClass, String mixinClassName, IMixinInfo mixinInfo);
}"#,
        ),
    ];
    javac(&[], &api, &stubs);
    let sources = [
        write(
            &work.0.join("alpha/Noop.java"),
            "package alpha; public final class Noop { public static void run() {} }",
        ),
        write(
            &work.0.join("kotlin/decafb1/Holder.java"),
            "package kotlin.decafb1; public final class Holder { public static String TAG = \"init\"; }",
        ),
        write(
            &work.0.join("beta/Main.java"),
            "package beta; public final class Main { public static String seen; public static void run() { seen = kotlin.decafb1.Holder.TAG; } }",
        ),
        write(
            &work.0.join("beta/KotlinInitPlugin.java"),
            r#"package beta;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class KotlinInitPlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) { kotlin.decafb1.Holder.TAG = "plugin-" + mixinPackage; }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
        ),
    ];
    javac(&["-cp", stubs.to_str().unwrap()], &sources, &rt.fixture);
    let primary = work.0.join("alpha.jar");
    fs::write(
        &primary,
        jar(
            json!({"schemaVersion":1,"id":"alpha","version":"1","entrypoints":{"main":["alpha.Noop::run"]}}),
            vec![("alpha/Noop.class", class(&rt.fixture, "alpha/Noop.class"))],
        ),
    )
    .unwrap();
    let secondary = work.0.join("beta.jar");
    fs::write(
        &secondary,
        jar(
            json!({"schemaVersion":1,"id":"beta","version":"1","mixins":["beta.mixins.json"],
                "entrypoints":{"main":["beta.Main::run"]}}),
            vec![
                (
                    "kotlin/decafb1/Holder.class",
                    class(&rt.fixture, "kotlin/decafb1/Holder.class"),
                ),
                ("beta/Main.class", class(&rt.fixture, "beta/Main.class")),
                (
                    "beta/KotlinInitPlugin.class",
                    class(&rt.fixture, "beta/KotlinInitPlugin.class"),
                ),
                (
                    "beta.mixins.json",
                    br#"{"required":true,"package":"beta.mixin","plugin":"beta.KotlinInitPlugin","mixins":["LeaveMixin"]}"#.to_vec(),
                ),
            ],
        ),
    )
    .unwrap();

    let census = launch(&rt, &[&primary, &secondary], "main", true);
    assert_eq!(census["verdict"], "hollow", "{census}");
    assert_eq!(
        census["counted_calls"],
        json!({"kotlin/decafb1/Holder#<load>()V": 1}),
        "{census}"
    );
}

/// B1 regression (`weave_counted`): a skipped mixin in a non-primary jar targeting an unrelocated
/// `kotlin/...` class shipped by that jar must still count the unwoven class load when real Mixin
/// is absent.
#[test]
fn non_primary_jar_rejected_weave_on_kotlin_target_is_counted() {
    let work = work("b1-kotlin-weave");
    let rt = runtime(&work);
    let annotations = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../horizon-native-java/tests/fixtures/host_values/p7/stubs");
    let sources = [
        write(
            &work.0.join("alpha2/Noop.java"),
            "package alpha2; public final class Noop { public static void run() {} }",
        ),
        write(
            &work.0.join("kotlin/decafb1/Target.java"),
            "package kotlin.decafb1; public class Target { public static int count() { return 5; } }",
        ),
        write(
            &work.0.join("hooks_kt/CountMixin.java"),
            r#"package hooks_kt;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(kotlin.decafb1.Target.class)
public class CountMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
        write(
            &work.0.join("CrossKt.java"),
            "public class CrossKt { public static int seen; public static void run() { seen = kotlin.decafb1.Target.count(); } }",
        ),
    ];
    javac(
        &["-sourcepath", annotations.to_str().unwrap()],
        &sources,
        &rt.fixture,
    );
    let primary = work.0.join("alpha2.jar");
    fs::write(
        &primary,
        jar(
            json!({"schemaVersion":1,"id":"alpha2","version":"1","entrypoints":{"main":["alpha2.Noop::run"]}}),
            vec![(
                "alpha2/Noop.class",
                class(&rt.fixture, "alpha2/Noop.class"),
            )],
        ),
    )
    .unwrap();
    let secondary = work.0.join("beta2.jar");
    fs::write(
        &secondary,
        jar(
            json!({"schemaVersion":1,"id":"beta2","version":"1","mixins":["hkt.json"],
                "entrypoints":{"main":["CrossKt::run"]}}),
            vec![
                (
                    "kotlin/decafb1/Target.class",
                    class(&rt.fixture, "kotlin/decafb1/Target.class"),
                ),
                ("CrossKt.class", class(&rt.fixture, "CrossKt.class")),
                (
                    "hooks_kt/CountMixin.class",
                    class(&rt.fixture, "hooks_kt/CountMixin.class"),
                ),
                (
                    "hkt.json",
                    br#"{"package":"hooks_kt","mixins":["CountMixin"]}"#.to_vec(),
                ),
            ],
        ),
    )
    .unwrap();

    let census = launch(&rt, &[&primary, &secondary], "main", true);
    assert_eq!(census["verdict"], "hollow", "{census}");
    assert_eq!(
        phase(&census, "entrypoints")["failures"],
        json!([]),
        "{census}"
    );
    assert_eq!(
        census["counted_calls"],
        json!({"kotlin/decafb1/Target#<load>()V": 1}),
        "{census}"
    );
}

/// Compile the trusted worker into this fixture's runtime. The mod jar itself has
/// no access to supervision hooks. Exercise both launchers with identical inputs.
#[test]
fn worker_reporting_in_cli_and_fabric_start() {
    // The late case poisons its JVM permanently. Keep it in its own process.
    let timing = std::env::var("DECAF_REPORT_LATE_WORKER").unwrap_or_default();
    let late = !timing.is_empty();
    if !late {
        let mut failed = Vec::new();
        for when in ["before", "during", "after"] {
            let status = Command::new("timeout")
                .arg("45s")
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "worker_reporting_in_cli_and_fabric_start",
                    "--nocapture",
                ])
                .env("DECAF_REPORT_LATE_WORKER", when)
                .status()
                .unwrap();
            if !status.success() {
                failed.push((when, status));
            }
        }
        assert!(failed.is_empty(), "late report: {failed:?}");
    }
    use decaf_hotspot::embed::{FabricLaunch, start_fabric};
    use decaf_hotspot::vm::{Vm, VmConfig};

    let work = work("worker-report");
    let rt = runtime(&work);
    let entrypoints = include_str!("../java/decaf/rt/fabric/Entrypoints.java").replacen(
        "        resetLaunchState();",
        "        resetLaunchState();\n        decaf.rt.sandbox.WorkerReport.run();",
        1,
    );
    let helper = if late {
        r#"package decaf.rt.sandbox;
import decaf.rt.Refused;
import java.util.concurrent.*;
public class WorkerReport {
    static final CountDownLatch ready = new CountDownLatch(1), release = new CountDownLatch(1);
    static Thread worker;
    public static void run() throws Exception {
        System.setProperty("decaf.threads.test.hooks", "1");
        ModThreads.pushDispatchOrigin("reportmod", "main");
        try {
            // One genuinely targeted worker alongside the unrelated survivor.
            var pool = ModThreads.newSupervisedPoolForTest(1, 1, 1, TimeUnit.DAYS, null, null, null, "r/Report");
            if (!pool.prestartCoreThread()) throw new AssertionError("setup: no pool worker");
            worker = ModThreads.startForTest(() -> {
                ready.countDown();
                try {
                    if (!release.await(10, TimeUnit.SECONDS)) throw new AssertionError("release timeout");
                } catch (InterruptedException e) {
                    new Refused("interrupt-noise");
                    interrupted = true;
                    return;
                }
                new Refused("late-worker");
            }, "late-worker", "r/Report");
            if (!ready.await(2, TimeUnit.SECONDS)) throw new AssertionError("setup: worker not ready");
        } finally { ModThreads.popDispatchOrigin(); }
    }
    static volatile boolean interrupted, shutdown;
    static void poolExit() {
        new Refused("pool-shutdown-noise");
        shutdown = true;
    }
    public static void afterSeal(boolean interrupt) throws InterruptedException {
        if (interrupt) worker.interrupt();
        else release.countDown();
        if (!worker.join(java.time.Duration.ofSeconds(2))) throw new AssertionError("late worker stuck");
        if (interrupted != interrupt) throw new AssertionError("interrupt mismatch");
    }
}"#
    } else {
        r#"package decaf.rt.sandbox;
import decaf.rt.Refused;
public class WorkerReport {
    public static void run() throws Exception {
        System.setProperty("decaf.threads.test.hooks", "1");
        ModThreads.pushDispatchOrigin("reportmod", "main");
        try {
            Thread worker = ModThreads.startForTest(() -> {
                try { throw new Refused("worker-caught"); } catch (Refused ignored) {}
                Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                throw Refused.alreadyCounted("diagnostic-only");
            }, "report-worker", "r/Report");
            ModThreads.joinForTest(worker);
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }
}"#
    };
    let mut sources = vec![
        write(&work.0.join("Entrypoints.java"), &entrypoints),
        write(&work.0.join("WorkerReport.java"), helper),
    ];
    if late {
        let (anchor, replacement) = match timing.as_str() {
            "before" => (
                "        setTeardownInProgressNative(sessionId, true, targets);",
                "        WorkerReport.afterSeal(false);\n        setTeardownInProgressNative(sessionId, true, targets);",
            ),
            "during" => (
                "            boolean clean = stopPools(pools, singleLaunch, deadline);",
                "            WorkerReport.afterSeal(!singleLaunch);\n            boolean clean = stopPools(pools, singleLaunch, deadline);",
            ),
            "after" => (
                "            setTeardownInProgressNative(sessionId, false, null);",
                "            setTeardownInProgressNative(sessionId, false, null);\n            WorkerReport.afterSeal(false);",
            ),
            _ => unreachable!(),
        };
        let threads = include_str!("../java/decaf/rt/sandbox/ModThreads.java").replacen(
            anchor,
            replacement,
            1,
        );
        // Exercise the normal default worker park and shutdown. Inject only
        // its diagnostic, just before the supervised runnable records exit.
        let threads = threads.replacen(
            "tag.exit = WorkerExit.snapshot(tag);",
            "WorkerReport.poolExit(); tag.exit = WorkerExit.snapshot(tag);",
            1,
        ).replacen(
            "boolean clean = stopPools(pools, singleLaunch, deadline);",
            "boolean clean = stopPools(pools, singleLaunch, deadline);\n            if (!WorkerReport.shutdown) throw new AssertionError(\"pool did not exit\");",
            1,
        );
        assert!(threads.contains("WorkerReport.afterSeal("));
        assert!(threads.contains("WorkerReport.poolExit();"));
        assert!(threads.contains("if (!WorkerReport.shutdown)"));
        sources.push(write(&work.0.join("ModThreads.java"), &threads));
    }
    javac(
        &["--release", "25", "-cp", rt.classes.to_str().unwrap()],
        &sources,
        &rt.classes,
    );
    let source = write(
        &work.0.join("Report.java"),
        "package r; public class Report { public static void run() {} }",
    );
    javac(&["--release", "25"], &[source], &rt.fixture);
    let root = work.0.join("worker.jar");
    fs::write(
        &root,
        jar(
            json!({"schemaVersion":1,"id":"reportmod","version":"1","entrypoints":{"main":["r.Report::run"]}}),
            vec![("r/Report.class", class(&rt.fixture, "r/Report.class"))],
        ),
    )
    .unwrap();
    let cli = launch(&rt, &[&root], "main", false);
    let failures = if late {
        ["mod-thread reportmod late (main): late-worker"]
    } else {
        ["mod-thread reportmod (main): worker-caught"]
    };
    let census = late.then(|| launch(&rt, &[&root], "main", true));
    if !late {
        assert_eq!(cli["failed"], json!(failures), "{cli}");
        assert_eq!(cli["unknown_host_call_count"], 1, "{cli}");
        assert_eq!(cli["bridge_refusals"], json!(["worker-caught"]), "{cli}");
    }

    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap();
    let jars = [root.display().to_string()];
    let launch = FabricLaunch {
        jars: &jars,
        kind: "main",
        facts: rt.facts.to_str().unwrap(),
        resolver: &resolver,
        game_version: None,
    };
    let mut config = VmConfig::from_env(rt.classes.to_str().unwrap()).unwrap();
    config.options.push("-Ddecaf.spike.facts=1".into());
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    {
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all local refs are scoped to this attachment.
        let mut env = unsafe { attachment.raw_env() };
        let (result, _session) = start_fabric(&mut env, &launch).unwrap();
        // The trusted fixture injects a real interrupt during embedded teardown
        // to exercise diagnostic filtering. Production leaves raw workers alone.
        // The CLI control releases the survivor without an interrupt.
        let noise = timing == "during";
        if noise {
            assert!(result.failures.is_empty(), "{:?}", result.failures);
        } else {
            assert_eq!(result.failures, failures);
        }
        assert_eq!(result.bridge_counted, usize::from(!noise));
        assert_eq!(
            result.host.unknown_host_call_count(),
            1 + usize::from(!noise)
        );
        if let Some(census) = census {
            let expected = [
                (
                    "bridge: hotspot: late mod-thread event: late-worker".to_string(),
                    1,
                ),
                ("hotspot#mod thread outlived session()V".to_string(), 1),
            ];
            let embedded = result.host.unknown_host_calls();
            assert_eq!(embedded, expected[usize::from(noise)..]);
            eprintln!(
                "report {timing} cli={} late={} keys={} failed={} facts={} reason={} embed={} keys={embedded:?} failed={:?}",
                cli["verdict"],
                cli["late_mod_thread_events"],
                cli["unknown_host_calls"],
                cli["failed"],
                census["verdict"],
                census["reason"],
                result.bridge_counted,
                result.failures
            );
            assert_eq!(cli["late_mod_thread_events"], 1, "{cli}");
            assert_eq!(cli["failed"], json!(failures), "{cli}");
            assert_eq!(cli["verdict"], "ran-partial", "{cli}");
            assert_eq!(cli["unknown_host_call_count"], 2);
            assert_eq!(cli["unknown_host_calls"], json!(expected));
            assert_eq!(census["verdict"], "partial");
            assert_eq!(census["reason"], failures[0]);
            assert_eq!(phase(&census, "entrypoints")["failures"], json!(failures));
            for (key, n) in expected {
                assert_eq!(census["counted_calls"][key], n);
            }
        }
    }
    // SAFETY: detached, no live workers.
    unsafe { vm.destroy() }.unwrap();
}

#[test]
fn dispatch_monitor_cannot_hold_the_cli_report_hostage() {
    let work = work("held-dispatch");
    let rt = runtime(&work);
    let entrypoints = include_str!("../java/decaf/rt/fabric/Entrypoints.java").replacen(
        "        resetLaunchState();",
        "        resetLaunchState();\n        decaf.rt.sandbox.HoldDispatch.run();",
        1,
    );
    let helper = r#"package decaf.rt.sandbox;
import java.nio.file.*;
import java.util.concurrent.*;

public class HoldDispatch {
    public static void run() throws Exception {
        System.setProperty("decaf.threads.test.hooks", "1");
        Thread dispatch = Thread.currentThread();
        if ("rename".equals(System.getenv("HOLD_MODE"))) ModThreads.setName(dispatch, "renamed");
        var held = new CountDownLatch(1);
        Path marker = Path.of(System.getenv("HOLD_MARKER"));
        ModThreads.pushDispatchOrigin("holder", "main");
        try {
            ModThreads.startForTest(() -> {
                synchronized (dispatch) {
                    try {
                        Files.writeString(marker, "held");
                        held.countDown();
                        Thread.sleep(7500);
                        Files.writeString(marker, "watchdog");
                    } catch (Exception e) { throw new AssertionError(e); }
                }
            }, "monitor-owner", "r/Report");
            if (!held.await(2, TimeUnit.SECONDS)) throw new AssertionError("setup: dispatch not held");
        } finally { ModThreads.popDispatchOrigin(); }
    }
}"#;
    javac(
        &["--release", "25", "-cp", rt.classes.to_str().unwrap()],
        &[
            write(&work.0.join("Entrypoints.java"), &entrypoints),
            write(&work.0.join("HoldDispatch.java"), helper),
        ],
        &rt.classes,
    );
    let source = write(
        &work.0.join("Report.java"),
        "package r; public class Report { public static void run() {} }",
    );
    javac(&["--release", "25"], &[source], &rt.fixture);
    let root = work.0.join("holder.jar");
    fs::write(&root,jar(json!({"schemaVersion":1,"id":"holder","version":"1","entrypoints":{"main":["r.Report::run"]}}),
        vec![("r/Report.class",class(&rt.fixture,"r/Report.class"))])).unwrap();
    let mut failures = Vec::new();
    for mode in ["unchanged", "rename"] {
        let marker = work.0.join(mode);
        let report_file = work.0.join("report.json");
        let mut command = Command::new("timeout");
        command
            .args([
                "-k",
                "2s",
                "17s",
                env!("CARGO_BIN_EXE_decaf-hotspot"),
                "run",
                "--kind",
                "main",
                "--cp",
            ])
            .arg(&rt.classes)
            .arg("--facts")
            .arg(&rt.facts)
            .arg(&root)
            .env("TMPDIR", &rt.tmp)
            .env("DECAF_SPIKE_FACTS", "1")
            .env("HOLD_MODE", mode)
            .env("HOLD_MARKER", &marker);
        if mode == "rename" {
            command.arg("--report-file").arg(&report_file);
        }
        let out = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        let state =
            fs::read_to_string(&marker).unwrap_or_else(|e| panic!("setup {mode}: {e}, {stderr}"));
        let result = if mode == "rename" {
            fs::read(&report_file).unwrap()
        } else {
            out.stdout
        };
        let report: Value = serde_json::from_slice(&result)
            .unwrap_or_else(|e| panic!("report {mode}: {e}, {stderr}"));
        assert_eq!(
            report["unknown_host_calls"],
            json!([["hotspot#mod thread outlived session()V", 1]]),
            "{report}"
        );
        assert_eq!(report["verdict"], "ran-hollow");
        eprintln!(
            "dispatch {mode}: marker={state} exit={} stderr={stderr}",
            out.status
        );
        if state != "held"
            || out.status.code() != Some(124)
            || !stderr.contains("JNI detach timed out")
        {
            failures.push(mode);
        }
    }
    assert!(
        failures.is_empty(),
        "dispatch watchdog or missing bounded detach failure: {failures:?}"
    );
}

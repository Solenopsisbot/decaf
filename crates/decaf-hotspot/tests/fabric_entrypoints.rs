//! A generated two-level JiJ with a private static custom method, a repeated declaration,
//! an inherited initializer, and a side stage. Each step checks what the previous one did.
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

#[test]
fn selected_libraries_and_entrypoint_receivers_share_one_vm() {
    let work =
        Work(std::env::temp_dir().join(format!("decaf-entrypoint-fixture-{}", std::process::id())));
    fs::create_dir(&work.0).unwrap();
    let classes = work.0.join("rt");
    let fixture = work.0.join("fixture");
    fs::create_dir(&classes).unwrap();
    fs::create_dir(&fixture).unwrap();
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt");
    let mut javac = Command::new("javac");
    javac
        .args(["--release", "25", "-d"])
        .arg(&classes)
        .arg("-sourcepath")
        .arg(runtime.ancestors().nth(2).unwrap());
    javac.arg(runtime.join("fabric/Entrypoints.java"));
    for (class, source) in [
        (
            "net/fabricmc/api/DedicatedServerModInitializer",
            "package net.fabricmc.api; public interface DedicatedServerModInitializer { void onInitializeServer(); }",
        ),
        (
            "net/fabricmc/loader/api/FabricLoader",
            r#"package net.fabricmc.loader.api;
         public interface FabricLoader {
            static FabricLoader getInstance() { return new FabricLoader() {}; }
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
            "net/fabricmc/fabric/impl/Shadow",
            "package net.fabricmc.fabric.impl; public class Shadow {}",
        ),
        (
            "decaf/rt/sandbox/Boundary",
            r#"package decaf.rt.sandbox;
          public class Boundary {
            private static int refusals;
            public static void mark() { refusals++; }
            public static int refusalCount() { return refusals; }
            public static String refusalAt(int i) { return i < refusals ? "fixture sandbox refusal" : null; }
          }"#,
        ),
    ] {
        let path = work.0.join(format!("{class}.java"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, source).unwrap();
        javac.arg(path);
    }
    let compiled = javac.output().unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let source = work.0.join("Stages.java");
    fs::write(
        &source,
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
            for (Class<?> parent : new Class<?>[]{com.google.gson.Shadow.class, net.fabricmc.fabric.impl.Shadow.class})
                if (parent.getClassLoader() != FabricLoader.class.getClassLoader()
                    || !"file".equals(parent.getResource("Shadow.class").getProtocol()))
                    throw new AssertionError("mod shadowed host " + parent);
            if (++step != 1) throw new AssertionError();
            if (!"jar".equals(Library.class.getResource("/Stages$Library.class").getProtocol()))
                throw new AssertionError("parent shadowed the selected class resource");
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
    public static void sandbox() { decaf.rt.sandbox.Boundary.mark(); }
    public static void custom() { if (++step != 5) throw new AssertionError(); }
}"#,
    )
    .unwrap();
    assert!(
        Command::new("javac")
            .arg("-d")
            .arg(&fixture)
            .arg("-cp")
            .arg(&classes)
            .arg(source)
            .status()
            .unwrap()
            .success()
    );
    // A regular selected mod wins over its parent shadow. Game libraries and Fabric API use the parent.
    fs::copy(
        fixture.join("Stages$Library.class"),
        classes.join("Stages$Library.class"),
    )
    .unwrap();
    let callback = work.0.join("TargetMixin.java");
    fs::write(
        &callback,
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
    )
    .unwrap();
    let annotations = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../horizon-native-java/tests/fixtures/host_values/p7/stubs");
    assert!(
        Command::new("javac")
            .arg("-sourcepath")
            .arg(&annotations)
            .arg("-d")
            .arg(&fixture)
            .arg(annotations.parent().unwrap().join("demo/Target.java"))
            .arg(callback)
            .status()
            .unwrap()
            .success()
    );
    let cross = work.0.join("Cross.java");
    fs::write(
        &cross,
        "public class Cross { public static void run() { demo.Target.run(); } }",
    )
    .unwrap();
    assert!(
        Command::new("javac")
            .arg("-cp")
            .arg(&fixture)
            .arg("-d")
            .arg(&fixture)
            .arg(cross)
            .status()
            .unwrap()
            .success()
    );
    let file = |name| (name, fs::read(fixture.join(name)).unwrap());
    let lib = jar(
        json!({"id":"lib","version":"1","entrypoints":{"main":[{"value":"Stages$Library::start","adapter":"kotlin"}]}}),
        vec![file("Stages$Library.class")],
    );
    let middle = jar(
        json!({"id":"middle","version":"1","jars":[{"file":"shared/lib.jar"}]}),
        vec![("shared/lib.jar", lib)],
    );
    let root = jar(
        json!({"id":"root","version":"1","jars":[{"file":"inner/lib.jar"}],"depends":{"lib":"*"},
        "mixins":["hooks.json"], "entrypoints":{"main":["Stages$Main","Stages$Main"],
        "server":["Stages$Side"],"check":["Stages::custom"],"guard":["demo.Target::run"],"blocked":["Stages::sandbox"]}}),
        vec![
            ("inner/lib.jar", middle),
            file("Stages.class"),
            (
                "com/google/gson/Shadow.class",
                fs::read(classes.join("com/google/gson/Shadow.class")).unwrap(),
            ),
            (
                "net/fabricmc/fabric/impl/Shadow.class",
                fs::read(classes.join("net/fabricmc/fabric/impl/Shadow.class")).unwrap(),
            ),
            file("Stages$Main.class"),
            file("Stages$Base.class"),
            file("Stages$Side.class"),
            file("demo/Target.class"),
            file("hooks/TargetMixin.class"),
            (
                "hooks.json",
                br#"{"package":"hooks","mixins":["TargetMixin"]}"#.to_vec(),
            ),
        ],
    );
    let path = work.0.join("root.jar");
    fs::write(&path, root).unwrap();
    let model = horizon_native_java::NativeJar::from_path(&path)
        .unwrap()
        .plan_load_time_weave(horizon_native_java::MixinSide::Server);
    assert!(
        model.classes.classes.contains_key("demo/Target"),
        "{model:?}"
    );
    let facts = work.0.join("facts.txt");
    fs::write(&facts, "").unwrap();
    let tmp = work.0.join("tmp");
    fs::create_dir(&tmp).unwrap();
    let run = |jars: &[&Path], stage, census| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
        command
            .env("TMPDIR", &tmp)
            .args(["run", "--kind", stage, "--cp"])
            .arg(&classes)
            .arg("--facts")
            .arg(&facts)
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
            !fs::read_dir(&tmp)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("decaf-fabric-"))
        );
        serde_json::from_slice::<Value>(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
    };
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
            .contains("fixture sandbox refusal")
    );

    // The declaring jar and its nested target share no class bytes. Decaf identifies
    // the external weave explicitly. HotSpot permits the original class with a load count.
    let target = jar(
        json!({"id":"target","version":"1"}),
        vec![file("demo/Target.class")],
    );
    let sibling = work.0.join("sibling.jar");
    fs::write(&sibling, &target).unwrap();
    let external = jar(
        json!({"id":"external","version":"1","mixins":["hooks.json"],
        "jars":[{"file":"target.jar"}],"entrypoints":{"check":["Cross::run"]}}),
        vec![
            ("target.jar", target),
            file("Cross.class"),
            file("hooks/TargetMixin.class"),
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
    let runner = horizon_native_java::NativeJar::from_path(&external).unwrap();
    assert!(
        runner
            .plan_load_time_weave(horizon_native_java::MixinSide::Server)
            .skipped
            .iter()
            .any(|row| row.target.owner == "demo/Target"
                && row.reason == horizon_native_java::MixinSkipReason::TargetOutsideJar)
    );
    let mut native_host = runner
        .try_seed_host(horizon_native_java::StdHost::with_counted_history())
        .unwrap();
    let native = runner.execute("Cross", Some("run"), "main", &mut native_host);
    assert!(native.is_ok(), "{native:?}");
    assert!(
        native_host.unknown_host_calls().is_empty(),
        "{:?}",
        native_host.unknown_host_calls()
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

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
public class Stages {
    static int step;
    public static class Library {
        private Library() { throw new AssertionError("static target constructed"); }
        private static void start() {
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
    public static class Side {
        public void onInitializeServer() { if (++step != 4) throw new AssertionError(); }
    }
    public static void custom() { if (++step != 5) throw new AssertionError(); }
}"#,
    )
    .unwrap();
    assert!(
        Command::new("javac")
            .arg("-d")
            .arg(&fixture)
            .arg(source)
            .status()
            .unwrap()
            .success()
    );
    // The full H3 surface also declares Fabric implementation classes. A selected
    // library's real initializer and its class resource must win over the parent's copy.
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
    private static void before(CallbackInfo ci) {}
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
        "server":["Stages$Side"],"check":["Stages::custom"],"guard":["demo.Target::run"]}}),
        vec![
            ("inner/lib.jar", middle),
            file("Stages.class"),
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
    let run = |stage| {
        let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
            .args(["run", "--kind", stage, "--cp"])
            .arg(&classes)
            .arg("--facts")
            .arg(&facts)
            .arg(&path)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
    };
    let report = run("main,server,check");
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(
        report["entrypoint_stages"],
        json!(["main", "main", "main", "server", "check"])
    );
    let guard = run("guard");
    assert_eq!(guard["verdict"], "refused", "{guard}");
    assert_eq!(
        guard["unknown_host_calls"],
        json!([["demo/Target#<load>()V", 1]]),
        "{guard}"
    );
}

//! A generated two-level JiJ with a private static custom method, a repeated declaration,
//! an inherited initializer, and a side stage. Each step checks what the previous one did.
//! The tests after it pin three loads the loader must never answer silently.
use horizon_native_java::{MixinSide, MixinSkipReason, NativeJar, StdHost};
use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Read, Write};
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
    let mut sources: Vec<PathBuf> = ["", "placeholder", "sandbox", "fabric", "mixin", "logging"]
        .into_iter()
        .flat_map(|dir| fs::read_dir(rt.join(dir)).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "java"))
        .collect();
    for (name, text) in [
        (
            "net/fabricmc/loader/api/entrypoint/PreLaunchEntrypoint",
            "package net.fabricmc.loader.api.entrypoint; public interface PreLaunchEntrypoint { void onPreLaunch(); }",
        ),
        (
            "net/fabricmc/api/ModInitializer",
            "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
        ),
        (
            "net/fabricmc/api/ClientModInitializer",
            "package net.fabricmc.api; public interface ClientModInitializer { void onInitializeClient(); }",
        ),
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
    launch_with_args(rt, jars, stage, census, &[])
}

fn launch_with_args(
    rt: &Runtime,
    jars: &[&Path],
    stage: &str,
    census: bool,
    args: &[&str],
) -> Value {
    let command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    launch_command(command, rt, jars, stage, census, args)
}

/// [`launch_with_args`] through `command`, which names the driver.
fn launch_command(
    mut command: Command,
    rt: &Runtime,
    jars: &[&Path],
    stage: &str,
    census: bool,
    args: &[&str],
) -> Value {
    command
        .env("TMPDIR", &rt.tmp)
        .args(["run", "--kind", stage, "--cp"])
        .arg(&rt.classes)
        .arg("--facts")
        .arg(&rt.facts)
        .env("DECAF_SPIKE_FACTS", "1")
        .args(args)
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

/// Knot.init gives each declaration to PreLaunchEntrypoint::onPreLaunch before
/// the game hooks. NewEntry caches per declaration and requested interface.
#[test]
fn pre_launch_uses_typed_slots_in_declaration_order() {
    let work = work("pre-launch");
    let rt = runtime(&work);
    let source = write(
        &work.0.join("Early.java"),
        r#"import net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint;
import net.fabricmc.loader.api.FabricLoader;
public class Early implements PreLaunchEntrypoint {
    static int constructed, called;
    final int ordinal = constructed++;
    static java.util.List<PreLaunchEntrypoint> query() {
        return FabricLoader.getInstance().getEntrypoints("preLaunch", PreLaunchEntrypoint.class);
    }
    public void onPreLaunch() {
        if (ordinal != called++ || query().get(ordinal) != this) throw new AssertionError();
        if (query().get(2) != query().get(2)) throw new AssertionError("proxy identity");
    }
    public static void boot() { if (++called != 3) throw new AssertionError(); }
    public static final PreLaunchEntrypoint FIELD = () -> {
        if (++called != 4 || query().get(3) != Early.FIELD) throw new AssertionError();
    };
    public static class Member {
        static int created;
        public Member() { created++; }
        public int run() {
            if (++called != 5 || created != 1) throw new AssertionError("bound receiver");
            return 10;
        }
    }
    public static void main() {
        if (called != 5 || constructed != 2 || Member.created != 2) throw new AssertionError("wrong order");
    }
    public static class Recursive implements PreLaunchEntrypoint {
        static PreLaunchEntrypoint first;
        static int created;
        public Recursive() {
            if (++created == 1) first = FabricLoader.getInstance()
                .getEntrypoints("preLaunch", PreLaunchEntrypoint.class).getFirst();
        }
        public void onPreLaunch() {
            if (created != 2 || first != this) throw new AssertionError("putIfAbsent");
        }
    }
    public static class Bad {
        public static void onPreLaunch() { throw new AssertionError("not an initializer"); }
    }
    public static class Later implements PreLaunchEntrypoint {
        public void onPreLaunch() {}
        public static void main() {}
        public static void server() { throw new AssertionError("server failed"); }
    }
    public static class Caught implements PreLaunchEntrypoint {
        public void onPreLaunch() {
            try { System.loadLibrary("decaf-fixture-absent"); } catch (Throwable ignored) {}
        }
    }
}"#,
    );
    javac(
        &["-cp", rt.classes.to_str().unwrap()],
        &[source],
        &rt.fixture,
    );
    let file = |name: &'static str| (name, class(&rt.fixture, name));
    // Run each jar in a fresh JVM with Loader's own API instead of the fixture shadows.
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap();
    let classes = work.0.join("oracle");
    javac(
        &["-cp", &resolver],
        &[PathBuf::from("tests/oracle/PreLaunchOracle.java")],
        &classes,
    );
    let oracle = |jar: &Path, expected: &str| {
        let output = Command::new("java")
            .current_dir(&work.0)
            .args([
                "-cp",
                &format!("{}:{resolver}", classes.display()),
                "PreLaunchOracle",
            ])
            .arg(jar)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        eprintln!("{}: {stdout}", jar.display());
        assert!(
            output.status.success() && stdout.lines().any(|line| line == expected),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let root = work.0.join("early.jar");
    fs::write(
        &root,
        jar(
            json!({"schemaVersion":1,"id":"early","version":"1",
                   "entrypoints":{"preLaunch":["Early","Early","Early::boot","Early::FIELD",
                   "Early$Member::run","Early$Member::<init>"],"main":["Early::main"]}}),
            vec![file("Early.class"), file("Early$Member.class")],
        ),
    )
    .unwrap();
    oracle(&root, "oracle returned 7");
    let report = launch(&rt, &[&root], "preLaunch,main,server", false);
    assert_eq!(report["after_failed_prelaunch"], false);
    assert!(
        report["entrypoint_results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| { row["after_failed_prelaunch"] == false && row["returned"] == true })
    );
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(
        report["entrypoint_stages"],
        json!([
            "preLaunch",
            "preLaunch",
            "preLaunch",
            "preLaunch",
            "preLaunch",
            "preLaunch",
            "main"
        ])
    );
    let recursive = work.0.join("recursive.jar");
    fs::write(
        &recursive,
        jar(
            json!({"schemaVersion":1,"id":"recursive","version":"1",
                   "entrypoints":{"preLaunch":["Early$Recursive"]}}),
            vec![file("Early$Recursive.class")],
        ),
    )
    .unwrap();
    oracle(&recursive, "oracle returned 1");
    let report = launch(&rt, &[&recursive], "preLaunch", false);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    let mixed = work.0.join("mixed.jar");
    fs::write(
        &mixed,
        jar(
            json!({"schemaVersion":1,"id":"mixed","version":"1",
                   "entrypoints":{"preLaunch":["Early$Bad","Early$Later"],
                   "main":["Early$Later::main"],"server":["Early$Later::server"]}}),
            vec![file("Early$Bad.class"), file("Early$Later.class")],
        ),
    )
    .unwrap();
    oracle(&mixed, "oracle cast failure 1");
    for census in [false, true] {
        let report = launch(&rt, &[&mixed], "preLaunch,main,server", census);
        assert_eq!(report["after_failed_prelaunch"], true, "{report}");
        assert_eq!(
            report["entrypoint_results"],
            json!([
                {"stage":"preLaunch","class":"Early$Bad","returned":false,"after_failed_prelaunch":false},
                {"stage":"preLaunch","class":"Early$Later","returned":true,"after_failed_prelaunch":false},
                {"stage":"main","class":"Early$Later","returned":true,"after_failed_prelaunch":true,"hypothetical":true},
                {"stage":"server","class":"Early$Later","returned":false,"after_failed_prelaunch":true,"hypothetical":true}
            ])
        );
    }
    let bad = work.0.join("bad.jar");
    fs::write(
        &bad,
        jar(
            json!({"schemaVersion":1,"id":"bad","version":"1",
                   "entrypoints":{"preLaunch":["Early$Bad","Early$Caught"]}}),
            vec![file("Early$Bad.class"), file("Early$Caught.class")],
        ),
    )
    .unwrap();
    let report = launch(&rt, &[&bad], "preLaunch", false);
    let failures = report["failed"].as_array().unwrap();
    assert_eq!(failures.len(), 2, "{report}");
    assert!(failures[0].as_str().unwrap().contains("cannot be cast to"));
    assert!(failures[1].as_str().unwrap().contains("loadLibrary"));
}

/// Fabric finishes main across all mods and aborts before the side-specific stage.
#[test]
fn a_failed_main_makes_the_whole_next_stage_hypothetical() {
    let work = work("failed-main");
    let rt = runtime(&work);
    let write_jar = |name: &str, class_name: &str, body: &str| {
        let source = write(
            &work.0.join(format!("{class_name}.java")),
            &format!(
                "public class {class_name} {{ public static void start() {{ {body} }} public static void later() {{}} }}"
            ),
        );
        javac(&[], &[source], &rt.fixture);
        let path = work.0.join(format!("{name}.jar"));
        let metadata = json!({"schemaVersion":1,"id":name,"version":"1",
        "entrypoints":{
            "main":[format!("{class_name}::start")],
            "server":[format!("{class_name}::later")],
            "client":[format!("{class_name}::later")]
        }});
        let file = format!("{class_name}.class");
        let bytes = class(&rt.fixture, &file);
        fs::write(&path, jar(metadata, vec![(file.as_str(), bytes)])).unwrap();
        path
    };
    let half = write_jar("half", "Half", "throw new AssertionError();");
    let whole = write_jar("whole", "Whole", "");
    for (side, census) in [("server", false), ("client", true)] {
        let report = launch(&rt, &[&half, &whole], &format!("main,{side}"), census);
        assert_eq!(report["after_failed_main"], true, "{report}");
        let rows = report["entrypoint_results"].as_array().unwrap();
        assert_eq!(rows.len(), 4, "{report}");
        for (index, row) in rows.iter().enumerate() {
            let later = index >= 2;
            assert_eq!(row["stage"], if later { side } else { "main" });
            assert_eq!(row["returned"], later || row["class"] == "Whole", "{row}");
            assert_eq!(row["hypothetical"] == true, later, "{row}");
            assert_eq!(row["after_failed_main"] == true, later, "{row}");
            assert_eq!(row["after_failed_prelaunch"], false);
        }
    }
}

/// An entrypoint that fails inside another jar's code leaves that code half done, and the other jar's
/// own entrypoint can return for that reason alone. The report says which entrypoints those are.
#[test]
fn an_entrypoint_behind_unfinished_code_of_its_jar_is_marked() {
    let work = work("unfinished");
    let rt = runtime(&work);
    let source = write(
        &work.0.join("Users.java"),
        r#"public class Users {
    public static void load() { Loader.load(); }
    public static void touch() { Broken.touch(); }
    public static void own() { throw new AssertionError("its own"); }
}
class Loader {
    static boolean started;
    static void load() {
        if (started) return;
        started = true;
        throw new AssertionError("half done");
    }
}
class Broken {
    static int value = Integer.parseInt("x");
    static void touch() {}
}
class Library2 { public static void main() {} }
class Apart { public static void main() {} }"#,
    );
    let library = write(
        &work.0.join("Library.java"),
        r#"public class Library implements net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint {
    public void onPreLaunch() {}
    public static void main() { Loader.load(); }
}"#,
    );
    javac(
        &["-cp", rt.classes.to_str().unwrap()],
        &[source, library],
        &rt.fixture,
    );
    let file = |name: &'static str| (name, class(&rt.fixture, name));
    let write_jar = |name: &str, metadata: Value, files| {
        let path = work.0.join(format!("{name}.jar"));
        fs::write(&path, jar(metadata, files)).unwrap();
        path
    };
    let users = write_jar(
        "users",
        json!({"schemaVersion":1,"id":"a_users","version":"1",
               "entrypoints":{"main":["Users::load","Users::touch","Users::own"]}}),
        vec![file("Users.class")],
    );
    let library = write_jar(
        "library",
        json!({"schemaVersion":1,"id":"b_library","version":"1",
               "entrypoints":{"preLaunch":["Library"],"main":["Library::main"]}}),
        vec![
            file("Library.class"),
            file("Loader.class"),
            file("Broken.class"),
        ],
    );
    let apart = write_jar(
        "apart",
        json!({"schemaVersion":1,"id":"c_apart","version":"1",
               "entrypoints":{"main":["Apart::main","Library2::main"]}}),
        vec![file("Apart.class"), file("Library2.class")],
    );
    let report = launch(&rt, &[&users, &library, &apart], "preLaunch,main", false);
    let rows = report["entrypoint_results"].as_array().unwrap();
    let row = |stage: &str, class: &str| {
        let mut found = rows
            .iter()
            .filter(|row| row["stage"] == stage && row["class"] == class);
        found.next().unwrap_or_else(|| panic!("{class}: {report}"))
    };
    let users: Vec<_> = rows.iter().filter(|row| row["class"] == "Users").collect();
    assert_eq!(users.len(), 3, "{report}");
    assert!(users.iter().all(|row| row["returned"] == false), "{report}");
    let at = |wanted: &Value| rows.iter().position(|row| std::ptr::eq(row, wanted));
    let (load, touch) = (at(users[0]).unwrap(), at(users[1]).unwrap());
    let library = row("main", "Library");
    assert_eq!(library["returned"], true, "{report}");
    assert!(at(library) > Some(touch), "{report}");
    assert_eq!(library["jar_left_unfinished_by"], json!([load, touch]));
    // Their own jar was on the stack as well.
    assert_eq!(users[2]["jar_left_unfinished_by"], json!([load, touch]));
    for (stage, class) in [
        ("preLaunch", "Library"),
        ("main", "Apart"),
        ("main", "Library2"),
    ] {
        let row = row(stage, class);
        assert_eq!(row["returned"], true, "{class}: {report}");
        assert_eq!(row["jar_left_unfinished_by"], Value::Null, "{class}");
    }
    assert_eq!(users[0]["jar_left_unfinished_by"], Value::Null);
    // The first failure is also where walks of the block registry stop being known.
    let why = report["block_registry_unknown"].as_str().unwrap();
    assert!(why.contains("half done"), "{why}");
}

/// NewEntry.getOrCreate synchronizes on the individual entry. Two constructors
/// for distinct entries can rendezvous, even when the class is the same.
#[test]
fn pre_launch_queries_lock_each_declaration_independently() {
    let work = work("pre-launch-lock");
    let rt = runtime(&work);
    let probe = write(
        &work.0.join("LockProbe.java"),
        r#"import decaf.rt.fabric.Entrypoints;
import java.util.concurrent.*;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint;
public class LockProbe {
    private static final CyclicBarrier barrier = new CyclicBarrier(2);
    public static void meet() throws Exception { barrier.await(5, TimeUnit.SECONDS); }
    private static Object query(String key) {
        try {
            return Entrypoints.getEntrypoints(FabricLoader.getInstance(), key, PreLaunchEntrypoint.class).getFirst();
        } catch (Throwable t) { throw new AssertionError(t); }
    }
    public static void main(String[] args) throws Exception {
        String[] none = {};
        String[] rows = {"preLaunch", "Rendezvous", "", "default", "test", "Rendezvous",
                         "other", "Rendezvous", "", "default", "test", "Rendezvous"};
        Entrypoints.open(new String[]{args[0]}, args[1], none, none, none, none, none, "SERVER", none, rows);
        try (var pool = Executors.newFixedThreadPool(2)) {
            var a = pool.submit(() -> query("preLaunch"));
            var b = pool.submit(() -> query("other"));
            if (a.get() == b.get() || a.get() != query("preLaunch") || b.get() != query("other"))
                throw new AssertionError("slot identities");
        }
    }
}"#,
    );
    let entry = write(
        &work.0.join("Rendezvous.java"),
        r#"public class Rendezvous implements net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint {
    public Rendezvous() throws Exception { LockProbe.meet(); }
    public void onPreLaunch() {}
}"#,
    );
    let flags = ["-cp", rt.classes.to_str().unwrap()];
    javac(&flags, &[probe], &rt.classes);
    javac(&flags, &[entry], &rt.fixture);
    let root = work.0.join("lock.jar");
    fs::write(
        &root,
        jar(
            json!({"schemaVersion":1,"id":"test","version":"1"}),
            vec![("Rendezvous.class", class(&rt.fixture, "Rendezvous.class"))],
        ),
    )
    .unwrap();
    let output = Command::new("java")
        .arg("-cp")
        .arg(&rt.classes)
        .env("DECAF_SPIKE_FACTS", "1")
        .arg("LockProbe")
        .arg(root)
        .arg(&rt.facts)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Loader 0.20.1 finishModLoading adds aardvark before zulu even when the former
/// is nested. Both paths supply Winner, so the class actually defined is observable.
#[test]
fn fabric_class_path_interleaves_nested_providers_even_without_load_late() {
    let work = work("nested-class-path");
    let rt = runtime(&work);
    let winner = |value: &str| {
        let source = write(
            &work.0.join("Winner.java"),
            &format!(
                r#"public class Winner {{
                    public static void check() {{ throw new AssertionError("OBSERVED {value}"); }}
                }}"#
            ),
        );
        javac(&[], &[source], &rt.fixture);
        ("Winner.class", class(&rt.fixture, "Winner.class"))
    };
    let child = jar(
        json!({"schemaVersion":1,"id":"aardvark","version":"1"}),
        vec![winner("nested")],
    );
    let root = work.0.join("zulu.jar");
    fs::write(
        &root,
        jar(
            json!({"schemaVersion":1,"id":"zulu","version":"1","jars":[{"file":"child.jar"}],
                   "entrypoints":{"check":["Winner::check"]}}),
            vec![winner("root"), ("child.jar", child)],
        ),
    )
    .unwrap();
    for (args, expected) in [
        (&[][..], "nested"),
        (&["--fabric-load-late", "absent"], "nested"),
        (&["--fabric-load-late", "aardvark"], "root"),
    ] {
        let report = launch_with_args(&rt, &[&root], "check", false, args);
        assert!(
            report["failed"][0]
                .as_str()
                .unwrap()
                .contains(&format!("OBSERVED {expected}")),
            "{report}"
        );
    }
}

/// The stage and the loader query must agree, including the nested provider. A repeated
/// id moves again, whereas a provided alias, wrong case and leading space never match.
#[test]
fn fabric_load_late_orders_entrypoints_and_queries() {
    let work = work("load-late");
    let rt = runtime(&work);
    let source = write(
        &work.0.join("Order.java"),
        r#"import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.loader.api.FabricLoader;
public class Order {
    static String order = "";
    static void add(DedicatedServerModInitializer self, String id) {
        var queried = FabricLoader.getInstance().getEntrypoints("server", DedicatedServerModInitializer.class);
        if (queried.size() != 3 || queried.get(order.length()) != self)
            throw new AssertionError("query disagrees at " + id);
        order += id;
    }
    public static class A implements DedicatedServerModInitializer {
        public void onInitializeServer() { add(this, "a"); }
    }
    public static class B implements DedicatedServerModInitializer {
        public void onInitializeServer() { add(this, "b"); }
    }
    public static class Z implements DedicatedServerModInitializer {
        public void onInitializeServer() { add(this, "z"); }
    }
    static void resource(String path, char expected) throws Exception {
        try (var in = Order.class.getResourceAsStream(path)) {
            int first = in.read();
            if (first != expected) throw new AssertionError(path + " first " + first);
        }
    }
    public static void normal() throws Exception {
        if (!order.equals("abz")) throw new AssertionError(order);
        resource("/shared.txt", 'a');
        resource("/nested.txt", 'b');
    }
    public static void check() throws Exception {
        resource("/shared.txt", 'z');
        resource("/nested.txt", order.indexOf('b') < order.indexOf('z') ? 'b' : 'z');
        throw new AssertionError("OBSERVED " + order + "/" + System.getProperty("fabric.debug.loadLate") + "/");
    }
}"#,
    );
    javac(
        &["-cp", rt.classes.to_str().unwrap()],
        &[source],
        &rt.fixture,
    );
    let file = |name: &'static str| (name, class(&rt.fixture, name));
    let beta = jar(
        json!({"schemaVersion":1,"id":"beta","version":"1","provides":["alias"],
               "entrypoints":{"server":["Order$B"]}}),
        vec![file("Order$B.class"), ("nested.txt", b"beta".to_vec())],
    );
    let zeta = work.0.join("zeta.jar");
    let root = jar(
        json!({"schemaVersion":1,"id":"zeta","version":"1","jars":[{"file":"beta.jar"}],
               "depends":{"beta":"*"},"entrypoints":{"server":["Order$Z"],
               "normal":["Order::normal"],"check":["Order::check"]}}),
        vec![
            file("Order.class"),
            file("Order$Z.class"),
            ("beta.jar", beta),
            ("shared.txt", b"zeta".to_vec()),
            ("nested.txt", b"zeta".to_vec()),
        ],
    );
    fs::write(&zeta, root).unwrap();
    let alpha = work.0.join("alpha.jar");
    fs::write(
        &alpha,
        jar(
            json!({"schemaVersion":1,"id":"alpha","version":"1","depends":{"zeta":"*"},
               "entrypoints":{"server":["Order$A"]}}),
            vec![file("Order$A.class"), ("shared.txt", b"alpha".to_vec())],
        ),
    )
    .unwrap();
    let jars: &[&Path] = &[&zeta, &alpha];
    let normal = launch(&rt, jars, "server,normal", false);
    assert_eq!(normal["verdict"], "ran-clean", "{normal}");
    for value in ["", "missing", "alias", "zeta"] {
        let report = launch_with_args(
            &rt,
            jars,
            "server,normal",
            false,
            &["--fabric-load-late", value],
        );
        assert_eq!(report["verdict"], "ran-clean", "{value:?}: {report}");
    }
    for (value, expected) in [
        ("alpha", "bza"),
        ("alpha,beta", "zab"),
        ("alpha,beta,alpha,ZETA, zeta,alias,,missing,", "zba"),
    ] {
        let report = launch_with_args(
            &rt,
            jars,
            "server,check",
            false,
            &["--fabric-load-late", value],
        );
        assert_eq!(report["unknown_host_call_count"], 0, "{report}");
        let failures = report["failed"].as_array().unwrap();
        assert_eq!(failures.len(), 1, "{report}");
        assert!(
            failures[0]
                .as_str()
                .unwrap()
                .contains(&format!("OBSERVED {expected}/{value}/")),
            "{report}"
        );
    }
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
        String null1, null2, kelvin1, kelvin2;
        try { Charset.forName(null); null1 = "no"; }
        catch (Throwable t) { null1 = t.getClass().getSimpleName() + ":" + t.getMessage(); }
        try { Charset.forName(null, utf8); null2 = "no"; }
        catch (Throwable t) { null2 = t.getClass().getSimpleName() + ":" + t.getMessage(); }
        // calls-r3 review m1: U+212A Kelvin sign must NOT fold to ASCII 'k'.
        String kelvin = "UnicodeBigUnmar\u212aed";
        try { Charset.forName(kelvin); kelvin1 = "no"; }
        catch (Throwable t) { kelvin1 = t.getClass().getSimpleName(); }
        kelvin2 = String.valueOf(Charset.forName(kelvin, null));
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
                + "|" + utf8.aliases().contains("UTF8")
                + "|" + (Charset.forName("UTF-8") == StandardCharsets.UTF_8)
                + "|" + (Charset.forName("uTf-8") == StandardCharsets.UTF_8)
                + "|" + (Charset.forName("utf8") == StandardCharsets.UTF_8)
                + "|" + (Charset.forName("US-ASCII") == StandardCharsets.US_ASCII)
                + "|" + (Charset.forName("ISO-8859-1") == StandardCharsets.ISO_8859_1)
                + "|" + (Charset.forName("latin1") == StandardCharsets.ISO_8859_1)
                + "|" + (Charset.forName("UTF-16") == StandardCharsets.UTF_16)
                + "|" + (Charset.forName("UTF-16BE") == StandardCharsets.UTF_16BE)
                + "|" + (Charset.forName("UTF-16LE") == StandardCharsets.UTF_16LE)
                + "|" + (Charset.forName("UTF-8", ascii) == StandardCharsets.UTF_8)
                + "|" + null1 + "|" + null2 + "|" + kelvin1 + "|" + kelvin2;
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
    public static void forNameCustom() {{ kept = Charset.forName("X-MOD-CUSTOM"); }}
    public static void forNameExtended() {{ kept = Charset.forName("Shift_JIS"); }}
    public static void forNameFallback() {{ kept = Charset.forName("X-MOD-CUSTOM", StandardCharsets.UTF_8); }}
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
            "forname-custom.jar",
            "n.Main::forNameCustom",
            "java/nio/charset/Charset#forName(Ljava/lang/String;)Ljava/nio/charset/Charset;",
        ),
        (
            "forname-extended.jar",
            "n.Main::forNameExtended",
            "java/nio/charset/Charset#forName(Ljava/lang/String;)Ljava/nio/charset/Charset;",
        ),
        (
            "forname-fallback.jar",
            "n.Main::forNameFallback",
            "java/nio/charset/Charset#forName(Ljava/lang/String;Ljava/nio/charset/Charset;)Ljava/nio/charset/Charset;",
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

    // A mod jar shipping META-INF/services/java.nio.charset.spi.CharsetProvider must NOT have
    // its provider consulted: standard names return JDK StandardCharsets singletons cleanly,
    // and the custom provider's charset stays counted and refuses at return.
    let provider_src = write(
        &work.0.join("n/ModCharsetProvider.java"),
        r#"package n;
import java.nio.charset.*;
import java.nio.charset.spi.CharsetProvider;
import java.util.*;
public final class ModCharsetProvider extends CharsetProvider {
    static { if (true) throw new AssertionError("ModCharsetProvider must never be loaded"); }
    @Override public Iterator<Charset> charsets() { return Collections.emptyIterator(); }
    @Override public Charset charsetForName(String name) { return null; }
}"#,
    );
    javac(&["--release", "25"], &[provider_src], &rt.fixture);
    let provider_std = work.0.join("provider-std.jar");
    fs::write(
        &provider_std,
        jar(
            json!({"schemaVersion":1,"id":"provstd","version":"1","entrypoints":{"main":["n.Main::run"]}}),
            vec![
                ("n/Main.class", class(&rt.fixture, "n/Main.class")),
                ("n/Charsets.class", class(&rt.fixture, "n/Charsets.class")),
                (
                    "n/ModCharsetProvider.class",
                    class(&rt.fixture, "n/ModCharsetProvider.class"),
                ),
                (
                    "META-INF/services/java.nio.charset.spi.CharsetProvider",
                    b"n.ModCharsetProvider\n".to_vec(),
                ),
            ],
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&provider_std], "main", true);
    assert_eq!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");

    let provider_custom = work.0.join("provider-custom.jar");
    fs::write(
        &provider_custom,
        jar(
            json!({"schemaVersion":1,"id":"provcustom","version":"1","entrypoints":{"main":["n.Main::forNameCustom"]}}),
            vec![
                ("n/Main.class", class(&rt.fixture, "n/Main.class")),
                ("n/Charsets.class", class(&rt.fixture, "n/Charsets.class")),
                (
                    "n/ModCharsetProvider.class",
                    class(&rt.fixture, "n/ModCharsetProvider.class"),
                ),
                (
                    "META-INF/services/java.nio.charset.spi.CharsetProvider",
                    b"n.ModCharsetProvider\n".to_vec(),
                ),
            ],
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&provider_custom], "main", true);
    assert_eq!(census["verdict"], "refused", "{census}");
    assert_eq!(
        census["counted_calls"],
        json!({"java/nio/charset/Charset#forName(Ljava/lang/String;)Ljava/nio/charset/Charset;": 1}),
        "{census}"
    );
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

/// GlitchCore's `EventManager` and `Event`, and the typetools jar nested beside them, byte for
/// byte from `DECAF_GLITCHCORE_JAR` (GlitchCore-fabric-26.3-26.3.0.0.5.jar), or None when unset.
fn glitchcore_classes() -> Option<Vec<(String, Vec<u8>)>> {
    fn classes(jar: Vec<u8>, wanted: fn(&str) -> bool, out: &mut Vec<(String, Vec<u8>)>) {
        let mut archive = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if wanted(&name) {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                out.push((name, bytes));
            }
        }
    }
    let Some(path) = std::env::var_os("DECAF_GLITCHCORE_JAR") else {
        assert!(
            std::env::var_os("DECAF_REQUIRE_GLITCHCORE").is_none(),
            "DECAF_REQUIRE_GLITCHCORE is set but DECAF_GLITCHCORE_JAR is not"
        );
        eprintln!("skipped: needs DECAF_GLITCHCORE_JAR");
        return None;
    };
    let mut found = Vec::new();
    classes(
        fs::read(path).unwrap(),
        |name| {
            [
                "glitchcore/event/EventManager.class",
                "glitchcore/event/Event.class",
            ]
            .contains(&name)
                || name.ends_with("typetools-0.6.3.jar")
        },
        &mut found,
    );
    let nested = found
        .iter()
        .position(|(name, _)| name.ends_with(".jar"))
        .expect("typetools 0.6.3 in DECAF_GLITCHCORE_JAR");
    let nested = found.remove(nested).1;
    classes(
        nested,
        |name| name.starts_with("net/jodah/typetools/") && name.ends_with(".class"),
        &mut found,
    );
    assert_eq!(found.len(), 10, "GlitchCore 26.3.0.0.5 and typetools 0.6.3");
    Some(found)
}

/// `class` with one more constant, which nothing names: the same code, other bytes.
fn with_a_spare_constant(class: &[u8]) -> Vec<u8> {
    let u2 = |at: usize| usize::from(u16::from_be_bytes([class[at], class[at + 1]]));
    let (mut end, mut index) = (10, 1);
    while index < u2(8) {
        let (size, slots) = match class[end] {
            1 => (3 + u2(end + 1), 1),
            3 | 4 | 9..=12 | 17 | 18 => (5, 1),
            5 | 6 => (9, 2),
            7 | 8 | 16 | 19 | 20 => (3, 1),
            15 => (4, 1),
            tag => panic!("constant tag {tag}"),
        };
        end += size;
        index += slots;
    }
    let count = u16::try_from(u2(8) + 1).unwrap();
    [
        &class[..8],
        &count.to_be_bytes()[..],
        &class[10..end],
        &b"\x01\x00\x05probe"[..],
        &class[end..],
    ]
    .concat()
}

/// docs/hotspot/fabric.md, "GlitchCore listeners": GlitchCore's own `EventManager` over its own
/// typetools registers a static method reference under the class real Java finds, on a cold and a
/// warm rewrite cache, with typetools' refused `setAccessible` recorded as before. Every other
/// shape still throws, as do all of them when either library's bytes differ.
///
/// The fixture runs on the plain JDK first, so the expected classes are typetools' own answers.
/// Each outcome is reported as a load of a missing class, which the launcher counts by name.
#[test]
fn glitchcore_registers_static_method_references_under_their_event() {
    let Some(glitchcore) = glitchcore_classes() else {
        return;
    };
    let work = work("glitch-events");
    let rt = runtime(&work);
    let lib = work.0.join("glitchcore");
    for (name, bytes) in &glitchcore {
        let path = lib.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    // Named by a method of `EventManager` that nothing here calls.
    let guava = write(
        &work.0.join("com/google/common/collect/ImmutableSet.java"),
        r#"package com.google.common.collect;
public abstract class ImmutableSet<E> extends java.util.AbstractSet<E> {
    public static <E> ImmutableSet<E> copyOf(java.util.Collection<? extends E> from) { throw new AssertionError(); }
}"#,
    );
    let stubs = work.0.join("stubs");
    fs::create_dir(&stubs).unwrap();
    javac(&["--release", "25"], &[guava], &stubs);
    let sources = [
        (
            "Base",
            r#"package n;
public class Base extends glitchcore.event.Event {
    public String label() { return "base"; }
}"#,
        ),
        (
            "Evt",
            r#"package n;
public class Evt extends Base {
    @Override public String label() { return "evt"; }
    public void touch() { Main.hit("unbound", this); }
}"#,
        ),
        (
            "Sub",
            r#"package n;
public class Sub extends Evt {
    @Override public String label() { return "sub"; }
}"#,
        ),
        (
            "Quiet",
            r#"package n;
public class Quiet extends Base {
    static { Main.initialized = true; }
}"#,
        ),
        (
            "Targets",
            r#"package n;
public class Targets {
    public static void exact(Evt e) { Main.hit("exact", e); }
    public static void sub(Sub e) { Main.hit("sub", e); }
    public static void quiet(Quiet e) { }
    public static void wide(Base e) { Main.hit("wide", e); }
    public static int value(Evt e) { Main.hit("value", e); return 1; }
    public static void serial(Evt e) { Main.hit("serial", e); }
    public static void hidden(Evt e) { Main.hit("raw", e); }
    public void bound(Evt e) { Main.hit("bound", e); }
}"#,
        ),
        (
            "Typed",
            r#"package n;
public class Typed implements java.util.function.Consumer<Evt> {
    @Override public void accept(Evt e) { Main.hit("typed", e); }
}"#,
        ),
        (
            "Raw",
            r#"package n;
/** Holds a listener that would be answered, and has no type of its own. */
@SuppressWarnings({"rawtypes", "unchecked"})
public class Raw implements java.util.function.Consumer {
    final java.util.function.Consumer<Evt> inner = Targets::hidden;
    @Override public void accept(Object e) { inner.accept((Evt) e); }
    @Override public String toString() { return "raw"; }
}"#,
        ),
        (
            "Main",
            r#"package n;
import glitchcore.event.Event;
import glitchcore.event.EventManager;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;
public class Main {
    static boolean initialized;
    static boolean oracle;
    static final List<String> HITS = new ArrayList<>();
    static void hit(String listener, Base event) { HITS.add(listener + "." + event.label()); }
    static void report(String outcome) {
        if (oracle) {
            System.out.println(outcome);
            return;
        }
        try {
            Class.forName("out." + outcome, false, Main.class.getClassLoader());
        } catch (ClassNotFoundException expected) {
            // The launcher counts it.
        }
    }
    static <T extends Event> void add(String name, Consumer<T> listener) {
        try {
            EventManager.addListener(listener);
        } catch (IllegalStateException unknown) {
            report(name + ".refused");
            return;
        }
        HITS.clear();
        EventManager.fire(new Base());
        EventManager.fire(new Evt());
        EventManager.fire(new Sub());
        String got = "none";
        for (String hit : HITS) if (hit.startsWith(name + ".")) got = hit.substring(name.length() + 1);
        report(name + "." + got);
    }
    private static void own(Evt e) { hit("own", e); }
    /** Typetools alone: what its refused start records. */
    public static void base() {
        net.jodah.typetools.TypeResolver.resolveRawArgument(Consumer.class, Typed.class);
    }
    public static void answered() {
        Main.<Evt>add("exact", Targets::exact);
        Main.<Evt>add("own", Main::own);
        Main.<Sub>add("sub", Targets::sub);
        add("typed", new Typed());
        HITS.clear();
        EventManager.fire(new Evt());
        report("order." + String.join("_", HITS).replace(".evt", ""));
        Main.<Quiet>add("quiet", Targets::quiet);
        report("initialized." + (initialized ? "yes" : "no"));
    }
    public static void others() {
        Main.<Evt>add("lambda", e -> hit("lambda", e));
        String name = new String("capturing");
        Main.<Evt>add("capturing", e -> hit(name, e));
        Main.<Evt>add("bound", new Targets()::bound);
        Main.<Evt>add("unbound", Evt::touch);
        Main.<Evt>add("wide", Targets::wide);
        Main.<Evt>add("value", Targets::value);
        add("serial", (Consumer<Evt> & java.io.Serializable) Targets::serial);
        add("raw", new Raw());
    }
    public static void main(String[] args) {
        oracle = true;
        answered();
        others();
    }
}"#,
        ),
    ]
    .map(|(name, text)| write(&work.0.join(format!("n/{name}.java")), text));
    let cp = std::env::join_paths([&lib, &stubs, &rt.fixture]).unwrap();
    let cp = cp.to_str().unwrap();
    javac(&["--release", "25", "-cp", cp], &sources, &rt.fixture);

    let oracle = Command::new("java")
        .args(["-cp", cp, "n.Main"])
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let oracle = String::from_utf8(oracle.stdout).unwrap();
    let oracle: Vec<&str> = oracle.lines().collect();
    let answered = [
        "exact.evt",
        "own.evt",
        "sub.sub",
        "typed.evt",
        "order.exact_own_typed",
        "quiet.none",
        "initialized.no",
    ];
    assert_eq!(oracle[..answered.len()], answered, "the JDK's own answers");
    // A supertype's listener hears only the supertype, so its site's type would be a wrong answer.
    assert!(oracle.contains(&"wide.base"), "{oracle:?}");
    assert!(oracle.contains(&"raw.refused"), "{oracle:?}");

    // A jar over `libs` running `n.Main::<entry>`, launched twice: the second reads the cache.
    let run = |entry: &str, id: &str, libs: &[(String, Vec<u8>)]| {
        let mut files: Vec<(&str, Vec<u8>)> = libs
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.clone()))
            .collect();
        for name in [
            "Base", "Evt", "Sub", "Quiet", "Targets", "Typed", "Raw", "Main",
        ] {
            let path = format!("n/{name}.class");
            let bytes = class(&rt.fixture, &path);
            files.push((Box::leak(path.into_boxed_str()), bytes));
        }
        let path = work.0.join(format!("{id}.jar"));
        let entry = format!("n.Main::{entry}");
        fs::write(
            &path,
            jar(
                json!({"schemaVersion":1,"id":id,"version":"1","entrypoints":{"main":[entry]}}),
                files,
            ),
        )
        .unwrap();
        let cold = launch(&rt, &[&path], "main", true);
        let warm = launch(&rt, &[&path], "main", true);
        assert_eq!(cold["counted_calls"], warm["counted_calls"], "{warm}");
        // Typetools catches the refusal. The stage fails for it all the same, and for nothing else.
        for census in [&cold, &warm] {
            let failures = phase(census, "entrypoints")["failures"].as_array().unwrap();
            assert_eq!(failures.len(), 1, "{census}");
            assert!(
                failures[0]
                    .as_str()
                    .unwrap()
                    .contains("java/lang/reflect/Field#setAccessible(Z)V"),
                "{census}"
            );
        }
        // The reported outcomes, and everything else that was counted.
        let mut outcomes = Vec::new();
        let mut rest = cold["counted_calls"].as_object().unwrap().clone();
        rest.retain(|key, count| {
            let Some(outcome) = key
                .strip_prefix("out/")
                .and_then(|key| key.strip_suffix("#<load>()V"))
            else {
                return true;
            };
            assert_eq!(*count, 1, "{key}");
            outcomes.push(outcome.replace('/', "."));
            false
        });
        outcomes.sort();
        (outcomes, rest)
    };
    let sorted = |outcomes: &[&str]| {
        let mut outcomes: Vec<String> = outcomes.iter().map(|&o| o.to_owned()).collect();
        outcomes.sort();
        outcomes
    };

    let (none, before) = run("base", "glitchbase", &glitchcore);
    assert_eq!(none, Vec::<String>::new());
    let (outcomes, counted) = run("answered", "glitchanswered", &glitchcore);
    assert_eq!(outcomes, sorted(&answered));
    assert_eq!(counted, before, "answering a listener changes no count");

    let (outcomes, _) = run("others", "glitchothers", &glitchcore);
    assert_eq!(
        outcomes,
        sorted(&[
            "lambda.refused",
            "capturing.refused",
            "bound.refused",
            "unbound.refused",
            "wide.refused",
            "value.refused",
            "serial.refused",
            "raw.refused",
        ])
    );

    // The proof is the bytes, not the names: either library changed, and only the listener that
    // typetools answers from its signature is registered.
    for (id, changed) in [
        ("glitchmanager", "glitchcore/event/EventManager.class"),
        ("glitchresolver", "net/jodah/typetools/TypeResolver.class"),
    ] {
        let mut libs = glitchcore.clone();
        let class = libs.iter_mut().find(|(name, _)| name == changed).unwrap();
        class.1 = with_a_spare_constant(&class.1);
        let (outcomes, _) = run("answered", id, &libs);
        assert_eq!(
            outcomes,
            sorted(&[
                "exact.refused",
                "own.refused",
                "sub.refused",
                "typed.evt",
                "order.typed",
                "quiet.refused",
                "initialized.no",
            ]),
            "{changed}"
        );
    }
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

    // Scheduling on the exact class runs under supervision. The delayed
    // submission counts, and the unobserved task poisons session reuse.
    let sched = mod_jar("sched.jar", "n.Stpe::schedule");
    let census = launch(&rt, &[&sched], "main", true);
    assert_eq!(census["verdict"], "hollow", "{census}");
    assert_eq!(
        census["counted_calls"],
        json!({
            "hotspot#scheduled delayed/periodic task()V": 1,
            "hotspot#mod thread not joined()V": 1,
            "hotspot#mod thread outlived session()V": 1,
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
    let failures: &[&str] = if late {
        &["mod-thread reportmod late (main): late-worker"]
    } else {
        // An already-counted placeholder use fails its owning stage, without
        // adding a second bridge refusal or charging the host again.
        &[
            "mod-thread reportmod (main): worker-caught",
            "mod-thread reportmod (main): diagnostic-only",
        ]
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
        let (result, mut session) = start_fabric(&mut env, &launch).unwrap();
        assert_eq!(result.failures.len(), result.causes.len());
        let sid = decaf_hotspot::threads_test_support::active_session_id();
        // Hand the host out and back, answering how many counts the drain moved and the host's
        // counted keys at that point.
        let hand_over = |session: &mut decaf_hotspot::embed::Session| {
            let slot = std::cell::RefCell::new(None);
            let seen = std::cell::RefCell::new(None);
            session
                .hand_over(
                    |host, _, moved| {
                        *seen.borrow_mut() = Some((moved, host.unknown_host_calls()));
                        *slot.borrow_mut() = Some(host);
                    },
                    || slot.borrow_mut().take().map(|host| (host, ())),
                )
                .unwrap()
                .unwrap();
            seen.into_inner().unwrap()
        };
        let late_key =
            "bridge: hotspot: late mod-thread event (reportmod): late-worker".to_string();
        let outlived = ("hotspot#mod thread outlived session()V".to_string(), 1);
        if late {
            // The embedded owner's entrypoint boundary closes attribution windows only
            // (threads.md §7.6): the parked worker is counted as outliving the phase, the report
            // is cut without it, and nothing is torn down or interrupted, whatever the CLI's
            // teardown timing in this child is.
            assert!(result.failures.is_empty(), "{:?}", result.failures);
            let (moved, keys) = hand_over(&mut session);
            assert_eq!((moved, keys), (0, vec![outlived.clone()]));
            // Released during the game, after the boundary: its refusal stays attributed to
            // reportmod and reaches the game's host at the next hand-over, exactly once.
            env.call_static_method(
                "decaf/rt/sandbox/WorkerReport",
                "afterSeal",
                "(Z)V",
                &[jni::objects::JValue::Bool(0)],
            )
            .unwrap();
            let (moved, keys) = hand_over(&mut session);
            assert_eq!(
                (moved, keys),
                (1, vec![(late_key.clone(), 1), outlived.clone()])
            );
            let (moved, keys) = hand_over(&mut session);
            assert_eq!(
                (moved, keys),
                (0, vec![(late_key.clone(), 1), outlived.clone()])
            );
            let late_events = decaf_hotspot::threads_test_support::late_events_for(sid);
            assert_eq!(late_events.len(), 1, "{late_events:?}");
            assert_eq!(late_events[0].mod_ids, ["reportmod"]);
            assert_eq!(late_events[0].reason, "late-worker");
            assert!(late_events[0].post_close);
            // The pool was quiescent at the boundary: it stops at shutdown, and certifies. Its
            // prestarted core worker comes from the default factory, so it is non-daemon: the
            // real JVM would wait for it at exit, and it is counted as a shutdown survivor
            // (review P2-1). The raw worker already ended.
            assert_eq!(
                session.close(&mut env).as_deref(),
                Some("outlived shutdown: idle pool worker ([reportmod])")
            );
            let pool_stopped = env
                .get_static_field("decaf/rt/sandbox/WorkerReport", "shutdown", "Z")
                .unwrap()
                .z()
                .unwrap();
            assert!(pool_stopped, "the quiescent pool did not stop at shutdown");
        } else {
            let (moved, keys) = hand_over(&mut session);
            session.close(&mut env);
            assert_eq!(result.failures, failures);
            assert_eq!(moved, 1);
            assert_eq!(keys.iter().map(|(_, n)| n).sum::<usize>(), 2, "{keys:?}");
        }
        if let Some(census) = census {
            let expected = [(late_key, 1), outlived];
            eprintln!(
                "report {timing} cli={} late={} keys={} failed={} facts={} reason={} embed={:?}",
                cli["verdict"],
                cli["late_mod_thread_events"],
                cli["unknown_host_calls"],
                cli["failed"],
                census["verdict"],
                census["reason"],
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

/// hotspot-calls-r3: per-launch `System` property overlay (docs/hotspot/sandbox.md, "System
/// properties"). Mod-owned keys update the per-launch `OverlayProperties` live and are visible
/// across mods through `System.getProperty`, `Boolean.getBoolean`, `Integer.getInteger`,
/// `Long.getLong`, `System.getProperties()`, `System.clearProperty`, and untainted
/// `System.setProperties(null)`, matching a real JDK 25 oracle verbatim. Reserved JDK /
/// parent-library / Fabric / MC / Decaf keys, non-null `System.setProperties(custom)`, tainted
/// `System.setProperties(null)`, and whole-table clears stay counted and taint affected reads.
#[test]
fn system_property_overlay_models_mod_keys_and_counts_reserved_and_set_properties() {
    let work = work("sysprops");
    let rt = runtime(&work);
    let oracle_src = write(
        &work.0.join("p/SysPropsOracle.java"),
        r##"package p;
import java.io.StringReader;
import java.util.Map;
import java.util.Properties;
import java.util.TreeMap;
import java.util.function.Function;
public class SysPropsOracle {
    public static String transcript() throws Exception {
        StringBuilder sb = new StringBuilder();
        // 1. setProperty / getProperty / clearProperty & previous-value semantics
        sb.append("init=").append(System.getProperty("com.ishland.c2me.opts.natives_math.duringGameInit")).append('\n');
        sb.append("def=").append(System.getProperty("com.ishland.c2me.opts.natives_math.duringGameInit", "def")).append('\n');
        sb.append("set1=").append(System.setProperty("com.ishland.c2me.opts.natives_math.duringGameInit", "true")).append('\n');
        sb.append("get1=").append(System.getProperty("com.ishland.c2me.opts.natives_math.duringGameInit")).append('\n');
        sb.append("set2=").append(System.setProperty("com.ishland.c2me.opts.natives_math.duringGameInit", "false")).append('\n');
        sb.append("clr1=").append(System.clearProperty("com.ishland.c2me.opts.natives_math.duringGameInit")).append('\n');
        sb.append("afterClr=").append(System.getProperty("com.ishland.c2me.opts.natives_math.duringGameInit")).append('\n');
        sb.append("clr2=").append(System.clearProperty("com.ishland.c2me.opts.natives_math.duringGameInit")).append('\n');

        // 2. Boolean.getBoolean
        sb.append("bNull=").append(Boolean.getBoolean(null)).append('\n');
        sb.append("bEmpty=").append(Boolean.getBoolean("")).append('\n');
        sb.append("bAbs=").append(Boolean.getBoolean("mymod.flag")).append('\n');
        System.setProperty("mymod.flag", "TrUe");
        sb.append("bTrue=").append(Boolean.getBoolean("mymod.flag")).append('\n');
        System.setProperty("mymod.flag", "yes");
        sb.append("bYes=").append(Boolean.getBoolean("mymod.flag")).append('\n');
        System.clearProperty("mymod.flag");
        sb.append("bClr=").append(Boolean.getBoolean("mymod.flag")).append('\n');

        // 3. Integer.getInteger & Long.getLong (all 3 overloads + decode formats)
        sb.append("iNull=").append(Integer.getInteger(null)).append('\n');
        sb.append("iEmpty=").append(Integer.getInteger("", 7)).append('\n');
        sb.append("iDef=").append(Integer.getInteger("jctools.mpmc.max.lookahead.step", 4096)).append('\n');
        sb.append("iAbs=").append(Integer.getInteger("jctools.mpmc.max.lookahead.step")).append('\n');
        System.setProperty("jctools.mpmc.max.lookahead.step", "0x20");
        sb.append("iHex=").append(Integer.getInteger("jctools.mpmc.max.lookahead.step", 4096)).append('\n');
        System.setProperty("jctools.mpmc.max.lookahead.step", "#10");
        sb.append("iHash=").append(Integer.getInteger("jctools.mpmc.max.lookahead.step", Integer.valueOf(9))).append('\n');
        System.setProperty("jctools.mpmc.max.lookahead.step", "notanint");
        sb.append("iBad=").append(Integer.getInteger("jctools.mpmc.max.lookahead.step", 99)).append('\n');

        sb.append("lNull=").append(Long.getLong(null)).append('\n');
        sb.append("lEmpty=").append(Long.getLong("", 9L)).append('\n');
        sb.append("lDef=").append(Long.getLong("rx3.io-keep-alive-time", 60L)).append('\n');
        System.setProperty("rx3.io-keep-alive-time", "010");
        sb.append("lOct=").append(Long.getLong("rx3.io-keep-alive-time", 60L)).append('\n');
        System.setProperty("rx3.io-keep-alive-time", "bad");
        sb.append("lBad=").append(Long.getLong("rx3.io-keep-alive-time", Long.valueOf(12L))).append('\n');

        // 4. Live System.getProperties() identity, getClass, per-key views, load, intrinsic reads
        Properties props = System.getProperties();
        sb.append("same=").append(props == System.getProperties()).append('\n');
        sb.append("cls=").append(props.getClass().getName()).append('\n');
        Function<Object, Class<?>> classFn = Object::getClass;
        sb.append("fnCls=").append(classFn.apply(props).getName()).append('\n');

        // (a) JVM- and machine-intrinsic keys match the embedded JDK 25 verbatim.
        sb.append("osArch=").append(System.getProperty("os.arch")).append('\n');
        sb.append("osName=").append(System.getProperty("os.name")).append('\n');
        sb.append("javaVer=").append(System.getProperty("java.version")).append('\n');
        sb.append("javaSpec=").append(System.getProperty("java.specification.version")).append('\n');
        sb.append("javaSpecInt=").append(Integer.getInteger("java.specification.version")).append('\n');
        sb.append("javaVm=").append(System.getProperty("java.vm.name")).append('\n');
        sb.append("javaHome=").append(System.getProperty("java.home")).append('\n');
        sb.append("fileEnc=").append(System.getProperty("file.encoding")).append('\n');
        sb.append("pathSep=").append(System.getProperty("path.separator")).append('\n');
        sb.append("lineSepLen=").append(System.lineSeparator().length()).append('\n');
        sb.append("propsOsArch=").append(props.getProperty("os.arch")).append('\n');
        sb.append("propsHasOsArch=").append(props.containsKey("os.arch")).append('\n');
        sb.append("propsKeySetHasOsArch=").append(props.keySet().contains("os.arch")).append('\n');

        props.setProperty("fancymenu.afma.temp_dir", "/horizon/game/config/afma");
        sb.append("pToSys=").append(System.getProperty("fancymenu.afma.temp_dir")).append('\n');
        System.setProperty("fancymenu.afma.temp_dir", "/horizon/game/config/afma2");
        sb.append("sysToP=").append(props.getProperty("fancymenu.afma.temp_dir")).append('\n');

        props.load(new StringReader("mymod.loaded=42\nmymod.iter=hello\n"));
        sb.append("loaded=").append(Integer.getInteger("mymod.loaded", 0)).append('\n');
        sb.append("ksRm=").append(props.keySet().remove("mymod.loaded")).append('\n');
        sb.append("afterKsRm=").append(System.getProperty("mymod.loaded")).append('\n');
        sb.append("esHas=").append(props.entrySet().contains(Map.entry("mymod.iter", "hello"))).append('\n');
        sb.append("esRm=").append(props.entrySet().remove(Map.entry("mymod.iter", "hello"))).append('\n');
        sb.append("afterEsRm=").append(System.getProperty("mymod.iter")).append('\n');

        // 5. Exact checkKey / null-value / non-String ClassCastException behavior
        try { System.setProperty(null, "a"); sb.append("setNull=no\n"); }
        catch (Throwable t) { sb.append("setNull=").append(t.getClass().getName()).append(':').append(t.getMessage()).append('\n'); }
        try { System.setProperty("", "a"); sb.append("setEmpty=no\n"); }
        catch (Throwable t) { sb.append("setEmpty=").append(t.getClass().getName()).append(':').append(t.getMessage()).append('\n'); }
        try { System.setProperty("mymod.k", null); sb.append("setValNull=no\n"); }
        catch (Throwable t) { sb.append("setValNull=").append(t.getClass().getName()).append('\n'); }
        try { System.clearProperty(null); sb.append("clrNull=no\n"); }
        catch (Throwable t) { sb.append("clrNull=").append(t.getClass().getName()).append(':').append(t.getMessage()).append('\n'); }
        try { System.clearProperty(""); sb.append("clrEmpty=no\n"); }
        catch (Throwable t) { sb.append("clrEmpty=").append(t.getClass().getName()).append(':').append(t.getMessage()).append('\n'); }

        // 6. System.setProperties(null): resets to initial properties, returns new instance, detaches old handle
        Properties beforeNull = System.getProperties();
        System.setProperty("mymod.beforeReset", "alive");
        System.setProperties(null);
        Properties afterNull = System.getProperties();
        sb.append("resetNewInst=").append(afterNull != beforeNull).append('\n');
        sb.append("resetCleared=").append(System.getProperty("mymod.beforeReset")).append('\n');
        sb.append("resetOldKept=").append(beforeNull.getProperty("mymod.beforeReset")).append('\n');
        beforeNull.setProperty("mymod.onDetached", "detached");
        sb.append("detachedNoLeak=").append(System.getProperty("mymod.onDetached")).append('\n');
        sb.append("detachedLocal=").append(beforeNull.getProperty("mymod.onDetached")).append('\n');
        afterNull.setProperty("mymod.afterReset", "fresh");
        sb.append("afterResetLive=").append(System.getProperty("mymod.afterReset")).append('\n');
        sb.append("hasLineSep=").append(System.getProperty("line.separator") != null).append('\n');
        return sb.toString();
    }

    public static void main(String[] args) throws Exception {
        System.out.print(transcript());
    }
}"##,
    );
    let src = write(
        &work.0.join("p/SysProps.java"),
        r##"package p;
import java.io.ByteArrayOutputStream;
import java.io.PrintStream;
import java.io.StringReader;
import java.util.Properties;
public class SysProps {
    public static Object kept;

    public static void oracleMatch() throws Exception {
        String actual = SysPropsOracle.transcript();
        String expected = new String(
            SysProps.class.getResourceAsStream("/oracle.txt").readAllBytes(),
            java.nio.charset.StandardCharsets.UTF_8);
        if (!actual.equals(expected)) {
            throw new AssertionError("mismatch vs real JDK 25:\n--- ACTUAL ---\n" + actual + "\n--- EXPECTED ---\n" + expected);
        }
    }

    public static void writerMod() {
        System.setProperty("mod.shared.alpha", "from-writer");
        System.setProperty("mod.shared.flag", "true");
        System.setProperty("mod.shared.num", "0x2a");
        System.setProperty("mod.shared.long", "9001");
        System.getProperties().setProperty("mod.shared.live", "via-props");
    }

    public static void readerMod() {
        if (!"from-writer".equals(System.getProperty("mod.shared.alpha"))) throw new AssertionError("alpha");
        if (!Boolean.getBoolean("mod.shared.flag")) throw new AssertionError("flag");
        if (Integer.getInteger("mod.shared.num", 0).intValue() != 42) throw new AssertionError("num");
        if (Long.getLong("mod.shared.long", 0L).longValue() != 9001L) throw new AssertionError("long");
        if (!"via-props".equals(System.getProperty("mod.shared.live"))) throw new AssertionError("live");
        if (!"from-writer".equals(System.clearProperty("mod.shared.alpha"))) throw new AssertionError("clear");
        if (System.getProperty("mod.shared.alpha") != null) throw new AssertionError("cleared");
        System.setProperties(null);
        if (System.getProperty("mod.shared.live") != null) throw new AssertionError("reset");
    }

    public static void stockDedicatedServerProps() {
        // (b1) Stock Fabric 0.20.1 dedicated-server fixed constants
        if (!"/horizon/game".equals(System.getProperty("user.dir"))) throw new AssertionError("user.dir");
        if (!"/horizon/game".equals(System.getProperties().getProperty("user.dir"))) throw new AssertionError("props user.dir");
        if (!System.getProperties().containsKey("user.dir")) throw new AssertionError("containsKey user.dir");
        if (!"true".equals(System.getProperty("log4j2.formatMsgNoLookups"))) throw new AssertionError("log4j2.formatMsgNoLookups");
        if (!Boolean.getBoolean("log4j2.formatMsgNoLookups")) throw new AssertionError("bool log4j2.formatMsgNoLookups");
        if (!"true".equals(System.getProperties().getProperty("log4j2.formatMsgNoLookups"))) throw new AssertionError("props log4j2");
        if (!System.getProperties().containsKey("log4j2.formatMsgNoLookups")) throw new AssertionError("containsKey log4j2");

        // (b2) Stock dedicated-server unset keys (null / default / false)
        if (System.getProperty("fabric-api.datagen") != null) throw new AssertionError("fabric-api.datagen");
        if (!"fallback".equals(System.getProperty("fabric-api.datagen", "fallback"))) throw new AssertionError("fabric-api.datagen def");
        if (Boolean.getBoolean("fabric-api.datagen")) throw new AssertionError("bool fabric-api.datagen");
        if (System.getProperty("fabric.development") != null) throw new AssertionError("fabric.development");
        if (Boolean.parseBoolean(System.getProperty("fabric.development", "false"))) throw new AssertionError("formations fabric.development");
        if (System.getProperty("fabric.event.dumpInvokers") != null) throw new AssertionError("dumpInvokers");
        if (System.getProperties().containsKey("fabric.event.dumpInvokers")) throw new AssertionError("containsKey dumpInvokers");
        if (System.getProperty("fabricloader.log") != null) throw new AssertionError("fabricloader.log");
        if (System.getProperty("mixin.env.remapRefMap") != null) throw new AssertionError("mixin.env.remapRefMap");
        if (System.getProperty("org.spongepowered.asm.test") != null) throw new AssertionError("org.spongepowered");
        if (System.getProperty("max.bg.threads") != null) throw new AssertionError("max.bg.threads");
        if (Integer.getInteger("max.bg.threads", 4).intValue() != 4) throw new AssertionError("int max.bg.threads");
        if (System.getProperty("bundlerMainClass") != null) throw new AssertionError("bundlerMainClass");
    }

    // (b) Launch-dependent / reserved writes
    public static void reservedNetty() { System.setProperty("io.netty.allocator.maxOrder", "9"); }
    public static void reservedHeadless() { System.setProperty("java.awt.headless", "false"); }
    public static void reservedAwt() { System.setProperty("awt.useSystemAAFontSettings", "lcd"); }
    public static void reservedBgThreads() { System.setProperty("max.bg.threads", "4"); }
    public static void reservedFabric() { System.setProperty("fabric.development", "true"); }
    public static void reservedFabricApiClear() { System.clearProperty("fabric-api.datagen"); }
    public static void reservedLog4jNoLookupsWrite() { System.setProperty("log4j2.formatMsgNoLookups", "false"); }
    public static void reservedMixinServiceWrite() { System.clearProperty("mixin.service"); }
    public static void reservedUserDir() { System.setProperty("user.dir", "/tmp"); }
    public static void reservedDecaf() { System.setProperty("decaf.rewrite.cache", "off"); }
    public static void reservedJnaSet() { System.setProperty("jna.tmpdir", "/tmp/jna"); }
    public static void reservedJnaClear() { System.clearProperty("jna.tmpdir"); }
    public static void reservedIntrinsicWrite() { System.setProperty("os.arch", "fake"); }
    public static void reservedGetIntegerNetty() { kept = Integer.getInteger("io.netty.allocator.maxOrder", 9); }
    public static void reservedGetLong() { kept = Long.getLong("sun.misc.reserved", 1L); }

    // (b3) Launch-dependent / JVM-cached / M1 flag-and-console-dependent reads (stay counted)
    public static void readClassPath() { kept = System.getProperty("java.class.path"); }
    public static void readJnaTmpdir() { kept = System.getProperty("jna.tmpdir"); }
    public static void readHeadlessBool() { kept = Boolean.getBoolean("java.awt.headless"); }
    public static void readFabricGameJarPath() { kept = System.getProperty("fabric.gameJarPath"); }
    public static void readFabricGameJarPathServer() { kept = System.getProperty("fabric.gameJarPath.server"); }
    public static void readMixinService() { kept = System.getProperty("mixin.service"); }
    public static void readMixinBootstrapService() { kept = System.getProperty("mixin.bootstrapService"); }
    public static void readMinecraftLauncherBrand() { kept = System.getProperty("minecraft.launcher.brand"); }
    public static void readVmCompressedOops() { kept = System.getProperty("java.vm.compressedOopsMode"); }
    public static void readVmInfo() { kept = System.getProperty("java.vm.info"); }
    public static void readSunManagementCompiler() { kept = System.getProperty("sun.management.compiler"); }
    public static void readStdoutEncoding() { kept = System.getProperty("stdout.encoding"); }
    public static void readStderrEncoding() { kept = System.getProperty("stderr.encoding"); }
    public static void readStdinEncoding() { kept = System.getProperty("stdin.encoding"); }
    public static void readUserTimezone() { kept = System.getProperty("user.timezone"); }
    public static void readLog4jConfigFile() { kept = System.getProperty("log4j.configurationFile"); }
    public static void readNettyMaxOrder() { kept = System.getProperty("io.netty.allocator.maxOrder"); }
    public static void readPropsFabricGameJarPath() { kept = System.getProperties().getProperty("fabric.gameJarPath"); }
    public static void readPropsContainsClassPath() { kept = System.getProperties().containsKey("java.class.path"); }

    // Whole-table views on attached System.getProperties() (P1)
    public static void wholeSize() { kept = System.getProperties().size(); }
    public static void wholeStringPropNames() { kept = System.getProperties().stringPropertyNames().size(); }
    public static void wholeKeySetIter() { kept = System.getProperties().keySet().iterator().hasNext(); }
    public static void wholeEntrySetIter() { kept = System.getProperties().entrySet().iterator().hasNext(); }
    public static void wholeValuesIter() { kept = System.getProperties().values().iterator().hasNext(); }
    public static void wholeToString() { kept = System.getProperties().toString(); }
    public static void wholeEquals() { kept = System.getProperties().equals(new Properties()); }
    public static void wholeHashCode() { kept = System.getProperties().hashCode(); }
    public static void wholeClone() { kept = System.getProperties().clone().toString(); }
    public static void wholeList() { System.getProperties().list(new PrintStream(new ByteArrayOutputStream())); }
    public static void wholeStoreToXml() throws Exception { System.getProperties().storeToXML(new ByteArrayOutputStream(), "c"); }

    // calls-r3 re-review M3: detached System.getProperties() held across setProperties(null)
    // must keep counting (b3) launch keys and whole-table ops.
    public static void detachedReadClassPath() {
        Properties old = System.getProperties();
        System.setProperties(null);
        kept = old.getProperty("java.class.path");
    }
    public static void detachedSize() {
        Properties old = System.getProperties();
        System.setProperties(null);
        kept = old.size();
    }
    public static void detachedClone() {
        Properties old = System.getProperties();
        System.setProperties(null);
        kept = old.clone().toString();
    }
    public static void detachedClear() {
        Properties old = System.getProperties();
        System.setProperties(null);
        old.clear();
    }

    // calls-r3 re-review M4: non-String keys (including colliding and throwing keys) and
    // non-String values must count, taintAll, and never match or mutate protected host keys.
    static final class CollidingKey {
        @Override public int hashCode() { return "java.vendor".hashCode(); }
        @Override public boolean equals(Object o) { return "java.vendor".equals(o); }
    }
    static final class ThrowingKey {
        @Override public int hashCode() { throw new RuntimeException("boom-hash"); }
        @Override public boolean equals(Object o) { throw new RuntimeException("boom-eq"); }
    }
    public static void nonStringKeyPutColliding() {
        String before = System.getProperty("java.vendor");
        try { System.getProperties().put(new CollidingKey(), "evil"); } catch (Throwable ignored) {}
        kept = System.getProperty("java.vendor");
        if (!before.equals(kept)) throw new AssertionError("mutated java.vendor");
    }
    public static void nonStringKeyGetColliding() {
        kept = System.getProperties().get(new CollidingKey());
    }
    public static void nonStringKeyThrowingPut() {
        System.getProperties().put(new ThrowingKey(), "evil");
    }
    public static void nonStringValuePut() {
        System.getProperties().put("mymod.obj", Integer.valueOf(123));
    }

    public static void propsSetReservedThenRead() {
        System.getProperties().setProperty("io.netty.allocator.maxOrder", "9");
        kept = System.getProperty("io.netty.allocator.maxOrder");
    }
    public static void keySetRemoveReservedThenRead() {
        System.getProperties().keySet().remove("user.dir");
        kept = System.getProperty("user.dir");
    }
    public static void propsClearThenRead() {
        System.setProperty("mymod.beforeclear", "v");
        System.getProperties().clear();
        kept = System.getProperty("mymod.beforeclear");
    }
    public static void setPropertiesCustomThenRead() {
        System.setProperty("mymod.beforesetprops", "v");
        System.setProperties(new Properties());
        kept = System.getProperty("mymod.beforesetprops");
    }
    public static void taintedThenSetPropertiesNull() {
        try { System.setProperty("java.awt.headless", "false"); } catch (Throwable ignored) {}
        System.setProperties(null);
        kept = Boolean.getBoolean("mymod.afterTaintNull");
    }
    public static void propsLoadReservedThenRead() throws Exception {
        System.getProperties().load(new StringReader("java.awt.headless=false\n"));
        kept = System.getProperty("java.awt.headless");
    }
    public static void writeStockUnsetThenReadBack() {
        try { System.setProperty("fabric.development", "true"); } catch (Throwable ignored) {}
        kept = System.getProperty("fabric.development");
    }
}"##,
    );
    javac(&["--release", "25"], &[oracle_src, src], &rt.fixture);

    // Run real JDK 25 oracle to capture the ground-truth transcript.
    let oracle_out = Command::new("java")
        .arg("-cp")
        .arg(&rt.fixture)
        .arg("p.SysPropsOracle")
        .output()
        .unwrap();
    assert!(
        oracle_out.status.success(),
        "real JDK 25 oracle failed: {}",
        String::from_utf8_lossy(&oracle_out.stderr)
    );
    let oracle_bytes = oracle_out.stdout;
    assert!(!oracle_bytes.is_empty());

    let classes = || {
        vec![
            (
                "p/SysPropsOracle.class",
                class(&rt.fixture, "p/SysPropsOracle.class"),
            ),
            ("p/SysProps.class", class(&rt.fixture, "p/SysProps.class")),
            // calls-r3 M4's non-String keys are nested classes: a class missing from the jar
            // fails its first use with NoClassDefFoundError instead of reaching the overlay.
            (
                "p/SysProps$CollidingKey.class",
                class(&rt.fixture, "p/SysProps$CollidingKey.class"),
            ),
            (
                "p/SysProps$ThrowingKey.class",
                class(&rt.fixture, "p/SysProps$ThrowingKey.class"),
            ),
            ("oracle.txt", oracle_bytes.clone()),
        ]
    };
    let mod_jar = |file: &str, id: &str, entry: &str| {
        let path = work.0.join(file);
        fs::write(
            &path,
            jar(
                json!({"schemaVersion":1,"id":id,"version":"1","entrypoints":{"main":[entry]}}),
                classes(),
            ),
        )
        .unwrap();
        path
    };

    // 1. Positive (real-JVM oracle): every (a) intrinsic read + (c) mod-owned overlay operation +
    //    setProperties(null) matches real JDK 25 verbatim with 0 counts.
    let ok = mod_jar("ok.jar", "sysprops", "p.SysProps::oracleMatch");
    let census = launch(&rt, &[&ok], "main", true);
    assert_eq!(census["verdict"], "ran-clean", "{census}");
    assert_eq!(census["counted_calls"], json!({}), "{census}");

    // 2. Positive (cross-mod visibility): Mod A writes properties, Mod B reads and clears/resets them.
    let writer = mod_jar("writer.jar", "aaa_writer", "p.SysProps::writerMod");
    let reader = mod_jar("reader.jar", "zzz_reader", "p.SysProps::readerMod");
    let cross = launch(&rt, &[&writer, &reader], "main", true);
    assert_eq!(cross["verdict"], "ran-clean", "{cross}");
    assert_eq!(cross["counted_calls"], json!({}), "{cross}");

    // 2b. Positive (stock Fabric 0.20.1 dedicated-server launch model): (b1) fixed keys answer
    //     their exact launcher constants and (b2) stock-unset keys answer null/default/false.
    let stock = mod_jar(
        "stock.jar",
        "stockprops",
        "p.SysProps::stockDedicatedServerProps",
    );
    let stock_rep = launch(&rt, &[&stock], "main", true);
    assert_eq!(stock_rep["verdict"], "ran-clean", "{stock_rep}");
    assert_eq!(stock_rep["counted_calls"], json!({}), "{stock_rep}");

    // 3. Negative: (b) launch/reserved writes (including B2 jna.tmpdir) & (a) intrinsic writes &
    //    (b) launch-dependent reads (P1) count cleanly.
    for (file, entry, expected_count, expect_refused) in [
        (
            "netty.jar",
            "p.SysProps::reservedNetty",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "headless.jar",
            "p.SysProps::reservedHeadless",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "awt.jar",
            "p.SysProps::reservedAwt",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "bg.jar",
            "p.SysProps::reservedBgThreads",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "fabric.jar",
            "p.SysProps::reservedFabric",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "fabricapi-clear.jar",
            "p.SysProps::reservedFabricApiClear",
            "java/lang/System#clearProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "log4j-write.jar",
            "p.SysProps::reservedLog4jNoLookupsWrite",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "mixin-write.jar",
            "p.SysProps::reservedMixinServiceWrite",
            "java/lang/System#clearProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "userdir.jar",
            "p.SysProps::reservedUserDir",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "decaf.jar",
            "p.SysProps::reservedDecaf",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "jna-set.jar",
            "p.SysProps::reservedJnaSet",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "jna-clear.jar",
            "p.SysProps::reservedJnaClear",
            "java/lang/System#clearProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "intrinsic-write.jar",
            "p.SysProps::reservedIntrinsicWrite",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "int-netty.jar",
            "p.SysProps::reservedGetIntegerNetty",
            "java/lang/Integer#getInteger(Ljava/lang/String;I)Ljava/lang/Integer;",
            true,
        ),
        (
            "long-sun.jar",
            "p.SysProps::reservedGetLong",
            "java/lang/Long#getLong(Ljava/lang/String;J)Ljava/lang/Long;",
            true,
        ),
        (
            "read-classpath.jar",
            "p.SysProps::readClassPath",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-jnatmp.jar",
            "p.SysProps::readJnaTmpdir",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-headless.jar",
            "p.SysProps::readHeadlessBool",
            "java/lang/Boolean#getBoolean(Ljava/lang/String;)Z",
            false,
        ),
        (
            "read-gamejar.jar",
            "p.SysProps::readFabricGameJarPath",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-gamejar-server.jar",
            "p.SysProps::readFabricGameJarPathServer",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-mixin-service.jar",
            "p.SysProps::readMixinService",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-mixin-bootstrap.jar",
            "p.SysProps::readMixinBootstrapService",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-mc-launcher-brand.jar",
            "p.SysProps::readMinecraftLauncherBrand",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        // calls-r3 re-review M1: flag-/console-/lazy-init-dependent keys stay counted
        (
            "read-compressed-oops.jar",
            "p.SysProps::readVmCompressedOops",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-vm-info.jar",
            "p.SysProps::readVmInfo",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-mgmt-compiler.jar",
            "p.SysProps::readSunManagementCompiler",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-stdout-enc.jar",
            "p.SysProps::readStdoutEncoding",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-stderr-enc.jar",
            "p.SysProps::readStderrEncoding",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-stdin-enc.jar",
            "p.SysProps::readStdinEncoding",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-user-tz.jar",
            "p.SysProps::readUserTimezone",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-log4jcfg.jar",
            "p.SysProps::readLog4jConfigFile",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-nettymax.jar",
            "p.SysProps::readNettyMaxOrder",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-props-gamejar.jar",
            "p.SysProps::readPropsFabricGameJarPath",
            "java/util/Properties#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "read-props-cp.jar",
            "p.SysProps::readPropsContainsClassPath",
            "java/util/Properties#containsKey(Ljava/lang/Object;)Z",
            false,
        ),
        // Whole-table views on attached System.getProperties() (P1)
        (
            "whole-size.jar",
            "p.SysProps::wholeSize",
            "java/util/Properties#size()I",
            false,
        ),
        (
            "whole-spn.jar",
            "p.SysProps::wholeStringPropNames",
            "java/util/Properties#stringPropertyNames()Ljava/util/Set;",
            true,
        ),
        (
            "whole-ks-iter.jar",
            "p.SysProps::wholeKeySetIter",
            "java/util/Set#iterator()Ljava/util/Iterator;",
            true,
        ),
        (
            "whole-es-iter.jar",
            "p.SysProps::wholeEntrySetIter",
            "java/util/Set#iterator()Ljava/util/Iterator;",
            true,
        ),
        (
            "whole-vs-iter.jar",
            "p.SysProps::wholeValuesIter",
            "java/util/Collection#iterator()Ljava/util/Iterator;",
            true,
        ),
        (
            "whole-tostring.jar",
            "p.SysProps::wholeToString",
            "java/util/Properties#toString()Ljava/lang/String;",
            true,
        ),
        (
            "whole-equals.jar",
            "p.SysProps::wholeEquals",
            "java/util/Properties#equals(Ljava/lang/Object;)Z",
            false,
        ),
        (
            "whole-hashcode.jar",
            "p.SysProps::wholeHashCode",
            "java/util/Properties#hashCode()I",
            false,
        ),
        (
            "whole-clone.jar",
            "p.SysProps::wholeClone",
            "java/util/Properties#clone()Ljava/lang/Object;",
            true,
        ),
        (
            "whole-list.jar",
            "p.SysProps::wholeList",
            "java/util/Properties#list(Ljava/io/PrintStream;)V",
            false,
        ),
        (
            "whole-xml.jar",
            "p.SysProps::wholeStoreToXml",
            "java/util/Properties#storeToXML(Ljava/io/OutputStream;Ljava/lang/String;)V",
            false,
        ),
        // calls-r3 re-review M3: detached System.getProperties() alias
        (
            "detached-cp.jar",
            "p.SysProps::detachedReadClassPath",
            "java/util/Properties#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "detached-size.jar",
            "p.SysProps::detachedSize",
            "java/util/Properties#size()I",
            false,
        ),
        (
            "detached-clone.jar",
            "p.SysProps::detachedClone",
            "java/util/Properties#clone()Ljava/lang/Object;",
            true,
        ),
        (
            "detached-clear.jar",
            "p.SysProps::detachedClear",
            "java/util/Properties#clear()V",
            false,
        ),
        // calls-r3 re-review M4: non-String keys and values stay counted and never run mod
        // equals/hashCode. The counted call hands back a placeholder the probe only stores or
        // drops, so the run is hollow, not refused; ThrowingKey's "boom-" would fail it.
        (
            "nonstring-get.jar",
            "p.SysProps::nonStringKeyGetColliding",
            "java/util/Properties#get(Ljava/lang/Object;)Ljava/lang/Object;",
            false,
        ),
        (
            "nonstring-throw-put.jar",
            "p.SysProps::nonStringKeyThrowingPut",
            "java/util/Properties#put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            false,
        ),
        (
            "nonstring-val-put.jar",
            "p.SysProps::nonStringValuePut",
            "java/util/Properties#put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            false,
        ),
    ] {
        let j = mod_jar(file, "sysprops", entry);
        let census = launch(&rt, &[&j], "main", true);
        let expected_verdict = if expect_refused { "refused" } else { "hollow" };
        assert_eq!(census["verdict"], expected_verdict, "{file}: {census}");
        assert!(
            !census.to_string().contains("boom-"),
            "{file}: mod key code ran: {census}"
        );
        assert!(
            census["counted_calls"].get(expected_count).is_some(),
            "{file}: expected count {expected_count} in {census}"
        );
    }

    // 4. Negative: live OverlayProperties reserved mutations, clear(), load(), non-null
    //    System.setProperties(custom), and tainted System.setProperties(null) count and taint reads.
    for (file, entry, first_count, second_count, refused) in [
        (
            "nonstring-colliding-put.jar",
            "p.SysProps::nonStringKeyPutColliding",
            "java/util/Properties#put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "props-set.jar",
            "p.SysProps::propsSetReservedThenRead",
            "java/util/Properties#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "keyset-rm.jar",
            "p.SysProps::keySetRemoveReservedThenRead",
            "java/util/Set#remove(Ljava/lang/Object;)Z",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "props-clear.jar",
            "p.SysProps::propsClearThenRead",
            "java/util/Properties#clear()V",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "setprops-custom.jar",
            "p.SysProps::setPropertiesCustomThenRead",
            "java/lang/System#setProperties(Ljava/util/Properties;)V",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "setprops-tainted-null.jar",
            "p.SysProps::taintedThenSetPropertiesNull",
            "java/lang/System#setProperties(Ljava/util/Properties;)V",
            "java/lang/Boolean#getBoolean(Ljava/lang/String;)Z",
            true,
        ),
        (
            "props-load.jar",
            "p.SysProps::propsLoadReservedThenRead",
            "java/util/Properties#load(Ljava/io/Reader;)V",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
        (
            "b2-write-readback.jar",
            "p.SysProps::writeStockUnsetThenReadBack",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
            true,
        ),
    ] {
        let j = mod_jar(file, "sysprops", entry);
        let census = launch(&rt, &[&j], "main", true);
        if refused {
            assert_eq!(census["verdict"], "refused", "{file}: {census}");
        } else {
            assert_eq!(census["verdict"], "ran-hollow", "{file}: {census}");
        }
        assert!(
            census["counted_calls"].get(first_count).is_some(),
            "{file}: expected {first_count} in {census}"
        );
        assert!(
            census["counted_calls"].get(second_count).is_some(),
            "{file}: expected {second_count} in {census}"
        );
    }
}

#[test]
fn proxy_get_invocation_handler_answers_mod_proxies_and_refuses_stand_ins() {
    let work = work("proxy-handler");
    let rt = runtime(&work);
    let src_file = write(
        &work.0.join("src/p/ProxyProbe.java"),
        r#"
package p;

import java.lang.annotation.Retention;
import java.lang.annotation.RetentionPolicy;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.List;
import java.util.Objects;

public class ProxyProbe {
    public interface ConfigIface {
        String value();
    }

    @Retention(RetentionPolicy.RUNTIME)
    public @interface Marker {
        String value();
    }

    @Marker("ok")
    public static final class Annotated {}

    public static final class ManualProxy extends Proxy {
        ManualProxy(InvocationHandler h) {
            super(h);
        }
    }

    public static void modProxiesExact() throws Throwable {
        // 1. Mod-loader proxy (dazzleconf ConfigurationInvoker pattern): exact handler identity.
        InvocationHandler cfgHandler = new InvocationHandler() {
            @Override
            public Object invoke(Object proxy, Method method, Object[] args) {
                return "cfg:" + method.getName();
            }
        };
        ConfigIface cfg = (ConfigIface) Proxy.newProxyInstance(
                ConfigIface.class.getClassLoader(),
                new Class<?>[] { ConfigIface.class },
                cfgHandler);
        if (!Proxy.isProxyClass(cfg.getClass())) {
            throw new AssertionError("expected proxy class");
        }
        InvocationHandler got = Proxy.getInvocationHandler(cfg);
        if (got != cfgHandler) {
            throw new AssertionError("handler identity mismatch");
        }
        Object direct = got.invoke(cfg, ConfigIface.class.getMethod("value"), null);
        if (!Objects.equals(direct, "cfg:value") || !Objects.equals(cfg.value(), "cfg:value")) {
            throw new AssertionError("unexpected invoke result: " + direct);
        }

        // 2. Boot-loader (null loader) interface proxy with a mod lambda handler: exact identity.
        InvocationHandler runHandler = (p, m, a) -> null;
        Runnable r = (Runnable) Proxy.newProxyInstance(null, new Class<?>[] { Runnable.class }, runHandler);
        if (Proxy.getInvocationHandler(r) != runHandler) {
            throw new AssertionError("boot-loader proxy handler identity mismatch");
        }

        // 3. null -> NullPointerException (matches JDK 25 Proxy.getInvocationHandler(null)).
        boolean sawNpe = false;
        try {
            Proxy.getInvocationHandler(null);
        } catch (NullPointerException expected) {
            sawNpe = true;
        }
        if (!sawNpe) {
            throw new AssertionError("expected NPE for null");
        }

        // 4. Non-proxy object and manual Proxy subclass -> IllegalArgumentException("not a proxy instance").
        for (Object nonProxy : new Object[] { "not-a-proxy", new ManualProxy(cfgHandler) }) {
            boolean sawIae = false;
            try {
                Proxy.getInvocationHandler(nonProxy);
            } catch (IllegalArgumentException expected) {
                sawIae = "not a proxy instance".equals(expected.getMessage());
            }
            if (!sawIae) {
                throw new AssertionError("expected IAE for " + nonProxy.getClass());
            }
        }
    }

    public static void parallelStreamStandInRefused() {
        // Decaf wraps parallelStream() in a Proxy backed by decaf.rt.sandbox.ParallelStreams.
        // Proxy.getInvocationHandler MUST refuse rather than exposing decaf.rt.* internals.
        Object stream = List.of("a", "b").parallelStream();
        Proxy.getInvocationHandler(stream);
    }

    public static void annotationJdkProxyCounted() {
        // JDK-internal AnnotationInvocationHandler (boot loader) must stay counted, not leaked.
        Marker m = Annotated.class.getAnnotation(Marker.class);
        InvocationHandler h = Proxy.getInvocationHandler(m);
        h.toString();
    }

    public static void countedPlaceholderRefusesNotIae() throws Throwable {
        // A counted placeholder (from an unknown host call returning an interface) must refuse
        // as unknown-value-used, never falsely throw IllegalArgumentException("not a proxy instance").
        Object placeholder = java.time.Clock.tickMillis(java.time.ZoneOffset.UTC);
        try {
            Proxy.getInvocationHandler(placeholder);
        } catch (IllegalArgumentException wrong) {
            throw new AssertionError("placeholder threw IAE instead of Refused", wrong);
        }
    }

    public static void reflectiveLookupRefused() throws Throwable {
        MethodHandles.lookup().findStatic(
                Proxy.class,
                "getInvocationHandler",
                MethodType.methodType(InvocationHandler.class, Object.class));
    }

    public static void reflectiveInvokeCounted() throws Throwable {
        InvocationHandler h = (p, m, a) -> null;
        Runnable r = (Runnable) Proxy.newProxyInstance(
                ProxyProbe.class.getClassLoader(), new Class<?>[] { Runnable.class }, h);
        Method m = Proxy.class.getMethod("getInvocationHandler", Object.class);
        Object got = m.invoke(null, r);
        got.toString();
    }

    public static void proxyFieldSetAccessibleRefused() throws Throwable {
        var f = Proxy.class.getDeclaredField("h");
        f.setAccessible(true);
    }
}
"#,
    );
    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    javac(&[], &[src_file], &classes);

    let mod_jar = |file: &str, id: &str, entry: &str| {
        let p = work.0.join(file);
        let meta = json!({
            "schemaVersion": 1,
            "id": id,
            "version": "1.0",
            "entrypoints": { "main": [entry] }
        });
        let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
        for ent in fs::read_dir(classes.join("p")).unwrap() {
            let path = ent.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            owned.push((format!("p/{name}"), fs::read(&path).unwrap()));
        }
        let files: Vec<(&str, Vec<u8>)> =
            owned.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        fs::write(&p, jar(meta, files)).unwrap();
        p
    };

    // Positive: mod/bundled proxies (both ModClassLoader and null loader) + null/non-proxy exceptions.
    let exact = mod_jar(
        "proxy-exact.jar",
        "proxy_exact",
        "p.ProxyProbe::modProxiesExact",
    );
    let report = launch(&rt, &[&exact], "main", true);
    assert_eq!(
        report["verdict"], "ran-clean",
        "exact mod proxies: {report}"
    );
    assert_eq!(
        report["counted_calls"],
        json!({}),
        "exact mod proxies: {report}"
    );

    // Negative 1: Decaf stand-in proxy (ParallelStreams) must be REFUSED.
    let standin = mod_jar(
        "proxy-standin.jar",
        "proxy_standin",
        "p.ProxyProbe::parallelStreamStandInRefused",
    );
    let report = launch(&rt, &[&standin], "main", true);
    assert_eq!(report["verdict"], "refused", "stand-in proxy: {report}");
    assert!(
        report["phases"]
            .to_string()
            .contains("java/lang/reflect/Proxy#getInvocationHandler"),
        "expected Proxy#getInvocationHandler refusal for ParallelStreams: {report}"
    );

    // Negative 2: JDK-internal AnnotationInvocationHandler proxy must stay COUNTED.
    let anno = mod_jar(
        "proxy-anno.jar",
        "proxy_anno",
        "p.ProxyProbe::annotationJdkProxyCounted",
    );
    let report = launch(&rt, &[&anno], "main", true);
    assert_eq!(
        report["verdict"], "refused",
        "annotation proxy use: {report}"
    );
    assert!(
        report["counted_calls"]
            .get("java/lang/reflect/Proxy#getInvocationHandler(Ljava/lang/Object;)Ljava/lang/reflect/InvocationHandler;")
            .is_some(),
        "expected Proxy#getInvocationHandler counted for AnnotationInvocationHandler: {report}"
    );

    // Negative 3: Counted placeholder refuses as unknown value used (not IAE).
    let ph = mod_jar(
        "proxy-placeholder.jar",
        "proxy_placeholder",
        "p.ProxyProbe::countedPlaceholderRefusesNotIae",
    );
    let report = launch(&rt, &[&ph], "main", true);
    assert_eq!(report["verdict"], "refused", "placeholder: {report}");
    assert!(
        report["phases"]
            .to_string()
            .contains("unknown value from counted host call"),
        "expected unknown-value refusal for placeholder: {report}"
    );

    // Negative 4: Reflective lookup / invoke / Proxy.h field access stay gated.
    for (file, id, entry, expected) in [
        (
            "proxy-mh.jar",
            "proxy_mh",
            "p.ProxyProbe::reflectiveLookupRefused",
            "java/lang/reflect/Proxy#getInvocationHandler",
        ),
        (
            "proxy-inv.jar",
            "proxy_inv",
            "p.ProxyProbe::reflectiveInvokeCounted",
            "java/lang/reflect/Method#invoke",
        ),
        (
            "proxy-field.jar",
            "proxy_field",
            "p.ProxyProbe::proxyFieldSetAccessibleRefused",
            "java/lang/reflect/Field#setAccessible(Z)V",
        ),
    ] {
        let j = mod_jar(file, id, entry);
        let report = launch(&rt, &[&j], "main", true);
        assert_eq!(report["verdict"], "refused", "{file}: {report}");
        assert!(
            report["phases"].to_string().contains(expected)
                || report["counted_calls"].to_string().contains(expected),
            "{file}: expected {expected} in {report}"
        );
    }
}

#[test]
fn runtime_memory_and_management_beans_stay_counted() {
    let work = work("runtime-max-memory");
    let rt = runtime(&work);
    let src_file = write(
        &work.0.join("src/p/MemProbe.java"),
        r#"
package p;

import java.lang.management.ManagementFactory;

public class MemProbe {
    public static long kept;

    public static void maxMemoryCounted() throws java.io.IOException {
        var file = java.nio.file.Path.of("config/heap-limit.txt");
        java.nio.file.Files.writeString(file, "before");
        kept = Runtime.getRuntime().maxMemory();
        if (!"before".equals(java.nio.file.Files.readString(file))) {
            throw new AssertionError("heap query changed config");
        }
    }

    public static void freeAndTotalCounted() {
        long free = Runtime.getRuntime().freeMemory();
        long total = Runtime.getRuntime().totalMemory();
        if (free < 0L || total < 0L) {
            throw new AssertionError("negative memory");
        }
        kept = free + total;
    }

    public static void managementBeansCounted() {
        kept = ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getMax();
    }
}
"#,
    );
    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    javac(&[], &[src_file], &classes);

    let mod_jar = |file: &str, id: &str, entry: &str| {
        let p = work.0.join(file);
        let meta = json!({
            "schemaVersion": 1,
            "id": id,
            "version": "1.0",
            "entrypoints": { "main": [entry] }
        });
        let files = vec![("p/MemProbe.class", class(&classes, "p/MemProbe.class"))];
        fs::write(&p, jar(meta, files)).unwrap();
        p
    };

    let max_jar = mod_jar(
        "max-memory.jar",
        "max_memory",
        "p.MemProbe::maxMemoryCounted",
    );
    let report = launch(&rt, &[&max_jar], "main", true);
    assert_eq!(report["verdict"], "hollow", "maxMemory: {report}");
    assert_eq!(
        report["counted_calls"],
        json!({"java/lang/Runtime#maxMemory()J": 1}),
        "only the launch-dependent heap limit should count: {report}"
    );

    let counted_jar = mod_jar(
        "free-total-memory.jar",
        "free_total_memory",
        "p.MemProbe::freeAndTotalCounted",
    );
    let report = launch(&rt, &[&counted_jar], "main", true);
    assert_eq!(report["verdict"], "hollow", "free/totalMemory: {report}");
    assert!(
        report["counted_calls"]
            .get("java/lang/Runtime#freeMemory()J")
            .is_some(),
        "expected freeMemory() counted: {report}"
    );
    assert!(
        report["counted_calls"]
            .get("java/lang/Runtime#totalMemory()J")
            .is_some(),
        "expected totalMemory() counted: {report}"
    );

    let mgmt_jar = mod_jar(
        "mgmt-memory.jar",
        "mgmt_memory",
        "p.MemProbe::managementBeansCounted",
    );
    let report = launch(&rt, &[&mgmt_jar], "main", true);
    assert_eq!(report["verdict"], "refused", "MemoryMXBean: {report}");
    assert!(
        report["counted_calls"]
            .get("java/lang/management/ManagementFactory#getMemoryMXBean()Ljava/lang/management/MemoryMXBean;")
            .is_some(),
        "expected ManagementFactory#getMemoryMXBean() counted: {report}"
    );
}

#[test]
fn overlay_properties_views_hide_decaf_classes_and_match_jdk_null_handling() {
    let work = work("sysprops-m2");
    let rt = runtime(&work);
    let src_file = write(
        &work.0.join("src/p/ViewAudit.java"),
        r#"
package p;

import java.util.*;

public class ViewAudit {
    static String runS(java.util.function.Supplier<Object> s) {
        try { return "RET=" + s.get(); }
        catch (Throwable t) { return t.getClass().getSimpleName(); }
    }

    public static String nullChecks() {
        Properties p = System.getProperties();
        p.setProperty("m2.k", "1");
        return String.join("|",
                runS(() -> p.get(null)),
                runS(() -> p.getOrDefault(null, "x")),
                runS(() -> p.containsKey(null)),
                runS(() -> p.containsValue(null)),
                runS(() -> p.contains(null)),
                runS(() -> p.remove(null)),
                runS(() -> p.remove(null, "1")),
                runS(() -> p.remove("m2.k", null)),
                runS(() -> p.put(null, "1")),
                runS(() -> p.put("m2.k", null)),
                runS(() -> p.replace("missing", null)),
                runS(() -> p.keySet().contains(null)),
                runS(() -> p.keySet().remove(null)),
                runS(() -> p.keySet().removeAll(Collections.singleton(null))),
                runS(() -> p.values().contains(null)),
                runS(() -> p.values().remove(null)),
                runS(() -> p.entrySet().contains(null)),
                runS(() -> p.entrySet().remove(null)),
                runS(() -> p.entrySet().contains(new AbstractMap.SimpleEntry<>(null, "1"))),
                runS(() -> p.entrySet().remove(new AbstractMap.SimpleEntry<>("m2.k", null))));
    }

    public static void checkNullsAgainstOracle() {
        String expected = String.join("|",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "RET=false",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "NullPointerException",
                "RET=false",
                "RET=false",
                "RET=false",
                "RET=false",
                "RET=false");
        String actual = nullChecks();
        if (!expected.equals(actual)) {
            throw new AssertionError("null audit mismatch:\nexpected=" + expected + "\nactual  =" + actual);
        }
    }

    public static void keySetGetClassCounted() {
        Class<?> c = System.getProperties().keySet().getClass();
        if (c.getName().contains("decaf")) throw new AssertionError("leaked: " + c.getName());
    }

    public static void valuesGetClassCounted() {
        Class<?> c = System.getProperties().values().getClass();
        if (c.getName().contains("decaf")) throw new AssertionError("leaked: " + c.getName());
    }

    public static void entrySetGetClassCounted() {
        Class<?> c = System.getProperties().entrySet().getClass();
        if (c.getName().contains("decaf")) throw new AssertionError("leaked: " + c.getName());
    }

    public static void main(String[] args) {
        System.out.println(nullChecks());
    }
}
"#,
    );
    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    javac(&["--release", "25"], &[src_file], &classes);

    // Real JDK 25 oracle check for nullChecks().
    let oracle = Command::new("java")
        .arg("-cp")
        .arg(&classes)
        .arg("p.ViewAudit")
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let oracle_out = String::from_utf8(oracle.stdout).unwrap();
    assert_eq!(
        oracle_out.trim(),
        "NullPointerException|NullPointerException|NullPointerException|NullPointerException|\
NullPointerException|NullPointerException|NullPointerException|RET=false|\
NullPointerException|NullPointerException|NullPointerException|NullPointerException|\
NullPointerException|NullPointerException|NullPointerException|RET=false|\
RET=false|RET=false|RET=false|RET=false",
        "JDK 25 oracle drifted"
    );

    let mod_jar = |file: &str, id: &str, entry: &str| {
        let p = work.0.join(file);
        let meta = json!({
            "schemaVersion": 1,
            "id": id,
            "version": "1.0",
            "entrypoints": { "main": [entry] }
        });
        let files = vec![("p/ViewAudit.class", class(&classes, "p/ViewAudit.class"))];
        fs::write(&p, jar(meta, files)).unwrap();
        p
    };

    let null_jar = mod_jar(
        "m2-nulls.jar",
        "m2_nulls",
        "p.ViewAudit::checkNullsAgainstOracle",
    );
    let report = launch(&rt, &[&null_jar], "main", true);
    assert_eq!(report["verdict"], "ran-clean", "M2 null checks: {report}");
    assert_eq!(
        report["counted_calls"],
        json!({}),
        "M2 null checks: {report}"
    );

    for (file, id, entry) in [
        (
            "m2-ks-cls.jar",
            "m2_ks_cls",
            "p.ViewAudit::keySetGetClassCounted",
        ),
        (
            "m2-vs-cls.jar",
            "m2_vs_cls",
            "p.ViewAudit::valuesGetClassCounted",
        ),
        (
            "m2-es-cls.jar",
            "m2_es_cls",
            "p.ViewAudit::entrySetGetClassCounted",
        ),
    ] {
        let j = mod_jar(file, id, entry);
        let report = launch(&rt, &[&j], "main", true);
        assert_eq!(report["verdict"], "refused", "{file}: {report}");
        assert!(
            report["counted_calls"]
                .get("java/lang/Object#getClass()Ljava/lang/Class;")
                .is_some(),
            "{file}: expected Object#getClass counted: {report}"
        );
    }
}

#[test]
fn property_compatibility() {
    let work = work("property-compatibility");
    let rt = runtime(&work);
    javac(
        &["--release", "25"],
        &[PathBuf::from("tests/properties/PropertyCompatibility.java")],
        &rt.fixture,
    );
    let oracle = Command::new("java")
        .arg("-cp")
        .arg(&rt.fixture)
        .arg("probe.PropertyCompatibility")
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "JDK control: {}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let names = fs::read_dir(rt.fixture.join("probe"))
        .unwrap()
        .map(|file| format!("probe/{}", file.unwrap().file_name().to_str().unwrap()))
        .collect::<Vec<_>>();
    let run = |entries: &[&str]| {
        let entries = entries
            .iter()
            .map(|s| format!("probe.PropertyCompatibility{s}"))
            .collect::<Vec<_>>();
        let path = work.0.join("props.jar");
        let files = names
            .iter()
            .map(|s| (s.as_str(), class(&rt.fixture, s)))
            .collect();
        let meta = json!({"schemaVersion":1,"id":"propcheck","version":"1","entrypoints":{"main":entries}});
        fs::write(&path, jar(meta, files)).unwrap();
        launch(&rt, &[&path], "main", true)
    };
    let mut failures = Vec::new();
    let mut check = |entries: &[&str], expected: Value, verdict: &str| {
        let report = run(entries);
        if report["counted_calls"] != expected || report["verdict"] != verdict {
            failures.push(format!(
                "{entries:?} expected {verdict} {expected}, got {report}"
            ));
        }
    };
    for entry in [
        "::reset",
        "::absent",
        "::present",
        "::nullKey",
        "::identity",
        "::types",
        "::callbacks",
        "::bulk",
        "::publication",
        "::generator",
        "::nulls",
        "::unsupported",
    ] {
        check(&[entry], json!({}), "ran-clean");
    }
    check(
        &["$Writer::publish", "$Later::verify"],
        json!({}),
        "ran-clean",
    );
    let xml = "java/util/Properties#loadFromXML(Ljava/io/InputStream;)V";
    let table = "java/util/Properties#getProperty(Ljava/lang/String;)Ljava/lang/String;";
    let direct = "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;";
    for writer in ["::protectedFirst", "::numberFirst"] {
        check(
            &[writer, "$Reader::direct"],
            json!({"java/util/Properties#putAll(Ljava/util/Map;)V":1,(direct):1}),
            "partial",
        );
    }
    check(
        &["::load", "$Reader::direct"],
        json!({(xml):1,(direct):1}),
        "partial",
    );
    check(
        &["::load", "$Reader::table"],
        json!({(xml):1,(table):1}),
        "partial",
    );
    let invoke =
        "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;";
    check(
        &["::reflective", "$Reader::direct"],
        json!({(invoke):1,(direct):1}),
        "partial",
    );
    for writer in ["::reflective", "::reflectiveDetached"] {
        check(
            &[writer, "$Reader::table"],
            json!({(invoke):1,(table):1}),
            "partial",
        );
    }
    check(&["::reflectivePlain"], json!({(invoke):1}), "hollow");
    check(&["::unrelated"], json!({(xml):1}), "hollow");
    check(
        &["::detached", "$Reader::table"],
        json!({"java/util/Properties#clear()V":1,(table):1}),
        "partial",
    );
    check(
        &["::removeAll", "$Reader::direct"],
        json!({"java/util/Collection#removeAll(Ljava/util/Collection;)Z":1,(direct):1}),
        "partial",
    );
    check(
        &["::viewIdentity"],
        json!({"java/util/Objects#toIdentityString(Ljava/lang/Object;)Ljava/lang/String;":1}),
        "refused",
    );
    check(
        &["::protectedWrite", "$Reader::protectedRead"],
        json!({"java/util/Properties#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;":1,(table):1}),
        "partial",
    );
    check(
        &["::protectedSystem", "$Reader::protectedRead"],
        json!({"java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;":1,(table):1}),
        "refused",
    );
    let thrown = run(&["$Throwing::run", "$Later::verify"]);
    assert_eq!(thrown["verdict"], "partial", "{thrown}");
    assert_eq!(thrown["counted_calls"], json!({}), "{thrown}");
    let failures_at_init = phase(&thrown, "entrypoints")["failures"]
        .as_array()
        .unwrap();
    assert_eq!(failures_at_init.len(), 1, "{thrown}");
    assert!(
        failures_at_init[0]
            .as_str()
            .unwrap()
            .contains("after write"),
        "{thrown}"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A class-only value of fabric-language-kotlin's adapter answers what its `KotlinAdapter.create`
/// does: the instance of an `object` or a companion, else a new instance of a class with one
/// no-argument constructor. The class kind in `kotlin.Metadata` decides, not the fields. ModMenu
/// asks this of fzzy_config's `ConfigModMenuCompat`. The lifecycle runs an `object`'s stage on
/// that instance too. Everything else refuses: a member value, another shape, and any adapter
/// named `kotlin` that is not that very class.
#[test]
fn a_kotlin_entrypoint_is_what_the_installed_adapter_builds() {
    let work = work("kotlin-adapter");
    let rt = runtime(&work);
    let metadata = write(
        &work.0.join("kotlin/Metadata.java"),
        "package kotlin; @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) \
         public @interface Metadata { int k() default 1; int[] mv() default {}; String[] d1() default {}; }",
    );
    let cases = write(
        &work.0.join("k/Cases.java"),
        include_str!("fixtures/flk/Cases.java"),
    );
    javac(
        &["-cp", rt.classes.to_str().unwrap()],
        &[metadata, cases],
        &rt.fixture,
    );
    // Binary mod fixtures are local test inputs. Source-only builds can still check this test.
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/flk/KotlinAdapter.hex");
    let digits: String = fs::read_to_string(&fixture)
        .unwrap_or_else(|e| {
            panic!(
                "missing or unreadable local fixture {}: {e}",
                fixture.display()
            )
        })
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    let adapter: Vec<u8> = (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap())
        .collect();
    let language = |file: &str, id: &str, adapters: Value, adapter: Vec<u8>| {
        let path = work.0.join(file);
        let bytes = jar(
            json!({"schemaVersion":1,"id":id,"version":"1","languageAdapters":adapters}),
            vec![
                ("net/fabricmc/language/kotlin/KotlinAdapter.class", adapter),
                (
                    "kotlin/Metadata.class",
                    class(&rt.fixture, "kotlin/Metadata.class"),
                ),
            ],
        );
        fs::write(&path, bytes).unwrap();
        path
    };
    const ADAPTER: &str = "net.fabricmc.language.kotlin.KotlinAdapter";
    let built = ["object", "companion", "plain", "stage", "early"];
    let refused = [
        ("cast", "cannot be cast to java.util.concurrent.Callable!"),
        ("nullType", "no requested type"),
        ("member", "language adapter kotlin"),
        ("decoy", "IllegalAccessException"),
        ("defaults", "more than one constructor"),
        ("hidden", "IllegalAccessException"),
        ("facade", "not a Kotlin object"),
        ("newer", "not a Kotlin object"),
    ];
    let users = |file: &str, name: &str| {
        let value = |class: &str| json!([{"adapter": name, "value": format!("k.Cases${class}")}]);
        let mut entrypoints = json!({
            "server": value("Stage"),
            "main": value("WrongStage"),
            "client": value("FutureStage"),
            "preLaunch": value("Early"),
            "Companion": value("Outer$Companion"),
            "Member": value("Obj::run"),
        });
        for class in [
            "Obj", "Plain", "Decoy", "Defaults", "Hidden", "Facade", "Newer",
        ] {
            entrypoints[class] = value(class);
        }
        for case in built.into_iter().chain(refused.map(|(case, _)| case)) {
            entrypoints[format!("case_{case}")] = json!([format!("k.Cases::{case}")]);
        }
        let names: Vec<String> = fs::read_dir(rt.fixture.join("k"))
            .unwrap()
            .map(|entry| format!("k/{}", entry.unwrap().file_name().to_str().unwrap()))
            .collect();
        let files = names
            .iter()
            .map(|name| (name.as_str(), class(&rt.fixture, name)))
            .collect();
        let path = work.0.join(file);
        let meta = json!({"schemaVersion":1,"id":"users","version":"1","entrypoints":entrypoints});
        fs::write(&path, jar(meta, files)).unwrap();
        path
    };
    let flk = language(
        "flk.jar",
        "fabric-language-kotlin",
        json!({"kotlin": ADAPTER}),
        adapter.clone(),
    );
    let mods = users("users.jar", "kotlin");

    for case in built {
        let kinds = match case {
            "stage" => "server,case_stage".to_owned(),
            "early" => "preLaunch,case_early".to_owned(),
            _ => format!("case_{case}"),
        };
        let report = launch(&rt, &[&flk, &mods], &kinds, false);
        assert_eq!(report["verdict"], "ran-clean", "{case}: {report}");
    }
    for (case, why) in refused {
        let report = launch(&rt, &[&flk, &mods], &format!("case_{case}"), false);
        assert_eq!(report["verdict"], "refused", "{case}: {report}");
        assert!(report.to_string().contains(why), "{case}: {report}");
    }

    // A mod's own adapter under the same name, the same class name over other bytes, and a name
    // two mods declare (a launch real Fabric fails) stay unknown adapters.
    let own = language(
        "own.jar",
        "own",
        json!({"kotlin": "k.OwnAdapter"}),
        adapter.clone(),
    );
    let mut changed = adapter.clone();
    changed.push(0);
    let changed = language(
        "changed.jar",
        "changed",
        json!({"kotlin": ADAPTER}),
        changed,
    );
    for jars in [
        &[own.as_path(), mods.as_path()][..],
        &[changed.as_path(), mods.as_path()][..],
        &[flk.as_path(), own.as_path(), mods.as_path()][..],
    ] {
        let report = launch(&rt, jars, "case_object", false);
        assert_eq!(report["verdict"], "refused", "{jars:?}: {report}");
        assert!(
            report
                .to_string()
                .contains("getEntrypoint() of Obj k.Cases$Obj: language adapter kotlin"),
            "{jars:?}: {report}"
        );
    }
    // A lifecycle call uses the same checks as getEntrypoint. In particular a
    // failed adapter proof must not run an object's private constructor twice.
    for (provider, stage, why) in [
        (&changed, "server", "language adapter kotlin"),
        (&flk, "main", "cannot be cast"),
        (&flk, "client", "not a Kotlin object"),
    ] {
        let report = launch(&rt, &[provider, &mods], stage, false);
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert!(report.to_string().contains(why), "{stage}: {report}");
    }
    // Nor can an adapter's name spell the pair the launch rows carry.
    let name = format!("kotlin={ADAPTER}");
    let spelled = language(
        "spelled.jar",
        "spelled",
        json!({&name: "k.OwnAdapter"}),
        adapter,
    );
    let mods = users("spelled-users.jar", &name);
    let report = launch(&rt, &[&spelled, &mods], "case_object", false);
    assert_eq!(report["verdict"], "refused", "{report}");
    assert!(
        report
            .to_string()
            .contains(&format!("language adapter {name}")),
        "{report}"
    );
}

/// Without a network the JDK's own HTTP and datagram code runs, on a mod thread too, and fails as
/// it does for real Fabric there (`Offline.java`). The same mod in a process that has a network
/// counts or refuses each of them, and the lookup of a name counts in both.
#[test]
fn network_members_run_only_in_a_process_without_a_network() {
    let work = work("offline-network");
    let rt = runtime(&work);
    let source = write(
        &work.0.join("Net.java"),
        r#"import java.io.*;
import java.net.*;
import java.util.concurrent.CompletableFuture;
public class Net {
    static void fails(HttpURLConnection c) throws Exception {
        try { c.getResponseCode(); throw new AssertionError("answered"); }
        catch (SocketException expected) {
            if (!"Network is unreachable".equals(expected.getMessage())) throw new AssertionError(expected);
        }
    }
    static void check() throws Exception {
        var c = (HttpURLConnection) URI.create("http://192.0.2.1/x").toURL().openConnection();
        c.setRequestMethod("HEAD");
        c.setConnectTimeout(5000);
        c.setReadTimeout(5000);
        fails(c);
        c.disconnect();
        var made = new URL("http://192.0.2.1/y").openConnection();
        try { made.connect(); throw new AssertionError("connected"); } catch (IOException expected) {}
    }
    public static void http() throws Exception { check(); }
    public static void worker() throws Exception {
        CompletableFuture.runAsync(() -> {
            try { check(); } catch (Exception e) { throw new AssertionError(e); }
        }).join();
    }
    public static void datagram() throws Exception {
        try (var socket = new DatagramSocket()) {
            socket.connect(InetAddress.getByName("192.0.2.1"), 53);
            throw new AssertionError("connected");
        } catch (UncheckedIOException expected) {
            if (!(expected.getCause() instanceof SocketException)) throw expected;
        }
    }
    static class Own extends DatagramSocket { Own() throws SocketException { super(); } }
    public static void subclass() throws Exception { new Own(); }
    public static void lookup() throws Exception { InetAddress.getByName("host.invalid").isReachable(1); }
    public static void other() throws Exception { new URL("ftp://192.0.2.1/x"); }
}"#,
    );
    javac(
        &["-nowarn", "-cp", rt.classes.to_str().unwrap()],
        &[source],
        &rt.fixture,
    );
    let entries = ["http", "worker", "datagram", "subclass", "lookup", "other"];
    let root = work.0.join("net.jar");
    fs::write(
        &root,
        jar(
            json!({"schemaVersion":1,"id":"net","version":"1",
                   "entrypoints":{"main":entries.map(|e| format!("Net::{e}"))}}),
            vec![
                ("Net.class", class(&rt.fixture, "Net.class")),
                ("Net$Own.class", class(&rt.fixture, "Net$Own.class")),
            ],
        ),
    )
    .unwrap();
    let returned = |report: &Value| -> Vec<bool> {
        report["entrypoint_results"]
            .as_array()
            .unwrap_or_else(|| panic!("{report}"))
            .iter()
            .map(|row| row["returned"] == true)
            .collect()
    };
    let driver = env!("CARGO_BIN_EXE_decaf-hotspot");
    // A machine whose own namespace has no network is judged as the unshared one.
    let networked = fs::read_to_string("/proc/net/fib_trie").is_ok_and(|t| !t.trim().is_empty());
    if networked {
        let report = launch(&rt, &[&root], "main", false);
        assert_eq!(returned(&report), [false; 6], "{report}");
        let failed = report["failed"].to_string();
        for call in [
            "java/net/URL#openConnection()Ljava/net/URLConnection;",
            "java/net/DatagramSocket#<init>()V",
            "java/net/InetAddress#getByName(Ljava/lang/String;)Ljava/net/InetAddress;",
            "java/net/URL#<init>(Ljava/lang/String;)V",
        ] {
            assert!(failed.contains(call), "{call}: {failed}");
        }
    }
    let unshared = |program: &str| {
        let mut command = Command::new("unshare");
        command.args(["-rn", program]);
        command
    };
    if !unshared("true").status().is_ok_and(|s| s.success()) {
        eprintln!("no user namespaces here: the answers without a network were not checked");
        return;
    }
    let report = launch_command(unshared(driver), &rt, &[&root], "main", false, &[]);
    assert_eq!(
        returned(&report),
        [true, true, true, false, false, false],
        "{report}"
    );
    let calls: Vec<&str> = report["unknown_host_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].as_str().unwrap())
        .collect();
    assert_eq!(
        calls,
        ["java/net/InetAddress#getByName(Ljava/lang/String;)Ljava/net/InetAddress;"],
        "{report}"
    );
}

/// `docs/hotspot/sandbox.md`, "Host names": every way a mod's host name or connection can take out
/// of the process, one entrypoint each, in three places. With a network each is refused or
/// counted. Without one, a name is looked up only where the C library can hand it to no daemon. A
/// Unix socket crosses a network namespace, so the third place has one: `nscd`'s, with a listener
/// that must hear nothing.
#[test]
fn no_host_name_leaves_the_process_uncounted() {
    let work = work("host-names");
    let rt = runtime(&work);
    let source = write(
        &work.0.join("Names.java"),
        r#"import java.io.*;
import java.net.*;
import java.net.http.*;
import java.nio.channels.*;
import java.util.*;
public class Names {
    static final String TEXT = "http://name.invalid/x";
    static void check(boolean value) { if (!value) throw new AssertionError(); }
    /** The JDK's sum for a URL whose host has no address (URLStreamHandler.hashCode). */
    static int sum(int port) { return "http".hashCode() + "name.invalid".hashCode() + "/x".hashCode() + port; }
    static void looked(URL url, URL other) {
        check(url.getDefaultPort() == 80 && url.getPort() == -1);
        check(Objects.hash(url) == 31 + sum(80));
        check(new HashSet<Object>(List.of(url)).contains(other) && Objects.equals(url, other));
    }
    public static void urlHash() throws Exception { looked(new URL(TEXT), new URL(TEXT)); }
    public static void uriToUrlHash() throws Exception { looked(URI.create(TEXT).toURL(), URI.create(TEXT).toURL()); }
    public static void urlEquals() throws Exception {
        Object first = new URL(TEXT), second = new URL("http://other.invalid/x");
        check(!first.equals(second));
    }
    public static void urlOnAModThread() throws Exception {
        var thrown = new Throwable[1];
        var thread = new Thread(() -> {
            try { urlHash(); } catch (Throwable t) { thrown[0] = t; }
        });
        thread.start();
        thread.join();
        if (thrown[0] != null) throw new AssertionError(thrown[0]);
    }
    public static void namedConnection() throws Exception {
        var connection = (HttpURLConnection) new URL(TEXT).openConnection();
        try { connection.getResponseCode(); throw new AssertionError("answered"); }
        catch (UnknownHostException expected) { check("name.invalid".equals(expected.getMessage())); }
    }
    public static void literalHash() throws Exception {
        Object url = URI.create("http://192.0.2.1/x").toURL();
        check(url.hashCode() == "http".hashCode() + 0xC0000201 + "/x".hashCode() + 80);
    }
    public static void urlContext() throws Exception { new URL(URI.create("http://192.0.2.1/").toURL(), TEXT); }
    public static void urlParts() throws Exception { new URL("http", "name.invalid", "/x"); }
    public static void urlHandler() throws Exception { new URL((URL) null, TEXT, null); }
    public static void urlOf() throws Exception { URL.of(URI.create(TEXT), null).getHost(); }
    public static void openStream() throws Exception { new URL(TEXT).openStream().read(); }
    public static void getContent() throws Exception { new URL(TEXT).getContent().hashCode(); }
    public static void proxied() throws Exception { new URL(TEXT).openConnection(Proxy.NO_PROXY).getInputStream(); }
    public static void socketAddress() { new InetSocketAddress("name.invalid", 80); }
    public static void unresolved() { InetSocketAddress.createUnresolved("name.invalid", 80).getPort(); }
    public static void getByName() throws Exception { InetAddress.getByName("name.invalid").getAddress(); }
    public static void getAllByName() throws Exception { check(InetAddress.getAllByName("name.invalid").length > 0); }
    public static void ofLiteral() { InetAddress.ofLiteral("192.0.2.1").getHostName(); }
    public static void getLocalHost() throws Exception { InetAddress.getLocalHost().getHostName(); }
    public static void hostName() throws Exception { InetAddress.getByName("192.0.2.1").getHostName().length(); }
    public static void canonicalName() throws Exception { InetAddress.getByName("192.0.2.1").getCanonicalHostName().length(); }
    public static void reachable() throws Exception { check(InetAddress.getByName("192.0.2.1").isReachable(1)); }
    public static void socketName() throws Exception { new Socket("name.invalid", 80); }
    public static void socketLiteral() throws Exception { new Socket(InetAddress.getByName("192.0.2.1"), 80); }
    public static void unixSocket() throws Exception {
        SocketChannel.open(UnixDomainSocketAddress.of("/run/nscd/socket")).isConnected();
    }
    public static void inherited() throws Exception { System.inheritedChannel().isOpen(); }
    public static void datagramChannel() throws Exception { DatagramChannel.open().isOpen(); }
    public static void interfaces() throws Exception { NetworkInterface.getNetworkInterfaces().hasMoreElements(); }
    public static void httpClient() throws Exception {
        HttpClient.newBuilder().build().send(HttpRequest.newBuilder(URI.create(TEXT)).build(),
                HttpResponse.BodyHandlers.discarding()).statusCode();
    }
    public static void permission() { new SocketPermission("name.invalid", "connect"); }
    public static void classLoader() throws Exception { new URLClassLoader(new URL[] {URI.create(TEXT).toURL()}); }
    public static void logHandler() throws Exception { new java.util.logging.SocketHandler("name.invalid", 80); }
    public static void xml() throws Exception {
        javax.xml.parsers.DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(TEXT);
    }
    public static void naming() throws Exception { new javax.naming.InitialContext().lookup("dns://name.invalid/"); }
    public static void process() throws Exception { new ProcessBuilder("getent", "hosts", "name.invalid").start().waitFor(); }
}"#,
    );
    let own = write(
        &work.0.join("Own.java"),
        r#"import java.net.*;
import java.net.spi.*;
import java.util.stream.Stream;
public class Own extends InetAddressResolverProvider {
    @Override public String name() { return "own"; }
    @Override public InetAddressResolver get(Configuration configuration) { throw new AssertionError(); }
}"#,
    );
    javac(
        &["-nowarn", "-cp", rt.classes.to_str().unwrap()],
        &[source, own],
        &rt.fixture,
    );
    // The first six run without a network. The key: what the call is refused or counted as with one.
    let hash = "the lookup of name.invalid may leave the process";
    let routes = [
        ("urlHash", "java/net/URL#<init>(Ljava/lang/String;)V"),
        ("uriToUrlHash", hash),
        ("urlEquals", "java/net/URL#<init>(Ljava/lang/String;)V"),
        (
            "urlOnAModThread",
            "java/net/URL#<init>(Ljava/lang/String;)V",
        ),
        (
            "namedConnection",
            "java/net/URL#<init>(Ljava/lang/String;)V",
        ),
        ("literalHash", ""),
        (
            "urlContext",
            "java/net/URL#<init>(Ljava/net/URL;Ljava/lang/String;)V",
        ),
        (
            "urlParts",
            "java/net/URL#<init>(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
        ),
        (
            "urlHandler",
            "java/net/URL#<init>(Ljava/net/URL;Ljava/lang/String;Ljava/net/URLStreamHandler;)V",
        ),
        ("urlOf", "java/net/URL#of("),
        ("openStream", "java/net/URL#"),
        ("getContent", "java/net/URL#"),
        ("proxied", "java/net/URL#"),
        (
            "socketAddress",
            "java/net/InetSocketAddress#<init>(Ljava/lang/String;I)V",
        ),
        ("unresolved", "java/net/InetSocketAddress#createUnresolved("),
        ("getByName", "java/net/InetAddress#getByName("),
        ("getAllByName", "java/net/InetAddress#getAllByName("),
        ("ofLiteral", "java/net/InetAddress#ofLiteral("),
        ("getLocalHost", "java/net/InetAddress#getLocalHost("),
        ("hostName", "java/net/InetAddress#getHostName("),
        (
            "canonicalName",
            "java/net/InetAddress#getCanonicalHostName(",
        ),
        ("reachable", "java/net/InetAddress#isReachable("),
        ("socketName", "java/net/Socket#<init>(Ljava/lang/String;I)V"),
        (
            "socketLiteral",
            "java/net/Socket#<init>(Ljava/net/InetAddress;I)V",
        ),
        ("unixSocket", "java/nio/channels/SocketChannel#open("),
        ("inherited", "java/lang/System#inheritedChannel("),
        ("datagramChannel", "java/nio/channels/DatagramChannel#open("),
        (
            "interfaces",
            "java/net/NetworkInterface#getNetworkInterfaces(",
        ),
        ("httpClient", "java/net/http/HttpClient#send("),
        ("permission", "java/net/SocketPermission#<init>("),
        ("classLoader", "java/net/URLClassLoader#<init>("),
        ("logHandler", "java/util/logging/SocketHandler#<init>("),
        (
            "xml",
            "javax/xml/parsers/DocumentBuilderFactory#newInstance(",
        ),
        ("naming", "javax/naming/InitialContext#<init>("),
        ("process", "java/lang/ProcessBuilder#start("),
    ];
    let build = |file: &str, extra: Vec<(&str, Vec<u8>)>| {
        let path = work.0.join(file);
        let meta = json!({"schemaVersion":1,"id":"names","version":"1",
            "entrypoints":{"main":routes.map(|(name, _)| format!("Names::{name}")).to_vec()}});
        let mut files = vec![("Names.class", class(&rt.fixture, "Names.class"))];
        files.extend(extra);
        fs::write(&path, jar(meta, files)).unwrap();
        path
    };
    let root = build("names.jar", vec![]);
    // Real Fabric would ask this mod's resolver, which Decaf does not run.
    let resolver = build(
        "resolver.jar",
        vec![
            ("Own.class", class(&rt.fixture, "Own.class")),
            (
                "META-INF/services/java.net.spi.InetAddressResolverProvider",
                b"Own\n".to_vec(),
            ),
        ],
    );
    // Each route's outcome: the first `ran` returned, and every other names its own call.
    let judge = |report: &Value, place: &str, ran: &[&str], instead: &[(&str, &str)]| {
        let results = report["entrypoint_results"].as_array().unwrap();
        let calls = report["unknown_host_calls"].to_string();
        let mut failed = report["failed"].as_array().unwrap().iter();
        for ((name, key), row) in routes.iter().zip(results) {
            let returned = row["returned"] == true;
            assert_eq!(returned, ran.contains(name), "{place}: {name}: {report}");
            if returned {
                continue;
            }
            let failure = failed.next().unwrap().as_str().unwrap();
            assert!(failure.starts_with("main Names: "), "{place}: {failure}");
            let key = instead
                .iter()
                .find(|(n, _)| n == name)
                .map_or(*key, |(_, k)| k);
            assert!(
                failure.contains(key) || calls.contains(key),
                "{place}: {name}: {failure}"
            );
        }
        assert_eq!(results.len(), routes.len(), "{place}");
    };
    let driver = env!("CARGO_BIN_EXE_decaf-hotspot");
    if fs::read_to_string("/proc/net/fib_trie").is_ok_and(|t| !t.trim().is_empty()) {
        for (jar, place) in [(&root, "network"), (&resolver, "network and resolver")] {
            let report = launch(&rt, &[jar], "main", false);
            judge(&report, place, &["literalHash"], &[]);
        }
    }
    let unshared = |program: &str| {
        let mut command = Command::new("unshare");
        command.args(["-rnm", program]);
        command
    };
    if !unshared("true").status().is_ok_and(|s| s.success()) {
        eprintln!("no user namespaces here: a process without a network was not checked");
        return;
    }
    let named = ["urlHash", "uriToUrlHash", "urlEquals"];
    let looked_up = named.map(|name| (name, hash));
    let unasked = [
        &looked_up[..],
        &[
            ("urlOnAModThread", hash),
            (
                "namedConnection",
                "java/net/HttpURLConnection#getResponseCode()I",
            ),
        ],
    ]
    .concat();
    // The machine's own daemons are out of reach under an empty `/run`. `$1` is mounted as nscd's.
    let alone = "mount -t tmpfs none /run && mkdir /run/nscd && exec \"$@\"";
    let daemon = "mount -t tmpfs none /run && mkdir /run/nscd && mount --bind \"$1\" /run/nscd \
        && shift && exec \"$@\"";
    let report = |script: &str, first: &[&Path], jar: &Path| {
        let mut command = unshared("sh");
        command.args(["-c", script, "sh"]).args(first).arg(driver);
        launch_command(command, &rt, &[jar], "main", false, &[])
    };
    let ran = [
        &named[..],
        &["urlOnAModThread", "namedConnection", "literalHash"],
    ]
    .concat();
    judge(&report(alone, &[], &root), "no network", &ran, &[]);
    let place = "no network, a mod's resolver";
    judge(
        &report(alone, &[], &resolver),
        place,
        &["literalHash"],
        &unasked,
    );
    let socket = work.0.join("nscd");
    fs::create_dir(&socket).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(socket.join("socket")).unwrap();
    listener.set_nonblocking(true).unwrap();
    // What each connection asked: `nscd` serves user names too, which the JVM's start asks for.
    let heard = || -> Vec<String> {
        std::iter::from_fn(|| listener.accept().ok())
            .map(|(mut asked, _)| {
                let mut bytes = Vec::new();
                asked.read_to_end(&mut bytes).unwrap();
                String::from_utf8_lossy(&bytes).into_owned()
            })
            .collect()
    };
    let of_hosts = |asked: &[String]| {
        asked
            .iter()
            .any(|a| a.contains("hosts") || a.contains("invalid"))
    };
    judge(
        &report(daemon, &[&socket], &root),
        "no network, nscd",
        &["literalHash"],
        &unasked,
    );
    let asked = heard();
    assert!(
        !of_hosts(&asked),
        "a host name reached the daemon: {asked:?}"
    );
    // The listener does hear the C library.
    let control = unshared("sh")
        .args(["-c", daemon, "sh"])
        .arg(&socket)
        .args(["getent", "hosts", "name.invalid"])
        .output()
        .unwrap();
    let asked = heard();
    if !of_hosts(&asked) {
        eprintln!("this C library asks nscd for no host: {control:?}");
    }
}

/// `Offline.lookups` on small machines: which name services the C library asks there, and whether
/// one can hand the name to a daemon. Every source but the known ones counts as such.
#[test]
fn a_name_service_is_known_or_taken_as_a_way_out() {
    let work = work("name-services");
    let rt = runtime(&work);
    let source = write(
        &work.0.join("Services.java"),
        r#"package decaf.rt.sandbox;
import java.nio.file.*;
import java.util.*;
public class Services {
    static Path base;
    static int count;
    static final Map<String, String> NONE = Map.of();
    static final String VARLINK = "\0/run/systemd/resolve/io.systemd.Resolve\0", BUS = "\0org.freedesktop.resolve1\0";
    /** A machine: "path=text" for a file, "path/" for a directory. */
    static Path machine(String hosts, String... entries) throws Exception {
        Path root = Files.createDirectory(base.resolve("m" + count++));
        if (hosts != null) entry(root, "etc/nsswitch.conf=passwd: files\n" + hosts + "\n");
        for (String one : entries) entry(root, one);
        return root;
    }
    static void entry(Path root, String one) throws Exception {
        int cut = one.indexOf('=');
        if (cut < 0) { Files.createDirectories(root.resolve(one)); return; }
        Path file = root.resolve(one.substring(0, cut));
        Files.createDirectories(file.getParent());
        Files.writeString(file, one.substring(cut + 1));
    }
    static void is(boolean expected, String hosts, String... entries) throws Exception {
        is(expected, NONE, hosts, entries);
    }
    static void is(boolean expected, Map<String, String> environment, String hosts, String... entries) throws Exception {
        if (Offline.lookups(machine(hosts, entries), environment) != expected) {
            throw new AssertionError(!expected + ": " + hosts + " " + List.of(entries) + " " + environment);
        }
    }
    public static void main(String[] args) throws Exception {
        base = Files.createDirectory(Path.of(args[0]));
        is(true, "hosts: files dns");
        is(true, "hosts:\tfiles myhostname [NOTFOUND=return UNAVAIL=continue] dns # wins");
        // No line, two lines and an empty one: what the C library asks then is not known here.
        is(false, null);
        is(false, "networks: files");
        is(false, "hosts: files\nhosts: files");
        is(false, "hosts:");
        for (String unknown : "mdns mdns4 mdns_minimal mdns4_minimal mdns6 wins nis nisplus sss db ldap libvirt compat DNS".split(" ")) {
            is(false, "hosts: files " + unknown + " dns");
        }
        // nscd is asked before any source.
        is(false, "hosts: files", "run/nscd/socket=");
        is(false, "hosts: files", "var/run/nscd/socket=");
        is(true, "hosts: files", "run/nscd/");
        // machined, only for a name it wrote a file for.
        is(true, "hosts: mymachines files", "run/dbus/system_bus_socket=");
        is(true, "hosts: mymachines files", "run/dbus/system_bus_socket=", "run/systemd/machines/");
        is(false, "hosts: mymachines files", "run/systemd/machines/guest=");
        // resolved: a varlink socket from systemd 247, the system bus before.
        String hosts = "hosts: resolve [!UNAVAIL=return] files dns", bus = "run/dbus/system_bus_socket=";
        String lib = "usr/lib/libnss_resolve.so.2=";
        is(true, hosts);
        is(true, hosts, lib + BUS);
        is(false, hosts, "run/systemd/resolve/");
        is(false, hosts, lib + VARLINK, "run/systemd/resolve/io.systemd.Resolve=");
        is(true, hosts, bus, lib + VARLINK);
        is(false, hosts, bus, lib + BUS);
        is(false, hosts, "var/" + bus, lib + BUS);
        is(false, hosts, bus, lib + BUS + VARLINK);
        is(false, hosts, bus, lib);
        is(false, hosts, bus);
        is(false, Map.of("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/x"), hosts, lib + BUS);
        // An old module anywhere the dynamic loader may look.
        is(false, hosts, bus, lib + VARLINK, "usr/lib64/libnss_resolve.so.2=" + BUS);
        is(false, hosts, bus, lib + VARLINK, "usr/lib/x86_64-linux-gnu/libnss_resolve.so.2=" + BUS);
        is(false, hosts, bus, lib + VARLINK, "opt/libnss_resolve.so.2=" + BUS,
                "etc/ld.so.cache=\0libnss_resolve.so.2\0/opt/libnss_resolve.so.2\0");
        is(false, Map.of("LD_LIBRARY_PATH", "/none:/opt"), hosts, bus, lib + VARLINK, "opt/libnss_resolve.so.2=" + BUS);
        // A place that cannot be read is not shown to be empty.
        Path hidden = machine("hosts: files", "run/nscd/");
        Files.setPosixFilePermissions(hidden.resolve("run/nscd"), Set.of());
        if (!Files.isExecutable(hidden.resolve("run/nscd")) && Offline.lookups(hidden, NONE)) throw new AssertionError("hidden");
        // Text of /proc/net: a second interface or any address is a network.
        List<String> alone = List.of("Inter-|", " face |", "    lo: 0"), two = List.of("Inter-|", " face |", "    lo: 0", "  eth0: 0");
        if (!Offline.only(alone, "", "") || Offline.only(two, "", "") || Offline.only(alone, "Main:", "")
                || Offline.only(alone, "", "::1") || Offline.only(List.of("Inter-|", " face |", "  eth0: 0"), "", "")) {
            throw new AssertionError("only");
        }
    }
}"#,
    );
    javac(
        &["-nowarn", "-cp", rt.classes.to_str().unwrap()],
        &[source],
        &rt.fixture,
    );
    let out = Command::new("java")
        .arg("-cp")
        .arg(std::env::join_paths([&rt.classes, &rt.fixture]).unwrap())
        .arg("decaf.rt.sandbox.Services")
        .arg(work.0.join("machines"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const WATCHER: &str = "net/mezzdev/config/modshade/net/mezzdev/filewatcher/FileWatcherThread.class";
const GET_DEFAULT: &str = "java/nio/file/FileSystems#getDefault()Ljava/nio/file/FileSystem;";
const NEW_WATCH_SERVICE: &str =
    "java/nio/file/FileSystem#newWatchService()Ljava/nio/file/WatchService;";
const WATCH_POLL: &str =
    "java/nio/file/WatchService#poll(JLjava/util/concurrent/TimeUnit;)Ljava/nio/file/WatchKey;";
const REGISTER: &str = "java/nio/file/Path#register(Ljava/nio/file/WatchService;[Ljava/nio/file/WatchEvent$Kind;)Ljava/nio/file/WatchKey;";

/// docs/hotspot/sandbox.md, "Watch services without a key": the stand-in against the JDK's own
/// service with nothing registered, on a plain JVM. A file changes meanwhile.
#[test]
fn an_empty_watch_service_answers_as_the_jdks() {
    let work = work("watch-service");
    let rt = runtime(&work);
    let source = write(
        &work.0.join("decaf/rt/sandbox/Watches.java"),
        r#"package decaf.rt.sandbox;
import java.nio.file.*;
import java.util.concurrent.TimeUnit;
class Watches {
    static String poll(WatchService service, long millis, TimeUnit unit) {
        long start = System.nanoTime();
        try {
            WatchKey key = service.poll(millis, unit);
            boolean waited = System.nanoTime() - start >= TimeUnit.MILLISECONDS.toNanos(millis);
            return key + " waited=" + waited;
        } catch (Throwable e) {
            return e.getClass().getName() + ":" + e.getMessage() + " interrupted=" + Thread.currentThread().isInterrupted();
        }
    }
    static String answers(WatchService service, Path file) throws Exception {
        StringBuilder out = new StringBuilder();
        Files.writeString(file, "a");
        out.append(poll(service, 40, TimeUnit.MILLISECONDS)).append('\n');
        out.append(poll(service, 0, TimeUnit.MILLISECONDS)).append('\n');
        out.append(poll(service, -1, TimeUnit.MILLISECONDS)).append('\n');
        out.append(poll(service, 1, null).split(":")[0]).append('\n');
        Thread.currentThread().interrupt();
        out.append(poll(service, 40, TimeUnit.MILLISECONDS)).append('\n');
        // Both waiters see one close.
        String[] seen = new String[2];
        Thread[] waiters = new Thread[2];
        for (int i = 0; i < 2; i++) {
            int at = i;
            waiters[i] = new Thread(() -> seen[at] = poll(service, 60_000, TimeUnit.MILLISECONDS));
            waiters[i].start();
        }
        for (Thread waiter : waiters) {
            while (waiter.getState() != Thread.State.TIMED_WAITING) Thread.sleep(1);
        }
        service.close();
        service.close();
        for (Thread waiter : waiters) waiter.join();
        out.append(seen[0]).append('\n').append(seen[1]).append('\n');
        return out.append(poll(service, 1, TimeUnit.MILLISECONDS)).append('\n').toString();
    }
    public static void main(String[] args) throws Exception {
        Path file = Path.of(args[0]);
        String jdk = answers(FileSystems.getDefault().newWatchService(), file);
        String ours = answers(new WatchServices.Service(), file);
        if (!jdk.equals(ours)) throw new AssertionError(jdk + "!=\n" + ours);
        if (!jdk.startsWith("null waited=true\n")) throw new AssertionError(jdk);
        registered(file);
    }
    static final String POLL = "poll", POLL_DESC = "(JLjava/util/concurrent/TimeUnit;)Ljava/nio/file/WatchKey;";
    static Object ask(WatchServices.Service service, long millis) throws Exception {
        return WatchServices.answer(Watches.class, false, "java/nio/file/WatchService", POLL, POLL_DESC,
                new Object[] {service, millis, TimeUnit.MILLISECONDS});
    }
    /** After a counted `register` no poll is answered, one already waiting included. */
    static void registered(Path file) throws Exception {
        WatchServices.Service service = new WatchServices.Service(), other = new WatchServices.Service();
        if (ask(service, 1) != null) throw new AssertionError("empty");
        Object[] late = new Object[1];
        Thread waiter = new Thread(() -> {
            try {
                late[0] = ask(service, 2_000);
            } catch (Exception e) {
                late[0] = e;
            }
        });
        waiter.start();
        while (waiter.getState() != Thread.State.TIMED_WAITING) Thread.sleep(1);
        Object register = WatchServices.answer(Watches.class, false, "java/nio/file/Path", "register",
                "(Ljava/nio/file/WatchService;[Ljava/nio/file/WatchEvent$Kind;)Ljava/nio/file/WatchKey;",
                new Object[] {file.getParent(), service, new WatchEvent.Kind<?>[] {StandardWatchEventKinds.ENTRY_MODIFY}});
        waiter.join();
        if (register != WatchServices.MISS || late[0] != WatchServices.MISS || ask(service, 1) != WatchServices.MISS
                || ask(other, 1) != null) throw new AssertionError("registered");
        // No other caller is answered the default file system.
        if (WatchServices.answer(Watches.class, true, "java/nio/file/FileSystems", "getDefault",
                "()Ljava/nio/file/FileSystem;", new Object[0]) != WatchServices.MISS) throw new AssertionError("caller");
    }
}"#,
    );
    javac(
        &["-nowarn", "-cp", rt.classes.to_str().unwrap()],
        &[source],
        &rt.fixture,
    );
    let out = Command::new("java")
        .arg("-cp")
        .arg(std::env::join_paths([&rt.classes, &rt.fixture]).unwrap())
        .arg("decaf.rt.sandbox.Watches")
        .arg(work.0.join("changed.txt"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The allow-list is the bytes, not the name: a class named as MezzConfig's watcher but compiled
/// here is counted at `getDefault` and refused where it uses the answer.
#[test]
fn a_watcher_named_as_mezz_configs_but_not_its_bytes_is_counted() {
    let work = work("watch-service-fake");
    let rt = runtime(&work);
    let fake = write(
        &work.0.join("FileWatcherThread.java"),
        r#"package net.mezzdev.config.modshade.net.mezzdev.filewatcher;
public class FileWatcherThread {
    public static void run() throws Exception {
        java.nio.file.FileSystems.getDefault().newWatchService();
    }
}"#,
    );
    javac(&["--release", "25"], &[fake], &rt.fixture);
    let path = work.0.join("fake.jar");
    fs::write(
        &path,
        jar(
            json!({"schemaVersion":1,"id":"fakewatch","version":"1","entrypoints":{"main":["net.mezzdev.config.modshade.net.mezzdev.filewatcher.FileWatcherThread::run"]}}),
            vec![(WATCHER, class(&rt.fixture, WATCHER))],
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&path], "main", true);
    assert_eq!(census["counted_calls"], json!({GET_DEFAULT: 1}), "{census}");
    let failures = phase(&census, "entrypoints")["failures"]
        .as_array()
        .unwrap();
    assert_eq!(failures.len(), 1, "{census}");
    assert!(
        failures[0].as_str().unwrap().contains(&format!(
            "{NEW_WATCH_SERVICE}: unknown value from counted host call {GET_DEFAULT} was used"
        )),
        "{census}"
    );
}

/// MezzConfig 0.7.1's own watcher, started with no callback as JEI's initializer starts it. Its
/// thread polls, and only the creation is counted against the watch service.
#[test]
fn mezz_configs_watcher_starts_and_polls() {
    let Some(path) = std::env::var_os("DECAF_MEZZ_CONFIG_JAR") else {
        eprintln!("skipped: DECAF_MEZZ_CONFIG_JAR is unset");
        return;
    };
    let package = WATCHER.strip_suffix("FileWatcherThread.class").unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut watcher = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name.starts_with(package) && name.ends_with(".class") {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
            watcher.push((name, bytes));
        }
    }
    assert!(watcher.iter().any(|(name, _)| name == WATCHER));
    let work = work("watch-service-mezz");
    let mut rt = runtime(&work);
    let lib = work.0.join("mezz");
    for (name, bytes) in &watcher {
        let path = lib.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    // Use the launcher's logging implementation. A partial Log4j API on the parent
    // class path is deliberately refused during launch.
    let libs = std::env::var_os("DECAF_MIXIN_LIBS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scratch/libs"));
    let mut classpath = vec![rt.classes.clone()];
    for name in [
        "log4j-api-2.26.0.jar",
        "log4j-core-2.26.0.jar",
        "log4j-slf4j2-impl-2.26.0.jar",
        "slf4j-api-2.0.17.jar",
    ] {
        let jar = libs.join(name);
        assert!(
            jar.is_file(),
            "missing logging dependency {}",
            jar.display()
        );
        classpath.push(jar);
    }
    let cp = std::env::join_paths(classpath).unwrap();
    let binding =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt/logging/impl/Log4jBinding.java");
    javac(
        &["--release", "25", "-nowarn", "-cp", cp.to_str().unwrap()],
        &[binding],
        &rt.classes,
    );
    rt.classes = cp.into();
    let main = write(
        &work.0.join("n/Watch.java"),
        r#"package n;
import java.time.Duration;
import net.mezzdev.config.modshade.net.mezzdev.filewatcher.FileWatcher;
public class Watch {
    static FileWatcher watcher() throws Exception {
        return new FileWatcher("probe", Duration.ofMillis(5), Duration.ofMinutes(1));
    }
    public static void empty() throws Exception {
        watcher().start();
        Thread.sleep(50);
    }
}"#,
    );
    javac(
        &["--release", "25", "-cp", lib.to_str().unwrap()],
        &[main],
        &rt.fixture,
    );
    let mut files: Vec<_> = watcher
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect();
    files.push(("n/Watch.class", class(&rt.fixture, "n/Watch.class")));
    let path = work.0.join("watch.jar");
    fs::write(
        &path,
        jar(
            json!({"schemaVersion":1,"id":"watchprobe","version":"1","entrypoints":{"main":["n.Watch::empty"]}}),
            files,
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&path], "main", true);
    assert_eq!(
        phase(&census, "entrypoints")["failures"],
        json!([]),
        "{census}"
    );
    let counted = &census["counted_calls"];
    assert_eq!(counted[NEW_WATCH_SERVICE], 1, "{census}");
    for call in [GET_DEFAULT, WATCH_POLL, REGISTER] {
        assert!(counted.get(call).is_none(), "{call}: {census}");
    }
    // The thread never ends, and is still reported.
    assert!(
        counted
            .as_object()
            .unwrap()
            .keys()
            .any(|call| call.contains("mod thread outlived")),
        "{census}"
    );
}

/// B2: unadmitted constructors must mark their Java receiver via `Placeholders.markHandle` at
/// `install_constructor` (both boxed and lane paths), so `equals`, `hashCode`, `toString`,
/// `HashMap.put(key, val)`, `HashSet.add`, and `Placeholders.check` all refuse while storing the
/// placeholder as a `Map` value stays allowed.
#[test]
fn b2_unadmitted_constructor_placeholders_are_marked_and_refuse_java_observations() {
    let work = work("b2-ctor-placeholder");
    let rt = runtime(&work);
    // Register two unadmitted constructor routes: route 0 (boxed) and route 1 (scalar lane).
    let existing = fs::read_to_string(&rt.facts).unwrap();
    fs::write(
        &rt.facts,
        format!(
            "{existing}\n\
             C 0001 net/minecraft/world/level/block/entity/BlockEntityType java/lang/Object\n\
             C 0011 net/minecraft/sounds/SoundEvent java/lang/Object\n\
             M 0001 net/minecraft/world/level/block/entity/BlockEntityType <init> (Ljava/lang/Object;Ljava/util/Set;)V\n\
             M 0001 net/minecraft/sounds/SoundEvent <init> (Ljava/lang/Object;)V\n"
        ),
    )
    .unwrap();
    let bet_shim = write(
        &work
            .0
            .join("shims/net/minecraft/world/level/block/entity/BlockEntityType.java"),
        r#"package net.minecraft.world.level.block.entity;
import decaf.rt.Bridge;
import decaf.rt.Placeholders;
import java.util.Set;
public class BlockEntityType<T> {
    public BlockEntityType(Object factory, Set<?> blocks) {
        Bridge.call(0, this, new Object[] {factory, blocks});
    }
    public static boolean isMarkedPlaceholder(Object o) {
        return Placeholders.isPlaceholder(o);
    }
    public static void checkMarkedPlaceholder(Object o) {
        Placeholders.check(o, "probe");
    }
}"#,
    );
    let sound_shim = write(
        &work.0.join("shims/net/minecraft/sounds/SoundEvent.java"),
        r#"package net.minecraft.sounds;
import decaf.rt.Bridge;
public final class SoundEvent {
    public SoundEvent(Object id) {
        Bridge.invoke1(1, Bridge.linkReceiver(this), Bridge.linkHandle(id));
    }
}"#,
    );
    javac(
        &["--release", "25", "-cp", rt.classes.to_str().unwrap()],
        &[bet_shim, sound_shim],
        &rt.classes,
    );
    let probe = write(
        &work.0.join("n/B2Probe.java"),
        r#"package n;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.world.level.block.entity.BlockEntityType;
public class B2Probe {
    public static void markedAndMapValue() {
        BlockEntityType<?> boxed = new BlockEntityType<>(null, null);
        SoundEvent lane = new SoundEvent(null);
        if (!BlockEntityType.isMarkedPlaceholder(boxed)) {
            throw new AssertionError("B2: Placeholders.isPlaceholder false for boxed BlockEntityType");
        }
        if (!BlockEntityType.isMarkedPlaceholder(lane)) {
            throw new AssertionError("B2: Placeholders.isPlaceholder false for lane SoundEvent");
        }
        Map<Object, Object> m = new HashMap<>();
        m.put("boxed", boxed);
        m.put("lane", lane);
        if (m.size() != 2 || !m.containsKey("boxed") || !m.containsKey("lane")) {
            throw new AssertionError("B2: storing placeholder as map value failed");
        }
    }
    public static void boxedCheck() {
        BlockEntityType.checkMarkedPlaceholder(new BlockEntityType<>(null, null));
    }
    public static void boxedEquals() {
        BlockEntityType<?> t = new BlockEntityType<>(null, null);
        t.equals(t);
    }
    public static void boxedHashCode() {
        new BlockEntityType<>(null, null).hashCode();
    }
    public static void boxedToString() {
        new BlockEntityType<>(null, null).toString();
    }
    public static void boxedMapPutKey() {
        new HashMap<>().put(new BlockEntityType<>(null, null), 1);
    }
    public static void boxedMapGetKey() {
        new HashMap<>().get(new BlockEntityType<>(null, null));
    }
    public static void boxedSetAdd() {
        new HashSet<>().add(new BlockEntityType<>(null, null));
    }
    public static void laneEquals() {
        SoundEvent s = new SoundEvent(null);
        s.equals(s);
    }
    public static void laneHashCode() {
        new SoundEvent(null).hashCode();
    }
    public static void laneToString() {
        new SoundEvent(null).toString();
    }
    public static void laneMapPutKey() {
        new HashMap<>().put(new SoundEvent(null), 1);
    }
}"#,
    );
    javac(
        &["--release", "25", "-cp", rt.classes.to_str().unwrap()],
        &[probe],
        &rt.fixture,
    );
    let path = work.0.join("b2probe.jar");
    fs::write(
        &path,
        jar(
            json!({
                "schemaVersion": 1,
                "id": "b2probe",
                "version": "1",
                "entrypoints": {
                    "main": [
                        "n.B2Probe::markedAndMapValue",
                        "n.B2Probe::boxedCheck",
                        "n.B2Probe::boxedEquals",
                        "n.B2Probe::boxedHashCode",
                        "n.B2Probe::boxedToString",
                        "n.B2Probe::boxedMapPutKey",
                        "n.B2Probe::boxedMapGetKey",
                        "n.B2Probe::boxedSetAdd",
                        "n.B2Probe::laneEquals",
                        "n.B2Probe::laneHashCode",
                        "n.B2Probe::laneToString",
                        "n.B2Probe::laneMapPutKey"
                    ]
                }
            }),
            vec![("n/B2Probe.class", class(&rt.fixture, "n/B2Probe.class"))],
        ),
    )
    .unwrap();
    let census = launch(&rt, &[&path], "main", true);
    let results = census["entrypoint_results"].as_array().unwrap();
    assert_eq!(results.len(), 12, "{census}");
    // Entrypoint 0 (isPlaceholder == true and storing as Map value) must succeed.
    assert_eq!(results[0]["returned"], json!(true), "{census}");
    // Entrypoints 1..12 (every observation / Map key / Set add / Placeholders.check) must refuse.
    for (idx, row) in results.iter().enumerate().skip(1) {
        assert_eq!(
            row["returned"],
            json!(false),
            "B2: observation entrypoint #{idx} did NOT refuse: {census}"
        );
    }
    let failures = phase(&census, "entrypoints")["failures"]
        .as_array()
        .unwrap();
    assert_eq!(failures.len(), 11, "{census}");
    let bet_sig = "unknown value from counted host call net/minecraft/world/level/block/entity/BlockEntityType#<init>(Ljava/lang/Object;Ljava/util/Set;)V was used";
    let sound_sig = "unknown value from counted host call net/minecraft/sounds/SoundEvent#<init>(Ljava/lang/Object;)V was used";
    for f in &failures[0..7] {
        assert!(
            f.as_str().unwrap().contains(bet_sig),
            "B2 boxed refusal mismatch: {f}"
        );
    }
    for f in &failures[7..11] {
        assert!(
            f.as_str().unwrap().contains(sound_sig),
            "B2 lane refusal mismatch: {f}"
        );
    }
}

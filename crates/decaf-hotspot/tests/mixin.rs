//! H7 (docs/hotspot/mixin.md): the real SpongePowered Mixin weaves mod classes on HotSpot.
//!
//! Every fixture compiles against the real sponge-mixin jar, whose `@Mixin` has CLASS
//! retention (the interpreter's stubs in `horizon-native-java` use RUNTIME, which real
//! Mixin rejects as "missing an @Mixin annotation"). The Mixin runtime is never committed:
//! `scripts/fetch_mixin.sh` downloads it, pinned by SHA-256, into `scratch/libs` next to the
//! game libraries (Gson comes from there too). `DECAF_MIXIN_LIBS` names another directory.
//! Without those jars these tests say so and pass; set `DECAF_REQUIRE_MIXIN=1` to fail
//! instead. `tests/fabric_entrypoints.rs` covers the same loader without Mixin (H5a).
use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

#[path = "support/mixin_libs.rs"]
mod mixin_libs;
use mixin_libs::mixin_libs;

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn work(name: &str) -> Work {
    let dir = std::env::temp_dir().join(format!("decaf-h7-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    Work(dir)
}

fn class_path(entries: &[&Path]) -> String {
    std::env::join_paths(entries)
        .unwrap()
        .into_string()
        .unwrap()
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

fn javac(flags: &[&str], sources: &[PathBuf], out: &Path) {
    let compiled = Command::new("javac")
        .args(["--release", "25"])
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

/// The decaf runtime with the weaver (`decaf.rt.mixin.impl`), and the parent class path a
/// launch uses: the runtime classes plus the Mixin jars and Gson.
struct Runtime {
    classes: PathBuf,
    libs: Vec<PathBuf>,
    /// Fixture classes compiled against the real Mixin annotations.
    fixture: PathBuf,
    facts: PathBuf,
    tmp: PathBuf,
    work: PathBuf,
}

fn collect_class_files(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_class_files(root, &path, out);
        } else {
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            out.push((rel, fs::read(&path).unwrap()));
        }
    }
}

impl Runtime {
    fn new(work: &Work) -> Option<Self> {
        let libs = mixin_libs()?;
        let classes = work.0.join("rt");
        let fixture = work.0.join("fixture");
        let tmp = work.0.join("tmp");
        for dir in [&classes, &fixture, &tmp] {
            fs::create_dir(dir).unwrap();
        }
        static COMPILED_RT: std::sync::OnceLock<Vec<(PathBuf, Vec<u8>)>> =
            std::sync::OnceLock::new();
        let cached = COMPILED_RT.get_or_init(|| {
            let staging = self::work("rt-cache");
            let out_dir = staging.0.join("rt");
            fs::create_dir(&out_dir).unwrap();
            let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt");
            // The game's logging binding (decaf.rt.logging.impl) compiles against the logging jars
            // fetch_logging.sh puts next to Mixin, as scripts/build.sh compiles it. Without them a
            // test that serves the logging APIs to its mods fails in GameLogging, not on NOP answers.
            let parent = parent_library_jars(&libs);
            let logging = ["log4j-core-", "log4j-slf4j2-impl-"].iter().all(|prefix| {
                parent.iter().any(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(prefix))
                })
            });
            let dirs = ["", "sandbox", "fabric", "mixin", "mixin/impl", "logging"];
            let sources: Vec<PathBuf> = dirs
                .into_iter()
                .chain(logging.then_some("logging/impl"))
                .flat_map(|dir| fs::read_dir(rt.join(dir)).unwrap())
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "java"))
                .collect();
            let compile_cp = if logging { &parent } else { &libs };
            let libs_cp = class_path(&compile_cp.iter().map(PathBuf::as_path).collect::<Vec<_>>());
            javac(&["-cp", &libs_cp], &sources, &out_dir);
            let mut files = Vec::new();
            collect_class_files(&out_dir, &out_dir, &mut files);
            files
        });
        for (rel, bytes) in cached {
            let dest = classes.join(rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&dest, bytes).unwrap();
        }
        let facts = work.0.join("facts.txt");
        fs::write(&facts, "").unwrap();
        Some(Runtime {
            classes,
            libs,
            fixture,
            facts,
            tmp,
            work: work.0.clone(),
        })
    }

    /// Compile fixture sources (`path`, text) against sponge-mixin into `fixture`.
    fn compile(&self, sources: &[(&str, &str)]) {
        self.compile_with(sources, &[]);
    }

    /// [`Runtime::compile`] against the game libraries `extra` too.
    fn compile_with(&self, sources: &[(&str, &str)], extra: &[PathBuf]) {
        let files: Vec<PathBuf> = sources
            .iter()
            .map(|(path, text)| write(&self.work.join("src").join(path), text))
            .collect();
        let mut cp: Vec<&Path> = self.libs.iter().map(PathBuf::as_path).collect();
        cp.extend(extra.iter().map(PathBuf::as_path));
        cp.push(&self.fixture);
        let cp = class_path(&cp);
        javac(&["-cp", &cp], &files, &self.fixture);
    }

    fn class(&self, name: &str) -> (String, Vec<u8>) {
        let entry = format!("{name}.class");
        let bytes = fs::read(self.fixture.join(&entry)).unwrap();
        (entry, bytes)
    }

    /// A jar of fixture classes plus extra resources (config documents, nested jars).
    fn jar(
        &self,
        file: &str,
        metadata: Value,
        classes: &[&str],
        extra: Vec<(&str, Vec<u8>)>,
    ) -> PathBuf {
        let owned: Vec<(String, Vec<u8>)> = classes.iter().map(|c| self.class(c)).collect();
        let mut files: Vec<(&str, Vec<u8>)> = owned
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.clone()))
            .collect();
        files.extend(extra);
        let path = self.work.join(file);
        fs::write(&path, jar(metadata, files)).unwrap();
        path
    }

    /// One `decaf-hotspot run` report. `with_mixin: false` drops the Mixin jars from the
    /// parent class path, which is the H5a launch. `opts` go to the JVM. The launch runs in
    /// `<work>/cwd`, never the checkout: before the adversarial round, Mixin's exporter
    /// deleted `.mixin.out/class` under whatever directory the JVM started in.
    fn launch(&self, jars: &[&Path], stage: &str, with_mixin: bool, opts: &str) -> Value {
        let cwd = self.work.join("cwd");
        fs::create_dir_all(&cwd).unwrap();
        self.launch_in(&cwd, jars, stage, with_mixin, opts)
    }

    /// [`Runtime::launch`] with the JVM's working directory set to `cwd`.
    fn launch_in(
        &self,
        cwd: &Path,
        jars: &[&Path],
        stage: &str,
        with_mixin: bool,
        opts: &str,
    ) -> Value {
        let mut parent = vec![self.classes.as_path()];
        if with_mixin {
            parent.extend(self.libs.iter().map(PathBuf::as_path));
        } else {
            parent.extend(
                self.libs
                    .iter()
                    .filter(|p| p.to_string_lossy().contains("gson-"))
                    .map(PathBuf::as_path),
            );
        }
        self.run(cwd, jars, stage, &parent, opts)
    }

    /// H7 adversarial round 2: [`Runtime::launch_in`] with Mixin and the game libraries
    /// `extra` on the parent class path, as the real launcher serves them.
    fn launch_with(
        &self,
        cwd: &Path,
        jars: &[&Path],
        stage: &str,
        extra: &[PathBuf],
        opts: &str,
    ) -> Value {
        let mut parent = vec![self.classes.as_path()];
        parent.extend(self.libs.iter().map(PathBuf::as_path));
        parent.extend(extra.iter().map(PathBuf::as_path));
        self.run(cwd, jars, stage, &parent, opts)
    }

    fn run(&self, cwd: &Path, jars: &[&Path], stage: &str, parent: &[&Path], opts: &str) -> Value {
        self.run_output(cwd, jars, stage, parent, opts, &[]).0
    }

    /// [`Runtime::launch_with`], with the process's stdout and stderr as well as its report.
    fn launch_output(
        &self,
        cwd: &Path,
        jars: &[&Path],
        stage: &str,
        extra: &[PathBuf],
    ) -> (Value, String, String) {
        let mut parent = vec![self.classes.as_path()];
        parent.extend(self.libs.iter().map(PathBuf::as_path));
        parent.extend(extra.iter().map(PathBuf::as_path));
        self.run_output(cwd, jars, stage, &parent, "", &[])
    }

    fn run_output(
        &self,
        cwd: &Path,
        jars: &[&Path],
        stage: &str,
        parent: &[&Path],
        opts: &str,
        args: &[&str],
    ) -> (Value, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
            .current_dir(cwd)
            .env("TMPDIR", &self.tmp)
            .env("DECAF_JVM_OPTS", opts)
            .args(["run", "--kind", stage, "--cp"])
            .arg(class_path(parent))
            .arg("--facts")
            .arg(&self.facts)
            .env("DECAF_SPIKE_FACTS", "1")
            .args(args)
            .args(jars)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let report = serde_json::from_slice::<Value>(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)));
        (
            report,
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

/// `report` ran every entrypoint, counted nothing and refused nothing.
fn assert_clean(report: &Value) {
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(report["failed"], json!([]), "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    assert_eq!(report["mixin"]["failed_transformations"], 0, "{report}");
}

/// A mod class every injector of the brief targets. `Check` asserts each woven answer.
const TARGET: &str = r#"package demo;
public class Target {
    public static final java.util.List<String> LOG = new java.util.ArrayList<>();
    private int secret = 7;
    public static int count() { return 5; }
    public void work() { LOG.add("work"); }
    public int value(int x) { return helper(x); }
    static int helper(int x) { return x; }
    public String greet() { return name(); }
    String name() { return "plain"; }
    public int legacy() { return 1; }
    private int hidden(int a) { return a * 3; }
}"#;

const INJECT: &str = r#"package own.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.*;
@Mixin(demo.Target.class)
public class InjectMixin {
    @Inject(method = "work", at = @At("HEAD"))
    private void head(CallbackInfo ci) { demo.Target.LOG.add("head"); }
    @Inject(method = "work", at = @At("RETURN"))
    private void tail(CallbackInfo ci) { demo.Target.LOG.add("return"); }
    // Cancellable HEAD on a value-returning method: the interpreter's weaver rejects this
    // shape (MixinSkipReason::Cancellable); real Mixin applies it.
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#;

const REDIRECT: &str = r#"package own.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
@Mixin(demo.Target.class)
public class RedirectMixin {
    @Redirect(method = "greet", at = @At(value = "INVOKE", target = "Ldemo/Target;name()Ljava/lang/String;"))
    private String name(demo.Target self) { return "redirected"; }
    @ModifyArg(method = "value", at = @At(value = "INVOKE", target = "Ldemo/Target;helper(I)I"), index = 0)
    private int add(int x) { return x + 100; }
}"#;

const OVERWRITE: &str = r#"package own.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Overwrite;
@Mixin(demo.Target.class)
public abstract class OverwriteMixin {
    /** @author decaf @reason H7 fixture */
    @Overwrite
    public int legacy() { return 2; }
}"#;

const ACCESS: &str = r#"package own.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.*;
@Mixin(demo.Target.class)
public interface TargetAccess {
    @Accessor("secret") int getSecret();
    @Accessor("secret") void setSecret(int value);
    @Invoker("hidden") int callHidden(int a);
}"#;

const CHECK: &str = r#"package own;
import demo.Target;
import own.mixin.TargetAccess;
public class Check {
    static void expect(Object actual, Object expected, String what) {
        if (!expected.equals(actual)) throw new AssertionError(what + ": " + actual + " != " + expected);
    }
    public static void woven() {
        Target t = new Target();
        t.work();
        expect(Target.LOG, java.util.List.of("head", "work", "return"), "@Inject HEAD/RETURN");
        expect(Target.count(), 42, "cancellable @Inject");
        expect(t.greet(), "redirected", "@Redirect");
        expect(t.value(1), 101, "@ModifyArg");
        expect(t.legacy(), 2, "@Overwrite");
        TargetAccess access = (TargetAccess) (Object) t;
        expect(access.getSecret(), 7, "@Accessor get");
        access.setSecret(9);
        expect(access.getSecret(), 9, "@Accessor set");
        expect(access.callHidden(2), 6, "@Invoker");
    }
}"#;

fn own_jar(rt: &Runtime) -> PathBuf {
    rt.compile(&[
        ("demo/Target.java", TARGET),
        ("own/mixin/InjectMixin.java", INJECT),
        ("own/mixin/RedirectMixin.java", REDIRECT),
        ("own/mixin/OverwriteMixin.java", OVERWRITE),
        ("own/mixin/TargetAccess.java", ACCESS),
        ("own/Check.java", CHECK),
    ]);
    rt.jar(
        "own.jar",
        json!({"schemaVersion":1,"id":"own","version":"1","mixins":["own.mixins.json"],
               "entrypoints":{"woven":["own.Check::woven"]}}),
        &[
            "demo/Target",
            "own/Check",
            "own/mixin/InjectMixin",
            "own/mixin/RedirectMixin",
            "own/mixin/OverwriteMixin",
            "own/mixin/TargetAccess",
        ],
        vec![(
            "own.mixins.json",
            br#"{"required":true,"package":"own.mixin","compatibilityLevel":"JAVA_21",
                "mixins":["InjectMixin","RedirectMixin","OverwriteMixin","TargetAccess"],
                "injectors":{"defaultRequire":1}}"#
                .to_vec(),
        )],
    )
}

/// `@Inject` HEAD and RETURN, a cancellable `@Inject`, `@Redirect`, `@ModifyArg`,
/// `@Overwrite`, `@Accessor` and `@Invoker` on a class of the mod's own jar.
#[test]
fn own_jar_injectors_weave_on_hotspot() {
    let work = work("own");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let own = own_jar(&rt);
    let report = rt.launch(&[&own], "woven", true, "");
    assert_clean(&report);
    let mixin = &report["mixin"];
    assert!(
        mixin["weaver"]
            .as_str()
            .unwrap()
            .starts_with("sponge-mixin 0.8.7"),
        "{mixin}"
    );
    // The mod's config and the host's MixinExtras config, as on Fabric.
    assert_eq!(mixin["configs"], 2, "{mixin}");
    assert_eq!(mixin["left_to_h5a"], 0, "{mixin}");
    assert_eq!(mixin["unwoven_targets"], json!([]), "{mixin}");
    assert!(mixin["woven_classes"].as_u64().unwrap() >= 1, "{mixin}");
}

/// Weave first, then H6's rewrite, and the rewrite cache keys a woven class by its woven
/// bytes. The same jar, facts and cache directory without Mixin must load the original
/// class, never the woven rewrite a jar-only key would find; with Mixin again, the cached
/// woven rewrite answers.
#[test]
fn rewrite_cache_key_includes_the_weave() {
    let work = work("cache");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Target.java",
            "package demo; public class Target { public static int count() { return 5; } }",
        ),
        (
            "cache/mixin/CountMixin.java",
            r#"package cache.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.Target.class)
public class CountMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
        (
            "cache/Check.java",
            r#"package cache;
public class Check {
    public static void woven() { if (demo.Target.count() != 42) throw new AssertionError("unwoven"); }
    public static void plain() { if (demo.Target.count() != 5) throw new AssertionError("woven bytes without Mixin"); }
}"#,
        ),
    ]);
    // The only weave is a cancellable HEAD injection, which H5a counts (it does not
    // refuse the load), so the launch without Mixin runs the original class.
    let jar = rt.jar(
        "cache.jar",
        json!({"schemaVersion":1,"id":"cache","version":"1","mixins":["cache.mixins.json"],
               "entrypoints":{"woven":["cache.Check::woven"],"plain":["cache.Check::plain"]}}),
        &["demo/Target", "cache/Check", "cache/mixin/CountMixin"],
        vec![(
            "cache.mixins.json",
            br#"{"package":"cache.mixin","mixins":["CountMixin"]}"#.to_vec(),
        )],
    );
    let cache = work.0.join("rewrite-cache");
    let opts = format!("-Ddecaf.rewrite.cache={}", cache.display());
    assert_clean(&rt.launch(&[&jar], "woven", true, &opts));
    assert!(
        fs::read_dir(&cache).unwrap().next().is_some(),
        "nothing cached"
    );
    let plain = rt.launch(&[&jar], "plain", false, &opts);
    assert_eq!(plain["failed"], json!([]), "{plain}");
    assert!(plain["mixin"].is_null(), "{plain}");
    assert_clean(&rt.launch(&[&jar], "woven", true, &opts));
}

/// Real pack: Fabric Loader 0.20.1 runs a stage's entrypoints in mod-id order (its
/// `ModResolver` sorts the selected mods by id), not dependency-first: `alpha`, which depends on
/// `zeta`, runs first. `RealpackOracle resolve` prints that order for the real pack (WorldEdit
/// after Fabric API's modules, then WorldEdit CUI). Before this, Decaf ran `zeta` first.
#[test]
fn entrypoints_run_in_mod_id_order() {
    let work = work("order");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Z.java",
            r#"package demo; public class Z {
    public static String order = "";
    public static void run() { order += "z"; if (order.length() == 2) throw new AssertionError("OBSERVED " + order); }
}"#,
        ),
        (
            "demo/A.java",
            r#"package demo; public class A {
    public static void run() { Z.order += "a"; if (Z.order.length() == 2) throw new AssertionError("OBSERVED " + Z.order); }
}"#,
        ),
    ]);
    let zeta = rt.jar(
        "zeta.jar",
        json!({"schemaVersion":1,"id":"zeta","version":"1","entrypoints":{"main":["demo.Z::run"]}}),
        &["demo/Z"],
        vec![],
    );
    let alpha = rt.jar(
        "alpha.jar",
        json!({"schemaVersion":1,"id":"alpha","version":"1","depends":{"zeta":"*"},
            "entrypoints":{"main":["demo.A::run"]}}),
        &["demo/A"],
        vec![],
    );
    let report = rt.launch(&[&zeta, &alpha], "main", false, "");
    assert_eq!(observed(&report), "az", "{report}");
}

/// A mixin in one mod targets a class of another (#714). The interpreter weaves nothing
/// there (since r20 it counts the target, `docs/hotspot/mixin.md`); HotSpot weaves it,
/// sibling jar or nested.
#[test]
fn cross_mod_target_weaves_on_hotspot() {
    let work = work("cross");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Target.java",
            "package demo; public class Target { public static int count() { return 5; } }",
        ),
        (
            "ext/mixin/TargetMixin.java",
            r#"package ext.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.Target.class)
public class TargetMixin {
    @Inject(method = "count()I", at = @At("RETURN"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(cir.getReturnValue() + 37); }
}"#,
        ),
        (
            "ext/Cross.java",
            r#"package ext;
public class Cross { public static void run() {
    int seen = demo.Target.count();
    if (seen != 42) throw new AssertionError("cross-mod mixin not applied: " + seen);
} }"#,
        ),
    ]);
    let target = rt.jar(
        "target.jar",
        json!({"schemaVersion":1,"id":"target","version":"1"}),
        &["demo/Target"],
        vec![],
    );
    let config = (
        "ext.mixins.json",
        br#"{"required":true,"package":"ext.mixin","mixins":["TargetMixin"]}"#.to_vec(),
    );
    let ext_metadata = json!({"schemaVersion":1,"id":"external","version":"1","mixins":["ext.mixins.json"],
        "depends":{"target":"*"},"entrypoints":{"main":["ext.Cross::run"]}});
    let sibling = rt.jar(
        "external.jar",
        ext_metadata,
        &["ext/Cross", "ext/mixin/TargetMixin"],
        vec![config.clone()],
    );
    let report = rt.launch(&[&sibling, &target], "main", true, "");
    assert_clean(&report);

    let nested = rt.jar(
        "external-nested.jar",
        json!({"schemaVersion":1,"id":"external","version":"1","mixins":["ext.mixins.json"],
            "jars":[{"file":"META-INF/jars/target.jar"}],"entrypoints":{"main":["ext.Cross::run"]}}),
        &["ext/Cross", "ext/mixin/TargetMixin"],
        vec![config, ("META-INF/jars/target.jar", fs::read(&target).unwrap())],
    );
    assert_clean(&rt.launch(&[&nested], "main", true, ""));
}

/// Loader 0.20.1's PluginHandle catches Throwable at plugin construction,
/// logs it, and keeps the config with a null plugin. Exercise the native
/// linkage failure path without trying to load a native library.
#[test]
fn client_plugin_linkage_error_keeps_the_config() {
    let work = work("plugin-linkage");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let failing = plugin("", "return false;").replace(
        "public void onLoad",
        r#"static { fail(); }
    static void fail() { throw new UnsatisfiedLinkError("native unavailable"); }
    public void onLoad"#,
    );
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &failing),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    let jar = rt.jar(
        "linkage.jar",
        json!({"schemaVersion":1,"id":"linkage","version":"1","mixins":["linkage.json"],
               "entrypoints":{"client":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Observe", "demo/Plug", "demo/mixin/OnlyMixin"],
        vec![(
            "linkage.json",
            br#"{"required":true,"package":"demo.mixin","plugin":"demo.Plug","client":["OnlyMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "fabric-client", true, "");
    assert_eq!(observed(&report), "count=42", "{report}");
    let log = report["mixin"]["log"].to_string();
    assert!(
        log.contains("Error loading companion plugin class")
            && log.contains("UnsatisfiedLinkError"),
        "{log}"
    );
}

/// A config plugin (the Whiteout shape the interpreter counts, see
/// `mixin_config_plugin_state_counts_the_second_java_initialization`): its `onLoad` sets
/// a static the entrypoint reads, and `shouldApplyMixin` vetoes one of two mixins. Real
/// Mixin runs the plugin once, in the JVM, before the first mod class loads.
#[test]
fn config_plugin_runs_once_in_the_jvm() {
    let work = work("plugin");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Worker.java",
            "package demo; public class Worker { public static int value() { return 1; } public static int other() { return 1; } }",
        ),
        (
            "demo/Main.java",
            r#"package demo;
public class Main {
    public static String CONFIG, APPLIED;
    public static void run() {
        if (!"loaded demo.mixin".equals(CONFIG)) throw new AssertionError("plugin onLoad: " + CONFIG);
        if (Worker.value() != 2) throw new AssertionError("kept mixin not applied");
        if (!"demo.mixin.KeepMixin".equals(APPLIED)) throw new AssertionError("plugin preApply: " + APPLIED);
        if (Worker.other() != 1) throw new AssertionError("vetoed mixin applied");
    }
}"#,
        ),
        (
            "demo/InitPlugin.java",
            r#"package demo;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class InitPlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) { Main.CONFIG = "loaded " + mixinPackage; }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return !mixin.endsWith("VetoMixin"); }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {
        Main.APPLIED = i.getClassName();
    }
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
        ),
        (
            "demo/mixin/KeepMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
@Mixin(demo.Worker.class)
public class KeepMixin { /** @author d @reason t */ @Overwrite public static int value() { return 2; } }"#,
        ),
        (
            "demo/mixin/VetoMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
@Mixin(demo.Worker.class)
public class VetoMixin { /** @author d @reason t */ @Overwrite public static int other() { throw new AssertionError("vetoed"); } }"#,
        ),
    ]);
    let plugin = rt.jar(
        "plugin.jar",
        json!({"schemaVersion":1,"id":"plugdemo","version":"1","mixins":["init.mixins.json"],
               "entrypoints":{"main":["demo.Main::run"]}}),
        &[
            "demo/Main",
            "demo/Worker",
            "demo/InitPlugin",
            "demo/mixin/KeepMixin",
            "demo/mixin/VetoMixin",
        ],
        vec![(
            "init.mixins.json",
            br#"{"required":true,"package":"demo.mixin","plugin":"demo.InitPlugin","mixins":["KeepMixin","VetoMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&plugin], "main", true, "");
    // H5a counts `demo/Main#<load>()V` here: the interpreter's plugin state and the JVM's
    // are two copies. With the real Mixin there is one.
    assert_clean(&report);
}

/// Fileio round 11 (docs/hotspot/sandbox.md, "Config plugins and the file model"): the JDK file
/// I/O four real-pack mods' config plugins do at config selection, in one `onLoad`. kiwi and
/// Snow! Real Magic list a folder that is not there (JDK 25: `null`, round 10 counted it and
/// the placeholder refused); Packet Fixer creates its properties file, loads it through a
/// `Files.newInputStream` it never closes and saves through `Files.newOutputStream` (round 10
/// counted the write-open under the open reader). `createNewFile` answers `true`, as it does on
/// Fabric, where the plugin runs once: the interpreter's own run of the plugin while checking
/// entrypoints no longer leaves its file behind for the JVM's run.
#[test]
fn config_plugin_file_io_matches_one_fabric_run() {
    let work = work("plugin-files");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let on_load = r#"try {
        java.io.File[] packs = new java.io.File("r11packs").listFiles(f -> f.isDirectory() || f.getName().endsWith(".zip"));
        java.io.File dir = new java.io.File("config/r11demo");
        if (!dir.exists()) dir.mkdirs();
        java.io.File f = new java.io.File(dir, "pf.properties");
        boolean created = f.createNewFile();
        Properties props = new Properties();
        props.load(java.nio.file.Files.newInputStream(f.toPath()));
        try (java.io.OutputStream out = java.nio.file.Files.newOutputStream(f.toPath())) {
            out.write("k=v".getBytes(java.nio.charset.StandardCharsets.UTF_8));
        }
        Main.CONFIG = "packs=" + (packs == null ? "null" : "" + packs.length) + " created=" + created
            + " props=" + props.size() + " read=" + java.nio.file.Files.readString(f.toPath());
    } catch (java.io.IOException e) { throw new java.io.UncheckedIOException(e); }"#;
    rt.compile(&[
        (
            "demo/Worker.java",
            "package demo; public class Worker { public static int value() { return 1; } }",
        ),
        (
            "demo/Main.java",
            r#"package demo;
public class Main {
    public static String CONFIG;
    public static void run() { throw new AssertionError("OBSERVED " + CONFIG); }
}"#,
        ),
        ("demo/Plug.java", &plugin(on_load, "return true;")),
        (
            "demo/mixin/KeepMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
@Mixin(demo.Worker.class)
public class KeepMixin { /** @author d @reason t */ @Overwrite public static int value() { return 2; } }"#,
        ),
    ]);
    let jar = rt.jar(
        "plugin-files.jar",
        json!({"schemaVersion":1,"id":"plugfiles","version":"1","mixins":["files.mixins.json"],
               "entrypoints":{"main":["demo.Main::run"]}}),
        &["demo/Main", "demo/Worker", "demo/Plug", "demo/mixin/KeepMixin"],
        vec![(
            "files.mixins.json",
            br#"{"required":true,"package":"demo.mixin","plugin":"demo.Plug","mixins":["KeepMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    assert_eq!(
        observed(&report),
        "packs=null created=true props=0 read=k=v",
        "{report}"
    );
    let calls = report["unknown_host_calls"].to_string();
    for call in [
        "java/io/File#listFiles",
        "java/nio/file/Files#newOutputStream",
        "java/io/File#createNewFile",
    ] {
        assert!(!calls.contains(call), "{call}: {report}");
    }
}

/// The parent Netty jar is the same one as the configured launch. Use fresh
/// VMs so the undeclared control never inherits a previous platform probe.
#[cfg(target_os = "linux")]
#[test]
fn declared_launch_answers_netty_and_the_heap_limit_exactly() {
    let work = work("declared-tmpdir");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let libs = parent_library_jars(&rt.libs);
    if !libs
        .iter()
        .any(|p| p.ends_with("netty-common-4.2.16.Final.jar"))
    {
        assert!(
            std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(),
            "missing pinned netty-common"
        );
        return;
    }
    rt.compile_with(
        &[(
            "demo/Main.java",
            r#"package demo;
import io.netty.util.internal.PlatformDependent;
import java.nio.file.*;
public class Main {
    public static void run() throws Exception {
        Path p = Path.of("config/probe.txt");
        Files.writeString(p, "known");
        boolean windows = PlatformDependent.isWindows();
        boolean j9 = PlatformDependent.isJ9Jvm();
        java.util.Queue<Object> queue = PlatformDependent.newMpscQueue();
        String seen = "windows=" + windows + " j9=" + j9;
        if (!"known".equals(Files.readString(p))) throw new AssertionError("config");
        // A counted factory answers a stand-in queue, which refuses here.
        queue.offer("first");
        queue.offer("second");
        seen += " queue=" + queue.poll() + "," + queue.poll() + "," + queue.poll();
        throw new AssertionError("OBSERVED " + seen);
    }
    public static void heap() {
        throw new AssertionError("OBSERVED heap=" + Runtime.getRuntime().maxMemory());
    }
    public static void freeHeap() {
        Runtime.getRuntime().maxMemory();
        Runtime.getRuntime().freeMemory();
        Runtime.getRuntime().totalMemory();
    }
    // A protected property Netty's own classes read, though not the one its answer names.
    public static void vmname() {
        try { System.setProperty("java.vm.name", "Eclipse OpenJ9"); } catch (Error refused) {}
        PlatformDependent.isJ9Jvm();
    }
    // The declared launch's own thread is the only one whose answers are exact.
    public static void worker() {
        java.util.concurrent.CompletableFuture.runAsync(() -> PlatformDependent.isWindows()).join();
    }
    // A counted String can refuse immediately. Continue to the site whose
    // file effect we are testing. The bridge preserves the earlier refusal.
    public static void changed() {
        try { System.setProperty("io.netty.tmpdir", "config"); } catch (Error refused) {}
        PlatformDependent.isWindows();
    }
    public static void jdk() {
        try { System.setProperty("java.io.tmpdir", "config"); } catch (Error refused) {}
        PlatformDependent.newMpscQueue();
    }
    public static void alias() {
        try { System.getProperties().put("io.netty.any", "test"); } catch (Error refused) {}
        PlatformDependent.isWindows();
    }
    public static void reset() {
        System.setProperties(null);
        PlatformDependent.isJ9Jvm();
    }
    public static void overload() {
        PlatformDependent.newMpscQueue(4096);
    }
}"#,
        )],
        &libs,
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(libs.iter().map(PathBuf::as_path));
    // An inherited TMPDIR Decaf can use for its own files, so the undeclared launch runs.
    let inherited_tmp = work.0.join("inherited-tmp");
    std::fs::create_dir_all(&inherited_tmp).unwrap();
    let launch = |method: &str, tmp: Option<&str>, opts: &str, inherited: bool| {
        let jar = rt.jar(
            "temp.jar",
            json!({"schemaVersion":1,"id":"temp","version":"1",
            "entrypoints":{"main":[format!("demo.Main::{method}")]}}),
            &["demo/Main"],
            vec![],
        );
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
        cmd.current_dir(&work.0)
            .env_remove("TMPDIR")
            .env("DECAF_JVM_OPTS", opts)
            .env("DECAF_SPIKE_FACTS", "1")
            .args(["run", "--kind", "fabric", "--cp"])
            .arg(class_path(&parent))
            .arg("--facts")
            .arg(&rt.facts);
        match tmp {
            // w1220 P5: the declared launch is the default; the undeclared control asks for
            // the old launch by name.
            Some("undeclared") => {
                cmd.arg("--fabric-undeclared");
            }
            // The default launch, with the first-mark ladder.
            Some("ladder") => {
                cmd.arg("--fabric-epoch-ladder");
            }
            Some(tmp) => {
                cmd.args(["--fabric-tmpdir", tmp]);
            }
            None => {}
        }
        if inherited {
            cmd.env("TMPDIR", &inherited_tmp);
        }
        let out = cmd.arg(jar).output().unwrap();
        let report: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        assert_eq!(out.status.success(), report["status"] == "ok", "{report}");
        report
    };
    let tmp = Some("/tmp");
    for opts in [
        "-Dos.name=Other",
        "-Dio.netty.tmpdir=config",
        "-Dio.netty.native.workdir=config",
        "-Djava.io.tmpdir=/tmp/../tmp",
    ] {
        let report = launch("run", tmp, opts, false);
        assert_eq!(
            report["status"], "error",
            "unverified property {opts}: {report}"
        );
        assert!(
            report["error"]
                .as_str()
                .unwrap()
                .contains("--fabric-tmpdir"),
            "{report}"
        );
        assert!(report.get("entrypoints").is_none());
    }
    for bad in [
        "tmp",
        "/TMP",
        "/tmp/../tmp",
        "/horizon/game/config",
        "/horizon",
        "/",
    ] {
        assert_eq!(launch("run", Some(bad), "", false)["status"], "error");
    }
    assert_eq!(launch("run", tmp, "", true)["status"], "error");
    // M1: the three calls run the real Netty, so nothing counts and the queue works. The JVM is
    // the declared one, so these are real Fabric's answers.
    let good = launch("run", tmp, "", false);
    let netty = "windows=false j9=false queue=first,second,null";
    assert_eq!(observed(&good), netty, "{good}");
    assert_eq!(
        good["fabric_boot"]["after_entrypoints"]["root_unknown"], false,
        "{good}"
    );
    assert_eq!(good["unknown_host_call_count"], 0, "{good}");
    // `Runtime.maxMemory()` is the recorded input; the heap's current use stays counted.
    let heap = launch("heap", tmp, "-Xmx300m", false);
    assert_eq!(
        observed(&heap),
        format!(
            "heap={}",
            heap["fabric_declared_launch"]["inputs"]["runtime:maxMemory"]
                .as_str()
                .unwrap()
        ),
        "{heap}"
    );
    assert_eq!(heap["unknown_host_call_count"], 0, "{heap}");
    let free = launch("freeHeap", tmp, "", false);
    let calls = free["unknown_host_calls"].to_string();
    assert!(calls.contains("Runtime#freeMemory()J"), "{free}");
    assert!(calls.contains("Runtime#totalMemory()J"), "{free}");
    assert!(!calls.contains("Runtime#maxMemory()J"), "{free}");
    let undeclared = launch("heap", Some("undeclared"), "", false);
    assert!(
        undeclared["unknown_host_calls"]
            .to_string()
            .contains("Runtime#maxMemory()J"),
        "{undeclared}"
    );
    let stock = launch("run", Some("undeclared"), "", false);
    assert!(stock.get("fabric_tmpdir").is_none());
    assert_eq!(
        stock["fabric_declared_launch"],
        json!({"declared": false, "reason": "--fabric-undeclared"}),
        "{stock}"
    );
    assert_eq!(
        stock["fabric_boot"]["after_entrypoints"]["root_unknown"], true,
        "{stock}"
    );
    // w1220 P5 stage 1.1: with no flag the configured launch is declared, records its inputs
    // and opens with the root known.
    let default = launch("run", Some("ladder"), "", false);
    assert_eq!(observed(&default), netty, "{default}");
    assert_eq!(
        default["fabric_boot"]["after_open"]["root_unknown"], false,
        "{default}"
    );
    // Nothing marked the root: the ladder is there and names no transition.
    let ladder = &default["fabric_epoch_ladder"];
    assert!(ladder.is_object(), "{default}");
    assert_eq!(ladder["first_transition"], Value::Null, "{default}");
    assert_eq!(ladder["transitions"], json!([]), "{default}");
    let declared = &default["fabric_declared_launch"];
    assert_eq!(declared["declared"], true, "{default}");
    assert_eq!(
        declared["inputs"]["property:java.io.tmpdir"], "/tmp",
        "{default}"
    );
    assert_eq!(declared["inputs"]["env:TMPDIR"], Value::Null, "{default}");
    assert!(
        declared["inputs"]["runtime:maxMemory"]
            .as_str()
            .is_some_and(|bytes| bytes.parse::<u64>().is_ok_and(|b| b > 0)),
        "{default}"
    );
    assert!(
        declared["jvm_options"].as_array().unwrap().iter().any(|o| o
            .as_str()
            .is_some_and(|o| o.starts_with("-XX:ActiveProcessorCount="))),
        "{default}"
    );
    // A launch that inherits TMPDIR cannot be declared and says so.
    let inherited = launch("run", None, "", true);
    assert_eq!(
        inherited["fabric_declared_launch"],
        json!({"declared": false, "reason": "TMPDIR is set"}),
        "{inherited}"
    );
    // w1220 P5 review (P2-2): both undeclared paths mark the root from Netty's platform probe.
    // This pack's probes run in its entrypoint, so both open with the root known and end with
    // it unknown, the probe as the cause (the 198's undeclared launch is measured instead).
    for (name, report) in [("--fabric-undeclared", &stock), ("TMPDIR", &inherited)] {
        let boot = &report["fabric_boot"];
        assert_eq!(
            boot["after_open"]["root_unknown"], false,
            "{name}: {report}"
        );
        let end = &boot["after_entrypoints"];
        assert_eq!(end["root_unknown"], true, "{name}: {report}");
        assert!(
            end["cause"]["member"]
                .as_str()
                .is_some_and(|m| m.contains("PlatformDependent#")),
            "{name}: {report}"
        );
    }

    let worker = launch("worker", tmp, "", false);
    assert!(
        worker["unknown_host_calls"]
            .to_string()
            .contains("PlatformDependent#isWindows"),
        "{worker}"
    );
    for method in ["changed", "jdk", "alias", "reset", "overload", "vmname"] {
        let report = launch(method, tmp, "", false);
        assert!(
            report["unknown_host_calls"]
                .to_string()
                .contains("PlatformDependent#"),
            "{method}: {report}"
        );
        assert_eq!(
            report["fabric_boot"]["after_entrypoints"]["root_unknown"], true,
            "{method}: {report}"
        );
    }
}

/// The launch takes UTF-8 content, never a host path. Both passes must see
/// the initial bytes even though the plugin overwrites the virtual file.
#[test]
fn fabric_config_reaches_the_jvm_before_plugin_selection() {
    let work = work("plugin-seed");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let on_load = r#"try {
        java.nio.file.Path p = java.nio.file.Path.of("config", "options.properties");
        if (java.nio.file.Files.exists(java.nio.file.Path.of("config", "host-only"))) {
            throw new AssertionError("virtual miss read through to host");
        }
        Main.CONFIG = java.nio.file.Files.readString(p);
        java.nio.file.Files.writeString(p, "modified");
    } catch (java.io.IOException e) { throw new AssertionError(e); }"#;
    rt.compile(&[
        ("demo/Main.java", r#"package demo;
public class Main {
    public static String CONFIG;
    public static void run() throws Exception {
        String current = java.nio.file.Files.readString(java.nio.file.Path.of("config/options.properties"));
        throw new AssertionError("OBSERVED " + CONFIG + "/" + current);
    }
}"#),
        ("demo/Plug.java", &plugin(on_load, "return true;")),
        ("demo/Worker.java", "package demo; public class Worker { public static int value() { return 1; } }"),
        ("demo/mixin/KeepMixin.java", r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
@Mixin(demo.Worker.class)
public class KeepMixin { /** @author d @reason t */ @Overwrite public static int value() { return 2; } }"#),
    ]);
    let jar = rt.jar(
        "seed.jar",
        json!({"schemaVersion":1,"id":"seed","version":"1","mixins":["files.mixins.json"],
               "entrypoints":{"main":["demo.Main::run"]}}),
        &["demo/Main", "demo/Worker", "demo/Plug", "demo/mixin/KeepMixin"],
        vec![("files.mixins.json",
            br#"{"required":true,"package":"demo.mixin","plugin":"demo.Plug","mixins":["KeepMixin"]}"#.to_vec())],
    );
    let cwd = work.0.join("cwd");
    fs::create_dir_all(cwd.join("config")).unwrap();
    let real_file = cwd.join("config/options.properties");
    fs::write(&real_file, "host").unwrap();
    fs::create_dir(cwd.join("config/host-only")).unwrap();
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let cached = format!("-Ddecaf.rewrite.cache={}", work.0.join("cache").display());
    for (setting, opts) in [
        ("feature=false", cached.as_str()),
        ("feature=true", cached.as_str()),
        ("feature=true", "-Ddecaf.rewrite.cache=off"),
        ("feature=false", cached.as_str()),
    ] {
        let (report, _, _) = rt.run_output(
            &cwd,
            &[&jar],
            "main",
            &parent,
            opts,
            &["--fabric-config", &format!("options.properties={setting}")],
        );
        assert_eq!(observed(&report), format!("{setting}/modified"), "{report}");
        assert_eq!(report["fabric_config"][0]["name"], "options.properties");
        assert_eq!(report["fabric_config"][0]["bytes"], setting.len());
        assert_eq!(report["unknown_host_call_count"], 0, "{report}");
        assert_eq!(fs::read_to_string(&real_file).unwrap(), "host");
    }
}

/// H7 adversarial round: the Collective shape. A plugin's `shouldApplyMixin` sets state (on
/// Fabric, Collective's reads its config and initializes three `DuskConfig` classes), but the
/// config's one mixin targets the game, so it is left to H5a. Before M1 Mixin never asked the
/// plugin, the JVM's state was not Fabric's, and the load of the class the plugin set stayed
/// counted. Since M1 Mixin asks the plugin about the left-out mixin too ("Plugin decisions"),
/// so `shouldApplyMixin` sets Fabric's state and the load is exact, unless `acceptTargets`
/// reads its targets: the left-out mixin's targets are never resolved here, so its own-target
/// set is smaller than Fabric's and the load still counts.
#[test]
fn plugin_state_counts_while_a_mixin_is_left_to_h5a() {
    let work = work("plugin-state");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    for (accept, exact) in [("", true), ("State.MINE = mine.size();", false)] {
        rt.compile(&[
        (
            "demo/State.java",
            "package demo; public class State { public static String LOADED; public static String ASKED; public static int MINE = -1; }",
        ),
        (
            "demo/Main.java",
            r#"package demo;
public class Main {
    public static void run() {
        if (!"loaded demo.mixin".equals(State.LOADED)) throw new AssertionError("onLoad: " + State.LOADED);
        // Fabric asks the plugin about GameMixin, and since M1 so does Decaf's Mixin.
        if (!"demo.mixin.GameMixin".equals(State.ASKED)) throw new AssertionError("asked: " + State.ASKED);
    }
}"#,
        ),
        (
            "demo/SeePlugin.java",
            &format!(r#"package demo;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class SeePlugin implements IMixinConfigPlugin {{
    public void onLoad(String mixinPackage) {{ State.LOADED = "loaded " + mixinPackage; }}
    public String getRefMapperConfig() {{ return null; }}
    public boolean shouldApplyMixin(String target, String mixin) {{ State.ASKED = mixin; return true; }}
    public void acceptTargets(Set<String> mine, Set<String> others) {{ {accept} }}
    public List<String> getMixins() {{ return null; }}
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {{}}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {{}}
}}"#),
        ),
        (
            "demo/mixin/GameMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
@Mixin(targets = "net.minecraft.server.MinecraftServer")
public class GameMixin {}"#,
        ),
    ]);
        let jar = rt.jar(
            "state.jar",
            json!({"schemaVersion":1,"id":"statedemo","version":"1","mixins":["state.mixins.json"],
               "entrypoints":{"main":["demo.Main::run"]}}),
            &[
                "demo/State",
                "demo/Main",
                "demo/SeePlugin",
                "demo/mixin/GameMixin",
            ],
            vec![(
                "state.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.SeePlugin","mixins":["GameMixin"]}"#
                    .to_vec(),
            )],
        );
        let report = rt.launch(&[&jar], "main", true, "");
        assert_eq!(report["failed"], json!([]), "{accept}: {report}");
        assert_eq!(report["mixin"]["left_to_h5a"], 1, "{accept}: {report}");
        assert_eq!(
            !report["unknown_host_calls"]
                .to_string()
                .contains("demo/State#<load>()V"),
            exact,
            "{accept}: {report}"
        );
    }
}

/// A weave real Mixin rejects (an injector with `require = 1` whose method does not
/// exist). Fabric's Knot fails that class load ("Mixin transformation of X failed"); here
/// the load is refused and counted, never answered with the unwoven class.
#[test]
fn rejected_weave_refuses_and_counts_the_load() {
    let work = work("rejected");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Target.java",
            "package demo; public class Target { public static int count() { return 5; } }",
        ),
        (
            "bad/mixin/MissingMixin.java",
            r#"package bad.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(demo.Target.class)
public class MissingMixin {
    @Inject(method = "missing()V", at = @At("HEAD"), require = 1)
    private static void missing(CallbackInfo ci) {}
}"#,
        ),
        (
            "bad/Use.java",
            "package bad; public class Use { public static void run() { demo.Target.count(); } }",
        ),
    ]);
    let bad = rt.jar(
        "bad.jar",
        json!({"schemaVersion":1,"id":"bad","version":"1","mixins":["bad.mixins.json"],"entrypoints":{"main":["bad.Use::run"]}}),
        &["demo/Target", "bad/Use", "bad/mixin/MissingMixin"],
        vec![(
            "bad.mixins.json",
            br#"{"required":true,"package":"bad.mixin","mixins":["MissingMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&bad], "main", true, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    let calls = report["unknown_host_calls"].to_string();
    assert!(calls.contains("demo/Target#<load>()V"), "{report}");
}

/// Threads Stage 1, B8(a) through a real Mixin weave (`docs/hotspot/threads.md` §4 item 7):
/// a weave that runs inside a supervised task reads the refusal window of that task's
/// `ExecContext`, so a refusal Mixin swallows while weaving there (a plugin's `preApply`
/// catching H6's refusal of `new URL(String)`) still fails the transformation, as on the
/// dispatch thread. The task comes from the Stage 1 test hooks (`-Ddecaf.threads.test.hooks=1`)
/// through a harness class on the parent class path, which mod code calls like any non-JDK
/// class; the target class is first loaded inside the task. The same jar with a quiet plugin
/// weaves inside the task and reads clean, so the hooks themselves count nothing.
#[test]
fn a_weave_inside_a_task_sees_that_tasks_refusals() {
    let work = work("b8a-weave");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let harness = work.0.join("harness");
    fs::create_dir_all(&harness).unwrap();
    let source = write(
        &work.0.join("harness-src/threadtest/InTask.java"),
        r#"package threadtest;
import decaf.rt.sandbox.ModThreads;
import java.util.concurrent.*;
/** Runs a mod's body as one supervised task on a one-worker pool and blocks on it, untimed. */
public final class InTask {
    public static void run(Runnable body) throws Exception {
        ThreadPoolExecutor pool = ModThreads.newSupervisedPoolForTest(1, 1, 60L, TimeUnit.SECONDS,
                null, Executors.defaultThreadFactory(), null, "demo/B8Use");
        try {
            ModThreads.getForTest(ModThreads.submitRunnableForTest(pool, body, "demo/B8Use"));
        } catch (ExecutionException e) {
            Throwable cause = e.getCause();
            if (cause instanceof RuntimeException r) throw r;
            if (cause instanceof Error err) throw err;
            throw e;
        } finally {
            pool.shutdown();
        }
    }
}"#,
    );
    let rt_cp = rt.classes.to_string_lossy().into_owned();
    javac(&["-cp", &rt_cp], &[source], &harness);
    rt.compile_with(
        &[
            (
                "demo/B8Target.java",
                "package demo; public class B8Target { public static int value() { return 5; } }",
            ),
            (
                "demo/B8Body.java",
                r#"package demo;
public class B8Body {
    // The first use of B8Target, so its weave runs on the task's worker.
    public static void body() {
        int value = B8Target.value();
        if (value != 42) throw new AssertionError("unwoven " + value);
    }
}"#,
            ),
            (
                "demo/B8Use.java",
                r#"package demo;
public class B8Use {
    public static void run() throws Exception { threadtest.InTask.run(B8Body::body); }
}"#,
            ),
            (
                "demo/mixin/B8Mixin.java",
                r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.B8Target.class)
public class B8Mixin {
    @Inject(method = "value()I", at = @At("HEAD"), cancellable = true)
    private static void value(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
            ),
            (
                "demo/B8QuietPlugin.java",
                r#"package demo;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class B8QuietPlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) {}
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
            ),
            (
                "demo/B8RefusePlugin.java",
                r#"package demo;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class B8RefusePlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) {}
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    // Runs while Mixin weaves B8Target, on the task's worker. The refusal is swallowed here.
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {
        try {
            new java.net.URL("http://example.invalid/");
        } catch (Throwable ignored) {
        }
    }
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
            ),
        ],
        std::slice::from_ref(&harness),
    );
    let jar = |file: &str, plugin: &str| {
        let config = format!(
            r#"{{"required":true,"package":"demo.mixin","plugin":"demo.{plugin}","mixins":["B8Mixin"]}}"#
        );
        rt.jar(
            file,
            json!({"schemaVersion":1,"id":"b8a","version":"1","mixins":["b8a.mixins.json"],
                   "entrypoints":{"main":["demo.B8Use::run"]}}),
            &[
                "demo/B8Target",
                "demo/B8Body",
                "demo/B8Use",
                "demo/mixin/B8Mixin",
                &format!("demo/{plugin}"),
            ],
            vec![
                ("b8a.mixins.json", config.into_bytes()),
                ("decaf-test-jar.txt", file.as_bytes().to_vec()),
            ],
        )
    };
    let hooks = "-Ddecaf.threads.test.hooks=1";

    let quiet = jar("b8a-quiet.jar", "B8QuietPlugin");
    let cwd = work.0.join("cwd-quiet");
    fs::create_dir_all(&cwd).unwrap();
    let report = rt.launch_with(
        &cwd,
        &[&quiet],
        "main",
        std::slice::from_ref(&harness),
        hooks,
    );
    assert_clean(&report);

    let refuse = jar("b8a-refuse.jar", "B8RefusePlugin");
    let cwd = work.0.join("cwd-refuse");
    fs::create_dir_all(&cwd).unwrap();
    let report = rt.launch_with(
        &cwd,
        &[&refuse],
        "main",
        std::slice::from_ref(&harness),
        hooks,
    );
    assert_eq!(report["verdict"], "refused", "{report}");
    let failed = report["failed"].to_string();
    assert!(
        failed.contains("Mixin transformation of demo.B8Target failed")
            && failed.contains("refused while weaving"),
        "the weave inside the task must see the task's refusal: {report}"
    );
    assert_eq!(report["mixin"]["failed_transformations"], 1, "{report}");
}

/// M12', M13', m17, m20. Let Fabric select the same nested mixin from two roots.
/// Config owner, plugin superclass, task submitter and target all have distinct owners.
#[test]
fn a_weave_inside_a_task_preserves_plugin_and_shared_mixin_owners() {
    let work = work("thread-owners");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let harness = work.0.join("harness");
    let probe = write(
        &work.0.join("harness-src/threadtest/Owners.java"),
        r#"package threadtest;
import decaf.rt.sandbox.ModThreads;
import java.util.*;
import java.util.concurrent.*;
public final class Owners {
    private static final Map<String,Set<String>> seen = new ConcurrentHashMap<>();
    public static void record(String site, Thread thread) {
        var origin = ModThreads.originForTest(thread);
        seen.put(site, origin == null ? Set.of() : origin.modIds());
    }
    public static void fallback() {
        seen.put("fallback", ModThreads.resolveOrigin(null).modIds());
    }
    private static void expect(String site, String... owners) {
        if (!Set.of(owners).equals(seen.get(site))) throw new AssertionError(site + " " + seen);
    }
    public static void run(Runnable body) throws Exception {
        var pool = ModThreads.newSupervisedPoolForTest(1, 1, 60L, TimeUnit.SECONDS,
                null, Executors.defaultThreadFactory(), null, "app/Main");
        try {
            ModThreads.getForTest(ModThreads.submitRunnableForTest(pool, body, "app/Main"));
        } finally {
            pool.shutdown();
        }
        for (String site : List.of("clinit", "argument", "super", "ctor", "load", "pre")) {
            expect(site, "pluginconfig", "library");
        }
        for (String site : List.of("direct", "reference", "fallback")) {
            expect(site, "submitter", "roota", "rootb");
        }
        expect("ordinary", "submitter", "targetmod");
        expect("unregistered", "submitter", "library");
    }
}"#,
    );
    javac(&["-cp", &rt.classes.to_string_lossy()], &[probe], &harness);
    rt.compile_with(
        &[
            (
                "app/Main.java",
                r#"package app;
public class Main {
    public static void run() throws Exception { threadtest.Owners.run(Main::body); }
    private static void body() {
        target.Target.call();
        new lib.Base().onLoad("unregistered");
    }
}"#,
            ),
            (
                "target/Target.java",
                r#"package target;
public class Target {
    public static void call() { threadtest.Owners.record("ordinary", new Thread()); }
}"#,
            ),
            (
                "lib/Base.java",
                r#"package lib;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
import threadtest.Owners;
// No plugin interface here. Both callback implementations are inherited by the plugin.
public class Base {
    static { Owners.record("clinit", new Thread()); }
    public Base() {}
    public Base(Base arg) { Owners.record("super", new Thread()); }
    public static Base argument(Base b) { Owners.record("argument", new Thread()); return b; }
    public static void constructed() { Owners.record("ctor", new Thread()); }
    public void onLoad(String name) {
        Owners.record(name.equals("unregistered") ? name : "load", new Thread());
    }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String t, String m) { return true; }
    public void acceptTargets(Set<String> a, Set<String> b) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {
        Owners.record("pre", new Thread());
    }
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
            ),
            (
                "plugin/Concrete.java",
                r#"package plugin;
import lib.Base;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
public final class Concrete extends Base implements IMixinConfigPlugin {
    public Concrete() { super(argument(new Base())); constructed(); }
}"#,
            ),
            (
                "shared/SharedMixin.java",
                r#"package shared;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import java.util.function.Supplier;
import threadtest.Owners;
@Mixin(target.Target.class)
public class SharedMixin {
    @Inject(method = "call()V", at = @At("HEAD"), require = 1)
    private static void capture(CallbackInfo ci) {
        Owners.record("direct", new Thread());
        Supplier<Thread> make = Thread::new;
        Owners.record("reference", make.get());
        Owners.fallback();
    }
}"#,
            ),
        ],
        std::slice::from_ref(&harness),
    );
    let simple = |id: &str, name: &str| {
        rt.jar(
            &format!("{id}.jar"),
            json!({"schemaVersion":1,"id":id,"version":"1"}),
            &[name],
            vec![],
        )
    };
    let library = simple("library", "lib/Base");
    let target = simple("targetmod", "target/Target");
    let shared = fs::read(simple("nested", "shared/SharedMixin")).unwrap();
    let root = |id: &str| {
        rt.jar(
            &format!("{id}.jar"),
            json!({"schemaVersion":1,"id":id,"version":"1","jars":[{"file":"META-INF/jars/shared.jar"}]}),
            &[],
            vec![("META-INF/jars/shared.jar", shared.clone())],
        )
    };
    let a = root("roota");
    let b = root("rootb");
    let plugin = rt.jar(
        "plugin.jar",
        json!({"schemaVersion":1,"id":"pluginconfig","version":"1","mixins":["plugin.mixins.json"]}),
        &["plugin/Concrete"],
        vec![(
            "plugin.mixins.json",
            br#"{"required":true,"package":"shared","plugin":"plugin.Concrete","mixins":["SharedMixin"]}"#.to_vec(),
        )],
    );
    let app = rt.jar(
        "app.jar",
        json!({"schemaVersion":1,"id":"submitter","version":"1","entrypoints":{"main":["app.Main::run"]}}),
        &["app/Main"],
        vec![],
    );
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    assert_clean(&rt.launch_with(
        &cwd,
        &[&app, &plugin, &library, &target, &b, &a],
        "main",
        &[harness],
        "-Ddecaf.threads.test.hooks=1",
    ));
}

/// Both a base plugin and its subclass have configs. As in worker_reporting_in_cli_and_fabric_start,
/// the trusted harness starts real supervised workers. Join after Mixin has checked its own
/// refusal window so an observed worker refusal doesn't also abort selection.
#[test]
fn registered_plugin_constructor_owners_in_cli_and_embed() {
    use decaf_hotspot::embed::{FabricLaunch, start_fabric};
    use decaf_hotspot::vm::{Vm, VmConfig};

    // Mixin owns JVM-wide state and may export files relative to the process directory.
    // Give the embedded launch the same isolation as the CLI.
    if std::env::var_os("DECAF_PLUGIN_REPORT_CHILD").is_none() {
        let cwd = work("plugin-report-cwd");
        let output = Command::new(std::env::current_exe().unwrap())
            .current_dir(&cwd.0)
            .args([
                "--exact",
                "registered_plugin_constructor_owners_in_cli_and_embed",
                "--nocapture",
            ])
            .env("DECAF_PLUGIN_REPORT_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}"
        );
        return;
    }
    let work = work("plugin-constructors");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let probe = r#"package threadtest;
import decaf.rt.Refused;
import decaf.rt.sandbox.ModThreads;
import java.util.*;
public final class Probe {
    static final List<Thread> workers = new ArrayList<>();
    static final Map<String, Set<String>> callbacks = new LinkedHashMap<>();
    static final List<String> mismatches = new ArrayList<>();
    static boolean inChild;
    public static void beginChild() { inChild = true; }
    public static void constructed(Thread sample, boolean inherited) {
        String site = inherited ? "inherited" : inChild ? "argument" : "direct";
        if (inherited) inChild = false;
        Thread worker = ModThreads.startForTest(() -> {
            try { throw new Refused(site); } catch (Refused expected) {}
        }, site, null);
        workers.add(worker);
        // The normal INIT hook and the trusted worker's stack fallback must agree.
        if (!ModThreads.originForTest(worker).equals(ModThreads.originForTest(sample))) {
            mismatches.add(site);
        }
    }
    public static void callback(String site, Thread sample) {
        callbacks.put(site, ModThreads.originForTest(sample).modIds());
    }
    public static void finish() throws Exception {
        for (Thread worker : workers) ModThreads.joinForTest(worker);
        if (!mismatches.isEmpty()) throw new AssertionError("tag mismatch at " + mismatches);
        var base = Set.of("configa", "library");
        var child = Set.of("configb", "library");
        if (!callbacks.equals(Map.of("nested", base, "returned", child, "throwing", base, "caught", child))) {
            throw new AssertionError("nested plugin callbacks: " + callbacks);
        }
        if (!ModThreads.resolveOrigin(null).modIds().isEmpty()) throw new AssertionError("origin leaked");
    }
}"#;
    let entrypoints = include_str!("../java/decaf/rt/fabric/Entrypoints.java").replacen(
        "        }\n    }\n\n    /** H7: why Mixin",
        "        }\n        threadtest.Probe.finish();\n    }\n\n    /** H7: why Mixin",
        1,
    );
    assert!(entrypoints.contains("threadtest.Probe.finish();"));
    javac(
        &["-cp", rt.classes.to_str().unwrap()],
        &[
            write(&work.0.join("Entrypoints.java"), &entrypoints),
            write(&work.0.join("Probe.java"), probe),
        ],
        &rt.classes,
    );
    rt.compile_with(
        &[
            (
                "lib/BasePlugin.java",
                r#"package lib;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
import threadtest.Probe;
public class BasePlugin implements IMixinConfigPlugin {
    final BasePlugin argument;
    public BasePlugin() { this(null); }
    public BasePlugin(BasePlugin arg) { this(arg, 1L, 2.0); }
    private BasePlugin(BasePlugin arg, long wide, double more) {
        argument = arg;
        Probe.constructed(new Thread(), arg != null);
    }
    public void onLoad(String pkg) {
        if (argument != null) {
            argument.onLoad("nested");
            Probe.callback("returned", new Thread());
            try { argument.onLoad("throwing"); }
            catch (IllegalArgumentException expected) { Probe.callback("caught", new Thread()); }
        } else if (pkg.equals("nested") || pkg.equals("throwing")) {
            Probe.callback(pkg, new Thread());
            if (pkg.equals("throwing")) throw new IllegalArgumentException();
        }
    }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String t, String m) { return true; }
    public void acceptTargets(Set<String> a, Set<String> b) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
            ),
            (
                "lib/Main.java",
                "package lib; public class Main { public static void run() {} }",
            ),
            (
                "lib/ChildPlugin.java",
                r#"package lib;
public final class ChildPlugin extends BasePlugin {
    public ChildPlugin() {
        threadtest.Probe.beginChild();
        super(new BasePlugin());
    }
}"#,
            ),
        ],
        std::slice::from_ref(&rt.classes),
    );
    let library = rt.jar(
        "library.jar",
        json!({"schemaVersion":1,"id":"library","version":"1","entrypoints":{"main":["lib.Main::run"]}}),
        &["lib/BasePlugin", "lib/ChildPlugin", "lib/Main"],
        vec![],
    );
    let config = |id: &str, plugin: &str| {
        let name = format!("{id}.mixins.json");
        rt.jar(
            &format!("{id}.jar"),
            json!({"schemaVersion":1,"id":id,"version":"1","mixins":[name]}),
            &[],
            vec![(
                &name,
                serde_json::to_vec(&json!({"required":true,"package":format!("{id}.mixins"),
                    "plugin":format!("lib.{plugin}"),"mixins":[]}))
                .unwrap(),
            )],
        )
    };
    let a = config("configa", "BasePlugin");
    let b = config("configb", "ChildPlugin");
    let roots = [library.as_path(), a.as_path(), b.as_path()];
    let cli = rt.launch(&roots, "main", true, "-Ddecaf.threads.test.hooks=1");
    assert_eq!(cli["booted"], true, "{cli}");
    let mut reported: Vec<String> = serde_json::from_value(cli["failed"].clone()).unwrap();
    reported.sort();
    let jars = roots.map(|p| p.display().to_string());
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap();
    let launch = FabricLaunch {
        jars: &jars,
        kind: "main",
        facts: rt.facts.to_str().unwrap(),
        resolver: &resolver,
        game_version: None,
    };
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let mut config = VmConfig::from_env(&class_path(&parent)).unwrap();
    for opt in [
        "-Ddecaf.spike.facts=1",
        "-Ddecaf.threads.test.hooks=1",
        "--enable-native-access=ALL-UNNAMED",
    ] {
        config.options.push(opt.into());
    }
    let vm = Vm::create(&config).unwrap();
    let mut embedded = {
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all local references are scoped to this attachment.
        let mut env = unsafe { attachment.raw_env() };
        let (result, mut session) = start_fabric(&mut env, &launch).unwrap();
        session.close(&mut env);
        assert_eq!(result.failures.len(), result.causes.len());
        result.failures
    };
    // SAFETY: detached after the session and its supervised workers finished.
    unsafe { vm.destroy() }.unwrap();
    embedded.sort();
    eprintln!("CLI {reported:?}\nembed {embedded:?}");
    let expected = [
        "mod-thread configa (mixin-plugin:<init>): argument",
        "mod-thread configa (mixin-plugin:<init>): direct",
        "mod-thread configb (mixin-plugin:<init>): inherited",
        "mod-thread library (mixin-plugin:<init>): argument",
        "mod-thread library (mixin-plugin:<init>): direct",
        "mod-thread library (mixin-plugin:<init>): inherited",
    ];
    assert_eq!(reported, expected, "{cli}");
    assert_eq!(embedded, expected);
}

/// A mixin that targets a mod class and a game class at once stays with H5a: the game
/// class runs in Decaf's host, so Mixin never sees it, and the mod class would run without
/// part of its real weave. Every load of that mod class counts.
#[test]
fn mixin_with_a_game_target_is_left_to_h5a_and_counted() {
    let work = work("mixed");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Target.java",
            "package demo; public class Target { public static int count() { return 5; } }",
        ),
        (
            "mixed/mixin/BothMixin.java",
            r#"package mixed.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(value = demo.Target.class, targets = "net.minecraft.server.MinecraftServer")
public class BothMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true, require = 0)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
        (
            "mixed/Use.java",
            r#"package mixed; public class Use { public static void run() {
    if (demo.Target.count() != 5) throw new AssertionError("left-out mixin applied");
} }"#,
        ),
    ]);
    let mixed = rt.jar(
        "mixed.jar",
        json!({"schemaVersion":1,"id":"mixed","version":"1","mixins":["mixed.mixins.json"],"entrypoints":{"main":["mixed.Use::run"]}}),
        &["demo/Target", "mixed/Use", "mixed/mixin/BothMixin"],
        vec![(
            "mixed.mixins.json",
            br#"{"package":"mixed.mixin","mixins":["BothMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&mixed], "main", true, "");
    assert_eq!(report["failed"], json!([]), "{report}");
    assert_eq!(report["mixin"]["left_to_h5a"], 1, "{report}");
    assert_eq!(
        report["mixin"]["unwoven_targets"],
        json!(["demo.Target"]),
        "{report}"
    );
    let calls = report["unknown_host_calls"].to_string();
    assert!(calls.contains("demo/Target#<load>()V"), "{report}");
}

#[test]
fn game_file_hooks_use_the_unfiltered_side_and_cache_selection() {
    let work = work("game-file-hooks");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile_with(&[
        ("hooks/Fixture.java",r#"package hooks;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(targets="net.minecraft.Leaf")
abstract class Hook {
    @Inject(method={"touch()V", "all"}, at=@At("HEAD"))
    private void invoke(CallbackInfo ci) {}
}
@Mixin(targets="net.minecraft.Opaque")
abstract class PluginHook {}
@Mixin(targets="net.minecraft.Client")
abstract class ClientHook {}
"#),
        ("decaf/rt/mixin/impl/Check.java",r#"package decaf.rt.mixin.impl;
import decaf.rt.mixin.Weaving;
import java.net.*;
import java.util.*;
import org.spongepowered.asm.mixin.refmap.*;
public class Check {
    public static void main(String[] args) throws Exception {
        URL[] urls = {new java.io.File(args[0]).toURI().toURL()};
        Service.loader = new URLClassLoader(urls);
        var configs = new Configs(Service.loader, urls, new Weaving.Owners() {
            public int owner(String name) { return Weaving.ABSENT; }
            public boolean isLoaded(String name) { return false; }
        }, "SERVER");
        configs.read(new String[]{"one","one.json","10000","0","two","two.json","10000","0"});
        if (configs.excluded != 2 || configs.keptBy.containsKey("net.minecraft.Leaf"))
            throw new AssertionError("expected two excluded game mixins");
        Map<String,IReferenceMapper> refs = new HashMap<>();
        for (var config : configs.selected) refs.put(config.path(), ReferenceMapper.DEFAULT_MAPPER);
        String[] hooks = configs.gameFileHooks(false, refs);
        var keys = Arrays.asList(hooks);
        if (!keys.containsAll(List.of("net/minecraft/Leaf#touch()V", "net/minecraft/Leaf#all",
                "net/minecraft/Opaque")) || keys.contains("net/minecraft/Leaf")
                || keys.contains("net/minecraft/Leaf#<init>") || keys.contains("net/minecraft/Client")
                || keys.contains("?")) throw new AssertionError(keys);
        if (!Arrays.asList(configs.gameFileHooks(true, refs)).contains("net/minecraft/Leaf"))
            throw new AssertionError("unresolved extension");
        var mapper = new ReferenceMapper();
        mapper.addMapping(null, "hooks/Hook", "net.minecraft.Leaf", "net.minecraft.Other");
        refs.put("one.json", mapper);
        String[] mapped = configs.gameFileHooks(false, refs);
        if (!Arrays.asList(mapped).contains("net/minecraft/Other"))
            throw new AssertionError(Arrays.toString(mapped));
        decaf.rt.sandbox.VerifyCache.check(hooks, mapped);
    }
}"#),
        ("decaf/rt/sandbox/VerifyCache.java", r#"package decaf.rt.sandbox;
import java.util.*;
public class VerifyCache {
    public static void check(String[] first, String[] second) {
        var inputs = new ClassInputs(name -> null);
        inputs.kept(Map.of(), first);
        String digest = inputs.hash(ClassInputs.SELECTION);
        inputs.kept(Map.of(), second);
        if (digest.equals(inputs.hash(ClassInputs.SELECTION))) throw new AssertionError("selection reused");
    }
}"#),
    ],std::slice::from_ref(&rt.classes));
    let jar = rt.jar(
        "hooks.jar",
        json!({}),
        &["hooks/Hook", "hooks/PluginHook", "hooks/ClientHook"],
        vec![
            (
                "one.json",
                br#"{"package":"hooks","server":["Hook"],"client":["ClientHook"]}"#.to_vec(),
            ),
            (
                "two.json",
                br#"{"package":"hooks","plugin":"hooks.Plugin","mixins":["PluginHook"]}"#.to_vec(),
            ),
        ],
    );
    let libs = parent_library_jars(&rt.libs);
    let mut paths = vec![rt.classes.as_path(), rt.fixture.as_path()];
    paths.extend(libs.iter().map(PathBuf::as_path));
    let result = Command::new("java")
        .args(["-cp", &class_path(&paths), "decaf.rt.mixin.impl.Check"])
        .arg(jar)
        .current_dir(&work.0)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

/// A config plugin whose `onLoad` fails stops Mixin's config selection. CrashAssistant's
/// plugin does this on the corpus: it reads `FabricLoader.getLaunchArguments`, a counted
/// array HotSpot refuses at return. Mixin's state is then unknown, so the launch stops like a
/// failed bootstrap (no entrypoint runs, the reason is reported), never a driver crash, and
/// no mod class is served unwoven.
#[test]
fn failing_config_plugin_stops_the_launch() {
    let work = work("failing-plugin");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Main.java",
            "package demo; public class Main { public static void run() { throw new AssertionError(\"entrypoint ran\"); } }",
        ),
        (
            "demo/FailPlugin.java",
            r#"package demo;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class FailPlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) { throw new AssertionError("plugin failed"); }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
        ),
    ]);
    let jar = rt.jar(
        "failing-plugin.jar",
        json!({"schemaVersion":1,"id":"failplug","version":"1","mixins":["fail.mixins.json"],
               "entrypoints":{"main":["demo.Main::run"]}}),
        &["demo/Main", "demo/FailPlugin"],
        vec![(
            "fail.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.FailPlugin","mixins":[]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    let boot = &report["fabric_boot"];
    assert_eq!(boot["selection_failure"], report["failed"][0]);
    assert_eq!(boot["first_open_refusal"], Value::Null);
    assert_eq!(
        boot["before_open"],
        json!({"root_unknown":false,"cause":null})
    );
    let failed = report["failed"].to_string();
    assert!(
        failed.contains("mixin config selection") && failed.contains("plugin failed"),
        "{report}"
    );
    assert!(!failed.contains("entrypoint ran"), "{report}");
}

/// The constructor consumes a private caller scan immediately. Initializing Channel
/// recursively uses the same builder for two more classes before Base finishes.
const CALLER_SCAN_PLUGIN: &str = r#"package demo;
import java.util.*;
import java.util.concurrent.*;
import org.apache.logging.log4j.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;

class Builder {
    int limit = -1;
    final String name;
    Builder() {
        name = new StringBuilder().append("Case-").append(select()).toString();
    }
    private static String select() {
        StackTraceElement[] trace = Thread.currentThread().getStackTrace();
        String result = "??";
        for (int i = 1; i < trace.length; i++) {
            StackTraceElement frame = trace[i];
            if (!frame.getClassName().equals(Builder.class.getName())
                    && frame.getClassName().indexOf("java.lang.Thread") != 0) {
                result = frame.getClassName();
                break;
            }
        }
        return result;
    }
    Channel build() { return new Channel(name); }
}
class Channel {
    static final ThreadPoolExecutor pool = Pools.make();
    static final Logger local = LogManager.getLogger();
    // SUBMIT
    final Logger logger;
    Channel(String name) { logger = LogManager.getLogger("Case-" + name); }
    void check(Class<?> owner) {
        String expected = "Case-Case-" + owner.getName();
        if (!expected.equals(logger.getName()) || logger != LogManager.getLogger(expected))
            throw new AssertionError("wrong logger for " + expected);
    }
}
class Pools {
    static final Channel channel = new Builder().build();
    static ThreadPoolExecutor make() {
        return new ThreadPoolExecutor(1, 1, 0L, TimeUnit.MILLISECONDS,
                new LinkedBlockingQueue<>(), new Factory());
    }
}
class Factory implements ThreadFactory {
    static final Channel channel = new Builder().build();
    public Thread newThread(Runnable r) { throw new AssertionError("factory called"); }
}
class Base {
    static final Channel first = new Builder().build();
    static Channel indirect() { return new Builder().build(); }
}
public class Entry extends Base implements IMixinConfigPlugin {
    static final Channel second = new Builder().build();
    public void onLoad(String mixinPackage) {
        first.check(Base.class);
        Pools.channel.check(Pools.class);
        Factory.channel.check(Factory.class);
        second.check(Entry.class);
        if (!Channel.local.getName().equals(Channel.class.getName()))
            throw new AssertionError("wrong no-argument logger");
        Main.checked = true;
    }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#;

#[test]
fn caller_scan_in_config_plugin_initializers() {
    let work = work("caller-scan");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let dir = rt.libs[0].parent().unwrap();
    let logging = [
        "log4j-api-2.26.0.jar",
        "log4j-core-2.26.0.jar",
        "log4j-slf4j2-impl-2.26.0.jar",
        "slf4j-api-2.0.17.jar",
    ]
    .map(|file| dir.join(file));
    if logging.iter().any(|p| !p.is_file()) {
        let note = "caller scan test skipped: missing logging jars (scripts/fetch_logging.sh)";
        assert!(std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(), "{note}");
        eprintln!("{note}");
        return;
    }
    let later = plugin(
        r#"
        if (!Main.checked) return;
        if (new java.io.File("absent").listFiles((java.io.FileFilter) f -> true) != null)
            throw new AssertionError("expected null listing");
        Main.listed = true;
        "#,
        "return true;",
    );
    let fixture = |source: &str, server: &str| {
        rt.compile_with(
            &[
                ("demo/Entry.java", source),
                ("demo/Plug.java", &later),
                (
                    "demo/Main.java",
                    r#"package demo;
public class Main {
    static boolean checked, listed;
    public static class ServerBase { static final Channel base = new Builder().build(); }
    public static class Server extends ServerBase {
        static final Channel own = new Builder().build();
        public void onInitializeServer() {
            base.check(ServerBase.class);
            own.check(Server.class);
        }
    }
    public static void other() { Pretend.channel.check(Pretend.class); }
    public static class Pretend {
        static final Channel channel = new Builder().build();
        public void onInitializeServer() { channel.check(Pretend.class); }
    }
    public static void run() {
        if (!checked || !listed) throw new AssertionError("plugin skipped");
    }
}"#,
                ),
            ],
            &logging,
        );
        rt.jar(
            "caller.jar",
            json!({"schemaVersion":1,"id":"caller","version":"1",
                "mixins":["caller.mixins.json","later.mixins.json"],
                "entrypoints":{"main":["demo.Main::run"],"server":[server],
                    "mixin-plugin:<clinit>":["demo.Main::other"]}}),
            &[
                "demo/Main",
                "demo/Main$Pretend",
                "demo/Main$ServerBase",
                "demo/Main$Server",
                "demo/Entry",
                "demo/Base",
                "demo/Builder",
                "demo/Channel",
                "demo/Pools",
                "demo/Factory",
                "demo/Plug",
            ],
            vec![
                (
                    "caller.mixins.json",
                    br#"{"package":"caller.mixins","plugin":"demo.Entry","mixins":[]}"#.to_vec(),
                ),
                (
                    "later.mixins.json",
                    br#"{"package":"later.mixins","plugin":"demo.Plug","mixins":[]}"#.to_vec(),
                ),
            ],
        )
    };
    let cwd = work.0.join("cwd");
    fs::create_dir(&cwd).unwrap();
    let run = |jar: &Path, opts: &str| rt.launch_with(&cwd, &[jar], "main", &logging, opts);
    let server = "demo.Main$Server";
    let jar = fixture(CALLER_SCAN_PLUGIN, server);
    let report = run(&jar, "");
    assert_clean(&report);
    assert_eq!(report["mixin"]["selection_counted"], false, "{report}");
    assert_eq!(report["bridge_refusals"], json!([]), "{report}");

    let dedicated = rt.launch_with(&cwd, &[&jar], "server", &logging, "");
    assert_clean(&dedicated);
    assert_eq!(dedicated["entrypoints"], json!([server]), "{dedicated}");
    assert_eq!(dedicated["bridge_refusals"], json!([]), "{dedicated}");

    // PluginHandle catches the refusal from <clinit> and logs it. The original
    // stack call and the guarded logger must each still count exactly once.
    let stack = "java/lang/Thread#getStackTrace()[Ljava/lang/StackTraceElement;";
    // A custom stage with the same display name is still an ordinary entrypoint.
    let other = rt.launch_with(&cwd, &[&jar], "mixin-plugin:<clinit>", &logging, "");
    assert_eq!(other["unknown_host_calls"], json!([[stack, 1]]), "{other}");
    assert_eq!(
        other["fabric_boot"]["first_open_refusal"],
        Value::Null,
        "{other}"
    );
    let log = "org/spongepowered/asm/logging/ILogger#log(Lorg/spongepowered/asm/logging/Level;Ljava/lang/String;[Ljava/lang/Object;)V";
    let fallback = |case: &str, report: Value| {
        assert_eq!(report["verdict"], "refused", "{case}: {report}");
        assert_eq!(
            report["unknown_host_calls"],
            json!([[stack, 1], [log, 1]]),
            "{case}: {report}"
        );
        let reason = format!("{stack}: unknown value from counted host call {stack} was used");
        assert_eq!(
            report["fabric_boot"]["first_open_refusal"], reason,
            "{case}: {report}"
        );
        assert_eq!(
            report["bridge_refusals"],
            json!([reason, format!("Mixin selection: {reason}")]),
            "{case}: {report}"
        );
    };
    for opts in ["-XX:MaxJavaStackTraceDepth=3", "-XX:-StackTraceInThrowable"] {
        fallback(opts, run(&jar, opts));
    }
    // The classes are defined by caller.jar, but a different provider declares Pretend.
    let foreign = rt.jar(
        "foreign.jar",
        json!({"schemaVersion":1,"id":"foreign","version":"1",
            "entrypoints":{"server":["demo.Main$Pretend"]}}),
        &[],
        vec![],
    );
    let wrong_owner = rt.launch_with(&cwd, &[&jar, &foreign], "server", &logging, "");
    assert_eq!(
        wrong_owner["unknown_host_calls"],
        json!([[stack, 1]]),
        "{wrong_owner}"
    );
    assert_eq!(
        wrong_owner["failed"].as_array().unwrap().len(),
        1,
        "{wrong_owner}"
    );

    // Same provider, stage, class and method, but a member declaration must still count.
    let member = fixture(CALLER_SCAN_PLUGIN, "demo.Main$Server::onInitializeServer");
    let denied = rt.launch_with(&cwd, &[&member], "server", &logging, "");
    assert_eq!(
        denied["unknown_host_calls"],
        json!([[stack, 1]]),
        "{denied}"
    );
    assert_eq!(denied["failed"].as_array().unwrap().len(), 1, "{denied}");

    for (case, src) in [
        (
            "stored",
            CALLER_SCAN_PLUGIN.replace(
                r#"name = new StringBuilder().append("Case-").append(select()).toString();"#,
                r#"String value = select(); name = new StringBuilder().append("Case-").append(value).toString();"#,
            ),
        ),
        (
            "indirect",
            CALLER_SCAN_PLUGIN.replace("first = new Builder().build()", "first = indirect()"),
        ),
        (
            "prefix",
            CALLER_SCAN_PLUGIN.replace("java.lang.Thread", "java.lang.Threads"),
        ),
        (
            "handler",
            CALLER_SCAN_PLUGIN
                .replace("select() {", "select() { try {")
                .replace(
                    "return result;",
                    "return result; } catch (RuntimeException e) { throw e; }",
                ),
        ),
    ] {
        fallback(case, run(&fixture(&src, server), ""));
    }

    // Supervised submission reaches the custom factory, which throws before
    // starting a worker. Selection logs that failure. The listing stays counted.
    let scheduled = CALLER_SCAN_PLUGIN.replace(
        "// SUBMIT",
        r#"static { pool.execute(() -> { throw new AssertionError("task ran"); }); }"#,
    );
    let report = run(&fixture(&scheduled, server), "");
    let execute = "java/util/concurrent/ThreadPoolExecutor#execute(Ljava/lang/Runnable;)V";
    let listing = "java/io/File#listFiles(Ljava/io/FileFilter;)[Ljava/io/File;";
    assert_eq!(report["verdict"], "refused", "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        json!([[listing, 1], [execute, 1]]),
        "{report}"
    );
    assert!(
        report["mixin"]["log"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| {
                line.as_str()
                    .is_some_and(|s| s.contains("AssertionError: factory called"))
            }),
        "{report}"
    );
    assert_eq!(report["bridge_refusals"], json!([]), "{report}");
}

/// The three diagnostics can name three different operations during one selection.
#[test]
fn fabric_boot_separates_the_file_epoch_caught_refusal_and_selection_error() {
    let work = work("boot-causes");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Main.java",
            "package demo; public class Main { public static void run() {} }",
        ),
        (
            "demo/Plug.java",
            &plugin(
                r#"
            try { int depth = Thread.currentThread().getStackTrace().length; }
            catch (Throwable ignored) {}
            Runtime.getRuntime().maxMemory();
            System.gc();
            throw new AssertionError("last error");
        "#,
                "return true;",
            ),
        ),
    ]);
    let jar = rt.jar(
        "boot.jar",
        json!({"schemaVersion":1,"id":"bootcauses","version":"1","mixins":["boot.mixins.json"],
               "entrypoints":{"main":["demo.Main::run"]}}),
        &["demo/Main", "demo/Plug"],
        vec![(
            "boot.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":[]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    let boot = &report["fabric_boot"];
    assert_eq!(report["verdict"], "refused", "{report}");
    assert_eq!(
        boot["before_open"],
        json!({"root_unknown":false,"cause":null})
    );
    assert_eq!(boot["after_open"]["root_unknown"], true, "{report}");
    assert_eq!(
        boot["after_open"]["cause"]["member"], "java/lang/System#gc()V",
        "{report}"
    );
    assert!(
        boot["first_open_refusal"]
            .as_str()
            .unwrap()
            .contains("java/lang/Thread#getStackTrace"),
        "{report}"
    );
    assert_eq!(boot["selection_failure"], report["failed"][0]);
    assert!(
        boot["selection_failure"]
            .as_str()
            .unwrap()
            .contains("last error"),
        "{report}"
    );
    assert_eq!(boot["after_entrypoints"], boot["after_open"]);
}

/// Mixin's `PluginHandle` catches any `Throwable` while it instantiates a plugin, logs it
/// and runs the config without the plugin, which would apply mixins the plugin vetoes. A
/// Decaf refusal there (H6 refuses `System.setOut`) must stop selection instead.
#[test]
fn refusal_mixin_swallows_while_loading_a_plugin_stops_the_launch() {
    let work = work("swallowed-plugin");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Worker.java",
            "package demo; public class Worker { public static int value() { return 1; } }",
        ),
        (
            "demo/Main.java",
            "package demo; public class Main { public static void run() { throw new AssertionError(\"entrypoint ran: \" + Worker.value()); } }",
        ),
        (
            "demo/VetoPlugin.java",
            r#"package demo;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class VetoPlugin implements IMixinConfigPlugin {
    public VetoPlugin() { System.setOut(null); }
    public void onLoad(String mixinPackage) {}
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return false; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
        ),
        (
            "demo/mixin/VetoedMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
@Mixin(demo.Worker.class)
public class VetoedMixin { /** @author d @reason t */ @Overwrite public static int value() { return 2; } }"#,
        ),
    ]);
    let jar = rt.jar(
        "swallowed-plugin.jar",
        json!({"schemaVersion":1,"id":"vetoplug","version":"1","mixins":["veto.mixins.json"],
               "entrypoints":{"main":["demo.Main::run"]}}),
        &[
            "demo/Main",
            "demo/Worker",
            "demo/VetoPlugin",
            "demo/mixin/VetoedMixin",
        ],
        vec![(
            "veto.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.VetoPlugin","mixins":["VetoedMixin"]}"#
                .to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    let boot = &report["fabric_boot"];
    let first = boot["first_open_refusal"].as_str().expect("caught refusal");
    assert!(first.contains("setOut"), "{report}");
    assert_eq!(boot["selection_failure"], report["failed"][0]);
    assert!(report["failed"][0].as_str().unwrap().contains(first));
    let failed = report["failed"].to_string();
    assert!(
        failed.contains("mixin config selection") && failed.contains("refused while selecting"),
        "{report}"
    );
    assert!(!failed.contains("entrypoint ran"), "{report}");
}

/// Collective's shape: the config plugin lives inside the config's own mixin package. On
/// Knot, Mixin loads it while selecting and enforces the package only for later loads. H5a's
/// mixin-package model refuses every load there, so with the real Mixin running the package
/// is Mixin's to enforce; a direct load of a mixin class still fails Mixin's own check.
#[test]
fn plugin_inside_its_mixin_package_loads() {
    let work = work("inner-plugin");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Worker.java",
            "package demo; public class Worker { public static int value() { return 1; } }",
        ),
        (
            "demo/Main.java",
            r#"package demo;
public class Main {
    public static String CONFIG;
    public static void run() {
        if (!"loaded demo.mixin".equals(CONFIG)) throw new AssertionError("plugin onLoad: " + CONFIG);
        if (Worker.value() != 2) throw new AssertionError("mixin not applied");
    }
    public static void direct() throws Exception {
        Class.forName("demo.mixin.KeepMixin");
    }
}"#,
        ),
        (
            "demo/mixin/plugin/InnerPlugin.java",
            r#"package demo.mixin.plugin;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class InnerPlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) { demo.Main.CONFIG = "loaded " + mixinPackage; }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
        ),
        (
            "demo/mixin/KeepMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
@Mixin(demo.Worker.class)
public class KeepMixin { /** @author d @reason t */ @Overwrite public static int value() { return 2; } }"#,
        ),
    ]);
    let jar = rt.jar(
        "inner-plugin.jar",
        json!({"schemaVersion":1,"id":"innerplug","version":"1","mixins":["inner.mixins.json"],
               "entrypoints":{"main":["demo.Main::run"],"direct":["demo.Main::direct"]}}),
        &[
            "demo/Main",
            "demo/Worker",
            "demo/mixin/plugin/InnerPlugin",
            "demo/mixin/KeepMixin",
        ],
        vec![(
            "inner.mixins.json",
            br#"{"required":true,"package":"demo.mixin","plugin":"demo.mixin.plugin.InnerPlugin","mixins":["KeepMixin"]}"#.to_vec(),
        )],
    );
    assert_clean(&rt.launch(&[&jar], "main", true, ""));
    // A direct load of the mixin class: Mixin's IllegalClassLoadError, refused and counted.
    let direct = rt.launch(&[&jar], "direct", true, "");
    assert_eq!(direct["verdict"], "refused", "{direct}");
    let calls = direct["unknown_host_calls"].to_string();
    assert!(calls.contains("demo/mixin/KeepMixin#<load>()V"), "{direct}");
}

// H7 review round: each of these started as a reviewer's probe of a silent wrong answer.

const PLUGIN_TEMPLATE: &str = r#"package demo;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class Plug implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) { ONLOAD }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { SHOULD }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#;

/// A config plugin with this `onLoad` body and `shouldApplyMixin` body.
fn plugin(on_load: &str, should_apply: &str) -> String {
    PLUGIN_TEMPLATE
        .replace("ONLOAD", on_load)
        .replace("SHOULD", should_apply)
}

const COUNT_TARGET: &str =
    "package demo; public class Target { public static int count() { return 5; } }";

/// The entrypoint reports what it saw by failing with it: `observed(report)` reads it back.
const OBSERVE: &str = r#"package demo; public class Observe { public static void run() {
    throw new AssertionError("OBSERVED count=" + Target.count());
} }"#;

/// `count()` answers 42 once woven.
const COUNT_MIXIN: &str = r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.Target.class)
public class OnlyMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#;

/// The text after `OBSERVED ` in the report's failures, or "" when no entrypoint ran.
fn observed(report: &Value) -> String {
    let failed = report["failed"].to_string();
    failed
        .split("OBSERVED ")
        .nth(1)
        .and_then(|rest| rest.split(" (at ").next())
        .map(|seen| seen.split(['"', '\\']).next().unwrap_or("").to_owned())
        .unwrap_or_default()
}

fn counted(report: &Value, class: &str) -> bool {
    report["unknown_host_calls"]
        .to_string()
        .contains(&format!("{class}#<load>()V"))
}

/// A plugin's `onLoad` loads a mod class that a left-out mixin (it also targets a game
/// class) targets. Fabric fails a `required` config with `MixinTargetAlreadyLoadedException`;
/// Decaf refuses the load, and the launch stops before any entrypoint. Without `required`,
/// Fabric runs the class unwoven, which Decaf cannot know is the same: every load counts.
#[test]
fn early_load_of_a_left_out_target_refuses_when_required() {
    let work = work("early-left");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        (
            "demo/Plug.java",
            &plugin("demo.Target.count();", "return true;"),
        ),
        (
            "demo/mixin/BothMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(value = demo.Target.class, targets = "net.minecraft.server.MinecraftServer")
public class BothMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true, require = 0)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
    ]);
    for required in [true, false] {
        let config = format!(
            r#"{{"required":{required},"package":"demo.mixin","plugin":"demo.Plug","mixins":["BothMixin"]}}"#
        );
        let jar = rt.jar(
            &format!("early-{required}.jar"),
            json!({"schemaVersion":1,"id":"early","version":"1","mixins":["early.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &[
                "demo/Target",
                "demo/Observe",
                "demo/Plug",
                "demo/mixin/BothMixin",
            ],
            vec![("early.mixins.json", config.into_bytes())],
        );
        let report = rt.launch(&[&jar], "main", true, "");
        assert!(counted(&report, "demo/Target"), "{report}");
        if required {
            assert_eq!(report["verdict"], "refused", "{report}");
            let failed = report["failed"].to_string();
            assert!(
                failed.contains("mixin config selection")
                    && failed.contains("MixinTargetAlreadyLoadedException"),
                "{report}"
            );
            assert_eq!(observed(&report), "", "{report}");
        } else {
            assert_eq!(observed(&report), "count=5", "{report}");
        }
    }
}

/// The same early load of a target Mixin itself weaves: Mixin's own check answers, as on
/// Fabric (a `required` config stops the launch; otherwise Mixin skips the loaded target).
#[test]
fn early_load_of_a_woven_target_follows_mixin() {
    let work = work("early-woven");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        (
            "demo/Plug.java",
            &plugin("demo.Target.count();", "return true;"),
        ),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    for required in [true, false] {
        let config = format!(
            r#"{{"required":{required},"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}}"#
        );
        let jar = rt.jar(
            &format!("early-{required}.jar"),
            json!({"schemaVersion":1,"id":"early","version":"1","mixins":["early.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &[
                "demo/Target",
                "demo/Observe",
                "demo/Plug",
                "demo/mixin/OnlyMixin",
            ],
            vec![("early.mixins.json", config.into_bytes())],
        );
        let report = rt.launch(&[&jar], "main", true, "");
        eprintln!("early woven required={required}: {report}");
        if required {
            assert_eq!(report["verdict"], "refused", "{report}");
            assert!(
                report["failed"]
                    .to_string()
                    .contains("mixin config selection"),
                "{report}"
            );
            assert_eq!(observed(&report), "", "{report}");
        } else {
            assert_eq!(observed(&report), "count=5", "{report}");
        }
    }
}

/// A mixin into a game library the parent loader supplies (Gson). Knot would weave it;
/// here the parent defines it, so the mixin is left out, the class is counted once when
/// selection ends and again on every load through the mod loader, never run silently.
#[test]
fn library_target_is_counted() {
    let work = work("library");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "lib/mixin/GsonMixin.java",
            r#"package lib.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(com.google.gson.JsonPrimitive.class)
public class GsonMixin {
    @Inject(method = "getAsString", at = @At("HEAD"), cancellable = true)
    private void woven(CallbackInfoReturnable<String> cir) { cir.setReturnValue("woven"); }
}"#,
        ),
        (
            "lib/Use.java",
            r#"package lib; public class Use { public static void run() {
    throw new AssertionError("OBSERVED gson=" + new com.google.gson.JsonPrimitive("plain").getAsString());
} }"#,
        ),
    ]);
    let jar = rt.jar(
        "lib.jar",
        json!({"schemaVersion":1,"id":"libmix","version":"1","mixins":["lib.mixins.json"],"entrypoints":{"main":["lib.Use::run"]}}),
        &["lib/Use", "lib/mixin/GsonMixin"],
        vec![(
            "lib.mixins.json",
            br#"{"required":true,"package":"lib.mixin","mixins":["GsonMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    assert_eq!(report["mixin"]["left_to_h5a"], 1, "{report}");
    assert_eq!(
        report["mixin"]["unwoven_library_targets"],
        json!(["com.google.gson.JsonPrimitive"]),
        "{report}"
    );
    assert!(
        counted(&report, "com/google/gson/JsonPrimitive"),
        "{report}"
    );
    assert_eq!(observed(&report), "gson=plain", "{report}");
}

/// A class a mod jar supplies is the mod's even in a `net.minecraft` package: Mixin weaves it.
#[test]
fn mod_class_in_a_game_package_weaves() {
    let work = work("mcpkg");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "net/minecraft/decafprobe/Owned.java",
            "package net.minecraft.decafprobe; public class Owned { public static int count() { return 5; } }",
        ),
        (
            "own/mixin/OwnedMixin.java",
            r#"package own.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(net.minecraft.decafprobe.Owned.class)
public class OwnedMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
        (
            "own/Use.java",
            r#"package own; public class Use { public static void run() {
    throw new AssertionError("OBSERVED owned=" + net.minecraft.decafprobe.Owned.count());
} }"#,
        ),
    ]);
    let jar = rt.jar(
        "mcpkg.jar",
        json!({"schemaVersion":1,"id":"mcpkg","version":"1","mixins":["own.mixins.json"],"entrypoints":{"main":["own.Use::run"]}}),
        &[
            "net/minecraft/decafprobe/Owned",
            "own/Use",
            "own/mixin/OwnedMixin",
        ],
        vec![(
            "own.mixins.json",
            br#"{"required":true,"package":"own.mixin","mixins":["OwnedMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    assert_eq!(report["mixin"]["left_to_h5a"], 0, "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    assert_eq!(observed(&report), "owned=42", "{report}");
}

/// A Fabric API class the shims lack is the game's, never an absent optional mod: the
/// mixin stays with H5a and the mod class it also targets counts on load.
#[test]
fn missing_fabric_api_target_is_left_to_h5a() {
    let work = work("fapi");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        (
            "demo/mixin/ApiMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(value = demo.Target.class, targets = "net.fabricmc.fabric.impl.decafprobe.Missing")
public class ApiMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true, require = 0)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
    ]);
    let jar = rt.jar(
        "fapi.jar",
        json!({"schemaVersion":1,"id":"fapi","version":"1","mixins":["fapi.mixins.json"],"entrypoints":{"main":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Observe", "demo/mixin/ApiMixin"],
        vec![(
            "fapi.mixins.json",
            br#"{"package":"demo.mixin","mixins":["ApiMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    assert_eq!(report["mixin"]["left_to_h5a"], 1, "{report}");
    assert!(counted(&report, "demo/Target"), "{report}");
    assert_eq!(observed(&report), "count=5", "{report}");
}

/// Friends&Foes uses Fabric's bundled MixinExtras 0.5.5. Only the exact
/// bootstrap method can enter through the parent class loader.
#[test]
fn pre_launch_invokes_only_the_builtin_mixinextras_init() {
    let work = work("pre-launch-mx");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let api = write(
        &work.0.join("PreLaunchEntrypoint.java"),
        "package net.fabricmc.loader.api.entrypoint; public interface PreLaunchEntrypoint { void onPreLaunch(); }",
    );
    javac(&[], &[api], &rt.classes);
    let root = rt.jar(
        "early.jar",
        json!({"schemaVersion":1,"id":"early","version":"1","mixins":["early.mixins.json"],
               "entrypoints":{"preLaunch":["com.llamalad7.mixinextras.MixinExtrasBootstrap::init",
               "com.llamalad7.mixinextras.MixinExtrasBootstrap::getVersion"]}}),
        &[],
        vec![(
            "early.mixins.json",
            br#"{"package":"early.mixin","mixins":[]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&root], "preLaunch", true, "");
    let failures = report["failed"].as_array().unwrap();
    assert_eq!(failures.len(), 1, "{report}");
    assert!(
        failures[0]
            .as_str()
            .unwrap()
            .contains("::getVersion: entrypoint class outside the selected mod set"),
        "{report}"
    );
}

/// A mod nests a newer MixinExtras. Fabric resolves `mixinextras` like any mod id, so the
/// newest copy would run; the host runs only 0.5.5 (Fabric Loader 0.20.1's), so the launch is refused.
#[test]
fn bundled_newer_mixinextras_refuses() {
    let work = work("mixinextras");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let fake = work.0.join("fakemx");
    fs::create_dir_all(&fake).unwrap();
    let src = write(
        &work
            .0
            .join("fakesrc/com/llamalad7/mixinextras/MixinExtrasBootstrap.java"),
        "package com.llamalad7.mixinextras; public class MixinExtrasBootstrap { public static String getVersion() { return \"0.9.0-probe\"; } public static void init() {} }",
    );
    javac(&[], &[src], &fake);
    let fake_jar = jar(
        json!({"schemaVersion":1,"id":"mixinextras","version":"0.9.0","provides":["com_github_llamalad7_mixinextras"]}),
        vec![(
            "com/llamalad7/mixinextras/MixinExtrasBootstrap.class",
            fs::read(fake.join("com/llamalad7/mixinextras/MixinExtrasBootstrap.class")).unwrap(),
        )],
    );
    rt.compile(&[(
        "mx/Use.java",
        r#"package mx; public class Use { public static void run() {
    throw new AssertionError("OBSERVED mixinextras=" + com.llamalad7.mixinextras.MixinExtrasBootstrap.getVersion());
} }"#,
    )]);
    for depends in [">=0.9.0", "*"] {
        let modjar = rt.jar(
            &format!("mx-{}.jar", depends.len()),
            json!({"schemaVersion":1,"id":"mxuser","version":"1","depends":{"mixinextras":depends},
                   "jars":[{"file":"META-INF/jars/mixinextras-fabric-0.9.0.jar"}],
                   "mixins":["mx.mixins.json"],"entrypoints":{"main":["mx.Use::run"]}}),
            &["mx/Use"],
            vec![
                (
                    "mx.mixins.json",
                    br#"{"required":true,"package":"mx.mixin","mixins":[]}"#.to_vec(),
                ),
                (
                    "META-INF/jars/mixinextras-fabric-0.9.0.jar",
                    fake_jar.clone(),
                ),
            ],
        );
        let report = rt.launch(&[&modjar], "main", true, "");
        assert_eq!(report["verdict"], "refused", "{report}");
        assert!(
            report
                .to_string()
                .contains("without its builtin mixinextras"),
            "{report}"
        );
        assert_eq!(observed(&report), "", "{report}");
    }
}

/// Fabric adds the builtin MixinExtras config at its place in mod-id order, not last.
#[test]
fn mixinextras_config_takes_its_mod_id_place() {
    let work = work("order-mx");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
    ]);
    let target = rt.jar(
        "target.jar",
        json!({"schemaVersion":1,"id":"target","version":"1","entrypoints":{"main":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Observe"],
        vec![],
    );
    let mut jars = vec![target];
    for id in ["aaa", "zzz"] {
        let config = format!("{id}.mixins.json");
        jars.push(rt.jar(
            &format!("{id}.jar"),
            json!({"schemaVersion":1,"id":id,"version":"1","mixins":[config.clone()]}),
            &[],
            vec![(
                config.as_str(),
                format!(r#"{{"package":"{id}.mixin","mixins":[]}}"#).into_bytes(),
            )],
        ));
    }
    let paths: Vec<&Path> = jars.iter().map(PathBuf::as_path).collect();
    let report = rt.launch(&paths, "main", true, "");
    assert_eq!(
        report["mixin"]["config_order"],
        json!(["aaa", "mixinextras", "zzz"]),
        "{report}"
    );
}

/// Alpha weaves Target only if its plugin runs first. Keep the jars and rewrite cache
/// fixed while moving the plugins and the loader's own MixinExtras config.
#[test]
fn fabric_load_late_orders_mixin_plugins_with_a_shared_cache() {
    let work = work("load-late");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
        (
            "demo/Main.java",
            r#"package demo;
public class Main {
    public static String order = "", late;
    public static boolean keep;
    public static void run() {
        throw new AssertionError("OBSERVED " + order + "/" + late + "/" + Target.count());
    }
}"#,
        ),
        (
            "demo/Plug.java",
            &plugin(
                r#"Main.keep = Main.order.isEmpty();
               Main.order += "a";
               Main.late = System.getProperty("fabric.debug.loadLate");"#,
                "return Main.keep;",
            ),
        ),
        (
            "demo/Other.java",
            &plugin(r#"Main.order += "z";"#, "return true;").replace("class Plug ", "class Other "),
        ),
    ]);
    let target = rt.jar(
        "target.jar",
        json!({"schemaVersion":1,"id":"target","version":"1","entrypoints":{"main":["demo.Main::run"]}}),
        &["demo/Main", "demo/Target"],
        vec![],
    );
    let alpha = rt.jar(
        "alpha.jar",
        json!({"schemaVersion":1,"id":"alpha","version":"1","mixins":["alpha.json"]}),
        &["demo/Plug", "demo/mixin/OnlyMixin"],
        vec![("alpha.json",
            br#"{"required":true,"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}"#.to_vec())],
    );
    let zeta = rt.jar(
        "zeta.jar",
        json!({"schemaVersion":1,"id":"zeta","version":"1","mixins":["zeta.json"]}),
        &["demo/Other"],
        vec![(
            "zeta.json",
            br#"{"required":true,"package":"zeta.mixin","plugin":"demo.Other","mixins":[]}"#
                .to_vec(),
        )],
    );
    let cwd = work.0.join("cwd");
    fs::create_dir(&cwd).unwrap();
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let cache = work.0.join("cache");
    let opts = format!("-Ddecaf.rewrite.cache={}", cache.display());
    for (value, ids, order, count) in [
        ("missing", ["alpha", "mixinextras", "zeta"], "az", 42),
        ("alpha", ["mixinextras", "zeta", "alpha"], "za", 5),
        (
            "alpha,mixinextras",
            ["zeta", "alpha", "mixinextras"],
            "za",
            5,
        ),
        ("missing", ["alpha", "mixinextras", "zeta"], "az", 42),
    ] {
        let (report, _, _) = rt.run_output(
            &cwd,
            &[&target, &zeta, &alpha],
            "main",
            &parent,
            &opts,
            &["--fabric-load-late", value],
        );
        assert_eq!(report["mixin"]["config_order"], json!(ids), "{report}");
        assert_eq!(
            observed(&report),
            format!("{order}/{value}/{count}"),
            "{report}"
        );
        assert_eq!(report["unknown_host_call_count"], 0, "{report}");
        assert!(!cache_files(&cache).is_empty(), "nothing cached: {report}");
    }
}

/// ClientGameTestMixinConfigPlugin tests presence, while Formations
/// reads the development property with an explicit default. Only the
/// selected production profile specifies that these keys are absent.
#[test]
fn production_client_properties_during_selection() {
    let work = work("production-client");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Main.java",
            r#"package demo;
public class Main {
    static boolean selected;
    public static void run() {
        if (!selected) throw new AssertionError("plugin did not run");
    }
    public static void other() { System.getProperty("fabric.gameJarPath.client"); }
    public static void write() { System.setProperty("fabric.development", "true"); }
}"#,
        ),
        (
            "demo/Plug.java",
            &plugin(
                r#"Main.selected = System.getProperty("fabric.client.gametest") == null
                && "false".equals(System.getProperty("fabric.development", "false"));"#,
                "return true;",
            ),
        ),
    ]);
    let jar = rt.jar(
        "client.jar",
        json!({"schemaVersion":1,"id":"clientprobe","version":"1","environment":"client",
            "entrypoints":{"main":["demo.Main::run"],"client":["demo.Main::other","demo.Main::write"]},
            "mixins":[{"environment":"client","config":"probe.json"},{"environment":"server","config":"absent.json"}]}),
        &["demo/Main", "demo/Plug"],
        vec![("probe.json", br#"{"required":true,"package":"probe.mixin","plugin":"demo.Plug","mixins":[]}"#.to_vec())],
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let opts = format!("-Ddecaf.rewrite.cache={}", work.0.join("cache").display());
    for enabled in [false, true, false] {
        let flags: &[&str] = if enabled {
            &["--fabric-production-client"]
        } else {
            &[]
        };
        let (r, _, _) = rt.run_output(&work.0, &[&jar], "fabric-client", &parent, &opts, flags);
        assert_eq!(r["booted"], enabled, "{r}");
        if enabled {
            assert_eq!(
                r["fabric_client_unset"],
                json!(["fabric.development", "fabric.client.gametest"])
            );
            assert_eq!(r["entrypoint_stages"], json!(["main", "client", "client"]));
            assert_eq!(
                r["mixin"]["config_order"],
                json!(["clientprobe", "mixinextras"])
            );
            assert_eq!(r["failed"].as_array().unwrap().len(), 2, "{r}");
            assert!(
                r["failed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|s| s.as_str().unwrap().starts_with("client ")),
                "{r}"
            );
            assert_eq!(r["unknown_host_call_count"], 2, "{r}");
        } else {
            assert!(
                r["fabric_boot"]["selection_failure"]
                    .to_string()
                    .contains("getProperty"),
                "{r}"
            );
        }
    }
}

/// Only the mixin jar changes between launches that share one rewrite cache: each launch
/// must run its own weave.
#[test]
fn rewrite_cache_follows_the_mixin_jar() {
    let work = work("cache-mixin");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
    ]);
    let target = rt.jar(
        "target.jar",
        json!({"schemaVersion":1,"id":"target","version":"1","entrypoints":{"main":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Observe"],
        vec![],
    );
    let cache = work.0.join("rewrite-cache");
    let opts = format!("-Ddecaf.rewrite.cache={}", cache.display());
    for value in [42, 43, 42] {
        let dir = work.0.join(format!("mx{value}"));
        fs::create_dir_all(&dir).unwrap();
        let src = write(
            &work.0.join(format!("src{value}/m/mixin/V.java")),
            &format!(
                r#"package m.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.Target.class)
public class V {{
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) {{ cir.setReturnValue({value}); }}
}}"#
            ),
        );
        let mut cp: Vec<&Path> = rt.libs.iter().map(PathBuf::as_path).collect();
        cp.push(&rt.fixture);
        javac(&["-cp", &class_path(&cp)], &[src], &dir);
        let mixjar = work.0.join(format!("mix{value}.jar"));
        fs::write(
            &mixjar,
            jar(
                json!({"schemaVersion":1,"id":"mixer","version":"1","depends":{"target":"*"},"mixins":["m.mixins.json"]}),
                vec![
                    ("m/mixin/V.class", fs::read(dir.join("m/mixin/V.class")).unwrap()),
                    (
                        "m.mixins.json",
                        br#"{"required":true,"package":"m.mixin","mixins":["V"]}"#.to_vec(),
                    ),
                ],
            ),
        )
        .unwrap();
        let report = rt.launch(&[&target, &mixjar], "main", true, &opts);
        assert_eq!(observed(&report), format!("count={value}"), "{report}");
        assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    }
}

/// A mixin makes a mod class implement `Collection`, and merged code calls
/// `this.parallelStream()`. H6's rewrite must treat it like a class whose own bytes
/// implement `Collection`: both run the same way.
#[test]
fn h6_sees_the_woven_hierarchy() {
    let work = work("h6-hierarchy");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/Bag.java",
            r#"package demo;
public class Bag {
    public static String SEEN = "unset";
    public java.util.List<String> items = new java.util.ArrayList<>();
    public Bag() { for (int i = 0; i < 20000; i++) items.add("x" + i); }
    public void run() {}
}"#,
        ),
        (
            "demo/Bag2.java",
            r#"package demo;
public class Bag2 extends java.util.AbstractList<String> {
    public static String SEEN = "unset";
    public String get(int i) { return "x" + i; }
    public int size() { return 20000; }
    public void run() {
        java.util.Set<String> names = java.util.concurrent.ConcurrentHashMap.newKeySet();
        this.parallelStream().forEach(s -> names.add(Thread.currentThread().getName()));
        SEEN = new java.util.TreeSet<>(names).toString();
    }
}"#,
        ),
        (
            "demo/mixin/BagMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(demo.Bag.class)
public abstract class BagMixin implements java.util.Collection<String> {
    @Shadow public java.util.List<String> items;
    public int size() { return items.size(); }
    public boolean isEmpty() { return items.isEmpty(); }
    public boolean contains(Object o) { return items.contains(o); }
    public java.util.Iterator<String> iterator() { return items.iterator(); }
    public Object[] toArray() { return items.toArray(); }
    public <T> T[] toArray(T[] a) { return items.toArray(a); }
    public boolean add(String s) { return items.add(s); }
    public boolean remove(Object o) { return items.remove(o); }
    public boolean containsAll(java.util.Collection<?> c) { return items.containsAll(c); }
    public boolean addAll(java.util.Collection<? extends String> c) { return items.addAll(c); }
    public boolean removeAll(java.util.Collection<?> c) { return items.removeAll(c); }
    public boolean retainAll(java.util.Collection<?> c) { return items.retainAll(c); }
    public void clear() { items.clear(); }
    @Inject(method = "run", at = @At("HEAD"))
    private void probe(CallbackInfo ci) {
        java.util.Set<String> names = java.util.concurrent.ConcurrentHashMap.newKeySet();
        this.parallelStream().forEach(s -> names.add(Thread.currentThread().getName()));
        demo.Bag.SEEN = new java.util.TreeSet<>(names).toString();
    }
}"#,
        ),
        (
            "demo/Use.java",
            r#"package demo; public class Use { public static void run() {
    new Bag().run(); new Bag2().run();
    throw new AssertionError("OBSERVED woven=" + Bag.SEEN + " plain=" + Bag2.SEEN);
} }"#,
        ),
    ]);
    let jar = rt.jar(
        "par.jar",
        json!({"schemaVersion":1,"id":"par","version":"1","mixins":["par.mixins.json"],"entrypoints":{"main":["demo.Use::run"]}}),
        &["demo/Bag", "demo/Bag2", "demo/Use", "demo/mixin/BagMixin"],
        vec![(
            "par.mixins.json",
            br#"{"required":true,"package":"demo.mixin","mixins":["BagMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    let seen = observed(&report);
    let (woven, plain) = seen
        .strip_prefix("woven=")
        .and_then(|rest| rest.split_once(" plain="))
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(woven, plain, "{report}");
}

/// A handler body Mixin merges into a mod class passes H6 like the mod's own code: its
/// file read gets the same sandbox answer as the same read in the class itself.
#[test]
fn injected_body_is_sandboxed_like_mod_code() {
    let work = work("sandboxed");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let read = r#"try (var in = new java.io.FileInputStream("/etc/hostname")) { return in.read(); } catch (java.io.IOException e) { return -2; }"#;
    rt.compile(&[
        (
            "demo/Target.java",
            &format!(
                "package demo; public class Target {{ public static int count() {{ return 5; }} public static int own() {{ {read} }} }}"
            ),
        ),
        (
            "demo/Observe.java",
            r#"package demo; public class Observe {
    public static void woven() { throw new AssertionError("OBSERVED " + Target.count()); }
    public static void own() { throw new AssertionError("OBSERVED " + Target.own()); }
}"#,
        ),
        (
            "demo/mixin/FileMixin.java",
            &format!(
                r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.Target.class)
public class FileMixin {{
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) {{ cir.setReturnValue(read()); }}
    private static int read() {{ {read} }}
}}"#
            ),
        ),
    ]);
    let jar = rt.jar(
        "sbx.jar",
        json!({"schemaVersion":1,"id":"sbx","version":"1","mixins":["sbx.mixins.json"],
               "entrypoints":{"woven":["demo.Observe::woven"],"own":["demo.Observe::own"]}}),
        &["demo/Target", "demo/Observe", "demo/mixin/FileMixin"],
        vec![(
            "sbx.mixins.json",
            br#"{"required":true,"package":"demo.mixin","mixins":["FileMixin"]}"#.to_vec(),
        )],
    );
    let woven = rt.launch(&[&jar], "woven", true, "");
    let own = rt.launch(&[&jar], "own", true, "");
    assert_eq!(woven["mixin"]["woven_classes"], 1, "{woven}");
    assert_eq!(
        woven["bridge_refusals"], own["bridge_refusals"],
        "{woven}\n{own}"
    );
    assert_eq!(
        woven["unknown_host_calls"], own["unknown_host_calls"],
        "{woven}\n{own}"
    );
    assert_eq!(observed(&woven), observed(&own), "{woven}\n{own}");
    // Whatever the sandbox answers, it is not the real file, and it is not a guess either:
    // /etc/hostname is outside every modelled directory and nothing seeded it, so the
    // session's model cannot know whether it exists. JDK's FileNotFoundException message
    // comes from the OS, so the open is counted (docs/hotspot/sandbox.md, "File streams"),
    // never answered as missing.
    assert_ne!(
        woven["bridge_refusals"].to_string() + &woven["unknown_host_calls"].to_string(),
        "[][]",
        "{woven}"
    );
    assert!(
        woven["unknown_host_calls"]
            .to_string()
            .contains("java/io/FileInputStream#<init>"),
        "{woven}"
    );
}

/// A plugin's `shouldApplyMixin` decides from a counted call: which mixins apply is unknown,
/// so every class a kept mixin targets counts on every load.
///
/// Use a counted primitive for the decision. Date() now reads the live JVM
/// clock. A counted reference would instead refuse at the point of use.
#[test]
fn plugin_decision_from_a_counted_call_counts_the_targets() {
    let work = work("placeholder");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        (
            "demo/Plug.java",
            &plugin("", r#"return Math.random() != 0;"#),
        ),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    let jar = rt.jar(
        "cp.jar",
        json!({"schemaVersion":1,"id":"cp","version":"1","mixins":["cp.mixins.json"],"entrypoints":{"main":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Observe", "demo/Plug", "demo/mixin/OnlyMixin"],
        vec![(
            "cp.mixins.json",
            br#"{"required":true,"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}"#
                .to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    assert_eq!(report["mixin"]["selection_counted"], true, "{report}");
    assert!(
        report["unknown_host_calls"]
            .to_string()
            .contains("java/lang/Math#random()D"),
        "{report}"
    );
    assert!(counted(&report, "demo/Target"), "{report}");
}

/// A plugin's `shouldApplyMixin` reads a counted reference call: `Integer.getInteger` answers
/// a #705 placeholder, which the sandbox refuses where it would reach the plugin, naming the
/// call (the interpreter refuses the same call at the plugin's `!= null`). Mixin's selection
/// is then unknown, so the launch stops there, before any entrypoint, and weaves nothing.
#[test]
fn plugin_decision_from_a_placeholder_refuses_the_selection() {
    let work = work("placeholder-refused");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        (
            "demo/Plug.java",
            &plugin(
                "",
                // Launch-/JVM-cached `(b3)` property (`io.netty.allocator.maxOrder`): counted on both runtimes.
                r#"return Integer.getInteger("io.netty.allocator.maxOrder") != null;"#,
            ),
        ),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    let jar = rt.jar(
        "cp.jar",
        json!({"schemaVersion":1,"id":"cp","version":"1","mixins":["cp.mixins.json"],"entrypoints":{"main":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Observe", "demo/Plug", "demo/mixin/OnlyMixin"],
        vec![(
            "cp.mixins.json",
            br#"{"required":true,"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}"#
                .to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    const CALL: &str = "java/lang/Integer#getInteger(Ljava/lang/String;)Ljava/lang/Integer;";
    let refusal = format!("{CALL}: unknown value from counted host call {CALL} was used");
    assert_eq!(report["verdict"], "refused", "{report}");
    assert_eq!(
        report["failed"],
        json!([format!(
            "mixin config selection: decaf.rt.Refused: {refusal}"
        )]),
        "{report}"
    );
    let boot = &report["fabric_boot"];
    assert_eq!(boot["first_open_refusal"], refusal);
    assert_eq!(boot["selection_failure"], report["failed"][0]);
    assert_eq!(boot["after_open"], boot["after_entrypoints"]);
    assert_eq!(report["bridge_refusals"], json!([refusal]), "{report}");
    assert!(
        report["unknown_host_calls"].to_string().contains(CALL),
        "{report}"
    );
    assert_eq!(report["mixin"]["woven_classes"], 0, "{report}");
    assert_eq!(observed(&report), "", "{report}");
}

/// Two mods inject HEAD into one method: the order the jars are given in must not change
/// the result (Fabric adds configs in mod-id order, then Mixin sorts by priority).
#[test]
fn cross_mod_injection_order_ignores_jar_order() {
    let work = work("order");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mut sources = vec![
        (
            "demo/Target.java".to_string(),
            r#"package demo; public class Target {
    public static final java.util.List<String> LOG = new java.util.ArrayList<>();
    public static void work() { LOG.add("body"); } }"#
                .to_string(),
        ),
        (
            "demo/Use.java".to_string(),
            r#"package demo; public class Use { public static void run() {
    Target.work(); throw new AssertionError("OBSERVED order=" + Target.LOG); } }"#
                .to_string(),
        ),
    ];
    let mods = [("aaa", 1000), ("zzz", 1000), ("mmm", 900), ("bbb", 1100)];
    for (id, priority) in mods {
        sources.push((
            format!("{id}/mixin/H.java"),
            format!(
                r#"package {id}.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(value = demo.Target.class, priority = {priority})
public class H {{
    @Inject(method = "work", at = @At("HEAD"))
    private static void h(CallbackInfo ci) {{ demo.Target.LOG.add("{id}@{priority}"); }}
}}"#
            ),
        ));
    }
    let refs: Vec<(&str, &str)> = sources
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    rt.compile(&refs);
    let target = rt.jar(
        "target.jar",
        json!({"schemaVersion":1,"id":"target","version":"1","entrypoints":{"main":["demo.Use::run"]}}),
        &["demo/Target", "demo/Use"],
        vec![],
    );
    let jars: Vec<PathBuf> = mods
        .iter()
        .map(|(id, _)| {
            let config = format!("{id}.mixins.json");
            let class = format!("{id}/mixin/H");
            rt.jar(
                &format!("{id}.jar"),
                json!({"schemaVersion": 1, "id": id, "version":"1","depends":{"target":"*"},"mixins":[config.clone()]}),
                &[class.as_str()],
                vec![(
                    config.as_str(),
                    format!(r#"{{"required":true,"package":"{id}.mixin","mixins":["H"]}}"#)
                        .into_bytes(),
                )],
            )
        })
        .collect();
    let forward: Vec<&Path> = std::iter::once(target.as_path())
        .chain(jars.iter().map(PathBuf::as_path))
        .collect();
    let reverse: Vec<&Path> = jars
        .iter()
        .rev()
        .map(PathBuf::as_path)
        .chain(std::iter::once(target.as_path()))
        .collect();
    let first = rt.launch(&forward, "main", true, "");
    let second = rt.launch(&reverse, "main", true, "");
    eprintln!("order: {}", observed(&first));
    assert!(observed(&first).starts_with("order=["), "{first}");
    assert_eq!(observed(&first), observed(&second), "{first}\n{second}");
}

/// A broken `@Shadow`: a `required` config fails the class (refused and counted), and
/// without `required` Mixin logs and skips the mixin, exactly as on Fabric.
#[test]
fn broken_shadow_follows_required() {
    let work = work("shadow");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        (
            "demo/mixin/Bad.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.Target.class)
public class Bad {
    @Shadow private static int missing;
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(missing + 42); }
}"#,
        ),
    ]);
    for required in [false, true] {
        let config =
            format!(r#"{{"required":{required},"package":"demo.mixin","mixins":["Bad"]}}"#);
        let jar = rt.jar(
            &format!("shadow-{required}.jar"),
            json!({"schemaVersion":1,"id":"shadow","version":"1","mixins":["shadow.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &["demo/Target", "demo/Observe", "demo/mixin/Bad"],
            vec![("shadow.mixins.json", config.into_bytes())],
        );
        let report = rt.launch(&[&jar], "main", true, "");
        eprintln!("shadow required={required}: {report}");
        if required {
            assert_eq!(report["verdict"], "refused", "{report}");
            assert!(counted(&report, "demo/Target"), "{report}");
        } else {
            assert_eq!(observed(&report), "count=5", "{report}");
            assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
        }
    }
}

// H7 re-check: the rewrite cache and H6's hierarchy against a weave.

/// The rewrite cache files in `dir`, with their inodes: a file a launch rewrote gets a new one.
fn cache_files(dir: &Path) -> Vec<(String, u64)> {
    use std::os::unix::fs::MetadataExt;
    let mut out: Vec<(String, u64)> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".jarcache"))
                .map(|e| {
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        e.metadata().unwrap().ino(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// The recorded dependencies and entry keys of every rewrite cache file in `dir`
/// (`RewriteCache.JarCache.flush`'s layout), for failure messages.
fn cache_contents(dir: &Path) -> String {
    let mut out = String::new();
    for (name, _) in cache_files(dir) {
        let bytes = fs::read(dir.join(&name)).unwrap();
        let int = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let short = |at: usize| u16::from_be_bytes(bytes[at..at + 2].try_into().unwrap()) as usize;
        let format = int(0);
        let mut at = 4;
        let deps = int(at);
        at += 4;
        out += &format!("{name}:\n");
        for _ in 0..deps {
            let n = short(at);
            let key = String::from_utf8_lossy(&bytes[at + 2..at + 2 + n]).into_owned();
            at += 2 + n;
            let v = short(at);
            let value = String::from_utf8_lossy(&bytes[at + 2..at + 2 + v]).into_owned();
            at += 2 + v;
            out += &format!("  dep {key} = {value}\n");
        }
        let count = int(at);
        at += 4;
        for _ in 0..count {
            let n = short(at);
            let key = String::from_utf8_lossy(&bytes[at + 2..at + 2 + n]).into_owned();
            at += 2 + n;
            if format >= 0x4843_3604 {
                at += 32; // original-class SHA-256 digest
            }
            let size = int(at);
            at += 4 + size;
            out += &format!("  entry {} ({size} bytes)\n", key.replace('\n', " | "));
        }
    }
    out
}

/// A jar whose `demo.Bag` becomes a `Collection` only through a mixin, and whose `demo.Use`
/// calls `bag.parallelStream()` on it (compiled against an interface-injected `Bag`, as Loom
/// does). Entrypoint `a` constructs a `Bag` first, so it is woven before `Use` is rewritten;
/// `b` loads `Use` first. `client_only` puts the mixin in the config's `client` list.
fn collection_jar(rt: &Runtime, work: &Work, client_only: bool) -> PathBuf {
    rt.compile(&[
        ("demo/Bag.java", BAG),
        ("demo/mixin/BagMixin.java", &bag_mixin("BagMixin", false)),
    ]);
    let list = if client_only { "client" } else { "mixins" };
    bag_jar(
        rt,
        work,
        &format!("collection-{client_only}.jar"),
        &format!(r#"{{"required":true,"package":"demo.mixin","{list}":["BagMixin"]}}"#),
        &["demo/Bag", "demo/mixin/BagMixin"],
    )
}

const BAG: &str = r#"package demo;
public class Bag {
    public java.util.List<String> items = new java.util.ArrayList<>();
    public Bag() { for (int i = 0; i < 20000; i++) items.add("x" + i); }
}"#;

/// A mixin named `class` that makes `demo.Bag` a `Collection`. With `own_stream` it also
/// declares `parallelStream()`, as a sequential stream, so no call reaches the JDK default.
fn bag_mixin(class: &str, own_stream: bool) -> String {
    let stream = if own_stream {
        "    public java.util.stream.Stream<String> parallelStream() { return items.stream(); }\n"
    } else {
        ""
    };
    format!(
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
@Mixin(demo.Bag.class)
public abstract class {class} implements java.util.Collection<String> {{
    @Shadow public java.util.List<String> items;
    public int size() {{ return items.size(); }}
    public boolean isEmpty() {{ return items.isEmpty(); }}
    public boolean contains(Object o) {{ return items.contains(o); }}
    public java.util.Iterator<String> iterator() {{ return items.iterator(); }}
    public Object[] toArray() {{ return items.toArray(); }}
    public <T> T[] toArray(T[] a) {{ return items.toArray(a); }}
    public boolean add(String s) {{ return items.add(s); }}
    public boolean remove(Object o) {{ return items.remove(o); }}
    public boolean containsAll(java.util.Collection<?> c) {{ return items.containsAll(c); }}
    public boolean addAll(java.util.Collection<? extends String> c) {{ return items.addAll(c); }}
    public boolean removeAll(java.util.Collection<?> c) {{ return items.removeAll(c); }}
    public boolean retainAll(java.util.Collection<?> c) {{ return items.retainAll(c); }}
    public void clear() {{ items.clear(); }}
{stream}}}"#
    )
}

/// The classes that read `demo.Bag`, compiled against a `Bag` that already is a
/// `Collection`, as a mod is compiled against its own mixin's interface. `Use` calls
/// `b.parallelStream()` and `Sub extends Bag` calls `super.parallelStream()`; each answers
/// the names of the threads the stream ran on. Entrypoints: `StartA` and `StartB` run `Use`
/// (`StartB` loads `Use` before `Bag`), `StartC` and `StartD` run `Sub` (`StartD` loads `Bag`
/// first; `StartC` rewrites `Sub` before its superclass is woven). `StartH` and `StartI` take
/// `parallelStream` as a bound (`b::parallelStream`) and an unbound (`Bag::parallelStream`)
/// method reference.
fn bag_readers(work: &Work) -> PathBuf {
    let stub_src = work.0.join("stubsrc");
    let stub_out = work.0.join("stubout");
    if stub_out.join("demo/StartI.class").is_file() {
        return stub_out;
    }
    fs::create_dir_all(&stub_out).unwrap();
    let threads = |stream: &str| {
        format!(
            r#"java.util.Set<String> names = java.util.concurrent.ConcurrentHashMap.newKeySet();
        {stream}.forEach(s -> names.add(Thread.currentThread().getName()));
        return new java.util.TreeSet<>(names).toString();"#
        )
    };
    let files = vec![
        write(
            &stub_src.join("demo/Bag.java"),
            "package demo; public class Bag extends java.util.AbstractCollection<String> { public Bag() {} public java.util.Iterator<String> iterator() { return null; } public int size() { return 0; } }",
        ),
        write(
            &stub_src.join("demo/Use.java"),
            &format!(
                r#"package demo; public class Use {{
    public static void prepare() {{}}
    public static String go(Bag b) {{
        if (!(((Object) b) instanceof java.util.Collection)) return "not-collection";
        {}
    }}
}}"#,
                threads("b.parallelStream()")
            ),
        ),
        write(
            &stub_src.join("demo/Sub.java"),
            &format!(
                r#"package demo; public class Sub extends Bag {{
    public String go() {{
        if (!(((Object) this) instanceof java.util.Collection)) return "not-collection";
        {}
    }}
}}"#,
                threads("super.parallelStream()")
            ),
        ),
        write(
            &stub_src.join("demo/StartA.java"),
            r#"package demo; public class StartA { public static void run() {
    throw new AssertionError("OBSERVED " + Use.go(new Bag()));
} }"#,
        ),
        write(
            &stub_src.join("demo/StartB.java"),
            r#"package demo; public class StartB { public static void run() {
    Use.prepare();
    throw new AssertionError("OBSERVED " + Use.go(new Bag()));
} }"#,
        ),
        write(
            &stub_src.join("demo/StartC.java"),
            r#"package demo; public class StartC { public static void run() {
    throw new AssertionError("OBSERVED " + new Sub().go());
} }"#,
        ),
        write(
            &stub_src.join("demo/StartD.java"),
            r#"package demo; public class StartD { public static void run() {
    new Bag();
    throw new AssertionError("OBSERVED " + new Sub().go());
} }"#,
        ),
        write(
            &stub_src.join("demo/Refs.java"),
            &format!(
                r#"package demo; public class Refs {{
    public static String bound(Bag b) {{
        if (!(((Object) b) instanceof java.util.Collection)) return "not-collection";
        java.util.function.Supplier<java.util.stream.Stream<String>> sup = b::parallelStream;
        {}
    }}
    public static String unbound(Bag b) {{
        if (!(((Object) b) instanceof java.util.Collection)) return "not-collection";
        java.util.function.Function<Bag, java.util.stream.Stream<String>> f = Bag::parallelStream;
        {}
    }}
}}"#,
                threads("sup.get()"),
                threads("f.apply(b)")
            ),
        ),
        write(
            &stub_src.join("demo/StartH.java"),
            r#"package demo; public class StartH { public static void run() {
    throw new AssertionError("OBSERVED " + Refs.bound(new Bag()));
} }"#,
        ),
        write(
            &stub_src.join("demo/StartI.java"),
            r#"package demo; public class StartI { public static void run() {
    throw new AssertionError("OBSERVED " + Refs.unbound(new Bag()));
} }"#,
        ),
    ];
    javac(&[], &files, &stub_out);
    stub_out
}

/// A jar of the `bag_readers`, the compiled `classes` (`demo/Bag`, mixins, a plugin) and
/// `config` as `par.mixins.json`, with entrypoints `a` to `d` (`StartA` to `StartD`).
fn bag_jar(rt: &Runtime, work: &Work, file: &str, config: &str, classes: &[&str]) -> PathBuf {
    bag_jar_with(rt, work, file, config, classes, Vec::new(), &[])
}

/// `bag_jar` plus `extra` jar entries and `entrypoints` (stage, class).
fn bag_jar_with(
    rt: &Runtime,
    work: &Work,
    file: &str,
    config: &str,
    classes: &[&str],
    extra: Vec<(String, Vec<u8>)>,
    entrypoints: &[(&str, &str)],
) -> PathBuf {
    let readers = bag_readers(work);
    let mut entries: Vec<(String, Vec<u8>)> = [
        "demo/Use",
        "demo/Sub",
        "demo/Refs",
        "demo/StartA",
        "demo/StartB",
        "demo/StartC",
        "demo/StartD",
        "demo/StartH",
        "demo/StartI",
    ]
    .iter()
    .map(|c| {
        (
            format!("{c}.class"),
            fs::read(readers.join(format!("{c}.class"))).unwrap(),
        )
    })
    .collect();
    entries.extend(classes.iter().map(|c| rt.class(c)));
    entries.push(("par.mixins.json".into(), config.as_bytes().to_vec()));
    entries.extend(extra);
    let files: Vec<(&str, Vec<u8>)> = entries
        .iter()
        .map(|(n, b)| (n.as_str(), b.clone()))
        .collect();
    let mut stages = serde_json::Map::new();
    for (stage, class) in [
        ("a", "StartA"),
        ("b", "StartB"),
        ("c", "StartC"),
        ("d", "StartD"),
        ("h", "StartH"),
        ("i", "StartI"),
    ]
    .iter()
    .chain(entrypoints)
    {
        stages.insert(stage.to_string(), json!([format!("demo.{class}::run")]));
    }
    let path = work.0.join(file);
    fs::write(
        &path,
        jar(
            json!({"schemaVersion":1,"id":"par","version":"1","mixins":["par.mixins.json"],"entrypoints":stages}),
            files,
        ),
    )
    .unwrap();
    path
}

/// The answer a launch gave for `bag.parallelStream()`: real worker threads are the silent
/// wrong answer (the interpreter models the stream sequentially and counts it).
fn assert_stream_not_real(report: &Value) {
    assert!(
        !report["failed"].to_string().contains("ForkJoinPool"),
        "{report}"
    );
    assert_ne!(report["unknown_host_calls"], json!([]), "{report}");
}

/// A cache primed by a launch without the weave (the server side of a client-only mixin, or
/// H5a without Mixin) is never served to a launch with it: the weave context names the file.
#[test]
fn rewrite_cache_never_serves_another_weave() {
    let work = work("stale-weave");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let client_only = collection_jar(&rt, &work, true);
    let cache = work.0.join("cache-side");
    let opts = format!("-Ddecaf.rewrite.cache={}", cache.display());
    rt.launch(&[&client_only], "a", true, &opts);
    let primed = cache_files(&cache);
    let client = rt.launch(&[&client_only], "a,client", true, &opts);
    assert_stream_not_real(&client);
    assert!(
        cache_files(&cache).len() > primed.len(),
        "the client launch wrote no file of its own"
    );
    let fresh = rt.launch(
        &[&client_only],
        "a,client",
        true,
        "-Ddecaf.rewrite.cache=off",
    );
    assert_eq!(observed(&client), observed(&fresh), "{client}\n{fresh}");

    let both = collection_jar(&rt, &work, false);
    let cache = work.0.join("cache-mixin");
    let opts = format!("-Ddecaf.rewrite.cache={}", cache.display());
    rt.launch(&[&both], "a", false, &opts);
    let woven = rt.launch(&[&both], "a", true, &opts);
    assert_stream_not_real(&woven);
    let fresh = rt.launch(&[&both], "a", true, "-Ddecaf.rewrite.cache=off");
    assert_eq!(observed(&woven), observed(&fresh), "{woven}\n{fresh}");
}

/// A jar whose rewrites read a mixin target still hits the cache on warm launches: the
/// target's recorded value names its weave and is the same before the class is woven.
#[test]
fn warm_launches_hit_for_a_jar_whose_rewrites_read_a_weave() {
    let work = work("warm-weave");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let jar = collection_jar(&rt, &work, false);
    let cache = work.0.join("cache");
    let opts = format!("-Ddecaf.rewrite.cache={}", cache.display());
    let first = rt.launch(&[&jar], "a", true, &opts);
    let written = cache_files(&cache);
    assert!(!written.is_empty(), "nothing cached: {first}");
    let contents = cache_contents(&cache);
    for _ in 0..2 {
        let warm = rt.launch(&[&jar], "a", true, &opts);
        assert_eq!(observed(&warm), observed(&first), "{warm}\n{first}");
        assert_eq!(
            cache_files(&cache),
            written,
            "a warm launch rewrote the cache file.\nbefore:\n{contents}\nafter:\n{}",
            cache_contents(&cache)
        );
    }
}

/// A reader rewritten before its mixin target is woven reads the raw target, where the
/// method the mixin's interface supplies does not resolve. H6 fails closed: the call is
/// counted, never run as a real parallel stream.
#[test]
fn reader_rewritten_before_its_mixin_target_fails_closed() {
    let work = work("reader-first");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let jar = collection_jar(&rt, &work, false);
    let off = "-Ddecaf.rewrite.cache=off";
    let reader_first = rt.launch(&[&jar], "b", true, off);
    assert_stream_not_real(&reader_first);
    let target_first = rt.launch(&[&jar], "a", true, off);
    assert_stream_not_real(&target_first);
}

/// A mod that `breaks` the builtin MixinExtras version makes Fabric select another copy (or
/// fail); Decaf runs only the builtin one, so the launch is refused. (hotspot-compat review:
/// this used to nest a `mixinextras` 0.4.1 as well. Another provider of the id now refuses on
/// its own, before the range is read, so the `breaks` range is tested without one.)
#[test]
fn mixinextras_breaks_range_refuses() {
    let work = work("mx-breaks");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[(
        "mx/Use.java",
        r#"package mx; public class Use { public static void run() {
    throw new AssertionError("OBSERVED ran");
} }"#,
    )]);
    let modjar = rt.jar(
        "mx-breaks.jar",
        json!({"schemaVersion":1,"id":"mxuser","version":"1","depends":{"mixinextras":"*"},
               "breaks":{"mixinextras":">=0.5.0"},
               "mixins":["mx.mixins.json"],"entrypoints":{"main":["mx.Use::run"]}}),
        &["mx/Use"],
        vec![(
            "mx.mixins.json",
            br#"{"required":true,"package":"mx.mixin","mixins":[]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&modjar], "main", true, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    assert!(
        report
            .to_string()
            .contains("incompatible with version 0.5.0 or later of mod 'MixinExtras'"),
        "{report}"
    );
    assert_eq!(observed(&report), "", "{report}");
}

/// `super.parallelStream()` in a subclass of a class that becomes a `Collection` only through
/// a mixin: an `invokespecial` reaches the JDK default exactly as a virtual call does. It
/// counts whether `Sub` is rewritten before `Bag` is woven (`c`) or after (`d`). When the
/// mixin declares `parallelStream()` itself, the call runs it, uncounted.
#[test]
fn invokespecial_to_a_mixin_added_default_counts() {
    let work = work("special");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Bag.java", BAG),
        ("demo/mixin/BagMixin.java", &bag_mixin("BagMixin", false)),
        ("demo/mixin/OwnStream.java", &bag_mixin("OwnStream", true)),
    ]);
    let off = "-Ddecaf.rewrite.cache=off";
    let default = bag_jar(
        &rt,
        &work,
        "special.jar",
        r#"{"required":true,"package":"demo.mixin","mixins":["BagMixin"]}"#,
        &["demo/Bag", "demo/mixin/BagMixin"],
    );
    let own = bag_jar(
        &rt,
        &work,
        "own.jar",
        r#"{"required":true,"package":"demo.mixin","mixins":["OwnStream"]}"#,
        &["demo/Bag", "demo/mixin/OwnStream"],
    );
    for stage in ["c", "d"] {
        let report = rt.launch(&[&default], stage, true, off);
        assert_stream_not_real(&report);
        let report = rt.launch(&[&own], stage, true, off);
        assert!(!observed(&report).contains("ForkJoinPool"), "{report}");
        assert!(observed(&report).starts_with('['), "{report}");
        assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    }
}

/// A plugin's `getMixins()` supplies the mixin no config lists: it applies, so its target is
/// a kept target like a listed mixin's, whichever of `Use` and `Bag` loads first.
#[test]
fn plugin_get_mixins_targets_are_kept() {
    let work = work("get-mixins");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Bag.java", BAG),
        ("demo/mixin/BagMixin.java", &bag_mixin("BagMixin", false)),
        (
            "demo/plug/Plug.java",
            &plugin("", "return true;")
                .replace("package demo;", "package demo.plug;")
                .replace(
                    "public List<String> getMixins() { return null; }",
                    r#"public List<String> getMixins() { return List.of("BagMixin"); }"#,
                ),
        ),
    ]);
    let jar = bag_jar(
        &rt,
        &work,
        "get-mixins.jar",
        r#"{"required":true,"package":"demo.mixin","plugin":"demo.plug.Plug","mixins":[]}"#,
        &["demo/Bag", "demo/mixin/BagMixin", "demo/plug/Plug"],
    );
    for stage in ["a", "b", "c"] {
        let report = rt.launch(&[&jar], stage, true, "-Ddecaf.rewrite.cache=off");
        assert_stream_not_real(&report);
    }
}

/// A plugin's `shouldApplyMixin` reads an input Decaf passes uncounted (an identity hash,
/// fixed by `-XX:hashCode=2`) and picks one of two mixins on `Bag`. A cache primed under one
/// answer is never served under the other: the second launch matches a launch without the
/// cache.
#[test]
fn rewrite_cache_follows_a_plugin_that_changes_its_answer() {
    let work = work("flip");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Bag.java", BAG),
        ("demo/mixin/BagPlain.java", &bag_mixin("BagPlain", false)),
        ("demo/mixin/BagOwn.java", &bag_mixin("BagOwn", true)),
        (
            "demo/plug/Plug.java",
            &plugin(
                "",
                r#"boolean own = System.identityHashCode(new Object()) == 1;
        return mixin.endsWith("BagOwn") == own;"#,
            )
            .replace("package demo;", "package demo.plug;"),
        ),
    ]);
    let jar = bag_jar(
        &rt,
        &work,
        "flip.jar",
        r#"{"required":true,"package":"demo.mixin","plugin":"demo.plug.Plug","mixins":["BagPlain","BagOwn"]}"#,
        &[
            "demo/Bag",
            "demo/mixin/BagPlain",
            "demo/mixin/BagOwn",
            "demo/plug/Plug",
        ],
    );
    let opts = |own: bool| {
        if own {
            "-XX:+UnlockExperimentalVMOptions -XX:hashCode=2"
        } else {
            ""
        }
    };
    for (first, second) in [(true, false), (false, true)] {
        for stage in ["a", "b"] {
            let cache = work.0.join(format!("cache-{first}-{stage}"));
            let with_cache =
                |own: bool| format!("-Ddecaf.rewrite.cache={} {}", cache.display(), opts(own));
            let primed = rt.launch(&[&jar], stage, true, &with_cache(first));
            let run = rt.launch(&[&jar], stage, true, &with_cache(second));
            let fresh = rt.launch(
                &[&jar],
                stage,
                true,
                &format!("-Ddecaf.rewrite.cache=off {}", opts(second)),
            );
            assert_eq!(primed["mixin"]["selection_counted"], false, "{primed}");
            // The plugin did change its answer, so the two launches differ.
            assert_ne!(
                (observed(&primed), &primed["unknown_host_calls"]),
                (observed(&fresh), &fresh["unknown_host_calls"]),
                "{primed}\n{fresh}"
            );
            assert_eq!(observed(&run), observed(&fresh), "{run}\n{fresh}");
            assert_eq!(
                run["unknown_host_calls"], fresh["unknown_host_calls"],
                "{run}\n{fresh}"
            );
        }
    }
}

/// A plugin's `onLoad` loads a class whose every load counts and still runs (the target of
/// a left-out mixin in a config that is not `required`). Selection ran after a count, so
/// `selection_counted` is set and a kept mixin's target counts too, as it does after a
/// counted call's placeholder.
#[test]
fn a_counted_load_during_selection_counts_the_targets() {
    let work = work("select-load");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        (
            "demo/Second.java",
            "package demo; public class Second { public static int count() { return 5; } }",
        ),
        (
            "demo/Observe.java",
            r#"package demo; public class Observe { public static void run() {
    throw new AssertionError("OBSERVED count=" + Second.count());
} }"#,
        ),
        (
            "demo/Plug.java",
            &plugin("demo.Target.count();", "return true;"),
        ),
        (
            "demo/mixin/BothMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(value = demo.Target.class, targets = "net.minecraft.server.MinecraftServer")
public class BothMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true, require = 0)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
        (
            "demo/mixin/SecondMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.Second.class)
public class SecondMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
    ]);
    let jar = rt.jar(
        "select-load.jar",
        json!({"schemaVersion":1,"id":"sl","version":"1","mixins":["sl.mixins.json"],"entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Second",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/BothMixin",
            "demo/mixin/SecondMixin",
        ],
        vec![(
            "sl.mixins.json",
            br#"{"required":false,"package":"demo.mixin","plugin":"demo.Plug","mixins":["BothMixin","SecondMixin"]}"#
                .to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    assert!(counted(&report, "demo/Target"), "{report}");
    assert_eq!(report["mixin"]["selection_counted"], true, "{report}");
    assert_eq!(observed(&report), "count=42", "{report}");
    assert!(counted(&report, "demo/Second"), "{report}");
}

/// `parallelStream` taken as a method reference on a class that becomes a `Collection` only
/// through a mixin: bound (`b::parallelStream`, whose call site captures a `Bag` while the
/// handle's owner is `Collection`) and unbound (`Bag::parallelStream`). Both link and count,
/// whichever of the reader and `Bag` loads first.
#[test]
fn method_references_to_a_mixin_added_default_count() {
    let work = work("refs");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Bag.java", BAG),
        ("demo/mixin/BagMixin.java", &bag_mixin("BagMixin", false)),
    ]);
    let jar = bag_jar(
        &rt,
        &work,
        "refs.jar",
        r#"{"required":true,"package":"demo.mixin","mixins":["BagMixin"]}"#,
        &["demo/Bag", "demo/mixin/BagMixin"],
    );
    for stage in ["h", "i"] {
        let report = rt.launch(&[&jar], stage, true, "-Ddecaf.rewrite.cache=off");
        assert!(
            !report["failed"]
                .to_string()
                .contains("BootstrapMethodError"),
            "{report}"
        );
        assert_stream_not_real(&report);
    }
}

/// The same bound reference with no mixin at all: `list::parallelStream` captures a `List`,
/// and the handle's owner is `Collection`. H6's forwarder takes the call site's captured
/// type, so the reference links and the stream is counted.
#[test]
fn bound_method_reference_to_an_inherited_method_links() {
    let work = work("plain-ref");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[(
        "demo/PlainRef.java",
        r#"package demo; public class PlainRef { public static void run() {
    java.util.List<String> list = new java.util.ArrayList<>();
    for (int i = 0; i < 20000; i++) list.add("x" + i);
    java.util.function.Supplier<java.util.stream.Stream<String>> sup = list::parallelStream;
    java.util.Set<String> names = java.util.concurrent.ConcurrentHashMap.newKeySet();
    sup.get().forEach(s -> names.add(Thread.currentThread().getName()));
    throw new AssertionError("OBSERVED " + new java.util.TreeSet<>(names));
} }"#,
    )]);
    let jar = rt.jar(
        "plain-ref.jar",
        json!({"schemaVersion":1,"id":"pr","version":"1","entrypoints":{"main":["demo.PlainRef::run"]}}),
        &["demo/PlainRef"],
        vec![],
    );
    let report = rt.launch(&[&jar], "main", false, "-Ddecaf.rewrite.cache=off");
    assert!(
        !report["failed"]
            .to_string()
            .contains("BootstrapMethodError"),
        "{report}"
    );
    assert!(observed(&report).starts_with('['), "{report}");
    assert_stream_not_real(&report);
}

/// Entrypoints that add `late.mixins.json` (in the jar, not in `fabric.mod.json`) with
/// `Mixins.addConfiguration`, compiled against the readers and the real Mixin: `StartK` then
/// loads `Use` before `Bag`, `StartL` loads `Bag` first, and `StartM` loads `Use` before it
/// adds the config.
fn late_readers(rt: &Runtime, work: &Work) -> Vec<(String, Vec<u8>)> {
    let readers = bag_readers(work);
    let src = work.0.join("latesrc");
    let out = work.0.join("lateout");
    fs::create_dir_all(&out).unwrap();
    let add = r#"org.spongepowered.asm.mixin.Mixins.addConfiguration("late.mixins.json");"#;
    let files = vec![
        write(
            &src.join("demo/StartK.java"),
            &format!(
                r#"package demo; public class StartK {{ public static void run() {{
    {add}
    Use.prepare();
    throw new AssertionError("OBSERVED " + Use.go(new Bag()));
}} }}"#
            ),
        ),
        write(
            &src.join("demo/StartL.java"),
            &format!(
                r#"package demo; public class StartL {{ public static void run() {{
    {add}
    throw new AssertionError("OBSERVED " + Use.go(new Bag()));
}} }}"#
            ),
        ),
        write(
            &src.join("demo/StartM.java"),
            &format!(
                r#"package demo; public class StartM {{ public static void run() {{
    Use.prepare();
    {add}
    throw new AssertionError("OBSERVED " + Use.go(new Bag()));
}} }}"#
            ),
        ),
    ];
    let mut cp: Vec<&Path> = rt.libs.iter().map(PathBuf::as_path).collect();
    cp.push(&readers);
    javac(&["-cp", &class_path(&cp)], &files, &out);
    ["StartK", "StartL", "StartM"]
        .iter()
        .map(|c| {
            let entry = format!("demo/{c}.class");
            let bytes = fs::read(out.join(&entry)).unwrap();
            (entry, bytes)
        })
        .collect()
}

const LATE_CONFIG: &str = r#"{"required":true,"package":"demo.mixin","mixins":["BagMixin"]}"#;

/// A plugin's `onLoad` adds a config with `Mixins.addConfiguration`. Mixin selects it before
/// the first class it transforms after selection, so it is part of the selection Decaf reads:
/// its target is a kept target whichever class loads first, and warm launches still hit.
#[test]
fn late_config_from_a_plugin_onload_is_part_of_the_selection() {
    let work = work("late-onload");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Bag.java", BAG),
        ("demo/mixin/BagMixin.java", &bag_mixin("BagMixin", false)),
        (
            "demo/plug/Plug.java",
            &plugin(
                r#"org.spongepowered.asm.mixin.Mixins.addConfiguration("late.mixins.json");"#,
                "return true;",
            )
            .replace("package demo;", "package demo.plug;"),
        ),
    ]);
    let jar = bag_jar_with(
        &rt,
        &work,
        "late-onload.jar",
        r#"{"required":true,"package":"demo.plug.none","plugin":"demo.plug.Plug","mixins":[]}"#,
        &["demo/Bag", "demo/mixin/BagMixin", "demo/plug/Plug"],
        vec![("late.mixins.json".into(), LATE_CONFIG.as_bytes().to_vec())],
        &[],
    );
    for stage in ["a", "b", "c", "h"] {
        let report = rt.launch(&[&jar], stage, true, "-Ddecaf.rewrite.cache=off");
        assert_stream_not_real(&report);
    }
    let cache = work.0.join("cache");
    let opts = format!("-Ddecaf.rewrite.cache={}", cache.display());
    let first = rt.launch(&[&jar], "b", true, &opts);
    assert_stream_not_real(&first);
    let written = cache_files(&cache);
    assert!(!written.is_empty(), "nothing cached: {first}");
    let warm = rt.launch(&[&jar], "b", true, &opts);
    assert_eq!(observed(&warm), observed(&first), "{warm}\n{first}");
    assert_stream_not_real(&warm);
    assert_eq!(
        cache_files(&cache),
        written,
        "a warm launch rewrote the cache file"
    );
}

/// An entrypoint adds a config with `Mixins.addConfiguration` before any mixin applied, so
/// Mixin selects it at the next class it transforms (as on Fabric). Decaf reads the new
/// selection before H6 rewrites that class (`StartK`, `StartL`), cache or not. A reader
/// rewritten before the config existed (`StartM`) cannot be fixed afterwards: the newly woven
/// target counts its load instead.
#[test]
fn late_config_from_an_entrypoint_is_read_before_the_next_rewrite() {
    let work = work("late-entry");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("demo/Bag.java", BAG),
        ("demo/mixin/BagMixin.java", &bag_mixin("BagMixin", false)),
    ]);
    let mut extra = late_readers(&rt, &work);
    extra.push(("late.mixins.json".into(), LATE_CONFIG.as_bytes().to_vec()));
    let jar = bag_jar_with(
        &rt,
        &work,
        "late-entry.jar",
        r#"{"required":true,"package":"demo.mixin","mixins":[]}"#,
        &["demo/Bag", "demo/mixin/BagMixin"],
        extra,
        &[("k", "StartK"), ("l", "StartL"), ("m", "StartM")],
    );
    for stage in ["k", "l"] {
        let report = rt.launch(&[&jar], stage, true, "-Ddecaf.rewrite.cache=off");
        assert_stream_not_real(&report);
        assert!(counted(&report, "demo/Bag"), "{report}");
    }
    let report = rt.launch(&[&jar], "m", true, "-Ddecaf.rewrite.cache=off");
    assert!(counted(&report, "demo/Bag"), "{report}");
    let cache = work.0.join("cache");
    let opts = format!("-Ddecaf.rewrite.cache={}", cache.display());
    for _ in 0..2 {
        let report = rt.launch(&[&jar], "k", true, &opts);
        assert_stream_not_real(&report);
        assert!(counted(&report, "demo/Bag"), "{report}");
    }
}

// ---- H7 adversarial round (docs/hotspot/mixin.md) ----

/// Every file under `dir`, relative to it, sorted.
fn files_under(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push(path.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// A working directory holding a previous Fabric run's `.mixin.out`, which Mixin's exporter
/// deleted at every boot before this round.
fn cwd_with_mixin_out(work: &Work, name: &str) -> PathBuf {
    let cwd = work.0.join(name);
    for sub in ["class", "audit"] {
        let dir = cwd.join(".mixin.out").join(sub);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("keep.txt"), b"keep").unwrap();
    }
    cwd
}

const FILES_SOURCES: &[(&str, &str)] = &[
    (
        "demo/DebugT.java",
        "package demo; public class DebugT { public static int v() { return 1; } }",
    ),
    (
        "demo/mixin/DebugMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Debug(export = true)
@Mixin(demo.DebugT.class)
public class DebugMixin {
    @Inject(method = "v", at = @At("HEAD"), cancellable = true)
    private static void v(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(2); }
}"#,
    ),
    (
        "demo/ExportT.java",
        "package demo; public class ExportT { public static int v() { return 1; } }",
    ),
    (
        "demo/mixin/ExportMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(demo.ExportT.class)
public class ExportMixin {
    @Inject(method = "v", at = @At("HEAD"), cancellable = true)
    private static void v(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(3); }
}"#,
    ),
    (
        "demo/ArgsT.java",
        r#"package demo; public class ArgsT {
    public String join(String a, String b) { return cat(a, b); }
    static String cat(String a, String b) { return a + b; }
}"#,
    ),
    (
        "demo/mixin/ArgsMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.invoke.arg.Args;
@Mixin(demo.ArgsT.class)
public class ArgsMixin {
    @ModifyArgs(method = "join", at = @At(value = "INVOKE",
            target = "Ldemo/ArgsT;cat(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"))
    private void args(Args args) { args.set(0, "X"); }
}"#,
    ),
    (
        // Realpack-r20: compile-time only (the jar never holds it): a mod compiles against
        // Fabric Loader's `MixinServiceKnot`; at run time the name links to Decaf's service.
        "net/fabricmc/loader/impl/launch/knot/MixinServiceKnot.java",
        r#"package net.fabricmc.loader.impl.launch.knot;
public class MixinServiceKnot {
    public String getName() { throw new AssertionError(); }
    public org.objectweb.asm.tree.ClassNode getClassNode(String name) throws ClassNotFoundException, java.io.IOException {
        throw new AssertionError();
    }
    public byte[] getClassBytes(String name, boolean runTransformers) throws ClassNotFoundException, java.io.IOException {
        throw new AssertionError();
    }
}"#,
    ),
    (
        "demo/ModApi.java",
        r#"package demo;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.service.MixinService;
public class ModApi {
    static void out(String s) { throw new AssertionError("OBSERVED " + s); }
    public static void debug() { out("v=" + DebugT.v()); }
    public static void option() {
        MixinEnvironment.getCurrentEnvironment().setOption(MixinEnvironment.Option.DEBUG_EXPORT, true);
        out("v=" + ExportT.v());
    }
    public static void reads() throws Exception {
        var env = MixinEnvironment.getCurrentEnvironment();
        var cw = new org.objectweb.asm.ClassWriter(0);
        cw.visit(61, 1, "x/Y", null, "java/lang/Object", null);
        cw.visitEnd();
        out("export=" + env.getOption(MixinEnvironment.Option.DEBUG_EXPORT) + ",join="
                + new ArgsT().join("a", "b") + ",asm=" + (cw.toByteArray().length > 0) + ",node="
                + MixinService.getService().getBytecodeProvider().getClassNode("demo.ModApi").name);
    }
    public static void logger() {
        var log = MixinService.getService().getLogger("mixinsquared");
        log.info("hello {}", "x");
        log.warn("{} warned", "ModApi");
        log.debug("dropped");
        out("logger=" + log.getId() + "," + org.spongepowered.asm.logging.Level.WARN);
    }
    // Review r19 B2: what a mod reads of the service's logger and of the service is Fabric
    // Loader 0.20.1's (`MixinLogger`, `MixinServiceKnot`).
    public static void loggerview() {
        var log = MixinService.getService().getLogger("mixinsquared");
        out("type=" + log.getType() + ",str="
                + log.toString().startsWith("net.fabricmc.loader.impl.launch.knot.MixinLogger@")
                + ",service=" + MixinService.getService().getName()
                + ",side=" + MixinService.getService().getSideName());
    }
    public static void loggerclass() { out("class=" + MixinService.getService().getLogger("mixinsquared").getClass().getName()); }
    private static final String LOGGER = "net.fabricmc.loader.impl.launch.knot.MixinLogger";
    private static final String SERVICE = "net.fabricmc.loader.impl.launch.knot.MixinServiceKnot";
    static void loggerLookup(String name, boolean flag) {
        var s = MixinService.getService();
        var log = s.getLogger("mixinsquared");
        var provider = s.getClassProvider();
        try {
            Class<?> type = flag ? provider.findClass(name, false) : provider.findClass(name);
            while (type.isArray()) type = type.getComponentType();
            out("instance=" + type.isInstance(log));
        } catch (ClassNotFoundException missing) {
            out("instance=false");
        }
    }
    public static void loggerlookup() { loggerLookup(LOGGER, false); }
    public static void loggerflag() { loggerLookup(LOGGER, true); }
    public static void loggerarray() { loggerLookup("[[L" + LOGGER + ";", true); }
    public static void loggernode() throws Exception {
        out("node=" + MixinService.getService().getBytecodeProvider().getClassNode(LOGGER).name);
    }
    public static void loggerdesc() throws Exception {
        Class<?> c = (Class<?>) java.lang.constant.ClassDesc.of(LOGGER).arrayType()
                .resolveConstantDesc(java.lang.invoke.MethodHandles.lookup());
        out("class=" + c.getComponentType());
    }
    public static void loggermethod() {
        var descriptor = "(I[L" + LOGGER.replace('.', '/') + ";)V";
        out("type=" + java.lang.invoke.MethodType.fromMethodDescriptorString(descriptor, ModApi.class.getClassLoader()));
    }
    public static void loggerloader() throws Exception { out("class=" + ModApi.class.getClassLoader().loadClass(LOGGER)); }
    public static void loggerlookupjdk() throws Exception { out("class=" + java.lang.invoke.MethodHandles.lookup().findClass(LOGGER)); }
    public static void loggerload() throws Exception { out("class=" + Class.forName(LOGGER)); }
    public static void loggerreflect() throws Exception {
        var get = Object.class.getMethod("getClass");
        var log = MixinService.getService().getLogger("mixinsquared");
        if (call(get, new Platform()) != Platform.class) out("wrong class");
        out("class=" + ((Class<?>) call(get, log)).getName());
    }
    public static void reflectedidentity() throws Exception {
        var identity = java.util.Objects.class.getMethod("toIdentityString", Object.class);
        var log = MixinService.getService().getLogger("mixinsquared");
        var platform = new Platform();
        try {
            identity.invoke(null, new Object[] {null});
            out("null accepted");
        } catch (java.lang.reflect.InvocationTargetException expected) {
            if (!(expected.getCause() instanceof NullPointerException)) throw expected;
        }
        out("log=" + identity.invoke(null, log).equals(LOGGER + "@" + Integer.toHexString(System.identityHashCode(log)))
                + ",mod=" + identity.invoke(null, platform).equals(java.util.Objects.toIdentityString(platform)));
    }
    public static void loggeridentity() {
        var log = MixinService.getService().getLogger("mixinsquared");
        out("exact=" + java.util.Objects.toIdentityString(log).equals(LOGGER + "@"
                + Integer.toHexString(System.identityHashCode(log))));
    }
    static Object call(java.lang.reflect.Method method, Object receiver) throws Exception {
        return method.invoke(receiver);
    }
    static void reflectedLoader(Class<?> type) throws Exception {
        var get = Class.class.getMethod("getClassLoader");
        // Same Method and invoke site, always warmed with a supported receiver.
        if (call(get, ModApi.class) != ModApi.class.getClassLoader()) out("wrong loader");
        out("own=" + (call(get, type) == ModApi.class.getClassLoader()));
    }
    public static void constructreflect() throws Exception {
        out("made=" + (call(Class.class.getMethod("newInstance"), Platform.class) instanceof Platform));
    }
    public static void modloader() throws Exception { reflectedLoader(ModApi.class); }
    public static void servicereflect() throws Exception { reflectedLoader(MixinService.getService().getClass()); }
    public static void servicearrayreflect() throws Exception {
        reflectedLoader(MixinService.getService().getClass().arrayType().arrayType());
    }
    public static void modidentity() throws Exception {
        var value = new Platform();
        out("class=" + (call(Object.class.getMethod("getClass"), value) == Platform.class)
                + ",exact=" + java.util.Objects.toIdentityString(value).equals("demo.ModApi$Platform@"
                        + Integer.toHexString(System.identityHashCode(value)))
                + ",jdk=" + (call(Class.class.getMethod("getClassLoader"), String.class) == null));
    }
    public static void servicenode() throws Exception {
        var node = MixinService.getService().getBytecodeProvider().getClassNode(SERVICE);
        for (var method : node.methods) if (method.name.equals("getLogger")) {
            for (var insn : method.instructions) if (insn instanceof org.objectweb.asm.tree.MethodInsnNode call) {
                out("logger=" + call.owner + "." + call.name);
            }
        }
        out("missing");
    }
    public static void servicenodeflag() throws Exception {
        out("node=" + MixinService.getService().getBytecodeProvider().getClassNode(SERVICE.replace('.', '/'), false).name);
    }
    public static void servicenodeflags() throws Exception {
        out("node=" + MixinService.getService().getBytecodeProvider().getClassNode(SERVICE, true, 2).name);
    }
    public static void servicealias() throws Exception {
        var knot = (net.fabricmc.loader.impl.launch.knot.MixinServiceKnot) MixinService.getService();
        out("node=" + knot.getClassNode("./" + SERVICE.replace('.', '/')).name);
    }
    public static void modnodes() throws Exception {
        var p = MixinService.getService().getBytecodeProvider();
        out("nodes=" + p.getClassNode("demo/ModApi", false).name + "," + p.getClassNode("demo.ModApi", true, 2).name);
    }
    // Realpack-r20: the service is Fabric's class, by name and shape (Ksyxis' KPlugin reads
    // `getBytecodeProvider().getClass().getName()`), and its providers are itself.
    public static void serviceclass() {
        out("class=" + MixinService.getService().getBytecodeProvider().getClass().getName());
    }
    public static void serviceshape() {
        var s = MixinService.getService();
        Class<?> c = s.getClass();
        var ifaces = new StringBuilder();
        for (Class<?> i : c.getInterfaces()) ifaces.append(ifaces.length() == 0 ? "" : "/").append(i.getSimpleName());
        out("same=" + (s.getClassProvider() == s && s.getBytecodeProvider() == s && s.getClassTracker() == s
                && s.getTransformerProvider() == s)
                + ",mods=" + java.lang.reflect.Modifier.toString(c.getModifiers())
                + ",super=" + c.getSuperclass().getName() + ",ifaces=" + ifaces
                + ",str=" + s.toString().startsWith("net.fabricmc.loader.impl.launch.knot.MixinServiceKnot@")
                + ",inst=" + (s instanceof net.fabricmc.loader.impl.launch.knot.MixinServiceKnot)
                + ",agents=" + s.getPlatformAgents() + ",containers=" + s.getMixinContainers()
                + ",phase=" + s.getInitialPhase() + ",levels=" + s.getMinCompatibilityLevel() + "-"
                + s.getMaxCompatibilityLevel() + ",trail=" + s.getAuditTrail()
                + ",transformers=" + s.getTransformerProvider().getTransformers());
    }
    // What reflection sees beyond the name and shape is Decaf's: counted.
    public static void servicemembers() {
        out("methods=" + MixinService.getService().getClass().getDeclaredMethods().length);
    }
    public static void serviceloader() {
        out("loader=" + (MixinService.getService().getClass().getClassLoader() != null));
    }
    // A mod that casts to Fabric's class gets the interface members' answers; Knot's own
    // `getClassBytes` is counted.
    public static void servicedirect() throws Exception {
        var knot = (net.fabricmc.loader.impl.launch.knot.MixinServiceKnot) MixinService.getService();
        out("name=" + knot.getName() + ",node=" + knot.getClassNode("demo.ModApi").name);
    }
    public static void servicebytes() throws Exception {
        var knot = (net.fabricmc.loader.impl.launch.knot.MixinServiceKnot) MixinService.getService();
        out("bytes=" + knot.getClassBytes("demo.ModApi", true).length);
    }
    // Controlify's CompatMixinPlugin: switch on `getName()`, then load the platform class
    // through the class provider and construct it.
    public static final class Platform implements java.util.function.Supplier<String> {
        public Platform() {}
        @Override public String get() { return "fabric"; }
    }
    @SuppressWarnings("unchecked")
    public static void controlify() throws Exception {
        var service = MixinService.getService();
        String impl = switch (service.getName()) {
            case "Knot/Fabric" -> "demo.ModApi$Platform";
            case "FML" -> "demo.Neo";
            default -> throw new IllegalStateException("unknown " + service.getName());
        };
        var platform = (java.util.function.Supplier<String>) service.getClassProvider().findClass(impl)
                .asSubclass(java.util.function.Supplier.class).getConstructor().newInstance();
        Class<?> jdk = service.getClassProvider().findClass("java.lang.String", false);
        out("platform=" + platform.get() + ",jdk=" + (jdk == String.class));
    }
    public static void finddecaf() throws Exception {
        out("found=" + MixinService.getService().getClassProvider().findClass("decaf.rt.Bridge"));
    }
    public static void findagent() throws Exception {
        out("agent=" + MixinService.getService().getClassProvider().findAgentClass("java.lang.String", false));
    }
    // Fabric formats a message only at a level it logs (INFO and above on the dedicated server):
    // an INFO argument's `toString` runs, a DEBUG one's does not.
    public static final class Seen {
        static String seen = "";
        final String name;
        Seen(String name) { this.name = name; }
        @Override public String toString() { seen += name; return name; }
    }
    public static void loggerformat() {
        var log = MixinService.getService().getLogger("mixinsquared");
        log.info("info {} \\{} {}", new Seen("I"), new int[] {1, 2});
        log.debug("debug {}", new Seen("D"));
        log.log(null, "null level {}", new Seen("N"));
        out("seen=" + Seen.seen);
    }
    // Review r19 B1': a null message at a logged level is Fabric's `msg.trim()` NPE; below them,
    // nothing runs.
    static String outcome(Runnable r) {
        try {
            r.run();
            return "OK";
        } catch (NullPointerException e) {
            // Quotes as ': `observed` stops at the report's first escaped quote.
            return "NPE(" + String.valueOf(e.getMessage()).replace('"', '\'') + ")";
        }
    }
    public static void loggernull() {
        var log = MixinService.getService().getLogger("mixinsquared");
        var noMessage = new RuntimeException();
        out("info=" + outcome(() -> log.info((String) null))
                + "|infoArg=" + outcome(() -> log.info((String) null, "arg"))
                + "|warnEx=" + outcome(() -> log.warn(noMessage.getMessage(), noMessage))
                + "|nullLevel=" + outcome(() -> log.log(null, (String) null))
                + "|debug=" + outcome(() -> log.debug((String) null))
                + "|debugEx=" + outcome(() -> log.debug((String) null, noMessage)));
    }
    // An exception of the mod's own class, logged: rendering it could run its overrides.
    public static final class ModException extends RuntimeException {}
    public static void loggerthrowable() {
        MixinService.getService().getLogger("mixinsquared").warn("failed", new ModException());
        out("logged");
    }
    public static void resource() {
        out("resource=" + MixinService.getService().getResourceAsStream("decaf/rt/Bridge.class"));
    }
    public static void transformer() {
        var t = (org.spongepowered.asm.mixin.transformer.IMixinTransformer)
                MixinEnvironment.getCurrentEnvironment().getActiveTransformer();
        var registry = (org.spongepowered.asm.mixin.transformer.ext.Extensions) t.getExtensions();
        out("transformer=" + registry.getExtensions());
    }
    public static void generator() {
        var t = (org.spongepowered.asm.mixin.transformer.IMixinTransformer)
                MixinEnvironment.getCurrentEnvironment().getActiveTransformer();
        var registry = (org.spongepowered.asm.mixin.transformer.ext.Extensions) t.getExtensions();
        registry.add((org.spongepowered.asm.mixin.transformer.ext.IClassGenerator) null);
        out("generator=done");
    }
    public static void node() throws Exception {
        out("node=" + MixinService.getService().getBytecodeProvider().getClassNode("decaf.rt.Bridge").name);
    }
    public static void reader() throws Exception {
        out("reader=" + new org.objectweb.asm.ClassReader("decaf.rt.Bridge").getClassName());
    }
}"#,
    ),
];

fn files_jar(rt: &Runtime, file: &str, config: &str) -> PathBuf {
    let stages: serde_json::Map<String, Value> = [
        "debug",
        "option",
        "reads",
        "logger",
        "loggerview",
        "loggerlookup",
        "loggerflag",
        "loggerarray",
        "loggerload",
        "loggernode",
        "loggerdesc",
        "loggermethod",
        "loggerloader",
        "loggerlookupjdk",
        "loggerreflect",
        "loggeridentity",
        "reflectedidentity",
        "constructreflect",
        "modloader",
        "servicereflect",
        "servicearrayreflect",
        "modidentity",
        "servicenode",
        "servicenodeflag",
        "servicenodeflags",
        "servicealias",
        "modnodes",
        "loggerclass",
        "serviceclass",
        "serviceshape",
        "servicemembers",
        "serviceloader",
        "servicedirect",
        "servicebytes",
        "controlify",
        "finddecaf",
        "findagent",
        "loggerformat",
        "loggerthrowable",
        "loggernull",
        "resource",
        "transformer",
        "generator",
        "node",
        "reader",
    ]
    .iter()
    .map(|s| (s.to_string(), json!([format!("demo.ModApi::{s}")])))
    .collect();
    rt.jar(
        file,
        json!({"schemaVersion":1,"id":"files","version":"1","mixins":["files.mixins.json"],"entrypoints":stages}),
        &[
            "demo/DebugT",
            "demo/mixin/DebugMixin",
            "demo/ExportT",
            "demo/mixin/ExportMixin",
            "demo/ArgsT",
            "demo/mixin/ArgsMixin",
            "demo/ModApi",
            "demo/ModApi$Seen",
            "demo/ModApi$ModException",
            "demo/ModApi$Platform",
        ],
        vec![("files.mixins.json", config.as_bytes().to_vec())],
    )
}

/// Mixin never deletes or writes host files. Its exporter deleted `.mixin.out/class` at
/// every boot and wrote each class a `@Debug(export = true)` mixin wove, or every class once
/// a mod set `DEBUG_EXPORT`. Decaf redefines the exporter before Mixin boots: nothing is
/// deleted, a forced export counts `dumpClass` and writes nothing, and a mod's `setOption`
/// counts and never runs.
#[test]
fn mixin_never_touches_host_files() {
    let work = work("files");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(FILES_SOURCES);
    let jar = files_jar(
        &rt,
        "files.jar",
        r#"{"required":true,"package":"demo.mixin","mixins":["DebugMixin","ExportMixin","ArgsMixin"]}"#,
    );
    let untouched = vec!["audit/keep.txt".to_owned(), "class/keep.txt".to_owned()];

    let cwd = cwd_with_mixin_out(&work, "cwd-debug");
    let report = rt.launch_in(&cwd, &[&jar], "debug", true, "-Ddecaf.rewrite.cache=off");
    assert_eq!(observed(&report), "v=2", "{report}");
    assert_eq!(files_under(&cwd.join(".mixin.out")), untouched, "{report}");
    let calls = report["unknown_host_calls"].to_string();
    assert!(
        calls.contains("ExtensionClassExporter#dumpClass"),
        "{report}"
    );

    let cwd = cwd_with_mixin_out(&work, "cwd-option");
    let report = rt.launch_in(&cwd, &[&jar], "option", true, "-Ddecaf.rewrite.cache=off");
    assert_eq!(observed(&report), "v=3", "{report}");
    assert_eq!(files_under(&cwd.join(".mixin.out")), untouched, "{report}");
    let calls = report["unknown_host_calls"].to_string();
    assert!(
        calls.contains("org/spongepowered/asm/mixin/MixinEnvironment#setOption"),
        "{report}"
    );
    assert!(!calls.contains("dumpClass"), "{report}");
}

fn logger_shim(rt: &Runtime) -> PathBuf {
    let shim = rt.work.join("logger-shim");
    let source = write(
        &rt.work
            .join("shim-src/net/fabricmc/loader/impl/launch/knot/MixinLogger.java"),
        "package net.fabricmc.loader.impl.launch.knot; final class MixinLogger {}",
    );
    javac(&[], &[source], &shim);
    shim
}

/// The mod-facing Mixin and ASM API passes (option reads, `@ModifyArgs`' synthetic `Args`,
/// in-memory ASM, a plugin-style `getClassNode` of a mod class); the service's providers,
/// resources and the transformer count; Decaf's own classes are refused through the service
/// and through `new ClassReader(String)`, which reads the system class path.
#[test]
fn mixin_api_for_mods_is_gated() {
    let work = work("api");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(FILES_SOURCES);
    let jar = files_jar(
        &rt,
        "api.jar",
        r#"{"required":true,"package":"demo.mixin","mixins":["ArgsMixin"]}"#,
    );
    let report = rt.launch(&[&jar], "reads", true, "");
    assert_eq!(
        observed(&report),
        "export=false,join=Xb,asm=true,node=demo/ModApi",
        "{report}"
    );
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");

    // Realpack-r18 (Do a Barrel Roll's MixinSquared, whose registrars take
    // `MixinService.getService().getLogger("mixinsquared")` in their static initialisers): the
    // service's logger is Decaf's console log, and logging through it passes and counts nothing.
    let report = rt.launch(&[&jar], "logger", true, "");
    assert_eq!(observed(&report), "logger=mixinsquared,WARN", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    assert!(
        report
            .to_string()
            .contains("[mixinsquared/WARN] ModApi warned"),
        "{report}"
    );

    // Review r19 B2: the logger's and the service's own answers are Fabric Loader 0.20.1's
    // (`MixinLogger#getType` is `ldc "Fabric Mixin Logger"`, its `toString` Object's;
    // `MixinServiceKnot#getName` on Knot is "Knot/Fabric"), and nothing is counted.
    let report = rt.launch(&[&jar], "loggerview", true, "");
    assert_eq!(
        observed(&report),
        "type=Fabric Mixin Logger,str=true,service=Knot/Fabric,side=SERVER",
        "{report}"
    );
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    // `getClass` on the logger would name a `decaf.` class: counted, and refused at its
    // return (a `Class` has no placeholder).
    let report = rt.launch(&[&jar], "loggerclass", true, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        json!([["java/lang/Object#getClass()Ljava/lang/Class;", 1]]),
        "{report}"
    );
    assert!(!report.to_string().contains("class=decaf."), "{report}");

    // Realpack-r20 (docs/hotspot/mixin.md, "The service's class"): the service is
    // `net.fabricmc.loader.impl.launch.knot.MixinServiceKnot`, Fabric Loader 0.20.1's name
    // and shape (public, not final, `Object`'s subclass, the interfaces in Knot's order), its
    // providers and tracker are itself, and its constant answers are Knot's. Nothing counts.
    for (stage, expected) in [
        (
            "serviceclass",
            "class=net.fabricmc.loader.impl.launch.knot.MixinServiceKnot",
        ),
        (
            "serviceshape",
            "same=true,mods=public,super=java.lang.Object,\
             ifaces=IClassBytecodeProvider/IClassProvider/IClassTracker/IMixinService/ITransformerProvider,\
             str=true,inst=true,agents=[org.spongepowered.asm.launch.platform.MixinPlatformAgentDefault],\
             containers=[],phase=PREINIT,levels=JAVA_8-JAVA_25,trail=null,transformers=[]",
        ),
        ("loggeridentity", "exact=true"),
        ("reflectedidentity", "log=true,mod=true"),
        ("modloader", "own=true"),
        ("modidentity", "class=true,exact=true,jdk=true"),
        ("modnodes", "nodes=demo/ModApi,demo/ModApi"),
        ("servicedirect", "name=Knot/Fabric,node=demo/ModApi"),
        // Controlify's CompatMixinPlugin: the Fabric branch, its platform class loaded through
        // the class provider (Knot's `getTargetClassLoader().loadClass`) and constructed; a JDK
        // class through `findClass(name, false)` is the JDK's.
        ("controlify", "platform=fabric,jdk=true"),
    ] {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(observed(&report), expected, "{stage}: {report}");
        assert_eq!(report["unknown_host_calls"], json!([]), "{stage}: {report}");
        assert_eq!(report["bridge_refusals"], json!([]), "{stage}: {report}");
    }
    // What reflection sees of the class beyond that (its declared members, its loader), Knot's
    // own `getClassBytes` and `findAgentClass` (Knot's app class path) are Decaf's: counted.
    for (stage, member) in [
        (
            "servicemembers",
            "java/lang/Class#getDeclaredMethods()[Ljava/lang/reflect/Method;",
        ),
        (
            "serviceloader",
            "java/lang/Class#getClassLoader()Ljava/lang/ClassLoader;",
        ),
        (
            "servicebytes",
            "net/fabricmc/loader/impl/launch/knot/MixinServiceKnot#getClassBytes(Ljava/lang/String;Z)[B",
        ),
        (
            "findagent",
            "org/spongepowered/asm/service/IClassProvider#findAgentClass(Ljava/lang/String;Z)Ljava/lang/Class;",
        ),
    ] {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(
            report["unknown_host_calls"],
            json!([[member, 1]]),
            "{stage}: {report}"
        );
        assert!(
            !report.to_string().contains("decaf.rt.mixin"),
            "{stage}: {report}"
        );
    }
    // No synthetic class, caught miss or replacement ASM tree may drive a plugin decision.
    for (stage, reason) in [
        ("servicenode", "Mixin service class bytes net.fabricmc"),
        ("servicenodeflag", "Mixin service class bytes net/fabricmc"),
        ("servicenodeflags", "Mixin service class bytes net.fabricmc"),
        ("servicealias", "Mixin service class bytes ./net/fabricmc"),
        ("loggerlookup", "Mixin service findClass net.fabricmc"),
        ("loggerflag", "Mixin service findClass net.fabricmc"),
        ("loggerarray", "Mixin service findClass [[Lnet.fabricmc"),
        ("loggerload", "java/lang/Class#forName"),
        ("loggernode", "Mixin service class bytes net.fabricmc"),
    ] {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert!(
            report["failed"].to_string().contains(reason),
            "{stage}: {report}"
        );
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
    // Also test a successful parent lookup. Refuse before a same-name shim can
    // give the mod an incorrect isInstance answer.
    let shim = logger_shim(&rt);
    let cwd = work.0.join("cwd");
    for (stage, reason) in [
        ("loggerlookup", "Mixin service findClass"),
        ("loggerflag", "Mixin service findClass"),
        ("loggerarray", "Mixin service findClass"),
        (
            "loggerdesc",
            "java/lang/constant/ClassDesc#resolveConstantDesc",
        ),
        (
            "loggermethod",
            "java/lang/invoke/MethodType#fromMethodDescriptorString",
        ),
        ("loggerloader", "java/lang/ClassLoader#loadClass"),
        (
            "loggerlookupjdk",
            "java/lang/invoke/MethodHandles$Lookup#findClass",
        ),
    ] {
        let report = rt.launch_with(&cwd, &[&jar], stage, std::slice::from_ref(&shim), "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert!(
            report["failed"].to_string().contains(reason),
            "{stage}: {report}"
        );
        assert_eq!(report["unknown_host_calls"], json!([]), "{stage}: {report}");
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
    // Class.newInstance is a separate constructor guard even on an ordinary mod class.
    for stage in [
        "loggerreflect",
        "servicereflect",
        "servicearrayreflect",
        "constructreflect",
    ] {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert_eq!(
            report["unknown_host_calls"],
            json!([[
                "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                1
            ]]),
            "{stage}: {report}"
        );
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
    // A Decaf name through the class provider is refused, as everywhere in the service (H7).
    let report = rt.launch(&[&jar], "finddecaf", true, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    assert!(
        report["failed"]
            .to_string()
            .contains("Mixin service findClass decaf.rt.Bridge"),
        "{report}"
    );
    assert_eq!(observed(&report), "", "{report}");
    // Formatting as Fabric's `MixinLogger` does: an INFO message's arguments (and a null
    // level's, which is INFO) are formatted, a DEBUG one's never are; `\{}` is a literal.
    let report = rt.launch(&[&jar], "loggerformat", true, "");
    assert_eq!(observed(&report), "seen=IN", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    // Review r19 B1': a null message throws Fabric's NullPointerException at INFO and above (and
    // at a null level, which is INFO), uncounted; DEBUG runs nothing.
    // The message exactly, its quotes as ' (`outcome`).
    let npe = "NPE(Cannot invoke 'String.trim()' because 'msg' is null)";
    let report = rt.launch(&[&jar], "loggernull", true, "");
    assert_eq!(
        observed(&report),
        format!("info={npe}|infoArg={npe}|warnEx={npe}|nullLevel={npe}|debug=OK|debugEx=OK"),
        "{report}"
    );
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    // A mod's own exception, logged, is counted rather than rendered.
    let report = rt.launch(&[&jar], "loggerthrowable", true, "");
    assert_eq!(observed(&report), "logged", "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        json!([[
            "org/spongepowered/asm/logging/ILogger#log(Lorg/spongepowered/asm/logging/Level;Ljava/lang/String;Ljava/lang/Throwable;)V",
            1
        ]]),
        "{report}"
    );

    // A counted member that answers a reference: H2 hands back a placeholder of its
    // declared type (`IClassProvider` an interface, `InputStream` an abstract class with no
    // state, `Object`), and the stage refuses at its first use, `String.valueOf` in the
    // probe's concatenation, naming the member. That refusal is raised for the stage guard,
    // not logged as a second count: the call was counted when it returned. (Before H2's
    // placeholders each was refused at its return, and that refusal logged.)
    for (stage, member) in [
        ("resource", "IMixinService#getResourceAsStream"),
        // The transformer and its registry answer (realpack-r4); the registry's other members
        // still count.
        ("transformer", "transformer/ext/Extensions#getExtensions"),
    ] {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        let counted = report["unknown_host_calls"].as_array().unwrap();
        assert!(
            counted.len() == 1 && counted[0][0].as_str().unwrap().contains(member),
            "{stage}: {report}"
        );
        assert_eq!(report["bridge_refusals"], json!([]), "{stage}: {report}");
        let failed = report["failed"].to_string();
        assert!(
            failed.contains("java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;: unknown value from counted host call ")
                && failed.contains(&format!("{member}(")),
            "{stage}: {report}"
        );
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }

    // `add(IClassGenerator)` registers a synthetic-class generator: it counts, and returns.
    let report = rt.launch(&[&jar], "generator", true, "");
    assert_eq!(observed(&report), "generator=done", "{report}");
    let counted = report["unknown_host_calls"].as_array().unwrap();
    assert!(
        counted.len() == 1
            && counted[0][0].as_str().unwrap().contains(
                "transformer/ext/Extensions#add(Lorg/spongepowered/asm/mixin/transformer/ext/IClassGenerator;)V"
            ),
        "{report}"
    );
    assert_eq!(report["bridge_refusals"], json!([]), "{report}");

    for (stage, refusal) in [
        ("node", "Mixin service class bytes decaf.rt.Bridge"),
        (
            "reader",
            "org/objectweb/asm/ClassReader#<init>(Ljava/lang/String;)V",
        ),
    ] {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert!(report.to_string().contains(refusal), "{stage}: {report}");
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
}

/// The real pack's one use of Mixin's transformer (spark, NotEnoughCrashes, c2me's
/// worldgen-threading fix, Do a Barrel Roll's MixinSquared): a config plugin's `onLoad` takes
/// the active transformer, checks it is an `IMixinTransformer` whose registry is `Extensions`,
/// and adds an `IExtension`. On Fabric Loader 0.20.1 the transformer is sponge-mixin 0.17.5's
/// `MixinTransformer` (its constructor makes itself the active one) and `MixinProcessor.select`
/// runs the plugins' `onLoad` before `Extensions.select`, so the extension is active for the
/// weave. Decaf runs that same Mixin build and answers the same objects: the JVM's run counts
/// nothing, and the extension's `preApply`/`postApply` run when the target is woven. The one
/// count is the interpreter's own copy of `onLoad` (docs/hotspot/mixin.md, "Plugin `onLoad`
/// before the first mod class": its host calls are seen twice), which has no transformer to
/// answer. Before the fix the JVM's call counted too, and selection refused.
#[test]
fn a_plugin_registers_a_transformer_extension_as_on_fabric() {
    let work = work("extension");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let on_load = r#"
        Object t = org.spongepowered.asm.mixin.MixinEnvironment.getCurrentEnvironment().getActiveTransformer();
        StringBuilder seen = new StringBuilder("transformer=")
                .append(t instanceof org.spongepowered.asm.mixin.transformer.IMixinTransformer);
        if (t instanceof org.spongepowered.asm.mixin.transformer.IMixinTransformer mt) {
            Object registry = mt.getExtensions();
            seen.append(",registry=").append(registry instanceof org.spongepowered.asm.mixin.transformer.ext.Extensions)
                    .append(",class=").append(t.getClass().getName());
            if (registry instanceof org.spongepowered.asm.mixin.transformer.ext.Extensions ext) ext.add(new Ext());
        }
        Seen.log = seen.toString();"#;
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        (
            "demo/Seen.java",
            "package demo; public class Seen { public static String log = \"\"; }",
        ),
        (
            "demo/Ext.java",
            r#"package demo;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.transformer.ext.*;
public class Ext implements IExtension {
    public boolean checkActive(MixinEnvironment environment) { return true; }
    public void preApply(ITargetClassContext context) { Seen.log += ",pre"; }
    public void postApply(ITargetClassContext context) { Seen.log += ",post"; }
    public void export(MixinEnvironment environment, String name, boolean force, ClassNode node) {}
}"#,
        ),
        (
            "demo/Observe.java",
            r#"package demo; public class Observe { public static void run() {
    int count = Target.count();
    throw new AssertionError("OBSERVED " + Seen.log + ",count=" + count);
} }"#,
        ),
        ("demo/Plug.java", &plugin(on_load, "return true;")),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    let jar = rt.jar(
        "ext.jar",
        json!({"schemaVersion":1,"id":"ext","version":"1","mixins":["ext.mixins.json"],"entrypoints":{"main":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Seen", "demo/Ext", "demo/Observe", "demo/Plug", "demo/mixin/OnlyMixin"],
        vec![(
            "ext.mixins.json",
            br#"{"required":true,"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}"#
                .to_vec(),
        )],
    );
    // The rewrite cache would serve a warm launch's woven Target without a weave (and so
    // without the extension's calls); this launch is cold.
    let report = rt.launch(&[&jar], "main", true, "-Ddecaf.rewrite.cache=off");
    assert_eq!(
        observed(&report),
        "transformer=true,registry=true,class=org.spongepowered.asm.mixin.transformer.MixinTransformer,pre,post,count=42",
        "{report}"
    );
    assert_eq!(
        report["unknown_host_calls"],
        json!([[
            "org/spongepowered/asm/mixin/MixinEnvironment#getActiveTransformer()Ljava/lang/Object;",
            1
        ]]),
        "{report}"
    );
    assert_eq!(report["booted"], true, "{report}");
    assert_eq!(report["bridge_refusals"], json!([]), "{report}");
}

/// A config names its plugin, and Mixin's trusted code constructs it. Only a class the mod
/// loader defines is loaded: a JDK class (a `FileHandler` opens a log file in the host's home
/// directory) or one of Decaf's is refused, and the launch stops while selecting.
#[test]
fn config_plugin_outside_the_mods_is_refused() {
    let work = work("plugin-outside");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(FILES_SOURCES);
    for (file, plugin) in [
        ("jdk.jar", "java.util.logging.FileHandler"),
        ("decaf.jar", "decaf.rt.sandbox.Boundary"),
    ] {
        let config = format!(
            r#"{{"required":true,"package":"demo.mixin","plugin":"{plugin}","mixins":["ArgsMixin"]}}"#
        );
        let jar = files_jar(&rt, file, &config);
        let report = rt.launch(&[&jar], "reads", true, "");
        assert_eq!(report["verdict"], "refused", "{plugin}: {report}");
        assert!(
            report
                .to_string()
                .contains(&format!("Mixin service findClass {plugin}")),
            "{plugin}: {report}"
        );
        assert_eq!(observed(&report), "", "{plugin}: {report}");
    }
}

const DUCK_SOURCES: &[(&str, &str)] = &[
    (
        "demo/Startable.java",
        "package demo; public interface Startable { void start(); }",
    ),
    (
        "demo/Spin.java",
        r#"package demo; public class Spin extends Thread {
    public static volatile boolean STOP;
    public Spin() { setDaemon(true); }
    @Override public void run() { while (!STOP) Thread.onSpinWait(); }
}"#,
    ),
    (
        "demo/DuckWorker.java",
        "package demo; public class DuckWorker extends Spin implements Startable {}",
    ),
    (
        "demo/WovenWorker.java",
        "package demo; public class WovenWorker extends Spin {}",
    ),
    (
        "demo/mixin/WovenWorkerMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
@Mixin(demo.WovenWorker.class)
public abstract class WovenWorkerMixin implements demo.Startable {}"#,
    ),
    (
        "demo/OwnStart.java",
        r#"package demo; public class OwnStart extends Spin implements Startable {
    public static boolean OWN;
    @Override public void start() { OWN = true; }
}"#,
    ),
    (
        "demo/Starter.java",
        r#"package demo; public interface Starter {
    private void start() { Ducks.PRIVATE = true; }
    default void go() { start(); }
}"#,
    ),
    (
        "demo/PrivateStart.java",
        "package demo; public class PrivateStart extends Spin implements Starter {}",
    ),
    (
        "demo/FileOps.java",
        r#"package demo; public interface FileOps {
    boolean createNewFile() throws java.io.IOException;
    boolean exists();
}"#,
    ),
    (
        "demo/DuckFile.java",
        "package demo; public class DuckFile extends java.io.File implements FileOps { public DuckFile(String p) { super(p); } }",
    ),
    (
        "demo/WovenFile.java",
        "package demo; public class WovenFile extends java.io.File { public WovenFile(String p) { super(p); } }",
    ),
    (
        "demo/mixin/WovenFileMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
@Mixin(demo.WovenFile.class)
public abstract class WovenFileMixin implements demo.FileOps {}"#,
    ),
    (
        "demo/ParSrc.java",
        "package demo; public interface ParSrc { java.util.stream.Stream<String> parallelStream(); }",
    ),
    (
        "demo/WovenBag.java",
        r#"package demo; public class WovenBag extends java.util.ArrayList<String> {
    public WovenBag() { for (int i = 0; i < 20000; i++) add("x" + i); }
}"#,
    ),
    (
        "demo/mixin/WovenBagMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
@Mixin(demo.WovenBag.class)
public abstract class WovenBagMixin implements demo.ParSrc {}"#,
    ),
    (
        "demo/Ducks.java",
        r#"package demo;
import java.util.stream.Stream;
public class Ducks {
    public static boolean PRIVATE;
    static void out(String s) { throw new AssertionError("OBSERVED " + s); }
    static String start(Object w) {
        ((Startable) w).start();
        Thread worker = (Thread) w;
        boolean alive = worker.isAlive();
        Spin.STOP = true;
        try { worker.join(); } catch (InterruptedException e) { throw new AssertionError(e); }
        if (worker.isAlive()) throw new AssertionError("join did not finish");
        return "alive=" + alive;
    }
    static String file(Object f) throws Exception {
        return "created=" + ((FileOps) f).createNewFile() + ",exists=" + ((FileOps) f).exists();
    }
    static boolean forkJoin(Stream<String> s) {
        java.util.Set<String> names = java.util.concurrent.ConcurrentHashMap.newKeySet();
        s.forEach(x -> names.add(Thread.currentThread().getName()));
        return names.stream().anyMatch(n -> n.contains("ForkJoin"));
    }
    static String streams(Object b) {
        ParSrc p = (ParSrc) b;
        java.util.function.Supplier<Stream<String>> bound = p::parallelStream;
        java.util.function.Function<ParSrc, Stream<String>> unbound = ParSrc::parallelStream;
        return "duck=" + forkJoin(p.parallelStream()) + ",bound=" + forkJoin(bound.get())
                + ",unbound=" + forkJoin(unbound.apply(p));
    }
    public static void startPlain() { out(start(new DuckWorker())); }
    public static void startWoven() { out(start(new WovenWorker())); }
    public static void startOwn() { out(start(new OwnStart()) + ",own=" + OwnStart.OWN); }
    public static void startPrivate() {
        PrivateStart w = new PrivateStart();
        ((Starter) w).go();
        boolean alive = w.isAlive();
        Spin.STOP = true;
        out("private=" + PRIVATE + ",alive=" + alive);
    }
    public static void filePlain() throws Exception { out(file(new DuckFile("decaf-duck.txt"))); }
    public static void fileWoven() throws Exception { out(file(new WovenFile("decaf-duck.txt"))); }
    public static void streamWoven() { out(streams(new WovenBag())); }
}"#,
    ),
];

const DUCK_STAGES: [&str; 7] = [
    "startPlain",
    "startWoven",
    "startOwn",
    "startPrivate",
    "filePlain",
    "fileWoven",
    "streamWoven",
];

fn duck_jar(rt: &Runtime) -> PathBuf {
    rt.compile(DUCK_SOURCES);
    let stages: serde_json::Map<String, Value> = DUCK_STAGES
        .iter()
        .map(|s| (s.to_string(), json!([format!("demo.Ducks::{s}")])))
        .collect();
    let classes: Vec<&str> = DUCK_SOURCES
        .iter()
        .map(|(path, _)| path.trim_end_matches(".java"))
        .collect();
    rt.jar(
        "ducks.jar",
        json!({"schemaVersion":1,"id":"ducks","version":"1","mixins":["ducks.mixins.json"],"entrypoints":stages}),
        &classes,
        vec![(
            "ducks.mixins.json",
            br#"{"required":true,"package":"demo.mixin",
                 "mixins":["WovenWorkerMixin","WovenFileMixin","WovenBagMixin"]}"#
                .to_vec(),
        )],
    )
}

/// H6's dispatch hole: a call through a mod interface whose method a JDK class implements.
/// `class DuckWorker extends Thread implements Startable` makes `((Startable) w).start()`
/// select `Thread.start`, with or without Mixin (a mixin can add the interface too). The
/// boundary supervises the worker and counts the pre-join liveness poll exactly once. A
/// mod's own `start()` still runs, and a private interface method is never re-selected.
#[test]
fn duck_interface_start_gets_thread_start_policy() {
    let work = work("duck-start");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let jar = duck_jar(&rt);
    for (stage, with_mixin) in [("startPlain", false), ("startWoven", true)] {
        for cache in ["-Ddecaf.rewrite.cache=off", ""] {
            let report = rt.launch(&[&jar], stage, with_mixin, cache);
            assert_eq!(observed(&report), "alive=true", "{stage}: {report}");
            assert_eq!(
                report["unknown_host_calls"],
                json!([["java/lang/Thread#isAlive()Z", 1]]),
                "{stage}: {report}"
            );
        }
    }
    let report = rt.launch(&[&jar], "startOwn", false, "");
    assert_eq!(observed(&report), "alive=false,own=true", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    let report = rt.launch(&[&jar], "startPrivate", false, "");
    assert_eq!(observed(&report), "private=true,alive=false", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
}

/// The same hole over `java.io.File`: a duck `createNewFile` ran on the host's file system.
/// It now goes through H6's file model, so the host's working directory stays empty.
#[test]
fn duck_interface_file_calls_are_modelled() {
    let work = work("duck-file");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let jar = duck_jar(&rt);
    for (stage, with_mixin) in [("filePlain", false), ("fileWoven", true)] {
        let cwd = work.0.join(format!("cwd-{stage}"));
        fs::create_dir_all(&cwd).unwrap();
        let report = rt.launch_in(&cwd, &[&jar], stage, with_mixin, "");
        assert!(
            observed(&report).starts_with("created="),
            "{stage}: {report}"
        );
        assert_eq!(files_under(&cwd), Vec::<String>::new(), "{stage}: {report}");
    }
}

/// And over `Collection.parallelStream`, called directly and through bound and unbound
/// method references: every stream is H6's sequential model, never the common pool. Only a
/// mixin can build this shape (javac rejects a class whose interface's abstract method only
/// an unrelated interface's default implements); the JVM selects the default.
#[test]
fn duck_interface_parallel_stream_is_modelled() {
    let work = work("duck-stream");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let jar = duck_jar(&rt);
    let report = rt.launch(&[&jar], "streamWoven", true, "");
    assert_eq!(
        observed(&report),
        "duck=false,bound=false,unbound=false",
        "{report}"
    );
    assert_stream_not_real(&report);
}

/// `GatedMembers` (generated) holds every (name, descriptor) pair `GatedGen` derives from
/// H6's policy over the running JDK's inheritable methods and, since the second adversarial
/// round, the parent libraries' (`--lib`), plus the JDK interface members an extendable JDK
/// class selects to a gated one. A policy change that gates a new member fails here until the
/// set is regenerated (see `fixtures/GatedGen.java`).
#[test]
fn gated_members_cover_the_running_jdk() {
    let work = work("gated");
    let Some(libs) = mixin_libs() else {
        return;
    };
    let out = generator_classes(&work, &libs, "GatedGen");
    let mut check = Command::new("java");
    check
        .arg("-cp")
        .arg(&out)
        .args(["decaf.rt.sandbox.GatedGen", "--check"]);
    for jar in parent_library_jars(&libs) {
        check.arg("--lib").arg(jar);
    }
    let check = check.output().unwrap();
    assert!(
        check.status.success(),
        "{}{}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
}

/// r5b re-review m1': `GameCommands.fileInert`'s `StringReader` check (r5 re-review m2), which
/// no mod can reach end to end once the game's root is out of reach, pinned by a direct Java
/// check (`FILE_INERT_CHECK`): Brigadier's own `StringReader` is file-inert, a mod's subclass is
/// not.
#[test]
fn file_inert_takes_only_brigadiers_own_string_reader() {
    let work = work("file-inert");
    let Some(libs) = mixin_libs() else {
        return;
    };
    let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt");
    let sources: Vec<PathBuf> = ["", "sandbox", "logging"]
        .into_iter()
        .flat_map(|dir| fs::read_dir(rt.join(dir)).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "java"))
        .chain([write_source(
            &work.0,
            "decaf/rt/sandbox/FileInertCheck.java",
            FILE_INERT_CHECK,
        )])
        .collect();
    let out = work.0.join("classes-file-inert");
    fs::create_dir_all(&out).unwrap();
    // Brigadier is one of the parent's library jars, not a Mixin input.
    let jars = parent_library_jars(&libs);
    let entries: Vec<&Path> = jars.iter().map(PathBuf::as_path).collect();
    let cp = class_path(&entries);
    javac(&["-cp", &cp], &sources, &out);
    let run = Command::new("java")
        .arg("-cp")
        .arg(format!("{}:{cp}", out.display()))
        .arg("decaf.rt.sandbox.FileInertCheck")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && stdout.contains("FILE_INERT_OK"),
        "{stdout}{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

/// `file_inert_takes_only_brigadiers_own_string_reader`'s check, in package `decaf.rt.sandbox` for
/// `GameCommands.fileInert`. Here, not under `java/decaf/rt`: it needs Brigadier, and the runtime's
/// sources (fixtures too, in `bridge::bench`) compile with no library on the class path.
const FILE_INERT_CHECK: &str = r#"package decaf.rt.sandbox;

import com.mojang.brigadier.StringReader;

/**
 * r5b re-review m1': {@link GameCommands#fileInert} by its own answers. With the game's root
 * out of every mod's reach (r5 re-review B2), {@code getRelevantNodes} on the game's tree is
 * unreachable end to end, so its argument check is pinned here directly: Brigadier's own
 * {@code StringReader} (or none) is file-inert, a mod's subclass is not (its overrides can touch
 * files). Prints {@code FILE_INERT_OK}, or throws naming the first wrong answer.
 */
public final class FileInertCheck {
    private FileInertCheck() {}

    private static final String NODE = "com/mojang/brigadier/tree/CommandNode";
    private static final String DISPATCHER = "com/mojang/brigadier/CommandDispatcher";

    public static void main(String[] args) {
        check("getRelevantNodes(null)", GameCommands.fileInert(NODE, "getRelevantNodes", new Object[] {null, null}), true);
        check("getRelevantNodes(StringReader)",
                GameCommands.fileInert(NODE, "getRelevantNodes", new Object[] {null, new StringReader("tp")}), true);
        check("getRelevantNodes(a subclass)",
                GameCommands.fileInert(NODE, "getRelevantNodes", new Object[] {null, new StringReader("tp") {}}), false);
        check("getChild", GameCommands.fileInert(NODE, "getChild", new Object[] {null, "tp"}), true);
        check("getRoot", GameCommands.fileInert(DISPATCHER, "getRoot", new Object[] {null}), true);
        check("parse", GameCommands.fileInert(DISPATCHER, "parse", new Object[] {null, "tp", null}), false);
        System.out.println("FILE_INERT_OK");
    }

    private static void check(String what, boolean answer, boolean expected) {
        if (answer != expected) throw new AssertionError(what + ": fileInert answered " + answer);
    }
}
"#;

/// Writes `text` to `rel` under `dir`, its directories made, and answers the path.
fn write_source(dir: &Path, rel: &str, text: &str) -> PathBuf {
    let path = dir.join("src").join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

/// `GatedGen --check` is two-sided, as `LibraryGen --check` is: a committed `GatedMembers`
/// holding pairs that the JDK and jars no longer produce is stale and fails too. Leaving Guava
/// out of the jars stands in for a library removed after the last regeneration: its service
/// classes' gated pairs are then in the table and produced by nothing (a missing-only check
/// passes this, since the smaller set misses nothing).
#[test]
fn gated_members_check_fails_on_a_stale_pair() {
    let work = work("gated-stale");
    let Some(libs) = mixin_libs() else {
        return;
    };
    let out = generator_classes(&work, &libs, "GatedGen");
    let jars = parent_library_jars(&libs);
    let guava = |jar: &PathBuf| {
        jar.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("guava-"))
    };
    assert!(jars.iter().any(guava), "no Guava jar among {jars:?}");
    let mut check = Command::new("java");
    check
        .arg("-cp")
        .arg(&out)
        .args(["decaf.rt.sandbox.GatedGen", "--check"]);
    for jar in jars.iter().filter(|jar| !guava(jar)) {
        check.arg("--lib").arg(jar);
    }
    let check = check.output().unwrap();
    let stdout = String::from_utf8_lossy(&check.stdout);
    assert!(!check.status.success(), "{stdout}");
    assert!(stdout.contains("stale hash 0x"), "{stdout}");
    assert!(stdout.contains(" 0 missing, "), "{stdout}");
}

/// The runtime classes plus one generator from `sandbox/fixtures`, compiled into `work`.
fn generator_classes(work: &Work, libs: &[PathBuf], generator: &str) -> PathBuf {
    let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt");
    let sources: Vec<PathBuf> = ["", "sandbox", "logging"]
        .into_iter()
        .flat_map(|dir| fs::read_dir(rt.join(dir)).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "java"))
        .chain([rt.join(format!("sandbox/fixtures/{generator}.java"))])
        .collect();
    let out = work.0.join(format!("classes-{generator}"));
    fs::create_dir_all(&out).unwrap();
    let cp = class_path(&libs.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    javac(&["-cp", &cp], &sources, &out);
    out
}

/// H7 adversarial round 2: every jar of the parent's library directory (`scratch/libs`: the
/// game libraries of libs.tgz, the Mixin runtime and Gson), the input of both generators.
fn parent_library_jars(libs: &[PathBuf]) -> Vec<PathBuf> {
    let dir = libs[0].parent().unwrap();
    let mut jars: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jar"))
        .collect();
    jars.sort();
    jars
}

/// H7 adversarial round 2: the game libraries besides Mixin and Gson that the tests put on
/// the parent class path: libs.tgz's (Guava, commons-io, JOML, fastutil, netty, ...) and
/// `scripts/fetch_gamelibs.sh`'s oshi, JNA and LWJGL core (`DECAF_GAME_LIBS` names another
/// directory), or `None` (with a note) when they were not fetched.
fn game_libs(libs: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let fetched = std::env::var_os("DECAF_GAME_LIBS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scratch/gamelibs"));
    let mut jars: Vec<PathBuf> = parent_library_jars(libs)
        .into_iter()
        .filter(|p| !libs.contains(p))
        .chain(
            fs::read_dir(&fetched)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "jar")),
        )
        .collect();
    jars.sort();
    let named = |prefix: &str| {
        jars.iter().any(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix))
        })
    };
    let wanted = [
        "guava-",
        "commons-io-",
        "joml-",
        "fastutil-",
        "oshi-core-",
        "jna-",
        "lwjgl-",
        "logging-",
    ];
    if !wanted.iter().all(|prefix| named(prefix)) {
        let note = format!(
            "library-policy tests skipped: no game libraries (run scripts/fetch_inputs.sh; {})",
            fetched.display()
        );
        assert!(std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(), "{note}");
        eprintln!("{note}");
        return None;
    }
    Some(jars)
}

/// `LibraryMembers` (generated) is `LibraryGen`'s analysis of the parent libraries, and
/// `LibraryPolicy` has a family for every package of every parent jar and every parent-first
/// prefix of Fabric's loader. A library added to the parent, or a new parent-first prefix,
/// fails here until it is classified (docs/hotspot/sandbox.md, "Game libraries").
#[test]
fn library_policy_covers_the_parent_libraries() {
    let work = work("library-tables");
    let Some(libs) = mixin_libs() else {
        return;
    };
    let Some(extra) = game_libs(&libs) else {
        return;
    };
    let out = generator_classes(&work, &libs, "LibraryGen");
    let run = |args: &mut Command| {
        let output = args.output().unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let mut check = Command::new("java");
    check
        .args(["-Xss64m", "-cp"])
        .arg(&out)
        .args(["decaf.rt.sandbox.LibraryGen", "--check"])
        .args(parent_library_jars(&libs));
    run(&mut check);
    // The parent-first prefixes, read from the loader's source.
    let loader = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt/fabric/FabricClassLoader.java"),
    )
    .unwrap();
    let body = loader
        .split("static final String[] PARENT_FIRST_PREFIXES = {")
        .nth(1)
        .unwrap()
        .split("\n    };")
        .next()
        .unwrap();
    let prefixes: Vec<&str> = body
        .lines()
        .map(|line| line.split("//").next().unwrap())
        .flat_map(|line| line.split('"').skip(1).step_by(2))
        .collect();
    assert!(prefixes.contains(&"io.netty."), "{prefixes:?}");
    let mut coverage = Command::new("java");
    coverage
        .arg("-cp")
        .arg(&out)
        .args(["decaf.rt.sandbox.LibraryGen", "--coverage"]);
    for prefix in prefixes {
        coverage.args(["--prefix", prefix]);
    }
    coverage.args(parent_library_jars(&libs)).args(&extra);
    run(&mut coverage);
}

const LIBRARY_SOURCES: &[(&str, &str)] = &[
    (
        "demo/Addr.java",
        "package demo; public interface Addr { org.joml.Matrix4f setFromAddress(long address); }",
    ),
    (
        "demo/DuckMatrix.java",
        "package demo; public class DuckMatrix extends org.joml.Matrix4f implements Addr {}",
    ),
    (
        "demo/IoOp.java",
        "package demo; public interface IoOp { void run(java.io.File f) throws Exception; }",
    ),
    (
        "demo/Libs.java",
        r#"package demo;
import java.io.File;
import java.util.concurrent.*;
public class Libs {
    static void out(String s) { throw new AssertionError("OBSERVED " + s); }
    public static void guava() throws Exception {
        com.google.common.io.Files.write(new byte[] {120}, new File("guava.txt"));
        out("guava=returned");
    }
    public static void commonsIo() throws Exception {
        org.apache.commons.io.FileUtils.writeStringToFile(new File("cio.txt"), "x", java.nio.charset.StandardCharsets.UTF_8);
        out("cio=returned");
    }
    public static void reference() throws Exception {
        IoOp touch = org.apache.commons.io.FileUtils::touch;
        touch.run(new File("ref.txt"));
        out("ref=returned");
    }
    @SuppressWarnings("deprecation")
    public static void constructor() throws Exception {
        new org.apache.commons.io.output.FileWriterWithEncoding(new File("ctor.txt"), "UTF-8").close();
        out("ctor=returned");
    }
    public static void executor() throws Exception {
        ThreadPoolExecutor pool = new ThreadPoolExecutor(1, 1, 0, TimeUnit.SECONDS, new LinkedBlockingQueue<Runnable>());
        var decorated = com.google.common.util.concurrent.MoreExecutors.listeningDecorator(pool);
        out("thread=" + decorated.submit(() -> Thread.currentThread().getName()).get());
    }
    public static void workerLibrary() throws Exception {
        var builder = com.google.common.cache.CacheBuilder.newBuilder();
        java.util.function.Supplier<com.google.common.cache.Cache<Object, Object>> build = builder::build;
        java.util.function.Supplier<com.google.gson.Gson> make = com.google.gson.Gson::new;
        var gson = make.get();
        java.util.function.BiConsumer<Object, Appendable> serialize = gson::toJson;
        StringBuilder output = new StringBuilder();
        build.get().put("k", "v");
        org.slf4j.MDC.put("caller", "intact");
        var pool = Executors.newSingleThreadExecutor();
        try {
            for (Runnable callback : java.util.List.<Runnable>of(
                    () -> builder.build(), build::get, () -> gson.toJson(1, output), () -> serialize.accept(2, output),
                    () -> org.slf4j.MDC.put("caller", "changed"), org.slf4j.MDC::clear)) {
                pool.submit(callback).get();
            }
        } finally {
            pool.shutdown();
        }
        serialize.accept(7, output);
        out("outside=" + output + "/" + build.get().size() + "/" + org.slf4j.MDC.get("caller"));
    }
    public static void workerMdc() throws Exception {
        var pool = Executors.newSingleThreadExecutor();
        var adapter = org.slf4j.MDC.getMDCAdapter();
        var binding = (org.apache.logging.slf4j.Log4jMDCAdapter) adapter;
        StringBuilder values = new StringBuilder();
        try (var entry = org.slf4j.MDC.putCloseable("caller", "intact")) {
            java.util.function.BiConsumer<String, String> put = adapter::put;
            java.util.function.BiConsumer<String, String> bound = binding::put;
            for (Runnable callback : java.util.List.<Runnable>of(
                    () -> entry.close(), entry::close,
                    () -> adapter.put("caller", "interface"), () -> put.accept("caller", "bound"),
                    () -> binding.put("caller", "binding"), () -> bound.accept("caller", "concrete"))) {
                adapter.put("caller", "intact");
                pool.submit(callback).get();
                values.append(org.slf4j.MDC.get("caller")).append('/');
            }
            bound.accept("caller", "outside");
            values.append(adapter.get("caller"));
        } finally {
            pool.shutdown();
        }
        out("mdc=" + values + "/" + org.slf4j.MDC.get("caller"));
    }
    public static void libraryHandles() throws Throwable {
        var lookup = java.lang.invoke.MethodHandles.lookup();
        var gson = new com.google.gson.Gson();
        var output = new StringBuilder();
        var builder = com.google.common.cache.CacheBuilder.newBuilder();
        var serialize = lookup.findVirtual(com.google.gson.Gson.class, "toJson",
                java.lang.invoke.MethodType.methodType(void.class, Object.class, Appendable.class)).bindTo(gson);
        var build = lookup.unreflect(com.google.common.cache.CacheBuilder.class.getMethod("build"));
        var put = lookup.findStatic(org.slf4j.MDC.class, "put",
                java.lang.invoke.MethodType.methodType(void.class, String.class, String.class));
        put.invokeExact("caller", "intact");
        serialize.invokeExact((Object) 1, (Appendable) output);
        var pool = Executors.newSingleThreadExecutor();
        try {
            pool.submit(() -> {
                try {
                    serialize.invokeExact((Object) 2, (Appendable) output);
                    build.invoke(builder);
                    put.invokeExact("caller", "changed");
                } catch (Throwable t) {
                    throw new AssertionError(t);
                }
            }).get();
        } finally {
            pool.shutdown();
        }
        serialize.invokeExact((Object) 3, (Appendable) output);
        var cache = (com.google.common.cache.Cache<?, ?>) build.invokeExact(builder);
        out("handles=" + output + "/" + cache.size() + "/" + org.slf4j.MDC.get("caller"));
    }
    public static void libraryHandleBind() throws Exception {
        java.lang.invoke.MethodHandles.lookup().bind(new com.google.gson.Gson(), "toJson",
                java.lang.invoke.MethodType.methodType(void.class, Object.class, Appendable.class));
        out("unchecked bound handle");
    }
    public static void indirectClose() throws Throwable {
        var pool = Executors.newSingleThreadExecutor();
        var close = java.lang.invoke.MethodHandles.lookup().findVirtual(java.io.Closeable.class, "close",
                java.lang.invoke.MethodType.methodType(void.class));
        try (var entry = org.slf4j.MDC.putCloseable("caller", "intact")) {
            pool.submit(() -> {
                try {
                    close.invokeExact((java.io.Closeable) entry);
                } catch (Throwable e) {
                    throw new AssertionError(e);
                }
            }).get();
            out("indirect=" + org.slf4j.MDC.get("caller"));
        } finally {
            pool.shutdown();
        }
    }
    public static void indirectHandles() throws Throwable {
        var lookup = java.lang.invoke.MethodHandles.lookup();
        var noAccess = lookup.dropLookupMode(java.lang.invoke.MethodHandles.Lookup.PUBLIC);
        var type = java.lang.invoke.MethodType.methodType(void.class);
        var method = java.io.Closeable.class.getMethod("close");
        try {
            noAccess.findVirtual(java.io.Closeable.class, "close", type);
            throw new AssertionError("findVirtual bypassed access checks");
        } catch (IllegalAccessException expected) {}
        try {
            noAccess.unreflect(method);
            throw new AssertionError("unreflect bypassed access checks");
        } catch (IllegalAccessException expected) {}

        var pool = Executors.newSingleThreadExecutor();
        int[] calls = {0};
        java.io.Closeable local = () -> calls[0]++;
        StringBuilder values = new StringBuilder();
        try {
            for (var close : java.util.List.of(lookup.findVirtual(java.io.Closeable.class, "close", type),
                    lookup.unreflect(method))) {
                var reader = new java.io.StringReader("open");
                java.io.Closeable entry = org.slf4j.MDC.putCloseable("caller", "intact");
                var bound = close.bindTo(entry);
                // Use one handle on mod, library and JDK receivers. A cached selection
                // must still check the task marker when the very same receiver returns.
                close.invokeExact(local);
                pool.submit(() -> {
                    try {
                        close.invokeExact(entry);
                        close.invokeExact(local);
                        close.invokeExact((java.io.Closeable) reader);
                        try {
                            close.invokeExact((java.io.Closeable) null);
                            throw new AssertionError("missing null receiver check");
                        } catch (NullPointerException expected) {}
                    } catch (Throwable e) {
                        throw new AssertionError(e);
                    }
                }).get();
                try {
                    reader.read();
                    throw new AssertionError("reader still open");
                } catch (java.io.IOException expected) {}
                values.append(org.slf4j.MDC.get("caller")).append('/');
                close.invokeExact(entry);
                values.append(org.slf4j.MDC.get("caller")).append('/');
                org.slf4j.MDC.put("caller", "bound");
                pool.submit(() -> {
                    try { bound.invokeExact(); }
                    catch (Throwable e) { throw new AssertionError(e); }
                }).get();
                values.append(org.slf4j.MDC.get("caller")).append('/');
                bound.invokeExact();
                values.append(org.slf4j.MDC.get("caller")).append('/');
            }
        } finally {
            pool.shutdown();
        }
        out("mixed=" + values + calls[0]);
    }
    public static void reflectiveClose() throws Exception {
        var method = java.io.Closeable.class.getMethod("close");
        var entry = org.slf4j.MDC.putCloseable("caller", "intact");
        var pool = Executors.newSingleThreadExecutor();
        try {
            pool.submit(() -> { method.invoke(entry); return null; }).get();
        } finally {
            pool.shutdown();
        }
        String retained = org.slf4j.MDC.get("caller");
        method.invoke(entry);
        out("reflect=" + retained + "/" + org.slf4j.MDC.get("caller"));
    }
    public static void workerLibraryConstructor() throws Exception {
        java.util.function.Supplier<com.google.gson.Gson> make = com.google.gson.Gson::new;
        var pool = Executors.newSingleThreadExecutor();
        try {
            if (pool.submit(() -> make.get()).get() == null) throw new AssertionError("missing Gson");
        }
        finally { pool.shutdown(); }
        out("constructor ran");
    }
    public static void oshi() throws Exception {
        oshi.util.ExecutingCommand.runNative("touch oshi.txt");
        out("oshi=returned");
    }
    // hotspot-librarygen: encodeString allocates from ByteBufAllocator.DEFAULT (off-heap) and
    // touches CharsetUtil's thread-local encoder cache, both in netty-common's COUNT family.
    public static void netty() {
        io.netty.buffer.ByteBufUtil.encodeString(io.netty.buffer.ByteBufAllocator.DEFAULT,
                java.nio.CharBuffer.wrap("hello"), java.nio.charset.StandardCharsets.ISO_8859_1);
        out("netty=returned");
    }
    // Real pack: Minecraft's com.mojang:logging is on the parent (scripts/fetch_mojang_logging.sh),
    // COUNT family, except getLogger(), which answers the caller's logger from the game's Log4j
    // binding (MojangLogging; docs/hotspot/sandbox.md, "Game logging").
    public static void logUtils() {
        org.slf4j.Logger logger = com.mojang.logging.LogUtils.getLogger();
        out("logutils=" + logger.getName());
    }
    // slf4j is bound to the game's Log4j (GameLogging), so its factories and the MDC answer as in
    // the game. Until that binding, the real-pack round counted these calls (a stopgap).
    public static void slf4j() {
        org.slf4j.Logger logger = org.slf4j.LoggerFactory.getLogger("demo");
        org.slf4j.Marker marker = org.slf4j.MarkerFactory.getMarker("demo");
        org.slf4j.MDC.put("k", "v");
        out("slf4j=" + logger.getClass().getSimpleName() + "/" + marker.getClass().getSimpleName()
                + "/" + org.slf4j.MDC.get("k"));
    }
    public static void memory() { out("memory=" + org.lwjgl.system.MemoryUtil.nmemAlloc(16)); }
    public static void jna() { new com.sun.jna.Memory(8); out("jna=returned"); }
    public static void duck() { ((Addr) new DuckMatrix()).setFromAddress(0L); out("duck=returned"); }
    public static void pure() {
        var list = com.google.common.collect.ImmutableList.of("a", "b");
        int[] sorted = {3, 1, 2};
        it.unimi.dsi.fastutil.ints.IntArrays.quickSort(sorted);
        var ints = it.unimi.dsi.fastutil.ints.IntArrayList.wrap(sorted);
        String json = new com.google.gson.Gson().toJson(java.util.Map.of("k", 1));
        float m30 = new org.joml.Matrix4f().translate(1, 2, 3).m30();
        // hotspot-librarygen: LocalCache reaches guava util/concurrent (COUNT) only through
        // LibraryGen's INERT members (exceptions, completed futures, directExecutor).
        com.google.common.cache.LoadingCache<String, String> cache = com.google.common.cache.CacheBuilder
                .newBuilder().maximumSize(4).build(com.google.common.cache.CacheLoader.from(k -> k + "!"));
        out("pure=" + list + ints + json.length() + m30 + cache.getUnchecked("x"));
    }
}"#,
    ),
];

/// H7 adversarial round 2: the parent's game libraries run as trusted code, so before this
/// round a mod's call into one ran with no policy: Guava's `Files.write` and commons-io's
/// `writeStringToFile` created host files, a Guava-decorated `ThreadPoolExecutor` ran a real
/// worker thread, and oshi spawned a process. Every library family now has a policy: file
/// and executor libraries count (constructors refuse), raw memory and native code refuse,
/// and the in-memory libraries pass except the members `LibraryGen` finds reaching the host.
/// Method references, constructors and a call through a mod interface (SELECT) get the same
/// policy as a direct call, and the host's working directory stays empty.
#[test]
fn parent_library_calls_are_gated() {
    let work = work("libraries");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    rt.compile_with(LIBRARY_SOURCES, &extra);
    let stages = [
        "guava",
        "commonsIo",
        "reference",
        "constructor",
        "executor",
        "workerLibrary",
        "workerLibraryConstructor",
        "indirectClose",
        "indirectHandles",
        "reflectiveClose",
        "workerMdc",
        "libraryHandles",
        "libraryHandleBind",
        "netty",
        "oshi",
        "logUtils",
        "slf4j",
        "memory",
        "jna",
        "duck",
        "pure",
    ];
    let entrypoints: serde_json::Map<String, Value> = stages
        .iter()
        .map(|s| (s.to_string(), json!([format!("demo.Libs::{s}")])))
        .collect();
    let jar = rt.jar(
        "libs.jar",
        json!({"schemaVersion":1,"id":"libs","version":"1","entrypoints":entrypoints}),
        &["demo/Addr", "demo/DuckMatrix", "demo/IoOp", "demo/Libs"],
        vec![],
    );
    for (stage, seen, member) in [
        (
            "guava",
            "guava=returned",
            "com/google/common/io/Files#write([BLjava/io/File;)V",
        ),
        (
            "commonsIo",
            "cio=returned",
            "org/apache/commons/io/FileUtils#writeStringToFile(Ljava/io/File;Ljava/lang/String;Ljava/nio/charset/Charset;)V",
        ),
        (
            "reference",
            "ref=returned",
            "org/apache/commons/io/FileUtils#touch(Ljava/io/File;)V",
        ),
    ] {
        let cwd = work.0.join(format!("cwd-{stage}"));
        fs::create_dir_all(&cwd).unwrap();
        let report = rt.launch_with(&cwd, &[&jar], stage, &extra, "");
        assert_eq!(observed(&report), seen, "{stage}: {report}");
        for member in member.split('|') {
            assert!(
                report["unknown_host_calls"].to_string().contains(member),
                "{stage}: {member}: {report}"
            );
        }
        assert_eq!(files_under(&cwd), Vec::<String>::new(), "{stage}: {report}");
    }
    // The game's logging answers as in the game, with nothing counted ("Game logging").
    for (stage, seen) in [
        ("logUtils", "logutils=demo.Libs"),
        ("slf4j", "slf4j=Log4jLogger/Log4jMarker/v"),
    ] {
        let cwd = work.0.join(format!("cwd-{stage}"));
        fs::create_dir_all(&cwd).unwrap();
        let report = rt.launch_with(&cwd, &[&jar], stage, &extra, "");
        assert_eq!(observed(&report), seen, "{stage}: {report}");
        assert_eq!(report["unknown_host_call_count"], 0, "{stage}: {report}");
        assert_eq!(files_under(&cwd), Vec::<String>::new(), "{stage}: {report}");
    }
    // Each Future.get observes a real worker's effects on shared objects.
    // The worker's MDC remains separate from the dispatch thread's MDC, even
    // through reflection, previously bound handles and repeated submissions.
    for (stage, seen) in [
        ("indirectClose", "indirect=intact"),
        (
            "indirectHandles",
            "mixed=intact/null/bound/null/intact/null/bound/null/4",
        ),
        ("reflectiveClose", "reflect=intact/null"),
        (
            "workerMdc",
            "mdc=intact/intact/intact/intact/intact/intact/outside/null",
        ),
        ("libraryHandles", "handles=123/0/intact"),
        ("workerLibrary", "outside=127/0/intact"),
        ("workerLibraryConstructor", "constructor ran"),
    ] {
        let cwd = work.0.join(format!("cwd-{stage}"));
        fs::create_dir_all(&cwd).unwrap();
        let report = rt.launch_with(&cwd, &[&jar], stage, &extra, "");
        assert_eq!(observed(&report), seen, "{stage}: {report}");
        assert_eq!(report["unknown_host_calls"], json!([]), "{stage}: {report}");
        assert_eq!(report["bridge_refusals"], json!([]), "{stage}: {report}");
    }
    for (stage, member) in [
        (
            "libraryHandleBind",
            "com/google/gson/Gson#toJson(Ljava/lang/Object;Ljava/lang/Appendable;)V",
        ),
        (
            "constructor",
            "org/apache/commons/io/output/FileWriterWithEncoding#<init>(Ljava/io/File;Ljava/lang/String;)V",
        ),
        (
            "executor",
            "com/google/common/util/concurrent/MoreExecutors#listeningDecorator",
        ),
        (
            "oshi",
            "oshi/util/ExecutingCommand#runNative(Ljava/lang/String;)Ljava/util/List;",
        ),
        // Counted: its placeholder buffer refuses when the bridge sees it used.
        (
            "netty",
            "io/netty/buffer/ByteBufUtil#encodeString(Lio/netty/buffer/ByteBufAllocator;Ljava/nio/CharBuffer;Ljava/nio/charset/Charset;)Lio/netty/buffer/ByteBuf;",
        ),
        ("memory", "org/lwjgl/system/MemoryUtil#nmemAlloc(J)J"),
        ("jna", "com/sun/jna/Memory#<init>(J)V"),
        (
            "duck",
            "org/joml/Matrix4f#setFromAddress(J)Lorg/joml/Matrix4f;",
        ),
    ] {
        let cwd = work.0.join(format!("cwd-{stage}"));
        fs::create_dir_all(&cwd).unwrap();
        let report = rt.launch_with(&cwd, &[&jar], stage, &extra, "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert!(report.to_string().contains(member), "{stage}: {report}");
        assert_eq!(observed(&report), "", "{stage}: {report}");
        assert_eq!(files_under(&cwd), Vec::<String>::new(), "{stage}: {report}");
    }
    let cwd = work.0.join("cwd-pure");
    fs::create_dir_all(&cwd).unwrap();
    let report = rt.launch_with(&cwd, &[&jar], "pure", &extra, "");
    assert_eq!(observed(&report), "pure=[a, b][1, 2, 3]71.0x!", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
}

/// Gson's reflective entry points must run the same model as direct calls, even when a
/// captured member crosses the supervised executor boundary. Each refusal gets its own VM.
#[test]
fn gson_reflection_and_factory_handles() {
    let work = work("gson-reflection");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let source = r#"package demo;
import com.google.gson.*;
import com.google.gson.internal.ConstructorConstructor;
import com.google.gson.internal.bind.TypeAdapters;
import com.google.gson.reflect.TypeToken;
import com.mojang.brigadier.CommandDispatcher;
import java.lang.invoke.*;
import java.lang.reflect.InvocationTargetException;
import java.util.concurrent.Executors;

public class GsonCalls implements TypeAdapterFactory {
    public static class Data { public int n; }
    static Data data() { Data d = new Data(); d.n = 7; return d; }
    static Gson construct() throws Exception { return Gson.class.getConstructor().newInstance(); }
    static Gson build() throws Exception {
        var builder = new GsonBuilder().addReflectionAccessFilter(c -> ReflectionAccessFilter.FilterResult.ALLOW);
        return (Gson) GsonBuilder.class.getMethod("create").invoke(builder);
    }
    public static void reflection() throws Exception {
        var json = Gson.class.getMethod("toJson", Object.class);
        var append = Gson.class.getMethod("toJson", Object.class, Appendable.class);
        var adapter = Gson.class.getMethod("getAdapter", Class.class);
        for (Gson gson : new Gson[] {construct(), build()}) {
            String text = (String) json.invoke(gson, data());
            StringBuilder out = new StringBuilder();
            if (append.invoke(gson, data(), out) != null || !"{\"n\":7}".equals(text)
                    || !text.contentEquals(out) || gson.fromJson(text, Data.class).n != 7
                    || adapter.invoke(gson, Data.class) != gson.getAdapter(Data.class)) throw new AssertionError();
            try { json.invoke(gson, Double.NaN); throw new AssertionError(); }
            catch (InvocationTargetException e) { if (!(e.getCause() instanceof IllegalArgumentException)) throw e; }
        }
        var create = GsonBuilder.class.getMethod("create");
        Gson g = (Gson) create.invoke(new GsonBuilder(), (Object[]) null);
        if (!"{\"n\":7}".equals(g.toJson(data()))) throw new AssertionError();
        try { append.invoke(g, data(), new Object()); throw new AssertionError(); }
        catch (IllegalArgumentException expected) {}
        var factory = TypeAdapters.STRING_FACTORY;
        var token = TypeToken.get(String.class);
        var method = TypeAdapterFactory.class.getMethod("create", Gson.class, TypeToken.class);
        if (method.invoke(factory, g, token) != g.getAdapter(String.class)) throw new AssertionError();
        try {
            factory.getClass().getMethod("create", Gson.class, TypeToken.class).invoke(factory, g, token);
            throw new AssertionError();
        } catch (IllegalAccessException expected) {}
        try { create.invoke(new GsonBuilder(), 1); throw new AssertionError(); }
        catch (IllegalArgumentException expected) {}
        try { create.invoke(new Object()); throw new AssertionError(); }
        catch (IllegalArgumentException expected) {}
        try { create.invoke(null); throw new AssertionError(); }
        catch (NullPointerException expected) {}
        try { Gson.class.getConstructor().newInstance(1); throw new AssertionError(); }
        catch (IllegalArgumentException expected) {}
    }
    public static void constructorFilter() throws Exception { construct().getAdapter(CommandDispatcher.class); }
    public static void builderFilter() throws Exception { build().getAdapter(CommandDispatcher.class); }

    StringBuilder output;
    int calls;
    Gson seen;
    TypeToken<?> token;
    public <T> TypeAdapter<T> create(Gson g, TypeToken<T> t) {
        calls++;
        seen = g;
        token = t;
        if (output != null) {
            g.toJson(5, output);
            return null;
        }
        return g.getAdapter(t);
    }
    static MethodHandle find() throws Exception {
        return MethodHandles.lookup().findVirtual(TypeAdapterFactory.class, "create",
                MethodType.methodType(TypeAdapter.class, Gson.class, TypeToken.class));
    }
    static MethodHandle unreflect() throws Exception {
        return MethodHandles.lookup().unreflect(TypeAdapterFactory.class.getMethod("create", Gson.class, TypeToken.class));
    }
    public static void handles() throws Throwable {
        Gson g = new Gson();
        TypeToken<Data> t = TypeToken.get(Data.class);
        TypeAdapterFactory api = new GsonCalls();
        GsonCalls f = (GsonCalls) api;
        for (MethodHandle h : new MethodHandle[] {find(), unreflect()}) {
            TypeAdapter<Data> a = (TypeAdapter<Data>) h.invokeExact(api, g, t);
            if (f.seen != g || f.token != t || !"{\"n\":7}".equals(a.toJson(data()))) throw new AssertionError();
        }
        if (f.calls != 2) throw new AssertionError();
    }
    static Gson foreign() {
        return new ConstructorConstructor(java.util.Map.of(), true, java.util.List.of())
            .get(TypeToken.get(Gson.class)).construct();
    }
    public static void foreignReceiver() throws Exception {
        Gson.class.getMethod("toJson", Object.class).invoke(foreign(), data());
    }
    public static void foreignFactory() throws Throwable {
        find().invoke(TypeAdapters.STRING_FACTORY, foreign(), TypeToken.get(String.class));
    }
    public static void foreignUnreflect() throws Throwable {
        unreflect().invoke(TypeAdapters.STRING_FACTORY, foreign(), TypeToken.get(String.class));
    }
    public static void foreignReflect() throws Exception {
        TypeAdapterFactory.class.getMethod("create", Gson.class, TypeToken.class)
            .invoke(TypeAdapters.STRING_FACTORY, foreign(), TypeToken.get(String.class));
    }
    public static void worker() throws Throwable {
        var ctor = Gson.class.getConstructor();
        var builder = new GsonBuilder();
        var create = GsonBuilder.class.getMethod("create");
        var append = Gson.class.getMethod("toJson", Object.class, Appendable.class);
        var gson = ctor.newInstance();
        var serialize = MethodHandles.lookup().unreflect(append).bindTo(gson);
        var out = new StringBuilder();
        var find = find();
        var unreflect = unreflect();
        GsonCalls f = new GsonCalls();
        f.output = out;
        TypeAdapterFactory api = f;
        var token = TypeToken.get(Data.class);
        serialize.invokeExact((Object) 1, (Appendable) out);
        var pool = Executors.newSingleThreadExecutor();
        try {
            pool.submit(() -> {
                try {
                    ctor.newInstance();
                    create.invoke(builder);
                    append.invoke(gson, 2, out);
                    serialize.invokeExact((Object) 3, (Appendable) out);
                    api.create(gson, token);
                    find.invoke(api, gson, token);
                    unreflect.invoke(api, gson, token);
                } catch (Throwable t) { throw new AssertionError(t); }
            }).get();
        } finally { pool.shutdown(); }
        append.invoke(gson, 4, out);
        if (!"1235554".contentEquals(out) || f.calls != 3) throw new AssertionError(out + "/" + f.calls);
    }
}
"#;
    rt.compile_with(&[("demo/GsonCalls.java", source)], &extra);
    let stages = [
        "reflection",
        "handles",
        "worker",
        "constructorFilter",
        "builderFilter",
        "foreignReceiver",
        "foreignFactory",
        "foreignUnreflect",
        "foreignReflect",
    ];
    let entries: serde_json::Map<String, Value> = stages
        .iter()
        .map(|s| (s.to_string(), json!([format!("demo.GsonCalls::{s}")])))
        .collect();
    let jar = rt.jar(
        "gson.jar",
        json!({"schemaVersion":1,"id":"gsoncalls","version":"1","entrypoints":entries}),
        &["demo/GsonCalls", "demo/GsonCalls$Data"],
        vec![],
    );
    let run = |stage: &str| {
        let cwd = work.0.join(stage);
        fs::create_dir(&cwd).unwrap();
        let report = rt.launch_with(&cwd, &[&jar], stage, &extra, "");
        assert_eq!(report["entrypoints"], json!(["demo.GsonCalls"]), "{report}");
        report
    };
    for stage in ["reflection", "handles", "worker"] {
        let report = run(stage);
        assert_eq!(report["verdict"], "ran-clean", "{stage}: {report}");
        assert_eq!(report["unknown_host_call_count"], 0, "{stage}: {report}");
    }
    let filter =
        "com/google/gson/Gson: reflection into com/mojang/brigadier/CommandDispatcher (r5b B3')";
    let foreign = "com/google/gson/Gson: a Gson the sandbox did not make (r5b B3')";
    for (stage, refusal) in [
        ("constructorFilter", filter),
        ("builderFilter", filter),
        ("foreignReceiver", foreign),
        ("foreignFactory", foreign),
        ("foreignUnreflect", foreign),
        ("foreignReflect", foreign),
    ] {
        let report = run(stage);
        assert_eq!(
            report["bridge_refusals"],
            json!([refusal]),
            "{stage}: {report}"
        );
        assert_eq!(report["unknown_host_call_count"], 0, "{stage}: {report}");
    }
}

/// Interface dispatch must resolve only create, but guard the actual library implementation.
#[test]
fn gson_factory_dispatch() {
    let work = work("factory-dispatch");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        ("optional/ClientOnly.java", "package optional; public class ClientOnly {}"),
        ("com/google/gson/ParentFactory.java", r#"package com.google.gson;
import com.google.gson.reflect.TypeToken;
public class ParentFactory implements TypeAdapterFactory {
    public <T> TypeAdapter<T> create(Gson g, TypeToken<T> t) { return null; }
}"#),
        ("demo/OptionalFactory.java", r#"package demo;
import com.google.gson.*;
import com.google.gson.reflect.TypeToken;
public final class OptionalFactory implements TypeAdapterFactory {
    public void clientHook(optional.ClientOnly unused) {}
    public <T> TypeAdapter<T> create(Gson g, TypeToken<T> t) { return g.getAdapter(t); }
}"#),
        ("demo/PublicFactory.java", r#"package demo;
import com.google.gson.*;
import com.google.gson.reflect.TypeToken;
class PackageBase implements TypeAdapterFactory {
    // A final method prevents javac from adding a public bridge to the subclass.
    public final <T> TypeAdapter<T> create(Gson g, TypeToken<T> t) { return g.getAdapter(t); }
}
public final class PublicFactory extends PackageBase {}"#),
        ("demo/Factories.java", r#"package demo;
import com.google.gson.*;
import com.google.gson.internal.bind.ArrayTypeAdapter;
import com.google.gson.reflect.TypeToken;
import java.lang.invoke.*;
import java.lang.reflect.Method;
import java.util.concurrent.Executors;

public class Factories implements TypeAdapterFactory {
    public static class Data { public int n; }
    int calls;
    public <T> TypeAdapter<T> create(Gson g, TypeToken<T> t) {
        if (t.getRawType() == Data.class) {
            calls++;
            // A second, independently counted call if this callback ever runs in a task.
            g.toJson(1, new StringBuilder());
        }
        return null;
    }
    static Method method() throws Exception {
        return TypeAdapterFactory.class.getMethod("create", Gson.class, TypeToken.class);
    }
    static MethodHandle find() throws Exception {
        return MethodHandles.lookup().findVirtual(TypeAdapterFactory.class, "create",
                MethodType.methodType(TypeAdapter.class, Gson.class, TypeToken.class));
    }
    static MethodHandle unreflect() throws Exception { return MethodHandles.lookup().unreflect(method()); }
    static void optional(MethodHandle h, Method m) throws Throwable {
        checkAdapter(new OptionalFactory(), h, m);
    }
    static void checkAdapter(TypeAdapterFactory f, MethodHandle h, Method m) throws Throwable {
        Gson g = new Gson();
        TypeToken<String> t = TypeToken.get(String.class);
        Object a = h != null ? (TypeAdapter<?>) h.invokeExact(f, g, t)
            : m != null ? m.invoke(f, g, t) : f.create(g, t);
        if (a != g.getAdapter(String.class)) throw new AssertionError("adapter identity");
    }
    public static void optionalDirect() throws Throwable { optional(null, null); }
    public static void optionalFind() throws Throwable { optional(find(), null); }
    public static void optionalUnreflect() throws Throwable { optional(unreflect(), null); }
    public static void optionalReflect() throws Throwable { optional(null, method()); }
    public static void packageDirect() throws Throwable { checkAdapter(new PublicFactory(), null, null); }
    public static void packageFind() throws Throwable { checkAdapter(new PublicFactory(), find(), null); }
    public static void packageUnreflect() throws Throwable { checkAdapter(new PublicFactory(), unreflect(), null); }
    public static void packageReflect() throws Throwable { checkAdapter(new PublicFactory(), null, method()); }

    public static final class Inherited extends ParentFactory {
        public void clientHook(optional.ClientOnly unused) {}
    }
    static void inherited(MethodHandle h, Method m) throws Throwable {
        // Reuse a captured handle or Method across a mod override and a parent declaration.
        optional(h, m);
        TypeAdapterFactory f = new Inherited();
        var token = TypeToken.get(String.class);
        Gson foreign = new com.google.gson.internal.ConstructorConstructor(java.util.Map.of(), true, java.util.List.of())
                .get(TypeToken.get(Gson.class)).construct();
        // The first call primes the same site. The inherited method still needs provenance
        // checks when the next invocation supplies a different Gson.
        for (Gson g : new Gson[] {new Gson(), foreign}) {
            if (h != null) h.invoke(f, g, token);
            else if (m != null) m.invoke(f, g, token);
            else f.create(g, token);
        }
        throw new AssertionError("foreign Gson reached parent factory");
    }
    public static void inheritedDirect() throws Throwable { inherited(null, null); }
    public static void inheritedFind() throws Throwable { inherited(find(), null); }
    public static void inheritedUnreflect() throws Throwable { inherited(unreflect(), null); }
    public static void inheritedReflect() throws Throwable { inherited(null, method()); }

    static void array(MethodHandle h, Method m) throws Throwable {
        array(h, m, false);
        array(h, m, true);
    }
    static void array(MethodHandle h, Method m, boolean worker) throws Throwable {
        TypeAdapterFactory f = ArrayTypeAdapter.FACTORY;
        Factories recorder = new Factories();
        Gson g = new GsonBuilder().registerTypeAdapterFactory(recorder).create();
        var t = TypeToken.get(Data[].class);
        Runnable invoke = () -> {
            try {
                if (h != null) h.invoke(f, g, t);
                else if (m != null) m.invoke(f, g, t);
                else f.create(g, t);
            } catch (Throwable e) { throw new AssertionError(e); }
        };
        if (!worker) {
            invoke.run();
            if (recorder.calls != 1) throw new AssertionError("outside Data callbacks=" + recorder.calls);
            return;
        }
        var pool = Executors.newSingleThreadExecutor();
        try {
            pool.submit(invoke).get();
        } finally {
            pool.shutdown();
            if (recorder.calls != 1) throw new AssertionError("worker Data callbacks=" + recorder.calls);
        }
    }
    public static void arrayDirect() throws Throwable { array(null, null); }
    public static void arrayFind() throws Throwable { array(find(), null); }
    public static void arrayUnreflect() throws Throwable { array(unreflect(), null); }
    public static void arrayReflect() throws Throwable { array(null, method()); }
}"#),
    ]);
    // Simulate an extendable parent implementation without putting a mod class on the
    // parent class path. Only the subclass belongs to the mod.
    let parent = "com/google/gson/ParentFactory.class";
    let dest = rt.classes.join(parent);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::copy(rt.fixture.join(parent), dest).unwrap();
    let stages = [
        "optionalDirect",
        "optionalFind",
        "optionalUnreflect",
        "optionalReflect",
        "packageDirect",
        "packageFind",
        "packageUnreflect",
        "packageReflect",
        "inheritedDirect",
        "inheritedFind",
        "inheritedUnreflect",
        "inheritedReflect",
        "arrayDirect",
        "arrayFind",
        "arrayUnreflect",
        "arrayReflect",
    ];
    let entries: serde_json::Map<String, Value> = stages
        .iter()
        .map(|s| (s.to_string(), json!([format!("demo.Factories::{s}")])))
        .collect();
    // ClientOnly is compile-only, absent from both the launch jar and the parent.
    let jar = rt.jar(
        "factory.jar",
        json!({"schemaVersion":1,"id":"factories","version":"1","entrypoints":entries}),
        &[
            "demo/Factories",
            "demo/Factories$Data",
            "demo/OptionalFactory",
            "demo/PublicFactory",
            "demo/PackageBase",
            "demo/Factories$Inherited",
        ],
        vec![],
    );
    for stage in stages {
        let cwd = work.0.join(stage);
        fs::create_dir(&cwd).unwrap();
        let report = rt.launch_in(&cwd, &[&jar], stage, true, "");
        assert_eq!(
            report["entrypoints"],
            json!(["demo.Factories"]),
            "{stage}: {report}"
        );
        if stage.starts_with("inherited") {
            assert_eq!(
                report["bridge_refusals"],
                json!(["com/google/gson/Gson: a Gson the sandbox did not make (r5b B3')"]),
                "{stage}: {report}"
            );
            assert_eq!(report["unknown_host_call_count"], 0, "{stage}: {report}");
        } else if stage.starts_with("optional") || stage.starts_with("package") {
            assert_eq!(report["verdict"], "ran-clean", "{stage}: {report}");
            assert_eq!(
                report["scale"]["phases"]["missing"]["count"], 0,
                "{stage}: {report}"
            );
        } else {
            assert!(stage.starts_with("array"));
            assert_eq!(report["verdict"], "ran-clean", "{stage}: {report}");
            assert_eq!(report["unknown_host_calls"], json!([]), "{stage}: {report}");
        }
    }
}

/// Game logging (docs/hotspot/sandbox.md, "Game logging"): the probe in `tests/logging`, as a
/// Fabric mod on the parent's logging libraries, compiled into `rt`, in a jar with `extra`
/// resources.
fn logging_probe(
    rt: &Runtime,
    libs: &[PathBuf],
    file: &str,
    extra: Vec<(&str, Vec<u8>)>,
) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/logging");
    let rows = fs::read_to_string(dir.join("LogRows.java")).unwrap();
    let probe = fs::read_to_string(dir.join("DecafProbe.java")).unwrap();
    let holes = fs::read_to_string(dir.join("Holes.java")).unwrap();
    rt.compile_with(
        &[
            ("probe/LogRows.java", &rows),
            ("probe/DecafProbe.java", &probe),
            ("probe/Holes.java", &holes),
        ],
        libs,
    );
    let classes = [
        "probe/LogRows",
        "probe/LogRows$Counted",
        "probe/LogRows$Boom",
        "probe/LogRows$Msg",
        "probe/LogRows$MultiMsg",
        "probe/DecafProbe",
        "probe/DecafProbe$BadThrowable",
        "probe/DecafProbe$Reporting",
        "probe/DecafProbe$Windowed",
        "probe/DecafProbe$FailingStream",
        "probe/Holes",
        "probe/Holes$StealFactory",
        "probe/Holes$ModSource",
    ];
    // Each attack of Holes.java runs, then Holes::live reports what the game's logging answers.
    let attack = |name: &str| json!([format!("probe.Holes::{name}"), "probe.Holes::live"]);
    rt.jar(
        file,
        json!({"schemaVersion":1,"id":"logprobe","version":"1","entrypoints":{
            "main":["probe.DecafProbe::rows"],
            "client":["probe.DecafProbe::rows"],
            "loud":["probe.DecafProbe::loud"],
            "jpl":["probe.DecafProbe::jpl"],
            "badThrowable":["probe.DecafProbe::badThrowable"],
            "julHandlers":["probe.DecafProbe::julHandlers"],
            "julWindow":["probe.DecafProbe::julWindow"],
            "counted":["probe.DecafProbe::counted"],
            "steal": attack("steal"),
            "status": attack("status"),
            "listener": attack("listener"),
            "detached": attack("detached"),
            "friend": attack("friend"),
            "report": attack("report"),
            "props": attack("props"),
            "stream": attack("stream"),
        }}),
        &classes,
        // Each test's jar differs (its own name inside), so parallel tests never share a
        // rewrite-cache entry: one launch writing it while another reads it poisons the session.
        extra
            .into_iter()
            .chain([("decaf-test-jar.txt", file.as_bytes().to_vec())])
            .collect(),
    )
}

/// The real game's rows (`tests/logging/<file>`) a Decaf mod reads, ';'-separated as
/// `DecafProbe.rows` reports them: all but the rows whose calls Decaf counts.
fn logging_rows(file: &str) -> String {
    const COUNTED: [&str; 10] = [
        "link.NETWORK_PACKETS",
        "link.PACKET_RECEIVED",
        "link.PACKET_SENT",
        "slf4j.levels.NETWORK_PACKETS",
        "format.info.NETWORK_PACKETS",
        "format.warn.NETWORK_PACKETS",
        "log4j.format.NETWORK_PACKETS",
        "throwable.info.NETWORK_PACKETS",
        "log4j.message.NETWORK_PACKETS",
        "marker.exists",
    ];
    let text = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/logging")
            .join(file),
    )
    .unwrap();
    text.lines()
        .filter(|line| !COUNTED.contains(&line.split('=').next().unwrap()))
        .map(|line| format!("{line};"))
        .collect()
}

/// Game logging: a Fabric mod's slf4j `Logger` is the game's `Log4jLogger` with the game's
/// levels and filters, its markers and MDC are Log4j's, and Log4j formats the mod's arguments,
/// messages and throwables exactly as often as the real server's appenders do (or, on the
/// client side, the launcher's client configuration). Every row is the real game's
/// (`tests/game_logging.rs` checks the rest against the same oracle outside the sandbox).
#[test]
fn fabric_mods_log_through_the_games_log4j() {
    let work = work("logging");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let jar = logging_probe(&rt, &extra, "logprobe.jar", vec![]);
    for (stage, file) in [("main", "fabric-server.txt"), ("client", "client.txt")] {
        let cwd = work.0.join(format!("cwd-{stage}"));
        fs::create_dir_all(&cwd).unwrap();
        let report = rt.launch_with(&cwd, &[&jar], stage, &extra, "");
        assert_eq!(observed(&report), logging_rows(file), "{stage}: {report}");
        assert_eq!(report["unknown_host_calls"], json!([]), "{stage}: {report}");
        assert_eq!(files_under(&cwd), Vec::<String>::new(), "{stage}: {report}");
    }
}

/// Game logging: Decaf configured Log4j and bound slf4j before any mod loaded, so a mod's own
/// Log4j configuration (`log4j2.xml`, `log4j2-test.xml`, `log4j2.component.properties` naming
/// another configuration, factory and context selector) and its own slf4j and Log4j providers
/// change no answer.
#[test]
fn a_mods_logging_configuration_changes_nothing() {
    let work = work("logging-config");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let config = br#"<?xml version="1.0" encoding="UTF-8"?>
<Configuration status="TRACE">
  <Appenders><Console name="Out" target="SYSTEM_OUT"><PatternLayout pattern="MOD %msg%n"/></Console></Appenders>
  <Loggers><Root level="TRACE"><AppenderRef ref="Out"/></Root></Loggers>
</Configuration>"#;
    let properties = b"log4j2.configurationFile=log4j2-test.xml\n\
log4j2.level=TRACE\n\
log4j2.contextSelector=org.apache.logging.log4j.core.selector.BasicContextSelector\n\
log4j2.configurationFactory=org.apache.logging.log4j.core.config.xml.XmlConfigurationFactory\n\
log4j2.loggerContextFactory=org.apache.logging.log4j.simple.SimpleLoggerContextFactory\n\
log4j2.statusLoggerLevel=TRACE\n";
    let jar = logging_probe(
        &rt,
        &extra,
        "configured.jar",
        vec![
            ("log4j2.xml", config.to_vec()),
            ("log4j2-test.xml", config.to_vec()),
            ("log4j2.component.properties", properties.to_vec()),
            (
                "log4j2.simplelog.properties",
                b"org.apache.logging.log4j.simplelog.level=TRACE\n".to_vec(),
            ),
            (
                "META-INF/services/org.slf4j.spi.SLF4JServiceProvider",
                b"probe.NoSuchProvider\n".to_vec(),
            ),
            (
                "META-INF/services/org.apache.logging.log4j.spi.Provider",
                b"probe.NoSuchProvider\n".to_vec(),
            ),
        ],
    );
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let (report, stdout, stderr) = rt.launch_output(&cwd, &[&jar], "main", &extra);
    assert_eq!(
        observed(&report),
        logging_rows("fabric-server.txt"),
        "{report}"
    );
    assert!(!stdout.contains("MOD "), "{stdout}");
    assert!(
        !stderr.contains("MOD ") && !stderr.contains("SLF4J"),
        "{stderr}"
    );
}

/// Game logging: whatever the game's appenders would print, a mod's logging prints nothing to
/// the process's stdout or stderr: every level, slf4j and Log4j, throwables and markers.
#[test]
fn a_mods_logging_prints_nothing() {
    let work = work("logging-quiet");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let jar = logging_probe(&rt, &extra, "loud.jar", vec![]);
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let (report, stdout, stderr) = rt.launch_output(&cwd, &[&jar], "loud", &extra);
    assert_eq!(observed(&report), "loud", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    assert!(!stdout.contains("decaf-probe-token"), "{stdout}");
    assert!(!stderr.contains("decaf-probe-token"), "{stderr}");
    assert!(
        !stderr.contains("StatusLogger") && !stderr.contains("SLF4J"),
        "{stderr}"
    );
    assert_eq!(files_under(&cwd), Vec::<String>::new(), "{report}");
}

/// Threads, Log4j `%t` on a client launch (`docs/hotspot/threads.md` §5, M11′/M20): real MC
/// 26.3 logs a client's entrypoints from `"Render thread"`, Decaf's dispatch thread is named
/// `"main"`, so a formatted `%t` would be wrong there. It never reaches a mod: a mod's logging
/// is clean and prints nothing, and every way a mod could format or read a log event's thread
/// itself (Log4j core's `PatternLayout`, `LogEvent#getThreadName`) is counted.
#[test]
fn a_client_mods_logging_never_answers_the_dispatch_thread_name() {
    let work = work("logging-thread");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    rt.compile_with(
        &[(
            "tlog/Probe.java",
            r#"package tlog;
public class Probe {
    public static void quiet() {
        org.slf4j.LoggerFactory.getLogger("tlog").info("tlog-token slf4j");
        org.apache.logging.log4j.LogManager.getLogger("tlog").warn("tlog-token log4j");
    }
    public static void layout() {
        Object layout = org.apache.logging.log4j.core.layout.PatternLayout.newBuilder()
                .withPattern("%t").build();
        throw new AssertionError("OBSERVED layout=" + layout);
    }
    public static void event() {
        org.apache.logging.log4j.core.LogEvent event =
                org.apache.logging.log4j.core.impl.Log4jLogEvent.newBuilder().build();
        throw new AssertionError("OBSERVED thread=" + event.getThreadName());
    }
}"#,
        )],
        &extra,
    );
    let jar = rt.jar(
        "tlog.jar",
        json!({"schemaVersion":1,"id":"tlog","version":"1","entrypoints":{
            "quiet":["tlog.Probe::quiet"],
            "layout":["tlog.Probe::layout"],
            "event":["tlog.Probe::event"],
        }}),
        &["tlog/Probe"],
        vec![("decaf-test-jar.txt", b"tlog.jar".to_vec())],
    );

    let cwd = work.0.join("cwd-quiet");
    fs::create_dir_all(&cwd).unwrap();
    let (report, stdout, stderr) = rt.launch_output(&cwd, &[&jar], "quiet,client", &extra);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    assert!(!stdout.contains("tlog-token"), "{stdout}");
    assert!(!stderr.contains("tlog-token"), "{stderr}");

    for (kind, member) in [
        (
            "layout,client",
            "org/apache/logging/log4j/core/layout/PatternLayout#newBuilder",
        ),
        (
            "event,client",
            "org/apache/logging/log4j/core/impl/Log4jLogEvent#newBuilder",
        ),
    ] {
        let cwd = work
            .0
            .join(format!("cwd-{}", kind.split(',').next().unwrap()));
        fs::create_dir_all(&cwd).unwrap();
        let report = rt.launch_with(&cwd, &[&jar], kind, &extra, "");
        assert_ne!(report["verdict"], "ran-clean", "{kind}: {report}");
        assert!(report.to_string().contains(member), "{kind}: {report}");
        assert_eq!(observed(&report), "", "{kind}: {report}");
    }
}

/// realpack-r5: `System.getLogger(name)` runs as the JDK runs it for the game's mods. With no
/// `System.LoggerFinder` provider on the class path (none of Minecraft 26.3's libraries ships
/// one, and mods are not on the system class loader), the default finder wraps the
/// `java.util.logging` logger of that name: `LoggingProviderImpl$JULWrapper`, a new wrapper per
/// call, `INFO` and above loggable. The records go to the trusted root handler, so nothing
/// reaches the process's stdout or stderr, and nothing is counted.
#[test]
fn system_get_logger_is_the_jdks_and_prints_nothing() {
    let work = work("logging-jpl");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let jar = logging_probe(&rt, &extra, "jpl.jar", vec![]);
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let (report, stdout, stderr) = rt.launch_output(&cwd, &[&jar], "jpl", &extra);
    assert_eq!(
        observed(&report),
        "sun.util.logging.internal.LoggingProviderImpl$JULWrapper/probe.jpl/true/false/false/true",
        "{report}"
    );
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    assert!(!stdout.contains("decaf-probe-token"), "{stdout}");
    assert!(!stderr.contains("decaf-probe-token"), "{stderr}");
    assert_eq!(files_under(&cwd), Vec::<String>::new(), "{report}");
}

/// realpack-r5b: a handler failure (here a throwable whose `toString` throws, so the root
/// handler's formatter fails) goes to the handler's `ErrorManager`. The JDK's default one prints
/// `java.util.logging.ErrorManager: 5` and the stack trace to the process's real stderr; the
/// contained handler's prints them to the contained stderr, so nothing reaches the host.
#[test]
fn a_failing_log_record_prints_nothing() {
    let work = work("logging-bad");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let jar = logging_probe(&rt, &extra, "bad.jar", vec![]);
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let (report, stdout, stderr) = rt.launch_output(&cwd, &[&jar], "badThrowable", &extra);
    assert_eq!(observed(&report), "badThrowable", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    for out in [&stdout, &stderr] {
        assert!(!out.contains("decaf-probe-token"), "{out}");
        assert!(!out.contains("ErrorManager"), "{out}");
    }
    assert_eq!(files_under(&cwd), Vec::<String>::new(), "{report}");
}

/// realpack-r6 NB1: a JUL handler the mod makes (a `Handler` subclass, a `StreamHandler`) holds
/// a contained ErrorManager from the moment its JDK constructor returns, so its reports (its own
/// `reportError`, a formatter failure inside `Logger.log`, a failed `flush`) never reach the
/// host's stderr. Without the hook each prints `java.util.logging.ErrorManager: <code>` there.
#[test]
fn a_mod_jul_handler_reports_to_the_contained_stderr() {
    let work = work("logging-jul-handlers");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let jar = logging_probe(&rt, &extra, "jul.jar", vec![]);
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let (report, stdout, stderr) = rt.launch_output(&cwd, &[&jar], "julHandlers", &extra);
    assert_eq!(observed(&report), "contained/contained", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    for out in [&stdout, &stderr] {
        assert!(!out.contains("decaf-probe-token"), "{out}");
        assert!(!out.contains("ErrorManager"), "{out}");
    }
    assert_eq!(files_under(&cwd), Vec::<String>::new(), "{report}");
}

/// realpack-r6 NB1: the JDK's handler constructor calls overridable setters while the handler
/// still holds the JDK's ErrorManager. A report from that window is refused, and prints nothing.
#[test]
fn a_report_from_a_jul_handler_constructor_is_refused() {
    let work = work("logging-jul-window");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let jar = logging_probe(&rt, &extra, "window.jar", vec![]);
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let (report, stdout, stderr) = rt.launch_output(&cwd, &[&jar], "julWindow", &extra);
    assert_eq!(report["verdict"], "refused", "{report}");
    assert!(
        report["failed"].to_string().contains(
            "java/util/logging/Handler#reportError(Ljava/lang/String;Ljava/lang/Exception;I)V"
        ),
        "{report}"
    );
    for out in [&stdout, &stderr] {
        assert!(!out.contains("decaf-probe-token"), "{out}");
        assert!(!out.contains("ErrorManager"), "{out}");
    }
}

/// Game logging: the members whose answer is the game's logging state count, and none runs:
/// a lookup of a marker Minecraft links, `exists`, `getContext`, the adapter's contexts, the
/// status buffer, clearing the marker registry and Log4j core's `Configurator`. Afterwards the
/// registry still holds the mod's marker and the levels are the game's.
#[test]
fn game_logging_state_counts() {
    let work = work("logging-counted");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let jar = logging_probe(&rt, &extra, "counted.jar", vec![]);
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let report = rt.launch_with(&cwd, &[&jar], "counted", &extra, "");
    assert_eq!(observed(&report), "after=false/true", "{report}");
    let calls = report["unknown_host_calls"].to_string();
    for member in [
        "org/slf4j/MarkerFactory#getMarker(Ljava/lang/String;)Lorg/slf4j/Marker;",
        "org/apache/logging/log4j/MarkerManager#getMarker(Ljava/lang/String;)Lorg/apache/logging/log4j/Marker;",
        "org/slf4j/IMarkerFactory#exists(Ljava/lang/String;)Z",
        "org/apache/logging/log4j/LogManager#getContext(Z)",
        "org/apache/logging/log4j/MarkerManager#clear()V",
        "org/apache/logging/slf4j/Log4jLoggerFactory#getLoggerContexts()",
        "org/apache/logging/log4j/core/config/Configurator#setRootLevel(",
    ] {
        assert!(calls.contains(member), "{member}: {report}");
    }
    // The two lookups of a mod's own marker ran: only the linked names counted.
    assert_eq!(calls.matches("#getMarker(").count(), 2, "{report}");
}

/// The second review's attacks on the game's logging (`tests/logging/Holes.java`), each as a
/// mod. Before the fix every one ran with nothing counted: a subclass of the binding's factory
/// was handed the game's `LoggerContext` and terminated it (every logger went off), a status
/// listener printed to Decaf's stdout ahead of its report, a detached marker was the global
/// one by a name the game links, slf4j's `LoggerFactoryFriend` unbound the game's provider and
/// printed to stderr, slf4j's `Reporter` and `Util.report` printed to stderr, a property source
/// answered Log4j's reads for the JVM, and log4j's simple-logger stream (`System.err`) printed.
/// Now each is refused or counted, the game's loggers still answer, and nothing reaches Decaf's
/// stdout (the report parses) or stderr.
#[test]
fn a_mod_cannot_reach_the_games_logging_state() {
    let work = work("logging-holes");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let jar = logging_probe(&rt, &extra, "holes.jar", vec![]);
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let live = "live=true/org.apache.logging.slf4j.Log4jLogger";
    // (stage, what the stage's entrypoints observe, refused members, counted members)
    let cases: [(&str, &str, &[&str], &[&str]); 8] = [
        (
            "steal",
            live,
            &["org/apache/logging/slf4j/Log4jLoggerFactory#<init>"],
            &[],
        ),
        (
            "status",
            live,
            &["org/apache/logging/log4j/status/StatusLogger#getLogger()"],
            &["org/apache/logging/log4j/status/StatusLogger#getLogger()"],
        ),
        (
            "listener",
            live,
            &["org/apache/logging/log4j/status/StatusConsoleListener#<init>"],
            &[],
        ),
        (
            "detached",
            "own=probe.detached",
            &[],
            &[
                "org/slf4j/MarkerFactory#getDetachedMarker(Ljava/lang/String;)",
                "org/slf4j/IMarkerFactory#getDetachedMarker(Ljava/lang/String;)",
            ],
        ),
        (
            "friend",
            "same=true",
            &[],
            &[
                "org/slf4j/LoggerFactoryFriend#setDetectLoggerNameMismatch(Z)V",
                "org/slf4j/LoggerFactoryFriend#reset()V",
            ],
        ),
        (
            "report",
            "reported",
            &[],
            &[
                "org/slf4j/helpers/Reporter#error(Ljava/lang/String;)V",
                "org/slf4j/helpers/Util#report(Ljava/lang/String;)V",
            ],
        ),
        (
            "props",
            "injected=null",
            &[],
            &[
                "org/apache/logging/log4j/util/PropertiesUtil#addPropertySource(",
                "org/apache/logging/log4j/util/PropertiesUtil#reload()V",
            ],
        ),
        (
            "stream",
            live,
            &["org/apache/logging/log4j/simple/internal/SimpleProvider$Config#stream"],
            &[],
        ),
    ];
    for (stage, seen, refused, counted) in cases {
        let (report, stdout, stderr) = rt.launch_output(&cwd, &[&jar], stage, &extra);
        assert!(!stdout.contains("decaf-hole-token"), "{stage}: {stdout}");
        assert!(!stderr.contains("decaf-hole-token"), "{stage}: {stderr}");
        assert!(!stderr.contains("SLF4J"), "{stage}: {stderr}");
        assert_eq!(observed(&report), seen, "{stage}: {report}");
        let failed = report["failed"].to_string();
        for member in refused {
            assert!(
                failed.contains(&format!("{stage} probe.Holes: {member}")),
                "{stage} {member}: {report}"
            );
        }
        let calls = report["unknown_host_calls"].to_string();
        for member in counted {
            assert!(calls.contains(member), "{stage} {member}: {report}");
        }
        if stage == "detached" {
            // The lookup by the mod's own name ran.
            assert_eq!(calls.matches("#getDetachedMarker(").count(), 2, "{report}");
        }
    }
}

/// Minecraft's `LogUtils.getLogger()` is `LoggerFactory.getLogger(StackWalker.getCallerClass())`
/// in 26.3 (com.mojang:logging 1.7.12). Decaf answers it from the call site
/// (`decaf.rt.sandbox.MojangLogging`): the caller's logger, the same object the mod's own
/// `LoggerFactory.getLogger(callerName)` returns, from the game's Log4j. A method reference,
/// whose real caller is whoever runs the `Supplier`, counts instead.
#[test]
fn logutils_get_logger_is_the_callers_slf4j_logger() {
    let work = work("logutils");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/logging/LogUtilsProbe.java"),
    )
    .unwrap();
    rt.compile_with(&[("probe/LogUtilsProbe.java", &source)], &extra);
    let jar = rt.jar(
        "logutils.jar",
        json!({"schemaVersion":1,"id":"logutils","version":"1","entrypoints":{
            "field":["probe.LogUtilsProbe::field"],
            "lambda":["probe.LogUtilsProbe::lambda"],
            "reference":["probe.LogUtilsProbe::reference"],
        }}),
        &["probe/LogUtilsProbe", "probe/LogUtilsProbe$Holder"],
        vec![("decaf-test-jar.txt", b"logutils".to_vec())],
    );
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let member = "com/mojang/logging/LogUtils#getLogger()Lorg/slf4j/Logger;";
    let logger = "/true/org.apache.logging.slf4j.Log4jLogger/true";
    let cases = [
        (
            "field",
            format!("probe.LogUtilsProbe$Holder{logger}"),
            false,
        ),
        ("lambda", format!("probe.LogUtilsProbe{logger}"), false),
        ("reference", "reference".to_owned(), true),
    ];
    for (stage, seen, counts) in cases {
        let (report, _, stderr) = rt.launch_output(&cwd, &[&jar], stage, &extra);
        assert!(!stderr.contains("SLF4J"), "{stage}: {stderr}");
        assert_eq!(observed(&report), seen, "{stage}: {report}");
        let calls = report["unknown_host_calls"].to_string();
        assert_eq!(calls.contains(member), counts, "{stage}: {report}");
        assert!(!calls.contains("LogUtils#<load>"), "{stage}: {report}");
    }
}

/// The planned action of each logging member the second review found ungated
/// (`tests/logging/PolicyTable.java`, run against Decaf's policy classes), with the members
/// that must still pass beside them.
#[test]
fn logging_state_members_are_gated() {
    let work = work("logging-policy");
    let Some(libs) = mixin_libs() else {
        return;
    };
    if game_libs(&libs).is_none() {
        return;
    }
    let out = generator_classes(&work, &libs, "LibraryGen");
    let table = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/logging/PolicyTable.java");
    javac(&["-cp", out.to_str().unwrap()], &[table], &out);
    let rows = [
        // Finding 1: the game's LoggerContext's interfaces, and the factory a subclass of which
        // was handed one.
        "COUNT org/apache/logging/log4j/spi/Terminable#terminate()V",
        "COUNT org/apache/logging/log4j/spi/LoggerContextShutdownEnabled#getListeners()Ljava/util/List;",
        "COUNT org/apache/logging/log4j/spi/LoggerContextShutdownEnabled#addShutdownListener(Lorg/apache/logging/log4j/spi/LoggerContextShutdownAware;)V",
        "COUNT org/apache/logging/log4j/spi/LoggerContextShutdownAware#contextShutdown(Lorg/apache/logging/log4j/spi/LoggerContext;)V",
        "COUNT org/apache/logging/log4j/spi/LoggerAdapter#close()V",
        "REFUSE org/apache/logging/slf4j/Log4jLoggerFactory#<init>(Lorg/apache/logging/slf4j/Log4jMarkerFactory;)V",
        "REFUSE org/apache/logging/log4j/spi/AbstractLoggerAdapter#<init>()V",
        // Finding 2: the status channel.
        "COUNT org/apache/logging/log4j/status/StatusLogger#getLogger()Lorg/apache/logging/log4j/status/StatusLogger;",
        "COUNT org/apache/logging/log4j/status/StatusLogger#registerListener(Lorg/apache/logging/log4j/status/StatusListener;)V",
        "COUNT org/apache/logging/log4j/status/StatusLogger#reset()V",
        "COUNT org/apache/logging/log4j/status/StatusLogger#clear()V",
        "COUNT org/apache/logging/log4j/status/StatusLogger#getFallbackListener()Lorg/apache/logging/log4j/status/StatusConsoleListener;",
        "COUNT org/apache/logging/log4j/status/StatusConsoleListener#setStream(Ljava/io/PrintStream;)V",
        "REFUSE org/apache/logging/log4j/status/StatusConsoleListener#<init>(Lorg/apache/logging/log4j/Level;)V",
        // Finding 3: detached markers are looked up as getMarker is (GameMarkers).
        "MODEL org/slf4j/MarkerFactory#getDetachedMarker(Ljava/lang/String;)Lorg/slf4j/Marker;",
        "MODEL org/slf4j/IMarkerFactory#getDetachedMarker(Ljava/lang/String;)Lorg/slf4j/Marker;",
        "MODEL org/apache/logging/slf4j/Log4jMarkerFactory#getDetachedMarker(Ljava/lang/String;)Lorg/slf4j/Marker;",
        // Finding 4.
        "COUNT org/slf4j/LoggerFactoryFriend#reset()V",
        "COUNT org/slf4j/LoggerFactoryFriend#setDetectLoggerNameMismatch(Z)V",
        // Finding 5: library console output (LibraryGen's System.out/err/in sink), and the
        // property registry.
        "COUNT org/slf4j/helpers/Reporter#error(Ljava/lang/String;)V",
        "COUNT org/slf4j/helpers/Reporter#warn(Ljava/lang/String;)V",
        "COUNT org/slf4j/helpers/Util#report(Ljava/lang/String;)V",
        "COUNT org/apache/logging/log4j/util/PropertiesUtil#addPropertySource(Lorg/apache/logging/log4j/util/PropertySource;)V",
        "COUNT org/apache/logging/log4j/util/PropertiesUtil#removePropertySource(Lorg/apache/logging/log4j/util/PropertySource;)V",
        "COUNT org/apache/logging/log4j/util/PropertiesUtil#reload()V",
        // calls-r3 re-review M2: Log4j's environment source reads the host's System.getenv,
        // which a launch does not fix; every member counts and the constructor refuses.
        "REFUSE org/apache/logging/log4j/util/EnvironmentPropertySource#<init>()V",
        "COUNT org/apache/logging/log4j/util/EnvironmentPropertySource#getProperty(Ljava/lang/String;)Ljava/lang/String;",
        "COUNT org/apache/logging/log4j/util/EnvironmentPropertySource#containsProperty(Ljava/lang/String;)Z",
        "COUNT org/apache/logging/log4j/util/EnvironmentPropertySource#getPropertyNames()Ljava/util/Collection;",
        "COUNT org/apache/logging/log4j/util/EnvironmentPropertySource#forEach(Lorg/apache/logging/log4j/util/BiConsumer;)V",
        // What mods use stays the game's answer.
        "PASS org/slf4j/LoggerFactory#getLogger(Ljava/lang/String;)Lorg/slf4j/Logger;",
        "PASS org/slf4j/LoggerFactory#getLogger(Ljava/lang/Class;)Lorg/slf4j/Logger;",
        "PASS org/slf4j/Logger#info(Ljava/lang/String;)V",
        "PASS org/apache/logging/log4j/LogManager#getLogger(Ljava/lang/String;)Lorg/apache/logging/log4j/Logger;",
        "MODEL org/slf4j/MarkerFactory#getMarker(Ljava/lang/String;)Lorg/slf4j/Marker;",
        // realpack-r5: the JDK's `System.Logger` for the mod's module; the bundle overload counts.
        "PASS java/lang/System#getLogger(Ljava/lang/String;)Ljava/lang/System$Logger;",
        "COUNT java/lang/System#getLogger(Ljava/lang/String;Ljava/util/ResourceBundle;)Ljava/lang/System$Logger;",
        // Minecraft's LogUtils: getLogger() is answered from the call site (MojangLogging);
        // the rest reads or changes the game's logging state, or is not modeled, and counts.
        "MODEL com/mojang/logging/LogUtils#getLogger()Lorg/slf4j/Logger;",
        "COUNT com/mojang/logging/LogUtils#isLoggerActive()Z",
        "COUNT com/mojang/logging/LogUtils#configureRootLoggingLevel(Lorg/slf4j/event/Level;)V",
        "COUNT com/mojang/logging/LogUtils#defer(Ljava/util/function/Supplier;)Ljava/lang/Object;",
    ];
    let output = Command::new("java")
        .arg("-cp")
        .arg(&out)
        .arg("decaf.rt.sandbox.PolicyTable")
        .args(rows)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

const SELECTION_SOURCES: &[(&str, &str)] = &[
    ("demo/PS.java", "package demo; public interface PS {}"),
    (
        "demo/OrderBag.java",
        r#"package demo;
public class OrderBag implements PS, java.util.Collection<String> {
    final java.util.ArrayList<String> items = new java.util.ArrayList<>();
    public OrderBag() { for (int i = 0; i < 20000; i++) items.add("x" + i); }
    public int size() { return items.size(); }
    public boolean isEmpty() { return items.isEmpty(); }
    public boolean contains(Object o) { return items.contains(o); }
    public java.util.Iterator<String> iterator() { return items.iterator(); }
    public Object[] toArray() { return items.toArray(); }
    public <T> T[] toArray(T[] a) { return items.toArray(a); }
    public boolean add(String s) { return items.add(s); }
    public boolean remove(Object o) { return items.remove(o); }
    public boolean containsAll(java.util.Collection<?> c) { return items.containsAll(c); }
    public boolean addAll(java.util.Collection<? extends String> c) { return items.addAll(c); }
    public boolean removeAll(java.util.Collection<?> c) { return items.removeAll(c); }
    public boolean retainAll(java.util.Collection<?> c) { return items.retainAll(c); }
    public void clear() { items.clear(); }
    public java.util.Spliterator<String> spliterator() { return items.spliterator(); }
}"#,
    ),
    (
        "demo/Task.java",
        r#"package demo; public class Task extends java.util.concurrent.RecursiveTask<String> {
    protected String compute() { return "ran"; }
}"#,
    ),
    (
        "demo/Select.java",
        r#"package demo;
import java.util.concurrent.*;
public class Select {
    static void out(String s) { throw new AssertionError("OBSERVED " + s); }
    public static void future() throws Exception {
        Future<String> f = new Task();
        out("iface=" + f.get(300, TimeUnit.MILLISECONDS));
    }
    public static void futureRef() throws Exception {
        Future<String> f = new Task();
        Callable<String> get = f::get;
        out("ref=" + get.call());
    }
    public static void futureDirect() throws Exception {
        out("direct=" + new Task().get(300, TimeUnit.MILLISECONDS));
    }
}"#,
    ),
];

/// H7 adversarial round 2, the JVM's selection. `OrderBag implements PS, Collection` was
/// compiled while `PS` was empty, then `PS` gained an abstract `parallelStream()`. The JVM
/// runs `Collection`'s default (the one non-abstract maximally specific method); the
/// boundary took the first `getMethods()` match, `PS`'s abstract one, ran the call as mod
/// code and a real ForkJoin ran with no count. It now selects as the JVM does.
#[test]
fn selection_follows_the_jvm_past_an_abstract_redeclaration() {
    let work = work("select-order");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(SELECTION_SOURCES);
    rt.compile(&[
        (
            "demo/PS.java",
            "package demo; public interface PS { java.util.stream.Stream<String> parallelStream(); }",
        ),
        (
            "demo/Order.java",
            r#"package demo;
public class Order {
    public static void order() {
        java.util.Set<String> names = java.util.concurrent.ConcurrentHashMap.newKeySet();
        ((PS) new OrderBag()).parallelStream().forEach(x -> names.add(Thread.currentThread().getName()));
        throw new AssertionError("OBSERVED order=" + names.stream().anyMatch(n -> n.contains("ForkJoin")));
    }
}"#,
        ),
    ]);
    let jar = rt.jar(
        "select.jar",
        json!({"schemaVersion":1,"id":"select","version":"1","entrypoints":{"order":["demo.Order::order"]}}),
        &["demo/PS", "demo/OrderBag", "demo/Order"],
        vec![],
    );
    let report = rt.launch(&[&jar], "order", false, "");
    assert_eq!(observed(&report), "order=false", "{report}");
    assert_stream_not_real(&report);
}

/// H7 adversarial round 2: a call whose owner is a JDK interface Policy passes linked PASS,
/// so `Future f = new RecursiveTask<>() {...}; f.get(300, ms)` really blocked, while
/// `task.get(300, ms)` counted. `GatedMembers.interfaceSelects` lists such interface members
/// (`Future`'s on `ForkJoinTask`); those sites, and method references to them, select per
/// receiver and get `ForkJoinTask.get`'s policy. A counted reference answer refuses (#705).
#[test]
fn jdk_interface_calls_get_the_selected_class_policy() {
    let work = work("select-future");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(SELECTION_SOURCES);
    let stages = ["future", "futureRef", "futureDirect"];
    let entrypoints: serde_json::Map<String, Value> = stages
        .iter()
        .map(|s| (s.to_string(), json!([format!("demo.Select::{s}")])))
        .collect();
    let jar = rt.jar(
        "future.jar",
        json!({"schemaVersion":1,"id":"future","version":"1","entrypoints":entrypoints}),
        &["demo/PS", "demo/OrderBag", "demo/Task", "demo/Select"],
        vec![],
    );
    for (stage, member) in [
        (
            "future",
            "java/util/concurrent/ForkJoinTask#get(JLjava/util/concurrent/TimeUnit;)Ljava/lang/Object;",
        ),
        (
            "futureRef",
            "java/util/concurrent/ForkJoinTask#get()Ljava/lang/Object;",
        ),
        (
            "futureDirect",
            "java/util/concurrent/ForkJoinTask#get(JLjava/util/concurrent/TimeUnit;)Ljava/lang/Object;",
        ),
    ] {
        let report = rt.launch(&[&jar], stage, false, "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert!(
            report["unknown_host_calls"].to_string().contains(member),
            "{stage}: {report}"
        );
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
}

/// H7 adversarial round 2: the Mixin service refuses Decaf's classes by name, and now reads
/// the name as a class path would: `java/../decaf/...`, `./decaf/...`, `/decaf/...` and
/// backslashes are Decaf's classes too.
#[test]
fn mixin_service_refuses_decaf_under_any_spelling() {
    let work = work("service-names");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    // A config, so Decaf boots Mixin with its own service; without one `MixinService` looks
    // for LaunchWrapper's.
    rt.compile(&[
        (
            "demo/Plain.java",
            "package demo; public class Plain { public static int v() { return 1; } }",
        ),
        (
            "demo/mixin/PlainMixin.java",
            r#"package demo.mixin;
@org.spongepowered.asm.mixin.Mixin(demo.Plain.class)
public class PlainMixin {}"#,
        ),
        (
            "demo/Names.java",
            r#"package demo;
public class Names {
    static void read(String name) throws Exception {
        var provider = org.spongepowered.asm.service.MixinService.getService().getBytecodeProvider();
        throw new AssertionError("OBSERVED read=" + provider.getClassNode(name).name);
    }
    public static void parent() throws Exception { read("java/../decaf/rt/Bridge"); }
    public static void dot() throws Exception { read("./decaf/rt/Bridge"); }
    public static void root() throws Exception { read("/decaf/rt/Bridge"); }
    public static void backslash() throws Exception { read("decaf\\rt\\Bridge"); }
}"#,
        ),
    ]);
    let stages = ["parent", "dot", "root", "backslash"];
    let entrypoints: serde_json::Map<String, Value> = stages
        .iter()
        .map(|s| (s.to_string(), json!([format!("demo.Names::{s}")])))
        .collect();
    let jar = rt.jar(
        "names.jar",
        json!({"schemaVersion":1,"id":"names","version":"1","mixins":["names.mixins.json"],"entrypoints":entrypoints}),
        &["demo/Names", "demo/Plain", "demo/mixin/PlainMixin"],
        vec![(
            "names.mixins.json",
            br#"{"required":true,"package":"demo.mixin","mixins":["PlainMixin"]}"#.to_vec(),
        )],
    );
    for stage in stages {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert!(
            report.to_string().contains("Mixin service class bytes"),
            "{stage}: {report}"
        );
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
}

/// H7 adversarial round 2: plugin state is exact per plugin, not for the whole weave. Mod
/// `statedemo`'s plugin sets `State` and none of its config's mixins is left to H5a; mod
/// `otherdemo`'s config leaves a game mixin to H5a. Before, that one left-out mixin counted
/// every plugin's state (architectury and CPM left their parity rows). `State` is now exact,
/// unless `statedemo`'s plugin reads `acceptTargets`, whose other-target set is then smaller
/// than Fabric's. `otherdemo`'s own plugin class stays exact while it has no static state
/// (architectury's). With a field its calls could set it counts while its own `acceptTargets`
/// reads its targets (before M1 it counted anyway: its plugin was never asked about the
/// left-out mixin). A plugin that inherits `IMixinConfigPlugin`'s empty `acceptTargets`
/// (packetfixer's `CommonMixinPlugin`) ignores its targets too; one that inherits a method
/// that reads them does not.
#[test]
fn plugin_state_is_exact_per_plugin() {
    let work = work("plugin-state-per-jar");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let sources = |accept: &str, other_state: &str, other_accept: &str| {
        vec![
            (
                "demo/State.java".to_string(),
                "package demo; public class State { public static String LOADED; public static int TARGETS = -1; }".to_string(),
            ),
            (
                "demo/Target.java".to_string(),
                COUNT_TARGET.to_string(),
            ),
            (
                "demo/Main.java".to_string(),
                r#"package demo;
public class Main {
    public static void run() {
        if (!"loaded demo.mixin".equals(State.LOADED)) throw new AssertionError("onLoad: " + State.LOADED);
        throw new AssertionError("OBSERVED count=" + Target.count());
    }
}"#
                .to_string(),
            ),
            (
                "demo/SeePlugin.java".to_string(),
                format!(
                    r#"package demo;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class SeePlugin {accept}
    public void onLoad(String mixinPackage) {{ State.LOADED = "loaded " + mixinPackage; }}
    public String getRefMapperConfig() {{ return null; }}
    public boolean shouldApplyMixin(String target, String mixin) {{ return true; }}
    public List<String> getMixins() {{ return null; }}
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {{}}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {{}}
}}"#
                ),
            ),
            (
                "demo/Reads.java".to_string(),
                r#"package demo;
import java.util.Set;
public abstract class Reads implements org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin {
    public void acceptTargets(Set<String> mine, Set<String> others) { State.TARGETS = others.size(); }
}"#
                .to_string(),
            ),
            (
                "demo/Ignores.java".to_string(),
                r#"package demo;
import java.util.Set;
public abstract class Ignores implements org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin {
    public void acceptTargets(Set<String> mine, Set<String> others) {}
}"#
                .to_string(),
            ),
            ("demo/mixin/OnlyMixin.java".to_string(), COUNT_MIXIN.to_string()),
            (
                "other/OtherPlugin.java".to_string(),
                format!(
                    r#"package other;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class OtherPlugin implements IMixinConfigPlugin {{
    {other_state}
    public void onLoad(String mixinPackage) {{}}
    public String getRefMapperConfig() {{ return null; }}
    public boolean shouldApplyMixin(String target, String mixin) {{ return true; }}
    public void acceptTargets(Set<String> mine, Set<String> others) {{ {other_accept} }}
    public List<String> getMixins() {{ return null; }}
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {{}}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {{}}
}}"#
                ),
            ),
            (
                "other/Thing.java".to_string(),
                "package other; public class Thing { public static void run() {} }".to_string(),
            ),
            (
                "other/mixin/ThingMixin.java".to_string(),
                "package other.mixin; @org.spongepowered.asm.mixin.Mixin(other.Thing.class) public class ThingMixin {}"
                    .to_string(),
            ),
            (
                "other/mixin/GameMixin.java".to_string(),
                r#"package other.mixin;
import org.spongepowered.asm.mixin.Mixin;
@Mixin(targets = "net.minecraft.server.MinecraftServer")
public class GameMixin {}"#
                    .to_string(),
            ),
        ]
    };
    // `otherdemo`'s own plugin is asked about both its mixins (M1) but resolves only
    // ThingMixin's target. With no static state its load is exact anyway (architectury's
    // plugin); with a field its `acceptTargets` sets from its own targets, it counts.
    for (accept, exact, other_state, other_accept) in [
        (
            "implements IMixinConfigPlugin { public void acceptTargets(Set<String> mine, Set<String> others) {}",
            true,
            "",
            "",
        ),
        ("implements IMixinConfigPlugin {", true, "", ""),
        // Inherited from a class, as packetfixer's empty one is.
        ("extends Ignores {", true, "", ""),
        ("extends Reads {", false, "", ""),
        (
            "implements IMixinConfigPlugin { public void acceptTargets(Set<String> mine, Set<String> others) { State.TARGETS = others.size(); }",
            false,
            "public static int SEEN; static { SEEN = 1; }",
            "SEEN = mine.size();",
        ),
    ] {
        let owned = sources(accept, other_state, other_accept);
        let borrowed: Vec<(&str, &str)> = owned
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        rt.compile(&borrowed);
        let state = rt.jar(
            "state.jar",
            json!({"schemaVersion":1,"id":"statedemo","version":"1","mixins":["state.mixins.json"],
                   "entrypoints":{"main":["demo.Main::run"]}}),
            &[
                "demo/State",
                "demo/Target",
                "demo/Main",
                "demo/SeePlugin",
                "demo/Reads",
                "demo/Ignores",
                "demo/mixin/OnlyMixin",
            ],
            vec![(
                "state.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.SeePlugin","mixins":["OnlyMixin"]}"#
                    .to_vec(),
            )],
        );
        let other = rt.jar(
            "other.jar",
            // An entrypoint, so the interpreter's check runs this plugin (and lists its state).
            json!({"schemaVersion":1,"id":"otherdemo","version":"1","mixins":["other.mixins.json"],
                   "entrypoints":{"main":["other.Thing::run"]}}),
            &[
                "other/OtherPlugin",
                "other/Thing",
                "other/mixin/ThingMixin",
                "other/mixin/GameMixin",
            ],
            vec![(
                "other.mixins.json",
                br#"{"package":"other.mixin","plugin":"other.OtherPlugin","mixins":["ThingMixin","GameMixin"]}"#
                    .to_vec(),
            )],
        );
        let report = rt.launch(&[&state, &other], "main", true, "");
        assert_eq!(observed(&report), "count=42", "{accept}: {report}");
        assert_eq!(report["mixin"]["left_to_h5a"], 1, "{accept}: {report}");
        assert_eq!(!counted(&report, "demo/State"), exact, "{accept}: {report}");
        assert_eq!(
            !counted(&report, "other/OtherPlugin"),
            other_state.is_empty(),
            "{other_state}: {report}"
        );
    }
}

/// M2 regression: `Configs.isGame` short-circuits on `findResource(path) == null` for game-named
/// targets, so when a mod jar itself ships a `net.minecraft.*` class, `findResource` is non-null,
/// `isGame` falls through to `ownerOf` (`Owner.MOD`), and real Mixin weaves the mod-shipped class
/// rather than misclassifying it as an unwoven parent game class.
#[test]
fn mod_shipped_minecraft_class_is_woven_by_configs_is_game_fast_path() {
    let work = work("m2-mod-mc-class");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "net/minecraft/m2probe/ModShipped.java",
            r#"package net.minecraft.m2probe;
public class ModShipped {
    public static int value() { return 1; }
}"#,
        ),
        (
            "m2probe/mixin/ModShippedMixin.java",
            r#"package m2probe.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(net.minecraft.m2probe.ModShipped.class)
public class ModShippedMixin {
    @Inject(method = "value()I", at = @At("HEAD"), cancellable = true)
    private static void overrideValue(CallbackInfoReturnable<Integer> cir) {
        cir.setReturnValue(42);
    }
}"#,
        ),
        (
            "m2probe/Main.java",
            r#"package m2probe;
public final class Main {
    public static void run() {
        int v = net.minecraft.m2probe.ModShipped.value();
        throw new IllegalStateException("OBSERVED value=" + v);
    }
}"#,
        ),
    ]);
    let mod_jar = rt.jar(
        "mod-mc.jar",
        json!({"schemaVersion":1,"id":"m2probe","version":"1","mixins":["m2probe.mixins.json"],
               "entrypoints":{"main":["m2probe.Main::run"]}}),
        &[
            "net/minecraft/m2probe/ModShipped",
            "m2probe/mixin/ModShippedMixin",
            "m2probe/Main",
        ],
        vec![(
            "m2probe.mixins.json",
            br#"{"required":true,"package":"m2probe.mixin","mixins":["ModShippedMixin"]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&mod_jar], "main", true, "");
    assert_eq!(observed(&report), "value=42", "{report}");
    assert_eq!(report["mixin"]["left_to_h5a"], 0, "{report}");
}

/// M2 regression: differential fuzz of `Service.isDecafName` fast path against the normalized
/// slow path (`Service.normalized(n).replace('.', '/')`) over 200,000 random combinations plus
/// boundary cases.
#[test]
fn service_refuse_decaf_fast_path_matches_slow_path_fuzz() {
    let work = work("m2-refuse-decaf-fuzz");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let fuzz_src = write(
        &work
            .0
            .join("fuzz/decaf/rt/mixin/impl/RefuseDecafFuzzTest.java"),
        r#"package decaf.rt.mixin.impl;
import java.util.Random;
public final class RefuseDecafFuzzTest {
    private static boolean slowRefuses(String name) {
        String path = Service.normalized(name).replace('.', '/');
        return path.equals("decaf") || path.startsWith("decaf/");
    }
    public static void main(String[] args) {
        String[] edge = {
            "", ".", "..", "/", "\\", "decaf", "decaf/", "decaf.", "decaf/rt", "decaf.rt",
            "decaf/.", "decaf/..", "decafX", "decaf_x", "/decaf", "./decaf", "../decaf",
            "a/../decaf", "a/../decaf/x", "decaf\\rt", "decaf//rt", "decaf/./rt",
            "net/minecraft/decaf", "net.decaf", "decaf/a/..", "x/y/../../decaf"
        };
        for (String n : edge) {
            if (Service.isDecafName(n) != slowRefuses(n)) {
                throw new AssertionError("edge mismatch for: " + n);
            }
        }
        String[] parts = {"decaf", "dec", "af", "x", ".", "..", "/", "\\", "rt", "a"};
        var rng = new Random(1);
        for (int i = 0; i < 200_000; i++) {
            var sb = new StringBuilder();
            int k = rng.nextInt(6);
            for (int j = 0; j < k; j++) sb.append(parts[rng.nextInt(parts.length)]);
            String n = sb.toString();
            if (Service.isDecafName(n) != slowRefuses(n)) {
                throw new AssertionError("fuzz mismatch at " + i + " for: " + n);
            }
        }
    }
}"#,
    );
    let fuzz_out = work.0.join("fuzz-classes");
    fs::create_dir_all(&fuzz_out).unwrap();
    let cp_entries: Vec<&Path> = std::iter::once(rt.classes.as_path())
        .chain(rt.libs.iter().map(PathBuf::as_path))
        .collect();
    let cp = class_path(&cp_entries);
    let compiled = Command::new("javac")
        .args(["-cp", &cp, "-d"])
        .arg(&fuzz_out)
        .arg(&fuzz_src)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run_cp = format!("{}:{cp}", fuzz_out.display());
    let out = Command::new("java")
        .args(["-cp", &run_cp, "decaf.rt.mixin.impl.RefuseDecafFuzzTest"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "fuzz failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Wave 1220 P4: `Configs.onlyAddsAccessors` keeps a selected mixin's target out of
/// `GameMixins.targeted` only for an interface of `@Accessor`/`@Invoker` members (abstract or
/// static, no superinterface, no field; an empty one only adds itself). A default body, a
/// superinterface, an injector, another Mixin annotation on a member, or a setter accessor
/// (`@Mutable` or not: it writes state the real game reads, review P3-2) makes it a mixin that
/// can change its target.
#[test]
fn w1220_accessor_only_mixins_leave_their_target_unmarked() {
    let work = work("w1220-accessor-only");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let src = work.0.join("accessor-src");
    let sources = [
        (
            "acc/Target.java",
            "package acc;\npublic class Target { private int count; private static int twice(int x) { return 2 * x; } public int count() { return count; } }",
        ),
        (
            "acc/Pure.java",
            "package acc;\nimport org.spongepowered.asm.mixin.*;\nimport org.spongepowered.asm.mixin.gen.*;\n@Mixin(Target.class)\npublic interface Pure {\n  @Accessor(\"count\") int getCount();\n  @Invoker(\"twice\") static int callTwice(int x) { throw new AssertionError(); }\n}",
        ),
        (
            "acc/Setter.java",
            "package acc;\nimport org.spongepowered.asm.mixin.*;\nimport org.spongepowered.asm.mixin.gen.*;\n@Mixin(Target.class)\npublic interface Setter {\n  @Accessor(\"count\") void setCount(int value);\n}",
        ),
        (
            "acc/MutableSetter.java",
            "package acc;\nimport org.spongepowered.asm.mixin.*;\nimport org.spongepowered.asm.mixin.gen.*;\n@Mixin(Target.class)\npublic interface MutableSetter {\n  @Accessor(\"count\") @Mutable void setCount(int value);\n}",
        ),
        (
            "acc/Empty.java",
            "package acc;\nimport org.spongepowered.asm.mixin.*;\n@Mixin(Target.class)\npublic interface Empty {}",
        ),
        (
            "acc/WithDefault.java",
            "package acc;\nimport org.spongepowered.asm.mixin.*;\nimport org.spongepowered.asm.mixin.gen.*;\n@Mixin(Target.class)\npublic interface WithDefault {\n  @Accessor(\"count\") int getCount();\n  default int count() { return 7; }\n}",
        ),
        (
            "acc/Extending.java",
            "package acc;\nimport org.spongepowered.asm.mixin.*;\nimport org.spongepowered.asm.mixin.gen.*;\n@Mixin(Target.class)\npublic interface Extending extends java.util.function.IntSupplier {\n  @Accessor(\"count\") int getCount();\n}",
        ),
        (
            "acc/Unique.java",
            "package acc;\nimport org.spongepowered.asm.mixin.*;\nimport org.spongepowered.asm.mixin.gen.*;\n@Mixin(Target.class)\npublic interface Unique {\n  @Accessor(\"count\") @org.spongepowered.asm.mixin.Unique int getCount();\n}",
        ),
        (
            "acc/Plain.java",
            "package acc;\nimport org.spongepowered.asm.mixin.*;\n@Mixin(Target.class)\npublic interface Plain {\n  int count();\n}",
        ),
        (
            "acc/Injecting.java",
            "package acc;\nimport org.spongepowered.asm.mixin.*;\nimport org.spongepowered.asm.mixin.injection.*;\nimport org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;\n@Mixin(Target.class)\npublic abstract class Injecting {\n  @Inject(method = \"count\", at = @At(\"HEAD\"), cancellable = true) private void seven(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(7); }\n}",
        ),
        (
            "decaf/rt/mixin/impl/AccessorOnlyProbe.java",
            "package decaf.rt.mixin.impl;\nimport java.lang.classfile.ClassFile;\npublic final class AccessorOnlyProbe {\n  public static void main(String[] args) throws Exception {\n    StringBuilder out = new StringBuilder();\n    for (String name : new String[] {\"Pure\", \"Setter\", \"MutableSetter\", \"Empty\", \"WithDefault\", \"Extending\", \"Unique\", \"Plain\", \"Injecting\"}) {\n      byte[] bytes = AccessorOnlyProbe.class.getClassLoader().getResourceAsStream(\"acc/\" + name + \".class\").readAllBytes();\n      out.append(name).append('=').append(Configs.onlyAddsAccessors(ClassFile.of().parse(bytes))).append(' ');\n    }\n    System.out.print(out.toString().trim());\n  }\n}",
        ),
    ];
    let files: Vec<PathBuf> = sources
        .iter()
        .map(|(path, body)| write(&src.join(path), body))
        .collect();
    let out_dir = work.0.join("accessor-classes");
    fs::create_dir_all(&out_dir).unwrap();
    let cp_entries: Vec<&Path> = std::iter::once(rt.classes.as_path())
        .chain(rt.libs.iter().map(PathBuf::as_path))
        .collect();
    let cp = class_path(&cp_entries);
    let compiled = Command::new("javac")
        .args(["-cp", &cp, "-d"])
        .arg(&out_dir)
        .args(&files)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run_cp = format!("{}:{cp}", out_dir.display());
    let out = Command::new("java")
        .args(["-cp", &run_cp, "decaf.rt.mixin.impl.AccessorOnlyProbe"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Pure=true Setter=false MutableSetter=false Empty=true WithDefault=false Extending=false Unique=false Plain=false Injecting=false"
    );
}

/// Wave 1220 P4 review P1-1 (the reviewer's test, plus the two lambda cases): Mixin merges a mixin class's static initializer
/// into its target's `<clinit>`. One that reaches `SynchedEntityData.defineId(Target.class, ...)`
/// through a helper method or another class's initializer moves the target's data-id pool in the
/// real game exactly as a direct call does, so `Configs.touchesSyncedData` must report it (the
/// defineId model otherwise numbers a subclass from the captured vanilla table). `Quiet` (a
/// static initializer that reaches no mod code) is the control.
#[test]
fn review_w1220_p4_mixin_static_initializers_that_reach_define_id_touch_synced_data() {
    let work = work("review-w1220-p4-synced");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let src = work.0.join("synced-src");
    let sources = [
        ("tgt/Tgt.java", "package tgt;\npublic class Tgt {}"),
        (
            "net/minecraft/network/syncher/SynchedEntityData.java",
            "package net.minecraft.network.syncher;\npublic final class SynchedEntityData { public static Object defineId(Class<?> c, Object s) { return null; } }",
        ),
        (
            "tgt/Helper.java",
            "package tgt;\npublic final class Helper { public static Object track(Class<?> c) { return net.minecraft.network.syncher.SynchedEntityData.defineId(c, null); } }",
        ),
        (
            "tgt/Holder.java",
            "package tgt;\npublic final class Holder { public static final Object X = net.minecraft.network.syncher.SynchedEntityData.defineId(Tgt.class, null); }",
        ),
        (
            "tgt/Direct.java",
            "package tgt;\nimport org.spongepowered.asm.mixin.*;\n@Mixin(Tgt.class)\npublic abstract class Direct { private static final Object X = net.minecraft.network.syncher.SynchedEntityData.defineId(Tgt.class, null); }",
        ),
        (
            "tgt/ViaHelper.java",
            "package tgt;\nimport org.spongepowered.asm.mixin.*;\n@Mixin(Tgt.class)\npublic abstract class ViaHelper { private static final Object X = Helper.track(Tgt.class); }",
        ),
        (
            "tgt/ViaHolder.java",
            "package tgt;\nimport org.spongepowered.asm.mixin.*;\n@Mixin(Tgt.class)\npublic abstract class ViaHolder { private static final Object X = Holder.X; }",
        ),
        (
            "tgt/Lambda.java",
            "package tgt;\nimport org.spongepowered.asm.mixin.*;\n@Mixin(Tgt.class)\npublic abstract class Lambda { private static final Object X = ((java.util.function.Supplier<Object>) () -> Helper.track(Tgt.class)).get(); }",
        ),
        (
            "tgt/QuietLambda.java",
            "package tgt;\nimport org.spongepowered.asm.mixin.*;\n@Mixin(Tgt.class)\npublic abstract class QuietLambda { private static final Object X = ((java.util.function.Supplier<Object>) () -> java.util.List.of(1)).get(); }",
        ),
        (
            "tgt/Quiet.java",
            "package tgt;\nimport org.spongepowered.asm.mixin.*;\n@Mixin(Tgt.class)\npublic abstract class Quiet { private static final java.util.Set<String> S = java.util.Set.of(\"a\"); }",
        ),
        (
            "decaf/rt/mixin/impl/SyncedDataProbe.java",
            "package decaf.rt.mixin.impl;\nimport java.lang.classfile.ClassFile;\npublic final class SyncedDataProbe {\n  public static void main(String[] args) throws Exception {\n    StringBuilder out = new StringBuilder();\n    for (String name : new String[] {\"Direct\", \"ViaHelper\", \"ViaHolder\", \"Lambda\", \"QuietLambda\", \"Quiet\"}) {\n      byte[] bytes = SyncedDataProbe.class.getClassLoader().getResourceAsStream(\"tgt/\" + name + \".class\").readAllBytes();\n      out.append(name).append('=').append(Configs.touchesSyncedData(ClassFile.of().parse(bytes))).append(' ');\n    }\n    System.out.print(out.toString().trim());\n  }\n}",
        ),
    ];
    let files: Vec<PathBuf> = sources
        .iter()
        .map(|(path, body)| write(&src.join(path), body))
        .collect();
    let out_dir = work.0.join("synced-classes");
    fs::create_dir_all(&out_dir).unwrap();
    let cp_entries: Vec<&Path> = std::iter::once(rt.classes.as_path())
        .chain(rt.libs.iter().map(PathBuf::as_path))
        .collect();
    let cp = class_path(&cp_entries);
    let compiled = Command::new("javac")
        .args(["-cp", &cp, "-d"])
        .arg(&out_dir)
        .args(&files)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run_cp = format!("{}:{cp}", out_dir.display());
    let out = Command::new("java")
        .args(["-cp", &run_cp, "decaf.rt.mixin.impl.SyncedDataProbe"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The real game: Direct, ViaHelper, ViaHolder and Lambda each take an id in Tgt's pool
    // when Tgt initializes; QuietLambda and Quiet take none.
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Direct=true ViaHelper=true ViaHolder=true Lambda=true QuietLambda=false Quiet=false"
    );
}

/// Guava's `public final ThreadFactoryBuilder` passes its exact 7 builder methods without creating
/// threads (allowing `Executors.new*` / `new ScheduledThreadPoolExecutor` construction with zero
/// counts), while calling `ThreadFactory#newThread` directly on the built factory stays counted.
#[test]
fn guava_thread_factory_builder_passes_while_new_thread_stays_gated() {
    let work = work("guava-tfb");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    rt.compile_with(
        &[(
            "tfb/Main.java",
            r#"package tfb;
import com.google.common.util.concurrent.ThreadFactoryBuilder;
import java.util.concurrent.*;
public class Main {
    public static Object kept;
    public static void buildOnly() {
        ThreadFactory tf = new ThreadFactoryBuilder()
                .setNameFormat("mod-worker-%d")
                .setDaemon(true)
                .setPriority(Thread.NORM_PRIORITY)
                .setUncaughtExceptionHandler((t, e) -> {})
                .build();
        if (tf == null) throw new AssertionError("null factory");
        ThreadFactory backed = new ThreadFactoryBuilder()
                .setThreadFactory(Executors.defaultThreadFactory())
                .setNameFormat("backed-%d")
                .build();
        kept = Executors.newFixedThreadPool(1, tf);
        kept = new ScheduledThreadPoolExecutor(1, backed);
    }
    public static void callNewThread() {
        ThreadFactory tf = new ThreadFactoryBuilder()
                .setNameFormat("mod-worker-%d")
                .setDaemon(true)
                .build();
        kept = tf.newThread(() -> {});
    }
}"#,
        )],
        &extra,
    );
    let ok_jar = rt.jar(
        "tfb-ok.jar",
        json!({"schemaVersion":1,"id":"tfb_ok","version":"1","entrypoints":{"main":["tfb.Main::buildOnly"]}}),
        &["tfb/Main"],
        vec![],
    );
    let cwd_ok = work.0.join("cwd-ok");
    fs::create_dir_all(&cwd_ok).unwrap();
    let report = rt.launch_with(&cwd_ok, &[&ok_jar], "main", &extra, "");
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(report["unknown_host_call_count"], 0, "{report}");

    let new_thread_jar = rt.jar(
        "tfb-newthread.jar",
        json!({"schemaVersion":1,"id":"tfb_nt","version":"1","entrypoints":{"main":["tfb.Main::callNewThread"]}}),
        &["tfb/Main"],
        vec![],
    );
    let cwd_nt = work.0.join("cwd-nt");
    fs::create_dir_all(&cwd_nt).unwrap();
    let report = rt.launch_with(&cwd_nt, &[&new_thread_jar], "main", &extra, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    assert!(
        report["unknown_host_calls"].to_string().contains(
            "java/util/concurrent/ThreadFactory#newThread(Ljava/lang/Runnable;)Ljava/lang/Thread;"
        ),
        "{report}"
    );
}

/// Exact-member `setAccessible` into real parent-loaded `sponge-mixin` classes (`Extensions`,
/// `TargetClassContext`, `MixinInfo`, `MixinInfo$State`) passes with zero counts (mixinsquared
/// pattern), while reflection into a Decaf shim (`game.FakeShim`), a JDK/stand-in class
/// (`FileInputStream#fd`), `decaf.rt` (`Bridge` via a parent class), or a non-allow-listed Mixin
/// field (`Extensions#generators`) stays refused on `Field#setAccessible(Z)V`.
#[test]
fn real_mixin_set_accessible_allows_exact_members_and_refuses_shims_standins_and_others() {
    let work = work("mixin-setacc");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    // Place a real Decaf shim class on the parent classpath and register it in facts.txt.
    let shim_src = work.0.join("src/game/FakeShim.java");
    fs::create_dir_all(shim_src.parent().unwrap()).unwrap();
    fs::write(
        &shim_src,
        "package game; public class FakeShim { private static int secret = 7; }",
    )
    .unwrap();
    javac(&[], &[shim_src], &rt.classes);
    fs::write(&rt.facts, "C 0x0021 game/FakeShim java/lang/Object\n").unwrap();

    rt.compile(&[
        (
            "sa/Dummy.java",
            "package sa; public class Dummy { public static int v() { return 1; } }",
        ),
        (
            "sa/mixin/DummyMixin.java",
            "package sa.mixin; @org.spongepowered.asm.mixin.Mixin(sa.Dummy.class) public class DummyMixin {}",
        ),
        (
            "sa/MutateMixinsExt.java",
            r#"package sa;
import java.lang.reflect.Field;
import java.util.TreeSet;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.transformer.ext.IExtension;
import org.spongepowered.asm.mixin.transformer.ext.ITargetClassContext;
public class MutateMixinsExt implements IExtension {
    @Override public boolean checkActive(MixinEnvironment env) { return true; }
    @Override public void preApply(ITargetClassContext context) {
        try {
            Field f = Class.forName("org.spongepowered.asm.mixin.transformer.TargetClassContext")
                    .getDeclaredField("mixins");
            f.setAccessible(true);
            f.set(context, new TreeSet<>());
        } catch (ReflectiveOperationException e) {
            throw new RuntimeException(e);
        }
    }
    @Override public void postApply(ITargetClassContext context) {}
    @Override public void export(MixinEnvironment env, String name, boolean force, ClassNode classNode) {}
}"#,
        ),
        (
            "sa/Main.java",
            r#"package sa;
import java.io.FileInputStream;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.List;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.transformer.IMixinTransformer;
import org.spongepowered.asm.mixin.transformer.ext.Extensions;
public class Main {
    public static Object kept;
    public static void allowed() throws Exception {
        Extensions ext = (Extensions) ((IMixinTransformer) MixinEnvironment.getDefaultEnvironment()
                .getActiveTransformer()).getExtensions();
        Field fExt = Extensions.class.getDeclaredField("extensions");
        fExt.setAccessible(true);
        List<?> list = (List<?>) fExt.get(ext);
        if (list == null) throw new AssertionError("extensions null");
        Field fAct = Extensions.class.getDeclaredField("activeExtensions");
        fAct.setAccessible(true);
        if (ext.getActiveExtensions() == null) throw new AssertionError("activeExtensions null");
        Field fMixins = Class.forName("org.spongepowered.asm.mixin.transformer.TargetClassContext")
                .getDeclaredField("mixins");
        fMixins.setAccessible(true);
        Method mState = Class.forName("org.spongepowered.asm.mixin.transformer.MixinInfo")
                .getDeclaredMethod("getState");
        mState.setAccessible(true);
        Method mRemap = Class.forName("org.spongepowered.asm.mixin.transformer.MixinInfo")
                .getDeclaredMethod("remapClassName", String.class);
        mRemap.setAccessible(true);
        Field fNode = Class.forName("org.spongepowered.asm.mixin.transformer.MixinInfo$State")
                .getDeclaredField("classNode");
        fNode.setAccessible(true);
        kept = list.size();
    }
    public static void otherMixinField() throws Exception {
        Field f = Extensions.class.getDeclaredField("generators");
        f.setAccessible(true);
        kept = f;
    }
    public static void shimField() throws Exception {
        Field f = Class.forName("game.FakeShim").getDeclaredField("secret");
        f.setAccessible(true);
        kept = f;
    }
    public static void standInOrJdkField() throws Exception {
        Field f = FileInputStream.class.getDeclaredField("fd");
        f.setAccessible(true);
        kept = f;
    }
    public static void otherJdkField() throws Exception {
        Field f = String.class.getDeclaredField("value");
        f.setAccessible(true);
        kept = f;
    }
    @SuppressWarnings("unchecked")
    public static void setReadOnlyMixinsField() throws Exception {
        Extensions ext = (Extensions) ((IMixinTransformer) MixinEnvironment.getDefaultEnvironment()
                .getActiveTransformer()).getExtensions();
        MutateMixinsExt custom = new MutateMixinsExt();
        Field fExt = Extensions.class.getDeclaredField("extensions");
        fExt.setAccessible(true);
        ((List<Object>) fExt.get(ext)).add(custom);
        Field fAct = Extensions.class.getDeclaredField("activeExtensions");
        fAct.setAccessible(true);
        List<Object> active = new java.util.ArrayList<>(ext.getActiveExtensions());
        active.add(custom);
        fAct.set(ext, active);
        // Trigger weaving of sa.Dummy so MutateMixinsExt.preApply runs with a real
        // TargetClassContext receiver and writes a non-null TreeSet into its mixins field.
        kept = Dummy.v();
    }
    public static void setReadOnlyExtensionsField() throws Exception {
        Extensions ext = (Extensions) ((IMixinTransformer) MixinEnvironment.getDefaultEnvironment()
                .getActiveTransformer()).getExtensions();
        Field f = Extensions.class.getDeclaredField("extensions");
        f.setAccessible(true);
        f.set(ext, f.get(ext));
    }
}"#,
        ),
    ]);
    let make_jar = |name: &str, entry: &str| {
        rt.jar(
            name,
            json!({"schemaVersion":1,"id":"sa","version":"1","mixins":["sa.mixins.json"],
                   "entrypoints":{"main":[entry]}}),
            &[
                "sa/Main",
                "sa/Dummy",
                "sa/MutateMixinsExt",
                "sa/mixin/DummyMixin",
            ],
            vec![(
                "sa.mixins.json",
                br#"{"package":"sa.mixin","mixins":["DummyMixin"]}"#.to_vec(),
            )],
        )
    };

    let ok_jar = make_jar("sa-ok.jar", "sa.Main::allowed");
    let report = rt.launch(&[&ok_jar], "main", true, "");
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(report["unknown_host_call_count"], 0, "{report}");

    for (jar_name, entry, expected) in [
        (
            "sa-other-mixin.jar",
            "sa.Main::otherMixinField",
            "java/lang/reflect/Field#setAccessible(Z)V",
        ),
        (
            "sa-shim.jar",
            "sa.Main::shimField",
            "java/lang/reflect/Field#setAccessible(Z)V",
        ),
        (
            "sa-standin.jar",
            "sa.Main::standInOrJdkField",
            "java/lang/reflect/Field#setAccessible(Z)V",
        ),
        (
            "sa-jdk.jar",
            "sa.Main::otherJdkField",
            "java/lang/reflect/Field#setAccessible(Z)V",
        ),
        (
            "sa-set-mixins.jar",
            "sa.Main::setReadOnlyMixinsField",
            "org/spongepowered/asm/mixin/transformer/TargetClassContext#mixins",
        ),
        (
            "sa-set-extensions.jar",
            "sa.Main::setReadOnlyExtensionsField",
            "org/spongepowered/asm/mixin/transformer/ext/Extensions#extensions",
        ),
    ] {
        let bad = make_jar(jar_name, entry);
        let report = rt.launch(&[&bad], "main", true, "");
        assert_eq!(report["verdict"], "refused", "{jar_name}: {report}");
        assert!(
            report["bridge_refusals"].to_string().contains(expected),
            "{jar_name}: expected {expected} in {report}"
        );
    }
}

/// A real extension publishes a copy and changes an injector's method selector. A later
/// extension, a cached getter and the second target must all observe the same publication.
/// Only the copy made for this State in the current preApply is eligible.
#[test]
fn mixin_extension_publishes_its_own_copy_during_preapply() {
    let work = work("mixin-node-copy");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "mn/First.java",
            "package mn; public class First { public static int a(int input) { return 1; } public static int b(int input) { return 2; } public static int plain() { return 71; } }",
        ),
        (
            "mn/Middle.java",
            "package mn; public class Middle { public static int plain() { return 71; } }",
        ),
        (
            "mn/Second.java",
            "package mn; public class Second { public static int a(int input) { return 3; } public static int b(int input) { return 4; } public static int plain() { return 71; } }",
        ),
        (
            "mn/mixin/Edit.java",
            r#"package mn.mixin;
import com.llamalad7.mixinextras.sugar.Local;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin({mn.First.class, mn.Second.class})
public class Edit {
    @Inject(method = "a(I)I", at = @At("HEAD"), cancellable = true)
    // MixinExtras must wrap the *published* node before Sponge applies the injector.
    private static void change(CallbackInfoReturnable<Integer> cir, @Local(argsOnly = true) int input) {
        cir.setReturnValue(40 + input);
    }
}"#,
        ),
        (
            "mn/mixin/Other.java",
            "package mn.mixin; @org.spongepowered.asm.mixin.Mixin({mn.First.class, mn.Middle.class}) public class Other {}",
        ),
        (
            "mn/Ext.java",
            r#"package mn;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.reflect.Field;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
import org.spongepowered.asm.mixin.transformer.IMixinTransformer;
import org.spongepowered.asm.mixin.transformer.ext.*;
public class Ext implements IExtension {
    static String mode;
    static Field field;
    static MethodHandle early;
    static Object state;
    static ClassNode published, unused, target;
    static int reads;
    final boolean observer;
    Ext(boolean observer) { this.observer = observer; }
    public boolean checkActive(MixinEnvironment env) { return true; }
    public void export(MixinEnvironment env, String name, boolean force, ClassNode node) {}
    public void postApply(ITargetClassContext ctx) {
        if (ctx.getClassNode() != target || ctx.getClassNode() != target)
            throw new AssertionError("postApply identity");
    }
    static void changeOperand(ClassNode node, String method, int before, int after) {
        for (var m : node.methods) {
            if (!m.name.equals(method)) continue;
            for (var insn : m.instructions) {
                if (insn instanceof org.objectweb.asm.tree.IntInsnNode i && i.operand == before) {
                    i.operand = after;
                    return;
                }
            }
        }
        throw new AssertionError("missing operand in " + method);
    }
    static Object stateOf(IMixinInfo info) throws Exception {
        var getState = info.getClass().getDeclaredMethod("getState");
        getState.setAccessible(true);
        return getState.invoke(info);
    }
    static void verify() throws Throwable {
        var late = MethodHandles.lookup().unreflectGetter(field);
        if (field.get(state) != published || early.invoke(state) != published
                || late.invoke(state) != published) throw new AssertionError("inconsistent node");
    }
    public void preApply(ITargetClassContext ctx) {
        try {
            ClassNode node = ctx.getClassNode();
            if (node != ctx.getClassNode()) throw new AssertionError("preApply identity");
            if (observer) {
                if (target != node) throw new AssertionError("observer identity");
            } else {
                target = node;
                changeOperand(target, "plain", 71, 72);
            }
            if (node.name.equals("mn/Middle")) {
                // No read of Edit's State in this weave. Mutate a retained alias.
                // Even a retained node left untouched may have been changed by this callback.
                if (!observer && Math.random() == 0 && !mode.equals("untouched"))
                    changeOperand(published, "change", 40, 50);
                return;
            }
            if (observer) {
                verify();
                reads++;
                if (mode.equals("after") && reads == 1) throw new IllegalStateException("after publication");
                return;
            }
            Field list = ctx.getClass().getDeclaredField("mixins");
            list.setAccessible(true);
            IMixinInfo edit = null, other = null;
            for (Object o : (SortedSet<?>) list.get(ctx)) {
                var info = (IMixinInfo) o;
                if (info.getClassName().equals("mn.mixin.Edit")) edit = info;
                else other = info;
            }
            ClassNode copy = edit.getClassNode(0);
            Object current = stateOf(edit);
            if (state == null) {
                state = current;
                if (mode.equals("wrong")) current = stateOf(other);
                field = state.getClass().getDeclaredField("classNode");
                if (!mode.equals("closed")) field.setAccessible(true);
                early = MethodHandles.privateLookupIn(state.getClass(), MethodHandles.lookup())
                        .findGetter(state.getClass(), "classNode", ClassNode.class);
                if (mode.equals("closed")) { field.set(state, copy); return; }
                if (mode.equals("original")) {
                    // The original tree also escapes through a handle before publication.
                    published = (ClassNode) early.invoke(state);
                    return;
                }
                if (field.get(state) != early.invoke(state) || field.get(state) == copy)
                    throw new AssertionError("expected distinct copy");
                if (mode.equals("other")) copy = new ClassNode();
                if (mode.equals("nullValue")) copy = null;
                if (mode.equals("same")) copy = (ClassNode) field.get(state);
                if (mode.equals("flags")) copy = edit.getClassNode(8);
                if (mode.equals("stale") || mode.equals("outside") || mode.equals("failure"))
                    unused = edit.getClassNode(0);
                if (mode.equals("failure")) throw new IllegalStateException("forced failure");
                if (mode.equals("counted")) Math.random();
                if (mode.equals("twoCopies")) {
                    ClassNode first = edit.getClassNode(0);
                    field.set(current, first);
                    if (field.get(current) != first) throw new AssertionError("first copy");
                }
                if (mode.equals("ok") || mode.equals("counted") || mode.equals("twoCopies")
                        || mode.equals("alias") || mode.equals("after") || unused != null) {
                    for (var m : copy.methods) {
                        if (!m.name.equals("change")) continue;
                        for (var a : m.visibleAnnotations) {
                            if (!a.desc.endsWith("/Inject;")) continue;
                            a.values.set(a.values.indexOf("method") + 1, new ArrayList<>(List.of("b(I)I")));
                        }
                    }
                }
            } else {
                if (state != current) throw new AssertionError("different state");
                verify();
                if (mode.equals("stale")) copy = unused;
            }
            field.set(current, copy);
            if (mode.equals("twice")) field.set(current, copy);
            published = copy;
            verify();
        } catch (Throwable e) {
            throw new AssertionError(e);
        }
    }
    static void run(String operation) throws Throwable {
        mode = operation;
        var registry = (Extensions) ((IMixinTransformer) MixinEnvironment.getDefaultEnvironment()
                .getActiveTransformer()).getExtensions();
        Field active = Extensions.class.getDeclaredField("activeExtensions");
        active.setAccessible(true);
        List<IExtension> extensions = new ArrayList<>(registry.getActiveExtensions());
        extensions.add(0, new Ext(false));
        extensions.add(new Ext(true));
        active.set(registry, extensions);
        try {
            if (First.plain() != 72) throw new AssertionError("live first target");
            if (operation.equals("unmodified") || operation.equals("original")
                    || operation.equals("untouched") || operation.equals("ordinary")) {
                if (First.a(2) != 42 || First.b(2) != 2) throw new AssertionError("unchanged first");
            } else if (First.a(2) != 1 || First.b(2) != 42) throw new AssertionError("first target");
        } catch (Throwable failure) {
            if (!operation.equals("failure") && !operation.equals("after")) throw failure;
        }
        if (operation.equals("outside") || operation.equals("failure")) field.set(state, unused);
        if (operation.equals("ordinary")) Math.random();
        if ((operation.equals("alias") || operation.equals("original") || operation.equals("untouched"))
                && Middle.plain() != 72) throw new AssertionError("live middle target");
        if (Second.plain() != 72 || reads != 2) throw new AssertionError("live second target");
        if (operation.equals("unmodified") || operation.equals("original")
                || operation.equals("untouched") || operation.equals("ordinary")) {
            if (Second.a(3) != (operation.equals("original") ? 53 : 43) || Second.b(3) != 4)
                throw new AssertionError("second selector");
        } else if (Second.a(3) != 3 || Second.b(3) != (operation.equals("alias") ? 53 : 43))
            throw new AssertionError("second target");
        verify();
    }
    public static void ok() throws Throwable { run("ok"); }
    public static void counted() throws Throwable { run("counted"); }
    public static void alias() throws Throwable { run("alias"); }
    public static void original() throws Throwable { run("original"); }
    public static void untouched() throws Throwable { run("untouched"); }
    public static void ordinary() throws Throwable { run("ordinary"); }
    public static void after() throws Throwable { run("after"); }
    public static void twoCopies() throws Throwable { run("twoCopies"); }
    public static void unmodified() throws Throwable { run("unmodified"); }
    public static void wrong() throws Throwable { run("wrong"); }
    public static void other() throws Throwable { run("other"); }
    public static void nullValue() throws Throwable { run("nullValue"); }
    public static void same() throws Throwable { run("same"); }
    public static void flags() throws Throwable { run("flags"); }
    public static void closed() throws Throwable { run("closed"); }
    public static void twice() throws Throwable { run("twice"); }
    public static void outside() throws Throwable { run("outside"); }
    public static void stale() throws Throwable { run("stale"); }
    public static void failure() throws Throwable { run("failure"); }
}"#,
        ),
    ]);
    let launch = |method: &str| {
        let jar = rt.jar(
            &format!("mn-{method}.jar"),
            json!({"schemaVersion":1,"id":"mn","version":"1","mixins":["mn.mixins.json"],
                "entrypoints":{"main":[format!("mn.Ext::{method}")]}}),
            &[
                "mn/Ext",
                "mn/First",
                "mn/Middle",
                "mn/Second",
                "mn/mixin/Edit",
                "mn/mixin/Other",
            ],
            vec![(
                "mn.mixins.json",
                br#"{"required":true,"package":"mn.mixin","mixins":["Edit","Other"],
                      "injectors":{"defaultRequire":1}}"#
                    .to_vec(),
            )],
        );
        rt.launch(&[&jar], "main", true, "")
    };
    for method in ["ok", "twoCopies", "unmodified"] {
        let report = launch(method);
        assert_eq!(report["verdict"], "ran-clean", "{method}: {report}");
        assert_eq!(report["unknown_host_call_count"], 0, "{report}");
        assert_eq!(report["mixin"]["woven_classes"], 2, "{report}");
    }
    // A count outside any extension callback has no bearing on either target.
    let report = launch("ordinary");
    assert_eq!(report["failed"], json!([]), "{report}");
    assert_eq!(report["unknown_host_call_count"], 1, "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        json!([["java/lang/Math#random()D", 1]]),
        "{report}"
    );
    for (method, changed) in [
        ("counted", "First"),
        ("alias", "Middle"),
        ("original", "Middle"),
        ("untouched", "Middle"),
    ] {
        let report = launch(method);
        assert_eq!(report["failed"], json!([]), "{method}: {report}");
        assert_eq!(report["mixin"]["selection_counted"], false, "{report}");
        assert_eq!(report["mixin"]["failed_transformations"], 0, "{report}");
        assert_eq!(report["unknown_host_call_count"], 3, "{report}");
        assert_eq!(
            report["unknown_host_calls"],
            json!([
                ["java/lang/Math#random()D", 1],
                [format!("mn/{changed}#<load>()V"), 1],
                ["mn/Second#<load>()V", 1]
            ]),
            "{method}: {report}"
        );
    }
    let report = launch("after");
    assert_eq!(report["verdict"], "refused", "{report}");
    assert!(
        report["bridge_refusals"]
            .to_string()
            .contains("Mixin transformation of mn.First failed:"),
        "{report}"
    );
    assert_eq!(report["mixin"]["selection_counted"], false, "{report}");
    assert_eq!(report["mixin"]["failed_transformations"], 1, "{report}");
    assert_eq!(report["unknown_host_call_count"], 2, "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        json!([["mn/First#<load>()V", 1], ["mn/Second#<load>()V", 1]]),
        "{report}"
    );
    for method in [
        "wrong",
        "other",
        "nullValue",
        "same",
        "flags",
        "closed",
        "twice",
        "outside",
        "stale",
        "failure",
    ] {
        let report = launch(method);
        assert_eq!(report["verdict"], "refused", "{method}: {report}");
        assert!(
            report["bridge_refusals"].as_array().unwrap().iter().any(|r|
                r == "org/spongepowered/asm/mixin/transformer/MixinInfo$State#classNodeLorg/objectweb/asm/tree/ClassNode;"),
            "{method}: {report}"
        );
    }
}

/// Exact-class `MethodHandles#privateLookupIn` and exact-member `Lookup.{findGetter,findSetter,
/// findVirtual}` into real parent-loaded `sponge-mixin` classes (`Extensions`, `TargetClassContext`,
/// `MixinInfo`, `MixinInfo$State`) pass with zero counts (mixinconstraints `MixinHacks` pattern),
/// while lookups into a Decaf shim (`game.FakeShim`), a JDK/stand-in class (`FileInputStream`),
/// a non-allow-listed Mixin class (`MixinEnvironment`), or a non-allow-listed member/setter
/// (`Extensions#generators`, `findSetter` on `TargetClassContext#mixins`) stay refused.
#[test]
fn real_mixin_private_lookup_allows_exact_members_and_refuses_shims_standins_and_others() {
    let work = work("mixin-privlookup");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let shim_src = work.0.join("src/game/FakeShim.java");
    fs::create_dir_all(shim_src.parent().unwrap()).unwrap();
    fs::write(
        &shim_src,
        "package game; public class FakeShim { private int secret = 9; }",
    )
    .unwrap();
    javac(&[], &[shim_src], &rt.classes);
    fs::write(&rt.facts, "C 0x0021 game/FakeShim java/lang/Object\n").unwrap();

    rt.compile(&[
        (
            "pl/Dummy.java",
            "package pl; public class Dummy { public static int v() { return 1; } }",
        ),
        (
            "pl/mixin/DummyMixin.java",
            "package pl.mixin; @org.spongepowered.asm.mixin.Mixin(pl.Dummy.class) public class DummyMixin {}",
        ),
        (
            "pl/Main.java",
            r#"package pl;
import java.io.FileInputStream;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.List;
import java.util.SortedSet;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.transformer.IMixinTransformer;
import org.spongepowered.asm.mixin.transformer.ext.Extensions;
public class Main {
    public static Object kept;
    public static void allowed() throws Throwable {
        Class<?> tcc = Class.forName("org.spongepowered.asm.mixin.transformer.TargetClassContext");
        MethodHandle hMixins = MethodHandles.privateLookupIn(tcc, MethodHandles.lookup())
                .findGetter(tcc, "mixins", SortedSet.class);
        Class<?> info = Class.forName("org.spongepowered.asm.mixin.transformer.MixinInfo");
        Class<?> state = Class.forName("org.spongepowered.asm.mixin.transformer.MixinInfo$State");
        MethodHandle hGetState = MethodHandles.privateLookupIn(info, MethodHandles.lookup())
                .findVirtual(info, "getState", MethodType.methodType(state));
        MethodHandle hClassNode = MethodHandles.privateLookupIn(state, MethodHandles.lookup())
                .findGetter(state, "classNode", ClassNode.class);
        MethodHandles.Lookup extLookup = MethodHandles.privateLookupIn(Extensions.class, MethodHandles.lookup());
        MethodHandle hExt = extLookup.findGetter(Extensions.class, "extensions", List.class);
        MethodHandle hActGet = extLookup.findGetter(Extensions.class, "activeExtensions", List.class);
        MethodHandle hActSet = extLookup.findSetter(Extensions.class, "activeExtensions", List.class);
        Extensions ext = (Extensions) ((IMixinTransformer) MixinEnvironment.getDefaultEnvironment()
                .getActiveTransformer()).getExtensions();
        List<?> all = (List<?>) hExt.invokeExact(ext);
        List<?> active = (List<?>) hActGet.invokeExact(ext);
        if (all == null || active == null || hMixins == null || hGetState == null
                || hClassNode == null || hActSet == null) {
            throw new AssertionError("missing handle");
        }
        kept = all.size() + active.size();
    }
    public static void shimLookup() throws Throwable {
        Class<?> shim = Class.forName("game.FakeShim");
        kept = MethodHandles.privateLookupIn(shim, MethodHandles.lookup());
    }
    public static void standInOrJdkLookup() throws Throwable {
        kept = MethodHandles.privateLookupIn(FileInputStream.class, MethodHandles.lookup());
    }
    public static void otherMixinClassLookup() throws Throwable {
        kept = MethodHandles.privateLookupIn(MixinEnvironment.class, MethodHandles.lookup());
    }
    public static void otherMixinMemberGetter() throws Throwable {
        MethodHandles.Lookup extLookup = MethodHandles.privateLookupIn(Extensions.class, MethodHandles.lookup());
        kept = extLookup.findGetter(Extensions.class, "generators", List.class);
    }
    public static void disallowedMixinSetter() throws Throwable {
        Class<?> tcc = Class.forName("org.spongepowered.asm.mixin.transformer.TargetClassContext");
        kept = MethodHandles.privateLookupIn(tcc, MethodHandles.lookup())
                .findSetter(tcc, "mixins", SortedSet.class);
    }
    public static void disallowedNodeSetter() throws Throwable {
        Class<?> state = Class.forName("org.spongepowered.asm.mixin.transformer.MixinInfo$State");
        kept = MethodHandles.privateLookupIn(state, MethodHandles.lookup())
                .findSetter(state, "classNode", ClassNode.class);
    }
    public static void unreflectNodeSetter() throws Throwable {
        Class<?> state = Class.forName("org.spongepowered.asm.mixin.transformer.MixinInfo$State");
        var field = state.getDeclaredField("classNode");
        field.setAccessible(true);
        kept = MethodHandles.lookup().unreflectSetter(field);
    }
    public static void unreflectGetterGenerators() throws Throwable {
        MethodHandles.Lookup extLookup = MethodHandles.privateLookupIn(Extensions.class, MethodHandles.lookup());
        kept = extLookup.unreflectGetter(Extensions.class.getDeclaredField("generators"));
    }
    public static void unreflectGetterClassNode() throws Throwable {
        Class<?> tcc = Class.forName("org.spongepowered.asm.mixin.transformer.TargetClassContext");
        MethodHandles.Lookup tccLookup = MethodHandles.privateLookupIn(tcc, MethodHandles.lookup());
        kept = tccLookup.unreflectGetter(tcc.getDeclaredField("classNode"));
    }
    public static void unreflectSetterMixins() throws Throwable {
        Class<?> tcc = Class.forName("org.spongepowered.asm.mixin.transformer.TargetClassContext");
        MethodHandles.Lookup tccLookup = MethodHandles.privateLookupIn(tcc, MethodHandles.lookup());
        kept = tccLookup.unreflectSetter(tcc.getDeclaredField("mixins"));
    }
    public static void unreflectVarHandleMixins() throws Throwable {
        Class<?> tcc = Class.forName("org.spongepowered.asm.mixin.transformer.TargetClassContext");
        MethodHandles.Lookup tccLookup = MethodHandles.privateLookupIn(tcc, MethodHandles.lookup());
        kept = tccLookup.unreflectVarHandle(tcc.getDeclaredField("mixins"));
    }
    public static void unreflectVarHandleActiveExtensions() throws Throwable {
        MethodHandles.Lookup extLookup = MethodHandles.privateLookupIn(Extensions.class, MethodHandles.lookup());
        kept = extLookup.unreflectVarHandle(Extensions.class.getDeclaredField("activeExtensions"));
    }
    public static void lookupInEscape() throws Throwable {
        MethodHandles.Lookup extLookup = MethodHandles.privateLookupIn(Extensions.class, MethodHandles.lookup());
        kept = extLookup.in(MixinEnvironment.class);
    }
    public static void lookupFindClassEscape() throws Throwable {
        MethodHandles.Lookup extLookup = MethodHandles.privateLookupIn(Extensions.class, MethodHandles.lookup());
        kept = extLookup.findClass("org.spongepowered.asm.mixin.transformer.MixinProcessor");
    }
    public static void lookupAccessClassEscape() throws Throwable {
        MethodHandles.Lookup extLookup = MethodHandles.privateLookupIn(Extensions.class, MethodHandles.lookup());
        kept = extLookup.accessClass(MixinEnvironment.class);
    }
    public static void lookupBindEscape() throws Throwable {
        Extensions ext = (Extensions) ((IMixinTransformer) MixinEnvironment.getDefaultEnvironment()
                .getActiveTransformer()).getExtensions();
        MethodHandles.Lookup extLookup = MethodHandles.privateLookupIn(Extensions.class, MethodHandles.lookup());
        kept = extLookup.bind(ext, "getActiveExtensions", MethodType.methodType(List.class));
    }
}"#,
        ),
    ]);
    let make_jar = |name: &str, entry: &str| {
        rt.jar(
            name,
            json!({"schemaVersion":1,"id":"pl","version":"1","mixins":["pl.mixins.json"],
                   "entrypoints":{"main":[entry]}}),
            &["pl/Main", "pl/Dummy", "pl/mixin/DummyMixin"],
            vec![(
                "pl.mixins.json",
                br#"{"package":"pl.mixin","mixins":["DummyMixin"]}"#.to_vec(),
            )],
        )
    };

    let ok_jar = make_jar("pl-ok.jar", "pl.Main::allowed");
    let report = rt.launch(&[&ok_jar], "main", true, "");
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(report["unknown_host_call_count"], 0, "{report}");

    for (jar_name, entry, expected) in [
        (
            "pl-shim.jar",
            "pl.Main::shimLookup",
            "java/lang/invoke/MethodHandles#privateLookupIn(",
        ),
        (
            "pl-standin.jar",
            "pl.Main::standInOrJdkLookup",
            "java/lang/invoke/MethodHandles#privateLookupIn(",
        ),
        (
            "pl-other-mixin-cls.jar",
            "pl.Main::otherMixinClassLookup",
            "java/lang/invoke/MethodHandles#privateLookupIn(",
        ),
        (
            "pl-other-mixin-field.jar",
            "pl.Main::otherMixinMemberGetter",
            "org/spongepowered/asm/mixin/transformer/ext/Extensions#generators",
        ),
        (
            "pl-disallowed-setter.jar",
            "pl.Main::disallowedMixinSetter",
            "org/spongepowered/asm/mixin/transformer/TargetClassContext#mixins",
        ),
        (
            "pl-node-setter.jar",
            "pl.Main::disallowedNodeSetter",
            "org/spongepowered/asm/mixin/transformer/MixinInfo$State#classNode",
        ),
        (
            "pl-unreflect-node-setter.jar",
            "pl.Main::unreflectNodeSetter",
            "org/spongepowered/asm/mixin/transformer/MixinInfo$State#classNode",
        ),
        (
            "pl-unreflect-generators.jar",
            "pl.Main::unreflectGetterGenerators",
            "org/spongepowered/asm/mixin/transformer/ext/Extensions#generators",
        ),
        (
            "pl-unreflect-classnode.jar",
            "pl.Main::unreflectGetterClassNode",
            "org/spongepowered/asm/mixin/transformer/TargetClassContext#classNode",
        ),
        (
            "pl-unreflect-setter-mixins.jar",
            "pl.Main::unreflectSetterMixins",
            "org/spongepowered/asm/mixin/transformer/TargetClassContext#mixins",
        ),
        (
            "pl-unreflect-vh-mixins.jar",
            "pl.Main::unreflectVarHandleMixins",
            "org/spongepowered/asm/mixin/transformer/TargetClassContext#mixins",
        ),
        (
            "pl-unreflect-vh-active.jar",
            "pl.Main::unreflectVarHandleActiveExtensions",
            "org/spongepowered/asm/mixin/transformer/ext/Extensions#activeExtensions",
        ),
        (
            "pl-lookup-in.jar",
            "pl.Main::lookupInEscape",
            "java/lang/invoke/MethodHandles$Lookup#in(",
        ),
        (
            "pl-lookup-findclass.jar",
            "pl.Main::lookupFindClassEscape",
            "java/lang/invoke/MethodHandles$Lookup#findClass(",
        ),
        (
            "pl-lookup-accessclass.jar",
            "pl.Main::lookupAccessClassEscape",
            "java/lang/invoke/MethodHandles$Lookup#accessClass(",
        ),
        (
            "pl-lookup-bind.jar",
            "pl.Main::lookupBindEscape",
            "org/spongepowered/asm/mixin/transformer/ext/Extensions#getActiveExtensions",
        ),
    ] {
        let bad = make_jar(jar_name, entry);
        let report = rt.launch(&[&bad], "main", true, "");
        assert_eq!(report["verdict"], "refused", "{jar_name}: {report}");
        assert!(
            report["bridge_refusals"].to_string().contains(expected),
            "{jar_name}: {report}"
        );
    }
}

/// B1 (calls-r1 review): a mod registering a non-builtin `IExtension` (simulating MixinSquared's
/// canceller/adjuster or mixinconstraints) paired with another jar whose mixin targets a game
/// class (`left_to_h5a > 0`) must count once so the launch never reports `ran-clean`. When no
/// game-target mixin is left to H5a (`left_to_h5a == 0`), the canceller jar alone still runs clean.
#[test]
fn non_builtin_mixin_extension_with_game_target_mixin_is_counted() {
    let work = work("mixin-ext-h5a");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "cx/Dummy.java",
            "package cx; public class Dummy { public static int v() { return 1; } }",
        ),
        (
            "cx/mixin/DummyMixin.java",
            "package cx.mixin; @org.spongepowered.asm.mixin.Mixin(cx.Dummy.class) public class DummyMixin {}",
        ),
        (
            "cx/CancellerExt.java",
            r#"package cx;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.transformer.ext.IExtension;
import org.spongepowered.asm.mixin.transformer.ext.ITargetClassContext;
public class CancellerExt implements IExtension {
    @Override public boolean checkActive(MixinEnvironment env) { return true; }
    @Override public void preApply(ITargetClassContext context) {}
    @Override public void postApply(ITargetClassContext context) {}
    @Override public void export(MixinEnvironment env, String name, boolean force, org.objectweb.asm.tree.ClassNode classNode) {}
}"#,
        ),
        (
            "cx/CancellerReg.java",
            r#"package cx;
import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.List;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.transformer.IMixinTransformer;
import org.spongepowered.asm.mixin.transformer.ext.Extensions;
import org.spongepowered.asm.mixin.transformer.ext.IExtension;
public class CancellerReg {
    @SuppressWarnings("unchecked")
    public static void install() {
        try {
            Extensions ext = (Extensions) ((IMixinTransformer) MixinEnvironment.getDefaultEnvironment()
                    .getActiveTransformer()).getExtensions();
            Field fExt = Extensions.class.getDeclaredField("extensions");
            fExt.setAccessible(true);
            List<IExtension> all = (List<IExtension>) fExt.get(ext);
            CancellerExt custom = new CancellerExt();
            all.add(custom);
            Field fAct = Extensions.class.getDeclaredField("activeExtensions");
            fAct.setAccessible(true);
            List<IExtension> active = new ArrayList<>(ext.getActiveExtensions());
            active.add(custom);
            fAct.set(ext, active);
        } catch (Exception e) {
            throw new RuntimeException(e);
        }
    }
}"#,
        ),
        (
            "cx/CancellerPlugin.java",
            r#"package cx;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
public class CancellerPlugin implements IMixinConfigPlugin {
    @Override public void onLoad(String mixinPackage) { CancellerReg.install(); }
    @Override public String getRefMapperConfig() { return null; }
    @Override public boolean shouldApplyMixin(String t, String m) { return true; }
    @Override public void acceptTargets(Set<String> my, Set<String> other) {}
    @Override public List<String> getMixins() { return null; }
    @Override public void preApply(String t, ClassNode tc, String m, IMixinInfo i) {}
    @Override public void postApply(String t, ClassNode tc, String m, IMixinInfo i) {}
}"#,
        ),
        (
            "cx/Main.java",
            "package cx; public class Main { public static void run() { Dummy.v(); } }",
        ),
        (
            "cx/EpMain.java",
            "package cx; public class EpMain { public static void run() { CancellerReg.install(); Dummy.v(); } }",
        ),
        (
            "gm/mixin/GameTargetMixin.java",
            r#"package gm.mixin;
import org.spongepowered.asm.mixin.Mixin;
@Mixin(targets = "net.minecraft.client.KeyMapping")
public class GameTargetMixin {}"#,
        ),
        (
            "gm/Main.java",
            "package gm; public class Main { public static void run() {} }",
        ),
    ]);

    // Entrypoint-registered extension (no config plugin, so no interpreter shadow run; the
    // mod-target DummyMixin bootstraps real Mixin with left_to_h5a == 0): only B1's count
    // separates ran-hollow from ran-clean, so reverting B1 flips `paired_ep` straight to ran-clean.
    let canceller_ep_jar = rt.jar(
        "canceller-ep.jar",
        json!({"schemaVersion":1,"id":"canceller_ep","version":"1","mixins":["cx-ep.mixins.json"],
               "entrypoints":{"main":["cx.EpMain::run"]}}),
        &[
            "cx/EpMain",
            "cx/Dummy",
            "cx/mixin/DummyMixin",
            "cx/CancellerExt",
            "cx/CancellerReg",
        ],
        vec![(
            "cx-ep.mixins.json",
            br#"{"package":"cx.mixin","mixins":["DummyMixin"]}"#.to_vec(),
        )],
    );
    // Config-plugin-registered extension (MixinSquared / mixinconstraints onLoad path).
    let canceller_plugin_jar = rt.jar(
        "canceller-plugin.jar",
        json!({"schemaVersion":1,"id":"canceller_plugin","version":"1","mixins":["cx.mixins.json"],
               "entrypoints":{"main":["cx.Main::run"]}}),
        &[
            "cx/Main",
            "cx/Dummy",
            "cx/CancellerExt",
            "cx/CancellerReg",
            "cx/CancellerPlugin",
        ],
        vec![(
            "cx.mixins.json",
            br#"{"package":"cx.mixin","plugin":"cx.CancellerPlugin","mixins":[]}"#.to_vec(),
        )],
    );
    let game_mixin_jar = rt.jar(
        "gamemixin.jar",
        json!({"schemaVersion":1,"id":"gamemixin","version":"1","mixins":["gm.mixins.json"],
               "entrypoints":{"main":["gm.Main::run"]}}),
        &["gm/Main", "gm/mixin/GameTargetMixin"],
        vec![(
            "gm.mixins.json",
            br#"{"package":"gm.mixin","mixins":["GameTargetMixin"]}"#.to_vec(),
        )],
    );

    let expected_key = "org/spongepowered/asm/mixin/transformer/ext/Extensions#preApply(Mixin extension may cancel or adjust mixins H5a applies)V";
    let has_b1 = |report: &serde_json::Value| {
        report["unknown_host_calls"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r[0] == expected_key && r[1] == 1))
    };

    // 1. Entrypoint registration + game-target mixin (left_to_h5a > 0): counted once, never ran-clean.
    let paired_ep = rt.launch(&[&canceller_ep_jar, &game_mixin_jar], "main", true, "");
    assert_ne!(paired_ep["verdict"], "ran-clean", "{paired_ep}");
    assert_eq!(paired_ep["verdict"], "ran-hollow", "{paired_ep}");
    assert_eq!(paired_ep["unknown_host_call_count"], 1, "{paired_ep}");
    assert!(
        has_b1(&paired_ep),
        "expected B1 H5a extension count {expected_key} in {paired_ep}"
    );

    // 2. Control: entrypoint registration alone with no game-target mixin (left_to_h5a == 0) stays ran-clean.
    let alone_ep = rt.launch(&[&canceller_ep_jar], "main", true, "");
    assert_eq!(alone_ep["verdict"], "ran-clean", "{alone_ep}");
    assert_eq!(alone_ep["unknown_host_call_count"], 0, "{alone_ep}");

    // 3. Config-plugin onLoad registration + game-target mixin: B1 count is present.
    let paired_plugin = rt.launch(&[&canceller_plugin_jar, &game_mixin_jar], "main", true, "");
    assert_ne!(paired_plugin["verdict"], "ran-clean", "{paired_plugin}");
    assert!(
        has_b1(&paired_plugin),
        "expected B1 H5a extension count {expected_key} in {paired_plugin}"
    );

    // 4. Control: config-plugin registration alone with no game-target mixin has no B1 count.
    let alone_plugin = rt.launch(&[&canceller_plugin_jar], "main", true, "");
    assert!(
        !has_b1(&alone_plugin),
        "unexpected B1 H5a extension count when left_to_h5a == 0: {alone_plugin}"
    );
}

/// Review r19 B2': the Mixin logger writes a logged exception only when its whole cause and
/// suppressed graph is the JDK's boot classes or Mixin's own; anything else is counted. A game
/// library's exception can render a mod's callback, which Fabric's Log4j runs once per appender
/// (three under Mojang's `log4j2.xml`) and whose exceptions its `AppenderControl` swallows: the
/// reviewer's Brigadier `CommandSyntaxException` (a mod `Message`) and Commons Lang
/// `ContextedRuntimeException` (a mod context value). Decaf neither renders nor runs them.
#[test]
fn mixin_logger_counts_library_throwables() {
    let work = work("logger-throwables");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    for prefix in ["brigadier-", "commons-lang3-"] {
        assert!(
            extra.iter().any(|p| p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix))),
            "no {prefix} jar among the game libraries"
        );
    }
    rt.compile_with(
        &[
            (
                "demo/LogT.java",
                "package demo; public class LogT { public static int v() { return 1; } }",
            ),
            (
                "demo/mixin/LogMixin.java",
                "package demo.mixin; @org.spongepowered.asm.mixin.Mixin(demo.LogT.class) public abstract class LogMixin {}",
            ),
            (
            "demo/LogLibs.java",
            r#"package demo;
import com.mojang.brigadier.Message;
import com.mojang.brigadier.exceptions.CommandSyntaxException;
import org.apache.commons.lang3.exception.ContextedRuntimeException;
import org.spongepowered.asm.logging.ILogger;
import org.spongepowered.asm.logging.Level;
import org.spongepowered.asm.service.MixinService;
public class LogLibs {
    static void out(String s) { throw new AssertionError("OBSERVED " + s); }
    static ILogger log() { return MixinService.getService().getLogger("mixinsquared"); }
    static String c(Runnable r) {
        try { r.run(); return "OK"; } catch (Throwable t) { return "ERR:" + t.getClass().getSimpleName(); }
    }
    public static void brigadier() {
        int[] n = {0};
        Message m = () -> { n[0]++; return "brig-msg"; };
        var cse = new CommandSyntaxException(CommandSyntaxException.BUILT_IN_EXCEPTIONS.dispatcherUnknownCommand(), m);
        int ctor = n[0];
        log().info("cmd", cse);
        out("calls=" + (n[0] - ctor));
    }
    public static void brigadierWarn() {
        int[] n = {0};
        Message m = () -> { if (++n[0] > 1) throw new IllegalStateException("from-msg"); return "ok"; };
        var cse = new CommandSyntaxException(CommandSyntaxException.BUILT_IN_EXCEPTIONS.dispatcherUnknownCommand(), m);
        out("warn=" + c(() -> log().warn("cmd", cse)));
    }
    public static void brigadierCause() {
        int[] n = {0};
        Message m = () -> { n[0]++; return "brig-msg"; };
        var cse = new CommandSyntaxException(CommandSyntaxException.BUILT_IN_EXCEPTIONS.dispatcherUnknownCommand(), m);
        int ctor = n[0];
        log().warn("wrapped", new RuntimeException("w", cse));
        out("calls=" + (n[0] - ctor));
    }
    public static void brigadierSuppressed() {
        Message m = () -> "brig-msg";
        var outer = new RuntimeException("outer");
        outer.addSuppressed(new CommandSyntaxException(CommandSyntaxException.BUILT_IN_EXCEPTIONS.dispatcherUnknownCommand(), m));
        log().error("suppressed", outer);
        out("logged");
    }
    public static void lang3() {
        int[] n = {0};
        Object val = new Object() { @Override public String toString() { n[0]++; return "v"; } };
        var cre = new ContextedRuntimeException("ctx").addContextValue("k", val);
        log().warn("lang3", cre);
        out("calls=" + n[0]);
    }
    // Re-review 2 B1: a boot-loaded throwable that keeps a mod's object. java.management's
    // renders the mod's ValueExp on every toString; its package is refused, so is its constructor.
    public static final class JmxExp implements javax.management.ValueExp {
        static int calls;
        public javax.management.ValueExp apply(javax.management.ObjectName name) { return null; }
        @SuppressWarnings("deprecation") public void setMBeanServer(javax.management.MBeanServer s) {}
        @Override public String toString() { calls++; return "VE"; }
    }
    public static void jmx() {
        var bbe = new javax.management.BadBinaryOpValueExpException(new JmxExp());
        log().warn("x", bbe);
        out("calls=" + JmxExp.calls);
    }
    // java.base, and constructed freely, but it keeps the mod's Callback: not trusted, counted.
    public static final class Cb implements javax.security.auth.callback.Callback {
        static int calls;
        @Override public String toString() { calls++; return "cb"; }
    }
    public static void callback() {
        log().warn("x", new javax.security.auth.callback.UnsupportedCallbackException(new Cb(), "cb"));
        out("calls=" + Cb.calls);
    }
    // Boot-loaded but outside java.base (java.xml): not trusted, counted.
    public static void xml() {
        log().warn("x", new javax.xml.transform.TransformerException("t"));
        out("logged");
    }
    // Trusted: the JDK's own exceptions and Mixin's, causes included.
    public static void trusted() {
        log().warn("jdk", new IllegalStateException("x", new java.io.IOException("y")));
        log().catching(Level.WARN, new org.spongepowered.asm.mixin.throwables.MixinException("mixin"));
        out("logged");
    }
}"#,
            ),
        ],
        &extra,
    );
    let stages = [
        "brigadier",
        "brigadierWarn",
        "brigadierCause",
        "brigadierSuppressed",
        "lang3",
        "jmx",
        "callback",
        "xml",
        "trusted",
    ];
    let entrypoints: serde_json::Map<String, Value> = stages
        .iter()
        .map(|s| (s.to_string(), json!([format!("demo.LogLibs::{s}")])))
        .collect();
    // One empty mixin, so Mixin boots with Decaf's service (with no config at all, Mixin's
    // service is never set, a separate gap).
    let jar = rt.jar(
        "loglibs.jar",
        json!({"schemaVersion":1,"id":"loglibs","version":"1","entrypoints":entrypoints,
            "mixins":["loglibs.mixins.json"]}),
        &[
            "demo/LogLibs",
            "demo/LogLibs$1",
            "demo/LogLibs$JmxExp",
            "demo/LogLibs$Cb",
            "demo/LogT",
            "demo/mixin/LogMixin",
        ],
        vec![(
            "loglibs.mixins.json",
            br#"{"required":true,"package":"demo.mixin","mixins":["LogMixin"]}"#.to_vec(),
        )],
    );
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let logged = |desc: &str| {
        json!([[
            format!("org/spongepowered/asm/logging/ILogger#log({desc})V"),
            1
        ]])
    };
    let with_throwable =
        "Lorg/spongepowered/asm/logging/Level;Ljava/lang/String;Ljava/lang/Throwable;";
    for (stage, seen) in [
        ("brigadier", "calls=0"),
        ("brigadierWarn", "warn=OK"),
        ("brigadierCause", "calls=0"),
        ("brigadierSuppressed", "logged"),
        ("lang3", "calls=0"),
        ("callback", "calls=0"),
        ("xml", "logged"),
    ] {
        let report = rt.launch_with(&cwd, &[&jar], stage, &extra, "");
        assert_eq!(observed(&report), seen, "{stage}: {report}");
        assert_eq!(
            report["unknown_host_calls"],
            logged(with_throwable),
            "{stage}: {report}"
        );
    }
    let report = rt.launch_with(&cwd, &[&jar], "trusted", &extra, "");
    assert_eq!(observed(&report), "logged", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    // Re-review 2 B1: the constructor is refused (javax.management, Policy) before the JDK
    // throwable shortcut can pass it; the mod's toString never runs.
    let report = rt.launch_with(&cwd, &[&jar], "jmx", &extra, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    assert!(
        report["failed"].to_string().contains(
            "javax/management/BadBinaryOpValueExpException#<init>(Ljavax/management/ValueExp;)V"
        ),
        "{report}"
    );
    assert_eq!(observed(&report), "", "{report}");
}

/// Review r19 re-review 2 B2/B3: every class identity check reads the element class. An array
/// of a class shares its loader, module and resources (`Class#getClassLoader` and the rest
/// delegate), and `Class.forName` or a loader resolves an array name by loading its element.
/// So `MixinServiceKnot[].class` is the service's class to the boundary, and
/// `[Ldecaf.rt.Bridge;` is a Decaf name, by every route a mod can name a class:
/// - the service's class provider;
/// - `Class.forName`;
/// - `ClassLoader#loadClass`, its own loader's or the parent's;
/// - `Lookup#findClass`;
/// - `MethodType.fromMethodDescriptorString`;
/// - `ClassDesc#resolveConstantDesc`;
/// - the mod's own bytecode: a class constant, a cast or `instanceof`, an array type
///   (`IdentRef`, compiled against a stub `decaf.rt.Bridge` the jar never holds), refused
///   when the class is defined.
///
/// A Decaf name is refused (Knot has no such class) and the service array's loader and
/// resources are counted. JDK and mod names, arrays included, run as written.
#[test]
fn class_identity_checks_read_the_element_class() {
    let work = work("identity");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let stub = FILES_SOURCES
        .iter()
        .find(|(path, _)| path.ends_with("knot/MixinServiceKnot.java"))
        .unwrap();
    rt.compile(&[
        *stub,
        // Compile-time only, like the service stub: the jar never holds it.
        ("decaf/rt/Bridge.java", "package decaf.rt; public class Bridge {}"),
        (
            "demo/IdentRef.java",
            "package demo; public class IdentRef { public static void run() { throw new AssertionError(\"OBSERVED found=\" + decaf.rt.Bridge.class); } }",
        ),
        (
            "demo/IdentArr.java",
            "package demo; public class IdentArr { public static void run() { Object o = new Object(); throw new AssertionError(\"OBSERVED arr=\" + (o instanceof decaf.rt.Bridge[][])); } }",
        ),
        (
            "demo/FieldHolder.java",
            "package demo; public class FieldHolder { public decaf.rt.Bridge[] value; }",
        ),
        (
            "demo/ParamHolder.java",
            "package demo; public class ParamHolder { public void accept(int i, decaf.rt.Bridge[][] values) {} }",
        ),
        (
            "demo/ReturnHolder.java",
            "package demo; public class ReturnHolder { public decaf.rt.Bridge get() { return null; } }",
        ),
        (
            "demo/LocalHolder.java",
            r#"package demo;
public class LocalHolder {
    public IdT[] value;
    public IdT get(IdT[][] values) { return null; }
    public String text() { return "[Ldecaf/rt/Bridge;"; }
}"#,
        ),
        (
            "demo/IdT.java",
            "package demo; public class IdT { public static int v() { return 1; } }",
        ),
        (
            "demo/mixin/IdMixin.java",
            "package demo.mixin; @org.spongepowered.asm.mixin.Mixin(demo.IdT.class) public abstract class IdMixin {}",
        ),
        (
            "demo/Ident.java",
            r#"package demo;
import java.lang.constant.ClassDesc;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import net.fabricmc.loader.impl.launch.knot.MixinServiceKnot;
import org.spongepowered.asm.service.MixinService;
public class Ident {
    static void out(String s) { throw new AssertionError("OBSERVED " + s); }
    static Class<?> service() { return MixinService.getService().getClass(); }
    static final String SSP = "com.google.common.base.StandardSystemProperty";
    public static void propertyEnum() throws Exception {
        out("found=" + MixinService.getService().getClassProvider().findClass(SSP));
    }
    public static void propertyArray() throws Exception {
        out("found=" + MixinService.getService().getClassProvider().findClass("[L" + SSP + ";", false));
    }
    // B2: the service class's arrays, by each spelling.
    public static void arrayType() { out("loader=" + (service().arrayType().getClassLoader() != null)); }
    public static void arrayConstant() { out("loader=" + (MixinServiceKnot[].class.getClassLoader() != null)); }
    public static void arrayInstance() {
        out("loader=" + (java.lang.reflect.Array.newInstance(service(), 0).getClass().getClassLoader() != null));
    }
    public static void arrayDeep() { out("loader=" + (service().arrayType().arrayType().getClassLoader() != null)); }
    public static void arrayResource() {
        java.io.InputStream in = service().arrayType().getResourceAsStream("MixinServiceKnot.class");
        out("resource");
    }
    // What the array's class shows that Fabric's would too still passes.
    public static void arrayName() {
        Class<?> a = service().arrayType();
        out("name=" + a.getName().replace(';', '|') + ",component=" + (a.componentType() == service()));
    }
    // B3: a Decaf name, by each route and spelling.
    public static void provider() throws Exception {
        out("found=" + MixinService.getService().getClassProvider().findClass("[Ldecaf.rt.Bridge;", false));
    }
    public static void providerDeep() throws Exception {
        out("found=" + MixinService.getService().getClassProvider().findClass("[[Ldecaf.rt.mixin.impl.Log;", false));
    }
    public static void forName() throws Exception { out("found=" + Class.forName("[Ldecaf.rt.Bridge;")); }
    public static void forNamePlain() throws Exception { out("found=" + Class.forName("decaf.rt.Bridge")); }
    public static void loadOwn() throws Exception { out("found=" + Ident.class.getClassLoader().loadClass("decaf.rt.Bridge")); }
    public static void loadParent() throws Exception {
        out("found=" + MixinService.class.getClassLoader().loadClass("decaf.rt.Bridge"));
    }
    // A mod's own loader subclass asks the app loader, where Decaf's runtime is.
    static final class Own extends ClassLoader {
        Own() { super(Ident.class.getClassLoader()); }
        Class<?> system(String name) throws ClassNotFoundException { return findSystemClass(name); }
    }
    public static void systemClass() throws Exception { out("found=" + new Own().system("decaf.rt.Bridge")); }
    public static void lookup() throws Exception { out("found=" + MethodHandles.lookup().findClass("decaf.rt.Bridge")); }
    public static void methodType() {
        out("type=" + MethodType.fromMethodDescriptorString("([Ldecaf/rt/Bridge;)V", Ident.class.getClassLoader()));
    }
    public static void classDesc() throws Exception {
        out("found=" + ClassDesc.of("decaf.rt.Bridge").arrayType().resolveConstantDesc(MethodHandles.lookup()));
    }
    // Only the holder names Bridge. No class literal, cast, field access or method call on it.
    public static void fieldType() throws Exception {
        out("field=" + FieldHolder.class.getDeclaredField("value").getType().getName());
    }
    public static void parameterType() {
        out("param=" + ParamHolder.class.getDeclaredMethods()[0].getParameterTypes()[1].getName());
    }
    public static void returnType() throws Exception {
        out("return=" + ReturnHolder.class.getDeclaredMethod("get").getReturnType().getName());
    }
    public static void localTypes() throws Exception {
        var method = LocalHolder.class.getDeclaredMethod("get", IdT[][].class);
        out("field=" + (LocalHolder.class.getDeclaredField("value").getType() == IdT[].class)
                + ",method=" + (method.getReturnType() == IdT.class && method.getParameterTypes()[0] == IdT[][].class)
                + ",literal=" + new LocalHolder().text().replace(';', '|'));
    }
    // Controls: JDK and mod names, arrays included, by the same routes.
    public static void controls() throws Exception {
        ClassLoader own = Ident.class.getClassLoader();
        out("forName=" + (Class.forName("[Ljava.lang.String;") == String[].class)
                + ",own=" + (Class.forName("[Ldemo.Ident;") == Ident[].class)
                + ",load=" + (own.loadClass("demo.Ident") == Ident.class)
                + ",lookup=" + (MethodHandles.lookup().findClass("demo.Ident") == Ident.class)
                + ",type=" + MethodType.fromMethodDescriptorString("([Ldemo/Ident;)V", own).parameterType(0).getSimpleName()
                + ",desc=" + (ClassDesc.of("demo.Ident").resolveConstantDesc(MethodHandles.lookup()) == Ident.class)
                + ",jdk=" + (String[].class.getClassLoader() == null));
    }
}"#,
        ),
    ]);
    let stages = [
        "propertyEnum",
        "propertyArray",
        "arrayType",
        "arrayConstant",
        "arrayInstance",
        "arrayDeep",
        "arrayResource",
        "arrayName",
        "provider",
        "fieldType",
        "parameterType",
        "returnType",
        "localTypes",
        "providerDeep",
        "forName",
        "forNamePlain",
        "loadOwn",
        "loadParent",
        "systemClass",
        "lookup",
        "methodType",
        "classDesc",
        "controls",
    ];
    let entrypoints: serde_json::Map<String, Value> = stages
        .iter()
        .map(|s| (s.to_string(), json!([format!("demo.Ident::{s}")])))
        .chain([
            ("staticRef".to_string(), json!(["demo.IdentRef::run"])),
            ("staticArray".to_string(), json!(["demo.IdentArr::run"])),
        ])
        .collect();
    let jar = rt.jar(
        "identity.jar",
        json!({"schemaVersion":1,"id":"identity","version":"1","entrypoints":entrypoints,
            "mixins":["identity.mixins.json"]}),
        &[
            "demo/Ident",
            "demo/Ident$Own",
            "demo/IdentRef",
            "demo/FieldHolder",
            "demo/ParamHolder",
            "demo/ReturnHolder",
            "demo/LocalHolder",
            "demo/IdentArr",
            "demo/IdT",
            "demo/mixin/IdMixin",
        ],
        vec![(
            "identity.mixins.json",
            br#"{"required":true,"package":"demo.mixin","mixins":["IdMixin"]}"#.to_vec(),
        )],
    );
    let cwd = rt.work.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let extra: Vec<_> = parent_library_jars(&rt.libs)
        .into_iter()
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("guava-")
        })
        .collect();
    assert_eq!(extra.len(), 1);
    for (stage, args) in [
        ("propertyEnum", "Ljava/lang/String;"),
        ("propertyArray", "Ljava/lang/String;Z"),
    ] {
        let report = rt.launch_with(&cwd, &[&jar], stage, &extra, "");
        let key = format!(
            "org/spongepowered/asm/service/IClassProvider#findClass({args})Ljava/lang/Class;"
        );
        assert_eq!(
            report["unknown_host_calls"],
            json!([[key, 1]]),
            "{stage}: {report}"
        );
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
    // B2: the service array's loader is Decaf's: counted, and refused at its use (a
    // `ClassLoader` placeholder), whichever way the array was made.
    let loader = "java/lang/Class#getClassLoader()Ljava/lang/ClassLoader;";
    for stage in ["arrayType", "arrayConstant", "arrayInstance", "arrayDeep"] {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(
            report["unknown_host_calls"],
            json!([[loader, 1]]),
            "{stage}: {report}"
        );
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
    let report = rt.launch(&[&jar], "arrayResource", true, "");
    assert_eq!(observed(&report), "resource", "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        json!([[
            "java/lang/Class#getResourceAsStream(Ljava/lang/String;)Ljava/io/InputStream;",
            1
        ]]),
        "{report}"
    );
    let report = rt.launch(&[&jar], "arrayName", true, "");
    assert_eq!(
        observed(&report),
        "name=[Lnet.fabricmc.loader.impl.launch.knot.MixinServiceKnot|,component=true",
        "{report}"
    );
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    // B3: refused, by name, before any class is handed back.
    for (stage, refusal) in [
        ("provider", "Mixin service findClass [Ldecaf.rt.Bridge;"),
        (
            "providerDeep",
            "Mixin service findClass [[Ldecaf.rt.mixin.impl.Log;",
        ),
        (
            "forName",
            "java/lang/Class#forName(Ljava/lang/String;)Ljava/lang/Class; [Ldecaf.rt.Bridge;",
        ),
        (
            "forNamePlain",
            "java/lang/Class#forName(Ljava/lang/String;)Ljava/lang/Class; decaf.rt.Bridge",
        ),
        (
            "loadOwn",
            "java/lang/ClassLoader#loadClass(Ljava/lang/String;)Ljava/lang/Class; decaf.rt.Bridge",
        ),
        (
            "loadParent",
            "java/lang/ClassLoader#loadClass(Ljava/lang/String;)Ljava/lang/Class; decaf.rt.Bridge",
        ),
        (
            "systemClass",
            "java/lang/ClassLoader#findSystemClass(Ljava/lang/String;)Ljava/lang/Class; decaf.rt.Bridge",
        ),
        (
            "lookup",
            "java/lang/invoke/MethodHandles$Lookup#findClass(Ljava/lang/String;)Ljava/lang/Class; decaf.rt.Bridge",
        ),
        (
            "methodType",
            "java/lang/invoke/MethodType#fromMethodDescriptorString(Ljava/lang/String;Ljava/lang/ClassLoader;)Ljava/lang/invoke/MethodType; ([Ldecaf/rt/Bridge;)V",
        ),
        (
            "classDesc",
            "java/lang/constant/ClassDesc#resolveConstantDesc(Ljava/lang/invoke/MethodHandles$Lookup;)Ljava/lang/Class; [Ldecaf/rt/Bridge;",
        ),
    ] {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert!(
            report["failed"].to_string().contains(refusal),
            "{stage}: want {refusal:?} in {report}"
        );
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
    // The mod's own bytecode naming a Decaf class: its class is refused as it is defined.
    for (stage, refusal) in [
        (
            "fieldType",
            "demo/FieldHolder references Decaf's runtime class [Ldecaf/rt/Bridge;",
        ),
        (
            "parameterType",
            "demo/ParamHolder references Decaf's runtime class (I[[Ldecaf/rt/Bridge;)V",
        ),
        (
            "returnType",
            "demo/ReturnHolder references Decaf's runtime class ()Ldecaf/rt/Bridge;",
        ),
        (
            "staticRef",
            "demo/IdentRef references Decaf's runtime class decaf/rt/Bridge",
        ),
        (
            "staticArray",
            "demo/IdentArr references Decaf's runtime class [[Ldecaf/rt/Bridge;",
        ),
    ] {
        let report = rt.launch(&[&jar], stage, true, "");
        assert_eq!(report["verdict"], "refused", "{stage}: {report}");
        assert!(
            report["failed"].to_string().contains(refusal),
            "{stage}: want {refusal:?} in {report}"
        );
        assert_eq!(observed(&report), "", "{stage}: {report}");
    }
    let report = rt.launch(&[&jar], "localTypes", true, "");
    assert_eq!(
        observed(&report),
        "field=true,method=true,literal=[Ldecaf/rt/Bridge|",
        "{report}"
    );
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    assert_eq!(report["bridge_refusals"], json!([]), "{report}");
    let report = rt.launch(&[&jar], "controls", true, "");
    assert_eq!(
        observed(&report),
        "forName=true,own=true,load=true,lookup=true,type=Ident[],desc=true,jdk=true",
        "{report}"
    );
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
    assert_eq!(report["bridge_refusals"], json!([]), "{report}");
}

/// Realpack-r20: Decaf's Mixin service has Fabric's name, so the parent class path's first
/// `net.fabricmc.loader.impl.launch.knot.MixinServiceKnot` is the one Mixin loads. The parity
/// shim jar carries a stub of that name; ahead of Decaf's runtime it would be handed to Mixin
/// (whose counted `isValid` makes the service "invalid"). The launch fails by name instead, and
/// with the runtime first the same jar weaves clean.
#[test]
fn mixin_service_shadowed_on_the_class_path_fails_by_name() {
    let work = work("service-shadow");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let shadow = work.0.join("shadow");
    fs::create_dir_all(&shadow).unwrap();
    let stub = write(
        &work
            .0
            .join("shadow-src/net/fabricmc/loader/impl/launch/knot/MixinServiceKnot.java"),
        "package net.fabricmc.loader.impl.launch.knot; public class MixinServiceKnot {}",
    );
    javac(&[], &[stub], &shadow);
    rt.compile(&[
        (
            "demo/ShadowMain.java",
            "package demo; public class ShadowMain { public static void run() { ShadowT.v(); } }",
        ),
        (
            "demo/ShadowT.java",
            "package demo; public class ShadowT { public static int v() { return 1; } }",
        ),
        (
            "demo/mixin/ShadowMixin.java",
            "package demo.mixin; @org.spongepowered.asm.mixin.Mixin(demo.ShadowT.class) public abstract class ShadowMixin {}",
        ),
    ]);
    let jar = rt.jar(
        "shadow.jar",
        json!({"schemaVersion":1,"id":"shadow","version":"1","mixins":["shadow.mixins.json"],
               "entrypoints":{"main":["demo.ShadowMain::run"]}}),
        &["demo/ShadowMain", "demo/ShadowT", "demo/mixin/ShadowMixin"],
        vec![(
            "shadow.mixins.json",
            br#"{"required":true,"package":"demo.mixin","mixins":["ShadowMixin"]}"#.to_vec(),
        )],
    );
    let named = "not Decaf's runtime; put Decaf's runtime classes before every shim jar";

    let report = rt.launch(&[&jar], "main", true, "");
    assert_clean(&report);
    assert!(!report.to_string().contains(named), "{report}");

    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let mut parent = vec![shadow.as_path(), rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let report = rt.run(&cwd, &[&jar], "main", &parent, "");
    assert_ne!(report["verdict"], "ran-clean", "{report}");
    assert!(
        report.to_string().contains(named),
        "a shadowed service must fail by name: {report}"
    );
}

/// N1 (calls-r2 re-review, probe A1): when `configs.excluded == 0` because every listed mixin
/// targets a mod class, a plugin's `getMixins()` companion targeting a game class is still
/// applied by H5a. Pairing that jar with a non-builtin `IExtension` must record the B1 count
/// rather than reporting `ran-clean`.
///
/// Unlike a listed mixin (which `Configs` leaves to H5a by its target's name alone), a plugin
/// companion's targets are resolved by real Mixin through `Service#getClassNode`: a target it
/// cannot find is dropped (`@Mixin target ... was not found`) before `readSelection` sees it,
/// exactly as Fabric's Mixin drops a client-only class such as `net.minecraft.client.KeyMapping`
/// on a dedicated server. So the companion targets a server class, and the launch puts a
/// stand-in for it on the parent class path, where the server shims serve the real one.
#[test]
fn non_builtin_mixin_extension_with_plugin_companion_game_mixin_is_counted() {
    let work = work("mixin-ext-companion");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "ra/Ext.java",
            r#"package ra;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.transformer.ext.IExtension;
import org.spongepowered.asm.mixin.transformer.ext.ITargetClassContext;
public class Ext implements IExtension {
    @Override public boolean checkActive(MixinEnvironment env) { return true; }
    @Override public void preApply(ITargetClassContext context) {}
    @Override public void postApply(ITargetClassContext context) {}
    @Override public void export(MixinEnvironment env, String name, boolean force, ClassNode classNode) {}
}"#,
        ),
        (
            "ra/Main.java",
            r#"package ra;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.transformer.IMixinTransformer;
import org.spongepowered.asm.mixin.transformer.ext.Extensions;
public class Main {
    public static void run() {
        Extensions ext = (Extensions) ((IMixinTransformer) MixinEnvironment.getDefaultEnvironment()
                .getActiveTransformer()).getExtensions();
        ext.add(new Ext());
    }
}"#,
        ),
        (
            "rb/Dummy.java",
            "package rb; public class Dummy { public static int v() { return 1; } }",
        ),
        (
            "rb/mixin/DummyMixin.java",
            "package rb.mixin; @org.spongepowered.asm.mixin.Mixin(rb.Dummy.class) public class DummyMixin {}",
        ),
        (
            "rb/mixin/GameCompanion.java",
            "package rb.mixin; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.server.MinecraftServer\") public class GameCompanion {}",
        ),
        (
            // The game class the companion targets: on the parent class path only (below).
            "net/minecraft/server/MinecraftServer.java",
            "package net.minecraft.server; public class MinecraftServer {}",
        ),
        (
            "rb/Plugin.java",
            r#"package rb;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
public class Plugin implements IMixinConfigPlugin {
    @Override public void onLoad(String mixinPackage) {}
    @Override public String getRefMapperConfig() { return null; }
    @Override public boolean shouldApplyMixin(String t, String m) { return true; }
    @Override public void acceptTargets(Set<String> my, Set<String> other) {}
    @Override public List<String> getMixins() { return List.of("GameCompanion"); }
    @Override public void preApply(String t, ClassNode tc, String m, IMixinInfo i) {}
    @Override public void postApply(String t, ClassNode tc, String m, IMixinInfo i) {}
}"#,
        ),
        (
            "rb/Main.java",
            "package rb; public class Main { public static void run() { Dummy.v(); } }",
        ),
    ]);

    let ext_jar = rt.jar(
        "ra.jar",
        json!({"schemaVersion":1,"id":"ra","version":"1","entrypoints":{"main":["ra.Main::run"]}}),
        &["ra/Main", "ra/Ext"],
        vec![],
    );
    let comp_jar = rt.jar(
        "rb.jar",
        json!({"schemaVersion":1,"id":"rb","version":"1","mixins":["rb.mixins.json"],
               "entrypoints":{"main":["rb.Main::run"]}}),
        &[
            "rb/Main",
            "rb/Dummy",
            "rb/Plugin",
            "rb/mixin/DummyMixin",
            "rb/mixin/GameCompanion",
        ],
        vec![(
            "rb.mixins.json",
            br#"{"package":"rb.mixin","plugin":"rb.Plugin","mixins":["DummyMixin"]}"#.to_vec(),
        )],
    );

    // The game jar the real launch serves from the parent class path (the server shims):
    // just the stand-in class, outside every mod jar.
    let game = work.0.join("game");
    let standin = "net/minecraft/server/MinecraftServer.class";
    fs::create_dir_all(game.join("net/minecraft/server")).unwrap();
    fs::copy(rt.fixture.join(standin), game.join(standin)).unwrap();
    let extra = [game];
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();

    let expected_key = "org/spongepowered/asm/mixin/transformer/ext/Extensions#preApply(Mixin extension may cancel or adjust mixins H5a applies)V";
    let has_b1 = |report: &serde_json::Value| {
        report["unknown_host_calls"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r[0] == expected_key && r[1] == 1))
    };
    // Mixin must have resolved the companion's game target: a dropped target leaves nothing
    // for the gate to see, and the probe below would pass or fail for the wrong reason.
    let target_found =
        |report: &serde_json::Value| !report["mixin"]["log"].to_string().contains("was not found");

    // Control: companion jar alone (no non-builtin extension) has no B1 count.
    let alone = rt.launch_with(&cwd, &[&comp_jar], "main", &extra, "");
    assert!(target_found(&alone), "{alone}");
    assert!(
        !has_b1(&alone),
        "unexpected B1 count without non-builtin extension: {alone}"
    );

    // Probe A1: non-builtin extension + companion game-target mixin (left_to_h5a == 0):
    // must record the B1 count and never report ran-clean.
    let paired = rt.launch_with(&cwd, &[&ext_jar, &comp_jar], "main", &extra, "");
    assert!(target_found(&paired), "{paired}");
    assert_eq!(paired["mixin"]["left_to_h5a"], 0, "{paired}");
    assert_ne!(paired["verdict"], "ran-clean", "{paired}");
    assert_eq!(paired["verdict"], "ran-hollow", "{paired}");
    assert!(
        has_b1(&paired),
        "expected B1 H5a extension count {expected_key} for plugin companion game mixin in {paired}"
    );
}

/// Prime the same shape and injection caches that a later caller consults, without
/// executing the call before its target has been woven. Read and Prime are distinct
/// classes so a stale in-memory plan is distinguishable from an already defined caller.
fn tweaker_weave_fixture(rt: &Runtime, parent: bool) -> PathBuf {
    fs::write(&rt.facts, "C 1 game/Item java/lang/Object\n").unwrap();
    javac(
        &[],
        &[write(
            &rt.work.join("game/Item.java"),
            "package game; public class Item {}",
        )],
        &rt.classes,
    );
    let (target, mixin, check) = if parent {
        (
            "demo.Extra",
            "public interface Change extends demo.Parent {}",
            "Object x = new game.Item(); boolean seen = x instanceof Parent;",
        )
    } else {
        (
            "demo.Child",
            "public class Change extends game.Item { public int extra() { return 42; } }",
            "if (new Child().extra() != 42) throw new AssertionError(\"lost woven method\");",
        )
    };
    let reader = |name: &str| {
        format!(
            "package demo; public class {name} {{ public static void touch() {{}} public static void run() {{ {check} }} }}"
        )
    };
    // Compile the readers against the widened API. Only the bare Child goes into the jar.
    rt.compile_with(&[
        ("demo/Extra.java", "package demo; public interface Extra { default int extra() { return 7; } }"),
        ("demo/Parent.java", "package demo; public interface Parent {}"),
        ("demo/Child.java", "package demo; public class Child extends game.Item { public int extra() { return 7; } }"),
        ("demo/Prime.java", &reader("Prime")),
        ("demo/Read.java", &reader("Read")),
    ], std::slice::from_ref(&rt.classes));
    rt.compile_with(&[
        ("demo/Child.java", if parent {
            "package demo; public class Child extends game.Item implements Extra { public static void touch() {} }"
        } else {
            "package demo; public class Child extends game.Item { public static void touch() {} }"
        }),
        ("patch/Change.java", &format!("package patch; @org.spongepowered.asm.mixin.Mixin({target}.class) {mixin}")),
    ], std::slice::from_ref(&rt.classes));
    rt.jar("tweaker.jar", json!({
        "schemaVersion":1, "id":"woven", "version":"1", "mixins":["change.json"],
        "accessWidener":"mod.classtweaker",
        "entrypoints":{
            "first":["demo.Child::touch","demo.Read::run"],
            "primed":["demo.Prime::touch","demo.Child::touch","demo.Read::run"],
            "reuse":["demo.Child::touch","demo.Prime::run"]
        }
    }), &["demo/Child", "demo/Extra", "demo/Parent", "demo/Prime", "demo/Read", "patch/Change"],
    vec![
        ("change.json", br#"{"required":true,"package":"patch","compatibilityLevel":"JAVA_21","mixins":["Change"]}"#.to_vec()),
        ("mod.classtweaker", b"classTweaker v2 official\ninject-interface game/Item demo/Extra\n".to_vec()),
    ])
}

fn check_tweaker_weave(name: &str, parent: bool) {
    let work = work(name);
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let jar = tweaker_weave_fixture(&rt, parent);
    let cached = format!("-Ddecaf.rewrite.cache={}", rt.work.join("cache").display());
    let off = "-Ddecaf.rewrite.cache=off";
    let mut wrong = vec![];
    for (stage, opts) in [
        ("first", off),
        ("primed", off),
        ("primed", cached.as_str()),
        ("reuse", cached.as_str()),
    ] {
        let report = rt.launch(&[&jar], stage, true, opts);
        assert_eq!(report["booted"], true, "{report}");
        assert_eq!(report["mixin"]["woven_classes"], 1, "{report}");
        assert_eq!(report["mixin"]["failed_transformations"], 0, "{report}");
        let failed = &report["failed"];
        let refusals = &report["bridge_refusals"];
        let ok = if parent {
            let reason = "class tweaker inject-interface demo/Parent on game/Item";
            failed.as_array().unwrap().len() == 1
                && failed[0].as_str().unwrap().contains(reason)
                && refusals.as_array().unwrap().len() == 1
                && refusals[0].as_str().unwrap().contains(reason)
        } else {
            failed == &json!([]) && refusals == &json!([]) && report["verdict"] == "ran-clean"
        };
        if !ok || report["unknown_host_call_count"] != 0 {
            wrong.push(format!(
                "{stage} {opts}: failed {failed}, refused {refusals}, calls {}",
                report["unknown_host_calls"]
            ));
        }
    }
    assert!(!cache_files(&rt.work.join("cache")).is_empty());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn tweaker_weave_replaces_inherited_default_with_subclass_method() {
    check_tweaker_weave("tweak-method", false);
}

#[test]
fn tweaker_weave_adds_parent_to_injection_index() {
    check_tweaker_weave("tweak-parent", true);
}

/// A parent enum cannot be retrofitted with ServerCore's duck. Axiom observes
/// a subclass of its actual mixin target. Exercise both with a real child loader.
#[test]
fn filtered_game_interfaces_refuse_observations() {
    let work = work("game-interface");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let parent = [
        ("MobCategory", "enum MobCategory { MONSTER }"),
        (
            "MinecraftServer",
            "class MinecraftServer implements Runnable { public void run() {} }",
        ),
        (
            "ServerLevel",
            "class ServerLevel implements decaf.rt.UnknownClassCarrier {}",
        ),
        (
            "IntegratedServer",
            "class IntegratedServer extends MinecraftServer {}",
        ),
    ];
    let files: Vec<_> = parent
        .iter()
        .map(|(name, source)| {
            write(
                &rt.work.join(format!("parent/{name}.java")),
                &format!("package net.minecraft; public {source}"),
            )
        })
        .collect();
    javac(&["-cp", rt.classes.to_str().unwrap()], &files, &rt.classes);
    rt.compile_with(&[
        ("demo/IMobCategory.java", "package demo; public interface IMobCategory { static IMobCategory of(Object value) { return (IMobCategory)value; } }"),
        ("demo/Parent.java","package demo; public interface Parent {}"),
        ("demo/MinecraftServerExt.java","package demo; public interface MinecraftServerExt extends Parent { default int bar() { return 42; } }"),
        ("demo/ServerLevelExt.java","package demo; public interface ServerLevelExt {}"),
        ("patch/Level.java","package patch; @org.spongepowered.asm.mixin.Mixin(net.minecraft.ServerLevel.class) public class Level implements demo.ServerLevelExt {}"),
        ("demo/Soft.java","package demo; public interface Soft {}"),
        ("patch/Mob.java","package patch; @org.spongepowered.asm.mixin.Mixin(net.minecraft.MobCategory.class) public class Mob implements demo.IMobCategory {}"),
        ("patch/Server.java",r#"package patch; import org.spongepowered.asm.mixin.*;
@Mixin(net.minecraft.MinecraftServer.class)
@Implements(@Interface(iface=demo.Soft.class, prefix="soft$"))
public class Server implements demo.MinecraftServerExt, Runnable { public void run() {} }"#),
        ("patch/Access.java",r#"package patch; @org.spongepowered.asm.mixin.Mixin(net.minecraft.MinecraftServer.class)
public interface Access { @org.spongepowered.asm.mixin.gen.Accessor("port") int getPort(); }"#),
        ("demo/Check.java",r#"package demo;
import net.minecraft.*;
import java.lang.invoke.*;
public class Check {
    static Object server = new IntegratedServer();
    static Class<?> ext = MinecraftServerExt.class;
    static Class<?> base = MinecraftServer.class;
    public static void mob() { try { IMobCategory.of(MobCategory.MONSTER); } catch (ClassCastException wrong) {} }
    public static void cast() { MinecraftServerExt x = (MinecraftServerExt) server; }
    public static void test() { boolean x = server instanceof MinecraftServerExt; }
    public static void inherited() { boolean x = server instanceof Parent; }
    public static void soft() { boolean x = server instanceof Soft; }
    public static void access() { boolean x = server instanceof patch.Access; }
    public static void instance() { ext.isInstance(server); }
    public static void assign() { ext.isAssignableFrom(IntegratedServer.class); }
    public static void subclass() { base.asSubclass(ext); }
    public static void interfaces() { base.getInterfaces(); }
    public static void generic() { base.getGenericInterfaces(); }
    public static void annotated() { base.getAnnotatedInterfaces(); }
    public static void array() { boolean x = (Object)new IntegratedServer[0] instanceof MinecraftServerExt[]; }
    public static void pattern() { int x = switch(server) { case MinecraftServerExt e -> 1; default -> 0; }; }
    public static void reference() { java.util.function.Predicate<Object> p = ext::isInstance; p.test(server); }
    public static void reflect() throws Throwable {
        Class.class.getMethod("isInstance", Object.class).invoke(ext, server);
    }
    public static void virtual() throws Throwable {
        MethodHandles.lookup().findVirtual(Class.class, "isAssignableFrom",
            MethodType.methodType(boolean.class, Class.class)).invoke(ext, base);
    }
    public static void bound() throws Throwable {
        MethodHandles.lookup().bind(ext, "cast", MethodType.methodType(Object.class, Object.class)).invoke(server);
    }
    public static void unreflect() throws Throwable {
        MethodHandles.lookup().unreflect(Class.class.getMethod("getInterfaces")).invoke(base);
    }
    public static void carrier() { ServerLevelExt x = (ServerLevelExt)(Object)new ServerLevel(); }
    public static void genericHandle() throws Throwable { MethodHandles.identity(ext).invokeWithArguments(server); }
    public static void binding() throws Throwable { MethodHandles.identity(ext).bindTo(server); }
    public static void implicit() throws Throwable { MethodHandles.identity(ext).invoke(server); }
    public static void adapter() throws Throwable {
        Object x = MethodHandles.identity(ext).asType(MethodType.methodType(Object.class, Object.class)).invokeExact(server);
    }
    public static void narrowed() throws Throwable {
        MinecraftServerExt e = (MinecraftServerExt)MethodHandles.identity(Object.class).invoke(server);
    }
    public static void accept(MinecraftServerExt e) {}
    public static void parameter() throws Throwable {
        Check.class.getMethod("accept", ext).invoke(null, server);
    }
    public static void reflectedArray() { java.lang.reflect.Array.set(new MinecraftServerExt[1], 0, server); }
    public static void store() { Object[] a = new MinecraftServerExt[1]; a[0] = server; }
    public static void copy() { System.arraycopy(new Object[]{server}, 0, new MinecraftServerExt[1], 0, 1); }
    public static void listArray() { java.util.List.of(server).toArray(new MinecraftServerExt[0]); }
    public static void typedCopy() { java.util.Arrays.copyOf(new Object[]{server}, 1, MinecraftServerExt[].class); }
    public static void streamArray() { java.util.stream.Stream.of(server).toArray(MinecraftServerExt[]::new); }
    public static void fill() { java.util.Arrays.fill(new MinecraftServerExt[1], server); }
    public static void multi() { Object a = new MinecraftServerExt[1][2]; }
    public static void partial() { Object a = new MinecraftServerExt[1][]; }
    public static void literalArray() { Class<?> type = MinecraftServerExt[][].class; }
    public static void constructorArray() { MethodHandles.arrayConstructor(ext.arrayType()); }
    public static void dynamicArray() { java.lang.reflect.Array.newInstance(ext, 1); }
    public static void dimensions() { java.lang.reflect.Array.newInstance(ext, 1, 2); }
    public static void dynamicCopy() { java.util.Arrays.copyOf(new Object[]{server}, 1, ext.arrayType().asSubclass(Object[].class)); }
    public static void erasedReference() {
        java.util.function.Function<MinecraftServerExt, Integer> ref = MinecraftServerExt::bar;
        ((java.util.function.Function)ref).apply(server);
    }
    public static void erasedLambda() {
        java.util.function.Function<MinecraftServerExt, Integer> ref = x -> x.bar();
        ((java.util.function.Function)ref).apply(server);
    }
    public static void explicit() throws Throwable {
        MethodHandles.explicitCastArguments(MethodHandles.identity(ext), MethodType.genericMethodType(1)).invoke(server);
    }
    public static void spread() throws Throwable {
        MethodHandles.identity(ext).asSpreader(Object[].class, 1).invoke(new Object[]{server});
    }
    public static void collect() {
        MethodHandles.identity(Object[].class).asCollector(ext.arrayType(), 1);
    }
    public static void varargs() throws Throwable {
        MethodHandles.identity(ext.arrayType()).asVarargsCollector(ext.arrayType()).invokeWithArguments(server);
    }
    public static void acceptMany(MinecraftServerExt... values) {}
    public static void implicitVarargs() throws Throwable {
        MethodHandles.lookup().findStatic(Check.class, "acceptMany",
            MethodType.methodType(void.class, ext.arrayType())).invokeWithArguments(server);
    }
    public static void proxy() {
        MethodHandleProxies.asInterfaceInstance(ext, MethodHandles.identity(Object.class));
    }
    public static void caught() { try { ext.cast(server); } catch (Throwable swallowed) {} }
    public static void exact() {
        if (java.lang.reflect.Array.newInstance(String.class, 1).getClass() != String[].class
                || java.util.Arrays.copyOf(new Object[]{"a"}, 1, String[].class)[0] != "a"
                || MethodHandles.identity(String.class).asSpreader(Object[].class, 1).type().parameterCount() != 1)
            throw new AssertionError("unrelated component or adapter");
        Runnable[] inherited = new Runnable[1];
        java.util.function.Consumer<Runnable> run = Runnable::run;
        inherited[0] = (Runnable) server;
        run.accept(inherited[0]);
        if (ext.isInstance(null) || ext.cast(null) != null || ext.isInstance("text")
                || !(server instanceof MinecraftServer) || IntegratedServer.class.getInterfaces().length != 0
                || ext.isAssignableFrom(String.class)) throw new AssertionError();
    }
}"#),
    ],std::slice::from_ref(&rt.classes));
    let checks = [
        "mob",
        "cast",
        "test",
        "inherited",
        "soft",
        "access",
        "instance",
        "assign",
        "subclass",
        "interfaces",
        "generic",
        "annotated",
        "array",
        "pattern",
        "reference",
        "reflect",
        "virtual",
        "bound",
        "unreflect",
        "carrier",
        "genericHandle",
        "binding",
        "implicit",
        "adapter",
        "narrowed",
        "parameter",
        "reflectedArray",
        "store",
        "copy",
        "listArray",
        "typedCopy",
        "streamArray",
        "fill",
        "multi",
        "partial",
        "literalArray",
        "constructorArray",
        "dynamicArray",
        "dimensions",
        "dynamicCopy",
        "erasedReference",
        "erasedLambda",
        "explicit",
        "spread",
        "collect",
        "varargs",
        "implicitVarargs",
        "proxy",
        "caught",
    ];
    let entries: Vec<_> = checks
        .iter()
        .chain(["exact"].iter())
        .map(|s| format!("demo.Check::{s}"))
        .collect();
    let jar = rt.jar(
        "ducks.jar",
        json!({"schemaVersion":1,"id":"ducks","version":"1","mixins":["ducks.json"],
            "entrypoints":{"main":entries}}),
        &[
            "demo/IMobCategory",
            "demo/Parent",
            "demo/MinecraftServerExt",
            "demo/Soft",
            "demo/ServerLevelExt",
            "patch/Level",
            "demo/Check",
            "patch/Mob",
            "patch/Server",
            "patch/Access",
        ],
        vec![(
            "ducks.json",
            br#"{"package":"patch","mixins":["Mob","Server","Access","Level"],"client":["Ignored"]}"#
                .to_vec(),
        )],
    );
    let embedded = std::env::var_os("DECAF_GAME_INTERFACE_CHILD").is_some();
    let (failures, filtered) = if embedded {
        use decaf_hotspot::{
            embed,
            vm::{Vm, VmConfig},
        };
        let mut parent = vec![rt.classes.as_path()];
        parent.extend(rt.libs.iter().map(PathBuf::as_path));
        let vm = Vm::create(&VmConfig::from_env(&class_path(&parent)).unwrap()).unwrap();
        let mut att = vm.attach().unwrap();
        let mut env = unsafe { att.raw_env() };
        let launch = embed::FabricLaunch {
            jars: &[jar.to_str().unwrap().to_owned()],
            kind: "main",
            facts: rt.facts.to_str().unwrap(),
            resolver: &std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap(),
            game_version: Some("26.3"),
        };
        let selection = embed::select_fabric(&mut env, &launch).unwrap();
        att.detach().unwrap();
        let prepared = embed::prepare_fabric(&launch, selection).unwrap();
        let mut att = vm.attach().unwrap();
        let mut env = unsafe { att.raw_env() };
        let (start, mut session) = embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
        session.close(&mut env);
        att.detach().unwrap();
        let _ = unsafe { vm.destroy() };
        assert_eq!(start.ran, 1, "{:?}", start.failures);
        (start.failures, start.filtered_game_mixins)
    } else {
        let report = rt.launch(&[&jar], "main", true, "");
        assert_eq!(
            report["bridge_refusals"].as_array().unwrap().len(),
            checks.len(),
            "{report}"
        );
        (
            serde_json::from_value(report["failed"].clone()).unwrap(),
            report["mixin"]["filtered_game_mixins"].clone(),
        )
    };
    assert_eq!(failures.len(), checks.len(), "{failures:?}");
    for (check, failure) in checks.iter().zip(failures) {
        let expected = match *check {
            "carrier" => "mod=ducks mixin=patch.Level target=net.minecraft.ServerLevel",
            "mob" => "mod=ducks mixin=patch.Mob target=net.minecraft.MobCategory",
            "access" => "mod=ducks mixin=patch.Access target=net.minecraft.MinecraftServer",
            _ => "mod=ducks mixin=patch.Server target=net.minecraft.MinecraftServer",
        };
        assert!(failure.contains(expected), "{check}: {failure}");
    }
    assert_eq!(
        filtered,
        json!({"ducks":{"patch.Mob":["net.minecraft.MobCategory"],
        "patch.Level":["net.minecraft.ServerLevel"],"patch.Server":["net.minecraft.MinecraftServer"],"patch.Access":["net.minecraft.MinecraftServer"]}})
    );
    if !embedded {
        // One JVM per process. Keep the embedded launch isolated from the other tests.
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "filtered_game_interfaces_refuse_observations",
                    "--nocapture"
                ])
                .current_dir(&rt.work)
                .env("DECAF_SPIKE_FACTS", "1")
                .env("DECAF_GAME_INTERFACE_CHILD", "1")
                .status()
                .unwrap()
                .success()
        );
    }
}

/// M1 (docs/hotspot/mixin.md, "Plugin decisions"): two game-target mixins of one plugin's
/// config. Mixin asks the plugin about both, as on Fabric; it declines `DeclinedMixin`, so
/// that mixin leaves the selected set (no filtered game row, listed under `removed`), and
/// `KeptMixin` stays. Neither is woven: they stay left to H5a either way.
const DECIDED_MIXINS: [(&str, &str); 2] = [
    (
        "demo/mixin/DeclinedMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(targets = "net.minecraft.server.MinecraftServer")
public class DeclinedMixin {
    @Inject(method = "tick", at = @At("HEAD"), require = 0)
    private void tick(CallbackInfo ci) {}
}"#,
    ),
    (
        "demo/mixin/KeptMixin.java",
        r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(targets = "net.minecraft.server.level.ServerLevel")
public class KeptMixin {
    @Inject(method = "tick", at = @At("HEAD"), require = 0)
    private void tick(CallbackInfo ci) {}
}"#,
    ),
];

/// Launch the two [`DECIDED_MIXINS`] under a plugin with this `shouldApplyMixin` body and
/// this extra plugin member, and answer the report.
fn decided_launch(name: &str, should_apply: &str, member: &str) -> Option<Value> {
    let plug = plugin("", should_apply).replace(
        "public void onLoad(",
        &format!("{member}\n    public void onLoad("),
    );
    decided_launch_of(name, &plug, r#"["DeclinedMixin","KeptMixin"]"#)
}

/// [`decided_launch`] with this whole plugin and this `mixins` list in its config.
fn decided_launch_of(name: &str, plug: &str, listed: &str) -> Option<Value> {
    let work = work(name);
    let rt = Runtime::new(&work)?;
    let mut sources: Vec<(&str, &str)> = vec![
        (
            "demo/Run.java",
            "package demo; public class Run { public static void run() {} }",
        ),
        ("demo/Plug.java", plug),
    ];
    sources.extend(DECIDED_MIXINS);
    rt.compile(&sources);
    let jar = rt.jar(
        "decided.jar",
        json!({"schemaVersion":1,"id":"decided","version":"1","mixins":["decided.mixins.json"],
               "entrypoints":{"main":["demo.Run::run"]}}),
        &[
            "demo/Run",
            "demo/Plug",
            "demo/mixin/DeclinedMixin",
            "demo/mixin/KeptMixin",
        ],
        vec![(
            "decided.mixins.json",
            format!(r#"{{"package":"demo.mixin","plugin":"demo.Plug","mixins":{listed}}}"#)
                .into_bytes(),
        )],
    );
    Some(rt.launch(&[&jar], "main", true, ""))
}

const DECLINE: &str = r#"return !mixin.endsWith("DeclinedMixin");"#;

#[test]
fn plugin_declined_game_mixin_leaves_the_selected_set() {
    let Some(report) = decided_launch("decided-known", DECLINE, "") else {
        return;
    };
    let mixin = &report["mixin"];
    assert_eq!(mixin["plugin_decisions"]["installed"], true, "{report}");
    assert_eq!(mixin["plugin_decisions"]["unattributed"], 0, "{report}");
    assert_eq!(
        mixin["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": null}),
        "{report}"
    );
    assert_eq!(
        mixin["plugin_decisions"]["removed"],
        json!({"decided": ["demo.mixin.DeclinedMixin"]}),
        "{report}"
    );
    // The host's own index follows both decisions (`Counted.decided`).
    assert_eq!(
        mixin["host_index"],
        json!({"mixins": 2, "known": 2, "all_uncertain": false, "uncertain_targets": []}),
        "{report}"
    );
    assert_eq!(
        mixin["filtered_game_mixins"],
        json!({"decided": {"demo.mixin.KeptMixin": ["net.minecraft.server.level.ServerLevel"]}}),
        "{report}"
    );
    // Both stay left to H5a; asking woven nothing.
    assert_eq!(mixin["left_to_h5a"], 2, "{report}");
    assert_eq!(mixin["woven_classes"], 0, "{report}");
    assert_eq!(mixin["selection_counted"], false, "{report}");
}

/// The same plugin, but its answer follows a counted call: in `shouldApplyMixin`, or in its
/// constructor (Mixin's `PluginHandle` makes the instance). Its decisions are unknown, so
/// both mixins keep every listed target, as before M1.
#[test]
fn plugin_decision_after_a_counted_call_keeps_every_target() {
    let cases = [
        (
            "decided-counted-call",
            r#"return Math.random() != 0 && !mixin.endsWith("DeclinedMixin");"#,
            "",
        ),
        (
            "decided-counted-ctor",
            DECLINE,
            "private final double seed = Math.random();",
        ),
    ];
    for (name, should_apply, member) in cases {
        let Some(report) = decided_launch(name, should_apply, member) else {
            return;
        };
        let mixin = &report["mixin"];
        assert_eq!(
            mixin["plugin_decisions"]["installed"], true,
            "{name}: {report}"
        );
        assert_eq!(
            mixin["plugin_decisions"]["verdicts"]["demo.Plug"], "counted in its own window",
            "{name}: {report}"
        );
        assert_eq!(
            mixin["plugin_decisions"]["removed"],
            json!({}),
            "{name}: {report}"
        );
        assert_eq!(
            mixin["filtered_game_mixins"],
            json!({"decided": {
                "demo.mixin.DeclinedMixin": ["net.minecraft.server.MinecraftServer"],
                "demo.mixin.KeptMixin": ["net.minecraft.server.level.ServerLevel"]}}),
            "{name}: {report}"
        );
        assert!(
            report["unknown_host_calls"]
                .to_string()
                .contains("java/lang/Math#random()D"),
            "{name}: {report}"
        );
    }
}

/// A mixin the plugin's `getMixins` names, which no config lists, is one Mixin selected too: the
/// host's index gets its decision with the listed one's, known while the plugin's answers are
/// and unknown once the plugin counted.
#[test]
fn host_index_follows_a_plugins_own_mixins() {
    let named = plugin("", "return true;").replace(
        "public List<String> getMixins() { return null; }",
        "public List<String> getMixins() { return List.of(\"DeclinedMixin\"); }",
    );
    assert!(named.contains("DeclinedMixin"));
    let counted = named.replace("return true;", "return Math.random() != 0;");
    for (name, plug, known) in [
        ("companion-known", &named, 2),
        ("companion-counted", &counted, 0),
    ] {
        let Some(report) = decided_launch_of(name, plug, r#"["KeptMixin"]"#) else {
            return;
        };
        let all_uncertain = known == 0;
        assert_eq!(
            report["mixin"]["host_index"],
            json!({"mixins": 2, "known": known, "all_uncertain": all_uncertain, "uncertain_targets": []}),
            "{name}: {report}"
        );
    }
}

/// The host's Mixin selection of one class (`HostContext::mixin_selection`), as the I2 island
/// asks it: the same launch gives the same rows cold and warm, for a mixin Decaf weaves and for
/// one it leaves out alike. Mixin asks the plugin about both, once per target in the config's
/// order, as on Fabric, so a plugin whose answers depend on its own state still answers exactly.
/// A changed config file that changes the plugin's decision changes the rows; an unknown
/// decision lists the mixin as uncertain and never drops it.
#[test]
fn the_hosts_selection_is_the_same_cold_and_warm() {
    let work = work("selection-rows");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    // `SEED` decides DeclinedMixin; KeptMixin's answer is that DeclinedMixin was asked first.
    let on_load = r#"try {
        seed = java.nio.file.Files.readString(java.nio.file.Path.of("config", "options.properties"));
    } catch (java.io.IOException e) { throw new AssertionError(e); }"#;
    let should_apply = r#"asked++;
        if (seed.equals("counted") && Math.random() == 2) return true;
        if (mixin.endsWith("DeclinedMixin")) return seed.equals("on");
        return mixin.endsWith("OnlyMixin") || asked == 2;"#;
    let plug = plugin(on_load, should_apply).replace(
        "public void onLoad(",
        "private String seed; private int asked;\n    public void onLoad(",
    );
    let mut sources: Vec<(&str, &str)> = vec![
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &plug),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ];
    sources.extend(DECIDED_MIXINS);
    rt.compile(&sources);
    let jar = rt.jar(
        "rows.jar",
        json!({"schemaVersion":1,"id":"rows","version":"1","mixins":["rows.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/OnlyMixin",
            "demo/mixin/DeclinedMixin",
            "demo/mixin/KeptMixin",
        ],
        vec![(
            "rows.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["DeclinedMixin","KeptMixin","OnlyMixin"]}"#.to_vec(),
        )],
    );
    let cwd = work.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let opts = format!("-Ddecaf.rewrite.cache={}", work.0.join("cache").display());
    // The mixins' jar comes second here and first below: the host's index holds every jar's.
    rt.compile(&[("lead/Lead.java", "package lead; public class Lead {}")]);
    let lead = rt.jar(
        "lead.jar",
        json!({"schemaVersion":1,"id":"lead","version":"1"}),
        &["lead/Lead"],
        vec![],
    );
    let selection_of = |jars: &[&Path], seed: &str| {
        let (report, _, _) = rt.run_output(
            &cwd,
            jars,
            "main",
            &parent,
            &opts,
            &[
                "--fabric-config",
                &format!("options.properties={seed}"),
                "--mixin-selection",
                "net.minecraft.server.MinecraftServer,net.minecraft.server.level.ServerLevel,demo.Target,demo.Observe",
            ],
        );
        report["mixin"]["host_index"]["selection"].clone()
    };
    let rows = |declined: Value, certain: bool| {
        json!({
            "net.minecraft.server.MinecraftServer": {"certain": certain, "complete": true, "mixins": declined},
            "net.minecraft.server.level.ServerLevel": {"certain": certain, "complete": true, "mixins": [["demo.mixin.KeptMixin", certain]]},
            "demo.Target": {"certain": certain, "complete": true, "mixins": [["demo.mixin.OnlyMixin", certain]]},
            "demo.Observe": {"certain": true, "complete": true, "mixins": []},
        })
    };
    let selection = |seed: &str| selection_of(&[&lead, &jar], seed);
    let applied = rows(json!([["demo.mixin.DeclinedMixin", true]]), true);
    assert_eq!(selection_of(&[&jar], "on"), applied);
    assert_eq!(selection_of(&[&jar, &lead], "off"), rows(json!([]), true));
    let cold = selection("on");
    assert_eq!(cold, applied);
    let warm = selection("on");
    assert_eq!(warm.to_string(), cold.to_string());
    // The plugin's input changed, with the same jar and caches.
    assert_eq!(selection("off"), rows(json!([]), true));
    assert_eq!(selection("on"), applied);
    // Decided after a counted call: listed, and not certain, though the answer was "no".
    let unknown = rows(json!([["demo.mixin.DeclinedMixin", false]]), false);
    assert_eq!(selection("counted"), unknown);
    assert_eq!(selection("counted").to_string(), unknown.to_string());
}

/// The plugin's answer about a mixin Decaf leaves out of the weave uses a counted value, so
/// Decaf refuses inside `shouldApplyMixin`: thrown out of it, or caught by the plugin itself.
/// Before M1 the plugin was never asked about that mixin. The ask (`Decisions.ask`) makes the
/// answer unknown instead of failing the whole selection: the mixin keeps every listed target,
/// the plugin's decisions are unknown, and the selection counts.
#[test]
fn refused_ask_about_a_left_out_mixin_keeps_every_target() {
    let cases = [
        (
            "decided-refused-thrown",
            r#"if (mixin.endsWith("DeclinedMixin")) return Integer.getInteger("io.netty.allocator.maxOrder") != null;
        return true;"#,
        ),
        (
            "decided-refused-caught",
            r#"if (mixin.endsWith("DeclinedMixin")) {
            try { return Integer.getInteger("io.netty.allocator.maxOrder") != null; } catch (Throwable t) { return false; }
        }
        return true;"#,
        ),
    ];
    for (name, should_apply) in cases {
        let Some(report) = decided_launch(name, should_apply, "") else {
            return;
        };
        let mixin = &report["mixin"];
        assert!(
            !report["failed"]
                .to_string()
                .contains("mixin config selection"),
            "{name}: {report}"
        );
        assert_eq!(mixin["failure"], Value::Null, "{name}: {report}");
        assert_eq!(
            mixin["plugin_decisions"]["installed"], true,
            "{name}: {report}"
        );
        assert!(
            mixin["plugin_decisions"]["verdicts"]["demo.Plug"].is_string(),
            "{name}: {report}"
        );
        assert_eq!(
            mixin["plugin_decisions"]["removed"],
            json!({}),
            "{name}: {report}"
        );
        assert_eq!(
            mixin["plugin_decisions"]["mixins"]["demo.mixin.DeclinedMixin"],
            json!(["demo.Plug", false, null]),
            "{name}: {report}"
        );
        assert_eq!(
            mixin["filtered_game_mixins"],
            json!({"decided": {
                "demo.mixin.DeclinedMixin": ["net.minecraft.server.MinecraftServer"],
                "demo.mixin.KeptMixin": ["net.minecraft.server.level.ServerLevel"]}}),
            "{name}: {report}"
        );
        assert_eq!(mixin["selection_counted"], true, "{name}: {report}");
        assert!(
            report["unknown_host_calls"]
                .to_string()
                .contains("java/lang/Integer#getInteger(Ljava/lang/String;)Ljava/lang/Integer;"),
            "{name}: {report}"
        );
    }
}

/// Two mods, each with a config plugin and a mixin on its own class. Plugin A (`demo.Plug`)
/// runs a counted call while selection runs. Before M1 every target of every kept mixin then
/// counted on every load. Now the count is attributed to A's window (`PluginCalls`), so only
/// the mixins A's config controls are uncertain: B's target (`other/Thing`) is exact. A counted
/// call of a Mixin member acts on the one Mixin every config shares, so it stays global. And
/// the Mixin members plugins call on the real pack (`MixinService.getService`,
/// `getActiveTransformer`, `Mixins.registerErrorHandlerClass`) answer exactly in the JVM: no
/// count, so no taint at all.
fn two_plugin_launch(name: &str, a_on_load: &str, a_should: &str) -> Option<Value> {
    two_plugins(name, &plugin(a_on_load, a_should), r#"["OnlyMixin"]"#)
}

/// [`two_plugin_launch`] with A's whole plugin source and the mixins A's config lists.
/// `demo.mixin.GameMixin` targets a game class only.
fn two_plugins(name: &str, a: &str, a_mixins: &str) -> Option<Value> {
    let work = work(name);
    let rt = Runtime::new(&work)?;
    let b = plugin("", "return true;").replace("package demo;", "package other;");
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
        ("demo/Plug.java", a),
        (
            "demo/mixin/GameMixin.java",
            r#"package demo.mixin;
@org.spongepowered.asm.mixin.Mixin(targets = "net.minecraft.nbt.CompoundTag")
public class GameMixin {}"#,
        ),
        (
            "demo/Observe.java",
            r#"package demo; public class Observe { public static void run() {
    throw new AssertionError("OBSERVED count=" + Target.count() + "/" + other.Thing.count());
} }"#,
        ),
        (
            "other/Thing.java",
            "package other; public class Thing { public static int count() { return 5; } }",
        ),
        (
            "other/mixin/ThingMixin.java",
            r#"package other.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(other.Thing.class)
public class ThingMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
        ("other/Plug.java", &b),
    ]);
    let first = rt.jar(
        "a.jar",
        json!({"schemaVersion":1,"id":"amod","version":"1","mixins":["a.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/mixin/OnlyMixin",
            "demo/mixin/GameMixin",
            "demo/Plug",
            "demo/Observe",
        ],
        vec![(
            "a.mixins.json",
            format!(r#"{{"package":"demo.mixin","plugin":"demo.Plug","mixins":{a_mixins}}}"#)
                .into_bytes(),
        )],
    );
    let second = rt.jar(
        "b.jar",
        json!({"schemaVersion":1,"id":"bmod","version":"1","mixins":["b.mixins.json"]}),
        &["other/Thing", "other/mixin/ThingMixin", "other/Plug"],
        // B's config names a parent config, as each of c2me's configs on the 198 does: Mixin
        // registers the parent with it, from data, so it is not a config added during
        // selection and must not make a count global.
        vec![
            (
                "b.mixins.json",
                br#"{"package":"other.mixin","plugin":"other.Plug","parent":"shared.mixins.json","mixins":["ThingMixin"]}"#
                    .to_vec(),
            ),
            (
                "shared.mixins.json",
                br#"{"package":"other.shared","mixins":[]}"#.to_vec(),
            ),
        ],
    );
    Some(rt.launch(&[&first, &second], "main", true, ""))
}

#[test]
fn selection_count_taints_only_its_plugins_mixins() {
    let Some(report) = two_plugin_launch("taint-attributed", "", "return Math.random() != 0;")
    else {
        return;
    };
    let mixin = &report["mixin"];
    // A's answer came from a counted call (its placeholder), so whether A's mixin applied is
    // A's uncertainty; B's weave is exact.
    assert!(observed(&report).ends_with("/42"), "{report}");
    assert_eq!(mixin["selection_counted"], true, "{report}");
    assert_eq!(mixin["selection_global"], Value::Null, "{report}");
    assert_eq!(
        mixin["selection_tainted"]["plugins"],
        json!({"demo.Plug": "counted in its own window"}),
        "{report}"
    );
    assert_eq!(
        mixin["selection_tainted"]["targets"],
        json!(["demo.Target"]),
        "{report}"
    );
    assert!(counted(&report, "demo/Target"), "{report}");
    assert!(!counted(&report, "other/Thing"), "{report}");
}

/// `Weaving.selectionUncertain`, the question the island asks per class (docs/hotspot/mixin.md,
/// "Asking about one class"). The report carries its answers: the classes it is true for and
/// its answer for a class no mixin targets. The host model's count (modernfix's `Files.exists`
/// on a file outside the game directory) has no Java call site, and its window still names it.
#[test]
fn selection_uncertain_answers_per_class_for_game_targets_too() {
    let on_load = r#"java.nio.file.Files.exists(java.nio.file.Path.of(System.getProperty("user.home"), "decaf-m1", "absent"));"#;
    let source = plugin(on_load, "return true;");
    let both = r#"["OnlyMixin","GameMixin"]"#;
    let Some(report) = two_plugins("uncertain-api", &source, both) else {
        return;
    };
    let tainted = &report["mixin"]["selection_tainted"];
    assert_eq!(
        tainted["uncertain"],
        json!(["demo.Target", "net.minecraft.nbt.CompoundTag"]),
        "{report}"
    );
    assert_eq!(tainted["untargeted"], false, "{report}");
    assert_eq!(
        tainted["keys"]["demo.Plug"],
        json!(["java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z"]),
        "{report}"
    );
    // Another plugin's window names nothing: a key is reported once, where its count moved.
    assert_eq!(tainted["keys"].get("other.Plug"), None, "{report}");

    // Nothing counted: every class is certain.
    let quiet = two_plugins("uncertain-api-none", &plugin("", "return true;"), both).unwrap();
    let tainted = &quiet["mixin"]["selection_tainted"];
    assert_eq!(tainted["uncertain"], json!([]), "{quiet}");
    assert_eq!(tainted["untargeted"], false, "{quiet}");

    // A counted plugin whose getMixins is not constantly null may name, on real Fabric, a mixin
    // this run did not see, on any class.
    let names = source.replace(
        "public List<String> getMixins() { return null; }",
        "public List<String> getMixins() { return Math.max(1, 2) == 2 ? null : List.of(\"Unseen\"); }",
    );
    assert_ne!(names, source);
    let companions = two_plugins("uncertain-api-names", &names, both).unwrap();
    let mixin = &companions["mixin"];
    assert!(
        mixin["selection_global"]
            .as_str()
            .is_some_and(|why| why.starts_with("demo.Plug counted, and its getMixins")),
        "{companions}"
    );
    assert_eq!(
        mixin["selection_tainted"]["untargeted"], true,
        "{companions}"
    );
    assert!(counted(&companions, "other/Thing"), "{companions}");
}

/// packetfixer's and vmp's plugins save their config with `Properties.store`. Its count is the
/// date line in that one file: `store` answers nothing, and a read of the file counts on its
/// own. So the store alone does not taint the plugin, and reading the file back does.
#[test]
fn a_store_no_plugin_reads_back_taints_nothing() {
    let store = r#"
        java.io.File file = new java.io.File("config/a.properties");
        java.util.Properties values = new java.util.Properties();
        values.setProperty("mode", "on");
        try (var out = java.nio.file.Files.newOutputStream(file.toPath())) { values.store(out, "saved"); }
        catch (java.io.IOException e) { throw new AssertionError(e); }
    "#;
    let Some(report) = two_plugin_launch("store-only", store, "return true;") else {
        return;
    };
    let mixin = &report["mixin"];
    assert_eq!(observed(&report), "count=42/42", "{report}");
    // The launch still counts the store; the selection does not depend on it.
    assert!(
        report["unknown_host_calls"]
            .to_string()
            .contains("java/util/Properties#store"),
        "{report}"
    );
    assert_eq!(mixin["selection_counted"], false, "{report}");
    assert_eq!(
        mixin["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": null, "other.Plug": null}),
        "{report}"
    );
    assert!(!counted(&report, "demo/Target"), "{report}");

    let read = format!("{store} file.exists();");
    let report = two_plugin_launch("store-read", &read, "return true;").unwrap();
    let mixin = &report["mixin"];
    assert_eq!(
        mixin["selection_tainted"]["plugins"],
        json!({"demo.Plug": "counted in its own window"}),
        "{report}"
    );
    assert!(counted(&report, "demo/Target"), "{report}");
    assert!(!counted(&report, "other/Thing"), "{report}");
}

#[test]
fn counted_mixin_member_during_selection_taints_every_target() {
    let Some(report) = two_plugin_launch(
        "taint-global",
        "",
        "org.spongepowered.asm.mixin.MixinEnvironment.getCurrentEnvironment()\
         .setOption(org.spongepowered.asm.mixin.MixinEnvironment.Option.DEBUG_VERBOSE, true);\
         return true;",
    ) else {
        return;
    };
    let mixin = &report["mixin"];
    assert_eq!(observed(&report), "count=42/42", "{report}");
    assert_eq!(mixin["selection_counted"], true, "{report}");
    assert!(
        mixin["selection_global"]
            .as_str()
            .is_some_and(|why| why.starts_with("a counted Mixin member: ")
                && why.contains("MixinEnvironment#setOption")),
        "{report}"
    );
    assert!(counted(&report, "demo/Target"), "{report}");
    assert!(counted(&report, "other/Thing"), "{report}");
}

#[test]
fn mixin_members_plugins_call_answer_exactly_in_the_jvm() {
    let Some(report) = two_plugin_launch(
        "taint-none",
        "org.spongepowered.asm.mixin.Mixins.registerErrorHandlerClass(\"demo.NoSuchHandler\");",
        "return org.spongepowered.asm.service.MixinService.getService().getName() != null\
         && org.spongepowered.asm.mixin.MixinEnvironment.getCurrentEnvironment().getActiveTransformer() != null;",
    ) else {
        return;
    };
    let mixin = &report["mixin"];
    assert_eq!(observed(&report), "count=42/42", "{report}");
    assert_eq!(mixin["selection_counted"], false, "{report}");
    assert_eq!(
        mixin["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": null, "other.Plug": null}),
        "{report}"
    );
    assert!(!counted(&report, "demo/Target"), "{report}");
    assert!(!counted(&report, "other/Thing"), "{report}");
}

/// P1-1(a) + P2-2: a config added in code (`Mixins.addConfiguration`) during selection, with NO
/// plugin and ZERO counted calls, must STILL hand over its selected Mixin AND make every class
/// (targeted and untargeted alike) uncertain in `--mixin-selection`.
#[test]
fn late_config_during_selection_marks_every_class_uncertain_and_lists_its_mixins() {
    let work = work("p1-1-late-onload");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let plug = plugin(
        r#"org.spongepowered.asm.mixin.Mixins.addConfiguration("late.mixins.json");"#,
        "return true;",
    );
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &plug),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    // Mod id sorts after `mixinextras` so `Mixins.addConfiguration` runs on the last config in
    // Mixin's selection iterator (no ConcurrentModificationException in sponge-mixin).
    let jar = rt.jar(
        "late-onload-sel.jar",
        json!({"schemaVersion":1,"id":"zlate","version":"1","mixins":["declared.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/OnlyMixin",
        ],
        vec![
            (
                "declared.mixins.json",
                br#"{"required":true,"package":"demo.none","plugin":"demo.Plug","mixins":[]}"#
                    .to_vec(),
            ),
            (
                "late.mixins.json",
                br#"{"required":true,"package":"demo.mixin","mixins":["OnlyMixin"]}"#.to_vec(),
            ),
        ],
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let (report, _, _) = rt.run_output(
        &work.0,
        &[&jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target,demo.Observe"],
    );
    let mixin = &report["mixin"];
    assert_eq!(observed(&report), "count=42", "{report}");
    assert!(
        mixin["selection_global"]
            .as_str()
            .is_some_and(|why| why.contains("late.mixins.json")),
        "expected selection_global naming late.mixins.json: {report}"
    );
    assert_eq!(
        mixin["selection_tainted"]["untargeted"], true,
        "expected untargeted uncertain on Java side: {report}"
    );
    let host_index = &mixin["host_index"];
    assert_eq!(
        host_index["all_uncertain"], true,
        "expected host_index.all_uncertain == true: {report}"
    );
    assert_eq!(
        host_index["selection"]["demo.Target"],
        json!({"certain": false, "complete": false, "mixins": [["demo.mixin.OnlyMixin", false]]}),
        "expected late plugin-less mixin listed and uncertain: {report}"
    );
    assert_eq!(
        host_index["selection"]["demo.Observe"],
        json!({"certain": false, "complete": false, "mixins": []}),
        "expected untargeted class uncertain even with empty rows: {report}"
    );
}

/// P1-1(b) + P2-2: a config added via `Mixins.addConfiguration` after selection — both from
/// `preLaunch` before `main` loads a class (`reselect()`) and from `main` with no later class load
/// — must mark every class uncertain in `--mixin-selection`.
#[test]
fn late_config_from_entrypoint_marks_selection_uncertain() {
    let work = work("p1-1-late-entry");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let api = write(
        &work.0.join("PreLaunchEntrypoint.java"),
        "package net.fabricmc.loader.api.entrypoint; public interface PreLaunchEntrypoint { void onPreLaunch(); }",
    );
    javac(&[], &[api], &rt.classes);
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
        (
            "demo/EarlyAdd.java",
            r#"package demo; public class EarlyAdd {
                public static void onPreLaunch() {
                    org.spongepowered.asm.mixin.Mixins.addConfiguration("late.mixins.json");
                }
            }"#,
        ),
        (
            "demo/TailAdd.java",
            r#"package demo; public class TailAdd {
                public static void run() {
                    org.spongepowered.asm.mixin.Mixins.addConfiguration("late.mixins.json");
                }
            }"#,
        ),
    ]);
    let jar = rt.jar(
        "late-entry-sel.jar",
        json!({"schemaVersion":1,"id":"lateep","version":"1","mixins":["declared.mixins.json"],
               "entrypoints":{"preLaunch":["demo.EarlyAdd::onPreLaunch"],
                              "main":["demo.Observe::run"],
                              "tail":["demo.TailAdd::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/EarlyAdd",
            "demo/TailAdd",
            "demo/mixin/OnlyMixin",
        ],
        vec![
            (
                "declared.mixins.json",
                br#"{"required":true,"package":"demo.none","mixins":[]}"#.to_vec(),
            ),
            (
                "late.mixins.json",
                br#"{"required":true,"package":"demo.mixin","mixins":["OnlyMixin"]}"#.to_vec(),
            ),
        ],
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));

    // Case 1: preLaunch adds config, then main loads Target (reselect() runs).
    let (prelaunch, _, _) = rt.run_output(
        &work.0,
        &[&jar],
        "preLaunch,main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target,demo.Observe"],
    );
    assert_eq!(observed(&prelaunch), "count=42", "{prelaunch}");
    assert_eq!(
        prelaunch["mixin"]["host_index"]["all_uncertain"], true,
        "preLaunch reselect must mark all_uncertain: {prelaunch}"
    );
    assert_eq!(
        prelaunch["mixin"]["host_index"]["selection"]["demo.Target"],
        json!({"certain": false, "complete": false, "mixins": [["demo.mixin.OnlyMixin", false]]}),
        "preLaunch reselect must hand over late mixin: {prelaunch}"
    );
    assert_eq!(
        prelaunch["mixin"]["host_index"]["selection"]["demo.Observe"],
        json!({"certain": false, "complete": false, "mixins": []}),
        "preLaunch reselect must mark untargeted uncertain: {prelaunch}"
    );

    // Case 2: entrypoint adds config and returns with no later class load (reselect() never runs).
    let (tail, _, _) = rt.run_output(
        &work.0,
        &[&jar],
        "tail",
        &parent,
        "",
        &["--mixin-selection", "demo.Target,demo.Observe"],
    );
    assert_eq!(
        tail["mixin"]["selection_tainted"]["untargeted"], true,
        "late addConfiguration with no following load must mark selectionUncertain: {tail}"
    );
    assert_eq!(
        tail["mixin"]["host_index"]["all_uncertain"], true,
        "late addConfiguration with no following load must mark host_index.all_uncertain: {tail}"
    );
    assert_eq!(
        tail["mixin"]["host_index"]["selection"]["demo.Observe"],
        json!({"certain": false, "complete": false, "mixins": []}),
        "late addConfiguration with no following load must mark classes uncertain: {tail}"
    );
}

/// P1-1(c) + P3: a plugin-less config's mixins are handed over in `host_index`, AND a launch
/// with zero Mixin configs installs an empty selection (empty list, certain), not `None`.
#[test]
fn empty_selection_and_pluginless_config_handover() {
    let work = work("p1-1-pluginless-empty");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mut sources: Vec<(&str, &str)> = vec![
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ];
    sources.extend(DECIDED_MIXINS);
    rt.compile(&sources);

    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));

    // Case 1: launch with ZERO Mixin configs -> selection is empty & certain, NOT None.
    let empty_jar = rt.jar(
        "no-mixins.jar",
        json!({"schemaVersion":1,"id":"nomix","version":"1",
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Observe"],
        vec![],
    );
    let (empty_report, _, _) = rt.run_output(
        &work.0,
        &[&empty_jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target"],
    );
    assert!(empty_report["mixin"].is_null(), "{empty_report}");
    assert_eq!(
        empty_report["mixin_host_index"]["all_uncertain"], false,
        "0-config launch must install empty certain selection, not None: {empty_report}"
    );
    assert_eq!(
        empty_report["mixin_host_index"]["selection"]["demo.Target"],
        json!({"certain": true, "complete": true, "mixins": []}),
        "0-config launch must report empty certain selection: {empty_report}"
    );

    // Case 2: plugin-less config with both mod-target and game-target mixins -> handed over.
    let plain_jar = rt.jar(
        "plain-mixins.jar",
        json!({"schemaVersion":1,"id":"plainmix","version":"1","mixins":["plain.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/mixin/OnlyMixin",
            "demo/mixin/KeptMixin",
        ],
        vec![(
            "plain.mixins.json",
            br#"{"package":"demo.mixin","mixins":["OnlyMixin","KeptMixin"]}"#.to_vec(),
        )],
    );
    let (plain_report, _, _) = rt.run_output(
        &work.0,
        &[&plain_jar],
        "main",
        &parent,
        "",
        &[
            "--mixin-selection",
            "demo.Target,net.minecraft.server.level.ServerLevel,demo.Observe",
        ],
    );
    let host_index = &plain_report["mixin"]["host_index"];
    assert_eq!(
        host_index["mixins"], 2,
        "plugin-less config mixins must be handed over: {plain_report}"
    );
    assert_eq!(host_index["known"], 2, "{plain_report}");
    assert_eq!(host_index["all_uncertain"], false, "{plain_report}");
    assert_eq!(
        host_index["selection"]["demo.Target"],
        json!({"certain": true, "complete": true, "mixins": [["demo.mixin.OnlyMixin", true]]}),
        "{plain_report}"
    );
    assert_eq!(
        host_index["selection"]["net.minecraft.server.level.ServerLevel"],
        json!({"certain": true, "complete": true, "mixins": [["demo.mixin.KeptMixin", true]]}),
        "{plain_report}"
    );
    assert_eq!(
        host_index["selection"]["demo.Observe"],
        json!({"certain": true, "complete": true, "mixins": []}),
        "{plain_report}"
    );
}

/// P2-1(a): a plugin whose `acceptTargets` is not provably empty (`[RETURN]`) sees shrunk
/// target sets whenever Decaf leaves mixins out (`configs.excluded > 0`). Its decisions are
/// unknown (tainted), and if its `getMixins()` is not provably constantly null, every class
/// becomes uncertain. When `configs.excluded == 0`, `acceptTargets` sees every target and stays
/// trusted.
#[test]
fn accept_targets_with_excluded_mixins_taints_plugin_and_get_mixins_taints_globally() {
    let work = work("p2-1-accept-targets");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let b = plugin("", "return true;").replace("package demo;", "package other;");
    let accept_body = "public void acceptTargets(Set<String> mine, Set<String> others) { if (others != null) others.size(); }";
    let plug_listed = plugin("", DECLINE).replace(
        "public void acceptTargets(Set<String> mine, Set<String> others) {}",
        accept_body,
    );
    let plug_dynamic = plug_listed.replace(
        "public List<String> getMixins() { return null; }",
        "public List<String> getMixins() { return Math.max(1, 2) == 2 ? null : List.of(\"Unseen\"); }",
    );
    assert_ne!(plug_listed, plugin("", DECLINE));
    assert_ne!(plug_dynamic, plug_listed);

    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let query = "demo.Target,other.Thing,net.minecraft.server.MinecraftServer,demo.Observe";

    let run_case = |label: &str, plug_src: &str, a_mixins: &str| {
        let mut sources: Vec<(&str, &str)> = vec![
            ("demo/Target.java", COUNT_TARGET),
            ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
            ("demo/Plug.java", plug_src),
            ("demo/Observe.java", OBSERVE),
            (
                "other/Thing.java",
                "package other; public class Thing { public static int count() { return 5; } }",
            ),
            (
                "other/mixin/ThingMixin.java",
                r#"package other.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(other.Thing.class)
public class ThingMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
            ),
            ("other/Plug.java", &b),
        ];
        sources.extend(DECIDED_MIXINS);
        rt.compile(&sources);
        let first = rt.jar(
            &format!("a-{label}.jar"),
            json!({"schemaVersion":1,"id":"amod","version":"1","mixins":["a.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &[
                "demo/Target",
                "demo/mixin/OnlyMixin",
                "demo/mixin/DeclinedMixin",
                "demo/Plug",
                "demo/Observe",
            ],
            vec![(
                "a.mixins.json",
                format!(r#"{{"package":"demo.mixin","plugin":"demo.Plug","mixins":{a_mixins}}}"#)
                    .into_bytes(),
            )],
        );
        let second = rt.jar(
            &format!("b-{label}.jar"),
            json!({"schemaVersion":1,"id":"bmod","version":"1","mixins":["b.mixins.json"]}),
            &["other/Thing", "other/mixin/ThingMixin", "other/Plug"],
            vec![(
                "b.mixins.json",
                br#"{"package":"other.mixin","plugin":"other.Plug","mixins":["ThingMixin"]}"#
                    .to_vec(),
            )],
        );
        rt.run_output(
            &work.0,
            &[&first, &second],
            "main",
            &parent,
            "",
            &["--mixin-selection", query],
        )
        .0
    };

    // Case 1: excluded > 0, non-empty acceptTargets, getMixins() == null -> only demo.Plug tainted.
    let scoped = run_case("scoped", &plug_listed, r#"["OnlyMixin","DeclinedMixin"]"#);
    let mixin = &scoped["mixin"];
    assert_eq!(mixin["left_to_h5a"], 1, "{scoped}");
    assert!(
        mixin["plugin_decisions"]["verdicts"]["demo.Plug"]
            .as_str()
            .is_some_and(|why| why.contains("acceptTargets")),
        "expected demo.Plug verdict naming acceptTargets: {scoped}"
    );
    assert_eq!(
        mixin["plugin_decisions"]["verdicts"]["other.Plug"],
        Value::Null,
        "other.Plug must stay trusted: {scoped}"
    );
    assert_eq!(mixin["selection_global"], Value::Null, "{scoped}");
    assert_eq!(mixin["host_index"]["all_uncertain"], false, "{scoped}");
    assert_eq!(
        mixin["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.DeclinedMixin", false]]}),
        "tainted plugin must not drop DeclinedMixin: {scoped}"
    );
    assert_eq!(
        mixin["host_index"]["selection"]["demo.Target"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.OnlyMixin", false]]}),
        "{scoped}"
    );
    assert_eq!(
        mixin["host_index"]["selection"]["other.Thing"],
        json!({"certain": true, "complete": true, "mixins": [["other.mixin.ThingMixin", true]]}),
        "unrelated plugin target must remain certain: {scoped}"
    );
    assert_eq!(
        mixin["host_index"]["selection"]["demo.Observe"],
        json!({"certain": true, "complete": true, "mixins": []}),
        "{scoped}"
    );

    // Case 2: excluded > 0, non-empty acceptTargets, non-constantly-null getMixins() -> global.
    let global = run_case("global", &plug_dynamic, r#"["OnlyMixin","DeclinedMixin"]"#);
    let mixin = &global["mixin"];
    assert!(
        mixin["selection_global"]
            .as_str()
            .is_some_and(|why| why.contains("acceptTargets") && why.contains("getMixins")),
        "expected global taint naming acceptTargets and getMixins: {global}"
    );
    assert_eq!(
        mixin["selection_tainted"]["untargeted"], true,
        "expected untargeted uncertain on Java side: {global}"
    );
    assert_eq!(
        mixin["host_index"]["all_uncertain"], true,
        "expected host_index.all_uncertain == true: {global}"
    );
    assert_eq!(
        mixin["host_index"]["selection"]["other.Thing"],
        json!({"certain": false, "complete": false, "mixins": [["other.mixin.ThingMixin", false]]}),
        "{global}"
    );
    assert_eq!(
        mixin["host_index"]["selection"]["demo.Observe"],
        json!({"certain": false, "complete": false, "mixins": []}),
        "{global}"
    );

    // Case 3: excluded == 0, same non-empty acceptTargets -> saw every target, trusted.
    let exact = run_case("exact", &plug_dynamic, r#"["OnlyMixin"]"#);
    let mixin = &exact["mixin"];
    assert_eq!(mixin["left_to_h5a"], 0, "{exact}");
    assert_eq!(
        mixin["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": null, "other.Plug": null}),
        "{exact}"
    );
    assert_eq!(mixin["selection_global"], Value::Null, "{exact}");
    assert_eq!(mixin["host_index"]["all_uncertain"], false, "{exact}");
    assert_eq!(
        mixin["host_index"]["selection"]["demo.Target"],
        json!({"certain": true, "complete": true, "mixins": [["demo.mixin.OnlyMixin", true]]}),
        "{exact}"
    );
}

/// P2-1(b): `IMixinConfig.getTargets()` counts when Decaf left mixins out (`configs.excluded > 0`)
/// and passes cleanly when no mixins were excluded (`configs.excluded == 0`).
#[test]
fn imixin_config_get_targets_counts_only_when_mixins_excluded() {
    let work = work("p2-1-get-targets");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let plug = plugin("", "return true;").replace(
        "public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}",
        "public void preApply(String t, ClassNode n, String m, IMixinInfo i) { if (i.getConfig().getTargets().isEmpty()) throw new AssertionError(\"empty targets\"); }",
    );
    let mut sources: Vec<(&str, &str)> = vec![
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &plug),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ];
    sources.extend(DECIDED_MIXINS);
    rt.compile(&sources);

    let key = "org/spongepowered/asm/mixin/extensibility/IMixinConfig#getTargets()Ljava/util/Set;";

    // Case 1: excluded > 0 -> IMixinConfig#getTargets counts (placeholder refuses use on weave).
    let excluded_jar = rt.jar(
        "excluded.jar",
        json!({"schemaVersion":1,"id":"gt","version":"1","mixins":["gt.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/OnlyMixin",
            "demo/mixin/DeclinedMixin",
        ],
        vec![(
            "gt.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin","DeclinedMixin"]}"#.to_vec(),
        )],
    );
    let excluded = rt.launch(&[&excluded_jar], "main", true, "");
    assert_eq!(excluded["mixin"]["left_to_h5a"], 1, "{excluded}");
    assert!(
        excluded["unknown_host_calls"].to_string().contains(key),
        "expected IMixinConfig#getTargets to be counted when excluded > 0: {excluded}"
    );
    assert_eq!(
        excluded["mixin"]["failed_transformations"], 1,
        "using counted IMixinConfig#getTargets placeholder must refuse weave: {excluded}"
    );
    assert!(
        counted(&excluded, "demo/Target"),
        "woven target whose preApply called IMixinConfig#getTargets must count on load: {excluded}"
    );

    // Case 2: excluded == 0 -> IMixinConfig#getTargets passes cleanly without counting.
    let exact_jar = rt.jar(
        "exact.jar",
        json!({"schemaVersion":1,"id":"gt","version":"1","mixins":["gt.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/OnlyMixin",
        ],
        vec![(
            "gt.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}"#.to_vec(),
        )],
    );
    let exact = rt.launch(&[&exact_jar], "main", true, "");
    assert_eq!(observed(&exact), "count=42", "{exact}");
    assert_eq!(exact["mixin"]["left_to_h5a"], 0, "{exact}");
    assert!(
        !exact["unknown_host_calls"].to_string().contains(key),
        "IMixinConfig#getTargets must not count when excluded == 0: {exact}"
    );
    assert!(!counted(&exact, "demo/Target"), "{exact}");
}

/// P2-3(a): a plugin requesting the bytes (`IClassBytecodeProvider.getClassNode`) of a game class
/// that Decaf answers from a shim or cannot find must be counted and taint only that plugin (not
/// globally, and without touching mod-class reads such as ferritecore/conditional-mixin/neruina).
#[test]
fn plugin_reading_game_class_bytes_counts_and_taints_only_that_plugin() {
    let work = work("p2-3-game-bytes");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mc = write(
        &work
            .0
            .join("shims/net/minecraft/server/MinecraftServer.java"),
        "package net.minecraft.server; public class MinecraftServer {}",
    );
    javac(&[], &[mc], &rt.classes);
    fs::write(
        &rt.facts,
        "C 0x0021 net/minecraft/server/MinecraftServer java/lang/Object\n",
    )
    .unwrap();

    let b = plugin("", "return true;").replace("package demo;", "package other;");
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let query = "demo.Target,other.Thing,net.minecraft.server.MinecraftServer";

    let run_case = |label: &str, should_apply: &str| {
        let plug = plugin("", should_apply);
        let mut sources: Vec<(&str, &str)> = vec![
            ("demo/Target.java", COUNT_TARGET),
            ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
            ("demo/Plug.java", &plug),
            ("demo/Observe.java", OBSERVE),
            (
                "other/Thing.java",
                "package other; public class Thing { public static int count() { return 5; } }",
            ),
            (
                "other/mixin/ThingMixin.java",
                r#"package other.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(other.Thing.class)
public class ThingMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
            ),
            ("other/Plug.java", &b),
        ];
        sources.extend(DECIDED_MIXINS);
        rt.compile(&sources);
        let first = rt.jar(
            &format!("a-{label}.jar"),
            json!({"schemaVersion":1,"id":"amod","version":"1","mixins":["a.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &[
                "demo/Target",
                "demo/mixin/OnlyMixin",
                "demo/mixin/DeclinedMixin",
                "demo/Plug",
                "demo/Observe",
            ],
            vec![(
                "a.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin","DeclinedMixin"]}"#.to_vec(),
            )],
        );
        let second = rt.jar(
            &format!("b-{label}.jar"),
            json!({"schemaVersion":1,"id":"bmod","version":"1","mixins":["b.mixins.json"]}),
            &["other/Thing", "other/mixin/ThingMixin", "other/Plug"],
            vec![(
                "b.mixins.json",
                br#"{"package":"other.mixin","plugin":"other.Plug","mixins":["ThingMixin"]}"#
                    .to_vec(),
            )],
        );
        rt.run_output(
            &work.0,
            &[&first, &second],
            "main",
            &parent,
            "",
            &["--mixin-selection", query],
        )
        .0
    };

    let key = "org/spongepowered/asm/service/IClassBytecodeProvider#getClassNode(";

    // Case 1: shimmed game class -> counted, taints only demo.Plug.
    let shim_read = run_case(
        "shim",
        r#"try { org.spongepowered.asm.service.MixinService.getService().getBytecodeProvider().getClassNode("net.minecraft.server.MinecraftServer", false); }
           catch (Exception e) { throw new AssertionError(e); }
           return !mixin.endsWith("DeclinedMixin");"#,
    );
    assert!(
        shim_read["unknown_host_calls"].to_string().contains(key),
        "expected getClassNode on shimmed game class to count: {shim_read}"
    );
    assert_eq!(
        shim_read["mixin"]["selection_global"],
        Value::Null,
        "getClassNode count must attribute per-plugin, not globally: {shim_read}"
    );
    assert_eq!(
        shim_read["mixin"]["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": "counted in its own window", "other.Plug": null}),
        "{shim_read}"
    );
    assert_eq!(
        shim_read["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.DeclinedMixin", false]]}),
        "{shim_read}"
    );
    assert_eq!(
        shim_read["mixin"]["host_index"]["selection"]["other.Thing"],
        json!({"certain": true, "complete": true, "mixins": [["other.mixin.ThingMixin", true]]}),
        "{shim_read}"
    );

    // Case 2: absent game class -> counted, taints only demo.Plug.
    let absent_read = run_case(
        "absent",
        r#"try { org.spongepowered.asm.service.MixinService.getService().getBytecodeProvider().getClassNode("net.minecraft.server.AbsentGameClass", false); }
           catch (ClassNotFoundException ignored) {}
           catch (Exception e) { throw new AssertionError(e); }
           return !mixin.endsWith("DeclinedMixin");"#,
    );
    assert!(
        absent_read["unknown_host_calls"].to_string().contains(key),
        "expected getClassNode on absent game class to count: {absent_read}"
    );
    assert_eq!(
        absent_read["mixin"]["selection_global"],
        Value::Null,
        "{absent_read}"
    );
    assert_eq!(
        absent_read["mixin"]["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": "counted in its own window", "other.Plug": null}),
        "{absent_read}"
    );

    // Case 3: mod class -> NOT counted, stays trusted & certain.
    let mod_read = run_case(
        "mod",
        r#"try { org.spongepowered.asm.service.MixinService.getService().getBytecodeProvider().getClassNode("demo.Target", false); }
           catch (Exception e) { throw new AssertionError(e); }
           return !mixin.endsWith("DeclinedMixin");"#,
    );
    assert!(
        !mod_read["unknown_host_calls"].to_string().contains(key),
        "getClassNode on a mod class must not count: {mod_read}"
    );
    assert_eq!(
        mod_read["mixin"]["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": null, "other.Plug": null}),
        "{mod_read}"
    );
    assert_eq!(
        mod_read["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
        json!({"certain": true, "complete": true, "mixins": []}),
        "{mod_read}"
    );
}

/// P2-3(b): a plugin looking up a game class via `Class.forName`, `IClassProvider.findClass`, or
/// `ClassLoader.loadClass` when answered from a shim or missing must be counted and taint only
/// that plugin, while `net.fabricmc.api.EnvType` and mod classes stay uncounted.
#[test]
fn plugin_class_lookup_on_game_class_counts_and_taints_only_that_plugin() {
    let work = work("p2-3-game-lookup");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mc = write(
        &work
            .0
            .join("shims/net/minecraft/server/MinecraftServer.java"),
        "package net.minecraft.server; public class MinecraftServer {}",
    );
    let env_type = write(
        &work.0.join("shims/net/fabricmc/api/EnvType.java"),
        "package net.fabricmc.api; public enum EnvType { CLIENT, SERVER }",
    );
    javac(&[], &[mc, env_type], &rt.classes);
    fs::write(
        &rt.facts,
        "C 0x0021 net/minecraft/server/MinecraftServer java/lang/Object\n\
         C 0x4031 net/fabricmc/api/EnvType java/lang/Enum\n",
    )
    .unwrap();

    let b = plugin("", "return true;").replace("package demo;", "package other;");
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let query = "other.Thing,net.minecraft.server.MinecraftServer";

    let run_case = |label: &str, should_apply: &str| {
        let plug = plugin("", should_apply);
        let mut sources: Vec<(&str, &str)> = vec![
            ("demo/Target.java", COUNT_TARGET),
            ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
            ("demo/Plug.java", &plug),
            ("demo/Observe.java", OBSERVE),
            (
                "other/Thing.java",
                "package other; public class Thing { public static int count() { return 5; } }",
            ),
            (
                "other/mixin/ThingMixin.java",
                r#"package other.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(other.Thing.class)
public class ThingMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
            ),
            ("other/Plug.java", &b),
        ];
        sources.extend(DECIDED_MIXINS);
        rt.compile(&sources);
        let first = rt.jar(
            &format!("a-{label}.jar"),
            json!({"schemaVersion":1,"id":"amod","version":"1","mixins":["a.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &[
                "demo/Target",
                "demo/mixin/OnlyMixin",
                "demo/mixin/DeclinedMixin",
                "demo/Plug",
                "demo/Observe",
            ],
            vec![(
                "a.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin","DeclinedMixin"]}"#.to_vec(),
            )],
        );
        let second = rt.jar(
            &format!("b-{label}.jar"),
            json!({"schemaVersion":1,"id":"bmod","version":"1","mixins":["b.mixins.json"]}),
            &["other/Thing", "other/mixin/ThingMixin", "other/Plug"],
            vec![(
                "b.mixins.json",
                br#"{"package":"other.mixin","plugin":"other.Plug","mixins":["ThingMixin"]}"#
                    .to_vec(),
            )],
        );
        rt.run_output(
            &work.0,
            &[&first, &second],
            "main",
            &parent,
            "",
            &["--mixin-selection", query],
        )
        .0
    };

    for (label, body, expected_key) in [
        (
            "forname-shim",
            r#"try { Class.forName("net.minecraft.server.MinecraftServer", false, Plug.class.getClassLoader()); }
               catch (ClassNotFoundException e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/Class#forName(",
        ),
        (
            "forname-absent",
            r#"try { Class.forName("net.minecraft.server.AbsentGameClass", false, Plug.class.getClassLoader()); }
               catch (ClassNotFoundException ignored) {}
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/Class#forName(",
        ),
        (
            "findclass-shim",
            r#"try { org.spongepowered.asm.service.MixinService.getService().getClassProvider().findClass("net.minecraft.server.MinecraftServer", false); }
               catch (ClassNotFoundException e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "org/spongepowered/asm/service/IClassProvider#findClass(",
        ),
        (
            "loadclass-shim",
            r#"try { Plug.class.getClassLoader().loadClass("net.minecraft.server.MinecraftServer"); }
               catch (ClassNotFoundException e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/ClassLoader#loadClass(",
        ),
    ] {
        let report = run_case(label, body);
        assert!(
            report["unknown_host_calls"]
                .to_string()
                .contains(expected_key),
            "{label}: expected {expected_key} in unknown_host_calls: {report}"
        );
        assert_eq!(
            report["mixin"]["selection_global"],
            Value::Null,
            "{label}: must taint per-plugin, not globally: {report}"
        );
        assert_eq!(
            report["mixin"]["plugin_decisions"]["verdicts"],
            json!({"demo.Plug": "counted in its own window", "other.Plug": null}),
            "{label}: {report}"
        );
        assert_eq!(
            report["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
            json!({"certain": false, "complete": true, "mixins": [["demo.mixin.DeclinedMixin", false]]}),
            "{label}: {report}"
        );
        assert_eq!(
            report["mixin"]["host_index"]["selection"]["other.Thing"],
            json!({"certain": true, "complete": true, "mixins": [["other.mixin.ThingMixin", true]]}),
            "{label}: {report}"
        );
    }

    // Fabric Loader API (`net.fabricmc.api.EnvType`, like collective) and mod classes stay uncounted.
    let allowed = run_case(
        "allowed",
        r#"try {
               Class.forName("net.fabricmc.api.EnvType", false, Plug.class.getClassLoader());
               Class.forName("demo.Target", false, Plug.class.getClassLoader());
           } catch (ClassNotFoundException e) { throw new AssertionError(e); }
           return !mixin.endsWith("DeclinedMixin");"#,
    );
    assert_eq!(
        allowed["mixin"]["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": null, "other.Plug": null}),
        "EnvType and mod class lookups must not count: {allowed}"
    );
    assert_eq!(
        allowed["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
        json!({"certain": true, "complete": true, "mixins": []}),
        "{allowed}"
    );
}

/// P1-1 (re-review): when a tainted plugin declines a mixin whose `@Mixin(targets = "...")`
/// is remapped through the config's refmap, `mixin_selection` for the remapped target MUST still
/// include that mixin as uncertain (not return `mixins: [], certain: true, complete: true`).
#[test]
fn refmap_remapped_declined_target_stays_uncertain_when_plugin_tainted() {
    let work = work("r2-p1-1-refmap");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mc = write(
        &work
            .0
            .join("shims/net/minecraft/server/MinecraftServer.java"),
        "package net.minecraft.server; public class MinecraftServer {}",
    );
    javac(&[], &[mc], &rt.classes);
    fs::write(
        &rt.facts,
        "C 0x0021 net/minecraft/server/MinecraftServer java/lang/Object\n",
    )
    .unwrap();

    // Tainted plugin (counts Math.random()) declines the refmap-remapped mixin.
    let plug = plugin(
        "",
        r#"Math.random();
           return false;"#,
    );
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &plug),
        (
            "demo/mixin/RefmappedMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(targets = "unmapped/ServerTarget")
public class RefmappedMixin {
    @Inject(method = "tick", at = @At("HEAD"), require = 0)
    private void tick(CallbackInfo ci) {}
}"#,
        ),
    ]);
    let jar = rt.jar(
        "refmap.jar",
        json!({"schemaVersion":1,"id":"refmapmod","version":"1","mixins":["refmap.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/RefmappedMixin",
        ],
        vec![
            (
                "refmap.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.Plug","refmap":"refmap.refmap.json","mixins":["RefmappedMixin"]}"#.to_vec(),
            ),
            (
                "refmap.refmap.json",
                br#"{"mappings":{"demo/mixin/RefmappedMixin":{"unmapped/ServerTarget":"net/minecraft/server/MinecraftServer"}}}"#.to_vec(),
            ),
        ],
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let (report, _, _) = rt.run_output(
        &work.0,
        &[&jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "net.minecraft.server.MinecraftServer"],
    );
    assert_eq!(
        report["mixin"]["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": "counted in its own window"}),
        "{report}"
    );
    assert_eq!(
        report["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.RefmappedMixin", false]]}),
        "tainted plugin declining refmap-remapped mixin must keep remapped target uncertain: {report}"
    );
    assert!(
        report["mixin"]["selection_tainted"]["uncertain"]
            .to_string()
            .contains("net.minecraft.server.MinecraftServer"),
        "selection_tainted.uncertain must name remapped target: {report}"
    );
}

/// P1-2 (re-review): failed class loads via `ModClassLoader.loadClass` inside a plugin window
/// (direct bytecode `ldc`/reference to an unshimmed game class, `<clinit>`/`<init>` failure
/// caught by `PluginHandle.<init>` leaving `getPlugin() == null`, or dynamic lookup of an absent
/// `net.fabricmc.loader.impl.*` class) MUST count immediately inside `Decisions.window` and taint
/// that plugin's decisions before `Counted.decided` runs.
#[test]
fn missing_class_load_and_failed_plugin_init_taint_selection() {
    let work = work("r2-p1-2-missing-load");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mc = write(
        &work
            .0
            .join("shims/net/minecraft/server/MinecraftServer.java"),
        "package net.minecraft.server; public class MinecraftServer {}",
    );
    javac(&[], &[mc], &rt.classes);
    fs::write(
        &rt.facts,
        "C 0x0021 net/minecraft/server/MinecraftServer java/lang/Object\n",
    )
    .unwrap();

    // Compile-only stub for an unshimmed game class (NOT placed on runtime classpath!).
    let stub_dir = work.0.join("compile-only-stub");
    fs::create_dir_all(&stub_dir).unwrap();
    let stub = write(
        &stub_dir.join("net/minecraft/server/UnshimmedGame.java"),
        "package net.minecraft.server; public class UnshimmedGame {}",
    );
    javac(&[], &[stub], &stub_dir);

    let b = plugin("", "return true;").replace("package demo;", "package other;");
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let query = "other.Thing,net.minecraft.server.MinecraftServer,demo.Target";

    let run_case = |label: &str, plug_src: &str, compile_with_stub: bool| {
        let mut sources: Vec<(&str, &str)> = vec![
            ("demo/Target.java", COUNT_TARGET),
            ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
            ("demo/Observe.java", OBSERVE),
            (
                "other/Thing.java",
                "package other; public class Thing { public static int count() { return 5; } }",
            ),
            (
                "other/mixin/ThingMixin.java",
                r#"package other.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(other.Thing.class)
public class ThingMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
            ),
            ("other/Plug.java", &b),
        ];
        sources.extend(DECIDED_MIXINS);
        rt.compile(&sources);
        let plug_file = write(
            &work.0.join(format!("src-{label}/demo/Plug.java")),
            plug_src,
        );
        let mut cp_parts = vec![rt.classes.as_path(), rt.fixture.as_path()];
        cp_parts.extend(rt.libs.iter().map(PathBuf::as_path));
        if compile_with_stub {
            cp_parts.push(stub_dir.as_path());
        }
        let cp = class_path(&cp_parts);
        javac(&["--release", "25", "-cp", &cp], &[plug_file], &rt.fixture);

        let first = rt.jar(
            &format!("a-{label}.jar"),
            json!({"schemaVersion":1,"id":"amod","version":"1","mixins":["a.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &[
                "demo/Target",
                "demo/mixin/OnlyMixin",
                "demo/mixin/DeclinedMixin",
                "demo/Plug",
                "demo/Observe",
            ],
            vec![(
                "a.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin","DeclinedMixin"]}"#.to_vec(),
            )],
        );
        let second = rt.jar(
            &format!("b-{label}.jar"),
            json!({"schemaVersion":1,"id":"bmod","version":"1","mixins":["b.mixins.json"]}),
            &["other/Thing", "other/mixin/ThingMixin", "other/Plug"],
            vec![(
                "b.mixins.json",
                br#"{"package":"other.mixin","plugin":"other.Plug","mixins":["ThingMixin"]}"#
                    .to_vec(),
            )],
        );
        rt.run_output(
            &work.0,
            &[&first, &second],
            "main",
            &parent,
            "",
            &["--mixin-selection", query],
        )
        .0
    };

    // Bypass 1a: direct bytecode ldc/reference to an unshimmed game class inside shouldApplyMixin.
    let direct_ldc = run_case(
        "ldc",
        &plugin(
            "",
            r#"try { Object c = net.minecraft.server.UnshimmedGame.class; if (c == null) return true; }
               catch (NoClassDefFoundError ignored) {}
               return !mixin.endsWith("DeclinedMixin");"#,
        ),
        true,
    );
    assert!(
        direct_ldc["unknown_host_calls"]
            .to_string()
            .contains("net/minecraft/server/UnshimmedGame#<load>()V"),
        "ldc: expected missing game class load in unknown_host_calls: {direct_ldc}"
    );
    assert_eq!(
        direct_ldc["mixin"]["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": "counted in its own window", "other.Plug": null}),
        "ldc: missing game class load must taint demo.Plug during selection: {direct_ldc}"
    );
    assert_eq!(
        direct_ldc["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.DeclinedMixin", false]]}),
        "ldc: {direct_ldc}"
    );
    assert_eq!(
        direct_ldc["mixin"]["host_index"]["selection"]["other.Thing"],
        json!({"certain": true, "complete": true, "mixins": [["other.mixin.ThingMixin", true]]}),
        "ldc: {direct_ldc}"
    );

    // Bypass 1b: <clinit> throwing UnsatisfiedLinkError (0 host counts!) caught by PluginHandle.<init>
    // leaving config.getPlugin() == null -> declared plugin MUST still be marked untrusted!
    let failed_init = run_case(
        "clinit-null",
        &plugin("", "return false;").replace(
            "public void onLoad",
            r#"static { if (true) throw new UnsatisfiedLinkError("native missing"); }
    public void onLoad"#,
        ),
        false,
    );
    assert!(
        failed_init["mixin"]["plugin_decisions"]["verdicts"]["demo.Plug"].is_string(),
        "clinit-null: failed plugin init (getPlugin()==null) must mark demo.Plug untrusted: {failed_init}"
    );
    assert_eq!(
        failed_init["mixin"]["plugin_decisions"]["verdicts"]["other.Plug"],
        Value::Null,
        "clinit-null: unrelated plugin stays trusted: {failed_init}"
    );
    assert_eq!(
        failed_init["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.DeclinedMixin", false]]}),
        "clinit-null: failed plugin mixins must be uncertain: {failed_init}"
    );
    assert_eq!(
        failed_init["mixin"]["host_index"]["selection"]["other.Thing"],
        json!({"certain": true, "complete": true, "mixins": [["other.mixin.ThingMixin", true]]}),
        "clinit-null: {failed_init}"
    );

    // Bypass 2: dynamic Class.forName of an absent net.fabricmc.loader.impl.* class.
    let loader_impl = run_case(
        "loader-impl",
        &plugin(
            "",
            r#"try { Class.forName("net.fabricmc.loader.impl.AbsentInternal", false, Plug.class.getClassLoader()); }
               catch (ClassNotFoundException ignored) {}
               return !mixin.endsWith("DeclinedMixin");"#,
        ),
        false,
    );
    assert_eq!(
        loader_impl["mixin"]["plugin_decisions"]["verdicts"],
        json!({"demo.Plug": "counted in its own window", "other.Plug": null}),
        "loader-impl: absent net.fabricmc.loader.impl.* lookup must taint demo.Plug: {loader_impl}"
    );
    assert_eq!(
        loader_impl["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.DeclinedMixin", false]]}),
        "loader-impl: {loader_impl}"
    );
    assert_eq!(
        loader_impl["mixin"]["host_index"]["selection"]["other.Thing"],
        json!({"certain": true, "complete": true, "mixins": [["other.mixin.ThingMixin", true]]}),
        "loader-impl: {loader_impl}"
    );
}

/// P2-1 & P3 (re-review): remaining P2-3 bypasses in `Models.java` & `Boundary.java`
/// (package-relative `Class#getResourceAsStream`, `getResource`/`getResources`/`getSystemResource`,
/// `Lookup.findClass`, reflective member queries on shimmed game class literals, and
/// `MethodType.fromMethodDescriptorString` / `ClassDesc` / `MethodTypeDesc.resolveConstantDesc`),
/// plus asserting `countInert` leaves the file-model epoch unpoisoned for subsequent reads.
#[test]
fn plugin_resource_reflection_and_descriptor_game_bypasses_count_inertly() {
    let work = work("r2-p2-1-bypasses");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mc = write(
        &work
            .0
            .join("shims/net/minecraft/server/MinecraftServer.java"),
        "package net.minecraft.server; public class MinecraftServer { public int f; public void tick() {} }",
    );
    javac(&[], &[mc], &rt.classes);
    fs::write(
        &rt.facts,
        "C 0x0021 net/minecraft/server/MinecraftServer java/lang/Object\n",
    )
    .unwrap();

    let b = plugin("", "return true;").replace("package demo;", "package other;");
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let query = "other.Thing,net.minecraft.server.MinecraftServer";

    let observe_file = r#"package demo;
import java.nio.file.*;
public class Observe {
    public static void run() throws Exception {
        String text = Files.readString(Path.of("config/inert-probe.txt"));
        throw new AssertionError("OBSERVED count=" + Target.count() + " file=" + text);
    }
}"#;
    let on_load_write = r#"try {
        java.nio.file.Files.createDirectories(java.nio.file.Path.of("config"));
        java.nio.file.Files.writeString(java.nio.file.Path.of("config/inert-probe.txt"), "hello-inert");
    } catch (java.io.IOException e) { throw new java.io.UncheckedIOException(e); }"#;

    let run_case = |label: &str, should_apply: &str| {
        let plug = plugin(on_load_write, should_apply);
        let mut sources: Vec<(&str, &str)> = vec![
            ("demo/Target.java", COUNT_TARGET),
            ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
            ("demo/Plug.java", &plug),
            ("demo/Observe.java", observe_file),
            (
                "net/minecraft/server/PkgHelper.java",
                "package net.minecraft.server; public class PkgHelper { public static java.io.InputStream rel() { return PkgHelper.class.getResourceAsStream(\"MinecraftServer.class\"); } }",
            ),
            (
                "other/Thing.java",
                "package other; public class Thing { public static int count() { return 5; } }",
            ),
            (
                "other/mixin/ThingMixin.java",
                r#"package other.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(other.Thing.class)
public class ThingMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
            ),
            ("other/Plug.java", &b),
        ];
        sources.extend(DECIDED_MIXINS);
        rt.compile_with(&sources, std::slice::from_ref(&rt.classes));
        let first = rt.jar(
            &format!("a-{label}.jar"),
            json!({"schemaVersion":1,"id":"amod","version":"1","mixins":["a.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &[
                "demo/Target",
                "demo/mixin/OnlyMixin",
                "demo/mixin/DeclinedMixin",
                "demo/Plug",
                "demo/Observe",
                "net/minecraft/server/PkgHelper",
            ],
            vec![(
                "a.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin","DeclinedMixin"]}"#.to_vec(),
            )],
        );
        let second = rt.jar(
            &format!("b-{label}.jar"),
            json!({"schemaVersion":1,"id":"bmod","version":"1","mixins":["b.mixins.json"]}),
            &["other/Thing", "other/mixin/ThingMixin", "other/Plug"],
            vec![(
                "b.mixins.json",
                br#"{"package":"other.mixin","plugin":"other.Plug","mixins":["ThingMixin"]}"#
                    .to_vec(),
            )],
        );
        rt.run_output(
            &work.0,
            &[&first, &second],
            "main",
            &parent,
            "",
            &["--mixin-selection", query],
        )
        .0
    };

    for (label, body, expected_key) in [
        (
            "pkg-rel-stream",
            r#"try { var s = net.minecraft.server.PkgHelper.rel(); if (s != null) s.close(); }
               catch (Exception e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/Class#getResourceAsStream(",
        ),
        (
            "abs-stream",
            r#"try { var s = Plug.class.getResourceAsStream("/net/minecraft/server/MinecraftServer.class"); if (s != null) s.close(); }
               catch (Exception e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/Class#getResourceAsStream(",
        ),
        (
            "cl-get-resource",
            r#"Plug.class.getClassLoader().getResource("net/minecraft/server/MinecraftServer.class");
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/ClassLoader#getResource(",
        ),
        (
            "cl-get-resources",
            r#"try { Plug.class.getClassLoader().getResources("net/minecraft/server/MinecraftServer.class"); }
               catch (Exception e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/ClassLoader#getResources(",
        ),
        (
            "sys-get-resource",
            r#"ClassLoader.getSystemResource("net/minecraft/server/AbsentGameClass.class");
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/ClassLoader#getSystemResource(",
        ),
        (
            "lookup-find-class",
            r#"try { java.lang.invoke.MethodHandles.lookup().findClass("net.minecraft.server.MinecraftServer"); }
               catch (Exception e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/invoke/MethodHandles$Lookup#findClass(",
        ),
        (
            "reflect-declared-methods",
            r#"if (net.minecraft.server.MinecraftServer.class.getDeclaredMethods().length < 0) return true;
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/Class#getDeclaredMethods(",
        ),
        (
            "reflect-declared-fields",
            r#"if (net.minecraft.server.MinecraftServer.class.getDeclaredFields().length < 0) return true;
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/Class#getDeclaredFields(",
        ),
        (
            "reflect-invoke-declared-methods",
            r#"try { Class.class.getMethod("getDeclaredMethods").invoke(net.minecraft.server.MinecraftServer.class); }
               catch (Exception e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/Class#getDeclaredMethods(",
        ),
        (
            "method-type-desc",
            r#"java.lang.invoke.MethodType.fromMethodDescriptorString("(Lnet/minecraft/server/MinecraftServer;)V", Plug.class.getClassLoader());
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/invoke/MethodType#fromMethodDescriptorString(",
        ),
        (
            "class-desc-resolve",
            r#"try { java.lang.constant.ClassDesc.of("net.minecraft.server.MinecraftServer").resolveConstantDesc(java.lang.invoke.MethodHandles.lookup()); }
               catch (Exception e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/constant/ClassDesc#resolveConstantDesc(",
        ),
        (
            "method-type-desc-resolve",
            r#"try { java.lang.constant.MethodTypeDesc.ofDescriptor("(Lnet/minecraft/server/MinecraftServer;)V").resolveConstantDesc(java.lang.invoke.MethodHandles.lookup()); }
               catch (Exception e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
            "java/lang/constant/MethodTypeDesc#resolveConstantDesc(",
        ),
    ] {
        let report = run_case(label, body);
        assert!(
            report["unknown_host_calls"]
                .to_string()
                .contains(expected_key),
            "{label}: expected {expected_key} in unknown_host_calls: {report}"
        );
        assert_eq!(
            report["mixin"]["selection_global"],
            Value::Null,
            "{label}: must taint per-plugin, not globally: {report}"
        );
        assert_eq!(
            report["mixin"]["plugin_decisions"]["verdicts"],
            json!({"demo.Plug": "counted in its own window", "other.Plug": null}),
            "{label}: {report}"
        );
        assert_eq!(
            report["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
            json!({"certain": false, "complete": true, "mixins": [["demo.mixin.DeclinedMixin", false]]}),
            "{label}: {report}"
        );
        assert_eq!(
            report["mixin"]["host_index"]["selection"]["other.Thing"],
            json!({"certain": true, "complete": true, "mixins": [["other.mixin.ThingMixin", true]]}),
            "{label}: {report}"
        );
        // P3: assert countInert left the file-model epoch unpoisoned for subsequent reads!
        assert_eq!(
            observed(&report),
            "count=42 file=hello-inert",
            "{label}: countInert must leave file-model epoch unpoisoned: {report}"
        );
        assert!(
            !report["unknown_host_calls"]
                .to_string()
                .contains("java/nio/file/Files#"),
            "{label}: subsequent Files.readString must not count as epoch-poisoned: {report}"
        );
    }
}

/// P2-3 (re-review): when `configs.excluded == 0` and a plugin's `acceptTargets` removes a target
/// from `myTargets`, Mixin does NOT apply the config's mixins to that target, so `mixin_selection`
/// MUST NOT report the removed mixin on that target.
#[test]
fn accept_targets_removing_target_when_no_mixins_excluded_updates_selection() {
    let work = work("r2-p2-3-accept-remove");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let plug = plugin("", "return true;").replace(
        "public void acceptTargets(Set<String> mine, Set<String> others) {}",
        "public void acceptTargets(Set<String> mine, Set<String> others) { mine.remove(\"demo.Target\"); }",
    );
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &plug),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    let jar = rt.jar(
        "accept-rm.jar",
        json!({"schemaVersion":1,"id":"acceptrm","version":"1","mixins":["acceptrm.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/OnlyMixin",
        ],
        vec![(
            "acceptrm.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}"#.to_vec(),
        )],
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let (report, _, _) = rt.run_output(
        &work.0,
        &[&jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target"],
    );
    assert_eq!(report["mixin"]["left_to_h5a"], 0, "{report}");
    assert_eq!(
        observed(&report),
        "count=5",
        "acceptTargets removed demo.Target so OnlyMixin must not weave: {report}"
    );
    assert_eq!(
        report["mixin"]["host_index"]["selection"]["demo.Target"],
        json!({"certain": true, "complete": true, "mixins": []}),
        "acceptTargets removal must be reflected in mixin_selection: {report}"
    );
}

/// P2-2, P2-4 & P2-5 (re-review):
/// - P2-2: an un-prepared plugin-less mixin reaching `pluginDecisions()` step 3 MUST emit
///   `certain: false` (never `known = true`).
/// - P2-4: an untrusted plugin with ZERO host counts (`countedHere() == counted`, e.g. failed
///   init with non-constantly-null `getMixins()`) MUST still run `selectionTaint()` and mark
///   `selection_global` / `all_uncertain: true`.
/// - P2-5: `Mixins.addConfiguration` called during `start()` (even for an already-registered or
///   missing config name that does not add a new entry to `selectedConfigs()`) MUST record
///   `lateAddedDuringSelection` and mark `selection_global` / `all_uncertain: true`.
#[test]
fn unprepared_pluginless_untrusted_no_count_and_late_during_start_fail_closed() {
    let work = work("r2-p2-2-4-5");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));

    // P2-2: plugin-less config targeting @env(PREINIT) -> in configs.declaringConfigs, never
    // prepared by Mixin in DEFAULT -> hits step 3 of pluginDecisions(), must be uncertain!
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    let p2_2_jar = rt.jar(
        "p2-2.jar",
        json!({"schemaVersion":1,"id":"p22","version":"1","mixins":["preinit.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Observe", "demo/mixin/OnlyMixin"],
        vec![(
            "preinit.mixins.json",
            br#"{"package":"demo.mixin","target":"@env(PREINIT)","mixins":["OnlyMixin"]}"#.to_vec(),
        )],
    );
    let (p2_2, _, _) = rt.run_output(
        &work.0,
        &[&p2_2_jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target"],
    );
    assert_eq!(
        p2_2["mixin"]["host_index"]["selection"]["demo.Target"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.OnlyMixin", false]]}),
        "P2-2: un-prepared plugin-less mixin in step 3 must emit certain=false: {p2_2}"
    );

    // P2-4: failed plugin init with 0 host counts AND non-constantly-null getMixins() ->
    // selectionTaint() MUST still run and mark global uncertainty!
    let plug_p2_4 = plugin("", "return true;")
        .replace(
            "public void onLoad",
            r#"static { if (true) throw new UnsatisfiedLinkError("native missing"); }
    public void onLoad"#,
        )
        .replace(
            "public List<String> getMixins() { return null; }",
            "public List<String> getMixins() { return Boolean.getBoolean(\"never\") ? List.of() : null; }",
        );
    rt.compile(&[("demo/Plug.java", &plug_p2_4)]);
    let p2_4_jar = rt.jar(
        "p2-4.jar",
        json!({"schemaVersion":1,"id":"p24","version":"1","mixins":["p24.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/OnlyMixin",
        ],
        vec![(
            "p24.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}"#.to_vec(),
        )],
    );
    let (p2_4, _, _) = rt.run_output(
        &work.0,
        &[&p2_4_jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target,demo.Observe"],
    );
    assert!(
        p2_4["mixin"]["selection_global"].is_string(),
        "P2-4: untrusted plugin with non-null getMixins and 0 host counts must set selection_global: {p2_4}"
    );
    assert_eq!(
        p2_4["mixin"]["host_index"]["all_uncertain"], true,
        "P2-4: host_index.all_uncertain must be true: {p2_4}"
    );
    assert_eq!(
        p2_4["mixin"]["host_index"]["selection"]["demo.Observe"],
        json!({"certain": false, "complete": false, "mixins": []}),
        "P2-4: untargeted class must be uncertain: {p2_4}"
    );

    // P2-5: Mixins.addConfiguration called during start() for a config already in registeredBefore
    // (does not add a new config name to selectedConfigs()) -> noteLateConfig() during !started
    // MUST still record lateAddedDuringSelection and set selection_global / all_uncertain!
    let plug_p2_5 = plugin(
        r#"org.spongepowered.asm.mixin.Mixins.addConfiguration("p25.mixins.json");"#,
        "return true;",
    );
    rt.compile(&[("demo/Plug.java", &plug_p2_5)]);
    let p2_5_jar = rt.jar(
        "p2-5.jar",
        json!({"schemaVersion":1,"id":"p25","version":"1","mixins":["p25.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/OnlyMixin",
        ],
        vec![(
            "p25.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}"#.to_vec(),
        )],
    );
    let (p2_5, _, _) = rt.run_output(
        &work.0,
        &[&p2_5_jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target,demo.Observe"],
    );
    assert!(
        p2_5["mixin"]["selection_global"]
            .as_str()
            .is_some_and(|why| why.contains("addConfiguration")),
        "P2-5: Mixins.addConfiguration during start() must set selection_global: {p2_5}"
    );
    assert_eq!(
        p2_5["mixin"]["host_index"]["all_uncertain"], true,
        "P2-5: host_index.all_uncertain must be true: {p2_5}"
    );
    assert_eq!(
        p2_5["mixin"]["host_index"]["selection"]["demo.Observe"],
        json!({"certain": false, "complete": false, "mixins": []}),
        "P2-5: {p2_5}"
    );
}

/// P1-A (round-3 review): exceptions thrown out of `onLoad()` / `getRefMapperConfig()` (caught
/// and swallowed by `MixinProcessor.selectConfigs()`, dropping the config from `selectedConfigs()`)
/// or out of `getMixins()` inside `postInitialise()` (caught and swallowed by
/// `MixinProcessor.prepareConfigs()`, leaving `getPlugin() != null && prepared == true`) MUST
/// still mark the plugin in `failedPlugins` and fail closed globally when `getMixins()` is not
/// constantly null.
#[test]
fn p1a_swallowed_onload_and_getmixins_exceptions_taint_plugin() {
    let work = work("r3-p1a-swallowed");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));

    let run_case = |label: &str, plug_src: &str| {
        rt.compile(&[
            ("demo/Target.java", COUNT_TARGET),
            ("demo/Observe.java", OBSERVE),
            ("demo/Plug.java", plug_src),
        ]);
        let jar = rt.jar(
            &format!("p1a-{label}.jar"),
            json!({"schemaVersion":1,"id":"p1amod","version":"1","mixins":["p1a.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &["demo/Target", "demo/Observe", "demo/Plug"],
            vec![(
                "p1a.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":[]}"#.to_vec(),
            )],
        );
        rt.run_output(
            &work.0,
            &[&jar],
            "main",
            &parent,
            "",
            &["--mixin-selection", "demo.Target"],
        )
        .0
    };

    // Case 1: onLoad() throws RuntimeException (0 host counts) -> MixinProcessor.selectConfigs()
    // catches Exception and drops the config so it never appears in selectedConfigs().
    let onload_plug = plugin(
        r#"if (true) throw new RuntimeException("boom in onLoad");"#,
        "return true;",
    )
    .replace(
        "public List<String> getMixins() { return null; }",
        "public List<String> getMixins() { return Boolean.getBoolean(\"never\") ? List.of() : null; }",
    );
    let onload = run_case("onload", &onload_plug);
    assert!(
        onload["mixin"]["plugin_decisions"]["verdicts"]["demo.Plug"].is_string(),
        "P1-A (onLoad throw): plugin must be marked untrusted even when config dropped from selectedConfigs: {onload}"
    );
    assert!(
        onload["mixin"]["selection_global"].is_string(),
        "P1-A (onLoad throw): dynamic getMixins failed plugin must set selection_global: {onload}"
    );
    assert_eq!(
        onload["mixin"]["host_index"]["all_uncertain"], true,
        "P1-A (onLoad throw): host_index.all_uncertain must be true: {onload}"
    );
    assert_eq!(
        onload["mixin"]["host_index"]["selection"]["demo.Target"],
        json!({"certain": false, "complete": false, "mixins": []}),
        "P1-A (onLoad throw): {onload}"
    );

    // Case 2: getMixins() throws RuntimeException inside postInitialise() (0 host counts) ->
    // MixinProcessor.prepareConfigs() catches Exception while getPlugin() != null && prepared == true.
    let getmixins_plug = plugin("", "return true;").replace(
        "public List<String> getMixins() { return null; }",
        "public List<String> getMixins() { if (true) throw new RuntimeException(\"boom in getMixins\"); return null; }",
    );
    let getmixins = run_case("getmixins", &getmixins_plug);
    assert!(
        getmixins["mixin"]["plugin_decisions"]["verdicts"]["demo.Plug"].is_string(),
        "P1-A (getMixins throw): plugin must be marked untrusted when postInitialise swallows exception: {getmixins}"
    );
    assert!(
        getmixins["mixin"]["selection_global"].is_string(),
        "P1-A (getMixins throw): failed getMixins plugin must set selection_global: {getmixins}"
    );
    assert_eq!(
        getmixins["mixin"]["host_index"]["all_uncertain"], true,
        "P1-A (getMixins throw): host_index.all_uncertain must be true: {getmixins}"
    );
}

/// P1-B (round-3 review): when a tainted plugin declines a mixin whose `@Mixin(targets = "...")`
/// is remapped via refmap to a mod target (`demo.Target`), `selectionTaint()` MUST add the
/// remapped mod target to `out`/`uncertain` (not only `selectionTargets`), so loading `demo.Target`
/// counts `demo/Target#<load>()V` instead of running unwoven with 0 counts.
#[test]
fn p1b_refmap_remapped_mod_target_declined_by_tainted_plugin_counts_on_load() {
    let work = work("r3-p1b-remapped-mod");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let plug = plugin(
        "",
        r#"Math.random();
           return false;"#,
    );
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &plug),
        (
            "demo/mixin/RefmappedModMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "unmapped/RealTarget")
public class RefmappedModMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(99); }
}"#,
        ),
    ]);
    let jar = rt.jar(
        "p1b.jar",
        json!({"schemaVersion":1,"id":"p1bmod","version":"1","mixins":["p1b.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/RefmappedModMixin",
        ],
        vec![
            (
                "p1b.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.Plug","refmap":"p1b.refmap.json","mixins":["RefmappedModMixin"]}"#.to_vec(),
            ),
            (
                "p1b.refmap.json",
                br#"{"mappings":{"demo/mixin/RefmappedModMixin":{"unmapped/RealTarget":"demo/Target"}}}"#.to_vec(),
            ),
        ],
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let (report, _, _) = rt.run_output(
        &work.0,
        &[&jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target"],
    );
    assert_eq!(observed(&report), "count=5", "{report}");
    assert!(
        report["mixin"]["selection_tainted"]["targets"]
            .to_string()
            .contains("demo.Target"),
        "P1-B: remapped declined mod target must be in selection_tainted.targets: {report}"
    );
    assert!(
        report["unknown_host_calls"]
            .to_string()
            .contains("demo/Target#<load>()V"),
        "P1-B: loading declined remapped mod target must count demo/Target#<load>()V: {report}"
    );
    assert_eq!(
        report["mixin"]["host_index"]["selection"]["demo.Target"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.RefmappedModMixin", false]]}),
        "P1-B: {report}"
    );
}

/// P1-C (round-3 review): a plugin declared in a `"parent"` Mixin config (not listed directly in
/// `fabric.mod.json`) MUST still enter `PluginCalls.inWindow()` during `<clinit>` and plugin
/// callbacks, and appear in `configs.configPlugin` / `verdicts` so shimmed game-class probes taint
/// that parent plugin rather than passing uncounted.
#[test]
fn p1c_parent_config_plugin_enters_plugin_window() {
    let work = work("r3-p1c-parent-plugin");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mc = write(
        &work
            .0
            .join("shims/net/minecraft/server/MinecraftServer.java"),
        "package net.minecraft.server; public class MinecraftServer { public void tick() {} }",
    );
    javac(&[], &[mc], &rt.classes);
    fs::write(
        &rt.facts,
        "C 0x0021 net/minecraft/server/MinecraftServer java/lang/Object\n",
    )
    .unwrap();

    let parent_plug = plugin(
        "",
        r#"if (net.minecraft.server.MinecraftServer.class.getDeclaredMethods().length < 0) return true;
           return !mixin.endsWith("DeclinedMixin");"#,
    )
    .replace("class Plug", "class ParentPlug");
    let other_plug = plugin("", "return true;").replace("package demo;", "package other;");
    let mut sources: Vec<(&str, &str)> = vec![
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
        ("demo/ParentPlug.java", &parent_plug),
        (
            "other/Thing.java",
            "package other; public class Thing { public static int count() { return 5; } }",
        ),
        (
            "other/mixin/ThingMixin.java",
            r#"package other.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(other.Thing.class)
public class ThingMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
        ),
        ("other/Plug.java", &other_plug),
    ];
    sources.extend(DECIDED_MIXINS);
    rt.compile_with(&sources, std::slice::from_ref(&rt.classes));

    let first = rt.jar(
        "p1c-parent.jar",
        json!({"schemaVersion":1,"id":"parentmod","version":"1","mixins":["child.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/mixin/OnlyMixin",
            "demo/mixin/DeclinedMixin",
            "demo/ParentPlug",
        ],
        vec![
            (
                "child.mixins.json",
                br#"{"parent":"parent.mixins.json","package":"demo.mixin","mixins":["OnlyMixin"]}"#.to_vec(),
            ),
            (
                "parent.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.ParentPlug","mixins":["DeclinedMixin"]}"#.to_vec(),
            ),
        ],
    );
    let second = rt.jar(
        "p1c-other.jar",
        json!({"schemaVersion":1,"id":"othermod","version":"1","mixins":["other.mixins.json"]}),
        &["other/Thing", "other/mixin/ThingMixin", "other/Plug"],
        vec![(
            "other.mixins.json",
            br#"{"package":"other.mixin","plugin":"other.Plug","mixins":["ThingMixin"]}"#.to_vec(),
        )],
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let (report, _, _) = rt.run_output(
        &work.0,
        &[&first, &second],
        "main",
        &parent,
        "",
        &[
            "--mixin-selection",
            "net.minecraft.server.MinecraftServer,other.Thing",
        ],
    );
    assert_eq!(
        report["mixin"]["plugin_decisions"]["verdicts"],
        json!({"demo.ParentPlug": "counted in its own window", "other.Plug": null}),
        "P1-C: parent config plugin must enter PluginCalls.inWindow() and be tainted per-plugin: {report}"
    );
    assert_eq!(
        report["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
        json!({"certain": false, "complete": true, "mixins": [["demo.mixin.DeclinedMixin", false]]}),
        "P1-C: parent config plugin's declined mixin must stay uncertain: {report}"
    );
    assert_eq!(
        report["mixin"]["host_index"]["selection"]["other.Thing"],
        json!({"certain": true, "complete": true, "mixins": [["other.mixin.ThingMixin", true]]}),
        "P1-C: unrelated plugin stays certain: {report}"
    );
}

/// P2-A (round-3 review): a tainted plugin with constantly-null `getMixins()` but non-constantly-null
/// `getRefMapperConfig()` that owns a mixin with `@Mixin(targets = "...")` soft targets MUST
/// promote to `selectionGlobal` / `all_uncertain: true`.
#[test]
fn p2a_tainted_plugin_with_dynamic_refmap_and_soft_target_fails_globally() {
    let work_dyn = work("r3-p2a-dyn-refmap");
    let Some(rt) = Runtime::new(&work_dyn) else {
        return;
    };
    let plug = plugin("", "Math.random(); return true;").replace(
        "public String getRefMapperConfig() { return null; }",
        "public String getRefMapperConfig() { return Boolean.getBoolean(\"never\") ? \"alt.refmap.json\" : null; }",
    );
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &plug),
        (
            "demo/mixin/SoftMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "demo/Target")
public class SoftMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(77); }
}"#,
        ),
    ]);
    let jar = rt.jar(
        "p2a.jar",
        json!({"schemaVersion":1,"id":"p2amod","version":"1","mixins":["p2a.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/SoftMixin",
        ],
        vec![(
            "p2a.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["SoftMixin"]}"#.to_vec(),
        )],
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let (report, _, _) = rt.run_output(
        &work_dyn.0,
        &[&jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target,demo.Observe"],
    );
    assert!(
        report["mixin"]["selection_global"]
            .as_str()
            .is_some_and(|why| why.contains("getRefMapperConfig")),
        "P2-A: tainted plugin with non-null getRefMapperConfig and soft target must set selection_global: {report}"
    );
    assert_eq!(
        report["mixin"]["host_index"]["all_uncertain"], true,
        "P2-A: host_index.all_uncertain must be true: {report}"
    );
    assert_eq!(
        report["mixin"]["host_index"]["selection"]["demo.Observe"],
        json!({"certain": false, "complete": false, "mixins": []}),
        "P2-A: {report}"
    );

    // Subcase 2: a pure constant String literal (`return "static.refmap.json";`) on a non-failed
    // tainted plugin (like ModernFixMixinPlugin) already ran in onSelect() and cannot change on
    // Fabric, so taint stays scoped to the plugin's own targets.
    let work_const = work("r3-p2a-const-refmap");
    let Some(rt_const) = Runtime::new(&work_const) else {
        return;
    };
    let const_plug = plugin("", "Math.random(); return true;").replace(
        "public String getRefMapperConfig() { return null; }",
        "public String getRefMapperConfig() { return \"static.refmap.json\"; }",
    );
    rt_const.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &const_plug),
        (
            "demo/mixin/SoftMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "demo/Target")
public class SoftMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(77); }
}"#,
        ),
    ]);
    let const_jar = rt_const.jar(
        "p2a-const.jar",
        json!({"schemaVersion":1,"id":"p2aconst","version":"1","mixins":["p2a.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/SoftMixin",
        ],
        vec![(
            "p2a.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["SoftMixin"]}"#.to_vec(),
        )],
    );
    let mut parent_const = vec![rt_const.classes.as_path()];
    parent_const.extend(rt_const.libs.iter().map(PathBuf::as_path));
    let (const_report, _, _) = rt_const.run_output(
        &work_const.0,
        &[&const_jar],
        "main",
        &parent_const,
        "",
        &["--mixin-selection", "demo.Target,demo.Observe"],
    );
    assert_eq!(
        const_report["mixin"]["selection_global"],
        serde_json::Value::Null,
        "P2-A (const refmap, non-failed): pure constant string literal stays scoped: {const_report}"
    );
    assert_eq!(
        const_report["mixin"]["host_index"]["all_uncertain"], false,
        "P2-A (const refmap, non-failed): {const_report}"
    );
    assert_eq!(
        const_report["mixin"]["host_index"]["selection"]["demo.Observe"],
        json!({"certain": true, "complete": true, "mixins": []}),
        "P2-A (const refmap, non-failed): unrelated class stays certain: {const_report}"
    );
    assert_eq!(
        const_report["mixin"]["host_index"]["selection"]["demo.Target"]["certain"], false,
        "P2-A (const refmap, non-failed): tainted plugin's own target stays uncertain: {const_report}"
    );

    // Subcase 3: a constant String literal on a FAILED plugin (`<init>` throws, caught by
    // PluginHandle.<init> -> getPlugin() == null) never ran getRefMapperConfig(), so Mixin did NOT
    // attach that refmap here and it MUST still fail globally.
    let work_fail = work("r3-p2a-failed-const-refmap");
    let Some(rt_fail) = Runtime::new(&work_fail) else {
        return;
    };
    let fail_plug = r#"package demo;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
public class Plug implements IMixinConfigPlugin {
    public Plug() { throw new RuntimeException("boom in init"); }
    public void onLoad(String pkg) {}
    public String getRefMapperConfig() { return "static.refmap.json"; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> my, Set<String> other) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode c, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode c, String m, IMixinInfo i) {}
}"#;
    rt_fail.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", fail_plug),
        (
            "demo/mixin/SoftMixin.java",
            r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "demo/Target")
public class SoftMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(77); }
}"#,
        ),
    ]);
    let fail_jar = rt_fail.jar(
        "p2a-fail.jar",
        json!({"schemaVersion":1,"id":"p2afail","version":"1","mixins":["p2a.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/SoftMixin",
        ],
        vec![(
            "p2a.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["SoftMixin"]}"#.to_vec(),
        )],
    );
    let mut parent_fail = vec![rt_fail.classes.as_path()];
    parent_fail.extend(rt_fail.libs.iter().map(PathBuf::as_path));
    let (fail_report, _, _) = rt_fail.run_output(
        &work_fail.0,
        &[&fail_jar],
        "main",
        &parent_fail,
        "",
        &["--mixin-selection", "demo.Target,demo.Observe"],
    );
    assert!(
        fail_report["mixin"]["selection_global"]
            .as_str()
            .is_some_and(|why| why.contains("getRefMapperConfig")),
        "P2-A (const refmap, failed plugin): must still fail globally because getRefMapperConfig never ran: {fail_report}"
    );
}

/// P2-B (round-3 review): remaining shimmed-game-class reflection (`getAnnotation`, `getSuperclass`,
/// `getClassLoader`), `Enum$EnumDesc.resolveConstantDesc`, `LibraryPolicy.classLookup`
/// (`ClassUtils.getClass`), and `LibraryPolicy.hiddenOnly` (`FieldUtils.getAllFields` past
/// `NO_UNVERIFIED_HIDDEN`) MUST count file-inertly inside `PluginCalls.inWindow()`, tainting only
/// that plugin while leaving the file-model epoch unpoisoned.
#[test]
fn p2b_shimmed_game_reflection_enumdesc_and_library_lookups_count_inertly() {
    let work = work("r3-p2b-guards");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let mc = write(
        &work
            .0
            .join("shims/net/minecraft/server/MinecraftServer.java"),
        "package net.minecraft.server; public class MinecraftServer { public int f; public void tick() {} }",
    );
    let diff = write(
        &work.0.join("shims/net/minecraft/world/Difficulty.java"),
        "package net.minecraft.world; public enum Difficulty { EASY, HARD }",
    );
    javac(&[], &[mc, diff], &rt.classes);
    fs::write(
        &rt.facts,
        "C 0x0021 net/minecraft/server/MinecraftServer java/lang/Object\n\
         C 0x4031 net/minecraft/world/Difficulty java/lang/Enum\n",
    )
    .unwrap();

    let b = plugin("", "return true;").replace("package demo;", "package other;");
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    parent.extend(extra.iter().map(PathBuf::as_path));
    let mut compile_cp = vec![rt.classes.clone()];
    compile_cp.extend(extra.iter().cloned());
    let query = "other.Thing,net.minecraft.server.MinecraftServer";

    let observe_file = r#"package demo;
import java.nio.file.*;
public class Observe {
    public static void run() throws Exception {
        String text = Files.readString(Path.of("config/inert-p2b.txt"));
        throw new AssertionError("OBSERVED count=" + Target.count() + " file=" + text);
    }
}"#;
    let on_load_write = r#"try {
        java.nio.file.Files.createDirectories(java.nio.file.Path.of("config"));
        java.nio.file.Files.writeString(java.nio.file.Path.of("config/inert-p2b.txt"), "hello-p2b");
    } catch (java.io.IOException e) { throw new java.io.UncheckedIOException(e); }"#;

    let run_case = |label: &str, should_apply: &str| {
        let plug = plugin(on_load_write, should_apply);
        let mut sources: Vec<(&str, &str)> = vec![
            ("demo/Target.java", COUNT_TARGET),
            ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
            ("demo/Plug.java", &plug),
            ("demo/Observe.java", observe_file),
            (
                "other/Thing.java",
                "package other; public class Thing { public static int count() { return 5; } }",
            ),
            (
                "other/mixin/ThingMixin.java",
                r#"package other.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(other.Thing.class)
public class ThingMixin {
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
            ),
            ("other/Plug.java", &b),
        ];
        sources.extend(DECIDED_MIXINS);
        rt.compile_with(&sources, &compile_cp);
        let first = rt.jar(
            &format!("p2b-a-{label}.jar"),
            json!({"schemaVersion":1,"id":"amod","version":"1","mixins":["a.mixins.json"],
                   "entrypoints":{"main":["demo.Observe::run"]}}),
            &[
                "demo/Target",
                "demo/mixin/OnlyMixin",
                "demo/mixin/DeclinedMixin",
                "demo/Plug",
                "demo/Observe",
            ],
            vec![(
                "a.mixins.json",
                br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin","DeclinedMixin"]}"#.to_vec(),
            )],
        );
        let second = rt.jar(
            &format!("p2b-b-{label}.jar"),
            json!({"schemaVersion":1,"id":"bmod","version":"1","mixins":["b.mixins.json"]}),
            &["other/Thing", "other/mixin/ThingMixin", "other/Plug"],
            vec![(
                "b.mixins.json",
                br#"{"package":"other.mixin","plugin":"other.Plug","mixins":["ThingMixin"]}"#
                    .to_vec(),
            )],
        );
        rt.run_output(
            &work.0,
            &[&first, &second],
            "main",
            &parent,
            "",
            &["--mixin-selection", query],
        )
        .0
    };

    for (label, body) in [
        (
            "get-annotation",
            r#"if (net.minecraft.server.MinecraftServer.class.getAnnotation(Deprecated.class) != null) return true;
               return !mixin.endsWith("DeclinedMixin");"#,
        ),
        (
            "get-superclass",
            r#"if (net.minecraft.server.MinecraftServer.class.getSuperclass() == null) return true;
               return !mixin.endsWith("DeclinedMixin");"#,
        ),
        (
            "get-classloader",
            r#"if (net.minecraft.server.MinecraftServer.class.getClassLoader() == null) return true;
               return !mixin.endsWith("DeclinedMixin");"#,
        ),
        (
            "enum-desc",
            r#"try { Enum.EnumDesc.of(java.lang.constant.ClassDesc.of("net.minecraft.world.Difficulty"), "EASY").resolveConstantDesc(java.lang.invoke.MethodHandles.lookup()); }
               catch (Exception e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
        ),
        (
            "classutils-getclass",
            r#"try { org.apache.commons.lang3.ClassUtils.getClass(org.apache.commons.lang3.ClassUtils.class.getClassLoader(), "net.minecraft.server.MinecraftServer"); }
               catch (Exception e) { throw new AssertionError(e); }
               return !mixin.endsWith("DeclinedMixin");"#,
        ),
        (
            "fieldutils-hiddenonly",
            r#"if (org.apache.commons.lang3.reflect.FieldUtils.getAllFields(net.minecraft.server.MinecraftServer.class).length < 0) return true;
               return !mixin.endsWith("DeclinedMixin");"#,
        ),
    ] {
        let report = run_case(label, body);
        assert_eq!(
            report["mixin"]["selection_global"],
            Value::Null,
            "P2-B ({label}): must taint per-plugin, not globally: {report}"
        );
        assert_eq!(
            report["mixin"]["plugin_decisions"]["verdicts"],
            json!({"demo.Plug": "counted in its own window", "other.Plug": null}),
            "P2-B ({label}): must taint demo.Plug in its own window: {report}"
        );
        assert_eq!(
            report["mixin"]["host_index"]["selection"]["net.minecraft.server.MinecraftServer"],
            json!({"certain": false, "complete": true, "mixins": [["demo.mixin.DeclinedMixin", false]]}),
            "P2-B ({label}): {report}"
        );
        assert_eq!(
            report["mixin"]["host_index"]["selection"]["other.Thing"],
            json!({"certain": true, "complete": true, "mixins": [["other.mixin.ThingMixin", true]]}),
            "P2-B ({label}): {report}"
        );
        assert_eq!(
            observed(&report),
            "count=42 file=hello-p2b",
            "P2-B ({label}): countInert must leave file-model epoch unpoisoned: {report}"
        );
        assert!(
            !report["unknown_host_calls"]
                .to_string()
                .contains("java/nio/file/Files#"),
            "P2-B ({label}): subsequent Files.readString must not count: {report}"
        );
    }
}

/// P2-C (round-3 review): a 0-count late `Mixins.addConfiguration` during `start()` sets
/// `selectionGlobal != null` and MUST also trigger `selectionTaint()` so every candidate target
/// (`demo.Target`) enters `selection_tainted.targets` and `uncertain`, counting `demo/Target#<load>()V`.
#[test]
fn p2c_zero_count_late_config_during_start_marks_candidates_uncertain() {
    let work = work("r3-p2c-late-uncertain");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let plug = plugin(
        r#"org.spongepowered.asm.mixin.Mixins.addConfiguration("p2c.mixins.json");"#,
        "return true;",
    );
    rt.compile(&[
        ("demo/Target.java", COUNT_TARGET),
        ("demo/Observe.java", OBSERVE),
        ("demo/Plug.java", &plug),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    let jar = rt.jar(
        "p2c.jar",
        json!({"schemaVersion":1,"id":"p2cmod","version":"1","mixins":["p2c.mixins.json"],
               "entrypoints":{"main":["demo.Observe::run"]}}),
        &[
            "demo/Target",
            "demo/Observe",
            "demo/Plug",
            "demo/mixin/OnlyMixin",
        ],
        vec![(
            "p2c.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.Plug","mixins":["OnlyMixin"]}"#.to_vec(),
        )],
    );
    let mut parent = vec![rt.classes.as_path()];
    parent.extend(rt.libs.iter().map(PathBuf::as_path));
    let (report, _, _) = rt.run_output(
        &work.0,
        &[&jar],
        "main",
        &parent,
        "",
        &["--mixin-selection", "demo.Target"],
    );
    assert!(
        report["mixin"]["selection_global"].is_string(),
        "P2-C: {report}"
    );
    assert!(
        report["mixin"]["selection_tainted"]["targets"]
            .to_string()
            .contains("demo.Target"),
        "P2-C: selectionGlobal != null must populate selection_tainted.targets with candidates: {report}"
    );
    assert!(
        report["unknown_host_calls"]
            .to_string()
            .contains("demo/Target#<load>()V"),
        "P2-C: candidate demo.Target must be in uncertain and count on load: {report}"
    );
}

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

/// The jars `scripts/fetch_mixin.sh` pins, by file name. Gson is any `gson-*.jar` there.
const MIXIN_JARS: [&str; 7] = [
    "asm-9.10.1.jar",
    "asm-analysis-9.10.1.jar",
    "asm-commons-9.10.1.jar",
    "asm-tree-9.10.1.jar",
    "asm-util-9.10.1.jar",
    "sponge-mixin-0.17.3+mixin.0.8.7.jar",
    "mixinextras-fabric-0.5.4.jar",
];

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

/// The Mixin runtime and Gson, or `None` (with a note) when they were not fetched.
fn mixin_libs() -> Option<Vec<PathBuf>> {
    let dir = std::env::var_os("DECAF_MIXIN_LIBS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scratch/libs"));
    let mut jars: Vec<PathBuf> = MIXIN_JARS.iter().map(|name| dir.join(name)).collect();
    let gson = fs::read_dir(&dir).ok().and_then(|entries| {
        entries.flatten().map(|e| e.path()).find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("gson-") && n.ends_with(".jar"))
        })
    });
    let missing = gson.is_none() || jars.iter().any(|jar| !jar.is_file());
    if missing {
        let note = format!(
            "H7 tests skipped: no Mixin runtime in {} (run scripts/fetch_mixin.sh)",
            dir.display()
        );
        assert!(std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(), "{note}");
        eprintln!("{note}");
        return None;
    }
    jars.extend(gson);
    Some(jars)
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

impl Runtime {
    fn new(work: &Work) -> Option<Self> {
        let libs = mixin_libs()?;
        let classes = work.0.join("rt");
        let fixture = work.0.join("fixture");
        let tmp = work.0.join("tmp");
        for dir in [&classes, &fixture, &tmp] {
            fs::create_dir(dir).unwrap();
        }
        let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt");
        let sources: Vec<PathBuf> = ["", "sandbox", "fabric", "mixin", "mixin/impl"]
            .into_iter()
            .flat_map(|dir| fs::read_dir(rt.join(dir)).unwrap())
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "java"))
            .collect();
        let libs_cp = class_path(&libs.iter().map(PathBuf::as_path).collect::<Vec<_>>());
        javac(&["-cp", &libs_cp], &sources, &classes);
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
        let files: Vec<PathBuf> = sources
            .iter()
            .map(|(path, text)| write(&self.work.join("src").join(path), text))
            .collect();
        let mut cp: Vec<&Path> = self.libs.iter().map(PathBuf::as_path).collect();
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
    /// parent class path, which is the H5a launch. `opts` go to the JVM.
    fn launch(&self, jars: &[&Path], stage: &str, with_mixin: bool, opts: &str) -> Value {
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
        let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
            .env("TMPDIR", &self.tmp)
            .env("DECAF_JVM_OPTS", opts)
            .args(["run", "--kind", stage, "--cp"])
            .arg(class_path(&parent))
            .arg("--facts")
            .arg(&self.facts)
            .args(jars)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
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
        json!({"id":"own","version":"1","mixins":["own.mixins.json"],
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
        json!({"id":"cache","version":"1","mixins":["cache.mixins.json"],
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

/// A mixin in one mod targets a class of another (#714). The interpreter weaves nothing
/// there and counts nothing; HotSpot weaves it, sibling jar or nested.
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
        json!({"id":"target","version":"1"}),
        &["demo/Target"],
        vec![],
    );
    let config = (
        "ext.mixins.json",
        br#"{"required":true,"package":"ext.mixin","mixins":["TargetMixin"]}"#.to_vec(),
    );
    let ext_metadata = json!({"id":"external","version":"1","mixins":["ext.mixins.json"],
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
        json!({"id":"external","version":"1","mixins":["ext.mixins.json"],
            "jars":[{"file":"META-INF/jars/target.jar"}],"entrypoints":{"main":["ext.Cross::run"]}}),
        &["ext/Cross", "ext/mixin/TargetMixin"],
        vec![config, ("META-INF/jars/target.jar", fs::read(&target).unwrap())],
    );
    assert_clean(&rt.launch(&[&nested], "main", true, ""));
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
    public static String CONFIG;
    public static void run() {
        if (!"loaded demo.mixin".equals(CONFIG)) throw new AssertionError("plugin onLoad: " + CONFIG);
        if (Worker.value() != 2) throw new AssertionError("kept mixin not applied");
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
        json!({"id":"plugdemo","version":"1","mixins":["init.mixins.json"],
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
        json!({"id":"bad","version":"1","mixins":["bad.mixins.json"],"entrypoints":{"main":["bad.Use::run"]}}),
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
        json!({"id":"mixed","version":"1","mixins":["mixed.mixins.json"],"entrypoints":{"main":["mixed.Use::run"]}}),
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
        json!({"id":"failplug","version":"1","mixins":["fail.mixins.json"],
               "entrypoints":{"main":["demo.Main::run"]}}),
        &["demo/Main", "demo/FailPlugin"],
        vec![(
            "fail.mixins.json",
            br#"{"package":"demo.mixin","plugin":"demo.FailPlugin","mixins":[]}"#.to_vec(),
        )],
    );
    let report = rt.launch(&[&jar], "main", true, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    let failed = report["failed"].to_string();
    assert!(
        failed.contains("mixin config selection") && failed.contains("plugin failed"),
        "{report}"
    );
    assert!(!failed.contains("entrypoint ran"), "{report}");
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
        json!({"id":"vetoplug","version":"1","mixins":["veto.mixins.json"],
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
        json!({"id":"innerplug","version":"1","mixins":["inner.mixins.json"],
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

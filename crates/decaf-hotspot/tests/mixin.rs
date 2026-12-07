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
    /// Boot Mixin eagerly (`DECAF_MIXIN_BOOTSTRAP=eager`), as before the bootstrap could be
    /// skipped. The skip tests compare a launch with this on and off.
    eager: std::cell::Cell<bool>,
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
            eager: std::cell::Cell::new(false),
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
        let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
            .current_dir(cwd)
            .env("TMPDIR", &self.tmp)
            .env("DECAF_JVM_OPTS", opts)
            .env(
                "DECAF_MIXIN_BOOTSTRAP",
                if self.eager.get() { "eager" } else { "lazy" },
            )
            .args(["run", "--kind", stage, "--cp"])
            .arg(class_path(parent))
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

/// H7 adversarial round: the Collective shape. A plugin's `shouldApplyMixin` sets state (on
/// Fabric, Collective's reads its config and initializes three `DuskConfig` classes), but the
/// config's one mixin targets the game, so it is left to H5a and Mixin never asks the plugin.
/// The JVM's state is then not Fabric's, and the load of the class the interpreted plugin
/// set stays counted although the JVM reran the plugin's `onLoad`.
#[test]
fn plugin_state_counts_while_a_mixin_is_left_to_h5a() {
    let work = work("plugin-state");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(&[
        (
            "demo/State.java",
            "package demo; public class State { public static String LOADED; public static String ASKED; }",
        ),
        (
            "demo/Main.java",
            r#"package demo;
public class Main {
    public static void run() {
        if (!"loaded demo.mixin".equals(State.LOADED)) throw new AssertionError("onLoad: " + State.LOADED);
        // Fabric asks the plugin about GameMixin; Decaf left it to H5a, so nothing did.
        if (State.ASKED != null) throw new AssertionError("asked: " + State.ASKED);
    }
}"#,
        ),
        (
            "demo/SeePlugin.java",
            r#"package demo;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class SeePlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) { State.LOADED = "loaded " + mixinPackage; }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { State.ASKED = mixin; return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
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
        json!({"id":"statedemo","version":"1","mixins":["state.mixins.json"],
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
    assert_eq!(report["failed"], json!([]), "{report}");
    assert_eq!(report["mixin"]["left_to_h5a"], 1, "{report}");
    assert!(
        report["unknown_host_calls"]
            .to_string()
            .contains("demo/State#<load>()V"),
        "{report}"
    );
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
            json!({"id":"early","version":"1","mixins":["early.mixins.json"],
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
            json!({"id":"early","version":"1","mixins":["early.mixins.json"],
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
        json!({"id":"libmix","version":"1","mixins":["lib.mixins.json"],"entrypoints":{"main":["lib.Use::run"]}}),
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
        json!({"id":"mcpkg","version":"1","mixins":["own.mixins.json"],"entrypoints":{"main":["own.Use::run"]}}),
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
        json!({"id":"fapi","version":"1","mixins":["fapi.mixins.json"],"entrypoints":{"main":["demo.Observe::run"]}}),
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

/// A mod nests a newer MixinExtras. Fabric resolves `mixinextras` like any mod id, so the
/// newest copy would run; the host runs only 0.5.4, so the launch is refused.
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
            json!({"id":"mxuser","version":"1","depends":{"mixinextras":depends},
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
        assert!(report.to_string().contains("MixinExtras 0.5.4"), "{report}");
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
        json!({"id":"target","version":"1","entrypoints":{"main":["demo.Observe::run"]}}),
        &["demo/Target", "demo/Observe"],
        vec![],
    );
    let mut jars = vec![target];
    for id in ["aaa", "zzz"] {
        let config = format!("{id}.mixins.json");
        jars.push(rt.jar(
            &format!("{id}.jar"),
            json!({"id":id,"version":"1","mixins":[config.clone()]}),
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
        json!({"id":"target","version":"1","entrypoints":{"main":["demo.Observe::run"]}}),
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
                json!({"id":"mixer","version":"1","depends":{"target":"*"},"mixins":["m.mixins.json"]}),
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
        json!({"id":"par","version":"1","mixins":["par.mixins.json"],"entrypoints":{"main":["demo.Use::run"]}}),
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
        json!({"id":"sbx","version":"1","mixins":["sbx.mixins.json"],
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
    // Whatever the sandbox answers, it is not the real file.
    assert_ne!(
        woven["bridge_refusals"].to_string() + &woven["unknown_host_calls"].to_string(),
        "[][]",
        "{woven}"
    );
}

/// A plugin's `shouldApplyMixin` decides from a counted call: which mixins apply is unknown,
/// so every class a kept mixin targets counts on every load.
///
/// The decision reads the clock: `new Date()` is counted and `getTime()` answers the counted
/// neutral 0, a primitive the plugin can compare. (It used to compare `Integer.getInteger`'s
/// counted `null`; since #705 a counted reference result is a placeholder that is refused where
/// it crosses to Java, which `plugin_decision_from_a_placeholder_refuses_the_selection` checks.)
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
            &plugin("", r#"return new java.util.Date().getTime() != 0;"#),
        ),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    let jar = rt.jar(
        "cp.jar",
        json!({"id":"cp","version":"1","mixins":["cp.mixins.json"],"entrypoints":{"main":["demo.Observe::run"]}}),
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
            .contains("java/util/Date#<init>()V"),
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
                r#"return Integer.getInteger("java.specification.version") != null;"#,
            ),
        ),
        ("demo/mixin/OnlyMixin.java", COUNT_MIXIN),
    ]);
    let jar = rt.jar(
        "cp.jar",
        json!({"id":"cp","version":"1","mixins":["cp.mixins.json"],"entrypoints":{"main":["demo.Observe::run"]}}),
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
        json!({"id":"target","version":"1","entrypoints":{"main":["demo.Use::run"]}}),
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
                json!({"id": id, "version":"1","depends":{"target":"*"},"mixins":[config.clone()]}),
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
            json!({"id":"shadow","version":"1","mixins":["shadow.mixins.json"],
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
            json!({"id":"par","version":"1","mixins":["par.mixins.json"],"entrypoints":stages}),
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
/// fail); Decaf runs only the builtin one, so the launch is refused.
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
    let nested = jar(
        json!({"schemaVersion":1,"id":"mixinextras","version":"0.4.1"}),
        vec![],
    );
    let modjar = rt.jar(
        "mx-breaks.jar",
        json!({"id":"mxuser","version":"1","depends":{"mixinextras":"*"},
               "breaks":{"mixinextras":">=0.5.0"},
               "jars":[{"file":"META-INF/jars/mixinextras-fabric-0.4.1.jar"}],
               "mixins":["mx.mixins.json"],"entrypoints":{"main":["mx.Use::run"]}}),
        &["mx/Use"],
        vec![
            (
                "mx.mixins.json",
                br#"{"required":true,"package":"mx.mixin","mixins":[]}"#.to_vec(),
            ),
            ("META-INF/jars/mixinextras-fabric-0.4.1.jar", nested),
        ],
    );
    let report = rt.launch(&[&modjar], "main", true, "");
    assert_eq!(report["verdict"], "refused", "{report}");
    assert!(
        report.to_string().contains("breaks mixinextras"),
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
        json!({"id":"sl","version":"1","mixins":["sl.mixins.json"],"entrypoints":{"main":["demo.Observe::run"]}}),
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
        json!({"id":"pr","version":"1","entrypoints":{"main":["demo.PlainRef::run"]}}),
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
    public static void provider() { out("provider=" + MixinService.getService().getClassProvider()); }
    public static void resource() {
        out("resource=" + MixinService.getService().getResourceAsStream("decaf/rt/Bridge.class"));
    }
    public static void transformer() {
        out("transformer=" + MixinEnvironment.getCurrentEnvironment().getActiveTransformer());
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
        "provider",
        "resource",
        "transformer",
        "node",
        "reader",
    ]
    .iter()
    .map(|s| (s.to_string(), json!([format!("demo.ModApi::{s}")])))
    .collect();
    rt.jar(
        file,
        json!({"id":"files","version":"1","mixins":["files.mixins.json"],"entrypoints":stages}),
        &[
            "demo/DebugT",
            "demo/mixin/DebugMixin",
            "demo/ExportT",
            "demo/mixin/ExportMixin",
            "demo/ArgsT",
            "demo/mixin/ArgsMixin",
            "demo/ModApi",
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

    // A counted member that answers a reference: H2 hands back a placeholder of its
    // declared type (`IClassProvider` an interface, `InputStream` an abstract class with no
    // state, `Object`), and the stage refuses at its first use, `String.valueOf` in the
    // probe's concatenation, naming the member. That refusal is raised for the stage guard,
    // not logged as a second count: the call was counted when it returned. (Before H2's
    // placeholders each was refused at its return, and that refusal logged.)
    for (stage, member) in [
        ("provider", "IMixinService#getClassProvider"),
        ("resource", "IMixinService#getResourceAsStream"),
        ("transformer", "MixinEnvironment#getActiveTransformer"),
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
        boolean alive = ((Thread) w).isAlive();
        Spin.STOP = true;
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
        json!({"id":"ducks","version":"1","mixins":["ducks.mixins.json"],"entrypoints":stages}),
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
/// boundary applies `Thread.start`'s own policy to that receiver: counted, never started. A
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
            assert_eq!(observed(&report), "alive=false", "{stage}: {report}");
            assert!(
                report["unknown_host_calls"]
                    .to_string()
                    .contains("java/lang/Thread#start()V"),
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

/// The runtime classes plus one generator from `sandbox/fixtures`, compiled into `work`.
fn generator_classes(work: &Work, libs: &[PathBuf], generator: &str) -> PathBuf {
    let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt");
    let sources: Vec<PathBuf> = ["", "sandbox"]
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
        .split("private static boolean parentFirst(String name)")
        .nth(1)
        .unwrap()
        .split("\n    }")
        .next()
        .unwrap();
    let prefixes: Vec<&str> = body
        .split("name.startsWith(\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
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
    public static void oshi() throws Exception {
        oshi.util.ExecutingCommand.runNative("touch oshi.txt");
        out("oshi=returned");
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
        out("pure=" + list + ints + json.length() + m30);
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
        "oshi",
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
        json!({"id":"libs","version":"1","entrypoints":entrypoints}),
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
        assert!(
            report["unknown_host_calls"].to_string().contains(member),
            "{stage}: {report}"
        );
        assert_eq!(files_under(&cwd), Vec::<String>::new(), "{stage}: {report}");
    }
    for (stage, member) in [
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
    assert_eq!(observed(&report), "pure=[a, b][1, 2, 3]71.0", "{report}");
    assert_eq!(report["unknown_host_calls"], json!([]), "{report}");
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
        json!({"id":"select","version":"1","entrypoints":{"order":["demo.Order::order"]}}),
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
        json!({"id":"future","version":"1","entrypoints":entrypoints}),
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
        json!({"id":"names","version":"1","mixins":["names.mixins.json"],"entrypoints":entrypoints}),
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
/// (architectury's), and counts once it has a field its calls could set.
#[test]
fn plugin_state_is_exact_per_plugin() {
    let work = work("plugin-state-per-jar");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let sources = |accept: &str, other_state: &str| {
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
public class SeePlugin implements IMixinConfigPlugin {{
    public void onLoad(String mixinPackage) {{ State.LOADED = "loaded " + mixinPackage; }}
    public String getRefMapperConfig() {{ return null; }}
    public boolean shouldApplyMixin(String target, String mixin) {{ return true; }}
    public void acceptTargets(Set<String> mine, Set<String> others) {{ {accept} }}
    public List<String> getMixins() {{ return null; }}
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {{}}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {{}}
}}"#
                ),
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
    public void acceptTargets(Set<String> mine, Set<String> others) {{}}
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
    // `otherdemo`'s own plugin is offered no mixin at all on HotSpot. With no static state
    // its load is exact anyway (architectury's plugin); with a field it may set, it counts.
    for (accept, exact, other_state) in [
        ("", true, ""),
        (
            "State.TARGETS = others.size();",
            false,
            "public static int SEEN; static { SEEN = 1; }",
        ),
    ] {
        let owned = sources(accept, other_state);
        let borrowed: Vec<(&str, &str)> = owned
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        rt.compile(&borrowed);
        let state = rt.jar(
            "state.jar",
            json!({"id":"statedemo","version":"1","mixins":["state.mixins.json"],
                   "entrypoints":{"main":["demo.Main::run"]}}),
            &[
                "demo/State",
                "demo/Target",
                "demo/Main",
                "demo/SeePlugin",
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
            json!({"id":"otherdemo","version":"1","mixins":["other.mixins.json"],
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

// ---- Skipping the Mixin bootstrap (docs/hotspot/mixin.md, "Skipping the bootstrap") ----

/// A mod with one mixin config whose only mixin targets the game (left to H5a, so Mixin is
/// given nothing), and entrypoints that ask Mixin things.
const SKIP_SOURCES: &[(&str, &str)] = &[
    (
        "skip/Plain.java",
        "package skip; public class Plain { public static int v() { return 7; } }",
    ),
    (
        "skip/Use.java",
        "package skip; public class Use { public static int v() { return Plain.v(); } }",
    ),
    (
        "skip/mixin/GameMixin.java",
        r#"package skip.mixin;
import org.spongepowered.asm.mixin.Mixin;
@Mixin(targets = "net.minecraft.server.MinecraftServer")
public class GameMixin {}"#,
    ),
    (
        "skip/mixin/LateMixin.java",
        r#"package skip.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(skip.Plain.class)
public class LateMixin {
    @Inject(method = "v()I", at = @At("HEAD"), cancellable = true)
    private static void v(CallbackInfoReturnable<Integer> cir) { cir.setReturnValue(42); }
}"#,
    ),
    (
        "skip/Quiet.java",
        r#"package skip; public class Quiet { public static void run() {
    throw new AssertionError("OBSERVED v=" + Use.v());
} }"#,
    ),
    // The Mixin API a mod can reach, none of it adding a config.
    (
        "skip/Api.java",
        r#"package skip;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.Mixins;
public class Api { public static void run() {
    var env = MixinEnvironment.getCurrentEnvironment();
    throw new AssertionError("OBSERVED phase=" + env.getPhase() + ",side=" + env.getSide()
            + ",unvisited=" + Mixins.getUnvisitedCount() + ",configs=" + Mixins.getConfigs().size()
            + ",v=" + Use.v());
} }"#,
    ),
    // A late config: its mixin applies to a class that has not loaded yet.
    (
        "skip/Late.java",
        r#"package skip;
public class Late { public static void run() {
    org.spongepowered.asm.mixin.Mixins.addConfiguration("skip.late.mixins.json");
    throw new AssertionError("OBSERVED v=" + Use.v());
} }"#,
    ),
    // A direct load of a class in a mixin package, which Mixin refuses.
    (
        "skip/Direct.java",
        r#"package skip; public class Direct { public static void run() throws Exception {
    throw new AssertionError("OBSERVED " + Class.forName("skip.mixin.GameMixin").getName());
} }"#,
    ),
];

fn skip_jar(
    rt: &Runtime,
    config: &str,
    classes: &[&str],
    extra: Vec<(&str, Vec<u8>)>,
    stages: &[(&str, &str)],
) -> PathBuf {
    let mut files = vec![("skip.mixins.json", config.as_bytes().to_vec())];
    files.extend(extra);
    let mut all = vec![
        "skip/Plain",
        "skip/Use",
        "skip/mixin/GameMixin",
        "skip/mixin/LateMixin",
        "skip/Quiet",
        "skip/Api",
        "skip/Late",
        "skip/Direct",
    ];
    all.extend(classes);
    let mut entrypoints = serde_json::Map::new();
    for (stage, class) in [
        ("quiet", "Quiet"),
        ("api", "Api"),
        ("late", "Late"),
        ("direct", "Direct"),
    ]
    .iter()
    .chain(stages)
    {
        entrypoints.insert(stage.to_string(), json!([format!("skip.{class}::run")]));
    }
    rt.jar(
        "skip.jar",
        json!({"id":"skip","version":"1","mixins":["skip.mixins.json"],"entrypoints":entrypoints}),
        &all,
        files,
    )
}

const SKIP_CONFIG: &str =
    r#"{"required":true,"minVersion":"0.8","package":"skip.mixin","mixins":["GameMixin"]}"#;
const SKIP_LATE: &[u8] =
    br#"{"required":true,"minVersion":"0.8","package":"skip.mixin","mixins":["LateMixin"]}"#;

/// The Mixin and ASM classes a launch's `-Xlog:class+load` file names.
fn mixin_classes_loaded(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|l| {
            l.contains(" org.spongepowered.asm.") || l.contains(" com.llamalad7.mixinextras.")
        })
        .map(str::to_owned)
        .collect()
}

/// Everything a mod can see of a launch is equal: the verdict, what it observed, every counted
/// call and every refusal. (The report's `mixin` object says which bootstrap ran.)
fn assert_same_answers(lazy: &Value, eager: &Value) {
    for key in [
        "verdict",
        "failed",
        "unknown_host_calls",
        "bridge_refusals",
        "refused_loads",
    ] {
        assert_eq!(lazy[key], eager[key], "{key}\nlazy: {lazy}\neager: {eager}");
    }
    assert_eq!(
        observed(lazy),
        observed(eager),
        "lazy: {lazy}\neager: {eager}"
    );
}

/// A pack whose configs weave nothing and name no plugin never boots Mixin: no Mixin, ASM or
/// MixinExtras class loads, the report says so, and every answer is the eager bootstrap's.
#[test]
fn a_pack_that_weaves_nothing_skips_the_bootstrap() {
    let work = work("skip");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(SKIP_SOURCES);
    let jar = skip_jar(&rt, SKIP_CONFIG, &[], vec![], &[]);
    let log = work.0.join("lazy.log");
    let lazy = rt.launch(
        &[&jar],
        "quiet",
        true,
        &format!("-Xlog:class+load:file={}", log.display()),
    );
    assert_eq!(observed(&lazy), "v=7", "{lazy}");
    assert_eq!(lazy["mixin"]["bootstrap"], "skipped", "{lazy}");
    assert_eq!(lazy["mixin"]["left_to_h5a"], 1, "{lazy}");
    assert_eq!(lazy["mixin"]["woven_classes"], 0, "{lazy}");
    assert_eq!(
        mixin_classes_loaded(&log),
        Vec::<String>::new(),
        "Mixin loaded: {lazy}"
    );

    rt.eager.set(true);
    let log = work.0.join("eager.log");
    let eager = rt.launch(
        &[&jar],
        "quiet",
        true,
        &format!("-Xlog:class+load:file={}", log.display()),
    );
    assert_eq!(eager["mixin"]["bootstrap"], "eager", "{eager}");
    assert!(mixin_classes_loaded(&log).len() > 100, "{eager}");
    assert_same_answers(&lazy, &eager);
    for key in [
        "mixins",
        "left_to_h5a",
        "unwoven_targets",
        "unwoven_library_targets",
        "config_order",
    ] {
        assert_eq!(lazy["mixin"][key], eager["mixin"][key], "{key}");
    }
}

/// A config that names a plugin keeps the bootstrap: the plugin's `onLoad` runs before the
/// first mod class loads, as on Fabric, even though the config's mixin targets the game.
#[test]
fn a_pack_with_a_plugin_keeps_the_bootstrap() {
    let work = work("skip-plugin");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let mut sources: Vec<(&str, String)> = SKIP_SOURCES
        .iter()
        .map(|(p, t)| (*p, t.to_string()))
        .collect();
    sources.push((
        "skip/Plug.java",
        plugin(r#"Flag.seen = "onLoad " + mixinPackage;"#, "return true;")
            .replace("package demo;", "package skip;"),
    ));
    sources.push((
        "skip/Flag.java",
        "package skip; public class Flag { public static String seen = \"never\"; }".into(),
    ));
    sources.push((
        "skip/Seen.java",
        r#"package skip; public class Seen { public static void run() {
    throw new AssertionError("OBSERVED " + Flag.seen);
} }"#
            .into(),
    ));
    let refs: Vec<(&str, &str)> = sources.iter().map(|(p, t)| (*p, t.as_str())).collect();
    rt.compile(&refs);
    let config = r#"{"required":true,"minVersion":"0.8","package":"skip.mixin","plugin":"skip.Plug","mixins":["GameMixin"]}"#;
    let jar = skip_jar(
        &rt,
        config,
        &["skip/Plug", "skip/Flag", "skip/Seen"],
        vec![],
        &[("seen", "Seen")],
    );
    let log = work.0.join("plugin.log");
    let report = rt.launch(
        &[&jar],
        "seen",
        true,
        &format!("-Xlog:class+load:file={}", log.display()),
    );
    assert_eq!(report["mixin"]["bootstrap"], "eager", "{report}");
    assert_eq!(observed(&report), "onLoad skip.mixin", "{report}");
    assert!(mixin_classes_loaded(&log).len() > 100, "{report}");
}

/// A mod that calls the Mixin API after the bootstrap was skipped is answered exactly as after
/// an eager bootstrap, because naming a Mixin class boots it first; the report says it booted
/// late. A late `Mixins.addConfiguration` still weaves a class that loads afterwards, and a
/// direct load of a class in a mixin package is refused as real Mixin refuses it.
#[test]
fn mixin_api_after_a_skipped_bootstrap_answers_as_eager() {
    let work = work("skip-api");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(SKIP_SOURCES);
    let jar = skip_jar(
        &rt,
        SKIP_CONFIG,
        &[],
        vec![("skip.late.mixins.json", SKIP_LATE.to_vec())],
        &[],
    );
    for (stage, expect) in [("api", "v=7"), ("late", "v=42"), ("direct", "")] {
        rt.eager.set(false);
        let lazy = rt.launch(&[&jar], stage, true, "");
        rt.eager.set(true);
        let eager = rt.launch(&[&jar], stage, true, "");
        assert_same_answers(&lazy, &eager);
        assert_eq!(eager["mixin"]["bootstrap"], "eager", "{stage}: {eager}");
        assert_eq!(lazy["mixin"]["bootstrap"], "lazy", "{stage}: {lazy}");
        assert!(
            observed(&lazy).ends_with(expect),
            "{stage}: expected ...{expect}: {lazy}"
        );
        // The late boot counts nothing the eager one did not.
        assert_eq!(
            lazy["mixin"]["woven_classes"], eager["mixin"]["woven_classes"],
            "{stage}"
        );
    }
    // The direct load really was refused (not silently allowed): the same on both.
    rt.eager.set(false);
    let direct = rt.launch(&[&jar], "direct", true, "");
    assert_eq!(observed(&direct), "", "{direct}");
    assert_ne!(direct["failed"], json!([]), "{direct}");
}

// ---- Fix round: loader handles, the config allow-list and the trailing-dot package ----------

const MIXIN_ENV: &str = "org.spongepowered.asm.mixin.MixinEnvironment";
const GSON: &str = "com.google.gson.Gson";

/// Every way a mod can reach the parent loader's Mixin classes without asking the mod loader:
/// each takes a loader handle some other way, loads `MixinEnvironment` and reads the
/// environment. Eager Mixin answers; a skipped bootstrap must answer the same, or count.
fn route_sources() -> Vec<(String, String, String)> {
    let gson = format!("{GSON}.class");
    let exporter = "org.spongepowered.asm.mixin.transformer.ext.extensions.ExtensionClassExporter";
    let routes: Vec<(&str, String)> = vec![
        (
            "RouteClass",
            format!("Class<?> c = {gson}.getClassLoader().loadClass(\"{MIXIN_ENV}\");"),
        ),
        (
            "RouteModule",
            format!("Class<?> c = {gson}.getModule().getClassLoader().loadClass(\"{MIXIN_ENV}\");"),
        ),
        (
            "RouteDomain",
            format!(
                "Class<?> c = {gson}.getProtectionDomain().getClassLoader().loadClass(\"{MIXIN_ENV}\");"
            ),
        ),
        (
            "RouteContext",
            format!(
                "Class<?> c = Thread.currentThread().getContextClassLoader().loadClass(\"{MIXIN_ENV}\");"
            ),
        ),
        (
            "RouteForName",
            format!("Class<?> c = Class.forName(\"{MIXIN_ENV}\", false, {gson}.getClassLoader());"),
        ),
        (
            "RouteSystem",
            format!("Class<?> c = ClassLoader.getSystemClassLoader().loadClass(\"{MIXIN_ENV}\");"),
        ),
        (
            "RouteUrl",
            format!(
                "Class<?> c = new java.net.URLClassLoader(new java.net.URL[0]).loadClass(\"{MIXIN_ENV}\");"
            ),
        ),
        (
            "RouteSub",
            format!("Class<?> c = new ClassLoader() {{}}.loadClass(\"{MIXIN_ENV}\");"),
        ),
        (
            "RouteLookup",
            format!(
                "Class<?> c = java.lang.invoke.MethodHandles.lookup().in({gson}).findClass(\"{MIXIN_ENV}\");"
            ),
        ),
        (
            "RouteLog4j",
            format!(
                "Class<?> c = org.apache.logging.log4j.util.LoaderUtil.getThreadContextClassLoader().loadClass(\"{MIXIN_ENV}\");"
            ),
        ),
        (
            "RouteNetty",
            format!(
                "Class<?> c = io.netty.util.internal.PlatformDependent.getSystemClassLoader().loadClass(\"{MIXIN_ENV}\");"
            ),
        ),
        (
            "RouteExporter",
            format!(
                "{gson}.getClassLoader().loadClass(\"{exporter}\"); Class<?> c = {gson}.getClassLoader().loadClass(\"{MIXIN_ENV}\");"
            ),
        ),
    ];
    routes
        .into_iter()
        .map(|(class, statement)| {
            let text = format!(
                "package skip; public class {class} {{ public static void run() throws Throwable {{\n    {statement}\n    Object env = c.getMethod(\"getCurrentEnvironment\").invoke(null);\n    throw new AssertionError(\"OBSERVED \" + env);\n}} }}"
            );
            (format!("skip/{class}.java"), text, class.to_string())
        })
        .collect()
}

/// The parent-loader routes. Taking a handle to any loader but the mod loader boots Mixin (the
/// report says "lazy"); the routes that cannot reach it at all (a loader the policy refuses or
/// counts) fail the same way on both. Whatever the route, a skipped bootstrap and an eager one
/// give the mod and the report the same answers.
#[test]
fn every_route_to_the_parent_loader_answers_as_eager() {
    let work = work("skip-routes");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    let Some(extra) = game_libs(&rt.libs) else {
        return;
    };
    let routes = route_sources();
    let mut sources: Vec<(&str, String)> = SKIP_SOURCES
        .iter()
        .map(|(p, t)| (*p, t.to_string()))
        .collect();
    for (path, text, _) in &routes {
        sources.push((path.as_str(), text.clone()));
    }
    let refs: Vec<(&str, &str)> = sources.iter().map(|(p, t)| (*p, t.as_str())).collect();
    rt.compile_with(&refs, &extra);
    let mut classes: Vec<String> = routes
        .iter()
        .map(|(_, _, class)| format!("skip/{class}"))
        .collect();
    classes.push("skip/RouteSub$1".into());
    let classes: Vec<&str> = classes.iter().map(String::as_str).collect();
    let stages: Vec<(String, String)> = routes
        .iter()
        .map(|(_, _, class)| (class.to_lowercase(), class.clone()))
        .collect();
    let stages: Vec<(&str, &str)> = stages
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let jar = skip_jar(&rt, SKIP_CONFIG, &classes, vec![], &stages);
    let mut reached = 0;
    for (stage, class) in &stages {
        rt.eager.set(false);
        let lazy = rt.launch_with(&work.0, &[&jar], stage, &extra, "");
        rt.eager.set(true);
        let eager = rt.launch_with(&work.0, &[&jar], stage, &extra, "");
        assert_same_answers(&lazy, &eager);
        eprintln!(
            "route {class}: eager observed {:?}, lazy bootstrap {}",
            observed(&eager),
            lazy["mixin"]["bootstrap"]
        );
        if observed(&eager).is_empty() {
            // Not a route to Mixin at all: refused or counted before it got there, as eager.
            continue;
        }
        reached += 1;
        assert!(
            observed(&lazy) == observed(&eager) && lazy["mixin"]["bootstrap"] != "skipped",
            "{class}: a route that reached Mixin left the bootstrap skipped: {lazy}"
        );
    }
    assert!(
        reached >= 3,
        "the routes were all refused before reaching Mixin: fixture is vacuous"
    );
}

fn config_with(extra: &str) -> String {
    format!(
        r#"{{"required":true,"minVersion":"0.8","package":"skip.mixin","mixins":["GameMixin"],{extra}}}"#
    )
}

/// Every key off the allow-list, and every allowed key with the wrong JSON type, keeps the
/// bootstrap: real Mixin selects (or refuses) the config exactly as before.
#[test]
fn a_config_off_the_allow_list_keeps_the_bootstrap() {
    let work = work("skip-allow");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(SKIP_SOURCES);
    let off = [
        (
            "injectionPoints",
            config_with(r#""injectors":{"defaultRequire":1,"injectionPoints":["skip.Plain"]}"#),
        ),
        (
            "dynamicSelectors",
            config_with(r#""injectors":{"dynamicSelectors":["skip.Plain"]}"#),
        ),
        (
            "refmapWrapper",
            config_with(r#""refmapWrapper":"skip.Plain""#),
        ),
        ("target", config_with(r#""target":"@env(DEFAULT)""#)),
        ("parent", config_with(r#""parent":"skip.mixins.json""#)),
        (
            "requiredFeatures",
            config_with(r#""requiredFeatures":["nothing"]"#),
        ),
        ("unknown", config_with(r#""bogus":1"#)),
        ("verbose", config_with(r#""verbose":true"#)),
        (
            "overwrites",
            config_with(r#""overwrites":{"conformVisibility":true}"#),
        ),
        ("mixinPriority", config_with(r#""mixinPriority":10"#)),
        // Malformed: Mixin's Gson rejects each, so eager refuses the launch. A skip must not hide it.
        (
            "mixins entry",
            r#"{"required":true,"minVersion":"0.8","package":"skip.mixin","mixins":[{}]}"#.into(),
        ),
        ("priority string", config_with(r#""priority":"bad""#)),
        ("target object", config_with(r#""target":{}"#)),
        ("injectors string", config_with(r#""injectors":"bad""#)),
        ("overwrites string", config_with(r#""overwrites":"bad""#)),
        (
            "required object",
            r#"{"required":{},"minVersion":"0.8","package":"skip.mixin","mixins":["GameMixin"]}"#
                .into(),
        ),
    ];
    for (label, config) in off {
        let jar = skip_jar(&rt, &config, &[], vec![], &[]);
        rt.eager.set(false);
        let default = rt.launch(&[&jar], "quiet", true, "");
        rt.eager.set(true);
        let eager = rt.launch(&[&jar], "quiet", true, "");
        assert_ne!(
            default["mixin"]["bootstrap"], "skipped",
            "{label}: {default}"
        );
        assert_same_answers(&default, &eager);
    }
}

/// The allowed keys, with their right types and a package that ends in a dot, still skip; the
/// dotted package is normalised as Mixin does, so a direct load of one of its classes is
/// refused exactly as under an eager bootstrap (it used to be silent when skipped).
#[test]
fn allowed_keys_skip_and_a_trailing_dot_package_still_refuses_a_direct_load() {
    let work = work("skip-dot");
    let Some(rt) = Runtime::new(&work) else {
        return;
    };
    rt.compile(SKIP_SOURCES);
    let config = r#"{"required":false,"minVersion":"0.8","compatibilityLevel":"JAVA_17","package":"skip.mixin.","mixins":["GameMixin"],"client":[],"server":[],"refmap":"skip.refmap.json","priority":900,"injectors":{"defaultRequire":1}}"#;
    let jar = skip_jar(&rt, config, &[], vec![], &[]);
    rt.eager.set(false);
    let lazy = rt.launch(&[&jar], "quiet", true, "");
    assert_eq!(lazy["mixin"]["bootstrap"], "skipped", "{lazy}");
    assert_eq!(observed(&lazy), "v=7", "{lazy}");
    for stage in ["direct", "quiet"] {
        rt.eager.set(false);
        let lazy = rt.launch(&[&jar], stage, true, "");
        rt.eager.set(true);
        let eager = rt.launch(&[&jar], stage, true, "");
        assert_same_answers(&lazy, &eager);
    }
    rt.eager.set(false);
    let direct = rt.launch(&[&jar], "direct", true, "");
    assert_eq!(
        observed(&direct),
        "",
        "the direct load must be refused: {direct}"
    );
    assert_ne!(direct["failed"], json!([]), "{direct}");
}

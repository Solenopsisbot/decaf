//! Round 20: the interpreter applies no mixin injector to a mod class (review19 item 6).
//!
//! The production path (`execute_with_budget`, as `prepare_jar`/`run_prepared` and the
//! `--parity-facts` CLI run a jar) runs a mod class's own bytecode, unwoven: a `@Redirect`,
//! `@Inject` or `@ModifyArg` a selected config aims at it never runs. So the first time such a
//! class initialises, the launch counts `<mixin config…>` on it, or refuses when a config naming
//! it is `required` (the game never runs the class without the mixin). These tests build the jars
//! with javac and run them on that path: the jar's own config, another jar's config (handed in
//! through `pack_mixin_targets`, as `start_pack_interpreted` does), a `required` config, a
//! string target on a nested class, an accessor-only mixin (no injector: Mixin generates its
//! members and the interpreter runs them itself), and a config plugin that rejects or accepts the
//! mixin.

use super::*;
use std::io::Write as _;

/// Compile-time stubs (never packaged). Every source ends in code, not a bare `}` line.
const STUBS: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer.java",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "demoprobe/Probe.java",
        "package demoprobe; public final class Probe { public static void mark(String s, int v) {} }",
    ),
    (
        "org/spongepowered/asm/mixin/Mixin.java",
        "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.TYPE) public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
    ),
    (
        "org/spongepowered/asm/mixin/gen/Accessor.java",
        "package org.spongepowered.asm.mixin.gen; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Accessor { String value() default \"\"; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/At.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target({}) public @interface At { String value() default \"\"; String target() default \"\"; int ordinal() default -1; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/Redirect.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Redirect { String[] method(); At at(); }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/Inject.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Inject { String[] method(); At[] at(); boolean cancellable() default false; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/callback/CallbackInfo.java",
        "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfo { public void cancel() {} }",
    ),
    (
        "org/objectweb/asm/tree/ClassNode.java",
        "package org.objectweb.asm.tree; public class ClassNode { }",
    ),
    (
        "org/spongepowered/asm/mixin/extensibility/IMixinInfo.java",
        "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo { }",
    ),
];

/// The mod: its entrypoint runs `T.go()` twice; `T` reads its nested `T.Inner`, and `U` only
/// through an accessor-only mixin's member.
const MAIN: &str = "package demo;
public final class M implements net.fabricmc.api.ModInitializer {
  public void onInitialize() { T.go(); T.go(); demo.mx.UAcc.getN(); } }
";
const T: &str = "package demo;
import demoprobe.Probe;
public final class T {
  static int three00() { return 300; }
  static final class Inner { static int seven() { return 7; } }
  public static void go() { Probe.mark(\"rd\", three00()); Probe.mark(\"inner\", Inner.seven()); } }
";
const U: &str = "package demo; public final class U { static int n = 5; }";

/// The jar's own mixins: a `@Redirect` and an `@Inject` on `T`, a string target on `T$Inner`, and
/// an accessor-only mixin on `U`.
const T_MIXIN: &str = "package demo.mx;
import demoprobe.Probe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(demo.T.class)
public abstract class TMixin {
  @Redirect(method = \"go()V\", at = @At(value = \"INVOKE\", target = \"Ldemo/T;three00()I\"))
  private static int rd() { return 11; }
  @Inject(method = \"go()V\", at = @At(\"HEAD\"))
  private static void head(CallbackInfo ci) { Probe.mark(\"head\", 1); } }
";
const INNER_MIXIN: &str = "package demo.mx;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"demo.T$Inner\")
public abstract class InnerMixin {
  @Redirect(method = \"seven()I\", at = @At(value = \"INVOKE\", target = \"Ljava/lang/Math;abs(I)I\"))
  private static int abs(int v) { return v; } }
";
const U_ACC: &str = "package demo.mx;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
@Mixin(demo.U.class)
public interface UAcc {
  @Accessor(\"n\") static int getN() { throw new AssertionError(); } }
";

/// Another mod's mixin on `demo.T` (its jar depends on the first).
const B_MAIN: &str = "package other; public final class B implements net.fabricmc.api.ModInitializer { public void onInitialize() {} }";
const B_MIXIN: &str = "package other.mx;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
@Mixin(demo.T.class)
public abstract class BMixin {
  @Redirect(method = \"go()V\", at = @At(value = \"INVOKE\", target = \"Ldemo/T;three00()I\"))
  private static int rd() { return 13; } }
";

/// A config plugin evaluating `answer` in `shouldApplyMixin` for every mixin.
fn plugin(answer: impl std::fmt::Display) -> String {
    format!(
        "package demo.mx;
import java.util.List;
import java.util.Set;
public final class Plugin {{
  public void onLoad(String pkg) {{ }}
  public String getRefMapperConfig() {{ return null; }}
  public boolean shouldApplyMixin(String target, String mixin) {{ return {answer}; }}
  public void acceptTargets(Set<String> mine, Set<String> others) {{ }}
  public List<String> getMixins() {{ return null; }}
  public void preApply(String t, org.objectweb.asm.tree.ClassNode n, String m, org.spongepowered.asm.mixin.extensibility.IMixinInfo i) {{ }}
  public void postApply(String t, org.objectweb.asm.tree.ClassNode n, String m, org.spongepowered.asm.mixin.extensibility.IMixinInfo i) {{ }} }}
"
    )
}

fn javac() -> std::path::PathBuf {
    std::env::var_os("JAVA_HOME")
        .map(|home| std::path::PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into())
}

fn compile(out: &std::path::Path, classpath: &[&std::path::Path], sources: &[std::path::PathBuf]) {
    let mut command = std::process::Command::new(javac());
    command.args(["--release", "17", "-nowarn", "-d"]).arg(out);
    if !classpath.is_empty() {
        command
            .arg("-cp")
            .arg(std::env::join_paths(classpath).unwrap());
    }
    let status = command.args(sources).status().expect("javac runs");
    assert!(status.success(), "javac failed");
}

/// Build a jar of `sources` (compiled against the stubs and `classpath`) and `resources`; hand
/// back the jar and its class directory (for a dependent jar's classpath). `root` is removed by
/// the caller.
fn build(
    root: &std::path::Path,
    tag: &str,
    sources: &[(&str, &str)],
    resources: &[(&str, &str)],
    classpath: &[&std::path::Path],
) -> (NativeJar, std::path::PathBuf) {
    let root = root.join(tag);
    let write = |base: &std::path::Path, relative: &str, source: &str| {
        let path = base.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, source).unwrap();
        path
    };
    let stubs = STUBS
        .iter()
        .map(|(path, source)| write(&root.join("stub-src"), path, source))
        .collect::<Vec<_>>();
    compile(&root.join("stubs"), &[], &stubs);
    let paths = sources
        .iter()
        .map(|(path, source)| write(&root.join("src"), path, source))
        .collect::<Vec<_>>();
    let stubs = root.join("stubs");
    let mut full = vec![stubs.as_path()];
    full.extend_from_slice(classpath);
    let classes = root.join("classes");
    compile(&classes, &full, &paths);
    let jar_path = root.join(format!("{tag}.jar"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&jar_path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for (name, body) in resources {
        zip.start_file(*name, options).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    let mut pending = vec![classes.clone()];
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    for file in files {
        let relative = file.strip_prefix(&classes).unwrap().to_string_lossy();
        zip.start_file(relative.replace('\\', "/"), options)
            .unwrap();
        zip.write_all(&std::fs::read(&file).unwrap()).unwrap();
    }
    zip.finish().unwrap();
    (NativeJar::from_path(&jar_path).unwrap(), classes)
}

fn fabric_mod(id: &str, entry: &str, config: Option<&str>, depends: Option<&str>) -> String {
    let mixins = config.map_or(String::new(), |config| {
        format!(",\"mixins\":[\"{config}\"]")
    });
    let depends = depends.map_or(String::new(), |id| {
        format!(",\"depends\":{{\"{id}\":\"*\"}}")
    });
    format!(
        "{{\"schemaVersion\":1,\"id\":\"{id}\",\"version\":\"1.0\",\"entrypoints\":{{\"main\":[\"{entry}\"]}}{mixins}{depends}}}"
    )
}

/// The first mod's jar: `mixins` (simple names in `demo.mx`, with their sources) listed in
/// `za.mixins.json`, `required` as given, with `plugin` as its config plugin.
fn mod_a(
    root: &std::path::Path,
    tag: &str,
    mixins: &[(&str, &str)],
    required: bool,
    plugin: Option<&str>,
) -> (NativeJar, std::path::PathBuf) {
    let mut sources = vec![
        ("demo/M.java", MAIN),
        ("demo/T.java", T),
        ("demo/U.java", U),
    ];
    // `UAcc` is always compiled (the entrypoint calls it); only listed when named.
    sources.push(("demo/mx/UAcc.java", U_ACC));
    let paths = mixins
        .iter()
        .map(|(name, _)| format!("demo/mx/{name}.java"))
        .collect::<Vec<_>>();
    for ((name, source), path) in mixins.iter().zip(&paths) {
        if *name != "UAcc" {
            sources.push((path.as_str(), source));
        }
    }
    if let Some(plugin) = plugin {
        sources.push(("demo/mx/Plugin.java", plugin));
    }
    let names = mixins
        .iter()
        .map(|(name, _)| format!("\"{name}\""))
        .collect::<Vec<_>>()
        .join(",");
    let plugin = plugin.map_or(String::new(), |_| ",\"plugin\":\"demo.mx.Plugin\"".into());
    let config =
        format!("{{\"required\":{required},\"package\":\"demo.mx\",\"mixins\":[{names}]{plugin}}}");
    let fabric = fabric_mod(
        "za",
        "demo.M",
        (!mixins.is_empty()).then_some("za.mixins.json"),
        None,
    );
    let mut resources = vec![("fabric.mod.json", fabric.as_str())];
    if !mixins.is_empty() {
        resources.push(("za.mixins.json", config.as_str()));
    }
    build(root, tag, &sources, &resources, &[])
}

/// Run the jar's `main` entrypoint as the production path does, with `pack` (another jar's
/// selected mixin targets) handed in.
fn run(
    jar: &NativeJar,
    pack: BTreeMap<String, Vec<(String, bool)>>,
) -> (StdHost, Result<(), NativeError>) {
    let mut host = jar
        .try_seed_host(StdHost::new())
        .unwrap()
        .with_pack_mixin_targets(pack);
    let budget = ExecutionBudget::within(std::time::Duration::from_secs(60));
    let result = jar
        .execute_with_budget("demo.M", None, "main", &mut host, &budget)
        .map(|_| ());
    (host, result)
}

/// The `<mixin …>` counts, as `(class, name, count)`.
fn mixin_counts(host: &StdHost) -> Vec<(String, usize)> {
    host.unknown_host_calls()
        .into_iter()
        .filter(|(call, _)| call.contains("#<mixin "))
        .collect()
}

/// What `T.go()` and `T.Inner.seven()` passed to `Probe.mark`, in order.
fn marks(host: &StdHost) -> Vec<(String, i32)> {
    host.invocations()
        .iter()
        .filter(|call| call.method.owner == "demoprobe/Probe")
        .map(|call| match call.args.as_slice() {
            [Value::Ref(Some(mark)), Value::Int(value)] => (mark.clone(), *value),
            other => (format!("{other:?}"), -1),
        })
        .collect()
}

fn scratch(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "horizon-native-java-unapplied-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    root
}

/// The jar's own config: `T` and `T$Inner` (a string target on a nested class) are counted once
/// each however often they run, and run unwoven (no `head` mark, `rd` answers 300). `U`, which
/// only an accessor-only mixin targets, is not counted.
#[test]
fn r20_own_jar_mixin_target_is_counted_once() {
    let root = scratch("own");
    let (jar, _) = mod_a(
        &root,
        "a",
        &[
            ("TMixin", T_MIXIN),
            ("InnerMixin", INNER_MIXIN),
            ("UAcc", U_ACC),
        ],
        false,
        None,
    );
    let (host, result) = run(&jar, BTreeMap::new());
    let _ = std::fs::remove_dir_all(&root);
    result.unwrap();
    assert_eq!(
        mixin_counts(&host),
        [
            ("demo/T#<mixin za.mixins.json>()V".to_owned(), 1),
            ("demo/T$Inner#<mixin za.mixins.json>()V".to_owned(), 1),
        ]
    );
    assert_eq!(
        marks(&host),
        [("rd", 300), ("inner", 7), ("rd", 300), ("inner", 7)].map(|(m, v)| (m.to_owned(), v))
    );
}

/// A `required` config naming a class the launch runs refuses it: the game never runs the class
/// without the mixin.
#[test]
fn r20_required_mixin_target_refuses() {
    let root = scratch("required");
    let (jar, _) = mod_a(&root, "a", &[("TMixin", T_MIXIN)], true, None);
    let (host, result) = run(&jar, BTreeMap::new());
    let _ = std::fs::remove_dir_all(&root);
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("demo.T is a target of required Mixin config za.mixins.json"),
        "{error}"
    );
    assert!(marks(&host).is_empty(), "{:?}", marks(&host));
}

/// Another jar's config: `pack_mixin_targets` finds the mod class it targets in the first jar,
/// and the first jar's launch counts it (or refuses, when that config is `required`).
#[test]
fn r20_cross_jar_mixin_target_is_counted() {
    let root = scratch("cross");
    let (a, a_classes) = mod_a(&root, "a", &[], false, None);
    for required in [false, true] {
        let config =
            format!("{{\"required\":{required},\"package\":\"other.mx\",\"mixins\":[\"BMixin\"]}}");
        let fabric = fabric_mod("zb", "other.B", Some("zb.mixins.json"), Some("za"));
        let (b, _) = build(
            &root,
            &format!("b-{required}"),
            &[("other/B.java", B_MAIN), ("other/mx/BMixin.java", B_MIXIN)],
            &[("fabric.mod.json", &fabric), ("zb.mixins.json", &config)],
            &[&a_classes],
        );
        let mut targets = pack_mixin_targets(&[&a, &b], MixinSide::Server);
        assert_eq!(
            targets[0],
            BTreeMap::from([(
                "demo/T".to_owned(),
                vec![("zb.mixins.json".to_owned(), required)]
            )])
        );
        assert!(targets[1].is_empty(), "{:?}", targets[1]);
        let (host, result) = run(&a, std::mem::take(&mut targets[0]));
        if required {
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("demo.T is a target of required Mixin config zb.mixins.json"),
                "{error}"
            );
        } else {
            result.unwrap();
            assert_eq!(
                mixin_counts(&host),
                [("demo/T#<mixin zb.mixins.json>()V".to_owned(), 1)]
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A config plugin that rejects the mixin keeps it off the target (not counted); one that
/// accepts it applies it (counted).
#[test]
fn r20_config_plugin_decides_the_mixin_target() {
    let root = scratch("plugin");
    for answer in [false, true] {
        let source = plugin(answer);
        let (jar, _) = mod_a(
            &root,
            &format!("a-{answer}"),
            &[("TMixin", T_MIXIN)],
            false,
            Some(&source),
        );
        let (host, result) = run(&jar, BTreeMap::new());
        result.unwrap();
        let expected = if answer {
            vec![("demo/T#<mixin za.mixins.json>()V".to_owned(), 1)]
        } else {
            Vec::new()
        };
        assert_eq!(mixin_counts(&host), expected, "plugin answers {answer}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A plugin can veto an otherwise invalid required mixin before target validation.
/// The decision is cached on both sides and recomputed after the primary jar is rehomed.
#[test]
fn isolated_plugin_planning_uses_launch_property_and_virtual_config() {
    let root = scratch("plugin-launch");
    let source = plugin(
        r#"!("za,, z".equals(System.getProperty("fabric.debug.loadLate"))
            && new java.io.File("/horizon/game/config/demo.conf").isFile()
            && new java.io.File("/horizon/game/config/mod/a.json").isFile()
            && !new java.io.File("/horizon/game/config/a.json").exists())"#,
    );
    let invalid = T_MIXIN.replace("class TMixin {", "class TMixin { public static int bad;");
    let (original, _) = mod_a(
        &root,
        "launch",
        &[("TMixin", &invalid)],
        true,
        Some(&source),
    );
    let check = |jar: &NativeJar, applies: bool| {
        for side in [MixinSide::Server, MixinSide::Client] {
            let failed = jar.failed_required_targets(side);
            assert_eq!(failed.contains_key("demo/T"), applies);
            assert_eq!(
                jar.cached_config_plugins(side).verdict(
                    "za.mixins.json",
                    "demo/mx/TMixin",
                    "demo/T"
                ),
                Some(applies)
            );
        }
    };
    check(&original, true);
    let mut configured = original.clone();
    let files = BTreeMap::from([
        ("demo.conf".to_owned(), "on".to_owned()),
        ("mod/a.json".to_owned(), "{}".to_owned()),
    ]);
    NativeJar::configure_fabric_plugins(
        std::iter::once(&mut configured),
        Some("za,, z"),
        &files,
        &Default::default(),
    );
    check(&configured, false);
    rehome_after_resolve(&mut configured, &mut StdHost::new());
    check(&configured, false);
    check(&original, true);
    let _ = std::fs::remove_dir_all(&root);
}

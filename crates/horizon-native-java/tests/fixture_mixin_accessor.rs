//! `@Accessor`/`@Invoker` members run natively.
//!
//! Real Mixin generates a getter, setter or forwarding call for each of these
//! members; the jar only holds the abstract interface method plus its
//! annotation. The fixture declares all three shapes against a target whose
//! field and method are private, so the run can only pass if the interpreter
//! applied the annexation contract instead of answering the interface's
//! default value.
//!
//! The target class stays in the jar here so the field and method bodies are
//! executable. A game-class target takes the same path: the field table is
//! receiver-keyed and a target outside the jar reaches the host, which is what
//! the second test pins.

#[path = "support/scratch.rs"]
mod scratch;

use horizon_native_java::{
    HostKind, HostRef, MixinAccessorKind, MixinSide, MixinSkipReason, NativeJar, StdHost, Value,
};
use std::{collections::BTreeMap, fs, io::Write, path::Path, process::Command};
use zip::write::SimpleFileOptions;

fn javac() -> std::path::PathBuf {
    std::env::var_os("JAVA_HOME")
        .map(|home| std::path::PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into())
}

fn files_under(root: &Path) -> Vec<std::path::PathBuf> {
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

fn build_jar(
    name: &str,
    sources: BTreeMap<&str, &str>,
    resources: &[(&str, &str)],
    excluded: &[&str],
) -> scratch::Scratch {
    let root = scratch::Scratch::new(&format!("mixin-accessor-{name}"));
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
    let status = Command::new(javac())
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
    for (path, body) in resources {
        zip.start_file(*path, SimpleFileOptions::default()).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    for class in files_under(&classes) {
        let entry = class
            .strip_prefix(&classes)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if excluded.contains(&entry.as_str()) {
            continue;
        }
        zip.start_file(entry, SimpleFileOptions::default()).unwrap();
        zip.write_all(&fs::read(class).unwrap()).unwrap();
    }
    zip.finish().unwrap();
    root.into_path(jar_path)
}

fn annotation_sources() -> BTreeMap<&'static str, &'static str> {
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
        "org/spongepowered/asm/mixin/gen/Accessor.java",
        r#"package org.spongepowered.asm.mixin.gen;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
public @interface Accessor { String value() default ""; }
"#,
    );
    sources.insert(
        "org/spongepowered/asm/mixin/gen/Invoker.java",
        r#"package org.spongepowered.asm.mixin.gen;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
public @interface Invoker { String value() default ""; }
"#,
    );
    sources
}

fn checks(host: &StdHost) -> BTreeMap<String, bool> {
    host.invocations()
        .iter()
        .filter(|invocation| {
            invocation.method.owner == "demoprobe/Probe" && invocation.method.name == "check"
        })
        .filter_map(|invocation| match invocation.args.as_slice() {
            [Value::Ref(Some(label)), Value::Int(flag)] => Some((label.clone(), *flag != 0)),
            _ => None,
        })
        .collect()
}

/// The same-jar target: the generated members must read and write the private
/// field and dispatch the private method.
#[test]
fn accessors_and_invokers_run_the_generated_contract() {
    let mut sources = annotation_sources();
    sources.insert(
        "demoprobe/Probe.java",
        r#"package demoprobe;
public final class Probe {
    public static void check(String label, boolean value) {}
}
"#,
    );
    sources.insert(
        "demoprobe/Target.java",
        r#"package demoprobe;
public class Target {
    private int value;
    private int twice(int argument) { return argument * 2; }
}
"#,
    );
    sources.insert(
        "demo/TargetAccessor.java",
        r#"package demo;
import demoprobe.Target;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(Target.class)
public interface TargetAccessor {
    @Accessor("value") int getValue();
    @Accessor("value") void setValue(int value);
    @Invoker("twice") int callTwice(int argument);
    @Accessor int getUnnamed(); // inferred from the method name: `unnamed`
}
"#,
    );
    sources.insert(
        "demoprobe/Main.java",
        r#"package demoprobe;
import demo.TargetAccessor;
public final class Main {
    public static void main() {
        Target target = new Target();
        TargetAccessor accessor = (TargetAccessor) target;
        accessor.setValue(7);
        Probe.check("getter", accessor.getValue() == 7);
        Probe.check("invoker", accessor.callTwice(3) == 6);
        Probe.check("inferred", accessor.getUnnamed() == 0);
    }
}
"#,
    );
    let jar_path = build_jar(
        "same-jar",
        sources,
        &[(
            "demo.mixins.json",
            r#"{"required":true,"package":"demo","mixins":["TargetAccessor"]}"#,
        )],
        &[
            "demoprobe/Probe.class",
            "org/spongepowered/asm/mixin/Mixin.class",
            "org/spongepowered/asm/mixin/gen/Accessor.class",
            "org/spongepowered/asm/mixin/gen/Invoker.class",
        ],
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();

    let plans = jar.mixin_accessor_plans();
    assert_eq!(plans.len(), 4, "{plans:?}");
    let targets: Vec<(&str, &str)> = plans
        .iter()
        .map(|plan| (plan.target.name.as_str(), plan.target.descriptor.as_str()))
        .collect();
    assert_eq!(
        targets,
        [
            ("twice", "(I)I"),
            ("unnamed", "I"),
            ("value", "I"),
            ("value", "I"),
        ]
    );
    assert_eq!(
        plans
            .iter()
            .map(|plan| plan.kind)
            .collect::<Vec<MixinAccessorKind>>(),
        [
            MixinAccessorKind::Invoker,
            MixinAccessorKind::Getter,
            MixinAccessorKind::Getter,
            MixinAccessorKind::Setter,
        ]
    );

    let weave = jar.plan_load_time_weave(MixinSide::Server);
    assert_eq!(weave.accessors.len(), 4);
    assert!(
        weave
            .skipped
            .iter()
            .all(|plan| plan.reason != MixinSkipReason::UnsupportedFamily),
        "accessor members are applied, not reported as generic mixin members: {:?}",
        weave.skipped
    );

    let mut host = StdHost::new();
    jar.execute("demoprobe.Main", Some("main"), "main", &mut host)
        .unwrap();
    assert_eq!(
        checks(&host),
        BTreeMap::from([
            ("getter".to_owned(), true),
            ("inferred".to_owned(), true),
            ("invoker".to_owned(), true),
        ])
    );
}

/// An accessor whose target is a game class: the field table is keyed by the
/// object marker, so a read answers the type's default and a write is visible
/// to the next read without needing the target's bytecode.
#[test]
fn game_class_accessor_reads_and_writes_the_receiver_field() {
    let mut sources = annotation_sources();
    // The game class is a compile-time stub only: it is excluded from the jar,
    // exactly like a real Minecraft target.
    sources.insert(
        "net/minecraft/world/entity/player/Player.java",
        r#"package net.minecraft.world.entity.player;
public class Player {}
"#,
    );
    sources.insert(
        "demoprobe/Probe.java",
        r#"package demoprobe;
public final class Probe {
    public static void check(String label, boolean value) {}
}
"#,
    );
    sources.insert(
        "demo/PlayerAccessor.java",
        r#"package demo;
import net.minecraft.world.entity.player.Player;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

@Mixin(Player.class)
public interface PlayerAccessor {
    @Accessor("walkSpeed") float getWalkSpeed();
    @Accessor("walkSpeed") void setWalkSpeed(float value);
}
"#,
    );
    // The object is a game `Player` (a host-side marker: the stub class is
    // not in the jar). The accessor keys the field by the target owner and
    // the receiver marker, so the read/write pair is the contract under test.
    // The cast passes because the jar's `@Mixin(Player.class)` accessor gives
    // `Player` that interface; a plain `Object` here would be the JVM's
    // `ClassCastException`.
    sources.insert(
        "demoprobe/Main.java",
        r#"package demoprobe;
import demo.PlayerAccessor;
public final class Main {
    public static void main() {
        Object player = PlayerFactory.create();
        PlayerAccessor accessor = (PlayerAccessor) player;
        Probe.check("default", accessor.getWalkSpeed() == 0.0f);
        accessor.setWalkSpeed(0.25f);
        Probe.check("roundtrip", accessor.getWalkSpeed() == 0.25f);
    }
}
"#,
    );
    sources.insert(
        "demoprobe/PlayerFactory.java",
        r#"package demoprobe;
public final class PlayerFactory {
    public static Object create() { return new net.minecraft.world.entity.player.Player(); }
}
"#,
    );
    let jar_path = build_jar(
        "game-target",
        sources,
        &[(
            "demo.mixins.json",
            r#"{"required":true,"package":"demo","mixins":["PlayerAccessor"]}"#,
        )],
        &[
            "demoprobe/Probe.class",
            "net/minecraft/world/entity/player/Player.class",
            "org/spongepowered/asm/mixin/Mixin.class",
            "org/spongepowered/asm/mixin/gen/Accessor.class",
            "org/spongepowered/asm/mixin/gen/Invoker.class",
        ],
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let mut host = StdHost::new();
    // The host owns the game object, so it hands the fixture a marker. The
    // field table is receiver-keyed, which is what the accessor reads.
    host = host.with_mod("demo", "1");
    jar.execute("demoprobe.Main", Some("main"), "main", &mut host)
        .unwrap();
    assert_eq!(
        checks(&host),
        BTreeMap::from([("default".to_owned(), true), ("roundtrip".to_owned(), true),])
    );
}

/// A `static` accessor and invoker in a Mixin interface carry a placeholder
/// body (`throw new AssertionError()`) because Java requires one; Mixin
/// replaces it. CreativeCore's `ArgumentTypeInfosAccessor.getByClass()` is this
/// shape against a game registry map. The run must take the generated
/// contract, not the placeholder, and the game map must keep its identity
/// across reads, as the one field it is.
#[test]
fn static_accessor_placeholder_body_is_replaced_by_the_generated_contract() {
    let mut sources = annotation_sources();
    sources.insert(
        "net/minecraft/commands/synchronization/ArgumentTypeInfos.java",
        r#"package net.minecraft.commands.synchronization;
public class ArgumentTypeInfos {}
"#,
    );
    sources.insert(
        "demoprobe/Probe.java",
        r#"package demoprobe;
public final class Probe {
    public static void check(String label, boolean value) {}
}
"#,
    );
    sources.insert(
        "demo/InfosAccessor.java",
        r#"package demo;
import java.util.Map;
import net.minecraft.commands.synchronization.ArgumentTypeInfos;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(ArgumentTypeInfos.class)
public interface InfosAccessor {
    @Accessor("BY_CLASS")
    static Map<Class<?>, Object> getByClass() { throw new AssertionError(); }
    @Invoker("bootstrap")
    static Object callBootstrap(Object registry) { throw new AssertionError(); }
}
"#,
    );
    sources.insert(
        "demoprobe/Main.java",
        r#"package demoprobe;
import demo.InfosAccessor;
import java.util.Map;
public final class Main {
    public static String staticInvokerOnly() { InfosAccessor.callBootstrap(null); return "invoked"; }
    public static void main() {
        Map<Class<?>, Object> first = InfosAccessor.getByClass();
        boolean map = first != null;
        first.put(String.class, "info");
        boolean sameMap = InfosAccessor.getByClass().get(String.class) == "info";
        // The omitted reporter is opaque: read the map before reporting.
        Probe.check("map", map);
        Probe.check("same-map", sameMap);
        InfosAccessor.callBootstrap(null);
        Probe.check("invoker", true);
    }
}
"#,
    );
    let jar_path = build_jar(
        "static-placeholder",
        sources,
        &[(
            "demo.mixins.json",
            r#"{"required":true,"package":"demo","mixins":["InfosAccessor"]}"#,
        )],
        &[
            "demoprobe/Probe.class",
            "net/minecraft/commands/synchronization/ArgumentTypeInfos.class",
            "org/spongepowered/asm/mixin/Mixin.class",
            "org/spongepowered/asm/mixin/gen/Accessor.class",
            "org/spongepowered/asm/mixin/gen/Invoker.class",
        ],
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let mut host = StdHost::new();
    let error = jar
        .execute("demoprobe.Main", Some("main"), "main", &mut host)
        .unwrap_err();
    assert!(
        matches!(error, horizon_native_java::NativeError::UnknownValueUsed { ref call }
        if call.name == "BY_CLASS"),
        "{error:?}"
    );
    assert!(checks(&host).is_empty());
    assert_eq!(host.unknown_host_call_count(), 1);
    let mut invoker_host = StdHost::new();
    let result = jar
        .invoke_method(
            "demoprobe/Main",
            "staticInvokerOnly",
            "()Ljava/lang/String;",
            None,
            &mut invoker_host,
        )
        .unwrap();
    assert_eq!(result, Value::Ref(Some("invoked".into())));
    assert_eq!(invoker_host.unknown_host_calls(), vec![("net/minecraft/commands/synchronization/ArgumentTypeInfos#bootstrap(Ljava/lang/Object;)Ljava/lang/Object;".into(), 1)]);
}

/// w1220 P5 re-check (R-P1-2): two host answers that do not go through the runtime's host-call
/// tail, a static `@Invoker` whose game target the host answers and a method reference to a
/// host-answered game static, still follow the hooked-answer rule: on a host that enforces it,
/// with the selected Mixins unsettled, each marks the file root with its target as the cause,
/// and nothing is counted. A host without the rule keeps the root known. Revert: answering
/// either through `self.host.invoke` again leaves its row known.
#[test]
fn host_answers_outside_the_call_tail_follow_the_hooked_rule() {
    let mut sources = annotation_sources();
    sources.insert(
        "net/minecraft/resources/Identifier.java",
        r#"package net.minecraft.resources;
public final class Identifier {
    public static Identifier fromNamespaceAndPath(String namespace, String path) { return null; }
}
"#,
    );
    // w1220 P5 re-check 2 (R1-P1-1): a game class the host builds itself, without counting, for
    // a constructor reference (`render_math.rs`: `PoseStack.<init>()V` on its own handle).
    sources.insert(
        "com/mojang/blaze3d/vertex/PoseStack.java",
        r#"package com.mojang.blaze3d.vertex;
public final class PoseStack {
    public PoseStack() {}
}
"#,
    );
    sources.insert(
        "demo/IdentifierInvoker.java",
        r#"package demo;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(Identifier.class)
public interface IdentifierInvoker {
    @Invoker("fromNamespaceAndPath")
    static Identifier callMake(String namespace, String path) { throw new AssertionError(); }
}
"#,
    );
    sources.insert(
        "demoprobe/Main.java",
        r#"package demoprobe;
import demo.IdentifierInvoker;
import com.mojang.blaze3d.vertex.PoseStack;
import java.util.function.BiFunction;
import java.util.function.Supplier;
import net.minecraft.resources.Identifier;
public final class Main {
    public static String viaInvoker() { IdentifierInvoker.callMake("demo", "x"); return "done"; }
    public static String viaReference() {
        BiFunction<String, String, Identifier> make = Identifier::fromNamespaceAndPath;
        make.apply("demo", "x");
        return "done";
    }
    public static String viaConstructorReference() {
        Supplier<PoseStack> make = PoseStack::new;
        make.get();
        return "done";
    }
}
"#,
    );
    let jar_path = build_jar(
        "hooked-host-answers",
        sources,
        &[(
            "demo.mixins.json",
            r#"{"required":true,"package":"demo","mixins":["IdentifierInvoker"]}"#,
        )],
        &[
            "com/mojang/blaze3d/vertex/PoseStack.class",
            "net/minecraft/resources/Identifier.class",
            "org/spongepowered/asm/mixin/Mixin.class",
            "org/spongepowered/asm/mixin/gen/Accessor.class",
            "org/spongepowered/asm/mixin/gen/Invoker.class",
        ],
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    // Revert proofs, each on its own: answering the static `@Invoker`, the static method
    // reference or the constructor reference without the note leaves that row's root known.
    for (method, expected) in [
        (
            "viaInvoker",
            ("net/minecraft/resources/Identifier", "fromNamespaceAndPath"),
        ),
        (
            "viaReference",
            ("net/minecraft/resources/Identifier", "fromNamespaceAndPath"),
        ),
        (
            "viaConstructorReference",
            ("com/mojang/blaze3d/vertex/PoseStack", "<init>"),
        ),
    ] {
        let run = |enforced: bool| {
            let mut host = StdHost::new();
            if enforced {
                host.enforce_game_mixin_hooks();
            }
            let result = jar
                .invoke_method(
                    "demoprobe/Main",
                    method,
                    "()Ljava/lang/String;",
                    None,
                    &mut host,
                )
                .unwrap();
            assert_eq!(result, Value::Ref(Some("done".into())), "{method}");
            assert_eq!(host.unknown_host_call_count(), 0, "{method}");
            host
        };
        let mut hooked = run(true);
        assert!(hooked.io_file_unknown("/"), "{method}");
        assert!(hooked.defer_file_epoch_past_selection(false), "{method}");
        let (cause, _) = hooked.deferred_file_epoch().unwrap();
        assert_eq!(
            (cause.owner.as_str(), cause.name.as_str()),
            expected,
            "{method}"
        );
        assert!(
            !run(false).io_file_unknown("/"),
            "{method}: no embedder rule"
        );
    }
}

/// w1220 P5 audit: the answers the runtime gives itself for a game member follow the
/// hooked-answer rule at each place they converge (`game_mixin_hooks.rs`,
/// `note_outside_answer`). On a host that enforces it, with the selected Mixins unsettled, each
/// row marks the file root with the expected cause and counts nothing; a host without the rule
/// keeps the root known. The rows: a model's answer for a game call site (`Optionull.orElse`,
/// `optionull.rs`) and its throw, a JDK call on a game `Class` constant directly and through a
/// method reference (`invoke_callback`), a JDK call on a game object the host made, a write to
/// a game static, and a jar class whose superclass or superinterface is a game class (its
/// `<clinit>`). Revert: removing one noting point leaves its rows' roots known, or names the
/// next point's cause instead.
#[test]
fn runtime_answers_of_game_members_follow_the_hooked_rule() {
    let mut sources = BTreeMap::new();
    sources.insert(
        "net/minecraft/Optionull.java",
        r#"package net.minecraft;
public final class Optionull {
    public static <T> T orElse(T t, T defaultObj) { return t; }
}
"#,
    );
    sources.insert(
        "net/minecraft/world/DemoThing.java",
        r#"package net.minecraft.world;
public final class DemoThing {
    public static int counter;
}
"#,
    );
    sources.insert(
        "net/minecraft/world/DemoBase.java",
        "package net.minecraft.world;\npublic class DemoBase {}\n",
    );
    sources.insert(
        "net/minecraft/world/DemoFace.java",
        "package net.minecraft.world;\npublic interface DemoFace {}\n",
    );
    sources.insert(
        "demoprobe/Sub.java",
        r#"package demoprobe;
public final class Sub extends net.minecraft.world.DemoBase {
    public static String touch() { return "done"; }
}
"#,
    );
    sources.insert(
        "demoprobe/Impl.java",
        r#"package demoprobe;
public final class Impl implements net.minecraft.world.DemoFace {
    public static String touch() { return "done"; }
}
"#,
    );
    sources.insert(
        "demoprobe/Main.java",
        r#"package demoprobe;
import java.util.function.Function;
import net.minecraft.Optionull;
import net.minecraft.world.DemoThing;
public final class Main {
    public static String viaModel() { Optionull.orElse("a", "b"); return "done"; }
    public static String viaModelThrow() {
        try {
            Optionull.orElse(null, null);
            return "missed";
        } catch (NullPointerException expected) {
            return "done";
        }
    }
    public static String viaClassValue() { DemoThing.class.getName(); return "done"; }
    public static String viaGameObject(Object id) { id.getClass(); return "done"; }
    public static String viaCallbackValue() {
        Function<Class<?>, String> name = Class::getName;
        name.apply(DemoThing.class);
        return "done";
    }
    public static String viaStaticWrite() { DemoThing.counter = 3; return "done"; }
    public static String viaSuperclassInit() { return Sub.touch(); }
    public static String viaInterfaceInit() { return Impl.touch(); }
}
"#,
    );
    let jar_path = build_jar(
        "hooked-runtime-answers",
        sources,
        &[],
        &[
            "net/minecraft/Optionull.class",
            "net/minecraft/world/DemoBase.class",
            "net/minecraft/world/DemoFace.class",
            "net/minecraft/world/DemoThing.class",
        ],
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let value_of = "<value of java/lang/Class#getName>";
    for (method, expected) in [
        ("viaModel", ("net/minecraft/Optionull", "orElse")),
        ("viaModelThrow", ("net/minecraft/Optionull", "orElse")),
        ("viaClassValue", ("net/minecraft/world/DemoThing", value_of)),
        (
            "viaGameObject",
            (
                "net/minecraft/resources/Identifier",
                "<value of java/lang/Object#getClass>",
            ),
        ),
        (
            "viaCallbackValue",
            ("net/minecraft/world/DemoThing", value_of),
        ),
        (
            "viaStaticWrite",
            ("net/minecraft/world/DemoThing", "counter"),
        ),
        (
            "viaSuperclassInit",
            ("net/minecraft/world/DemoBase", "<clinit>"),
        ),
        (
            "viaInterfaceInit",
            ("net/minecraft/world/DemoFace", "<clinit>"),
        ),
    ] {
        let run = |enforced: bool| {
            let mut host = StdHost::new();
            if enforced {
                host.enforce_game_mixin_hooks();
            }
            // `viaGameObject`'s argument is an `Identifier` the host made (`host_ids.rs`).
            let (descriptor, args) = if method == "viaGameObject" {
                (
                    "(Ljava/lang/Object;)Ljava/lang/String;",
                    vec![Value::Host(HostRef::new(HostKind::Identifier, "demo:x"))],
                )
            } else {
                ("()Ljava/lang/String;", Vec::new())
            };
            let result = jar
                .invoke_method_with_args(
                    "demoprobe/Main",
                    method,
                    descriptor,
                    None,
                    &args,
                    &mut host,
                )
                .unwrap();
            assert_eq!(result, Value::Ref(Some("done".into())), "{method}");
            assert_eq!(host.unknown_host_call_count(), 0, "{method}");
            host
        };
        let mut hooked = run(true);
        assert!(hooked.io_file_unknown("/"), "{method}");
        assert!(hooked.defer_file_epoch_past_selection(false), "{method}");
        let (cause, _) = hooked.deferred_file_epoch().unwrap();
        assert_eq!(
            (cause.owner.as_str(), cause.name.as_str()),
            expected,
            "{method}"
        );
        assert!(
            !run(false).io_file_unknown("/"),
            "{method}: no embedder rule"
        );
    }
}

//! r20fix: the pack-level mixin allow-list (`pack_mixins.rs`), one test per review20 probe.
//!
//! Each test builds its jars with javac (stubs compiled beside them, never packaged) and asks
//! [`check_pack_mixins`] what the interpreter's launch does with the pack: which mixins are
//! unapplied, whether a `required` one refuses the launch, and the counted calls the others leave
//! on every jar's host. Review20's probes ran the same jars through r20's class-initialization
//! count and got a `ran-clean` run with the unwoven answer; here each is unapplied, by name.

use super::*;
use std::io::Write as _;

/// Compile-time stubs (never packaged). Every source ends in code, not a bare `}` line.
const STUBS: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer.java",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "net/fabricmc/loader/api/FabricLoader.java",
        "package net.fabricmc.loader.api; public interface FabricLoader { static FabricLoader getInstance() { return null; } boolean isModLoaded(String id); }",
    ),
    (
        "org/spongepowered/asm/mixin/Mixin.java",
        "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.TYPE) public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
    ),
    (
        "org/spongepowered/asm/mixin/SoftOverride.java",
        "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.METHOD) public @interface SoftOverride { }",
    ),
    (
        "org/spongepowered/asm/mixin/gen/Accessor.java",
        "package org.spongepowered.asm.mixin.gen; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.METHOD) public @interface Accessor { String value() default \"\"; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/At.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target({}) public @interface At { String value() default \"\"; String target() default \"\"; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/Redirect.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.METHOD) public @interface Redirect { String[] method(); At at(); }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/Inject.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.METHOD) public @interface Inject { String[] method(); At[] at(); }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/callback/CallbackInfo.java",
        "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfo { }",
    ),
    (
        "org/objectweb/asm/tree/ClassNode.java",
        "package org.objectweb.asm.tree; public class ClassNode { }",
    ),
    (
        "org/spongepowered/asm/mixin/extensibility/IMixinInfo.java",
        "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo { }",
    ),
    (
        "net/minecraft/server/level/ServerPlayer.java",
        "package net.minecraft.server.level; public class ServerPlayer { public void tick() {} }",
    ),
    (
        "net/minecraft/world/item/Gauges.java",
        "package net.minecraft.world.item; public final class Gauges { public static boolean flag() { return false; } }",
    ),
];

/// A mod's own target class (`<pkg>.Target`).
fn target(package: &str) -> (String, String) {
    (
        format!("{}/Target.java", package.replace('.', "/")),
        format!(
            "package {package}; public final class Target {{ static int three00() {{ return 300; }} public static int go() {{ return three00(); }} }}"
        ),
    )
}

/// A `@Redirect` mixin `<pkg>.<name>` on `go()` of the target `annotation` names
/// (`liba.Target.class` or `targets = "..."`).
fn redirect(package: &str, name: &str, annotation: &str, owner: &str) -> (String, String) {
    (
        format!("{}/{name}.java", package.replace('.', "/")),
        format!(
            "package {package}; import org.spongepowered.asm.mixin.Mixin; import org.spongepowered.asm.mixin.injection.*; @Mixin({annotation}) public abstract class {name} {{ @Redirect(method = \"go()I\", at = @At(value = \"INVOKE\", target = \"L{owner};three00()I\")) private static int rd() {{ return 11; }} }}"
        ),
    )
}

/// A `@Inject` mixin `<pkg>.<name>` on `ServerPlayer.tick` naming its target with `annotation`.
fn on_player(package: &str, name: &str, annotation: &str, extends: &str) -> (String, String) {
    (
        format!("{}/{name}.java", package.replace('.', "/")),
        format!(
            "package {package}; import org.spongepowered.asm.mixin.Mixin; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin({annotation}) public abstract class {name} {extends} {{ @Inject(method = \"tick()V\", at = @At(\"HEAD\")) private void head(CallbackInfo ci) {{ }} }}"
        ),
    )
}

/// A config plugin `<pkg>.<name>` whose `shouldApplyMixin` returns `answer` (Java) and whose
/// `getMixins()` returns `companions` (Java).
fn plugin(package: &str, name: &str, answer: &str, companions: &str) -> (String, String) {
    (
        format!("{}/{name}.java", package.replace('.', "/")),
        format!(
            "package {package}; import java.util.*; public final class {name} {{ public void onLoad(String p) {{}} public String getRefMapperConfig() {{ return null; }} public boolean shouldApplyMixin(String t, String m) {{ return {answer}; }} public void acceptTargets(Set<String> a, Set<String> b) {{}} public List<String> getMixins() {{ return {companions}; }} public void preApply(String t, org.objectweb.asm.tree.ClassNode n, String m, org.spongepowered.asm.mixin.extensibility.IMixinInfo i) {{}} public void postApply(String t, org.objectweb.asm.tree.ClassNode n, String m, org.spongepowered.asm.mixin.extensibility.IMixinInfo i) {{}} }}"
        ),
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

/// A scratch directory of one test, removed when it drops.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hnj-pack-mixins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        Self(root)
    }

    /// A jar `tag` of the classes `sources` compile to (against the stubs and `classpath`) and
    /// the resources `resources`: its bytes and the directory its classes are in.
    fn jar(
        &self,
        tag: &str,
        sources: &[(String, String)],
        resources: &[(&str, &[u8])],
        classpath: &[&std::path::Path],
    ) -> (Vec<u8>, std::path::PathBuf) {
        let root = self.0.join(tag);
        let write = |base: &std::path::Path, relative: &str, source: &str| {
            let path = base.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, source).unwrap();
            path
        };
        let stubs: Vec<_> = STUBS
            .iter()
            .map(|(path, source)| write(&root.join("stub-src"), path, source))
            .collect();
        compile(&root.join("stubs"), &[], &stubs);
        let paths: Vec<_> = sources
            .iter()
            .map(|(path, source)| write(&root.join("src"), path, source))
            .collect();
        let stub_dir = root.join("stubs");
        let mut full = vec![stub_dir.as_path()];
        full.extend_from_slice(classpath);
        let classes = root.join("classes");
        std::fs::create_dir_all(&classes).unwrap();
        if !paths.is_empty() {
            compile(&classes, &full, &paths);
        }
        let mut bytes = Vec::new();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in resources {
            zip.start_file(*name, options).unwrap();
            zip.write_all(body).unwrap();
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
        (bytes, classes)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn parse(bytes: &[u8]) -> NativeJar {
    NativeJar::from_bytes(bytes).unwrap()
}

/// `fabric.mod.json` of mod `id` with Mixin config `<id>.mixins.json` and `extra` fields.
fn fabric(id: &str, extra: &str) -> Vec<u8> {
    format!(
        r#"{{"schemaVersion":1,"id":"{id}","version":"1.0","mixins":["{id}.mixins.json"]{extra}}}"#
    )
    .into_bytes()
}

/// The unapplied mixins as `(config, mixin, required, why)`.
fn unapplied(pack: &PackMixins) -> Vec<(String, String, bool, String)> {
    pack.unapplied
        .iter()
        .map(|m| (m.config.clone(), m.mixin.clone(), m.required, m.why.clone()))
        .collect()
}

fn row(config: &str, mixin: &str, required: bool, why: &str) -> (String, String, bool, String) {
    (
        config.to_owned(),
        mixin.to_owned(),
        required,
        why.to_owned(),
    )
}

const NOT_GAME: &str = "not a Minecraft 26.3 class";

/// The allow-list itself: Minecraft 26.3's own classes, nested and anonymous ones included; never
/// a library, Fabric or mod class, or a name the game does not have.
#[test]
fn the_allow_list_is_minecraft_26_3s_own_classes() {
    for class in [
        "net/minecraft/server/level/ServerPlayer",
        "net/minecraft/world/entity/player/Player",
        "net/minecraft/core/AxisCycle$2",
        "com/mojang/blaze3d/Blaze3D",
    ] {
        assert!(pack_mixins::game_class(class), "{class}");
    }
    for class in [
        "net/minecraft/NotAClass",
        "net/minecraft/server/level/ServerPlayer$Nope",
        "net/minecraft/core/package-info",
        "com/mojang/brigadier/CommandDispatcher",
        "net/fabricmc/fabric/api/event/Event",
        "demo/Target",
        "ServerPlayer",
    ] {
        assert!(!pack_mixins::game_class(class), "{class}");
    }
}

/// Mixins whose every target is a Minecraft class (by class literal, by string, nested) run on the
/// hook tier: nothing is unapplied. The same mixins become unapplied when a jar of the pack
/// defines the class itself, or a target names a class the game does not have.
#[test]
fn game_targets_are_allowed_and_nothing_else() {
    let scratch = Scratch::new("game");
    let (bytes, _) = scratch.jar(
        "game",
        &[
            on_player("demo.mx", "LiteralMixin", "net.minecraft.server.level.ServerPlayer.class", ""),
            on_player("demo.mx", "StringMixin", "targets = \"net.minecraft.world.entity.player.Player\"", ""),
            on_player("demo.mx", "InnerMixin", "targets = \"net/minecraft/core/AxisCycle$2\"", ""),
            on_player("demo.mx", "MissingMixin", "targets = \"net.minecraft.NotAClass\"", ""),
        ],
        &[
            ("fabric.mod.json", &fabric("game", "")),
            (
                "game.mixins.json",
                br#"{"package":"demo.mx","mixins":["LiteralMixin","StringMixin","InnerMixin"],"server":["MissingMixin"]}"#,
            ),
        ],
        &[],
    );
    let jar = parse(&bytes);
    let pack = check_pack_mixins(&[&jar], MixinSide::Server);
    assert_eq!(
        unapplied(&pack),
        [row(
            "game.mixins.json",
            "demo/mx/MissingMixin",
            false,
            &format!("targets net.minecraft.NotAClass, {NOT_GAME}")
        )]
    );
    // The `server` list is not read on the client.
    assert_eq!(
        unapplied(&check_pack_mixins(&[&jar], MixinSide::Client)),
        []
    );

    // A jar of the pack that defines a game class's name: the mixin's target is that jar's class.
    let (shadow, _) = scratch.jar(
        "shadow",
        &[(
            "net/minecraft/server/level/ServerPlayer.java".to_owned(),
            "package net.minecraft.server.level; public class ServerPlayer { public void tick() {} }"
                .to_owned(),
        )],
        &[("fabric.mod.json", br#"{"schemaVersion":1,"id":"shadow","version":"1"}"#)],
        &[],
    );
    let shadow = parse(&shadow);
    let pack = check_pack_mixins(&[&jar, &shadow], MixinSide::Client);
    assert_eq!(
        unapplied(&pack),
        [row(
            "game.mixins.json",
            "demo/mx/LiteralMixin",
            false,
            "targets net.minecraft.server.level.ServerPlayer, a class a jar of the pack defines"
        )]
    );
}

/// Review20 F1: library jar A, mod B with a `required` mixin into A's class, mod C that links A
/// and runs the class. Every jar of the pack is refused (the launcher refuses them all with
/// [`PackMixins::refusal`]); not `required`, every jar's host counts the mixin before its Java runs.
#[test]
fn f1_a_mod_target_refuses_the_whole_pack() {
    let scratch = Scratch::new("f1");
    let (a, a_classes) = scratch.jar(
        "liba",
        &[target("liba")],
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"liba","version":"1.0"}"#,
        )],
        &[],
    );
    let c_main = (
        "modc/Main.java".to_owned(),
        "package modc; public final class Main implements net.fabricmc.api.ModInitializer { public static int v; public void onInitialize() { v = liba.Target.go(); } }".to_owned(),
    );
    let (c, _) = scratch.jar(
        "modc",
        &[c_main],
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"modc","version":"1.0","entrypoints":{"main":["modc.Main"]},"depends":{"liba":"*"}}"#,
        )],
        &[&a_classes],
    );
    for required in [true, false] {
        let config =
            format!(r#"{{"required":{required},"package":"modb.mx","mixins":["TMixin"]}}"#);
        let (b, _) = scratch.jar(
            &format!("modb-{required}"),
            &[redirect(
                "modb.mx",
                "TMixin",
                "liba.Target.class",
                "liba/Target",
            )],
            &[
                (
                    "fabric.mod.json",
                    &fabric("modb", r#","depends":{"liba":"*"}"#),
                ),
                ("modb.mixins.json", config.as_bytes()),
            ],
            &[&a_classes],
        );
        let (a, b, c) = (parse(&a), parse(&b), parse(&c));
        let pack = check_pack_mixins(&[&a, &b, &c], MixinSide::Server);
        assert_eq!(
            unapplied(&pack),
            [row(
                "modb.mixins.json",
                "modb/mx/TMixin",
                required,
                &format!("targets liba.Target, {NOT_GAME}")
            )]
        );
        if required {
            let refusal = pack.refusal().unwrap();
            assert!(
                refusal.starts_with(
                    "required Mixin config modb.mixins.json: modb.mx.TMixin targets liba.Target"
                ),
                "{refusal}"
            );
            assert!(pack.counted_calls().is_empty());
        } else {
            assert_eq!(pack.refusal(), None);
            // C's host, the jar that runs the target, counts it like every other jar's.
            let mut host = c.try_seed_host(StdHost::with_counted_history()).unwrap();
            pack.count_on(&mut host).unwrap();
            assert_eq!(
                host.unknown_host_calls(),
                [("modb/mx/TMixin#<mixin modb.mixins.json>()V".to_owned(), 1)]
            );
        }
    }
}

/// Review20 F2: a compat plugin's `shouldApplyMixin` (`isModLoaded`, or a plain `false`) cannot
/// take a mixin out of the check: the plugin is never run, and the mixin is unapplied.
#[test]
fn f2_a_plugin_veto_is_ignored() {
    let scratch = Scratch::new("f2");
    let (a, a_classes) = scratch.jar(
        "liba",
        &[target("liba")],
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"liba","version":"1.0"}"#,
        )],
        &[],
    );
    let (b, _) = scratch.jar(
        "modb",
        &[
            redirect("modb.mx", "CompatMixin", "targets = \"liba.Target\"", "liba/Target"),
            plugin("modb.mx", "CompatPlugin", "net.fabricmc.loader.api.FabricLoader.getInstance().isModLoaded(\"liba\")", "null"),
            redirect("modb.mx", "NeverMixin", "targets = \"liba.Target\"", "liba/Target"),
            plugin("modb.never", "NeverPlugin", "false", "null"),
        ],
        &[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"modb","version":"1.0","mixins":["modb.mixins.json","never.mixins.json"],"suggests":{"liba":"*"}}"#,
            ),
            (
                "modb.mixins.json",
                br#"{"required":true,"package":"modb.mx","plugin":"modb.mx.CompatPlugin","mixins":["CompatMixin"]}"#,
            ),
            (
                "never.mixins.json",
                br#"{"package":"modb.mx","plugin":"modb.never.NeverPlugin","mixins":["NeverMixin"]}"#,
            ),
        ],
        &[&a_classes],
    );
    let (a, b) = (parse(&a), parse(&b));
    let why = format!("targets liba.Target, {NOT_GAME}");
    let pack = check_pack_mixins(&[&a, &b], MixinSide::Server);
    // Each plugin config's package holds both mixins, so each config checks both (its possible
    // `getMixins()` companions, F12).
    assert_eq!(
        unapplied(&pack),
        [
            row("modb.mixins.json", "modb/mx/CompatMixin", true, &why),
            row("modb.mixins.json", "modb/mx/NeverMixin", true, &why),
            row("never.mixins.json", "modb/mx/NeverMixin", false, &why),
            row("never.mixins.json", "modb/mx/CompatMixin", false, &why),
        ]
    );
    assert!(pack.refusal().is_some());
}

/// Review20 F3: a linked jar's own `required` mixin whose plugin the interpreter cannot decide
/// (`shouldApplyMixin` calls a counted game method). A dependent jar running the target is
/// refused with the rest of the pack.
#[test]
fn f3_an_undecidable_plugin_of_a_linked_jar_is_unapplied() {
    let scratch = Scratch::new("f3");
    let (a, a_classes) = scratch.jar(
        "liba",
        &[
            target("liba"),
            redirect("liba.mx", "TMixin", "liba.Target.class", "liba/Target"),
            plugin("liba.mx", "UndecidablePlugin", "net.minecraft.world.item.Gauges.flag()", "null"),
        ],
        &[
            ("fabric.mod.json", &fabric("liba", "")),
            (
                "liba.mixins.json",
                br#"{"required":true,"package":"liba.mx","plugin":"liba.mx.UndecidablePlugin","mixins":["TMixin"]}"#,
            ),
        ],
        &[],
    );
    let (b, _) = scratch.jar(
        "modb",
        &[(
            "modb/Main.java".to_owned(),
            "package modb; public final class Main implements net.fabricmc.api.ModInitializer { public static int v; public void onInitialize() { v = liba.Target.go(); } }".to_owned(),
        )],
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"modb","version":"1.0","entrypoints":{"main":["modb.Main"]},"depends":{"liba":"*"}}"#,
        )],
        &[&a_classes],
    );
    let (a, b) = (parse(&a), parse(&b));
    let pack = check_pack_mixins(&[&b, &a], MixinSide::Server);
    assert_eq!(
        unapplied(&pack),
        [row(
            "liba.mixins.json",
            "liba/mx/TMixin",
            true,
            &format!("targets liba.Target, {NOT_GAME}")
        )]
    );
    assert!(pack.refusal().is_some());
}

/// Review20 F4: nested (JiJ) jars, as the target's home and as the mixin's source. A nested jar
/// that mixes only into a game class is allowed.
#[test]
fn f4_nested_jars_are_part_of_the_pack() {
    let scratch = Scratch::new("f4");
    // (a) A's nested library holds `jij.Target`; B mixes into it.
    let (lib, lib_classes) = scratch.jar(
        "lib",
        &[target("jij")],
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"jijlib","version":"1.0"}"#,
        )],
        &[],
    );
    let (a, _) = scratch.jar(
        "moda",
        &[(
            "moda/Main.java".to_owned(),
            "package moda; public final class Main implements net.fabricmc.api.ModInitializer { public static int v; public void onInitialize() { v = jij.Target.go(); } }".to_owned(),
        )],
        &[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"moda","version":"1.0","entrypoints":{"main":["moda.Main"]},"jars":[{"file":"META-INF/jars/lib.jar"}]}"#,
            ),
            ("META-INF/jars/lib.jar", &lib),
        ],
        &[&lib_classes],
    );
    let (b, _) = scratch.jar(
        "modb",
        &[redirect(
            "modb.mx",
            "JijMixin",
            "targets = \"jij.Target\"",
            "jij/Target",
        )],
        &[
            ("fabric.mod.json", &fabric("modb", "")),
            (
                "modb.mixins.json",
                br#"{"required":true,"package":"modb.mx","mixins":["JijMixin"]}"#,
            ),
        ],
        &[],
    );
    let (a_jar, b_jar) = (parse(&a), parse(&b));
    assert_eq!(
        unapplied(&check_pack_mixins(&[&a_jar, &b_jar], MixinSide::Server)),
        [row(
            "modb.mixins.json",
            "modb/mx/JijMixin",
            true,
            &format!("targets jij.Target, {NOT_GAME}")
        )]
    );

    // (b) C's nested jar brings a config whose mixin targets A's class, and one into a game class.
    let (inner, _) = scratch.jar(
        "inner",
        &[
            redirect(
                "inner.mx",
                "IntoMod",
                "targets = \"moda.Main\"",
                "moda/Main",
            ),
            on_player(
                "inner.mx",
                "IntoGame",
                "net.minecraft.server.level.ServerPlayer.class",
                "",
            ),
        ],
        &[
            ("fabric.mod.json", &fabric("inner", "")),
            (
                "inner.mixins.json",
                br#"{"package":"inner.mx","mixins":["IntoMod","IntoGame"]}"#,
            ),
        ],
        &[],
    );
    let (c, _) = scratch.jar(
        "modc",
        &[],
        &[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"modc","version":"1.0","jars":[{"file":"META-INF/jars/inner.jar"}]}"#,
            ),
            ("META-INF/jars/inner.jar", &inner),
        ],
        &[],
    );
    let c_jar = parse(&c);
    assert_eq!(
        unapplied(&check_pack_mixins(&[&a_jar, &c_jar], MixinSide::Server)),
        [row(
            "inner.mixins.json",
            "inner/mx/IntoMod",
            false,
            &format!("targets moda.Main, {NOT_GAME}")
        )]
    );
}

/// Review20 F5: a mixin with no injector (a duck interface, an added override, a
/// `@SoftOverride`) on a mod class is unapplied like any other: the interpreter does not merge
/// members into a mod class. An accessor-only mixin on a game class is allowed (the hook tier's).
#[test]
fn f5_member_only_mixins_on_mod_classes_are_unapplied() {
    let scratch = Scratch::new("f5");
    let (bytes, _) = scratch.jar(
        "a5",
        &[
            ("demo/Duck.java".to_owned(), "package demo; public interface Duck { default int extra() { return 0; } }".to_owned()),
            ("demo/Base.java".to_owned(), "package demo; public class Base { public int val() { return 1; } }".to_owned()),
            ("demo/Target.java".to_owned(), "package demo; public class Target extends Base { }".to_owned()),
            (
                "demo/mx/MemberMixin.java".to_owned(),
                "package demo.mx; import org.spongepowered.asm.mixin.Mixin; import org.spongepowered.asm.mixin.SoftOverride; import demo.Duck; @Mixin(demo.Target.class) public abstract class MemberMixin implements Duck { public int extra() { return 42; } @SoftOverride public int val() { return 99; } }".to_owned(),
            ),
            (
                "demo/mx/PlayerAccess.java".to_owned(),
                "package demo.mx; import org.spongepowered.asm.mixin.Mixin; import org.spongepowered.asm.mixin.gen.Accessor; @Mixin(net.minecraft.server.level.ServerPlayer.class) public interface PlayerAccess { @Accessor(\"lastSentHealth\") float getLastSentHealth(); }".to_owned(),
            ),
        ],
        &[
            ("fabric.mod.json", &fabric("a5", "")),
            (
                "a5.mixins.json",
                br#"{"required":true,"package":"demo.mx","mixins":["MemberMixin","PlayerAccess"]}"#,
            ),
        ],
        &[],
    );
    let jar = parse(&bytes);
    assert_eq!(
        unapplied(&check_pack_mixins(&[&jar], MixinSide::Server)),
        [row(
            "a5.mixins.json",
            "demo/mx/MemberMixin",
            true,
            &format!("targets demo.Target, {NOT_GAME}")
        )]
    );
}

/// Review20 F6: Mixin applies an inherited injector to the subclass's targets. A mixin into a game
/// class that extends a pack class that is no mixin, or a mixin into a mod class, is unapplied; a
/// chain of mixins into game classes is allowed.
#[test]
fn f6_a_mixin_superclass_is_checked_up_the_chain() {
    let scratch = Scratch::new("f6");
    let (bytes, _) = scratch.jar(
        "a6",
        &[
            target("demo"),
            (
                "demo/mx/PlainBase.java".to_owned(),
                "package demo.mx; import org.spongepowered.asm.mixin.injection.*; public abstract class PlainBase { @Redirect(method = \"go()I\", at = @At(value = \"INVOKE\", target = \"Ldemo/Target;three00()I\")) private static int rd() { return 11; } }".to_owned(),
            ),
            on_player("demo.mx", "FromPlain", "net.minecraft.server.level.ServerPlayer.class", "extends PlainBase"),
            redirect("demo.mx", "ModParent", "demo.Target.class", "demo/Target"),
            on_player("demo.mx", "FromModParent", "net.minecraft.server.level.ServerPlayer.class", "extends ModParent"),
            on_player("demo.mx", "GameParent", "net.minecraft.server.level.ServerPlayer.class", ""),
            on_player("demo.mx", "FromGameParent", "targets = \"net.minecraft.server.level.ServerPlayer\"", "extends GameParent"),
        ],
        &[
            ("fabric.mod.json", &fabric("a6", "")),
            (
                "a6.mixins.json",
                br#"{"package":"demo.mx","mixins":["FromPlain","FromModParent","FromGameParent"]}"#,
            ),
        ],
        &[],
    );
    let jar = parse(&bytes);
    assert_eq!(
        unapplied(&check_pack_mixins(&[&jar], MixinSide::Server)),
        [
            row(
                "a6.mixins.json",
                "demo/mx/FromPlain",
                false,
                "extends demo.mx.PlainBase, a pack class that is not a mixin"
            ),
            row(
                "a6.mixins.json",
                "demo/mx/FromModParent",
                false,
                &format!("extends mixin demo.mx.ModParent, which targets demo.Target, {NOT_GAME}")
            ),
        ]
    );
}

/// Review20 F7: a string target the config's refmap remaps (`mappings` or a `data` context) is
/// not the class it names; neither is one whose refmap no jar holds in readable form. A refmap
/// that does not map it leaves the name as it is.
#[test]
fn f7_refmap_targets_are_unapplied() {
    let scratch = Scratch::new("f7");
    let player = "targets = \"net.minecraft.server.level.ServerPlayer\"";
    let (bytes, _) = scratch.jar(
        "a7",
        &[
            target("demo"),
            on_player("demo.mx", "Mapped", player, ""),
            on_player("demo.mx", "InData", player, ""),
            on_player("demo.mx", "Unmapped", player, ""),
            on_player("demo.mx2", "Unread", player, ""),
            on_player("demo.mx2", "Literal", "net.minecraft.server.level.ServerPlayer.class", ""),
        ],
        &[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"a7","version":"1.0","mixins":["a7.mixins.json","b7.mixins.json"]}"#,
            ),
            (
                "a7.mixins.json",
                br#"{"package":"demo.mx","refmap":"a7.refmap.json","mixins":["Mapped","InData","Unmapped"]}"#,
            ),
            (
                "a7.refmap.json",
                br#"{"mappings":{"demo/mx/Mapped":{"net.minecraft.server.level.ServerPlayer":"Ldemo/Target;"}},"data":{"named:intermediary":{"demo/mx/InData":{"net.minecraft.server.level.ServerPlayer":"Ldemo/Target;"}}}}"#,
            ),
            (
                "b7.mixins.json",
                br#"{"package":"demo.mx2","refmap":"missing.refmap.json","mixins":["Unread","Literal"]}"#,
            ),
        ],
        &[],
    );
    let jar = parse(&bytes);
    let target = "names target \"net.minecraft.server.level.ServerPlayer\"";
    assert_eq!(
        unapplied(&check_pack_mixins(&[&jar], MixinSide::Server)),
        [
            row(
                "a7.mixins.json",
                "demo/mx/Mapped",
                false,
                &format!("{target}, which refmap a7.refmap.json remaps")
            ),
            row(
                "a7.mixins.json",
                "demo/mx/InData",
                false,
                &format!("{target}, which refmap a7.refmap.json remaps")
            ),
            row(
                "b7.mixins.json",
                "demo/mx2/Unread",
                false,
                &format!(
                    "{target}, and its config's refmap missing.refmap.json cannot be read, so the class it names is unknown"
                )
            ),
        ]
    );
}

/// Review20 F12: a `required` config's `getMixins()` companion (listed nowhere in the config)
/// is checked with the config's `required` flag, without running the plugin: every `@Mixin` class
/// of the config's package is one it may return. A plugin config with no package is unbounded.
#[test]
fn f12_plugin_companions_inherit_required() {
    let scratch = Scratch::new("f12");
    let (bytes, _) = scratch.jar(
        "a9",
        &[
            target("demo"),
            redirect("demo.mx", "DynMixin", "demo.Target.class", "demo/Target"),
            on_player("demo.mx.sub", "GameCompanion", "net.minecraft.server.level.ServerPlayer.class", ""),
            plugin("demo.mx", "DynPlugin", "true", "List.of(\"DynMixin\")"),
            redirect("demo.other", "Elsewhere", "demo.Target.class", "demo/Target"),
        ],
        &[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"a9","version":"1.0","mixins":["a9.mixins.json","bare.mixins.json"]}"#,
            ),
            (
                "a9.mixins.json",
                br#"{"required":true,"package":"demo.mx","plugin":"demo.mx.DynPlugin","mixins":[]}"#,
            ),
            (
                "bare.mixins.json",
                br#"{"plugin":"demo.mx.DynPlugin","mixins":[]}"#,
            ),
        ],
        &[],
    );
    let jar = parse(&bytes);
    let pack = check_pack_mixins(&[&jar], MixinSide::Server);
    assert_eq!(
        unapplied(&pack),
        [
            row(
                "a9.mixins.json",
                "demo/mx/DynMixin",
                true,
                &format!("targets demo.Target, {NOT_GAME}")
            ),
            row(
                "bare.mixins.json",
                "bare.mixins.json",
                false,
                "declares a config plugin but no package, so the mixins its getMixins() may add are unbounded"
            ),
        ]
    );
    assert!(
        pack.refusal().unwrap().starts_with(
            "required Mixin config a9.mixins.json: demo.mx.DynMixin targets demo.Target"
        )
    );
}

/// Review20 F14: Mixin trims a declared string target; a padded game class name is that class.
#[test]
fn f14_string_targets_are_trimmed() {
    assert_eq!(
        mixin_target_string_owner("  net.minecraft.server.level.ServerPlayer\t"),
        Some("net/minecraft/server/level/ServerPlayer".to_owned())
    );
    let scratch = Scratch::new("f14");
    let (bytes, _) = scratch.jar(
        "a14",
        &[on_player(
            "demo.mx",
            "Padded",
            "targets = \" net.minecraft.server.level.ServerPlayer \"",
            "",
        )],
        &[
            ("fabric.mod.json", &fabric("a14", "")),
            (
                "a14.mixins.json",
                br#"{"required":true,"package":"demo.mx","mixins":["Padded"]}"#,
            ),
        ],
        &[],
    );
    let jar = parse(&bytes);
    assert_eq!(
        unapplied(&check_pack_mixins(&[&jar], MixinSide::Server)),
        []
    );
}

/// What the check cannot read is unapplied too: a config it cannot parse (counted: Mixin logs a
/// config it cannot read and goes on, so its `required` flag never refuses the game), a listed
/// mixin the pack does not have, and a listed class with no `@Mixin`.
#[test]
fn what_the_check_cannot_read_is_counted() {
    let scratch = Scratch::new("closed");
    let (bytes, _) = scratch.jar(
        "closed",
        &[target("demo")],
        &[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"closed","version":"1.0","mixins":["closed.mixins.json","broken.mixins.json"]}"#,
            ),
            ("closed.mixins.json", br#"{"package":"demo","mixins":["Gone","Target"]}"#),
            ("broken.mixins.json", b"{ not json"),
        ],
        &[],
    );
    let jar = parse(&bytes);
    let pack = check_pack_mixins(&[&jar], MixinSide::Server);
    let rows = unapplied(&pack);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(
        (rows[0].0.as_str(), rows[0].2),
        ("broken.mixins.json", false)
    );
    assert!(rows[0].3.starts_with("cannot be read: "), "{rows:?}");
    assert_eq!(
        rows[1..],
        [
            row(
                "closed.mixins.json",
                "demo/Gone",
                false,
                "is not a class of the pack"
            ),
            row(
                "closed.mixins.json",
                "demo/Target",
                false,
                "has no @Mixin annotation"
            ),
        ]
    );
    assert_eq!(pack.refusal(), None);
    assert_eq!(
        pack.counted_calls()
            .iter()
            .map(|call| format!("{}#{}{}", call.owner, call.name, call.descriptor))
            .collect::<Vec<_>>(),
        [
            "broken.mixins.json#<mixin broken.mixins.json>()V",
            "demo/Gone#<mixin closed.mixins.json>()V",
            "demo/Target#<mixin closed.mixins.json>()V",
        ]
    );
}

//! Lambdas over an interface a filtered game mixin adds (docs/hotspot/mixin.md, "Observing an
//! omitted interface on HotSpot"). IMBlocker 7.3.4's `EnglishStateImpl` makes six
//! `Consumer<FocusableObject>` in its static initializer and calls none of them there. Creating
//! one casts nothing, so the class must load. Calling one on the game object the mixin would have
//! changed must still refuse, naming the mixin, before the body runs.
//!
//! `LambdaCastsProbe` runs each case through the mod loader and through plain Java in one VM and
//! compares answers, exceptions and what the bodies saw. Only an unwoven object may differ.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::{fs, process::Command, time::Duration};

const PROBE: &str = include_str!("fixtures/gamemixins/LambdaCastsProbe.java");
const MOD: &str = include_str!("fixtures/gamemixins/LambdaCasts.java");
const GAME: &str = r#"
    package game;
    public class Widget {
        public static class Button extends Widget {}
        public static class Sorted extends java.util.AbstractSet<Object> {
            public int size() { return 0; }
            public java.util.Iterator<Object> iterator() { return java.util.Collections.emptyIterator(); }
        }
    }
"#;

#[test]
fn an_added_interface_is_checked_when_the_lambda_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let classes = rt::compile_runtime_with_probe(root, "decaf/rt/LambdaCastsProbe.java", PROBE);
    fs::write(root.join("Widget.java"), GAME).unwrap();
    fs::write(root.join("LambdaCasts.java"), MOD).unwrap();
    fs::write(root.join("facts"), "").unwrap();
    for (exe, args) in [
        // The game's class belongs to the parent loader, the mod's to its own.
        (
            "javac",
            &["--release", "25", "-d", "classes", "Widget.java"][..],
        ),
        (
            "javac",
            &[
                "--release",
                "25",
                "-cp",
                "classes",
                "-d",
                "mod-classes",
                "LambdaCasts.java",
            ][..],
        ),
        ("jar", &["cf", "mod.jar", "-C", "mod-classes", "."][..]),
    ] {
        assert!(
            Command::new(exe)
                .current_dir(root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let mut config = VmConfig::from_env(classes.to_str().unwrap()).unwrap();
    config.options.extend([
        "--enable-native-access=ALL-UNNAMED".into(),
        "-Ddecaf.spike.facts=1".into(),
    ]);
    let vm = Vm::create(&config).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: scoped to this attachment.
        let mut env = unsafe { thread.raw_env() };
        rt::scope(&mut env, |env| {
            rt::register_sandbox(env)?;
            rt::register_mixin(env)?;
            let jar = env
                .new_string(root.join("mod.jar").to_str().unwrap())
                .unwrap();
            let facts = env
                .new_string(root.join("facts").to_str().unwrap())
                .unwrap();
            let inst = rt::try_install_empty()?;
            let sid = rt::active_session_id();
            let raised = env
                .call_static_method(
                    "decaf/rt/LambdaCastsProbe",
                    "run",
                    "(Ljava/lang/String;Ljava/lang/String;)I",
                    &[JValue::Object(&jar), JValue::Object(&facts)],
                )
                .map_err(|_| rt::java_error(env))?
                .i()
                .unwrap();
            // Seven cases reach the widget and its subclass, and eight lambdas refuse when made.
            assert_eq!(raised, 7 * 2 + 8);
            rt::finish_window(env)?;
            // The session saw each refusal once, though the mod's caller caught them all.
            let (count, refused, outside, host) = rt::close_empty_session()?;
            assert_eq!(
                (count, refused, outside),
                (0, raised as usize, 0),
                "{:?}",
                host.unknown_host_calls()
            );
            rt::teardown_threads(env, sid, true)?;
            drop(inst);
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attachments remain.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}

/// WorldWeaver's `PoiTypeExtension` on `PoiType` has a route of its own (docs/hotspot/bridge.md).
/// Its bytecode must verify in the shapes the mod uses, and refuse without the launch's evidence.
#[test]
fn an_unproved_poi_extension_keeps_its_refusals() {
    unproved_extension(
        "PoiExtensionProbe",
        include_str!("fixtures/gamemixins/PoiExtensionProbe.java"),
        &[
            (
                "game/net/minecraft/tags/TagKey.java",
                "package net.minecraft.tags; public final class TagKey {}",
            ),
            (
                "game/net/minecraft/world/entity/ai/village/poi/PoiType.java",
                "package net.minecraft.world.entity.ai.village.poi; public final class PoiType {}",
            ),
        ],
        &[
            (
                "mod/de/ambertation/wover/poi/api/PoiTypeExtension.java",
                "package de.ambertation.wover.poi.api; import net.minecraft.tags.TagKey; \
                 public interface PoiTypeExtension { void wover_setTag(TagKey tag); TagKey wover_getTag(); }",
            ),
            (
                "mod/mod/PoiExtensionMod.java",
                include_str!("fixtures/gamemixins/PoiExtensionMod.java"),
            ),
        ],
        // Five operations on a type, and the shape of the mod's own method.
        5 + 1,
    );
}

/// The same for ServerCore's `IMobCategory` on `MobCategory` (docs/hotspot/mixin.md).
#[test]
fn an_unproved_category_extension_keeps_its_refusals() {
    unproved_extension(
        "CategoryExtensionProbe",
        include_str!("fixtures/gamemixins/CategoryExtensionProbe.java"),
        &[(
            "game/net/minecraft/world/entity/MobCategory.java",
            "package net.minecraft.world.entity; public enum MobCategory { MONSTER, MISC }",
        )],
        &[
            (
                "mod/me/wesley1808/servercore/common/config/data/mob_spawning/MobSpawnEntry.java",
                "package me.wesley1808.servercore.common.config.data.mob_spawning; \
                 public interface MobSpawnEntry { int capacity(); int spawnInterval(); int despawnDistance(); }",
            ),
            (
                "mod/me/wesley1808/servercore/common/interfaces/IMobCategory.java",
                "package me.wesley1808.servercore.common.interfaces; \
                 import me.wesley1808.servercore.common.config.data.mob_spawning.MobSpawnEntry; \
                 import net.minecraft.world.entity.MobCategory; \
                 public interface IMobCategory { \
                   int servercore$getSpawnInterval(); int servercore$getOriginalCapacity(); \
                   void servercore$modifyCapacity(double d); \
                   void servercore$modifySpawningConfig(MobSpawnEntry e); \
                   static IMobCategory of(MobCategory category) { return (IMobCategory) (Object) category; } \
                   static int getOriginalCapacity(MobCategory category) { \
                     return of(category).servercore$getOriginalCapacity(); } }",
            ),
            (
                "mod/mod/CategoryExtensionMod.java",
                include_str!("fixtures/gamemixins/CategoryExtensionMod.java"),
            ),
        ],
        // Seven operations on a constant, and the shape of the mod's own method.
        7 + 1,
    );
}

/// Run `probe` in a session without launch evidence. It answers how many refusals it raised.
fn unproved_extension(
    probe: &str,
    source: &str,
    game: &[(&'static str, &str)],
    mods: &[(&'static str, &str)],
    refusals: i32,
) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let classes = rt::compile_runtime_with_probe(root, &format!("decaf/rt/{probe}.java"), source);
    let sources = |files: &[(&'static str, &str)]| -> Vec<&'static str> {
        files.iter().map(|&(path, _)| path).collect()
    };
    for &(path, text) in game.iter().chain(mods) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fs::write(root.join("facts"), "").unwrap();
    let javac = |options: &[&'static str], files| {
        let mut args = vec!["--release", "25"];
        args.extend(options);
        args.extend(sources(files));
        ("javac", args)
    };
    for (exe, args) in [
        // The game's class belongs to the parent loader, the mod's to its own.
        javac(&["-d", "classes"], game),
        javac(&["-cp", "classes", "-d", "mod-classes"], mods),
        ("jar", vec!["cf", "mod.jar", "-C", "mod-classes", "."]),
    ] {
        assert!(
            Command::new(exe)
                .current_dir(root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let mut config = VmConfig::from_env(classes.to_str().unwrap()).unwrap();
    config.options.extend([
        "--enable-native-access=ALL-UNNAMED".into(),
        "-Ddecaf.spike.facts=1".into(),
    ]);
    let vm = Vm::create(&config).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: scoped to this attachment.
        let mut env = unsafe { thread.raw_env() };
        rt::scope(&mut env, |env| {
            rt::register_sandbox(env)?;
            rt::register_mixin(env)?;
            let jar = env
                .new_string(root.join("mod.jar").to_str().unwrap())
                .unwrap();
            let facts = env
                .new_string(root.join("facts").to_str().unwrap())
                .unwrap();
            let inst = rt::try_install_empty()?;
            let sid = rt::active_session_id();
            let raised = env
                .call_static_method(
                    format!("decaf/rt/{probe}"),
                    "run",
                    "(Ljava/lang/String;Ljava/lang/String;)I",
                    &[JValue::Object(&jar), JValue::Object(&facts)],
                )
                .map_err(|_| rt::java_error(env))?
                .i()
                .unwrap();
            assert_eq!(raised, refusals);
            rt::finish_window(env)?;
            // The session saw each refusal once, though the mod's caller caught them all.
            let (count, refused, outside, host) = rt::close_empty_session()?;
            assert_eq!(
                (count, refused, outside),
                (0, raised as usize, 0),
                "{:?}",
                host.unknown_host_calls()
            );
            rt::teardown_threads(env, sid, true)?;
            drop(inst);
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attachments remain.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}

/// The game's own classes, as far as `BlockInterfacesProbe` asks about them.
const BLOCKS: &[(&str, &str)] = &[
    (
        "level.block.state",
        "public abstract class BlockBehaviour {}",
    ),
    ("level.block", "public interface EntityBlock {}"),
    (
        "level.block",
        "public class Block extends net.minecraft.world.level.block.state.BlockBehaviour {}",
    ),
    (
        "level.block",
        "public class SnowLayerBlock extends Block {}",
    ),
    (
        "level.block",
        "public class CraftingTableBlock extends Block {}",
    ),
    (
        "level.block",
        "public abstract class VegetationBlock extends Block {}",
    ),
    ("level.block", "public interface SegmentableBlock {}"),
    (
        "level.block",
        "public class LeafLitterBlock extends VegetationBlock implements SegmentableBlock {}",
    ),
    ("level.block", "public interface UnreadBlock {}"),
    (
        "level.block",
        "public class PartlyReadBlock extends Block implements UnreadBlock {}",
    ),
    ("entity", "public class Entity {}"),
];

/// A vanilla block crosses as a plain `Block`, so a mod's `instanceof` an interface a filtered
/// mixin adds to `SnowLayerBlock` can't be read off its carrier. The block's own class decides,
/// and an unknown one refuses.
#[test]
fn an_added_interface_is_checked_against_the_named_blocks_class() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let classes = rt::compile_runtime_with_probe(
        root,
        "decaf/rt/BlockInterfacesProbe.java",
        include_str!("fixtures/gamemixins/BlockInterfacesProbe.java"),
    );
    let mut javac = Command::new("javac");
    javac.args(["--release", "25", "-d"]).arg(&classes);
    for (package, declaration) in BLOCKS {
        let class = declaration
            .split_whitespace()
            .skip_while(|word| !matches!(*word, "class" | "interface"))
            .nth(1)
            .unwrap();
        let folder = root.join("game").join(package);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("{class}.java"));
        fs::write(
            &file,
            format!("package net.minecraft.world.{package}; {declaration}"),
        )
        .unwrap();
        javac.arg(file);
    }
    assert!(javac.status().unwrap().success());
    // `PartlyReadBlock`'s parents are then known only in part.
    fs::remove_file(classes.join("net/minecraft/world/level/block/UnreadBlock.class")).unwrap();
    let out = Command::new("java")
        .arg("-cp")
        .arg(&classes)
        .arg("decaf.rt.BlockInterfacesProbe")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "block interfaces checked"
    );
}

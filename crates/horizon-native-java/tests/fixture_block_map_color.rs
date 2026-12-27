//! A mod that writes the widened `BlockBehaviour$Properties.mapColor` itself, by `putfield` or
//! through a Mixin accessor: the block must not declare the color the builder had before.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{StdHost, Value};
use std::collections::BTreeMap;

const SOURCES: &[(&str, &str)] = &[
    (
        "org/spongepowered/asm/mixin/Mixin.java",
        "package org.spongepowered.asm.mixin; public @interface Mixin { Class<?>[] value(); }",
    ),
    (
        "org/spongepowered/asm/mixin/gen/Accessor.java",
        r#"package org.spongepowered.asm.mixin.gen;
@java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
public @interface Accessor { String value(); }"#,
    ),
    (
        "net/minecraft/resources/Identifier.java",
        r#"package net.minecraft.resources;
public final class Identifier { public static Identifier parse(String s) { return null; } }"#,
    ),
    (
        "net/minecraft/resources/ResourceKey.java",
        r#"package net.minecraft.resources;
public final class ResourceKey<T> {
    public static <T> ResourceKey<T> create(ResourceKey<?> parent, Identifier id) { return null; }
}"#,
    ),
    (
        "net/minecraft/core/registries/Registries.java",
        r#"package net.minecraft.core.registries;
import net.minecraft.resources.ResourceKey;
public class Registries { public static final ResourceKey<?> BLOCK = null; }"#,
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        r#"package net.minecraft.core.registries;
import net.minecraft.core.DefaultedRegistry;
public class BuiltInRegistries { public static final DefaultedRegistry BLOCK = null; }"#,
    ),
    (
        "net/minecraft/core/DefaultedRegistry.java",
        "package net.minecraft.core; public interface DefaultedRegistry extends Registry {}",
    ),
    (
        "net/minecraft/core/Registry.java",
        r#"package net.minecraft.core;
import net.minecraft.resources.Identifier;
public interface Registry {
    static Object register(Registry r, Identifier id, Object o) { return null; }
}"#,
    ),
    (
        "net/minecraft/world/level/material/MapColor.java",
        r#"package net.minecraft.world.level.material;
public class MapColor { public static final MapColor WOOD = null; }"#,
    ),
    (
        "net/minecraft/world/level/block/state/BlockBehaviour.java",
        r#"package net.minecraft.world.level.block.state;
public class BlockBehaviour {
    public static class Properties {
        public java.util.function.Function<Object, Object> mapColor;
        public static Properties of() { return null; }
        public Properties setId(net.minecraft.resources.ResourceKey<?> id) { return this; }
        public Properties mapColor(net.minecraft.world.level.material.MapColor c) { return this; }
    }
}"#,
    ),
    (
        "net/minecraft/world/level/block/Block.java",
        r#"package net.minecraft.world.level.block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class Block { public Block(BlockBehaviour.Properties properties) {} }"#,
    ),
    (
        "demo/ColorAccess.java",
        r#"package demo;
@org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.state.BlockBehaviour.Properties.class)
public interface ColorAccess {
    @org.spongepowered.asm.mixin.gen.Accessor("mapColor") void setColor(java.util.function.Function<Object, Object> f);
}"#,
    ),
    (
        "demo/Probe.java",
        r#"package demo;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.material.MapColor;

public class Probe {
    static BlockBehaviour.Properties wood(String name) {
        return BlockBehaviour.Properties.of()
                .setId(ResourceKey.create(Registries.BLOCK, Identifier.parse("check:" + name)))
                .mapColor(MapColor.WOOD);
    }

    static void register(BlockBehaviour.Properties p, String name) {
        Registry.register(BuiltInRegistries.BLOCK, Identifier.parse("check:" + name), new Block(p));
    }

    public static void direct() {
        register(wood("kept"), "kept");
        var written = wood("written");
        written.mapColor = state -> null;
        register(written, "written");
        var again = wood("again");
        again.mapColor = null;
        register(again.mapColor(MapColor.WOOD), "again");
    }

    public static void accessor() {
        var written = wood("written");
        ((ColorAccess) (Object) written).setColor(state -> null);
        register(written, "written");
    }
}"#,
    ),
];

#[test]
fn a_written_color_function_is_not_declared_as_the_old_color() {
    let plain = javac_fixture::Fixture::build("block-map-color", SOURCES);
    let mixed = javac_fixture::Fixture::build_with_mod_json_and_extra(
        "block-map-color-access",
        SOURCES,
        r#"{"schemaVersion":1,"id":"mapcolorprobe","version":"1","mixins":["demo.mixins.json"]}"#,
        &[(
            "demo.mixins.json",
            br#"{"required":true,"package":"demo","mixins":["ColorAccess"]}"#,
        )],
    );
    let run = |fixture: &javac_fixture::Fixture, probe| {
        let mut host = fixture
            .jar
            .seed_host(StdHost::with_counted_history().with_neoforge_game_classes(false));
        let result = fixture
            .jar
            .invoke_method("demo/Probe", probe, "()V", None, &mut host);
        let mut calls = host.unknown_host_calls();
        calls.sort();
        assert_eq!(result.unwrap(), Value::Void, "{calls:?}");
        let typed = host.registrations().iter();
        let typed = typed.filter(|row| row.declaration.is_some()).count();
        (host.declared_map_colors(), typed, calls)
    };
    let omission = horizon_native_java::block_map_color::OMISSION;
    let (colors, typed, calls) = run(&plain, "direct");
    assert_eq!(
        colors,
        BTreeMap::from([
            ("check:again".to_owned(), 13),
            ("check:kept".to_owned(), 13)
        ])
    );
    assert_eq!(typed, 3);
    // Each request is counted, and neither write adds a count.
    assert_eq!(calls, [(omission.to_owned(), 3)]);

    let (colors, typed, calls) = run(&mixed, "accessor");
    assert_eq!(colors, BTreeMap::new());
    assert_eq!(typed, 1);
    let count = |name: &str| calls.iter().find(|(key, _)| key == name).map(|(_, n)| *n);
    assert_eq!(count(omission), Some(1), "{calls:?}");
    // The setter was already counted under the field it writes.
    let field = "net/minecraft/world/level/block/state/BlockBehaviour$Properties#mapColorLjava/util/function/Function;";
    assert_eq!(count(field), Some(1), "{calls:?}");
}

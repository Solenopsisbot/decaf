//! BetterNether writes the widened `EntityType$Builder.dimensions` between two setters. A
//! `putfield` has no result, so nothing refuses later. The build must not keep the old size.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{NativeError, StdHost, Value};

const SOURCES: &[(&str, &str)] = &[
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
    public Identifier identifier() { return null; }
}"#,
    ),
    (
        "net/minecraft/resources/DependantName.java",
        "package net.minecraft.resources; public interface DependantName { Object get(ResourceKey<?> key); }",
    ),
    (
        "net/minecraft/core/registries/Registries.java",
        r#"package net.minecraft.core.registries;
import net.minecraft.resources.ResourceKey;
public class Registries { public static final ResourceKey<?> ENTITY_TYPE = null, LOOT_TABLE = null; }"#,
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        r#"package net.minecraft.core.registries;
import net.minecraft.core.DefaultedRegistry;
public class BuiltInRegistries { public static final DefaultedRegistry ENTITY_TYPE = null; }"#,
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
        "net/minecraft/world/entity/MobCategory.java",
        "package net.minecraft.world.entity; public enum MobCategory { MISC }",
    ),
    (
        "net/minecraft/world/entity/EntityDimensions.java",
        r#"package net.minecraft.world.entity;
public final class EntityDimensions {
    public static EntityDimensions fixed(float w, float h) { return null; }
    public boolean fixed() { return false; }
}"#,
    ),
    (
        "net/minecraft/world/entity/EntityType.java",
        r#"package net.minecraft.world.entity;
import net.minecraft.resources.ResourceKey;
public class EntityType {
    public java.util.Optional<ResourceKey<?>> getDefaultLootTable() { return null; }
    public EntityDimensions getDimensions() { return null; }
    public float getWidth() { return 0; }
    public static class Builder {
        public EntityDimensions dimensions;
        public net.minecraft.resources.DependantName lootTable;
        public static Builder createNothing(MobCategory c) { return null; }
        public Builder noSave() { return null; }
        public Builder noLootTable() { return null; }
        public Builder sized(float w, float h) { return null; }
        public Builder eyeHeight(float h) { return null; }
        public EntityType build(ResourceKey<?> k) { return null; }
    }
}"#,
    ),
    (
        "demo/Probe.java",
        r#"package demo;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
import net.minecraft.world.entity.*;

public class Probe {
    static EntityType register(EntityType.Builder b, String name) {
        var id = Identifier.parse("check:" + name);
        var type = b.build(ResourceKey.create(Registries.ENTITY_TYPE, id));
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, type);
        return type;
    }

    public static int nullWrite() {
        var b = EntityType.Builder.createNothing(MobCategory.MISC).noSave().sized(2, 3);
        b.dimensions = null;
        try { register(b, "invalid"); return 1; }
        catch (NullPointerException expected) {}
        try { b.eyeHeight(1); return 2; }
        catch (NullPointerException expected) {}
        var late = Identifier.parse("check:entities/invalid");
        if (ResourceKey.create(Registries.LOOT_TABLE, late).identifier() != late) return 3;
        var reset = register(b.sized(8, 9), "reset");
        return reset.getWidth() == 8 && !reset.getDimensions().fixed() ? 0 : 4;
    }

    public static int write() {
        try { ((EntityType.Builder) null).dimensions = null; return 1; }
        catch (NullPointerException expected) {}
        var b = EntityType.Builder.createNothing(MobCategory.MISC).noSave().sized(2, 3);
        var old = register(b, "old");
        b.dimensions = EntityDimensions.fixed(4, 5);
        var changed = register(b, "changed");
        var reset = register(b.sized(8, 9), "reset");
        if (old.getWidth() != 2 || old.getDimensions().fixed()) return 2;
        if (reset.getWidth() != 8 || reset.getDimensions().fixed()) return 3;
        var late = Identifier.parse("check:entities/changed");
        var key = ResourceKey.create(Registries.LOOT_TABLE, late);
        if (changed.getDefaultLootTable().orElseThrow() != key || key.identifier() == late) return 4;
        changed.getDimensions();
        changed.getWidth();
        return 0;
    }
}"#,
    ),
];

#[test]
fn a_written_size_counts_instead_of_answering_the_replaced_one() {
    let fixture = javac_fixture::Fixture::build("entity-dimensions-write", SOURCES);
    let mut host = fixture
        .jar
        .seed_host(StdHost::with_counted_history().with_neoforge_game_classes(false));
    let result = fixture
        .jar
        .invoke_method("demo/Probe", "write", "()I", None, &mut host);
    let mut calls = host.unknown_host_calls();
    calls.sort();
    assert_eq!(result.unwrap(), Value::Int(0), "{calls:?}");
    let entity = "net/minecraft/world/entity/EntityType";
    let dimensions = "Lnet/minecraft/world/entity/EntityDimensions;";
    assert_eq!(
        calls,
        [
            (format!("{entity}#getDimensions(){dimensions}"), 1),
            (format!("{entity}#getWidth()F"), 1),
            (format!("{entity}$Builder#dimensions{dimensions}"), 1),
        ]
    );
}

#[test]
fn null_dimensions_throw_before_registration_and_loot_interning() {
    let fixture = javac_fixture::Fixture::build("entity-dimensions-null", SOURCES);
    let mut host = fixture
        .jar
        .seed_host(StdHost::with_counted_history().with_neoforge_game_classes(false));
    let result = fixture
        .jar
        .invoke_method("demo/Probe", "nullWrite", "()I", None, &mut host);
    assert_eq!(result.unwrap(), Value::Int(0));
    assert_eq!(host.registrations().len(), 1);
    assert_eq!(host.unknown_host_calls(), [("net/minecraft/world/entity/EntityType$Builder#dimensionsLnet/minecraft/world/entity/EntityDimensions;".into(), 1)]);
}

#[test]
fn direct_and_accessor_writes_share_builder_state() {
    let mut sources = SOURCES.to_vec();
    sources.extend([
        (
            "org/spongepowered/asm/mixin/Mixin.java",
            r#"package org.spongepowered.asm.mixin;
public @interface Mixin { Class<?>[] value(); }"#,
        ),
        (
            "org/spongepowered/asm/mixin/gen/Accessor.java",
            r#"package org.spongepowered.asm.mixin.gen;
@java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
public @interface Accessor { String value(); }"#,
        ),
        (
            "demo/SizeAccess.java",
            r#"package demo;
import net.minecraft.world.entity.*;
@org.spongepowered.asm.mixin.Mixin(EntityType.Builder.class)
public interface SizeAccess {
    @org.spongepowered.asm.mixin.gen.Accessor("dimensions") void setDimensions(EntityDimensions d);
    @org.spongepowered.asm.mixin.gen.Accessor("dimensions") EntityDimensions getDimensions();
    @org.spongepowered.asm.mixin.gen.Accessor("lootTable") void setLootTable(net.minecraft.resources.DependantName n);
    @org.spongepowered.asm.mixin.gen.Accessor("lootTable") net.minecraft.resources.DependantName getLootTable();
}"#,
        ),
        (
            "demo/AccessProbe.java",
            r#"package demo;
import net.minecraft.world.entity.*;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
public class AccessProbe {
    public static int mixed() {
        var b = EntityType.Builder.createNothing(MobCategory.MISC).noSave().sized(2, 3);
        var acc = (SizeAccess) (Object) b;
        acc.setDimensions(null);
        var id = Identifier.parse("check:written");
        var key = ResourceKey.create(Registries.ENTITY_TYPE, id);
        try { b.build(key); return 1; }
        catch (NullPointerException expected) {}
        // An accessor read may cache the field. The subsequent direct write replaces it.
        acc.getDimensions();
        b.dimensions = EntityDimensions.fixed(4, 5);
        var read = b.dimensions;
        var product = b.build(key);
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, product);
        product.getWidth();
        return 0;
    }

    public static int loot() {
        var b = EntityType.Builder.createNothing(MobCategory.MISC).noSave();
        var acc = (SizeAccess) (Object) b;
        acc.setLootTable(null);
        var id = Identifier.parse("check:loot");
        var key = ResourceKey.create(Registries.ENTITY_TYPE, id);
        try { b.build(key); return 1; }
        catch (NullPointerException expected) {}
        // As above, for the other field.
        acc.getLootTable();
        b.lootTable = null;
        var read = b.lootTable;
        acc.setDimensions(EntityDimensions.fixed(4, 5));
        var product = b.noLootTable().build(key);
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, product);
        return product.getDefaultLootTable() == (Object) java.util.Optional.empty() ? 0 : 2;
    }

    public static void stopped() {
        var b = EntityType.Builder.createNothing(MobCategory.MISC);
        ((SizeAccess) (Object) b).setLootTable(key -> java.util.Optional.empty());
        b.build(ResourceKey.create(Registries.ENTITY_TYPE, Identifier.parse("check:stopped")));
    }
}"#,
        ),
    ]);
    let fixture = javac_fixture::Fixture::build_with_mod_json_and_extra(
        "entity-dimensions-access",
        &sources,
        r#"{"schemaVersion":1,"id":"dimprobe","version":"1","mixins":["demo.mixins.json"]}"#,
        &[(
            "demo.mixins.json",
            br#"{"required":true,"package":"demo","mixins":["SizeAccess"]}"#,
        )],
    );
    let run = |probe, desc| {
        let mut host = fixture
            .jar
            .seed_host(StdHost::with_counted_history().with_neoforge_game_classes(false));
        let result = fixture
            .jar
            .invoke_method("demo/AccessProbe", probe, desc, None, &mut host);
        let mut calls = host.unknown_host_calls();
        calls.sort();
        (result, calls, host.registrations().len())
    };
    let (result, calls, registered) = run("mixed", "()I");
    assert_eq!(result.unwrap(), Value::Int(0), "{calls:?}");
    assert_eq!(registered, 1);
    // The synthetic accessor cast is unverified. Each of the two writes and
    // two field reads must count independently of that cast and the getter.
    let entity = "net/minecraft/world/entity/EntityType";
    let dimensions = "Lnet/minecraft/world/entity/EntityDimensions;";
    let cast = "demo/SizeAccess#<checkcast>(Ljava/lang/Object;)Ldemo/SizeAccess;";
    assert_eq!(
        calls,
        [
            (cast.into(), 1),
            (format!("{entity}#getWidth()F"), 1),
            (format!("{entity}$Builder#dimensions{dimensions}"), 4),
        ]
    );

    let name = "Lnet/minecraft/resources/DependantName;";
    let (result, calls, registered) = run("loot", "()I");
    assert_eq!(result.unwrap(), Value::Int(0), "{calls:?}");
    assert_eq!(registered, 1);
    assert_eq!(
        calls,
        [
            (cast.into(), 1),
            (format!("{entity}$Builder#dimensions{dimensions}"), 1),
            (format!("{entity}$Builder#lootTable{name}"), 4),
        ]
    );

    let (result, calls, registered) = run("stopped", "()V");
    assert!(
        matches!(&result, Err(NativeError::UnknownHostCall(call)) if call.name == "build"),
        "{result:?}"
    );
    assert_eq!(registered, 0);
    assert_eq!(
        calls,
        [
            (cast.into(), 1),
            (
                format!("{entity}$Builder#build(Lnet/minecraft/resources/ResourceKey;)L{entity};"),
                1
            ),
            (format!("{entity}$Builder#lootTable{name}"), 1),
        ]
    );
}

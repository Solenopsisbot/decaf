//! Java 25 / 26.3 in the writable bootstrap window returns zero for each
//! branch. Only demo/ ships, so the interpreter supplies every game call.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{HostKind, HostRef, NativeError, StdHost, Value, optional_wrap};

const SOURCES: &[(&str, &str)] = &[
    (
        "net/minecraft/resources/Identifier.java",
        r#"package net.minecraft.resources;
public final class Identifier {
    public static Identifier parse(String s) { return null; }
    public Identifier withPrefix(String s) { return null; }
    public Identifier withSuffix(String s) { return null; }
    public Identifier withPath(String s) { return null; }
    public Identifier withPath(java.util.function.UnaryOperator<String> op) { return null; }
}"#,
    ),
    (
        "net/minecraft/resources/ResourceKey.java",
        r#"package net.minecraft.resources;
public final class ResourceKey<T> {
    public static <T> ResourceKey<T> create(ResourceKey<?> parent, Identifier id) { return null; }
    public Identifier identifier() { return null; }
    public Identifier registry() { return null; }
}"#,
    ),
    (
        "net/minecraft/core/registries/Registries.java",
        r#"package net.minecraft.core.registries;
import net.minecraft.resources.ResourceKey;
public class Registries { public static final ResourceKey<?> ENTITY_TYPE = null, LOOT_TABLE = null; }"#,
    ),
    (
        "net/minecraft/resources/DependantName.java",
        "package net.minecraft.resources; public interface DependantName { Object get(ResourceKey<?> key); }",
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
        "net/minecraft/core/Holder.java",
        "package net.minecraft.core; public interface Holder { class Reference implements Holder {} }",
    ),
    (
        "net/minecraft/core/Registry.java",
        r#"package net.minecraft.core;
import net.minecraft.resources.Identifier;
public interface Registry {
    static Object register(Registry r, Identifier id, Object o) { return null; }
    static Holder.Reference registerForHolder(Registry r, Identifier id, Object o) { return null; }
}"#,
    ),
    (
        "net/minecraft/world/entity/MobCategory.java",
        "package net.minecraft.world.entity; public enum MobCategory { MISC }",
    ),
    (
        "net/minecraft/world/entity/EntityDimensions.java",
        "package net.minecraft.world.entity; public class EntityDimensions { public static EntityDimensions fixed(float w, float h) { return null; } }",
    ),
    (
        "net/minecraft/world/entity/EntityType.java",
        r#"package net.minecraft.world.entity;
import net.minecraft.resources.ResourceKey;
public class EntityType {
    public java.util.Optional<ResourceKey<?>> getDefaultLootTable() { return null; }
    public static class Builder {
        // Private in 26.3. An access widener opens them to a plain putfield.
        public net.minecraft.resources.DependantName lootTable;
        public EntityDimensions dimensions;
        public static Builder createNothing(MobCategory c) { return null; }
        public Builder alwaysUpdateVelocity(boolean flag) { return null; }
        public Builder canPotentiallyExecuteCommands(boolean flag) { return null; }
        public Builder noSave() { return null; }
        public Builder sized(float w, float h) { return null; }
        public Builder noLootTable() { return null; }
        public EntityType build(ResourceKey<?> k) { return null; }
    }
}"#,
    ),
    (
        "demo/Probe.java",
        r#"package demo;
import java.util.Optional;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
import net.minecraft.world.entity.*;

public class Probe {
    public static void dropped(int which) {
        var id = Identifier.parse("check:dropped");
        var b = EntityType.Builder.createNothing(which == 2 ? null : MobCategory.MISC);
        // Fabric injects these setters. Discarding the result must not
        // authorize a build that omits the default loot key.
        if (which == 1) b.canPotentiallyExecuteCommands(true);
        else b.alwaysUpdateVelocity(true);
        b.build(ResourceKey.create(Registries.ENTITY_TYPE, id));
        var late = Identifier.parse("check:entities/dropped");
        if (ResourceKey.create(Registries.LOOT_TABLE, late).identifier() == late)
            throw new AssertionError("late caller won the loot key");
    }

    public static void written(int which) {
        var b = EntityType.Builder.createNothing(which == 1 ? null : MobCategory.MISC);
        if (which == 2) b.noLootTable();
        b.lootTable = key -> Optional.empty();
        // A discarded build must not keep the replaced default.
        b.build(ResourceKey.create(Registries.ENTITY_TYPE, Identifier.parse("check:written")));
    }

    public static int nulled() {
        try { ((EntityType.Builder) null).lootTable = null; return 1; }
        catch (NullPointerException expected) {}
        var b = EntityType.Builder.createNothing(MobCategory.MISC);
        var id = Identifier.parse("check:nulled");
        var key = ResourceKey.create(Registries.ENTITY_TYPE, id);
        b.lootTable = null;
        try { b.build(key); return 2; }
        catch (NullPointerException expected) {}
        var late = Identifier.parse("check:entities/nulled");
        if (ResourceKey.create(Registries.LOOT_TABLE, late).identifier() != late) return 3;
        var empty = b.noLootTable().build(key);
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, empty);
        return empty.getDefaultLootTable() == (Object) Optional.empty() ? 0 : 4;
    }

    static boolean fails(EntityType.Builder b, ResourceKey<?> key, String why) {
        try { b.build(key); return false; }
        catch (NullPointerException e) { return e.getMessage().contains(why); }
    }

    // Java reads the key's name, the size, the key's id, then the loot table.
    public static int order() {
        var id = Identifier.parse("check:order");
        var key = ResourceKey.create(Registries.ENTITY_TYPE, id);
        var b = EntityType.Builder.createNothing(MobCategory.MISC);
        b.lootTable = null;
        b.dimensions = null;
        if (!fails(b, null, "\"name\" is null")) return 1;
        b.noSave();
        if (!fails(b, null, "\"this.dimensions\" is null")) return 2;
        // noLootTable restores the loot table and leaves the size as it was.
        b.noLootTable();
        if (!fails(b, key, "\"this.dimensions\" is null")) return 3;
        b.lootTable = null;
        b.sized(1, 1);
        if (!fails(b, null, "\"id\" is null")) return 4;
        if (!fails(b, key, "\"this.lootTable\" is null")) return 5;
        b.dimensions = EntityDimensions.fixed(4, 5);
        var empty = b.noLootTable().build(key);
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, empty);
        return empty.getDefaultLootTable() == (Object) Optional.empty() ? 0 : 6;
    }

    public static int repeat() {
        var b = EntityType.Builder.createNothing(MobCategory.MISC).noSave();
        var key = ResourceKey.create(Registries.ENTITY_TYPE, Identifier.parse("check:one"));
        var a = b.build(key);
        var c = b.build(key);
        Registry.register(BuiltInRegistries.ENTITY_TYPE, Identifier.parse("check:one_a"), a);
        Registry.registerForHolder(BuiltInRegistries.ENTITY_TYPE, Identifier.parse("check:one_b"), c);
        var left = a.getDefaultLootTable();
        var right = c.getDefaultLootTable();
        if (left != a.getDefaultLootTable() || right != c.getDefaultLootTable()) return 1;
        if (left.orElseThrow() != right.orElseThrow()) return 2;
        if (left == right || !left.equals(right)) return 3;
        if (left == Optional.of(left.orElseThrow())) return 4;
        var empty = b.noLootTable().build(key);
        Registry.register(BuiltInRegistries.ENTITY_TYPE, Identifier.parse("check:empty"), empty);
        if (empty.getDefaultLootTable() != (Object) Optional.empty()) return 5;
        return left == a.getDefaultLootTable() ? 0 : 6;
    }

    public static int prefix() {
        var id = Identifier.parse("check:prefix");
        var b = EntityType.Builder.createNothing(MobCategory.MISC).noSave();
        var a = b.build(ResourceKey.create(Registries.ENTITY_TYPE, id));
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, a);
        var late = id.withPrefix("entities/");
        var key = ResourceKey.create(Registries.LOOT_TABLE, late);
        if (a.getDefaultLootTable().orElseThrow() != key) return 1;
        if (key.identifier() == late || !key.identifier().equals(late)) return 2;
        if (key.registry() != Registries.LOOT_TABLE.identifier()) return 3;
        if (late == id.withPath("entities/prefix") || late == late.withPath(p -> p)) return 4;
        return late == late.withSuffix("") || late == late.withPrefix("") ? 5 : 0;
    }

    public static int early() {
        var name = Identifier.parse("minecraft:loot_table");
        var first = Identifier.parse("check:entities/early");
        var parent = ResourceKey.create(Registries.ENTITY_TYPE, name);
        var key = ResourceKey.create((ResourceKey) parent, first);
        var id = Identifier.parse("check:early");
        var b = EntityType.Builder.createNothing(MobCategory.MISC).noSave();
        var a = b.build(ResourceKey.create(Registries.ENTITY_TYPE, id));
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, a);
        var stored = a.getDefaultLootTable().orElseThrow();
        if (stored != key || stored.registry() != name || stored.identifier() != first) return 1;
        if (stored.registry() == Registries.LOOT_TABLE.identifier()) return 2;
        return stored.identifier() == id.withPrefix("entities/") ? 3 : 0;
    }

    public static int wrappers() {
        var a = Optional.of("x");
        var b = Optional.ofNullable("x");
        if (a == b || !a.equals(b) || a == a.map(x -> x)) return 1;
        if (a != a.filter(x -> true) || a != Optional.of(a).get()) return 2;
        return Optional.ofNullable(null) == Optional.empty() ? 0 : 3;
    }

    public static boolean compare(Object id, Object wrapper) {
        return (id == Identifier.parse("check:one")) & (Optional.of("x") == wrapper);
    }
}"#,
    ),
];

#[test]
fn loot_fields_keep_the_live_winners_and_each_build_owns_its_optional() {
    let fixture = javac_fixture::Fixture::build("entity-loot-identity", SOURCES);
    for method in ["repeat", "prefix", "early", "wrappers"] {
        let mut host = fixture
            .jar
            .seed_host(StdHost::with_counted_history().with_neoforge_game_classes(false));
        let result = fixture
            .jar
            .invoke_method("demo/Probe", method, "()I", None, &mut host);
        assert_eq!(
            result.unwrap(),
            Value::Int(0),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
        assert!(
            host.unknown_host_calls().is_empty(),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }

    // Neither a reconstructed key nor a wrapper rebuilt from a field's
    // contents proves a distinct allocation. Evaluate both comparisons.
    let mut host = fixture.jar.seed_host(StdHost::with_counted_history());
    let id = Value::Host(HostRef::new(HostKind::Identifier, "check:one"));
    let wrapper = optional_wrap(Value::Ref(Some("x".into())));
    fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "compare",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            None,
            &[id, wrapper],
            &mut host,
        )
        .unwrap();
    assert_eq!(
        host.unknown_host_calls(),
        [(
            "java/lang/Object#if_acmp(Ljava/lang/Object;Ljava/lang/Object;)Z".into(),
            2
        )]
    );
}

#[test]
fn discarded_unknown_setter_cannot_publish_a_product_without_its_loot_key() {
    let fixture = javac_fixture::Fixture::build("entity-loot-dropped", SOURCES);
    for which in 0..3 {
        let mut host = fixture
            .jar
            .seed_host(StdHost::with_counted_history().with_neoforge_game_classes(false));
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "dropped",
            "(I)V",
            None,
            &[Value::Int(which)],
            &mut host,
        );
        assert!(
            matches!(&answer, Err(NativeError::UnknownHostCall(call))
                if call.name == "build" && call.owner == "net/minecraft/world/entity/EntityType$Builder"),
            "{which}: {answer:?}"
        );
        assert_eq!(host.unknown_host_call_count(), 2);
        assert!(host.unknown_host_calls().iter().any(|(name, count)| {
            name.starts_with("net/minecraft/world/entity/EntityType$Builder#build(") && *count == 1
        }));
        assert!(host.registrations().is_empty());
    }
}

const BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";
const LOOT_FIELD: &str = "lootTableLnet/minecraft/resources/DependantName;";

#[test]
fn a_written_loot_table_stops_the_build_instead_of_interning_the_default() {
    let fixture = javac_fixture::Fixture::build("entity-loot-written", SOURCES);
    for which in 0..3 {
        let mut host = fixture
            .jar
            .seed_host(StdHost::with_counted_history().with_neoforge_game_classes(false));
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "written",
            "(I)V",
            None,
            &[Value::Int(which)],
            &mut host,
        );
        assert!(
            matches!(&answer, Err(NativeError::UnknownHostCall(call))
                if call.name == "build" && call.owner == BUILDER),
            "{which}: {answer:?}"
        );
        let mut calls = host.unknown_host_calls();
        calls.sort();
        assert_eq!(
            calls,
            [
                (
                    format!(
                        "{BUILDER}#build(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;"
                    ),
                    1
                ),
                (format!("{BUILDER}#{LOOT_FIELD}"), 1),
            ],
            "{which}"
        );
        assert!(host.registrations().is_empty());
    }
}

#[test]
fn a_null_loot_table_throws_before_the_key_exists_and_no_loot_table_recovers() {
    let fixture = javac_fixture::Fixture::build("entity-loot-nulled", SOURCES);
    let dimensions = "dimensionsLnet/minecraft/world/entity/EntityDimensions;";
    for (probe, expected) in [
        ("nulled", vec![(format!("{BUILDER}#{LOOT_FIELD}"), 1)]),
        (
            "order",
            vec![
                (format!("{BUILDER}#{dimensions}"), 2),
                (format!("{BUILDER}#{LOOT_FIELD}"), 2),
            ],
        ),
    ] {
        let mut host = fixture
            .jar
            .seed_host(StdHost::with_counted_history().with_neoforge_game_classes(false));
        let result = fixture
            .jar
            .invoke_method("demo/Probe", probe, "()I", None, &mut host);
        assert_eq!(result.unwrap(), Value::Int(0), "{probe}");
        assert_eq!(host.registrations().len(), 1, "{probe}");
        let mut calls = host.unknown_host_calls();
        calls.sort();
        assert_eq!(calls, expected, "{probe}");
    }
}

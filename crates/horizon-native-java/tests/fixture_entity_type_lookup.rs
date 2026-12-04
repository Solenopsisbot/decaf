#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/entity_type_lookup/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/entity_type_lookup/java25.txt");
const STUBS: &[(&str, &str)] = &[
    (
        "net/minecraft/core/Holder.java",
        "package net.minecraft.core; public interface Holder<T> { class Reference<T> implements Holder<T> {} }",
    ),
    (
        "net/minecraft/resources/Identifier.java",
        "package net.minecraft.resources; public final class Identifier { public static Identifier parse(String s){ throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/world/entity/EntityType.java",
        "package net.minecraft.world.entity; public class EntityType<T>{}",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core; import net.minecraft.resources.Identifier; import java.util.Optional; public interface Registry<T>{ Optional<T> getOptional(Identifier i); Optional<Holder.Reference<T>> get(Identifier i); T getValue(Identifier i); boolean containsKey(Identifier i); }",
    ),
    (
        "net/minecraft/core/DefaultedRegistry.java",
        "package net.minecraft.core; public interface DefaultedRegistry<T> extends Registry<T>{}",
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        "package net.minecraft.core.registries; import net.minecraft.core.DefaultedRegistry; import net.minecraft.world.entity.EntityType; public final class BuiltInRegistries { public static final DefaultedRegistry<EntityType<?>> ENTITY_TYPE=null; public static final DefaultedRegistry<Object> BLOCK=null; }",
    ),
];

#[test]
fn rows_match_java25() {
    let mut sources = STUBS.to_vec();
    sources.push(("demo/Probe.java", PROBE));
    let fixture = Fixture::build("entity-type-lookup", &sources);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut host, "rows"), ORACLE.trim());
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

/// The entity type registry holds its complete captured 26.3 key set (161
/// entries, equal to the real registry's `keySet()`), so `getOptional` for an
/// id in neither that table nor the run's registrations is exactly Java's empty
/// `Optional` (#721). `java25-absent.txt` is that answer, captured by running
/// the same probe on Temurin 25.0.5+8 against the real 26.3 server jar.
#[test]
fn othermod_lookup_answers_absent() {
    let mut sources = STUBS.to_vec();
    sources.push(("demo/Probe.java", PROBE));
    let fixture = Fixture::build("entity-type-lookup-absent", &sources);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(
        fixture.text_on(&mut host, "othermod"),
        include_str!("fixtures/entity_type_lookup/java25-absent.txt").trim()
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

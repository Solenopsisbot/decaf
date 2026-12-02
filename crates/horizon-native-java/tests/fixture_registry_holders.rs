//! Registry holder membership and lookup answers from captured vanilla keys.
//!
//! The rows in `fixtures/registry_holders/java25.txt` were captured by running
//! the same probe with the JDK 25 mock registry implementation. Unknown rows
//! are listed in `counted_rows` and assert the host's unknown-call accounting.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/registry_holders/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/registry_holders/java25.txt");

const STUBS: &[(&str, &str)] = &[
    (
        "net/minecraft/resources/Identifier.java",
        "package net.minecraft.resources; public final class Identifier { public static Identifier parse(String value) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core; import java.util.Optional; import net.minecraft.resources.Identifier; import net.minecraft.resources.ResourceKey; public interface Registry<T> { Optional<T> get(Identifier id); Optional<T> getOptional(Identifier id); T getValue(Identifier id); T getValue(ResourceKey<?> key); Optional<ResourceKey<T>> getResourceKey(Object value); Identifier getKey(Object value); boolean containsKey(Identifier id); }",
    ),
    (
        "net/minecraft/core/DefaultedRegistry.java",
        "package net.minecraft.core; public interface DefaultedRegistry<T> extends Registry<T> {}",
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        "package net.minecraft.core.registries; import net.minecraft.core.DefaultedRegistry; public final class BuiltInRegistries { public static final DefaultedRegistry<Object> BLOCK = null; public static final DefaultedRegistry<Object> ITEM = null; public static final DefaultedRegistry<Object> ENTITY_TYPE = null; public static final DefaultedRegistry<Object> BIOME = null; }",
    ),
    (
        "net/minecraft/resources/ResourceKey.java",
        "package net.minecraft.resources; public final class ResourceKey<T> {}",
    ),
];

fn fixture(name: &str) -> Fixture {
    let mut sources = STUBS.to_vec();
    sources.push(("demo/Probe.java", PROBE));
    Fixture::build(name, &sources)
}

#[test]
fn captured_registry_rows_match_java25() {
    let fixture = fixture("registry-holders");
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut host, "rows"), ORACLE.trim());
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn unknown_registry_rows_are_counted_and_later_reads_remain_counted() {
    let fixture = fixture("registry-holders-counted");
    let mut host = fixture.jar.seed_host(StdHost::new());
    let counted_rows = [
        (
            "unknownBlockContains",
            "net/minecraft/core/DefaultedRegistry#containsKey(Lnet/minecraft/resources/Identifier;)Z",
        ),
        (
            "unknownItemGet",
            "net/minecraft/core/DefaultedRegistry#get(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
        ),
        (
            "unknownBiomeContains",
            "net/minecraft/core/DefaultedRegistry#containsKey(Lnet/minecraft/resources/Identifier;)Z",
        ),
        (
            "unknownBiomeGet",
            "net/minecraft/core/DefaultedRegistry#getOptional(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
        ),
        (
            "unknownEntityContains",
            "net/minecraft/core/DefaultedRegistry#containsKey(Lnet/minecraft/resources/Identifier;)Z",
        ),
        (
            "unknownEntityGet",
            "net/minecraft/core/DefaultedRegistry#getOptional(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
        ),
        (
            "unknownEntityValue",
            "net/minecraft/core/DefaultedRegistry#getValue(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
        ),
    ];
    for (method, call) in counted_rows {
        let before = host.unknown_host_call_count();
        let _ = fixture.text_on(&mut host, method);
        assert_eq!(host.unknown_host_call_count(), before + 1, "{method}");
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(name, count)| name == call && *count >= 1),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
    let before = host.unknown_host_call_count();
    let _ = fixture.text_on(&mut host, "laterRead");
    assert_eq!(host.unknown_host_call_count(), before);
}

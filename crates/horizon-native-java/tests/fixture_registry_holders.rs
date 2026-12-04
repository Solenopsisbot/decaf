//! Registry holder membership and lookup answers from captured vanilla keys.
//!
//! The rows in `fixtures/registry_holders/java25.txt` were captured by running
//! the same probe against the real 26.3 server jar on Temurin 25.0.5+8, after
//! SharedConstants.tryDetectVersion() and Bootstrap.bootStrap(). The capture
//! runner and reproducible command are in fixtures/registry_holders/oracle/. Unknown rows
//! are listed in `counted_rows` and assert the host's unknown-call accounting.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{NativeError, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/registry_holders/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/registry_holders/java25.txt");

const STUBS: &[(&str, &str)] = &[
    (
        "net/minecraft/core/Holder.java",
        "package net.minecraft.core; import net.minecraft.resources.*; public interface Holder<T> { T value(); boolean isBound(); boolean is(Identifier id); boolean is(ResourceKey<T> key); class Reference<T> implements Holder<T> { public T value(){throw new AssertionError();} public boolean isBound(){throw new AssertionError();} public boolean is(Identifier id){throw new AssertionError();} public boolean is(ResourceKey<T> key){throw new AssertionError();} public ResourceKey<T> key(){throw new AssertionError();} } }",
    ),
    (
        "net/minecraft/resources/Identifier.java",
        "package net.minecraft.resources; public final class Identifier { public static Identifier parse(String value) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core; import java.util.Optional; import net.minecraft.resources.Identifier; import net.minecraft.resources.ResourceKey; public interface Registry<T> { Optional<Holder.Reference<T>> get(Identifier id); Optional<Holder.Reference<T>> get(ResourceKey<T> key); Optional<T> getOptional(Identifier id); Optional<T> getOptional(ResourceKey<T> key); ResourceKey<? extends Registry<T>> key(); static <R, T extends R> Holder.Reference<T> registerForHolder(Registry<R> registry, Identifier id, T value) { throw new AssertionError(); } T getValue(Identifier id); T getValue(ResourceKey<T> key); Optional<ResourceKey<T>> getResourceKey(T value); Identifier getKey(T value); boolean containsKey(Identifier id); }",
    ),
    (
        "net/minecraft/core/DefaultedRegistry.java",
        "package net.minecraft.core; public interface DefaultedRegistry<T> extends Registry<T> {}",
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        "package net.minecraft.core.registries; import net.minecraft.core.DefaultedRegistry; public final class BuiltInRegistries { public static final DefaultedRegistry<Object> BLOCK = null; public static final DefaultedRegistry<Object> ITEM = null; public static final DefaultedRegistry<Object> ENTITY_TYPE = null; public static final net.minecraft.core.Registry<Object> MOB_EFFECT = null; }",
    ),
    (
        "net/minecraft/resources/ResourceKey.java",
        "package net.minecraft.resources; public final class ResourceKey<T> { public static <T> ResourceKey<T> create(ResourceKey<? extends net.minecraft.core.Registry<T>> registry, Identifier id) { throw new AssertionError(); } public static <T> ResourceKey<net.minecraft.core.Registry<T>> createRegistryKey(Identifier id) { throw new AssertionError(); } }",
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
    assert_eq!(
        fixture.text_on(&mut host, "rows"),
        ORACLE.lines().next().unwrap()
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn holder_members_and_identity_match_real_java25() {
    let fixture = fixture("registry-holder-members");
    assert_eq!(ORACLE.lines().count(), 2);
    for (method, expected) in ["holders"].into_iter().zip(ORACLE.lines().skip(1)) {
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(fixture.text_on(&mut host, method), expected, "{method}");
        assert!(
            host.unknown_host_calls().is_empty(),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
}

/// Every registry whose captured contents are not complete counts its own
/// lookup exactly once: the `minecraft:block` and `minecraft:mob_effect`
/// tables cannot prove an id absent. Since #705 a counted reference is opaque:
/// the `containsKey` rows answer the counted boolean placeholder, and the
/// `Optional`/value rows refuse when the probe observes the opaque answer
/// (`isPresent()`, `!= null`), naming that lookup. A later lookup of a known
/// key stays exact and uncounted.
#[test]
fn unknown_registry_rows_are_counted_and_later_reads_remain_counted() {
    let fixture = fixture("registry-holders-counted");
    let mut host = fixture.jar.seed_host(StdHost::new());
    // (probe, counted lookup, whether the probe refuses on the lookup's answer)
    let counted_rows = [
        (
            "unknownBlockContains",
            "net/minecraft/core/DefaultedRegistry#containsKey(Lnet/minecraft/resources/Identifier;)Z",
            false,
        ),
        (
            "unknownRegistryContains",
            "net/minecraft/core/Registry#containsKey(Lnet/minecraft/resources/Identifier;)Z",
            false,
        ),
        (
            "unknownRegistryGet",
            "net/minecraft/core/Registry#getOptional(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
            true,
        ),
        (
            "unknownEntityValue",
            "net/minecraft/core/DefaultedRegistry#getValue(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
            true,
        ),
    ];
    for (method, call, refuses) in counted_rows {
        let call_before = host
            .unknown_host_calls()
            .iter()
            .find(|(name, _)| name == call)
            .map_or(0, |(_, count)| *count);
        let before = host.unknown_host_call_count();
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        match &answer {
            Err(NativeError::UnknownValueUsed { call: used }) if refuses => assert_eq!(
                format!("{}#{}{}", used.owner, used.name, used.descriptor),
                call,
                "{method}"
            ),
            // The counted boolean's neutral placeholder; not the JVM's answer.
            Ok(Value::Ref(Some(_))) if !refuses => {}
            other => panic!("{method}: unexpected {other:?}"),
        }
        assert_eq!(host.unknown_host_call_count(), before + 1, "{method}");
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(name, count)| name == call && *count == call_before + 1),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
    let before = host.unknown_host_call_count();
    let _ = fixture.text_on(&mut host, "laterRead");
    assert_eq!(host.unknown_host_call_count(), before);
}

/// The item and entity type registries hold their complete captured 26.3 key
/// sets (1,658 and 161 entries, both equal to the real registry's `keySet()`),
/// so an id in neither the table nor the run's registrations is exactly
/// Java's absent entry (#721). The oracle line is `java25-absent.txt`, captured
/// by running the same probe on Temurin 25.0.5+8 against the real 26.3 server
/// jar.
#[test]
fn absent_item_and_entity_rows_match_java25() {
    let fixture = fixture("registry-holders-absent");
    let mut host = fixture.jar.seed_host(StdHost::new());
    let expected = include_str!("fixtures/registry_holders/java25-absent.txt");
    let methods = [
        "unknownItemGet",
        "unknownItemKeyGet",
        "unknownItemKeyOptional",
        "unknownEntityContains",
        "unknownEntityGet",
    ];
    for (method, answer) in methods.into_iter().zip(expected.trim().split('|')) {
        assert_eq!(fixture.text_on(&mut host, method), answer, "{method}");
    }
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

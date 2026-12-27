//! Registry membership answers for a built-in registry (#721): a vanilla id
//! and an id the run registered answer exactly through `containsKey`,
//! `getOptional` and `get`; an id the host did not observe is counted, never
//! answered `false`, because the host is one jar's and another mod's
//! registration is invisible to it.
//!
//! The rows in `fixtures/registry_contains_vanilla/java25.txt` were captured
//! by running the same probe on Temurin 25.0.5+8 against the real 26.3 server
//! jar; the runner and its command are in the fixture's `oracle/`. The
//! missing-id and block rows are counted and asserted as counted here. The
//! stubs exist only for `javac`: only `demo/` ships, so every call reaches the
//! host's model as a real mod's does.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{NativeError, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/registry_contains_vanilla/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/registry_contains_vanilla/java25.txt");

const STUBS: &[(&str, &str)] = &[
    (
        "net/minecraft/core/Holder.java",
        "package net.minecraft.core; public interface Holder<T> { class Reference<T> implements Holder<T> {} }",
    ),
    (
        "net/minecraft/resources/Identifier.java",
        "package net.minecraft.resources; public final class Identifier { public static Identifier fromNamespaceAndPath(String namespace, String path) { throw new AssertionError(); } public static Identifier withDefaultNamespace(String path) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core; import java.util.Optional; import net.minecraft.resources.Identifier; public interface Registry<T> { Optional<Holder.Reference<T>> get(Identifier id); Optional<T> getOptional(Identifier id); boolean containsKey(Identifier id); static <V, T extends V> T register(Registry<V> registry, Identifier id, T value) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/core/DefaultedRegistry.java",
        "package net.minecraft.core; public interface DefaultedRegistry<T> extends Registry<T> {}",
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        "package net.minecraft.core.registries; import net.minecraft.core.DefaultedRegistry; public final class BuiltInRegistries { public static final DefaultedRegistry<Object> ITEM = null; public static final DefaultedRegistry<Object> BLOCK = null; }",
    ),
];

fn fixture(name: &str) -> Fixture {
    let mut sources = STUBS.to_vec();
    sources.push(("demo/Probe.java", PROBE));
    Fixture::build(name, &sources)
}

fn register_probe_item(fixture: &Fixture, host: &mut StdHost) {
    fixture
        .jar
        .invoke_method("demo/Probe", "register", "()V", None, host)
        .expect("the probe's registration");
}

fn counted_contains(host: &StdHost) -> usize {
    host.unknown_host_calls()
        .iter()
        .find(|(name, _)| {
            name == "net/minecraft/core/DefaultedRegistry#containsKey(Lnet/minecraft/resources/Identifier;)Z"
        })
        .map_or(0, |(_, count)| *count)
}

#[test]
fn vanilla_and_modded_item_ids_match_java25() {
    let fixture = fixture("registry-contains-vanilla");
    let mut host = fixture.jar.seed_host(StdHost::new());
    // `Registry.register` into the built-in item registry: a mod-registered
    // id, which the host records and answers exactly.
    register_probe_item(&fixture, &mut host);
    assert_eq!(fixture.text_on(&mut host, "rows"), ORACLE.trim());
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

/// The host holds one jar's registrations: an id it never saw is Java's
/// absent entry only if no other mod registered it, and the other mods are
/// invisible here. So `containsKey`, `getOptional` and `get` count it (#696's
/// rule, #721 review).
#[test]
fn an_id_the_host_never_saw_is_counted() {
    let fixture = fixture("registry-contains-vanilla-missing");
    let mut host = fixture.jar.seed_host(StdHost::new());
    // (probe, counted lookup, whether the probe refuses on its answer)
    let rows = [
        (
            "missingContains",
            "net/minecraft/core/DefaultedRegistry#containsKey(Lnet/minecraft/resources/Identifier;)Z",
            false,
        ),
        (
            "missingOptional",
            "net/minecraft/core/DefaultedRegistry#getOptional(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
            true,
        ),
        (
            "missingHolder",
            "net/minecraft/core/DefaultedRegistry#get(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
            true,
        ),
    ];
    for (method, call, refuses) in rows {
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
    // A later known membership read stays exact and uncounted.
    let before = host.unknown_host_call_count();
    assert_eq!(fixture.text_on(&mut host, "laterRead"), "true");
    assert_eq!(host.unknown_host_call_count(), before);
}

/// The block registry's captured 26.3 table holds all 1,286 vanilla ids (the
/// 878 `Blocks` fields plus the 408 color-collection ids): a captured vanilla
/// block such as `minecraft:black_bed` answers `true` without counting, while
/// an id absent from the table is counted (never answered `false`, never a
/// guessed `true`).
#[test]
fn block_rows_without_a_captured_id_are_counted() {
    let fixture = fixture("registry-contains-vanilla-block");
    let mut host = fixture.jar.seed_host(StdHost::new());
    let before = counted_contains(&host);
    let total = host.unknown_host_call_count();
    assert_eq!(fixture.text_on(&mut host, "coloredBlock"), "true");
    assert_eq!(host.unknown_host_call_count(), total);
    assert_eq!(counted_contains(&host), before);

    let before = counted_contains(&host);
    let total = host.unknown_host_call_count();
    match fixture.jar.invoke_method_with_args(
        "demo/Probe",
        "missingBlock",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    ) {
        // The counted boolean's neutral placeholder; not the JVM's answer.
        Ok(Value::Ref(Some(_))) => {}
        other => panic!("missingBlock: unexpected {other:?}"),
    }
    assert_eq!(host.unknown_host_call_count(), total + 1, "missingBlock");
    assert_eq!(counted_contains(&host), before + 1, "missingBlock");
}

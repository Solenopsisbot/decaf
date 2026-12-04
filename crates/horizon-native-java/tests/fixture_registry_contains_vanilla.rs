//! Registry membership answers for a built-in registry (#721): a vanilla id,
//! an id the run registered, and an id that is really missing, through
//! `containsKey`, `getOptional` and `get`.
//!
//! The rows in `fixtures/registry_contains_vanilla/java25.txt` were captured
//! by running the same probe on Temurin 25.0.5+8 against the real 26.3 server
//! jar; the runner and its command are in the fixture's `oracle/`. The block
//! registry's captured table is not complete, so its lookups are counted and
//! asserted as counted here. The stubs exist only for `javac`: only `demo/`
//! ships, so every call reaches the host's model as a real mod's does.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};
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

#[test]
fn vanilla_modded_and_missing_item_ids_match_java25() {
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

/// The block registry's captured `Blocks` table is 878 of its 1,286 entries,
/// so the model does not hold its complete contents: an id it lacks is counted
/// (never answered `false`, and never a guessed `true`), and a later known read
/// stays exact.
#[test]
fn a_registry_without_complete_contents_counts_absent_lookups() {
    let fixture = fixture("registry-contains-vanilla-counted");
    let mut host = fixture.jar.seed_host(StdHost::new());
    const CONTAINS: &str =
        "net/minecraft/core/DefaultedRegistry#containsKey(Lnet/minecraft/resources/Identifier;)Z";
    // `minecraft:black_bed` is in the real registry but not in the captured
    // `Blocks` table; `minecraft:not_a_real_block` is in no registry.
    for method in ["coloredBlock", "missingBlock"] {
        let before = host.unknown_host_call_count();
        match fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        ) {
            // The counted boolean's neutral placeholder; not the JVM's answer.
            Ok(Value::Ref(Some(_))) => {}
            other => panic!("{method}: unexpected {other:?}"),
        }
        assert_eq!(host.unknown_host_call_count(), before + 1, "{method}");
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(name, _)| name == CONTAINS),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
    let before = host.unknown_host_call_count();
    assert_eq!(fixture.text_on(&mut host, "laterRead"), "true");
    assert_eq!(host.unknown_host_call_count(), before);
}

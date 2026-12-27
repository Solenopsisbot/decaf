//! #721 review: when is an id that this host did not observe in a registry?
//!
//! The runtime builds one `StdHost` per jar, so a host's absence is not the
//! game registry's absence. Another mod's registration, a registration the
//! host counted (a `WritableRegistry` call, an id that went through a game
//! call), and a `DeferredRegister` the mod never handed to its bus are three
//! ways an entry is in the game while the host never saw its id. Each row
//! either answers Java's value or is counted; the values are
//! `fixtures/registry_membership/java25.txt`, captured by running the same
//! probe on Temurin 25.0.5+8 against the real 26.3 server jar and NeoForge
//! 26.3.0.101 (`oracle/Capture.java`, command in the fixture's README).
//!
//! The one row that stays exact is the register the host saw never join a
//! bus: NeoForge only adds a register's entries through the listener
//! `register(IEventBus)` installs, so they are not in the registry (Java
//! `false`). A register the host saw escape to an omitted helper
//! (`reachable_taint.rs`) may have joined one there, so its ids count too.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::neoforge_lifecycle::LoadingStage;
use horizon_native_java::{ExecutionBudget, NativeError, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/registry_membership/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/registry_membership/java25.txt");
const SERVER_ORACLE: &str = include_str!("fixtures/registry_membership/java25-neoforge-server.txt");

const STUBS: &[(&str, &str)] = &[
    (
        "net/minecraft/resources/Identifier.java",
        "package net.minecraft.resources; public final class Identifier { public static Identifier parse(String t) { throw new AssertionError(); } public static Identifier fromNamespaceAndPath(String a, String b) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/resources/ResourceKey.java",
        "package net.minecraft.resources; public class ResourceKey<T> { public static <T> ResourceKey<T> create(ResourceKey<? extends net.minecraft.core.Registry<T>> r, Identifier id) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/core/registries/Registries.java",
        "package net.minecraft.core.registries; public final class Registries { public static final net.minecraft.resources.ResourceKey<net.minecraft.core.Registry<net.minecraft.world.item.Item>> ITEM = null; }",
    ),
    (
        "net/minecraft/core/RegistrationInfo.java",
        "package net.minecraft.core; public final class RegistrationInfo { public static final RegistrationInfo BUILT_IN = null; }",
    ),
    (
        "net/minecraft/core/Holder.java",
        "package net.minecraft.core; public interface Holder<T> { T value(); boolean isBound(); interface Reference<T> extends Holder<T> {} }",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core; import java.util.Optional; import net.minecraft.resources.*; public interface Registry<T> { boolean containsKey(Identifier id); Optional<T> getOptional(Identifier id); static <V, T extends V> T register(Registry<V> r, Identifier id, T v) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/core/WritableRegistry.java",
        "package net.minecraft.core; import net.minecraft.resources.*; public interface WritableRegistry<T> extends Registry<T> { Holder.Reference<T> register(ResourceKey<T> key, T value, RegistrationInfo info); }",
    ),
    (
        "net/minecraft/core/DefaultedRegistry.java",
        "package net.minecraft.core; public interface DefaultedRegistry<T> extends Registry<T> {}",
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        "package net.minecraft.core.registries; import net.minecraft.core.DefaultedRegistry; public final class BuiltInRegistries { public static final DefaultedRegistry<Object> ITEM = null; public static final DefaultedRegistry<Object> ENTITY_TYPE = null; }",
    ),
    (
        "net/minecraft/util/StringUtil.java",
        "package net.minecraft.util; public final class StringUtil { public static String filterText(String s) { throw new AssertionError(); } public static String trimChatMessage(String s) { throw new AssertionError(); } }",
    ),
    (
        "net/neoforged/neoforge/registries/DeferredRegister.java",
        "package net.neoforged.neoforge.registries; public class DeferredRegister<T> { public static <T> DeferredRegister<T> create(net.minecraft.resources.ResourceKey<?> registry, String namespace) { throw new AssertionError(); } public <I extends T> DeferredHolder<T, I> register(String name, java.util.function.Supplier<? extends I> value) { throw new AssertionError(); } }",
    ),
    (
        "net/neoforged/neoforge/registries/DeferredHolder.java",
        "package net.neoforged.neoforge.registries; public class DeferredHolder<R, T extends R> implements net.minecraft.core.Holder<R>, java.util.function.Supplier<T> { public R value() { throw new AssertionError(); } public T get() { throw new AssertionError(); } public boolean isBound() { throw new AssertionError(); } }",
    ),
    (
        "net/neoforged/bus/api/IEventBus.java",
        "package net.neoforged.bus.api; public interface IEventBus {}",
    ),
    (
        "net/neoforged/fml/javafmlmod/FMLJavaModLoadingContext.java",
        "package net.neoforged.fml.javafmlmod; public final class FMLJavaModLoadingContext { public static net.neoforged.bus.api.IEventBus getModEventBus() { throw new AssertionError(); } }",
    ),
    (
        // Another jar's helper, which this jar does not ship: the call is opaque
        // to the host.
        "compat/Escape.java",
        "package compat; public final class Escape { public static void install(net.neoforged.neoforge.registries.DeferredRegister<?> register, net.neoforged.bus.api.IEventBus bus) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/world/item/Item.java",
        "package net.minecraft.world.item; import net.minecraft.resources.ResourceKey; public class Item { public Item(Properties properties) {} public static class Properties { public Properties setId(ResourceKey<Item> key) { throw new AssertionError(); } } }",
    ),
];

fn fixture(name: &str) -> Fixture {
    let mut sources = STUBS.to_vec();
    sources.push(("demo/Probe.java", PROBE));
    Fixture::build(name, &sources)
}

/// Java's captured answer for a probe row.
fn oracle(row: &str) -> &'static str {
    let prefix = format!("{row}=");
    ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .unwrap_or_else(|| panic!("no oracle row {row}"))
}

/// Java's captured answer for a row of the NeoForge server oracle.
fn server_oracle(row: &str) -> &'static str {
    let prefix = format!("{row}=");
    SERVER_ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .unwrap_or_else(|| panic!("no server oracle row {row}"))
}

/// The counted `containsKey` calls the host holds.
fn counted_contains(host: &StdHost) -> usize {
    host.unknown_host_calls()
        .iter()
        .find(|(name, _)| {
            name == "net/minecraft/core/DefaultedRegistry#containsKey(Lnet/minecraft/resources/Identifier;)Z"
        })
        .map_or(0, |(_, count)| *count)
}

/// A membership read the host cannot answer is counted, never answered
/// `false` (the JVM's answer is `true` for every row this is used on).
fn assert_counted_contains(fixture: &Fixture, host: &mut StdHost, method: &str) {
    let before = counted_contains(host);
    let total = host.unknown_host_call_count();
    let answer = fixture.jar.invoke_method_with_args(
        "demo/Probe",
        method,
        "()Ljava/lang/String;",
        None,
        &[],
        host,
    );
    match &answer {
        // The counted boolean's neutral placeholder, or a refused observation
        // of an opaque intermediate.
        Ok(Value::Ref(Some(_))) | Err(NativeError::UnknownValueUsed { .. }) => {}
        other => panic!("{method}: unexpected {other:?}"),
    }
    assert!(
        host.unknown_host_call_count() > total,
        "{method}: nothing counted ({:?})",
        host.unknown_host_calls()
    );
    assert!(
        counted_contains(host) > before,
        "{method}: `containsKey` not counted ({:?})",
        host.unknown_host_calls()
    );
}

/// A register the mod creates and fills but never hands to its mod bus never
/// joins the registry: Java answers `false`, and the host knows that without
/// guessing, so the row is exact and uncounted.
#[test]
fn a_register_never_given_to_a_bus_answers_java_absence() {
    let fixture = fixture("registry-membership-compat");
    let mut host = fixture.jar.seed_host(StdHost::new());
    fixture
        .jar
        .invoke_method(
            "demo/Probe",
            "makeCompat",
            "()Ljava/lang/String;",
            None,
            &mut host,
        )
        .expect("makeCompat");
    let _ = fixture.jar.run_loading_stage(
        LoadingStage::CommonSetup,
        &mut host,
        &ExecutionBudget::UNBOUNDED,
    );
    let before = host.unknown_host_call_count();
    assert_eq!(oracle("queryCompat"), "false");
    assert_eq!(
        fixture.text_on(&mut host, "queryCompat"),
        oracle("queryCompat")
    );
    assert_eq!(
        host.unknown_host_call_count(),
        before,
        "{:?}",
        host.unknown_host_calls()
    );
    // A vanilla row stays exact after it, too.
    assert_eq!(fixture.text_on(&mut host, "stone"), oracle("stone"));
    assert_eq!(host.unknown_host_call_count(), before);
}

/// Registrations the host counted do not make its membership answers exact:
/// `writable` registers through `WritableRegistry.register`, `filtered` and
/// `trimmed` through an id that went through a game call. Java sees the
/// entries (`true`); the host counts `containsKey`.
#[test]
fn counted_registrations_do_not_make_membership_exact() {
    let fixture = fixture("registry-membership-counted");
    for (method, java_answer) in [
        ("writable", "true"),
        ("filtered", "true"),
        ("trimmed", "true"),
    ] {
        assert_eq!(oracle(method), java_answer);
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_counted_contains(&fixture, &mut host, method);
    }
}

/// One `StdHost` per jar: the jar that registered answers exactly, another
/// jar's host never saw the entry and counts (`othermod:x`, an item, and
/// `othermod:wisp`, an entity type).
#[test]
fn another_jars_registration_is_invisible_and_counted() {
    let fixture = fixture("registry-membership-other-jar");
    let mut jar_b = fixture.jar.seed_host(StdHost::new());
    let mut jar_a = fixture.jar.seed_host(StdHost::new());
    for method in ["registerX", "registerEntity"] {
        fixture
            .jar
            .invoke_method(
                "demo/Probe",
                method,
                "()Ljava/lang/String;",
                None,
                &mut jar_b,
            )
            .unwrap_or_else(|error| panic!("{method}: {error}"));
    }
    assert_eq!(oracle("queryItemX"), "true");
    assert_eq!(oracle("queryEntity"), "true");
    assert_eq!(fixture.text_on(&mut jar_b, "queryItemX"), "true");
    assert_eq!(fixture.text_on(&mut jar_b, "queryEntity"), "true");
    assert!(
        jar_b.unknown_host_calls().is_empty(),
        "{:?}",
        jar_b.unknown_host_calls()
    );
    assert_counted_contains(&fixture, &mut jar_a, "queryItemX");
    assert_counted_contains(&fixture, &mut jar_a, "queryEntity");
}

/// A register handed to an omitted helper (another jar's body, which the host
/// never runs) may have been passed to `register(IEventBus)` there, so the
/// host cannot answer `Unregistered` for its ids: membership counts. Java
/// (`oracle/server/`, a NeoForge 26.3.0.101 server) answers `false` in the mod
/// constructor and `true` after the registry step.
#[test]
fn an_escaped_register_is_counted() {
    let fixture = fixture("registry-membership-escape");
    let mut host = fixture.jar.seed_host(StdHost::new());
    fixture
        .jar
        .invoke_method(
            "demo/Probe",
            "escapeCompat",
            "()Ljava/lang/String;",
            None,
            &mut host,
        )
        .expect("escapeCompat");
    // Before the registry step Java answers `false`; the escaped register is
    // counted even there, because the helper may have joined it to a bus.
    assert_eq!(server_oracle("construct"), "false");
    assert_counted_contains(&fixture, &mut host, "queryEscape");
    let _ = fixture.jar.run_loading_stage(
        LoadingStage::CommonSetup,
        &mut host,
        &ExecutionBudget::UNBOUNDED,
    );
    // After the registry step Java answers `true`; the host counts it.
    assert_eq!(server_oracle("server"), "true");
    assert_counted_contains(&fixture, &mut host, "queryEscape");
    // A vanilla id stays exact.
    let before = host.unknown_host_call_count();
    assert_eq!(fixture.text_on(&mut host, "stone"), server_oracle("stone"));
    assert_eq!(host.unknown_host_call_count(), before);
}

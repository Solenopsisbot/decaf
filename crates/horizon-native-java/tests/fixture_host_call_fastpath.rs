//! Release microbenchmark: run the ignored test with --release --ignored --nocapture.
//! Each timed loop executes in jar bytecode on a seeded host in this process.
//!
//! `GuardProbe` puts each cached route (`host_call_site.rs`) next to a check the
//! ordinary dispatch makes, so a route that skipped one shows here: iteration
//! guards (#693), views, sub-lists and jar overrides (oracle captured by running
//! `demo.GuardProbe.main` on Temurin 25.0.5+8), counted-call taint and #696's
//! counted registry ids, and #705's counted placeholders at every routed site.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{
    Host, HostKind, HostRef, MethodRef, NativeError, StdHost, Value, posted_event,
};
use javac_fixture::Fixture;
use std::time::Instant;

const PROBE: &str = include_str!("fixtures/host_call_fastpath/Probe.java");
const SOURCES: &[(&str, &str)] = &[
    ("demo/Probe.java", PROBE),
    (
        "demo/GuardProbe.java",
        include_str!("fixtures/host_call_fastpath/GuardProbe.java"),
    ),
    (
        "unknown/Source.java",
        include_str!("fixtures/host_call_fastpath/Source.java"),
    ),
    (
        "net/minecraft/core/BlockPos.java",
        "package net.minecraft.core; public abstract class BlockPos { public abstract int getX(); }",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core; public interface Registry { boolean containsKey(net.minecraft.resources.Identifier key); }",
    ),
    (
        "net/minecraft/resources/Identifier.java",
        "package net.minecraft.resources; public final class Identifier {}",
    ),
    (
        "net/minecraft/network/chat/Component.java",
        "package net.minecraft.network.chat; public interface Component { static MutableComponent literal(String text) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/network/chat/MutableComponent.java",
        "package net.minecraft.network.chat; public final class MutableComponent implements Component {}",
    ),
    (
        "net/minecraftforge/eventbus/api/IEventBus.java",
        "package net.minecraftforge.eventbus.api; public interface IEventBus { boolean post(Event event); }",
    ),
    (
        "net/minecraftforge/eventbus/api/Event.java",
        "package net.minecraftforge.eventbus.api; public class Event {}",
    ),
];

fn handle(kind: HostKind, key: &str) -> Value {
    Value::Host(HostRef::new(kind, key))
}

fn block_pos() -> Value {
    handle(HostKind::GameValue, "block-pos/7,2,3")
}

#[test]
fn modeled_calls_match_results_and_record_counts() {
    let fixture = Fixture::build("host-call-fastpath", SOURCES);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(
        fixture.text_on(&mut host, "run"),
        include_str!("fixtures/host_call_fastpath/java25.txt").trim_end()
    );
    assert_eq!(host.unknown_host_call_count(), 0);
    for seed in [StdHost::new, StdHost::with_counted_history] {
        run_cases(&fixture, seed, &[4], false);
    }
}

const GUARD: &str = "demo/GuardProbe";
const REGISTRY: &str = "Lnet/minecraft/core/Registry;";
const IDENTIFIER: &str = "Lnet/minecraft/resources/Identifier;";

/// Iteration guards, views, sub-lists and a jar override around the routed
/// `List.size()`: every answer is Java's and nothing is counted.
#[test]
fn routed_size_keeps_guards_views_and_overrides() {
    let fixture = Fixture::build("host-call-fastpath-guards", SOURCES);
    for seed in [StdHost::new, StdHost::with_counted_history] {
        let mut host = fixture.jar.seed_host(seed());
        let answer = fixture
            .jar
            .invoke_method(GUARD, "run", "()Ljava/lang/String;", None, &mut host)
            .unwrap();
        assert_eq!(
            answer,
            Value::Ref(Some(
                include_str!("fixtures/host_call_fastpath/guard_java25.txt")
                    .trim_end()
                    .into()
            ))
        );
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "{:?}",
            host.unknown_host_calls()
        );
    }
}

/// A list a counted call could have changed is uncertain: the `size()` that
/// reads it afterwards is counted too, never answered from the stale row.
#[test]
fn routed_size_counts_a_tainted_list() {
    let fixture = Fixture::build("host-call-fastpath-taint", SOURCES);
    for seed in [StdHost::new, StdHost::with_counted_history] {
        let mut host = fixture.jar.seed_host(seed());
        let answer = fixture
            .jar
            .invoke_method(GUARD, "taintedSize", "()I", None, &mut host)
            .unwrap();
        // `Value::Int(0)` is the counted call's placeholder default, not Java's 2.
        assert_eq!(answer, Value::Int(0));
        let calls = host.unknown_host_calls();
        assert_eq!(host.unknown_host_call_count(), 3, "{calls:?}");
        for counted in [
            "unknown/Source#object()Ljava/lang/Object;",
            "java/util/List#add(Ljava/lang/Object;)Z",
            "java/util/List#size()I",
        ] {
            assert!(
                calls.iter().any(|(key, n)| key == counted && *n == 1),
                "{counted} not counted once: {calls:?}"
            );
        }
    }
}

/// #696: a registry whose captured table is not complete counts an id it does
/// not hold on every call through the routed `Registry.containsKey`, never
/// answered `false`. `minecraft:block`'s captured `Blocks` list holds 878 of
/// the registry's 1,286 entries.
#[test]
fn routed_registry_counts_ids_of_incomplete_registries() {
    let fixture = Fixture::build("host-call-fastpath-registry", SOURCES);
    for id in ["minecraft:not_a_block", "othermod:ore"] {
        let registry = "2minecraft:block";
        for seed in [StdHost::new, StdHost::with_counted_history] {
            let mut host = fixture.jar.seed_host(seed());
            let answer = fixture
                .jar
                .invoke_method_with_args(
                    GUARD,
                    "unknownRegistryIds",
                    &format!("(I{REGISTRY}{IDENTIFIER})I"),
                    None,
                    &[
                        Value::Int(5),
                        handle(HostKind::Registry, registry),
                        handle(HostKind::Identifier, id),
                    ],
                    &mut host,
                )
                .unwrap();
            assert_eq!(answer, Value::Int(0), "{registry} {id}");
            assert_eq!(
                host.unknown_host_calls(),
                [(
                    "net/minecraft/core/Registry#containsKey(Lnet/minecraft/resources/Identifier;)Z"
                        .to_owned(),
                    5
                )],
                "{registry} {id}"
            );
        }
    }
}

/// #721: `minecraft:item` and `minecraft:entity_type` hold their complete
/// captured 26.3 key sets, so the routed `Registry.containsKey` answers an id
/// in neither the table nor the run's registrations exactly, and counts
/// nothing.
#[test]
fn routed_registry_answers_absent_ids_of_complete_registries() {
    let fixture = Fixture::build("host-call-fastpath-registry-absent", SOURCES);
    for (registry, id) in [
        ("2minecraft:entity_type", "minecraft:not_a_mob"),
        ("2minecraft:entity_type", "othermod:wisp"),
        ("2minecraft:item", "othermod:gem"),
    ] {
        for seed in [StdHost::new, StdHost::with_counted_history] {
            let mut host = fixture.jar.seed_host(seed());
            let answer = fixture
                .jar
                .invoke_method_with_args(
                    GUARD,
                    "unknownRegistryIds",
                    &format!("(I{REGISTRY}{IDENTIFIER})I"),
                    None,
                    &[
                        Value::Int(5),
                        handle(HostKind::Registry, registry),
                        handle(HostKind::Identifier, id),
                    ],
                    &mut host,
                )
                .unwrap();
            assert_eq!(answer, Value::Int(0), "{registry} {id}");
            assert!(
                host.unknown_host_calls().is_empty(),
                "{registry} {id}: {:?}",
                host.unknown_host_calls()
            );
        }
    }
}

/// #718: a cached route that is itself counted still taints what an opaque call
/// reaches. The routed `Registry.containsKey` of an id outside the vanilla tables
/// counts, so a host list held in a jar static is uncertain afterwards and its
/// routed `size()` counts. With a vanilla id the same route answers, counts
/// nothing and taints nothing.
#[test]
fn counted_routed_call_taints_what_it_reaches() {
    let fixture = Fixture::build("host-call-fastpath-reach", SOURCES);
    let descriptor = format!("({REGISTRY}{IDENTIFIER})Ljava/lang/String;");
    let contains = "net/minecraft/core/Registry#containsKey(Lnet/minecraft/resources/Identifier;)Z";
    for seed in [StdHost::new, StdHost::with_counted_history] {
        // Answered: Java's own `2,true,2`, nothing counted.
        let mut host = fixture.jar.seed_host(seed());
        let answer = fixture
            .jar
            .invoke_method_with_args(
                GUARD,
                "sizeAfterRoutedRegistry",
                &descriptor,
                None,
                &[
                    handle(HostKind::Registry, "2minecraft:entity_type"),
                    handle(HostKind::Identifier, "minecraft:pig"),
                ],
                &mut host,
            )
            .unwrap();
        assert_eq!(answer, Value::Ref(Some("2,true,2".into())));
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "{:?}",
            host.unknown_host_calls()
        );

        // Counted: the size before is exact, the one after is counted
        // (`0` is its placeholder default, not an answer). The block registry's
        // contents are not complete, so its absent ids count (#721).
        let mut host = fixture.jar.seed_host(seed());
        let answer = fixture
            .jar
            .invoke_method_with_args(
                GUARD,
                "sizeAfterRoutedRegistry",
                &descriptor,
                None,
                &[
                    handle(HostKind::Registry, "2minecraft:block"),
                    handle(HostKind::Identifier, "othermod:ore"),
                ],
                &mut host,
            )
            .unwrap();
        assert_eq!(answer, Value::Ref(Some("2,false,0".into())));
        let mut calls = host.unknown_host_calls();
        calls.sort();
        assert_eq!(
            calls,
            [
                ("java/util/List#size()I".to_owned(), 1),
                (contains.to_owned(), 1)
            ]
        );
    }
}

/// #705: a counted placeholder reaching any routed call site is refused (or,
/// as an argument of a call whose answer is itself a placeholder, counted and
/// refused at its first observation), never answered by a route.
#[test]
fn routed_sites_refuse_counted_placeholders() {
    let fixture = Fixture::build("host-call-fastpath-placeholders", SOURCES);
    let bus = Value::Ref(Some("net/minecraftforge/eventbus/api/IEventBus".into()));
    let rows: [(&str, String, Vec<Value>, (&str, &str), usize); 7] = [
        (
            "placeholderList",
            "()Ljava/lang/String;".into(),
            vec![],
            ("unknown/Source", "list"),
            1,
        ),
        (
            "placeholderRegistry",
            format!("({IDENTIFIER})Ljava/lang/String;"),
            vec![handle(HostKind::Identifier, "minecraft:pig")],
            ("unknown/Source", "registry"),
            1,
        ),
        (
            "placeholderKey",
            format!("({REGISTRY})Ljava/lang/String;"),
            vec![handle(HostKind::Registry, "2minecraft:entity_type")],
            ("unknown/Source", "key"),
            1,
        ),
        (
            "placeholderPos",
            "()Ljava/lang/String;".into(),
            vec![],
            ("unknown/Source", "pos"),
            1,
        ),
        (
            "placeholderBus",
            "(Lnet/minecraftforge/eventbus/api/Event;)Ljava/lang/String;".into(),
            vec![posted_event("guard", false)],
            ("unknown/Source", "bus"),
            1,
        ),
        (
            "placeholderEvent",
            "(Lnet/minecraftforge/eventbus/api/IEventBus;)Ljava/lang/String;".into(),
            vec![bus.clone()],
            ("unknown/Source", "event"),
            1,
        ),
        (
            "placeholderText",
            "()Ljava/lang/String;".into(),
            vec![],
            ("net/minecraft/network/chat/Component", "literal"),
            2,
        ),
    ];
    for (method, descriptor, args, (owner, name), counted) in rows {
        for seed in [StdHost::new, StdHost::with_counted_history] {
            let mut host = fixture.jar.seed_host(seed());
            let posts = host.posted_event_count();
            let error = fixture
                .jar
                .invoke_method_with_args(GUARD, method, &descriptor, None, &args, &mut host)
                .expect_err(method);
            match error {
                NativeError::UnknownValueUsed { call } => {
                    assert_eq!(
                        (call.owner.as_str(), call.name.as_str()),
                        (owner, name),
                        "{method}"
                    );
                }
                other => panic!("{method}: expected UnknownValueUsed, got {other:?}"),
            }
            assert_eq!(
                host.unknown_host_call_count(),
                counted,
                "{method}: {:?}",
                host.unknown_host_calls()
            );
            // Nothing reached the event log: the bus never saw a post.
            assert_eq!(host.posted_event_count(), posts, "{method}");
        }
    }
}

#[cfg(target_os = "linux")]
#[path = "support/host_call_rss.rs"]
mod rss;

#[cfg(target_os = "linux")]
#[test]
fn million_distinct_calls_have_bounded_resident_growth() {
    use rss::rss_kib;
    if std::env::var_os("DECAF_HOST_RSS_CHILD").is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "million_distinct_calls_have_bounded_resident_growth",
                "--nocapture",
            ])
            .env("DECAF_HOST_RSS_CHILD", "1")
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    let method = MethodRef {
        owner: "net/minecraft/core/BlockPos".into(),
        name: "getX".into(),
        descriptor: "()I".into(),
    };
    // Game and census hosts must also stay bounded when no two invocations
    // have the same operand. Both method counts and each answer stay exact.
    let mut host = StdHost::with_counted_history();
    let y = MethodRef {
        name: "getY".into(),
        ..method.clone()
    };
    let start = rss_kib();
    for x in 0..1_000_000 {
        let pos = Value::Host(HostRef::new(
            HostKind::GameValue,
            format!("block-pos/{x},2,3"),
        ));
        let (call, expected) = if x % 2 == 0 { (&method, x) } else { (&y, 2) };
        assert_eq!(
            host.invoke_instance(call, &pos, &[]).unwrap(),
            Value::Int(expected)
        );
    }
    let growth = rss_kib().saturating_sub(start);
    eprintln!("1M alternating calls with distinct positions grew RSS by {growth} KiB");
    assert!(growth < 8192, "counting host grew by {growth} KiB");
    assert_eq!(host.recorded_call_count(), 1_000_000);
    assert!(host.invocations().is_empty());
    assert_eq!(host.unknown_host_call_count(), 0);
}

#[test]
#[ignore = "release host-call benchmark"]
fn measure_jar_host_calls() {
    let fixture = Fixture::build("bench-host-calls", SOURCES);
    run_cases(&fixture, StdHost::new, &[128, 1_000_000], true);
}

fn run_cases(fixture: &Fixture, seed: fn() -> StdHost, batches: &[i32], measure: bool) {
    let cases = [
        (
            "registry",
            "(ILnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;)I",
            vec![
                handle(HostKind::Registry, "2minecraft:entity_type"),
                handle(HostKind::Identifier, "minecraft:pig"),
            ],
            1,
        ),
        (
            "blockPos",
            "(ILnet/minecraft/core/BlockPos;)I",
            vec![block_pos()],
            7,
        ),
        (
            "event",
            "(ILnet/minecraftforge/eventbus/api/IEventBus;Lnet/minecraftforge/eventbus/api/Event;)I",
            vec![
                Value::Ref(Some("net/minecraftforge/eventbus/api/IEventBus".into())),
                posted_event("bench", true),
            ],
            1,
        ),
        ("component", "(I)I", vec![], 1),
        ("collection", "(I)I", vec![], 1),
    ];
    for (name, descriptor, operands, expected) in cases {
        let mut host = fixture.jar.seed_host(seed());
        let mut args = vec![Value::Int(0)];
        args.extend(operands);
        for &n in batches {
            let calls = host.recorded_call_count();
            let posts = host.posted_event_count();
            args[0] = Value::Int(n);
            let start = Instant::now();
            let answer = fixture
                .jar
                .invoke_method_with_args("demo/Probe", name, descriptor, None, &args, &mut host)
                .unwrap();
            let elapsed = start.elapsed();
            assert_eq!(
                answer,
                Value::Int(n * expected),
                "{name}: {:?}",
                host.unknown_host_calls()
            );
            assert_eq!(
                host.unknown_host_call_count(),
                0,
                "{name}: {:?}",
                host.unknown_host_calls()
            );
            let expected_calls = match name {
                "collection" => n + 1, // singletonList factory and n size calls
                "component" => 0,      // literal is an interpreter model
                _ => n,
            };
            assert_eq!(
                host.recorded_call_count() - calls,
                expected_calls as usize,
                "{name}"
            );
            assert_eq!(
                host.posted_event_count() - posts,
                if name == "event" { n as usize } else { 0 }
            );
            if measure && Some(&n) == batches.last() {
                eprintln!(
                    "BENCH {name} {:.1} ns/call",
                    elapsed.as_nanos() as f64 / n as f64
                );
            }
        }
    }
}

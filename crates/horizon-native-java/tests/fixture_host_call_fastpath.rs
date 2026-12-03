//! Release microbenchmark: run the ignored test with --release --ignored --nocapture.
//! Each timed loop executes in jar bytecode on a seeded host in this process.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{Host, HostKind, HostRef, MethodRef, StdHost, Value, posted_event};
use javac_fixture::Fixture;
use std::time::Instant;

const PROBE: &str = include_str!("fixtures/host_call_fastpath/Probe.java");
const SOURCES: &[(&str, &str)] = &[
    ("demo/Probe.java", PROBE),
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

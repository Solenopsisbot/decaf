//! Standalone regression that also builds against the original StdHost API.
#![cfg(target_os = "linux")]

#[path = "support/host_call_rss.rs"]
mod rss;
use horizon_native_java::{Host, HostKind, HostRef, MethodRef, StdHost, Value};
use rss::rss_kib;

#[test]
fn million_answered_calls_have_bounded_resident_growth() {
    let mut host = StdHost::new();
    let receiver = Value::Host(HostRef::new(HostKind::GameValue, "block-pos/7,2,3"));
    let method = MethodRef {
        owner: "net/minecraft/core/BlockPos".into(),
        name: "getX".into(),
        descriptor: "()I".into(),
    };
    let mut batch = |n| {
        for _ in 0..n {
            assert_eq!(
                host.invoke_instance(&method, &receiver, &[]).unwrap(),
                Value::Int(7)
            );
        }
    };
    batch(4096);
    let start = rss_kib();
    batch(1_000_000);
    let growth = rss_kib().saturating_sub(start);
    eprintln!("1M repeated BlockPos.getX host calls grew RSS by {growth} KiB");
    assert!(
        growth < 8192,
        "answered host-call history grew by {growth} KiB"
    );
    assert_eq!(host.unknown_host_call_count(), 0);
}

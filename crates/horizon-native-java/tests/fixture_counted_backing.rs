//! Counted mutations must invalidate their backing rows, including across calls.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};
use javac_fixture::Fixture;

// Count only observations: a counted preparation/factory must not mask an exact read.
fn reads(host: &StdHost) -> usize {
    host.unknown_host_calls()
        .iter()
        .filter(|(key, _)| {
            let name = key
                .split_once('#')
                .map(|(_, method)| method.split('(').next().unwrap());
            matches!(
                name,
                Some(
                    "get"
                        | "getValue"
                        | "contains"
                        | "containsValue"
                        | "indexOf"
                        | "size"
                        | "hashCode"
                )
            )
        })
        .map(|(_, count)| count)
        .sum()
}

#[test]
fn counted_writes_invalidate_warmed_backing_rows() {
    let fixture = Fixture::build(
        "counted-backing",
        &[
            (
                "demo/CacheProbe.java",
                include_str!("fixtures/counted_backing/CacheProbe.java"),
            ),
            (
                "unknown/Source.java",
                include_str!("fixtures/counted_backing/Source.java"),
            ),
        ],
    );
    let mut failures = Vec::new();
    for line in include_str!("fixtures/counted_backing/java25.txt").lines() {
        let (name, java) = line.split_once('=').unwrap();
        let expected_reads = if matches!(
            name,
            "subListAdd_G" | "syncWriteThrough_G" | "syncWriteThroughNoWarm_G" | "asListTwoViews_G"
        ) {
            2
        } else {
            1
        };
        let mut host = fixture.jar.seed_host(StdHost::new());
        let prepared = fixture.jar.invoke_method(
            "demo/CacheProbe",
            &format!("{name}_p"),
            "()Ljava/lang/String;",
            None,
            &mut host,
        );
        let before = reads(&host);
        assert!(
            host.unknown_host_call_count() > 0,
            "{name}: the preparation must cross a counted boundary"
        );
        let observed = fixture.jar.invoke_method(
            "demo/CacheProbe",
            &format!("{name}_o"),
            "()Ljava/lang/String;",
            None,
            &mut host,
        );
        let added = reads(&host) - before;
        let mut single_host = fixture.jar.seed_host(StdHost::new());
        let single = fixture.jar.invoke_method(
            "demo/CacheProbe",
            &format!("{name}_s"),
            "()Ljava/lang/String;",
            None,
            &mut single_host,
        );
        let single_added = reads(&single_host).saturating_sub(before);
        eprintln!(
            "{name}: Java={java}, prepare={prepared:?}, split={observed:?}, later_read_counts={added}, single={single:?}, single_later_read_counts={single_added}, calls={:?}",
            host.unknown_host_calls()
        );
        if !matches!(&prepared, Ok(Value::Ref(Some(text))) if text == "prepared")
            || observed.is_err()
            || if name == "immutableEntry_G" {
                added != 0
                    || !matches!(&observed, Ok(Value::Ref(Some(text))) if text == java.split_once(',').unwrap().1)
            } else {
                added < expected_reads
            }
            || single.is_err()
            || if name == "immutableEntry_G" {
                single_added != 0
                    || !matches!(&single, Ok(Value::Ref(Some(text))) if text == java.split_once(',').unwrap().1)
            } else {
                single_added < expected_reads
            }
        {
            failures.push(name);
        }
    }
    assert!(
        failures.is_empty(),
        "uncounted or fabricated results: {failures:?}"
    );
}

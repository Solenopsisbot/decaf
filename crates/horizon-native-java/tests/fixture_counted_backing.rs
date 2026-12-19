//! Counted mutations must invalidate their backing rows, including across calls.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{NativeError, StdHost, Value};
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
        assert_eq!(
            prepared.unwrap(),
            Value::Ref(Some("prepared".into())),
            "{name}"
        );
        let refusal = match name {
            "countedTouchNested_G" | "localTouchNested_G" => {
                Some(("java/lang/Object", "hashCode", "()I", 1))
            }
            "subListAdd_G"
            | "syncWriteThrough_G"
            | "syncWriteThroughNoWarm_G"
            | "asListTwoViews_G" => Some((
                "java/lang/String",
                "valueOf",
                "(Ljava/lang/Object;)Ljava/lang/String;",
                2,
            )),
            "asListFreshView_G" => Some((
                "java/util/Arrays",
                "asList",
                "([Ljava/lang/Object;)Ljava/util/List;",
                0,
            )),
            "descendingSet_G" => Some((
                "java/util/NavigableSet",
                "descendingSet",
                "()Ljava/util/NavigableSet;",
                0,
            )),
            _ => None,
        };
        if let Some((owner, member, descriptor, read_count)) = refusal {
            for (result, count, observed_host) in [
                (&observed, added, &host),
                (&single, single_added, &single_host),
            ] {
                assert!(
                    matches!(result, Err(NativeError::UnknownValueUsed { call })
                    if call.owner == owner && call.name == member && call.descriptor == descriptor),
                    "{name}: expected precise refusal: {result:?}"
                );
                assert_eq!(count, read_count, "{name}: reads before refusal");
                let origin = format!("{owner}#{member}{descriptor}");
                assert_eq!(
                    observed_host
                        .unknown_host_calls()
                        .iter()
                        .filter(|(call, _)| call == &origin)
                        .map(|(_, n)| n)
                        .sum::<usize>(),
                    if name == "asListTwoViews_G" { 2 } else { 1 },
                    "{name}"
                );
            }
        } else {
            for (result, count) in [(&observed, added), (&single, single_added)] {
                if name == "immutableEntry_G" {
                    if count != 0
                        || !matches!(result, Ok(Value::Ref(Some(text))) if text == java.split_once(',').unwrap().1)
                    {
                        failures.push(name);
                    }
                } else if result.is_err() || count != expected_reads {
                    failures.push(name);
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "uncounted or fabricated results: {failures:?}"
    );
}

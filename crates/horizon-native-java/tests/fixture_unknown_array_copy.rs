#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{NativeError, StdHost, Value};
#[test]
fn unknown_array_copies_never_leave_exact_stale_destinations() {
    let f = javac_fixture::Fixture::build(
        "unknown-array-copy",
        &[
            (
                "demo/Probe.java",
                include_str!("fixtures/unknown_array_copy/Probe.java"),
            ),
            (
                "unknown/Source.java",
                include_str!("fixtures/unknown_array_copy/Source.java"),
            ),
        ],
    );
    let mut failures = Vec::new();
    for row in include_str!("fixtures/unknown_array_copy/java25.txt").lines() {
        let (prepare, expected) = row.split_once('=').unwrap();
        assert_eq!(expected, "prepared,x,false");
        for observation in ["read", "readPredicate"] {
            let mut h = f.jar.seed_host(StdHost::new());
            let result =
                f.jar
                    .invoke_method("demo/Probe", prepare, "()Ljava/lang/String;", None, &mut h);
            if matches!(result, Err(NativeError::UnknownValueUsed { .. })) {
                continue;
            }
            assert_eq!(
                result.unwrap(),
                Value::Ref(Some("prepared".into())),
                "{prepare}"
            );
            let before = h.unknown_host_call_count();
            let result = f.jar.invoke_method(
                "demo/Probe",
                observation,
                "()Ljava/lang/String;",
                None,
                &mut h,
            );
            if !matches!(result, Err(NativeError::UnknownValueUsed { .. }))
                && h.unknown_host_call_count() == before
            {
                failures.push(format!(
                    "{prepare}/{observation}: {result:?}; new unknown calls=0"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn clean_cached_views_and_nested_holders_notice_later_placeholder_stores() {
    let f = javac_fixture::Fixture::build(
        "unknown-array-alias",
        &[
            (
                "demo/Probe.java",
                include_str!("fixtures/unknown_array_copy/Probe.java"),
            ),
            (
                "unknown/Source.java",
                include_str!("fixtures/unknown_array_copy/Source.java"),
            ),
        ],
    );
    assert_eq!(
        include_str!("fixtures/unknown_array_copy/java25-cache.txt").trim_end(),
        "prepared,false,true,mutated,false,false"
    );
    for observation in ["cleanLookup", "nestedLookup"] {
        let mut h = f.jar.seed_host(StdHost::new());
        for (method, expected) in [
            ("prepareClean", "prepared"),
            ("cleanLookup", "false"),
            ("nestedLookup", "true"),
            ("mutate", "mutated"),
        ] {
            let result = f
                .jar
                .invoke_method("demo/Probe", method, "()Ljava/lang/String;", None, &mut h)
                .unwrap();
            assert_eq!(result, Value::Ref(Some(expected.into())), "{method}");
        }
        let before = h.unknown_host_call_count();
        let result = f.jar.invoke_method(
            "demo/Probe",
            observation,
            "()Ljava/lang/String;",
            None,
            &mut h,
        );
        assert!(
            matches!(result, Err(NativeError::UnknownValueUsed { .. }))
                || h.unknown_host_call_count() > before,
            "{observation}: {result:?}"
        );
    }
}

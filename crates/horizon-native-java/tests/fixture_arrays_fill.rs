#[path = "support/javac_fixture.rs"]
mod javac_fixture;
const ORACLE: &str = include_str!("fixtures/arrays-fill/java25.txt");
const PROBE: &str = include_str!("fixtures/arrays-fill/demo/Probe.java");
#[test]
fn arrays_fill_matches_java25() {
    let fixture = javac_fixture::Fixture::build("arrays-fill", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    let answer = fixture.jar.invoke_method(
        "demo/Probe",
        "rows",
        "()Ljava/lang/String;",
        None,
        &mut host,
    );
    let text = match answer {
        Ok(horizon_native_java::Value::Ref(Some(text))) => text,
        other => format!("{other:?}"),
    };
    assert_eq!(
        ORACLE.lines().count(),
        15,
        "oracle must capture the current 15-row probe"
    );
    assert_eq!(text, ORACLE);
    assert_eq!(
        include_str!("fixtures/arrays-fill/java25-counted.txt"),
        "object-nonstr=true\nchar-surrogate=true\n"
    );
    assert_eq!(host.unknown_host_call_count(), 0);
    // Observe each opaque result separately so an unknown row cannot stand
    // in for the known rows' combined StringBuilder result.
    for (method, call) in [
        (
            "countedObject",
            "java/util/Arrays#toString([Ljava/lang/Object;)Ljava/lang/String;",
        ),
        (
            "countedChar",
            "java/util/Arrays#toString([C)Ljava/lang/String;",
        ),
    ] {
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        let result = fixture
            .jar
            .invoke_method(
                "demo/Probe",
                method,
                "()Ljava/lang/String;",
                None,
                &mut host,
            )
            .unwrap();
        assert!(matches!(result, horizon_native_java::Value::Host(handle)
            if handle.kind() == horizon_native_java::HostKind::UnknownValue));
        assert_eq!(host.unknown_host_calls(), vec![(call.into(), 1)]);
    }
}

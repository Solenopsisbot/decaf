#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;

#[test]
fn live_cursors_and_static_factories_match_java_25() {
    let fixture = javac_fixture::Fixture::build(
        "call-fastpaths",
        &[(
            "demo/Probe.java",
            include_str!("fixtures/call_fastpaths/demo/Probe.java"),
        )],
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
    let mut expected = include_str!("fixtures/call_fastpaths/java25.txt").lines();
    for method in ["cursors", "factories"] {
        assert_eq!(
            fixture.text_on(&mut host, method),
            expected.next().unwrap(),
            "{method}"
        );
    }
    assert_eq!(expected.next(), None);
    assert_eq!(host.unknown_host_call_count(), 0);
}

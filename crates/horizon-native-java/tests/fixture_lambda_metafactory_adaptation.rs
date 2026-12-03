//! LambdaMetafactory adapts erased functional-interface arguments and results
//! for constructor, array, static, and virtual method references.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};

const PROBE: &str = include_str!("fixtures/lambda_metafactory_adaptation/demo/Probe.java");
const INT_CTOR: &str = include_str!("fixtures/lambda_metafactory_adaptation/demo/IntCtor.java");
const ORACLE: &str = include_str!("fixtures/lambda_metafactory_adaptation/java25.txt");

#[test]
fn method_reference_adaptation_matches_java25() {
    let fixture = javac_fixture::Fixture::build(
        "lambda-metafactory-adaptation",
        &[("demo/Probe.java", PROBE), ("demo/IntCtor.java", INT_CTOR)],
    );
    for row in ORACLE.lines().filter(|row| !row.is_empty()) {
        let (method, expected) = row.split_once('=').expect("oracle row");
        let mut host = fixture.jar.seed_host(StdHost::new());
        let actual = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let actual = match actual {
            Ok(Value::Ref(Some(text))) => text,
            other => format!("{other:?}"),
        };
        assert_eq!(actual, expected, "{method}");
        assert!(
            host.unknown_host_calls().is_empty(),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
}

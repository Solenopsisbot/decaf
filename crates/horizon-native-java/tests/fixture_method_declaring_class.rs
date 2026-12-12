//! Java 25 oracle for `Method.getDeclaringClass()` over the `Method` values
//! the reflection lookups hand out (`getMethod`, `getDeclaredMethod`,
//! `getMethods`, `getDeclaredMethods`, a proxy's `InvocationHandler`).

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};

const PROBE: &str = include_str!("fixtures/method_declaring_class/demo/Probe.java");
const JAVA25: &str = include_str!("fixtures/method_declaring_class/java25.txt");
const DECLARING: &str = "java/lang/reflect/Method#getDeclaringClass()Ljava/lang/Class;";

fn fixture() -> javac_fixture::Fixture {
    javac_fixture::Fixture::build("method-declaring-class", &[("demo/Probe.java", PROBE)])
}

fn expected(name: &str) -> &str {
    JAVA25
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("missing oracle line {name}"))
}

#[test]
fn settled_lookups_report_the_class_they_found_the_method_in() {
    let fixture = fixture();
    for row in [
        "viaGetMethod",
        "covariant",
        "interfaceDefaults",
        "objectMethods",
        "declared",
        "declaredList",
        "publicList",
        "interfaceList",
        "sameMethodTwice",
        "proxyObjectMethods",
        "proxyDeclaringInterface",
        "objectWait",
        "jdkValueClasses",
        "jdkValueTypes",
        "jdkNoSuchMethod",
        "jdkDeclared",
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(fixture.text_on(&mut host, row), expected(row), "{row}");
        // The cast of a proxy to its interface is counted by the runtime
        // whatever the row asks of the `Method` it is handed.
        let counted: Vec<_> = host
            .unknown_host_calls()
            .into_iter()
            .filter(|(call, _)| !call.contains("#<checkcast>"))
            .collect();
        assert_eq!(
            counted,
            Vec::<(String, usize)>::new(),
            "{row} must be answered with no unknown host call"
        );
    }
}

#[test]
fn lookups_that_reach_unheld_classes_or_inherited_proxy_methods_stay_counted() {
    let fixture = fixture();
    for row in ["jdkClassMethod", "jdkSuperclassMethod", "proxyInherited"] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let result = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            row,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let counted = host
            .unknown_host_calls()
            .iter()
            .any(|(call, count)| call == DECLARING && *count > 0);
        assert!(
            counted,
            "{row} must count Method.getDeclaringClass (result {result:?}): {:?}",
            host.unknown_host_calls()
        );
        // A counted value is never mistaken for Java's: when the row finishes,
        // its text is not the oracle's.
        if let Ok(Value::Ref(Some(text))) = result {
            assert_ne!(text, expected(row), "{row} guessed the oracle's answer");
        }
    }
}

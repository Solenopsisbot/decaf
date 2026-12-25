//! Java 25 oracle for `Method.getDeclaringClass()` over the `Method` values
//! the reflection lookups hand out (`getMethod`, `getDeclaredMethod`,
//! `getMethods`, `getDeclaredMethods`, a proxy's `InvocationHandler`).

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};

const PROBE: &str = include_str!("fixtures/method_declaring_class/demo/Probe.java");
const JAVA25: &str = include_str!("fixtures/method_declaring_class/java25.txt");
const DECLARING: &str = "java/lang/reflect/Method#getDeclaringClass()Ljava/lang/Class;";
const GET_NAME: &str = "java/lang/reflect/Method#getName()Ljava/lang/String;";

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
        "programParameterTypes",
        "nullMemberNames",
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

// A lookup that cannot tell whether the method exists (`String` is a class the
// runtime does not hold member by member) must not hand out a `Method` that
// answers its name: Java throws `NoSuchMethodException` for both rows.
#[test]
fn unsettled_lookups_count_the_name_they_would_have_read() {
    let fixture = fixture();
    for row in ["jdkUnsettledDeclared", "jdkUnsettledNullParameter"] {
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
            .any(|(call, count)| call == GET_NAME && *count > 0);
        assert!(
            counted,
            "{row} must count Method.getName (result {result:?}): {:?}",
            host.unknown_host_calls()
        );
        if let Ok(Value::Ref(Some(text))) = result {
            assert!(
                !matches!(text.as_str(), "getClass" | "valueOf"),
                "{row} answered a name Java never hands out: {text}"
            );
        }
    }
}

// #741: the lookup itself is counted when the runtime cannot tell whether the
// method exists, so a mod's `catch (NoSuchMethodException e)` branch is never
// skipped in a run that looks clean. Java takes that branch in both rows.
#[test]
fn unsettled_lookups_are_counted_even_when_the_handle_is_never_read() {
    let fixture = fixture();
    for (row, lookup) in [
        ("jdkUnsettledUnread", "getDeclaredMethod"),
        ("jdkUnsettledNullUnread", "getMethod"),
        ("jdkUnsettledKeepsIdentity", "getDeclaredMethod"),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let text = fixture.text_on(&mut host, row);
        let call = format!(
            "java/lang/Class#{lookup}<unsettled>\
             (Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;"
        );
        assert_eq!(host.unknown_host_calls(), vec![(call, 1)], "{row}");
        // Only the lookup is counted: the identity map is still known.
        if row == "jdkUnsettledKeepsIdentity" {
            assert_eq!(text, "kept");
        }
    }
}

// A handle from an unsettled lookup may be one Java never made: `invoke`
// runs no body through it and is counted.
#[test]
fn unsettled_method_handles_invoke_nothing() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(
        fixture.text_on(&mut host, "jdkUnsettledInvoke"),
        expected("jdkUnsettledInvoke")
    );
    let counted = host.unknown_host_calls();
    assert!(
        counted.iter().any(
            |(call, count)| call.starts_with("java/lang/reflect/Method#invoke") && *count == 1
        ),
        "{counted:?}"
    );
}

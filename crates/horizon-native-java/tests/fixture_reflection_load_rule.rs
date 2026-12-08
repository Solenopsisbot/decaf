//! Reflection creates member handles by resolving their member types.  A
//! selected Mixin package makes those type loads fail on Fabric, so every
//! reflection array and lookup below must cross the counted host boundary.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};
use javac_fixture::Fixture;

const TYPE: &str = "package demo; public final class Type {}\n";
const EXCEPTION: &str = "package demo; public final class MissingException extends Exception {}\n";
const TARGET: &str = r#"package demoprobe;

import demo.MissingException;
import demo.Type;

public final class Target {
    public Type field;

    public Target(String value) throws MissingException {}

    public Type typedReturn(String value) throws MissingException { return null; }

    public String typedThrows(String value) throws MissingException { return value; }
}
"#;
const PROBE: &str = r#"package demoprobe;

public final class Probe {
    private static String after() { return Target.class.getName(); }

    public static String declaredFields() throws Exception {
        Target.class.getDeclaredFields();
        return after();
    }

    public static String fields() throws Exception {
        Target.class.getFields();
        return after();
    }

    public static String declaredField() throws Exception {
        Target.class.getDeclaredField("field");
        return after();
    }

    public static String field() throws Exception {
        Target.class.getField("field");
        return after();
    }

    public static String declaredMethods() throws Exception {
        Target.class.getDeclaredMethods();
        return after();
    }

    public static String methods() throws Exception {
        Target.class.getMethods();
        return after();
    }

    public static String declaredMethod() throws Exception {
        Target.class.getDeclaredMethod("typedThrows", String.class);
        return after();
    }

    public static String method() throws Exception {
        Target.class.getMethod("typedThrows", String.class);
        return after();
    }

    public static String declaredConstructors() throws Exception {
        Target.class.getDeclaredConstructors();
        return after();
    }

    public static String constructors() throws Exception {
        Target.class.getConstructors();
        return after();
    }

    public static String declaredConstructor() throws Exception {
        Target.class.getDeclaredConstructor(String.class);
        return after();
    }

    public static String constructor() throws Exception {
        Target.class.getConstructor(String.class);
        return after();
    }
}
"#;

const CALLS: &[(&str, &str)] = &[
    (
        "declaredFields",
        "java/lang/Class#getDeclaredFields()[Ljava/lang/reflect/Field;",
    ),
    (
        "fields",
        "java/lang/Class#getFields()[Ljava/lang/reflect/Field;",
    ),
    (
        "declaredField",
        "java/lang/Class#getDeclaredField(Ljava/lang/String;)Ljava/lang/reflect/Field;",
    ),
    (
        "field",
        "java/lang/Class#getField(Ljava/lang/String;)Ljava/lang/reflect/Field;",
    ),
    (
        "declaredMethods",
        "java/lang/Class#getDeclaredMethods()[Ljava/lang/reflect/Method;",
    ),
    (
        "methods",
        "java/lang/Class#getMethods()[Ljava/lang/reflect/Method;",
    ),
    (
        "declaredMethod",
        "java/lang/Class#getDeclaredMethod(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;",
    ),
    (
        "method",
        "java/lang/Class#getMethod(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;",
    ),
    (
        "declaredConstructors",
        "java/lang/Class#getDeclaredConstructors()[Ljava/lang/reflect/Constructor;",
    ),
    (
        "constructors",
        "java/lang/Class#getConstructors()[Ljava/lang/reflect/Constructor;",
    ),
    (
        "declaredConstructor",
        "java/lang/Class#getDeclaredConstructor([Ljava/lang/Class;)Ljava/lang/reflect/Constructor;",
    ),
    (
        "constructor",
        "java/lang/Class#getConstructor([Ljava/lang/Class;)Ljava/lang/reflect/Constructor;",
    ),
];

fn fixture() -> Fixture {
    Fixture::build_with_mod_json_and_extra(
        "reflection-load-rule",
        &[
            ("demo/Type.java", TYPE),
            ("demo/MissingException.java", EXCEPTION),
            ("demoprobe/Target.java", TARGET),
            ("demoprobe/Probe.java", PROBE),
        ],
        r#"{"schemaVersion":1,"id":"reflection-load-rule","version":"1.0","entrypoints":{"main":"demoprobe.Probe"},"mixins":["demo.mixins.json"]}"#,
        &[("demo.mixins.json", br#"{"package":"demo","mixins":[]}"#)],
    )
}

#[test]
fn reflection_member_types_follow_mixin_load_rule() {
    let fixture = fixture();
    for (method, call) in CALLS {
        let mut host = fixture
            .jar
            .seed_host(StdHost::new().with_environment_type("SERVER"));
        let answer = fixture
            .jar
            .invoke_method_with_args(
                "demoprobe/Probe",
                method,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            )
            .unwrap_or_else(|error| panic!("Probe.{method} failed: {error}"));
        assert_eq!(
            answer,
            Value::Ref(Some("demoprobe.Target".into())),
            "Probe.{method}"
        );
        let unknown = host.unknown_host_calls();
        assert_eq!(
            unknown.len(),
            1,
            "{method}: expected one counted reflection call, got {unknown:?}"
        );
        assert_eq!(unknown[0].0, *call, "{method}: counted call");
        assert_eq!(unknown[0].1, 1, "{method}: counted call count");
    }
}

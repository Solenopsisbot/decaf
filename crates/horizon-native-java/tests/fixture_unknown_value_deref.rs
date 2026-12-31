//! Counted references preserve provenance through stores and forwarding, and
//! observations refuse before Java handlers or class-initializer wrapping.
//! Oracle captured with Temurin 25.0.5+8 by running demo.DerefProbe.main.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{Host, MethodRef, NativeError, StdHost, Value};
use javac_fixture::Fixture;

const ORACLE: &str = include_str!("fixtures/unknown_value_deref/java25.txt");

fn fixture() -> Fixture {
    Fixture::build(
        "unknown-value-deref",
        &[
            (
                "demo/DerefProbe.java",
                include_str!("fixtures/unknown_value_deref/DerefProbe.java"),
            ),
            (
                "demo/MetadataProbe.java",
                include_str!("fixtures/unknown_value_deref/MetadataProbe.java"),
            ),
            (
                "demo/InitState.java",
                include_str!("fixtures/unknown_value_deref/InitState.java"),
            ),
            (
                "demo/InitProbe.java",
                include_str!("fixtures/unknown_value_deref/InitProbe.java"),
            ),
            (
                "net/neoforged/fml/ModList.java",
                include_str!("fixtures/unknown_value_deref/ModList.java"),
            ),
            (
                "unknown/Holder.java",
                include_str!("fixtures/unknown_value_deref/Holder.java"),
            ),
            (
                "unknown/Source.java",
                include_str!("fixtures/unknown_value_deref/Source.java"),
            ),
        ],
    )
}

fn expected(method: &str) -> Value {
    let value = ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(method)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("missing Java oracle row for {method}"));
    Value::Ref(Some(value.into()))
}

fn refused(error: NativeError, producer: &str) {
    match error {
        NativeError::UnknownValueUsed { call } => {
            assert_eq!(call.owner, "unknown/Source");
            assert_eq!(call.name, producer);
        }
        other => panic!("expected UnknownValueUsed from {producer}, got {other:?}"),
    }
}

#[test]
fn observations_refuse_before_the_jar_can_catch_a_fictional_exception() {
    let fixture = fixture();
    for (method, producer) in [
        ("run", "lock"),
        ("ifNull", "object"),
        ("ifNonNull", "object"),
        ("instanceOf", "object"),
        ("cast", "object"),
        ("readField", "object"),
        ("writeField", "object"),
        ("length", "array"),
        ("loadElement", "array"),
        ("storeElement", "array"),
        ("monitor", "object"),
        ("throwValue", "exception"),
        ("compare", "object"),
        ("listSize", "list"),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let error = fixture
            .jar
            .invoke_method(
                "demo/DerefProbe",
                method,
                "()Ljava/lang/String;",
                None,
                &mut host,
            )
            .expect_err(method);
        refused(error, producer);
        assert_eq!(host.unknown_host_call_count(), 1, "{method}");
        assert_eq!(
            fixture
                .jar
                .invoke_method(
                    "demo/DerefProbe",
                    "wasCaught",
                    "()Ljava/lang/String;",
                    None,
                    &mut host
                )
                .unwrap(),
            expected("wasCaught"),
            "{method} ran a Java catch block"
        );
    }
}

#[test]
fn static_initializer_refusal_bypasses_java_exception_handlers() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    let error = fixture
        .jar
        .invoke_method(
            "demo/InitProbe",
            "run",
            "()Ljava/lang/String;",
            None,
            &mut host,
        )
        .expect_err("clinit must refuse");
    refused(error, "lock");
    let retry = fixture
        .jar
        .invoke_method(
            "demo/DerefProbe",
            "retryInit",
            "()Ljava/lang/String;",
            None,
            &mut host,
        )
        .expect_err("a refused class must remain refused");
    assert!(
        matches!(retry, NativeError::Metadata(ref text) if text.contains("unknown value")),
        "{retry}"
    );
    assert_eq!(host.unknown_host_call_count(), 1);
    assert_eq!(
        fixture
            .jar
            .invoke_method(
                "demo/InitState",
                "wasCaught",
                "()Ljava/lang/String;",
                None,
                &mut host
            )
            .unwrap(),
        expected("initCaught")
    );
}

#[test]
fn stores_returns_and_counted_arguments_preserve_unknown_references() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(
        fixture
            .jar
            .invoke_method(
                "demo/DerefProbe",
                "store",
                "()Ljava/lang/String;",
                None,
                &mut host
            )
            .unwrap(),
        expected("store")
    );
    assert_eq!(host.unknown_host_call_count(), 1);
    for method in ["readSaved", "readSlot"] {
        refused(
            fixture
                .jar
                .invoke_method(
                    "demo/DerefProbe",
                    method,
                    "()Ljava/lang/String;",
                    None,
                    &mut host,
                )
                .expect_err(method),
            "object",
        );
    }
    assert_eq!(
        fixture
            .jar
            .invoke_method(
                "demo/DerefProbe",
                "forward",
                "()Ljava/lang/String;",
                None,
                &mut host
            )
            .unwrap(),
        expected("forward")
    );
    assert_eq!(host.unknown_host_call_count(), 3);
    let value = fixture
        .jar
        .invoke_method(
            "demo/DerefProbe",
            "returnValue",
            "()Ljava/lang/Object;",
            None,
            &mut host,
        )
        .unwrap();
    assert!(matches!(value, Value::Host(handle)
        if handle.kind() == horizon_native_java::HostKind::UnknownValue));
    assert_eq!(
        fixture
            .jar
            .invoke_method(
                "demo/DerefProbe",
                "realNull",
                "()Ljava/lang/String;",
                None,
                &mut host
            )
            .unwrap(),
        expected("realNull")
    );
}

#[test]
fn counted_argument_call_keeps_later_collection_reads_counted() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(
        fixture
            .jar
            .invoke_method(
                "demo/DerefProbe",
                "mutateList",
                "()Ljava/lang/String;",
                None,
                &mut host
            )
            .unwrap(),
        expected("mutateList")
    );
    assert_eq!(host.unknown_host_call_count(), 2);
    let before = host.unknown_host_call_count();
    let read = fixture.jar.invoke_method(
        "demo/DerefProbe",
        "readList",
        "()Ljava/lang/String;",
        None,
        &mut host,
    );
    assert!(
        matches!(
            read,
            Ok(Value::Ref(Some(_))) | Err(NativeError::UnknownValueUsed { .. })
        ),
        "{read:?}"
    );
    assert!(
        host.unknown_host_call_count() > before,
        "reading the collection must count again"
    );
}

#[test]
fn implicit_text_cannot_turn_an_unknown_result_into_a_catchable_exception() {
    for method in ["implicitCollectionText", "implicitLambdaText"] {
        let fixture = fixture();
        let mut host = fixture.jar.seed_host(StdHost::new());
        let error = fixture
            .jar
            .invoke_method(
                "demo/DerefProbe",
                method,
                "()Ljava/lang/String;",
                None,
                &mut host,
            )
            .unwrap_err();
        assert!(
            matches!(error, NativeError::UnknownValueUsed { ref call } if call.name == "toString"),
            "{error:?}"
        );
        assert!(host.unknown_host_call_count() > 0);
        assert_eq!(
            fixture
                .jar
                .invoke_method(
                    "demo/DerefProbe",
                    "wasCaught",
                    "()Ljava/lang/String;",
                    None,
                    &mut host
                )
                .unwrap(),
            expected("wasCaught")
        );
    }
}

#[test]
fn manually_counted_reference_producers_preserve_provenance() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    let error = fixture
        .jar
        .invoke_method(
            "demo/DerefProbe",
            "manualList",
            "()Ljava/lang/String;",
            None,
            &mut host,
        )
        .unwrap_err();
    assert!(
        matches!(error, NativeError::UnknownValueUsed { ref call } if call.owner == "net/neoforged/fml/ModList" && call.name == "getMods"),
        "{error:?}"
    );
    assert_eq!(host.unknown_host_call_count(), 1);
    assert_eq!(
        fixture
            .jar
            .invoke_method(
                "demo/DerefProbe",
                "wasCaught",
                "()Ljava/lang/String;",
                None,
                &mut host
            )
            .unwrap(),
        expected("wasCaught")
    );
}

#[test]
fn a_custom_counting_host_cannot_expose_a_neutral_reference() {
    #[derive(Default)]
    struct CountingHost {
        calls: usize,
        fields: std::collections::BTreeMap<String, Value>,
        initialized: std::collections::BTreeSet<String>,
    }
    impl Host for CountingHost {
        fn session_config_paths(&self) -> Option<&std::collections::BTreeSet<String>> {
            None
        }
        fn session_folder_paths(&self) -> Option<&std::collections::BTreeSet<String>> {
            None
        }
        fn session_files_tainted(&self) -> bool {
            false
        }
        fn invoke(&mut self, r: &MethodRef, _args: &[Value]) -> Result<Value, NativeError> {
            self.unknown_operand_call(r).map(|value| {
                if r.descriptor.ends_with(")V") {
                    Value::Void
                } else {
                    value
                }
            })
        }
        fn unknown_operand_call(&mut self, _r: &MethodRef) -> Result<Value, NativeError> {
            self.calls += 1;
            Ok(Value::Ref(None))
        }
        fn get_static(&mut self, r: &MethodRef) -> Result<Value, NativeError> {
            self.unknown_operand_call(r)
        }
        fn get_field(&mut self, _receiver: &Value, r: &MethodRef) -> Result<Value, NativeError> {
            self.unknown_operand_call(r)
        }
        fn counted_unknown_calls(&self) -> usize {
            self.calls
        }
        fn persistent_class_state(
            &self,
        ) -> (
            std::collections::BTreeMap<String, Value>,
            std::collections::BTreeSet<String>,
        ) {
            (self.fields.clone(), self.initialized.clone())
        }
        fn store_persistent_class_state(
            &mut self,
            fields: std::collections::BTreeMap<String, Value>,
            initialized: std::collections::BTreeSet<String>,
        ) -> Result<(), NativeError> {
            self.fields = fields;
            self.initialized = initialized;
            Ok(())
        }
    }
    let fixture = fixture();
    for (method, owner, producer, count) in [
        ("run", "java/lang/Class", "getDeclaredMethods", 1),
        ("field", "unknown/Holder", "value", 2),
        ("staticField", "unknown/Holder", "staticValue", 1),
    ] {
        let mut host = CountingHost::default();
        let error = fixture
            .jar
            .invoke_method(
                "demo/MetadataProbe",
                method,
                "()Ljava/lang/String;",
                None,
                &mut host,
            )
            .expect_err(method);
        assert!(
            matches!(error, NativeError::UnknownValueUsed { ref call } if call.owner == owner && call.name == producer),
            "{error:?}"
        );
        assert_eq!(host.calls, count);
        assert_eq!(
            fixture
                .jar
                .invoke_method(
                    "demo/MetadataProbe",
                    "wasCaught",
                    "()Ljava/lang/String;",
                    None,
                    &mut host
                )
                .unwrap(),
            expected("metadataCaught")
        );
    }
}

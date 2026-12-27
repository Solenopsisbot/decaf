#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{NativeError, StdHost, Value};
fn fixture() -> javac_fixture::Fixture {
    javac_fixture::Fixture::build(
        "unknown-value-review",
        &[
            (
                "demo/Probe.java",
                include_str!("fixtures/unknown_value_review/Probe.java"),
            ),
            (
                "demo/FactoryProbe.java",
                include_str!("fixtures/unknown_value_review/FactoryProbe.java"),
            ),
            (
                "unknown/Source.java",
                include_str!("fixtures/unknown_value_review/Source.java"),
            ),
        ],
    )
}
#[test]
fn containers_cannot_silently_compare_stored_unknown_values() {
    let f = fixture();
    let mut failures = Vec::new();
    for method in [
        "contains",
        "index",
        "lastIndex",
        "reversedEquals",
        "equals",
        "nestedEquals",
        "remove",
        "hash",
    ] {
        let mut h = f.jar.seed_host(StdHost::new());
        assert_eq!(
            f.jar
                .invoke_method(
                    "demo/Probe",
                    "prepare",
                    "()Ljava/lang/String;",
                    None,
                    &mut h
                )
                .unwrap(),
            Value::Ref(Some("prepared".into()))
        );
        let before = h.unknown_host_call_count();
        let r = f
            .jar
            .invoke_method("demo/Probe", method, "()Ljava/lang/String;", None, &mut h);
        if !matches!(r, Err(NativeError::UnknownValueUsed { .. }))
            && h.unknown_host_call_count() == before
        {
            failures.push(format!("{method}: {r:?}; new unknown calls=0"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn predicates_refuse_unknown_arguments_before_primitive_defaults() {
    let f = fixture();
    let mut failures = Vec::new();
    for method in ["objectsNull", "objectsNonNull", "objectsEquals"] {
        let mut h = f.jar.seed_host(StdHost::new());
        let r = f
            .jar
            .invoke_method("demo/Probe", method, "()Ljava/lang/String;", None, &mut h);
        if !matches!(r, Err(NativeError::UnknownValueUsed { ref call }) if call.owner == "unknown/Source" && call.name == "nullValue")
        {
            failures.push(format!(
                "{method}: {r:?}; unknown calls={}",
                h.unknown_host_call_count()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn narrow_array_stores_refuse_unknown_component_types() {
    let f = fixture();
    let mut h = f.jar.seed_host(StdHost::new());
    let r = f.jar.invoke_method(
        "demo/Probe",
        "narrowStore",
        "()Ljava/lang/String;",
        None,
        &mut h,
    );
    assert!(
        matches!(r, Err(NativeError::UnknownValueUsed { .. })),
        "{r:?}"
    );
}

/// Exercise host-only shortcuts too: these are also used by nested models,
/// without a bytecode invocation at which the Runtime can check an operand.
#[test]
fn host_comparisons_refuse_stored_unknown_keys_values_and_items() {
    use horizon_native_java::{Host, HostKind, HostRef, MethodRef};
    let opaque = Value::Host(HostRef::new(
        HostKind::UnknownValue,
        r#"["unknown/Source","nullValue","()Ljava/lang/Object;"]"#,
    ));
    let mut failures = Vec::new();
    for (factory, descriptor, values, owner, operations) in [
        (
            "singletonList",
            "(Ljava/lang/Object;)Ljava/util/List;",
            vec![opaque.clone()],
            "java/util/List",
            vec![
                ("contains", "(Ljava/lang/Object;)Z"),
                ("indexOf", "(Ljava/lang/Object;)I"),
                ("lastIndexOf", "(Ljava/lang/Object;)I"),
                ("hashCode", "()I"),
            ],
        ),
        (
            "singletonMap",
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Map;",
            vec![opaque.clone(), Value::Int(7)],
            "java/util/Map",
            vec![
                ("containsKey", "(Ljava/lang/Object;)Z"),
                ("get", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                ("remove", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                ("hashCode", "()I"),
            ],
        ),
        (
            "singletonMap",
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Map;",
            vec![Value::Ref(Some("key".into())), opaque],
            "java/util/Map",
            vec![
                ("containsValue", "(Ljava/lang/Object;)Z"),
                ("hashCode", "()I"),
            ],
        ),
    ] {
        for (name, signature) in operations {
            let mut host = StdHost::new();
            let collection = host
                .invoke(
                    &MethodRef {
                        owner: "java/util/Collections".into(),
                        name: factory.into(),
                        descriptor: descriptor.into(),
                    },
                    &values,
                )
                .unwrap();
            let args = if signature.starts_with("()") {
                vec![]
            } else {
                vec![Value::Ref(None)]
            };
            let result = host.invoke_instance(
                &MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: signature.into(),
                },
                &collection,
                &args,
            );
            if !matches!(result, Err(NativeError::UnknownValueUsed { .. })) {
                failures.push(format!("{factory}/{name}: {result:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn incoming_markers_remain_opaque_after_storage_and_reentry() {
    use horizon_native_java::{HostKind, HostRef};
    let f = fixture();
    let mut h = f.jar.seed_host(StdHost::new());
    let opaque = Value::Host(HostRef::new(
        HostKind::UnknownValue,
        r#"["unknown/Source","nullValue","()Ljava/lang/Object;"]"#,
    ));
    let prepared = f
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "prepareArgument",
            "(Ljava/lang/Object;)Ljava/lang/String;",
            None,
            &[opaque],
            &mut h,
        )
        .unwrap();
    assert_eq!(prepared, Value::Ref(Some("prepared".into())));
    assert_eq!(h.unknown_host_call_count(), 0);
    let result = f.jar.invoke_method(
        "demo/Probe",
        "contains",
        "()Ljava/lang/String;",
        None,
        &mut h,
    );
    assert!(
        matches!(result, Err(NativeError::UnknownValueUsed { .. })),
        "{result:?}"
    );
}

#[test]
fn bulk_map_copy_and_set_insertion_through_collection_observe_unknowns() {
    use horizon_native_java::{Host, HostKind, HostRef, MethodRef};
    let opaque = Value::Host(HostRef::new(
        HostKind::UnknownValue,
        r#"["unknown/Source","nullValue","()Ljava/lang/Object;"]"#,
    ));
    let mut host = StdHost::new();
    let list = host
        .invoke(
            &MethodRef {
                owner: "java/util/Collections".into(),
                name: "singletonList".into(),
                descriptor: "(Ljava/lang/Object;)Ljava/util/List;".into(),
            },
            std::slice::from_ref(&opaque),
        )
        .unwrap();
    let set = Value::Host(HostRef::new(
        HostKind::JarObject,
        "java/util/HashSet#review",
    ));
    host.invoke_instance(
        &MethodRef {
            owner: "java/util/HashSet".into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        },
        &set,
        &[],
    )
    .unwrap();
    let added = host.invoke_instance(
        &MethodRef {
            owner: "java/util/Collection".into(),
            name: "add".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        },
        &set,
        std::slice::from_ref(&opaque),
    );
    let source = host
        .invoke(
            &MethodRef {
                owner: "java/util/Collections".into(),
                name: "singletonMap".into(),
                descriptor: "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Map;".into(),
            },
            &[opaque, Value::Int(7)],
        )
        .unwrap();
    let map = Value::Host(HostRef::new(
        HostKind::JarObject,
        "java/util/HashMap#review",
    ));
    host.invoke_instance(
        &MethodRef {
            owner: "java/util/HashMap".into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        },
        &map,
        &[],
    )
    .unwrap();
    let copied = host.invoke_instance(
        &MethodRef {
            owner: "java/util/Map".into(),
            name: "putAll".into(),
            descriptor: "(Ljava/util/Map;)V".into(),
        },
        &map,
        &[source],
    );
    let constructed = host.invoke_instance(
        &MethodRef {
            owner: "java/util/HashSet".into(),
            name: "<init>".into(),
            descriptor: "(Ljava/util/Collection;)V".into(),
        },
        &set,
        &[list],
    );
    assert!(
        matches!(added, Err(NativeError::UnknownValueUsed { .. }))
            && matches!(copied, Err(NativeError::UnknownValueUsed { .. }))
            && matches!(constructed, Err(NativeError::UnknownValueUsed { .. })),
        "Collection.add: {added:?}; Map.putAll: {copied:?}; HashSet constructor: {constructed:?}"
    );
}

#[test]
fn nullable_factory_elements_refuse_instead_of_skipping_java_exceptions() {
    let f = fixture();
    for method in ["copyNullable", "ofNullableArray"] {
        let mut h = f.jar.seed_host(StdHost::new());
        let result = f.jar.invoke_method(
            "demo/FactoryProbe",
            method,
            "()Ljava/lang/String;",
            None,
            &mut h,
        );
        assert!(
            matches!(result, Err(NativeError::UnknownValueUsed { .. })),
            "{method}: {result:?}"
        );
        assert_eq!(h.unknown_host_call_count(), 1);
    }
}

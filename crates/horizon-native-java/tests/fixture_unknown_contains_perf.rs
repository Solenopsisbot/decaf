//! Manual A/B benchmark: clean rows after an unrelated counted reference.
use horizon_native_java::{Host, HostKind, HostRef, MethodRef, StdHost, Value};
#[test]
#[ignore = "manual 100k-element A/B timing"]
fn clean_contains_100k_after_counted_reference() {
    let mut host = StdHost::new();
    host.invoke(
        &MethodRef {
            owner: "unheld/Source".into(),
            name: "unused".into(),
            descriptor: "()Ljava/lang/Object;".into(),
        },
        &[],
    )
    .unwrap();
    let values = host
        .invoke(
            &MethodRef {
                owner: "java/util/Collections".into(),
                name: "nCopies".into(),
                descriptor: "(ILjava/lang/Object;)Ljava/util/List;".into(),
            },
            &[Value::Int(100_000), Value::Ref(Some("entry".into()))],
        )
        .unwrap();
    let list = Value::Host(HostRef::new(
        HostKind::JarObject,
        "java/util/ArrayList#benchmark",
    ));
    host.invoke_instance(
        &MethodRef {
            owner: "java/util/ArrayList".into(),
            name: "<init>".into(),
            descriptor: "(Ljava/util/Collection;)V".into(),
        },
        &list,
        &[values],
    )
    .unwrap();
    let method = MethodRef {
        owner: "java/util/ArrayList".into(),
        name: "contains".into(),
        descriptor: "(Ljava/lang/Object;)Z".into(),
    };
    let args = [Value::Ref(Some("absent".into()))];
    for _ in 0..5 {
        assert_eq!(
            host.invoke_instance(&method, &list, &args).unwrap(),
            Value::Int(0)
        );
    }
    let start = std::time::Instant::now();
    for _ in 0..100 {
        assert_eq!(
            std::hint::black_box(host.invoke_instance(&method, &list, &args).unwrap()),
            Value::Int(0)
        );
    }
    println!(
        "CONTAINS_100K_MS={:.6}",
        start.elapsed().as_secs_f64() * 1000.0 / 100.0
    );
    assert_eq!(host.unknown_host_call_count(), 1);
}

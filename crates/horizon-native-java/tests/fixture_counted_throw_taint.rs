//! A counted call that throws (`List.sort` under a comparator that changed the
//! list) still ran counted code: the collections it reached stay uncertain, so
//! a later read counts (`sizeAfterThrownSort`), and an unrelated list stays
//! exact (`otherAfterThrownSort`). Under #705 the first read that needs a
//! reference from the uncertain list is refused (`textAfterThrownSort`).
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{NativeError, StdHost, Value};
use javac_fixture::Fixture;

const SORT: &str = "java/util/List#sort(Ljava/util/Comparator;)V";
const VALUE_OF: &str = "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;";

#[test]
fn a_counted_call_that_threw_taints_what_it_could_reach() {
    let fixture = Fixture::build(
        "counted-throw-taint",
        &[(
            "demo/Probe.java",
            include_str!("fixtures/counted_throw_taint/demo/Probe.java"),
        )],
    );
    let oracle: Vec<_> = include_str!("fixtures/counted_throw_taint/java25.txt")
        .lines()
        .map(|line| line.split_once('=').unwrap())
        .collect();
    assert_eq!(oracle.len(), 4, "{oracle:?}");
    for (method, java) in oracle {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &mut host,
        );
        let mut calls = host.unknown_host_calls();
        calls.sort();
        let sorts = calls
            .iter()
            .filter(|(c, _)| c == SORT)
            .map(|(_, n)| *n)
            .sum::<usize>();
        match method {
            "textAfterThrownSort" => {
                assert_eq!(java, "CME[1, 2, 3, 4, 0]");
                assert!(
                    matches!(&answer, Err(NativeError::UnknownValueUsed { call })
                        if call.owner == "java/lang/String" && call.name == "valueOf"
                            && call.descriptor == "(Ljava/lang/Object;)Ljava/lang/String;"),
                    "{method}: {answer:?}"
                );
                assert_eq!(
                    calls,
                    vec![(VALUE_OF.into(), 1), (SORT.into(), 1)],
                    "{method}"
                );
            }
            "sizeAfterThrownSort" => {
                assert_eq!(java, "CME5");
                // The size is counted, so its placeholder is not Java's `5`.
                assert!(
                    matches!(&answer, Ok(Value::Ref(Some(text))) if text == "CME0"),
                    "{method}: {answer:?}"
                );
                assert_eq!(
                    calls,
                    vec![("java/util/List#size()I".into(), 1), (SORT.into(), 1)],
                    "{method}"
                );
            }
            "otherAfterThrownSort" => {
                assert!(
                    matches!(&answer, Ok(Value::Ref(Some(text))) if text == java),
                    "{method}: {answer:?}"
                );
                assert_eq!(calls, vec![(SORT.into(), 1)], "{method}");
            }
            "plainSort" => {
                assert!(
                    matches!(&answer, Ok(Value::Ref(Some(text))) if text == java),
                    "{method}: {answer:?}"
                );
                assert_eq!(calls, Vec::new(), "{method}");
                assert_eq!(sorts, 0);
            }
            _ => panic!("unknown row {method}"),
        }
    }
}

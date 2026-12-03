//! A counted call on the shared pure-JDK allow-list (`src/pure_jdk.rs`) taints
//! nothing it cannot reach (#603 F3/F4). Before the list, a counted
//! `Math.clamp` or `Thread.setUncaughtExceptionHandler` walked every static and
//! turned exact reads of unrelated static maps into counted ones (clientsort,
//! entityculling). The list must stay narrow: a jar `Thread` subclass stays
//! opaque, and the handler the setter stores stays reachable from its thread.
//! `java25.txt` is captured on Temurin 25.0.5+8, one JVM per row.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/pure_jdk_taint/Probe.java");
const JAVA25: &str = include_str!("fixtures/pure_jdk_taint/java25.txt");
const SET_HANDLER: &str =
    "java/lang/Thread#setUncaughtExceptionHandler(Ljava/lang/Thread$UncaughtExceptionHandler;)V";

/// What each row must show: the allow-listed call counted (so the row really
/// exercises it), and either an exact answer with nothing else counted, or the
/// named later read counted.
enum Expect {
    Exact {
        pure: &'static str,
    },
    Counted {
        pure: &'static str,
        read: &'static str,
    },
}

#[test]
fn pure_jdk_calls_taint_nothing_they_cannot_reach() {
    let fixture = Fixture::build("pure-jdk-taint", &[("demo/Probe.java", PROBE)]);
    let rows: &[(&str, Expect)] = &[
        (
            "clampKeepsStatics",
            Expect::Exact {
                pure: "java/lang/Math#clamp(FFF)F",
            },
        ),
        (
            "clampLongKeepsStaticValues",
            Expect::Exact {
                pure: "java/lang/Math#clamp(JII)I",
            },
        ),
        ("handlerKeepsStatics", Expect::Exact { pure: SET_HANDLER }),
        (
            "subclassHandlerStaysOpaque",
            Expect::Counted {
                pure: SET_HANDLER,
                read: "java/util/Map#size()I",
            },
        ),
        (
            "startedThreadReachesItsHandler",
            Expect::Counted {
                pure: "java/lang/Thread#start()V",
                read: "java/util/ArrayList#size()I",
            },
        ),
    ];
    let oracle: std::collections::BTreeMap<&str, &str> = JAVA25
        .lines()
        .map(|line| line.split_once('=').unwrap())
        .collect();
    assert_eq!(oracle.len(), rows.len(), "one oracle line per row");
    let mut failures = Vec::new();
    for (name, expect) in rows {
        let java = oracle[name];
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            name,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let calls = host.unknown_host_calls();
        eprintln!("{name}: Java={java}, Decaf={answer:?}, calls={calls:?}");
        let count = |member: &str| -> usize {
            calls
                .iter()
                .filter(|(call, _)| call == member)
                .map(|(_, n)| n)
                .sum()
        };
        match expect {
            Expect::Exact { pure } => {
                // Only the allow-listed call itself may count.
                let others: Vec<_> = calls.iter().filter(|(call, _)| call != pure).collect();
                if count(pure) == 0
                    || !others.is_empty()
                    || !matches!(&answer, Ok(Value::Ref(Some(text))) if text == java)
                {
                    failures.push(format!(
                        "{name}: want exact {java} after {pure}: {answer:?}, {calls:?}"
                    ));
                }
            }
            Expect::Counted { pure, read } => {
                if count(pure) == 0 || count(read) != 1 || answer.is_err() {
                    failures.push(format!(
                        "{name}: want {read} counted once after {pure}: {answer:?}, {calls:?}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

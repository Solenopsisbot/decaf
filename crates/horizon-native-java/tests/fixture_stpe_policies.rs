//! `ScheduledThreadPoolExecutor`'s policy setters and getters
//! (`setRemoveOnCancelPolicy`, `setExecuteExistingDelayedTasksAfterShutdownPolicy`),
//! against a Java 25 oracle (`fixtures/stpe_policies/java25.txt`, README.md).
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
const ORACLE: &str = include_str!("fixtures/stpe_policies/java25.txt");
const PROBE: &str = include_str!("fixtures/stpe_policies/demo/Probe.java");
#[test]
fn stpe_policies_match_java25() {
    let fixture = javac_fixture::Fixture::build("stpe_policies", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    let answer = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "rows",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap();
    let text = match answer {
        horizon_native_java::Value::Ref(Some(text)) => text,
        other => panic!("{other:?}"),
    };
    assert_eq!(text, ORACLE);
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

/// Not shown exact, so still counted: a pool `Executors` made (cast to the
/// class) and a jar subclass keep no flags, and the setter reaches the
/// unknown-call list instead of being answered.
const COUNTED: &str = r#"package demo;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledThreadPoolExecutor;
public class Counted {
    static final class Sub extends ScheduledThreadPoolExecutor {
        Sub() { super(1); }
    }
    public static String run() {
        ScheduledThreadPoolExecutor made = (ScheduledThreadPoolExecutor) Executors.newScheduledThreadPool(1);
        made.setRemoveOnCancelPolicy(true);
        Sub sub = new Sub();
        sub.setRemoveOnCancelPolicy(true);
        return "ran";
    }
}
"#;

#[test]
fn pools_the_oracle_does_not_cover_stay_counted() {
    let fixture =
        javac_fixture::Fixture::build("stpe_policies_counted", &[("demo/Counted.java", COUNTED)]);
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    let _ = fixture.jar.invoke_method_with_args(
        "demo/Counted",
        "run",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    let counted = format!("{:?}", host.unknown_host_calls());
    assert!(
        counted.contains("ScheduledThreadPoolExecutor#setRemoveOnCancelPolicy(Z)V\", 2)"),
        "{counted}"
    );
}

const COUNTED_ORACLE: &str = include_str!("fixtures/stpe_policies/java25-counted.txt");
const PENDING: &str = include_str!("fixtures/stpe_policies/demo/Pending.java");

/// Java's answers for a task on a pool whose policy a jar set or read, or on a
/// pool built with a handler once shut down (`java25-counted.txt`), differ from
/// what this runtime does (it runs the task at once, in the caller's thread,
/// without the pool's factory or handler). Each row must reach the unknown-call
/// list through `execute`, `submit` or `schedule`; the runtime's answer to it is
/// not compared, because it is not claimed exact.
#[test]
fn tasks_on_a_policy_or_handler_pool_are_counted() {
    let fixture =
        javac_fixture::Fixture::build("stpe_policies_pending", &[("demo/Pending.java", PENDING)]);
    let names: Vec<&str> = COUNTED_ORACLE
        .lines()
        .filter_map(|line| line.split(' ').next())
        .collect();
    assert_eq!(names.len(), 14, "{names:?}");
    for name in names {
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        let _ = fixture.jar.invoke_method_with_args(
            "demo/Pending",
            "row",
            "(Ljava/lang/String;)Ljava/lang/String;",
            None,
            &[horizon_native_java::Value::Ref(Some(name.to_string()))],
            &mut host,
        );
        let counted = format!("{:?}", host.unknown_host_calls());
        assert!(
            ["#schedule", "#execute", "#submit"]
                .iter()
                .any(|call| counted.contains(call)),
            "{name}: {counted}"
        );
    }
}

const LATE_ORACLE: &str = include_str!("fixtures/stpe_policies/java25-late.txt");
const LATE: &str = include_str!("fixtures/stpe_policies/demo/Late.java");

/// A task call first, a policy setter or getter after it, on the same pool: the
/// task was answered at once (the delay and the pool's thread ignored), so Java's
/// answers (`java25-late.txt`) differ. A worker name read can refuse the
/// task before it reaches the policy call. The other rows must count the policy.
#[test]
fn policy_calls_after_a_task_are_counted() {
    let fixture = javac_fixture::Fixture::build("stpe_policies_late", &[("demo/Late.java", LATE)]);
    let names: Vec<&str> = LATE_ORACLE
        .lines()
        .filter_map(|line| line.split(' ').next())
        .collect();
    assert_eq!(names.len(), 8, "{names:?}");
    for name in names {
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        let _ = fixture.jar.invoke_method_with_args(
            "demo/Late",
            "row",
            "(Ljava/lang/String;)Ljava/lang/String;",
            None,
            &[horizon_native_java::Value::Ref(Some(name.to_string()))],
            &mut host,
        );
        let counted = host.unknown_host_calls();
        let expected = if name.contains("name") {
            counted
                .iter()
                .any(|(call, _)| call == "java/lang/Thread#getName()Ljava/lang/String;")
        } else {
            counted.iter().any(|(call, _)| {
                call.starts_with("java/util/concurrent/ScheduledThreadPoolExecutor#set")
                    || call.starts_with("java/util/concurrent/ScheduledThreadPoolExecutor#get")
            })
        };
        assert!(expected, "{name}: {counted:?}");
    }
}

/// The marker is per pool: a task on one pool does not make another pool's setter
/// counted, and a setter before any task is still answered.
const OTHER_POOL: &str = r#"package demo;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledThreadPoolExecutor;
public class OtherPool {
    public static String run() throws Exception {
        ScheduledThreadPoolExecutor a = new ScheduledThreadPoolExecutor(1);
        ScheduledThreadPoolExecutor b = new ScheduledThreadPoolExecutor(1);
        ScheduledExecutorService svc = a;
        svc.execute(() -> { });
        b.setRemoveOnCancelPolicy(true);
        return "ran " + b.getRemoveOnCancelPolicy() + " " + b.getExecuteExistingDelayedTasksAfterShutdownPolicy();
    }
}
"#;

#[test]
fn a_task_on_another_pool_does_not_count_the_setter() {
    let fixture = javac_fixture::Fixture::build(
        "stpe_policies_other",
        &[("demo/OtherPool.java", OTHER_POOL)],
    );
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    let answer = fixture
        .jar
        .invoke_method_with_args(
            "demo/OtherPool",
            "run",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap();
    assert_eq!(
        answer,
        horizon_native_java::Value::Ref(Some("ran true true".into()))
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

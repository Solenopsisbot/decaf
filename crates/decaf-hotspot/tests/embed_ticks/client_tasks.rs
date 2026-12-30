//! `Minecraft.submit(Runnable)` from a pack's entrypoints, on the real JVM.
//!
//! 26.3 (javap of `BlockableEventLoop` and `ReentrantBlockableEventLoop`): `submit` queues while
//! `runningTask()` or off the game thread, `schedule` adds at the queue's tail, and `runAllTasks`
//! polls its head until none is left. So a task's own submissions run in the same drain, behind
//! every task already waiting. A task's exception completes its future and stops nothing.
use super::lifecycle::mod_class;
use super::{Inputs, inputs, javac, mod_jar, sources, ticks};
use decaf_hotspot::embed::{self, Session};
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::JNIEnv;
use jni::objects::{JClass, JString};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `main` leaves `m1` and `m2`; `client` leaves `c1` and `dropped`, whose future it does not keep
/// (as MidnightLib does). `m1`, `m2` and `c1` each submit once as they run, and so does `n1`.
const TASKS: &str = r#"package ct;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;
import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.api.ModInitializer;
import net.minecraft.client.Minecraft;
public class Tasks implements ModInitializer, ClientModInitializer {
    static final IllegalStateException THROWN = new IllegalStateException("task threw");
    static final List<String> ran = new ArrayList<>();
    static final Map<String, CompletableFuture<Void>> futures = new LinkedHashMap<>();
    static Minecraft client;
    static void check(boolean value, String what) { if (!value) throw new AssertionError(what); }
    static CompletableFuture<Void> submit(String name, Runnable body) {
        Runnable task = () -> {
            ran.add(name);
            CompletableFuture<Void> own = futures.get(name);
            check(own == null || !own.isDone(), name + " was done before it ended");
            body.run();
        };
        CompletableFuture<Void> future = client.submit(task);
        check(future != null && !future.isDone(), name + " is not pending");
        check(!ran.contains(name), name + " ran inside submit");
        return future;
    }
    static void keep(String name, Runnable body) { futures.put(name, submit(name, body)); }
    @Override public void onInitialize() {
        client = Minecraft.getInstance();
        keep("m1", () -> keep("n1", () -> keep("d1", () -> {})));
        keep("m2", () -> {
            keep("nt", () -> {});
            throw THROWN;
        });
        check(state().equals("[] m1=pending m2=pending"), "main: " + state());
    }
    @Override public void onInitializeClient() {
        check(state().equals("[] m1=pending m2=pending"), "client: " + state());
        keep("c1", () -> keep("n2", () -> {}));
        submit("dropped", () -> {});
    }
    public static String state() {
        StringBuilder out = new StringBuilder(ran.toString());
        futures.forEach((name, future) -> out.append(' ').append(name).append('=').append(end(future)));
        return out.toString();
    }
    static String end(CompletableFuture<Void> future) {
        if (!future.isDone()) return "pending";
        try {
            return future.getNow(null) == null ? "done" : "value";
        } catch (CompletionException e) {
            return future.isCompletedExceptionally() && e.getCause() == THROWN ? "threw" : "other";
        }
    }
}
"#;

const WAITING: &str = "[] m1=pending m2=pending c1=pending";
const DRAINED: &str = "[m1, m2, c1, dropped, n1, nt, n2, d1] \
                       m1=done m2=threw c1=done n1=done nt=done n2=done d1=done";

/// The pack, compiled against the release shims' own `Minecraft`.
fn pack(work: &Path, inputs: &Inputs) -> PathBuf {
    let classes = work.join("classes");
    javac(
        &inputs.cp,
        &sources(&work.join("src"), &[("ct/Tasks", TASKS)]),
        &classes,
    );
    let jar = work.join("client-tasks.jar");
    let metadata = json!({"schemaVersion": 1, "id": "client-tasks", "version": "1.0.0",
        "entrypoints": {"main": ["ct.Tasks"], "client": ["ct.Tasks"]}});
    std::fs::write(&jar, mod_jar(metadata, &classes, "ct")).unwrap();
    jar
}

fn state(env: &mut JNIEnv<'_>, class: &JClass<'_>) -> String {
    let text = env
        .call_static_method(class, "state", "()Ljava/lang/String;", &[])
        .unwrap()
        .l()
        .unwrap();
    env.get_string(&JString::from(text)).unwrap().into()
}

/// The host out and back, as the mod does around every window: what it counted, and the tasks
/// it still holds.
fn hand_over(session: &mut Session) -> (Vec<(String, usize)>, usize) {
    let slot = RefCell::new(None);
    session
        .hand_over(
            |host, _, _| *slot.borrow_mut() = Some(host),
            || slot.borrow_mut().take().map(|host| (host, ())),
        )
        .unwrap()
        .expect("the host came back");
    session
        .with_host(|host| (host.unknown_host_calls(), host.pending_client_tasks()))
        .unwrap()
}

/// HotSpot permits one VM per process, so the case runs in a child of its own.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn entrypoint_tasks_stay_pending_until_one_ordered_drain() {
    const TEST: &str = "client_tasks::entrypoint_tasks_stay_pending_until_one_ordered_drain";
    const CHILD: &str = "DECAF_TEST_CLIENT_TASKS";
    let Some(inputs) = inputs() else { return };
    if std::env::var_os(CHILD).is_none() {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--include-ignored"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        // An obsolete --exact name exits successfully having run zero tests.
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "{stdout} {stderr}"
        );
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let jar = pack(work.path(), &inputs);
    let vm = Vm::create(&VmConfig::from_env(&inputs.cp).unwrap()).unwrap();
    let mut att = vm.attach().unwrap();
    // SAFETY: the environment and all local references stay on this attachment.
    let mut env = unsafe { att.raw_env() };
    let launch = embed::FabricLaunch {
        jars: &[jar.to_str().unwrap().to_owned()],
        kind: "fabric-client",
        facts: inputs.facts.to_str().unwrap(),
        resolver: &std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap(),
        game_version: Some("26.3"),
    };
    let (start, mut session) = embed::start_fabric(&mut env, &launch).unwrap();
    // The fixture checks the futures in `main`, and again in `client`.
    assert_eq!(start.ran, 2, "{:?}", start.failures);
    assert!(start.failures.is_empty(), "{:?}", start.failures);
    let class = mod_class(&mut env, "ct.Tasks");
    assert_eq!(state(&mut env, &class), WAITING);
    assert_eq!(hand_over(&mut session), (vec![], 4));
    // Nothing in Java holds `dropped`'s future: the bridge keeps its task.
    env.call_static_method("java/lang/System", "gc", "()V", &[])
        .unwrap();
    assert_eq!(state(&mut env, &class), WAITING);

    let outcomes = embed::run_client_tasks(&mut env);
    assert!(!env.exception_check().unwrap());
    assert_eq!(state(&mut env, &class), DRAINED, "{outcomes:?}");
    assert_eq!(outcomes.len(), 8, "{outcomes:?}");
    for (index, outcome) in outcomes.iter().enumerate() {
        match outcome {
            Err(why) if index == 1 => {
                assert_eq!(why, "java.lang.IllegalStateException: task threw");
            }
            Ok(run) if index != 1 => assert!(run.ran && !run.stop, "{index}: {run:?}"),
            _ => panic!("{index}: {outcomes:?}"),
        }
    }
    assert_eq!(hand_over(&mut session), (vec![], 0));

    let again = embed::run_client_tasks(&mut env);
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(state(&mut env, &class), DRAINED);
    assert_eq!(hand_over(&mut session), (vec![], 0));

    assert_eq!(session.close(&mut env), None);
    att.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    unsafe { vm.destroy() }.unwrap();
}

const NOT_RUN: &str =
    "bridge: hotspot: Minecraft.submit task not run: this command has no client tick";

fn undrained() -> Value {
    json!({"queued": 4, "ran": 0, "pending": 4,
        "reason": "this command has no client tick; the tasks' futures are still pending"})
}

/// `run` has no client tick: it reports the four tasks, counts each and is not clean.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn run_reports_the_tasks_it_cannot_drain() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let jar = pack(work.path(), &inputs);
    let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .args(["run", "--kind", "fabric-client", "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .arg(&jar)
        .output()
        .unwrap();
    let report = out
        .stdout
        .split(|&b| b == b'\n')
        .rev()
        .find_map(|line| serde_json::from_slice::<Value>(line).ok())
        .unwrap_or_else(|| {
            panic!(
                "no JSON report (exit {}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            )
        });
    assert_eq!(report["failed"], json!([]), "{report}");
    assert_eq!(report["client_tasks"], undrained(), "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        json!([[NOT_RUN, 4]]),
        "{report}"
    );
    assert_eq!(report["verdict"], "ran-hollow", "{report}");
}

/// `ticks` runs server ticks only, and says the same.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn ticks_reports_the_tasks_it_cannot_drain() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let jar = pack(work.path(), &inputs);
    // The last `--kind` wins.
    let report = ticks(&inputs, &[jar], 1, &["--kind", "fabric-client"]);
    assert_eq!(report["start"]["ran"], 2, "{report}");
    assert_eq!(report["start"]["failures"], 0, "{report}");
    assert_eq!(report["client_tasks"], undrained(), "{report}");
    assert_eq!(report["start_counted"][NOT_RUN], 4, "{report}");
}

//! lazyparse fix round: the reports' own reads of the resolved jar.
//!
//! Resolve drops the root jar's class parses. A report that needs all of a class (the
//! listener a mod registered as an object, whose method is resolved for `game_listeners` and
//! the census's event facts) parses it again from the jar on disk. A jar changed on disk by
//! then refuses that re-parse. These launches check that the refusal never crashes the
//! report: the process exits 0 with its full JSON, the verdict is `refused`, the refusal is
//! counted once under the jar key, and the facts it could not read are reported as refused.
//! Both reports (`run` and `--facts-json`), with and without an earlier refusal during the
//! entrypoints, which already poisoned the session.
//!
//! Needs the real Fabric shims: `DECAF_FABRIC_CP` (runtime classes, generated shims and
//! libraries, as `scripts/build.sh` sets `$CP_FABRIC`) and, optionally, `DECAF_FABRIC_FACTS`
//! (default `facts/fabric.txt`). Without them the test is skipped, unless
//! `DECAF_REQUIRE_MIXIN=1` says the inputs were fetched.
use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

const POISONED_BY_JAR: &str =
    "decaf: jar file changed on disk after resolve; bridge session poisoned";
const POISONED_LATER: &str = "decaf: call refused, bridge session poisoned by an earlier panic";

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn work(name: &str) -> Work {
    let dir = std::env::temp_dir().join(format!("decaf-lazyparse-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Work(dir)
}

struct Inputs {
    cp: String,
    facts: PathBuf,
}

fn inputs() -> Option<Inputs> {
    let Some(cp) = std::env::var("DECAF_FABRIC_CP").ok() else {
        assert!(
            std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(),
            "DECAF_REQUIRE_MIXIN is set but DECAF_FABRIC_CP is not; source scripts/build.sh"
        );
        eprintln!("skipped: DECAF_FABRIC_CP is unset");
        return None;
    };
    let facts = std::env::var_os("DECAF_FABRIC_FACTS").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("facts/fabric.txt"),
        PathBuf::from,
    );
    Some(Inputs { cp, facts })
}

/// The fixture mod's classes. `MyListener` is a listener object (not a lambda), padded so its
/// jar entry is kept on disk and its parse dropped after resolve: the reports resolve its
/// `onStartTick` by parsing it again.
///
/// They compile against stand-ins for Fabric API's and Minecraft's declarations (`api/`), as a
/// real mod compiles against the real ones; the generated shims the launch runs them over
/// expose static fields as accessors, which the loader rewrites the mod's field reads to.
fn compile(work: &Path) -> PathBuf {
    let api = work.join("api");
    for (name, text) in [
        (
            "net/fabricmc/fabric/api/event/Event",
            "package net.fabricmc.fabric.api.event; \
             public abstract class Event<T> { public abstract void register(T listener); }",
        ),
        (
            "net/fabricmc/fabric/api/event/lifecycle/v1/ServerTickEvents",
            "package net.fabricmc.fabric.api.event.lifecycle.v1; \
             public final class ServerTickEvents { \
                 public static final net.fabricmc.fabric.api.event.Event<StartTick> START_SERVER_TICK = null; \
                 public interface StartTick { void onStartTick(net.minecraft.server.MinecraftServer server); } \
             }",
        ),
        (
            "net/minecraft/server/MinecraftServer",
            "package net.minecraft.server; public class MinecraftServer {}",
        ),
    ] {
        let path = api.join(format!("{name}.java"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let src = work.join("src/m");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("Main.java"),
        r#"package m;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
public class Main {
    public static void listen() {
        ServerTickEvents.START_SERVER_TICK.register(new MyListener());
    }
    /** Reads the jar's own resource, which the test changes on disk after resolve. */
    public static void poison() {
        try (var in = Main.class.getResourceAsStream("/assets/lazyparse/big.txt")) {
            if (in != null) in.readAllBytes();
        } catch (Throwable caught) {}
    }
}"#,
    )
    .unwrap();
    let pad = "lazyparse listener padding ".repeat(30);
    fs::write(
        src.join("MyListener.java"),
        format!(
            r#"package m;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
public class MyListener implements ServerTickEvents.StartTick {{
    static final String PAD = "{pad}";
    @Override public void onStartTick(net.minecraft.server.MinecraftServer server) {{
        if (PAD.isEmpty()) throw new AssertionError();
    }}
}}"#
        ),
    )
    .unwrap();
    let out = work.join("classes");
    let compiled = Command::new("javac")
        .args(["--release", "21", "-nowarn", "-sourcepath"])
        .arg(&api)
        .arg("-d")
        .arg(&out)
        .arg(src.join("Main.java"))
        .arg(src.join("MyListener.java"))
        .output()
        .expect("javac");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    out
}

/// `main.jar`: the fixture classes (deflated, large enough to stay on disk) and one stored
/// resource the change below flips a byte of.
fn main_jar(classes: &Path, entrypoints: &[&str]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(
        json!({"schemaVersion":1,"id":"lazyparse","version":"1",
               "entrypoints":{"main": entrypoints}})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    for name in ["m/Main.class", "m/MyListener.class"] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&fs::read(classes.join(name)).unwrap())
            .unwrap();
    }
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("assets/lazyparse/big.txt", stored).unwrap();
    zip.write_all("lazyparse-resource ".repeat(40).as_bytes())
        .unwrap();
    zip.finish().unwrap().into_inner()
}

/// Rewrite `path` in place at the same length with one byte of its stored resource flipped
/// and its modification time moved: every disk-backed read of it is refused from here on.
fn change(path: &Path, bytes: &[u8]) {
    let mut changed = bytes.to_vec();
    let at = changed
        .windows(8)
        .rposition(|w| w == b"resource")
        .expect("the resource is stored, not deflated");
    changed[at] ^= 0x20;
    let mut file = fs::File::options().write(true).open(path).unwrap();
    file.write_all(&changed).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(7))
        .unwrap();
}

/// One `decaf-hotspot run --kind fabric` over `jar`, with `change` run once resolve has
/// finished (its private archive directory appears in `TMPDIR`) and before any entrypoint
/// (creating the JVM takes far longer). Answers the exit status and the parsed report.
fn launch_changing(
    inputs: &Inputs,
    tmp: &Path,
    jar: &Path,
    census: bool,
    change: impl FnOnce(),
) -> (std::process::ExitStatus, Value) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .env("TMPDIR", tmp)
        .args(["run", "--kind", "fabric", "--facts"])
        .arg(&inputs.facts)
        .env("DECAF_SPIKE_FACTS", "1")
        .arg("--cp")
        .arg(&inputs.cp)
        .arg(jar)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if census {
        command.arg("--facts-json");
    }
    let mut child = command.spawn().unwrap();
    let started = std::time::Instant::now();
    loop {
        let resolved = fs::read_dir(tmp)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("decaf-fabric-"));
        if resolved {
            break;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "the launch ended before resolve was seen"
        );
        assert!(started.elapsed().as_secs() < 120, "resolve never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    change();
    assert!(
        child.try_wait().unwrap().is_none(),
        "the change landed after the launch ended"
    );
    let out = child.wait_with_output().unwrap();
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
    (out.status, report)
}

/// The counted calls of either report, by key.
fn counted(report: &Value, census: bool) -> std::collections::BTreeMap<String, u64> {
    if census {
        serde_json::from_value(report["counted_calls"].clone()).unwrap()
    } else {
        report["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row[0].as_str().unwrap().to_owned(),
                    row[1].as_u64().unwrap(),
                )
            })
            .collect()
    }
}

#[test]
fn a_jar_changed_before_the_report_reads_it_refuses_the_report_not_the_process() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("report");
    let classes = compile(&work.0);
    let tmp = work.0.join("tmp");
    fs::create_dir(&tmp).unwrap();
    let jar = work.0.join("main.jar");

    // Unchanged, as a control: the listener is found and the launch is not refused.
    let bytes = main_jar(&classes, &["m.Main::listen"]);
    fs::write(&jar, &bytes).unwrap();
    let (status, report) = launch_changing(&inputs, &tmp, &jar, false, || {});
    assert!(status.success(), "{report}");
    assert_ne!(report["verdict"], "refused", "{report}");
    assert_eq!(
        report["game_listeners"]["events"]["server_tick_start"], 1,
        "{report}"
    );

    for poisoned in [false, true] {
        let entrypoints: &[&str] = if poisoned {
            &["m.Main::listen", "m.Main::poison"]
        } else {
            &["m.Main::listen"]
        };
        let bytes = main_jar(&classes, entrypoints);
        for census in [false, true] {
            let what = format!("poisoned during entrypoints: {poisoned}, census: {census}");
            fs::write(&jar, &bytes).unwrap();
            let (status, report) =
                launch_changing(&inputs, &tmp, &jar, census, || change(&jar, &bytes));
            assert!(status.success(), "{what}: exit {status}: {report}");
            assert_eq!(report["verdict"], "refused", "{what}: {report}");
            let counts = counted(&report, census);
            assert_eq!(
                counts.get(POISONED_BY_JAR),
                Some(&1),
                "{what}: one changed jar, one count: {report}"
            );
            if !poisoned {
                assert_eq!(counts.get(POISONED_LATER), None, "{what}: {report}");
            }
            // The facts the refused read was for are reported as refused, never omitted.
            let refused = if census {
                report["events"]["refused"].as_str()
            } else {
                report["game_listeners"]["refused"].as_str()
            };
            assert!(
                refused.is_some_and(|why| why.starts_with(POISONED_BY_JAR)),
                "{what}: {report}"
            );
            if census {
                assert!(
                    report["reason"]
                        .as_str()
                        .is_some_and(|why| why.starts_with(POISONED_BY_JAR)),
                    "{what}: {report}"
                );
            } else {
                assert!(report["bridge_poisoned"].is_string(), "{what}: {report}");
                assert!(report["report_refused"].is_string(), "{what}: {report}");
            }
        }
    }
}

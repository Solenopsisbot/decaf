//! Realpack-r22, class tweakers (docs/hotspot/fabric.md, "Class tweakers"): a site a mod's
//! access widener or class tweaker makes run on Fabric, which the vanilla-flagged shim surface
//! would fail, is counted or refused on HotSpot, never an error nothing records.
//!
//! The surface (`tests/class_tweakers/`):
//! - `game/` is the game as Decaf's surface has it, with vanilla access: a private static
//!   method (Jade's `GameRules.registerInteger`), a private and a final field, a protected and
//!   a final method, a package-private class, a final class, a class without the injected
//!   interface and an enum without the extended constant. Generate its facts and shim jar together
//!   with `ShimGen --full`, preserving the access flags and the field accessor index.
//! - `api/` is the game as the mod compiles against it, every tweaker row applied, as in a
//!   Fabric development environment.
//! - `mod.classtweaker` is the mod's tweaker (Fabric Loader 0.20.1's format), named by the
//!   jar's `fabric.mod.json` `accessWidener`.
//!
//! Every scenario runs twice: with the tweaker, and with the same classes but no tweaker. The
//! second run is Decaf's behaviour before r22 and pins what the first changes: the raw error,
//! or a silent wrong answer (`caught`, `enum_values`).
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

struct Surface {
    dir: PathBuf,
}

fn surface() -> &'static Surface {
    static SURFACE: OnceLock<Surface> = OnceLock::new();
    SURFACE.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("decaf-class-tweakers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        build_surface(&dir);
        Surface { dir }
    })
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/class_tweakers")
}

/// What one run of a scenario must show.
struct Expect {
    /// Sorted `unknown_host_calls`, exactly one execution per key.
    counted: &'static [&'static str],
    /// Text the single failure must contain, or None for no failed entrypoint.
    failed: Option<&'static str>,
}

const fn clean(counted: &'static [&'static str]) -> Expect {
    Expect {
        counted,
        failed: None,
    }
}

const fn fails(text: &'static str) -> Expect {
    Expect {
        counted: &[],
        failed: Some(text),
    }
}

const REGISTER: &str = "game/Rules#registerInteger(Ljava/lang/String;I)I";
const SLOT: &str = "game/Rules#SLOT:Ljava/lang/Object;";
const RULES_INIT: &str = "game/Rules#<init>()V";
const SLOT_READ: &str = "game/Rules#SLOTLjava/lang/Object;";
const LABEL: &str = "game/Rules#label:Ljava/lang/String;";
const TICK: &str = "game/Entity#tick()V";
const PEEK: &str = "game/Secret#peek()I";
const EXTRA: &str = "game/Item#extra()I";
const MODE_C: &str = "game/Mode#C:Lgame/Mode;";
const VALUES: &str = "game/Mode#values()[Lgame/Mode;";

/// Each scenario: its name, the body of `onInitialize`, the run with the tweaker, and the run
/// without it.
fn scenarios() -> Vec<(&'static str, &'static str, Expect, Expect)> {
    vec![
        // Jade's case: a private static method an `accessible method` row widens.
        (
            "widened",
            "KEPT = Rules.registerInteger(\"x\", 5);",
            clean(&[REGISTER]),
            fails("IllegalAccessError"),
        ),
        // The gap the coordinator named: a mod that catches the error ran clean on a wrong
        // answer, and nothing was counted.
        (
            "caught",
            "try { KEPT = Rules.registerInteger(\"x\", 5); } catch (IllegalAccessError e) { KEPT = e; }",
            clean(&[REGISTER]),
            clean(&[]),
        ),
        // No row widens `hidden`: Fabric fails the same way, so the error stays.
        (
            "unwidened",
            "KEPT = Rules.hidden();",
            fails("IllegalAccessError"),
            fails("IllegalAccessError"),
        ),
        (
            "mutable_put",
            "Rules.SLOT = \"x\";",
            clean(&[SLOT]),
            fails("IllegalAccessError"),
        ),
        (
            "mutable_readback",
            "Rules.SLOT = \"x\"; KEPT = Rules.SLOT;",
            clean(&[SLOT, SLOT_READ]),
            fails("IllegalAccessError"),
        ),
        (
            "private_field",
            "KEPT = new Rules().label;",
            Expect {
                counted: &[RULES_INIT, LABEL],
                failed: Some(
                    "unknown value from counted host call game/Rules#label:Ljava/lang/String; was used",
                ),
            },
            Expect {
                counted: &[RULES_INIT],
                failed: Some("IllegalAccessError"),
            },
        ),
        (
            "protected_call",
            "new Entity().tick();",
            clean(&[TICK]),
            fails("IllegalAccessError"),
        ),
        // A subclass may call a protected method only on its own kind (JVMS 4.10.1.8); on
        // another `Entity` only the widened, public method runs.
        (
            "protected_receiver",
            "new OtherSub().other(new Entity());",
            clean(&[TICK]),
            fails("VerifyError"),
        ),
        // ... and on itself it always runs: nothing to count.
        (
            "protected_own",
            "Sub s = new Sub(); s.own(); s.sup(); if (s.ticks != 2) throw new AssertionError();",
            clean(&[]),
            clean(&[]),
        ),
        (
            "final_override",
            "KEPT = new Aged();",
            fails(
                "overrides final game/Entity#age()I, which only a class tweaker makes extendable",
            ),
            fails("overrides final method"),
        ),
        (
            "final_class",
            "KEPT = new Open();",
            fails("extends final game/Sealed, which only a class tweaker makes extendable"),
            fails("final class"),
        ),
        (
            "closed_class_call",
            "KEPT = Secret.peek();",
            clean(&[PEEK]),
            fails("IllegalAccessError"),
        ),
        (
            "closed_class_new",
            "KEPT = new Secret();",
            fails("class tweaker accessible class game/Secret"),
            fails("IllegalAccessError"),
        ),
        // A call the mod compiled against the injected interface's default method, through
        // the game class: it resolves nowhere on the surface.
        (
            "injected_call",
            "KEPT = new Item().extra();",
            clean(&[EXTRA]),
            fails("NoSuchMethodError"),
        ),
        // Through the interface itself: the receiver is a game object without it.
        (
            "injected_interface",
            "Extra e = new Item(); KEPT = e.extra();",
            fails("class tweaker inject-interface fixture/Extra on game/Item"),
            fails("IncompatibleClassChangeError"),
        ),
        // A mod's own implementation passes the guard.
        (
            "injected_own",
            "Extra e = new Own(); KEPT = e.extra(); KEPT = (Extra) (Object) new Own();",
            clean(&[]),
            clean(&[]),
        ),
        (
            "enum_constant",
            "KEPT = Mode.C;",
            Expect {
                counted: &[MODE_C],
                failed: Some(
                    "unknown value from counted host call game/Mode#C:Lgame/Mode; was used",
                ),
            },
            fails("NoSuchFieldError"),
        ),
        (
            "enum_present",
            "if (Mode.A == null || Mode.A == Mode.B) throw new AssertionError();",
            clean(&[]),
            clean(&[]),
        ),
        // `values()` would miss the extended constant: a wrong answer, before r22 silent.
        (
            "enum_values",
            "Mode[] v = Mode.values(); if (v.length != 2 || v[0] != Mode.A || v[1] != Mode.B) throw new AssertionError();",
            // An array cannot carry a placeholder. The counted call refuses at return.
            Expect {
                counted: &[VALUES],
                failed: Some(
                    "unknown value from counted host call game/Mode#values()[Lgame/Mode; was used",
                ),
            },
            clean(&[]),
        ),
        // A method handle cannot be counted in place: the site refuses.
        (
            "handle",
            "Runnable r = new Entity()::tick; KEPT = r;",
            fails("class tweaker method game/Entity#tick()V"),
            fails("IllegalAccessError"),
        ),
    ]
}

#[test]
fn class_tweaker_sites_are_counted_or_refused() {
    let s = surface();
    let mut wrong = Vec::new();
    for (name, body, with, without) in scenarios() {
        for (tweaked, expect) in [(true, &with), (false, &without)] {
            let jar = mod_jar(
                s,
                name,
                body,
                tweaked.then(|| fixture().join("mod.classtweaker")),
            );
            let report = hotspot(s, &jar);
            let counted = counts(&report);
            let failed = report["failed"].as_array().unwrap();
            let ok_counts = counted == expect.counted
                && report["unknown_host_call_count"] == expect.counted.len();
            let ok_failed = match expect.failed {
                None => failed.is_empty(),
                Some(text) => failed.len() == 1 && failed[0].as_str().unwrap().contains(text),
            };
            if !ok_counts || !ok_failed {
                wrong.push(format!(
                    "{name} (tweaker: {tweaked}): counted {counted:?} ({} calls), want {:?}; failed {}, want {:?}",
                    report["unknown_host_call_count"],
                    expect.counted,
                    report["failed"],
                    expect.failed
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Knot refuses to launch a pack with a tweaker it cannot read; so does Decaf, by name.
#[test]
fn an_unreadable_class_tweaker_is_refused() {
    let s = surface();
    for (text, want) in [
        (
            "accessWidener v2 named\naccessible method game/Rules hidden ()I\n",
            "Namespace (named) does not match current runtime namespace (official)",
        ),
        (
            "accessWidener v3 official\n",
            "Invalid access widener file header",
        ),
        (
            "classTweaker v1 official\nmutable method game/Rules hidden ()I\n",
            "Malformed class tweaker line",
        ),
        (
            "classTweaker v1 official\nwidenable class game/Rules\n",
            "Unknown access type: widenable",
        ),
    ] {
        let file = s.dir.join("bad.classtweaker");
        fs::write(&file, text).unwrap();
        let jar = mod_jar(s, "unreadable", "KEPT = null;", Some(file));
        let (status, output) = hotspot_raw(s, &jar);
        assert!(
            output.contains(want),
            "{text:?} (exit {status}): want {want:?} in\n{output}"
        );
    }
}

/// The runtime, a full shim surface with vanilla access, and the widened compile-time API.
fn build_surface(work: &Path) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources: Vec<PathBuf> = walk(&root.join("java"))
        .into_iter()
        .filter(|p| {
            let text = p.to_string_lossy();
            text.ends_with(".java")
                && !text.contains("/fixtures/")
                && !text.contains("/mixin/impl/")
                && !text.contains("/logging/impl/")
        })
        .collect();
    sources.extend(
        fs::read_dir(root.join("tools/shimgen"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "java")),
    );
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("runtime"))
        .args(&sources));
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("game"))
        .args(walk(&fixture().join("game"))));
    run(Command::new("jar")
        .current_dir(work)
        .args(["cf", "game.jar", "-C", "game", "."]));
    fs::create_dir(work.join("shims")).unwrap();
    run(Command::new("java").current_dir(work).args([
        "-cp",
        "runtime",
        "decaf.rt.ShimGen",
        "--full",
        "shims",
        "game.jar",
    ]));
    // Keep the fixture bodies for these two classes. A generated Entity.tick() would
    // itself count, hiding any spurious rewrite of the legal this/super calls. The
    // field and enum probes run against the generated classes and their real accessors.
    fs::create_dir_all(work.join("runtime/game")).unwrap();
    for name in ["Entity", "Item"] {
        let file = format!("game/{name}.class");
        fs::copy(
            work.join("game").join(&file),
            work.join("runtime").join(&file),
        )
        .unwrap();
    }
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("api"))
        .args(walk(&fixture().join("api"))));
}

/// A Fabric jar whose `main` entrypoint `fixture.Mod` runs `body`, with `tweaker` as its
/// `accessWidener` when given.
fn mod_jar(s: &Surface, name: &str, body: &str, tweaker: Option<PathBuf>) -> PathBuf {
    let dir = s.dir.join(format!(
        "{name}-{}",
        if tweaker.is_some() {
            "tweaked"
        } else {
            "plain"
        }
    ));
    let _ = fs::remove_dir_all(&dir);
    let classes = dir.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let widener = match &tweaker {
        Some(file) => {
            fs::copy(file, classes.join("mod.classtweaker")).unwrap();
            r#","accessWidener":"mod.classtweaker""#
        }
        None => "",
    };
    fs::write(
        classes.join("fabric.mod.json"),
        format!(
            r#"{{"schemaVersion":1,"id":"{}","version":"1","entrypoints":{{"main":["fixture.Mod"]}}{widener}}}"#,
            name.replace('_', "-")
        ),
    )
    .unwrap();
    let src = dir.join("src/fixture");
    let mut files = vec![write(
        &src.join("Mod.java"),
        &format!(
            r#"package fixture;
import game.*;
public class Mod {{
    static Object KEPT;
    public void onInitialize() {{ {body} }}
}}"#
        ),
    )];
    for (file, text) in [
        (
            // The verifier checks the whole class, even when only own() or sup() is called.
            "OtherSub.java",
            "package fixture; public class OtherSub extends game.Entity { void other(game.Entity e) { e.tick(); } }",
        ),
        (
            "Sub.java",
            r#"package fixture;
public class Sub extends game.Entity {
    void own() { tick(); }
    void sup() { super.tick(); }
}"#,
        ),
        (
            "Aged.java",
            "package fixture;\npublic class Aged extends game.Entity { public int age() { return 1; } }",
        ),
        (
            "Open.java",
            "package fixture;\npublic class Open extends game.Sealed {}",
        ),
        (
            "Own.java",
            "package fixture;\npublic class Own implements Extra {}",
        ),
    ] {
        files.push(write(&src.join(file), text));
    }
    files.push(fixture().join("api/fixture/Extra.java"));
    run(Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(s.dir.join("api"))
        .arg("-d")
        .arg(&classes)
        .args(&files));
    let jar = dir.join(format!("{name}.jar"));
    run(Command::new("jar")
        .arg("cf")
        .arg(&jar)
        .arg("-C")
        .arg(&classes)
        .arg("."));
    jar
}

fn command(s: &Surface, jar: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .current_dir(&s.dir)
        .args(["run", "--kind", "main", "--facts"])
        .arg("shims/facts.txt")
        .args(["--cp", "runtime:shims/shims.jar"])
        .env("DECAF_JVM_OPTS", "-Ddecaf.rewrite.cache=off")
        .arg(jar);
    command
}

/// `decaf-hotspot run`'s report for the jar's `main` entrypoints.
fn hotspot(s: &Surface, jar: &Path) -> Value {
    let mut command = command(s, jar);
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: Value = stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| {
            panic!(
                "{command:?}: {stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    assert!(output.status.success(), "{command:?}: {report}");
    report
}

/// The run's exit status and everything it printed, for a launch that may not report.
fn hotspot_raw(s: &Surface, jar: &Path) -> (std::process::ExitStatus, String) {
    let output = command(s, jar).output().unwrap();
    (
        output.status,
        format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

fn counts(report: &Value) -> Vec<String> {
    let mut out: Vec<String> = report["unknown_host_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].as_str().unwrap().to_owned())
        .collect();
    out.sort();
    out
}

fn write(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.to_path_buf()
}

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}

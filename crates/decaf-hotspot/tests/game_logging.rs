//! The game's logging, bound as the real launchers bind it (docs/hotspot/sandbox.md, "Game
//! logging"). `decaf.rt.logging.GameLogging` installs one of four configurations; here each runs
//! in a plain JVM and answers every row of `tests/logging/LogRows.java` exactly as the real
//! game did. The expected rows are the real game's, captured by `tests/logging/oracle/oracle.sh`:
//! a mod on the real Fabric 26.3 server (`SERVER`), a mod on the real NeoForge 26.3.0.101 server
//! (`FML_SERVER`), and the launcher's client configuration (`CLIENT`; `FML_CLIENT` adds FML's
//! marker link to it). The same probe runs as a
//! Decaf mod in `tests/mixin.rs` (Fabric) and `tests/neoforge.rs`.
//!
//! Needs the logging jars `scripts/fetch_logging.sh` puts in `scratch/libs` (`DECAF_MIXIN_LIBS`
//! names another directory). Without them these tests say so and pass; `DECAF_REQUIRE_MIXIN=1`
//! fails instead.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The logging jars Minecraft 26.3 ships (scripts/fetch_logging.sh).
const LOGGING_JARS: [&str; 4] = [
    "log4j-api-2.26.0.jar",
    "log4j-core-2.26.0.jar",
    "log4j-slf4j2-impl-2.26.0.jar",
    "slf4j-api-2.0.17.jar",
];

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn logging_jars() -> Option<Vec<PathBuf>> {
    let dir = std::env::var_os("DECAF_MIXIN_LIBS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scratch/libs"));
    let jars: Vec<PathBuf> = LOGGING_JARS.iter().map(|name| dir.join(name)).collect();
    if jars.iter().any(|jar| !jar.is_file()) {
        let note = format!(
            "game logging tests skipped: no logging jars in {} (run scripts/fetch_logging.sh)",
            dir.display()
        );
        assert!(std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(), "{note}");
        eprintln!("{note}");
        return None;
    }
    Some(jars)
}

/// `GameLogging`, its binding, the probe and the harness, compiled against the logging jars.
fn compile(name: &str, jars: &[PathBuf]) -> (Work, String) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let work =
        Work(std::env::temp_dir().join(format!("decaf-logging-{name}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let jars_cp = std::env::join_paths(jars).unwrap().into_string().unwrap();
    let rt = root.join("java/decaf/rt/logging");
    let tests = root.join("tests/logging");
    let out = Command::new("javac")
        .args(["--release", "25", "-nowarn", "-cp", &jars_cp, "-d"])
        .arg(&classes)
        .arg(rt.join("GameLogging.java"))
        .arg(rt.join("impl/Log4jBinding.java"))
        .args(["LogRows.java", "Harness.java"].map(|f| tests.join(f)))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let cp = std::env::join_paths(std::iter::once(&classes).chain(jars))
        .unwrap()
        .into_string()
        .unwrap();
    (work, cp)
}

fn harness(cp: &str, args: &[&str]) -> (String, String) {
    let out = Command::new("java")
        .args(["-cp", cp, "probe.Harness"])
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{stdout}{stderr}");
    (stdout, stderr)
}

/// Every row, including each marker filter, level, appender's formatting count and throwable
/// rendering, is the real game's for each launcher configuration; nothing reaches stderr.
#[test]
fn game_logging_answers_as_the_real_launchers() {
    let Some(jars) = logging_jars() else {
        return;
    };
    let (_work, cp) = compile("rows", &jars);
    let oracle = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/logging");
    for (config, file) in [
        ("SERVER", "fabric-server.txt"),
        ("FML_SERVER", "neoforge-server.txt"),
        ("CLIENT", "client.txt"),
        ("FML_CLIENT", "client.txt"),
    ] {
        let mut expected = fs::read_to_string(oracle.join(file)).unwrap();
        if config == "FML_CLIENT" {
            // A NeoForge client is the launcher's client configuration (FML keeps a configuration
            // the launcher set) with FML's marker link, which FML's own classes make before any
            // mod on either side (Log4jBinding#fmlMarkers has the bytecode evidence). No client
            // oracle boots NeoForge, so the expected rows are client.txt's with the one row the
            // link changes; the client configuration has no FORGEMOD filter, so no other row moves.
            let unlinked = "link.log4j.FORGEMOD=FORGEMOD\n";
            assert!(expected.contains(unlinked));
            expected = expected.replace(unlinked, "link.log4j.FORGEMOD=FORGEMOD[ LOADING ]\n");
        }
        let (rows, stderr) = harness(&cp, &[config]);
        assert_eq!(stderr, "", "{config}");
        assert_eq!(rows, expected, "{config}: rows differ from {file}");
    }
}

/// Whatever the game's appenders print (console, log files, the server GUI's queue), Decaf's
/// print nowhere: every level, through slf4j and Log4j, with throwables and markers.
#[test]
fn game_logging_prints_nothing() {
    let Some(jars) = logging_jars() else {
        return;
    };
    let (_work, cp) = compile("quiet", &jars);
    for config in ["SERVER", "FML_SERVER", "CLIENT", "FML_CLIENT"] {
        let (stdout, stderr) = harness(&cp, &[config, "loud"]);
        assert_eq!(stdout, "", "{config}");
        assert_eq!(stderr, "", "{config}");
    }
}

/// `GameLogging.binding()` exempts ONLY the thread running `GameLogging.install()` from
/// `NameLookups` while binding is active, clears on both normal return and exception, and never
/// exempts concurrent threads.
#[test]
fn binding_exempts_only_the_installing_thread_during_install() {
    use decaf_hotspot::threads_test_support as rt;

    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let classes = tmp.path().join("classes");
    let runtime = rt::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/EmptyProbe.java",
        "package decaf.rt; final class EmptyProbe {}",
    );
    let write = |rel: &str, body: &str| {
        let p = src.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        p
    };
    let mut files = vec![
        write(
            "decaf/rt/Refused.java",
            "package decaf.rt; public final class Refused extends Error { public Refused(String msg) { super(msg); } }",
        ),
        write(
            "decaf/rt/Bridge.java",
            "package decaf.rt; public final class Bridge { public static Refused refuse(String msg) { return new Refused(msg); } }",
        ),
        write(
            "org/slf4j/LoggerFactory.java",
            "package org.slf4j; public class LoggerFactory {}",
        ),
        write(
            "org/apache/logging/log4j/LogManager.java",
            "package org.apache.logging.log4j; public class LogManager {}",
        ),
        write(
            "org/apache/logging/log4j/core/LoggerContext.java",
            "package org.apache.logging.log4j.core; public class LoggerContext {}",
        ),
        write(
            "org/apache/logging/slf4j/SLF4JServiceProvider.java",
            "package org.apache.logging.slf4j; public class SLF4JServiceProvider {}",
        ),
    ];
    files.push(write(
        "decaf/rt/logging/impl/Log4jBinding.java",
        r#"package decaf.rt.logging.impl;
import decaf.rt.Refused;
import decaf.rt.logging.GameLogging;
import java.net.InetAddress;
import java.net.UnknownHostException;
public final class Log4jBinding {
    public static boolean shouldThrow;
    public static void bind(String config) throws Exception {
        if (!GameLogging.binding()) throw new AssertionError("binding() false on installing thread");
        // On the installing thread, NameLookups permits the lookup to reach the JDK resolver
        // (which throws UnknownHostException for an RFC 6761 .invalid name, NOT decaf.rt.Refused).
        try {
            InetAddress.getByName("binder.test.invalid");
            throw new AssertionError("unexpected resolution");
        } catch (UnknownHostException expected) {
            // Allowed through NameLookups.
        }
        // Negative twin: a concurrent thread is NOT exempt during install().
        Throwable[] otherErr = new Throwable[1];
        Thread other = new Thread(() -> {
            try {
                if (GameLogging.binding()) throw new AssertionError("binding() true on other thread");
                try {
                    InetAddress.getByName("other.test.invalid");
                    throw new AssertionError("other thread lookup not refused");
                } catch (Refused expected) {
                    // Expected refusal.
                }
            } catch (Throwable t) {
                otherErr[0] = t;
            }
        });
        other.start();
        other.join();
        if (otherErr[0] != null) throw new AssertionError("other thread", otherErr[0]);
        if (shouldThrow) throw new RuntimeException("simulated bind failure");
    }
}"#,
    ));
    files.push(write(
        "decaf/rt/sandbox/BindingProbe.java",
        r#"package decaf.rt.sandbox;
import decaf.rt.Refused;
import decaf.rt.logging.GameLogging;
import decaf.rt.logging.impl.Log4jBinding;
import java.net.InetAddress;
public final class BindingProbe {
    private static void assertRefused(String phase) throws Exception {
        if (GameLogging.binding()) throw new AssertionError(phase + ": binding() true");
        try {
            InetAddress.getByName(phase + ".test.invalid");
            throw new AssertionError(phase + ": lookup did not refuse");
        } catch (Refused expected) {
            // Expected.
        }
    }
    public static void main(String[] args) throws Exception {
        boolean throwMode = args.length > 0 && args[0].equals("throw");
        Log4jBinding.shouldThrow = throwMode;
        NameLookups.install();
        if (!NameLookups.installed()) throw new AssertionError("NameLookups not installed");
        if (Offline.names()) throw new AssertionError("expected network-present test process");
        assertRefused("before");
        if (throwMode) {
            boolean threw = false;
            try {
                GameLogging.install("SERVER");
            } catch (IllegalStateException expected) {
                threw = expected.getCause() != null
                        && "simulated bind failure".equals(expected.getCause().getMessage());
            }
            if (!threw) throw new AssertionError("expected IllegalStateException wrapping bind failure");
        } else {
            GameLogging.install("SERVER");
        }
        assertRefused("after");
        System.out.println("binding checked " + (throwMode ? "throw" : "normal"));
    }
}"#,
    ));
    fs::create_dir_all(&classes).unwrap();
    let compiled = Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(&runtime)
        .arg("-d")
        .arg(&classes)
        .args(&files)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let cp = format!("{}:{}", classes.display(), runtime.display());
    for mode in ["normal", "throw"] {
        let out = Command::new("java")
            .args(["-cp", &cp, "decaf.rt.sandbox.BindingProbe", mode])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "mode={mode}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!("binding checked {mode}")
        );
    }
}

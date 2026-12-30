//! realpack-r7/r8/r9: a jar mod's roots on HotSpot against the real Fabric Loader 0.20.1
//! (`docs/hotspot/fabric.md`, "Mod roots"), in the install Decaf presents: the game at
//! `/horizon/game`, mods in `/horizon/game/mods`.
//!
//! 1. `tests/roots/RootsOracle.java` builds, with the real loader's own classes, the containers
//!    Fabric builds for a jar in `/horizon/game/mods` and for its Jar-in-Jar mod (extracted, as Fabric
//!    does, to `/horizon/game/.fabric/processedMods/<Fabric's name>`), in a copy of that install
//!    under a host directory it then cuts out of every line. It renders each container's roots
//!    with `tests/roots/RootLines.java`: `getRootPaths`, `getRootPath`, the file system and its
//!    text (`toString`, concatenation), `Path#toUri`, `findPath` and `getPath` of a list of
//!    names, and the JDK's `Files` calls over what they answer, reads and (refused) writes. Its
//!    output must be `tests/roots/expected.txt`, which pins what the loader and the JDK say.
//! 2. A probe mod renders the same lines on HotSpot for itself and its nested mod and throws if
//!    they differ. It also gathers the text of every channel that could name a mod jar without
//!    being counted (the lines above, its origin's `toString`, a `getResource` URL, an
//!    exception message, `toRealPath`/`toAbsolutePath`, its class loader's `toString`, the game
//!    folders) and throws if any holds a host path (the test's work folder, the temp folder,
//!    Decaf's private archive copies). The launch must be `ran-clean` with nothing counted.
//! 3. `probe.Counted` takes what stays counted: the file system's `provider`, `getFileStore`
//!    over a jar path, `Class#getProtectionDomain` on a parent shim,
//!    a nested origin's `getPaths`, a `null` name, a `Files` call that
//!    leaves the archive (a copy to a default file-system path), a default path's
//!    `getFileSystem` and `Files.probeContentType` (the host's type detectors). The launch must
//!    count exactly those; the mod's own directory stream runs its own code, uncounted. Since
//!    r9 also `getFileStores`, `close`, `getCodeSourcePaths`, a default path's `toUri`, and the
//!    time and attribute calls over a jar path (`getLastModifiedTime`, `readAttributes`,
//!    `getAttribute`, `getPosixFilePermissions`, `walkFileTree`, `find`). Since wave-1220 P2 the
//!    built-in containers' `findPath` answers (the probe pins the answers: the game jar's names,
//!    the loader jar's bytes, an absent `java.home` name); what stays counted on them is the loader
//!    jar root's `toUri` and `getFileSystem` (the launcher decides where that jar lies) and a read
//!    of the game jar's bytes (only its names are committed).
//! 4. realpack-r9: one launch per operation (a `roots_op_<name>` marker mod picks it in `Ops`)
//!    on the presented install's own files from the default file system: the root jar's
//!    `/horizon/game/mods/<file>`, the nested jar's `processedMods` path and that folder, read,
//!    probed, created and listed. Each must be counted, never answered "absent" or written.
//! 5. realpack-r9: under `TZ=UTC` and `TZ=America/New_York`, the uncounted answers over the jar
//!    are the same text, and the time and attribute calls are counted alike.
//!
//! The probe's file name holds a space, `é` and `%`, so the pin covers `toUri`'s quoting.
//! `a_second_launch_in_the_jvm_reads_its_own_jar` checks that a launch's reset closes the
//! previous launch's jar file systems.
//!
//! The oracle reads only the jar's `fabric.mod.json`, `assets/` and the nested jar, so it runs
//! over a jar holding those alone (the probe's classes embed its output); the nested jar's
//! bytes, and so Fabric's name for its copy, are the same in both.
//!
//! `DECAF_ROOTS_ORACLE_OUT=<file>` writes the oracle's output there (to refresh the pin).
//!
//! Inputs as `tests/fabric_modmeta.rs` (skipped without them, failed with
//! `DECAF_REQUIRE_MODMETA=1`): `DECAF_FABRIC_LOADER_JAR`, `DECAF_MODMETA_SHIMS`,
//! `DECAF_FABRIC_CP`. Run under `unshare -rn` (the gate does): the oracle starts loader code.
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

const ROOTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roots");

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Inputs {
    loader: PathBuf,
    facts: PathBuf,
    cp: String,
}

/// The same inputs as `fabric_modmeta.rs`: a production Fabric shim release in place of the
/// build's generated shim jar.
fn inputs() -> Option<Inputs> {
    let loader = std::env::var_os("DECAF_FABRIC_LOADER_JAR");
    let shims = std::env::var_os("DECAF_MODMETA_SHIMS");
    let cp = std::env::var("DECAF_FABRIC_CP").ok();
    let (Some(loader), Some(shims), Some(cp)) = (loader, shims, cp) else {
        assert!(
            std::env::var_os("DECAF_REQUIRE_MODMETA").is_none(),
            "DECAF_REQUIRE_MODMETA is set but DECAF_FABRIC_LOADER_JAR, DECAF_MODMETA_SHIMS or \
             DECAF_FABRIC_CP is not"
        );
        eprintln!(
            "skipped: needs DECAF_FABRIC_LOADER_JAR, DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP"
        );
        return None;
    };
    let shims = PathBuf::from(shims);
    let release = shims.join("shims.jar");
    // The build's own shim jar swapped for the release's in its place (realpack-r20): Decaf's
    // runtime classes stay ahead of every shim, since the release has a stub of the Mixin
    // service's name (`MixinServiceKnot`) and Decaf's own must be the one found.
    let release_jar = release.to_str().unwrap().to_owned();
    let cp = cp
        .split(':')
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            if entry.ends_with("shims-fabric.jar") {
                release_jar.clone()
            } else {
                entry.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(":");
    assert!(
        cp.split(':').any(|entry| entry == release_jar),
        "the build's class path has no shims-fabric.jar to swap: {cp}"
    );
    Some(Inputs {
        loader: PathBuf::from(loader),
        facts: shims.join("facts.txt"),
        cp,
    })
}

fn javac(args: &[&str], sources: &[PathBuf], out: &Path) {
    let compiled = Command::new("javac")
        .args(["--release", "21", "-nowarn", "-d"])
        .arg(out)
        .args(args)
        .args(sources)
        .output()
        .expect("javac");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

fn jar(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A client launch over `jars`, given the verified client jar.
fn launch_client(inputs: &Inputs, client: &Path, jars: &[PathBuf]) -> Value {
    let mut args: Vec<PathBuf> = ["--fabric-production-client", "--fabric-client-version-jar"]
        .map(PathBuf::from)
        .into();
    args.push(client.to_owned());
    args.extend_from_slice(jars);
    launch_env(inputs, "fabric-client", &args, &[])
}

/// One `decaf-hotspot run` over `jars`: the parsed report.
fn launch(inputs: &Inputs, kind: &str, jars: &[PathBuf]) -> Value {
    launch_env(inputs, kind, jars, &[])
}

/// [`launch`] with `env` set too. Every launch runs in a UTF-8 locale, as a player's game does:
/// the probe jar's name is not ASCII, and the JVM's file names follow the locale.
fn launch_env(inputs: &Inputs, kind: &str, jars: &[PathBuf], env: &[(&str, &str)]) -> Value {
    let command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    launch_command(command, inputs, kind, jars, env)
}

/// [`launch`] in a process without a network. `None` where the kernel gives no user namespace.
fn launch_alone(inputs: &Inputs, kind: &str, jars: &[PathBuf]) -> Option<Value> {
    let unshared = |program: &str| {
        let mut command = Command::new("unshare");
        command.args(["-rn", program]);
        command
    };
    let works = unshared("true").status().is_ok_and(|s| s.success());
    let driver = env!("CARGO_BIN_EXE_decaf-hotspot");
    works.then(|| launch_command(unshared(driver), inputs, kind, jars, &[]))
}

fn launch_command(
    mut command: Command,
    inputs: &Inputs,
    kind: &str,
    jars: &[PathBuf],
    env: &[(&str, &str)],
) -> Value {
    let out = command
        .args(["run", "--kind", kind, "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .args(jars)
        .env("LC_ALL", "C.UTF-8")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    out.stdout
        .split(|&b| b == b'\n')
        .rev()
        .find_map(|line| serde_json::from_slice::<Value>(line).ok())
        .unwrap_or_else(|| {
            panic!(
                "no JSON report (exit {}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            )
        })
}

fn counted(report: &Value) -> BTreeMap<String, u64> {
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

/// The ASM jars (`asm-*.jar`) of class path `cp`, a `dir/*` entry listed out.
fn asm_jars(cp: &str) -> Vec<String> {
    let mut jars = Vec::new();
    for entry in cp.split(':').filter(|entry| !entry.is_empty()) {
        let files: Vec<PathBuf> = match entry.strip_suffix("/*") {
            Some(dir) => fs::read_dir(dir)
                .map(|dir| dir.flatten().map(|e| e.path()).collect())
                .unwrap_or_default(),
            None => vec![PathBuf::from(entry)],
        };
        for file in files {
            let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with("asm") && name.ends_with(".jar") {
                jars.push(file.to_str().unwrap().to_owned());
            }
        }
    }
    jars.sort();
    jars
}

/// A Fabric Loader log line: `[hh:mm:ss] [LEVEL] ...`.
fn is_loader_log(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() > 11 && b[0] == b'[' && b[3] == b':' && b[6] == b':' && b[9] == b']'
}

/// The probe jar's file name: a space, a non-ASCII letter and a `%`, each of which `toUri`
/// quotes or keeps in its own way.
const PROBE_FILE: &str = "roots probe café 100%.jar";

const PROBE_JSON: &str = r#"{"schemaVersion":1,"id":"roots_probe","version":"1.0.0","entrypoints":{"main":["probe.Probe"],"server":["probe.Counted"]},"jars":[{"file":"META-INF/jars/rootslib.jar"}]}"#;
const LIB_JSON: &str = r#"{"schemaVersion":1,"id":"roots_lib","version":"1.0.0"}"#;

/// The probe's `assets/` entries, which the oracle's jar holds too, in the same order. The
/// order is deliberately not sorted (realpack-r10, F2): zipfs lists siblings in an order of its
/// own (reverse central-directory order), which `RootLines` renders unsorted.
fn probe_assets() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("assets/roots/zeta.txt", b"z".to_vec()),
        (
            "assets/roots/lang/en_us.json",
            b"{\n  \"roots.hello\": \"Hello\"\n}\n".to_vec(),
        ),
        ("assets/roots/alpha.txt", b"a".to_vec()),
        ("assets/roots/mid/q.txt", b"q".to_vec()),
        ("assets/roots/textures/x.png", b"PNG".to_vec()),
        ("assets/roots/Beta.txt", b"B".to_vec()),
    ]
}

#[test]
fn source_urls_match_knot_for_root_and_extracted_jar() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let root = work.path();
    let loader = inputs.loader.to_str().unwrap();
    let classes = root.join("classes");
    let oracle = root.join("oracle");
    let fixture = Path::new(ROOTS);
    javac(&[], &[fixture.join("SourceRoutes.java")], &classes);
    javac(
        &["-cp", loader],
        &[
            fixture.join("RootsOracle.java"),
            fixture.join("RootLines.java"),
        ],
        &oracle,
    );
    let bytes = |entry: &str| fs::read(classes.join(entry)).unwrap();
    let nested = jar(&[
        ("fabric.mod.json", LIB_JSON.as_bytes().to_vec()),
        ("probe/Nested.class", bytes("probe/Nested.class")),
        ("roots-order.txt", b"nested".to_vec()),
        (
            "META-INF/MANIFEST.MF",
            b"Manifest-Version: 1.0\r\nImplementation-Title: Nested\r\n\r\n".to_vec(),
        ),
    ]);
    let mut entries = vec![
        ("fabric.mod.json", PROBE_JSON.as_bytes().to_vec()),
        ("META-INF/jars/rootslib.jar", nested),
        (
            "probe/SourceRoutes.class",
            bytes("probe/SourceRoutes.class"),
        ),
        ("probe/Sibling.class", bytes("probe/Sibling.class")),
        ("roots-order.txt", b"root".to_vec()),
        (
            "META-INF/MANIFEST.MF",
            b"Manifest-Version: 1.0\r\nImplementation-Title: SourceRoutes\r\n\r\n".to_vec(),
        ),
    ];
    let staging = root.join("staging");
    fs::create_dir(&staging).unwrap();
    let probe = staging.join(PROBE_FILE);
    fs::write(&probe, jar(&entries)).unwrap();
    let asm = asm_jars(&inputs.cp).join(":");
    let out = Command::new("java")
        .args([
            "-cp",
            &format!("{}:{loader}:{asm}", oracle.display()),
            "RootsOracle",
        ])
        .arg(root)
        .args([
            "roots_probe",
            PROBE_FILE,
            "roots_lib",
            "META-INF/jars/rootslib.jar",
            "probe.SourceRoutes",
        ])
        .env("LC_ALL", "C.UTF-8")
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let output = String::from_utf8(out.stdout).unwrap();
    let expected = output
        .lines()
        .find_map(|s| s.strip_prefix("KNOT "))
        .unwrap();
    eprintln!("KNOT {expected}");
    assert!(expected.contains("file:/horizon/game/mods/roots%20probe%20caf%C3%A9%20100%25.jar"));
    assert!(expected.contains("jar:file:/horizon/game/.fabric/processedMods/roots_lib-"));
    let main = root.join("Probe.java");
    fs::write(
        &main,
        format!(
            r#"package probe;
public class Probe implements net.fabricmc.api.ModInitializer {{
    public void onInitialize() {{
        try {{
            String actual = SourceRoutes.render();
            if (!actual.equals({expected:?})) throw new AssertionError(actual);
        }} catch (Throwable e) {{ throw new AssertionError(e); }}
    }}
}}"#
        ),
    )
    .unwrap();
    let negative = root.join("Counted.java");
    fs::write(
        &negative,
        r#"package probe;
public class Counted implements net.fabricmc.api.DedicatedServerModInitializer {
    @SuppressWarnings("deprecation")
    public void onInitializeServer() {
        manifest("jar:file:/horizon/game/mods/missing.jar!/probe/Counted.class");
        manifest("http://127.0.0.1:9/");
        String own = Counted.class.getResource("Counted.class").toString();
        manifest(own.replace("Counted.class", "Missing.class"));
        try {
            Counted.class.getResource("Counted.class").openStream();
            new java.net.URL("jar:file:/horizon/game/mods/missing.jar!/META-INF/MANIFEST.MF");
            throw new AssertionError("foreign URL accepted");
        } catch (java.io.IOException e) { throw new AssertionError(e); }
    }
    /** None of these may answer: another jar, another protocol, and an entry the jar lacks. */
    private static void manifest(String url) {
        String answer;
        try {
            answer = ((java.net.JarURLConnection) java.net.URI.create(url).toURL().openConnection())
                    .getManifest().getMainAttributes().getValue("Implementation-Title");
        } catch (Throwable refused) {
            return;
        }
        throw new AssertionError("answered " + answer);
    }
}"#,
    )
    .unwrap();
    javac(
        &["-cp", &format!("{loader}:{}", classes.display())],
        &[main, negative],
        &classes,
    );
    entries.push(("probe/Probe.class", bytes("probe/Probe.class")));
    entries.push(("probe/Counted.class", bytes("probe/Counted.class")));
    fs::write(&probe, jar(&entries)).unwrap();
    let report = launch(&inputs, "main", std::slice::from_ref(&probe));
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    let report = launch(&inputs, "server", std::slice::from_ref(&probe));
    assert_eq!(
        counted(&report).get("java/net/URL#openStream()Ljava/io/InputStream;"),
        Some(&1),
        "{report}"
    );
    assert_eq!(
        counted(&report).get("java/net/URL#openConnection()Ljava/net/URLConnection;"),
        Some(&2),
        "{report}"
    );
    assert_eq!(
        counted(&report).get("java/net/JarURLConnection#getManifest()Ljava/util/jar/Manifest;"),
        Some(&1),
        "{report}"
    );
    assert!(
        report["bridge_refusals"]
            .to_string()
            .contains("java/net/URL#<init>(Ljava/lang/String;)V"),
        "{report}"
    );
    // Two selected files with the same basename cannot both be presented
    // under mods/. The domain must refuse before a private host URL escapes.
    let collision = root.join(PROBE_FILE);
    fs::write(
        &collision,
        jar(&[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"other_root","version":"1.0.0"}"#.to_vec(),
        )]),
    )
    .unwrap();
    let report = launch(&inputs, "main", &[probe, collision]);
    assert!(
        report["bridge_refusals"]
            .to_string()
            .contains("no exact Fabric code source for probe.Sibling"),
        "{report}"
    );
}

/// docs/hotspot/sandbox.md, "Ephemeral ports" and "Secure randomness". Both answers differ on
/// every launch of the game too, so the probe checks what holds on all of them, and the report
/// names each source and the entrypoint that drew from it. The server entrypoint holds the calls
/// next to them that must stay counted or refused. With a network the port refuses: anyone who
/// reaches the machine could connect to it.
#[test]
fn ephemeral_ports_and_secure_draws_are_the_jdks_own() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let root = work.path();
    let classes = root.join("classes");
    let main = root.join("Probe.java");
    fs::write(
        &main,
        r#"package probe;
import java.net.ServerSocket;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.Random;
public class Probe implements net.fabricmc.api.ModInitializer {
    interface Open { ServerSocket at(int port) throws java.io.IOException; }
    private static void check(boolean value) { if (!value) throw new AssertionError(); }
    public void onInitialize() {
        try {
            ServerSocket first = new ServerSocket(0);
            Open open = ServerSocket::new;
            try (ServerSocket second = open.at(0)) {
                int a = first.getLocalPort(), b = second.getLocalPort();
                check(a > 0 && a < 65536 && b > 0 && b < 65536 && a != b);
                check(first.isBound() && !first.isClosed());
            }
            first.close();
            check(first.isClosed() && first.isBound());
            SecureRandom random = new SecureRandom();
            byte[] x = new byte[32], y = new byte[32];
            random.nextBytes(x);
            new SecureRandom().nextBytes(y);
            check(!Arrays.equals(x, y) && !Arrays.equals(x, new byte[32]));
            int small = random.nextInt(7);
            check(small >= 0 && small < 7);
            Random general = random;
            check(general.nextLong() != general.nextLong());
            check(!java.util.UUID.randomUUID().equals(java.util.UUID.randomUUID()));
        } catch (java.io.IOException e) { throw new AssertionError(e); }
    }
}"#,
    )
    .unwrap();
    let negative = root.join("Counted.java");
    fs::write(
        &negative,
        r#"package probe;
import java.net.ServerSocket;
import java.security.SecureRandom;
public class Counted implements net.fabricmc.api.DedicatedServerModInitializer {
    interface Call { Object run() throws Throwable; }
    static final class Port extends ServerSocket {
        Port() throws java.io.IOException { super(0); }
    }
    static final class Fixed extends SecureRandom {
        @Override public void nextBytes(byte[] out) {}
    }
    /** Runs a call that must not answer. A counted void call returns. */
    private static void stopped(Call call) {
        Object answer;
        try { answer = String.valueOf(call.run()); } catch (Throwable refused) { return; }
        throw new AssertionError("answered " + answer);
    }
    public void onInitializeServer() {
        stopped(() -> new ServerSocket(25599));
        stopped(() -> new ServerSocket(0, 1));
        stopped(Port::new);
        stopped(Fixed::new);
        stopped(() -> new SecureRandom(new byte[] {1}));
        try (ServerSocket socket = new ServerSocket(0)) {
            stopped(socket::accept);
        } catch (java.io.IOException e) { throw new AssertionError(e); }
        new SecureRandom().setSeed(1L);
        ((java.util.Random) new SecureRandom()).setSeed(1L);
    }
}"#,
    )
    .unwrap();
    javac(
        &["-cp", inputs.loader.to_str().unwrap()],
        &[main, negative],
        &classes,
    );
    let mut entries = vec![(
        "fabric.mod.json",
        PROBE_JSON
            .replace(r#","jars":[{"file":"META-INF/jars/rootslib.jar"}]"#, "")
            .into_bytes(),
    )];
    for name in [
        "probe/Probe.class",
        "probe/Probe$Open.class",
        "probe/Counted.class",
        "probe/Counted$Call.class",
        "probe/Counted$Port.class",
        "probe/Counted$Fixed.class",
    ] {
        entries.push((name, fs::read(classes.join(name)).unwrap()));
    }
    let probe = root.join("effects.jar");
    fs::write(&probe, jar(&entries)).unwrap();
    let probe = std::slice::from_ref(&probe);
    let port = "java/net/ServerSocket#<init>(I)V";
    if fs::read_to_string("/proc/net/fib_trie").is_ok_and(|t| !t.trim().is_empty()) {
        let report = launch(&inputs, "main", probe);
        let refused = &report["bridge_refusals"];
        assert_eq!(refused, &serde_json::json!([port]), "{report}");
        assert_eq!(report["random_sources"], serde_json::json!([]), "{report}");
    }
    let Some(report) = launch_alone(&inputs, "main", probe) else {
        eprintln!("no user namespaces here: the answers without a network were not checked");
        return;
    };
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");
    let by = "main probe.Probe";
    assert_eq!(
        report["random_sources"],
        serde_json::json!([
            {"source": port, "by": by, "uses": 2},
            {"source": "java/security/SecureRandom#<init>()V", "by": by, "uses": 2},
            {"source": "java/util/UUID#randomUUID()Ljava/util/UUID;", "by": by, "uses": 2},
        ]),
        "{report}"
    );

    // The stage reports the first refusal even when the mod catches it.
    let report = launch_alone(&inputs, "server", probe).unwrap();
    let calls = counted(&report);
    for call in [
        "java/net/ServerSocket#accept()Ljava/net/Socket;",
        "java/security/SecureRandom#setSeed(J)V",
        "java/util/Random#setSeed(J)V",
    ] {
        assert_eq!(calls.get(call), Some(&1), "{call}: {report}");
    }
    // One per call, in order: none of them answered.
    assert_eq!(
        report["bridge_refusals"],
        serde_json::json!([
            "java/net/ServerSocket#<init>(I)V",
            "java/net/ServerSocket#<init>(II)V",
            "java/net/ServerSocket#<init>(I)V",
            "java/security/SecureRandom#<init>()V",
            "java/security/SecureRandom#<init>([B)V",
            "java/net/ServerSocket#accept()Ljava/net/Socket;: unknown value from counted host call java/net/ServerSocket#accept()Ljava/net/Socket; was used",
        ]),
        "{report}"
    );
}

#[test]
fn a_jar_mods_roots_are_the_real_loaders_zip_file_system() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = Work(std::env::temp_dir().join(format!("decaf-roots-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    let mods = work.0.join("mods");
    fs::create_dir_all(&mods).unwrap();
    let mods = fs::canonicalize(&mods).unwrap();
    let loader = inputs.loader.to_str().unwrap();

    // The nested mod, and the oracle's copy of the probe (its document, `assets/` and the
    // nested jar only) where the presented install keeps it.
    let lib = jar(&[
        ("fabric.mod.json", LIB_JSON.as_bytes().to_vec()),
        (
            "assets/roots/lang/en_us.json",
            br#"{"roots.lib": "Lib"}"#.to_vec(),
        ),
    ]);
    let install = work.0.join("install");
    // realpack-r12: the oracle copies the jar into the mods folder the real loader names.
    fs::create_dir_all(install.join("staging")).unwrap();
    let install = fs::canonicalize(&install).unwrap();
    // The oracle cuts this folder out of `URI` text too: nothing in it may need quoting.
    assert!(
        install
            .to_str()
            .unwrap()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b))
    );
    let mut twin = vec![
        ("fabric.mod.json", PROBE_JSON.as_bytes().to_vec()),
        ("META-INF/jars/rootslib.jar", lib.clone()),
    ];
    twin.extend(probe_assets());
    fs::write(install.join("staging").join(PROBE_FILE), jar(&twin)).unwrap();

    // 1. The real loader's answers, pinned.
    let oracle_classes = work.0.join("oracle");
    javac(
        &["-cp", loader],
        &[
            Path::new(ROOTS).join("RootsOracle.java"),
            Path::new(ROOTS).join("RootLines.java"),
        ],
        &oracle_classes,
    );
    // realpack-r10: the loader's own `FabricLoaderImpl` needs ASM, which Fabric Loader declares
    // as a dependency and every real game has on its class path. Only the ASM jars of the test's
    // class path are added.
    let asm = asm_jars(&inputs.cp).join(":");
    assert!(!asm.is_empty(), "no ASM jar on {}", inputs.cp);
    let oracle = Command::new("java")
        .arg("-Dstdout.encoding=UTF-8")
        .arg("-cp")
        .arg(format!("{}:{loader}:{asm}", oracle_classes.display()))
        .env("LC_ALL", "C.UTF-8")
        .arg("RootsOracle")
        .arg(&install)
        .args([
            "roots_probe",
            PROBE_FILE,
            "roots_lib",
            "META-INF/jars/rootslib.jar",
        ])
        .current_dir(&work.0)
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let oracle: String = String::from_utf8(oracle.stdout)
        .unwrap()
        .lines()
        .filter(|line| !is_loader_log(line))
        .map(|line| format!("{line}\n"))
        .collect();
    // To refresh `expected.txt` after a deliberate change: the oracle's output, as printed.
    if let Some(out) = std::env::var_os("DECAF_ROOTS_ORACLE_OUT") {
        fs::write(out, &oracle).unwrap();
    }
    assert_eq!(
        oracle,
        fs::read_to_string(Path::new(ROOTS).join("expected.txt")).unwrap(),
        "the real loader no longer prints tests/roots/expected.txt"
    );
    assert!(
        oracle.contains(&format!(
            "roots_probe fs.toString = /horizon/game/mods/{PROBE_FILE}\n"
        )) && oracle.contains(
            // The URI quotes the space and the `%`, and keeps the letter: zipfs decodes the
            // file URI and `URI` quotes it again, leaving non-ASCII "other" characters as they are.
            "roots_probe root.toUri = jar:file:///horizon/game/mods/roots%20probe%20café%20100%25.jar!/\n"
        ) && oracle.contains(
            "roots_probe root.toUri.ascii = jar:file:///horizon/game/mods/roots%20probe%20caf%C3%A9%20100%25.jar!/\n"
        )
            && oracle.contains(
                "roots_lib fs.toString = /horizon/game/.fabric/processedMods/roots_lib-1.0.0-"
            )
            // realpack-r10: the config folder is always `<gameDir>/config` in 0.20.1.
            // realpack-r12: with no `fabric.modsFolder`, the mods folder is `<gameDir>/mods`.
            && oracle.ends_with(
                "loader gameDir = /horizon/game\nloader configDir = /horizon/game/config\nloader modsDir = /horizon/game/mods\n"
            ),
        "{oracle}"
    );

    // 2. The probe: HotSpot's lines must be the oracle's, and no channel may name a host path.
    let hosts: Vec<String> = [
        work.0.to_str().unwrap().to_owned(),
        fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned(),
        std::env::temp_dir().to_str().unwrap().to_owned(),
        "decaf-fabric-".to_owned(),
    ]
    .into_iter()
    .collect();
    let src = work.0.join("src/probe");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("RootLines.java"),
        format!(
            "package probe;\n{}",
            fs::read_to_string(Path::new(ROOTS).join("RootLines.java")).unwrap()
        ),
    )
    .unwrap();
    fs::write(
        src.join("Probe.java"),
        format!(
            r#"package probe;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
public class Probe implements ModInitializer {{
    static final String EXPECTED = {oracle:?};
    static final String[] HOSTS = {{{hosts}}};
    @Override public void onInitialize() {{
        var loader = FabricLoader.getInstance();
        var container = loader.getModContainer("roots_probe").get();
        var lib = loader.getModContainer("roots_lib").get();
        String seen = RootLines.render("roots_probe", container) + RootLines.render("roots_lib", lib)
                + RootLines.folders(loader.getGameDir(), loader.getConfigDir(),
                        Path.of(container.getOrigin().toString()).getParent());
        if (!seen.equals(EXPECTED)) {{
            throw new AssertionError("HotSpot's roots differ from the real loader's:\n" + seen);
        }}
        // Every uncounted channel that could name a mod jar: none may hold a host path.
        List<String> texts = new ArrayList<>();
        texts.add(seen);
        var paths = container.getOrigin().getPaths();
        if (paths.size() != 1 || !paths.get(0).equals(loader.getGameDir().resolve("mods").resolve("{PROBE_FILE}")))
            throw new AssertionError("unexpected origin " + paths);
        texts.add(paths.get(0).toFile().getPath());
        try {{
            for (var mod : List.of(container, lib)) {{
                Path root = mod.getRootPath();
                Path json = mod.findPath("fabric.mod.json").get();
                texts.add(String.valueOf(root.getFileSystem()));
                texts.add(root.toUri().toString());
                texts.add(json.toUri().toString());
                texts.add(json.toRealPath().toString());
                texts.add(json.toAbsolutePath().toString());
                try {{ Files.readString(root.resolve("absent")); }} catch (java.io.IOException e) {{ texts.add(String.valueOf(e)); }}
                try {{ Files.writeString(json, "x"); }} catch (RuntimeException | java.io.IOException e) {{ texts.add(String.valueOf(e)); }}
            }}
        }} catch (java.io.IOException e) {{
            throw new java.io.UncheckedIOException(e);
        }}
        texts.add(container.getOrigin().toString());
        if (!container.getOrigin().toString().equals("/horizon/game/mods/{PROBE_FILE}")) {{
            throw new AssertionError(container.getOrigin().toString());
        }}
        texts.add(String.valueOf(Probe.class.getResource("/assets/roots/zeta.txt")));
        texts.add(String.valueOf(Probe.class.getClassLoader().getResource("assets/roots/zeta.txt")));
        texts.add(String.valueOf(Probe.class.getClassLoader()));
        texts.add(String.valueOf(loader.getGameDir()));
        texts.add(String.valueOf(loader.getConfigDir()));
        // The mod's own frame as a trace element (loader name, file). A whole trace taken here
        // counts: it ends in Decaf's launcher frames (M-stack), so only this frame is read.
        for (StackTraceElement frame : StackWalker.getInstance().walk(s -> s.limit(1).map(StackWalker.StackFrame::toStackTraceElement).toList())) texts.add(String.valueOf(frame));
        for (String text : texts) {{
            for (String host : HOSTS) {{
                if (text.contains(host)) throw new AssertionError("a host path reaches the mod: " + text);
            }}
        }}
        // Fabric API's `ModProtocolInit` (`LocalizedComponents`) and libjf read a resource so.
        try {{
            String lang = Files.readString(lib.findPath("assets/roots/lang/en_us.json").get());
            if (!lang.contains("roots.lib")) throw new AssertionError(lang);
        }} catch (java.io.IOException e) {{
            throw new java.io.UncheckedIOException(e);
        }}
        // wave-1220 P2: the built-in containers' roots, as the real 0.20.1 server printed them
        // (`builtin_roots.rs`): one root each; the game jar's names; the loader jar's own bytes;
        // an absent name under `java.home`. None of these may be counted.
        var minecraft = loader.getModContainer("minecraft").get();
        var fabricLoader = loader.getModContainer("fabricloader").get();
        var java = loader.getModContainer("java").get();
        for (var builtin : List.of(minecraft, fabricLoader)) {{
            if (builtin.getRootPaths().size() != 1) throw new AssertionError(builtin.getRootPaths());
        }}
        if (!Files.isRegularFile(minecraft.findPath("version.json").get())
                || !Files.isDirectory(minecraft.findPath("data/minecraft").get())
                || !Files.isRegularFile(minecraft.findPath("../version.json").get())
                || minecraft.findPath("x").isPresent()
                || minecraft.findPath("a//version.json").isPresent()
                || minecraft.findPath("fabric.mod.json").isPresent()
                || fabricLoader.findPath("data/x/moogs_structures/replace_vanilla.json").isPresent()
                || java.findPath("decaf-absent-from-every-jdk").isPresent()) {{
            throw new AssertionError("a built-in root answers unlike the real loader's");
        }}
        try {{
            String own = Files.readString(fabricLoader.findPath("fabric.mod.json").get());
            if (!own.contains("\"fabricloader\"")) throw new AssertionError(own);
        }} catch (java.io.IOException e) {{
            throw new java.io.UncheckedIOException(e);
        }}
    }}
}}"#,
            hosts = hosts
                .iter()
                .map(|h| format!("{h:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )
    .unwrap();
    fs::write(src.join("Counted.java"), COUNTED).unwrap();
    fs::write(src.join("Ops.java"), OPS).unwrap();
    let classes = work.0.join("classes");
    javac(
        &["-cp", loader],
        &[
            src.join("RootLines.java"),
            src.join("Probe.java"),
            src.join("Counted.java"),
            src.join("Ops.java"),
        ],
        &classes,
    );
    let mut entries = vec![
        ("fabric.mod.json", PROBE_JSON.as_bytes().to_vec()),
        ("META-INF/jars/rootslib.jar", lib),
    ];
    entries.extend(probe_assets());
    for class in fs::read_dir(classes.join("probe")).unwrap() {
        let class = class.unwrap().path();
        let name = format!(
            "probe/{}",
            class.file_name().unwrap().to_str().unwrap().to_owned()
        );
        entries.push((Box::leak(name.into_boxed_str()), fs::read(&class).unwrap()));
    }
    let probe = mods.join(PROBE_FILE);
    fs::write(&probe, jar(&entries)).unwrap();

    let report = launch(&inputs, "main", std::slice::from_ref(&probe));
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    // 3. What stays counted, each once. A container's `findPath` is counted under the member
    // its shim stub names: since wave-1220 P2 only a null name on an otherwise exact mod (the
    // built-ins' roots answer, part 2). `toUri` and `getFileSystem` count twice: a default path
    // and the loader jar's unplaced root; `readAllBytes` reads the game jar's names-only root.
    let report = launch(&inputs, "server", std::slice::from_ref(&probe));
    let mut counts = counted(&report);
    for (suffix, expected) in [
        ("#findPath(Ljava/lang/String;)Ljava/util/Optional;", 1),
        ("#getPaths()Ljava/util/List;", 1),
        ("#getCodeSourcePaths()Ljava/util/List;", 1),
    ] {
        let n: u64 = counts
            .iter()
            .filter(|(key, _)| key.ends_with(suffix))
            .map(|(_, n)| n)
            .sum();
        assert_eq!(n, expected, "{suffix}: {report}");
        counts.retain(|key, _| !key.ends_with(suffix));
    }
    let files = |member: &str| format!("java/nio/file/Files#{member}");
    assert_eq!(
        counts,
        BTreeMap::from([
            (
                "java/nio/file/FileSystem#provider()Ljava/nio/file/spi/FileSystemProvider;"
                    .to_owned(),
                1
            ),
            (
                "java/nio/file/FileSystem#getFileStores()Ljava/lang/Iterable;".to_owned(),
                1
            ),
            ("java/nio/file/FileSystem#close()V".to_owned(), 1),
            (
                files("getFileStore(Ljava/nio/file/Path;)Ljava/nio/file/FileStore;"),
                1
            ),
            (
                "java/lang/Class#getProtectionDomain()Ljava/security/ProtectionDomain;".to_owned(),
                1
            ),
            (
                files(
                    "copy(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;"
                ),
                1
            ),
            (
                "java/nio/file/Path#getFileSystem()Ljava/nio/file/FileSystem;".to_owned(),
                2
            ),
            ("java/nio/file/Path#toUri()Ljava/net/URI;".to_owned(), 2),
            (files("readAllBytes(Ljava/nio/file/Path;)[B"), 1),
            (
                files("probeContentType(Ljava/nio/file/Path;)Ljava/lang/String;"),
                1
            ),
            (files("isExecutable(Ljava/nio/file/Path;)Z"), 1),
            // realpack-r9: times, attributes and attribute-passing walks over a jar path.
            (
                files(
                    "getLastModifiedTime(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Ljava/nio/file/attribute/FileTime;"
                ),
                1
            ),
            (
                files(
                    "readAttributes(Ljava/nio/file/Path;Ljava/lang/Class;[Ljava/nio/file/LinkOption;)Ljava/nio/file/attribute/BasicFileAttributes;"
                ),
                1
            ),
            (
                files(
                    "readAttributes(Ljava/nio/file/Path;Ljava/lang/String;[Ljava/nio/file/LinkOption;)Ljava/util/Map;"
                ),
                1
            ),
            (
                files(
                    "getAttribute(Ljava/nio/file/Path;Ljava/lang/String;[Ljava/nio/file/LinkOption;)Ljava/lang/Object;"
                ),
                1
            ),
            (
                files(
                    "getPosixFilePermissions(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Ljava/util/Set;"
                ),
                1
            ),
            (
                files(
                    "walkFileTree(Ljava/nio/file/Path;Ljava/nio/file/FileVisitor;)Ljava/nio/file/Path;"
                ),
                1
            ),
            (
                files(
                    "find(Ljava/nio/file/Path;ILjava/util/function/BiPredicate;[Ljava/nio/file/FileVisitOption;)Ljava/util/stream/Stream;"
                ),
                1
            ),
        ]),
        "{report}"
    );

    // 4. realpack-r9: the presented install's files, on the default file system. Each launch
    // makes one call (`Ops`, picked by a marker mod in the launch), since a counted call that is
    // not file-inert makes every later file call counted (the epoch), and a second call would
    // be counted whatever its own rule. Each must be counted: the real install holds these
    // files, and the file model does not.
    let ops: &[(&str, &str)] = &[
        (
            "exists_root",
            "Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        ),
        (
            "regular_nested",
            "Files#isRegularFile(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        ),
        ("size_root", "Files#size(Ljava/nio/file/Path;)J"),
        (
            "read_nested",
            "Files#newInputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
        ),
        (
            "create_root",
            "Files#createFile(Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
        ),
        (
            "exists_processed",
            "Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        ),
        (
            "create_processed",
            "Files#createFile(Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
        ),
        ("file_exists_root", "java/io/File#exists()Z"),
        // realpack-r12: the mods folder is the game folder's own `mods`, so a path relative to
        // the game folder names the root jar too, and is counted like its absolute path. With
        // the mods at `/horizon/mods` it named a file the model answered "absent".
        (
            "exists_root_relative",
            "Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        ),
        // A listing of the mods folder: it holds the launch's jars (pre-existing: it answered
        // an empty folder before realpack-r9).
        (
            "list_mods",
            "Files#list(Ljava/nio/file/Path;)Ljava/util/stream/Stream;",
        ),
        (
            "stream_mods",
            "Files#newDirectoryStream(Ljava/nio/file/Path;)Ljava/nio/file/DirectoryStream;",
        ),
        ("list_files_mods", "java/io/File#listFiles()[Ljava/io/File;"),
        // `Path#toUri` of a default path stays counted (the file model counts it), with the
        // counted placeholder; it is file-inert, so the game-folder file the op then writes and
        // reads is answered.
        ("touri_default", "java/nio/file/Path#toUri()Ljava/net/URI;"),
        // realpack-r10 (F5): the presented mods folder holds exactly the launch's jars, Fabric's
        // left-out ones too. A launch jar Fabric dropped is counted; any other name is absent,
        // answered (an empty key).
        (
            "exists_dropped",
            "Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        ),
        ("exists_other", ""),
    ];
    // Every op launch also holds a client-only mod, which Fabric leaves out of a server launch.
    // It is still one of the launch's jars, so its file is in the presented mods folder.
    let client = mods.join("roots-client.jar");
    fs::write(
        &client,
        jar(&[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"roots_client","version":"1.0.0","environment":"client"}"#
                .to_vec(),
        )]),
    )
    .unwrap();
    for (op, key) in ops {
        let marker = mods.join(format!("roots-op-{op}.jar"));
        fs::write(
            &marker,
            jar(&[(
                "fabric.mod.json",
                format!(r#"{{"schemaVersion":1,"id":"roots_op_{op}","version":"1.0.0"}}"#)
                    .into_bytes(),
            )]),
        )
        .unwrap();
        let report = launch(
            &inputs,
            "server",
            &[probe.clone(), marker.clone(), client.clone()],
        );
        if key.is_empty() {
            // Answered: the presented mods folder holds exactly the launch's jars.
            assert_eq!(counted(&report), BTreeMap::new(), "{op}: {report}");
            assert_eq!(report["verdict"], "ran-clean", "{op}: {report}");
            fs::remove_file(&marker).unwrap();
            continue;
        }
        let key = if key.starts_with("java/") {
            (*key).to_owned()
        } else {
            format!("java/nio/file/{key}")
        };
        assert_eq!(
            counted(&report),
            BTreeMap::from([(key, 1)]),
            "{op}: {report}"
        );
        assert!(!report.to_string().contains("OPS-FAILED"), "{op}: {report}");
        if *op == "touri_default" {
            // The counted call answers the counted placeholder (a `URI` is final, so using it
            // refuses), never the default model's answer for a path.
            let refusals = report["bridge_refusals"].to_string();
            assert!(
                refusals.contains(
                    "java/nio/file/Path#toUri()Ljava/net/URI;: unknown value from counted host call"
                ),
                "{report}"
            );
        }
        fs::remove_file(&marker).unwrap();
    }

    // 5. realpack-r9: nothing a jar path answers uncounted depends on the host's time zone
    // (or its clock): the same probe under two zones gives the same text, and the times are
    // counted.
    let marker = |op: &str| {
        let marker = mods.join(format!("roots-op-{op}.jar"));
        fs::write(
            &marker,
            jar(&[(
                "fabric.mod.json",
                format!(r#"{{"schemaVersion":1,"id":"roots_op_{op}","version":"1.0.0"}}"#)
                    .into_bytes(),
            )]),
        )
        .unwrap();
        marker
    };
    let (tz, tz_counted) = (marker("tz"), marker("tz_counted"));
    let mut texts = Vec::new();
    let mut counts = Vec::new();
    for zone in ["UTC", "America/New_York"] {
        let env = [("TZ", zone)];
        let report = launch_env(&inputs, "server", &[probe.clone(), tz.clone()], &env);
        assert_eq!(counted(&report), BTreeMap::new(), "{report}");
        let text = report.to_string();
        let start = text.find("TZPROBE<").unwrap_or_else(|| panic!("{report}"));
        let end = text.find(">TZPROBE").unwrap_or_else(|| panic!("{report}"));
        texts.push(text[start..end].to_owned());
        let report = launch_env(
            &inputs,
            "server",
            &[probe.clone(), tz_counted.clone()],
            &env,
        );
        assert!(!report.to_string().contains("OPS-FAILED"), "{report}");
        let count = counted(&report);
        let mtime = "java/nio/file/Files#getLastModifiedTime(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Ljava/nio/file/attribute/FileTime;";
        assert_eq!(count.get(mtime), Some(&3), "{report}");
        assert_eq!(count.len(), 6, "{report}");
        counts.push(count);
    }
    assert_eq!(texts[0], texts[1]);
    assert_eq!(counts[0], counts[1]);
    let size = format!("size={};", PROBE_JSON.len());
    for answered in [
        "exists=true;",
        size.as_str(),
        "isDirectory=true;",
        "list=[/assets/roots/Beta.txt, /assets/roots/alpha.txt, /assets/roots/lang, /assets/roots/mid, /assets/roots/textures, /assets/roots/zeta.txt];",
    ] {
        assert!(texts[0].contains(answered), "{answered}: {}", texts[0]);
    }
}

/// The probe's server entrypoint: with no marker mod, each call that stays counted, once (a
/// call whose answer cannot be a placeholder throws once counted, so each is caught); with a
/// `roots_op_<name>` marker mod, only that operation (`Ops`).
const COUNTED: &str = r#"package probe;
import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import java.nio.file.Files;
import java.nio.file.Path;
public class Counted implements DedicatedServerModInitializer {
    public static Object kept;
    interface Call { Object run() throws Throwable; }
    static void keep(Call call) {
        try { kept = call.run(); } catch (Throwable counted) { kept = counted; }
    }
    @Override public void onInitializeServer() {
        var loader = FabricLoader.getInstance();
        for (var mod : loader.getAllMods()) {
            String id = mod.getMetadata().getId();
            if (id.startsWith("roots_op_")) {
                Ops.run(id.substring("roots_op_".length()));
                return;
            }
        }
        var container = loader.getModContainer("roots_probe").get();
        Path root = container.getRootPath();
        Path json = root.resolve("fabric.mod.json");
        // Each would hand out a host object or path: the provider (its file systems are keyed
        // by host paths), the file stores (host volumes), a parent shim code source, the
        // container's code source paths. Nested origins have no ordinary jar path.
        keep(() -> root.getFileSystem().provider());
        keep(() -> root.getFileSystem().getFileStores());
        keep(() -> { root.getFileSystem().close(); return null; });
        keep(() -> Files.getFileStore(json));
        keep(() -> net.fabricmc.api.ModInitializer.class.getProtectionDomain());
        keep(() -> loader.getModContainer("roots_lib").get().getOrigin().getPaths());
        keep(() -> ((net.fabricmc.loader.impl.ModContainerImpl) container).getCodeSourcePaths());
        // wave-1220 P2: the built-ins' `findPath` answers (the probe's main entrypoint pins the
        // answers). What would print where the launcher keeps the loader jar, or read the game
        // jar's bytes (only its names are here), stays counted.
        var minecraft = loader.getModContainer("minecraft").get();
        var self = loader.getModContainer("fabricloader").get();
        keep(() -> minecraft.findPath("x"));
        keep(() -> self.findPath("fabric.mod.json"));
        keep(() -> self.findPath("data/" + self.getMetadata().getId() + "/moogs_structures/replace_vanilla.json"));
        keep(() -> self.getRootPaths().get(0).toUri());
        keep(() -> self.getRootPaths().get(0).getFileSystem());
        keep(() -> Files.readAllBytes(minecraft.findPath("version.json").get()));
        keep(() -> container.findPath(null));
        keep(() -> Files.copy(json, Path.of("copied.json")));
        keep(() -> Path.of("x").getFileSystem());
        keep(() -> Path.of("x").toUri());
        // Over a jar path too: the JDK would ask the host's type detectors.
        keep(() -> Files.probeContentType(root.resolve("assets/roots/textures/x.png")));
        // realpack-r9: a `Files` member off the jar allow-list that the default model would take
        // (`Policy.nioModel`): counted for naming a jar path, not refused as a non-default path.
        keep(() -> Files.isExecutable(json));
        // realpack-r9: times and attributes of a jar path are this host's clock and zone.
        keep(() -> Files.getLastModifiedTime(root));
        keep(() -> Files.readAttributes(json, java.nio.file.attribute.BasicFileAttributes.class));
        keep(() -> Files.readAttributes(json, "*"));
        keep(() -> Files.getAttribute(json, "lastModifiedTime"));
        keep(() -> Files.getPosixFilePermissions(json));
        // A plain `FileVisitor`: the sandbox refuses `SimpleFileVisitor`'s protected constructor.
        keep(() -> Files.walkFileTree(root, new Visit(new StringBuilder())));
        keep(() -> Files.find(root, 9, (path, attributes) -> true));
        // A mod's own directory stream runs its own `iterator()`: nothing to count.
        java.nio.file.DirectoryStream<Path> own = new Own();
        kept = own.iterator();
    }
    /** Records each file's modified time, which `walkFileTree` hands it. */
    record Visit(StringBuilder seen) implements java.nio.file.FileVisitor<Path> {
        public java.nio.file.FileVisitResult preVisitDirectory(Path dir, java.nio.file.attribute.BasicFileAttributes a) {
            return java.nio.file.FileVisitResult.CONTINUE;
        }
        public java.nio.file.FileVisitResult visitFile(Path file, java.nio.file.attribute.BasicFileAttributes a) {
            seen.append(a.lastModifiedTime()).append(',');
            return java.nio.file.FileVisitResult.CONTINUE;
        }
        public java.nio.file.FileVisitResult visitFileFailed(Path file, java.io.IOException e) {
            return java.nio.file.FileVisitResult.CONTINUE;
        }
        public java.nio.file.FileVisitResult postVisitDirectory(Path dir, java.io.IOException e) {
            return java.nio.file.FileVisitResult.CONTINUE;
        }
    }
    static final class Own implements java.nio.file.DirectoryStream<Path> {
        @Override public java.util.Iterator<Path> iterator() { return java.util.Collections.emptyIterator(); }
        @Override public void close() {}
    }
}"#;

/// One operation per launch (`roots_op_<name>`). A failure of the operation's own setup throws
/// `OPS-FAILED`, which the test looks for. `tz` renders what each call over the probe's jar
/// answers and throws it, so the report carries the text.
const OPS: &str = r#"package probe;
import net.fabricmc.loader.api.FabricLoader;
import java.io.File;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.stream.Collectors;
import java.util.stream.Stream;
final class Ops {
    interface Call { Object run() throws Throwable; }
    static void run(String op) {
        var loader = FabricLoader.getInstance();
        var self = loader.getModContainer("roots_probe").get();
        var lib = loader.getModContainer("roots_lib").get();
        Path origin = Path.of(self.getOrigin().toString());
        Path nested = Path.of(String.valueOf(lib.getRootPath().getFileSystem()));
        Path processed = Path.of("/horizon/game/.fabric/processedMods");
        Path mods = Path.of("/horizon/game/mods");
        if (!origin.toString().startsWith("/horizon/game/mods/")
                || !nested.toString().startsWith("/horizon/game/.fabric/processedMods/")) {
            throw new AssertionError("OPS-FAILED " + origin + " " + nested);
        }
        switch (op) {
            case "exists_root" -> Counted.keep(() -> Files.exists(origin));
            case "regular_nested" -> Counted.keep(() -> Files.isRegularFile(nested));
            case "size_root" -> Counted.keep(() -> Files.size(origin));
            case "read_nested" -> Counted.keep(() -> Files.newInputStream(nested));
            case "create_root" -> Counted.keep(() -> Files.createFile(origin));
            case "exists_processed" -> Counted.keep(() -> Files.exists(processed));
            case "create_processed" -> Counted.keep(() -> Files.createFile(processed.resolve("new.jar")));
            case "file_exists_root" -> Counted.keep(() -> new File(origin.toString()).exists());
            case "exists_root_relative" -> Counted.keep(() -> Files.exists(Path.of("mods").resolve(origin.getFileName())));
            case "exists_dropped" -> Counted.keep(() -> Files.exists(mods.resolve("roots-client.jar")));
            case "exists_other" -> {
                if (Files.exists(mods.resolve("other.jar"))) throw new AssertionError("OPS-FAILED other.jar exists");
            }
            case "list_mods" -> Counted.keep(() -> Files.list(mods));
            case "stream_mods" -> Counted.keep(() -> Files.newDirectoryStream(mods));
            case "list_files_mods" -> Counted.keep(() -> new File("/horizon/game/mods").listFiles());
            case "touri_default" -> {
                Counted.keep(() -> String.valueOf(Path.of("touri.txt").toUri()));
                try {
                    Files.writeString(Path.of("touri.txt"), "a");
                    if (!Files.readString(Path.of("touri.txt")).equals("a")) throw new AssertionError("OPS-FAILED read");
                } catch (java.io.IOException e) {
                    throw new AssertionError("OPS-FAILED " + e);
                }
            }
            case "tz" -> throw new AssertionError("TZPROBE<" + tz(self) + ">TZPROBE");
            case "tz_counted" -> timesCounted(self);
            default -> throw new AssertionError("OPS-FAILED unknown " + op);
        }
    }

    /**
     * What each uncounted call over the probe's jar answers (or the class of what it threw, hash
     * codes masked). The counted calls go in a launch of their own (`timesCounted`): the report
     * keeps an entrypoint's first refusal, and a counted `FileTime` (a final class, so no
     * placeholder) is one.
     */
    static String tz(net.fabricmc.loader.api.ModContainer self) {
        Path root = self.getRootPath();
        StringBuilder out = new StringBuilder();
        answered(out, root, self.findPath("fabric.mod.json").get(), root.resolve("assets"));
        return out.toString();
    }

    /** The time and attribute calls over the probe's jar, each counted, none of them used. */
    static void timesCounted(net.fabricmc.loader.api.ModContainer self) {
        Path root = self.getRootPath();
        Path json = root.resolve("fabric.mod.json");
        Path assets = root.resolve("assets");
        StringBuilder seen = new StringBuilder();
        Counted.keep(() -> Files.getLastModifiedTime(root));
        Counted.keep(() -> Files.getLastModifiedTime(json));
        Counted.keep(() -> Files.getLastModifiedTime(assets));
        Counted.keep(() -> Files.readAttributes(json, java.nio.file.attribute.BasicFileAttributes.class));
        Counted.keep(() -> Files.readAttributes(json, "*"));
        Counted.keep(() -> Files.getAttribute(json, "creationTime"));
        Counted.keep(() -> Files.walkFileTree(root, new Counted.Visit(seen)));
        Counted.keep(() -> Files.find(root, 9, (p, a) -> { seen.append(a.lastModifiedTime()); return true; }));
        // Neither visitor ran: both walks were counted.
        if (seen.length() != 0) throw new AssertionError("OPS-FAILED " + seen);
    }

    static void answered(StringBuilder out, Path root, Path json, Path assets) {
        line(out, "exists", () -> Files.exists(json));
        line(out, "size", () -> Files.size(json));
        line(out, "isDirectory", () -> Files.isDirectory(assets));
        line(out, "readString", () -> Files.readString(json).length());
        line(out, "list", () -> sorted(Files.list(assets.resolve("roots"))));
        line(out, "walk", () -> sorted(Files.walk(root)));
        line(out, "uri", () -> json.toUri());
        line(out, "fs", () -> root.getFileSystem());
    }

    static String sorted(Stream<Path> paths) {
        try (paths) {
            return paths.map(Path::toString).sorted().collect(Collectors.toList()).toString();
        }
    }

    static void line(StringBuilder out, String name, Call call) {
        String text;
        try {
            text = String.valueOf(call.run());
        } catch (Throwable t) {
            text = t.getClass().getName();
        }
        out.append(name).append('=').append(text.replaceAll("@[0-9a-f]+", "@H")).append(';');
    }
}"#;

/// realpack-r9: a second launch in one JVM reads its own jar, not the first launch's. A plain
/// JVM over Decaf's runtime classes plays both launches' starts (`Entrypoints.resetLaunchState`,
/// which `Entrypoints.open` runs first, and which calls no native) around `JarRoots`, the
/// bridge's answer for a root member, over one jar path whose file is replaced in between.
#[test]
fn a_second_launch_in_the_jvm_reads_its_own_jar() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = Work(std::env::temp_dir().join(format!("decaf-roots2-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    for (name, text) in [("one.jar", "one"), ("two.jar", "two")] {
        fs::write(
            work.0.join(name),
            jar(&[("a.txt", text.as_bytes().to_vec())]),
        )
        .unwrap();
    }
    let runtime = &inputs.cp;
    fs::write(
        work.0.join("TwoLaunches.java"),
        r#"import decaf.rt.fabric.Entrypoints;
import decaf.rt.sandbox.JarRoots;
import java.nio.file.ClosedFileSystemException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.Optional;
public class TwoLaunches {
    @SuppressWarnings("unchecked")
    static Path find(Path jar) {
        return ((Optional<Path>) JarRoots.answer("findPath", "m", jar.toString(), "/horizon/game/mods/m.jar", "a.txt")).get();
    }
    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        Path jar = dir.resolve("m.jar");
        Files.copy(dir.resolve("one.jar"), jar);
        Entrypoints.resetLaunchState();
        Path first = find(jar);
        String one = Files.readString(first);
        Files.copy(dir.resolve("two.jar"), dir.resolve("m.next"));
        Files.move(dir.resolve("m.next"), jar, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        Entrypoints.resetLaunchState();
        String two = Files.readString(find(jar));
        String old;
        try {
            Files.readString(first);
            old = "open";
        } catch (ClosedFileSystemException closed) {
            old = "closed";
        }
        // A NeoForge launch starts at `Driver.open`, which resets first (realpack-r10, F6);
        // without real facts the loader then fails, which is no matter here.
        Path third = find(jar);
        try {
            decaf.rt.Driver.open(new String[] {jar.toString()}, dir.resolve("no-facts").toString());
        } catch (Throwable expected) {
        }
        String neo;
        try {
            Files.readString(third);
            neo = "open";
        } catch (ClosedFileSystemException closed) {
            neo = "closed";
        }
        System.out.println(one + " " + two + " " + old + " " + neo);
    }
}"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(
        &["-cp", runtime],
        &[work.0.join("TwoLaunches.java")],
        &classes,
    );
    let out = Command::new("java")
        .arg("-cp")
        .arg(format!("{}:{runtime}", classes.display()))
        .arg("TwoLaunches")
        .arg(&work.0)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The second launch reads the jar now at the path, and the first launch's file system
    // was closed with it (its host file handle freed).
    // ... and so was the second's, at the NeoForge launch start.
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "one two closed closed\n"
    );
}

/// Integration 1220a (review P3-1): the built-in `minecraft` names root answers only while the
/// whole proof of the pinned 26.3 server holds, the shim class bytes included
/// (`FabricClassLoader.pinnedServerShims`), not on the facts' surface alone. One probe mod asks
/// that root for `version.json` in two launches with the same pinned facts:
///
/// * over the release's class path, the root answers: nothing is counted;
/// * with a jar ahead of it whose `net/minecraft/client/Minecraft.class` is the shim's bytes
///   plus one byte (the class is never loaded on this side, so only its hash differs),
///   `Plan::open` withdraws the root and the same call is counted.
///
/// Deleting the withdrawal in `Plan::open` turns the second launch's count into an answer, so
/// this test pins that layer of the tie (`builtin_roots.rs` "Only for that game jar").
#[test]
fn the_minecraft_names_root_needs_the_pinned_shim_bytes() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let root = work.path();
    fs::write(
        root.join("NamesProbe.java"),
        r#"package probe;
public class NamesProbe implements net.fabricmc.api.ModInitializer {
    public void onInitialize() {
        net.fabricmc.loader.api.FabricLoader.getInstance()
                .getModContainer("minecraft").get().findPath("version.json");
    }
}"#,
    )
    .unwrap();
    let classes = root.join("classes");
    javac(
        &["-cp", inputs.loader.to_str().unwrap()],
        &[root.join("NamesProbe.java")],
        &classes,
    );
    let probe = root.join("names-probe.jar");
    fs::write(
        &probe,
        jar(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"names_probe","version":"1.0.0","entrypoints":{"main":["probe.NamesProbe"]}}"#
                    .to_vec(),
            ),
            (
                "probe/NamesProbe.class",
                fs::read(classes.join("probe/NamesProbe.class")).unwrap(),
            ),
        ]),
    )
    .unwrap();
    let find_path = |report: &Value| -> u64 {
        counted(report)
            .iter()
            .filter(|(key, _)| key.ends_with("#findPath(Ljava/lang/String;)Ljava/util/Optional;"))
            .map(|(_, n)| n)
            .sum()
    };

    let pinned = launch(&inputs, "main", std::slice::from_ref(&probe));
    assert_eq!(pinned["verdict"], "ran-clean", "{pinned}");
    assert_eq!(find_path(&pinned), 0, "{pinned}");

    // The client names root is independent of any plugin's private version read.
    let client = std::env::var_os("DECAF_FABRIC_CLIENT_JAR").map(PathBuf::from);
    if let Some(game) = &client {
        let pinned = launch_client(&inputs, game, std::slice::from_ref(&probe));
        assert_eq!(pinned["verdict"], "ran-clean", "{pinned}");
        assert_eq!(find_path(&pinned), 0, "{pinned}");
        let no_input = launch(&inputs, "fabric-client", std::slice::from_ref(&probe));
        assert_eq!(find_path(&no_input), 1, "{no_input}");
    }

    let shims = inputs.facts.with_file_name("shims.jar");
    let mut minecraft = Vec::new();
    std::io::Read::read_to_end(
        &mut zip::ZipArchive::new(fs::File::open(&shims).unwrap())
            .unwrap()
            .by_name("net/minecraft/client/Minecraft.class")
            .unwrap(),
        &mut minecraft,
    )
    .unwrap();
    minecraft.push(0);
    let tampered = root.join("tampered-client-shim.jar");
    fs::write(
        &tampered,
        jar(&[("net/minecraft/client/Minecraft.class", minecraft)]),
    )
    .unwrap();
    let inputs = Inputs {
        loader: inputs.loader.clone(),
        facts: inputs.facts.clone(),
        cp: format!("{}:{}", tampered.display(), inputs.cp),
    };
    let unpinned = launch(&inputs, "main", std::slice::from_ref(&probe));
    assert_eq!(find_path(&unpinned), 1, "{unpinned}");
    if let Some(game) = &client {
        let unpinned = launch_client(&inputs, game, std::slice::from_ref(&probe));
        assert_eq!(find_path(&unpinned), 1, "{unpinned}");
    }
}

/// Moog's Structure Lib on a client: `getStructureSetJsons("minecraft")` walks the game's structure
/// sets and reads each with `Files.readString`. Cristel Lib opens each with `Files.newInputStream`
/// under an `InputStreamReader`. The probe compares every one with the pinned client jar's own
/// text both ways, and nothing is counted. Any other content or size member on them, and either
/// read of any other entry, is counted once each: the names zip does not hold those bytes.
/// Needs the client jar too (`DECAF_FABRIC_CLIENT_JAR`).
#[test]
fn a_client_reads_the_games_structure_sets_and_nothing_else() {
    let Some(client) = std::env::var_os("DECAF_FABRIC_CLIENT_JAR").map(PathBuf::from) else {
        eprintln!("skipped: needs DECAF_FABRIC_CLIENT_JAR");
        return;
    };
    let Some(inputs) = inputs() else { return };
    // The real jar's own files, as Java literals (names and texts are ASCII JSON).
    let mut game = zip::ZipArchive::new(fs::File::open(&client).unwrap()).unwrap();
    let mut expected = String::new();
    let mut count = 0;
    for i in 0..game.len() {
        let mut entry = game.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name.starts_with("data/minecraft/worldgen/structure_set/") && name.ends_with(".json") {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut entry, &mut text).unwrap();
            assert!(text.is_ascii());
            expected += &format!("        real.put({:?}, {text:?});\n", format!("/{name}"));
            count += 1;
        }
    }
    assert_eq!(count, 21);
    let work = tempfile::tempdir().unwrap();
    for (case, body, member) in [
        (
            "sets",
            r#"var read = new java.util.TreeMap<String, String>();
        try (var files = Files.walk(sets)) {
            for (Path file : files.filter(f -> f.toString().endsWith(".json")).toList()) {
                read.put(file.toString(), Files.readString(file));
            }
        }
        if (!read.equals(real)) throw new AssertionError(read);"#,
            None,
        ),
        (
            "streams",
            r#"var read = new java.util.TreeMap<String, String>();
        for (String name : real.keySet()) {
            Path file = game.findPath(name.substring(1)).get();
            var text = new StringBuilder();
            try (var in = new java.io.InputStreamReader(
                    Files.newInputStream(file), java.nio.charset.StandardCharsets.UTF_8)) {
                for (int c; (c = in.read()) >= 0;) text.append((char) c);
            }
            read.put(file.toString(), text.toString());
        }
        if (!read.equals(real)) throw new AssertionError(read);"#,
            None,
        ),
        (
            "other_stream",
            r#"Files.newInputStream(game.findPath("version.json").get());"#,
            Some(
                "newInputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
            ),
        ),
        (
            "folder_stream",
            r#"Files.newInputStream(sets);"#,
            Some(
                "newInputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
            ),
        ),
        (
            "other",
            r#"Files.readString(game.findPath("version.json").get());"#,
            Some("readString(Ljava/nio/file/Path;)Ljava/lang/String;"),
        ),
        (
            "bytes",
            r#"Files.readAllBytes(sets.resolve("villages.json"));"#,
            Some("readAllBytes(Ljava/nio/file/Path;)[B"),
        ),
        (
            "size",
            r#"Files.size(sets.resolve("villages.json"));"#,
            Some("size(Ljava/nio/file/Path;)J"),
        ),
        (
            "folder",
            r#"Files.readString(sets);"#,
            Some("readString(Ljava/nio/file/Path;)Ljava/lang/String;"),
        ),
    ] {
        let root = work.path().join(case);
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("SetsProbe.java"),
            format!(
                r#"package probe;
import java.nio.file.Files;
import java.nio.file.Path;
public class SetsProbe implements net.fabricmc.api.ModInitializer {{
    public void onInitialize() {{
        try {{ run(); }} catch (java.io.IOException e) {{ throw new java.io.UncheckedIOException(e); }}
    }}
    static void run() throws java.io.IOException {{
        var game = net.fabricmc.loader.api.FabricLoader.getInstance().getModContainer("minecraft").get();
        Path sets = game.findPath("data/minecraft/worldgen/structure_set").get();
        var real = new java.util.TreeMap<String, String>();
{expected}        {body}
    }}
}}"#
            ),
        )
        .unwrap();
        let classes = root.join("classes");
        javac(
            &["-cp", inputs.loader.to_str().unwrap()],
            &[root.join("SetsProbe.java")],
            &classes,
        );
        let probe = root.join("sets-probe.jar");
        fs::write(
            &probe,
            jar(&[
                (
                    "fabric.mod.json",
                    br#"{"schemaVersion":1,"id":"sets_probe","version":"1.0.0","entrypoints":{"main":["probe.SetsProbe"]}}"#
                        .to_vec(),
                ),
                (
                    "probe/SetsProbe.class",
                    fs::read(classes.join("probe/SetsProbe.class")).unwrap(),
                ),
            ]),
        )
        .unwrap();
        let report = launch_client(&inputs, &client, std::slice::from_ref(&probe));
        // A counted String or array cannot carry a placeholder. Its call must refuse
        // even if the probe discards the result. A stream can carry a placeholder,
        // and an unused long is counted without stopping the caller.
        let failures = match case {
            "other" | "bytes" | "folder" => {
                let method = format!("java/nio/file/Files#{}", member.unwrap());
                vec![format!(
                    "main probe.SetsProbe: {method}: unknown value from counted host call {method} was used"
                )]
            }
            _ => Vec::new(),
        };
        assert_eq!(
            report["failed"],
            serde_json::json!(failures),
            "{case}: {report}"
        );
        let files: BTreeMap<String, u64> = counted(&report)
            .into_iter()
            .filter(|(key, _)| key.starts_with("java/nio/file/"))
            .collect();
        let expected = member
            .map(|member| (format!("java/nio/file/Files#{member}"), 1))
            .into_iter()
            .collect();
        assert_eq!(files, expected, "{case}: {report}");
    }
}

/// A zip of `entries`, with a directory entry for each folder, as the `jar` tool writes them.
fn jar_with_folders(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut folders = std::collections::BTreeSet::new();
    for (name, _) in entries {
        for (slash, _) in name.match_indices('/') {
            folders.insert(&name[..=slash]);
        }
    }
    for folder in folders {
        zip.add_directory(folder, SimpleFileOptions::default())
            .unwrap();
    }
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Every route of a `ResourceAnswers` launch is a request Decaf cannot answer: each refused in
/// its own entrypoint, none went on, none met a null answer, and each is counted once.
fn every_route_refuses(report: &Value, routes: &[(&str, &str)]) {
    let failed = report["failed"].to_string();
    assert!(
        !failed.contains("AssertionError") && !failed.contains("NullPointerException"),
        "{report}"
    );
    let results = report["entrypoint_results"]
        .as_array()
        .unwrap_or_else(|| panic!("{routes:?}: {report}"));
    for (route, _) in routes {
        let class = format!("probe.{route}");
        let result = results
            .iter()
            .find(|result| result["class"] == class.as_str());
        assert_eq!(
            result.map(|result| &result["returned"]),
            Some(&serde_json::json!(false)),
            "{route}: {report}"
        );
    }
    let mut expected = BTreeMap::new();
    for (_, member) in routes {
        let descriptor = match member.split_once('#').unwrap().1 {
            "getResources" | "getSystemResources" => "(Ljava/lang/String;)Ljava/util/Enumeration;",
            "resources" => "(Ljava/lang/String;)Ljava/util/stream/Stream;",
            "getResource" | "getSystemResource" => "(Ljava/lang/String;)Ljava/net/URL;",
            _ => "(Ljava/lang/String;)Ljava/io/InputStream;",
        };
        *expected
            .entry(format!("java/lang/{member}{descriptor}"))
            .or_insert(0u64) += 1;
    }
    assert_eq!(counted(report), expected, "{report}");
}

/// A mod's `getResource`, `getResourceAsStream` and `getResources` (`decaf/rt/sandbox/
/// ClassResources.java`): a mod jar's and the JDK's entries answered as Knot answers them, null
/// only where no jar of the reference launch has the name, and every other request counted.
/// The mods, nested ones too, are in the order of their ids, Loader's nested MixinExtras among
/// them. Stand-in classes only.
#[test]
fn resource_requests_answer_as_knot_or_count() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let root = work.path();
    let classes = root.join("classes");
    let source = |name: &str, text: &str| {
        let file = root.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        file
    };
    let ok = "package probe;\npublic class Ok implements net.fabricmc.api.ModInitializer {\n    \
              public void onInitialize() {\n        try { ResourceAnswers.run(); }\n        \
              catch (Throwable e) { throw new AssertionError(e); }\n    }\n}\n";
    // Each request Decaf cannot answer is a server entrypoint of its own.
    let routes = [
        ("gameStream", "ClassLoader#getResourceAsStream"),
        ("gameCopies", "ClassLoader#getResources"),
        ("gameUrl", "ClassLoader#getResource"),
        ("gameFile", "Class#getResource"),
        ("allCopies", "ClassLoader#resources"),
        ("lateStream", "ClassLoader#getResourceAsStream"),
        ("lateUrl", "ClassLoader#getResource"),
        ("shaded", "ClassLoader#getResourceAsStream"),
        ("manifest", "ClassLoader#getResource"),
        ("loggingUrl", "ClassLoader#getResource"),
        ("loggingStream", "ClassLoader#getResourceAsStream"),
        ("loggingCopies", "ClassLoader#getResources"),
        ("loaderClass", "ClassLoader#getResource"),
        ("asm", "ClassLoader#getSystemResourceAsStream"),
        ("loaderReceiver", "Class#getResource"),
        ("extrasOwn", "ClassLoader#getResourceAsStream"),
    ];
    let counting = |route: &str| {
        source(
            &format!("src/{route}.java"),
            &format!(
                "package probe;\npublic class {route} implements \
                 net.fabricmc.api.DedicatedServerModInitializer {{\n    public void \
                 onInitializeServer() {{\n        try {{ ResourceAnswers.counted(\"{route}\"); }}\n        \
                 catch (Exception e) {{ throw new AssertionError(e); }}\n    }}\n}}\n"
            ),
        )
    };
    let loader = inputs.loader.to_str().unwrap();
    let mut sources = vec![
        Path::new(ROOTS).join("ResourceAnswers.java"),
        source("src/Ok.java", ok),
        source("src/Other.java", "package other; public class Other {}"),
        source("src/Nested.java", "package nested; public class Nested {}"),
        source(
            "src/Shaded.java",
            "package com.google.gson; public class Shaded {}",
        ),
    ];
    // Launches of their own: no mod before `mixinextras`, another game, a client.
    let late_routes = [
        ("lateJson", "ClassLoader#getResourceAsStream"),
        ("lateClassJson", "Class#getResourceAsStream"),
        ("lateDir", "ClassLoader#getResource"),
        ("lateCopies", "ClassLoader#getResources"),
    ];
    let other_routes = [("otherGame", "ClassLoader#getResource")];
    let linked_routes = [
        ("linkedCopy", "ClassLoader#getResourceAsStream"),
        ("linkedCopies", "ClassLoader#getResources"),
    ];
    let client_routes = [
        ("clientService", "ClassLoader#getResourceAsStream"),
        ("clientCopies", "ClassLoader#getResources"),
        ("clientSystemUrl", "ClassLoader#getSystemResource"),
        (
            "clientSystemStream",
            "ClassLoader#getSystemResourceAsStream",
        ),
        ("clientSystemCopies", "ClassLoader#getSystemResources"),
    ];
    // A launch whose Mixin jar is not the pinned one.
    let unproven_routes = [
        ("unprovenUrl", "ClassLoader#getResource"),
        ("unprovenCopies", "ClassLoader#getResources"),
    ];
    // A launch with `-Xbootclasspath/a:` in `JAVA_TOOL_OPTIONS`.
    let bootcp_routes = [
        ("bootCpUrl", "ClassLoader#getResource"),
        ("bootCpCopies", "ClassLoader#getResources"),
        ("bootCpSystemUrl", "ClassLoader#getSystemResource"),
        ("bootCpSystemCopies", "ClassLoader#getSystemResources"),
        ("bootCpNamedModule", "Class#getResource"),
    ];
    for (class, call) in [
        ("Late", "late"),
        ("Client", "client"),
        ("Closed", "closedCopy"),
    ] {
        let interface = if class == "Client" {
            "net.fabricmc.api.ClientModInitializer {\n    public void onInitializeClient() {"
        } else {
            "net.fabricmc.api.ModInitializer {\n    public void onInitialize() {"
        };
        sources.push(source(
            &format!("src/{class}.java"),
            &format!(
                "package probe;\npublic class {class} implements {interface}\n        \
                 try {{ ResourceAnswers.{call}(); }}\n        catch (Throwable e) \
                 {{ throw new AssertionError(e); }}\n    }}\n}}\n"
            ),
        ));
    }
    sources.push(source(
        "src/Server.java",
        "package probe;\npublic class Server implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        try { ResourceAnswers.serverJar(); }\n        \
         catch (Throwable e) { throw new AssertionError(e); }\n    }\n}\n",
    ));
    sources.push(source(
        "src/OwnSvc.java",
        "package probe; public interface OwnSvc { String id(); }",
    ));
    sources.push(source(
        "src/OwnSvcImpl.java",
        "package probe; public class OwnSvcImpl implements OwnSvc { public String id() { return \"ok\"; } }",
    ));
    sources.push(source(
        "src/BlockHoundIntegration.java",
        "package reactor.blockhound.integration; public interface BlockHoundIntegration {}",
    ));
    sources.push(source(
        "src/OwnService.java",
        "package probe;\npublic class OwnService implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        var it = java.util.ServiceLoader.load(OwnSvc.class).iterator();\n        \
         if (!it.hasNext() || !\"ok\".equals(it.next().id()) || it.hasNext()) throw new AssertionError();\n    }\n}\n",
    ));
    sources.push(source(
        "src/ShadedService.java",
        "package probe;\npublic class ShadedService implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        java.util.ServiceLoader.load(reactor.blockhound.integration.BlockHoundIntegration.class);\n    }\n}\n",
    ));
    sources.push(source(
        "src/ForeignApp.java",
        "package probe;\npublic class ForeignApp implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        try {\n            new ClassLoader() {}.loadClass(\"com.google.gson.Gson\");\n            \
         throw new AssertionError(\"returned Gson on non-mod ClassLoader\");\n        } catch (ClassNotFoundException e) { throw new AssertionError(e); }\n    }\n}\n",
    ));
    sources.push(source(
        "src/ForeignForName.java",
        "package probe;\npublic class ForeignForName implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        try {\n            Class.forName(\"com.google.gson.Gson\", false, new ClassLoader() {});\n            \
         throw new AssertionError(\"returned Gson on non-mod ClassLoader\");\n        } catch (ClassNotFoundException e) { throw new AssertionError(e); }\n    }\n}\n",
    ));
    sources.push(source(
        "src/ForeignOk.java",
        "package probe;\npublic class ForeignOk implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        try {\n            ClassLoader app = new ClassLoader() {};\n            \
         if (app.loadClass(\"java.lang.String\") != String.class) throw new AssertionError();\n            \
         if (app.loadClass(\"com.sun.tools.javac.Main\") == null) throw new AssertionError();\n            \
         if (app.loadClass(\"net.fabricmc.loader.api.FabricLoader\") == null) throw new AssertionError();\n            \
         if (org.apache.commons.lang3.ClassUtils.getClass(app, \"org.objectweb.asm.Opcodes\") == null) throw new AssertionError();\n            \
         var okBulk = org.apache.commons.lang3.ClassUtils.convertClassNamesToClasses(java.util.List.of(\"java.lang.String\", \"no.such.Missing\"));\n            \
         if (okBulk.size() != 2 || okBulk.get(0) != String.class || okBulk.get(1) != null) throw new AssertionError();\n            \
         ClassLoader underMod = new ClassLoader(ForeignOk.class.getClassLoader()) {};\n            \
         if (underMod.loadClass(\"com.google.gson.Gson\") == null) throw new AssertionError();\n        } catch (ClassNotFoundException e) { throw new AssertionError(e); }\n    }\n}\n",
    ));
    sources.push(source(
        "src/BulkOshi.java",
        "package probe;\npublic class BulkOshi implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        var out = org.apache.commons.lang3.ClassUtils.convertClassNamesToClasses(java.util.List.of(\"oshi.SystemInfo\"));\n        \
         if (out.get(0) == null) throw new AssertionError(\"returned null uncounted\");\n    }\n}\n",
    ));
    sources.push(source(
        "src/BulkOwnMod.java",
        "package probe;\npublic class BulkOwnMod implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        var out = org.apache.commons.lang3.ClassUtils.convertClassNamesToClasses(java.util.List.of(\"probe.BulkOwnMod\"));\n        \
         if (out.get(0) == null) throw new AssertionError(\"returned null uncounted\");\n    }\n}\n",
    ));
    sources.push(source(
        "src/ForeignClassUtils.java",
        "package probe;\npublic class ForeignClassUtils implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        try {\n            Class<?> c = org.apache.commons.lang3.ClassUtils.getClass(new ClassLoader() {}, \"com.google.gson.Gson\");\n            \
         if (c.getName().contains(\"Gson\")) throw new AssertionError(\"got Gson\");\n        } catch (ClassNotFoundException e) { throw new AssertionError(e); }\n    }\n}\n",
    ));
    sources.push(source(
        "src/ForeignMethodType.java",
        "package probe;\npublic class ForeignMethodType implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        var mt = java.lang.invoke.MethodType.fromMethodDescriptorString(\"()Lcom/google/gson/Gson;\", new ClassLoader() {});\n        \
         if (mt.returnType().getName().contains(\"Gson\")) throw new AssertionError(\"got Gson\");\n    }\n}\n",
    ));
    sources.push(source(
        "src/ForeignMethodTypeNull.java",
        "package probe;\npublic class ForeignMethodTypeNull implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        var mt = java.lang.invoke.MethodType.fromMethodDescriptorString(\"()Lcom/google/gson/Gson;\", null);\n        \
         if (mt.returnType().getName().contains(\"Gson\")) throw new AssertionError(\"got Gson\");\n    }\n}\n",
    ));
    sources.push(source(
        "src/ForeignClassDesc.java",
        "package probe;\npublic class ForeignClassDesc implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        try {\n            var lk = java.lang.invoke.MethodHandles.publicLookup().in(org.objectweb.asm.Opcodes.class);\n            \
         Class<?> c = java.lang.constant.ClassDesc.of(\"com.google.gson.Gson\").resolveConstantDesc(lk);\n            \
         if (c.getName().contains(\"Gson\")) throw new AssertionError(\"got Gson\");\n        } catch (ReflectiveOperationException e) { throw new AssertionError(e); }\n    }\n}\n",
    ));
    sources.push(source(
        "src/LoaderUtilAvail.java",
        "package probe;\npublic class LoaderUtilAvail implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        if (org.apache.logging.log4j.util.LoaderUtil.isClassAvailable(\"oshi.SystemInfo\")) throw new AssertionError();\n    }\n}\n",
    ));
    sources.push(source(
        "src/OwnServiceNonModTccl.java",
        "package probe;\npublic class OwnServiceNonModTccl implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        Thread t = new Thread(() -> {\n            \
         Thread.currentThread().setContextClassLoader(ClassLoader.getPlatformClassLoader());\n            \
         if (java.util.ServiceLoader.load(OwnSvc.class).iterator().hasNext()) throw new AssertionError(\"returned mod provider\");\n        \
         });\n        t.start();\n        try { t.join(); } catch (InterruptedException e) { throw new AssertionError(e); }\n    }\n}\n",
    ));
    sources.push(source(
        "src/OwnServiceNullTccl.java",
        "package probe;\npublic class OwnServiceNullTccl implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        Thread t = new Thread(() -> {\n            \
         Thread.currentThread().setContextClassLoader(null);\n            \
         if (java.util.ServiceLoader.load(OwnSvc.class).iterator().hasNext()) throw new AssertionError(\"returned mod provider\");\n        \
         });\n        t.start();\n        try { t.join(); } catch (InterruptedException e) { throw new AssertionError(e); }\n    }\n}\n",
    ));
    sources.push(source(
        "src/OwnServiceChildTccl.java",
        "package probe;\npublic class OwnServiceChildTccl implements net.fabricmc.api.ModInitializer {\n    \
         public void onInitialize() {\n        ClassLoader prev = Thread.currentThread().getContextClassLoader();\n        \
         Thread t = new Thread(() -> {\n            \
         Thread.currentThread().setContextClassLoader(new ClassLoader(prev) {});\n            \
         if (java.util.ServiceLoader.load(OwnSvc.class).iterator().hasNext()) throw new AssertionError(\"returned mod provider\");\n        \
         });\n        t.start();\n        try { t.join(); } catch (InterruptedException e) { throw new AssertionError(e); }\n    }\n}\n",
    ));
    for (class, call) in [
        ("Gone", "Class.forName(\"no.such.Missing\")"),
        ("Library", "Class.forName(\"oshi.SystemInfo\")"),
        (
            "LibMiss",
            "org.objectweb.asm.Opcodes.class.getClassLoader().loadClass(\"oshi.SystemInfo\")",
        ),
        (
            "LibAbsent",
            "org.objectweb.asm.Opcodes.class.getClassLoader().loadClass(\"no.such.Missing\")",
        ),
        (
            "BootAbsent",
            "Class.forName(\"no.such.Missing\", false, null)",
        ),
    ] {
        sources.push(source(
            &format!("src/{class}.java"),
            &format!(
                "package probe;\npublic class {class} implements \
                 net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint {{\n    public void \
                 onPreLaunch() {{\n        try {{\n            {call};\n            \
                 throw new AssertionError(\"{class}\");\n        }} catch (ClassNotFoundException \
                 expected) {{}}\n        // The write asks what the lookup did to the hold.\n        \
                 try {{ java.nio.file.Files.newOutputStream(java.nio.file.Path.of(\"config/{class}\")); \
                 }}\n        catch (java.io.IOException ignored) {{}}\n    }}\n}}\n"
            ),
        ));
    }
    sources.extend(routes.iter().map(|(route, _)| counting(route)));
    sources.extend(late_routes.iter().map(|(route, _)| counting(route)));
    sources.extend(other_routes.iter().map(|(route, _)| counting(route)));
    sources.extend(linked_routes.iter().map(|(route, _)| counting(route)));
    sources.extend(unproven_routes.iter().map(|(route, _)| counting(route)));
    sources.extend(bootcp_routes.iter().map(|(route, _)| counting(route)));
    for (route, _) in client_routes {
        sources.push(source(
            &format!("src/{route}.java"),
            &format!(
                "package probe;\npublic class {route} implements \
                 net.fabricmc.api.ClientModInitializer {{\n    public void \
                 onInitializeClient() {{\n        try {{ ResourceAnswers.counted(\"{route}\"); }}\n        \
                 catch (Exception e) {{ throw new AssertionError(e); }}\n    }}\n}}\n"
            ),
        ));
    }
    javac(
        &["-cp", &format!("{loader}:{}", inputs.cp)],
        &sources,
        &classes,
    );
    let dup = |who: &str| {
        let out = root.join(who.replace(' ', "-"));
        javac(
            &[],
            &[source(
                &format!("dup-{}/Dup.java", who.len()),
                &format!(
                    "package dup; public class Dup {{ static final String WHO = \"{who}\"; }}"
                ),
            )],
            &out,
        );
        fs::read(out.join("dup/Dup.class")).unwrap()
    };
    let bytes = |entry: &str| fs::read(classes.join(entry)).unwrap();
    let nested = jar_with_folders(&[
        (
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"resources_nested","version":"1.0.0"}"#.to_vec(),
        ),
        ("nested/Nested.class", bytes("nested/Nested.class")),
        ("sibling.txt", b"resources_nested".to_vec()),
    ]);
    // Nested in the last mod, and before every other by its own id.
    let first = jar_with_folders(&[
        (
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"a_nested","version":"1.0.0"}"#.to_vec(),
        ),
        ("order.txt", b"a_nested".to_vec()),
    ]);
    let other = root.join("aaa_other.jar");
    fs::write(
        &other,
        jar_with_folders(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"aaa_other","version":"1.0.0"}"#.to_vec(),
            ),
            ("other/Other.class", bytes("other/Other.class")),
            ("dup/Dup.class", dup("first copy")),
            ("order.txt", b"aaa_other".to_vec()),
        ]),
    )
    .unwrap();
    let probe = root.join("zzz_probe.jar");
    let mut entries: Vec<(&str, Vec<u8>)> = vec![
        (
            "fabric.mod.json",
            serde_json::to_vec(&serde_json::json!({
                "schemaVersion": 1, "id": "zzz_probe", "version": "1.0.0",
                "entrypoints": {
                    "main": ["probe.Ok"],
                    "server": routes.map(|(route, _)| format!("probe.{route}")),
                },
                "jars": [{"file": "META-INF/jars/nested.jar"}, {"file": "META-INF/jars/first.jar"}],
            }))
            .unwrap(),
        ),
        ("META-INF/jars/nested.jar", nested),
        ("META-INF/jars/first.jar", first),
        ("probe/data.txt", b"probed".to_vec()),
        ("java/awt/doc-files/Checkbox-1.gif", b"mod copy".to_vec()),
        ("META-INF/LICENSE", b"mod copy".to_vec()),
        ("sibling.txt", b"zzz_probe".to_vec()),
        ("copy.json", br#"{"a": 1}"#.to_vec()),
        ("dup/Dup.class", dup("the second copy")),
        (
            "com/google/gson/Shaded.class",
            bytes("com/google/gson/Shaded.class"),
        ),
    ];
    let counted_classes = routes.map(|(route, _)| format!("probe/{route}.class"));
    for name in [
        "probe/ResourceAnswers.class",
        "probe/ResourceAnswers$Read.class",
        "probe/Ok.class",
    ]
    .into_iter()
    .chain(counted_classes.iter().map(String::as_str))
    {
        entries.push((name, bytes(name)));
    }
    fs::write(&probe, jar_with_folders(&entries)).unwrap();
    let jars = [other, probe];

    let report = launch(&inputs, "main", &jars);
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");
    assert_eq!(report["verdict"], "ran-clean", "{report}");

    every_route_refuses(&launch(&inputs, "server", &jars), &routes);

    // A jar of one mod with `probe.ResourceAnswers` and `entries`, whose `stage` entrypoints are
    // the classes `probe.<class>`.
    let lone = |id: &str, stage: &str, classes: &[&str], extra: &[(&str, &[u8])]| {
        let json = serde_json::json!({
            "schemaVersion": 1, "id": id, "version": "1.0.0",
            "entrypoints": {stage: classes.iter().map(|c| format!("probe.{c}")).collect::<Vec<_>>()},
        });
        let files: Vec<String> = ["ResourceAnswers", "ResourceAnswers$Read"]
            .iter()
            .chain(classes)
            .map(|class| format!("probe/{class}.class"))
            .collect();
        let mut entries = vec![("fabric.mod.json", serde_json::to_vec(&json).unwrap())];
        entries.extend(files.iter().map(|name| (name.as_str(), bytes(name))));
        entries.extend(
            extra
                .iter()
                .map(|(name, content)| (*name, content.to_vec())),
        );
        let jar = root.join(format!("{id}.jar"));
        fs::write(&jar, jar_with_folders(&entries)).unwrap();
        [jar]
    };
    fn route_classes<'a>(routes: &[(&'a str, &str)]) -> Vec<&'a str> {
        routes.iter().map(|(route, _)| *route).collect()
    }

    // No mod before `mixinextras`: its copy of a shared name comes first.
    let late_txt: &[(&str, &[u8])] = &[("late.txt", b"late")];
    let late = lone("zzz_late", "server", &route_classes(&late_routes), late_txt);
    every_route_refuses(&launch(&inputs, "server", &late), &late_routes);
    let report = launch(
        &inputs,
        "main",
        &lone("zzz_late", "main", &["Late"], late_txt),
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    // A closed stream's `Files.copy` is not answered from the entry's bytes.
    let copy_json: &[(&str, &[u8])] = &[("copy.json", br#"{"a": 1}"#)];
    let report = launch(
        &inputs,
        "main",
        &lone("zzz_closed", "main", &["Closed"], copy_json),
    );
    let copy = "java/nio/file/Files#copy(Ljava/io/InputStream;Ljava/nio/file/Path;\
                [Ljava/nio/file/CopyOption;)J";
    assert_eq!(
        counted(&report),
        BTreeMap::from([(copy.to_owned(), 1)]),
        "{report}"
    );

    // One jar's `Class-Path` names another of the launch.
    let shared: &[(&str, &[u8])] = &[("shared.txt", b"a")];
    let manifest: &[u8] = b"Manifest-Version: 1.0\nClass-Path: zzz_b.jar\n\n";
    let [linker] = lone(
        "zzz_a",
        "server",
        &route_classes(&linked_routes),
        &[("shared.txt", b"a"), ("META-INF/MANIFEST.MF", manifest)],
    );
    let [linked] = lone("zzz_b", "server", &[], shared);
    every_route_refuses(
        &launch(&inputs, "server", &[linker, linked]),
        &linked_routes,
    );

    // A shim surface that is not the pinned one says nothing of its game's class path, so only
    // a mod's own entry is answered there.
    let facts = fs::read_to_string(&inputs.facts).unwrap();
    let (header, rows) = facts.split_once('\n').unwrap();
    let format_line = header.rsplit_once(' ').unwrap().0;
    let other_facts = root.join("other-facts.txt");
    let other_digest = "0".repeat(64);
    fs::write(
        &other_facts,
        format!("{format_line} {other_digest}\n{rows}"),
    )
    .unwrap();
    // The launch refuses facts its shim jar does not name, so name them in a copy of the jar.
    let release = inputs.facts.with_file_name("shims.jar");
    let other_shims = root.join("other-shims.jar");
    fs::copy(&release, &other_shims).unwrap();
    let pinned = header.rsplit_once(' ').unwrap().1;
    let mut stamp = Vec::new();
    zip::ZipArchive::new(fs::File::open(&release).unwrap())
        .unwrap()
        .by_name(&format!("META-INF/decaf/shims/{pinned}"))
        .unwrap()
        .read_to_end(&mut stamp)
        .unwrap();
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&other_shims)
        .unwrap();
    let mut appended = ZipWriter::new_append(file).unwrap();
    appended
        .start_file(
            format!("META-INF/decaf/shims/{other_digest}"),
            SimpleFileOptions::default(),
        )
        .unwrap();
    appended.write_all(&stamp).unwrap();
    appended.finish().unwrap();
    let other_inputs = Inputs {
        loader: inputs.loader.clone(),
        facts: other_facts,
        cp: inputs
            .cp
            .replace(release.to_str().unwrap(), other_shims.to_str().unwrap()),
    };
    assert_ne!(other_inputs.cp, inputs.cp);
    let data: &[(&str, &[u8])] = &[("probe/data.txt", b"x")];
    let other = lone(
        "zzz_other_game",
        "server",
        &route_classes(&other_routes),
        data,
    );
    every_route_refuses(&launch(&other_inputs, "server", &other), &other_routes);

    // Another Mixin on the class path: the index is not this launch's, so nothing is absent.
    // Real Fabric answers null and an empty list here; Decaf cannot prove it.
    let mixin = inputs
        .cp
        .split(':')
        .find(|entry| {
            entry
                .rsplit('/')
                .next()
                .unwrap()
                .starts_with("sponge-mixin")
        })
        .expect("the pinned Mixin jar on DECAF_FABRIC_CP");
    let other_mixin = root.join("sponge-mixin-other.jar");
    fs::copy(mixin, &other_mixin).unwrap();
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&other_mixin)
        .unwrap();
    let mut appended = ZipWriter::new_append(file).unwrap();
    appended
        .start_file("another.txt", SimpleFileOptions::default())
        .unwrap();
    appended.finish().unwrap();
    let unproven_inputs = Inputs {
        loader: inputs.loader.clone(),
        facts: inputs.facts.clone(),
        cp: inputs.cp.replace(mixin, other_mixin.to_str().unwrap()),
    };
    assert_ne!(unproven_inputs.cp, inputs.cp);
    let unproven = lone(
        "zzz_unproven",
        "server",
        &route_classes(&unproven_routes),
        data,
    );
    every_route_refuses(
        &launch(&unproven_inputs, "server", &unproven),
        &unproven_routes,
    );

    // A class lookup asks the same judge (`RealLoads`, the file hold's signs). A name no jar of
    // the launch has releases nothing; a server library's, which Decaf lacks here, does; and
    // without the proof any name the JDK and the mods lack may be one.
    // B2: a miss through a library's own loader for a MAYBE name (`oshi.SystemInfo`) is counted
    // once and ends the hold; its negative twin (`no.such.Missing`) is clean and leaves the hold;
    // a mod loader miss (`Library`) is counted once, not double-counted.
    // NB1: `Class.forName(name, false, null)` is clean when `JDK_JAVA_OPTIONS` is unset, and
    // counted + ends the hold when `JDK_JAVA_OPTIONS` sets `--add-modules`.
    let boot_env: &[(&str, &str)] = &[("JDK_JAVA_OPTIONS", "--add-modules jdk.incubator.vector")];
    for (inputs, id, class, env, released, expected_counts) in [
        (
            &inputs,
            "zzz_gone",
            "Gone",
            &[][..],
            "the end of the entrypoints",
            vec![("no/such/Missing#<load>()V", 1u64)],
        ),
        (
            &inputs,
            "zzz_library",
            "Library",
            &[][..],
            "a lookup of oshi/SystemInfo, which Decaf lacks",
            vec![("oshi/SystemInfo#<load>()V", 1)],
        ),
        (
            &inputs,
            "zzz_lib_miss",
            "LibMiss",
            &[][..],
            "a lookup of oshi/SystemInfo, which Decaf lacks",
            vec![("oshi/SystemInfo#<load>()V", 1)],
        ),
        (
            &inputs,
            "zzz_lib_absent",
            "LibAbsent",
            &[][..],
            "the end of the entrypoints",
            vec![],
        ),
        (
            &inputs,
            "zzz_boot_absent",
            "BootAbsent",
            &[][..],
            "the end of the entrypoints",
            vec![],
        ),
        (
            &inputs,
            "zzz_boot_opts",
            "BootAbsent",
            boot_env,
            "a lookup of no/such/Missing, which Decaf lacks",
            vec![("no/such/Missing#<load>()V", 1)],
        ),
        (
            &unproven_inputs,
            "zzz_gone",
            "Gone",
            &[][..],
            "a lookup of no/such/Missing, which Decaf lacks",
            vec![("no/such/Missing#<load>()V", 1)],
        ),
    ] {
        let mut args = vec![PathBuf::from("--fabric-epoch-ladder")];
        args.extend(lone(id, "preLaunch", &[class], &[]));
        let report = launch_env(inputs, "preLaunch,main,server", &args, env);
        assert_eq!(report["failed"], serde_json::json!([]), "{id}: {report}");
        let hold = &report["fabric_bootstrap_hold"];
        assert_eq!(hold["held"], true, "{id}: {report}");
        assert_eq!(hold["released_by"], released, "{id}: {report}");
        let mut expected = BTreeMap::new();
        for (member, count) in expected_counts {
            expected.insert(member.to_owned(), count);
        }
        assert_eq!(counted(&report), expected, "{id}: {report}");
    }

    // NB2: `-Xbootclasspath/a:` in `JAVA_TOOL_OPTIONS` adds non-`jrt:` resources that
    // `ClassResources.jdk` cannot distinguish from Decaf's own class path, so absence is unproven.
    let tool_opts = match std::env::var("JAVA_TOOL_OPTIONS") {
        Ok(existing) if !existing.is_empty() => format!("{existing} -Xbootclasspath/a:/tmp"),
        _ => "-Xbootclasspath/a:/tmp".to_owned(),
    };
    let boot_cp = lone("zzz_bootcp", "server", &route_classes(&bootcp_routes), data);
    every_route_refuses(
        &launch_env(
            &inputs,
            "server",
            &boot_cp,
            &[("JAVA_TOOL_OPTIONS", tool_opts.as_str())],
        ),
        &bootcp_routes,
    );

    // NB3: a non-mod `ClassLoader` subclass (`new ClassLoader() {}`, parent = application loader)
    // must not return server-only library classes from Decaf's `--cp`, while JDK and launcher
    // classes (and a subclass parented to the mod loader) still succeed cleanly.
    for (id, class, member, has_anon) in [
        (
            "zzz_foreign_app",
            "ForeignApp",
            "java/lang/ClassLoader#loadClass(Ljava/lang/String;)Ljava/lang/Class;",
            true,
        ),
        (
            "zzz_foreign_forname",
            "ForeignForName",
            "java/lang/Class#forName(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;",
            true,
        ),
        (
            "zzz_bulk_oshi",
            "BulkOshi",
            "org/apache/commons/lang3/ClassUtils#convertClassNamesToClasses(Ljava/util/List;)Ljava/util/List;",
            false,
        ),
        (
            "zzz_bulk_own_mod",
            "BulkOwnMod",
            "org/apache/commons/lang3/ClassUtils#convertClassNamesToClasses(Ljava/util/List;)Ljava/util/List;",
            false,
        ),
        (
            "zzz_foreign_classutils",
            "ForeignClassUtils",
            "org/apache/commons/lang3/ClassUtils#getClass(Ljava/lang/ClassLoader;Ljava/lang/String;)Ljava/lang/Class;",
            true,
        ),
        (
            "zzz_foreign_mt",
            "ForeignMethodType",
            "java/lang/invoke/MethodType#fromMethodDescriptorString(Ljava/lang/String;Ljava/lang/ClassLoader;)Ljava/lang/invoke/MethodType;",
            true,
        ),
        (
            "zzz_foreign_mt_null",
            "ForeignMethodTypeNull",
            "java/lang/invoke/MethodType#fromMethodDescriptorString(Ljava/lang/String;Ljava/lang/ClassLoader;)Ljava/lang/invoke/MethodType;",
            false,
        ),
        (
            "zzz_foreign_classdesc",
            "ForeignClassDesc",
            "java/lang/constant/ClassDesc#resolveConstantDesc(Ljava/lang/invoke/MethodHandles$Lookup;)Ljava/lang/Class;",
            false,
        ),
        (
            "zzz_loaderutil_avail",
            "LoaderUtilAvail",
            "org/apache/logging/log4j/util/LoaderUtil#isClassAvailable(Ljava/lang/String;)Z",
            false,
        ),
    ] {
        let mut extra_classes = Vec::new();
        if has_anon {
            extra_classes.push((
                format!("probe/{class}$1.class"),
                bytes(&format!("probe/{class}$1.class")),
            ));
        }
        let extra_refs: Vec<(&str, &[u8])> = extra_classes
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        let report = launch(&inputs, "main", &lone(id, "main", &[class], &extra_refs));
        extra_classes.clear();
        assert_eq!(
            counted(&report),
            BTreeMap::from([(member.to_owned(), 1)]),
            "{id}: {report}"
        );
        assert!(
            !report["failed"].to_string().contains("AssertionError"),
            "{id}: {report}"
        );
    }
    let foreign_ok_extra = [
        ("probe/ForeignOk$1.class", bytes("probe/ForeignOk$1.class")),
        ("probe/ForeignOk$2.class", bytes("probe/ForeignOk$2.class")),
    ];
    let foreign_ok_refs: Vec<(&str, &[u8])> = foreign_ok_extra
        .iter()
        .map(|(k, v)| (*k, v.as_slice()))
        .collect();
    let report = launch(
        &inputs,
        "main",
        &lone("zzz_foreign_ok", "main", &["ForeignOk"], &foreign_ok_refs),
    );
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    // NB4: `ServiceLoader.load` of a mod-defined service answers cleanly when no missing jar holds
    // a provider file, and counts when a server library in the index holds one.
    let own_svc_extra = [
        ("probe/OwnSvc.class", bytes("probe/OwnSvc.class")),
        ("probe/OwnSvcImpl.class", bytes("probe/OwnSvcImpl.class")),
        (
            "META-INF/services/probe.OwnSvc",
            b"probe.OwnSvcImpl\n".to_vec(),
        ),
    ];
    let own_svc_refs: Vec<(&str, &[u8])> = own_svc_extra
        .iter()
        .map(|(k, v)| (*k, v.as_slice()))
        .collect();
    let report = launch(
        &inputs,
        "main",
        &lone("zzz_own_svc", "main", &["OwnService"], &own_svc_refs),
    );
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    // B-LN3: 1-arg ServiceLoader.load with a non-mod, null, or child TCCL must count and never
    // return mod providers uncounted.
    for (id, class, has_anon) in [
        ("zzz_own_svc_nonmod_tccl", "OwnServiceNonModTccl", false),
        ("zzz_own_svc_null_tccl", "OwnServiceNullTccl", false),
        ("zzz_own_svc_child_tccl", "OwnServiceChildTccl", true),
    ] {
        let mut extra = own_svc_extra.to_vec();
        let anon_name = format!("probe/{class}$1.class");
        if has_anon {
            extra.push((&anon_name, bytes(&anon_name)));
        }
        let refs: Vec<(&str, &[u8])> = extra.iter().map(|(k, v)| (*k, v.as_slice())).collect();
        let report = launch(&inputs, "main", &lone(id, "main", &[class], &refs));
        assert_eq!(
            counted(&report),
            BTreeMap::from([(
                "java/util/ServiceLoader#load(Ljava/lang/Class;)Ljava/util/ServiceLoader;"
                    .to_owned(),
                1
            )]),
            "{id}: {report}"
        );
        assert!(
            !report["failed"].to_string().contains("AssertionError"),
            "{id}: {report}"
        );
    }

    let shaded_svc_extra = [(
        "reactor/blockhound/integration/BlockHoundIntegration.class",
        bytes("reactor/blockhound/integration/BlockHoundIntegration.class"),
    )];
    let shaded_svc_refs: Vec<(&str, &[u8])> = shaded_svc_extra
        .iter()
        .map(|(k, v)| (*k, v.as_slice()))
        .collect();
    let report = launch(
        &inputs,
        "main",
        &lone(
            "zzz_shaded_svc",
            "main",
            &["ShadedService"],
            &shaded_svc_refs,
        ),
    );
    assert_eq!(report["verdict"], "refused", "{report}");
    assert_eq!(
        counted(&report),
        BTreeMap::from([(
            "java/util/ServiceLoader#load(Ljava/lang/Class;)Ljava/util/ServiceLoader;".to_owned(),
            1
        )]),
        "{report}"
    );
    // Confirm the pinned client jar has no `META-INF/services/` entry (assumed by `serviceComplete`).
    if let Some(client_jar) = std::env::var_os("DECAF_FABRIC_CLIENT_JAR").map(PathBuf::from) {
        let zip = zip::ZipArchive::new(fs::File::open(&client_jar).unwrap()).unwrap();
        let services: Vec<String> = zip
            .file_names()
            .filter_map(|n| n.ok())
            .filter(|n| n.starts_with("META-INF/services/"))
            .map(std::borrow::Cow::into_owned)
            .collect();
        assert!(
            services.is_empty(),
            "pinned client jar has META-INF/services/: {services:?}"
        );
    }

    // The server jar of the pinned launch proves the same, and its libraries are on the mod
    // loader. The test needs the jar itself, so it is skipped without it.
    if let Some(server) = std::env::var_os("DECAF_SERVER_JAR") {
        let cache = root.join("cache");
        let entry = lone("zzz_server_jar", "main", &["Server"], &[]);
        let mut args = vec![PathBuf::from("--fabric-server-jar"), PathBuf::from(server)];
        args.extend(entry);
        let report = launch_env(
            &inputs,
            "main",
            &args,
            &[("DECAF_CACHE_DIR", cache.to_str().unwrap())],
        );
        assert_eq!(report["failed"], serde_json::json!([]), "{report}");
        assert_eq!(counted(&report), BTreeMap::new(), "{report}");
    }

    // A client: its game jar may hold names under `META-INF/`, so those are not the JDK's alone.
    let report = launch(
        &inputs,
        "client",
        &lone("aaa_client", "client", &["Client"], &[]),
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");
    let client = lone("aaa_client", "client", &route_classes(&client_routes), &[]);
    every_route_refuses(&launch(&inputs, "client", &client), &client_routes);
}

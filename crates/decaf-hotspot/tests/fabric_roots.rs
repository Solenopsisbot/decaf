//! realpack-r7/r8: a jar mod's roots on HotSpot against the real Fabric Loader 0.20.1
//! (`docs/hotspot/fabric.md`, "Mod roots"), in the install Decaf presents: the game at
//! `/horizon/game`, mods in `/horizon/mods`.
//!
//! 1. `tests/roots/RootsOracle.java` builds, with the real loader's own classes, the containers
//!    Fabric builds for a jar in `/horizon/mods` and for its Jar-in-Jar mod (extracted, as Fabric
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
//!    over a jar path, `Class#getProtectionDomain` (its `CodeSource` location is a host path),
//!    the origin's `getPaths`, a built-in's `findPath`, a `null` name, a `Files` call that
//!    leaves the archive (a copy to a default file-system path), a default path's
//!    `getFileSystem` and `Files.probeContentType` (the host's type detectors). The launch must
//!    count exactly those; the mod's own directory stream runs its own code, uncounted.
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
use std::io::{Cursor, Write};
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
    let cp = std::iter::once(release.to_str().unwrap().to_owned())
        .chain(
            cp.split(':')
                .filter(|entry| !entry.is_empty() && !entry.ends_with("shims-fabric.jar"))
                .map(str::to_owned),
        )
        .collect::<Vec<_>>()
        .join(":");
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

/// One `decaf-hotspot run` over `jars`: the parsed report.
fn launch(inputs: &Inputs, kind: &str, jars: &[PathBuf]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .args(["run", "--kind", kind, "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .args(jars)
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

/// A Fabric Loader log line: `[hh:mm:ss] [LEVEL] ...`.
fn is_loader_log(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() > 11 && b[0] == b'[' && b[3] == b':' && b[6] == b':' && b[9] == b']'
}

const PROBE_JSON: &str = r#"{"schemaVersion":1,"id":"roots_probe","version":"1.0.0","entrypoints":{"main":["probe.Probe"],"server":["probe.Counted"]},"jars":[{"file":"META-INF/jars/rootslib.jar"}]}"#;
const LIB_JSON: &str = r#"{"schemaVersion":1,"id":"roots_lib","version":"1.0.0"}"#;

/// The probe's `assets/` entries, which the oracle's jar holds too.
fn probe_assets() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (
            "assets/roots/lang/en_us.json",
            b"{\n  \"roots.hello\": \"Hello\"\n}\n".to_vec(),
        ),
        ("assets/roots/textures/x.png", b"PNG".to_vec()),
    ]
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
    fs::create_dir_all(install.join("horizon/mods")).unwrap();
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
    fs::write(install.join("horizon/mods/roots-probe.jar"), jar(&twin)).unwrap();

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
    let oracle = Command::new("java")
        .arg("-Dstdout.encoding=UTF-8")
        .arg("-cp")
        .arg(format!("{}:{loader}", oracle_classes.display()))
        .arg("RootsOracle")
        .arg(&install)
        .args([
            "roots_probe",
            "roots-probe.jar",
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
        oracle.contains("roots_probe fs.toString = /horizon/mods/roots-probe.jar\n")
            && oracle.contains(
                "roots_lib fs.toString = /horizon/game/.fabric/processedMods/roots_lib-1.0.0-"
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
        String seen = RootLines.render("roots_probe", container) + RootLines.render("roots_lib", lib);
        if (!seen.equals(EXPECTED)) {{
            throw new AssertionError("HotSpot's roots differ from the real loader's:\n" + seen);
        }}
        // Every uncounted channel that could name a mod jar: none may hold a host path.
        List<String> texts = new ArrayList<>();
        texts.add(seen);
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
        if (!container.getOrigin().toString().equals("/horizon/mods/roots-probe.jar")) {{
            throw new AssertionError(container.getOrigin().toString());
        }}
        texts.add(String.valueOf(Probe.class.getResource("/fabric.mod.json")));
        texts.add(String.valueOf(Probe.class.getClassLoader().getResource("fabric.mod.json")));
        texts.add(String.valueOf(Probe.class.getClassLoader()));
        texts.add(String.valueOf(loader.getGameDir()));
        texts.add(String.valueOf(loader.getConfigDir()));
        for (StackTraceElement frame : new Throwable().getStackTrace()) texts.add(String.valueOf(frame));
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
    fs::write(
        src.join("Counted.java"),
        r#"package probe;
import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import java.nio.file.Files;
import java.nio.file.Path;
public class Counted implements DedicatedServerModInitializer {
    public static Object kept;
    @Override public void onInitializeServer() {
        var loader = FabricLoader.getInstance();
        var container = loader.getModContainer("roots_probe").get();
        Path root = container.getRootPath();
        // Each counted call whose answer cannot be a placeholder (a final class) throws once
        // counted, so each is caught. Each of the first four would hand out a host path or
        // object: the provider (whose file systems are keyed by host paths), the archive's
        // file store (a host volume), the code source location, the origin's paths.
        try { kept = root.getFileSystem().provider(); } catch (Throwable counted) { kept = counted; }
        try { kept = Files.getFileStore(root.resolve("fabric.mod.json")); } catch (Throwable counted) { kept = counted; }
        try { kept = Counted.class.getProtectionDomain(); } catch (Throwable counted) { kept = counted; }
        try { kept = container.getOrigin().getPaths(); } catch (Throwable counted) { kept = counted; }
        try { kept = loader.getModContainer("minecraft").get().findPath("x"); } catch (Throwable counted) { kept = counted; }
        try { kept = container.findPath(null); } catch (Throwable counted) { kept = counted; }
        try {
            kept = Files.copy(container.findPath("fabric.mod.json").get(), Path.of("copied.json"));
        } catch (Throwable counted) { kept = counted; }
        try { kept = Path.of("x").getFileSystem(); } catch (Throwable counted) { kept = counted; }
        // Over a jar path too: the JDK would ask the host's type detectors.
        try { kept = Files.probeContentType(root.resolve("assets/roots/textures/x.png")); } catch (Throwable counted) { kept = counted; }
        // A mod's own directory stream runs its own `iterator()`: nothing to count.
        java.nio.file.DirectoryStream<Path> own = new Own();
        kept = own.iterator();
    }
    static final class Own implements java.nio.file.DirectoryStream<Path> {
        @Override public java.util.Iterator<Path> iterator() { return java.util.Collections.emptyIterator(); }
        @Override public void close() {}
    }
}"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(
        &["-cp", loader],
        &[
            src.join("RootLines.java"),
            src.join("Probe.java"),
            src.join("Counted.java"),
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
    let probe = mods.join("roots-probe.jar");
    fs::write(&probe, jar(&entries)).unwrap();

    let report = launch(&inputs, "main", std::slice::from_ref(&probe));
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    // 3. What stays counted, each once. A container's `findPath` is counted under the member
    // its shim stub names, twice (the built-in's, the `null` name).
    let report = launch(&inputs, "server", std::slice::from_ref(&probe));
    let mut counts = counted(&report);
    let find: u64 = counts
        .iter()
        .filter(|(key, _)| key.ends_with("#findPath(Ljava/lang/String;)Ljava/util/Optional;"))
        .map(|(_, n)| n)
        .sum();
    assert_eq!(find, 2, "{report}");
    counts.retain(|key, _| !key.ends_with("#findPath(Ljava/lang/String;)Ljava/util/Optional;"));
    let paths: u64 = counts
        .iter()
        .filter(|(key, _)| key.ends_with("#getPaths()Ljava/util/List;"))
        .map(|(_, n)| n)
        .sum();
    assert_eq!(paths, 1, "{report}");
    counts.retain(|key, _| !key.ends_with("#getPaths()Ljava/util/List;"));
    assert_eq!(
        counts,
        BTreeMap::from([
            (
                "java/nio/file/FileSystem#provider()Ljava/nio/file/spi/FileSystemProvider;"
                    .to_owned(),
                1
            ),
            (
                "java/nio/file/Files#getFileStore(Ljava/nio/file/Path;)Ljava/nio/file/FileStore;"
                    .to_owned(),
                1
            ),
            (
                "java/lang/Class#getProtectionDomain()Ljava/security/ProtectionDomain;".to_owned(),
                1
            ),
            (
                "java/nio/file/Files#copy(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;"
                    .to_owned(),
                1
            ),
            (
                "java/nio/file/Path#getFileSystem()Ljava/nio/file/FileSystem;".to_owned(),
                1
            ),
            (
                "java/nio/file/Files#probeContentType(Ljava/nio/file/Path;)Ljava/lang/String;"
                    .to_owned(),
                1
            ),
        ]),
        "{report}"
    );
}

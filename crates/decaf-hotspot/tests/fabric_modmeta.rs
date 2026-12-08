//! hotspot-modmeta: a mod's view of Fabric Loader's `ModContainer` metadata and origin on
//! HotSpot, against the real Fabric Loader 0.20.1 (`docs/hotspot/fabric.md`, "ModContainer
//! metadata").
//!
//! 1. `tests/modmeta/Oracle.java` builds, with the real loader's own classes, the container
//!    Fabric builds for each case: a jar in the mods folder (`createPlain` over its real path)
//!    and a Jar-in-Jar archive (`createNested` under one parent). It renders each container with
//!    `tests/modmeta/Lines.java`. Its output must be `tests/modmeta/expected.txt` (jar paths
//!    masked as `MODS`), which pins what the loader says.
//! 2. A probe mod (`probe.Probe`) renders the same lines through the API on HotSpot, over the
//!    same jars at the same paths, and throws if they differ from the oracle's. The launch must
//!    be `ran-clean` with nothing counted.
//! 3. `probe.Counted` takes what stays counted (`getVersion` without an exact `Version` shim, a
//!    built-in mod's metadata, a path) and the launch must count exactly those.
//!
//! Inputs (skipped without them, failed with `DECAF_REQUIRE_MODMETA=1`):
//! * `DECAF_FABRIC_LOADER_JAR`: `fabric-loader-0.20.1.jar` (sha256 `d0c5a082…5110ad`, the 26.3
//!   server's library).
//! * `DECAF_MODMETA_SHIMS`: a production Fabric shim release directory (`facts.txt`,
//!   `shims.jar`; `decaf-hotspot-shims/<release>/fabric.tgz`). The spike surface in `facts/`
//!   lacks the loader's implementation classes, which are what a mod sees here.
//! * `DECAF_FABRIC_CP`: the runtime classes and libraries (`scripts/build.sh`); its generated
//!   shim jar is swapped for the release's.
//!
//! Run the whole suite under `unshare -rn` (the gate does): the oracle starts loader code.
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

const CASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/modmeta");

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
    // The build's own shim jar out, the release's in, everything else (runtime classes,
    // libraries) as the build put it.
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

fn case(name: &str) -> Vec<u8> {
    fs::read(Path::new(CASES).join("cases").join(name)).unwrap()
}

/// The oracle's arguments for the cases `expected.txt` holds, with `mods` as the jar folder.
fn oracle_args(mods: &Path) -> Vec<String> {
    let cases = Path::new(CASES).join("cases");
    let file = |name: &str| cases.join(name).to_str().unwrap().to_owned();
    let jar = |name: &str| mods.join(name).to_str().unwrap().to_owned();
    let mut args = Vec::new();
    for (label, json, jar_name) in [
        ("full", "full.json", "full.jar"),
        ("minimal", "minimal.json", "minimal.jar"),
        ("emptyname", "emptyname.json", "emptyname.jar"),
        ("client", "client.json", "client.jar"),
    ] {
        args.extend(["plain".into(), label.into(), file(json), jar(jar_name)]);
    }
    args.extend([
        "nested".into(),
        "lib".into(),
        file("nested.json"),
        file("full.json"),
        "META-INF/jars/lib-0.3.0.jar".into(),
    ]);
    args
}

/// One `decaf-hotspot run` over the case jars: the parsed report.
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

#[test]
fn a_mod_sees_the_real_loaders_metadata_and_origin_or_a_count() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = Work(std::env::temp_dir().join(format!("decaf-modmeta-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    let mods = work.0.join("mods");
    fs::create_dir_all(&mods).unwrap();
    let mods = fs::canonicalize(&mods).unwrap();
    let loader = inputs.loader.to_str().unwrap();

    // The jars, written before the oracle runs: it reads their real paths.
    let nested = jar(&[("fabric.mod.json", case("nested.json"))]);
    for (file, json) in [
        ("minimal.jar", "minimal.json"),
        ("emptyname.jar", "emptyname.json"),
        ("client.jar", "client.json"),
    ] {
        fs::write(mods.join(file), jar(&[("fabric.mod.json", case(json))])).unwrap();
    }

    // 1. The real loader's answers, pinned.
    let oracle_classes = work.0.join("oracle");
    javac(
        &["-cp", loader],
        &[
            Path::new(CASES).join("Oracle.java"),
            Path::new(CASES).join("Lines.java"),
        ],
        &oracle_classes,
    );
    // `full.jar` is written below with the probe's classes; the oracle needs only its path.
    fs::write(mods.join("full.jar"), b"").unwrap();
    let run_oracle = |args: Vec<String>| -> String {
        // `stdout.encoding` pins UTF-8 whatever the box's locale (a POSIX locale prints `é` as
        // `?`).
        let oracle = Command::new("java")
            .arg("-Dstdout.encoding=UTF-8")
            .arg("-cp")
            .arg(format!("{}:{loader}", oracle_classes.display()))
            .arg("Oracle")
            .args(args)
            // The loader writes `fabricloader.log` to its working directory: keep it out of the
            // tree.
            .current_dir(&work.0)
            .output()
            .unwrap();
        assert!(
            oracle.status.success(),
            "{}",
            String::from_utf8_lossy(&oracle.stderr)
        );
        // The loader's own log lines (`[hh:mm:ss] [WARN] ...`, e.g. the non-semver `abc`
        // warning) share stdout and carry a timestamp: dropped.
        String::from_utf8(oracle.stdout)
            .unwrap()
            .replace(mods.to_str().unwrap(), "MODS")
            .lines()
            .filter(|line| !is_loader_log(line))
            .map(|line| format!("{line}\n"))
            .collect()
    };
    let oracle = run_oracle(oracle_args(&mods));
    assert_eq!(
        oracle,
        fs::read_to_string(Path::new(CASES).join("expected.txt")).unwrap(),
        "the real loader no longer prints tests/modmeta/expected.txt"
    );

    // The loader's own `fabricloader` mod, from the real jar's own `fabric.mod.json` (the
    // document `fabric_exact.rs` embeds): no expected file, the jar is the reference. Its
    // origin is the real loader jar's path, which HotSpot counts, so its lines are left out.
    let loader_json = work.0.join("fabricloader.json");
    {
        let mut archive = zip::ZipArchive::new(fs::File::open(&inputs.loader).unwrap()).unwrap();
        let mut document = Vec::new();
        std::io::Read::read_to_end(
            &mut archive.by_name("fabric.mod.json").unwrap(),
            &mut document,
        )
        .unwrap();
        fs::write(&loader_json, document).unwrap();
    }
    let loader_lines: String = run_oracle(vec![
        "plain".into(),
        "loader".into(),
        loader_json.to_str().unwrap().into(),
        loader.into(),
    ])
    .lines()
    .filter(|line| !line.contains(" origin."))
    .map(|line| format!("{line}\n"))
    .collect();
    assert!(
        loader_lines.contains("loader meta.name = Fabric Loader\n")
            && loader_lines.contains("loader container.toString = fabricloader 0.20.1\n"),
        "{loader_lines}"
    );

    // 2. The probe: what HotSpot answers must be the oracle's lines for the cases the launch
    // holds (`client` is skipped on a dedicated server), less `getVersion`'s (counted until the
    // version crosses as `SemanticVersionImpl`), with the real paths back in.
    let expected: String = oracle
        .lines()
        .chain(loader_lines.lines())
        .filter(|line| !line.starts_with("client ") && !line.contains(" version."))
        .map(|line| format!("{}\n", line.replace("MODS", mods.to_str().unwrap())))
        .collect();
    let src = work.0.join("src/probe");
    fs::create_dir_all(&src).unwrap();
    let lines = format!(
        "package probe;\n{}",
        fs::read_to_string(Path::new(CASES).join("Lines.java")).unwrap()
    );
    fs::write(src.join("Lines.java"), lines).unwrap();
    fs::write(
        src.join("Probe.java"),
        format!(
            r#"package probe;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
public class Probe implements ModInitializer {{
    static final String EXPECTED = {expected:?};
    @Override public void onInitialize() {{
        StringBuilder actual = new StringBuilder();
        String[][] cases = {{{{"full", "modmeta_full"}}, {{"minimal", "modmeta_min"}},
                {{"emptyname", "modmeta_empty"}}, {{"lib", "modmeta_lib"}}}};
        for (String[] c : cases) {{
            actual.append(Lines.render(c[0], FabricLoader.getInstance().getModContainer(c[1]).get(), false));
        }}
        actual.append(Lines.render("loader", FabricLoader.getInstance().getModContainer("fabricloader").get(), false, false));
        if (!actual.toString().equals(EXPECTED)) throw new AssertionError(actual.toString());
        // Every container answers its metadata's class and id, as Servux's
        // `StringUtils.getModVersion` needs when it loops `getAllMods()`. `java` and
        // `minecraft` are `ModCandidateImpl.createBuiltin`'s, the loader's own is its jar's
        // schema-1 document (Fabric Loader 0.20.1's bytecode; the oracle builds neither).
        String[][] ids = {{{{"java", "net.fabricmc.loader.impl.discovery.BuiltinMetadataWrapper"}},
                {{"minecraft", "net.fabricmc.loader.impl.discovery.BuiltinMetadataWrapper"}},
                {{"fabricloader", "net.fabricmc.loader.impl.metadata.V1ModMetadata"}}}};
        for (String[] c : ids) {{
            var meta = FabricLoader.getInstance().getModContainer(c[0]).get().getMetadata();
            if (!meta.getClass().getName().equals(c[1]) || !meta.getId().equals(c[0])
                    || meta != FabricLoader.getInstance().getModContainer(c[0]).get().getMetadata())
                throw new AssertionError(c[0] + " " + meta.getClass().getName());
        }}
        int seen = 0;
        for (var container : FabricLoader.getInstance().getAllMods()) {{
            if (container.getMetadata().getId().equals("modmeta_full")) seen++;
        }}
        if (seen != 1) throw new AssertionError("getAllMods: " + seen);
    }}
}}"#
        ),
    )
    .unwrap();
    fs::write(
        src.join("Counted.java"),
        r#"package probe;
import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.loader.api.FabricLoader;
public class Counted implements DedicatedServerModInitializer {
    public static Object kept;
    @Override public void onInitializeServer() {
        var loader = FabricLoader.getInstance();
        kept = loader.getModContainer("modmeta_full").get().getMetadata().getVersion();
        kept = loader.getModContainer("minecraft").get().getMetadata().getContact();
        kept = loader.getModContainer("modmeta_full").get().getRootPaths();
        kept = loader.getModContainer("fabricloader").get().getOrigin();
        kept = loader.getModContainer("modmeta_full").get().getMetadata().getAuthors();
    }
}"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(
        &["-cp", loader],
        &[
            src.join("Lines.java"),
            src.join("Probe.java"),
            src.join("Counted.java"),
        ],
        &classes,
    );
    let mut entries = vec![
        ("fabric.mod.json", case("full.json")),
        ("META-INF/jars/lib-0.3.0.jar", nested),
    ];
    for class in ["Lines", "Probe", "Counted"] {
        entries.push((
            match class {
                "Lines" => "probe/Lines.class",
                "Probe" => "probe/Probe.class",
                _ => "probe/Counted.class",
            },
            fs::read(classes.join(format!("probe/{class}.class"))).unwrap(),
        ));
    }
    fs::write(mods.join("full.jar"), jar(&entries)).unwrap();
    let jars: Vec<PathBuf> = ["full.jar", "minimal.jar", "emptyname.jar"]
        .iter()
        .map(|name| mods.join(name))
        .collect();

    let report = launch(&inputs, "main", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    // 3. What stays counted, each once, under the member the shim stub names.
    let report = launch(&inputs, "server", &jars);
    let counts = counted(&report);
    assert_eq!(
        counts,
        BTreeMap::from([
            (
                "net/fabricmc/loader/impl/metadata/V1ModMetadata#getVersion()Lnet/fabricmc/loader/api/Version;"
                    .to_owned(),
                1
            ),
            (
                "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper#getContact()Lnet/fabricmc/loader/api/metadata/ContactInformation;"
                    .to_owned(),
                1
            ),
            (
                "net/fabricmc/loader/impl/ModContainerImpl#getRootPaths()Ljava/util/List;".to_owned(),
                1
            ),
            (
                "net/fabricmc/loader/impl/ModContainerImpl#getOrigin()Lnet/fabricmc/loader/api/metadata/ModOrigin;"
                    .to_owned(),
                1
            ),
            (
                "net/fabricmc/loader/impl/metadata/V1ModMetadata#getAuthors()Ljava/util/Collection;"
                    .to_owned(),
                1
            ),
        ]),
        "{report}"
    );
}

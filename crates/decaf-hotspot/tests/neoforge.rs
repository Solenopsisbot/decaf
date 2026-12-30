//! One fixture jar on both runtimes. The lifecycle steps the two probes share must agree.
//! The steps only HotSpot performs are asserted on HotSpot alone and labelled HotSpot-only:
//! they are places where HotSpot is deliberately more correct than the interpreter, not parity.
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Registration name suffixes of the steps both probes run, in order.
const SHARED: [&str; 6] = [
    "constructor",
    "test_data",
    "setup",
    "subscriber",
    "deferred",
    "imc",
];
/// HotSpot-only: the constructor is given the real `Dist.DEDICATED_SERVER`. The interpreter
/// passes a marker string (issue #711), so this branch does not run there.
const HOTSPOT_ONLY_DIST: &str = "dedicated_server_dist";
/// HotSpot-only: the attachment `RegisterEvent` evaluates the supplier and binds the holder.
/// The interpreter's standalone probe records the declaration and never calls the supplier.
const HOTSPOT_ONLY_ATTACHMENT: &str = "attachment_supplier";

fn registrations(report: &Value) -> Vec<Value> {
    report["registrations"].as_array().unwrap().clone()
}

/// The registration rows whose id ends with `name`.
fn named(report: &Value, name: &str) -> Vec<Value> {
    registrations(report)
        .into_iter()
        .filter(|r| r["id"].as_str().is_some_and(|id| id.ends_with(name)))
        .collect()
}

fn failed(report: &Value) -> Vec<String> {
    report["failed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.as_str().unwrap().to_owned())
        .collect()
}

fn counted(report: &Value, key: &str) -> usize {
    report["unknown_host_calls"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row[0] == key)
        .map(|row| row[1].as_u64().unwrap() as usize)
        .sum()
}

#[test]
fn neoforge_lifecycle_matches_the_interpreter() {
    let temp = build();
    let work = temp.path();
    let hotspot = Path::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    let probe = |jar: &str| hotspot_report(hotspot, work, &[], jar);
    let hs = probe("example.jar");
    let native = interpreter_report(work, "example.jar");

    // ---- Shared steps: constructor, attachment declaration, setup, subscriber, deferred
    // ---- work and IMC. Both runtimes record the same six registrations in the same order.
    assert_eq!(native["verdict"], hs["verdict"], "verdict\n{native}\n{hs}");
    for name in SHARED {
        assert_eq!(named(&hs, name).len(), 1, "HotSpot `{name}`\n{hs}");
        assert_eq!(
            named(&native, name).len(),
            1,
            "interpreter `{name}`\n{native}"
        );
    }

    // ---- HotSpot-only steps. Each runs exactly once on HotSpot and never on the interpreter.
    // ---- `Dist`: the constructor compared its injected argument with the real
    // ---- `Dist.DEDICATED_SERVER` and took that branch.
    // ---- Attachment: the supplier ran. The fixture's setup listener throws unless the
    // ---- holder was bound to the supplier's result, so `ran-clean` below depends on it.
    let mut hotspot_shared = registrations(&hs);
    let mut native_shared = registrations(&native);
    for name in [HOTSPOT_ONLY_DIST, HOTSPOT_ONLY_ATTACHMENT] {
        assert_eq!(
            named(&hs, name).len(),
            1,
            "HotSpot must run the `{name}` step\n{hs}"
        );
        // The interpreter's side of these steps is not asserted: it differs today (#711), and
        // pinning that difference would make this test fail when the interpreter is fixed.
        hotspot_shared.retain(|r| !r["id"].as_str().is_some_and(|id| id.ends_with(name)));
        native_shared.retain(|r| !r["id"].as_str().is_some_and(|id| id.ends_with(name)));
    }
    assert_eq!(hs["verdict"], "ran-clean", "{hs}");

    // ---- Shared steps again, with the two HotSpot-only rows removed: equal records.
    assert_eq!(hotspot_shared.len(), SHARED.len(), "{hs}");
    assert_eq!(native_shared.len(), SHARED.len(), "{native}");
    assert_eq!(
        hotspot_shared, native_shared,
        "shared registrations\n{native}\n{hs}"
    );

    // A class on no class path counts once, although the mod catches the linkage error.
    let missing = probe("missing.jar");
    assert_eq!(missing["verdict"], "ran-hollow", "{missing}");
    assert_eq!(
        counted(&missing, "fixture/OptionalDependency#<load>()V"),
        1,
        "{missing}"
    );

    // Stock-launch condition 4 (docs/hotspot/sandbox.md, "System properties"): the (b1)/(b2)
    // property tables model a Fabric dedicated server. Under FML's launcher, `user.dir` (b1 on
    // Fabric, answered "/horizon/game") counts instead.
    let props = probe("props.jar");
    assert_ne!(props["verdict"], "ran-clean", "{props}");
    assert_eq!(
        counted(
            &props,
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;"
        ),
        1,
        "{props}"
    );

    // calls-r4 ruling 3: FML's own args-file keys count on a NeoForge launch. Before, they fell
    // to the mod-owned (c) class and answered a clean null that a real FML server never gives.
    for jar in ["fmlprops.jar", "libdir.jar"] {
        let report = probe(jar);
        assert_ne!(report["verdict"], "ran-clean", "{jar}: {report}");
        assert_eq!(
            counted(
                &report,
                "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;"
            ),
            1,
            "{jar}: {report}"
        );
    }

    // `--link` supplies the missing class as a sibling. HotSpot runs its bytecode; the host
    // models receive the sibling's metadata, resources and service providers, and no classes.
    let jar = horizon_native_java::NativeJar::from_path(&work.join("example.jar")).unwrap();
    let mut metadata = horizon_native_java::StdHost::new().with_metadata_only_classpath();
    metadata.link_jar("example", &jar).unwrap();
    assert_eq!(metadata.linked_classes().class_count(), 0);
    assert!(metadata.resource("META-INF/neoforge.mods.toml").is_some());
    assert_eq!(
        metadata
            .linked_classes()
            .service_providers("fixture/Helper"),
        ["fixture/Nested"]
    );
    let mut interpreter_host = horizon_native_java::StdHost::new();
    interpreter_host.link_jar("example", &jar).unwrap();
    assert!(
        interpreter_host
            .linked_classes()
            .contains_key("fixture/Nested")
    );
    let linked = hotspot_report(hotspot, work, &["--link", "dependency.jar"], "missing.jar");
    assert_eq!(linked["verdict"], "ran-clean", "{linked}");
    assert_eq!(
        linked["unknown_host_calls"],
        Value::Array(vec![]),
        "{linked}"
    );

    // A primitive constructor parameter has no value the real loader would pass: refused.
    let primitive = probe("primitive.jar");
    assert_eq!(primitive["verdict"], "refused", "{primitive}");
    assert!(
        primitive["bridge_refusals"]
            .to_string()
            .contains("no NeoForge constructor injectable for int"),
        "{primitive}"
    );

    // H6: a sandbox refusal (`new URL(String)`) the mod catches still fails the stage it
    // happened in. Without the guard every callback below would return normally and each
    // jar would read as clean. One jar per kind of callback.
    let refusal = "sandbox refusal: java/net/URL#<init>(Ljava/lang/String;)V";
    // The constructor.
    let constructor = probe("constructor.jar");
    assert_eq!(constructor["verdict"], "refused", "{constructor}");
    assert_eq!(failed(&constructor).len(), 1, "{constructor}");
    assert!(failed(&constructor)[0].contains(refusal), "{constructor}");
    // A static `@SubscribeEvent` method (`Lifecycle.invoke`).
    let subscriber = probe("subscriber.jar");
    assert_eq!(subscriber["verdict"], "ran-partial", "{subscriber}");
    assert_eq!(failed(&subscriber).len(), 1, "{subscriber}");
    assert!(
        failed(&subscriber)[0].contains("listener fixture/Example#subscriber")
            && failed(&subscriber)[0].contains(refusal),
        "{subscriber}"
    );
    // A lambda listener (`Lifecycle.accept`) and the deferred work (`Lifecycle.runWork`).
    // A post stops at the first listener that throws, as the real bus does.
    let deferred = probe("work.jar");
    assert_eq!(deferred["verdict"], "ran-partial", "{deferred}");
    let failures = failed(&deferred);
    assert_eq!(failures.len(), 2, "{deferred}");
    for part in ["listener fixture/Example#setup", "deferred work of example"] {
        assert!(
            failures
                .iter()
                .any(|e| e.contains(part) && e.contains(refusal)),
            "no failure names `{part}`\n{deferred}"
        );
    }
    // An attachment type's supplier.
    let supplier = probe("denied.jar");
    assert_eq!(supplier["verdict"], "ran-partial", "{supplier}");
    assert!(
        failed(&supplier)
            .iter()
            .any(|e| e.contains("attachment") && e.contains(refusal)),
        "{supplier}"
    );
    assert_eq!(
        supplier["bridge_refusals"],
        serde_json::json!(["java/net/URL#<init>(Ljava/lang/String;)V"]),
        "the caught refusal is still counted\n{supplier}"
    );

    // An object the mod allocated from a shim class is answered by the model session in a
    // NeoForge run, and a config builder is in any run. The interpreter's own Fabric census
    // answers `new ModConfigSpec$Builder().comment(..)` without counting a call, and so does
    // HotSpot. (The first bridge counted this call in a Fabric run.)
    let fabric = report(
        Command::new(hotspot)
            .current_dir(work)
            .args(["run", "--kind", "main", "--facts"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/neoforge/facts.txt"))
            .env("DECAF_SPIKE_FACTS", "1")
            .args(["--cp", "runtime:shims", "fabric.jar"]),
    );
    let native_fabric = report(
        Command::new(interpreter_binary(Path::new(env!("CARGO_MANIFEST_DIR"))))
            .current_dir(work)
            .args(["--json", "fabric.jar", "main"]),
    );
    for (side, run) in [("HotSpot", &fabric), ("interpreter", &native_fabric)] {
        assert_eq!(run["verdict"], "ran-clean", "{side}: {run}");
        assert_eq!(
            run["unknown_host_calls"],
            Value::Array(vec![]),
            "{side}: {run}"
        );
    }

    // The parity harness asks for `--facts-json`. A NeoForge run must answer in
    // the interpreter's census schema: the phases it ran, by the interpreter's
    // names, and the ones it does not run reported as missing.
    let census = facts(hotspot, work, "example.jar");
    assert_eq!(census["schema_version"], 2, "{census}");
    // A jar with no NeoForge entrypoint refuses at discovery, in the same census.
    let none = facts(hotspot, work, "fabric.jar");
    assert_eq!(none["schema_version"], 2, "{none}");
    assert_eq!(none["verdict"], "refused", "{none}");
    assert_eq!(none["reason"], "no entrypoint", "{none}");
    assert_eq!(none["phases"], serde_json::json!([]), "{none}");
    assert_eq!(
        none["missing_phases"].as_array().unwrap().len(),
        11,
        "{none}"
    );
    let stages: Vec<&str> = census["phases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["stage"].as_str().unwrap())
        .collect();
    assert_eq!(
        stages,
        [
            "entrypoints",
            "inject_event_subscribers",
            "lifecycle.Construct",
            "lifecycle.CommonSetup",
            "lifecycle.SidedSetup",
            "lifecycle.EnqueueImc",
            "lifecycle.ProcessImc",
            "lifecycle.LoadComplete",
            "lifecycle.NetworkSetup"
        ],
        "{census}"
    );
    // Every phase records what failed in it, plus the host's state at its end.
    for phase in census["phases"].as_array().unwrap() {
        assert!(phase["failures"].is_array(), "{census}");
        assert!(phase["registrations"].is_array(), "{census}");
        assert!(phase["events"].is_object(), "{census}");
    }
    // The two phases a NeoForge load never runs are the only ones missing.
    assert_eq!(
        census["missing_phases"],
        serde_json::json!(["bootstrap_mixins", "content_defaults"]),
        "{census}"
    );
    // The census and the legacy report agree on everything they both report.
    assert_eq!(census["verdict"], hs["verdict"], "{census}\n{hs}");
    assert_eq!(
        census["registrations"], hs["registrations"],
        "{census}\n{hs}"
    );
    assert_eq!(census["events"], hs["game_listeners"], "{census}\n{hs}");
    assert_eq!(
        census["phases"][0]["failures"],
        serde_json::json!([]),
        "{census}"
    );
}

fn build() -> tempfile::TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let temp = tempfile::tempdir().unwrap();
    let build = Command::new("bash")
        .current_dir(temp.path())
        .arg(root.join("tests/neoforge/build.sh"))
        .arg(root)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    temp
}

fn hotspot_report(hotspot: &Path, work: &Path, extra: &[&str], jar: &str) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut command = Command::new(hotspot);
    command
        .current_dir(work)
        .args(["run", "--kind", "neoforge", "--facts"])
        .arg(root.join("tests/neoforge/facts.txt"))
        .env("DECAF_SPIKE_FACTS", "1")
        .args(["--cp", "runtime:shims"])
        .args(extra)
        .arg(jar);
    report(&mut command)
}

/// The census (`--facts-json`) the parity harness reads, not the legacy report.
fn facts(hotspot: &Path, work: &Path, jar: &str) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    report(
        Command::new(hotspot)
            .current_dir(work)
            .args(["run", "--kind", "neoforge", "--facts-json", "--facts"])
            .arg(root.join("tests/neoforge/facts.txt"))
            .env("DECAF_SPIKE_FACTS", "1")
            .args(["--cp", "runtime:shims"])
            .arg(jar),
    )
}

fn interpreter_report(work: &Path, jar: &str) -> Value {
    let native = interpreter_binary(Path::new(env!("CARGO_MANIFEST_DIR")));
    report(
        Command::new(native)
            .current_dir(work)
            .args(["--json", jar, "neoforge"]),
    )
}

fn report(cmd: &mut Command) -> Value {
    let result = cmd.output().unwrap();
    assert!(
        result.status.success(),
        "{:?} in {:?}: {:?}",
        cmd.get_args(),
        cmd.get_current_dir(),
        result
    );
    let stdout = String::from_utf8(result.stdout).unwrap();
    serde_json::from_str(stdout.lines().last().unwrap()).unwrap()
}

/// `DECAF_INTERPRETER` names an existing native probe; otherwise this checkout builds one.
fn interpreter_binary(root: &Path) -> PathBuf {
    if let Some(path) = std::env::var_os("DECAF_INTERPRETER") {
        return fs::canonicalize(path).unwrap();
    }
    let output = Command::new(env!("CARGO"))
        .current_dir(root.join("../.."))
        .args([
            "build",
            "--locked",
            "-p",
            "horizon-native-java",
            "--bin",
            "horizon-native-java",
            "--message-format=json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| {
            let row: Value = serde_json::from_str(line).ok()?;
            row["executable"].as_str().map(PathBuf::from)
        })
        .next_back()
        .expect("native probe executable")
}

/// Game logging (docs/hotspot/sandbox.md, "Game logging"): a NeoForge mod's constructor reads
/// the rows of `tests/logging/LogRows.java` through FML's logging configuration, which Decaf
/// installs for a NeoForge server (root ALL, FML's marker filters, `FORGEMOD` a child of
/// `LOADING`). Every row is the real NeoForge 26.3.0.101 server's, but the ones whose calls
/// Decaf counts. Needs the logging jars of `scripts/fetch_logging.sh` (`scratch/libs`).
#[test]
fn neoforge_mods_log_through_fmls_configuration() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let libs = std::env::var_os("DECAF_MIXIN_LIBS")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("../../scratch/libs"));
    let jars: Vec<PathBuf> = [
        "log4j-api-2.26.0.jar",
        "log4j-core-2.26.0.jar",
        "log4j-slf4j2-impl-2.26.0.jar",
        "slf4j-api-2.0.17.jar",
    ]
    .iter()
    .map(|name| libs.join(name))
    .collect();
    if jars.iter().any(|jar| !jar.is_file()) {
        let note = format!("skipped: no logging jars in {}", libs.display());
        assert!(std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(), "{note}");
        eprintln!("{note}");
        return;
    }
    let temp = build();
    let work = temp.path();
    let jars_cp = std::env::join_paths(&jars).unwrap().into_string().unwrap();
    let javac = |cp: &str, out: &str, sources: &[PathBuf]| {
        let result = Command::new("javac")
            .current_dir(work)
            .args([
                "--release",
                "25",
                "-nowarn",
                "-proc:none",
                "-cp",
                cp,
                "-d",
                out,
            ])
            .args(sources)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    // tests/neoforge/build.sh leaves the binding out; this parent serves the logging jars.
    javac(
        &format!("runtime:{jars_cp}"),
        "logging-impl",
        &[root.join("java/decaf/rt/logging/impl/Log4jBinding.java")],
    );
    fs::create_dir_all(work.join("probe-src")).unwrap();
    let mod_class = work.join("probe-src/NeoProbe.java");
    fs::write(
        &mod_class,
        "package probe; @net.neoforged.fml.common.Mod(\"logprobe\") public class NeoProbe { \
         public NeoProbe() { throw new AssertionError(\"OBSERVED \" + LogRows.rows(false).replace('\\n', ';')); } }",
    )
    .unwrap();
    javac(
        &format!("annotations:{jars_cp}"),
        "probe/classes",
        &[root.join("tests/logging/LogRows.java"), mod_class],
    );
    fs::create_dir_all(work.join("probe/classes/META-INF")).unwrap();
    fs::write(
        work.join("probe/classes/META-INF/neoforge.mods.toml"),
        "modLoader=\"javafml\"\nloaderVersion=\"[1,)\"\nlicense=\"MIT\"\n[[mods]]\nmodId=\"logprobe\"\nversion=\"1\"\n",
    )
    .unwrap();
    let jarred = Command::new("jar")
        .current_dir(work)
        .args(["cf", "logprobe.jar", "-C", "probe/classes", "."])
        .status()
        .unwrap();
    assert!(jarred.success());

    const COUNTED: [&str; 10] = [
        "link.NETWORK_PACKETS",
        "link.PACKET_RECEIVED",
        "link.PACKET_SENT",
        "slf4j.levels.NETWORK_PACKETS",
        "format.info.NETWORK_PACKETS",
        "format.warn.NETWORK_PACKETS",
        "log4j.format.NETWORK_PACKETS",
        "throwable.info.NETWORK_PACKETS",
        "log4j.message.NETWORK_PACKETS",
        "marker.exists",
    ];
    // The server reads FML's configuration; the client keeps the launcher's, with FML's marker
    // link (FML_CLIENT, tests/game_logging.rs).
    for (kind, file) in [
        ("neoforge", "neoforge-server.txt"),
        ("neoforge-client", "client.txt"),
    ] {
        let report = report(
            Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
                .current_dir(work)
                .args(["run", "--kind", kind, "--facts"])
                .arg(root.join("tests/neoforge/facts.txt"))
                .env("DECAF_SPIKE_FACTS", "1")
                .args(["--cp", &format!("runtime:logging-impl:shims:{jars_cp}")])
                .arg("logprobe.jar"),
        );
        let expected: String = fs::read_to_string(root.join("tests/logging").join(file))
            .unwrap()
            .replace(
                "link.log4j.FORGEMOD=FORGEMOD\n",
                "link.log4j.FORGEMOD=FORGEMOD[ LOADING ]\n",
            )
            .lines()
            .filter(|line| !COUNTED.contains(&line.split('=').next().unwrap()))
            .map(|line| format!("{line};"))
            .collect();
        let failures = failed(&report);
        assert_eq!(failures.len(), 1, "{kind}: {report}");
        let seen = failures[0]
            .split("OBSERVED ")
            .nth(1)
            .unwrap_or_else(|| panic!("{kind}: {report}"));
        assert_eq!(seen, expected, "{kind}: {report}");
        assert_eq!(
            report["unknown_host_calls"],
            Value::Array(vec![]),
            "{kind}: {report}"
        );
    }
}

/// NeoForge reports emit `random_sources` (tagged with the NeoForge entrypoint via
/// `launch_notes::entrypoint`) and `timing_dependent` (Tests B4 #7).
#[test]
fn neoforge_report_records_random_sources_and_timing_fields() {
    let temp = build();
    let work = temp.path();
    let hotspot = Path::new(env!("CARGO_BIN_EXE_decaf-hotspot"));

    // Negative twin: `example.jar` uses no random source and has no timing-dependent loss.
    let clean = hotspot_report(hotspot, work, &[], "example.jar");
    assert_eq!(clean["random_sources"], serde_json::json!([]), "{clean}");
    assert_eq!(clean["timing_dependent"], serde_json::json!([]), "{clean}");

    // Positive: a NeoForge mod constructor calling `UUID.randomUUID()` records that random source
    // attributed to `"neoforge probe.RandMod"`.
    fs::create_dir_all(work.join("rand-src")).unwrap();
    let src = work.join("rand-src/RandMod.java");
    fs::write(
        &src,
        "package probe; @net.neoforged.fml.common.Mod(\"randmod\") public class RandMod { \
         public static final String ID = java.util.UUID.randomUUID().toString(); \
         public RandMod() { if (ID.length() != 36) throw new AssertionError(ID); } }",
    )
    .unwrap();
    fs::create_dir_all(work.join("rand/classes/META-INF")).unwrap();
    let compiled = Command::new("javac")
        .current_dir(work)
        .args([
            "--release",
            "25",
            "-cp",
            "annotations",
            "-d",
            "rand/classes",
        ])
        .arg(&src)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    fs::write(
        work.join("rand/classes/META-INF/neoforge.mods.toml"),
        "modLoader=\"javafml\"\nloaderVersion=\"[1,)\"\nlicense=\"MIT\"\n[[mods]]\nmodId=\"randmod\"\nversion=\"1\"\n",
    )
    .unwrap();
    let jarred = Command::new("jar")
        .current_dir(work)
        .args(["cf", "randmod.jar", "-C", "rand/classes", "."])
        .status()
        .unwrap();
    assert!(jarred.success());

    let rep = hotspot_report(hotspot, work, &[], "randmod.jar");
    assert_eq!(rep["failed"], serde_json::json!([]), "{rep}");
    assert_eq!(rep["timing_dependent"], serde_json::json!([]), "{rep}");
    let sources = rep["random_sources"].as_array().unwrap();
    assert!(
        sources.iter().any(|row| {
            row["source"] == "java/util/UUID#randomUUID()Ljava/util/UUID;"
                && row["by"] == "neoforge probe.RandMod"
                && row["uses"] == 1
        }),
        "expected tagged UUID.randomUUID random source: {rep}"
    );
}

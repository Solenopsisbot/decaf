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
//!    built-in mod's metadata, a path, the `toString` of a container whose version Fabric would
//!    re-spell) and the launch must count exactly those. A document with a duplicated root key
//!    (`dup.json`: Fabric merges the two `custom` objects) is not in that launch: Decaf's one
//!    `fabric.mod.json` reader (`fabric_json`) refuses it at `load`, which the test checks.
//!
//! The probe also checks, before anything else touches them, that a loader object keeps its
//! identity under allocation pressure (no `System.gc()`), and that
//! `EntrypointContainer.getProvider()` is the very `ModContainerImpl` `getModContainer` and
//! `getAllMods` give.
//!
//! Two more tests read the real loader through the oracle:
//! * `every_loader_exact_shim_matches_the_real_loader`: each class of the exact-shim allow-list
//!   (`loader/exact.rs`) has `tests/modmeta/shapes.txt`'s shape in the real loader jar and in the
//!   production shim jar.
//! * `the_version_classifier_agrees_with_fabrics_parser`: wherever
//!   `fabric_version_display_class` names a class, Fabric's parser makes that class and prints
//!   the text unchanged.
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
//! * `DECAF_COBBLEFURNIES_JAR`: `CobbleFurnies-Fabric-26.3-1.2.1.jar`, for the tests that turn its
//!   own block shapes. Skipped without it, failed with `DECAF_REQUIRE_COBBLEFURNIES=1`.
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
        decaf_hotspot::test_skip::skip_missing(
            "fabric_modmeta",
            "needs DECAF_FABRIC_LOADER_JAR, DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP",
            &["DECAF_REQUIRE_MODMETA"],
        );
        return None;
    };
    let shims = PathBuf::from(shims);
    let release = shims.join("shims.jar");
    // The build's own shim jar out, the release's in, everything else (runtime classes,
    // libraries) as the build put it.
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

fn case(name: &str) -> Vec<u8> {
    fs::read(Path::new(CASES).join("cases").join(name)).unwrap()
}

/// A fresh work directory under the temp dir, removed on drop.
fn work(tag: &str) -> Work {
    let work =
        Work(std::env::temp_dir().join(format!("decaf-modmeta-{tag}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    work
}

/// `Oracle.java` and `Lines.java`, compiled against the real loader into `work/oracle`.
fn compile_oracle(work: &Path, loader: &str) -> PathBuf {
    let classes = work.join("oracle");
    javac(
        &["-cp", loader],
        &[
            Path::new(CASES).join("Oracle.java"),
            Path::new(CASES).join("Lines.java"),
        ],
        &classes,
    );
    classes
}

/// The oracle's output over `args`, with `cp` after its own classes, run in `work`. The
/// loader's own log lines (`[hh:mm:ss] [WARN] ...`, e.g. the non-semver `abc` warning) share
/// stdout and carry a timestamp: dropped.
fn oracle_output(work: &Path, classes: &Path, cp: &str, args: &[String]) -> String {
    // `stdout.encoding` pins UTF-8 whatever the box's locale (a POSIX locale prints `é` as `?`).
    let oracle = Command::new("java")
        .arg("-Dstdout.encoding=UTF-8")
        .arg("-cp")
        .arg(format!("{}:{cp}", classes.display()))
        .arg("Oracle")
        .args(args)
        // The loader writes `fabricloader.log` to its working directory: keep it out of the tree.
        .current_dir(work)
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    String::from_utf8(oracle.stdout)
        .unwrap()
        .lines()
        .filter(|line| !is_loader_log(line))
        .map(|line| format!("{line}\n"))
        .collect()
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
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .args(["run", "--kind", kind, "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .args(jars);
    report_of(command)
}

/// w1220 P5's default for a configured server launch, the declared one
/// (`declared_launch.rs`): `run --kind fabric` with `TMPDIR` unset, which the harness may set.
/// Its Fabric loader computes what the selected Mixins hook (`gameFileChanges`), so the host's
/// hooked-answer rule (horizon-native-java `game_mixin_hooks.rs`) sees the settled set.
fn launch_declared(inputs: &Inputs, jars: &[PathBuf]) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .env_remove("TMPDIR")
        .args(["run", "--kind", "fabric", "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .args(jars);
    let report = report_of(command);
    assert_eq!(
        report["fabric_declared_launch"]["declared"], true,
        "{report}"
    );
    report
}

/// The last JSON line a `decaf-hotspot run` printed: its report.
fn report_of(mut command: Command) -> Value {
    let out = command.output().unwrap();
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
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_mod_sees_the_real_loaders_metadata_and_origin_or_a_count() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("probe");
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
        // `2026.01.05`: Fabric prints the container as `modmeta_zeros 2026.1.5`, so its
        // `toString` is counted.
        ("zeros.jar", "zeros.json"),
        // Two root `custom` keys: Fabric merges them, so the document is not exact.
        ("dup.jar", "dup.json"),
    ] {
        fs::write(mods.join(file), jar(&[("fabric.mod.json", case(json))])).unwrap();
    }

    // 1. The real loader's answers, pinned.
    let oracle_classes = compile_oracle(&work.0, loader);
    // `full.jar` is written below with the probe's classes; the oracle needs only its path.
    fs::write(mods.join("full.jar"), b"").unwrap();
    let run_oracle = |args: Vec<String>| -> String {
        oracle_output(&work.0, &oracle_classes, loader, &args)
            .replace(mods.to_str().unwrap(), "MODS")
    };
    let oracle = run_oracle(oracle_args(&mods));
    assert_eq!(
        oracle,
        fs::read_to_string(Path::new(CASES).join("expected.txt")).unwrap(),
        "the real loader no longer prints tests/modmeta/expected.txt"
    );
    // wave-1220 P2: the version the probe's `modmeta_empty` check answers (its text, a
    // `StringVersion`) is the real loader's.
    for line in [
        "emptyname version.class = net.fabricmc.loader.impl.util.version.StringVersion\n",
        "emptyname version.friendly = abc\n",
        "emptyname version.toString = abc\n",
    ] {
        assert!(oracle.contains(line), "{line}{oracle}");
    }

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

    // realpack-r5: the loader's nested MixinExtras 0.5.5, from the document inside the real
    // jar's `META-INF/jars/mixinextras-fabric-0.5.5.jar` (the one `fabric_exact.rs` embeds).
    // Its origin is a `NESTED` one HotSpot counts, so its lines are left out too.
    let mixinextras_json = work.0.join("mixinextras.json");
    {
        let mut archive = zip::ZipArchive::new(fs::File::open(&inputs.loader).unwrap()).unwrap();
        let mut nested = Vec::new();
        std::io::Read::read_to_end(
            &mut archive
                .by_name("META-INF/jars/mixinextras-fabric-0.5.5.jar")
                .unwrap(),
            &mut nested,
        )
        .unwrap();
        let mut nested = zip::ZipArchive::new(std::io::Cursor::new(nested)).unwrap();
        let mut document = Vec::new();
        std::io::Read::read_to_end(
            &mut nested.by_name("fabric.mod.json").unwrap(),
            &mut document,
        )
        .unwrap();
        fs::write(&mixinextras_json, document).unwrap();
    }
    let mixinextras_lines: String = run_oracle(vec![
        "plain".into(),
        "mixinextras".into(),
        mixinextras_json.to_str().unwrap().into(),
        loader.into(),
    ])
    .lines()
    .filter(|line| !line.contains(" origin."))
    .map(|line| format!("{line}\n"))
    .collect();
    assert!(
        mixinextras_lines.contains("mixinextras meta.name = MixinExtras\n")
            && mixinextras_lines.contains("mixinextras customValues.size = 1\n")
            && mixinextras_lines.contains("mixinextras meta.getCustomValue(missing) = null\n"),
        "{mixinextras_lines}"
    );

    // Why the two extra cases are not exact: Fabric re-spells `2026.01.05`, and merges the two
    // `custom` objects (serde would keep only the last; Decaf refuses the document, below).
    let extra = run_oracle(
        [("zeros", "zeros"), ("dup", "dup")]
            .iter()
            .flat_map(|(name, file)| {
                [
                    "plain".to_owned(),
                    (*name).to_owned(),
                    Path::new(CASES)
                        .join("cases")
                        .join(format!("{file}.json"))
                        .to_str()
                        .unwrap()
                        .to_owned(),
                    mods.join(format!("{file}.jar"))
                        .to_str()
                        .unwrap()
                        .to_owned(),
                ]
            })
            .collect(),
    );
    for line in [
        "zeros container.toString = modmeta_zeros 2026.1.5\n",
        "dup meta.containsCustomValue(modmenu) = true\n",
        "dup meta.containsCustomValue(a) = true\n",
    ] {
        assert!(extra.contains(line), "{line}{extra}");
    }

    // 2. The probe: what HotSpot answers must be the oracle's lines for the cases the launch
    // holds (`client` is skipped on a dedicated server), less `getVersion`'s (counted until the
    // version crosses as `SemanticVersionImpl`). realpack-r8: a root jar's origin prints the
    // path the game shows, `/horizon/game/mods/<file>` (the mods folder), never the host's.
    let expected: String = oracle
        .lines()
        .chain(loader_lines.lines())
        .chain(mixinextras_lines.lines())
        .filter(|line| !line.starts_with("client ") && !line.contains(" version."))
        .map(|line| format!("{}\n", line.replace("MODS", "/horizon/game/mods")))
        .collect();
    assert!(expected.contains("origin.toString = /horizon/game/mods/full.jar\n"));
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
import java.lang.ref.WeakReference;
public class Probe implements ModInitializer {{
    static final String EXPECTED = {expected:?};
    public static Object sink;
    /// The loader objects of a container nothing has touched yet, held only weakly (and as
    /// `WeakHashMap` keys), with a control object as young as they are.
    static WeakReference<?>[] mint(java.util.Map<Object, Boolean> weak) {{
        var c = FabricLoader.getInstance().getModContainer("modmeta_min").get();
        Object m = c.getMetadata(), o = c.getOrigin();
        weak.put(c, true); weak.put(m, true); weak.put(o, true);
        return new WeakReference<?>[] {{new WeakReference<>(c), new WeakReference<>(m),
                new WeakReference<>(o), new WeakReference<>(new Object())}};
    }}
    /// Fabric keeps every container, metadata and origin for the JVM's lifetime: once ordinary
    /// allocation has collected the control, each must still be the object the loader answers.
    static void identity() {{
        var weak = new java.util.WeakHashMap<Object, Boolean>();
        var refs = mint(weak);
        for (int i = 0; refs[3].get() != null; i++) {{
            if (i == 1_000_000) throw new AssertionError("no collection under allocation pressure");
            sink = new byte[1 << 16];
        }}
        sink = null;
        var c = FabricLoader.getInstance().getModContainer("modmeta_min").get();
        if (refs[0].get() != c || refs[1].get() != c.getMetadata() || refs[2].get() != c.getOrigin())
            throw new AssertionError("a loader object was collected or minted again");
        if (weak.size() != 3 || !weak.containsKey(c) || !weak.containsKey(c.getMetadata())
                || !weak.containsKey(c.getOrigin()))
            throw new AssertionError("WeakHashMap lost a loader object: " + weak.size());
    }}
    /// `getProvider()` (declared `ModContainer`) is the container itself, asked before anything
    /// else fetches this mod's container.
    static void provider() {{
        var loader = FabricLoader.getInstance();
        int n = 0;
        for (var entry : loader.getEntrypointContainers("main", ModInitializer.class)) {{
            var p = entry.getProvider();
            if (!p.getClass().getName().equals("net.fabricmc.loader.impl.ModContainerImpl"))
                throw new AssertionError("provider " + p.getClass().getName());
            if (p != loader.getModContainer(p.getMetadata().getId()).get())
                throw new AssertionError("provider is not getModContainer's");
            boolean listed = false;
            for (var c : loader.getAllMods()) listed |= c == p;
            if (!listed) throw new AssertionError("provider is not in getAllMods");
            n++;
        }}
        if (n == 0) throw new AssertionError("no main entrypoint");
    }}
    /// realpack-r5: `getEntrypointContainers` of a custom key (MixinSquared's loop, Do a Barrel
    /// Roll): Fabric Loader 0.20.1's `EntrypointStorage`, a new list and new containers per
    /// call, one instance per declaration and requested type (`NewEntry.getOrCreate`), built
    /// by `DefaultLanguageAdapter.create` on first `getEntrypoint()`.
    static void containers(Probe self) {{
        var loader = FabricLoader.getInstance();
        var cs = loader.getEntrypointContainers("modmeta_custom", java.util.function.Supplier.class);
        if (cs.size() != 2 || Custom.made != 0) throw new AssertionError("containers " + cs.size() + " " + Custom.made);
        var c = cs.get(0);
        if (c.getProvider() != loader.getModContainer("modmeta_full").get()) throw new AssertionError("provider");
        Object e = c.getEntrypoint();
        if (!(e instanceof Custom) || e != c.getEntrypoint() || Custom.made != 1) throw new AssertionError("instance");
        var again = loader.getEntrypointContainers("modmeta_custom", java.util.function.Supplier.class);
        if (again == cs || again.get(0) == c || again.get(0).getEntrypoint() != e || Custom.made != 1)
            throw new AssertionError("one instance per entry and type");
        if (!c.equals(c) || c.equals(again.get(0)) || c.hashCode() != System.identityHashCode(c))
            throw new AssertionError("container identity");
        if (cs.get(1).getEntrypoint() == e || Custom.made != 2) throw new AssertionError("a repeated declaration");
        // wave-1220 P2: the same three methods as method references (Simple Voice Chat maps its
        // plugin containers with `map(EntrypointContainer::getEntrypoint)`): the same instances,
        // provider and definition, nothing built again, nothing counted.
        var byRef = cs.stream().map(net.fabricmc.loader.api.entrypoint.EntrypointContainer::getEntrypoint).toList();
        var providers = cs.stream().map(net.fabricmc.loader.api.entrypoint.EntrypointContainer::getProvider).toList();
        var definitions = cs.stream().map(net.fabricmc.loader.api.entrypoint.EntrypointContainer::getDefinition).toList();
        java.util.function.Function<net.fabricmc.loader.impl.entrypoint.EntrypointContainerImpl<?>, Object> implRef =
                net.fabricmc.loader.impl.entrypoint.EntrypointContainerImpl::getEntrypoint;
        if (byRef.size() != 2 || byRef.get(0) != e || byRef.get(1) != cs.get(1).getEntrypoint()
                || providers.get(0) != c.getProvider() || !definitions.get(0).equals(c.getDefinition())
                || implRef.apply((net.fabricmc.loader.impl.entrypoint.EntrypointContainerImpl<?>) (Object) c) != e
                || Custom.made != 2)
            throw new AssertionError("method references to a container's methods");
        // realpack-r6 NB3: `getEntrypoints` of a key that is no stage answers the same
        // `getOrCreate(type)` instances as the containers, in a new list per call; and a type
        // `getEntrypoints` asks first is the one the containers then answer.
        var es = loader.getEntrypoints("modmeta_custom", java.util.function.Supplier.class);
        if (es.size() != 2 || es.get(0) != e || es.get(1) != cs.get(1).getEntrypoint() || Custom.made != 2
                || es == loader.getEntrypoints("modmeta_custom", java.util.function.Supplier.class))
            throw new AssertionError("getEntrypoints shares the containers' instances");
        var rs = loader.getEntrypoints("modmeta_custom", Runnable.class);
        if (rs.size() != 2 || rs.get(0) == e || rs.get(0) == rs.get(1) || Custom.made != 4)
            throw new AssertionError("getEntrypoints of another type");
        var seen = new java.util.ArrayList<Object>();
        loader.getEntrypointContainers("modmeta_custom", Runnable.class).forEach(r -> seen.add(r.getEntrypoint()));
        if (seen.size() != 2 || seen.get(0) != rs.get(0) || seen.get(1) != rs.get(1) || Custom.made != 4)
            throw new AssertionError("another type is another instance");
        // realpack-r6 NB4: the deprecated `net.fabricmc.loader.FabricLoader` spelling
        // (`INVOKEVIRTUAL`) is the same loader and answers the same.
        @SuppressWarnings("deprecation")
        net.fabricmc.loader.FabricLoader legacy = net.fabricmc.loader.FabricLoader.INSTANCE;
        var legacyContainers = legacy.getEntrypointContainers("modmeta_custom", java.util.function.Supplier.class);
        if (legacyContainers.size() != 2 || legacyContainers.get(0).getEntrypoint() != e
                || legacyContainers.get(0).getClass() != net.fabricmc.loader.impl.entrypoint.EntrypointContainerImpl.class
                || legacy.getEntrypoints("modmeta_custom", java.util.function.Supplier.class).get(0) != e
                || Custom.made != 4)
            throw new AssertionError("the legacy loader's queries");
        // realpack-r6 NB7: another `FabricLoader` (here a proxy) answers its own method.
        FabricLoader own = (FabricLoader) java.lang.reflect.Proxy.newProxyInstance(Probe.class.getClassLoader(),
                new Class<?>[] {{FabricLoader.class}}, (proxy, method, args) -> java.util.List.of("own " + method.getName()));
        if (!own.getEntrypoints("modmeta_custom", Runnable.class).equals(java.util.List.of("own getEntrypoints"))
                || !own.getEntrypointContainers("modmeta_custom", Runnable.class)
                        .equals(java.util.List.of("own getEntrypointContainers")))
            throw new AssertionError("a loader of the mod's own");
        if (!loader.getEntrypointContainers("modmeta_none", Runnable.class).isEmpty())
            throw new AssertionError("a key no mod declares");
        // realpack-r5b: `EntrypointStorage` answers `Collections.emptyList()` itself for a key no
        // mod declares, a null key included (`entryMap` is a `HashMap`), for both queries.
        if ((Object) loader.getEntrypointContainers("modmeta_none", Runnable.class) != java.util.Collections.emptyList()
                || (Object) loader.getEntrypointContainers(null, Runnable.class) != java.util.Collections.emptyList()
                || (Object) loader.getEntrypoints("modmeta_none", Runnable.class) != java.util.Collections.emptyList()
                || (Object) loader.getEntrypoints(null, Runnable.class) != java.util.Collections.emptyList())
            throw new AssertionError("the shared empty list");
        // A container is an `EntrypointContainerImpl`, the class 0.20.1 builds: `getClass()`,
        // `instanceof`, a cast and the call through it, and `Object.toString` of that class.
        Object o = c;
        if (o.getClass() != net.fabricmc.loader.impl.entrypoint.EntrypointContainerImpl.class
                || !(o instanceof net.fabricmc.loader.impl.entrypoint.EntrypointContainerImpl<?> impl)
                || impl.getEntrypoint() != e
                || impl.getProvider() != c.getProvider()
                || !c.toString().equals("net.fabricmc.loader.impl.entrypoint.EntrypointContainerImpl@"
                        + Integer.toHexString(c.hashCode())))
            throw new AssertionError("container class " + o.getClass().getName());
        // A null type on a declared key is a list of containers (Fabric fails only in `getEntrypoint()`).
        if (loader.getEntrypointContainers("modmeta_custom", null).size() != 2)
            throw new AssertionError("a null type");
        // A lifecycle key's container answers the instance the lifecycle runs.
        var mains = loader.getEntrypointContainers("main", ModInitializer.class);
        if (mains.size() != 1 || mains.get(0).getEntrypoint() != self)
            throw new AssertionError("the lifecycle instance");
    }}
    @Override public void onInitialize() {{
        identity();
        provider();
        StringBuilder actual = new StringBuilder();
        String[][] cases = {{{{"full", "modmeta_full"}}, {{"minimal", "modmeta_min"}},
                {{"emptyname", "modmeta_empty"}}, {{"lib", "modmeta_lib"}}}};
        for (String[] c : cases) {{
            actual.append(Lines.render(c[0], FabricLoader.getInstance().getModContainer(c[1]).get(), false));
        }}
        actual.append(Lines.render("loader", FabricLoader.getInstance().getModContainer("fabricloader").get(), false, false));
        actual.append(Lines.render("mixinextras", FabricLoader.getInstance().getModContainer("mixinextras").get(), false, false));
        if (!actual.toString().equals(EXPECTED)) throw new AssertionError(actual.toString());
        // wave-1220 P2: a version `SemanticVersionImpl` refuses is a `StringVersion` (the oracle's
        // `emptyname version.*` lines, pinned below): its text, one object per mod (a final
        // field), a `Version` and `Comparable` but no `SemanticVersion`.
        var abc = FabricLoader.getInstance().getModContainer("modmeta_empty").get().getMetadata().getVersion();
        if (!abc.getFriendlyString().equals("abc") || !abc.toString().equals("abc")
                || abc != FabricLoader.getInstance().getModContainer("modmeta_empty").get().getMetadata().getVersion()
                || abc instanceof net.fabricmc.loader.api.SemanticVersion
                || !(abc instanceof Comparable<?>))
            throw new AssertionError("StringVersion " + abc);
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
            // `java` and `minecraft` are built from `ldc` literals (`ModDiscoverer.createJavaMod`,
            // `MinecraftGameProvider.getGameId`), so their id is the interned literal itself.
            if (c[1].endsWith("BuiltinMetadataWrapper") && meta.getId() != c[0])
                throw new AssertionError(c[0] + ": getId() is not the interned literal");
        }}
        containers(this);
        // realpack-r5: the legacy `net.fabricmc.loader.FabricLoader.INSTANCE` is the loader
        // `getInstance()` returns (its `<clinit>` stores `FabricLoaderImpl.InitHelper.get()`),
        // and answers through it. A stored `FabricLoaderImpl.INSTANCE` stays counted. Only
        // adjacent environment queries can use the API directly.
        @SuppressWarnings("deprecation")
        net.fabricmc.loader.FabricLoader legacy = net.fabricmc.loader.FabricLoader.INSTANCE;
        if (legacy != FabricLoader.getInstance()
                || legacy.isDevelopmentEnvironment()
                || !legacy.isModLoaded("modmeta_full"))
            throw new AssertionError("legacy FabricLoader.INSTANCE");
        // A built-in's custom values are `BuiltinModMetadata` constants (0.20.1 bytecode): no
        // value, and `Collections.emptyMap()`, one object shared by every built-in.
        var javaMeta = FabricLoader.getInstance().getModContainer("java").get().getMetadata();
        var minecraftMeta = FabricLoader.getInstance().getModContainer("minecraft").get().getMetadata();
        if (javaMeta.getCustomValue("modmenu") != null || javaMeta.containsCustomValue("modmenu")
                || javaMeta.getCustomValues() != minecraftMeta.getCustomValues()
                || javaMeta.getCustomValues().size() != 0 || !minecraftMeta.getCustomValues().isEmpty()
                || javaMeta.getCustomValues().get("modmenu") != null
                || javaMeta.getCustomValues() == FabricLoader.getInstance().getModContainer("modmeta_full").get().getMetadata().getCustomValues())
            throw new AssertionError("built-in custom values");
        // realpack-r5b: that object is the JDK's `Collections.emptyMap()` itself, so `==`, its class
        // and its methods are the JDK's (a `put` throws `UnsupportedOperationException`).
        if ((Object) javaMeta.getCustomValues() != java.util.Collections.emptyMap()
                || (Object) javaMeta.getCustomValues().getClass() != java.util.Collections.emptyMap().getClass())
            throw new AssertionError("built-in custom values are not Collections.emptyMap()");
        try {{
            javaMeta.getCustomValues().put("k", null);
            throw new AssertionError("an empty map took a value");
        }} catch (UnsupportedOperationException expected) {{
        }}
        // Present custom values and `getCustomValues()` map are exact JDK + CustomValueImpl$* objects.
        var fullMeta = FabricLoader.getInstance().getModContainer("modmeta_full").get().getMetadata();
        try {{
            fullMeta.getCustomValues().put("k", null);
            throw new AssertionError("mod getCustomValues() accepted put");
        }} catch (UnsupportedOperationException expected) {{
        }}
        // `getAuthors()`: one unmodifiable JDK collection per metadata, one person per entry.
        var authors = fullMeta.getAuthors();
        var people = authors.iterator();
        var author = people.next();
        var contact = people.next();
        var twin = people.next();
        var none = FabricLoader.getInstance().getModContainer("modmeta_min").get().getMetadata().getAuthors();
        if (authors != fullMeta.getAuthors() || authors.size() != 3
                || (Object) authors.getClass() != java.util.Collections.unmodifiableCollection(new java.util.ArrayList<>()).getClass()
                || !author.getClass().getName().equals("net.fabricmc.loader.impl.metadata.SimplePerson")
                || author != authors.iterator().next() || !author.getName().equals("A")
                || !contact.getClass().getName().equals("net.fabricmc.loader.impl.metadata.ContactInfoBackedPerson")
                || !contact.getName().equals("B") || !twin.getName().equals("A")
                // An equal name is still its own person, and a person's name is one stored `String`.
                || twin == author || twin.equals(author) || twin.getName() == author.getName()
                || author.getName() != author.getName() || contact.getName() != contact.getName()
                || !none.isEmpty() || (Object) none.getClass() != authors.getClass() || none == authors)
            throw new AssertionError("getAuthors() " + authors.getClass());
        try {{
            authors.clear();
            throw new AssertionError("getAuthors() accepted clear");
        }} catch (UnsupportedOperationException expected) {{
        }}
        // `getLicense()`: the same JDK class over the `license` strings, one per metadata and not
        // the `provides` collection.
        var license = fullMeta.getLicense();
        var minMeta = FabricLoader.getInstance().getModContainer("modmeta_min").get().getMetadata();
        var unlicensed = minMeta.getLicense();
        if (license != fullMeta.getLicense() || license.size() != 1
                || (Object) license.getClass() != authors.getClass()
                || !String.join(" \n", license).equals("MIT")
                || license.iterator().next() != license.iterator().next()
                || !unlicensed.isEmpty() || (Object) unlicensed.getClass() != authors.getClass()
                || unlicensed != minMeta.getLicense() || unlicensed == license
                || (Object) unlicensed == (Object) minMeta.getProvides())
            throw new AssertionError("getLicense() " + license.getClass());
        try {{
            license.clear();
            throw new AssertionError("getLicense() accepted clear");
        }} catch (UnsupportedOperationException expected) {{
        }}
        var modmenuObj = fullMeta.getCustomValue("modmenu").getAsObject();
        var badgesArr = modmenuObj.get("badges").getAsArray();
        // Iterable default methods (`forEach`, `spliterator`) delegate to exact `iterator()`.
        var seenBadges = new java.util.ArrayList<String>();
        badgesArr.forEach(v -> seenBadges.add(v.getAsString()));
        if (!seenBadges.equals(java.util.List.of("library")))
            throw new AssertionError("CvArray.forEach: " + seenBadges);
        var seenKeys = new java.util.ArrayList<String>();
        modmenuObj.forEach(e -> seenKeys.add(e.getKey()));
        if (!seenKeys.equals(java.util.List.of("badges", "hard_doubles")))
            throw new AssertionError("CvObject.forEach: " + seenKeys);
        try {{
            var it = badgesArr.iterator();
            it.next();
            it.remove();
            throw new AssertionError("CvArray.iterator().remove() succeeded");
        }} catch (UnsupportedOperationException expected) {{
        }}
        try {{
            var it = modmenuObj.iterator();
            it.next().setValue(fullMeta.getCustomValue(""));
            throw new AssertionError("CvObject entry.setValue() succeeded");
        }} catch (UnsupportedOperationException expected) {{
        }}
        // `V1ModMetadata.getType()` is `ldc "fabric"` in 0.20.1: the interned literal.
        if (FabricLoader.getInstance().getModContainer("modmeta_full").get().getMetadata().getType() != "fabric")
            throw new AssertionError("getType() is not the interned literal");
        int seen = 0;
        for (var container : FabricLoader.getInstance().getAllMods()) {{
            if (container.getMetadata().getId().equals("modmeta_full")) seen++;
        }}
        if (seen != 1) throw new AssertionError("getAllMods: " + seen);
        var loader = FabricLoader.getInstance();
        var parent = loader.getModContainer("modmeta_full").orElseThrow();
        var child = loader.getModContainer("modmeta_lib").orElseThrow();
        var children = parent.getContainedMods();
        if (children.getClass() != java.util.ArrayList.class || children.size() != 1
                || children.iterator().next() != child || children == parent.getContainedMods())
            throw new AssertionError("nested list class, identity, or freshness");
        children.clear();
        if (parent.getContainedMods().stream().findFirst().orElseThrow() != child)
            throw new AssertionError("returned list changed the resolver");
        if ((Object) child.getContainedMods() != java.util.Collections.emptyList())
            throw new AssertionError("leaf is not Collections.emptyList()");
        // `getContainingMod()`: the loader's own container for a nested mod, and empty for a
        // jar of the mods folder and for the game provider's built-ins.
        if (child.getContainingMod().orElseThrow() != parent
                || loader.getModContainer("mixinextras").orElseThrow().getContainingMod().orElseThrow()
                        != loader.getModContainer("fabricloader").orElseThrow())
            throw new AssertionError("containing mod of a nested mod");
        for (String root : new String[] {{"modmeta_full", "modmeta_min", "modmeta_empty", "fabricloader", "java",
                "minecraft"}}) {{
            if (loader.getModContainer(root).orElseThrow().getContainingMod().isPresent())
                throw new AssertionError(root + " is contained");
        }}
        var containers = loader.getAllMods().stream().map(java.util.function.Function.identity())
                .collect(java.util.stream.Collectors.toMap(java.util.function.Function.identity(),
                        c -> c.getMetadata().getId(), (a, b) -> {{ throw new AssertionError("duplicate"); }}));
        var nestedIds = new java.util.ArrayList<String>();
        loader.getAllMods().forEach(c -> c.getContainedMods().stream().map(containers::get)
                .forEach(nestedIds::add));
        if (!nestedIds.contains("modmeta_lib") || !nestedIds.contains("mixinextras") || nestedIds.contains(null))
            throw new AssertionError("unresolved child " + nestedIds);
    }}
}}"#
        ),
    )
    .unwrap();
    fs::write(
        src.join("Custom.java"),
        "package probe;\npublic class Custom implements java.util.function.Supplier<String>, Runnable {\n    \
         public static int made;\n    public Custom() { made++; }\n    \
         @Override public String get() { return \"custom\"; }\n    @Override public void run() {}\n}\n",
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
        // realpack-r7: a jar mod's roots are answered (`tests/fabric_roots.rs`). wave-1220 P2:
        // so are the server's `minecraft` and `fabricloader` roots; `java`'s are still counted
        // (only its `findPath` of a name absent from every JDK is answered).
        kept = loader.getModContainer("java").get().getRootPaths();
        kept = loader.getModContainer("fabricloader").get().getOrigin();
        kept = loader.getModContainer("modmeta_full").get().getMetadata().getContributors();
        // A counted `String` cannot be a placeholder: the call throws once counted.
        try {
            kept = loader.getModContainer("modmeta_zeros").get().toString();
        } catch (Throwable counted) {
            kept = counted;
        }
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
            src.join("Custom.java"),
        ],
        &classes,
    );
    let mut entries = vec![
        ("fabric.mod.json", case("full.json")),
        ("META-INF/jars/lib-0.3.0.jar", nested),
    ];
    for class in ["Lines", "Probe", "Counted", "Custom"] {
        entries.push((
            match class {
                "Lines" => "probe/Lines.class",
                "Probe" => "probe/Probe.class",
                "Custom" => "probe/Custom.class",
                _ => "probe/Counted.class",
            },
            fs::read(classes.join(format!("probe/{class}.class"))).unwrap(),
        ));
    }
    fs::write(mods.join("full.jar"), jar(&entries)).unwrap();
    let jars: Vec<PathBuf> = ["full.jar", "minimal.jar", "emptyname.jar", "zeros.jar"]
        .iter()
        .map(|name| mods.join(name))
        .collect();

    // Fabric runs `dup.jar`, merging its two `custom` objects. Decaf does not model the merge
    // and refuses the document at `load` rather than answer from one of them.
    let with_dup: Vec<PathBuf> = jars.iter().cloned().chain([mods.join("dup.jar")]).collect();
    let report = launch(&inputs, "main", &with_dup);
    assert_eq!(report["verdict"], "refused", "{report}");
    assert_eq!(report["stage"], "load", "{report}");
    assert!(
        report["error"]
            .as_str()
            .is_some_and(|e| e.contains("dup.jar")
                && e.contains("custom")
                && e.contains("appears twice")),
        "{report}"
    );

    let report = launch(&inputs, "main", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    // 3. What stays counted, each once, under the member the shim stub names.
    // (`modmeta_full`'s `getVersion()` now answers exact `SemanticVersionImpl` with 0 counts.)
    let report = launch(&inputs, "server", &jars);
    let counts = counted(&report);
    assert_eq!(
        counts,
        BTreeMap::from([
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
                "net/fabricmc/loader/impl/metadata/V1ModMetadata#getContributors()Ljava/util/Collection;"
                    .to_owned(),
                1
            ),
            (
                "net/fabricmc/loader/impl/ModContainerImpl#toString()Ljava/lang/String;".to_owned(),
                1
            ),
        ]),
        "{report}"
    );
}

/// `ModOriginImpl.getPaths()` end to end on HotSpot: Xaero's jar lookup, the list against the zip
/// root, and what stays unanswered. Fabric's `toString()` and first root opening read the same
/// mutable list, so each refuses after a mod changes it. The real loader's own answers are
/// compared line by line by the test above (`Lines.java`).
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_root_jars_origin_paths_are_one_mutable_list_of_the_presented_jar() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("origin-paths");
    let get_paths = "net/fabricmc/loader/impl/metadata/ModOriginImpl#getPaths()Ljava/util/List;";
    let changed = "a mod changed the origin path list of origin_paths";
    let cases = [
        (
            "known",
            r#"
        if (origin.getKind() != ModOrigin.Kind.PATH) throw new AssertionError("kind");
        Path path = (Path) origin.getPaths().get(0);
        if (!path.getFileName().toString().endsWith(".jar")
                || !path.toFile().getPath().equals("/horizon/game/mods/known.jar"))
            throw new AssertionError("jar " + path);
        if (origin.getPaths() != self.getOrigin().getPaths()
                || origin.getPaths().getClass() != java.util.ArrayList.class)
            throw new AssertionError("list");
        var alias = FabricLoader.getInstance().getModContainer("another_name").get();
        if (origin.getPaths() != alias.getOrigin().getPaths())
            throw new AssertionError("alias");
        origin.getPaths().clear();
        alias.getOrigin().getPaths().add(path);
        if (!origin.toString().equals(path.toString())) throw new AssertionError("restored");
        Path root = self.getRootPaths().get(0);
        if (((Object) root).getClass() == ((Object) path).getClass() || root.equals(path) || root.getFileName() != null)
            throw new AssertionError("zip root");
        if (!origin.toString().equals(path.toString())) throw new AssertionError("text");"#,
            None,
            "",
        ),
        (
            "text",
            "origin.getPaths().clear(); kept = origin.toString();",
            None,
            changed,
        ),
        (
            "cached_text",
            "self.getRootPaths(); origin.getPaths().clear(); kept = origin.toString();",
            None,
            changed,
        ),
        (
            "find",
            "origin.getPaths().clear(); kept = self.findPath(\"fabric.mod.json\");",
            None,
            changed,
        ),
        (
            "roots",
            "origin.getPaths().set(0, Path.of(\"/other.jar\")); kept = self.getRootPaths();",
            None,
            changed,
        ),
        (
            "opened",
            // Roots Fabric already opened are cached, so a later change does not reach them.
            "Object before = self.getRootPaths(); origin.getPaths().clear();\
             if (before != self.getRootPaths()) throw new AssertionError(\"roots\");",
            None,
            "",
        ),
        (
            "nested",
            "kept = FabricLoader.getInstance().getModContainer(\"origin_child\").get()\
             .getOrigin().getPaths();",
            Some(get_paths),
            "",
        ),
    ];
    for (name, body, count, refusal) in cases {
        let src = work.0.join(name);
        fs::create_dir_all(&src).unwrap();
        fs::write(
            src.join("Paths.java"),
            format!(
                r#"package probe;
import java.nio.file.Path;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.metadata.ModOrigin;
public class Paths implements ModInitializer {{
    public static Object kept;
    @Override public void onInitialize() {{
        var self = FabricLoader.getInstance().getModContainer("origin_paths").get();
        var origin = self.getOrigin();
        {body}
    }}
}}
"#
            ),
        )
        .unwrap();
        let classes = src.join("classes");
        javac(
            &["-cp", inputs.loader.to_str().unwrap()],
            &[src.join("Paths.java")],
            &classes,
        );
        let child = jar(&[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"origin_child","version":"1.0.0"}"#.to_vec(),
        )]);
        let path = src.join(format!("{name}.jar"));
        fs::write(
            &path,
            jar(&[
                (
                    "fabric.mod.json",
                    br#"{"schemaVersion":1,"id":"origin_paths","version":"1.0.0","provides":["another_name"],"jars":[{"file":"child.jar"}],"entrypoints":{"main":["probe.Paths"]}}"#.to_vec(),
                ),
                ("child.jar", child),
                (
                    "probe/Paths.class",
                    fs::read(classes.join("probe/Paths.class")).unwrap(),
                ),
            ]),
        )
        .unwrap();
        let report = launch(&inputs, "main", &[path]);
        let text = report.to_string();
        assert!(text.contains("probe.Paths"), "{name}: {report}");
        assert!(!text.contains("AssertionError"), "{name}: {report}");
        let counts: BTreeMap<String, u64> = count.into_iter().map(|c| (c.to_owned(), 1)).collect();
        assert_eq!(counted(&report), counts, "{name}: {report}");
        if !refusal.is_empty() {
            assert_ne!(report["verdict"], "ran-clean", "{name}: {report}");
            assert!(text.contains(refusal), "{name}: {report}");
        } else if count.is_none() {
            assert_eq!(report["verdict"], "ran-clean", "{name}: {report}");
        }
    }
}

/// Review round 4, end to end: a nested jar whose entry name Fabric picks by a discovery
/// thread race. `pa` nests `leaf` at `from-pa.jar`; `carrier` nests `pb 1.0.0`, which nests the
/// same `leaf` bytes at another name; the root `pb 2.0.0` wins, so `pb 1.0.0` is dropped and
/// `leaf`'s only surviving parent is `pa`. Fabric's `getParentSubLocation()` is either name,
/// depending on which parent a `ForkJoinPool` thread scanned first, so HotSpot counts it and the
/// origin's `toString`, and still answers `getParentModId()` and `getKind()`. The control nests
/// both copies under the same name: then every answer is exact and the launch is `ran-clean`.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_nested_entry_fabric_picks_by_a_race_is_counted() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("race");
    let loader = inputs.loader.to_str().unwrap();
    let src = work.0.join("src/probe");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("Race.java"),
        r#"package probe;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
public class Race implements ModInitializer {
    public static Object kept;

    public static void paFirst() { shared("pa", "pb"); }
    public static void pbFirst() { shared("pb", "pa"); }
    public static void sharedOrigin() {
        kept = FabricLoader.getInstance().getModContainer("shared").orElseThrow().getOrigin();
    }

    static void shared(String first, String second) {
        var loader = FabricLoader.getInstance();
        var child = loader.getModContainer("shared").orElseThrow();
        var yes = loader.getModContainer(first).orElseThrow().getContainedMods();
        var no = loader.getModContainer(second).orElseThrow().getContainedMods();
        if (yes.size() != 1 || yes.iterator().next() != child
                || loader.getModContainer("shared_alias").orElseThrow() != child
                || (Object) no != java.util.Collections.emptyList())
            throw new AssertionError("shared child must belong only to " + first);
        // The nested ZIP is in reverse ID and metadata order.
        var leaves = child.getContainedMods().stream().toList();
        if (leaves.size() != 2
                || leaves.get(0) != loader.getModContainer("zeta_leaf").orElseThrow()
                || leaves.get(1) != loader.getModContainer("alpha_leaf").orElseThrow())
            throw new AssertionError("lost nested ZIP order");
        // The first surviving parent in discovery order, whichever way the ids sort, and only
        // one level up.
        if (child.getContainingMod().orElseThrow() != loader.getModContainer(first).orElseThrow()
                || leaves.get(0).getContainingMod().orElseThrow() != child
                || leaves.get(1).getContainingMod().orElseThrow() != child
                || loader.getModContainer(first).orElseThrow().getContainingMod().isPresent()
                || loader.getModContainer(second).orElseThrow().getContainingMod().isPresent())
            throw new AssertionError("containing mod of a shared nested mod");
    }

    @Override public void onInitialize() {
        var loader = FabricLoader.getInstance();
        var leaf = loader.getModContainer("leaf").orElseThrow();
        var children = loader.getModContainer("pa").orElseThrow().getContainedMods();
        if (children.size() != 1 || children.iterator().next() != leaf)
            throw new AssertionError("child after version selection");
        // `pb` is the root 2.0.0; `carrier` nested the 1.0.0 that Fabric dropped.
        if (leaf.getContainingMod().orElseThrow() != loader.getModContainer("pa").orElseThrow()
                || loader.getModContainer("pb").orElseThrow().getContainingMod().isPresent()
                || loader.getModContainer("carrier").orElseThrow().getContainingMod().isPresent())
            throw new AssertionError("containing mod after version selection");
        var origin = leaf.getOrigin();
        if (!origin.getKind().name().equals("NESTED")) throw new AssertionError("kind " + origin.getKind());
        if (!origin.getParentModId().equals("pa")) throw new AssertionError("parent " + origin.getParentModId());
        // Answered only where it is certain, and then it must be `pa`'s own name.
        try {
            String at = origin.getParentSubLocation();
            if (!at.equals("META-INF/jars/from-pa.jar")) throw new AssertionError("sub-location " + at);
        } catch (AssertionError wrong) {
            throw wrong;
        } catch (Throwable counted) {
            kept = counted;
        }
        try {
            String text = origin.toString();
            if (!text.equals("pa:META-INF/jars/from-pa.jar")) throw new AssertionError("toString " + text);
        } catch (AssertionError wrong) {
            throw wrong;
        } catch (Throwable counted) {
            kept = counted;
        }
    }
}
"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(&["-cp", loader], &[src.join("Race.java")], &classes);
    let race_class = fs::read(classes.join("probe/Race.class")).unwrap();
    let meta = |id: &str, version: &str, extra: &str| {
        format!(r#"{{"schemaVersion":1,"id":"{id}","version":"{version}"{extra}}}"#).into_bytes()
    };
    let nests = |file: &str| format!(r#","jars":[{{"file":"{file}"}}]"#);
    let leaf = jar(&[("fabric.mod.json", meta("leaf", "1.0.0", ""))]);
    let from_pa = "META-INF/jars/from-pa.jar";

    // ModDiscoverer attaches parents breadth first in discovery order. Reverse
    // the root arguments while keeping resolution order (sorted by ID) fixed.
    // A nested mod scans its own children in ZIP order, unlike a root mod.
    let shared = jar(&[
        (
            "fabric.mod.json",
            meta(
                "shared",
                "1.0.0",
                r#","provides":["shared_alias"],"jars":[{"file":"a.jar"},{"file":"z.jar"}]"#,
            ),
        ),
        (
            "z.jar",
            jar(&[("fabric.mod.json", meta("zeta_leaf", "1.0.0", ""))]),
        ),
        (
            "a.jar",
            jar(&[("fabric.mod.json", meta("alpha_leaf", "1.0.0", ""))]),
        ),
    ]);
    let pa = work.0.join("pa.jar");
    let pb = work.0.join("pb.jar");
    fs::write(&pa, jar(&[
        ("fabric.mod.json", meta("pa", "1.0.0",
            r#","jars":[{"file":"from_pa.jar"}],"entrypoints":{"pa_first":["probe.Race::paFirst"],"pb_first":["probe.Race::pbFirst"],"shared_origin":["probe.Race::sharedOrigin"]}"#)),
        ("from_pa.jar", shared.clone()),
        ("probe/Race.class", race_class.clone()),
    ])).unwrap();
    fs::write(
        &pb,
        jar(&[
            (
                "fabric.mod.json",
                meta("pb", "1.0.0", &nests("from_pb.jar")),
            ),
            ("from_pb.jar", shared),
        ]),
    )
    .unwrap();
    for (stage, jars) in [
        ("pa_first", [pa.clone(), pb.clone()]),
        ("pb_first", [pb.clone(), pa.clone()]),
    ] {
        let report = launch(&inputs, stage, &jars);
        assert_eq!(
            report["entrypoints"].as_array().unwrap().len(),
            1,
            "{report}"
        );
        assert_eq!(report["verdict"], "ran-clean", "{report}");
        assert_eq!(counted(&report), BTreeMap::new(), "{report}");
    }
    let report = launch(&inputs, "shared_origin", &[pb, pa]);
    assert_eq!(counted(&report), BTreeMap::from([(
        "net/fabricmc/loader/impl/ModContainerImpl#getOrigin()Lnet/fabricmc/loader/api/metadata/ModOrigin;".to_owned(),
        1,
    )]), "{report}");

    for (case, pb_entry, counts) in [
        (
            "race",
            "META-INF/jars/from-pb.jar",
            BTreeMap::from([
                (
                    "net/fabricmc/loader/impl/metadata/ModOriginImpl#getParentSubLocation()Ljava/lang/String;"
                        .to_owned(),
                    1,
                ),
                (
                    "net/fabricmc/loader/impl/metadata/ModOriginImpl#toString()Ljava/lang/String;"
                        .to_owned(),
                    1,
                ),
            ]),
        ),
        ("same", from_pa, BTreeMap::new()),
    ] {
        let mods = work.0.join(case);
        fs::create_dir_all(&mods).unwrap();
        let pb = jar(&[
            ("fabric.mod.json", meta("pb", "1.0.0", &nests(pb_entry))),
            (pb_entry, leaf.clone()),
        ]);
        let entrypoint = r#","entrypoints":{"main":["probe.Race"]}"#;
        let files = [
            (
                "carrier.jar",
                jar(&[
                    (
                        "fabric.mod.json",
                        meta("carrier", "1.0.0", &nests("META-INF/jars/pb.jar")),
                    ),
                    ("META-INF/jars/pb.jar", pb),
                ]),
            ),
            ("pb.jar", jar(&[("fabric.mod.json", meta("pb", "2.0.0", ""))])),
            (
                "pa.jar",
                jar(&[
                    (
                        "fabric.mod.json",
                        meta("pa", "1.0.0", &format!("{}{entrypoint}", nests(from_pa))),
                    ),
                    (from_pa, leaf.clone()),
                    ("probe/Race.class", race_class.clone()),
                ]),
            ),
        ];
        let mut jars = Vec::new();
        for (name, bytes) in files {
            fs::write(mods.join(name), bytes).unwrap();
            jars.push(mods.join(name));
        }
        // More than one launch: the race is Fabric's, and the answer must not depend on it.
        for _ in 0..3 {
            let report = launch(&inputs, "main", &jars);
            assert!(
                report["entrypoints"].to_string().contains("probe.Race"),
                "{case}: {report}"
            );
            assert!(
                !report.to_string().contains("AssertionError"),
                "{case}: {report}"
            );
            assert_eq!(counted(&report), counts, "{case}: {report}");
            if counts.is_empty() {
                assert_eq!(report["verdict"], "ran-clean", "{case}: {report}");
            }
        }
    }
}

/// Each class of the exact-shim allow-list has the same shape in the real loader and in the
/// production shim jar: `tests/modmeta/shapes.txt`, which `loader/exact.rs` also pins the list's
/// `final` and overrides to.
/// realpack-r5b: `EntrypointContainer.getEntrypoint()` answers only what Fabric Loader 0.20.1's
/// `DefaultLanguageAdapter.create` builds, and refuses every case where Fabric throws its
/// `EntrypointException` (which HotSpot does not build) or uses another adapter:
/// * a lifecycle key's stage type (`server` asked as `DedicatedServerModInitializer`) is built
///   by the same `getDeclaredConstructor().newInstance()`, so a class or constructor that is not
///   public fails its access check, and a constructor that throws fails too;
/// * a mod's own adapter named `"kotlin"` refuses (fabric-language-kotlin's is answered, see
///   `fabric_entrypoints.rs`); the mod declares it in `languageAdapters`, so setup passes;
/// * realpack-r6 NB2: an explicit `"adapter": ""` fails setup as 0.20.1's does, with
///   `Could not find adapter '' (mod <id>!)`; it is not Fabric's `default`;
/// * a null requested type is a list of containers, and `getEntrypoint()` refuses;
/// * a call that does not go through a rewritten call site (a method reference) reaches the
///   shim's own method, which the host counts.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn an_entrypoint_fabric_cannot_build_refuses() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("entrypoints");
    let loader = inputs.loader.to_str().unwrap();
    let src = work.0.join("src/probe");
    fs::create_dir_all(&src).unwrap();
    let sources = [
        (
            "Cases.java",
            r#"package probe;
import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.entrypoint.EntrypointContainer;
public class Cases {
    public static Object kept;
    static EntrypointContainer<?> server(int i) {
        return FabricLoader.getInstance()
                .getEntrypointContainers("server", DedicatedServerModInitializer.class).get(i);
    }
    public static void hiddenClass() { kept = server(0).getEntrypoint(); }
    public static void privateConstructor() { kept = server(1).getEntrypoint(); }
    public static void throwingConstructor() {
        try {
            kept = server(2).getEntrypoint();
        } catch (RuntimeException e) {
            kept = e;
        }
    }
    public static void hiddenByQuery() {
        kept = FabricLoader.getInstance().getEntrypoints("server", DedicatedServerModInitializer.class);
    }
    public static void kotlin() {
        kept = FabricLoader.getInstance().getEntrypointContainers("ep_kotlin", Runnable.class).get(0).getEntrypoint();
    }
    public static void nullType() {
        kept = FabricLoader.getInstance().getEntrypointContainers("ep_ok", null).get(0).getEntrypoint();
    }
    public static void methodReference() {
        java.util.function.Function<EntrypointContainer<Runnable>, Runnable> get = EntrypointContainer::getEntrypoint;
        kept = get.apply(FabricLoader.getInstance().getEntrypointContainers("ep_ok", Runnable.class).get(0));
    }
    // `FabricLoaderImpl.INSTANCE` is the one loader object, of exactly that class.
    public static void implementationLoader() {
        var impl = net.fabricmc.loader.impl.FabricLoaderImpl.INSTANCE;
        FabricLoader loader = impl;
        if (loader != FabricLoader.getInstance() || loader != net.fabricmc.loader.FabricLoader.INSTANCE
                || loader.getClass() != net.fabricmc.loader.impl.FabricLoaderImpl.class
                || !loader.equals(impl) || loader.hashCode() != System.identityHashCode(impl)) {
            throw new AssertionError("loader identity");
        }
        if (!(loader.getEntrypoints("ep_ok", Runnable.class).get(0) instanceof Ok)
                || loader.getEntrypoints("ep_ok", Runnable.class).get(0)
                        != impl.getEntrypoints("ep_ok", Runnable.class).get(0)) {
            throw new AssertionError("entrypoints");
        }
    }
    public static void storedEnvironment() {
        var impl = net.fabricmc.loader.impl.FabricLoaderImpl.INSTANCE;
        if (impl.isDevelopmentEnvironment()) throw new AssertionError("development");
    }
    // The invocation is a branch target, even though the field immediately precedes it.
    public static void joinedEnvironment() {
        if ((kept != null ? null : net.fabricmc.loader.impl.FabricLoaderImpl.INSTANCE)
                .isDevelopmentEnvironment()) throw new AssertionError("development");
    }
    public static void implementationContainers() {
        var containers = net.fabricmc.loader.impl.FabricLoaderImpl.INSTANCE
                .getEntrypointContainers("ep_ok", Runnable.class);
        if (containers.size() != 1 || !containers.get(0).getDefinition().equals("probe.Ok")
                || !(containers.get(0).getEntrypoint() instanceof Ok)) throw new AssertionError("containers");
    }
    // A bound method reference (libjf `FabricEntrypointStorage.convert`, shulkerboxtooltip
    // `PluginManagerImpl`): real Fabric links it and returns the instance.
    public static void boundReference() {
        EntrypointContainer<Runnable> c = FabricLoader.getInstance().getEntrypointContainers("ep_ok", Runnable.class).get(0);
        java.util.function.Supplier<Runnable> get = c::getEntrypoint;
        kept = get.get();
        if (!(kept instanceof Ok) || kept != c.getEntrypoint()) throw new AssertionError("bound reference");
        java.util.function.Supplier<String> definition = c::getDefinition;
        if (!definition.get().equals("probe.Ok")) throw new AssertionError(definition.get());
        // A container of the mod's own answers through its own method.
        EntrypointContainer<Runnable> own = new OwnContainer();
        get = own::getEntrypoint;
        if (get.get() != null) throw new AssertionError("own container");
        java.util.function.Supplier<Object> provider = own::getProvider;
        try {
            throw new AssertionError(provider.get());
        } catch (IllegalStateException e) {
            if (!"own".equals(e.getMessage())) throw e;
        }
        EntrypointContainer<Runnable> none = null;
        try {
            get = none::getEntrypoint;
            throw new AssertionError("null receiver linked");
        } catch (NullPointerException expected) {
        }
    }
    public static void control() {
        var c = FabricLoader.getInstance().getEntrypointContainers("ep_ok", Runnable.class).get(0);
        if (!(c.getEntrypoint() instanceof Ok) || c.getEntrypoint() != c.getEntrypoint()) throw new AssertionError("control");
    }
}
"#,
        ),
        (
            "Hidden.java",
            "package probe;\nclass Hidden implements net.fabricmc.api.DedicatedServerModInitializer {\n    \
             public Hidden() {}\n    @Override public void onInitializeServer() {}\n}\n",
        ),
        (
            "PrivateConstructor.java",
            "package probe;\npublic class PrivateConstructor implements net.fabricmc.api.DedicatedServerModInitializer {\n    \
             private PrivateConstructor() {}\n    @Override public void onInitializeServer() {}\n}\n",
        ),
        (
            "Throwing.java",
            "package probe;\npublic class Throwing implements net.fabricmc.api.DedicatedServerModInitializer {\n    \
             public Throwing() { throw new IllegalStateException(\"decaf-probe-throwing\"); }\n    \
             @Override public void onInitializeServer() {}\n}\n",
        ),
        (
            "OwnContainer.java",
            "package probe;\npublic class OwnContainer implements net.fabricmc.loader.api.entrypoint.EntrypointContainer<Runnable> {\n    \
             @Override public Runnable getEntrypoint() { return null; }\n    \
             @Override public net.fabricmc.loader.api.ModContainer getProvider() { throw new IllegalStateException(\"own\"); }\n}\n",
        ),
        (
            "Ok.java",
            "package probe;\npublic class Ok implements Runnable {\n    @Override public void run() {}\n}\n",
        ),
        // realpack-r6 NB3: the lifecycle builds this class (not public) as the server stage, so
        // its stage instance exists before the query; `create` could not have built it.
        (
            "HiddenAsker.java",
            "package probe;\nclass HiddenAsker implements net.fabricmc.api.DedicatedServerModInitializer {\n    \
             @Override public void onInitializeServer() {\n        \
             Cases.kept = net.fabricmc.loader.api.FabricLoader.getInstance().getEntrypointContainers(\"server\", \
             net.fabricmc.api.DedicatedServerModInitializer.class).get(0).getEntrypoint();\n    }\n}\n",
        ),
    ];
    let mut paths = Vec::new();
    for (name, text) in sources {
        fs::write(src.join(name), text).unwrap();
        paths.push(src.join(name));
    }
    let classes = work.0.join("classes");
    javac(&["-cp", loader], &paths, &classes);
    let cases = [
        ("hiddenClass", "IllegalAccessException"),
        ("privateConstructor", "IllegalAccessException"),
        ("throwingConstructor", "decaf-probe-throwing"),
        ("hiddenByQuery", "IllegalAccessException"),
        ("kotlin", "language adapter kotlin"),
        ("nullType", "no requested type"),
    ];
    let mut entrypoints = serde_json::json!({
        "server": ["probe.Hidden", "probe.PrivateConstructor", "probe.Throwing"],
        "ep_kotlin": [{"adapter": "kotlin", "value": "probe.Ok"}],
        "ep_ok": ["probe.Ok"],
        "case_methodReference": ["probe.Cases::methodReference"],
        "case_boundReference": ["probe.Cases::boundReference"],
        "case_control": ["probe.Cases::control"],
        "case_implementationLoader": ["probe.Cases::implementationLoader"],
        "case_storedEnvironment": ["probe.Cases::storedEnvironment"],
        "case_joinedEnvironment": ["probe.Cases::joinedEnvironment"],
        "case_implementationContainers": ["probe.Cases::implementationContainers"],
    });
    for (case, _) in cases {
        entrypoints[format!("case_{case}")] = serde_json::json!([format!("probe.Cases::{case}")]);
    }
    let probe_jar = |file: &str, meta: serde_json::Value| {
        let mut entries = vec![("fabric.mod.json".to_owned(), meta.to_string().into_bytes())];
        for class in [
            "Cases",
            "Hidden",
            "PrivateConstructor",
            "Throwing",
            "Ok",
            "HiddenAsker",
            "OwnContainer",
        ] {
            entries.push((
                format!("probe/{class}.class"),
                fs::read(classes.join(format!("probe/{class}.class"))).unwrap(),
            ));
        }
        let entries: Vec<(&str, Vec<u8>)> = entries
            .iter()
            .map(|(n, b)| (n.as_str(), b.clone()))
            .collect();
        let path = work.0.join(file);
        fs::write(&path, jar(&entries)).unwrap();
        path
    };
    let meta = serde_json::json!({
        "schemaVersion": 1, "id": "modmeta_entrypoints", "version": "1", "entrypoints": entrypoints,
        "languageAdapters": {"kotlin": "probe.KotlinAdapter"},
    });
    let jars = [probe_jar("entrypoints.jar", meta)];

    // NB2: the same mod with one more key whose declaration spells an empty adapter name.
    let mut empty = entrypoints.clone();
    empty["ep_empty"] = serde_json::json!([{"adapter": "", "value": "probe.Ok"}]);
    let meta = serde_json::json!({
        "schemaVersion": 1, "id": "modmeta_adapter", "version": "1", "entrypoints": empty,
        "languageAdapters": {"kotlin": "probe.KotlinAdapter"},
    });
    let report = launch(&inputs, "case_control", &[probe_jar("adapter.jar", meta)]);
    assert_eq!(report["stage"], "setup", "{report}");
    assert_eq!(
        report["error"], "Could not find adapter '' (mod modmeta_adapter!)",
        "{report}"
    );

    let report = launch(&inputs, "case_control", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");
    // A bound method reference links as on real Fabric and gives the entry's one instance, which
    // the written-out call gives too. It captures the container as `Object`, the static method's
    // parameter type. A null receiver fails where javac checks it, before the site.
    let report = launch(&inputs, "case_boundReference", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");
    for (case, why) in cases {
        let report = launch(&inputs, &format!("case_{case}"), &jars);
        assert_eq!(report["verdict"], "refused", "{case}: {report}");
        assert!(report.to_string().contains(why), "{case}: {report}");
    }
    // These four were counted reads of `FabricLoaderImpl.INSTANCE` while the loader crossed as a
    // carrier, which is no instance of that final class. It crosses as the class itself now.
    for case in [
        "implementationLoader",
        "storedEnvironment",
        "joinedEnvironment",
        "implementationContainers",
    ] {
        let report = launch(&inputs, &format!("case_{case}"), &jars);
        assert_eq!(report["verdict"], "ran-clean", "{case}: {report}");
        assert_eq!(counted(&report), BTreeMap::new(), "{case}: {report}");
    }
    // NB3: a stage instance the lifecycle already built is still refused to a query when
    // `create` could not have built it (the access check comes before the cached instance).
    let meta = serde_json::json!({
        "schemaVersion": 1, "id": "modmeta_prepopulated", "version": "1",
        "entrypoints": {"server": ["probe.HiddenAsker"]},
    });
    let report = launch(&inputs, "server", &[probe_jar("prepopulated.jar", meta)]);
    assert_eq!(report["verdict"], "refused", "{report}");
    assert!(
        report
            .to_string()
            .contains("getEntrypoint() of server probe.HiddenAsker: IllegalAccessException"),
        "{report}"
    );
    // wave-1220 P2: a method reference to `EntrypointContainer::getEntrypoint` links to the same
    // exact answer as the written-out call (it was counted before): clean, nothing counted.
    let report = launch(&inputs, "case_methodReference", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");
}

/// A mod can add entrypoints to the loader's own storage by reflection while `preLaunch` runs
/// (`LoaderStorage.java`). The map is the one the real loader builds, an added entry runs last in
/// its stage and every query sees it. Anything else done to the storage stops its stage.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn entrypoints_added_to_the_loader_storage_run_in_their_stage() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("storage");
    let loader = inputs.loader.to_str().unwrap();
    let src = work.0.join("src");
    fs::create_dir_all(&src).unwrap();
    // The keys below in the order the slots have them, put in the real storage by its own method.
    let keys = ["main", "preLaunch", "server", "client", "zeta"];
    fs::write(
        src.join("Real.java"),
        include_str!("modmeta/StorageReal.java"),
    )
    .unwrap();
    let real = work.0.join("real");
    javac(&["-cp", loader], &[src.join("Real.java")], &real);
    let out = Command::new("java")
        .arg("-cp")
        .arg(format!("{}:{loader}", real.display()))
        .arg("Real")
        .args(keys)
        .current_dir(&work.0)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let shape = String::from_utf8(out.stdout).unwrap();
    let source = include_str!("modmeta/StorageProbe.java").replace("@SHAPE@", shape.trim());
    fs::write(src.join("StorageProbe.java"), source).unwrap();
    let classes = work.0.join("classes");
    javac(&["-cp", loader], &[src.join("StorageProbe.java")], &classes);
    let files: Vec<_> = fs::read_dir(classes.join("probe"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    let run = |early: &str, kind: &str, entrypoints: Value| {
        let mut entrypoints = entrypoints;
        entrypoints["preLaunch"] = serde_json::json!([format!("probe.StorageProbe::{early}")]);
        let base = serde_json::json!({
            "schemaVersion": 1, "id": "a_base", "version": "1", "entrypoints": entrypoints,
        });
        let other = serde_json::json!({
            "schemaVersion": 1, "id": "b_other", "version": "1",
            "entrypoints": {"client": ["probe.Absent"], "zeta": ["probe.StorageProbe$Second"]},
        });
        let mut entries = vec![("fabric.mod.json".to_owned(), base.to_string().into_bytes())];
        for file in &files {
            let name = file.file_name().unwrap().to_str().unwrap();
            entries.push((format!("probe/{name}"), fs::read(file).unwrap()));
        }
        let entries: Vec<_> = entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.clone()))
            .collect();
        let paths = [work.0.join("base.jar"), work.0.join("other.jar")];
        fs::write(&paths[0], jar(&entries)).unwrap();
        fs::write(
            &paths[1],
            jar(&[("fabric.mod.json", other.to_string().into_bytes())]),
        )
        .unwrap();
        launch(&inputs, kind, &paths)
    };
    let all = "preLaunch,main,server";
    let first = "probe.StorageProbe$First";
    let last = "probe.StorageProbe$Last";
    let whole = serde_json::json!({"main": [first], "server": [last]});
    let results = |report: &Value| -> Vec<(String, String, bool)> {
        report["entrypoint_results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["stage"].as_str().unwrap().to_owned(),
                    row["class"].as_str().unwrap().to_owned(),
                    row["returned"].as_bool().unwrap(),
                )
            })
            .collect()
    };
    let row = |stage: &str, class: &str, returned| (stage.to_owned(), class.to_owned(), returned);

    let report = run("add", all, whole.clone());
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");
    assert_eq!(
        results(&report),
        [
            row("preLaunch", "probe.StorageProbe", true),
            row("main", first, true),
            row("main", "probe.StorageProbe$Added", true),
            row("server", last, true),
        ],
        "{report}"
    );
    let added: Vec<_> = report["entrypoint_results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["added"] == true)
        .collect();
    assert_eq!(added, [false, false, true, false]);

    // Reading the storage changes nothing.
    let report = run("read", all, serde_json::json!({"main": [first]}));
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(results(&report).len(), 2, "{report}");

    // A null or empty key is a key like any other to every query.
    let report = run("nullKey", all, serde_json::json!({"main": [first]}));
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    // What the launch does not follow stops the stage that would read it.
    for (case, why) in [
        ("removed", "main: "),
        ("foreign", "an object of the mod's own"),
        ("shared", "in the storage twice"),
    ] {
        let report = run(case, all, whole.clone());
        assert!(
            report["failed"].to_string().contains(why),
            "{case}: {report}"
        );
        assert_ne!(report["verdict"], "ran-clean", "{case}: {report}");
        // The shared entry is found when `server` starts, after `main` ran.
        assert!(
            results(&report)
                .iter()
                .all(|(stage, _, returned)| stage == "preLaunch"
                    || !returned
                    || (case == "shared" && stage == "main")),
            "{case}: {report}"
        );
    }
    // An entry of a stage no mod declares does not run, and the launch says so.
    let report = run("add", all, serde_json::json!({"server": [last]}));
    assert!(
        report["failed"]
            .to_string()
            .contains("NullPointerException"),
        "{report}"
    );
    let report = run("create", all, serde_json::json!({"main": [first]}));
    assert!(
        report["failed"]
            .to_string()
            .contains("server: 1 added entrypoints of a stage no mod declares did not run"),
        "{report}"
    );
    // Refused in the mod's own call: other members, other adapters, and an order nobody knows.
    for (case, why) in [
        ("otherField", "java/lang/reflect/Field#setAccessible(Z)V"),
        ("otherAdapter", "NewEntry with another language adapter"),
        ("instanceMap", "java/lang/reflect/Field#setAccessible(Z)V"),
        ("sharedKeys", "in the storage twice"),
    ] {
        let report = run(case, all, whole.clone());
        assert!(
            report["failed"].to_string().contains(why),
            "{case}: {report}"
        );
        assert_ne!(report["verdict"], "ran-clean", "{case}: {report}");
    }
    let report = run(
        "read",
        all,
        serde_json::json!({"main": [first], "Aa": ["probe.Absent"], "BB": ["probe.Absent"]}),
    );
    assert!(
        report["failed"]
            .to_string()
            .contains("the order of the keys"),
        "{report}"
    );
    // A query the class loader does not rewrite asks the host, which no longer knows the rows.
    let report = run("reference", all, serde_json::json!({"main": [first]}));
    assert_eq!(
        counted(&report).keys().collect::<Vec<_>>(),
        [
            "net/fabricmc/loader/api/FabricLoader#getEntrypointContainers(Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;"
        ],
        "{report}"
    );
}

/// Closing a stream over `FileDescriptor.out` or `.err` closes that descriptor for every other
/// stream over it. The probe's answers are the running JDK's own, taken in a plain JVM first, and
/// each descriptor's one close is counted.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_closed_console_descriptor_answers_as_the_jdk_does() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("console");
    let loader = inputs.loader.to_str().unwrap();
    let probe = work.0.join("ConsoleProbe.java");
    let stream = "java/io/FileOutputStream#close()V";
    let print = "java/io/PrintStream#close()V";
    for (out, err, closes) in [
        ("stream", "system", vec![(stream, 1), (print, 1)]),
        ("pending", "wrapper", vec![(stream, 2)]),
        ("system", "pending", vec![(stream, 1), (print, 1)]),
    ] {
        let source = include_str!("modmeta/ConsoleProbe.java")
            .replace("@OUT@", out)
            .replace("@ERR@", err);
        fs::write(&probe, &source).unwrap();
        let plain = work.0.join("plain");
        javac(&["-cp", loader], std::slice::from_ref(&probe), &plain);
        let log = work.0.join("log");
        // The driver's own JDK (`vm.rs`), which need not be the one on PATH.
        let home = std::env::var_os("DECAF_JAVA_HOME").or_else(|| std::env::var_os("JAVA_HOME"));
        let java = home.map_or("java".into(), |home| Path::new(&home).join("bin/java"));
        let ran = Command::new(java)
            .arg("-cp")
            .arg(format!("{}:{loader}", plain.display()))
            .args(["probe.ConsoleProbe", out, err])
            .arg(&log)
            .output()
            .unwrap();
        assert!(ran.status.success(), "{ran:?}");
        let expected = fs::read_to_string(&log).unwrap();
        assert!(
            expected.contains("one java.io.IOException: Stream Closed"),
            "{expected}"
        );
        // Nothing written after the close reaches the descriptor.
        assert_eq!(
            String::from_utf8(ran.stdout).unwrap(),
            "a file stream\na print stream\n"
        );
        fs::write(&probe, source.replace("@EXPECTED@", &expected)).unwrap();
        let classes = work.0.join("classes");
        javac(&["-cp", loader], std::slice::from_ref(&probe), &classes);
        let meta = serde_json::json!({
            "schemaVersion": 1, "id": "console", "version": "1",
            "entrypoints": {"main": ["probe.ConsoleProbe"]},
        });
        let mut entries = vec![("fabric.mod.json".to_owned(), meta.to_string().into_bytes())];
        for file in fs::read_dir(classes.join("probe")).unwrap() {
            let file = file.unwrap();
            let name = file.file_name().into_string().unwrap();
            entries.push((format!("probe/{name}"), fs::read(file.path()).unwrap()));
        }
        let entries: Vec<_> = entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.clone()))
            .collect();
        let path = work.0.join("console.jar");
        fs::write(&path, jar(&entries)).unwrap();
        let report = launch(&inputs, "main", &[path]);
        assert_eq!(report["failed"], serde_json::json!([]), "{report}");
        assert_eq!(
            counted(&report),
            closes
                .into_iter()
                .map(|(name, count)| (name.to_owned(), count))
                .collect(),
            "{report}"
        );
        assert_ne!(report["verdict"], "ran-clean", "{report}");
    }
}

/// A temporary file's name is random and Decaf draws its own, so a number a mod computes from it is
/// no more known than a counted one. `Vec3` keeps the coordinates a mod gives it only while every
/// number is the mod's own.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_number_from_a_temporary_files_name_is_not_known() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("temp-names");
    let release = inputs.facts.with_file_name("shims.jar");
    let source = work.0.join("Names.java");
    // Each entrypoint method with the number it makes. `known` makes no file.
    let numbers = [
        ("known", "\"abc1end\".length()"),
        ("counted", "(int) Runtime.getRuntime().freeMemory()"),
        ("name", "make().getName().length()"),
        ("path", "make().getPath().hashCode()"),
        ("text", "make().toString().charAt(8)"),
        ("hash", "make().hashCode()"),
        ("compared", "make().compareTo(make())"),
        ("route", "make().toPath().getFileName().toString().length()"),
        ("uri", "make().toURI().toString().length()"),
        ("joined", "(\"file \" + make()).length()"),
    ];
    let mut text = String::from(
        "package probe; import java.io.File; import net.minecraft.world.phys.Vec3;\n\
         public class Names {\n\
         static File make() throws Exception { return File.createTempFile(\"abc\", \"end\"); }\n\
         static void use(int n) { if (new Vec3(n, 2, 3).x != n) throw new AssertionError(); }\n",
    );
    for (name, number) in numbers {
        text += &format!("public static void {name}() throws Exception {{ use({number}); }}\n");
    }
    fs::write(&source, text + "}").unwrap();
    let classes = work.0.join("classes");
    javac(
        &["-cp", release.to_str().unwrap()],
        std::slice::from_ref(&source),
        &classes,
    );
    let class = fs::read(classes.join("probe/Names.class")).unwrap();
    for (name, _) in numbers {
        let meta = serde_json::json!({
            "schemaVersion": 1, "id": "names", "version": "1",
            "entrypoints": {"main": [format!("probe.Names::{name}")]},
        });
        let path = work.0.join("names.jar");
        fs::write(
            &path,
            jar(&[
                ("fabric.mod.json", meta.to_string().into_bytes()),
                ("probe/Names.class", class.clone()),
            ]),
        )
        .unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
        command
            .env_remove("TMPDIR")
            // Spelled out: an inherited value can name another directory, which is not answered.
            .env("JAVA_TOOL_OPTIONS", "-Djava.io.tmpdir=/tmp")
            .args(["run", "--kind", "fabric", "--facts"])
            .arg(&inputs.facts)
            .arg("--cp")
            .arg(&inputs.cp)
            .arg(&path);
        let report = report_of(command);
        let counted = counted(&report);
        if name == "known" {
            assert_eq!(report["failed"], serde_json::json!([]), "{report}");
            assert_eq!(counted, BTreeMap::new(), "{report}");
            continue;
        }
        // The URI itself is a counted value, so its text already refuses.
        let used = if name == "uri" {
            "java/io/File#toURI()Ljava/net/URI;"
        } else {
            "net/minecraft/world/phys/Vec3#<init>(DDD)V"
        };
        let (owner, _) = used.split_once('#').unwrap();
        assert!(
            report["failed"].to_string().contains(owner),
            "{name}: {report}"
        );
        let made =
            "java/io/File#createTempFile(Ljava/lang/String;Ljava/lang/String;)Ljava/io/File;";
        let files = match name {
            "counted" => None,
            "compared" => Some(2),
            _ => Some(1),
        };
        assert_eq!(counted.get(made).copied(), files, "{name}: {report}");
        assert!(counted.contains_key(used), "{name}: {report}");
    }
}

/// realpack-r6: a resolve-only launch (`DECAF_RESOLVE_ONLY`) writes its report to
/// `--report-file`, as every other launch does, instead of to stdout past an empty file.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_resolve_only_launch_writes_the_report_file() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("resolve-only");
    let meta = serde_json::json!({
        "schemaVersion": 1, "id": "modmeta_resolve_only", "version": "1",
        "entrypoints": {"main": ["probe.Main"]},
    });
    let jar_path = work.0.join("resolve-only.jar");
    fs::write(
        &jar_path,
        jar(&[("fabric.mod.json", meta.to_string().into_bytes())]),
    )
    .unwrap();
    let report_path = work.0.join("report.json");
    let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .env("DECAF_RESOLVE_ONLY", "1")
        .args(["run", "--kind", "main", "--report-file"])
        .arg(&report_path)
        .arg("--facts")
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .arg(&jar_path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = fs::read_to_string(&report_path).unwrap();
    let report: Value =
        serde_json::from_str(text.trim()).unwrap_or_else(|e| panic!("{e}: {text:?}"));
    assert_eq!(report["status"], "resolved", "{report}");
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("\"status\""),
        "{out:?}"
    );
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn every_loader_exact_shim_matches_the_real_loader() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("shape");
    let loader = inputs.loader.to_str().unwrap();
    let classes = compile_oracle(&work.0, loader);
    let mut args = vec!["shape".to_owned()];
    args.extend(
        decaf_hotspot::LOADER_EXACT_SHIMS
            .iter()
            .map(|shim| shim.class.replace('/', ".")),
    );
    let pinned = fs::read_to_string(Path::new(CASES).join("shapes.txt")).unwrap();
    assert_eq!(
        oracle_output(&work.0, &classes, loader, &args),
        pinned,
        "the real loader"
    );
    // The production shim jar first on the class path: the classes a mod is handed.
    assert_eq!(
        oracle_output(&work.0, &classes, &inputs.cp, &args),
        pinned,
        "the production shims"
    );
}

/// Wherever `fabric_version_display_class` names a class, Fabric's parser (as
/// `V1ModMetadataParser` calls it) makes that class and prints the text unchanged, so a
/// container's `toString` is the text as written. Everything else is counted.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn the_version_classifier_agrees_with_fabrics_parser() {
    let Some(inputs) = inputs() else {
        return;
    };
    let texts = [
        "1.0.0",
        "0.20.1",
        "1",
        "10.0",
        "1.2.3+build.4",
        "1.0.0-rc.1+build.5",
        "1.0.0-beta-2",
        "1.0.0-01",
        "1.0.0-rc.01",
        "2.3.3+26.3.x",
        "999999999.0",
        "2026.01.05",
        "2026.1.5",
        "01",
        "1234567890.0",
        "abc",
        "Abc",
        "x",
        "X",
        "v1.0.0",
        "1.x",
        "1..0",
        "1.0.0-",
        "1.0.0+",
        "1.0.0-rc..1",
        "1.0.0-r_c",
        "1.0.0+a+b",
        // wave-1220 P2: texts `SemanticVersionImpl` surely refuses (`string_version_certain`),
        // the pack's among them (ctov 4.2.2a, Controlify's nested SDL jars).
        "4.2.2a",
        "release-3.4.14-7",
        "1.0 ",
        " 1",
        "1.0.",
        ".1",
        "-1",
        "+1",
        "1.2147483648",
        "1.0-a_b+x",
        "1.0-a..b",
        "1.\t0",
        "\u{e9}",
        "1.\u{0663}",
        "",
    ];
    let work = work("version");
    let loader = inputs.loader.to_str().unwrap();
    let classes = compile_oracle(&work.0, loader);
    let args: Vec<String> = std::iter::once("version")
        .chain(texts)
        .map(str::to_owned)
        .collect();
    let out = oracle_output(&work.0, &classes, loader, &args);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), texts.len(), "{out}");
    let mut exact = 0;
    for (text, line) in texts.iter().zip(&lines) {
        let Some(class) = horizon_native_java::fabric_version_display_class(text) else {
            continue;
        };
        let simple = class.rsplit('/').next().unwrap();
        assert_eq!(*line, format!("[{text}] {simple} {text}"), "{out}");
        exact += 1;
    }
    assert!(exact >= 10, "{out}");
    // The review's cases: Fabric re-spells leading zeros, and refuses an empty version.
    assert!(
        lines.contains(&"[2026.01.05] SemanticVersionImpl 2026.1.5"),
        "{out}"
    );
    assert!(lines.contains(&"[] throws"), "{out}");
}

/// Only immediate observations of a proven 26.3 PackFormat have scalar answers.
/// A mod implementation still runs its own code, and identity observations remain unknown.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn world_version_pack_components_are_immediate_only() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("pack-version");
    let source = work.0.join("Packs.java");
    fs::write(
        &source,
        r#"package probe;
import net.minecraft.DetectedVersion;
import net.minecraft.SharedConstants;
import net.minecraft.WorldVersion;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.metadata.pack.PackFormat;
import static net.minecraft.server.packs.PackType.*;

public final class Packs implements WorldVersion {
    private static int calls;
    private static boolean choose;
    public PackFormat packVersion(PackType type) {
        calls++;
        throw new IllegalArgumentException();
    }
    public String name() { throw new AssertionError("unexpected name query"); }
    public String id() { throw new AssertionError(); }
    public int protocolVersion() { throw new AssertionError(); }
    public boolean stable() { throw new AssertionError(); }
    public java.util.Date buildTime() { throw new AssertionError(); }
    public net.minecraft.world.level.storage.DataVersion dataVersion() { throw new AssertionError(); }
    private Packs(int v) { if (v != 121) throw new AssertionError(v); }
    private static int major(WorldVersion v, PackType p) { return v.packVersion(p).major(); }
    private static int minor(WorldVersion v, PackType p) { return v.packVersion(p).minor(); }
    public static void direct() {
        // Live uninitialized object below the two operands at the rewritten call.
        var own = new Packs(SharedConstants.getCurrentVersion().packVersion(SERVER_DATA).major());
        for (var version : new WorldVersion[] {
                SharedConstants.getCurrentVersion(), DetectedVersion.tryDetectVersion() }) {
            if (major(version, CLIENT_RESOURCES) != 97 || minor(version, CLIENT_RESOURCES) != 1
                    || major(version, SERVER_DATA) != 121 || minor(version, SERVER_DATA) != 0)
                throw new AssertionError("incorrect pack version");
        }
        try {
            major(own, CLIENT_RESOURCES);
            throw new AssertionError("skipped override");
        } catch (IllegalArgumentException expected) {
            if (calls != 1) throw new AssertionError("override invocation count");
        }
        try {
            minor(null, SERVER_DATA);
            throw new AssertionError("null receiver");
        } catch (NullPointerException expected) {}
    }
    public static void single() {
        major(SharedConstants.getCurrentVersion(), SERVER_DATA);
    }
    public static void twice() {
        WorldVersion version = SharedConstants.getCurrentVersion();
        major(version, SERVER_DATA);
        minor(version, SERVER_DATA);
    }
    public static void stored() {
        PackFormat format = SharedConstants.getCurrentVersion().packVersion(SERVER_DATA);
        format.major();
    }
    public static void joined() {
        WorldVersion version = SharedConstants.getCurrentVersion();
        (choose ? version.packVersion(SERVER_DATA) : version.packVersion(CLIENT_RESOURCES)).minor();
    }
    public static void identity() {
        WorldVersion v = SharedConstants.getCurrentVersion();
        choose = v.packVersion(SERVER_DATA) == v.packVersion(SERVER_DATA);
    }
    public static void nullType() { major(SharedConstants.getCurrentVersion(), null); }
}
"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(&["-cp", &inputs.cp], &[source], &classes);
    let cases = [
        ("stored", 1),
        ("joined", 1),
        ("identity", 2),
        ("nullType", 1),
    ];
    let mut entrypoints = serde_json::json!({
        "direct": ["probe.Packs::direct"],
        "twice": ["probe.Packs::twice"],
        "single": ["probe.Packs::single"],
    });
    for (name, _) in cases {
        entrypoints[name] = serde_json::json!([format!("probe.Packs::{name}")]);
    }
    let meta = serde_json::json!({
        "schemaVersion": 1, "id": "pack_version_probe", "version": "1", "entrypoints": entrypoints,
    });
    let path = work.0.join("probe.jar");
    fs::write(
        &path,
        jar(&[
            ("fabric.mod.json", meta.to_string().into_bytes()),
            (
                "probe/Packs.class",
                fs::read(classes.join("probe/Packs.class")).unwrap(),
            ),
        ]),
    )
    .unwrap();
    let jars = [path];
    let direct = launch(&inputs, "direct", &jars);
    assert_eq!(direct["verdict"], "ran-clean", "{direct}");
    assert_eq!(counted(&direct), BTreeMap::new(), "{direct}");
    let twice = launch(&inputs, "twice", &jars);
    let single = launch(&inputs, "single", &jars);
    assert_eq!(twice["verdict"], "ran-clean", "{twice}");
    assert_eq!(single["verdict"], "ran-clean", "{single}");
    assert_eq!(
        twice["host_calls"],
        single["host_calls"].as_u64().unwrap() + 2,
        "{twice}"
    );
    let member = "net/minecraft/WorldVersion#packVersion(Lnet/minecraft/server/packs/PackType;)Lnet/minecraft/server/packs/metadata/pack/PackFormat;";
    // Same surface header and method rows, different source hash. A partial match
    // must never enable scalar answers for a surface the host did not verify.
    let facts = work.0.join("changed.txt");
    let mut source = fs::read(&inputs.facts).unwrap();
    source.extend_from_slice(b"\n# changed\n");
    fs::write(&facts, source).unwrap();
    let changed = Inputs {
        facts,
        loader: inputs.loader.clone(),
        cp: inputs.cp.clone(),
    };
    for (name, count) in cases.into_iter().chain([("single", 1)]) {
        let source = if name == "single" { &changed } else { &inputs };
        let report = launch(source, name, &jars);
        assert_eq!(report["verdict"], "refused", "{name}: {report}");
        assert_eq!(
            counted(&report),
            BTreeMap::from([(member.to_owned(), count)]),
            "{name}: {report}"
        );
        assert!(
            report["failed"].to_string().contains(&format!(
                "unknown value from counted host call {member} was used"
            )),
            "{name}: {report}"
        );
    }
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn builtins_raw_game_version_invoke_entrypoints_and_field_entrypoint() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("calls-r1-loader");
    let cp = format!("{}:{}", inputs.loader.display(), inputs.cp);
    let src = work.0.join("src/probe");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("FieldEntry.java"),
        r#"package probe;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Supplier;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.SemanticVersion;
import net.fabricmc.loader.api.metadata.ModEnvironment;
public class FieldEntry implements ModInitializer {
    public static final FieldEntry INSTANCE = new FieldEntry();
    public static final Supplier<String> SUPPLIER = () -> "field-supplier";
    public static final List<String> LOG = new ArrayList<>();
    public static Object kept;

    @Override
    public void onInitialize() {
        LOG.add("field-init");
        var fl = FabricLoader.getInstance();
        // 1. BuiltinMetadataWrapper exact fields for minecraft & java.
        var mcC = fl.getModContainer("minecraft").get();
        var mc = mcC.getMetadata();
        if (!mcC.toString().equals("minecraft 26.3"))
            throw new AssertionError("mc container toString: " + mcC);
        if (!(mc.getVersion() instanceof SemanticVersion sv)
                || !sv.getFriendlyString().equals("26.3")
                || !mc.getVersion().getClass().getName()
                        .equals("net.fabricmc.loader.impl.util.version.SemanticVersionImpl"))
            throw new AssertionError("mc version: " + mc.getVersion());
        if (mc.getType() != "builtin" || mc.getName() != "Minecraft" || mc.getDescription() != ""
                || mc.getEnvironment() != ModEnvironment.UNIVERSAL)
            throw new AssertionError("mc meta fields");
        var jvC = fl.getModContainer("java").get();
        var jv = jvC.getMetadata();
        if (!jvC.toString().equals("java 25") || !jv.getVersion().getFriendlyString().equals("25")
                || jv.getType() != "builtin" || jv.getDescription() != ""
                || jv.getEnvironment() != ModEnvironment.UNIVERSAL)
            throw new AssertionError("java meta fields: " + jvC);
        Object[] fields = { mc.getAuthors(), mc.getLicense(), jv.getAuthors(), jv.getLicense() };
        var distinct = new java.util.IdentityHashMap<Object, Boolean>();
        for (Object field : fields) {
            if (!((java.util.Collection<?>) field).isEmpty()
                    || field.getClass() != java.util.Collections.unmodifiableCollection(new java.util.ArrayList<>()).getClass()
                    || distinct.put(field, true) != null)
                throw new AssertionError("built-in metadata collections");
        }
        if (mc.getAuthors() != fields[0] || mc.getLicense() != fields[1]
                || jv.getAuthors() != fields[2] || jv.getLicense() != fields[3])
            throw new AssertionError("built-in collection identity");

        // 2. FabricLoader#getRawGameVersion (API + legacy).
        @SuppressWarnings("deprecation")
        net.fabricmc.loader.FabricLoader legacy = net.fabricmc.loader.FabricLoader.INSTANCE;
        if (!"26.3".equals(fl.getRawGameVersion()) || !"26.3".equals(legacy.getRawGameVersion()))
            throw new AssertionError("raw game version: " + fl.getRawGameVersion());

        // The game-side answers must agree with the builtin verified by the resolver.
        var current = net.minecraft.SharedConstants.getCurrentVersion();
        var detected = net.minecraft.DetectedVersion.tryDetectVersion();
        if (!current.stable() || !fl.getRawGameVersion().equals(current.name())
                || !current.name().equals(detected.name()))
            throw new AssertionError("world version disagrees with Fabric Loader");

        // 3. Static-field entrypoint instance identity through getEntrypoints / invokeEntrypoints.
        var mains = fl.getEntrypoints("main", ModInitializer.class);
        if (mains.size() != 1 || mains.get(0) != INSTANCE)
            throw new AssertionError("main field entrypoint: " + mains);
        fl.invokeEntrypoints("absent_stage", Runnable.class, r -> { throw new AssertionError("absent"); });
        fl.invokeEntrypoints(null, Runnable.class, r -> { throw new AssertionError("null"); });
        List<String> got = new ArrayList<>();
        fl.invokeEntrypoints("custom_field", Supplier.class, s -> got.add((String) s.get()));
        legacy.invokeEntrypoints("custom_field", Supplier.class, s -> got.add("legacy:" + s.get()));
        if (!got.equals(List.of("field-supplier", "legacy:field-supplier")))
            throw new AssertionError("invokeEntrypoints: " + got);

        // 4. invokeEntrypoints gathers non-refusal exceptions matching 0.20.1 format.
        try {
            fl.invokeEntrypoints("failing_stage", Runnable.class, Runnable::run);
            throw new AssertionError("failing_stage did not throw");
        } catch (RuntimeException e) {
            String msg = e.getMessage();
            if (msg == null || !msg.equals(
                    "Could not execute entrypoint stage 'failing_stage' due to errors, provided by 'calls_probe' at 'probe.BoomA'!"))
                throw new AssertionError("unexpected message: " + msg);
            if (!(e.getCause() instanceof IllegalStateException) || e.getSuppressed().length != 1)
                throw new AssertionError("cause/suppressed: " + e.getCause() + " / " + e.getSuppressed().length);
        }
    }

    public static void javaName() {
        var fl = FabricLoader.getInstance();
        var meta = fl.getModContainer("java").get().getMetadata();
        String name = meta.getName();
        // The one object the loader stored, which is the property's own.
        if (name == null || name.isEmpty() || name != System.getProperty("java.vm.name")
                || name != meta.getName())
            throw new AssertionError("java name: " + name);
        // It goes back to the host as ordinary text.
        if (fl.isModLoaded(name)) throw new AssertionError("java name as an id");
        // FancyMenu's loop: every container's name.
        int seen = 0;
        for (var mod : fl.getAllMods()) {
            String each = mod.getMetadata().getName();
            if (each == null) throw new AssertionError(mod.toString());
            if (mod.getMetadata().getId().equals("java")) {
                seen++;
                if (each != name) throw new AssertionError("java name in the loop: " + each);
            }
        }
        if (seen != 1) throw new AssertionError("java containers: " + seen);
    }

    /** The loader read the property before any mod ran, so a mod's write comes too late. */
    private static String beforeWrite;
    public static void tryWrite() {
        beforeWrite = System.getProperty("java.vm.name");
        System.setProperty("java.vm.name", "Changed VM");
    }

    public static void javaNameAfterWrite() {
        var meta = FabricLoader.getInstance().getModContainer("java").get().getMetadata();
        if (beforeWrite == null || meta.getName() != beforeWrite)
            throw new AssertionError("java name after a write");
    }
}
"#,
    )
    .unwrap();
    fs::write(
        src.join("BoomA.java"),
        "package probe;\npublic class BoomA implements Runnable { public void run() { throw new IllegalStateException(\"boom-a\"); } }\n",
    )
    .unwrap();
    fs::write(
        src.join("BoomB.java"),
        "package probe;\npublic class BoomB implements Runnable { public void run() { throw new IllegalArgumentException(\"boom-b\"); } }\n",
    )
    .unwrap();
    fs::write(
        src.join("BadField.java"),
        "package probe;\nimport net.fabricmc.api.ModInitializer;\npublic class BadField {\n    public ModInitializer nonStatic = () -> {};\n    public static final ModInitializer ambig = () -> {};\n    public static void ambig() {}\n}\n",
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(
        &["-cp", &cp],
        &[
            src.join("FieldEntry.java"),
            src.join("BoomA.java"),
            src.join("BoomB.java"),
            src.join("BadField.java"),
        ],
        &classes,
    );
    let mods = work.0.join("mods");
    fs::create_dir_all(&mods).unwrap();
    let make_jar = |name: &str, json: &str| {
        let p = mods.join(name);
        fs::write(
            &p,
            jar(&[
                ("fabric.mod.json", json.as_bytes().to_vec()),
                (
                    "probe/FieldEntry.class",
                    fs::read(classes.join("probe/FieldEntry.class")).unwrap(),
                ),
                (
                    "probe/BoomA.class",
                    fs::read(classes.join("probe/BoomA.class")).unwrap(),
                ),
                (
                    "probe/BoomB.class",
                    fs::read(classes.join("probe/BoomB.class")).unwrap(),
                ),
                (
                    "probe/BadField.class",
                    fs::read(classes.join("probe/BadField.class")).unwrap(),
                ),
            ]),
        )
        .unwrap();
        p
    };
    let ok_jar = make_jar(
        "ok.jar",
        r#"{"schemaVersion":1,"id":"calls_probe","version":"1.0.0","entrypoints":{"main":["probe.FieldEntry::INSTANCE"],"server":["probe.FieldEntry::javaName"],"custom_field":["probe.FieldEntry::SUPPLIER"],"failing_stage":["probe.BoomA","probe.BoomB"]}}"#,
    );
    let report = launch(&inputs, "main", std::slice::from_ref(&ok_jar));
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");

    // `java`'s getName is this JVM's own `java.vm.name`, an intrinsic key (sandbox.md, (a)).
    let server_report = launch(&inputs, "server", std::slice::from_ref(&ok_jar));
    assert_eq!(server_report["verdict"], "ran-clean", "{server_report}");
    assert_eq!(counted(&server_report), BTreeMap::new(), "{server_report}");

    // A mod's write to the key is counted and does not reach the name.
    let late_jar = make_jar(
        "late.jar",
        r#"{"schemaVersion":1,"id":"calls_probe","version":"1.0.0","entrypoints":{"server":["probe.FieldEntry::tryWrite","probe.FieldEntry::javaNameAfterWrite"]}}"#,
    );
    let late = launch(&inputs, "server", std::slice::from_ref(&late_jar));
    // A refusal fails its entrypoint even if caught. A separate entrypoint
    // must still see the same name, and the first failure must stay visible.
    let results = late["entrypoint_results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "{late}");
    assert_eq!(results[0]["returned"], false, "{late}");
    assert_eq!(results[1]["returned"], true, "{late}");
    assert_eq!(late["failed"].as_array().unwrap().len(), 1, "{late}");
    assert!(
        late["failed"][0]
            .as_str()
            .unwrap()
            .contains("java/lang/System#setProperty"),
        "{late}"
    );
    assert_eq!(
        counted(&late),
        BTreeMap::from([(
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"
                .to_owned(),
            1
        )]),
        "{late}"
    );

    // Invalid static-field entrypoints fail with Fabric 0.20.1's DefaultLanguageAdapter messages.
    for (file, ep, expect) in [
        (
            "nonstatic.jar",
            "probe.BadField::nonStatic",
            "must be static!",
        ),
        (
            "ambig.jar",
            "probe.BadField::ambig",
            "refers to both field and method!",
        ),
    ] {
        let bad = make_jar(
            file,
            &format!(
                r#"{{"schemaVersion":1,"id":"calls_bad","version":"1.0.0","entrypoints":{{"main":["{ep}"]}}}}"#
            ),
        );
        let rep = launch(&inputs, "main", std::slice::from_ref(&bad));
        assert_eq!(rep["verdict"], "refused", "{rep}");
        assert!(
            rep["failed"].to_string().contains(expect),
            "expected {expect:?} in {rep}"
        );
    }
}

/// B3 oracle test: compares `FabricLoader#invokeEntrypoints` exception gathering in Decaf
/// directly against real Fabric Loader 0.20.1 `ExceptionUtil.gatherExceptions` running in a
/// separate JVM against `fabric-loader-0.20.1.jar` under `unshare -rn`. Covers recursive
/// unwrapping (`CompletionException`, `ExecutionException`, `UncheckedIOException`, null-cause
/// wrapper) and duplicate suppression (both identity-same and `equals`-equal throwables).
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn invoke_entrypoints_exception_gathering_matches_real_loader_0_20_1() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("b3-gather-oracle");
    let loader = inputs.loader.to_str().unwrap();

    // 1. Run real Fabric Loader 0.20.1 `ExceptionUtil.gatherExceptions` directly on the loader jar.
    let oracle_src = work.0.join("oracle_src");
    fs::create_dir_all(&oracle_src).unwrap();
    fs::write(
        oracle_src.join("GatherOracle.java"),
        r#"import java.io.IOException;
import java.io.UncheckedIOException;
import java.util.concurrent.CompletionException;
import java.util.concurrent.ExecutionException;
import net.fabricmc.loader.impl.util.ExceptionUtil;

public final class GatherOracle {
    static final class EqError extends RuntimeException {
        final String tag;
        EqError(String tag) { super(tag); this.tag = tag; }
        @Override public boolean equals(Object o) { return o instanceof EqError e && tag.equals(e.tag); }
        @Override public int hashCode() { return tag.hashCode(); }
    }

    static String render(RuntimeException gathered) {
        StringBuilder sb = new StringBuilder();
        sb.append(gathered.getMessage()).append("|cause=")
                .append(gathered.getCause() == null ? "null" : gathered.getCause().getClass().getName() + ":" + gathered.getCause().getMessage());
        sb.append("|suppressed=[");
        Throwable[] sup = gathered.getSuppressed();
        for (int i = 0; i < sup.length; i++) {
            if (i > 0) sb.append(",");
            sb.append(sup[i].getClass().getName()).append(":").append(sup[i].getMessage());
        }
        sb.append("]");
        return sb.toString();
    }

    static String runScenario(String stage, String modId, String firstDef, Throwable... errors) {
        RuntimeException gathered = null;
        for (Throwable t : errors) {
            gathered = ExceptionUtil.gatherExceptions(t, gathered, cause -> new RuntimeException(
                    String.format("Could not execute entrypoint stage '%s' due to errors, provided by '%s' at '%s'!",
                            stage, modId, firstDef),
                    cause));
        }
        return render(gathered);
    }

    public static void main(String[] args) {
        Throwable shared = new IllegalArgumentException("same-instance");
        // Case 1: CompletionException -> nested ExecutionException -> UncheckedIOException -> IOException,
        // plus duplicate shared instance, plus equals-equal distinct instance, plus null-cause wrapper.
        System.out.println("case1=" + runScenario(
                "gather_unwrap", "gather_mod", "probe.GatherMod$E1",
                new CompletionException(new IllegalStateException("root-cause")),
                new UncheckedIOException(new IOException("io-1")),
                new CompletionException(new ExecutionException("exec", new UncheckedIOException(new IOException("deep-io")))),
                shared,
                shared,
                new EqError("dup-tag"),
                new EqError("dup-tag"),
                new CompletionException("no-cause", null)));
        // Case 2: WrappedException directly on real loader verifies unwrap parity for WrappedException too.
        Throwable wrapped = ExceptionUtil.wrap(new IOException("wrapped-io"));
        System.out.println("case2=" + runScenario("gather_wrap", "gather_mod", "probe.GatherMod$W1", wrapped));
    }
}
"#,
    )
    .unwrap();
    let oracle_classes = work.0.join("oracle_classes");
    javac(
        &["-cp", loader],
        &[oracle_src.join("GatherOracle.java")],
        &oracle_classes,
    );
    let oracle_cp = format!("{}:{loader}", oracle_classes.display());
    let oracle_out = Command::new("java")
        .env("LC_ALL", "C.UTF-8")
        .args([
            "-Dfile.encoding=UTF-8",
            "-Dsun.stdout.encoding=UTF-8",
            "-cp",
            &oracle_cp,
            "GatherOracle",
        ])
        .output()
        .expect("GatherOracle");
    assert!(
        oracle_out.status.success(),
        "GatherOracle failed: {}",
        String::from_utf8_lossy(&oracle_out.stderr)
    );
    let oracle_lines: BTreeMap<String, String> = String::from_utf8_lossy(&oracle_out.stdout)
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let expected_case1 = oracle_lines["case1"].clone();
    assert!(
        expected_case1.contains("cause=java.lang.IllegalStateException:root-cause"),
        "real 0.20.1 should unwrap CompletionException: {expected_case1}"
    );
    assert!(
        oracle_lines["case2"].contains("cause=java.io.IOException:wrapped-io"),
        "real 0.20.1 should unwrap WrappedException: {}",
        oracle_lines["case2"]
    );

    // 2. Run the exact same case1 sequence inside Decaf via FabricLoader#invokeEntrypoints and
    // compare rendered output verbatim against real Fabric Loader 0.20.1's `expected_case1`.
    let mod_src = work.0.join("mod_src/probe");
    fs::create_dir_all(&mod_src).unwrap();
    let expected_java = expected_case1.replace('\\', "\\\\").replace('"', "\\\"");
    fs::write(
        mod_src.join("GatherMod.java"),
        format!(
            r#"package probe;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.util.concurrent.CompletionException;
import java.util.concurrent.ExecutionException;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;

public class GatherMod implements ModInitializer {{
    static final class EqError extends RuntimeException {{
        final String tag;
        EqError(String tag) {{ super(tag); this.tag = tag; }}
        @Override public boolean equals(Object o) {{ return o instanceof EqError e && tag.equals(e.tag); }}
        @Override public int hashCode() {{ return tag.hashCode(); }}
    }}

    static final Throwable SHARED = new IllegalArgumentException("same-instance");

    public static class E1 implements Runnable {{
        public void run() {{ throw new CompletionException(new IllegalStateException("root-cause")); }}
    }}
    public static class E2 implements Runnable {{
        public void run() {{ throw new UncheckedIOException(new IOException("io-1")); }}
    }}
    public static class E3 implements Runnable {{
        public void run() {{ throw new CompletionException(new ExecutionException("exec", new UncheckedIOException(new IOException("deep-io")))); }}
    }}
    public static class E4 implements Runnable {{
        public void run() {{ if (SHARED instanceof RuntimeException r) throw r; }}
    }}
    public static class E5 implements Runnable {{
        public void run() {{ if (SHARED instanceof RuntimeException r) throw r; }}
    }}
    public static class E6 implements Runnable {{
        public void run() {{ throw new EqError("dup-tag"); }}
    }}
    public static class E7 implements Runnable {{
        public void run() {{ throw new EqError("dup-tag"); }}
    }}
    public static class E8 implements Runnable {{
        public void run() {{ throw new CompletionException("no-cause", null); }}
    }}

    static String render(RuntimeException gathered) {{
        StringBuilder sb = new StringBuilder();
        sb.append(gathered.getMessage()).append("|cause=")
                .append(gathered.getCause() == null ? "null" : gathered.getCause().getClass().getName() + ":" + gathered.getCause().getMessage());
        sb.append("|suppressed=[");
        Throwable[] sup = gathered.getSuppressed();
        for (int i = 0; i < sup.length; i++) {{
            if (i > 0) sb.append(",");
            sb.append(sup[i].getClass().getName()).append(":").append(sup[i].getMessage());
        }}
        sb.append("]");
        return sb.toString();
    }}

    @Override
    public void onInitialize() {{
        try {{
            FabricLoader.getInstance().invokeEntrypoints("gather_unwrap", Runnable.class, Runnable::run);
            throw new AssertionError("gather_unwrap did not throw");
        }} catch (RuntimeException e) {{
            String actual = render(e);
            String expected = "{expected_java}".replace("GatherOracle$EqError", "probe.GatherMod$EqError");
            if (!actual.equals(expected)) {{
                throw new AssertionError("mismatch vs real 0.20.1:\n  actual:   " + actual + "\n  expected: " + expected);
            }}
        }}
    }}
}}
"#
        ),
    )
    .unwrap();
    let mod_classes = work.0.join("mod_classes");
    javac(
        &["-cp", loader],
        &[mod_src.join("GatherMod.java")],
        &mod_classes,
    );
    let mut entries = vec![(
        "fabric.mod.json",
        r#"{"schemaVersion":1,"id":"gather_mod","version":"1.0.0","entrypoints":{"main":["probe.GatherMod"],"gather_unwrap":["probe.GatherMod$E1","probe.GatherMod$E2","probe.GatherMod$E3","probe.GatherMod$E4","probe.GatherMod$E5","probe.GatherMod$E6","probe.GatherMod$E7","probe.GatherMod$E8"]}}"#.as_bytes().to_vec(),
    )];
    for cls in [
        "probe/GatherMod.class",
        "probe/GatherMod$EqError.class",
        "probe/GatherMod$E1.class",
        "probe/GatherMod$E2.class",
        "probe/GatherMod$E3.class",
        "probe/GatherMod$E4.class",
        "probe/GatherMod$E5.class",
        "probe/GatherMod$E6.class",
        "probe/GatherMod$E7.class",
        "probe/GatherMod$E8.class",
    ] {
        entries.push((cls, fs::read(mod_classes.join(cls)).unwrap()));
    }
    let mod_jar = work.0.join("gather-mod.jar");
    fs::write(&mod_jar, jar(&entries)).unwrap();
    let rep = launch(&inputs, "main", std::slice::from_ref(&mod_jar));
    assert_eq!(rep["verdict"], "ran-clean", "{rep}");
    assert_eq!(counted(&rep), BTreeMap::new(), "{rep}");
}

/// hotspot-calls-r3: `FabricLoader` mod-set, side, dev-flag, and directory queries answer from
/// real Fabric Loader 0.20.1's selection on BOTH `net.fabricmc.loader.api.FabricLoader` and
/// legacy `net.fabricmc.loader.FabricLoader.INSTANCE`, including `getModContainer(null)` returning
/// `Optional.empty()` (never `null`), side-disabled mods absent on server and present on client,
/// and `getGameDirectory`/`getConfigDirectory`/`getModsDirectory` returning lexical `File`s.
/// Stage-only and client launches still count `getLaunchArguments(boolean)`. The full
/// standalone server command verifies both views of its resolver's arguments.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn fabric_loader_mod_set_and_side_resolution_on_api_and_legacy_owners() {
    let Some(inputs) = inputs() else { return };
    let work = work("loader-modset-side");
    let loader = inputs.loader.to_str().unwrap();
    let src = work.0.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("LoaderProbe.java"),
        r#"package probe;
import java.io.File;
import java.util.Collection;
import java.util.Optional;
import net.fabricmc.api.EnvType;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.ModContainer;

@SuppressWarnings("deprecation")
public final class LoaderProbe implements ModInitializer {
    private static void check(boolean ok, String msg) {
        if (!ok) throw new AssertionError(msg);
    }

    private static void verifyModStream(Collection<ModContainer> all, ModContainer self, String tag) {
        var expected = new java.util.ArrayList<ModContainer>();
        for (ModContainer c : all) expected.add(c);
        check(all.getClass() == java.util.Collections.unmodifiableList(expected).getClass(),
                tag + " unmodifiable random-access list");
        check(all != FabricLoader.getInstance().getAllMods(), tag + " fresh list view");
        try {
            all.clear();
            throw new AssertionError(tag + " mutated the loader list");
        } catch (UnsupportedOperationException expectedFailure) {}

        var parallel = all.parallelStream().map(java.util.function.Function.identity());
        check(parallel.isParallel(), tag + " parallel flag");
        check(parallel.sequential().findFirst().orElseThrow() == expected.get(0),
                tag + " sequential terminal");
        int[] seen = { 0 };
        var mapped = all.stream().map(c -> {
            check(c == expected.get(seen[0]++), tag + " order and identity");
            return c;
        });
        check(seen[0] == 0, tag + " eager map");
        var byId = mapped.collect(java.util.stream.Collectors.toMap(
                c -> c.getMetadata().getId(), java.util.function.Function.identity(),
                (a, b) -> { throw new AssertionError(tag + " duplicate id"); }));
        check(seen[0] == expected.size() && byId.get("loader_probe") == self, tag + " collect");
        check(!byId.containsKey("probe_alias"), tag + " duplicate alias container");
        try {
            mapped.findFirst();
            throw new AssertionError(tag + " stream reused");
        } catch (IllegalStateException expectedFailure) {}

        seen[0] = 0;
        var first = all.stream().map(c -> { seen[0]++; return c; }).findFirst().orElseThrow();
        check(first == expected.get(0) && seen[0] == 1, tag + " short circuit");
        var failure = new IllegalArgumentException(tag);
        var broken = all.stream().map(c -> { throw failure; });
        try {
            broken.findFirst();
            throw new AssertionError(tag + " mapper exception swallowed");
        } catch (IllegalArgumentException actual) {
            check(actual == failure, tag + " mapper exception identity");
        }
    }

    private static void verifyBoth(EnvType expectedSide, boolean expectClientMod) {
        FabricLoader api = FabricLoader.getInstance();
        net.fabricmc.loader.FabricLoader legacy = net.fabricmc.loader.FabricLoader.INSTANCE;
        check(api == legacy, "api == legacy INSTANCE");
        check(!net.fabricmc.loader.impl.FabricLoaderImpl.INSTANCE.isDevelopmentEnvironment(),
                "direct development query");
        check(net.fabricmc.loader.impl.FabricLoaderImpl.INSTANCE.getEnvironmentType() == expectedSide,
                "direct side query");

        for (int pass = 0; pass < 2; pass++) {
            String tag = pass == 0 ? "api" : "legacy";
            boolean loadedSelf = pass == 0 ? api.isModLoaded("loader_probe") : legacy.isModLoaded("loader_probe");
            boolean loadedAlias = pass == 0 ? api.isModLoaded("probe_alias") : legacy.isModLoaded("probe_alias");
            boolean loadedMc = pass == 0 ? api.isModLoaded("minecraft") : legacy.isModLoaded("minecraft");
            boolean loadedJava = pass == 0 ? api.isModLoaded("java") : legacy.isModLoaded("java");
            boolean loadedLoader = pass == 0 ? api.isModLoaded("fabricloader") : legacy.isModLoaded("fabricloader");
            boolean loadedClient = pass == 0 ? api.isModLoaded("client_only_mod") : legacy.isModLoaded("client_only_mod");
            boolean loadedMissing = pass == 0 ? api.isModLoaded("no_such_mod") : legacy.isModLoaded("no_such_mod");
            boolean loadedNull = pass == 0 ? api.isModLoaded(null) : legacy.isModLoaded(null);
            check(loadedSelf, tag + " self");
            check(loadedAlias, tag + " alias");
            check(loadedMc, tag + " minecraft");
            check(loadedJava, tag + " java");
            check(loadedLoader, tag + " fabricloader");
            check(loadedClient == expectClientMod, tag + " client_only_mod=" + loadedClient);
            check(!loadedMissing, tag + " missing");
            check(!loadedNull, tag + " null");

            Optional<ModContainer> cSelf = pass == 0 ? api.getModContainer("loader_probe") : legacy.getModContainer("loader_probe");
            Optional<ModContainer> cAlias = pass == 0 ? api.getModContainer("probe_alias") : legacy.getModContainer("probe_alias");
            Optional<ModContainer> cClient = pass == 0 ? api.getModContainer("client_only_mod") : legacy.getModContainer("client_only_mod");
            Optional<ModContainer> cMissing = pass == 0 ? api.getModContainer("no_such_mod") : legacy.getModContainer("no_such_mod");
            Optional<ModContainer> cNull = pass == 0 ? api.getModContainer(null) : legacy.getModContainer(null);
            check(cSelf.isPresent() && "loader_probe".equals(cSelf.get().getMetadata().getId()), tag + " cSelf");
            check(cAlias.isPresent() && "loader_probe".equals(cAlias.get().getMetadata().getId()), tag + " cAlias");
            check(cClient.isPresent() == expectClientMod, tag + " cClient");
            check(cMissing != null && cMissing.isEmpty(), tag + " cMissing");
            check(cNull != null && cNull.isEmpty(), tag + " cNull must be Optional.empty(), not null");

            EnvType env = pass == 0 ? api.getEnvironmentType() : legacy.getEnvironmentType();
            check(env == expectedSide, tag + " env=" + env);
            boolean dev = pass == 0 ? api.isDevelopmentEnvironment() : legacy.isDevelopmentEnvironment();
            check(!dev, tag + " dev");

            Collection<ModContainer> all = pass == 0 ? api.getAllMods() : legacy.getAllMods();
            verifyModStream(all, cSelf.orElseThrow(), tag);
            boolean sawSelf = false, sawClient = false;
            for (ModContainer m : all) {
                String id = m.getMetadata().getId();
                if ("loader_probe".equals(id)) sawSelf = true;
                if ("client_only_mod".equals(id)) sawClient = true;
            }
            check(sawSelf, tag + " allMods self");
            check(sawClient == expectClientMod, tag + " allMods client=" + sawClient);

            java.nio.file.Path gamePath1 = pass == 0 ? api.getGameDir() : legacy.getGameDir();
            java.nio.file.Path gamePath2 = pass == 0 ? api.getGameDir() : legacy.getGameDir();
            check(gamePath1 == gamePath2, tag + " gameDirSame");
            check(api.getGameDir() == legacy.getGameDir(), tag + " gameDirCrossOwner");
            java.nio.file.Path cfgPath1 = pass == 0 ? api.getConfigDir() : legacy.getConfigDir();
            java.nio.file.Path cfgPath2 = pass == 0 ? api.getConfigDir() : legacy.getConfigDir();
            check(cfgPath1 == cfgPath2, tag + " configDirSame");
            check(api.getConfigDir() == legacy.getConfigDir(), tag + " configDirCrossOwner");
            check("/horizon/game".equals(gamePath1.toString()), tag + " gameDir=" + gamePath1);
            check("/horizon/game/config".equals(cfgPath1.toString()), tag + " cfgDir=" + cfgPath1);

            File gameFile1 = pass == 0 ? api.getGameDirectory() : legacy.getGameDirectory();
            File gameFile2 = pass == 0 ? api.getGameDirectory() : legacy.getGameDirectory();
            check(gameFile1 != gameFile2, tag + " gameFileFresh");
            check(gameFile1.toPath().equals(gamePath1), tag + " gameFilePath");
            File cfgFile1 = pass == 0 ? api.getConfigDirectory() : legacy.getConfigDirectory();
            File cfgFile2 = pass == 0 ? api.getConfigDirectory() : legacy.getConfigDirectory();
            check(cfgFile1 != cfgFile2, tag + " configFileFresh");
            check("/horizon/game".equals(gameFile1.getPath()), tag + " gameFile=" + gameFile1);
            check("/horizon/game/config".equals(cfgFile1.getPath()), tag + " cfgFile=" + cfgFile1);
            // Reverse order: File first then cached Path still preserves Path identity.
            check((pass == 0 ? api.getGameDir() : legacy.getGameDir()) == gamePath1, tag + " fileThenGameDir");
        }

        File modsFile1 = legacy.getModsDirectory();
        File modsFile2 = legacy.getModsDirectory();
        check(modsFile1 != modsFile2, "modsFileFresh");
        check("/horizon/game/mods".equals(modsFile1.getPath()), "modsFile=" + modsFile1);
    }

    @Override
    public void onInitialize() {
        EnvType env = FabricLoader.getInstance().getEnvironmentType();
        verifyBoth(env, env == EnvType.CLIENT);
    }

    private static void queries(int n) {
        FabricLoader api = FabricLoader.getInstance();
        for (int i = 0; i < n; i++) check(api.getLaunchArguments(i % 2 == 0).length == 0, "arguments");
    }

    public static void zeroQueries() { queries(0); }
    public static void oneQuery() { queries(1); }
    public static void threeQueries() { queries(3); }

    public static void checkLaunchArguments() {
        FabricLoader api = FabricLoader.getInstance();
        net.fabricmc.loader.FabricLoader legacy = net.fabricmc.loader.FabricLoader.INSTANCE;
        String[][] all = {api.getLaunchArguments(false), api.getLaunchArguments(true),
                legacy.getLaunchArguments(false), legacy.getLaunchArguments(true)};
        for (int i = 0; i < all.length; i++) {
            check(all[i].length == 0, "not the provider's array");
            for (int j = 0; j < i; j++) check(all[i] != all[j], "shared argument array");
        }
        FabricLoader own = (FabricLoader) java.lang.reflect.Proxy.newProxyInstance(
                LoaderProbe.class.getClassLoader(), new Class<?>[]{FabricLoader.class},
                (proxy, method, args) -> new String[]{(Boolean)args[0] ? "sanitized" : "raw"});
        check(own.getLaunchArguments(false)[0].equals("raw"), "override false");
        check(own.getLaunchArguments(true)[0].equals("sanitized"), "override true");
        try {
            ((FabricLoader)null).getLaunchArguments(true);
            throw new AssertionError("null receiver");
        } catch (NullPointerException expected) {}
    }

    public static void implementationArguments() {
        var impl = net.fabricmc.loader.impl.FabricLoaderImpl.INSTANCE;
        FabricLoader api = impl;
        check(impl.getLaunchArguments(false).length == 0 && api.getLaunchArguments(true).length == 0
                && impl.getLaunchArguments(true) != impl.getLaunchArguments(true), "implementation arguments");
    }

    public static void checkMappedLaunchArgsCounted() {
        var loader = FabricLoader.getInstance();
        loader.getAllMods().stream().map(c -> loader.getLaunchArguments(true).length).findFirst();
    }

    public static void checkParallelTerminalCounted() {
        var all = FabricLoader.getInstance().getAllMods();
        int[] seen = { 0 };
        var mapped = all.parallelStream().map(c -> { seen[0]++; return c; });
        check(mapped.isParallel() && seen[0] == 0, "eager parallel stream");
        check(mapped.findFirst().orElseThrow() == all.iterator().next() && seen[0] == 1,
                "terminal did not short-circuit in encounter order");
    }

    public static void checkLaunchArgsCounted() {
        String[] args = FabricLoader.getInstance().getLaunchArguments(true);
        if (args.length < 0) throw new AssertionError("unreachable");
    }
}
"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(&["-cp", loader], &[src.join("LoaderProbe.java")], &classes);
    let probe_bytes = fs::read(classes.join("probe/LoaderProbe.class")).unwrap();

    let probe_jar = work.0.join("loader-probe.jar");
    fs::write(
        &probe_jar,
        jar(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"loader_probe","version":"1.0.0","provides":["probe_alias"],"entrypoints":{"main":["probe.LoaderProbe"]}}"#.to_vec(),
            ),
            ("probe/LoaderProbe.class", probe_bytes.clone()),
        ]),
    )
    .unwrap();
    let client_only_jar = work.0.join("client-only.jar");
    fs::write(
        &client_only_jar,
        jar(&[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"client_only_mod","version":"1.0.0","environment":"client"}"#
                .to_vec(),
        )]),
    )
    .unwrap();

    // 1. Server side: client_only_mod is skipped by RealResolver; both API & legacy owners answer cleanly.
    let srv = launch(
        &inputs,
        "main",
        &[probe_jar.clone(), client_only_jar.clone()],
    );
    assert_eq!(srv["verdict"], "ran-clean", "{srv}");
    assert_eq!(counted(&srv), BTreeMap::new(), "{srv}");

    // 2. Client side: client_only_mod IS loaded; EnvType.CLIENT on both API & legacy owners.
    let cli = launch(&inputs, "fabric-client", &[probe_jar, client_only_jar]);
    assert_eq!(cli["verdict"], "ran-clean", "{cli}");
    assert_eq!(counted(&cli), BTreeMap::new(), "{cli}");

    // ParallelStreams keeps the flag and executes one counted, sequential terminal.
    let parallel_jar = work.0.join("parallel-mods.jar");
    fs::write(
        &parallel_jar,
        jar(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"parallel_mods","version":"1.0.0","entrypoints":{"main":["probe.LoaderProbe::checkParallelTerminalCounted"]}}"#.to_vec(),
            ),
            ("probe/LoaderProbe.class", probe_bytes.clone()),
        ]),
    )
    .unwrap();
    let parallel = launch(&inputs, "main", &[parallel_jar]);
    assert_eq!(parallel["verdict"], "ran-hollow", "{parallel}");
    assert_eq!(
        counted(&parallel),
        BTreeMap::from([(
            "java/util/stream/Stream#parallel()Ljava/util/stream/BaseStream;".to_owned(),
            1
        )]),
        "{parallel}"
    );

    // A mapper's unsupported call is counted exactly once. Its refusal propagates
    // through the terminal, with no synthetic stream answer or secondary map count.
    let mapped_jar = work.0.join("mapped-launch-args.jar");
    fs::write(
        &mapped_jar,
        jar(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"mapped_launch_args","version":"1.0.0","entrypoints":{"main":["probe.LoaderProbe::checkMappedLaunchArgsCounted"]}}"#.to_vec(),
            ),
            ("probe/LoaderProbe.class", probe_bytes.clone()),
        ]),
    )
    .unwrap();
    let mapped = launch(&inputs, "main", &[mapped_jar]);
    assert_eq!(mapped["verdict"], "refused", "{mapped}");
    assert_eq!(
        counted(&mapped),
        BTreeMap::from([(
            "net/fabricmc/loader/api/FabricLoader#getLaunchArguments(Z)[Ljava/lang/String;"
                .to_owned(),
            1
        )]),
        "{mapped}"
    );

    // 3. The stage-only probe and client retain counted array refusal.
    let args_jar = work.0.join("launch-args.jar");
    fs::write(
        &args_jar,
        jar(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"launch_args","version":"1.0.0","entrypoints":{"main":["probe.LoaderProbe::checkLaunchArgsCounted"]}}"#.to_vec(),
            ),
            ("probe/LoaderProbe.class", probe_bytes.clone()),
        ]),
    )
    .unwrap();
    for kind in [
        "main",
        "preLaunch,main",
        "main,preLaunch,server",
        "fabric-client",
    ] {
        let args_rep = launch(&inputs, kind, std::slice::from_ref(&args_jar));
        assert_eq!(args_rep["verdict"], "refused", "{args_rep}");
        assert!(args_rep.get("fabric_argument_source").is_none());
        assert!(
            counted(&args_rep).contains_key(
                "net/fabricmc/loader/api/FabricLoader#getLaunchArguments(Z)[Ljava/lang/String;"
            ),
            "{args_rep}"
        );
    }
    // The full Knot + Hooks server sequence has the same verified argv as
    // the conventional Fabric launch, even when this jar has no early hooks.
    let full = launch(&inputs, "preLaunch,main,server", &[args_jar]);
    assert_eq!(full["fabric_argument_source"], "resolver", "{full}");
    assert_eq!(full["verdict"], "ran-clean", "{full}");
    assert!(counted(&full).is_empty(), "{full}");
    let server = |inputs: &Inputs, method: &str| {
        let path = work.0.join(format!("{method}.jar"));
        let metadata = serde_json::json!({
            "schemaVersion":1, "id":"launch_args", "version":"1.0.0",
            "entrypoints":{"server":[format!("probe.LoaderProbe::{method}")]}
        });
        fs::write(
            &path,
            jar(&[
                ("fabric.mod.json", metadata.to_string().into_bytes()),
                ("probe/LoaderProbe.class", probe_bytes.clone()),
            ]),
        )
        .unwrap();
        launch(inputs, "fabric", &[path])
    };
    let verified = server(&inputs, "checkLaunchArguments");
    assert_eq!(verified["fabric_argument_policy"], "resolver", "{verified}");
    assert_eq!(verified["fabric_argument_source"], "resolver", "{verified}");
    assert_eq!(verified["verdict"], "ran-clean", "{verified}");
    assert!(counted(&verified).is_empty(), "{verified}");
    let calls = |method| {
        let report = server(&inputs, method);
        assert_eq!(report["verdict"], "ran-clean", "{report}");
        assert!(counted(&report).is_empty(), "{report}");
        report["host_calls"].as_u64().unwrap()
    };
    let baseline = calls("zeroQueries");
    assert_eq!(calls("oneQuery"), baseline + 1);
    assert_eq!(calls("threeQueries"), baseline + 3);

    // The leading release header and every declaration match. The bytes do not.
    let changed = with_changed_facts(&work, &inputs);
    let unverified = server(&changed, "oneQuery");
    assert_eq!(
        unverified["fabric_argument_policy"], "resolver",
        "{unverified}"
    );
    assert!(
        unverified.get("fabric_argument_source").is_none(),
        "{unverified}"
    );
    assert_eq!(unverified["verdict"], "refused", "{unverified}");
    assert!(
        counted(&unverified).contains_key(
            "net/fabricmc/loader/api/FabricLoader#getLaunchArguments(Z)[Ljava/lang/String;"
        ),
        "{unverified}"
    );
    let no_jar = launch(&inputs, "fabric", &[]);
    assert!(no_jar.get("fabric_argument_source").is_none(), "{no_jar}");

    // The loader is an object of its final class, so both spellings reach the same answer.
    let implementation = server(&inputs, "implementationArguments");
    assert_eq!(implementation["verdict"], "ran-clean", "{implementation}");
    assert!(counted(&implementation).is_empty(), "{implementation}");
}

fn with_changed_facts(work: &Work, inputs: &Inputs) -> Inputs {
    let facts = work.0.join("changed.txt");
    let mut bytes = fs::read(&inputs.facts).unwrap();
    bytes.extend_from_slice(b"\n# changed\n");
    fs::write(&facts, bytes).unwrap();
    Inputs {
        loader: inputs.loader.clone(),
        facts,
        cp: inputs.cp.clone(),
    }
}

/// `SharedConstants.CHECK_DATA_FIXER_SCHEMA` is the one game field a mod may store, and only
/// from an initializer that saves it, clears it and puts it back (Friends & Foes 5.0.6). Every
/// other pack keeps the counted read and the refused `putstatic`, whichever class runs first.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn schema_check_flag_is_put_back_by_the_initializer_that_cleared_it_or_refuses() {
    const MEMBER: &str = "net/minecraft/SharedConstants#CHECK_DATA_FIXER_SCHEMAZ";
    const RESTORES: &str = r#"package probe;
import net.minecraft.SharedConstants;
public final class NAME {
    public static boolean previous;
    static {
        previous = SharedConstants.CHECK_DATA_FIXER_SCHEMA;
        SharedConstants.CHECK_DATA_FIXER_SCHEMA = false;
        INSIDE
        SharedConstants.CHECK_DATA_FIXER_SCHEMA = previous;
    }
    static void check() {
        if (!previous) throw new AssertionError("saved a cleared flag");
    }
    static void fail() { throw new IllegalStateException(); }
}
"#;
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("schema-flag");
    let changed = with_changed_facts(&work, &inputs);
    let restores = |name: &str, inside: &str| {
        (
            name.to_owned(),
            RESTORES.replace("NAME", name).replace("INSIDE", inside),
        )
    };
    let off = (
        "Off".to_owned(),
        r#"package probe;
public final class Off {
    static { net.minecraft.SharedConstants.CHECK_DATA_FIXER_SCHEMA = false; }
    static void check() {}
}
"#
        .to_owned(),
    );
    // A mod jar of `sources` whose one entrypoint runs `body`.
    let run = |inputs: &Inputs, case: &str, sources: &[(String, String)], body: &str| {
        let dir = work.0.join(case);
        fs::create_dir_all(&dir).unwrap();
        let main = format!(
            "package probe;\npublic final class Main {{ public static void run() {{ {body} }} }}\n"
        );
        let mut files = Vec::new();
        for (name, text) in sources.iter().chain([&("Main".to_owned(), main)]) {
            let path = dir.join(format!("{name}.java"));
            fs::write(&path, text).unwrap();
            files.push(path);
        }
        let classes = dir.join("classes");
        javac(&["-cp", &inputs.cp], &files, &classes);
        let meta = serde_json::json!({
            "schemaVersion": 1, "id": "schema_flag_probe", "version": "1",
            "entrypoints": {"probe": ["probe.Main::run"]},
        });
        let mut entries = vec![("fabric.mod.json".to_owned(), meta.to_string().into_bytes())];
        for file in fs::read_dir(classes.join("probe")).unwrap() {
            let file = file.unwrap();
            let name = file.file_name().into_string().unwrap();
            entries.push((format!("probe/{name}"), fs::read(file.path()).unwrap()));
        }
        let entries: Vec<(&str, Vec<u8>)> = entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.clone()))
            .collect();
        let path = dir.join("probe.jar");
        fs::write(&path, jar(&entries)).unwrap();
        launch(inputs, "probe", &[path])
    };

    // The game's default, the store, the restore, and the restored value for the next one.
    let both = [restores("Types", "new Object();"), restores("More", "")];
    let report = run(&inputs, "restored", &both, "Types.check(); More.check();");
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert_eq!(counted(&report), BTreeMap::new(), "{report}");
    assert_eq!(report["bridge_refusals"], serde_json::json!([]), "{report}");

    // Whatever else the session has counted, this field's value is its own.
    let report = run(
        &inputs,
        "beside",
        &both,
        "boolean other = net.minecraft.SharedConstants.IS_RUNNING_IN_IDE; Types.check();",
    );
    assert!(!counted(&report).contains_key(MEMBER), "{report}");
    assert_eq!(report["bridge_refusals"], serde_json::json!([]), "{report}");

    let types = restores("Types", "");
    let cases = [
        // Never puts it back.
        (
            "permanent",
            &inputs,
            vec![off.clone()],
            "Off.check();",
            0_u64,
        ),
        // The pack has another writer, which never runs.
        (
            "other-writer",
            &inputs,
            vec![types.clone(), off],
            "Types.check();",
            1,
        ),
        // A store before it, refused and caught.
        (
            "prior-write",
            &inputs,
            vec![types.clone()],
            "try { net.minecraft.SharedConstants.CHECK_DATA_FIXER_SCHEMA = false; } \
             catch (Throwable refused) {} Types.check();",
            1,
        ),
        // The real field stays cleared, and the second initializer would save `false`.
        (
            "thrown",
            &inputs,
            vec![types.clone(), restores("Broken", "fail();")],
            "try { Broken.check(); } catch (ExceptionInInitializerError expected) {} \
             Types.check();",
            1,
        ),
        // An initializer inside another's window.
        (
            "nested",
            &inputs,
            vec![types.clone(), restores("Outer", "new Types();")],
            "Outer.check();",
            1,
        ),
        // Only reads: not an initializer the scan recognises, so counted as before.
        (
            "reader",
            &inputs,
            vec![types.clone()],
            "if (net.minecraft.SharedConstants.CHECK_DATA_FIXER_SCHEMA) return; Types.check();",
            2,
        ),
        // A surface that is not the pinned one.
        ("changed-facts", &changed, vec![types], "Types.check();", 1),
    ];
    for (name, inputs, sources, body, reads) in cases {
        let report = run(inputs, name, &sources, body);
        assert_ne!(report["verdict"], "ran-clean", "{name}: {report}");
        assert!(
            report["failed"].to_string().contains("putstatic member"),
            "{name}: {report}"
        );
        assert_eq!(
            counted(&report).get(MEMBER).copied().unwrap_or(0),
            reads,
            "{name}: {report}"
        );
    }
}

/// A counted `boolean` or number says nothing of itself, so after one a block's hardness is known
/// only where the mod's own call pushes it as a constant (182 blocks of the 198 pack, all
/// `Properties.of().strength(2.0F, 3.0F)` in the Macaw's jars' `BlockInit.<clinit>`).
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn literal_block_numbers_stay_known_after_a_counted_answer() {
    const MAIN: &str = r#"package probe;
import java.util.function.BiFunction;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.SoundType;
import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
import net.minecraft.world.level.material.MapColor;
public final class Main {
    static boolean flag;
    static float field = 2.0F;
    static void block(String id, Properties p) {
        ResourceKey<Block> key = ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("probe", id));
        Registry.register(BuiltInRegistries.BLOCK, key, new Block(p.setId(key)));
    }
    static Properties pass(Properties p, float n) { return p.strength(n); }
    static Properties chosen(Properties p) {
        if (flag) return p.strength(1.0F);
        return p.strength(2.0F);
    }
    static final class Early {
        static final Properties NUMBERS = Properties.of().strength(2.0F, 3.0F);
        static void load() {}
    }
    public static void run() {
        block("before", Properties.of().strength(field));
        flag = net.minecraft.SharedConstants.IS_RUNNING_IN_IDE;
        literal();
        other();
    }
    static void literal() {
        block("one", Properties.of().strength(2.0F));
        block("two", Properties.of().strength(2.0F, 3.0F));
        block("lines", Properties.of()
                .strength(2.0F,
                        3.0F)
                .friction(
                        0.8F));
        block("initializer", Early.NUMBERS);
        // The jars' own chain. The loader puts a null check after each static read.
        block("macaw", Properties.of().mapColor(MapColor.COLOR_GRAY).strength(3.0F, 5.0F)
                .requiresCorrectToolForDrops().sound(SoundType.METAL));
    }
    static void other() {
        block("field", Properties.of().strength(field));
        block("parameter", pass(Properties.of(), 2.0F));
        block("first", Properties.of().strength(field, 3.0F));
        block("second", Properties.of().strength(2.0F, field));
        block("one_of_two_setters", Properties.of().strength(2.0F).friction(field));
        BiFunction<Properties, Float, Properties> setter = Properties::strength;
        block("reference", setter.apply(Properties.of(), 2.0F));
        block("chosen", chosen(Properties.of()));
        block("merged", Properties.of().strength(flag ? 1.0F : 2.0F));
        block("merged_second", Properties.of().strength(2.0F, flag ? 1.0F : 3.0F));
        block("derived", Properties.of().strength((flag ? 1 : 0) * 2.0F));
        after();
    }
    static void after() { block("after", Properties.of().strength(2.0F)); }
}
"#;
    const UNKNOWN: &str = "net/minecraft/core/Registry#register minecraft:block: BlockBehaviour$Properties settings the declaration carries are not known";
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("block-numbers");
    let source = work.0.join("Main.java");
    fs::write(&source, MAIN).unwrap();
    let classes = work.0.join("classes");
    javac(&["-cp", &inputs.cp], &[source], &classes);
    let meta = serde_json::json!({
        "schemaVersion": 1, "id": "block_numbers_probe", "version": "1",
        "entrypoints": {"probe": ["probe.Main::run"]},
    });
    let class = |name: &str| fs::read(classes.join("probe").join(name)).unwrap();
    let path = work.0.join("probe.jar");
    fs::write(
        &path,
        jar(&[
            ("fabric.mod.json", meta.to_string().into_bytes()),
            ("probe/Main.class", class("Main.class")),
            ("probe/Main$Early.class", class("Main$Early.class")),
        ]),
    )
    .unwrap();
    let blocks = |inputs: &Inputs| {
        let report = launch(inputs, "probe", std::slice::from_ref(&path));
        assert_eq!(report["failed"], serde_json::json!([]), "{report}");
        let rows = report["registrations"].as_array().unwrap();
        let (typed, untyped): (Vec<_>, Vec<_>) = rows
            .iter()
            .filter(|row| row["registry"] == "minecraft:block")
            .partition(|row| row["typed"] == true);
        let ids = |rows: Vec<&Value>| -> Vec<String> {
            rows.iter()
                .map(|row| row["id"].as_str().unwrap().replace("probe:", ""))
                .collect()
        };
        let (typed, untyped) = (ids(typed), ids(untyped));
        let counts = counted(&report);
        // The answer that started it is still counted, and so is every block without a proof.
        assert_eq!(
            counts["net/minecraft/SharedConstants#IS_RUNNING_IN_IDEZ"], 1,
            "{report}"
        );
        assert_eq!(counts[UNKNOWN], untyped.len() as u64, "{report}");
        (typed, untyped)
    };
    let literal = ["one", "two", "lines", "initializer", "macaw"];
    let other = [
        "field",
        "parameter",
        "first",
        "second",
        "one_of_two_setters",
        "reference",
        "chosen",
        "merged",
        "merged_second",
        "derived",
    ];
    let (typed, untyped) = blocks(&inputs);
    assert_eq!(typed, [&["before"], &literal[..], &["after"]].concat());
    assert_eq!(untyped, other);
    // A surface that is not the pinned one proves nothing.
    let (typed, untyped) = blocks(&with_changed_facts(&work, &inputs));
    assert_eq!(typed, ["before"]);
    assert_eq!(untyped, [&literal[..], &other, &["after"]].concat());
}

/// The published 26.3 surface combines both sides. Force a direct INVOKESTATIC through
/// the full ShimFields resolver and a second, independent Class.forName lookup. The
/// error is catchable at the caller and each failed lookup remains counted.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn dedicated_server_cannot_link_the_client_application_shim() {
    let Some(inputs) = inputs() else { return };
    let work = work("client-application");
    let src = work.0.join("Side.java");
    let stub = work.0.join("Minecraft.java");
    fs::write(
        &stub,
        r#"package net.minecraft.client;
public class Minecraft {
    public static Minecraft getInstance() { throw new AssertionError(); }
}"#,
    )
    .unwrap();
    fs::write(
        &src,
        r#"import net.minecraft.client.Minecraft;
public class Side {
    public static void server() {
        try {
            Minecraft.getInstance();
            throw new AssertionError("linked the client application on the server");
        } catch (NoClassDefFoundError expected) {}
        try {
            Class.forName("net.minecraft.client.Minecraft", false, Side.class.getClassLoader());
            throw new AssertionError("found the client application on the server");
        } catch (ClassNotFoundException expected) {}
    }
    public static void present() {
        if (Minecraft.class == null) throw new AssertionError();
    }
}"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(&[], &[stub, src], &classes);
    let probe = ("Side.class", fs::read(classes.join("Side.class")).unwrap());
    let side = work.0.join("side.jar");
    fs::write(
        &side,
        jar(&[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"sidetest","version":"1","entrypoints":{"server":["Side::server"],"client":["Side::present"]}}"#.to_vec(),
        ),probe.clone()]),
    )
    .unwrap();
    let server = launch(&inputs, "server", std::slice::from_ref(&side));
    assert_eq!(server["failed"], serde_json::json!([]), "{server}");
    assert_eq!(
        counted(&server),
        BTreeMap::from([("net/minecraft/client/Minecraft#<load>()V".to_owned(), 2)]),
        "{server}"
    );
    let client = launch(&inputs, "client", &[side]);
    assert_eq!(client["verdict"], "ran-clean", "{client}");

    let changed = with_changed_facts(&work, &inputs);
    let without_filter = work.0.join("unverified.jar");
    fs::write(
        &without_filter,
        jar(&[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"unverified","version":"1","entrypoints":{"server":["Side::present"]}}"#.to_vec(),
        ),probe.clone()]),
    ).unwrap();
    let changed = launch(&changed, "server", &[without_filter]);
    assert_eq!(changed["verdict"], "ran-clean", "{changed}");

    // Side filtering only applies when no mod jar carries the class.
    let supplied = work.0.join("supplied.jar");
    let app = "net/minecraft/client/Minecraft.class";
    fs::write(
        &supplied,
        jar(&[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"supplied","version":"1","entrypoints":{"server":["Side::present"]}}"#.to_vec(),
        ),probe,(app, fs::read(classes.join(app)).unwrap())]),
    )
    .unwrap();
    let supplied = launch(&inputs, "server", &[supplied]);
    assert_eq!(supplied["verdict"], "ran-clean", "{supplied}");
}

/// Compile against just the 5.0.4 declarations. The game libraries are absent
/// from the tested mod unless a case explicitly supplies a conflicting class.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn verified_empty_server_options_stay_local() {
    let Some(inputs) = inputs() else { return };
    let work = work("server-options");
    let src = work.0.join("src");
    let classes = work.0.join("classes");
    fs::create_dir_all(&src).unwrap();
    let mut sources = Vec::new();
    for (name, declaration) in [
        ("OptionSpec", "interface OptionSpec {}"),
        ("ValueConverter", "interface ValueConverter {}"),
        (
            "OptionParser",
            r#"class OptionParser {
            public OptionParser() { throw new AssertionError("bundled parser"); }
            public OptionSpecBuilder accepts(String name) { throw new AssertionError(); }
            public void allowsUnrecognizedOptions() {}
            public OptionSet parse(String... args) { throw new AssertionError(); }
        }"#,
        ),
        (
            "OptionSpecBuilder",
            r#"class OptionSpecBuilder implements OptionSpec {
            public ArgumentAcceptingOptionSpec withRequiredArg() { throw new AssertionError(); }
        }"#,
        ),
        (
            "ArgumentAcceptingOptionSpec",
            r#"class ArgumentAcceptingOptionSpec implements OptionSpec {
            public ArgumentAcceptingOptionSpec withValuesConvertedBy(ValueConverter converter) {
                throw new AssertionError();
            }
            public ArgumentAcceptingOptionSpec required() { throw new AssertionError(); }
        }"#,
        ),
        (
            "OptionSet",
            r#"class OptionSet {
            public boolean has(OptionSpec spec) { throw new AssertionError(); }
            public Object valueOf(OptionSpec spec) { throw new AssertionError(); }
        }"#,
        ),
    ] {
        let path = src.join(format!("{name}.java"));
        fs::write(&path, format!("package joptsimple; public {declaration}")).unwrap();
        sources.push(path);
    }
    for (name, declaration) in [
        (
            "PathConverter",
            "package joptsimple.util; public class PathConverter implements joptsimple.ValueConverter { public PathConverter(PathProperties... props) {} }",
        ),
        (
            "PathProperties",
            "package joptsimple.util; public enum PathProperties {}",
        ),
        (
            "Strings",
            "package joptsimple.internal; public class Strings {}",
        ),
        (
            "Probe",
            r#"import joptsimple.*;
import joptsimple.util.*;
import net.fabricmc.fabric.api.gamerule.v1.GameRuleBuilder;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.impl.FabricLoaderImpl;
import net.minecraft.SharedConstants;
import net.minecraft.server.packs.PackType;

public final class Probe {
    public static Object saved;

    // These rewrites change instruction sizes before the first parser slot.
    // Each option query must still use the offsets in the original method.
    public static void combined() {
        var version = SharedConstants.getCurrentVersion();
        int major = version.packVersion(PackType.SERVER_DATA).major();
        boolean dev = FabricLoaderImpl.INSTANCE.isDevelopmentEnvironment();
        var first = GameRuleBuilder.forBoolean(true);
        String[] input = FabricLoader.getInstance().getLaunchArguments(false);
        OptionParser parser = new OptionParser();
        var flag = parser.accepts("flag");
        var value = parser.accepts("port").withRequiredArg();
        var options = parser.parse(input);
        boolean present = options.has(flag);
        var second = GameRuleBuilder.forBoolean(false);
        int minor = version.packVersion(PackType.CLIENT_RESOURCES).minor();
        if (options.valueOf(value) != null || present || dev || major != 121 || minor != 1
                || first == null || second == null || first == second) throw new AssertionError();
    }

    public static void computedRule() {
        String[] input = FabricLoader.getInstance().getLaunchArguments(false);
        OptionParser parser = new OptionParser();
        var flag = parser.accepts("flag");
        var options = parser.parse(input);
        // A verified empty parse yields false, but this argument is still a call.
        GameRuleBuilder.forBoolean(options.has(flag)).getClass();
    }

    public static void configured() {
        String[] input = java.util.Arrays.stream(FabricLoader.getInstance().getLaunchArguments(true))
                .filter(s -> !s.isEmpty()).toArray(String[]::new);
        OptionParser parser = new OptionParser();
        var flag = parser.accepts("alpha");
        var path = parser.accepts("beta2").withRequiredArg().withValuesConvertedBy(new PathConverter());
        var value = parser.accepts("gamma").withRequiredArg();
        parser.allowsUnrecognizedOptions();
        var result = parser.parse(input);
        if (result.has(flag)) throw new AssertionError("present");
        try {
            if (result.valueOf(path) != null || result.valueOf(value) != null || result.has(path)) {
                throw new AssertionError("unexpected default");
            }
        } catch (IllegalStateException ex) {
            throw new AssertionError(ex);
        }
    }

    public static void run(String[] input) {
        OptionParser parser = new OptionParser();
        var flag = parser.accepts("enabled");
        var options = parser.parse(input);
        if (options.has(flag)) throw new AssertionError("false option");
    }

    public static void simple() { run(new String[0]); }
    public static void nonempty() { run(new String[]{"--enabled"}); }
    public static void noArray() { run(null); }

    public static void lookup() {
        simple();
        try {
            Class.forName("joptsimple.OptionParser", false, Probe.class.getClassLoader());
            throw new AssertionError("a modeled computation installed a library class");
        } catch (ClassNotFoundException expected) {}
    }

    public static void duplicate() {
        String[] input = new String[0];
        OptionParser parser = new OptionParser();
        var first = parser.accepts("abc");
        var second = parser.accepts("abc");
        var options = parser.parse(input);
        if (options.has(first) || options.has(second)) throw new AssertionError("false option");
    }

    public static void caughtSetup() {
        String[] input = new String[0];
        try {
            OptionParser parser = new OptionParser();
            var flag = parser.accepts("abc");
            var options = parser.parse(input);
            if (options.has(flag)) throw new AssertionError("false option");
        } catch (IllegalArgumentException unexpected) { throw new AssertionError(unexpected); }
    }

    public static void escaping() {
        String[] input = new String[0];
        OptionParser parser = new OptionParser();
        var flag = parser.accepts("enabled");
        var options = parser.parse(input);
        if (options.has(flag)) throw new AssertionError("false option");
        saved = flag;
    }

    public static void conditional() {
        String[] input = new String[0];
        OptionParser parser = new OptionParser();
        var flag = parser.accepts("abc");
        if (input.length != 0) parser.allowsUnrecognizedOptions();
        var options = parser.parse(input);
        if (options.has(flag)) throw new AssertionError("false option");
    }

    public static void required() {
        String[] input = new String[0];
        OptionParser parser = new OptionParser();
        var flag = parser.accepts("abc").withRequiredArg().required();
        var options = parser.parse(input);
        if (options.has(flag)) throw new AssertionError("false option");
    }

    public static void dynamic() {
        String[] input = new String[0];
        String name = "dynamic";
        OptionParser parser = new OptionParser();
        var flag = parser.accepts(name);
        var options = parser.parse(input);
        if (options.has(flag)) throw new AssertionError("false option");
    }
}"#,
        ),
    ] {
        let path = src.join(format!("{name}.java"));
        fs::write(&path, declaration).unwrap();
        sources.push(path);
    }
    javac(
        &["-cp", &format!("{}:{}", inputs.loader.display(), inputs.cp)],
        &sources,
        &classes,
    );
    // Inspect the same compiled method before loading any probe. JVM names can
    // contain parentheses, so two name/descriptor pairs can share a text key.
    // Do not load or execute the changed class. Only ask the planner about it.
    let check = src.join("OptionProof.java");
    fs::write(
        &check,
        r#"package decaf.rt.fabric;
import java.lang.classfile.*;
import java.lang.constant.*;
import java.nio.file.Path;
import java.util.Set;

public class OptionProof {
    private static boolean planned(ClassModel model) {
        String key = "run([Ljava/lang/String;)V";
        return ServerOptions.plan(model, Set.of(key), element -> false).containsKey(key);
    }

    public static void main(String[] args) throws Exception {
        ClassFile cf = ClassFile.of();
        ClassModel probe = cf.parse(Path.of(args[0]));
        if (!planned(probe)) throw new AssertionError("ordinary method had no plan");
        byte[] ambiguous = cf.transformClass(probe, new ClassTransform() {
            public void accept(ClassBuilder out, ClassElement element) { out.with(element); }
            public void atEnd(ClassBuilder out) {
                // Both pairs flatten to a(LX(LY;)V.
                out.withMethodBody("a", MethodTypeDesc.of(ConstantDescs.CD_void, ClassDesc.of("X(LY")),
                        ClassFile.ACC_STATIC, code -> code.return_());
                out.withMethodBody("a(LX", MethodTypeDesc.of(ConstantDescs.CD_void, ClassDesc.of("Y")),
                        ClassFile.ACC_STATIC, code -> code.return_());
            }
        });
        if (planned(cf.parse(ambiguous))) throw new AssertionError("ambiguous proof key");
    }
}"#,
    )
    .unwrap();
    let checks = work.0.join("proof");
    let compiled = Command::new("javac")
        .args(["--release", "25", "-cp", &inputs.cp, "-d"])
        .arg(&checks)
        .arg(check)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let proof = Command::new("java")
        .arg("-cp")
        .arg(format!("{}:{}", checks.display(), inputs.cp))
        .arg("decaf.rt.fabric.OptionProof")
        .arg(classes.join("Probe.class"))
        .output()
        .unwrap();
    assert!(
        proof.status.success(),
        "{}",
        String::from_utf8_lossy(&proof.stderr)
    );
    let probe = fs::read(classes.join("Probe.class")).unwrap();
    let run = |method: &str, kind: &str, extra: &[&str]| {
        let path = work.0.join(format!("{method}-{kind}-{}.jar", extra.len()));
        let metadata = serde_json::json!({
            "schemaVersion":1, "id":"server_options", "version":"1",
            "entrypoints":{"server":[format!("Probe::{method}")]}
        });
        let mut entries = vec![
            ("fabric.mod.json", metadata.to_string().into_bytes()),
            ("Probe.class", probe.clone()),
        ];
        for &name in extra {
            entries.push((name, fs::read(classes.join(name)).unwrap()));
        }
        fs::write(&path, jar(&entries)).unwrap();
        launch(&inputs, kind, &[path])
    };
    for method in ["configured", "simple", "combined"] {
        let report = run(method, "fabric", &[]);
        assert_eq!(report["fabric_argument_source"], "resolver", "{report}");
        assert_eq!(report["verdict"], "ran-clean", "{report}");
        assert!(counted(&report).is_empty(), "{report}");
    }
    let computed = run("computedRule", "fabric", &[]);
    assert_eq!(computed["verdict"], "refused", "{computed}");
    let factory = "net/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder#forBoolean(Z)Lnet/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder$BooleanRuleBuilder;";
    assert_eq!(
        counted(&computed),
        BTreeMap::from([(factory.to_owned(), 1)]),
        "{computed}"
    );
    for method in ["nonempty", "noArray"] {
        let report = run(method, "fabric", &[]);
        assert_eq!(report["verdict"], "refused", "{report}");
        assert_eq!(
            counted(&report),
            BTreeMap::from([(
                "joptsimple/OptionParser#parse([Ljava/lang/String;)Ljoptsimple/OptionSet;"
                    .to_owned(),
                1
            )]),
            "{report}"
        );
    }
    let lookup = run("lookup", "fabric", &[]);
    assert_eq!(lookup["failed"], serde_json::json!([]), "{lookup}");
    assert_eq!(
        counted(&lookup),
        BTreeMap::from([("joptsimple/OptionParser#<load>()V".to_owned(), 1)]),
        "{lookup}"
    );
    for (method, kind, extra) in [
        ("duplicate", "fabric", &[][..]),
        ("caughtSetup", "fabric", &[][..]),
        ("escaping", "fabric", &[][..]),
        ("conditional", "fabric", &[][..]),
        ("required", "fabric", &[][..]),
        ("dynamic", "fabric", &[][..]),
        ("simple", "server", &[][..]),
        (
            "simple",
            "fabric",
            &["joptsimple/internal/Strings.class"][..],
        ),
    ] {
        let report = run(method, kind, extra);
        assert_eq!(
            counted(&report).get("joptsimple/OptionParser#<load>()V"),
            Some(&1),
            "{method} {report}"
        );
    }
    let bundled = run(
        "simple",
        "fabric",
        &[
            "joptsimple/OptionParser.class",
            "joptsimple/OptionSet.class",
            "joptsimple/OptionSpec.class",
            "joptsimple/OptionSpecBuilder.class",
            "joptsimple/ArgumentAcceptingOptionSpec.class",
            "joptsimple/ValueConverter.class",
        ],
    );
    assert!(
        bundled["failed"].to_string().contains("bundled parser"),
        "{bundled}"
    );
}

/// ModernFixEarlyConfig reads both flags. A reference checkcast on either boolean
/// breaks rewriting the whole class, even when the read is on an untaken branch.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn lang3_machine_flags_are_exact_for_direct_and_reflective_reads() {
    let Some(inputs) = inputs() else { return };
    let work = work("lang3-flags");
    let source = work.0.join("Flags.java");
    fs::write(
        &source,
        r#"package probe;
import org.apache.commons.lang3.SystemUtils;
public class Flags {
    public static void run() throws Exception {
        String os = System.getProperty("os.name");
        boolean mac = os.regionMatches(true, 0, "Mac", 0, 3);
        boolean windows = os.regionMatches(true, 0, "Windows", 0, 7);
        if (SystemUtils.IS_OS_MAC != mac || SystemUtils.IS_OS_WINDOWS != windows
                || !SystemUtils.IS_JAVA_25
                || !Boolean.valueOf(windows).equals(SystemUtils.class.getField("IS_OS_WINDOWS").get(null))) {
            throw new AssertionError("SystemUtils disagrees with the JDK");
        }
    }
}
"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(&["-cp", &inputs.cp], &[source], &classes);
    let path = work.0.join("flags.jar");
    let meta = br#"{"schemaVersion":1,"id":"flags","version":"1","entrypoints":{"main":["probe.Flags::run"]}}"#;
    fs::write(
        &path,
        jar(&[
            ("fabric.mod.json", meta.to_vec()),
            (
                "probe/Flags.class",
                fs::read(classes.join("probe/Flags.class")).unwrap(),
            ),
        ]),
    )
    .unwrap();
    let report = launch(&inputs, "main", &[path]);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert!(counted(&report).is_empty(), "{report}");
}

/// calls-r3 review (B1 + P1): parent-loaded library property readers (Log4j `PropertiesUtil`,
/// Guava `StandardSystemProperty`, commons-lang3 `SystemUtils`/`SystemProperties`, Netty
/// `SystemPropertyUtil`) must observe mod-owned (c) writes via write-through, match direct
/// `System.getProperty` on (a) intrinsic keys, count (b) launch-dependent keys (never leaking
/// Decaf's classpath, cwd, or `decaf.rewrite.cache`), and never leak (c) writes across launches.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn parent_library_property_readers_follow_overlay_and_launch_key_policy() {
    let Some(inputs) = inputs() else { return };
    let work = work("lib-sysprops");
    let cp = format!("{}:{}", inputs.loader.to_str().unwrap(), inputs.cp);
    let src = work.0.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("LibPropsProbe.java"),
        r#"package libprops;

import com.google.common.base.StandardSystemProperty;
import com.google.gson.reflect.TypeToken;
import io.netty.buffer.AdaptiveByteBufAllocator;
import io.netty.buffer.ByteBufAllocator;
import io.netty.buffer.PooledByteBufAllocator;
import io.netty.buffer.Unpooled;
import io.netty.util.internal.SystemPropertyUtil;
import java.lang.constant.ClassDesc;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.Arrays;
import java.util.List;
import java.util.Objects;
import org.apache.commons.lang3.ClassUtils;
import org.apache.commons.lang3.SystemProperties;
import org.apache.commons.lang3.SystemUtils;
import org.apache.commons.lang3.time.DurationUtils;
import org.apache.logging.log4j.util.PropertiesUtil;
import org.slf4j.helpers.Util;

public final class LibPropsProbe {
    public static Object kept;

    /** A mod value whose equals answers true for "v": ConcurrentHashMap runs it on remove(k, v). */
    static final class ModValue {
        @Override public boolean equals(Object o) { return "v".equals(o); }
        @Override public int hashCode() { return "v".hashCode(); }
    }

    static void check(boolean cond, String msg) {
        if (!cond) throw new AssertionError(msg);
    }

    public static void writeThroughAndIntrinsicMatch() {
        var table = System.getProperties();
        java.util.Map<Object, Object> alias = table;
        Object computed = alias.computeIfAbsent("mymod.lock", k -> Thread.holdsLock(table) ? "held" : "free");
        check("held".equals(computed) && computed == System.getProperty("mymod.lock")
                && computed == SystemPropertyUtil.get("mymod.lock"), "callback/public monitor");

        // (a) Intrinsic keys agree across direct System.getProperty, Guava, commons-lang3, and Log4j.
        String osArch = System.getProperty("os.arch");
        String javaVer = System.getProperty("java.version");
        check(osArch != null && !osArch.isEmpty(), "os.arch missing");
        check(javaVer != null && !javaVer.isEmpty(), "java.version missing");
        check(Objects.equals(osArch, SystemUtils.OS_ARCH), "lang3 SystemUtils.OS_ARCH");
        check(Objects.equals(javaVer, SystemUtils.JAVA_VERSION), "lang3 SystemUtils.JAVA_VERSION");
        check(Objects.equals(osArch, SystemProperties.getOsArch()), "lang3 SystemProperties.getOsArch");
        check(Objects.equals(osArch, PropertiesUtil.getProperties().getStringProperty("os.arch")), "log4j os.arch");
        check(Objects.equals(osArch, SystemPropertyUtil.get("os.arch")), "netty os.arch");
        check(Objects.equals(osArch, SystemPropertyUtil.get("os.arch", "")), "netty os.arch default");
        check(Objects.equals(osArch, Util.safeGetSystemProperty("os.arch")), "slf4j os.arch");
        // (Guava's StandardSystemProperty is counted whole for mod code, intrinsic keys
        // included: calls-r4 ruling 1, the guava* probes below.)
        // Gson TypeToken (fixed-literal (c) key gson.allowCapturingTypeVariables) stays uncounted.
        check(new TypeToken<List<String>>() {}.getRawType() == List.class, "gson TypeToken");

        // (c) Mod-owned write-through: visible immediately to Log4j PropertiesUtil,
        // commons-lang3 SystemProperties, Netty SystemPropertyUtil, and SLF4J Util.
        System.setProperty("mymod.k", "v");
        System.setProperty("mymod.flag", "yes");
        System.setProperty("mymod.bool", "true");
        System.setProperty("mymod.int", "42");
        System.setProperty("mymod.long", "9876543210");
        check("v".equals(PropertiesUtil.getProperties().getStringProperty("mymod.k")), "log4j saw mymod.k");
        check(PropertiesUtil.getProperties().hasProperty("mymod.k"), "log4j hasProperty mymod.k");
        check("v".equals(SystemProperties.getProperty("mymod.k")), "lang3 saw mymod.k");
        check("v".equals(Util.safeGetSystemProperty("mymod.k")), "slf4j saw mymod.k");
        check(Util.safeGetBooleanSystemProperty("mymod.bool"), "slf4j saw mymod.bool");
        boolean gotSlf4jIae = false;
        try { Util.safeGetSystemProperty(null); } catch (IllegalArgumentException expected) { gotSlf4jIae = true; }
        check(gotSlf4jIae, "slf4j null key IAE");
        check(SystemPropertyUtil.contains("mymod.k"), "netty contains mymod.k");
        check("v".equals(SystemPropertyUtil.get("mymod.k")), "netty get mymod.k");
        check("v".equals(SystemPropertyUtil.get("mymod.k", "def")), "netty get default mymod.k");
        check(SystemPropertyUtil.getBoolean("mymod.flag", false), "netty getBoolean yes");
        check(SystemPropertyUtil.getInt("mymod.int", 0) == 42, "netty getInt 42");
        check(SystemPropertyUtil.getLong("mymod.long", 0L) == 9876543210L, "netty getLong");
        check("def".equals(SystemPropertyUtil.get("mymod.absent", "def")), "netty absent default");
        // (b2) Stock-unset keys answer null/default through parent libraries too when unset on host.
        check(SystemPropertyUtil.get("fabric-api.datagen") == null, "netty stock-unset datagen");
        check("false".equals(SystemPropertyUtil.get("fabric.development", "false")), "netty stock-unset fabric.dev");
        check(SystemProperties.getProperty("fabric-api.datagen") == null, "lang3 stock-unset datagen");
        check(Util.safeGetSystemProperty("fabric-api.datagen") == null, "slf4j stock-unset datagen");
        // An unpooled buffer's sizing is its own: answered, uncounted (the shared allocators count).
        check(Unpooled.buffer(300000).maxFastWritableBytes() == 300000, "unpooled maxFastWritableBytes");
        // calls-r4 ruling 2: night-config's static-cached keys read null, uncounted (a write counts).
        check(System.getProperty("nightconfig.accessDeniedRetryMaxTimes") == null, "nightconfig read");

        // Netty SystemPropertyUtil null/empty key validation passes through unchanged.
        boolean gotNpe = false;
        try { SystemPropertyUtil.get(null, "d"); } catch (NullPointerException expected) { gotNpe = true; }
        check(gotNpe, "netty null key NPE");
        boolean gotIae = false;
        try { SystemPropertyUtil.get("", "d"); } catch (IllegalArgumentException expected) { gotIae = true; }
        check(gotIae, "netty empty key IAE");

        // Clearing removes from both overlay and host System.props; then set a sentinel to verify
        // cross-launch reset() cleans up host System.props at launch end.
        check("v".equals(System.clearProperty("mymod.k")), "clear mymod.k");
        check(PropertiesUtil.getProperties().getStringProperty("mymod.k") == null, "log4j cleared");
        check(!SystemPropertyUtil.contains("mymod.k"), "netty cleared");
        check(Util.safeGetSystemProperty("mymod.k") == null, "slf4j cleared");
        System.clearProperty("mymod.flag");
        System.clearProperty("mymod.bool");
        System.clearProperty("mymod.int");
        System.clearProperty("mymod.long");
        System.setProperty("mymod.leaked_across_launch", "must-not-survive");
    }

    public static void verifyCrossLaunchClean() {
        check(System.getProperty("mymod.leaked_across_launch") == null, "direct saw leaked key");
        check(
                PropertiesUtil.getProperties().getStringProperty("mymod.leaked_across_launch") == null,
                "log4j saw leaked key");
    }

    public static void guavaClassPathCounted() { kept = StandardSystemProperty.JAVA_CLASS_PATH.value(); }
    public static void guavaUserDirCounted() { kept = StandardSystemProperty.USER_DIR.value(); }
    public static void lang3UserDirFieldCounted() { kept = SystemUtils.USER_DIR; }
    public static void lang3ClassPathFieldCounted() { kept = SystemUtils.JAVA_CLASS_PATH; }
    public static void lang3VmInfoFieldCounted() { kept = SystemUtils.JAVA_VM_INFO; }
    public static void lang3UserTimezoneFieldCounted() { kept = SystemUtils.USER_TIMEZONE; }
    public static void lang3UserDirReflectCounted() throws Exception {
        kept = SystemUtils.class.getField("USER_DIR").get(null).toString();
    }
    public static void lang3GetUserDirCounted() { kept = SystemUtils.getUserDir(); }
    public static void lang3PropsGetUserDirCounted() { kept = SystemProperties.getUserDir(); }
    public static void lang3PropsGetVmInfoCounted() { kept = SystemProperties.getJavaVmInfo(); }
    public static void lang3PropsGetStdOutEncCounted() { kept = SystemProperties.getStdOutEncoding(); }
    public static void lang3PropsGetUserTzCounted() { kept = SystemProperties.getUserTimezone(); }
    public static void lang3PropsGetClassPathCounted() { kept = SystemProperties.getProperty("java.class.path"); }
    public static void log4jDecafCacheCounted() {
        kept = PropertiesUtil.getProperties().getStringProperty("decaf.rewrite.cache");
    }
    public static void log4jFormatMsgCounted() {
        kept = PropertiesUtil.getProperties().getStringProperty("log4j2.formatMsgNoLookups");
    }
    public static void log4jUpperPrefixCounted() {
        kept = PropertiesUtil.getProperties().getStringProperty("Log4jDefaultStatusLevel");
    }
    public static void nettyMaxOrderCounted() {
        kept = SystemPropertyUtil.get("io.netty.allocator.maxOrder", "9");
    }
    public static void nettyClassPathCounted() {
        kept = SystemPropertyUtil.get("java.class.path");
    }
    // calls-r3 re-review M2: SLF4J Util, Log4j env/tokenizer fallback, Guava indirect toString,
    // and newly-counted LibraryGen wrappers.
    public static void slf4jClassPathCounted() {
        kept = Util.safeGetSystemProperty("java.class.path");
    }
    public static void slf4jUserDirCounted() {
        kept = Util.safeGetSystemProperty("user.dir");
    }
    public static void slf4jHeadlessBoolCounted() {
        kept = Util.safeGetBooleanSystemProperty("java.awt.headless");
    }
    public static void log4jHostEnvPathCounted() {
        kept = PropertiesUtil.getProperties().getStringProperty("PATH");
    }
    public static void log4jAsyncLoggerTokenCounted() {
        kept = PropertiesUtil.getProperties().getStringProperty("AsyncLogger.RingBufferSize");
    }
    public static void log4jLegacyTokenCounted() {
        kept = PropertiesUtil.getProperties().getStringProperty("disableThreadContext");
    }
    public static void guavaConcatUserDirCounted() {
        kept = "" + StandardSystemProperty.USER_DIR;
    }
    public static void guavaValueOfClassPathCounted() {
        kept = String.valueOf(StandardSystemProperty.JAVA_CLASS_PATH);
    }
    public static void guavaStringBuilderUserDirCounted() {
        kept = new StringBuilder().append(StandardSystemProperty.USER_DIR).toString();
    }
    public static void guavaObjectToStringUserDirCounted() {
        Object o = StandardSystemProperty.USER_DIR;
        kept = o.toString();
    }
    public static void guavaObjectsToStringClassPathCounted() {
        kept = Objects.toString(StandardSystemProperty.JAVA_CLASS_PATH);
    }
    public static void lang3DurationUtilsPropCounted() {
        kept = DurationUtils.getMillis("java.class.path", 0L);
    }
    // calls-r4 re-read: a (b) StandardSystemProperty constant is counted where mod code takes
    // it, so no JDK toString path (String.format, Arrays.toString, collections) can leak it.
    public static void guavaUserDirKeyCounted() { kept = StandardSystemProperty.USER_DIR.key(); }
    public static void guavaFormatUserDirCounted() {
        kept = String.format("%s", StandardSystemProperty.USER_DIR);
    }
    public static void guavaListOfClassPathCounted() {
        kept = List.of(StandardSystemProperty.JAVA_CLASS_PATH).toString();
    }
    public static void guavaValuesArraysToStringCounted() {
        kept = Arrays.toString(StandardSystemProperty.values());
    }
    public static void guavaValueOfUserDirCounted() {
        kept = StandardSystemProperty.valueOf("USER_DIR").toString();
    }
    public static void guavaTmpdirConstantCounted() { kept = StandardSystemProperty.JAVA_IO_TMPDIR.value(); }
    // calls-r4 ruling 1: the whole class counts for mod code. A class literal of it (or of its
    // array type) refuses where it is loaded; every by-name route counts.
    public static void guavaClassLiteralGetFieldRefused() throws Exception {
        kept = StandardSystemProperty.class.getField("USER_DIR").get(null).toString();
    }
    public static void guavaClassLiteralEnumConstantsRefused() {
        for (StandardSystemProperty c : StandardSystemProperty.class.getEnumConstants()) {
            if (((Enum<?>) c).name().equals("USER_DIR")) kept = "" + c;
        }
    }
    public static void guavaArrayClassLiteralRefused() {
        kept = Arrays.toString(StandardSystemProperty[].class.getComponentType().getEnumConstants());
    }
    // An intrinsic constant counts too: its declaring class would hand over every other one.
    public static void guavaOsArchValueCounted() { kept = StandardSystemProperty.OS_ARCH.value(); }
    public static void guavaJavaVersionConcatCounted() { kept = "" + StandardSystemProperty.JAVA_VERSION; }
    public static void guavaOsArchDeclaringClassCounted() {
        Enum<?> e = StandardSystemProperty.OS_ARCH;
        kept = "" + Arrays.toString(e.getDeclaringClass().getEnumConstants());
    }
    static final String SSP = "com.google.common.base.StandardSystemProperty";
    public static void guavaForNameCounted() throws Exception {
        kept = Arrays.toString(Class.forName(SSP).getEnumConstants());
    }
    public static void guavaForNameArrayCounted() throws Exception {
        kept = Arrays.toString(Class.forName("[L" + SSP + ";").getComponentType().getEnumConstants());
    }
    public static void guavaLoadClassCounted() throws Exception {
        kept = Arrays.toString(LibPropsProbe.class.getClassLoader().loadClass(SSP).getEnumConstants());
    }
    public static void guavaLookupFindClassCounted() throws Exception {
        kept = Arrays.toString(MethodHandles.lookup().findClass(SSP).getEnumConstants());
    }
    public static void guavaMethodTypeCounted() {
        kept = Arrays.toString(MethodType.fromMethodDescriptorString(
                "()Lcom/google/common/base/StandardSystemProperty;", LibPropsProbe.class.getClassLoader())
                .returnType().getEnumConstants());
    }
    public static void guavaClassDescCounted() throws Exception {
        kept = Arrays.toString(ClassDesc.of(SSP).resolveConstantDesc(MethodHandles.lookup()).getEnumConstants());
    }
    public static void guavaEnumDescCounted() throws Exception {
        kept = "" + Enum.EnumDesc.of(ClassDesc.of(SSP), "USER_DIR").resolveConstantDesc(MethodHandles.lookup());
    }
    public static void lang3ClassUtilsGetClassCounted() throws Exception {
        kept = Arrays.toString(ClassUtils.getClass(SSP).getEnumConstants());
    }
    public static void explicitLookupOrdinary() throws Exception {
        var loader = LibPropsProbe.class.getClassLoader();
        check(ClassUtils.getClass(loader, "java.lang.String") == String.class, "class lookup");
    }
    public static void explicitLookupEnum() throws Exception {
        kept = ClassUtils.getClass(LibPropsProbe.class.getClassLoader(), SSP);
    }
    public static void bulkOrdinary() {
        var classes = ClassUtils.convertClassNamesToClasses(List.of("java.lang.String", "missing.NoSuchClass"));
        check(classes.size() == 2 && classes.get(0) == String.class && classes.get(1) == null, "lookup slots");
    }
    // These calls require a property or class check even on the dispatch thread.
    // Only generated inline-only guards permit ordinary reflection and lookup.
    public static void guardedLibraryReflect() throws Exception {
        kept = SystemPropertyUtil.class.getMethod("get", String.class).invoke(null, "user.dir");
    }
    public static void bulkEnumReflect() throws Exception {
        kept = ClassUtils.class.getMethod("convertClassNamesToClasses", List.class)
                .invoke(null, List.of(SSP));
    }
    public static void guardedLibraryFind() throws Exception {
        kept = MethodHandles.lookup().findStatic(SystemPropertyUtil.class, "get",
                MethodType.methodType(String.class, String.class));
    }
    public static void guardedLibraryUnreflect() throws Exception {
        kept = MethodHandles.lookup().unreflect(
                ClassUtils.class.getMethod("convertClassNamesToClasses", List.class));
    }
    public static void bulkEnum() {
        var classes = ClassUtils.convertClassNamesToClasses(List.of("java.lang.String", SSP));
        kept = Arrays.toString(classes.get(1).getEnumConstants());
    }
    public static void bulkEnumArray() {
        var classes = ClassUtils.convertClassNamesToClasses(List.of("[L" + SSP + ";"));
        kept = Arrays.toString(classes.get(0).getComponentType().getEnumConstants());
    }
    public static class Platform extends SystemUtils {}
    public static class Hidden extends Platform { public static final String USER_DIR = new String("own"); }
    public static class Own {
        public static final ByteBufAllocator DEFAULT = io.netty.buffer.UnpooledByteBufAllocator.DEFAULT;
    }
    static void exactField(Class<?> owner, String name, Class<?> type, Object expected) throws Throwable {
        var lookup = MethodHandles.lookup();
        check(owner.getField(name).get(null) == expected, "reflect " + name);
        check(lookup.findStaticGetter(owner, name, type).invoke() == expected, "getter " + name);
        check(lookup.findStaticVarHandle(owner, name, type).get() == expected, "varhandle " + name);
    }
    public static void ordinaryFields() throws Throwable {
        exactField(SystemUtils.class, "OS_ARCH", String.class, SystemUtils.OS_ARCH);
        check(Hidden.USER_DIR.equals("own"), "hidden");
        exactField(Hidden.class, "USER_DIR", String.class, Hidden.USER_DIR);
    }
    public static void ordinaryAllocator() throws Throwable {
        check(Own.DEFAULT == io.netty.buffer.UnpooledByteBufAllocator.DEFAULT, "own");
        exactField(Own.class, "DEFAULT", ByteBufAllocator.class, Own.DEFAULT);
    }
    public static void inheritedField() { kept = Platform.USER_DIR; }
    public static void systemGetter() throws Throwable {
        kept = MethodHandles.lookup().findStaticGetter(SystemUtils.class, "USER_DIR", String.class).invoke();
    }
    public static void systemVarHandle() throws Throwable {
        kept = MethodHandles.lookup().findStaticVarHandle(Platform.class, "USER_DIR", String.class).get();
    }
    public static void allocatorGetter() throws Throwable {
        kept = MethodHandles.lookup().findStaticGetter(ByteBufAllocator.class, "DEFAULT", ByteBufAllocator.class).invoke();
    }
    public static void allocatorVarHandle() throws Throwable {
        kept = MethodHandles.lookup().findStaticVarHandle(AdaptiveByteBufAllocator.class, "DEFAULT", ByteBufAllocator.class).get();
    }
    // calls-r4 phase 1: netty's shared allocators are sized from Runtime#maxMemory once per JVM
    // (maxFastWritableBytes below read 524288 on Decaf's default heap, 300000 under lowmem).
    public static void nettyDefaultAllocatorCounted() {
        kept = ByteBufAllocator.DEFAULT.heapBuffer(300000).maxFastWritableBytes();
    }
    public static void nettyAdaptiveOwnerDefaultCounted() {
        kept = AdaptiveByteBufAllocator.DEFAULT.heapBuffer(300000).maxFastWritableBytes();
    }
    public static void nettyDefaultReflectCounted() throws Exception {
        kept = ByteBufAllocator.class.getField("DEFAULT").get(null).toString();
    }
    public static void nettyPooledDefaultCounted() {
        kept = PooledByteBufAllocator.DEFAULT.metric().numHeapArenas();
    }
    public static void nettyPooledArenasCounted() { kept = PooledByteBufAllocator.defaultNumHeapArena(); }
    // calls-r4 ruling 2: a write to a key night-config caches at class init counts.
    public static void nightconfigWriteCounted() {
        System.setProperty("nightconfig.accessDeniedRetryMaxTimes", "5");
    }
    // calls-r4 re-read, (a) audit: environment-dependent keys are (b3).
    public static void userLanguageCounted() { kept = System.getProperty("user.language"); }
    public static void nativeEncodingCounted() { kept = System.getProperty("native.encoding"); }
    public static void tmpdirCounted() { kept = System.getProperty("java.io.tmpdir"); }
    public static void lang3UserLanguageFieldCounted() { kept = SystemUtils.USER_LANGUAGE; }
    // calls-r4 re-read: CHM's remove(k, v) runs the caller value's equals (mod code).
    public static void propsRemoveModEqualsCounted() {
        System.setProperty("mymod.chm", "v");
        kept = System.getProperties().remove("mymod.chm", new ModValue());
    }
    // calls-r4 re-read, stock-launch condition 4: the (b1)/(b2) answers are a dedicated
    // server's. On the server they are exact; on a client launch each one counts.
    public static void serverStockModel() {
        check(System.getProperty("fabric.development") == null, "server fabric.development");
        check(System.getProperty("FabricMcEmu") == null, "server FabricMcEmu");
        check("/horizon/game".equals(System.getProperty("user.dir")), "server user.dir");
        check("true".equals(System.getProperty("log4j2.formatMsgNoLookups")), "server formatMsgNoLookups");
        check("UTF-8".equals(System.getProperty("file.encoding")), "server file.encoding");
    }
    public static void clientFabricDevelopmentCounted() { kept = System.getProperty("fabric.development"); }
    public static void clientUserDirCounted() { kept = System.getProperty("user.dir"); }
    public static void clientMcEmuCounted() { kept = System.getProperty("FabricMcEmu"); }
    // calls-r4 ruling 4: file.encoding is (b1) "UTF-8": the server's answer, counted on a client.
    public static void clientFileEncodingCounted() { kept = System.getProperty("file.encoding"); }
}
"#,
    )
    .unwrap();
    // calls-r4 ruling 1: a mod class whose own shape names StandardSystemProperty (here a field
    // type) is refused when it is defined, before any of its code runs.
    fs::write(
        src.join("SspHolder.java"),
        r#"package libprops;

import com.google.common.base.StandardSystemProperty;

public final class SspHolder {
    static StandardSystemProperty held;

    public static void touch() { LibPropsProbe.kept = "loaded"; }
}
"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(
        &["-cp", &cp],
        &[src.join("LibPropsProbe.java"), src.join("SspHolder.java")],
        &classes,
    );
    let holder = fs::read(classes.join("libprops/SspHolder.class")).unwrap();
    // Every class of LibPropsProbe, nested and anonymous ones included (`$ModValue`, the gson
    // `TypeToken` subclass `$1`): a class missing from the jar fails its first use.
    let mut probe_classes: Vec<(String, Vec<u8>)> = fs::read_dir(classes.join("libprops"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|f| f.starts_with("LibPropsProbe"))
        .map(|f| {
            let bytes = fs::read(classes.join("libprops").join(&f)).unwrap();
            (format!("libprops/{f}"), bytes)
        })
        .collect();
    probe_classes.sort();
    assert!(
        probe_classes
            .iter()
            .any(|(n, _)| n == "libprops/LibPropsProbe$1.class"),
        "{:?}",
        probe_classes.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );
    let probe_jar = |meta: String, extra: &[(&str, Vec<u8>)]| {
        let mut entries: Vec<(&str, Vec<u8>)> = vec![("fabric.mod.json", meta.into_bytes())];
        entries.extend(probe_classes.iter().map(|(n, b)| (n.as_str(), b.clone())));
        entries.extend(extra.iter().cloned());
        jar(&entries)
    };

    let make_jar = |name: &str| {
        let path = work.0.join(format!("libprops-{name}.jar"));
        let meta = format!(
            r#"{{"schemaVersion":1,"id":"libprops","version":"1.0.0","entrypoints":{{"main":["libprops.LibPropsProbe::{name}"]}}}}"#
        );
        fs::write(&path, probe_jar(meta, &[])).unwrap();
        path
    };

    // Compare direct, reflective and handle acquisition. Collect all failures so a
    // single revert identifies both clean leaks and over-counted ordinary fields.
    let mut failures = Vec::new();
    let bulk = "org/apache/commons/lang3/ClassUtils#convertClassNamesToClasses(Ljava/util/List;)Ljava/util/List;";
    let directory = "org/apache/commons/lang3/SystemUtils#USER_DIRLjava/lang/String;";
    let allocator = "io/netty/buffer/ByteBufAllocator#DEFAULTLio/netty/buffer/ByteBufAllocator;";
    for (entry, count, refusal) in [
        ("explicitLookupOrdinary", "", ""),
        (
            "explicitLookupEnum",
            "org/apache/commons/lang3/ClassUtils#getClass(Ljava/lang/ClassLoader;Ljava/lang/String;)Ljava/lang/Class;",
            "",
        ),
        ("bulkOrdinary", "", ""),
        ("ordinaryFields", "", ""),
        ("ordinaryAllocator", "", ""),
        ("bulkEnum", bulk, ""),
        ("bulkEnumArray", bulk, ""),
        (
            "guardedLibraryReflect",
            "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            "",
        ),
        (
            "bulkEnumReflect",
            "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            "",
        ),
        (
            "guardedLibraryFind",
            "",
            "io/netty/util/internal/SystemPropertyUtil#get(Ljava/lang/String;)Ljava/lang/String;",
        ),
        ("guardedLibraryUnreflect", "", bulk),
        (
            "inheritedField",
            "libprops/LibPropsProbe$Platform#USER_DIRLjava/lang/String;",
            "",
        ),
        ("systemGetter", "", directory),
        ("systemVarHandle", "", directory),
        ("allocatorGetter", "", allocator),
        ("allocatorVarHandle", "", allocator),
    ] {
        let report = launch(&inputs, "main", &[make_jar(entry)]);
        let counts = counted(&report);
        let valid = if !count.is_empty() {
            report["verdict"] != "ran-clean" && counts == BTreeMap::from([(count.to_string(), 1)])
        } else if !refusal.is_empty() {
            report["verdict"] == "refused"
                && counts.is_empty()
                && report["bridge_refusals"].to_string().contains(refusal)
        } else {
            report["verdict"] == "ran-clean" && counts.is_empty()
        };
        if !valid {
            failures.push(format!(
                "{entry} {} {counts:?} {} {}",
                report["verdict"], report["bridge_refusals"], report["reason"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    // 1. Positive (B1 + P1): intrinsic agreement + write-through visibility across Log4j & lang3.
    let ok_jar = make_jar("writeThroughAndIntrinsicMatch");
    let rep = launch(&inputs, "main", &[ok_jar]);
    assert_eq!(rep["verdict"], "ran-clean", "{rep}");
    assert_eq!(counted(&rep), BTreeMap::new(), "{rep}");

    // 2. Positive (B1 isolation): a second launch sees none of the first launch's write-through keys.
    let clean_jar = make_jar("verifyCrossLaunchClean");
    let rep2 = launch(&inputs, "main", &[clean_jar]);
    assert_eq!(rep2["verdict"], "ran-clean", "{rep2}");
    assert_eq!(counted(&rep2), BTreeMap::new(), "{rep2}");

    // 3. Negative (P1 + B1): every launch-dependent library read and Netty SystemPropertyUtil counts.
    for (entry, expected_key) in [
        (
            "guavaClassPathCounted",
            "com/google/common/base/StandardSystemProperty#JAVA_CLASS_PATHLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaUserDirCounted",
            "com/google/common/base/StandardSystemProperty#USER_DIRLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "lang3UserDirFieldCounted",
            "org/apache/commons/lang3/SystemUtils#USER_DIRLjava/lang/String;",
        ),
        (
            "lang3ClassPathFieldCounted",
            "org/apache/commons/lang3/SystemUtils#JAVA_CLASS_PATHLjava/lang/String;",
        ),
        (
            "lang3VmInfoFieldCounted",
            "org/apache/commons/lang3/SystemUtils#JAVA_VM_INFOLjava/lang/String;",
        ),
        (
            "lang3UserTimezoneFieldCounted",
            "org/apache/commons/lang3/SystemUtils#USER_TIMEZONELjava/lang/String;",
        ),
        (
            "lang3UserDirReflectCounted",
            "java/lang/reflect/Field#get(Ljava/lang/Object;)Ljava/lang/Object;",
        ),
        (
            "lang3GetUserDirCounted",
            "org/apache/commons/lang3/SystemUtils#getUserDir()Ljava/io/File;",
        ),
        (
            "lang3PropsGetUserDirCounted",
            "org/apache/commons/lang3/SystemProperties#getUserDir()Ljava/lang/String;",
        ),
        (
            "lang3PropsGetVmInfoCounted",
            "org/apache/commons/lang3/SystemProperties#getJavaVmInfo()Ljava/lang/String;",
        ),
        (
            "lang3PropsGetStdOutEncCounted",
            "org/apache/commons/lang3/SystemProperties#getStdOutEncoding()Ljava/lang/String;",
        ),
        (
            "lang3PropsGetUserTzCounted",
            "org/apache/commons/lang3/SystemProperties#getUserTimezone()Ljava/lang/String;",
        ),
        (
            "lang3PropsGetClassPathCounted",
            "org/apache/commons/lang3/SystemProperties#getProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "log4jDecafCacheCounted",
            "org/apache/logging/log4j/util/PropertiesUtil#getStringProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "log4jFormatMsgCounted",
            "org/apache/logging/log4j/util/PropertiesUtil#getStringProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "log4jUpperPrefixCounted",
            "org/apache/logging/log4j/util/PropertiesUtil#getStringProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "nettyMaxOrderCounted",
            "io/netty/util/internal/SystemPropertyUtil#get(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "nettyClassPathCounted",
            "io/netty/util/internal/SystemPropertyUtil#get(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "slf4jClassPathCounted",
            "org/slf4j/helpers/Util#safeGetSystemProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "slf4jUserDirCounted",
            "org/slf4j/helpers/Util#safeGetSystemProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "log4jHostEnvPathCounted",
            "org/apache/logging/log4j/util/PropertiesUtil#getStringProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "log4jAsyncLoggerTokenCounted",
            "org/apache/logging/log4j/util/PropertiesUtil#getStringProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "log4jLegacyTokenCounted",
            "org/apache/logging/log4j/util/PropertiesUtil#getStringProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "guavaConcatUserDirCounted",
            "com/google/common/base/StandardSystemProperty#USER_DIRLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaValueOfClassPathCounted",
            "com/google/common/base/StandardSystemProperty#JAVA_CLASS_PATHLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaStringBuilderUserDirCounted",
            "com/google/common/base/StandardSystemProperty#USER_DIRLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaObjectToStringUserDirCounted",
            "com/google/common/base/StandardSystemProperty#USER_DIRLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaObjectsToStringClassPathCounted",
            "com/google/common/base/StandardSystemProperty#JAVA_CLASS_PATHLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "lang3DurationUtilsPropCounted",
            "org/apache/commons/lang3/time/DurationUtils#getMillis(Ljava/lang/String;J)Ljava/time/Duration;",
        ),
        (
            "guavaUserDirKeyCounted",
            "com/google/common/base/StandardSystemProperty#USER_DIRLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaFormatUserDirCounted",
            "com/google/common/base/StandardSystemProperty#USER_DIRLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaListOfClassPathCounted",
            "com/google/common/base/StandardSystemProperty#JAVA_CLASS_PATHLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaTmpdirConstantCounted",
            "com/google/common/base/StandardSystemProperty#JAVA_IO_TMPDIRLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaOsArchValueCounted",
            "com/google/common/base/StandardSystemProperty#OS_ARCHLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaJavaVersionConcatCounted",
            "com/google/common/base/StandardSystemProperty#JAVA_VERSIONLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaOsArchDeclaringClassCounted",
            "com/google/common/base/StandardSystemProperty#OS_ARCHLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "userLanguageCounted",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "nativeEncodingCounted",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "tmpdirCounted",
            "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "lang3UserLanguageFieldCounted",
            "org/apache/commons/lang3/SystemUtils#USER_LANGUAGELjava/lang/String;",
        ),
    ] {
        let j = make_jar(entry);
        let rep = launch(&inputs, "main", &[j]);
        assert_eq!(rep["verdict"], "refused", "{entry}: {rep}");
        assert!(
            counted(&rep).contains_key(expected_key),
            "{entry}: expected {expected_key} in {:?}",
            counted(&rep)
        );
    }

    // Counted calls whose placeholder the probe never uses: not ran-clean, and the count is
    // the member's. (values()/valueOf hand over (b) constants; remove(k, v) would run the
    // mod value's equals under ConcurrentHashMap.)
    for (entry, expected_key) in [
        (
            "guavaValuesArraysToStringCounted",
            "com/google/common/base/StandardSystemProperty#values()[Lcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "guavaValueOfUserDirCounted",
            "com/google/common/base/StandardSystemProperty#valueOf(Ljava/lang/String;)Lcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "propsRemoveModEqualsCounted",
            "java/util/Properties#remove(Ljava/lang/Object;Ljava/lang/Object;)Z",
        ),
        // calls-r4 ruling 1: every by-name route to the class (or its array class) counts.
        (
            "guavaForNameCounted",
            "java/lang/Class#forName(Ljava/lang/String;)Ljava/lang/Class;",
        ),
        (
            "guavaForNameArrayCounted",
            "java/lang/Class#forName(Ljava/lang/String;)Ljava/lang/Class;",
        ),
        (
            "guavaLoadClassCounted",
            "java/lang/ClassLoader#loadClass(Ljava/lang/String;)Ljava/lang/Class;",
        ),
        (
            "guavaLookupFindClassCounted",
            "java/lang/invoke/MethodHandles$Lookup#findClass(Ljava/lang/String;)Ljava/lang/Class;",
        ),
        (
            "guavaMethodTypeCounted",
            "java/lang/invoke/MethodType#fromMethodDescriptorString(Ljava/lang/String;Ljava/lang/ClassLoader;)Ljava/lang/invoke/MethodType;",
        ),
        (
            "guavaClassDescCounted",
            "java/lang/constant/ClassDesc#resolveConstantDesc(Ljava/lang/invoke/MethodHandles$Lookup;)Ljava/lang/Class;",
        ),
        (
            "guavaEnumDescCounted",
            "java/lang/Enum$EnumDesc#resolveConstantDesc(Ljava/lang/invoke/MethodHandles$Lookup;)Ljava/lang/Enum;",
        ),
        (
            "lang3ClassUtilsGetClassCounted",
            "org/apache/commons/lang3/ClassUtils#getClass(Ljava/lang/String;)Ljava/lang/Class;",
        ),
        // calls-r4 phase 1: netty's maxMemory-sized shared allocators count where mod code takes them.
        (
            "nettyDefaultAllocatorCounted",
            "io/netty/buffer/ByteBufAllocator#DEFAULTLio/netty/buffer/ByteBufAllocator;",
        ),
        (
            "nettyAdaptiveOwnerDefaultCounted",
            "io/netty/buffer/AdaptiveByteBufAllocator#DEFAULTLio/netty/buffer/ByteBufAllocator;",
        ),
        (
            "nettyDefaultReflectCounted",
            "java/lang/reflect/Field#get(Ljava/lang/Object;)Ljava/lang/Object;",
        ),
        (
            "nettyPooledDefaultCounted",
            "io/netty/buffer/PooledByteBufAllocator#DEFAULTLio/netty/buffer/PooledByteBufAllocator;",
        ),
        (
            "nettyPooledArenasCounted",
            "io/netty/buffer/PooledByteBufAllocator#defaultNumHeapArena()I",
        ),
        // calls-r4 ruling 2: night-config caches this key at class init; a write counts.
        (
            "nightconfigWriteCounted",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        ),
    ] {
        let j = make_jar(entry);
        let rep = launch(&inputs, "main", &[j]);
        assert_ne!(rep["verdict"], "ran-clean", "{entry}: {rep}");
        assert!(
            counted(&rep).contains_key(expected_key),
            "{entry}: expected {expected_key} in {:?}",
            counted(&rep)
        );
    }

    // Stock-launch condition 4: exact on the dedicated server, counted on a client launch.
    let server = launch(&inputs, "main", &[make_jar("serverStockModel")]);
    assert_eq!(server["verdict"], "ran-clean", "{server}");
    assert_eq!(counted(&server), BTreeMap::new(), "{server}");
    for entry in [
        "clientFabricDevelopmentCounted",
        "clientUserDirCounted",
        "clientMcEmuCounted",
        "clientFileEncodingCounted",
    ] {
        let rep = launch(&inputs, "main-client", &[make_jar(entry)]);
        assert_eq!(rep["verdict"], "refused", "{entry}: {rep}");
        assert!(
            counted(&rep)
                .contains_key("java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;"),
            "{entry}: {:?}",
            counted(&rep)
        );
    }

    // calls-r4 ruling 1: a class literal of StandardSystemProperty or its array type refuses
    // where mod code loads it (no count: the refusal names the constant).
    for entry in [
        "guavaClassLiteralGetFieldRefused",
        "guavaClassLiteralEnumConstantsRefused",
        "guavaArrayClassLiteralRefused",
    ] {
        let rep = launch(&inputs, "main", &[make_jar(entry)]);
        assert_eq!(rep["verdict"], "refused", "{entry}: {rep}");
        assert!(
            rep["bridge_refusals"]
                .to_string()
                .contains("class constant com/google/common/base/StandardSystemProperty"),
            "{entry}: {rep}"
        );
    }
    let holder_jar = work.0.join("libprops-holder.jar");
    fs::write(
        &holder_jar,
        probe_jar(
            r#"{"schemaVersion":1,"id":"libprops","version":"1.0.0","entrypoints":{"main":["libprops.SspHolder::touch"]}}"#.to_owned(),
            &[("libprops/SspHolder.class", holder)],
        ),
    )
    .unwrap();
    let holder_rep = launch(&inputs, "main", &[holder_jar]);
    assert_eq!(holder_rep["verdict"], "refused", "{holder_rep}");
    assert!(
        holder_rep["bridge_refusals"].to_string().contains(
            "libprops/SspHolder names com/google/common/base/StandardSystemProperty (field held)"
        ),
        "{holder_rep}"
    );

    // Primitive boolean return from SLF4J Util.safeGetBooleanSystemProperty counts (hollow).
    let slf4j_bool = make_jar("slf4jHeadlessBoolCounted");
    let slf4j_bool_rep = launch(&inputs, "main", &[slf4j_bool]);
    assert_eq!(slf4j_bool_rep["verdict"], "ran-hollow", "{slf4j_bool_rep}");
    assert!(
        counted(&slf4j_bool_rep).contains_key(
            "org/slf4j/helpers/Util#safeGetBooleanSystemProperty(Ljava/lang/String;)Z"
        ),
        "slf4jHeadlessBoolCounted: {:?}",
        counted(&slf4j_bool_rep)
    );
}

/// calls-r4 ruling 4: `file.encoding` answers `"UTF-8"` (JEP 400), so a host JVM whose
/// default charset is not UTF-8 (started with `-Dfile.encoding=COMPAT` under a C locale) refuses
/// the session at open, naming the flag: mod code's `new String(bytes)` would otherwise decode
/// with a charset that disagrees with the property it was just told.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_host_jvm_with_a_non_utf8_default_charset_refuses_at_open() {
    let Some(inputs) = inputs() else { return };
    let work = work("host-charset");
    let src = work.0.join("src/enc/EncProbe.java");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(
        &src,
        r#"package enc;

public final class EncProbe {
    public static Object kept;

    public static void run() { kept = new String(new byte[] {(byte) 0xC3, (byte) 0xA9}); }
}
"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(&[], &[src], &classes);
    let enc_jar = work.0.join("enc.jar");
    fs::write(
        &enc_jar,
        jar(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"enc_probe","version":"1.0.0","entrypoints":{"main":["enc.EncProbe::run"]}}"#.to_vec(),
            ),
            (
                "enc/EncProbe.class",
                fs::read(classes.join("enc/EncProbe.class")).unwrap(),
            ),
        ]),
    )
    .unwrap();

    // Control: the same jar on a UTF-8 host runs clean.
    let ok = launch(&inputs, "main", std::slice::from_ref(&enc_jar));
    assert_eq!(ok["verdict"], "ran-clean", "{ok}");

    let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .args(["run", "--kind", "main", "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .arg(&enc_jar)
        .env("JAVA_TOOL_OPTIONS", "-Dfile.encoding=COMPAT")
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    // The embedded JVM did see the flag (else this test proves nothing).
    assert!(text.contains("Picked up JAVA_TOOL_OPTIONS"), "{text}");
    assert!(
        text.contains("not UTF-8 (started with -Dfile.encoding=COMPAT"),
        "{text}"
    );
    let report = out
        .stdout
        .split(|&b| b == b'\n')
        .rev()
        .find_map(|line| serde_json::from_slice::<Value>(line).ok());
    if let Some(report) = report {
        assert_ne!(report["verdict"], "ran-clean", "{report}");
    } else {
        assert!(!out.status.success(), "{text}");
    }
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn particle_holder_registration_preserves_java_identity_after_collection() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("particle-holder");
    let src = work.0.join("src/probe/ParticleProbe.java");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(
        &src,
        r#"package probe;

import java.lang.ref.WeakReference;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Holder;
import net.minecraft.core.Registry;
import net.minecraft.core.particles.SimpleParticleType;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;

public class ParticleProbe implements ModInitializer {
    static final class Particle extends SimpleParticleType {
        Particle() { super(false); }
    }

    static Holder<?> first, second;
    static volatile Object pressure;

    static WeakReference<?>[] register() {
        Particle one = new Particle();
        Particle two = new Particle();
        first = Registry.registerForHolder(BuiltInRegistries.PARTICLE_TYPE,
            Identifier.fromNamespaceAndPath("probe", "one"), one);
        second = Registry.registerForHolder(BuiltInRegistries.PARTICLE_TYPE,
            ResourceKey.create(Registries.PARTICLE_TYPE, Identifier.fromNamespaceAndPath("probe", "two")), two);
        return new WeakReference<?>[] { new WeakReference<>(one), new WeakReference<>(two),
            new WeakReference<>(new Particle()) };
    }

    public void onInitialize() {
        var refs = register();
        for (int i = 0; refs[2].get() != null; i++) {
            if (i == 1_000_000) throw new AssertionError("unregistered object never collected");
            pressure = new byte[1 << 16];
        }
        pressure = null;
        Object one = refs[0].get(), two = refs[1].get();
        if (one == null || two == null || one == two || first.value() != one || second.value() != two)
            throw new AssertionError("holder lost its original registration");
    }
}
"#,
    ).unwrap();
    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let cp = format!("{}:{}", inputs.cp, inputs.loader.display());
    javac(&["-cp", &cp], &[src], &classes);
    let path = work.0.join("particle.jar");
    fs::write(&path, jar(&[
        ("fabric.mod.json", br#"{"schemaVersion":1,"id":"particle_probe","version":"1.0.0","entrypoints":{"main":["probe.ParticleProbe"]}}"#.to_vec()),
        ("probe/ParticleProbe.class", fs::read(classes.join("probe/ParticleProbe.class")).unwrap()),
        ("probe/ParticleProbe$Particle.class", fs::read(classes.join("probe/ParticleProbe$Particle.class")).unwrap()),
    ])).unwrap();
    let rep = launch(&inputs, "main", &[path]);
    assert_eq!(rep["failed"], serde_json::json!([]), "{rep}");
    assert_eq!(rep["bridge_refusals"], serde_json::json!([]), "{rep}");
    assert_eq!(
        counted(&rep),
        BTreeMap::from([(
            "net/minecraft/core/particles/SimpleParticleType#<init>(Z)V".into(),
            3
        )]),
        "{rep}"
    );
    assert_eq!(
        rep["registrations"],
        serde_json::json!([
            {"registry":"minecraft:particle_type", "id":"probe:one", "type":null, "typed":false},
            {"registry":"minecraft:particle_type", "id":"probe:two", "type":null, "typed":false},
        ]),
        "{rep}"
    );
}

/// How a `Vec3` probe's jar is built, beside its `probe.Main`.
#[derive(Default)]
struct Vec3Probe<'a> {
    /// `(name, source)` of the Mixins `probe.mixins.json` lists, in package `probe.mixin`.
    mixins: &'a [(&'a str, &'a str)],
    /// The bytes of a `nl/enjarai/cicada/mixin/Vec3dMixin.class`, selected by Cicada's own config.
    cicada: Option<Vec<u8>>,
    /// The jar's class tweaker.
    tweaker: Option<&'a str>,
    /// Class files of the jar, by entry name. The probe compiles against them too.
    classes: &'a [(String, Vec<u8>)],
    /// `(path, text)` of more sources of the jar.
    sources: &'a [(&'a str, &'a str)],
    /// Launch as a client with these flags, not `--kind main`.
    client: Option<&'a [&'a str]>,
}

/// The launch's report for a mod whose main entrypoint runs `body`, with `members` beside it.
///
/// The probe compiles against a `Vec3` as a mod's build sees it with Cicada's interface injection
/// and a tweaker that drops `final`; at run time it meets the shim.
fn vec3_probe(inputs: &Inputs, tag: &str, members: &str, body: &str, with: &Vec3Probe) -> Value {
    const DUCK: &str = "nl/enjarai/cicada/util/duck/ConvertibleVec3d";
    let work = work(&format!("vec3-{tag}"));
    let write = |path: &str, text: &str| {
        let file = work.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        file
    };
    let stubs = work.0.join("stubs");
    javac(
        &["-cp", &inputs.cp],
        &[
            write(
                &format!("stub-src/{DUCK}.java"),
                "package nl.enjarai.cicada.util.duck;
public interface ConvertibleVec3d {
    default org.joml.Vector3d toVector3d() { throw new UnsupportedOperationException(); }
    default net.minecraft.world.phys.Vec3 fromVector3d(org.joml.Vector3dc from) {
        throw new UnsupportedOperationException();
    }
}
",
            ),
            write(
                "stub-src/net/minecraft/world/phys/Vec3.java",
                "package net.minecraft.world.phys;
public class Vec3 implements nl.enjarai.cicada.util.duck.ConvertibleVec3d {
    public double x, y, z;
    public Vec3(double x, double y, double z) {}
    public Vec3(org.joml.Vector3fc from) {}
    public final double x() { return 0; }
    public final double y() { return 0; }
    public final double z() { return 0; }
    public double length() { return 0; }
}
",
            ),
        ],
        &stubs,
    );
    let main = write(
        "src/probe/Main.java",
        &r#"package probe;
import java.util.*;
import net.minecraft.core.Direction;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.*;
import nl.enjarai.cicada.util.duck.ConvertibleVec3d;
import org.joml.*;
public class Main implements net.fabricmc.api.ModInitializer {
    static void same(double want, double got) {
        if (Double.doubleToRawLongBits(want) != Double.doubleToRawLongBits(got))
            throw new AssertionError("want " + want + ", got " + got);
    }
    /** A read that must not come back. */
    static void lost(Vec3 v) { throw new AssertionError("leaked " + v.x); }
    MEMBERS
    public void onInitialize() { BODY }
}
"#
        .replace("MEMBERS", members)
        .replace("BODY", body),
    );
    let mut sources = vec![main];
    for (path, text) in with.sources {
        sources.push(write(&format!("src/{path}"), text));
    }
    let given = work.0.join("given");
    for (name, bytes) in with.classes {
        let file = given.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    for (name, source) in with.mixins {
        sources.push(write(
            &format!("src/probe/mixin/{name}.java"),
            &format!(
                "package probe.mixin;\nimport net.minecraft.world.phys.Vec3;\n\
                 import org.spongepowered.asm.mixin.*;\nimport org.spongepowered.asm.mixin.gen.*;\n\
                 {source}\n"
            ),
        ));
    }
    let classes = work.0.join("classes");
    let cp = format!(
        "{}:{}:{}:{}",
        stubs.display(),
        given.display(),
        inputs.cp,
        inputs.loader.display()
    );
    javac(&["-proc:none", "-cp", &cp], &sources, &classes);

    let config = |package: &str, mixins: &[&str]| {
        serde_json::json!({
            "required": true, "package": package, "compatibilityLevel": "JAVA_17",
            "mixins": mixins,
        })
        .to_string()
        .into_bytes()
    };
    let mut configs = Vec::new();
    let mut entries: Vec<(String, Vec<u8>)> = vec![(
        format!("{DUCK}.class"),
        fs::read(stubs.join(format!("{DUCK}.class"))).unwrap(),
    )];
    entries.extend(with.classes.iter().cloned());
    if !with.mixins.is_empty() {
        let names: Vec<&str> = with.mixins.iter().map(|(name, _)| *name).collect();
        configs.push("probe.mixins.json");
        entries.push(("probe.mixins.json".into(), config("probe.mixin", &names)));
    }
    if let Some(cicada) = &with.cicada {
        configs.push("cicada.mixins.json");
        entries.push((
            "cicada.mixins.json".into(),
            config("nl.enjarai.cicada.mixin", &["Vec3dMixin"]),
        ));
        entries.push((
            "nl/enjarai/cicada/mixin/Vec3dMixin.class".into(),
            cicada.clone(),
        ));
    }
    // Added by the mod itself while it runs.
    entries.push(("late.mixins.json".into(), config("probe.late", &[])));
    let mut meta = serde_json::json!({
        "schemaVersion": 1, "id": "vec3_probe", "version": "1.0.0",
        "entrypoints": {"main": ["probe.Main"]}, "mixins": configs,
    });
    if let Some(tweaker) = with.tweaker {
        meta["accessWidener"] = "probe.tweaker".into();
        entries.push(("probe.tweaker".into(), tweaker.as_bytes().to_vec()));
    }
    entries.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
    let mut folders = vec![classes.clone()];
    while let Some(folder) = folders.pop() {
        for file in fs::read_dir(folder).unwrap() {
            let file = file.unwrap().path();
            if file.is_dir() {
                folders.push(file);
            } else {
                let name = file.strip_prefix(&classes).unwrap().to_str().unwrap();
                entries.push((name.to_owned(), fs::read(&file).unwrap()));
            }
        }
    }
    let entries: Vec<(&str, Vec<u8>)> = entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect();
    let path = work.0.join("probe.jar");
    fs::write(&path, jar(&entries)).unwrap();
    let Some(flags) = with.client else {
        return launch(inputs, "main", &[path]);
    };
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .args(["run", "--kind", "fabric-client", "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .args(flags)
        .arg(path);
    report_of(command)
}

const VEC3_NEW: &str = "net/minecraft/world/phys/Vec3#<init>(DDD)V";

/// The probe ran to its end, and nothing about a `Vec3` was counted.
fn assert_vec3_known(what: &str, rep: &Value) {
    assert_eq!(rep["failed"], serde_json::json!([]), "{what}: {rep}");
    let calls = counted(rep);
    assert!(
        !calls.keys().any(|call| call.contains("world/phys/Vec3#")),
        "{what}: {calls:?}"
    );
}

/// The probe stopped at a read of `axis`: counted once, refused, and no number came out.
fn assert_vec3_unknown(what: &str, rep: &Value, axis: &str) {
    let opaque = format!("counted opaque result: net/minecraft/world/phys/Vec3#{axis}D");
    assert_vec3_unknown_after(what, rep, axis, &opaque);
}

/// [`assert_vec3_unknown`] where the launch reports `failure`: a refusal the mod caught before the
/// read is the one its stage fails with.
fn assert_vec3_unknown_after(what: &str, rep: &Value, axis: &str, failure: &str) {
    let calls = counted(rep);
    for field in ["x", "y", "z"] {
        assert_eq!(
            calls.get(&format!("net/minecraft/world/phys/Vec3#{field}D")),
            (field == axis).then_some(&1),
            "{what}: {rep}"
        );
    }
    let failures = rep["failed"].as_array().unwrap();
    assert_eq!(failures.len(), 1, "{what}: {rep}");
    assert!(
        failures[0].as_str().unwrap().contains(failure),
        "{what}: {rep}"
    );
    assert!(!rep.to_string().contains("leaked"), "{what}: {rep}");
}

/// When a mod thread's counted call or refusal comes is chance, so it takes a `Vec3`'s numbers only
/// where it may have changed them, and the report then says that the next launch may differ.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_mod_threads_calls_do_not_silently_decide_what_a_vec3_holds() {
    let Some(inputs) = inputs() else { return };
    // Joined, so each case has one order here. A real mod's thread may run on either side.
    const THREAD: &str = r#"
        interface Work { void run() throws Throwable; }
        static double sink;
        static void quiet(Work work) { try { work.run(); } catch (Throwable refused) {} }
        static void thread(Work work) {
            Thread t = new Thread(() -> quiet(work));
            t.start();
            try { t.join(); } catch (InterruptedException e) { throw new AssertionError(e); }
        }
    "#;
    let run = |tag: &str, body: &str| {
        let body = format!("Vec3 v = new Vec3(1, 2, 3); {body}");
        vec3_probe(&inputs, tag, THREAD, &body, &Vec3Probe::default())
    };
    let rows = |rep: &Value| rep["timing_dependent"].as_array().unwrap().clone();
    let lost = |tag: &str, rep: &Value| {
        let reads = counted(rep);
        let reads = reads.get("net/minecraft/world/phys/Vec3#xD");
        assert_eq!(reads, Some(&1), "{tag}: {rep}");
        assert!(!rep.to_string().contains("leaked"), "{tag}: {rep}");
    };
    // A counted call that runs no mod code and has no operand reaches no `Vec3`.
    let inert = "sink = java.lang.Math.random()";
    let rep = run(
        "thread-inert",
        &format!("thread(() -> {inert}); same(1, v.x); same(3, v.z());"),
    );
    assert_vec3_known("inert", &rep);
    assert_eq!(counted(&rep).get("java/lang/Math#random()D"), Some(&1));
    assert_eq!(rows(&rep), Vec::<Value>::new(), "{rep}");

    let refusal = "new java.net.Socket(\"name.invalid\", 1)";
    for (tag, body, because) in [
        // What the refused constructor would have done is unknown.
        (
            "refusal",
            format!("thread(() -> {refusal}); lost(v);"),
            "java/net/Socket#<init>(Ljava/lang/String;I)V",
        ),
        // A game call no thread may make, on the `Vec3` itself.
        (
            "reached",
            "thread(() -> v.length()); lost(v);".into(),
            "bridge call from mod thread",
        ),
        // Text can name a class of the mod's, which would run.
        (
            "text",
            "thread(() -> ResourceBundle.getBundle(\"probe.None\")); lost(v);".into(),
            "java/util/ResourceBundle#getBundle(Ljava/lang/String;)Ljava/util/ResourceBundle;",
        ),
        // The made-up number may be in any later `Vec3`.
        (
            "number",
            "thread(() -> sink = java.lang.Math.random()); same(1, v.x); lost(new Vec3(sink, 1, 1));".into(),
            "java/lang/Math#random()D",
        ),
    ] {
        let rep = run(&format!("thread-{tag}"), &body);
        lost(tag, &rep);
        let rows = rows(&rep);
        assert_eq!(rows.len(), 1, "{tag}: {rep}");
        let first = if tag == "number" { VEC3_NEW } else { "net/minecraft/world/phys/Vec3#xD" };
        assert_eq!(rows[0]["lost"], first, "{tag}: {rep}");
        assert_eq!(rows[0]["by"], "main probe.Main", "{tag}: {rep}");
        let event = rows[0]["because_of"].as_str().unwrap();
        assert!(
            event.contains(because) && event.contains("mod-thread vec3_probe (main)"),
            "{tag}: {event}"
        );
    }
    // The same calls on the dispatch thread come at one place in every launch.
    for (tag, body) in [
        ("inert", format!("quiet(() -> {inert}); lost(v);")),
        ("refusal", format!("quiet(() -> {refusal}); lost(v);")),
        (
            "both",
            format!("thread(() -> {refusal}); quiet(() -> {refusal}); lost(v);"),
        ),
    ] {
        let rep = run(&format!("dispatch-{tag}"), &body);
        lost(tag, &rep);
        assert_eq!(rows(&rep), Vec::<Value>::new(), "{tag}: {rep}");
    }
}

/// A library of the game opens its connections in its own code, which Decaf does not rewrite, so
/// the call into it is what counts (`docs/hotspot/sandbox.md`, "Host names").
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_librarys_way_to_the_network_is_counted_at_the_call_into_it() {
    let Some(inputs) = inputs() else { return };
    const TRY: &str = r#"
        interface Work { void run() throws Throwable; }
        static void quiet(Work work) {
            try { work.run(); } catch (Error refused) {}
            catch (Throwable ran) { throw new AssertionError("ran", ran); }
        }
        static final java.net.URI AT = java.net.URI.create("http://192.0.2.1/x");
    "#;
    let ways = [
        (
            "org.apache.commons.io.IOUtils.toString(AT, \"UTF-8\")",
            "org/apache/commons/io/IOUtils#toString(Ljava/net/URI;Ljava/lang/String;)",
        ),
        (
            "org.apache.commons.io.IOUtils.toByteArray(AT.toURL())",
            "org/apache/commons/io/IOUtils#toByteArray(Ljava/net/URL;)",
        ),
        (
            "org.apache.commons.io.FileUtils.copyURLToFile(AT.toURL(), new java.io.File(\"x\"))",
            "org/apache/commons/io/FileUtils#copyURLToFile(",
        ),
        (
            "com.google.common.io.Resources.toByteArray(AT.toURL())",
            "com/google/common/io/Resources#toByteArray(",
        ),
        (
            "new io.netty.bootstrap.Bootstrap()",
            "io/netty/bootstrap/Bootstrap#<init>()V",
        ),
    ];
    let body: String = ways
        .iter()
        .map(|(call, _)| format!("quiet(() -> {call});"))
        .collect();
    let rep = vec3_probe(&inputs, "libraries", TRY, &body, &Vec3Probe::default());
    let seen = format!("{} {}", rep["unknown_host_calls"], rep["bridge_refusals"]);
    for (call, key) in ways {
        assert!(seen.contains(key), "{call}: {rep}");
    }
    assert!(!rep["failed"].to_string().contains("ran"), "{rep}");
}

/// Cicada's Mixin on `Vec3`, the very class file.
fn cicada_vec3_mixin() -> Vec<u8> {
    // Binary mod fixtures are local test inputs. Source-only builds can still check this test.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/vec3/cicada_0_15_3_Vec3dMixin.hex");
    let digits: String = fs::read_to_string(&fixture)
        .unwrap_or_else(|e| {
            panic!(
                "missing or unreadable local fixture {}: {e}",
                fixture.display()
            )
        })
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap())
        .collect()
}

/// CobbleFurnies 26.3's `ShapeUtil.rotateShape`, and boxes it turns. The expected sides are those
/// of the real 26.3 classes: `1.0 - side` and the sides themselves, all exact sixteenths.
const VEC3_ROTATE: &str = r#"
    static Vec3 turn(Vec3 v, Direction direction) {
        double cos = 1, sin = 0;
        switch (direction) {
            case SOUTH: cos = -1; sin = 0; break;
            case WEST: cos = 0; sin = 1; break;
            case EAST: cos = 0; sin = -1; break;
            default:
        }
        double x = v.x * cos + v.z * sin;
        double y = v.y;
        double z = v.z * cos - v.x * sin;
        return new Vec3(x, y, z);
    }
    static VoxelShape turn(VoxelShape shape, Direction direction) {
        var turned = new java.util.concurrent.atomic.AtomicReference<VoxelShape>(Shapes.empty());
        shape.forAllBoxes((x0, y0, z0, x1, y1, z1) -> {
            Vec3 a = turn(new Vec3(x0 - 0.5, y0 - 0.5, z0 - 0.5), direction);
            Vec3 b = turn(new Vec3(x1 - 0.5, y1 - 0.5, z1 - 0.5), direction);
            turned.set(Shapes.or(turned.get(), Shapes.create(
                    0.5 + java.lang.Math.min(a.x, b.x), 0.5 + java.lang.Math.min(a.y, b.y), 0.5 + java.lang.Math.min(a.z, b.z),
                    0.5 + java.lang.Math.max(a.x, b.x), 0.5 + java.lang.Math.max(a.y, b.y), 0.5 + java.lang.Math.max(a.z, b.z))));
        });
        return turned.get();
    }
    static void check(VoxelShape shape, Direction direction, double... want) {
        VoxelShape turned = turn(shape, direction);
        if (turned.isEmpty()) throw new AssertionError(direction + ": the shape is gone");
        double inf = Double.POSITIVE_INFINITY;
        double[] got = {inf, inf, inf, -inf, -inf, -inf};
        turned.forAllBoxes((x0, y0, z0, x1, y1, z1) -> {
            double[] box = {x0, y0, z0, x1, y1, z1};
            for (int i = 0; i < 6; i++)
                got[i] = i < 3 ? java.lang.Math.min(got[i], box[i]) : java.lang.Math.max(got[i], box[i]);
        });
        for (int i = 0; i < 6; i++) if (want[i] != got[i])
            throw new AssertionError(direction + ": " + Arrays.toString(got));
    }
    static void rotate() {
        VoxelShape tank = Block.box(2, 9, 10, 14, 18, 16);
        check(tank, Direction.NORTH, 0.125, 0.5625, 0.625, 0.875, 1.125, 1);
        check(tank, Direction.EAST, 0, 0.5625, 0.125, 0.375, 1.125, 0.875);
        check(tank, Direction.SOUTH, 0.125, 0.5625, 0, 0.875, 1.125, 0.375);
        check(tank, Direction.WEST, 0.625, 0.5625, 0.125, 1, 1.125, 0.875);
        VoxelShape both = Shapes.or(tank, Block.box(11, 6, 0, 15, 9, 11));
        check(both, Direction.EAST, 0, 0.375, 0.125, 1, 1.125, 0.9375);
        check(both, Direction.SOUTH, 0.0625, 0.375, 0, 0.875, 1.125, 1);
        check(both, Direction.WEST, 0, 0.375, 0.0625, 1, 1.125, 0.875);
    }
"#;

/// A mod that turns a shape through `Vec3` corners gets the boxes the game gives, with Cicada's
/// Mixin on `Vec3` in the pack and without it.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_shape_rotated_through_vec3_corners_keeps_its_exact_bounds() {
    let Some(inputs) = inputs() else {
        return;
    };
    let read = "@Mixin(Vec3.class) public interface ReadX { @Accessor(\"x\") double readX(); }";
    for (what, with) in [
        ("no Mixin", Vec3Probe::default()),
        (
            "Cicada",
            Vec3Probe {
                cicada: Some(cicada_vec3_mixin()),
                ..Default::default()
            },
        ),
        (
            "a getter",
            Vec3Probe {
                mixins: &[("ReadX", read)],
                ..Default::default()
            },
        ),
    ] {
        let tag = format!("rotate-{}", what.replace(' ', "-"));
        let rep = vec3_probe(&inputs, &tag, VEC3_ROTATE, "rotate();", &with);
        assert_vec3_known(what, &rep);
    }
}

/// A counted number: an undeclared launch does not say how large the heap is, and answers 0.
const COUNTED_HEAP: &str = "java/lang/Runtime#maxMemory()J";

/// The class files of CobbleFurnies 1.2.1 as its jar has them, without its metadata and Mixin
/// configs, or `None` to skip.
fn cobblefurnies() -> Option<Vec<(String, Vec<u8>)>> {
    let Some(path) = std::env::var_os("DECAF_COBBLEFURNIES_JAR") else {
        decaf_hotspot::test_skip::skip_missing(
            "cobblefurnies",
            "needs DECAF_COBBLEFURNIES_JAR (pinned pack mod jar)",
            &["DECAF_REQUIRE_COBBLEFURNIES"],
        );
        return None;
    };
    let mut archive = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut classes = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name.starts_with("com/lunazstudios/cobblefurnies/") && name.ends_with(".class") {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
            classes.push((name, bytes));
        }
    }
    assert!(!classes.is_empty());
    Some(classes)
}

/// Checks the sides of a whole shape, in the block's package to read its `protected` shapes.
const COBBLE_PROBE: &str = r#"package com.lunazstudios.cobblefurnies.block;
import net.minecraft.world.phys.shapes.VoxelShape;
public final class DecafProbe {
    public static void sides(String what, VoxelShape shape, double... want) {
        double inf = Double.POSITIVE_INFINITY;
        double[] got = {inf, inf, inf, -inf, -inf, -inf};
        shape.forAllBoxes((x0, y0, z0, x1, y1, z1) -> {
            double[] box = {x0, y0, z0, x1, y1, z1};
            for (int i = 0; i < 6; i++) got[i] = i < 3 ? Math.min(got[i], box[i]) : Math.max(got[i], box[i]);
        });
        for (int i = 0; i < 6; i++) if (want[i] != got[i])
            throw new AssertionError(what + ": " + java.util.Arrays.toString(got));
    }
    public static void blocks() {
        sides("toilet north", ToiletBlock.SHAPE_NORTH, 0.125, 0, 0, 0.9375, 1.125, 1);
        sides("toilet east", ToiletBlock.SHAPE_EAST, 0, 0, 0.125, 1, 1.125, 0.9375);
        sides("toilet south", ToiletBlock.SHAPE_SOUTH, 0.0625, 0, 0, 0.875, 1.125, 1);
        sides("toilet west", ToiletBlock.SHAPE_WEST, 0, 0, 0.0625, 1, 1.125, 0.875);
        sides("cabinet north", UpperCabinetBlock.SHAPE_NORTH, 0, 0, 0.375, 1, 1, 1);
        sides("cabinet east", UpperCabinetBlock.SHAPE_EAST, 0, 0, 0, 0.625, 1, 1);
        sides("cabinet south", UpperCabinetBlock.SHAPE_SOUTH, 0, 0, 0, 1, 1, 0.625);
        sides("cabinet west", UpperCabinetBlock.SHAPE_WEST, 0.375, 0, 0, 1, 1, 1);
        // Every other class of the jar that turns a shape in its initializer.
        for (String name : new String[] {"ArmchairBlock", "CESBlock", "CabinetBlock", "CabinetryBlock",
                "ChairBlock", "CurtainBlock", "DrawerBlock", "FreezerBlock", "FridgeBlock", "LampBlock",
                "NightStandBlock", "SofaBlock", "TVBlock", "WallSupportBlock", "WoodChairBlock"}) {
            try {
                Class.forName("com.lunazstudios.cobblefurnies.block." + name);
            } catch (ClassNotFoundException missing) {
                throw new AssertionError(missing);
            }
        }
    }
}
"#;

/// A class that makes `north` and turns it by `east` in its initializer, after a counted number.
fn turned(north: &str, east: &str) -> String {
    format!(
        "static double made = java.lang.Runtime.getRuntime().maxMemory() + 8.0;
    static class Turned {{
        static final VoxelShape NORTH = {north};
        static final VoxelShape EAST = {east};
    }}"
    )
}

const TANK: &str = "Block.box(2, 9, 10, 14, 18, 16)";
const COBBLE_TURN: &str = "com.lunazstudios.cobblefurnies.util.block.ShapeUtil.rotateShape";

/// CobbleFurnies' own classes, run after a counted number: every shape its blocks turn in their
/// initializers has the game's sides, and no `Vec3` is counted.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) and pinned pack mod jar (DECAF_COBBLEFURNIES_JAR)"]
fn cobblefurnies_turns_its_constant_shapes_after_a_counted_number() {
    let (Some(inputs), Some(classes)) = (inputs(), cobblefurnies()) else {
        return;
    };
    let sources = [(
        "com/lunazstudios/cobblefurnies/block/DecafProbe.java",
        COBBLE_PROBE,
    )];
    let own = turned(TANK, &format!("{COBBLE_TURN}(NORTH, Direction.EAST)"));
    for (tag, members, body) in [
        (
            "blocks",
            "",
            "java.lang.Runtime.getRuntime().maxMemory();
             com.lunazstudios.cobblefurnies.block.DecafProbe.blocks();",
        ),
        // The same form in another class: what the refusals below change one thing of.
        (
            "own",
            own.as_str(),
            "com.lunazstudios.cobblefurnies.block.DecafProbe.sides(\"tank\", Turned.EAST,
                 0, 0.5625, 0.125, 0.375, 1.125, 0.875);",
        ),
    ] {
        let with = Vec3Probe {
            classes: &classes,
            sources: &sources,
            cicada: Some(cicada_vec3_mixin()),
            ..Default::default()
        };
        let rep = vec3_probe(&inputs, &format!("cobble-{tag}"), members, body, &with);
        assert_eq!(counted(&rep).get(COUNTED_HEAP), Some(&1), "{tag}: {rep}");
        assert_vec3_known(tag, &rep);
    }
}

/// The real `ShapeUtil` proves nothing about a shape, a direction or a caller of another kind.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) and pinned pack mod jar (DECAF_COBBLEFURNIES_JAR)"]
fn cobblefurnies_turns_of_anything_else_refuse_after_a_counted_number() {
    let (Some(inputs), Some(classes)) = (inputs(), cobblefurnies()) else {
        return;
    };
    let east = format!("{COBBLE_TURN}(NORTH, Direction.EAST)");
    let leak = "throw new AssertionError(\"leaked \" + Turned.EAST);";
    let touch = [(
        "Touch",
        "@Mixin(com.lunazstudios.cobblefurnies.util.block.ShapeUtil.class)
         public abstract class Touch { @Unique private static int touched; }",
    )];
    let none: &[(&str, &str)] = &[];
    for (what, members, body, mixins) in [
        (
            "a counted number in the box",
            turned("Block.box(2, 9, 10, 14, made + 9, 16)", &east),
            leak,
            none,
        ),
        (
            "a counted number in a joined box",
            turned(
                &format!("Shapes.or({TANK}, {TANK}, Block.box(0, 0, 0, 16, made, 16))"),
                &east,
            ),
            leak,
            none,
        ),
        (
            "a joined array other code has",
            format!(
                "static VoxelShape[] kept;\n{}",
                turned(
                    &format!("Shapes.or({TANK}, kept = new VoxelShape[] {{{TANK}}})"),
                    &east,
                )
            ),
            leak,
            none,
        ),
        (
            "a box a counted number chose",
            turned(
                &format!("made == 8 ? {TANK} : Block.box(0, 0, 0, 16, 16, 16)"),
                &east,
            ),
            leak,
            none,
        ),
        (
            "a direction a counted number chose",
            turned(
                TANK,
                &format!("{COBBLE_TURN}(NORTH, Direction.values()[(int) made - 4])"),
            ),
            leak,
            none,
        ),
        (
            "a shape from a parameter",
            format!(
                "static double made = java.lang.Runtime.getRuntime().maxMemory() + 8.0;
                 static VoxelShape turn(VoxelShape shape) {{
                     return {COBBLE_TURN}(shape, Direction.EAST);
                 }}"
            ),
            "throw new AssertionError(\"leaked \" + turn(Block.box(2, 9, 10, 14, made + 9, 16)));",
            none,
        ),
        (
            "a method reference",
            turned(
                TANK,
                "((java.util.function.BiFunction<VoxelShape, Direction, VoxelShape>)
                    com.lunazstudios.cobblefurnies.util.block.ShapeUtil::rotateShape)
                    .apply(NORTH, Direction.EAST)",
            ),
            leak,
            none,
        ),
        (
            "a corner of the mod's own",
            turned(TANK, &east),
            "lost(com.lunazstudios.cobblefurnies.util.block.ShapeUtil.rotateVec3(
                 new Vec3(made, 1, 1), Direction.EAST));",
            none,
        ),
        (
            "a Mixin on ShapeUtil",
            turned(TANK, &east),
            leak,
            touch.as_slice(),
        ),
    ] {
        let with = Vec3Probe {
            classes: &classes,
            mixins,
            ..Default::default()
        };
        let rep = vec3_probe(&inputs, "cobble-refused", &members, body, &with);
        assert_eq!(counted(&rep).get(COUNTED_HEAP), Some(&1), "{what}: {rep}");
        assert_vec3_unknown(what, &rep, "x");
    }
}

const COBBLE_COUNTER: &str = "com.lunazstudios.cobblefurnies.util.block.ConnectedCounterShapes";

/// A class that gives `north` to `new ConnectedCounterShapes` in its initializer, after a counted
/// number.
fn counter(north: &str) -> String {
    format!(
        "static double made = java.lang.Runtime.getRuntime().maxMemory() + 8.0;
    static class Counter {{
        static final VoxelShape NORTH = {north};
        static final {COBBLE_COUNTER} ALL = new {COBBLE_COUNTER}(NORTH);
    }}"
    )
}

/// The sink and the stove turn their shapes through `ConnectedCounterShapes`. The sides below are
/// the union of the turned tank with that class's own counter boxes, by hand from its bytecode.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) and pinned pack mod jar (DECAF_COBBLEFURNIES_JAR)"]
fn cobblefurnies_counters_turn_their_constant_shapes_after_a_counted_number() {
    let (Some(inputs), Some(classes)) = (inputs(), cobblefurnies()) else {
        return;
    };
    let sources = [(
        "com/lunazstudios/cobblefurnies/block/DecafProbe.java",
        COBBLE_PROBE,
    )];
    let sides = |way: &str, left: bool, right: bool, want: &str| {
        format!(
            "com.lunazstudios.cobblefurnies.block.DecafProbe.sides(\"{way} {left} {right}\",
                 Counter.ALL.get(Direction.{way}, {left}, {right}), {want});\n"
        )
    };
    let own = [
        sides("NORTH", false, false, "0.0625, 0, 0.0625, 0.9375, 1.125, 1"),
        sides("EAST", false, false, "0, 0, 0.0625, 0.9375, 1.125, 0.9375"),
        sides("EAST", true, false, "0, 0, 0, 0.9375, 1.125, 0.9375"),
        sides("EAST", false, true, "0, 0, 0.0625, 0.9375, 1.125, 1"),
        sides("EAST", true, true, "0, 0, 0, 0.9375, 1.125, 1"),
        sides("SOUTH", true, false, "0.0625, 0, 0, 1, 1.125, 0.9375"),
        sides("WEST", true, false, "0.0625, 0, 0.0625, 1, 1.125, 1"),
    ]
    .concat();
    let blocks = "java.lang.Runtime.getRuntime().maxMemory();
         try {
             Class.forName(\"com.lunazstudios.cobblefurnies.block.SinkBlock\");
             Class.forName(\"com.lunazstudios.cobblefurnies.block.StoveBlock\");
         } catch (ClassNotFoundException missing) { throw new AssertionError(missing); }";
    let members = counter(TANK);
    for (tag, members, body) in [
        ("counter-blocks", "", blocks),
        ("counter-own", members.as_str(), own.as_str()),
    ] {
        let with = Vec3Probe {
            classes: &classes,
            sources: &sources,
            cicada: Some(cicada_vec3_mixin()),
            ..Default::default()
        };
        let rep = vec3_probe(&inputs, tag, members, body, &with);
        assert_eq!(counted(&rep).get(COUNTED_HEAP), Some(&1), "{tag}: {rep}");
        assert_vec3_known(tag, &rep);
    }
    let corners = traced_vec3_probe(
        &inputs,
        "counter-traced",
        "",
        blocks,
        &Vec3Probe {
            classes: &classes,
            cicada: Some(cicada_vec3_mixin()),
            ..Default::default()
        },
    );
    assert_eq!(corners["unanswered"], 0, "{corners}");
    assert!(corners["shape_turns"]["refused"].is_null(), "{corners}");
    // One call in each of the two blocks.
    assert_eq!(
        corners["shape_turns"]["site"],
        serde_json::json!({"proved": 2}),
        "{corners}"
    );
}

/// The real `ConnectedCounterShapes` proves nothing for another shape or caller, and neither does
/// another file of that name.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) and pinned pack mod jar (DECAF_COBBLEFURNIES_JAR)"]
fn cobblefurnies_counters_of_anything_else_refuse_after_a_counted_number() {
    let (Some(inputs), Some(classes)) = (inputs(), cobblefurnies()) else {
        return;
    };
    let leak = "throw new AssertionError(\"leaked \" + Counter.ALL);";
    let made = "static double made = java.lang.Runtime.getRuntime().maxMemory() + 8.0;";
    let touch = [(
        "Touch",
        "@Mixin(com.lunazstudios.cobblefurnies.util.block.ConnectedCounterShapes.class)
         public abstract class Touch { @Unique private static int touched; }",
    )];
    let copy = [(
        "com/lunazstudios/cobblefurnies/util/block/ConnectedCounterShapes.java",
        "package com.lunazstudios.cobblefurnies.util.block;
import net.minecraft.core.Direction;
import net.minecraft.world.phys.shapes.VoxelShape;
public final class ConnectedCounterShapes {
    public ConnectedCounterShapes(VoxelShape north) { rotate(north, Direction.EAST); }
    private static VoxelShape rotate(VoxelShape shape, Direction direction) {
        return ShapeUtil.rotateShape(shape, direction);
    }
}
",
    )];
    let others: Vec<(String, Vec<u8>)> = classes
        .iter()
        .filter(|(name, _)| !name.contains("/ConnectedCounterShapes"))
        .cloned()
        .collect();
    let no_mixins: &[(&str, &str)] = &[];
    let no_sources: &[(&str, &str)] = &[];
    for (what, members, body, classes, mixins, sources) in [
        (
            "a counted number in the box",
            counter("Block.box(2, 9, 10, 14, made + 9, 16)"),
            leak.to_owned(),
            &classes,
            no_mixins,
            no_sources,
        ),
        (
            "a call outside an initializer",
            made.to_owned(),
            format!(
                "throw new AssertionError(\"leaked \"
                     + new {COBBLE_COUNTER}(Block.box(2, 9, 10, 14, made + 9, 16)));"
            ),
            &classes,
            no_mixins,
            no_sources,
        ),
        (
            // The first call is proved, so this one reaches the frame checks.
            "a call the initializer makes through a method",
            format!(
                "{made}
                 static class Counter {{
                     static final VoxelShape NORTH = {TANK};
                     static final {COBBLE_COUNTER} FIRST = new {COBBLE_COUNTER}(NORTH);
                     static final {COBBLE_COUNTER} ALL = make(NORTH);
                     static {COBBLE_COUNTER} make(VoxelShape shape) {{
                         return new {COBBLE_COUNTER}(shape);
                     }}
                 }}"
            ),
            leak.to_owned(),
            &classes,
            no_mixins,
            no_sources,
        ),
        (
            "a Mixin on ConnectedCounterShapes",
            counter(TANK),
            leak.to_owned(),
            &classes,
            touch.as_slice(),
            no_sources,
        ),
        (
            "another ConnectedCounterShapes",
            counter(TANK),
            leak.to_owned(),
            &others,
            no_mixins,
            copy.as_slice(),
        ),
    ] {
        let with = Vec3Probe {
            classes,
            mixins,
            sources,
            ..Default::default()
        };
        let rep = vec3_probe(&inputs, "counter-refused", &members, &body, &with);
        assert_eq!(counted(&rep).get(COUNTED_HEAP), Some(&1), "{what}: {rep}");
        assert_vec3_unknown(what, &rep, "x");
    }
}

/// Which check refuses a counter. A launch that refuses for want of any proved call would not show
/// that the digest, the offset or the caller is looked at.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) and pinned pack mod jar (DECAF_COBBLEFURNIES_JAR)"]
fn the_ladder_names_the_check_that_refuses_a_cobblefurnies_counter() {
    let (Some(inputs), Some(classes)) = (inputs(), cobblefurnies()) else {
        return;
    };
    let touch = [(
        "Touch",
        "@Mixin(com.lunazstudios.cobblefurnies.util.block.ConnectedCounterShapes.class)
         public abstract class Touch { @Unique private static int touched; }",
    )];
    let two = |second: &str| {
        format!(
            "static double made = java.lang.Runtime.getRuntime().maxMemory() + 8.0;
             static class Counter {{
                 static final VoxelShape NORTH = {TANK};
                 static final {COBBLE_COUNTER} FIRST = new {COBBLE_COUNTER}(NORTH);
                 static final {COBBLE_COUNTER} ALL = {second};
                 static {COBBLE_COUNTER} make(VoxelShape shape) {{
                     return new {COBBLE_COUNTER}(shape);
                 }}
             }}"
        )
    };
    let no_mixins: &[(&str, &str)] = &[];
    for (tag, members, mixins, check, detail) in [
        (
            "counter-woven",
            counter(TANK),
            touch.as_slice(),
            "counter_digest",
            Some("changed_by_a_mixin"),
        ),
        (
            "counter-second-made",
            two(&format!(
                "new {COBBLE_COUNTER}(Block.box(0, 0, 0, 16, made, 16))"
            )),
            no_mixins,
            "caller_site",
            Some("shape_unknown"),
        ),
        (
            "counter-second-in-a-method",
            two("make(NORTH)"),
            no_mixins,
            "caller_not_an_initializer",
            None,
        ),
    ] {
        let corners = traced_vec3_probe(
            &inputs,
            tag,
            &members,
            "throw new AssertionError(\"leaked \" + Counter.ALL);",
            &Vec3Probe {
                classes: &classes,
                mixins,
                ..Default::default()
            },
        );
        let rows = corners["rows"].as_array().unwrap();
        let made = rows
            .iter()
            .find(|row| row["member"] == "constructor")
            .unwrap_or_else(|| panic!("{tag}: {corners}"));
        assert_eq!(made["proof"]["check"], check, "{tag}: {corners}");
        assert_eq!(made["proof"]["detail"].as_str(), detail, "{tag}: {corners}");
        assert_eq!(
            corners["shape_turns"]["site"]["proved"], 1,
            "{tag}: {corners}"
        );
    }
}

/// The source of `ShapeUtil`, but for its switch: the turn is always east.
const COBBLE_COPY: &str = r#"package com.lunazstudios.cobblefurnies.util.block;
import java.util.concurrent.atomic.AtomicReference;
import net.minecraft.core.Direction;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.*;
public final class ShapeUtil {
    public static VoxelShape rotateShape(VoxelShape shape, Direction direction) {
        AtomicReference<VoxelShape> turned = new AtomicReference<>(Shapes.empty());
        shape.forAllBoxes((x0, y0, z0, x1, y1, z1) -> {
            Vec3 a = rotateVec3(new Vec3(x0 - 0.5, y0 - 0.5, z0 - 0.5), direction);
            Vec3 b = rotateVec3(new Vec3(x1 - 0.5, y1 - 0.5, z1 - 0.5), direction);
            turned.set(Shapes.or(turned.get(), Shapes.create(
                    0.5 + Math.min(a.x, b.x), 0.5 + Math.min(a.y, b.y), 0.5 + Math.min(a.z, b.z),
                    0.5 + Math.max(a.x, b.x), 0.5 + Math.max(a.y, b.y), 0.5 + Math.max(a.z, b.z))));
        });
        return turned.get();
    }
    public static Vec3 rotateVec3(Vec3 v, Direction direction) {
        double x = v.x, y = v.y, z = v.z;
        return new Vec3(-z, y, x);
    }
}
"#;

/// Without CobbleFurnies' own class file nothing is proven, whatever the code says it is: a
/// class of that name that turns in the same way, and the same turn in the mod's own class.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn another_copy_of_the_turn_refuses_after_a_counted_number() {
    let Some(inputs) = inputs() else {
        return;
    };
    let sources = [(
        "com/lunazstudios/cobblefurnies/util/block/ShapeUtil.java",
        COBBLE_COPY,
    )];
    let own = turned(TANK, &format!("{COBBLE_TURN}(NORTH, Direction.EAST)"));
    let none: &[(&str, &str)] = &[];
    for (what, members, body, sources) in [
        (
            "another ShapeUtil",
            own.as_str(),
            "throw new AssertionError(\"leaked \" + Turned.EAST);",
            sources.as_slice(),
        ),
        (
            "the mod's own turn",
            VEC3_ROTATE,
            "java.lang.Runtime.getRuntime().maxMemory(); rotate();",
            none,
        ),
    ] {
        let with = Vec3Probe {
            sources,
            ..Default::default()
        };
        let rep = vec3_probe(&inputs, "turn-copy", members, body, &with);
        assert_eq!(counted(&rep).get(COUNTED_HEAP), Some(&1), "{what}: {rep}");
        assert_vec3_unknown(what, &rep, "x");
    }
}

/// A client's report with `--fabric-epoch-ladder`, after a check that the flag changed no answer
/// and that nothing is said without it.
fn traced_vec3_probe(
    inputs: &Inputs,
    tag: &str,
    members: &str,
    body: &str,
    with: &Vec3Probe,
) -> Value {
    let run = |flags: &[&str]| {
        let with = Vec3Probe {
            mixins: with.mixins,
            cicada: with.cicada.clone(),
            tweaker: with.tweaker,
            classes: with.classes,
            sources: with.sources,
            client: Some(flags),
        };
        vec3_probe(inputs, &format!("trace-{tag}"), members, body, &with)
    };
    let (plain, traced) = (run(&[]), run(&["--fabric-epoch-ladder"]));
    assert!(plain.get("fabric_vec3_corners").is_none(), "{tag}: {plain}");
    assert_eq!(counted(&plain), counted(&traced), "{tag}");
    for field in ["failed", "timing_dependent"] {
        assert_eq!(plain[field], traced[field], "{tag}: {field}");
    }
    let corners = &traced["fabric_vec3_corners"];
    assert!(corners["rows"].is_array(), "{tag}: {traced}");
    // Decaf's own words only.
    let said = corners.to_string();
    for name in ["probe", "Main", "Turned", "lunaz", "/", "."] {
        assert!(!said.contains(name), "{tag}: {name}: {said}");
    }
    corners.clone()
}

/// `--fabric-epoch-ladder` tells apart why a corner is unknown after a launch that refuses it.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn the_ladder_names_what_left_a_vec3_unknown_and_changes_no_answer() {
    let Some(inputs) = inputs() else {
        return;
    };
    let copy = [(
        "com/lunazstudios/cobblefurnies/util/block/ShapeUtil.java",
        COBBLE_COPY,
    )];
    let named = [(
        "Named",
        "@Mixin(Vec3.class) public abstract class Named {
            @Shadow @Final @Mutable public double x;
            public void moveTo(double to) { x = to; }
        }",
    )];
    let first = |corners: &Value, member: &str| -> Value {
        let rows = corners["rows"].as_array().unwrap();
        let row = rows.iter().find(|row| row["member"] == member);
        row.unwrap_or_else(|| panic!("no {member}: {corners}"))
            .clone()
    };

    // The mod's own turn after a counted number: no caller is proved, so no frame is read.
    let own = traced_vec3_probe(
        &inputs,
        "own-turn",
        VEC3_ROTATE,
        "java.lang.Runtime.getRuntime().maxMemory(); rotate();",
        &Vec3Probe::default(),
    );
    let made = first(&own, "constructor");
    assert_eq!(made["reason"], "not_proven", "{own}");
    assert_eq!(made["proof"]["check"], "no_proved_caller", "{own}");
    assert_eq!(first(&own, "read")["numbers"], "not_proven", "{own}");
    assert!(own["counted_number"].is_object(), "{own}");
    assert!(own["closed"].is_null(), "{own}");

    // Every frame is right, and the turner is another file.
    let other = traced_vec3_probe(
        &inputs,
        "another-turner",
        &turned(TANK, &format!("{COBBLE_TURN}(NORTH, Direction.EAST)")),
        "throw new AssertionError(\"leaked \" + Turned.EAST);",
        &Vec3Probe {
            sources: &copy,
            ..Default::default()
        },
    );
    let made = first(&other, "constructor");
    assert_eq!(made["proof"]["check"], "turner_digest", "{other}");
    assert_eq!(made["proof"]["detail"], "another_file", "{other}");
    assert_eq!(other["shape_turns"]["site"]["proved"], 1, "{other}");

    // The same with an array of boxes, whose stores the loader rewrites.
    let several = traced_vec3_probe(
        &inputs,
        "another-turner-of-several",
        &turned(
            &format!("Shapes.or({TANK}, {TANK}, {TANK})"),
            &format!("{COBBLE_TURN}(NORTH, Direction.EAST)"),
        ),
        "throw new AssertionError(\"leaked \" + Turned.EAST);",
        &Vec3Probe {
            sources: &copy,
            ..Default::default()
        },
    );
    let made = first(&several, "constructor");
    assert_eq!(made["proof"]["check"], "turner_digest", "{several}");
    assert_eq!(
        several["shape_turns"]["site"],
        serde_json::json!({"proved": 1}),
        "{several}"
    );

    // A write past the bridge closes the module, whatever is made after it.
    let closed = traced_vec3_probe(
        &inputs,
        "closed",
        "",
        "Vec3 v = new Vec3(1, 2, 3); same(1, v.x);
         try { v.x = 9; } catch (Throwable denied) {}
         lost(new Vec3(1, 2, 3));",
        &Vec3Probe::default(),
    );
    assert_eq!(
        first(&closed, "constructor")["reason"],
        "closed",
        "{closed}"
    );
    assert_eq!(closed["closed"]["by"], "field_store", "{closed}");
    assert_eq!(
        closed["writes_past_the_bridge"]["since_open"], 1,
        "{closed}"
    );
    assert_eq!(closed["constructors"]["kept"], 1, "{closed}");

    // Known numbers a counted call took.
    let lost = traced_vec3_probe(
        &inputs,
        "lost",
        "",
        "Vec3 v = new Vec3(1, 2, 3); same(1, v.x);
         boolean ide = net.minecraft.SharedConstants.IS_RUNNING_IN_IDE; lost(v);",
        &Vec3Probe::default(),
    );
    let read = first(&lost, "read");
    assert_eq!(read["reason"], "numbers_not_known", "{lost}");
    assert_eq!(read["numbers"], "lost_to_a_counted_call", "{lost}");

    // A Mixin that was not read shuts the gate.
    let gate = traced_vec3_probe(
        &inputs,
        "gate",
        "",
        "lost(new Vec3(1, 2, 3));",
        &Vec3Probe {
            mixins: &named,
            ..Default::default()
        },
    );
    let made = first(&gate, "constructor");
    let reason = made["reason"].as_str().unwrap();
    assert!(reason.starts_with("gate_"), "{gate}");
    assert!(gate["closed"].is_null(), "{gate}");
}

/// CobbleFurnies' own turns are proved with the trace on, and it has nothing to explain.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) and pinned pack mod jar (DECAF_COBBLEFURNIES_JAR)"]
fn the_ladder_finds_no_refused_corner_in_cobblefurnies_constant_shapes() {
    let (Some(inputs), Some(classes)) = (inputs(), cobblefurnies()) else {
        return;
    };
    let sources = [(
        "com/lunazstudios/cobblefurnies/block/DecafProbe.java",
        COBBLE_PROBE,
    )];
    let corners = traced_vec3_probe(
        &inputs,
        "cobble-blocks",
        "",
        "java.lang.Runtime.getRuntime().maxMemory();
         com.lunazstudios.cobblefurnies.block.DecafProbe.blocks();",
        &Vec3Probe {
            classes: &classes,
            sources: &sources,
            cicada: Some(cicada_vec3_mixin()),
            ..Default::default()
        },
    );
    assert_eq!(corners["unanswered"], 0, "{corners}");
    let proven = corners["constructors"]["kept_by_proof"].as_u64().unwrap();
    assert!(proven > 0, "{corners}");
    assert_eq!(
        corners["shape_turns"]["proof"]["proved"], proven,
        "{corners}"
    );
    assert!(corners["shape_turns"]["refused"].is_null(), "{corners}");
    // Every turn in the initializers of the 17 classes.
    assert_eq!(
        corners["shape_turns"]["site"],
        serde_json::json!({"proved": 111}),
        "{corners}"
    );
}

/// The numbers belong to the object: every alias finds them, no other object does, and they are
/// the very bits, however many `Vec3`s come and go.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn vec3_numbers_follow_the_object_and_its_aliases() {
    let Some(inputs) = inputs() else {
        return;
    };
    let body = r#"
        Vec3 a = new Vec3(1.5, -0.0, Double.longBitsToDouble(0x7ff8000000000123L));
        Vec3 equal = new Vec3(1.5, 0.0, 3);
        Object alias = a;
        Vec3[] held = {equal, (Vec3) alias};
        for (Vec3 v : List.of(a, (Vec3) alias, held[1])) {
            same(1.5, v.x); same(-0.0, v.y); same(Double.longBitsToDouble(0x7ff8000000000123L), v.z);
            same(1.5, v.x()); same(-0.0, v.y()); same(Double.longBitsToDouble(0x7ff8000000000123L), v.z());
        }
        same(0.0, equal.y); same(3, equal.z);
        Vec3 kept = null;
        for (int i = 0; i < 30000; i++) {
            Vec3 v = new Vec3(i, -i, i / 3.0);
            if (i == 17) kept = v;
            same(i, v.x); same(-i, v.y); same(i / 3.0, v.z);
        }
        same(17, kept.x); same(-17, kept.y); same(17 / 3.0, kept.z);
        same(1.5, a.x);
    "#;
    let rep = vec3_probe(&inputs, "alias", "", body, &Vec3Probe::default());
    assert_vec3_known("aliases", &rep);
}

/// A `Vec3` whose numbers Decaf never had: the read counts and refuses, on each axis.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_vec3_of_unknown_origin_refuses_its_coordinates() {
    let Some(inputs) = inputs() else {
        return;
    };
    for (axis, members, body) in [
        // Another constructor.
        (
            "x",
            "",
            "Vec3 v = new Vec3(new Vector3f(1, 2, 3)); throw new AssertionError(\"leaked \" + v.x);",
        ),
        (
            "y",
            "",
            "Vec3 v = new Vec3(new Vector3f(1, 2, 3)); throw new AssertionError(\"leaked \" + v.y);",
        ),
        (
            "z",
            "",
            "Vec3 v = new Vec3(new Vector3f(1, 2, 3)); throw new AssertionError(\"leaked \" + v.z);",
        ),
        // A mod's own subclass.
        (
            "x",
            "static class Corner extends Vec3 { Corner() { super(1, 2, 3); } }",
            "lost(new Corner());",
        ),
        // A number a counted call made up.
        (
            "x",
            "",
            "double made = new Vec3(3, 4, 0).length(); lost(new Vec3(made, 1, 1));",
        ),
        (
            "x",
            "",
            "double made = new Vec3(3, 4, 0).length(); lost(new Vec3(made + 0.5, 1, 1));",
        ),
    ] {
        let rep = vec3_probe(&inputs, "unknown", members, body, &Vec3Probe::default());
        assert_vec3_unknown(body, &rep, axis);
    }
}

/// Whatever may have written a `Vec3` takes its numbers, although the mod goes on.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_vec3_that_may_have_been_written_refuses_its_old_coordinates() {
    let Some(inputs) = inputs() else {
        return;
    };
    let cicada = || Vec3Probe {
        cicada: Some(cicada_vec3_mixin()),
        ..Default::default()
    };
    let tweaked = Vec3Probe {
        tweaker: Some(
            "accessWidener v2 official\nmutable field net/minecraft/world/phys/Vec3 x D\n",
        ),
        ..Default::default()
    };
    const OPAQUE: &str = "counted opaque result: net/minecraft/world/phys/Vec3#xD";
    const DUCK: &str = "nl/enjarai/cicada/util/duck/ConvertibleVec3d";
    // Each starts from a known `v` and an alias of it, and reads through the alias at the end.
    for (what, write, with, failure) in [
        // A counted call can reach `v`. Made after it, another `Vec3` is known again.
        (
            "counted",
            "boolean ide = net.minecraft.SharedConstants.IS_RUNNING_IN_IDE;
             Vec3 later = new Vec3(7, 8, 9); same(7, later.x); same(9, later.z);",
            Vec3Probe::default(),
            OPAQUE,
        ),
        (
            "plain-field",
            "try { v.x = 9; } catch (Throwable denied) {}",
            Vec3Probe::default(),
            OPAQUE,
        ),
        (
            "tweaked-field",
            "try { v.x = 9; } catch (Throwable denied) {}",
            tweaked,
            OPAQUE,
        ),
        (
            "cicada-interface",
            "try { ((ConvertibleVec3d) (Object) v).fromVector3d(new Vector3d(9, 9, 9)); } catch (Throwable denied) {}",
            cicada(),
            DUCK,
        ),
        (
            "cicada-method",
            "try { v.fromVector3d(new Vector3d(9, 9, 9)); } catch (Throwable denied) {}",
            cicada(),
            OPAQUE,
        ),
        (
            "cicada-reference",
            "try { java.util.function.Function<Vector3dc, Vec3> write = v::fromVector3d;
                   write.apply(new Vector3d(9, 9, 9)); } catch (Throwable denied) {}",
            cicada(),
            DUCK,
        ),
        (
            "reflection",
            "try { var x = Vec3.class.getField(\"x\"); x.setAccessible(true); x.setDouble(v, 9); }
             catch (Throwable denied) {}",
            Vec3Probe::default(),
            "java/lang/reflect/Field#setAccessible(Z)V",
        ),
    ] {
        let body = format!(
            "Vec3 v = new Vec3(1, 2, 3); Vec3 alias = v; same(1, alias.x);\n{write}\nlost(alias);"
        );
        let rep = vec3_probe(&inputs, what, "", &body, &with);
        assert_vec3_unknown_after(what, &rep, "x", failure);
    }
}

/// Only the Mixins that were read leave the model open, and only while they are all there is.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn another_vec3_mixin_or_a_late_selection_refuses_the_coordinates() {
    let Some(inputs) = inputs() else {
        return;
    };
    const NAMED: &str = "@Mixin(Vec3.class) public abstract class Named {
        @Shadow @Final @Mutable public double x;
        public void moveTo(double to) { x = to; }
    }";
    const HEAD: &str = "@Mixin(Vec3.class) public abstract class Named {
        @org.spongepowered.asm.mixin.injection.Inject(method = \"<init>(DDD)V\",
            at = @org.spongepowered.asm.mixin.injection.At(\"RETURN\"))
        private void made(org.spongepowered.asm.mixin.injection.callback.CallbackInfo ci) {}
    }";
    const SETTER: &str = "@Mixin(Vec3.class) public interface Named {
        @Mutable @Accessor(\"x\") void writeX(double to); }";
    // Cicada's file with one byte of its `priority` changed (500 to 501): the same members.
    let mut changed = cicada_vec3_mixin();
    let at = changed
        .windows(5)
        .position(|bytes| bytes == [3, 0, 0, 0x01, 0xf4])
        .unwrap();
    changed[at + 4] = 0xf5;
    let known = "Vec3 v = new Vec3(1, 2, 3); lost(v);";
    let late = "Vec3 v = new Vec3(1, 2, 3); same(1, v.x);
        org.spongepowered.asm.mixin.Mixins.addConfiguration(\"late.mixins.json\"); lost(v);";
    for (what, with, body, counted_new) in [
        (
            "writer",
            Vec3Probe {
                mixins: &[("Named", NAMED)],
                ..Default::default()
            },
            known,
            1,
        ),
        (
            "constructor",
            Vec3Probe {
                mixins: &[("Named", HEAD)],
                ..Default::default()
            },
            known,
            1,
        ),
        (
            "setter",
            Vec3Probe {
                mixins: &[("Named", SETTER)],
                ..Default::default()
            },
            known,
            1,
        ),
        (
            "beside-cicada",
            Vec3Probe {
                mixins: &[("Named", NAMED)],
                cicada: Some(cicada_vec3_mixin()),
                ..Default::default()
            },
            known,
            1,
        ),
        (
            "another-cicada",
            Vec3Probe {
                cicada: Some(changed),
                ..Default::default()
            },
            known,
            1,
        ),
        (
            "late",
            Vec3Probe {
                cicada: Some(cicada_vec3_mixin()),
                ..Default::default()
            },
            late,
            0,
        ),
    ] {
        let rep = vec3_probe(&inputs, what, "", body, &with);
        assert_vec3_unknown(what, &rep, "x");
        let made = counted(&rep).get(VEC3_NEW).copied().unwrap_or(0);
        assert_eq!(made, counted_new, "{what}: {rep}");
    }
}

/// A counted coordinate is not zero. Reconstruct a box from a consumer's two endpoints, made by a
/// constructor Decaf does not model.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_counted_vec3_coordinate_cannot_flatten_a_box() {
    let Some(inputs) = inputs() else {
        return;
    };
    let body = r#"
        VoxelShape[] result = {Shapes.empty()};
        Block.box(0,0,0,4,8,16).forAllBoxes((x0,y0,z0,x1,y1,z1) -> {
            Vec3 lo = new Vec3(new Vector3f((float) x0, (float) y0, (float) z0));
            Vec3 hi = new Vec3(new Vector3f((float) x1, (float) y1, (float) z1));
            result[0] = Shapes.box(lo.x,lo.y,lo.z,hi.x,hi.y,hi.z);
        });
        if (result[0].isEmpty()) throw new AssertionError("leaked: box disappeared");
    "#;
    let rep = vec3_probe(&inputs, "flatten", "", body, &Vec3Probe::default());
    assert_vec3_unknown("rebuilt box", &rep, "x");
}

const PLACE_SETTINGS: &str =
    "net/minecraft/world/level/levelgen/structure/templatesystem/StructurePlaceSettings";

/// A probe of `StructurePlaceSettings`: `BODY` with the names it needs, spelled out.
fn place_settings_probe(inputs: &Inputs, tag: &str, body: &str, mixins: &[(&str, &str)]) -> Value {
    let names = |text: &str| {
        text.replace("SETTINGS", &PLACE_SETTINGS.replace('/', "."))
            .replace(
                "IGNORE",
                "net.minecraft.world.level.levelgen.structure.templatesystem.BlockIgnoreProcessor",
            )
            .replace("BLOCK.", "net.minecraft.world.level.block.")
    };
    let mixins: Vec<_> = mixins
        .iter()
        .map(|(name, text)| (*name, names(text)))
        .collect();
    let mixins: Vec<_> = mixins
        .iter()
        .map(|(name, text)| (*name, text.as_str()))
        .collect();
    let with = Vec3Probe {
        mixins: &mixins,
        ..Default::default()
    };
    let members = names("static class Mine extends SETTINGS {}");
    vec3_probe(
        inputs,
        &format!("settings-{tag}"),
        &members,
        &names(body),
        &with,
    )
}

/// How often each member of `StructurePlaceSettings` was counted, by its name.
fn place_settings_counts(report: &Value) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    for (call, count) in counted(report) {
        if let Some((_, member)) = call.split_once(&format!("{PLACE_SETTINGS}#")) {
            let name = member.split('(').next().unwrap();
            *found.entry(name.to_owned()).or_default() += count;
        }
    }
    found
}

/// Repurposed Structures' `NbtFeature.<clinit>`: the chain hands back the one object the mod made,
/// and each of its calls is still counted.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_mods_place_settings_chain_returns_the_settings_and_stays_counted() {
    let Some(inputs) = inputs() else {
        return;
    };
    let body = r#"
        IGNORE ignore = new IGNORE(List.of(BLOCK.Blocks.STRUCTURE_VOID));
        SETTINGS made = new SETTINGS();
        SETTINGS other = new SETTINGS();
        SETTINGS kept = made.setMirror(BLOCK.Mirror.NONE).addProcessor(ignore).setIgnoreEntities(false);
        if (kept != made) throw new AssertionError("the chain lost its settings");
        if (made.addProcessor(ignore) != made) throw new AssertionError("an append lost its settings");
        if (other.addProcessor(ignore) != other || other == made)
            throw new AssertionError("two settings became one");
    "#;
    let rep = place_settings_probe(&inputs, "chain", body, &[]);
    assert_eq!(rep["failed"], serde_json::json!([]), "{rep}");
    let want = [
        ("<init>", 2),
        ("addProcessor", 3),
        ("setIgnoreEntities", 1),
        ("setMirror", 1),
    ];
    assert_eq!(
        place_settings_counts(&rep),
        BTreeMap::from(want.map(|(name, count)| (name.to_owned(), count))),
        "{rep}"
    );
}

/// What the settings hold is not known, and neither is what any other call or object returns.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn place_settings_refuse_what_the_counted_calls_did_not_keep() {
    let Some(inputs) = inputs() else {
        return;
    };
    const ACCESSOR: &str = "@Mixin(SETTINGS.class) public interface Named {
        @Accessor(\"mirror\") BLOCK.Mirror readMirror(); }";
    let read = |setup: &str, read: &str| {
        format!(
            "SETTINGS made = new SETTINGS().setMirror(BLOCK.Mirror.NONE); {setup}
             throw new AssertionError(\"leaked \" + made.{read});"
        )
    };
    // A use of the object `call` returns.
    let used = |made: &str, call: &str| {
        format!(
            "SETTINGS made = {made}; made.{call}.clearProcessors();
             throw new AssertionError(\"leaked\");"
        )
    };
    let mirror = "setMirror(BLOCK.Mirror.NONE)";
    let own = "new SETTINGS()";
    type RefusalCase<'a> = (&'a str, &'a str, String, &'a [(&'a str, &'a str)]);
    let cases: [RefusalCase<'_>; 7] = [
        (
            "mirror",
            "getMirror",
            read("", "getMirror().ordinal()"),
            &[],
        ),
        (
            "list",
            "getProcessors",
            read("", "getProcessors().size()"),
            &[],
        ),
        (
            "flag",
            "isIgnoreEntities",
            read("made.setIgnoreEntities(true);", "isIgnoreEntities()"),
            &[],
        ),
        // Not one of the three.
        (
            "rotation",
            "setRotation",
            used(own, "setRotation(BLOCK.Rotation.NONE)"),
            &[],
        ),
        // The mod's own class may override anything.
        ("subclass", "setMirror", used("new Mine()", mirror), &[]),
        // A processor of a counted read.
        (
            "processor",
            "addProcessor",
            used(own, "addProcessor(IGNORE.STRUCTURE_BLOCK)"),
            &[],
        ),
        // A Mixin that was not read.
        (
            "mixin",
            "setMirror",
            used(own, mirror),
            &[("Named", ACCESSOR)],
        ),
    ];
    for (tag, stopped_by, body, mixins) in cases {
        let rep = place_settings_probe(&inputs, tag, &body, mixins);
        let failures = rep["failed"].as_array().unwrap();
        assert_eq!(failures.len(), 1, "{tag}: {rep}");
        let failure = failures[0].as_str().unwrap();
        assert!(failure.contains(&format!("#{stopped_by}(")), "{tag}: {rep}");
        assert!(!rep.to_string().contains("leaked"), "{tag}: {rep}");
        let counts = place_settings_counts(&rep);
        if tag == "processor" {
            // An unknown operand stops dispatch before addProcessor can run. The
            // originating field read must be the one counted call for the operand.
            let class =
                "net/minecraft/world/level/levelgen/structure/templatesystem/BlockIgnoreProcessor";
            let field = format!("{class}#STRUCTURE_BLOCKL{class};");
            assert!(failure.contains(&field), "{tag}: {rep}");
            assert_eq!(counted(&rep).get(&field), Some(&1), "{tag}: {rep}");
            assert_eq!(counts.get(stopped_by), None, "{tag}: {rep}");
        } else {
            assert_eq!(counts.get(stopped_by), Some(&1), "{tag}: {rep}");
        }
        assert_eq!(counts.get("clearProcessors"), None, "{tag}: {rep}");
    }
}

/// The counted calls that concern `new ItemStackTemplate(Item)` and its readers.
fn template_counts(report: &Value) -> BTreeMap<String, u64> {
    counted(report)
        .into_iter()
        .filter(|(call, _)| {
            [
                "world/item/ItemStackTemplate#",
                "component/DataComponentPatch#",
                "world/item/Items#",
                "#builtInRegistryHolder(",
            ]
            .iter()
            .any(|member| call.contains(member))
        })
        .collect()
}

/// BCLib's `new ItemStackTemplate(Items.GLASS_BOTTLE)` on the pinned surface: the item's own
/// holder, one, and `DataComponentPatch.EMPTY` itself. Its remainder accessor is not in this test.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_mods_glass_bottle_template_keeps_its_parts() {
    let Some(inputs) = inputs() else {
        return;
    };
    let body = r#"
        var bottle = net.minecraft.world.item.Items.GLASS_BOTTLE;
        var holder = bottle.builtInRegistryHolder();
        var empty = net.minecraft.core.component.DataComponentPatch.EMPTY;
        var made = new net.minecraft.world.item.ItemStackTemplate(bottle);
        var other = new net.minecraft.world.item.ItemStackTemplate(bottle);
        if (made == other) throw new AssertionError("two templates became one");
        for (var template : List.of(made, other, made)) {
            if (template.item() != holder) throw new AssertionError("another item holder");
            if (template.typeHolder() != holder) throw new AssertionError("another type holder");
            if (template.count() != 1) throw new AssertionError("count " + template.count());
            if (template.components() != empty) throw new AssertionError("another patch");
        }
        String thrown = null;
        try {
            new net.minecraft.world.item.ItemStackTemplate(net.minecraft.world.item.Items.AIR);
        } catch (IllegalStateException e) {
            thrown = e.getMessage();
        }
        if (!"Item must be non-empty".equals(thrown)) throw new AssertionError("air: " + thrown);
    "#;
    let rep = vec3_probe(&inputs, "template", "", body, &Vec3Probe::default());
    assert_eq!(rep["failed"], serde_json::json!([]), "{rep}");
    assert_eq!(template_counts(&rep), BTreeMap::new(), "{rep}");
}

/// A Mixin on the record that nobody read leaves its constructor counted.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_mixin_on_the_template_leaves_its_constructor_counted() {
    let Some(inputs) = inputs() else {
        return;
    };
    let mixins = [(
        "Named",
        "@Mixin(net.minecraft.world.item.ItemStackTemplate.class) public interface Named {
            @Accessor(\"count\") int readCount(); }",
    )];
    let with = Vec3Probe {
        mixins: &mixins,
        ..Default::default()
    };
    let body = "new net.minecraft.world.item.ItemStackTemplate(
        net.minecraft.world.item.Items.GLASS_BOTTLE);";
    let rep = vec3_probe(&inputs, "template-mixin", "", body, &with);
    let constructor =
        "net/minecraft/world/item/ItemStackTemplate#<init>(Lnet/minecraft/world/item/Item;)V";
    assert_eq!(
        template_counts(&rep),
        BTreeMap::from([(constructor.to_owned(), 1)]),
        "{rep}"
    );
}

/// Architectury's `RegistrarImpl.register` drops what `Registry.register` returns and its
/// supplier reads the entry back with `getValue`. The registry alone keeps the object.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn direct_registration_preserves_java_identity_after_collection() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("direct-registration");
    let src = work.0.join("src/probe/DirectProbe.java");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(
        &src,
        r#"package probe;

import java.lang.ref.WeakReference;
import java.util.function.Supplier;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;

public class DirectProbe implements ModInitializer {
    static final class Tile extends Block {
        Tile(BlockBehaviour.Properties p) { super(p); }
    }
    static final class Thing extends Item {
        Thing(Item.Properties p) { super(p); }
    }

    static volatile Object pressure;

    static Identifier id(String path) { return Identifier.fromNamespaceAndPath("probe", path); }

    // Each helper's frame owns the product, so nothing in Java holds it afterwards.
    static WeakReference<?> block(String path, boolean byKey) {
        var key = ResourceKey.create(Registries.BLOCK, id(path));
        var tile = new Tile(BlockBehaviour.Properties.of().setId(key));
        var same = byKey ? Registry.register(BuiltInRegistries.BLOCK, key, tile)
                : Registry.register(BuiltInRegistries.BLOCK, id(path), tile);
        if (same != tile) throw new AssertionError("register answered another block");
        return new WeakReference<>(tile);
    }

    static WeakReference<?> item(String path, boolean byKey) {
        var key = ResourceKey.create(Registries.ITEM, id(path));
        var thing = new Thing(new Item.Properties().setId(key));
        var same = byKey ? Registry.register(BuiltInRegistries.ITEM, key, thing)
                : Registry.register(BuiltInRegistries.ITEM, id(path), thing);
        if (same != thing) throw new AssertionError("register answered another item");
        return new WeakReference<>(thing);
    }

    static WeakReference<?> unregistered() { return new WeakReference<>(new Item.Properties()); }

    static void check(WeakReference<?> registered, Supplier<?> supplier, String name) {
        Object live = supplier.get();
        if (live == null || live != registered.get() || live != supplier.get())
            throw new AssertionError("registry lost " + name);
    }

    public void onInitialize() {
        var blockById = block("block_id", false);
        var blockByKey = block("block_key", true);
        var itemById = item("item_id", false);
        var itemByKey = item("item_key", true);
        var control = unregistered();
        for (int i = 0; control.get() != null; i++) {
            if (i == 1_000_000) throw new AssertionError("unregistered object never collected");
            pressure = new byte[1 << 16];
        }
        pressure = null;
        check(blockById, () -> BuiltInRegistries.BLOCK.getValue(id("block_id")), "block by id");
        check(blockByKey, () -> BuiltInRegistries.BLOCK.getValue(id("block_key")), "block by key");
        check(itemById, () -> BuiltInRegistries.ITEM.getValue(id("item_id")), "item by id");
        check(itemByKey, () -> BuiltInRegistries.ITEM.getValue(id("item_key")), "item by key");
    }
}
"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let cp = format!("{}:{}", inputs.cp, inputs.loader.display());
    javac(&["-cp", &cp], &[src], &classes);
    let class = |name: &str| fs::read(classes.join(name)).unwrap();
    let path = work.0.join("direct.jar");
    fs::write(&path, jar(&[
        ("fabric.mod.json", br#"{"schemaVersion":1,"id":"direct_probe","version":"1.0.0","entrypoints":{"main":["probe.DirectProbe"]}}"#.to_vec()),
        ("probe/DirectProbe.class", class("probe/DirectProbe.class")),
        ("probe/DirectProbe$Tile.class", class("probe/DirectProbe$Tile.class")),
        ("probe/DirectProbe$Thing.class", class("probe/DirectProbe$Thing.class")),
    ])).unwrap();
    let rep = launch(&inputs, "main", &[path]);
    assert_eq!(rep["failed"], serde_json::json!([]), "{rep}");
    assert_eq!(rep["bridge_refusals"], serde_json::json!([]), "{rep}");
    let ids: Vec<_> = rep["registrations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["registry"].as_str().unwrap(),
                row["id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        ids,
        [
            ("minecraft:block", "probe:block_id"),
            ("minecraft:block", "probe:block_key"),
            ("minecraft:item", "probe:item_id"),
            ("minecraft:item", "probe:item_key"),
        ],
        "{rep}"
    );
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn registry_object_identity_hash_code_answers_without_advancing_file_epoch_and_block_state_stays_counted()
 {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("registry-hash");
    let src = work.0.join("src/probe/HashProbe.java");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(
        &src,
        r#"
package probe;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import net.fabricmc.api.ModInitializer;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;

public class HashProbe implements ModInitializer {
    @Override
    public void onInitialize() {
        // Collective's GlobalVariables.generateHashMaps() puts Blocks.CAMPFIRE and Blocks.OAK_SIGN
        // into a HashMap, invoking Block$$Carrier.hashCode().
        Block campfire = Blocks.CAMPFIRE;
        Block oakSign = Blocks.OAK_SIGN;
        Item diamond = Items.DIAMOND;
        if (campfire.hashCode() != System.identityHashCode(campfire)) {
            throw new AssertionError("campfire hashCode != identityHashCode");
        }
        if (oakSign.hashCode() != System.identityHashCode(oakSign)) {
            throw new AssertionError("oakSign hashCode != identityHashCode");
        }
        if (diamond.hashCode() != System.identityHashCode(diamond)) {
            throw new AssertionError("diamond hashCode != identityHashCode");
        }
        Map<Block, String> map = new HashMap<>();
        map.put(campfire, "campfire");
        map.put(oakSign, "oak_sign");
        if (!"campfire".equals(map.get(Blocks.CAMPFIRE)) || !"oak_sign".equals(map.get(Blocks.OAK_SIGN))) {
            throw new AssertionError("HashMap lookup mismatch: " + map);
        }
        // Must NOT advance the file epoch: a subsequent file-model stat answers cleanly uncounted.
        if (Files.exists(Path.of("missing-serilum-config.json"))) {
            throw new AssertionError("unexpected file");
        }
    }

    public static void blockStateHashCodeStaysCounted() {
        // BlockState inherits StateHolder#hashCode() (overrides Object#hashCode), so it MUST stay counted.
        BlockState state = Blocks.CAMPFIRE.defaultBlockState();
        int h = state.hashCode();
        if (h == Integer.MIN_VALUE + 1234567) {
            throw new AssertionError("impossible");
        }
    }
}
"#,
    )
    .unwrap();

    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let cp = format!("{}:{}", inputs.cp, inputs.loader.display());
    javac(&["-cp", &cp], &[src], &classes);
    let probe_bytes = fs::read(classes.join("probe/HashProbe.class")).unwrap();

    let block_jar = work.0.join("hash-block.jar");
    fs::write(
        &block_jar,
        jar(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"hash_block","version":"1.0.0","entrypoints":{"main":["probe.HashProbe"]}}"#.to_vec(),
            ),
            ("probe/HashProbe.class", probe_bytes.clone()),
        ]),
    )
    .unwrap();
    // A declared launch (w1220 P5's default for `run --kind fabric`): the loader settles what the
    // selected Mixins hook, and this pack selects none, so the static `Blocks`/`Items` reads are
    // not hooked answers. Only then can the identity answers' own effect on the file epoch be
    // seen. On `run --kind main` the hooks stay unsettled (`?`) and the first `Blocks.CAMPFIRE`
    // read marks the root before any `hashCode` runs, which would hide that.
    let rep = launch_declared(&inputs, &[block_jar]);
    assert_eq!(rep["verdict"], "ran-clean", "{rep}");
    assert_eq!(counted(&rep), BTreeMap::new(), "{rep}");
    assert_eq!(
        rep["fabric_boot"]["after_entrypoints"]["root_unknown"], false,
        "the identity hashCode answers must not advance the file epoch: {rep}"
    );

    let state_jar = work.0.join("hash-state.jar");
    fs::write(
        &state_jar,
        jar(&[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"hash_state","version":"1.0.0","entrypoints":{"main":["probe.HashProbe::blockStateHashCodeStaysCounted"]}}"#.to_vec(),
            ),
            ("probe/HashProbe.class", probe_bytes),
        ]),
    )
    .unwrap();
    let state_rep = launch(&inputs, "main", &[state_jar]);
    assert!(
        counted(&state_rep).contains_key("java/lang/Object#hashCode()I"),
        "BlockState#hashCode() must stay counted (StateHolder overrides Object#hashCode): {state_rep}"
    );
}

/// The field's canonical host value can be stored without exposing a Java codec. A stored
/// field read, a branch join and direct observation still need an actual JVM Codec.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn data_component_registration_retains_exact_inputs_and_builder_identity() {
    let Some(mut inputs) = inputs() else {
        return;
    };
    let work = work("data-component");
    let src = work.0.join("src/probe/ComponentProbe.java");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(&src, r#"
package probe;

import com.mojang.serialization.Codec;
import net.minecraft.core.Registry;
import net.minecraft.core.UUIDUtil;
import net.minecraft.core.component.DataComponentType;
import net.minecraft.core.component.DataComponentType.Builder;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.resources.Identifier;

@SuppressWarnings({"unchecked", "rawtypes"})
public class ComponentProbe {
    static boolean choose;
    static volatile Object sink;
    static void collectControl() {
        var weak = new java.lang.ref.WeakReference<>(new Object());
        for (int i = 0; weak.get() != null; i++) {
            if (i == 1_000_000) throw new AssertionError("no collection under allocation pressure");
            sink = new byte[1 << 16];
        }
        sink = null;
    }
    static java.lang.ref.WeakReference<Codec> assign(Builder b) {
        Codec fresh = Codec.STRING.xmap(s -> s, s -> s);
        if (b.persistent(fresh) != b || b.networkSynchronized(UUIDUtil.STREAM_CODEC) != b)
            throw new AssertionError("builder identity");
        return new java.lang.ref.WeakReference<>(fresh);
    }
    static void retainInputs(Builder b) {
        var weak = assign(b);
        collectControl();
        if (weak.get() == null) throw new AssertionError("builder lost codec");
        DataComponentType first = b.build();
        b.persistent(Codec.STRING);
        collectControl();
        if (weak.get() == null || weak.get() != first.codec())
            throw new AssertionError("snapshot lost codec");
    }
    public static void retained() {
        retainInputs(DataComponentType.builder());
    }
    public static void raw() {
        retainInputs(new Builder());
    }
    public static void rawField() {
        new Builder().persistent(UUIDUtil.CODEC).build();
    }
    public static void stream() {
        Builder b = DataComponentType.builder();
        if (b.networkSynchronized(net.minecraft.world.item.component.CustomData.STREAM_CODEC) != b)
            throw new AssertionError("network builder identity");
        DataComponentType first = b.build();
        DataComponentType second = b.networkSynchronized(UUIDUtil.STREAM_CODEC).ignoreSwapAnimation().build();
        if (first == second || first.ignoreSwapAnimation() || !second.ignoreSwapAnimation()
                || second.streamCodec() != UUIDUtil.STREAM_CODEC)
            throw new AssertionError("stream snapshot");
        if (Registry.register(BuiltInRegistries.DATA_COMPONENT_TYPE,
                Identifier.fromNamespaceAndPath("probe", "wire"), first) != first)
            throw new AssertionError("registration identity");
    }
    public static void storedStream() {
        Builder b = DataComponentType.builder();
        var codec = net.minecraft.world.item.component.CustomData.STREAM_CODEC;
        b.networkSynchronized(codec).build();
    }
    public static void readStream() {
        Builder b = DataComponentType.builder();
        b.networkSynchronized(net.minecraft.world.item.component.CustomData.STREAM_CODEC)
                .build().streamCodec().toString();
    }
    public static void customBuilder() {
        Builder b = DataComponentType.builder();
        b.persistent(net.minecraft.world.item.component.CustomData.CODEC)
                .networkSynchronized(net.minecraft.world.item.component.CustomData.STREAM_CODEC).build();
    }
    // Discard a counted setter result. A later build through the saved
    // receiver must not resurrect the old input or lose the other one.
    public static void overwrittenPersistent() {
        Builder b = DataComponentType.<Integer>builder().persistent(Codec.INT);
        b.networkSynchronized(UUIDUtil.STREAM_CODEC);
        DataComponentType original = b.build();
        Codec opaque = net.minecraft.world.item.component.CustomData.CODEC;
        b.persistent(opaque);
        DataComponentType uncertain = b.build();
        DataComponentType restored = b.persistent(Codec.STRING).build();
        if (original.codec() != Codec.INT || restored.codec() != Codec.STRING
                || uncertain.streamCodec() != UUIDUtil.STREAM_CODEC)
            throw new AssertionError("persistent invalidation escaped its slot");
        uncertain.codec().toString();
    }
    public static void overwrittenNetwork() {
        Builder b = DataComponentType.<Integer>builder().persistent(Codec.INT);
        b.networkSynchronized(UUIDUtil.STREAM_CODEC);
        DataComponentType original = b.build();
        var opaque = net.minecraft.world.item.component.CustomData.STREAM_CODEC;
        b.networkSynchronized(opaque);
        DataComponentType uncertain = b.build();
        DataComponentType restored = b.networkSynchronized(ByteBufCodecs.VAR_LONG).build();
        if (original.streamCodec() != UUIDUtil.STREAM_CODEC
                || restored.streamCodec() != ByteBufCodecs.VAR_LONG || uncertain.codec() != Codec.INT)
            throw new AssertionError("network invalidation escaped its slot");
        uncertain.streamCodec().toString();
    }
    public static void register() {
        Builder b = DataComponentType.builder();
        if (b.persistent(UUIDUtil.CODEC) != b || b.networkSynchronized(UUIDUtil.STREAM_CODEC) != b)
            throw new AssertionError("builder identity");
        DataComponentType first = b.build();
        Codec derived = Codec.STRING.xmap(s -> s, s -> s);
        DataComponentType second = b.persistent(derived).networkSynchronized(ByteBufCodecs.VAR_LONG)
                .ignoreSwapAnimation().build();
        if (first == second || first.ignoreSwapAnimation() || !second.ignoreSwapAnimation()
                || first.streamCodec() != UUIDUtil.STREAM_CODEC || second.streamCodec() != ByteBufCodecs.VAR_LONG
                || second.codec() != derived || first.isTransient())
            throw new AssertionError("build snapshots");
        if (Registry.register(BuiltInRegistries.DATA_COMPONENT_TYPE,
                Identifier.fromNamespaceAndPath("probe", "saved"), first) != first)
            throw new AssertionError("registration identity");
        verifyHolders();
    }

    static net.minecraft.core.Holder byId, byKey;
    static volatile Object pressure;

    // Neither the builder nor either component has escaped to an ordinary strong field.
    static java.lang.ref.WeakReference<?>[] registerHolders() {
        Codec first = Codec.STRING.xmap(s -> s, s -> s);
        Codec second = Codec.STRING.xmap(s -> s, s -> s);
        Builder b = DataComponentType.builder().persistent(first)
                .networkSynchronized(ByteBufCodecs.VAR_LONG);
        DataComponentType one = b.build();
        DataComponentType two = b.persistent(second).build();
        byId = Registry.registerForHolder(BuiltInRegistries.DATA_COMPONENT_TYPE,
                Identifier.fromNamespaceAndPath("probe", "by_id"), one);
        byKey = Registry.registerForHolder(BuiltInRegistries.DATA_COMPONENT_TYPE,
                net.minecraft.resources.ResourceKey.create(
                        net.minecraft.core.registries.Registries.DATA_COMPONENT_TYPE,
                        Identifier.fromNamespaceAndPath("probe", "by_key")), two);
        return new java.lang.ref.WeakReference<?>[] {
                new java.lang.ref.WeakReference<>(one), new java.lang.ref.WeakReference<>(first),
                new java.lang.ref.WeakReference<>(two), new java.lang.ref.WeakReference<>(second),
                new java.lang.ref.WeakReference<>(new Object()) };
    }

    static void verifyHolders() {
        var refs = registerHolders();
        for (int i = 0; refs[4].get() != null; i++) {
            if (i == 1_000_000) throw new AssertionError("no collection under allocation pressure");
            pressure = new byte[1 << 16];
        }
        pressure = null;
        for (int i = 0; i < 4; i++)
            if (refs[i].get() == null) throw new AssertionError("holder lost object " + i);
        var one = (DataComponentType) byId.value();
        var two = (DataComponentType) byKey.value();
        if (one != refs[0].get() || one.codec() != refs[1].get()
                || two != refs[2].get() || two.codec() != refs[3].get() || one == two)
            throw new AssertionError("registration re-minted a component or codec");
    }

    public static void blockState() {
        Builder b = DataComponentType.builder();
        DataComponentType type = b.persistent(net.minecraft.world.level.block.state.BlockState.CODEC).build();
        if (type.isTransient() || type.ignoreSwapAnimation())
            throw new AssertionError("block state flags");
        if (Registry.register(BuiltInRegistries.DATA_COMPONENT_TYPE,
                Identifier.fromNamespaceAndPath("probe", "block_state"), type) != type)
            throw new AssertionError("block state registration identity");
    }
    public static void storedBlockState() {
        Builder b = DataComponentType.builder();
        Codec codec = net.minecraft.world.level.block.state.BlockState.CODEC;
        b.persistent(codec).build();
    }
    public static void readBlockState() {
        Builder b = DataComponentType.builder();
        b.persistent(net.minecraft.world.level.block.state.BlockState.CODEC).build().codec().toString();
    }
    public static void compound() {
        Builder b = DataComponentType.builder();
        DataComponentType type = b.persistent(net.minecraft.nbt.CompoundTag.CODEC).build();
        if (type.isTransient() || type.ignoreSwapAnimation())
            throw new AssertionError("compound flags");
        if (Registry.register(BuiltInRegistries.DATA_COMPONENT_TYPE,
                Identifier.fromNamespaceAndPath("probe", "compound"), type) != type)
            throw new AssertionError("compound registration identity");
    }
    public static void storedCompound() {
        Builder b = DataComponentType.builder();
        Codec codec = net.minecraft.nbt.CompoundTag.CODEC;
        b.persistent(codec).build();
    }
    public static void readCompound() {
        Builder b = DataComponentType.builder();
        b.persistent(net.minecraft.nbt.CompoundTag.CODEC).build().codec().toString();
    }
    public static void stored() {
        Builder b = DataComponentType.builder();
        Codec codec = UUIDUtil.CODEC;
        java.util.function.Function<Builder, Builder> captured = builder -> builder.persistent(codec);
        if (captured.apply(b) != b || b.build().isTransient())
            throw new AssertionError("captured UUID codec");
    }
    public static void joined() {
        Builder b = DataComponentType.builder();
        b.persistent(choose ? Codec.STRING : UUIDUtil.CODEC).build();
    }
    public static void nullReceiver() {
        Builder b = null;
        b.persistent(UUIDUtil.CODEC).build();
    }
    public static void sibling() {
        Builder b = DataComponentType.builder();
        b.persistent(UUIDUtil.CODEC_SET).build();
    }
    public static void readBack() {
        Builder b = DataComponentType.builder();
        b.persistent(UUIDUtil.CODEC).networkSynchronized(UUIDUtil.STREAM_CODEC).build().codec().toString();
    }
    public static void cached() {
        Builder b = DataComponentType.builder();
        b.persistent(Codec.STRING).cacheEncoding().build().codec().toString();
    }
}
"#).unwrap();
    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let cp = format!("{}:{}", inputs.cp, inputs.loader.display());
    javac(&["-cp", &cp], &[src], &classes);
    let meta = serde_json::json!({
        "schemaVersion": 1, "id": "component_probe", "version": "1.0.0",
        "entrypoints": {
            "register":["probe.ComponentProbe::register"],
            "retained":["probe.ComponentProbe::retained"],
            "raw":["probe.ComponentProbe::raw"],
            "raw_field":["probe.ComponentProbe::rawField"],
            "stream":["probe.ComponentProbe::stream"],
            "stored_stream":["probe.ComponentProbe::storedStream"],
            "read_stream":["probe.ComponentProbe::readStream"],
            "custom_builder":["probe.ComponentProbe::customBuilder"],
            "overwritten_persistent":["probe.ComponentProbe::overwrittenPersistent"],
            "overwritten_network":["probe.ComponentProbe::overwrittenNetwork"],
            "block_state":["probe.ComponentProbe::blockState"],
            "stored_block_state":["probe.ComponentProbe::storedBlockState"],
            "read_block_state":["probe.ComponentProbe::readBlockState"],
            "compound":["probe.ComponentProbe::compound"],
            "stored_compound":["probe.ComponentProbe::storedCompound"],
            "read_compound":["probe.ComponentProbe::readCompound"],
            "stored":["probe.ComponentProbe::stored"],
            "joined":["probe.ComponentProbe::joined"],
            "null_receiver":["probe.ComponentProbe::nullReceiver"],
            "sibling":["probe.ComponentProbe::sibling"],
            "read_back":["probe.ComponentProbe::readBack"],
            "cached":["probe.ComponentProbe::cached"]
        }
    });
    let jars = [work.0.join("probe.jar")];
    fs::write(
        &jars[0],
        jar(&[
            ("fabric.mod.json", meta.to_string().into_bytes()),
            (
                "probe/ComponentProbe.class",
                fs::read(classes.join("probe/ComponentProbe.class")).unwrap(),
            ),
        ]),
    )
    .unwrap();
    let report = launch(&inputs, "register", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert!(counted(&report).is_empty(), "{report}");
    assert!(
        report["registrations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["registry"] == "minecraft:data_component_type"
                && row["id"] == "probe:saved"
                && row["typed"] == true),
        "{report}"
    );

    let report = launch(&inputs, "retained", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert!(counted(&report).is_empty(), "{report}");
    let report = launch(&inputs, "raw", &jars);
    assert_eq!(report["failed"].as_array().unwrap().len(), 0, "{report}");
    // The constructor still follows its own counted host route.
    assert_eq!(
        counted(&report),
        BTreeMap::from([(
            "net/minecraft/core/component/DataComponentType$Builder#<init>()V".to_owned(),
            1
        )]),
        "{report}"
    );
    let report = launch(&inputs, "stream", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert!(counted(&report).is_empty(), "{report}");
    assert!(
        report["registrations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["registry"] == "minecraft:data_component_type"
                && row["id"] == "probe:wire"
                && row["typed"] == true),
        "{report}"
    );
    const CUSTOM: &str =
        "net/minecraft/world/item/component/CustomData#CODECLcom/mojang/serialization/Codec;";
    const WIRE: &str = "net/minecraft/world/item/component/CustomData#STREAM_CODECLnet/minecraft/network/codec/StreamCodec;";
    const STREAM_GETTER: &str = "net/minecraft/core/component/DataComponentType#streamCodec()Lnet/minecraft/network/codec/StreamCodec;";
    let report = launch(&inputs, "custom_builder", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert!(counted(&report).is_empty(), "{report}");

    let report = launch(&inputs, "block_state", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert!(counted(&report).is_empty(), "{report}");
    assert!(
        report["registrations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["registry"] == "minecraft:data_component_type"
                && row["id"] == "probe:block_state"
                && row["typed"] == true),
        "{report}"
    );
    const BLOCK_STATE: &str =
        "net/minecraft/world/level/block/state/BlockState#CODECLcom/mojang/serialization/Codec;";
    let report = launch(&inputs, "compound", &jars);
    assert_eq!(report["verdict"], "ran-clean", "{report}");
    assert!(counted(&report).is_empty(), "{report}");
    assert!(
        report["registrations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["registry"] == "minecraft:data_component_type"
                && row["id"] == "probe:compound"
                && row["typed"] == true),
        "{report}"
    );
    const COMPOUND: &str = "net/minecraft/nbt/CompoundTag#CODECLcom/mojang/serialization/Codec;";
    const FIELD: &str = "net/minecraft/core/UUIDUtil#CODECLcom/mojang/serialization/Codec;";
    const GETTER: &str =
        "net/minecraft/core/component/DataComponentType#codec()Lcom/mojang/serialization/Codec;";
    for (case, producer, setter, getter) in [
        (
            "overwritten_persistent",
            CUSTOM,
            "persistent(Lcom/mojang/serialization/Codec;)",
            GETTER,
        ),
        (
            "overwritten_network",
            WIRE,
            "networkSynchronized(Lnet/minecraft/network/codec/StreamCodec;)",
            STREAM_GETTER,
        ),
    ] {
        let report = launch(&inputs, case, &jars);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{case}: {report}");
        assert!(
            failed[0].as_str().unwrap().contains(getter),
            "{case}: {report}"
        );
        let builder = "net/minecraft/core/component/DataComponentType$Builder";
        assert_eq!(
            counted(&report),
            BTreeMap::from([
                (producer.to_owned(), 1),
                (format!("{builder}#{setter}L{builder};"), 1),
                (getter.to_owned(), 1),
            ]),
            "{case}: {report}"
        );
    }
    for case in ["stored", "joined"] {
        let report = launch(&inputs, case, &jars);
        assert_eq!(report["failed"], serde_json::json!([]), "{report}");
        assert_eq!(counted(&report).get(FIELD), Some(&1), "{report}");
        assert_eq!(counted(&report).len(), 1, "{report}");
    }
    for (case, member) in [
        ("stored_block_state", BLOCK_STATE),
        ("read_block_state", GETTER),
        ("stored_compound", COMPOUND),
        ("read_compound", GETTER),
        ("raw_field", FIELD),
        ("stored_stream", WIRE),
        ("read_stream", STREAM_GETTER),
        ("null_receiver", FIELD),
        (
            "sibling",
            "net/minecraft/core/UUIDUtil#CODEC_SETLcom/mojang/serialization/Codec;",
        ),
        ("read_back", GETTER),
        ("cached", GETTER),
    ] {
        let report = launch(&inputs, case, &jars);
        assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
        assert_eq!(counted(&report).get(member), Some(&1), "{report}");
    }
    let mut facts = fs::read(&inputs.facts).unwrap();
    facts.push(b'\n');
    inputs.facts = work.0.join("unpinned.txt");
    fs::write(&inputs.facts, facts).unwrap();
    // The raw constructor no longer establishes provenance with these facts.
    // The real Java DFU object alone cannot authorize dispatch through a builder.
    let report = launch(&inputs, "raw", &jars);
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(
        counted(&report).get("net/minecraft/core/component/DataComponentType$Builder#<init>()V"),
        Some(&1),
        "{report}"
    );
    assert_eq!(counted(&report).get("net/minecraft/core/component/DataComponentType$Builder#persistent(Lcom/mojang/serialization/Codec;)Lnet/minecraft/core/component/DataComponentType$Builder;"), Some(&1), "{report}");
    let report = launch(&inputs, "block_state", &jars);
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(counted(&report).get(BLOCK_STATE), Some(&1), "{report}");
    let report = launch(&inputs, "compound", &jars);
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(counted(&report).get(COMPOUND), Some(&1), "{report}");
    let report = launch(&inputs, "stream", &jars);
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(counted(&report).get(WIRE), Some(&1), "{report}");
    let report = launch(&inputs, "register", &jars);
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(counted(&report).get(FIELD), Some(&1), "{report}");
}

/// A Fabric entrypoint creates a supervised executor with a real worker. Unlike
/// a simulated inline task it can read permitted properties and consume a shared
/// jar stream. Future.get publishes the result and the stream position to the caller.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn supervised_library_reads_use_the_worker_and_preserve_property_guards() {
    let Some(inputs) = inputs() else { return };
    let work = work("worker-library");
    let src = work.0.join("WorkerProbe.java");
    fs::write(
        &src,
        r#"package probe;

import java.io.InputStream;
import java.nio.charset.Charset;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.Callable;
import java.util.concurrent.Executors;
import java.util.function.Function;
import org.apache.commons.io.IOUtils;
import org.apache.logging.log4j.util.PropertiesUtil;

public final class WorkerProbe {
    static final String KEY = "mymod.charset";
    static final String TEXT = "caf\u00e9 \u2603\n";

    static PropertiesUtil properties() {
        System.setProperty(KEY, "UTF-8");
        return PropertiesUtil.getProperties();
    }

    static InputStream open() {
        return WorkerProbe.class.getClassLoader().getResourceAsStream("assets/probe/hello.txt");
    }

    static Object task(Callable<?> call) throws Exception {
        var pool = Executors.newSingleThreadExecutor();
        try {
            var caller = Thread.currentThread();
            return pool.submit(() -> {
                if (Thread.currentThread() == caller) throw new AssertionError("inline execution");
                return call.call();
            }).get();
        } finally {
            pool.shutdown();
        }
    }

    public static void dispatch() throws Exception {
        var p = properties();
        Function<String, Charset> read = p::getCharsetProperty;
        if (!"UTF-8".equals(p.getStringProperty(KEY))
                || p.getCharsetProperty(KEY) != StandardCharsets.UTF_8
                || p.getCharsetProperty(KEY, StandardCharsets.US_ASCII) != StandardCharsets.UTF_8
                || read.apply(KEY) != StandardCharsets.UTF_8) throw new AssertionError("property");
        try (var a = open(); var b = open(); var c = open()) {
            if (!TEXT.equals(IOUtils.toString(a))
                    || !TEXT.equals(IOUtils.toString(b, StandardCharsets.UTF_8))
                    || !TEXT.equals(IOUtils.toString(c, "UTF-8"))) throw new AssertionError("decode");
        }
    }

    public static void protectedKey() {
        properties().getCharsetProperty("user.dir");
    }
    public static void charset() throws Exception {
        var p = properties();
        if (task(() -> p.getCharsetProperty(KEY)) != StandardCharsets.UTF_8)
            throw new AssertionError("worker charset");
    }
    public static void fallback() throws Exception {
        var p = properties();
        if (task(() -> p.getCharsetProperty(KEY, StandardCharsets.US_ASCII)) != StandardCharsets.UTF_8)
            throw new AssertionError("worker charset");
    }
    public static void reference() throws Exception {
        var p = properties();
        Function<String, Charset> read = p::getCharsetProperty;
        if (task(() -> read.apply(KEY)) != StandardCharsets.UTF_8)
            throw new AssertionError("worker charset");
    }
    public static void string() throws Exception {
        var p = properties();
        if (!"UTF-8".equals(task(() -> p.getStringProperty(KEY)))) throw new AssertionError("worker string");
    }

    static void decode(int form) throws Exception {
        try (var in = open()) {
            if (in == null) throw new AssertionError("missing jar resource");
            Object decoded = task(() -> switch (form) {
                case 0 -> IOUtils.toString(in);
                case 1 -> IOUtils.toString(in, StandardCharsets.UTF_8);
                default -> IOUtils.toString(in, "UTF-8");
            });
            if (!TEXT.equals(decoded) || in.read() != -1) throw new AssertionError("worker decode");
        }
    }
    public static void defaultDecode() throws Exception { decode(0); }
    public static void charsetDecode() throws Exception { decode(1); }
    public static void namedDecode() throws Exception { decode(2); }
}
"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(&["-cp", &inputs.cp], &[src], &classes);
    let probe = fs::read(classes.join("probe/WorkerProbe.class")).unwrap();
    let run = |entry: &str| {
        let path = work.0.join(format!("{entry}.jar"));
        let meta = format!(
            r#"{{"schemaVersion":1,"id":"workerprobe","version":"1.0.0","entrypoints":{{"main":["probe.WorkerProbe::{entry}"]}}}}"#
        );
        fs::write(
            &path,
            jar(&[
                ("fabric.mod.json", meta.into_bytes()),
                ("probe/WorkerProbe.class", probe.clone()),
                ("assets/probe/hello.txt", "café ☃\n".as_bytes().to_vec()),
            ]),
        )
        .unwrap();
        launch(&inputs, "main", &[path])
    };

    let dispatch = run("dispatch");
    assert_eq!(dispatch["verdict"], "ran-clean", "{dispatch}");
    assert!(counted(&dispatch).is_empty(), "{dispatch}");

    for entry in [
        "charset",
        "fallback",
        "reference",
        "string",
        "defaultDecode",
        "charsetDecode",
        "namedDecode",
    ] {
        let report = run(entry);
        assert_eq!(report["verdict"], "ran-clean", "{entry}: {report}");
        assert!(counted(&report).is_empty(), "{entry}: {report}");
    }

    let report = run("protectedKey");
    let charset = "org/apache/logging/log4j/util/PropertiesUtil#getCharsetProperty(Ljava/lang/String;)Ljava/nio/charset/Charset;";
    assert_eq!(report["verdict"], "refused", "{report}");
    assert_eq!(report["unknown_host_call_count"], 1, "{report}");
    assert_eq!(counted(&report), BTreeMap::from([(charset.to_owned(), 1)]));
    assert!(
        report["failed"][0]
            .as_str()
            .is_some_and(|reason| reason.contains(charset)),
        "{report}"
    );
}

/// calls-r4 (carpet): `org.apache.commons.io.IOUtils#toString(InputStream[, Charset|String])`
/// decodes immutable jar-resource streams (`ClassLoader#getResourceAsStream` and
/// `Files.newInputStream` over a `JarRoots` path) with exact JDK charsets without counting or
/// advancing the file epoch, while keeping non-jar streams, `URL` overloads, and custom
/// `CharsetProvider` names counted.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn commons_io_to_string_decodes_jar_resources_and_counts_other_streams_and_urls() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("commons-io-tostring");
    let cp = format!("{}:{}", inputs.loader.to_str().unwrap(), inputs.cp);
    let src = work.0.join("src/carpetprobe/IoProbe.java");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(
        &src,
        r#"package carpetprobe;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URI;
import java.nio.charset.Charset;
import java.nio.charset.IllegalCharsetNameException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import net.fabricmc.loader.api.FabricLoader;
import org.apache.commons.io.FilenameUtils;
import org.apache.commons.io.IOUtils;

public final class IoProbe {
    public static Object kept;

    static void check(boolean cond, String msg) {
        if (!cond) throw new AssertionError(msg);
    }

    public static void jarResourcesExactAndFileInert() throws Exception {
        // Carpet's exact call pattern: ClassLoader.getResourceAsStream + IOUtils.toString(InputStream, Charset).
        try (InputStream in = IoProbe.class.getClassLoader().getResourceAsStream("assets/carpetprobe/hello.txt")) {
            check(in != null, "missing resource stream");
            String text = IOUtils.toString(in, StandardCharsets.UTF_8);
            check("caf\u00e9 \u2603\n".equals(text), "utf8 mismatch: " + text);
        }
        // Same bytes decoded with ISO-8859-1 via String charset name.
        try (InputStream in = IoProbe.class.getClassLoader().getResourceAsStream("assets/carpetprobe/latin1.bin")) {
            String text = IOUtils.toString(in, "ISO-8859-1");
            check("A\u00e9Z".equals(text), "latin1 mismatch: " + text);
        }
        // 1-arg default-charset overload (UTF-8 on JDK 25) and null Charset fallback.
        try (InputStream in = IoProbe.class.getClassLoader().getResourceAsStream("assets/carpetprobe/hello.txt")) {
            check("caf\u00e9 \u2603\n".equals(IOUtils.toString(in)), "1-arg utf8 mismatch");
        }
        try (InputStream in = IoProbe.class.getClassLoader().getResourceAsStream("assets/carpetprobe/hello.txt")) {
            check("caf\u00e9 \u2603\n".equals(IOUtils.toString(in, (Charset) null)), "null charset mismatch");
        }
        // JarRoots stream via ModContainer.findPath + Files.newInputStream.
        Path p = FabricLoader.getInstance()
                .getModContainer("carpetprobe")
                .orElseThrow()
                .findPath("assets/carpetprobe/hello.txt")
                .orElseThrow();
        try (InputStream in = Files.newInputStream(p)) {
            check("caf\u00e9 \u2603\n".equals(IOUtils.toString(in, StandardCharsets.UTF_8)), "jarroot mismatch");
        }
        // Null stream throws NullPointerException; illegal Kelvin-sign charset throws IllegalCharsetNameException.
        boolean gotNpe = false;
        try {
            IOUtils.toString((InputStream) null, StandardCharsets.UTF_8);
        } catch (NullPointerException expected) {
            gotNpe = true;
        }
        check(gotNpe, "null stream must throw NPE");
        boolean gotIllegal = false;
        try (InputStream in = IoProbe.class.getClassLoader().getResourceAsStream("assets/carpetprobe/hello.txt")) {
            IOUtils.toString(in, "UnicodeBigUnmar\u212aed");
        } catch (IllegalCharsetNameException expected) {
            gotIllegal = true;
        }
        check(gotIllegal, "kelvin sign must throw IllegalCharsetNameException");

        // File-inert check: file epoch must NOT have advanced.
        check(!Files.exists(Path.of("missing-carpet-config.conf")), "unexpected config");
    }

    /** The two calls of NeoForge's {@code ConfigTracker.backUpConfig}, and their edges. */
    public static void extensionsExactAndFileInert() {
        String[][] rows = {
            {"barteringstation-client.toml", "barteringstation-client", "toml"},
            {"a.b.toml", "a.b", "toml"}, {"plain", "plain", ""}, {".hidden", "", "hidden"},
            {"dir.d/plain", "dir.d/plain", ""}, {"dir.d\\plain", "dir.d\\plain", ""},
            {"trailing.", "trailing", ""}, {"", "", ""}, {null, null, null},
        };
        for (String[] row : rows) {
            check(java.util.Objects.equals(row[1], FilenameUtils.removeExtension(row[0])), "remove " + row[0]);
            check(java.util.Objects.equals(row[2], FilenameUtils.getExtension(row[0])), "get " + row[0]);
        }
        boolean rejected = false;
        try {
            FilenameUtils.removeExtension("a\0.toml");
        } catch (IllegalArgumentException expected) {
            rejected = true;
        }
        check(rejected, "NUL must be rejected");
        check(!Files.exists(Path.of("missing-extension.conf")), "unexpected config");
    }

    public static void otherFilenameCallCounted() {
        kept = FilenameUtils.getBaseName("a.toml");
    }

    public static void nonJarStreamCounted() throws IOException {
        InputStream custom = new ByteArrayInputStream("abc".getBytes(StandardCharsets.UTF_8));
        kept = IOUtils.toString(custom, StandardCharsets.UTF_8);
    }

    public static void customCharsetProviderCounted() throws IOException {
        try (InputStream in = IoProbe.class.getClassLoader().getResourceAsStream("assets/carpetprobe/hello.txt")) {
            kept = IOUtils.toString(in, "X-Mod-Custom-Charset");
        }
    }

    public static void urlOverloadCounted() throws Exception {
        kept = IOUtils.toString(URI.create("https://example.invalid/script.sc").toURL(), StandardCharsets.UTF_8);
    }
}
"#,
    )
    .unwrap();

    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    javac(&["-cp", &cp], &[src], &classes);
    let probe_bytes = fs::read(classes.join("carpetprobe/IoProbe.class")).unwrap();

    let make_jar = |entry: &str| {
        let path = work.0.join(format!("carpet-{entry}.jar"));
        let meta = format!(
            r#"{{"schemaVersion":1,"id":"carpetprobe","version":"1.0.0","entrypoints":{{"main":["carpetprobe.IoProbe::{entry}"]}}}}"#
        );
        fs::write(
            &path,
            jar(&[
                ("fabric.mod.json", meta.into_bytes()),
                ("carpetprobe/IoProbe.class", probe_bytes.clone()),
                (
                    "assets/carpetprobe/hello.txt",
                    "caf\u{00e9} \u{2603}\n".as_bytes().to_vec(),
                ),
                ("assets/carpetprobe/latin1.bin", vec![b'A', 0xE9, b'Z']),
            ]),
        )
        .unwrap();
        path
    };

    // 1. Positive: jar resource streams decode exact bytes file-inertly.
    let ok_jar = make_jar("jarResourcesExactAndFileInert");
    let rep = launch(&inputs, "main", &[ok_jar]);
    assert_eq!(rep["verdict"], "ran-clean", "{rep}");
    assert_eq!(counted(&rep), BTreeMap::new(), "{rep}");

    let rep = launch(&inputs, "main", &[make_jar("extensionsExactAndFileInert")]);
    assert_eq!(rep["verdict"], "ran-clean", "{rep}");
    assert_eq!(counted(&rep), BTreeMap::new(), "{rep}");

    // Keep the same classes and change the parent archive. These two operations
    // are approved only for the original archive, even if the class still links.
    let original = inputs
        .cp
        .split(':')
        .find(|p| p.ends_with("/commons-io-2.20.0.jar"))
        .unwrap();
    let changed = work.0.join("other-commons-io.jar");
    let mut bytes = fs::read(original).unwrap();
    bytes.extend_from_slice(b"changed");
    fs::write(&changed, bytes).unwrap();
    let altered = Inputs {
        loader: inputs.loader.clone(),
        facts: inputs.facts.clone(),
        cp: inputs.cp.replace(original, changed.to_str().unwrap()),
    };
    let rep = launch(&altered, "main", &[make_jar("extensionsExactAndFileInert")]);
    assert!(counted(&rep).contains_key(
        "org/apache/commons/io/FilenameUtils#removeExtension(Ljava/lang/String;)Ljava/lang/String;"
    ), "{rep}");

    // 2. Negative: non-jar stream, custom CharsetProvider name, and URL overload stay counted.
    for (entry, expected_key) in [
        (
            "otherFilenameCallCounted",
            "org/apache/commons/io/FilenameUtils#getBaseName(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "nonJarStreamCounted",
            "org/apache/commons/io/IOUtils#toString(Ljava/io/InputStream;Ljava/nio/charset/Charset;)Ljava/lang/String;",
        ),
        (
            "customCharsetProviderCounted",
            "org/apache/commons/io/IOUtils#toString(Ljava/io/InputStream;Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "urlOverloadCounted",
            "org/apache/commons/io/IOUtils#toString(Ljava/net/URL;Ljava/nio/charset/Charset;)Ljava/lang/String;",
        ),
    ] {
        let j = make_jar(entry);
        let r = launch(&inputs, "main", &[j]);
        assert_eq!(r["verdict"], "refused", "{entry}: {r}");
        assert!(
            counted(&r).contains_key(expected_key),
            "{entry}: expected {expected_key} in {:?}",
            counted(&r)
        );
    }
}

/// calls-r4: `user.dir` is fixed to `"/horizon/game"` on mod-direct reads (matching a stock
/// Fabric 0.20.1 dedicated-server launch where `user.dir == getGameDir()`), so
/// `Path.of(System.getProperty("user.dir"), "config", "x")` and
/// `FabricLoader.getConfigDir().resolve("x")` resolve to the exact same VFS file through both
/// reads and writes and agree with `File#getAbsolutePath` / `Path#toAbsolutePath`, while
/// parent-library reads of `user.dir` and mod writes to `user.dir` remain counted.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn user_dir_matches_fabric_game_dir_and_resolves_through_vfs_while_library_reads_stay_counted() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("userdir-vfs");
    let cp = format!("{}:{}", inputs.loader.to_str().unwrap(), inputs.cp);
    let src = work.0.join("src/userdirprobe/UserDirProbe.java");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(
        &src,
        r#"package userdirprobe;

import com.google.common.base.StandardSystemProperty;
import io.netty.util.internal.SystemPropertyUtil;
import java.io.File;
import java.io.FileReader;
import java.io.FileWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import net.fabricmc.loader.api.FabricLoader;
import org.apache.commons.lang3.SystemProperties;
import org.apache.commons.lang3.SystemUtils;
import org.apache.logging.log4j.util.PropertiesUtil;

public final class UserDirProbe {
    public static Object kept;

    static void check(boolean cond, String msg) {
        if (!cond) throw new AssertionError(msg);
    }

    public static void vfsAndAbsoluteConsistency() throws Exception {
        String userDir = System.getProperty("user.dir");
        Path gameDir = FabricLoader.getInstance().getGameDir();
        Path configDir = FabricLoader.getInstance().getConfigDir();
        check("/horizon/game".equals(userDir), "user.dir must be /horizon/game, got " + userDir);
        check(gameDir.toString().equals(userDir), "user.dir must equal getGameDir(): " + gameDir);

        // Path and File absolute resolution (SANDBOX_CWD) must agree with user.dir and getConfigDir().
        Path viaUserDir = Path.of(userDir, "config", "x.txt");
        Path viaConfigDir = configDir.resolve("x.txt");
        Path viaRelative = Path.of("config/x.txt").toAbsolutePath();
        String viaFileAbs = new File("config/x.txt").getAbsolutePath();
        check(viaUserDir.equals(viaConfigDir), "Path via user.dir != getConfigDir().resolve: " + viaUserDir + " vs " + viaConfigDir);
        check(viaRelative.equals(viaUserDir), "Path.toAbsolutePath != viaUserDir: " + viaRelative);
        check(viaFileAbs.equals(viaUserDir.toString()), "File.getAbsolutePath != viaUserDir: " + viaFileAbs);

        // Write via Path.of(user.dir, "config", "x.txt") and read back via getConfigDir().resolve("x.txt").
        Files.writeString(viaUserDir, "from-user-dir");
        check(Files.exists(viaConfigDir), "configDir must see file written via user.dir");
        check("from-user-dir".equals(Files.readString(viaConfigDir)), "read via configDir mismatch");

        // Overwrite via getConfigDir().resolve("x.txt") and read back via Path.of(user.dir, "config", "x.txt").
        Files.writeString(viaConfigDir, "from-config-dir");
        check("from-config-dir".equals(Files.readString(viaUserDir)), "read via user.dir mismatch");

        // File API (TCDCommons ModConfig pattern: Path.of(System.getProperty("user.dir"), "config", name).toFile()).
        File modCfgFile = Path.of(userDir, "config", "modcfg.json").toFile();
        try (FileWriter fw = new FileWriter(modCfgFile)) {
            fw.write("{\"ok\":true}");
        }
        Path modCfgViaLoader = configDir.resolve("modcfg.json");
        check(modCfgFile.exists(), "modCfgFile must exist");
        check("{\"ok\":true}".equals(Files.readString(modCfgViaLoader)), "FileWriter via user.dir not visible via configDir");
        char[] buf = new char[11];
        try (FileReader fr = new FileReader(modCfgViaLoader.toFile())) {
            int n = fr.read(buf);
            check(n == 11 && "{\"ok\":true}".equals(new String(buf)), "FileReader via configDir mismatch");
        }
    }

    public static void nettyUserDirCounted() { kept = SystemPropertyUtil.get("user.dir"); }
    public static void log4jUserDirCounted() { kept = PropertiesUtil.getProperties().getStringProperty("user.dir"); }
    public static void guavaUserDirCounted() { kept = StandardSystemProperty.USER_DIR.value(); }
    public static void lang3UserDirCounted() { kept = SystemProperties.getUserDir(); }
    public static void lang3SystemUtilsUserDirCounted() { kept = SystemUtils.USER_DIR; }
    public static void writeUserDirCounted() { kept = System.setProperty("user.dir", "/tmp"); }
}
"#,
    )
    .unwrap();

    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    javac(&["-cp", &cp], &[src], &classes);
    let probe_bytes = fs::read(classes.join("userdirprobe/UserDirProbe.class")).unwrap();

    let make_jar = |entry: &str| {
        let path = work.0.join(format!("userdir-{entry}.jar"));
        let meta = format!(
            r#"{{"schemaVersion":1,"id":"userdirprobe","version":"1.0.0","entrypoints":{{"main":["userdirprobe.UserDirProbe::{entry}"]}}}}"#
        );
        fs::write(
            &path,
            jar(&[
                ("fabric.mod.json", meta.into_bytes()),
                ("userdirprobe/UserDirProbe.class", probe_bytes.clone()),
            ]),
        )
        .unwrap();
        path
    };

    // 1. Positive: user.dir == /horizon/game == getGameDir(), round-trips identically through VFS.
    let ok_jar = make_jar("vfsAndAbsoluteConsistency");
    let rep = launch(&inputs, "main", &[ok_jar]);
    assert_eq!(rep["verdict"], "ran-clean", "{rep}");
    assert_eq!(counted(&rep), BTreeMap::new(), "{rep}");

    // 2. Negative: every parent-library read of user.dir and every write to user.dir stays counted.
    for (entry, expected_key) in [
        (
            "nettyUserDirCounted",
            "io/netty/util/internal/SystemPropertyUtil#get(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "log4jUserDirCounted",
            "org/apache/logging/log4j/util/PropertiesUtil#getStringProperty(Ljava/lang/String;)Ljava/lang/String;",
        ),
        (
            "guavaUserDirCounted",
            "com/google/common/base/StandardSystemProperty#USER_DIRLcom/google/common/base/StandardSystemProperty;",
        ),
        (
            "lang3UserDirCounted",
            "org/apache/commons/lang3/SystemProperties#getUserDir()Ljava/lang/String;",
        ),
        (
            "lang3SystemUtilsUserDirCounted",
            "org/apache/commons/lang3/SystemUtils#USER_DIRLjava/lang/String;",
        ),
        (
            "writeUserDirCounted",
            "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        ),
    ] {
        let j = make_jar(entry);
        let r = launch(&inputs, "main", &[j]);
        assert_eq!(r["verdict"], "refused", "{entry}: {r}");
        assert!(
            counted(&r).contains_key(expected_key),
            "{entry}: expected {expected_key} in {:?}",
            counted(&r)
        );
    }
}

/// FabricTransformer only visits classes present on the selected side. Even
/// an extension field reference must resolve the owner before the field.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn dedicated_server_ignores_a_tweaker_for_the_absent_recipe_category() {
    let Some(inputs) = inputs() else { return };
    let work = work("recipe-category");
    let src = work.0.join("SideRecipes.java");
    let stub = work.0.join("SearchRecipeBookCategory.java");
    fs::write(
        &stub,
        r#"package net.minecraft.client.gui.screens.recipebook;
public enum SearchRecipeBookCategory { EXTRA }"#,
    )
    .unwrap();
    fs::write(
        &src,
        r#"import net.minecraft.client.gui.screens.recipebook.SearchRecipeBookCategory;
public class SideRecipes {
    public static void server() throws Exception {
        try {
            Class.forName("net.minecraft.client.gui.screens.recipebook.SearchRecipeBookCategory",
                    false, SideRecipes.class.getClassLoader());
            throw new AssertionError("found a client class on the server");
        } catch (ClassNotFoundException expected) {}
        try {
            throw new AssertionError(SearchRecipeBookCategory.EXTRA);
        } catch (NoClassDefFoundError expected) {}
    }
    public static void present() {
        if (SearchRecipeBookCategory.class == null) throw new AssertionError();
    }
}"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(&[], &[stub, src], &classes);
    let side = work.0.join("side.jar");
    fs::write(
        &side,
        jar(&[
            ("fabric.mod.json", br#"{"schemaVersion":1,"id":"siderecipes","version":"1","accessWidener":"side.ct","entrypoints":{"server":["SideRecipes::server"],"client":["SideRecipes::present"]}}"#.to_vec()),
            ("side.ct", b"classTweaker v2 official\ntransitive-extend-enum net/minecraft/client/gui/screens/recipebook/SearchRecipeBookCategory EXTRA\n".to_vec()),
            ("SideRecipes.class", fs::read(classes.join("SideRecipes.class")).unwrap()),
        ]),
    ).unwrap();
    let server = launch(&inputs, "server", std::slice::from_ref(&side));
    assert_eq!(server["failed"], serde_json::json!([]), "{server}");
    assert_eq!(
        counted(&server),
        BTreeMap::from([(
            "net/minecraft/client/gui/screens/recipebook/SearchRecipeBookCategory#<load>()V"
                .to_owned(),
            2
        )]),
        "{server}"
    );
    let client = launch(&inputs, "client", &[side]);
    assert_eq!(client["verdict"], "ran-clean", "{client}");
}

/// Reader.java runs the pinned Loader visitor itself. A stub is a field,
/// not an initialized entry in the enum's values array.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn recipe_book_extension_without_a_mixin_only_adds_a_stub() {
    let Some(inputs) = inputs() else { return };
    let work = work("recipe-stub");
    let src = work.0.join("Cook.java");
    let stub = work.0.join("RecipeBookType.java");
    fs::write(
        &stub,
        r#"package net.minecraft.world.inventory;
public enum RecipeBookType { CRAFTING, FURNACE, BLAST_FURNACE, SMOKER, EXTRA }"#,
    )
    .unwrap();
    fs::write(
        &src,
        r#"import net.minecraft.world.inventory.RecipeBookType;
import static net.minecraft.world.inventory.RecipeBookType.*;
public class Cook {
    static int select(RecipeBookType t) {
        return switch (t) { case SMOKER -> 1; case CRAFTING -> 2; default -> 3; };
    }
    public static void server() throws Exception {
        var field = RecipeBookType.class.getField("EXTRA");
        if (!field.isEnumConstant() || field.getModifiers() != 16409 || EXTRA != null)
            throw new AssertionError("invalid stub");
        var v = RecipeBookType.values();
        if (v == RecipeBookType.values() || v.length != 4 || v[0] != CRAFTING || v[1] != FURNACE
                || v[2] != BLAST_FURNACE || v[3] != SMOKER || select(SMOKER) != 1
                || select(CRAFTING) != 2 || select(FURNACE) != 3) throw new AssertionError("enum order");
        var constants = RecipeBookType.class.getEnumConstants();
        if (constants.length != 4) throw new AssertionError();
        for (int i = 0; i < v.length; i++) {
            if (v[i].ordinal() != i || constants[i] != v[i] || RecipeBookType.valueOf(v[i].name()) != v[i])
                throw new AssertionError("identity");
        }
        try {
            RecipeBookType.valueOf("EXTRA");
            throw new AssertionError("initialized the stub");
        } catch (IllegalArgumentException expected) {
            if (!"No enum constant net.minecraft.world.inventory.RecipeBookType.EXTRA".equals(expected.getMessage()))
                throw expected;
        }
    }
}"#,
    )
    .unwrap();
    let classes = work.0.join("classes");
    javac(&[], &[stub, src], &classes);
    let mut entries = vec![
        ("fabric.mod.json", br#"{"schemaVersion":1,"id":"cook","version":"1","accessWidener":"cook.ct","entrypoints":{"server":["Cook::server"]}}"#.to_vec()),
        ("cook.ct", b"classTweaker v2 official\ntransitive-extend-enum net/minecraft/world/inventory/RecipeBookType EXTRA\n".to_vec()),
        ("Cook.class", fs::read(classes.join("Cook.class")).unwrap()),
    ];
    if let Ok(map) = fs::read(classes.join("Cook$1.class")) {
        entries.push(("Cook$1.class", map));
    }
    let cook = work.0.join("cook.jar");
    fs::write(&cook, jar(&entries)).unwrap();
    let server = launch(&inputs, "server", std::slice::from_ref(&cook));
    assert_eq!(server["verdict"], "ran-clean", "{server}");

    // No proof about the post-Mixin enum in this case. Keep the guard.
    entries[0].1 = br#"{"schemaVersion":1,"id":"cook","version":"1","mixins":[],"accessWidener":"cook.ct","entrypoints":{"server":["Cook::server"]}}"#.to_vec();
    fs::write(&cook, jar(&entries)).unwrap();
    let guarded = launch(&inputs, "server", &[cook]);
    assert!(
        guarded["failed"].to_string().contains("extend-enum"),
        "{guarded}"
    );
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn class_for_name_initializes_resource_keys_before_the_next_factory() {
    let Some(inputs) = inputs() else { return };
    let work = work("resource-key-reflection");
    let classes = work.0.join("classes");
    let cp = format!("{}:{}", inputs.cp, inputs.loader.display());
    javac(
        &["-cp", &cp],
        &[Path::new(CASES).join("ResourceKeyReflection.java")],
        &classes,
    );
    let path = work.0.join("keys.jar");
    let class = "probe/ResourceKeyReflection.class";
    let broken = "probe/ResourceKeyReflection$Broken.class";
    fs::write(&path, jar(&[
        ("fabric.mod.json", br#"{"schemaVersion":1,"id":"key_reflection","version":"1.0.0","entrypoints":{"preLaunch":["probe.ResourceKeyReflection::beforeBootstrap"],"main":["probe.ResourceKeyReflection"],"server":["probe.ResourceKeyReflection::unverified"]}}"#.to_vec()),
        (class, fs::read(classes.join(class)).unwrap()),
        (broken, fs::read(classes.join(broken)).unwrap()),
    ])).unwrap();
    let report = launch(&inputs, "main", std::slice::from_ref(&path));
    assert_eq!(report["verdict"], "ran-clean", "{report}");

    let early = launch(&inputs, "preLaunch", std::slice::from_ref(&path));
    assert_eq!(early["failed"], serde_json::json!([]), "{early}");
    assert_eq!(early["bridge_refusals"], serde_json::json!([]), "{early}");
    assert_eq!(
        counted(&early),
        BTreeMap::from([(
            "java/lang/Class#forName(Ljava/lang/String;)Ljava/lang/Class;".into(),
            2
        )]),
        "{early}"
    );

    // A parent with the right name but different bytes must never be run.
    let stub = work.0.join("Noises.java");
    fs::write(
        &stub,
        r#"package net.minecraft.world.level.levelgen;
public class Noises {
    static { if (true) throw new AssertionError("initialized a replacement parent"); }
}"#,
    )
    .unwrap();
    let overlay = work.0.join("overlay");
    javac(&[], &[stub], &overlay);
    let changed = with_changed_facts(&work, &inputs);
    let shadow = Inputs {
        cp: format!("{}:{}", overlay.display(), inputs.cp),
        ..inputs
    };
    for inputs in [changed, shadow] {
        let report = launch(&inputs, "server", std::slice::from_ref(&path));
        assert_eq!(report["failed"], serde_json::json!([]), "{report}");
        assert_eq!(
            counted(&report),
            BTreeMap::from([(
                "java/lang/Class#forName(Ljava/lang/String;)Ljava/lang/Class;".into(),
                1
            )]),
            "{report}"
        );
    }
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn resource_keys_retain_their_identifiers_only_while_live() {
    run_key_fixture("ResourceKeyLifetime", "main");
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn static_identifier_registration_keeps_the_first_key_location() {
    run_key_fixture("StaticIdentifierRegistration", "main");
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn reflective_key_owners_cross_bootstrap_only_with_live_generations() {
    run_key_fixture("KeyOwnerBootstrap", "preLaunch,main");
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn resource_keys_cross_bootstrap_only_if_still_live() {
    run_key_fixture("ResourceKeyBootstrap", "preLaunch,main");
}

fn run_key_fixture(class: &str, stages: &str) {
    let Some(inputs) = inputs() else { return };
    let work = work(class);
    let classes = work.0.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let cp = format!("{}:{}", inputs.cp, inputs.loader.display());
    javac(
        &["-cp", &cp],
        &[Path::new(CASES).join(format!("{class}.java"))],
        &classes,
    );
    let path = work.0.join("keys.jar");
    let entrypoints: BTreeMap<_, _> = stages
        .split(',')
        .map(|stage| (stage, [format!("probe.{class}")]))
        .collect();
    let metadata = serde_json::json!({
        "schemaVersion": 1, "id": "key_lifetime", "version": "1.0.0", "entrypoints": entrypoints
    });
    let file = format!("probe/{class}.class");
    fs::write(
        &path,
        jar(&[
            ("fabric.mod.json", metadata.to_string().into_bytes()),
            (&file, fs::read(classes.join(&file)).unwrap()),
        ]),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .current_dir(&work.0)
        .args(["run", "--kind", stages, "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .env("DECAF_JVM_OPTS", "-Xmx192m")
        .arg(path);
    let rep = report_of(command);
    assert_eq!(
        rep["entrypoints"].as_array().unwrap().len(),
        entrypoints.len(),
        "{rep}"
    );
    assert_eq!(rep["failed"], serde_json::json!([]), "{rep}");
    assert_eq!(rep["bridge_refusals"], serde_json::json!([]), "{rep}");
    assert_eq!(rep["unknown_host_call_count"], 0, "{rep}");
}

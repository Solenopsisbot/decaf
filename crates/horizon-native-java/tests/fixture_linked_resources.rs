//! A linked jar's resources reach `Class.getResourceAsStream`/`getResource`
//! (`linked_resources.rs`).
//!
//! `fixtures/linked_resources/Probe.java` printed `lib|own|absent|true` on JDK 25
//! (`jdk-25.0.5+8`) with `java -cp own.jar:lib.jar`: `own.jar` holds the probe
//! and `shared.properties` (`from=own`), `lib.jar` holds
//! `lib-defaults.properties` and its own `shared.properties` (both
//! `from=lib`). The class path's first jar answers a name both hold.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{NativeJar, StdHost, Value};
use javac_fixture::Fixture;
use std::io::Write;
use zip::write::SimpleFileOptions;

const PROBE: &str = include_str!("fixtures/linked_resources/Probe.java");

fn jar(entries: &[(&str, &[u8])]) -> NativeJar {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn a_linked_jars_resources_follow_the_running_jars() {
    let fixture = Fixture::build_with_lib(
        "linked-resources",
        &[("demo/Probe.java", PROBE)],
        &[("shared.properties", b"from=own\n")],
    );
    let lib = jar(&[
        (
            "fabric.mod.json",
            br#"{"id":"resource-lib","version":"1.0"}"#,
        ),
        ("lib-defaults.properties", b"from=lib\n"),
        ("shared.properties", b"from=lib\n"),
    ]);
    // Only the explicit own.jar:lib.jar fixture establishes precedence.
    let mut unknown = fixture.jar.seed_host(StdHost::new());
    unknown.link_jar("lib", &lib).unwrap();
    // Isolate the collision. The later missing.properties lookup in run()
    // would otherwise produce the same refusal even with a wrong first hit.
    let result = fixture.jar.invoke_method_with_args(
        "demo/Probe",
        "read",
        "(Ljava/lang/String;)Ljava/lang/String;",
        None,
        &[Value::Ref(Some("/shared.properties".into()))],
        &mut unknown,
    );
    assert!(
        matches!(result, Err(horizon_native_java::NativeError::UnknownValueUsed { ref call }) if call.name == "getResourceAsStream"),
        "{result:?}"
    );
    assert_eq!(unknown.unknown_host_call_count(), 1);
    let mut host = fixture
        .jar
        .seed_host(StdHost::new().with_complete_resources());
    host.link_jar("lib", &lib).unwrap();
    let answer = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "run",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap();
    assert_eq!(answer, Value::Ref(Some("lib|own|absent|true".into())));
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn common_metadata_can_come_from_an_unlinked_code_source() {
    let fixture = Fixture::build("common-resources", &[("demo/Probe.java", PROBE)]);
    for name in [
        "fabric.mod.json",
        "META-INF/MANIFEST.MF",
        "META-INF/neoforge.mods.toml",
        "META-INF/mods.toml",
        "pack.mcmeta",
    ] {
        let mut host = fixture
            .jar
            .seed_host(StdHost::new())
            .with_resource_bytes(name, b"from=own\n".to_vec());
        let result = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "read",
            "(Ljava/lang/String;)Ljava/lang/String;",
            None,
            &[Value::Ref(Some(format!("/{name}")))],
            &mut host,
        );
        assert!(
            matches!(&result, Err(horizon_native_java::NativeError::UnknownValueUsed { call }) if call.name == "getResourceAsStream"),
            "{name}: {result:?}"
        );
        assert_eq!(host.unknown_host_call_count(), 1);
    }
}

#[test]
fn find_path_returns_an_absolute_entry_on_the_mod_zip_filesystem() {
    let fixture = Fixture::build_with_lib(
        "container-path",
        &[
            (
                "net/fabricmc/loader/api/FabricLoader.java",
                r#"package net.fabricmc.loader.api;
public interface FabricLoader {
    static FabricLoader getInstance() { throw new AssertionError(); }
    java.util.Optional<ModContainer> getModContainer(String id);
}"#,
            ),
            (
                "net/fabricmc/loader/api/ModContainer.java",
                r#"package net.fabricmc.loader.api;
public interface ModContainer {
    java.util.Optional<java.nio.file.Path> findPath(String name);
}"#,
            ),
            (
                "demo/Probe.java",
                r#"package demo;
import java.nio.file.*;
import net.fabricmc.loader.api.*;
public class Probe {
    static String entry(String name) {
        ModContainer mod = FabricLoader.getInstance().getModContainer("probe-fixture").get();
        Path p = mod.findPath(name).get();
        if (!p.isAbsolute() || !Files.exists(p) || !Files.isRegularFile(p)) return "missing";
        Path disk = Path.of(p.toString());
        if (p.equals(disk) || Files.exists(disk)) return "disk";
        return p.toString();
    }
}"#,
            ),
        ],
        &[("assets/demo/x", b"inside")],
    );
    let mut host = fixture.jar.seed_host(
        StdHost::new()
            .with_sandbox_paths()
            .with_strict_unknown_host_calls(),
    );
    for name in ["fabric.mod.json", "assets/demo/x"] {
        let result = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "entry",
            "(Ljava/lang/String;)Ljava/lang/String;",
            None,
            &[Value::Ref(Some(name.into()))],
            &mut host,
        );
        assert!(
            matches!(&result, Ok(Value::Ref(Some(path))) if path == &format!("/{name}")),
            "{name}: {result:?}"
        );
    }
    assert_eq!(host.unknown_host_call_count(), 0);
}

/// PR #749, the NeoForge question. FML 12.0.12 (NeoForge 26.3.0.101) gives a
/// mod jar a named module, and JDK 25's `Class.getResourceAsStream` on a class
/// in a named module reads `ClassLoader.findResource(module, name)` for a name
/// it cannot encapsulate, which FML's `ModuleClassLoader` answers from that
/// module's jar alone (javap of `java.lang.Class` on Temurin 25.0.5+8 and of
/// `loader-12.0.12.jar`). So a NeoForge mod reads its own copy of the common
/// metadata names, or `null`, whatever a linked jar ships, and nothing counts.
/// The same classes as a Fabric mod still count
/// (`common_metadata_can_come_from_an_unlinked_code_source`), and so does a
/// multi-release jar's versioned copy (`JarFile.runtimeVersion()` lookup).
#[test]
fn a_neoforge_mod_reads_common_metadata_from_its_own_module() {
    let fixture = Fixture::build("own-module-resources", &[("demo/Probe.java", PROBE)]);
    let toml = b"modLoader = \"javafml\"\nloaderVersion = \"[1,)\"\nlicense = \"MIT\"\nfrom = \"own\"\n[[mods]]\nmodId = \"probe\"\nversion = \"1.0\"\n";
    let manifest = b"Manifest-Version: 1.0\nfrom: own\n";
    let neoforge = fixture.repacked(&[
        ("META-INF/neoforge.mods.toml", toml),
        ("META-INF/MANIFEST.MF", manifest),
    ]);
    let lib = jar(&[
        (
            "META-INF/neoforge.mods.toml",
            b"modLoader = \"javafml\"\nloaderVersion = \"[1,)\"\nlicense = \"MIT\"\nfrom = \"lib\"\n[[mods]]\nmodId = \"lib\"\nversion = \"1.0\"\n",
        ),
        ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\nfrom: lib\n"),
        ("pack.mcmeta", b"from=lib\n"),
        ("fabric.mod.json", br#"{"id":"resource-lib","version":"1.0"}"#),
    ]);
    let read = |jar: &NativeJar, host: &mut StdHost, name: &str| {
        jar.invoke_method_with_args(
            "demo/Probe",
            "read",
            "(Ljava/lang/String;)Ljava/lang/String;",
            None,
            &[Value::Ref(Some(name.into()))],
            host,
        )
    };
    let mut host = neoforge.seed_host(StdHost::new().with_strict_unknown_host_calls());
    host.link_jar("lib", &lib).unwrap();
    for (name, expected) in [
        ("/META-INF/neoforge.mods.toml", "\"own\""),
        ("/META-INF/MANIFEST.MF", "own"),
        ("/pack.mcmeta", "absent"),
        ("/fabric.mod.json", "absent"),
        ("/META-INF/mods.toml", "absent"),
    ] {
        let result = read(&neoforge, &mut host, name);
        assert_eq!(result.unwrap(), Value::Ref(Some(expected.into())), "{name}");
    }
    assert_eq!(host.unknown_host_call_count(), 0);

    let versioned = fixture.repacked(&[
        ("META-INF/neoforge.mods.toml", toml),
        (
            "META-INF/MANIFEST.MF",
            b"Manifest-Version: 1.0\nMulti-Release: true\n",
        ),
        ("pack.mcmeta", b"from=base\n"),
        ("META-INF/versions/21/pack.mcmeta", b"from=21\n"),
    ]);
    let mut host = versioned.seed_host(StdHost::new().with_strict_unknown_host_calls());
    let result = read(&versioned, &mut host, "/pack.mcmeta");
    assert!(
        matches!(&result, Err(horizon_native_java::NativeError::UnknownHostCall(call)) if call.name == "getResourceAsStream"),
        "{result:?}"
    );
}

/// The own-module answer comes from the running jar's own copy only. When the
/// jar ships a common name but its bytes were not kept (an entry over the
/// per-entry cap, or one read after the resource budget ran out), the host's
/// merged table may hold a linked jar's copy under that name. FML's module
/// lookup never reads another jar, so the stream must not be the linked copy:
/// the call counts instead (found in the PR #749 re-review).
#[test]
fn a_neoforge_mod_never_streams_a_linked_copy_of_its_own_unkept_entry() {
    const TOML: &[u8] = b"modLoader = \"javafml\"\nloaderVersion = \"[1,)\"\nlicense = \"MIT\"\n[[mods]]\nmodId = \"probe\"\nversion = \"1.0\"\n";
    let check = |label: &str, own: NativeJar| {
        let lib = jar(&[
            ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\n"),
            ("pack.mcmeta", b"from=lib\n"),
        ]);
        let mut host = own.seed_host(StdHost::new().with_strict_unknown_host_calls());
        host.link_jar("lib", &lib).unwrap();
        let result = own.invoke_method_with_args(
            "demo/Probe",
            "read",
            "(Ljava/lang/String;)Ljava/lang/String;",
            None,
            &[Value::Ref(Some("/pack.mcmeta".into()))],
            &mut host,
        );
        assert!(
            !matches!(&result, Ok(Value::Ref(Some(text))) if text == "lib"),
            "{label}: the running jar's /pack.mcmeta streamed the linked jar's bytes: {result:?}"
        );
        assert!(
            result.is_err() || host.unknown_host_call_count() > 0,
            "{label}: an unkept own entry must count, got {result:?} with no count"
        );
    };

    let fixture = Fixture::build("own-module-unkept", &[("demo/Probe.java", PROBE)]);
    let mut big = b"from=own\n#".to_vec();
    big.resize(4 * 1024 * 1024 + 16, b'x');
    big.push(b'\n');
    check(
        "over the entry cap",
        fixture.repacked(&[("META-INF/neoforge.mods.toml", TOML), ("pack.mcmeta", &big)]),
    );

    let blob = vec![0u8; 4 * 1024 * 1024];
    let names: Vec<String> = (0..8).map(|i| format!("assets/probe/big{i}.bin")).collect();
    let mut extra: Vec<(&str, &[u8])> = vec![("META-INF/neoforge.mods.toml", TOML)];
    for name in &names {
        extra.push((name.as_str(), &blob));
    }
    extra.push(("pack.mcmeta", b"from=own\n"));
    check("past the resource budget", fixture.repacked(&extra));
}

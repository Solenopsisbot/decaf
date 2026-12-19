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

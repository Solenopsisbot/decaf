//! JVMS §4.1 `super_class == 0` parser & hierarchy-walk fixture.
//!
//! `java/lang/Object` is the only class file permitted to encode `super_class = 0`.
//! Every other class (and every interface) must name a valid constant-pool Class entry.
//! When `java/lang/Object.class` is parsed and held in `Runtime`, superclass walks,
//! `instanceof`/`checkcast`, array store checks, reflection, exception matching, and
//! default interface method resolution must terminate cleanly and match JDK 25.

use horizon_native_java::{ClassFile, NativeError, NativeJar, StdHost, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use zip::write::SimpleFileOptions;

const PROBE: &str = include_str!("fixtures/object_superclass_parser/demo/Probe.java");
const JAVA25: &str = include_str!("fixtures/object_superclass_parser/java25.txt");

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "horizon-object-super-{tag}-{}-{unique}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Locate the active JDK home from `JAVA_HOME`, falling back to `java -XshowSettings:properties`.
fn jdk_home() -> PathBuf {
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        let path = PathBuf::from(home);
        if path.join("lib").join("modules").is_file() {
            return path;
        }
    }
    let output = Command::new("java")
        .args(["-XshowSettings:properties", "-version"])
        .output()
        .expect("run `java -XshowSettings:properties -version`");
    assert!(output.status.success(), "java -version failed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("java.home = ") {
            let path = PathBuf::from(rest.trim());
            if path.join("lib").join("modules").is_file() {
                return path;
            }
        }
    }
    panic!("could not locate JDK home with lib/modules");
}

/// Extract the real `java/lang/Object.class` from the JDK's `lib/modules` via `jimage`.
fn extract_jdk_object_class() -> Vec<u8> {
    let home = jdk_home();
    let jimage = home.join("bin").join("jimage");
    let modules = home.join("lib").join("modules");
    let dir = TempDir::new("jimage");
    let status = Command::new(&jimage)
        .args(["extract", "--include=/java.base/java/lang/Object.class"])
        .arg(format!("--dir={}", dir.path().display()))
        .arg(&modules)
        .status()
        .expect("run jimage extract");
    assert!(status.success(), "jimage extract failed");
    let class_path = dir
        .path()
        .join("java.base")
        .join("java")
        .join("lang")
        .join("Object.class");
    fs::read(&class_path).expect("read extracted java/lang/Object.class")
}

/// Assemble a minimal valid JVMS class file with configurable `access_flags`, `this_class`,
/// and optional `super_class` (`None` encodes `super_class = 0`).
fn minimal_class_bytes(access_flags: u16, this_name: &str, super_name: Option<&str>) -> Vec<u8> {
    let mut out = Vec::new();
    // Magic + minor 0 + major 65 (Java 21)
    out.extend_from_slice(&0xCAFE_BABEu32.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&65u16.to_be_bytes());

    // Constant pool:
    // #1: Utf8(this_name)
    // #2: Class(#1)
    // If super_name is Some(s):
    // #3: Utf8(s)
    // #4: Class(#3)
    let cp_count: u16 = if super_name.is_some() { 5 } else { 3 };
    out.extend_from_slice(&cp_count.to_be_bytes());

    // #1 Utf8(this_name)
    out.push(1);
    out.extend_from_slice(&(this_name.len() as u16).to_be_bytes());
    out.extend_from_slice(this_name.as_bytes());
    // #2 Class(#1)
    out.push(7);
    out.extend_from_slice(&1u16.to_be_bytes());

    let super_index: u16 = if let Some(s) = super_name {
        // #3 Utf8(s)
        out.push(1);
        out.extend_from_slice(&(s.len() as u16).to_be_bytes());
        out.extend_from_slice(s.as_bytes());
        // #4 Class(#3)
        out.push(7);
        out.extend_from_slice(&3u16.to_be_bytes());
        4
    } else {
        0
    };

    out.extend_from_slice(&access_flags.to_be_bytes());
    out.extend_from_slice(&2u16.to_be_bytes()); // this_class = #2
    out.extend_from_slice(&super_index.to_be_bytes()); // super_class
    out.extend_from_slice(&0u16.to_be_bytes()); // interfaces_count
    out.extend_from_slice(&0u16.to_be_bytes()); // fields_count
    out.extend_from_slice(&0u16.to_be_bytes()); // methods_count
    out.extend_from_slice(&0u16.to_be_bytes()); // attributes_count
    out
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files_under(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

fn parse_expected(text: &str) -> BTreeMap<&str, &str> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.split_once('=')
                .unwrap_or_else(|| panic!("bad oracle line: {line:?}"))
        })
        .collect()
}

#[test]
fn parses_real_jdk_object_class() {
    let bytes = extract_jdk_object_class();
    let class = ClassFile::parse(&bytes).expect("real JDK java/lang/Object.class must parse");
    assert_eq!(class.name, "java/lang/Object");
    assert!(
        class.super_name.is_empty(),
        "java/lang/Object must have an empty super_name, got {:?}",
        class.super_name
    );
    assert!(class.method("<init>", "()V").is_some());
    assert!(class.method("equals", "(Ljava/lang/Object;)Z").is_some());
    assert!(class.method("hashCode", "()I").is_some());
    assert!(class.method("toString", "()Ljava/lang/String;").is_some());
    assert!(class.method("getClass", "()Ljava/lang/Class;").is_some());
    assert_eq!(
        class.write().expect("Object.class must round-trip"),
        bytes,
        "Object.class write() must preserve bytes"
    );
}

#[test]
fn rejects_zero_super_class_on_non_object_and_interface() {
    let non_object = minimal_class_bytes(0x0021, "demo/NoSuper", None);
    let err = ClassFile::parse(&non_object).expect_err("non-Object with super_class=0 must fail");
    assert!(
        matches!(err, NativeError::InvalidClass(_)),
        "expected InvalidClass, got {err:?}"
    );

    let iface_named_object = minimal_class_bytes(0x0601, "java/lang/Object", None);
    let err =
        ClassFile::parse(&iface_named_object).expect_err("interface with super_class=0 must fail");
    assert!(
        matches!(err, NativeError::InvalidClass(_)),
        "expected InvalidClass, got {err:?}"
    );

    let with_super = minimal_class_bytes(0x0021, "demo/WithSuper", Some("java/lang/Object"));
    let parsed = ClassFile::parse(&with_super).expect("ordinary class must parse");
    assert_eq!(parsed.name, "demo/WithSuper");
    assert_eq!(parsed.super_name, "java/lang/Object");

    let synthetic_object = minimal_class_bytes(0x0021, "java/lang/Object", None);
    let parsed = ClassFile::parse(&synthetic_object).expect("synthetic Object must parse");
    assert_eq!(parsed.name, "java/lang/Object");
    assert!(parsed.super_name.is_empty());
}

#[test]
fn runtime_with_loaded_object_class_matches_jdk25() {
    let object_bytes = extract_jdk_object_class();
    let dir = TempDir::new("runtime");
    let src = dir.path().join("src").join("demo").join("Probe.java");
    let classes = dir.path().join("classes");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::create_dir_all(&classes).unwrap();
    fs::write(&src, PROBE).unwrap();

    let javac = jdk_home().join("bin").join("javac");
    let status = Command::new(&javac)
        .args(["--release", "21", "-d"])
        .arg(&classes)
        .arg(&src)
        .status()
        .expect("run javac");
    assert!(status.success(), "javac failed for Probe.java");

    let mut jar_buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut jar_buf);
        zip.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(
            br#"{"schemaVersion":1,"id":"object-super-probe","version":"1.0","entrypoints":{"main":"demo.Probe"}}"#,
        )
        .unwrap();
        zip.start_file("java/lang/Object.class", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&object_bytes).unwrap();
        for class_file in files_under(&classes.join("demo")) {
            let rel = class_file
                .strip_prefix(&classes)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            zip.start_file(rel, SimpleFileOptions::default()).unwrap();
            zip.write_all(&fs::read(&class_file).unwrap()).unwrap();
        }
        zip.finish().unwrap();
    }

    let jar = NativeJar::from_bytes(jar_buf.get_ref())
        .expect("jar containing java/lang/Object.class must load");

    let expected = parse_expected(JAVA25);
    for (method, want) in expected {
        let mut host = StdHost::default();
        let value = jar
            .invoke_method(
                "demo/Probe",
                method,
                "()Ljava/lang/String;",
                None,
                &mut host,
            )
            .unwrap_or_else(|err| panic!("{method} failed: {err:?}"));
        let got = match value {
            Value::Ref(Some(text)) => text,
            other => panic!("{method} returned non-string: {other:?}"),
        };
        assert_eq!(got, want, "JDK 25 mismatch in {method}");
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "{method} recorded unexpected unknown host calls"
        );
    }
}

//! `MethodHandles.Lookup#findStatic`/`findVirtual`/`findConstructor` on a
//! library type whose class file the runtime does not hold (issue #742).
//!
//! The probe compiles with a nested interface and a nested class, but the jar
//! carries only `Probe.class`: the nested class files stay out, so the model
//! holds no method or constructor table for them. The lookups cannot be
//! answered either way and must be counted rather than throw
//! `NoSuchMethodException`. A miss on the held `Probe` class itself must still
//! throw `NoSuchMethodException` and count nothing.

#[path = "support/scratch.rs"]
mod scratch;

use horizon_native_java::{NativeJar, StdHost, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use zip::write::SimpleFileOptions;

const PROBE: &str = r##"package demo;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

public class Probe {
    public interface Library {
        Object iterator();

        static Library create() {
            return null;
        }
    }

    public static class LibraryClass {
        public LibraryClass() {}
    }

    public static String unheldLibraryLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findVirtual(Library.class, "iterator", MethodType.methodType(Object.class));
            out += "v-counted";
        } catch (NoSuchMethodException missing) {
            out += "v-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(Library.class, "create", MethodType.methodType(Library.class));
            out += "|s-counted";
        } catch (NoSuchMethodException missing) {
            out += "|s-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findConstructor(LibraryClass.class, MethodType.methodType(void.class));
            out += "|c-counted";
        } catch (NoSuchMethodException missing) {
            out += "|c-no-such-method";
        }
        return out;
    }

    public static String nonVoidConstructorLookup() throws Throwable {
        try {
            MethodHandles.publicLookup()
                .findConstructor(LibraryClass.class, MethodType.methodType(LibraryClass.class));
            return "found";
        } catch (NoSuchMethodException missing) {
            return "no-such-method";
        }
    }

    public static String reservedLookupNames() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findStatic(Library.class, "<clinit>", MethodType.methodType(void.class));
            out += "s-found";
        } catch (NoSuchMethodException missing) {
            out += "s-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(Library.class, "<init>", MethodType.methodType(void.class));
            out += "|v-found";
        } catch (NoSuchMethodException missing) {
            out += "|v-no-such-method";
        }
        return out;
    }

    public static String heldClassMiss() throws Throwable {
        try {
            MethodHandles.publicLookup()
                .findVirtual(Probe.class, "missing", MethodType.methodType(void.class));
            return "found";
        } catch (NoSuchMethodException missing) {
            return "no-such-method";
        }
    }

    public static String arrayVirtualLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findVirtual(String[].class, "iterator", MethodType.methodType(java.util.Iterator.class));
            out += "iterator-found";
        } catch (NoSuchMethodException missing) {
            out += "iterator-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(String[].class, "toString", MethodType.methodType(String.class));
            out += "|toString-not-miss";
        } catch (NoSuchMethodException missing) {
            out += "|toString-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(String[].class, "clone", MethodType.methodType(Object.class));
            out += "|clone-not-miss";
        } catch (NoSuchMethodException missing) {
            out += "|clone-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(String[].class, "clone", MethodType.methodType(String[].class));
            out += "|cloneArray-found";
        } catch (NoSuchMethodException missing) {
            out += "|cloneArray-no-such-method";
        }
        return out;
    }

    public static String primitiveAndArrayLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findConstructor(int.class, MethodType.methodType(void.class));
            out += "c-found";
        } catch (NoSuchMethodException missing) {
            out += "c-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findConstructor(String[].class, MethodType.methodType(void.class));
            out += "|ac-found";
        } catch (NoSuchMethodException missing) {
            out += "|ac-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(int.class, "missing", MethodType.methodType(void.class));
            out += "|s-found";
        } catch (NoSuchMethodException missing) {
            out += "|s-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(int.class, "missing", MethodType.methodType(void.class));
            out += "|v-found";
        } catch (NoSuchMethodException missing) {
            out += "|v-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(String[].class, "valueOf", MethodType.methodType(String.class, String.class));
            out += "|as-found";
        } catch (NoSuchMethodException missing) {
            out += "|as-no-such-method";
        }
        return out;
    }
}
"##;

fn javac() -> PathBuf {
    std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into())
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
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

struct Fixture {
    root: PathBuf,
    jar: NativeJar,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn build(test: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = scratch::unique_path(&format!(
            "horizon-native-java-library-lookup-{test}-{}-{unique}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut fixture = Self {
            root,
            jar: NativeJar::default(),
        };
        let classes = fixture.root.join("classes");
        let file = fixture.root.join("src/demo/Probe.java");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, PROBE).unwrap();
        let status = Command::new(javac())
            .args(["--release", "21", "-d"])
            .arg(&classes)
            .arg(&file)
            .status()
            .unwrap();
        assert!(
            status.success(),
            "javac failed for library-lookup fixture {test}"
        );

        let jar_path = fixture.root.join("library-lookup.jar");
        let mut zip = zip::ZipWriter::new(fs::File::create(&jar_path).unwrap());
        zip.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(
            br#"{"id":"library-lookup-fixture","version":"1.0","entrypoints":{"main":"demo.Probe"}}"#,
        )
        .unwrap();
        for class in files_under(&classes.join("demo")) {
            // Only Probe.class goes into the jar: the nested Library and
            // LibraryClass class files stay out, so the runtime holds no
            // method table for them.
            if class.file_name().unwrap().to_str().unwrap().contains('$') {
                continue;
            }
            let entry = class
                .strip_prefix(&classes)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            zip.start_file(entry, SimpleFileOptions::default()).unwrap();
            zip.write_all(&fs::read(class).unwrap()).unwrap();
        }
        zip.finish().unwrap();

        fixture.jar = NativeJar::from_path(&jar_path).unwrap();
        fixture
    }

    fn text_and_count(&self, method: &str) -> (String, usize) {
        let mut host = self.jar.seed_host(StdHost::new());
        let text = match self
            .jar
            .invoke_method_with_args(
                "demo/Probe",
                method,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            )
            .unwrap_or_else(|error| panic!("{method} failed: {error}"))
        {
            Value::Ref(Some(text)) => text,
            other => panic!("{method} did not return a string: {other:?}"),
        };
        (text, host.unknown_host_call_count())
    }
}

#[test]
fn unheld_library_lookups_are_counted_instead_of_no_such_method() {
    let fixture = Fixture::build("unheld");
    let (text, counted) = fixture.text_and_count("unheldLibraryLookups");
    assert_eq!(text, "v-counted|s-counted|c-counted");
    assert_eq!(counted, 3, "each unheld library lookup should be counted");
}

#[test]
fn reserved_lookup_names_throw_no_such_method_without_counting() {
    let fixture = Fixture::build("reserved");
    let (text, counted) = fixture.text_and_count("reservedLookupNames");
    assert_eq!(text, "s-no-such-method|v-no-such-method");
    assert_eq!(counted, 0);
}

#[test]
fn a_miss_on_a_held_class_still_throws_no_such_method() {
    let fixture = Fixture::build("held");
    let (text, counted) = fixture.text_and_count("heldClassMiss");
    assert_eq!(text, "no-such-method");
    assert_eq!(counted, 0);
}

#[test]
fn non_void_constructor_descriptor_is_a_definite_miss() {
    let fixture = Fixture::build("non-void-ctor");
    let (text, counted) = fixture.text_and_count("nonVoidConstructorLookup");
    assert_eq!(text, "no-such-method");
    assert_eq!(counted, 0);
}

#[test]
fn primitive_and_array_lookups_throw_no_such_method_without_counting() {
    let fixture = Fixture::build("primitive-array");
    let (text, counted) = fixture.text_and_count("primitiveAndArrayLookups");
    assert_eq!(
        text,
        "c-no-such-method|ac-no-such-method|s-no-such-method|v-no-such-method|as-no-such-method"
    );
    assert_eq!(counted, 0);
}

#[test]
fn array_virtual_lookup_misses_are_definite_but_inherited_methods_remain_valid() {
    let fixture = Fixture::build("array-virtual");
    let (text, counted) = fixture.text_and_count("arrayVirtualLookups");
    assert_eq!(
        text,
        "iterator-no-such-method|toString-not-miss|clone-not-miss|cloneArray-no-such-method"
    );
    assert_eq!(counted, 2);
}

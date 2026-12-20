#![allow(dead_code)]

//! A probe jar compiled at test time with `javac`, for the JDK and game model
//! fixtures. Only the `demo/` classes ship, so every call to a stubbed
//! platform class reaches the host's model, as it does for a real mod.
//!
//! Include it with `#[path = "support/javac_fixture.rs"] mod javac_fixture;`.

use horizon_native_java::{NativeJar, StdHost, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

/// A per-process build counter for fixture directories. Two tests in one test
/// binary can build the same fixture name on different threads in the same
/// clock tick (a CI VM's clock can be coarse), and a name made only from the
/// pid and the time then gives both threads one directory: one writes
/// `probe.jar` while the other reads it half-written (`Truncated`). The counter
/// makes every build's directory its own.
static BUILDS: AtomicU64 = AtomicU64::new(0);
use zip::write::SimpleFileOptions;

pub struct Fixture {
    root: PathBuf,
    pub jar: NativeJar,
    /// The `lib/` classes, packed as a jar of their own by
    /// [`Fixture::build_with_lib`], for a test to link beside `jar`.
    pub lib: Option<NativeJar>,
}

/// Resolve a corpus jar from the environment and fail loudly when it is not
/// available. Real-library tests use this instead of machine-specific paths.
pub fn required_real_jar(variables: &[&str]) -> PathBuf {
    let (variable, value) = variables
        .iter()
        .find_map(|variable| std::env::var_os(variable).map(|value| (*variable, value)))
        .unwrap_or_else(|| {
            panic!(
                "set one of {} to the real library jar",
                variables.join(", ")
            )
        });
    let path = PathBuf::from(value);
    assert!(
        path.is_file(),
        "{variable} does not point to a readable jar: {}",
        path.display()
    );
    path
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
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

impl Fixture {
    /// Compile `sources` (`(path, text)`, e.g. `("demo/Probe.java", ..)`) with
    /// `javac --release 21` and pack the `demo/` (and `demoprobe/`) classes as a
    /// Fabric jar with `demo.Probe` as its `main` entrypoint.
    pub fn build(test: &str, sources: &[(&str, &str)]) -> Self {
        Self::build_jars(test, sources, &[], false)
    }

    pub fn build_with_real_classpath(
        test: &str,
        sources: &[(&str, &str)],
        classpath: &Path,
        mod_json: &str,
    ) -> Self {
        Self::build_packed(
            test,
            sources,
            &[],
            false,
            "demo",
            Some(mod_json),
            Some(classpath),
        )
    }

    /// Compile a probe against a string classpath for lightweight fixtures.
    pub fn build_with_classpath<P: AsRef<Path>>(
        test: &str,
        sources: &[(&str, &str)],
        classpath: P,
    ) -> Self {
        Self::build_packed(
            test,
            sources,
            &[],
            false,
            "demo",
            None,
            Some(classpath.as_ref()),
        )
    }

    /// [`Self::build`] with byte-level patches applied to named compiled
    /// classes before they are packed. This keeps small JVM opcode probes
    /// hand-written without checking generated class files into the tree.
    pub fn build_with_patches(
        test: &str,
        sources: &[(&str, &str)],
        patches: &[(&str, fn(&mut [u8]))],
    ) -> Self {
        Self::build_packed_with_patches(test, sources, &[], false, "demo", None, None, patches)
    }

    /// [`Self::build`], with the `lib/` classes packed as a second jar
    /// (`lib`, a library the probe jar bundles or depends on) and `extra`
    /// `(entry, bytes)` files written into the probe jar.
    pub fn build_with_lib(test: &str, sources: &[(&str, &str)], extra: &[(&str, &[u8])]) -> Self {
        Self::build_jars(test, sources, extra, true)
    }

    pub fn build_with_lib_classpath<P: AsRef<Path>>(
        test: &str,
        sources: &[(&str, &str)],
        classpath: P,
    ) -> Self {
        Self::build_packed(
            test,
            sources,
            &[],
            true,
            "demo",
            None,
            Some(classpath.as_ref()),
        )
    }

    /// [`Self::build`], packing every compiled class into the probe jar, not
    /// only `demo/`'s (a probe whose jar classes sit in other packages).
    pub fn build_every_package(test: &str, sources: &[(&str, &str)]) -> Self {
        Self::build_packed(test, sources, &[], false, "", None, None)
    }

    /// [`Self::build`] with `mod_json` as the jar's `fabric.mod.json` (its own
    /// entrypoints).
    pub fn build_with_mod_json(test: &str, sources: &[(&str, &str)], mod_json: &str) -> Self {
        Self::build_packed(test, sources, &[], false, "demo", Some(mod_json), None)
    }

    /// [`Self::build_with_mod_json`], with `extra` `(entry, bytes)` files written into the probe
    /// jar (a mod's own resources).
    #[allow(dead_code)]
    pub fn build_with_mod_json_and_extra(
        test: &str,
        sources: &[(&str, &str)],
        mod_json: &str,
        extra: &[(&str, &[u8])],
    ) -> Self {
        Self::build_packed(test, sources, extra, false, "demo", Some(mod_json), None)
    }

    fn build_jars(
        test: &str,
        sources: &[(&str, &str)],
        extra: &[(&str, &[u8])],
        with_lib: bool,
    ) -> Self {
        Self::build_packed(test, sources, extra, with_lib, "demo", None, None)
    }

    /// Compile `sources` and pack the classes under `packed` (every class
    /// for `""`) into the probe jar.
    fn build_packed(
        test: &str,
        sources: &[(&str, &str)],
        extra: &[(&str, &[u8])],
        with_lib: bool,
        packed: &str,
        mod_json: Option<&str>,
        classpath: Option<&Path>,
    ) -> Self {
        Self::build_packed_with_patches(
            test,
            sources,
            extra,
            with_lib,
            packed,
            mod_json,
            classpath,
            &[],
        )
    }

    fn build_packed_with_patches(
        test: &str,
        sources: &[(&str, &str)],
        extra: &[(&str, &[u8])],
        with_lib: bool,
        packed: &str,
        mod_json: Option<&str>,
        classpath: Option<&Path>,
        patches: &[(&str, fn(&mut [u8]))],
    ) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let build = BUILDS.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "horizon-native-java-{test}-{}-{unique}-{build}",
            std::process::id()
        ));
        let classes = root.join("classes");
        let javac = std::env::var_os("JAVA_HOME")
            .map(|home| PathBuf::from(home).join("bin/javac"))
            .unwrap_or_else(|| "javac".into());
        let mut javac = Command::new(javac);
        javac.args(["--release", "21"]);
        if let Some(classpath) = classpath {
            javac.arg("-cp").arg(classpath);
        }
        javac.args(["-d"]).arg(&classes);
        for (path, source) in sources {
            let file = root.join("src").join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, source).unwrap();
            javac.arg(file);
        }
        assert!(javac.status().unwrap().success(), "javac failed for {test}");

        let jar_path = root.join("probe.jar");
        let mut zip = zip::ZipWriter::new(fs::File::create(&jar_path).unwrap());
        zip.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(
            mod_json
                .unwrap_or(
                    r#"{"id":"probe-fixture","version":"1.0","entrypoints":{"main":"demo.Probe"}}"#,
                )
                .as_bytes(),
        )
        .unwrap();
        // A Mixin fixture keeps only its mixins in the config's `demo` package (real
        // Fabric refuses to load any other class there) and its probes in `demoprobe`:
        // both ship.
        let packed_roots = if packed.is_empty() {
            vec![classes.clone()]
        } else {
            vec![classes.join(packed), classes.join(format!("{packed}probe"))]
        };
        for class in packed_roots.iter().flat_map(|root| files_under(root)) {
            let entry = class
                .strip_prefix(&classes)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            zip.start_file(entry.replace('\\', "/"), SimpleFileOptions::default())
                .unwrap();
            let mut bytes = fs::read(class).unwrap();
            if let Some((_, patch)) = patches.iter().find(|(name, _)| *name == entry) {
                patch(&mut bytes);
            }
            zip.write_all(&bytes).unwrap();
        }
        for (entry, bytes) in extra {
            if entry.ends_with('/') {
                zip.add_directory(*entry, SimpleFileOptions::default())
                    .unwrap();
            } else {
                zip.start_file(*entry, SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(bytes).unwrap();
            }
        }
        zip.finish().unwrap();
        let jar = NativeJar::from_path(&jar_path).unwrap();
        let lib = with_lib.then(|| {
            let lib_path = root.join("lib.jar");
            let mut zip = zip::ZipWriter::new(fs::File::create(&lib_path).unwrap());
            zip.start_file("fabric.mod.json", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(br#"{"id":"probe-lib","version":"1.0"}"#)
                .unwrap();
            for class in files_under(&classes.join("lib")) {
                let entry = class.strip_prefix(&classes).unwrap().to_string_lossy();
                zip.start_file(entry.replace('\\', "/"), SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(&fs::read(class).unwrap()).unwrap();
            }
            zip.finish().unwrap();
            NativeJar::from_path(&lib_path).unwrap()
        });
        Self { root, jar, lib }
    }

    /// The probe jar's `demo/` and `demoprobe/` classes (what [`Self::build`]
    /// packs) in a new jar with no `fabric.mod.json`, plus `extra`
    /// `(entry, bytes)` files: a NeoForge mod built from the same classes.
    pub fn repacked(&self, extra: &[(&str, &[u8])]) -> NativeJar {
        let classes = self.root.join("classes");
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for root in [classes.join("demo"), classes.join("demoprobe")] {
            for class in files_under(&root) {
                let entry = class.strip_prefix(&classes).unwrap().to_string_lossy();
                zip.start_file(entry.replace('\\', "/"), SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(&fs::read(class).unwrap()).unwrap();
            }
        }
        for (entry, bytes) in extra {
            zip.start_file(*entry, SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap()
    }

    /// Run the static `String demo.Probe.<method>()` on a seeded host.
    pub fn text(&self, method: &str) -> String {
        let mut host = self.jar.seed_host(StdHost::new());
        self.text_on(&mut host, method)
    }

    /// [`Self::text`] on a host the caller prepared.
    pub fn text_on(&self, host: &mut StdHost, method: &str) -> String {
        match self
            .jar
            .invoke_method_with_args(
                "demo/Probe",
                method,
                "()Ljava/lang/String;",
                None,
                &[],
                host,
            )
            .unwrap_or_else(|error| panic!("{method} failed: {error}"))
        {
            Value::Ref(Some(text)) => text,
            other => panic!("{method} did not return a string: {other:?}"),
        }
    }
}

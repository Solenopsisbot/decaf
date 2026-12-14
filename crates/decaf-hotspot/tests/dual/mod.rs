//! The dual-loader tests' shared launch (`embed_dual`, `embed_dual_reads`): one jar, a Fabric
//! launch in this process's own JVM, and what the start's host saw. Each test binary holds one
//! JVM, so each check that needs its own jar is its own binary.
use decaf_hotspot::embed;
use decaf_hotspot::vm::{Vm, VmConfig};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Work(pub PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Inputs {
    pub facts: PathBuf,
    pub cp: String,
    pub resolver: String,
}

/// `embed_ticks`' inputs: the release's shims in place of the build's shim jar.
pub fn inputs() -> Option<Inputs> {
    let shims = std::env::var_os("DECAF_MODMETA_SHIMS");
    let cp = std::env::var("DECAF_FABRIC_CP").ok();
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").ok();
    let (Some(shims), Some(cp), Some(resolver)) = (shims, cp, resolver) else {
        assert!(
            std::env::var_os("DECAF_REQUIRE_MODMETA").is_none(),
            "DECAF_REQUIRE_MODMETA is set but DECAF_MODMETA_SHIMS, DECAF_FABRIC_CP or \
             DECAF_FABRIC_RESOLVER_CP is not"
        );
        eprintln!(
            "skipped: needs DECAF_MODMETA_SHIMS, DECAF_FABRIC_CP and DECAF_FABRIC_RESOLVER_CP"
        );
        return None;
    };
    let shims = PathBuf::from(shims);
    // The build's own shim jar swapped for the release's in its place (realpack-r20): Decaf's
    // runtime classes stay ahead of every shim, since the release has a stub of the Mixin
    // service's name (`MixinServiceKnot`) and Decaf's own must be the one found.
    let release_jar = shims.join("shims.jar").to_str().unwrap().to_owned();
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
        facts: shims.join("facts.txt"),
        cp,
        resolver,
    })
}

pub fn javac(classpath: &str, sources: &[PathBuf], out: &Path) {
    let compiled = Command::new("javac")
        .args(["--release", "21", "-nowarn", "-cp", classpath, "-d"])
        .arg(out)
        .args(sources)
        .output()
        .expect("javac");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

pub fn sources(dir: &Path, files: &[(&str, &str)]) -> Vec<PathBuf> {
    files
        .iter()
        .map(|(name, text)| {
            let path = dir.join(format!("{name}.java"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        })
        .collect()
}

/// A fresh work folder named for `test` and this process.
pub fn work(test: &str) -> Work {
    let work = Work(std::env::temp_dir().join(format!("decaf-{test}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    work
}

/// What a start saw.
pub struct Started {
    /// Entrypoints that ran.
    pub ran: usize,
    pub failures: Vec<String>,
    /// The host's console, line by line: the JVM's `System.out` and the interpreter's.
    pub console: Vec<String>,
    /// The host's counted calls (`unknown_host_calls`).
    pub counted: Vec<(String, usize)>,
}

/// `jar` started as the only mod of a Fabric launch (`embed::start_prepared`), as the reviewer's
/// `ri4` probe starts it, then closed. The JVM is this process's, destroyed after.
pub fn start(inputs: &Inputs, jar: &Path) -> Started {
    let vm = Vm::create(&VmConfig::from_env(&inputs.cp).unwrap()).unwrap();
    let jars = vec![jar.to_str().unwrap().to_owned()];
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: inputs.facts.to_str().unwrap(),
        resolver: &inputs.resolver,
        game_version: Some("26.3"),
    };
    let mut attachment = vm.attach().unwrap();
    // SAFETY: the environment is this attached thread's, used only while it stays attached.
    let mut env = unsafe { attachment.raw_env() };
    let selection = embed::select_fabric(&mut env, &launch).unwrap();
    attachment.detach().unwrap();
    let prepared = embed::prepare_fabric(&launch, selection).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: as above.
    let mut env = unsafe { attachment.raw_env() };
    let (start, mut session) = embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
    let (console, counted) = session
        .with_host(|host| {
            (
                host.take_stdout()
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
                host.unknown_host_calls(),
            )
        })
        .unwrap();
    session.close(&mut env);
    attachment.detach().unwrap();
    // SAFETY: nothing of this JVM is used after it is destroyed.
    let _ = unsafe { vm.destroy() };
    Started {
        ran: start.ran,
        failures: start.failures,
        console,
        counted,
    }
}

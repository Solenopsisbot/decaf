//! A process owns at most one HotSpot VM, even after a successful shutdown.

use jni::errors::{Error as JniError, JniError::ThreadDetached, StartJvmError};
use jni::{AttachGuard, InitArgsBuilder, JNIEnv, JNIVersion, JavaVM, JvmError};
use std::env;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum VmError {
    #[error("HotSpot startup has already been attempted in this process")]
    AlreadyStarted,
    #[error("unknown DECAF_JVM_PROFILE {0:?} (expected lowmem or throughput)")]
    UnknownProfile(String),
    #[error("{0} contains non-Unicode text")]
    InvalidEnvironment(&'static str),
    #[error("cannot read runtime information from {}: {source}", path.display())]
    Release {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("expected a Java 25 runtime at {}, found JAVA_VERSION={version:?}", home.display())]
    WrongRuntime { home: PathBuf, version: String },
    #[error("invalid JVM option: {0}")]
    Options(#[from] JvmError),
    #[error("starting HotSpot: {0}")]
    Start(#[from] StartJvmError),
    #[error("this thread is already attached")]
    AlreadyAttached,
    #[error("attaching to HotSpot: {0}")]
    Attach(#[source] JniError),
    #[error("destroying HotSpot: {0}")]
    Destroy(#[source] JniError),
}

pub struct VmConfig {
    pub java_home: PathBuf,
    pub class_path: String,
    pub options: Vec<String>,
}

impl VmConfig {
    pub fn from_env(class_path: &str) -> Result<Self, VmError> {
        fn setting(key: &'static str) -> Result<String, VmError> {
            match env::var(key) {
                Ok(s) => Ok(s),
                Err(env::VarError::NotPresent) => Ok(String::new()),
                Err(_) => Err(VmError::InvalidEnvironment(key)),
            }
        }
        let profile = match setting("DECAF_JVM_PROFILE")?.as_str() {
            "" => "",
            "lowmem" => include_str!("../scripts/runtime/lowmem.opts"),
            "throughput" => include_str!("../scripts/runtime/throughput.opts"),
            other => return Err(VmError::UnknownProfile(other.into())),
        };
        let extra = setting("DECAF_JVM_OPTS")?;
        let java_home = match env::var_os("DECAF_JAVA_HOME").or_else(|| env::var_os("JAVA_HOME")) {
            Some(home) if !home.is_empty() => PathBuf::from(home),
            _ => java_locator::locate_java_home()
                .map_err(StartJvmError::NotFound)?
                .into(),
        };
        Ok(Self {
            java_home,
            class_path: class_path.into(),
            options: profile
                .lines()
                .chain(extra.split_whitespace())
                .map(String::from)
                .collect(),
        })
    }
}

static STARTED: AtomicBool = AtomicBool::new(false);

#[must_use = "the process owner must explicitly shut down the VM after releasing JNI resources"]
pub struct Vm(JavaVM);

impl Vm {
    pub fn create(config: &VmConfig) -> Result<Self, VmError> {
        let path = config.java_home.join("release");
        let release =
            std::fs::read_to_string(&path).map_err(|source| VmError::Release { path, source })?;
        let version = release
            .lines()
            .find_map(|line| line.strip_prefix("JAVA_VERSION="))
            .unwrap_or("")
            .trim_matches('"');
        if version.split(['.', '+', '-']).next() != Some("25") {
            return Err(VmError::WrongRuntime {
                home: config.java_home.clone(),
                version: version.into(),
            });
        }
        let cp = format!("-Djava.class.path={}", config.class_path);
        let mut args = InitArgsBuilder::new().version(JNIVersion::V8).option(&*cp);
        for opt in &config.options {
            args = args.option(opt.as_str());
        }
        let args = args.build()?;
        if STARTED.swap(true, Ordering::AcqRel) {
            return Err(VmError::AlreadyStarted);
        }
        let dir = if cfg!(windows) {
            "bin/server"
        } else {
            "lib/server"
        };
        let lib = java_locator::get_jvm_dyn_lib_file_name();
        let result = JavaVM::with_libjvm(args, || Ok(config.java_home.join(dir).join(lib)));
        // dlopen errors occur before JNI_CreateJavaVM. A failed JNI invocation
        // can have partially initialized process-wide state, so do not retry that case.
        if matches!(result, Err(StartJvmError::LoadError(..))) {
            STARTED.store(false, Ordering::Release);
        }
        Ok(Self(result?))
    }

    /// One guard per native thread. Reuse it for nested calls to keep local refs valid.
    pub fn attach(&self) -> Result<ThreadAttachment<'_>, VmError> {
        match self.0.get_env() {
            Err(JniError::JniCall(ThreadDetached)) => (),
            Ok(_) => return Err(VmError::AlreadyAttached),
            Err(e) => return Err(VmError::Attach(e)),
        }
        self.0
            .attach_current_thread()
            .map(ThreadAttachment)
            .map_err(VmError::Attach)
    }

    /// Wait for non-daemon Java threads and destroy this VM. HotSpot cannot restart.
    ///
    /// # Safety
    /// Release all JNI state first, including global/weak references and independent
    /// JavaVM handles obtained from JNIEnv. Quiesce all native callbacks and detach
    /// all native workers (including daemons). Call from outside a Java stack frame.
    pub unsafe fn destroy(self) -> Result<(), VmError> {
        // SAFETY: the caller upholds JavaVM::destroy's shutdown contract.
        unsafe { self.0.destroy() }.map_err(VmError::Destroy)
    }
}

/// Detaches on drop. Neither the attachment nor its environment can move across threads.
pub struct ThreadAttachment<'vm>(AttachGuard<'vm>);

impl ThreadAttachment<'_> {
    /// Borrow the *attachment*, rather than the longer-lived VM, for all local refs.
    pub fn env(&mut self) -> JNIEnv<'_> {
        // SAFETY: this guard is the sole attachment, outlives the reborrow and is
        // exclusively borrowed until the environment and its local refs go out of use.
        unsafe { JNIEnv::from_raw(self.0.get_raw()).expect("attached JNI environment") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn lifecycle() {
        let config = VmConfig::from_env("").unwrap();
        let bad_home = VmConfig {
            java_home: PathBuf::from("missing-jdk-for-vm-test"),
            ..VmConfig::from_env("").unwrap()
        };
        assert!(matches!(
            Vm::create(&bad_home),
            Err(VmError::Release { .. })
        ));
        let vm = std::thread::scope(|threads| {
            let workers: Vec<_> = (0..4)
                .map(|_| threads.spawn(|| Vm::create(&config)))
                .collect();
            let mut owners =
                workers
                    .into_iter()
                    .filter_map(|worker| match worker.join().unwrap() {
                        Ok(vm) => Some(vm),
                        Err(VmError::AlreadyStarted) => None,
                        Err(e) => panic!("unexpected startup error: {e}"),
                    });
            let owner = owners.next().expect("one successful invocation");
            assert!(owners.next().is_none());
            owner
        });
        assert!(matches!(Vm::create(&config), Err(VmError::AlreadyStarted)));
        let barrier = Barrier::new(4);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    let guard = vm.attach();
                    barrier.wait();
                    let mut guard = guard.unwrap();
                    assert!(matches!(vm.attach(), Err(VmError::AlreadyAttached)));
                    guard.env().find_class("java/lang/String").unwrap();
                    drop(guard);
                    assert!(matches!(
                        vm.0.get_env(),
                        Err(JniError::JniCall(ThreadDetached))
                    ));
                    vm.attach()
                        .unwrap()
                        .env()
                        .find_class("java/lang/Object")
                        .unwrap();
                });
            }
        });
        // SAFETY: all four workers have joined; no JNI resources escape them.
        unsafe { vm.destroy() }.unwrap();
        assert!(matches!(Vm::create(&config), Err(VmError::AlreadyStarted)));
    }
}

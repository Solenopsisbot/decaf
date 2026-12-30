//! A process owns at most one HotSpot VM, even after a successful shutdown.

use jni::errors::{Error as JniError, JniError::ThreadDetached, StartJvmError};
use jni::{AttachGuard, InitArgsBuilder, JNIEnv, JNIVersion, JavaVM, JvmError};
use std::env;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    #[error("invalid JVM thread name: contains NUL")]
    InvalidThreadName,
    #[error("attaching to HotSpot: {0}")]
    Attach(#[source] JniError),
    #[error("JNI thread did not detach")]
    Detach,
    #[error("unsupported implicit or unmanaged JVM option: {0}")]
    Unmanaged(String),
    #[error("starting JVM shutdown worker: {0}")]
    ShutdownWorker(#[source] std::io::Error),
    #[error("HotSpot shutdown exceeded its deadline")]
    ShutdownTimeout,
    #[error("HotSpot shutdown worker disconnected")]
    ShutdownDisconnected,
    #[error("worker native(s) ({0}) did not drain before JVM destroy")]
    WorkerNativeDrainTimeout(usize),
    #[error("destroying HotSpot: {0}")]
    Destroy(#[source] JniError),
    #[error("reading or trimming the Java heap: {0}")]
    Heap(#[source] JniError),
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
        let profile = setting("DECAF_JVM_PROFILE")?;
        let extra = setting("DECAF_JVM_OPTS")?;
        let java_home = match env::var_os("DECAF_JAVA_HOME").or_else(|| env::var_os("JAVA_HOME")) {
            Some(home) if !home.is_empty() => PathBuf::from(home),
            _ => java_locator::locate_java_home()
                .map_err(StartJvmError::NotFound)?
                .into(),
        };
        Self::with_settings(java_home, class_path, &profile, &extra)
    }

    /// The configuration [`VmConfig::from_env`] builds, from settings the caller already has:
    /// `profile` and `extra` are what `DECAF_JVM_PROFILE` and `DECAF_JVM_OPTS` would hold. Reads
    /// nothing from the process and never searches for a runtime, so an embedder (H10's mod
    /// engine) decides where every value comes from.
    pub fn with_settings(
        java_home: PathBuf,
        class_path: &str,
        profile: &str,
        extra: &str,
    ) -> Result<Self, VmError> {
        let profile = match profile {
            "" => "",
            "lowmem" => include_str!("../scripts/runtime/lowmem.opts"),
            "throughput" => include_str!("../scripts/runtime/throughput.opts"),
            other => return Err(VmError::UnknownProfile(other.into())),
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

/// The Java heap at one moment, in bytes, as `java.lang.Runtime` reports it: `committed` is
/// `totalMemory()` (the heap the JVM holds from the OS, which is what RSS pays for), `used` is
/// `totalMemory() - freeMemory()` (live objects plus garbage not yet collected).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeapUsage {
    pub committed: u64,
    pub used: u64,
}

/// What one [`trim_heap`] did: the heap before and after, and how long the collection paused
/// the calling thread (every Java thread stops for it: SerialGC collects stop-the-world).
#[derive(Clone, Copy, Debug)]
pub struct HeapTrim {
    pub before: HeapUsage,
    pub after: HeapUsage,
    pub pause: std::time::Duration,
}

/// The Java heap's committed and used bytes. Cheap (three JNI calls, no safepoint), so the
/// embedder can poll it at every tick boundary to decide whether a [`trim_heap`] is worth its
/// pause.
pub fn heap_usage(env: &mut JNIEnv) -> Result<HeapUsage, VmError> {
    no_pending_exception(env)?;
    env.with_local_frame(4, |env| {
        let runtime = env
            .call_static_method(
                "java/lang/Runtime",
                "getRuntime",
                "()Ljava/lang/Runtime;",
                &[],
            )?
            .l()?;
        let total = env.call_method(&runtime, "totalMemory", "()J", &[])?.j()?;
        let free = env.call_method(&runtime, "freeMemory", "()J", &[])?.j()?;
        Ok(HeapUsage {
            committed: total as u64,
            used: (total - free) as u64,
        })
    })
    .map_err(VmError::Heap)
}

/// Give unused Java heap back to the OS: a full collection (`System.gc()`), after which the
/// collector resizes the heap by `-XX:MinHeapFreeRatio`/`MaxHeapFreeRatio` and uncommits what
/// it no longer needs, so the process's RSS falls with it.
///
/// This is the shrink the `lowmem` profile relies on (docs/hotspot/vm.md, "Sizing lowmem's
/// heap"). SerialGC never collects the old generation while it can still grow, and shrinks
/// it only after a full collection, so without this call a server's committed heap only grows
/// towards `-Xmx`. `lowmem` sets `-XX:-ShrinkHeapInSteps`, so one call shrinks the heap all the
/// way rather than by 0 %, 10 %, 40 % and then 100 % of the excess over four calls.
///
/// The collection is stop-the-world: every Java thread waits for it, for tens of milliseconds
/// with a large pack's heap (vm.md measures it). Call it where the game can absorb that, such as
/// H10's tick boundary after a world save or while no player is online, never every tick.
/// Under `-XX:+DisableExplicitGC` the call collects nothing and `after` equals `before`.
///
/// Call it from host code, outside any mod's Java frame: it runs no mod code itself, but
/// finalizers and cleaners the collection enqueues run afterwards on the JVM's own threads.
pub fn trim_heap(env: &mut JNIEnv) -> Result<HeapTrim, VmError> {
    let before = heap_usage(env)?;
    // Flush and release transient startup/rewrite caches and idle per-jar ZIP handles before
    // collecting. Best-effort so bare VMs without `decaf.rt.Driver` on the class path still work.
    let _ = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
        if env
            .call_static_method("decaf/rt/Driver", "releaseStartupCaches", "()V", &[])
            .is_err()
        {
            let _ = env.exception_clear();
        }
        Ok(())
    });
    let start = std::time::Instant::now();
    env.call_static_method("java/lang/System", "gc", "()V", &[])
        .map_err(VmError::Heap)?;
    let pause = start.elapsed();
    let after = heap_usage(env)?;
    Ok(HeapTrim {
        before,
        after,
        pause,
    })
}

/// JNI calls are undefined with an exception pending; leave the caller's exception in place.
fn no_pending_exception(env: &mut JNIEnv) -> Result<(), VmError> {
    match env.exception_check() {
        Ok(false) => Ok(()),
        Ok(true) => Err(VmError::Heap(JniError::JavaException)),
        Err(e) => Err(VmError::Heap(e)),
    }
}

fn managed_property(option: &str) -> bool {
    let name = option
        .strip_prefix("-D")
        .and_then(|property| property.split('=').next());
    name.is_some_and(|name| name.starts_with("java.util.logging.") || name == "java.awt.headless")
}

#[must_use = "the process owner must explicitly shut down the VM after releasing JNI resources"]
pub struct Vm(JavaVM);

impl Vm {
    pub fn create(config: &VmConfig) -> Result<Self, VmError> {
        if STARTED.load(Ordering::Acquire) {
            return Err(VmError::AlreadyStarted);
        }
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
        let mut implicit = false;
        for key in ["_JAVA_OPTIONS", "JAVA_TOOL_OPTIONS"] {
            if let Some(value) = env::var_os(key).filter(|v| !v.is_empty()) {
                implicit = true;
                // HotSpot interprets quoted words here, outside the invocation arguments.
                // Reject indirect flag files and managed options it could apply
                // after our own options. Preserve unrelated inherited tuning/properties.
                let flags = value.to_string_lossy().replace(['"', '\''], "");
                if flags.split_whitespace().any(|f| {
                    managed_property(f)
                        || f.starts_with("-XX:AOT")
                        || f.starts_with("-XX:SharedArchiveFile")
                        || f.starts_with("-XX:Flags=")
                        || f.starts_with("-XX:VMOptionsFile=")
                        || f.starts_with("-Xshare:")
                        || f == "-XX:+RequireSharedSpaces"
                }) {
                    return Err(VmError::Unmanaged(key.into()));
                }
            }
        }
        let mut options = config.options.clone();
        let raw_archive = |opt: &str| {
            opt.starts_with("-XX:AOTCache=")
                || opt.starts_with("-XX:SharedArchiveFile=")
                || opt.starts_with("-XX:AOTMode=")
                || opt == "-Xshare:on"
                || opt == "-XX:+RequireSharedSpaces"
        };
        if options.iter().any(|s| raw_archive(s)) {
            eprintln!(
                "Decaf: ignoring unkeyed archive options; starting without application archive"
            );
            options.retain(|s| !raw_archive(s));
            options.push("-Xshare:off".into());
        }
        for opt in &options {
            if managed_property(opt)
                || opt.starts_with("-XX:AOT")
                || opt == "-Xshare:dump"
                || opt.starts_with("-XX:Flags=")
                || opt.starts_with("-XX:VMOptionsFile=")
                || opt.starts_with("-Djava.class.path=")
            {
                return Err(VmError::Unmanaged(opt.clone()));
            }
        }
        options.push("-Djava.awt.headless=true".into());
        if cfg!(debug_assertions) {
            options.push("-Xss4m".into());
        }
        let effective = VmConfig {
            java_home: config.java_home.clone(),
            class_path: config.class_path.clone(),
            options,
        };
        if STARTED.swap(true, Ordering::AcqRel) {
            return Err(VmError::AlreadyStarted);
        }
        let managed = if implicit && env::var_os("DECAF_ARCHIVE_MODE").is_some() {
            eprintln!("Decaf: implicit JVM options present; starting without application archive");
            vec!["-Xshare:off".into()]
        } else {
            crate::archive::managed_options(&effective)
        };
        let cp = format!("-Djava.class.path={}", config.class_path);
        let mut args = InitArgsBuilder::new().version(JNIVersion::V8).option(&*cp);
        for opt in effective.options.iter().chain(&managed) {
            args = args.option(opt.as_str());
        }
        let args = args.build().inspect_err(|_| {
            STARTED.store(false, Ordering::Release);
            // No VM will ever finish a recording this launch began.
            crate::archive::abandon();
        })?;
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
        // A VM that never came up recorded nothing: drop the staging directory now.
        Ok(Self(result.inspect_err(|_| crate::archive::abandon())?))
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
            .map(|guard| ThreadAttachment {
                guard: Some(guard),
                vm: &self.0,
            })
            .map_err(VmError::Attach)
    }

    /// Attach the calling thread as a non-daemon JVM thread with `name` (e.g. `"Server thread"`),
    /// matching `new Thread(r, name)` on the primordial non-daemon group.
    pub fn attach_named(&self, name: &str) -> Result<NamedAttachment<'_>, VmError> {
        // SAFETY: the returned `NamedAttachment<'_>` borrows `self`, so it detaches before
        // `Vm::destroy` (which takes `self` by value).
        let owned = unsafe { self.raw_handle().attach_named(name)? };
        Ok(NamedAttachment {
            owned,
            _vm: std::marker::PhantomData,
        })
    }

    /// A raw handle to this JVM for embedders that attach a long-lived host thread (such as
    /// Sunrise's server thread) while another thread retains ownership of [`Vm`].
    ///
    /// Every [`OwnedAttachment`] obtained from this handle must detach before [`Vm::destroy`].
    pub fn raw_handle(&self) -> RawVm {
        RawVm(self.0.get_java_vm_pointer())
    }

    /// Destroy the VM after reporting. On timeout the worker retains the VM and continues shutdown.
    ///
    /// # Safety
    /// The caller must uphold the same contract as `destroy`.
    pub unsafe fn destroy_bounded(self, deadline: std::time::Duration) -> Result<(), VmError> {
        let started = std::time::Instant::now();
        // Stage 1 (m5): drain in-flight worker JNI natives before invoking DestroyJavaVM so no
        // worker daemon holding STATE can be frozen mid-native. On drain timeout, refuse to call
        // DestroyJavaVM and leave the JVM for process exit.
        // Linearize rejection of all new native entrants before sampling the count.
        IN_FLIGHT_WORKER_NATIVES.fetch_or(NATIVES_CLOSED, Ordering::AcqRel);
        let drain_bound = deadline.min(std::time::Duration::from_millis(250));
        if let Err(remaining) = wait_in_flight_worker_natives(drain_bound, 0) {
            // `Vm` has no `Drop` (a `JavaVM` handle destroys nothing), so returning here leaves
            // the JVM running for process exit.
            return Err(VmError::WorkerNativeDrainTimeout(remaining));
        }
        let remaining_deadline = deadline.saturating_sub(started.elapsed());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("decaf-vm-shutdown".into())
            .spawn(move || {
                // SAFETY: exclusive ownership and caller's shutdown contract.
                let _ = tx.send(unsafe { self.0.destroy() }.map_err(VmError::Destroy));
            })
            .map_err(VmError::ShutdownWorker)?;
        match rx.recv_timeout(remaining_deadline) {
            Ok(result) => {
                // A launch that recorded a `selective` archive's class list dumps it now that
                // its VM is gone (docs/hotspot/vm.md, "Selective archive").
                // The dump may use only what is left of the caller's deadline, so this call
                // never returns later than `deadline` because of it.
                if result.is_ok() {
                    crate::archive::finish(deadline.saturating_sub(started.elapsed()));
                }
                result
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(VmError::ShutdownTimeout),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err(VmError::ShutdownDisconnected)
            }
        }
    }

    /// Destroy this VM with the default five-second deadline. Timeout leaves shutdown in progress.
    /// Keep the JVM library, registered native code and callback dependencies loaded.
    ///
    /// # Safety
    /// Release all JNI state first, including global/weak references and independent
    /// JavaVM handles obtained from JNIEnv. Quiesce all native callbacks and detach
    /// all native workers (including daemons). Call from outside a Java stack frame.
    pub unsafe fn destroy(self) -> Result<(), VmError> {
        // SAFETY: the caller upholds JavaVM::destroy's shutdown contract.
        unsafe { self.destroy_bounded(std::time::Duration::from_secs(5)) }
    }
}

/// Detaches on drop. Neither the attachment nor its environment can move across threads.
pub struct ThreadAttachment<'vm> {
    guard: Option<AttachGuard<'vm>>,
    vm: &'vm JavaVM,
}

impl ThreadAttachment<'_> {
    pub fn find_class(&mut self, name: &str) -> jni::errors::Result<jni::objects::JClass<'_>> {
        // SAFETY: this operation only returns a local ref tied to this guard.
        unsafe { self.raw_env() }.find_class(name)
    }

    /// [`heap_usage`] on this thread.
    pub fn heap_usage(&mut self) -> Result<HeapUsage, VmError> {
        // SAFETY: the call keeps no environment or reference beyond this borrow.
        heap_usage(&mut unsafe { self.raw_env() })
    }

    /// [`trim_heap`] on this thread.
    pub fn trim_heap(&mut self) -> Result<HeapTrim, VmError> {
        // SAFETY: the call keeps no environment or reference beyond this borrow.
        trim_heap(&mut unsafe { self.raw_env() })
    }

    /// # Safety
    /// Keep independent JavaVM handles, derived environments and their local references
    /// within this attachment. Never detach or destroy the VM through a derived handle.
    ///
    /// ```compile_fail
    /// use decaf_hotspot::vm::ThreadAttachment;
    /// fn escape(guard: &mut ThreadAttachment<'_>) -> jni::JavaVM {
    ///     guard.raw_env().get_java_vm().unwrap()
    /// }
    /// ```
    pub unsafe fn raw_env(&mut self) -> JNIEnv<'_> {
        // SAFETY: guard is exclusively borrowed, caller upholds the escape contract.
        unsafe {
            JNIEnv::from_raw(self.guard.as_ref().unwrap().get_raw()).expect("attached environment")
        }
    }

    fn release(&mut self) -> Result<(), VmError> {
        if let Some(guard) = self.guard.take() {
            drop(guard);
            // jni-rs discards DetachCurrentThread's return code. Verify via JNI GetEnv.
            match self.vm.get_env() {
                Err(JniError::JniCall(ThreadDetached)) => (),
                _ => return Err(VmError::Detach),
            }
        }
        Ok(())
    }

    pub fn detach(mut self) -> Result<(), VmError> {
        self.release()
    }
}

impl Drop for ThreadAttachment<'_> {
    fn drop(&mut self) {
        if let Err(e) = self.release() {
            eprintln!("Decaf: {e}");
        }
    }
}

/// Non-owning handle to a live HotSpot [`Vm`], shareable across threads so an embedder's server
/// thread can attach directly without holding `&Vm`.
#[derive(Clone, Copy)]
pub struct RawVm(*mut jni::sys::JavaVM);

// SAFETY: JNI's `JavaVM*` invocation interface is thread-safe across all threads for the
// lifetime of the VM. Callers uphold the liveness contract on [`RawVm::attach_named`].
unsafe impl Send for RawVm {}
unsafe impl Sync for RawVm {}

impl RawVm {
    /// Attach the calling native thread to the JVM as a non-daemon thread named `name`
    /// (`AttachCurrentThread` with `JavaVMAttachArgs { version: JNI_VERSION_1_8, name, group: NULL }`).
    ///
    /// # Safety
    /// The underlying [`Vm`] must remain alive for the entire lifetime of the returned
    /// [`OwnedAttachment`], and the attachment must be detached before [`Vm::destroy`].
    pub unsafe fn attach_named(&self, name: &str) -> Result<OwnedAttachment, VmError> {
        let c_name = std::ffi::CString::new(name).map_err(|_| VmError::InvalidThreadName)?;
        // SAFETY: caller guarantees `self.0` points to a live `JavaVM`.
        let vm = unsafe { JavaVM::from_raw(self.0) }.map_err(VmError::Attach)?;
        match vm.get_env() {
            Err(JniError::JniCall(ThreadDetached)) => (),
            Ok(_) => return Err(VmError::AlreadyAttached),
            Err(e) => return Err(VmError::Attach(e)),
        }
        let mut args = jni::sys::JavaVMAttachArgs {
            version: jni::sys::JNI_VERSION_1_8,
            name: c_name.as_ptr().cast_mut(),
            group: std::ptr::null_mut(),
        };
        let mut env_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: `self.0` is a live `JavaVM*`, `args` and `env_ptr` are valid locals for the
        // duration of `AttachCurrentThread`, and `c_name` stays alive across the call.
        let rc = unsafe {
            let Some(attach) = (**self.0).AttachCurrentThread else {
                return Err(VmError::Attach(JniError::NullPtr("AttachCurrentThread")));
            };
            attach(self.0, &mut env_ptr, (&raw mut args).cast())
        };
        if rc != jni::sys::JNI_OK || env_ptr.is_null() {
            return Err(VmError::Attach(JniError::JniCall(
                jni::errors::JniError::Other(rc),
            )));
        }
        Ok(OwnedAttachment {
            vm,
            env: Some(env_ptr.cast()),
            _not_send: std::marker::PhantomData,
        })
    }
}

/// Thread-affine non-daemon attachment created via [`RawVm::attach_named`]. Detaches on drop
/// unless explicitly forgotten after VM teardown. Cannot move across threads.
pub struct OwnedAttachment {
    vm: JavaVM,
    env: Option<*mut jni::sys::JNIEnv>,
    _not_send: std::marker::PhantomData<*const ()>,
}

impl OwnedAttachment {
    /// # Safety
    /// Keep independent `JavaVM` handles, derived environments and their local references
    /// within this attachment. Never detach or destroy the VM through a derived handle.
    pub unsafe fn raw_env(&mut self) -> JNIEnv<'_> {
        let ptr = self.env.expect("attached environment");
        // SAFETY: `ptr` came from `AttachCurrentThread` on this thread and is still attached.
        unsafe { JNIEnv::from_raw(ptr) }.expect("attached environment")
    }

    fn release(&mut self) -> Result<(), VmError> {
        if self.env.take().is_some() {
            let raw = self.vm.get_java_vm_pointer();
            // SAFETY: this thread is attached to `raw` and we are outside any Java frame.
            let rc = unsafe {
                let Some(detach) = (**raw).DetachCurrentThread else {
                    return Err(VmError::Detach);
                };
                detach(raw)
            };
            if rc != jni::sys::JNI_OK {
                return Err(VmError::Detach);
            }
            match self.vm.get_env() {
                Err(JniError::JniCall(ThreadDetached)) => (),
                _ => return Err(VmError::Detach),
            }
        }
        Ok(())
    }

    pub fn detach(mut self) -> Result<(), VmError> {
        self.release()
    }
}

impl Drop for OwnedAttachment {
    fn drop(&mut self) {
        if let Err(e) = self.release() {
            eprintln!("Decaf: {e}");
        }
    }
}

/// Lifetime-bound wrapper around [`OwnedAttachment`] returned by [`Vm::attach_named`].
pub struct NamedAttachment<'vm> {
    owned: OwnedAttachment,
    _vm: std::marker::PhantomData<&'vm Vm>,
}

impl NamedAttachment<'_> {
    /// # Safety
    /// Same contract as [`ThreadAttachment::raw_env`].
    pub unsafe fn raw_env(&mut self) -> JNIEnv<'_> {
        // SAFETY: forwarded to `OwnedAttachment::raw_env`.
        unsafe { self.owned.raw_env() }
    }

    pub fn detach(self) -> Result<(), VmError> {
        self.owned.detach()
    }
}

// The high bit closes admission permanently. The rest count registered
// JNI callbacks through native::boundary. Carriers.factsEpoch only reads
// an atomic and holds no session state or JNI references.
const NATIVES_CLOSED: usize = 1 << (usize::BITS - 1);
static IN_FLIGHT_WORKER_NATIVES: AtomicUsize = AtomicUsize::new(0);

/// RAII guard tracking an in-flight mod-worker native call so [`Vm::destroy_bounded`] never
/// calls `JNI_DestroyJavaVM` while a worker holds `STATE`.
pub(crate) struct WorkerNativeGuard;

impl Drop for WorkerNativeGuard {
    fn drop(&mut self) {
        IN_FLIGHT_WORKER_NATIVES.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn enter_worker_native() -> Option<WorkerNativeGuard> {
    IN_FLIGHT_WORKER_NATIVES
        .try_update(Ordering::AcqRel, Ordering::Acquire, |value| {
            (value < NATIVES_CLOSED - 1).then(|| value + 1)
        })
        .ok()
        .map(|_| WorkerNativeGuard)
}

/// Wait up to `timeout` for all in-flight worker JNI natives to exit.
/// Returns `Ok(())` once drained, or `Err(remaining)` on timeout (m5).
pub(crate) fn wait_in_flight_worker_natives(
    timeout: std::time::Duration,
    caller: usize,
) -> Result<(), usize> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let count = (IN_FLIGHT_WORKER_NATIVES.load(Ordering::Acquire) & !NATIVES_CLOSED)
            .saturating_sub(caller);
        if count == 0 {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err(count);
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn rejects_managed_jvm_properties() {
        const CHILD: &str = "DECAF_VM_MANAGED_OPTIONS_TEST";
        if env::var_os(CHILD).is_some() {
            let config = VmConfig::from_env("").unwrap();
            assert!(matches!(Vm::create(&config), Err(VmError::Unmanaged(name))
                if name == "JAVA_TOOL_OPTIONS" || name.starts_with("-Djava.util.logging.")));
            return;
        }
        for key in ["JAVA_TOOL_OPTIONS", "DECAF_JVM_OPTS"] {
            let child = std::process::Command::new(env::current_exe().unwrap())
                .args(["--exact", "vm::tests::rejects_managed_jvm_properties"])
                .env(CHILD, "1")
                .env_remove("JAVA_TOOL_OPTIONS")
                .env_remove("DECAF_JVM_OPTS")
                .env(key, "-Djava.util.logging.config.file=blocked-test-file")
                .output()
                .unwrap();
            assert!(child.status.success(), "{key}: {child:?}");
        }
    }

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
        // Even an invalid second config is rejected before inspecting any files.
        assert!(matches!(
            Vm::create(&bad_home),
            Err(VmError::AlreadyStarted)
        ));
        let barrier = Barrier::new(4);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    let guard = vm.attach();
                    barrier.wait();
                    let mut guard = guard.unwrap();
                    assert!(matches!(vm.attach(), Err(VmError::AlreadyAttached)));
                    guard.find_class("java/lang/String").unwrap();
                    guard.detach().unwrap();
                    assert!(matches!(
                        vm.0.get_env(),
                        Err(JniError::JniCall(ThreadDetached))
                    ));
                    vm.attach().unwrap().find_class("java/lang/Object").unwrap();
                });
            }
        });
        {
            let mut guard = vm.attach().unwrap();
            // SAFETY: fixture retains no JavaVM, environment or references past the guard.
            let mut env = unsafe { guard.raw_env() };
            assert_eq!(
                crate::native::boundary(&mut env, 0, |_| panic!("native fixture")),
                0
            );
            let thrown = env.exception_occurred().unwrap();
            env.exception_clear().unwrap();
            assert!(
                env.is_instance_of(thrown, "java/lang/InternalError")
                    .unwrap()
            );
        }
        // Step 1 rows 2/3/4/5/6/10: non-daemon named attachment (`AttachCurrentThread` with
        // `JavaVMAttachArgs { name: "Server thread", group: NULL }`) + explicit detach.
        assert!(matches!(
            vm.attach_named("bad\0name"),
            Err(VmError::InvalidThreadName)
        ));
        std::thread::scope(|s| {
            s.spawn(|| {
                let mut named = vm.attach_named("Server thread").unwrap();
                assert!(matches!(
                    vm.attach_named("Server thread"),
                    Err(VmError::AlreadyAttached)
                ));
                {
                    // SAFETY: local references stay within this attachment borrow.
                    let mut env = unsafe { named.raw_env() };
                    let cur = env
                        .call_static_method(
                            "java/lang/Thread",
                            "currentThread",
                            "()Ljava/lang/Thread;",
                            &[],
                        )
                        .unwrap()
                        .l()
                        .unwrap();
                    let name_obj = env
                        .call_method(&cur, "getName", "()Ljava/lang/String;", &[])
                        .unwrap()
                        .l()
                        .unwrap();
                    let name: String = env.get_string((&name_obj).into()).unwrap().into();
                    assert_eq!(name, "Server thread");
                    let daemon = env
                        .call_method(&cur, "isDaemon", "()Z", &[])
                        .unwrap()
                        .z()
                        .unwrap();
                    assert!(!daemon, "named server attach must be non-daemon");
                    let prio = env
                        .call_method(&cur, "getPriority", "()I", &[])
                        .unwrap()
                        .i()
                        .unwrap();
                    assert_eq!(prio, 5);
                    let intr = env
                        .call_method(&cur, "isInterrupted", "()Z", &[])
                        .unwrap()
                        .z()
                        .unwrap();
                    assert!(!intr);
                    let group = env
                        .call_method(&cur, "getThreadGroup", "()Ljava/lang/ThreadGroup;", &[])
                        .unwrap()
                        .l()
                        .unwrap();
                    let group_name_obj = env
                        .call_method(&group, "getName", "()Ljava/lang/String;", &[])
                        .unwrap()
                        .l()
                        .unwrap();
                    let group_name: String =
                        env.get_string((&group_name_obj).into()).unwrap().into();
                    assert_eq!(group_name, "main");
                }
                named.detach().unwrap();
                assert!(matches!(
                    vm.0.get_env(),
                    Err(JniError::JniCall(ThreadDetached))
                ));
            });
        });
        // SAFETY: all workers have joined and detached; no JNI resources escape them.
        unsafe { vm.destroy() }.unwrap();
        assert!(matches!(Vm::create(&config), Err(VmError::AlreadyStarted)));
    }
}

//! The JVM of a real startup, created as the `java` command creates one.
//!
//! [`crate::vm::Vm`] detaches the creating thread, adds `java.awt.headless` and names nothing of a
//! launcher. Here the creating thread stays Java's `main` thread, it has the stack `-Xss` asks for,
//! and the properties are those `java -cp ... KnotServer` sets, because the game and the mods read
//! all three.

use super::record::{self, Event};
use super::{jvmti, options};
use jni::objects::{JObject, JValue};
use jni::sys;
use jni::{JNIEnv, JavaVM};
use std::ffi::{CString, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::OnceLock;

type CreateJavaVm =
    unsafe extern "C" fn(*mut *mut sys::JavaVM, *mut *mut c_void, *mut c_void) -> sys::jint;

/// The one JVM, for the thread that ends it.
static JVM: OnceLock<JavaVM> = OnceLock::new();

/// The `java` command's default for its main thread where no `-Xss` is given (`JNI_GetDefaultJavaVMInitArgs`
/// on Linux x64).
const DEFAULT_STACK: usize = 1 << 20;

/// The stack of the thread that runs `main`: the last `-Xss`, as the `java` command takes it.
pub(super) fn main_stack(options: &[String]) -> usize {
    let Some(size) = options.iter().rev().find_map(|o| o.strip_prefix("-Xss")) else {
        return DEFAULT_STACK;
    };
    let (digits, unit) = match size.char_indices().last() {
        Some((at, 'k' | 'K')) => (&size[..at], 1 << 10),
        Some((at, 'm' | 'M')) => (&size[..at], 1 << 20),
        Some((at, 'g' | 'G')) => (&size[..at], 1 << 30),
        _ => (size, 1),
    };
    digits
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_mul(unit))
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_STACK)
}

/// The options `java <options> -cp <class path> <main class>` gives the JVM.
pub(super) fn launcher_options(class_path: &str, options: &[String], main: &str) -> Vec<String> {
    let mut all = options.to_vec();
    all.push(format!("-Djava.class.path={class_path}"));
    all.push(format!("-Dsun.java.command={main}"));
    all.push("-Dsun.java.launcher=SUN_STANDARD".into());
    all
}

/// The launch's main thread, from the JVM's creation on.
pub(super) struct Main {
    pub java_home: PathBuf,
    pub options: Vec<String>,
    pub classes: Vec<(String, Vec<u8>)>,
    pub keys: Option<String>,
    pub data_packs: Option<super::data::Measure>,
}

impl Main {
    /// Run `KnotServer.main` on this thread. It ends in an event and never comes back: the JVM's
    /// main thread must not end while the process still reads from the JVM.
    pub fn run(self) {
        let ended = match self.launch() {
            Ok(None) => Event::Returned,
            Ok(Some(thrown)) => Event::Threw(thrown),
            Err(e) => Event::NoJvm(e),
        };
        record::send(ended);
        record::park();
    }

    fn launch(self) -> Result<Option<String>, String> {
        let created = std::time::Instant::now();
        // SAFETY: this thread has no JVM, and the process creates one here and nowhere else.
        let mut env = unsafe { create(&self.java_home, &self.options)? };
        record::jvm_created(created.elapsed());
        let vm = env.get_java_vm().map_err(|e| e.to_string())?;
        for (name, bytes) in &self.classes {
            env.define_class(name, &JObject::null(), bytes)
                .map_err(|e| format!("defining {name}: {e}: {}", crate::java_error(&mut env)))?;
        }
        record::register(&mut env, options::GATE, self.keys, self.data_packs)?;
        jvmti::install(&vm)?;
        let _ = JVM.set(vm);
        let main = super::LAUNCHER.replace('.', "/");
        let class = env
            .find_class(&main)
            .map_err(|_| format!("{main}: {}", crate::java_error(&mut env)))?;
        let none = env
            .new_object_array(0, "java/lang/String", JObject::null())
            .map_err(|e| e.to_string())?;
        let ran = env.call_static_method(
            class,
            "main",
            "([Ljava/lang/String;)V",
            &[JValue::Object(&none)],
        );
        Ok(match ran {
            Ok(_) => None,
            Err(_) => Some(crate::java_error(&mut env)),
        })
    }
}

/// `JNI_CreateJavaVM` of `java_home`'s own library, with [`record::exit_hook`] as the JVM's `exit`
/// hook: `System.exit` and `Runtime.halt` end in it, wherever they are called.
///
/// # Safety
/// The first and only JVM of the process, on a thread that stays with it.
unsafe fn create<'a>(
    java_home: &std::path::Path,
    options: &[String],
) -> Result<JNIEnv<'a>, String> {
    let path = java_home.join("lib/server/libjvm.so");
    let library = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: a plain library load; the JVM's library is never unloaded.
    let create = unsafe {
        let handle = libc::dlopen(library.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL);
        if handle.is_null() {
            return Err(format!("cannot load {}", path.display()));
        }
        libc::dlsym(handle, c"JNI_CreateJavaVM".as_ptr())
    };
    if create.is_null() {
        return Err(format!("{} has no JNI_CreateJavaVM", path.display()));
    }
    // SAFETY: the symbol's documented type.
    let create: CreateJavaVm = unsafe { std::mem::transmute(create) };
    let texts: Vec<CString> = options
        .iter()
        .map(|o| CString::new(o.as_str()).map_err(|e| format!("JVM option {o:?}: {e}")))
        .collect::<Result<_, _>>()?;
    let mut given: Vec<sys::JavaVMOption> = texts
        .iter()
        .map(|text| sys::JavaVMOption {
            optionString: text.as_ptr() as *mut c_char,
            extraInfo: std::ptr::null_mut(),
        })
        .collect();
    given.push(sys::JavaVMOption {
        optionString: c"exit".as_ptr() as *mut c_char,
        extraInfo: record::exit_hook as *mut c_void,
    });
    let mut args = sys::JavaVMInitArgs {
        version: sys::JNI_VERSION_1_8,
        nOptions: given.len() as sys::jint,
        options: given.as_mut_ptr(),
        ignoreUnrecognized: sys::JNI_FALSE,
    };
    let mut vm = std::ptr::null_mut();
    let mut env = std::ptr::null_mut();
    // SAFETY: `args` and the strings it points to live over the call.
    let code = unsafe { create(&mut vm, &mut env, (&raw mut args).cast()) };
    if code != sys::JNI_OK {
        return Err(format!("JNI_CreateJavaVM answered {code}"));
    }
    // SAFETY: the JVM's own environment for this attached thread.
    unsafe { JNIEnv::from_raw(env.cast()) }.map_err(|e| e.to_string())
}

/// `System.exit(0)` from a thread of its own, which runs the JVM's shutdown hooks and ends in
/// [`record::exit_hook`].
pub(super) fn exit_from_a_new_thread() {
    let _ = std::thread::Builder::new()
        .name("decaf-exit".into())
        .spawn(|| {
            let Some(mut env) = JVM
                .get()
                .and_then(|vm| vm.attach_current_thread_as_daemon().ok())
            else {
                return;
            };
            let _ = env.call_static_method("java/lang/System", "exit", "(I)V", &[JValue::Int(0)]);
            record::park();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_main_thread_has_the_last_stack_size_given() {
        let size = |options: &[&str]| {
            main_stack(&options.iter().map(|o| o.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(size(&["-Xmx1g"]), DEFAULT_STACK);
        assert_eq!(size(&["-Xss512k", "-Xmx1g", "-Xss2m"]), 2 << 20);
        assert_eq!(size(&["-Xss1048576"]), 1 << 20);
        assert_eq!(size(&["-Xssx"]), DEFAULT_STACK);
        assert_eq!(size(&["-Xss"]), DEFAULT_STACK);
    }

    #[test]
    fn the_jvm_gets_what_the_java_command_gives_it() {
        let options = launcher_options("a.jar:b.jar", &["-Xmx1g".into()], "a.Main");
        assert_eq!(
            options,
            [
                "-Xmx1g",
                "-Djava.class.path=a.jar:b.jar",
                "-Dsun.java.command=a.Main",
                "-Dsun.java.launcher=SUN_STANDARD"
            ]
        );
    }
}

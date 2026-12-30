//! The JVM's class file hook, for three classes: the two of Fabric Loader that Decaf changes and
//! the game's `Main`, which it only checks. The hook is off again before `Main` runs.
//!
//! The function table is JVMTI's (`jvmti.h`): a pointer to a table of functions, numbered from 1.
//! Only documented functions that need no capability are used, so the JVM itself runs no
//! differently: no agent option, no `java.instrument`, no redefinition.

use super::{GAME, record};
use jni::objects::{JByteArray, JObject, JObjectArray, JString, JValue};
use jni::sys;
use jni::{JNIEnv, JavaVM};
use std::ffi::{CStr, c_char, c_void};

const VERSION: sys::jint = 0x3001_0200;
const SET_EVENT_NOTIFICATION_MODE: usize = 2;
const ALLOCATE: usize = 46;
const DEALLOCATE: usize = 47;
const GET_LOADED_CLASSES: usize = 78;
const SET_EVENT_CALLBACKS: usize = 122;
const CLASS_FILE_LOAD_HOOK: sys::jint = 54;
/// `jvmtiEventCallbacks` is an array of functions that begins with event 50.
const FIRST_EVENT: sys::jint = 50;

type Env = *mut *const *const c_void;
type SetMode = unsafe extern "C" fn(Env, sys::jint, sys::jint, sys::jobject, ...) -> sys::jint;
type SetCallbacks = unsafe extern "C" fn(Env, *const *const c_void, sys::jint) -> sys::jint;
type Allocate = unsafe extern "C" fn(Env, i64, *mut *mut u8) -> sys::jint;
type Deallocate = unsafe extern "C" fn(Env, *mut u8) -> sys::jint;
type GetClasses = unsafe extern "C" fn(Env, *mut sys::jint, *mut *mut sys::jclass) -> sys::jint;

const HOOKS: &str = "net/fabricmc/loader/impl/game/minecraft/Hooks";
const LOADER: &str = "net/fabricmc/loader/impl/FabricLoaderImpl";

/// The function numbered `at` of `env`'s table.
///
/// # Safety
/// `env` is a live JVMTI environment and `F` the function's own type.
unsafe fn function<F: Copy>(env: Env, at: usize) -> F {
    const { assert!(size_of::<F>() == size_of::<*const c_void>()) };
    // SAFETY: the caller's contract; the table has every number used here.
    unsafe { std::mem::transmute_copy(&*(*env).add(at - 1)) }
}

fn environment(vm: &JavaVM) -> Result<Env, String> {
    let raw = vm.get_java_vm_pointer();
    let mut env: *mut c_void = std::ptr::null_mut();
    // SAFETY: a live JVM's own invocation table.
    let code = unsafe { (**raw).GetEnv.ok_or("the JVM has no GetEnv")?(raw, &mut env, VERSION) };
    if code == sys::JNI_OK && !env.is_null() {
        Ok(env.cast())
    } else {
        Err(format!("the JVM gives no JVMTI environment: {code}"))
    }
}

/// Watch class definitions from now on. Every class file that matters is still to come: nothing
/// of the loader has been loaded.
pub(super) fn install(vm: &JavaVM) -> Result<(), String> {
    let env = environment(vm)?;
    let mut callbacks =
        [std::ptr::null::<c_void>(); (CLASS_FILE_LOAD_HOOK - FIRST_EVENT + 1) as usize];
    callbacks[(CLASS_FILE_LOAD_HOOK - FIRST_EVENT) as usize] = class_file as *const c_void;
    // SAFETY: the documented functions with their documented types; the JVM copies the callbacks.
    unsafe {
        let set: SetCallbacks = function(env, SET_EVENT_CALLBACKS);
        ok(
            "SetEventCallbacks",
            set(
                env,
                callbacks.as_ptr(),
                size_of_val(&callbacks) as sys::jint,
            ),
        )?;
        switch(env, true)
    }
}

fn ok(what: &str, code: sys::jint) -> Result<(), String> {
    match code {
        0 => Ok(()),
        code => Err(format!("JVMTI {what} answered {code}")),
    }
}

/// # Safety
/// `env` is a live JVMTI environment.
unsafe fn switch(env: Env, on: bool) -> Result<(), String> {
    // SAFETY: the documented function; a null thread means every thread.
    let code = unsafe {
        let set: SetMode = function(env, SET_EVENT_NOTIFICATION_MODE);
        set(
            env,
            sys::jint::from(on),
            CLASS_FILE_LOAD_HOOK,
            std::ptr::null_mut(),
        )
    };
    ok("SetEventNotificationMode", code)
}

/// `ClassFileLoadHook`. A class that is none of the three goes on untouched. One that cannot be
/// changed or checked refuses the launch: the hook then never returns to the JVM.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn class_file(
    env: Env,
    jni: *mut sys::JNIEnv,
    redefined: sys::jclass,
    loader: sys::jobject,
    name: *const c_char,
    _domain: sys::jobject,
    length: sys::jint,
    data: *const u8,
    new_length: *mut sys::jint,
    new_data: *mut *mut u8,
) {
    if name.is_null() || !redefined.is_null() {
        return;
    }
    // SAFETY: the JVM's own nul-terminated name.
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    if ![HOOKS, LOADER, GAME.main]
        .iter()
        .any(|n| n.as_bytes() == name)
    {
        return;
    }
    record::guarded(|| {
        // SAFETY: the environment of the thread that defines the class, its loader, and the class
        // file's bytes, all valid over this call.
        let (mut jni, loader, bytes) = unsafe {
            (
                JNIEnv::from_raw(jni).map_err(|e| e.to_string())?,
                JObject::from_raw(loader),
                std::slice::from_raw_parts(data, length as usize),
            )
        };
        let jni = &mut jni;
        if name == GAME.main.as_bytes() {
            if check_main(jni, &loader, bytes)? {
                // SAFETY: a live environment.
                unsafe { switch(env, false)? };
            }
            return Ok(());
        }
        let (class, change) = if name == HOOKS.as_bytes() {
            (HOOKS, "startServer")
        } else {
            (LOADER, "invokeEntrypoints")
        };
        let changed = change_method(jni, change, bytes).map_err(|e| format!("{class}: {e}"))?;
        // SAFETY: the bytes go to memory of the JVM's own allocator, as the hook requires.
        unsafe {
            let allocate: Allocate = function(env, ALLOCATE);
            let mut memory = std::ptr::null_mut();
            ok("Allocate", allocate(env, changed.len() as i64, &mut memory))?;
            std::ptr::copy_nonoverlapping(changed.as_ptr(), memory, changed.len());
            *new_data = memory;
            *new_length = changed.len() as sys::jint;
        }
        record::changed(class);
        Ok(())
    });
}

const PATCH: &str = "decaf/rt/real/launch/Patch";

fn change_method(env: &mut JNIEnv, change: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let given = env
        .byte_array_from_slice(bytes)
        .map_err(|e| e.to_string())?;
    let changed = env
        .call_static_method(PATCH, change, "([B)[B", &[JValue::Object(&given)])
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    env.convert_byte_array(JByteArray::from(changed))
        .map_err(|e| e.to_string())
}

/// Whether this is Knot's own `Main`. It must be the last of the three: the loader's two methods
/// are what makes the check's one cut edge true.
fn check_main(env: &mut JNIEnv, loader: &JObject, bytes: &[u8]) -> Result<bool, String> {
    let knot = env
        .call_static_method(
            PATCH,
            "isKnot",
            "(Ljava/lang/ClassLoader;)Z",
            &[JValue::Object(loader)],
        )
        .and_then(|v| v.z())
        .map_err(|_| crate::java_error(env))?;
    if !knot {
        return Ok(false);
    }
    for class in [HOOKS, LOADER] {
        if !record::is_changed(class) {
            return Err(format!("the game's Main was defined before {class}"));
        }
    }
    let after: Vec<String> = GAME.after.iter().map(|n| n.to_string()).collect();
    let after = crate::jstrings(env, &after)?;
    let given = env
        .byte_array_from_slice(bytes)
        .map_err(|e| e.to_string())?;
    let rows = env
        .call_static_method(
            PATCH,
            "main",
            "([B[Ljava/lang/String;)[Ljava/lang/String;",
            &[JValue::Object(&given), JValue::Object(&after)],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let rows = strings(env, rows)?;
    let game = env.new_global_ref(loader).map_err(|e| e.to_string())?;
    record::checked(rows, game);
    Ok(true)
}

/// A `String[]` as Rust strings.
pub(super) fn strings(env: &mut JNIEnv, array: JObject) -> Result<Vec<String>, String> {
    let array = JObjectArray::from(array);
    let length = env.get_array_length(&array).map_err(|e| e.to_string())?;
    let mut read = Vec::with_capacity(length as usize);
    for i in 0..length {
        let one = env
            .get_object_array_element(&array, i)
            .map_err(|e| e.to_string())?;
        let one = JString::from(one);
        let text = env.get_string(&one).map_err(|e| e.to_string())?.into();
        env.delete_local_ref(one).map_err(|e| e.to_string())?;
        read.push(text);
    }
    Ok(read)
}

/// Every class the JVM has loaded, as a `Class[]`.
pub(super) fn loaded_classes<'l>(env: &mut JNIEnv<'l>) -> Result<JObjectArray<'l>, String> {
    let vm = env.get_java_vm().map_err(|e| e.to_string())?;
    let tool = environment(&vm)?;
    let mut count = 0;
    let mut classes = std::ptr::null_mut();
    // SAFETY: the documented function; the JVM fills both.
    unsafe {
        let get: GetClasses = function(tool, GET_LOADED_CLASSES);
        ok("GetLoadedClasses", get(tool, &mut count, &mut classes))?;
    }
    let array = env
        .new_object_array(count, "java/lang/Class", JObject::null())
        .map_err(|e| e.to_string())?;
    for i in 0..count {
        // SAFETY: `count` local references, each deleted once here.
        let class = unsafe { JObject::from_raw(*classes.add(i as usize)) };
        env.set_object_array_element(&array, i, &class)
            .and_then(|()| env.delete_local_ref(class))
            .map_err(|e| e.to_string())?;
    }
    // SAFETY: the JVM's own allocation, freed once.
    unsafe {
        let free: Deallocate = function(tool, DEALLOCATE);
        ok("Deallocate", free(tool, classes.cast()))?;
    }
    Ok(array)
}

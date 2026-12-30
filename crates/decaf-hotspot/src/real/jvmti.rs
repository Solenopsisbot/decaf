//! The JVM's class file hook, for the two classes Decaf changes: one of Fabric Loader and the
//! game's `Main`. The hook is off again before `Main` runs.
//!
//! The function table is JVMTI's (`jvmti.h`): a pointer to a table of functions, numbered from 1.
//! The launch uses only documented functions that need no capability, so the JVM itself runs no
//! differently: no agent option, no `java.instrument`, no redefinition. The heap walk of the
//! measurement ([`byte_array_owners`]) asks for one capability, after the launch is over.

use super::{GAME, record};
use jni::objects::{JByteArray, JObject, JObjectArray, JString, JValue};
use jni::sys;
use jni::{JNIEnv, JavaVM};
use std::ffi::{CStr, c_char, c_void};

const VERSION: sys::jint = 0x3001_0200;
const SET_EVENT_NOTIFICATION_MODE: usize = 2;
const ALLOCATE: usize = 46;
const DEALLOCATE: usize = 47;
const GET_CLASS_STATUS: usize = 49;
const GET_LOADED_CLASSES: usize = 78;
const SET_TAG: usize = 107;
const FOLLOW_REFERENCES: usize = 115;
const SET_EVENT_CALLBACKS: usize = 122;
const ADD_CAPABILITIES: usize = 142;
const CLASS_FILE_LOAD_HOOK: sys::jint = 54;
/// `jvmtiEventCallbacks` is an array of functions that begins with event 50.
const FIRST_EVENT: sys::jint = 50;

type Env = *mut *const *const c_void;
type SetMode = unsafe extern "C" fn(Env, sys::jint, sys::jint, sys::jobject, ...) -> sys::jint;
type SetCallbacks = unsafe extern "C" fn(Env, *const *const c_void, sys::jint) -> sys::jint;
type Allocate = unsafe extern "C" fn(Env, i64, *mut *mut u8) -> sys::jint;
type Deallocate = unsafe extern "C" fn(Env, *mut u8) -> sys::jint;
type GetClasses = unsafe extern "C" fn(Env, *mut sys::jint, *mut *mut sys::jclass) -> sys::jint;

type ClassStatus = unsafe extern "C" fn(Env, sys::jclass, *mut sys::jint) -> sys::jint;
type AddCapabilities = unsafe extern "C" fn(Env, *const [u32; 4]) -> sys::jint;
type SetTag = unsafe extern "C" fn(Env, sys::jobject, i64) -> sys::jint;
type FollowReferences = unsafe extern "C" fn(
    Env,
    sys::jint,
    sys::jclass,
    sys::jobject,
    *const [*const c_void; 16],
    *mut c_void,
) -> sys::jint;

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

/// `ClassFileLoadHook`. A class that is neither goes on untouched. One that cannot be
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
    if ![LOADER, GAME.main].iter().any(|n| n.as_bytes() == name) {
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
        let class = if name == LOADER.as_bytes() {
            LOADER
        } else {
            GAME.main
        };
        let changed = if class == LOADER {
            changed_loader(jni, bytes)
        } else if is_knot(jni, &loader)? {
            // SAFETY: a live environment.
            unsafe { switch(env, false)? };
            changed_main(jni, &loader, bytes)
        } else {
            return Ok(());
        };
        let changed = changed.map_err(|e| format!("{class}: {e}"))?;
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

/// The loader's class with calls into `Gate` in `invokeEntrypoints`.
fn changed_loader(env: &mut JNIEnv, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let given = env
        .byte_array_from_slice(bytes)
        .map_err(|e| e.to_string())?;
    let changed = env
        .call_static_method(
            PATCH,
            "invokeEntrypoints",
            "([B)[B",
            &[JValue::Object(&given)],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    env.convert_byte_array(JByteArray::from(changed))
        .map_err(|e| e.to_string())
}

/// Whether `loader` is the one Knot defines the game in.
fn is_knot(env: &mut JNIEnv, loader: &JObject) -> Result<bool, String> {
    env.call_static_method(
        PATCH,
        "isKnot",
        "(Ljava/lang/ClassLoader;)Z",
        &[JValue::Object(loader)],
    )
    .and_then(|v| v.z())
    .map_err(|_| crate::java_error(env))
}

/// Knot's own `Main`, with the stop in its `main`, and the record of what is left of it. The
/// loader's class comes first: without its record of the stages the stop would refuse later, and
/// with less to say.
fn changed_main(env: &mut JNIEnv, loader: &JObject, bytes: &[u8]) -> Result<Vec<u8>, String> {
    if !record::is_changed(LOADER) {
        return Err(format!("it was defined before {LOADER}"));
    }
    let after: Vec<String> = GAME.after.iter().map(|n| n.to_string()).collect();
    let after = crate::jstrings(env, &after)?;
    let given = env
        .byte_array_from_slice(bytes)
        .map_err(|e| e.to_string())?;
    let stop = env.new_string(GAME.stop).map_err(|e| e.to_string())?;
    let (given, after, stop) = (
        JValue::Object(&given),
        JValue::Object(&after),
        JValue::Object(&stop),
    );
    let rows = env
        .call_static_method(
            PATCH,
            "main",
            "([B[Ljava/lang/String;Ljava/lang/String;)[Ljava/lang/String;",
            &[given, after, stop],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let rows = strings(env, rows)?;
    let changed = env
        .call_static_method(
            PATCH,
            "stopMain",
            "([B[Ljava/lang/String;Ljava/lang/String;Ljava/lang/ClassLoader;)[B",
            &[given, after, stop, JValue::Object(loader)],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let changed = env
        .convert_byte_array(JByteArray::from(changed))
        .map_err(|e| e.to_string())?;
    let game = env.new_global_ref(loader).map_err(|e| e.to_string())?;
    record::checked(rows, game);
    Ok(changed)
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

/// The classes among `loaded` that `names` has, dotted, each with whether its initializer has run
/// or begun: a class that is only loaded has run no code.
pub(super) fn initialized(
    env: &mut JNIEnv,
    loaded: &JObjectArray,
    names: &[String],
) -> Result<Vec<(String, bool)>, String> {
    const INITIALIZED: sys::jint = 4;
    let vm = env.get_java_vm().map_err(|e| e.to_string())?;
    let tool = environment(&vm)?;
    let mut found = Vec::new();
    for i in 0..env.get_array_length(loaded).map_err(|e| e.to_string())? {
        let class = env
            .get_object_array_element(loaded, i)
            .map_err(|e| e.to_string())?;
        let name = env
            .call_method(&class, "getName", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let name = JString::from(name);
        let text: String = env.get_string(&name).map_err(|e| e.to_string())?.into();
        if names.contains(&text) {
            let mut status = 0;
            // SAFETY: the documented function on a live class reference.
            unsafe {
                let get: ClassStatus = function(tool, GET_CLASS_STATUS);
                ok("GetClassStatus", get(tool, class.as_raw(), &mut status))?;
            }
            found.push((text, status & INITIALIZED != 0));
        }
        env.delete_local_ref(name)
            .and_then(|()| env.delete_local_ref(class))
            .map_err(|e| e.to_string())?;
    }
    Ok(found)
}

/// One row of [`byte_array_owners`]: the owner, whether the arrays belong to strings, how many
/// there are and their bytes.
pub(super) type Owned = (String, bool, u64, u64);

/// What the walk in [`byte_array_owners`] knows. Class `i` of the JVM's list has tag `i + 1`.
struct Walk {
    /// For each class tag: whether it only holds things for another class (arrays, strings,
    /// collections, references).
    passes_on: Vec<bool>,
    bytes: i64,
    string: i64,
    class: i64,
    found: std::collections::HashMap<(i64, bool), (u64, u64)>,
}

/// Bit 40 marks an object the walk has met; the bits below it are its owner's class tag.
const MET: i64 = 1 << 40;

/// `jvmtiHeapReferenceCallback`: called once for each reference to an object, from the roots on.
/// The first reference decides the owner: the class that holds it, or the owner of the holder when
/// the holder only passes on.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn reference(
    _kind: sys::jint,
    _info: *const c_void,
    class: i64,
    holder_class: i64,
    size: i64,
    tag: *mut i64,
    holder: *mut i64,
    _length: sys::jint,
    walk: *mut c_void,
) -> sys::jint {
    const VISIT: sys::jint = 0x100;
    // SAFETY: the pointer given to FollowReferences, which calls back on its own thread only, and
    // tags that are valid over this call (`holder` is null for a root).
    let (walk, tag, holder) = unsafe {
        (
            &mut *walk.cast::<Walk>(),
            &mut *tag,
            holder.as_ref().copied(),
        )
    };
    // A class object keeps its class's tag, and a met object its owner.
    if *tag != 0 {
        return VISIT;
    }
    let holder = holder.unwrap_or(0);
    let passes_on = walk
        .passes_on
        .get(holder_class.wrapping_sub(1) as usize)
        .copied()
        .unwrap_or(false);
    let owner = if holder_class == walk.class || passes_on {
        holder & (MET - 1)
    } else {
        holder_class
    };
    *tag = MET | owner;
    if class == walk.bytes {
        let of = walk
            .found
            .entry((owner, holder_class == walk.string))
            .or_default();
        of.0 += 1;
        of.1 += size as u64;
    }
    VISIT
}

/// Which classes the heap's `byte[]`s belong to, the largest share first. A walk of the whole heap
/// that tags every object, so it takes much native memory and comes after every number is read.
/// An object two classes hold counts for the one the walk meets first.
pub(super) fn byte_array_owners(env: &mut JNIEnv) -> Result<Vec<Owned>, String> {
    let vm = env.get_java_vm().map_err(|e| e.to_string())?;
    let tool = environment(&vm)?;
    let loaded = loaded_classes(env)?;
    let count = env.get_array_length(&loaded).map_err(|e| e.to_string())?;
    // SAFETY: `can_tag_objects` is the structure's first bit.
    unsafe {
        let add: AddCapabilities = function(tool, ADD_CAPABILITIES);
        ok("AddCapabilities", add(tool, &[1, 0, 0, 0]))?;
    }
    let mut names = Vec::with_capacity(count as usize);
    for i in 0..count {
        let class = env
            .get_object_array_element(&loaded, i)
            .map_err(|e| e.to_string())?;
        // SAFETY: a live local reference.
        unsafe {
            let set: SetTag = function(tool, SET_TAG);
            ok("SetTag", set(tool, class.as_raw(), i64::from(i) + 1))?;
        }
        let name = env
            .call_method(&class, "getName", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let name = JString::from(name);
        let text: String = env.get_string(&name).map_err(|e| e.to_string())?.into();
        env.delete_local_ref(name)
            .and_then(|()| env.delete_local_ref(class))
            .map_err(|e| e.to_string())?;
        names.push(text);
    }
    let tag = |name: &str| {
        names
            .iter()
            .position(|n| n == name)
            .map(|at| at as i64 + 1)
            .ok_or_else(|| format!("{name} is not loaded"))
    };
    let mut walk = Walk {
        passes_on: names.iter().map(|n| passes_on(n)).collect(),
        bytes: tag("[B")?,
        string: tag("java.lang.String")?,
        class: tag("java.lang.Class")?,
        found: Default::default(),
    };
    let mut callbacks = [std::ptr::null::<c_void>(); 16];
    callbacks[1] = reference as *const c_void;
    // SAFETY: the documented function; the callbacks and `walk` live over the call.
    unsafe {
        let follow: FollowReferences = function(tool, FOLLOW_REFERENCES);
        let none = std::ptr::null_mut();
        let data = (&raw mut walk).cast();
        ok(
            "FollowReferences",
            follow(tool, 0, none, none, &callbacks, data),
        )?;
    }
    let mut rows: Vec<Owned> = walk
        .found
        .into_iter()
        .map(|((owner, text), (n, bytes))| {
            let name = names.get(owner.wrapping_sub(1) as usize);
            (name.map_or("(a root)", |n| n).to_owned(), text, n, bytes)
        })
        .collect();
    rows.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
    Ok(rows)
}

fn passes_on(class: &str) -> bool {
    const HOLDERS: &[&str] = &[
        "[",
        "java.lang.String",
        "java.lang.ref.",
        "java.util.",
        "com.google.common.collect.",
        "it.unimi.dsi.fastutil.",
    ];
    HOLDERS.iter().any(|h| class.starts_with(h))
        && !["java.util.zip.", "java.util.jar."]
            .iter()
            .any(|h| class.starts_with(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map held by `Owner` (class 5) holds a string that holds the array.
    #[test]
    fn a_byte_array_belongs_to_the_first_class_that_does_not_pass_on() {
        // Tags: 1 byte[], 2 String, 3 Class, 4 HashMap, 5 Owner.
        let mut walk = Walk {
            passes_on: vec![true, true, false, true, false],
            bytes: 1,
            string: 2,
            class: 3,
            found: Default::default(),
        };
        let mut meet = |class: i64, holder_class: i64, tag: &mut i64, holder: Option<&mut i64>| {
            let holder = holder.map_or(std::ptr::null_mut(), std::ptr::from_mut);
            let walk = (&raw mut walk).cast();
            // SAFETY: the callback's own contract, with live tags.
            unsafe {
                reference(
                    8,
                    std::ptr::null(),
                    class,
                    holder_class,
                    24,
                    tag,
                    holder,
                    -1,
                    walk,
                )
            }
        };
        let (mut owner, mut map, mut text, mut bytes) = (0, 0, 0, 0);
        meet(5, 0, &mut owner, None);
        meet(4, 5, &mut map, Some(&mut owner));
        meet(2, 4, &mut text, Some(&mut map));
        meet(1, 2, &mut bytes, Some(&mut text));
        // A second reference to a met array changes nothing.
        meet(1, 4, &mut bytes, Some(&mut map));
        // A static field: the holder is the class object, whose tag is its class.
        let (mut class, mut other) = (5, 0);
        meet(1, 3, &mut other, Some(&mut class));
        assert_eq!(walk.found[&(5, true)], (1, 24));
        assert_eq!(walk.found[&(5, false)], (1, 24));
        assert_eq!(walk.found.len(), 2);
        assert!(passes_on("java.util.HashMap$Node") && passes_on("[Ljava.lang.Object;"));
        assert!(!passes_on("java.util.zip.ZipFile$Source") && !passes_on("a.B"));
    }
}

//! JNI entry points for rewritten JDK sites. Reuse the interpreter's host and
//! virtual filesystem, including its count keys and persistent file state.

use crate::hotspot::{bridge, facts::split_method, game_init_trace};
use crate::hotspot::native;
use crate::runtime::{
    ClassFile, Host, HostKind, HostRef, MethodRef, NativeError, NativeJar, OperandTier, StdHost,
    Value,
};
use jni::objects::{JByteArray, JClass, JLongArray, JObject, JObjectArray, JString, JValue};
use jni::sys::jobject;
use jni::{JNIEnv, NativeMethod};
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

static VFS: OnceLock<NativeJar> = OnceLock::new();

/// Realpack-r16 review B2: every whole-file model call (`Boundary.model` on `Files`, `File` or
/// `Path`) and every file-stream call (`Boundary.io`) so far, on any thread. `AsyncFiles`'s
/// channel answers `size` and `write` from the file at its path only while this has not moved
/// since its own last step: any file call in between may have unlinked or replaced the file the
/// channel holds open, which the model's paths cannot tell apart.
static FILE_CALLS: AtomicU64 = AtomicU64::new(0);

// Shared empty jar used only as an interpreter receiver for `java/nio/file/Path` / `java/io/File`
// model calls in `file()`. `NativeJar` has interior `OnceLock` caches (`server_config_plugins`,
// `client_config_plugins`, failed targets), all of which depend strictly on the jar's own (empty)
// entries and metadata, never on the caller's `StdHost` session, so sharing one empty jar across
// sessions in a process cannot leak host state.
static EMPTY_JAR: OnceLock<NativeJar> = OnceLock::new();
const VFS_CLASS: &str = "decaf/rt/sandbox/VfsCalls";

/// Result of a side-effect-free host query against the active launch's `SystemProperties`
/// overlay (docs/hotspot/sandbox.md, "Host/runtime overlay query").
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OverlayProperty {
    /// Key is untainted and absent in the launch model. Ambient JVM properties are separate.
    Unset,
    /// Key has an intrinsic, fixed launch or mod-owned String value.
    Set(String),
    /// Key is tainted, invalid or launch-dependent.
    Unknown,
}

/// Query the active launch's `SystemProperties` overlay for `key` without mutating state,
/// recording a count, or advancing the file epoch. Used by host-side gates such as realpack r20's
/// `fabric.event.dumpInvokers` check.
#[allow(dead_code)]
pub(crate) fn overlay_property(
    env: &mut JNIEnv<'_>,
    key: &str,
) -> Result<OverlayProperty, jni::errors::Error> {
    let jkey = env.new_string(key)?;
    let encoded = env
        .call_static_method(
            "decaf/rt/sandbox/SystemProperties",
            "lookupEncoded",
            "(Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&jkey)],
        )?
        .l()?;
    if encoded.is_null() {
        return Ok(OverlayProperty::Unknown);
    }
    let text: String = env.get_string((&encoded).into())?.into();
    if text == "U" {
        Ok(OverlayProperty::Unset)
    } else if let Some(val) = text.strip_prefix("S:") {
        Ok(OverlayProperty::Set(val.to_owned()))
    } else {
        Ok(OverlayProperty::Unknown)
    }
}

pub fn register(env: &mut JNIEnv<'_>) -> Result<(), String> {
    let class = (|| -> jni::errors::Result<Vec<u8>> {
        let bytes = env
            .call_static_method("decaf/rt/sandbox/Boundary", "vfsClass", "()[B", &[])?
            .l()?;
        env.convert_byte_array(JByteArray::from(bytes))
    })()
    .map_err(|e| format!("Load sandbox VFS helper: {e}"))?;
    let class = ClassFile::parse(&class).map_err(|e| format!("Parse sandbox VFS helper: {e}"))?;
    let _ = VFS.set(NativeJar::from_classes([class]));
    env.register_native_methods(
        "decaf/rt/sandbox/Boundary",
        &[
            NativeMethod {
                name: "refusalCount".into(),
                sig: "()I".into(),
                fn_ptr: refusal_count as *mut c_void,
            },
            // Realpack-r16: the session's counted calls so far, so `AsyncFiles` sees which of
            // its model steps were counted (a counted model call may answer a placeholder value).
            NativeMethod {
                name: "countedCalls".into(),
                sig: "()J".into(),
                fn_ptr: counted_calls as *mut c_void,
            },
            // `TempFiles`: any count or refusal, on any thread.
            NativeMethod {
                name: "sessionSkips".into(),
                sig: "()J".into(),
                fn_ptr: session_skips as *mut c_void,
            },
            NativeMethod {
                name: "threadSkips".into(),
                sig: "()J".into(),
                fn_ptr: thread_skips as *mut c_void,
            },
            NativeMethod {
                name: "lostToThread".into(),
                sig: "(Ljava/lang/String;)V".into(),
                fn_ptr: lost_to_thread as *mut c_void,
            },
            NativeMethod {
                name: "randomSource".into(),
                sig: "(Ljava/lang/String;)V".into(),
                fn_ptr: random_source as *mut c_void,
            },
            // Realpack-r16 review B2: [`FILE_CALLS`].
            NativeMethod {
                name: "fileCalls".into(),
                sig: "()J".into(),
                fn_ptr: file_calls as *mut c_void,
            },
            NativeMethod {
                name: "logRefusal".into(),
                sig: "(Ljava/lang/String;)V".into(),
                fn_ptr: log_refusal as *mut c_void,
            },
            // H2: a refusal the host already counted, seen by stage guards only.
            NativeMethod {
                name: "logRaised".into(),
                sig: "(Ljava/lang/String;)V".into(),
                fn_ptr: log_raised as *mut c_void,
            },
            NativeMethod {
                name: "refusalAt".into(),
                sig: "(I)Ljava/lang/String;".into(),
                fn_ptr: refusal_at as *mut c_void,
            },
            NativeMethod {
                name: "writeConsole".into(),
                sig: "(Ljava/lang/String;)V".into(),
                fn_ptr: write_console as *mut c_void,
            },
            NativeMethod {
                name: "countNative".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;I[Ljava/lang/String;)I".into(),
                fn_ptr: count as *mut c_void,
            },
            NativeMethod {
                name: "countBuilderWriteNative".into(),
                sig: "(Ljava/lang/Object;ILjava/lang/String;Ljava/lang/String;Ljava/lang/String;)I"
                    .into(),
                fn_ptr: count_builder_write as *mut c_void,
            },
            NativeMethod {
                name: "countAudited".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;IZ[Ljava/lang/String;)Ljava/lang/String;".into(),
                fn_ptr: count_audited as *mut c_void,
            },
            NativeMethod {
                name: "countCompared".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I".into(),
                fn_ptr: count_compared as *mut c_void,
            },
            NativeMethod {
                name: "countFileInert".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I".into(),
                fn_ptr: count_file_inert as *mut c_void,
            },
            NativeMethod {
                name: "initializedByName".into(),
                sig: "(Ljava/lang/String;)V".into(),
                fn_ptr: initialized_by_name as *mut c_void,
            },
            NativeMethod {
                name: "initializedByNameLoader".into(),
                sig: "(Ljava/lang/String;Z)V".into(),
                fn_ptr: initialized_by_name_loader as *mut c_void,
            },
            NativeMethod {
                name: "realLaunchSign".into(),
                sig: "(ILjava/lang/String;)V".into(),
                fn_ptr: real_launch_sign as *mut c_void,
            },
            NativeMethod {
                name: "registerModLoader".into(),
                sig: "(Ljava/lang/ClassLoader;)V".into(),
                fn_ptr: register_mod_loader as *mut c_void,
            },
            NativeMethod {
                name: "registerModThread".into(),
                sig: "(Ljava/lang/Thread;)V".into(),
                fn_ptr: register_mod_thread as *mut c_void,
            },
            NativeMethod {
                name: "pluginWindowEnter".into(),
                sig: "()V".into(),
                fn_ptr: plugin_window_enter as *mut c_void,
            },
            NativeMethod {
                name: "pluginWindowExit".into(),
                sig: "()V".into(),
                fn_ptr: plugin_window_exit as *mut c_void,
            },
            NativeMethod {
                name: "isMissingServerClasspathClass".into(),
                sig: "(Ljava/lang/String;)Z".into(),
                fn_ptr: is_missing_server_classpath_class as *mut c_void,
            },
            NativeMethod {
                name: "isDeclaredServerClasspathClass".into(),
                sig: "(Ljava/lang/String;)Z".into(),
                fn_ptr: is_declared_server_classpath_class as *mut c_void,
            },
            NativeMethod {
                name: "countValueNative".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)J".into(),
                fn_ptr: count_value as *mut c_void,
            },
            // Review round 6: the shared JDK-data classes and option allow-list
            // (`crate::runtime::io_epoch`), read by `Boundary.tierOf` and `optionsAllowed`.
            NativeMethod {
                name: "jdkDataClasses".into(),
                sig: "()[Ljava/lang/String;".into(),
                fn_ptr: jdk_data_classes as *mut c_void,
            },
            // Fileio round 11c: the collections `Files.write(Path, Iterable, ..)` is answered for
            // (`crate::runtime::FILES_WRITE_LINE_SOURCES`), read by `Models.lines`.
            NativeMethod {
                name: "lineSourceClasses".into(),
                sig: "()[Ljava/lang/String;".into(),
                fn_ptr: line_source_classes as *mut c_void,
            },
            NativeMethod {
                name: "optionAllowed".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I"
                    .into(),
                fn_ptr: option_allowed as *mut c_void,
            },
            NativeMethod {
                name: "io".into(),
                sig: "(ILjava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[Ljava/lang/Object;[Ljava/lang/String;)Ljava/lang/Object;"
                    .into(),
                fn_ptr: io as *mut c_void,
            },
            NativeMethod {
                name: "model".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;)Ljava/lang/Object;"
                    .into(),
                fn_ptr: model as *mut c_void,
            },
        ],
    )
    .map_err(|e| format!("RegisterNatives (sandbox): {e}"))?;
    // Before anything in this JVM looks a host name up: the JDK picks its resolver then.
    env.call_static_method("decaf/rt/sandbox/NameLookups", "install", "()V", &[])
        .map_err(|e| format!("install the resolver: {e}"))?;
    register_mod_threads(env)
}

fn register_mod_threads(env: &mut JNIEnv<'_>) -> Result<(), String> {
    env.register_native_methods(
        "decaf/rt/sandbox/ModThreads",
        &[
            NativeMethod {
                name: "bindWorkerNative".into(),
                sig: "(JJ[Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z".into(),
                fn_ptr: mt_bind_worker as *mut c_void,
            },
            NativeMethod {
                name: "enterTaskWindowNative".into(),
                sig: "(JJ[Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V".into(),
                fn_ptr: mt_enter_task_window as *mut c_void,
            },
            NativeMethod {
                name: "exitTaskWindowNative".into(),
                sig: "(JJ)[Ljava/lang/Object;".into(),
                fn_ptr: mt_exit_task_window as *mut c_void,
            },
            NativeMethod {
                name: "readThreadOutcomeNative".into(),
                sig: "(JJ)[Ljava/lang/Object;".into(),
                fn_ptr: mt_read_thread_outcome as *mut c_void,
            },
            NativeMethod {
                name: "mergeOutcomeNative".into(),
                sig: "(JJ[Ljava/lang/String;)I".into(),
                fn_ptr: mt_merge_outcome as *mut c_void,
            },
            NativeMethod {
                name: "recordAttributedCountNative".into(),
                sig:
                    "(J[Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Z)V"
                        .into(),
                fn_ptr: mt_record_attributed_count as *mut c_void,
            },
            NativeMethod {
                name: "setTeardownInProgressNative".into(),
                sig: "(JZ[J)V".into(),
                fn_ptr: mt_set_teardown_in_progress as *mut c_void,
            },
            NativeMethod {
                name: "markJvmPoisonedNative".into(),
                sig: "(Ljava/lang/String;)V".into(),
                fn_ptr: mt_mark_jvm_poisoned as *mut c_void,
            },
            NativeMethod {
                name: "jvmPoisonedReasonNative".into(),
                sig: "()Ljava/lang/String;".into(),
                fn_ptr: mt_jvm_poisoned_reason as *mut c_void,
            },
            NativeMethod {
                name: "isSessionActiveNative".into(),
                sig: "()Z".into(),
                fn_ptr: mt_is_session_active as *mut c_void,
            },
            NativeMethod {
                name: "currentExecContextIdNative".into(),
                sig: "()J".into(),
                fn_ptr: mt_current_exec_context_id as *mut c_void,
            },
            NativeMethod {
                name: "timerThreadNative".into(),
                sig: "(Ljava/util/Timer;)Ljava/lang/Thread;".into(),
                fn_ptr: mt_timer_thread as *mut c_void,
            },
            NativeMethod {
                name: "fileEdgeNative".into(),
                sig: "(JZ)V".into(),
                fn_ptr: mt_file_edge as *mut c_void,
            },
            NativeMethod {
                name: "filePoolEdgeNative".into(),
                sig: "(JJZ)V".into(),
                fn_ptr: mt_file_pool_edge as *mut c_void,
            },
            NativeMethod {
                name: "fileAwaitedNative".into(),
                sig: "(J)V".into(),
                fn_ptr: mt_file_awaited as *mut c_void,
            },
            NativeMethod {
                name: "waitInFlightWorkerNatives".into(),
                sig: "(J)Z".into(),
                fn_ptr: mt_wait_in_flight_worker_natives as *mut c_void,
            },
            NativeMethod {
                name: "modelledProcessorsNative".into(),
                sig: "()I".into(),
                fn_ptr: mt_modelled_processors as *mut c_void,
            },
        ],
    )
    .map_err(|e| format!("RegisterNatives (ModThreads): {e}"))
}

fn read_string_array(env: &mut JNIEnv<'_>, array: &JObjectArray<'_>) -> Vec<String> {
    if array.is_null() {
        return Vec::new();
    }
    let Ok(len) = env.get_array_length(array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(len.max(0) as usize);
    for i in 0..len {
        if let Ok(elem) = env.get_object_array_element(array, i)
            && !elem.is_null()
        {
            let s = JString::from(elem);
            if let Ok(text) = env.get_string(&s) {
                out.push(String::from(text));
            }
            let _ = env.delete_local_ref(s);
        }
    }
    out
}

fn outcome_to_java<'l>(env: &mut JNIEnv<'l>, counted: u64, refusals: Vec<String>) -> jobject {
    (|| -> jni::errors::Result<jobject> {
        let out = env.new_object_array(2, "java/lang/Object", JObject::null())?;
        let boxed = env.call_static_method(
            "java/lang/Long",
            "valueOf",
            "(J)Ljava/lang/Long;",
            &[JValue::Long(counted as i64)],
        )?;
        let boxed_obj = boxed.l()?;
        env.set_object_array_element(&out, 0, &boxed_obj)?;
        let _ = env.delete_local_ref(boxed_obj);
        let arr =
            env.new_object_array(refusals.len() as i32, "java/lang/String", JObject::null())?;
        for (i, r) in refusals.iter().enumerate() {
            let s = env.new_string(r)?;
            env.set_object_array_element(&arr, i as i32, &s)?;
            let _ = env.delete_local_ref(s);
        }
        env.set_object_array_element(&out, 1, &arr)?;
        let _ = env.delete_local_ref(arr);
        Ok(out.into_raw())
    })()
    .unwrap_or(std::ptr::null_mut())
}

extern "system" fn mt_bind_worker<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    session_id: i64,
    thread_key: i64,
    mod_ids: JObjectArray<'l>,
    stage: JString<'l>,
    thread_name: JString<'l>,
) -> jni::sys::jboolean {
    native::boundary(&mut env, 0, |env| {
        let mods = read_string_array(env, &mod_ids);
        let stage = if stage.is_null() {
            String::new()
        } else {
            env.get_string(&stage).map(String::from).unwrap_or_default()
        };
        let name = if thread_name.is_null() {
            String::new()
        } else {
            env.get_string(&thread_name)
                .map(String::from)
                .unwrap_or_default()
        };
        u8::from(bridge::bind_worker(
            session_id as u64,
            thread_key as u64,
            mods,
            stage,
            name,
        ))
    })
}

extern "system" fn mt_enter_task_window<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    session_id: i64,
    task_id: i64,
    mod_ids: JObjectArray<'l>,
    stage: JString<'l>,
    thread_name: JString<'l>,
) {
    native::boundary(&mut env, (), |env| {
        let mods = read_string_array(env, &mod_ids);
        let stage = if stage.is_null() {
            String::new()
        } else {
            env.get_string(&stage).map(String::from).unwrap_or_default()
        };
        let name = if thread_name.is_null() {
            String::new()
        } else {
            env.get_string(&thread_name)
                .map(String::from)
                .unwrap_or_default()
        };
        // A pending JNI exception makes enter throw in Java. Do not install a Rust
        // frame which the caller would then have no way to know it must pop.
        if !env.exception_check().expect("check pending JNI exception")
            && !bridge::enter_task_window(session_id as u64, task_id as u64, mods, stage, name)
        {
            let _ = env.throw_new("java/lang/IllegalStateException", "unadmitted task window");
        }
    });
}

extern "system" fn mt_exit_task_window<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    session_id: i64,
    task_id: i64,
) -> jobject {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        let Some((counted, refusals)) = bridge::exit_task_window(session_id as u64, task_id as u64)
        else {
            return std::ptr::null_mut();
        };
        outcome_to_java(env, counted, refusals)
    })
}

extern "system" fn mt_read_thread_outcome<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    session_id: i64,
    thread_key: i64,
) -> jobject {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        let Some((counted, refusals)) =
            bridge::read_thread_outcome(session_id as u64, thread_key as u64)
        else {
            return std::ptr::null_mut();
        };
        outcome_to_java(env, counted, refusals)
    })
}

extern "system" fn mt_merge_outcome<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    session_id: i64,
    counted_delta: i64,
    refusals: JObjectArray<'l>,
) -> i32 {
    bridge::worker_boundary(&mut env, -1, |env| {
        let list = read_string_array(env, &refusals);
        if env.exception_check().expect("check pending JNI exception") {
            return -1;
        }
        bridge::merge_context_outcome(session_id as u64, counted_delta.max(0) as u64, list)
    })
}

extern "system" fn mt_record_attributed_count<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    session_id: i64,
    mod_ids: JObjectArray<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
    file_inert: jni::sys::jboolean,
) {
    native::boundary(&mut env, (), |env| {
        let mods = read_string_array(env, &mod_ids);
        let Ok(call) = member(env, owner, name, desc) else {
            return;
        };
        bridge::record_attributed_count(
            session_id as u64,
            mods,
            call.owner,
            call.name,
            call.descriptor,
            file_inert != 0,
        );
    });
}

extern "system" fn mt_set_teardown_in_progress<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    session_id: i64,
    in_progress: jni::sys::jboolean,
    targets: JLongArray<'l>,
) {
    native::boundary(&mut env, (), |env| {
        let keys = if targets.is_null() {
            None
        } else {
            let Ok(n) = env.get_array_length(&targets) else {
                return;
            };
            let mut keys = vec![0; n as usize];
            if env.get_long_array_region(&targets, 0, &mut keys).is_err() {
                return;
            }
            Some(keys.into_iter().map(|key| key as u64).collect())
        };
        bridge::set_teardown_in_progress(session_id as u64, in_progress != 0, keys);
    });
}

extern "system" fn mt_mark_jvm_poisoned<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    reason: JString<'l>,
) {
    native::boundary(&mut env, (), |env| {
        let text = if reason.is_null() {
            "outlived session".to_owned()
        } else {
            env.get_string(&reason)
                .map(String::from)
                .unwrap_or_else(|_| "outlived session".to_owned())
        };
        bridge::mark_jvm_poisoned(text);
    });
}

extern "system" fn mt_jvm_poisoned_reason<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
) -> jni::sys::jstring {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        bridge::jvm_poisoned().map_or(std::ptr::null_mut(), |why| {
            env.new_string(why)
                .map_or(std::ptr::null_mut(), JString::into_raw)
        })
    })
}

extern "system" fn mt_is_session_active<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
) -> jni::sys::jboolean {
    native::boundary(&mut env, 0, |_| u8::from(bridge::thread_window_active()))
}

extern "system" fn mt_current_exec_context_id<'l>(mut env: JNIEnv<'l>, _: JClass<'l>) -> i64 {
    // Bind before any Java observation, inheritance or poll deduplication.
    // Zero is dispatch's real key, never a fallback for an untagged caller.
    bridge::worker_boundary(
        &mut env,
        i64::MIN,
        |env| match bridge::observation_context() {
            Ok(bridge::ExecContextId::Thread(k)) => (k & 0x7fff_ffff_ffff_ffff) as i64,
            Ok(bridge::ExecContextId::Task(id)) => (id | (1u64 << 63)) as i64,
            Err(fail) => {
                bridge::reject(env, fail);
                i64::MIN
            }
        },
    )
}

extern "system" fn mt_wait_in_flight_worker_natives<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    timeout_ms: i64,
) -> jni::sys::jboolean {
    native::boundary(&mut env, 0, |_| {
        let timeout = std::time::Duration::from_millis(timeout_ms.max(0) as u64);
        u8::from(crate::hotspot::vm::wait_in_flight_worker_natives(timeout, 1).is_ok())
    })
}

// JDK 25 Timer.<init>(String, boolean) stores and starts this final
// TimerThread before returning. No STATE borrow and no reflective access
// granted to mod code. A layout mismatch must prevent publication.
extern "system" fn mt_timer_thread<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    timer: JObject<'l>,
) -> jobject {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        env.get_field(&timer, "thread", "Ljava/util/TimerThread;")
            .and_then(|value| value.l())
            .map_or(std::ptr::null_mut(), JObject::into_raw)
    })
}

extern "system" fn mt_file_edge<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    context: i64,
    observed: u8,
) {
    bridge::worker_boundary(&mut env, (), |env| {
        let key = context_key(context);
        if let Err(fail) = bridge::try_with_context(|s| s.file_edge(key, observed != 0))
            && !matches!(fail, bridge::Fail::Inactive)
        {
            bridge::reject(env, fail);
        }
    });
}

/// `ModThreads`' key for an execution context: a task has the sign bit set.
fn context_key(context: i64) -> bridge::ExecContextId {
    if context < 0 {
        bridge::ExecContextId::Task((context & i64::MAX) as u64)
    } else {
        bridge::ExecContextId::Thread(context as u64)
    }
}

/// `task` is submitted to the JDK single-thread executor `pool`, or starts on its one worker
/// (`State::file_pool_edge`).
extern "system" fn mt_file_pool_edge<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    pool: i64,
    task: i64,
    started: u8,
) {
    bridge::worker_boundary(&mut env, (), |env| {
        let task = context_key(task);
        if let Err(fail) =
            bridge::try_with_context(|s| s.file_pool_edge(pool as u64, task, started != 0))
            && !matches!(fail, bridge::Fail::Inactive)
        {
            bridge::reject(env, fail);
        }
    });
}

/// Mixin's selection waits for `task` (`State::file_awaited`), or, for 0, it has ended.
extern "system" fn mt_file_awaited<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, task: i64) {
    bridge::worker_boundary(&mut env, (), |env| {
        let task = (task != 0).then(|| context_key(task));
        if let Err(fail) = bridge::try_with_context(|s| s.file_awaited(task))
            && !matches!(fail, bridge::Fail::Inactive)
        {
            bridge::reject(env, fail);
        }
        if task.is_none() {
            game_init_trace::stage(env, game_init_trace::Phase::Open, "selection closed");
        }
    });
}

extern "system" fn mt_modelled_processors<'l>(mut env: JNIEnv<'l>, _: JClass<'l>) -> i32 {
    native::boundary(&mut env, 1, |_| {
        std::thread::available_parallelism().map_or(1, |n| n.get() as i32)
    })
}

/// `Boundary.jdkDataClasses`: [`crate::runtime::JDK_DATA_CLASSES`] as binary names
/// (`sun.nio.fs.UnixPath`), the one list both runtimes classify JDK data by.
extern "system" fn jdk_data_classes<'l>(mut env: JNIEnv<'l>, _: JClass<'l>) -> jobject {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        (|| -> jni::errors::Result<jobject> {
            let names = crate::runtime::JDK_DATA_CLASSES;
            let array =
                env.new_object_array(names.len() as i32, "java/lang/String", JObject::null())?;
            for (index, name) in names.iter().enumerate() {
                let text = env.new_string(name.replace('/', "."))?;
                env.set_object_array_element(&array, index as i32, &text)?;
                env.delete_local_ref(text)?;
            }
            Ok(array.into_raw())
        })()
        .unwrap_or(std::ptr::null_mut())
    })
}

/// `Boundary.lineSourceClasses`: [`crate::runtime::FILES_WRITE_LINE_SOURCES`] as binary
/// names (`java.util.ImmutableCollections$ListN`), the one list both runtimes answer
/// `Files.write(Path, Iterable, ..)` for.
extern "system" fn line_source_classes<'l>(mut env: JNIEnv<'l>, _: JClass<'l>) -> jobject {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        (|| -> jni::errors::Result<jobject> {
            let names = crate::runtime::FILES_WRITE_LINE_SOURCES;
            let array =
                env.new_object_array(names.len() as i32, "java/lang/String", JObject::null())?;
            for (index, name) in names.iter().enumerate() {
                let text = env.new_string(name.replace('/', "."))?;
                env.set_object_array_element(&array, index as i32, &text)?;
                env.delete_local_ref(text)?;
            }
            Ok(array.into_raw())
        })()
        .unwrap_or(std::ptr::null_mut())
    })
}

/// `Boundary.optionAllowed`: [`crate::runtime::option_allowed`] for one option
/// (`java/nio/file/StandardOpenOption/READ`) of a call of `owner#name descriptor`. 1 when allowed.
extern "system" fn option_allowed<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    descriptor: JString<'l>,
    option: JString<'l>,
) -> i32 {
    native::boundary(&mut env, 0, |env| {
        let text = |env: &mut JNIEnv<'l>, value: &JString<'l>| -> Option<String> {
            env.get_string(value).ok().map(String::from)
        };
        let (Some(owner), Some(name), Some(descriptor), Some(option)) = (
            text(env, &owner),
            text(env, &name),
            text(env, &descriptor),
            text(env, &option),
        ) else {
            return 0;
        };
        i32::from(crate::runtime::option_allowed(
            &owner,
            &name,
            &descriptor,
            &option,
        ))
    })
}

extern "system" fn log_refusal(mut env: JNIEnv<'_>, _: JClass<'_>, what: JString<'_>) {
    bridge::worker_boundary(&mut env, (), |env| {
        if let Ok(text) = env.get_string(&what) {
            bridge::log_refusal(text.into());
        }
    });
}

extern "system" fn log_raised(mut env: JNIEnv<'_>, _: JClass<'_>, what: JString<'_>) {
    bridge::worker_boundary(&mut env, (), |env| {
        if let Ok(text) = env.get_string(&what) {
            bridge::log_raised(text.into());
        }
    });
}

/// Borrow the bridge state for a sandbox native that answers from the host. Mod code can
/// reach one from a thread the bridge did not admit, such as a JDK thread that runs a
/// callback; that thread gets the refusal every other native gives it, counted (failing
/// there would be an uncounted `InternalError`). A session a panic poisoned
/// (`bridge::State::poison`, e.g. a refused disk-backed jar read) refuses it, counted.
fn with_model<R>(env: &mut JNIEnv<'_>, f: impl FnOnce(&mut bridge::State) -> R) -> Option<R> {
    match bridge::try_with_model(f) {
        Ok(value) => Some(value),
        Err(fail) => {
            bridge::reject(env, fail);
            None
        }
    }
}

/// Whether this call comes from a worker or a task window, not the dispatch thread itself.
fn off_dispatch() -> bool {
    bridge::current_exec_context() != bridge::ExecContextId::Thread(0)
}

fn with_worker_model<R>(
    env: &mut JNIEnv<'_>,
    f: impl FnOnce(&mut bridge::State) -> R,
) -> Option<R> {
    match bridge::try_with_context_model(f) {
        Ok(answer) => Some(answer),
        Err(fail) => {
            bridge::reject(env, fail);
            None
        }
    }
}

/// Like [`with_model`], for `ExecContext`-admitted natives (`refusalCount`, `refusalAt`, `writeConsole`).
fn with_context<R>(env: &mut JNIEnv<'_>, f: impl FnOnce(&mut bridge::State) -> R) -> Option<R> {
    match bridge::try_with_context(f) {
        Ok(value) => Some(value),
        Err(fail) => {
            bridge::reject(env, fail);
            None
        }
    }
}

extern "system" fn refusal_count(mut env: JNIEnv<'_>, _: JClass<'_>) -> i32 {
    bridge::worker_boundary(&mut env, 0, |env| {
        let exec_ctx = bridge::current_exec_context();
        with_context(env, |s| s.context_refusal_count(exec_ctx) as i32).unwrap_or(0)
    })
}

/// File channel steps compare their own context's counts. An unrelated worker
/// must not invalidate a successful step. No session returns -1 (fail closed).
extern "system" fn counted_calls(mut env: JNIEnv<'_>, _: JClass<'_>) -> i64 {
    bridge::worker_boundary(&mut env, -1, |_| {
        bridge::try_with_thread_counted().map_or(-1, |n| n as i64)
    })
}

/// `Boundary.sessionSkips`: the counted calls and raised refusals of the whole session, whichever
/// thread made them, or -1 without one. While it has not moved, Decaf has skipped nothing.
extern "system" fn session_skips(mut env: JNIEnv<'_>, _: JClass<'_>) -> i64 {
    bridge::worker_boundary(&mut env, -1, |_| {
        bridge::try_with_context_model(|s| (s.unknown_count() + s.raised.len()) as i64)
            .unwrap_or(-1)
    })
}

/// `Boundary.fileCalls`: [`FILE_CALLS`].
extern "system" fn file_calls(_: JNIEnv<'_>, _: JClass<'_>) -> i64 {
    FILE_CALLS.load(Ordering::SeqCst) as i64
}

/// `Boundary.threadSkips`: the part of [`session_skips`] that mod threads made.
extern "system" fn thread_skips(mut env: JNIEnv<'_>, _: JClass<'_>) -> i64 {
    bridge::worker_boundary(&mut env, -1, |_| {
        bridge::try_with_context_model(|s| s.thread_skips() as i64).unwrap_or(-1)
    })
}

/// `Boundary.lostToThread`: note that `what` was forgotten only because of [`thread_skips`].
extern "system" fn lost_to_thread(mut env: JNIEnv<'_>, _: JClass<'_>, what: JString<'_>) {
    bridge::worker_boundary(&mut env, (), |env| {
        if let Ok(what) = env.get_string(&what) {
            let what = String::from(what);
            let _ = bridge::try_with_context_model(|s| {
                let event = s.thread_event.clone();
                bridge::launch_notes::lost_to_a_thread(&what, &event);
            });
        }
    })
}

/// `Boundary.randomSource` (`launch_notes.rs`). It never throws: the mod's own call goes on.
extern "system" fn random_source(mut env: JNIEnv<'_>, _: JClass<'_>, source: JString<'_>) {
    bridge::worker_boundary(&mut env, (), |env| {
        if let Ok(source) = env.get_string(&source) {
            bridge::launch_notes::random_source(&String::from(source));
        }
    })
}

extern "system" fn refusal_at(mut env: JNIEnv<'_>, _: JClass<'_>, index: i32) -> jni::sys::jstring {
    bridge::worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        if index < 0 {
            return std::ptr::null_mut();
        }
        let exec_ctx = bridge::current_exec_context();
        let text = with_context(env, |s| s.context_refusal_at(exec_ctx, index as usize)).flatten();
        text.map_or(std::ptr::null_mut(), |text| {
            env.new_string(text)
                .map_or(std::ptr::null_mut(), JString::into_raw)
        })
    })
}

fn member(
    env: &mut JNIEnv<'_>,
    owner: JString<'_>,
    name: JString<'_>,
    desc: JString<'_>,
) -> jni::errors::Result<MethodRef> {
    Ok(MethodRef {
        owner: env.get_string(&owner)?.into(),
        name: env.get_string(&name)?.into(),
        descriptor: env.get_string(&desc)?.into(),
    })
}

extern "system" fn write_console<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, text: JString<'l>) {
    bridge::worker_boundary(&mut env, (), |env| {
        if let Ok(text) = env.get_string(&text) {
            let text = String::from(text);
            // Admits dispatch and bound supervised workers of the active session; unbound
            // foreign threads still refuse, counted.
            let _ = with_context(env, |s| s.host().write_console(&text));
        }
    })
}

extern "system" fn count<'l>(
    env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
    tier: i32,
    paths: JObjectArray<'l>,
) -> i32 {
    counted(
        env,
        owner,
        name,
        desc,
        FileEffect::Classify(OperandTier::from_wire(tier)),
        |s, env, call| {
            if s.model_context().session_mutation(call) {
                // No path or even one undecodable operand leaves every session
                // file uncertain. Do this under the same borrow as the count.
                let names = (|| -> Option<Vec<String>> {
                    if paths.is_null() {
                        return None;
                    }
                    (0..env.get_array_length(&paths).ok()?)
                        .map(|i| {
                            let arg = JString::from(env.get_object_array_element(&paths, i).ok()?);
                            Some(String::from(env.get_string(&arg).ok()?))
                        })
                        .collect()
                })()
                .unwrap_or_default();
                s.model_context().counted_file_paths(call, &names);
            }
            Ok(())
        },
    )
}

/// `Boundary.countBuilderWrite`: [`count`] for a widened write of an entity builder's
/// `dimensions` or `lootTable`. The host forgets the replaced value under the same borrow,
/// before the count can refuse, so no caught refusal leaves it behind.
extern "system" fn count_builder_write<'l>(
    env: JNIEnv<'l>,
    _: JClass<'l>,
    builder: JObject<'l>,
    present: i32,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
) -> i32 {
    counted(
        env,
        owner,
        name,
        desc,
        FileEffect::Classify(OperandTier::Other),
        |state, env, field| {
            state.forget_written_builder_field(
                env,
                &builder,
                field,
                match present {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                },
            )
        },
    )
}

/// `Boundary.countFileInert`: [`count`] for a call the sandbox argued file-inert itself, so it
/// leaves the file model's epoch alone. Only H10 in-game round 4's reads of the game command
/// dispatcher's tree (`GameCommands.fileInert`): `getRoot`, and a Brigadier lookup by a
/// `String` or Brigadier's own `StringReader` (never a mod's subclass, r5 re-review m2) in the
/// game's in-memory tree, which reaches no mod code and no file in the game either. Not on the shared `io_epoch` allow-list: the interpreter models Brigadier
/// itself and never counts these.
extern "system" fn count_file_inert<'l>(
    env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
) -> i32 {
    counted(env, owner, name, desc, FileEffect::Inert, |_, _, _| Ok(()))
}

/// `Boundary.initializedByName` (`bridge/bootstrap_hold.rs`). A name that cannot be read is one of
/// the game's. It borrows no state, so any thread may call it.
extern "system" fn initialized_by_name<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    internal: JString<'l>,
) {
    bridge::worker_boundary(&mut env, (), |env| {
        let name = env.get_string(&internal).map(String::from);
        bridge::bootstrap_hold::initialized_by_name(name.as_deref().unwrap_or("net/minecraft/?"));
    });
}

/// `Boundary.initializedByNameLoader` (`bridge/bootstrap_hold.rs`). Decides JDK vs non-JDK by
/// defining loader (`non_platform != 0`), never by name prefix (B2).
extern "system" fn initialized_by_name_loader<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    internal: JString<'l>,
    non_platform: jni::sys::jboolean,
) {
    bridge::worker_boundary(&mut env, (), |env| {
        let name = env.get_string(&internal).map(String::from);
        bridge::bootstrap_hold::initialized_by_name_loader(
            name.as_deref().unwrap_or("net/minecraft/?"),
            non_platform != 0,
        );
    });
}

/// `Boundary.realLaunchSign` (`bridge/bootstrap_hold.rs`). It borrows no state either.
extern "system" fn real_launch_sign<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    kind: i32,
    what: JString<'l>,
) {
    bridge::worker_boundary(&mut env, (), |env| {
        let what = env.get_string(&what).map(String::from);
        bridge::bootstrap_hold::real_launch_sign(kind, what.unwrap_or_else(|_| "unread".into()));
    });
}

/// `Boundary.registerModLoader` (`game_init_trace.rs`). Registers `Driver.loader` for JVMTI class watch.
extern "system" fn register_mod_loader<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    loader: JObject<'l>,
) {
    bridge::worker_boundary(&mut env, (), |env| {
        if !loader.is_null() {
            crate::hotspot::game_init_trace::register_mod_loader(env, &loader);
        }
    });
}

/// `Boundary.registerModThread` (`game_init_trace.rs`). Registers a supervised mod thread with the
/// entrypoint in which it (or its earliest mod-started ancestor) was started (B1).
extern "system" fn register_mod_thread<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    thread: JObject<'l>,
) {
    bridge::worker_boundary(&mut env, (), |env| {
        if !thread.is_null() {
            crate::hotspot::game_init_trace::register_mod_thread(env, &thread);
        }
    });
}

/// `Boundary.pluginWindowEnter` (`game_init_trace.rs`). Disables open-internal tracking during mod
/// plugin code (B3).
extern "system" fn plugin_window_enter<'l>(mut env: JNIEnv<'l>, _: JClass<'l>) {
    bridge::worker_boundary(&mut env, (), |_| {
        crate::hotspot::game_init_trace::plugin_window_enter();
    });
}

/// `Boundary.pluginWindowExit` (`game_init_trace.rs`).
extern "system" fn plugin_window_exit<'l>(mut env: JNIEnv<'l>, _: JClass<'l>) {
    bridge::worker_boundary(&mut env, (), |_| {
        crate::hotspot::game_init_trace::plugin_window_exit();
    });
}

/// `Boundary.isMissingServerClasspathClass` (`bridge/bootstrap_hold.rs`, B5).
extern "system" fn is_missing_server_classpath_class<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    internal: JString<'l>,
) -> jni::sys::jboolean {
    bridge::worker_boundary(&mut env, 1, |env| {
        let Ok(name) = env.get_string(&internal).map(String::from) else {
            return 1;
        };
        u8::from(bridge::bootstrap_hold::is_missing_server_classpath_class(
            &name,
        ))
    })
}

/// `Boundary.isDeclaredServerClasspathClass` (`bridge/bootstrap_hold.rs`, B5).
extern "system" fn is_declared_server_classpath_class<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    internal: JString<'l>,
) -> jni::sys::jboolean {
    bridge::worker_boundary(&mut env, 1, |env| {
        let Ok(name) = env.get_string(&internal).map(String::from) else {
            return 1;
        };
        u8::from(bridge::bootstrap_hold::is_declared_server_classpath_class(
            &name,
        ))
    })
}

/// `Boundary.countValue`: [`count_file_inert`] for a call that then hands the mod a value of its
/// own making (`StdHost::note_counted_value`). Answers `Boundary.sessionSkips` as it was right
/// before this count, read under the same borrow, so that nothing another thread did can fall in
/// between; -1 when there was no session.
extern "system" fn count_value<'l>(
    env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
) -> i64 {
    let before = std::cell::Cell::new(-1);
    let shape = counted(env, owner, name, desc, FileEffect::Inert, |s, _, _| {
        before.set((s.unknown_count() + s.raised.len()) as i64);
        s.host().note_counted_value();
        Ok(())
    });
    if shape == -2 { -2 } else { before.get() }
}

/// `Boundary.countCompared`: [`count`] for a call without operands whose made-up number the
/// caller's bytecode only compares (`decaf.rt.ComparedNumbers`).
extern "system" fn count_compared<'l>(
    env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
) -> i32 {
    let effect = FileEffect::Classify(OperandTier::Pure);
    counted(env, owner, name, desc, effect, |s, _, _| {
        s.host().note_compared_number();
        Ok(())
    })
}

/// Explicit file effects share the same count, attribution and placeholder path.
enum FileEffect {
    Classify(OperandTier),
    Inert,
}

fn counted<'l>(
    mut env: JNIEnv<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
    effect: FileEffect,
    before: impl FnOnce(&mut bridge::State, &mut JNIEnv<'l>, &MethodRef) -> Result<(), bridge::Fail>,
) -> i32 {
    let t0 = crate::hotspot::scale::bridge_prof::enabled().then(std::time::Instant::now);
    let out = bridge::worker_boundary(&mut env, 0, |env| {
        let Ok(call) = member(env, owner, name, desc) else {
            return 0;
        };
        let answer = match bridge::try_with_context_model(|s| {
            // A failed receiver lookup must not bypass the normal count or its effects.
            let compared = s.host().compared_numbers();
            let preparation = before(s, env, &call);
            let answer = s.host().unknown_operand_call(&call);
            if let FileEffect::Classify(tier) = effect
                && s.host().compared_numbers() == compared
            {
                s.host().note_thread_inert(&call, tier);
            }
            s.note_counted_poi_write(&call);
            bridge::attribute_member(s, &call);
            match effect {
                FileEffect::Classify(tier) => s.model_context().note_counted_call(&call, tier),
                FileEffect::Inert => {}
            }
            // Realpack-r20: a counted property writer disables the audited Fabric API entries.
            s.fabric_api_audit.note_counted(&call.owner, &call.name);
            preparation.map(|()| answer)
        })
        .and_then(|counted| counted)
        {
            Ok(answer) => answer,
            // Boundary.LATE_COUNT. No placeholder is available after seal.
            Err(bridge::Fail::Inactive) if bridge::record_late_member(&call) => return -2,
            Err(fail) => {
                bridge::reject(env, fail);
                return 0;
            }
        };
        match answer {
            // #705: the session's host answers a counted reference call with its
            // placeholder, so the shape is `PLACEHOLDER`. `Boundary.counted` hands
            // the mod a Java placeholder of the declared type (H2,
            // `decaf.rt.Placeholders`), or refuses when that type has none, rather
            // than answer `null`, which JDK 25 would not. A caller that only counts
            // (a Java-side model that answers for itself) ignores the shape.
            Ok(Value::Host(handle)) if handle.kind() == HostKind::UnknownValue => -1,
            Ok(Value::Host(handle)) if handle.kind() == HostKind::UnknownArray => 4,
            Ok(Value::Host(handle)) if handle.kind() == HostKind::Collection => {
                match handle.class() {
                    Some("java/util/ArrayList") => 1,
                    Some("java/util/LinkedHashSet") => 2,
                    Some("java/util/LinkedHashMap") => 3,
                    _ => 0,
                }
            }
            Ok(_) => 0,
            Err(e) => {
                raise(env, &call, e);
                0
            }
        }
    });
    if let Some(t0) = t0 {
        crate::hotspot::scale::bridge_prof::record_sandbox_count(t0.elapsed().as_nanos() as u64);
    }
    out
}

/// Realpack-r20 (`fabric_api_audit.rs`, docs/hotspot/fabric-api-audit.md): count one audited
/// Fabric API entrypoint. When every condition holds the call is counted without setting the
/// file epoch, and the answer is null; otherwise it is counted exactly as [`count`] counts it,
/// and the answer is the condition that failed. `property_set`: Java cannot prove the dump
/// property stayed absent. `mixins`: `Weaving.auditRows`, or null when unknown.
extern "system" fn count_audited<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
    slot: jni::sys::jint,
    property_set: jni::sys::jboolean,
    mixins: JObjectArray<'l>,
) -> jni::sys::jstring {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        let Ok(call) = member(env, owner, name, desc) else {
            return std::ptr::null_mut();
        };
        // Conversion failure means unknown mixins. Keep the host count and
        // ordinary epoch path even if a row cannot be obtained.
        let rows = (|| -> Option<Vec<String>> {
            if mixins.is_null() {
                return None;
            }
            let mut rows = Vec::new();
            for i in 0..env.get_array_length(&mixins).ok()? {
                let row = JString::from(env.get_object_array_element(&mixins, i).ok()?);
                let text: String = env.get_string(&row).ok()?.into();
                env.delete_local_ref(row).ok()?;
                rows.push(text);
            }
            Some(rows)
        })();
        let Some((answer, verdict)) = with_model(env, |s| {
            let digest = s.facts_digest().map(str::to_owned);
            let verdict = crate::hotspot::fabric_api_audit::decide(
                &mut s.fabric_api_audit,
                digest.as_deref(),
                (&call.owner, &call.name, &call.descriptor),
                slot,
                property_set != 0,
                rows.as_deref(),
            );
            let answer = s.host().unknown_operand_call(&call);
            if verdict.is_err() {
                // Exactly `count`'s path: no Java operands (an entrypoint takes none).
                s.model_context()
                    .note_counted_call(&call, OperandTier::Other);
            }
            (answer, verdict)
        }) else {
            return std::ptr::null_mut();
        };
        if let Err(e) = answer {
            raise(env, &call, e);
        }
        match verdict {
            Ok(()) => std::ptr::null_mut(),
            Err(reason) => env
                .new_string(reason)
                .map(|s| s.into_raw())
                .unwrap_or(std::ptr::null_mut()),
        }
    })
}

extern "system" fn model<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
    args: JObjectArray<'l>,
) -> jobject {
    let t0 = crate::hotspot::scale::bridge_prof::enabled().then(std::time::Instant::now);
    let out = bridge::worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        let result = (|| -> jni::errors::Result<JObject<'l>> {
            let call = member(env, owner, name, desc)?;
            let mut values = Vec::new();
            for i in 0..env.get_array_length(&args)? {
                let arg = JString::from(env.get_object_array_element(&args, i)?);
                let value = if arg.is_null() {
                    None
                } else {
                    Some(env.get_string(&arg)?.into())
                };
                env.delete_local_ref(arg)?;
                values.push(Value::Ref(value));
            }
            // H6 ("File streams" in docs/hotspot/sandbox.md): a whole-file model runs in a
            // runtime of its own, so it sees and leaves the files the session's streams use.
            let files = matches!(
                call.owner.as_str(),
                "java/nio/file/Files" | "java/io/File" | "java/nio/file/Path"
            );
            if files {
                FILE_CALLS.fetch_add(1, Ordering::SeqCst);
            }
            let filtered = matches!(values.get(1), Some(Value::Ref(Some(_))));
            let sample = (files && !pure_path_call(&call))
                .then(|| game_init_trace::file_operation(env, &call, off_dispatch()))
                .flatten();
            let Some(answer) = with_worker_model(env, |s| {
                // Order a stat even when the file is now present: a worker may just have
                // created it. Only decide absence after file_prepare can mark the conflict.
                let stat = attributes_read(&call);
                let access = if stat {
                    let Some(path) = path_operands(&call, &values)
                        .next()
                        .and_then(|p| s.model_context().attribute_path(p))
                    else {
                        return Ok(Answer::Value(Value::Ref(None)));
                    };
                    Some((vec![path], false))
                } else if files && !pure_path_call(&call) {
                    let ctx = s.model_context();
                    let paths: Vec<String> = path_operands(&call, &values)
                        .filter_map(|p| ctx.stream_file(Some(&Value::Ref(Some(p.into())))))
                        .collect();
                    Some((paths, !ctx.read_only_file_call(&call)))
                } else {
                    None
                };
                // Worker ordering (`worker_files.rs`), before the answer. A conflict recorded
                // here is not one of this call's own counts.
                let plan = access.as_ref().map(|(paths, write)| {
                    let paths = match resource_copy_target(&call, &values) {
                        Some(target) => {
                            let target = Value::Ref(Some(target.to_owned()));
                            s.model_context()
                                .stream_file(Some(&target))
                                .into_iter()
                                .collect()
                        }
                        None => paths.clone(),
                    };
                    s.file_prepare(bridge::FileUse {
                        effect: file_effect(&call, *write),
                        paths,
                        stream: None,
                    })
                });
                let counted_before = s.host().unknown_host_call_count();
                // Rule 4: text readers share a declared file on the dispatch thread only.
                if off_dispatch()
                    && let Some((paths, _)) = &access
                {
                    for path in paths {
                        s.model_context().withdraw_text_readers(path);
                    }
                }
                let answer = model_answer(s, &call, files, values);
                let counted = s.host().unknown_host_call_count() > counted_before;
                let named = access.as_ref().and_then(|(paths, _)| paths.first());
                game_init_trace::file_result(sample, named.map(String::as_str), counted);
                // Review round 5: a counted model call sets the epoch unless it is file-inert.
                // `Models` hands this native only a `File`'s or `Path`'s text, a URI, a text
                // or bytes payload and option bits (it refuses any other operand), so the
                // Java operands were JDK data at most.
                if counted {
                    // Fileio round 11: a listing's filter is the mod's object, which the
                    // interpreter classifies `Other` (its counted listing sets the epoch); the
                    // bridge sends only that there is one, so it gives the tier here.
                    bridge::attribute_member(s, &call);
                    let tier = if listing_call(&call) && filtered {
                        OperandTier::Other
                    } else {
                        OperandTier::JdkData
                    };
                    if let Some((paths, true)) = &access {
                        s.model_context().counted_file_paths(&call, paths);
                    }
                    if let Some((paths, false)) = &access {
                        crate::runtime::epoch_ladder::note_file_read(
                            &call,
                            paths.first().map(String::as_str),
                        );
                    }
                    let _paths = crate::runtime::epoch_ladder::paths(|| {
                        access.iter().flat_map(|(paths, _)| paths.clone()).collect()
                    });
                    s.host().note_thread_inert(&call, tier);
                    s.model_context().note_counted_call(&call, tier);
                } else if call.owner == "java/util/UUID" && call.name == "randomUUID" {
                    bridge::launch_notes::random_source(
                        "java/util/UUID#randomUUID()Ljava/util/UUID;",
                    );
                }
                if let Some(plan) = plan {
                    // Null hands the stat back to Models for its one count. It conveyed no
                    // file information. A thrown NoSuchFileException did convey absence.
                    let declined = stat && matches!(&answer, Ok(Answer::Value(Value::Ref(None))));
                    s.file_commit(plan, counted || declined, answer.is_ok(), None);
                }
                answer
            }) else {
                return Ok(JObject::null());
            };
            match answer {
                Ok(answer) => to_java(env, &call, answer),
                Err(e) => {
                    raise(env, &call, e);
                    Ok(JObject::null())
                }
            }
        })();
        match result {
            Ok(o) => o.into_raw(),
            Err(e) => {
                if !env.exception_check().unwrap_or(true) {
                    let message = e.to_string();
                    let _ = env.throw_new("decaf/rt/Refused", message);
                }
                std::ptr::null_mut()
            }
        }
    });
    if let Some(t0) = t0 {
        crate::hotspot::scale::bridge_prof::record_sandbox_model(t0.elapsed().as_nanos() as u64);
    }
    out
}

/// `Boundary.model`'s answer for `call`, from the session: a `Files`, `File` or `Path` call
/// (`files`) through [`HostSession::with_host_io`], after the stream rules.
fn model_answer(
    s: &mut bridge::State,
    call: &MethodRef,
    files: bool,
    values: Vec<Value>,
) -> Result<Answer, NativeError> {
    if call.owner == "java/nio/file/Files"
        && call.name == "copy"
        && call.descriptor
            == "(Ljava/io/InputStream;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)J"
    {
        let [Value::Ref(Some(target)), Value::Ref(Some(payload))] = values.as_slice() else {
            return Err(NativeError::Metadata(
                "invalid resource copy operands".into(),
            ));
        };
        let copied = s
            .model_context()
            .copy_resource_if_missing(target, payload)?;
        return Ok(Answer::Value(copied.unwrap_or(Value::Ref(None))));
    }
    // Ordering this read after a worker's write may have made the path unknown.
    // Null is the declined answer.
    if attributes_read(call) {
        return if attributes_absent(s, &values) {
            Err(NativeError::UncaughtException {
                class: "java/nio/file/NoSuchFileException".into(),
                message: path_operands(call, &values).next().map(str::to_owned),
                frame: None,
            })
        } else {
            Ok(Answer::Value(Value::Ref(None)))
        };
    }
    // Files.move is normally counted by Models. Its one supported shape runs directly
    // in the session so it sees both open streams and the real watch state. Null here
    // means no operation was attempted. Models then takes its ordinary count path.
    if call.owner == "java/nio/file/Files" && call.name == "move" {
        return atomic_sibling_move(s, call, &values);
    }
    if files && !pure_path_call(call) {
        // Review round 2: a whole-file change under a stream the session holds open is
        // counted, and the file is unknown from now on (the model's stream would go on from
        // its own copy). Review round 3: a whole-file read or stat under one is counted too
        // (round 4, rule 4: any operation on a path a stream holds open). Every path operand
        // is checked, so `move` and `copy` mark both ends.
        let change = whole_file_change(call);
        // Fileio round 11b: a whole-file write over a file only readers hold goes ahead
        // (rule 4, `HostContext::whole_file_write_over_readers`); its readers retire below.
        let write = call.owner == "java/nio/file/Files"
            && matches!(call.name.as_str(), "write" | "writeString");
        // `Files.exists` beside the text readers of a declared session config file answers
        // (rule 4, `HostContext::only_text_readers_open_on_path`).
        let exists = call.owner == "java/nio/file/Files" && call.name == "exists";
        let mut under = false;
        let mut retire = Vec::new();
        for text in path_operands(call, &values) {
            let mut ctx = s.model_context();
            under |= if write && ctx.whole_file_write_over_readers(text) {
                retire.push(text.to_owned());
                false
            } else if change {
                ctx.whole_file_change_under_stream(text)
            } else {
                ctx.stream_open_on_path(text)
                    && !(exists && ctx.only_text_readers_open_on_path(text))
            };
        }
        if under {
            let text = path_operands(call, &values).next().map(str::to_owned);
            return s
                .host()
                .unknown_operand_call(call)
                .map(|value| Answer::Value(counted_path(call, text.as_deref(), value)));
        }
        if !retire.is_empty() {
            let result = s
                .with_host_io(|host| answer(host, call, values))
                .and_then(|answer| answer);
            // Stored or counted, the write went through; the JDK's own exception (`READ`,
            // a directory) left the file and its readers as they were.
            if result.is_ok() {
                let mut ctx = s.model_context();
                for path in &retire {
                    ctx.retire_readers_after_whole_write(path);
                }
            }
            return result;
        }
    }
    if files {
        s.with_host_io(|host| answer(host, call, values))
            .and_then(|answer| answer)
    } else {
        answer(s.host(), call, values)
    }
}

/// `Files.readAttributes(Path, Class, LinkOption...)`. `Models` sends it only for exactly
/// `BasicFileAttributes.class` with no options or only `NOFOLLOW_LINKS`. The virtual
/// file model has no symlinks, so both checks use the same path text as their sole operand.
fn attributes_read(call: &MethodRef) -> bool {
    call.owner == "java/nio/file/Files"
        && call.name == "readAttributes"
        && call.descriptor
            == "(Ljava/nio/file/Path;Ljava/lang/Class;[Ljava/nio/file/LinkOption;)Ljava/nio/file/attribute/BasicFileAttributes;"
}

/// Whether an [`attributes_read`] names a file the session knows is missing.
fn attributes_absent(s: &mut bridge::State, values: &[Value]) -> bool {
    matches!(values, [Value::Ref(Some(path))] if s.model_context().file_known_absent(path))
}

fn atomic_sibling_move(
    s: &mut bridge::State,
    call: &MethodRef,
    values: &[Value],
) -> Result<Answer, NativeError> {
    use crate::runtime::hotspot_api::Access;
    let [
        Value::Ref(Some(source)),
        Value::Ref(Some(target)),
        Value::Ref(Some(options)),
    ] = values
    else {
        return Err(NativeError::Metadata("invalid atomic move operands".into()));
    };
    if call.descriptor
        != "(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;"
    {
        return Err(NativeError::Metadata(
            "invalid atomic move descriptor".into(),
        ));
    }
    let names: &[&str] = match options.as_str() {
        "A" => &["ATOMIC_MOVE"],
        "AR" => &["ATOMIC_MOVE", "REPLACE_EXISTING"],
        "RA" => &["REPLACE_EXISTING", "ATOMIC_MOVE"],
        _ => return Err(NativeError::Metadata("invalid atomic move options".into())),
    };
    let mut ctx = s.model_context();
    if !ctx.can_move_atomic_sibling(source, target) {
        return Ok(Answer::Value(Value::Ref(None)));
    }
    let array = ctx.array(
        "[Ljava/nio/file/CopyOption;",
        names
            .iter()
            .map(|name| {
                Value::Ref(Some(format!(
                    "enum/java/nio/file/StandardCopyOption/{name}"
                )))
            })
            .collect(),
    )?;
    let paths = [
        Value::Host(HostRef::new(HostKind::Path, source)),
        Value::Host(HostRef::new(HostKind::Path, target)),
        array,
    ];
    let answer = ctx.call_member(Access::Static, call.clone(), None, &paths)?;
    if answer != paths[1]
        && !matches!(&answer, Value::Host(h) if h.kind() == HostKind::UnknownValue)
    {
        return Err(NativeError::Metadata(
            "unexpected atomic move result".into(),
        ));
    }
    Ok(Answer::Value(answer))
}

// ---- H6: JDK file streams (docs/hotspot/sandbox.md, "File streams") ----------------------

/// How `Boundary.io` reaches a member: `FileStreams`' `VIRTUAL`, `STATIC`, `CONSTRUCTOR`,
/// `VERDICT` and `POISON`.
const IO_STATIC: i32 = 1;
const IO_CONSTRUCTOR: i32 = 2;
/// Review round 3: decide the member (`HostContext::stream_verdict`) without running it. An
/// answered call answers `true` and Java runs the JDK's own steps for it (a bulk read through
/// `read()`); a counted one is counted here, as any other.
const IO_VERDICT: i32 = 3;
/// Review round 3: the stream was reached by reflection (a counted `Method.invoke` on a
/// stand-in): every later call on it is counted, and its file's contents are unknown.
const IO_POISON: i32 = 4;
/// Realpack-r18 (`FileStreams.store`, docs/hotspot/sandbox.md, "Properties.store"): the JDK's
/// `Properties.store` ran into this stream, its writes answered or counted by the stream's own
/// members. It is counted (the date line is the host clock), and the clock reached only the
/// stream's file, so that file becomes unknown and the epoch is not set. The member is the
/// real `store`; its operands stay in Java (none cross).
const IO_SCOPED: i32 = 5;

/// One operand of a stream call, read from Java by the member's declared parameter type.
enum Operand<'l> {
    Value(Value),
    /// A `byte[]`/`char[]` the call may write into: imported as a model array, copied back.
    Bytes(JByteArray<'l>, Vec<i8>),
    Chars(jni::objects::JCharArray<'l>, Vec<u16>),
    /// A reference array of plain values (`OpenOption[]`, as `StandardOpenOption` markers).
    Array(String, Vec<Value>),
}

/// The Java answer of a stream call.
enum IoAnswer {
    Null,
    Text(String),
    Int(i32),
    Bool(bool),
    Long(i64),
    Bytes(Vec<u8>),
    /// The interpreter counted the call and answered a placeholder (#705): `FileStreams`
    /// hands the mod a placeholder of the declared type, or refuses at return.
    Counted,
}

/// `Boundary.io`: run one JDK file-stream member through the model session's interpreter,
/// as the interpreter runs it for a mod. `receiver` is the stream's model marker (`null` for
/// a static member or a constructor); `forget` names the markers of streams Java collected.
#[allow(clippy::too_many_arguments)]
extern "system" fn io<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    access: i32,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
    receiver: JString<'l>,
    args: JObjectArray<'l>,
    forget: JObjectArray<'l>,
) -> jobject {
    FILE_CALLS.fetch_add(1, Ordering::SeqCst);
    let t0 = crate::hotspot::scale::bridge_prof::enabled().then(std::time::Instant::now);
    let out = bridge::worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        let result = (|| -> jni::errors::Result<JObject<'l>> {
            let call = member(env, owner, name, desc)?;
            let receiver: Option<String> = if receiver.is_null() {
                None
            } else {
                Some(env.get_string(&receiver)?.into())
            };
            let mut forgotten = Vec::new();
            if !forget.is_null() {
                for i in 0..env.get_array_length(&forget)? {
                    let marker = JString::from(env.get_object_array_element(&forget, i)?);
                    forgotten.push(String::from(env.get_string(&marker)?));
                    env.delete_local_ref(marker)?;
                }
            }
            let operands = match if access == IO_SCOPED {
                Ok(Vec::new())
            } else {
                operands(env, &call, &args)?
            } {
                Ok(operands) => operands,
                Err(why) => {
                    raise(env, &call, NativeError::Metadata(why));
                    return Ok(JObject::null());
                }
            };
            let sample = game_init_trace::file_operation(env, &call, off_dispatch());
            // A poisoned session refuses (lazyjars): the streams answer from its model.
            let Some(outcome) = with_worker_model(env, |s| {
                // `<session>|<marker>`: a marker from another session names nothing here.
                let session = s.stream_session;
                let ours = |text: &str| {
                    text.split_once('|')
                        .filter(|(number, _)| number.parse() == Ok(session))
                        .map(|(_, marker)| marker.to_owned())
                };
                let forgotten: Vec<String> = forgotten.iter().filter_map(|m| ours(m)).collect();
                let receiver = match receiver.as_deref() {
                    None => None,
                    Some(text) => match ours(text) {
                        Some(marker) => Some(stream_object(marker)),
                        // A stand-in from an earlier session: its stream is gone. Counted
                        // (a poisoning reached it through a call already counted).
                        None if access == IO_POISON => {
                            return Ok((IoAnswer::Null, vec![None; operands.len()]));
                        }
                        None => {
                            let (_, ret) = split_method(&call.descriptor);
                            // Review round 5: a stream this session cannot see is no JDK
                            // data, so the counted call sets the epoch.
                            s.model_context()
                                .note_counted_call(&call, OperandTier::Other);
                            return s.host().unknown_operand_call(&call).map(|_| {
                                let answer = if ret == "V" {
                                    IoAnswer::Null
                                } else {
                                    IoAnswer::Counted
                                };
                                (answer, vec![None; operands.len()])
                            });
                        }
                    },
                };
                let path = match &receiver {
                    Some(Value::Host(h)) => s.model_context().stream_file_of(h.key()),
                    None if matches!(access, IO_CONSTRUCTOR | IO_STATIC) => {
                        match operands.first() {
                            Some(Operand::Value(value)) => {
                                s.model_context().stream_file(Some(value))
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                };
                // Worker ordering (`worker_files.rs`), before the call and its own counts.
                let plan = path.clone().map(|path| {
                    let stream = receiver.as_ref().and_then(stream_marker);
                    let effect = stream_effect(s, access, &call, &operands, stream.as_deref());
                    s.file_prepare(bridge::FileUse {
                        effect,
                        paths: vec![path],
                        stream,
                    })
                });
                let before = s.host().unknown_host_call_count();
                // Rule 4: a worker's call ends the sharing of a declared file by text readers,
                // before the call (it joins none) and after (none joins what it opened).
                let worker_file = path.clone().filter(|_| off_dispatch());
                if let Some(path) = &worker_file {
                    s.model_context().withdraw_text_readers(path);
                }
                s.forget_file_streams(&forgotten);
                let result = stream_call(s, access, &call, receiver, &forgotten, &operands);
                if let Some(path) = &worker_file {
                    s.model_context().withdraw_text_readers(path);
                }
                let counted = s.host().unknown_host_call_count() > before;
                game_init_trace::file_result(sample, path.as_deref(), counted);
                if counted {
                    bridge::attribute_member(s, &call);
                }
                if let Some(plan) = plan {
                    let answered = !matches!(&result, Err(_) | Ok((IoAnswer::Counted, _)));
                    let opened = match &result {
                        Ok((IoAnswer::Text(marker), _))
                            if matches!(access, IO_STATIC | IO_CONSTRUCTOR) =>
                        {
                            Some(marker.clone())
                        }
                        _ => None,
                    };
                    s.file_commit(plan, counted, answered, opened);
                }
                result.map(|(answer, copies)| {
                    let answer = match answer {
                        // A stream marker goes back to Java with this session's number.
                        IoAnswer::Text(marker)
                            if access == IO_CONSTRUCTOR
                                || (access == IO_STATIC
                                    && call.descriptor.ends_with("Stream;")) =>
                        {
                            IoAnswer::Text(format!("{session}|{marker}"))
                        }
                        other => other,
                    };
                    (answer, copies)
                })
            }) else {
                return Ok(JObject::null());
            };
            match outcome {
                Ok((answer, copies)) => {
                    for (operand, values) in operands.iter().zip(copies) {
                        match (operand, values) {
                            (Operand::Bytes(array, _), Some(values)) => {
                                let bytes: Vec<i8> =
                                    values.iter().map(|v| int_of(v) as i8).collect();
                                env.set_byte_array_region(array, 0, &bytes)?;
                            }
                            (Operand::Chars(array, _), Some(values)) => {
                                let chars: Vec<u16> =
                                    values.iter().map(|v| int_of(v) as u16).collect();
                                env.set_char_array_region(array, 0, &chars)?;
                            }
                            _ => {}
                        }
                    }
                    io_answer(env, answer)
                }
                Err(e) => {
                    raise(env, &call, e);
                    Ok(JObject::null())
                }
            }
        })();
        match result {
            Ok(o) => o.into_raw(),
            Err(e) => {
                if !env.exception_check().unwrap_or(true) {
                    let _ = env.throw_new("decaf/rt/Refused", e.to_string());
                }
                std::ptr::null_mut()
            }
        }
    });
    if let Some(t0) = t0 {
        crate::hotspot::scale::bridge_prof::record_sandbox_io(t0.elapsed().as_nanos() as u64);
    }
    out
}

fn int_of(value: &Value) -> i32 {
    match value {
        Value::Int(i) => *i,
        _ => 0,
    }
}

/// Read the Java operands by the member's declared parameter types. `FileStreams` passes a
/// `File` as its path text, a `Path` as its text, a `Charset` as its interpreter marker
/// (`charset/<name>`), an `OpenOption[]` as the options' markers, and every `int`-like
/// primitive as an `Integer`. `Err` names an operand this crossing cannot carry.
fn operands<'l>(
    env: &mut JNIEnv<'l>,
    call: &MethodRef,
    args: &JObjectArray<'l>,
) -> jni::errors::Result<Result<Vec<Operand<'l>>, String>> {
    let (params, _) = split_method(&call.descriptor);
    let count = if args.is_null() {
        0
    } else {
        env.get_array_length(args)?
    };
    if count as usize != params.len() {
        return Ok(Err(format!("{} operands for {}", count, call.descriptor)));
    }
    let mut out = Vec::with_capacity(params.len());
    for (i, param) in params.iter().enumerate() {
        let arg = env.get_object_array_element(args, i as i32)?;
        let text =
            |env: &mut JNIEnv<'l>, arg: &JObject<'l>| -> jni::errors::Result<Option<String>> {
                if arg.is_null() {
                    return Ok(None);
                }
                let local = JString::from(env.new_local_ref(arg)?);
                let text = env.get_string(&local)?.into();
                env.delete_local_ref(local)?;
                Ok(Some(text))
            };
        let operand = match param.as_str() {
            "Ljava/lang/String;"
            | "Ljava/lang/CharSequence;"
            | "Ljava/io/File;"
            | "Ljava/nio/charset/Charset;" => Operand::Value(Value::Ref(text(env, &arg)?)),
            "Ljava/nio/file/Path;" => Operand::Value(match text(env, &arg)? {
                Some(path) => Value::Host(HostRef::new(HostKind::Path, path)),
                None => Value::Ref(None),
            }),
            "I" | "Z" | "C" | "S" | "B" => Operand::Value(Value::Int(
                env.call_method(&arg, "intValue", "()I", &[])?.i()?,
            )),
            "J" => Operand::Value(Value::Long(
                env.call_method(&arg, "longValue", "()J", &[])?.j()?,
            )),
            "[B" if arg.is_null() => Operand::Value(Value::Ref(None)),
            "[B" => {
                let array = JByteArray::from(arg);
                let len = env.get_array_length(&array)?;
                let mut bytes = vec![0i8; len as usize];
                env.get_byte_array_region(&array, 0, &mut bytes)?;
                Operand::Bytes(array, bytes)
            }
            "[C" if arg.is_null() => Operand::Value(Value::Ref(None)),
            "[C" => {
                let array = jni::objects::JCharArray::from(arg);
                let len = env.get_array_length(&array)?;
                let mut chars = vec![0u16; len as usize];
                env.get_char_array_region(&array, 0, &mut chars)?;
                Operand::Chars(array, chars)
            }
            descriptor if descriptor.starts_with("[L") && arg.is_null() => {
                Operand::Value(Value::Ref(None))
            }
            descriptor if descriptor.starts_with("[L") => {
                let array = JObjectArray::from(env.new_local_ref(&arg)?);
                let mut values = Vec::new();
                for j in 0..env.get_array_length(&array)? {
                    let element = env.get_object_array_element(&array, j)?;
                    values.push(Value::Ref(text(env, &element)?));
                    env.delete_local_ref(element)?;
                }
                Operand::Array(descriptor.to_owned(), values)
            }
            other => return Ok(Err(format!("unsupported stream operand {other}"))),
        };
        out.push(operand);
    }
    Ok(Ok(out))
}

type Copies = Vec<Option<Vec<Value>>>;

/// The interpreter keeps a file stream as a jar object (`java/io/FileReader#3`), or as a writer
/// handle for its modelled writers (`java/io/FileWriter#7`), and keys every stream table by
/// that allocation key. Java holds the stream's marker, the key with a `writer:` prefix for a
/// writer handle (an allocation key never holds a colon), and sends it back as the receiver,
/// which becomes the same handle again here.
fn stream_object(marker: String) -> Value {
    match marker.strip_prefix(WRITER_MARKER) {
        Some(key) => Value::Host(HostRef::new(HostKind::Writer, key)),
        None => Value::Host(HostRef::new(HostKind::JarObject, marker)),
    }
}

const WRITER_MARKER: &str = "writer:";

/// The marker of a stream object the session answered, if `value` is one.
fn stream_marker(value: &Value) -> Option<String> {
    match value {
        Value::Host(h) if h.kind() == HostKind::JarObject => Some(h.key().to_owned()),
        Value::Host(h) if h.kind() == HostKind::Writer => {
            Some(format!("{WRITER_MARKER}{}", h.key()))
        }
        _ => None,
    }
}

/// Only the default open of a default-filesystem Path. FileStreams has already
/// checked the filesystem. Use the very same path and options for ordering and
/// for the missing-file answer, including on a worker.
fn default_input_path<'a>(
    access: i32,
    call: &MethodRef,
    operands: &'a [Operand<'_>],
) -> Option<&'a str> {
    if access == IO_STATIC
        && call.owner == "java/nio/file/Files"
        && call.name == "newInputStream"
        && call.descriptor
            == "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;"
        && let [
            Operand::Value(Value::Host(path)),
            Operand::Array(_, options),
        ] = operands
        && path.kind() == HostKind::Path
        && options.is_empty()
    {
        Some(path.key())
    } else {
        None
    }
}

/// The call itself, under the session lock: import the operands, run the member in the
/// session's runtime, read back what it wrote into array operands, and shape the answer.
fn stream_call(
    s: &mut bridge::State,
    access: i32,
    call: &MethodRef,
    receiver: Option<Value>,
    forgotten: &[String],
    operands: &[Operand<'_>],
) -> Result<(IoAnswer, Copies), NativeError> {
    use crate::runtime::hotspot_api::{Access, StreamVerdict};
    for marker in forgotten {
        s.counted_streams.remove(marker);
    }
    let java_marker = receiver.as_ref().and_then(stream_marker);
    // A stream one of whose calls was counted: every later call on it is counted too.
    let poisoned = java_marker
        .as_ref()
        .and_then(|marker| s.counted_streams.get(marker).cloned());
    let mut ctx = s.model_context();
    for marker in forgotten {
        ctx.forget_stream(&stream_object(marker.clone()));
    }
    // file_prepare has already checked conflicting creations. A missing parent
    // is allowed here, a regular file in its place is not. No stream to retain.
    if receiver.is_none()
        && let Some(path) = default_input_path(access, call, operands)
        && ctx.file_known_absent(path)
    {
        return Err(NativeError::UncaughtException {
            class: "java/nio/file/NoSuchFileException".into(),
            message: Some(path.to_owned()),
            frame: None,
        });
    }
    let table_key = match &receiver {
        Some(Value::Host(handle)) => Some(handle.key().to_owned()),
        _ => None,
    };
    if access == IO_SCOPED {
        // A counted stream (`poisoned`) had its writes counted already; its file is whatever
        // that left. Otherwise the open stream's own file, and only it, is unknown. With no
        // file to name, the store is counted as before: the epoch.
        let file = match poisoned {
            Some(_) => None,
            None => table_key.as_deref().and_then(|key| ctx.stream_file_of(key)),
        };
        match &file {
            Some(path) => ctx.mark_file_unknown(path),
            None => {
                if let Some(Some(path)) = &poisoned {
                    ctx.mark_file_unknown(path);
                } else {
                    ctx.taint_session_files(&[]);
                }
                ctx.note_counted_call(call, OperandTier::Other);
            }
        }
        return s
            .host()
            .unknown_operand_call(call)
            .map(|_| (IoAnswer::Null, Vec::new()));
    }
    if access == IO_POISON {
        let file = poisoned
            .clone()
            .flatten()
            .or_else(|| table_key.as_deref().and_then(|key| ctx.stream_file_of(key)));
        if let Some(path) = &file {
            ctx.mark_file_unknown(path);
        }
        // Round 4, rule 1: a counted reflective call reached a stream; what it did is
        // anyone's guess.
        ctx.mark_path_unknown("/");
        if let Some(marker) = java_marker {
            s.counted_streams.insert(marker, file);
        }
        return Ok((IoAnswer::Null, vec![None; operands.len()]));
    }
    let mut values = Vec::with_capacity(operands.len());
    let mut arrays = Vec::with_capacity(operands.len());
    for operand in operands {
        let value = match operand {
            Operand::Value(value) => value.clone(),
            Operand::Bytes(_, bytes) => {
                let array = ctx.array(
                    "[B",
                    bytes.iter().map(|b| Value::Int(i32::from(*b))).collect(),
                )?;
                arrays.push(Some(array.clone()));
                values.push(array);
                continue;
            }
            Operand::Chars(_, chars) => {
                let array = ctx.array(
                    "[C",
                    chars.iter().map(|c| Value::Int(i32::from(*c))).collect(),
                )?;
                arrays.push(Some(array.clone()));
                values.push(array);
                continue;
            }
            Operand::Array(descriptor, elements) => ctx.array(descriptor, elements.clone())?,
        };
        arrays.push(None);
        values.push(value);
    }
    let (params, ret) = split_method(&call.descriptor);
    // H6 review round 2: HotSpot answers only the allow-listed calls
    // (`HostContext::stream_verdict`); every other call is counted.
    // A poisoned stream's `close` still closes the model's stream when the model has one
    // (`stream_verdict` answers `close` on any stream it knows), so a later writer on the
    // file is no second open; a stream only a counted constructor made stays counted.
    // Review round 3: every call on a poisoned stream marks its file's contents unknown
    // again, its `close` included (a whole-file write in between may have made it known).
    let closes = call.name == "close" && call.descriptor == "()V";
    let verdict = match &poisoned {
        Some(file) if closes => {
            match ctx.stream_verdict(false, call, table_key.as_deref(), &values) {
                StreamVerdict::Answer => StreamVerdict::Answer,
                StreamVerdict::Count { .. } => StreamVerdict::Count {
                    writes: file.clone(),
                    file: file.clone(),
                },
            }
        }
        Some(file) => StreamVerdict::Count {
            writes: file.clone(),
            file: file.clone(),
        },
        None => ctx.stream_verdict(
            access == IO_CONSTRUCTOR,
            call,
            table_key.as_deref(),
            &values,
        ),
    };
    if let StreamVerdict::Count { writes, file } = verdict {
        if crate::runtime::epoch_ladder::causes_on()
            && call.owner == "java/nio/file/Files"
            && call.name == "newInputStream"
        {
            let name = ctx.stream_file(values.first());
            crate::runtime::epoch_ladder::note_file_read(call, name.as_deref());
        }
        ctx.count_stream_call(call, writes.as_deref())?;
        // Review round 5: a counted stream call sets the epoch unless it is file-inert (a
        // read on a stream the model built), by the interpreter's classification of the
        // model's own values.
        let _paths = crate::runtime::epoch_ladder::paths(|| {
            file.iter().chain(&writes).cloned().collect()
        });
        ctx.note_counted_values(call, receiver.as_ref(), &values);
        if closes && let Some(key) = &table_key {
            ctx.mark_stream_closed(key);
        }
        let answer = if access == IO_CONSTRUCTOR {
            // Java still makes its stand-in; the session's object only names it, and every
            // call on it is counted. Review round 3: the file it names is unknown from now on
            // (review round 7, B8: never "open" until Java collects the stand-in).
            let object = ctx.allocate(&call.owner)?;
            ctx.retain(&object);
            let Some(marker) = stream_marker(&object) else {
                return Err(NativeError::Metadata(format!(
                    "unsupported stream object {object:?}"
                )));
            };
            let names_file = matches!(
                params.first().map(String::as_str),
                Some("Ljava/lang/String;" | "Ljava/io/File;")
            );
            let file = file.or_else(|| {
                names_file
                    .then(|| ctx.stream_file(values.first()))
                    .flatten()
            });
            ctx.register_counted_stream(&object);
            if let Some(path) = &file {
                ctx.mark_file_unknown(path);
            }
            s.counted_streams.insert(marker.clone(), file);
            IoAnswer::Text(marker)
        } else {
            if let Some(marker) = java_marker {
                s.counted_streams.insert(marker, file);
            }
            if ret == "V" {
                IoAnswer::Null
            } else {
                IoAnswer::Counted
            }
        };
        let copies = vec![None; operands.len()];
        return Ok((answer, copies));
    }
    if access == IO_VERDICT {
        return Ok((IoAnswer::Bool(true), vec![None; operands.len()]));
    }
    let counted_before = ctx.host().unknown_host_call_count();
    let result = if access == IO_CONSTRUCTOR {
        // The stream object, numbered by the session's allocator and held while Java holds
        // the stream (`FileStreams` sends its marker back in `forget` once it is collected).
        let object = ctx.allocate(&call.owner)?;
        ctx.retain(&object);
        match ctx.call_member(Access::Constructor, call.clone(), Some(&object), &values) {
            Ok(other) if stream_marker(&other).is_some() && other != object => {
                ctx.retain(&other);
                ctx.forget_stream(&object);
                other
            }
            Ok(_) => object,
            Err(e) => {
                ctx.forget_stream(&object);
                return Err(e);
            }
        }
    } else {
        let access = match (access, receiver.is_some()) {
            (IO_STATIC, _) => Access::Static,
            _ => Access::Virtual,
        };
        let value = ctx.call_member(access, call.clone(), receiver.as_ref(), &values)?;
        // A static factory (`Files.newOutputStream`) answers a new stream object.
        if access == Access::Static && stream_marker(&value).is_some() {
            ctx.retain(&value);
        }
        value
    };
    let copies = arrays
        .iter()
        .map(|array| {
            array
                .as_ref()
                .and_then(|array| ctx.array_elements(array).map(|values| values.into_owned()))
        })
        .collect();
    let marker = stream_marker(&result);
    let answer = match (&result, ret.as_str(), marker) {
        // The constructed stream's marker, which Java keeps for every later call.
        (_, _, Some(marker)) if access == IO_CONSTRUCTOR => IoAnswer::Text(marker),
        (other, _, _) if access == IO_CONSTRUCTOR => {
            return Err(NativeError::Metadata(format!(
                "unsupported stream object {other:?}"
            )));
        }
        (Value::Host(h), _, _) if h.kind() == HostKind::UnknownValue => IoAnswer::Counted,
        // A stream a static factory opened (`Files.newOutputStream`): its marker.
        (_, ret, Some(marker)) if ret.starts_with('L') => IoAnswer::Text(marker),
        (_, "V", _) | (Value::Void, _, _) | (Value::Ref(None), _, _) => IoAnswer::Null,
        (Value::Int(i), "Z", _) => IoAnswer::Bool(*i != 0),
        (Value::Int(i), "I" | "C" | "S" | "B", _) => IoAnswer::Int(*i),
        (Value::Long(l), "J", _) => IoAnswer::Long(*l),
        (array, "[B", _) => match ctx.array_elements(array) {
            Some(values) => IoAnswer::Bytes(values.iter().map(|v| int_of(v) as u8).collect()),
            None => {
                return Err(NativeError::Metadata(format!(
                    "unsupported stream result {array:?}"
                )));
            }
        },
        (Value::Ref(Some(text)), ret, _) if ret.starts_with('L') => IoAnswer::Text(text.clone()),
        (other, _, _) => {
            return Err(NativeError::Metadata(format!(
                "unsupported stream result {other:?}"
            )));
        }
    };
    // An answered `close` of a poisoned stream: its file's contents stay unknown.
    if let Some(Some(path)) = &poisoned {
        ctx.mark_file_unknown(path);
    }
    // The interpreter counted this call (an open it refuses, a member it cannot follow):
    // the stream's state is unknown, so every later call on it is counted too.
    if ctx.host().unknown_host_call_count() > counted_before {
        ctx.note_counted_values(call, receiver.as_ref(), &values);
        let stream = match &answer {
            IoAnswer::Text(marker) if access == IO_CONSTRUCTOR => Some(marker.clone()),
            _ => java_marker,
        };
        if let Some(stream) = stream {
            s.counted_streams.entry(stream).or_insert(None);
        }
    }
    Ok((answer, copies))
}

fn io_answer<'l>(env: &mut JNIEnv<'l>, answer: IoAnswer) -> jni::errors::Result<JObject<'l>> {
    match answer {
        IoAnswer::Null => Ok(JObject::null()),
        IoAnswer::Text(text) => Ok(env.new_string(text)?.into()),
        IoAnswer::Bytes(bytes) => Ok(env.byte_array_from_slice(&bytes)?.into()),
        IoAnswer::Int(i) => env
            .call_static_method(
                "java/lang/Integer",
                "valueOf",
                "(I)Ljava/lang/Integer;",
                &[JValue::Int(i)],
            )?
            .l(),
        IoAnswer::Bool(b) => env
            .call_static_method(
                "java/lang/Boolean",
                "valueOf",
                "(Z)Ljava/lang/Boolean;",
                &[JValue::Bool(u8::from(b))],
            )?
            .l(),
        IoAnswer::Long(l) => env
            .call_static_method(
                "java/lang/Long",
                "valueOf",
                "(J)Ljava/lang/Long;",
                &[JValue::Long(l)],
            )?
            .l(),
        IoAnswer::Counted => env
            .get_static_field(
                "decaf/rt/sandbox/FileStreams",
                "COUNTED",
                "Ljava/lang/Object;",
            )?
            .l(),
    }
}

enum Answer {
    Value(Value),
    Bytes(Vec<u8>),
    Entries(Vec<Value>),
}

fn answer(host: &mut StdHost, call: &MethodRef, args: Vec<Value>) -> Result<Answer, NativeError> {
    let ret = match (
        call.owner.as_str(),
        call.name.as_str(),
        call.descriptor.as_str(),
    ) {
        ("java/lang/System", "getProperties" | "getenv", desc) if desc.starts_with("()") => {
            let map = host.invoke(call, &args)?;
            let entries = host
                .mutable_collection_values(&map)
                .ok_or_else(|| NativeError::UnknownHostCall(call.clone()))?;
            return Ok(Answer::Entries(entries));
        }
        ("java/lang/System" | "java/lang/Boolean" | "java/util/UUID", _, _) => {
            host.invoke(call, &args)?
        }
        ("java/lang/Runtime", _, _) => {
            host.invoke_instance(call, &Value::Ref(Some("runtime/bootstrap".into())), &args)?
        }
        ("java/net/URI", "toURL", _) => {
            let uri = match args.first() {
                Some(Value::Ref(Some(text))) => Value::Host(HostRef::new(HostKind::Uri, text)),
                _ => Value::Ref(None),
            };
            host.invoke_instance(call, &uri, &[])?
        }
        ("java/lang/ClassLoader", "getSystemResource", _) => host.invoke(call, &args)?,
        ("java/lang/ClassLoader", "getSystemResourceAsStream", _) => {
            match host.invoke(call, &args)? {
                Value::Ref(Some(marker)) => {
                    let bytes = host
                        .resource_stream_bytes(&marker, None)
                        .ok_or_else(|| NativeError::UnknownHostCall(call.clone()))?;
                    return Ok(Answer::Bytes(bytes));
                }
                other => other,
            }
        }
        ("java/nio/file/Files" | "java/io/File" | "java/nio/file/Path", _, _) => {
            return file(host, call, args);
        }
        _ => return Err(NativeError::UnknownHostCall(call.clone())),
    };
    Ok(Answer::Value(ret))
}

fn file(host: &mut StdHost, call: &MethodRef, mut args: Vec<Value>) -> Result<Answer, NativeError> {
    let (params, _) = split_method(&call.descriptor);
    // The path's text as Java sent it (`args[0]` becomes a `Path` below).
    let text = match args.first() {
        Some(Value::Ref(Some(text))) => Some(text.clone()),
        _ => None,
    };
    let path = match args.first() {
        Some(Value::Ref(Some(path))) => Value::Host(HostRef::new(HostKind::Path, path)),
        _ => Value::Ref(None),
    };
    let runtime = EMPTY_JAR.get_or_init(NativeJar::default);
    debug_assert!(runtime.resource_names().next().is_none() && runtime.mixin_configs().is_empty());
    let invoke_path = |name, desc, host: &mut StdHost| {
        let options = Value::Host(HostRef::new(
            HostKind::UnknownArray,
            "[Ljava/nio/file/LinkOption;#empty",
        ));
        let args = if name == "toRealPath" {
            std::slice::from_ref(&options)
        } else {
            &[]
        };
        runtime.invoke_virtual_with_args("java/nio/file/Path", name, desc, path.clone(), args, host)
    };
    let ret = match call.owner.as_str() {
        "java/io/File" if listing_call(call) => {
            // Fileio round 11 (docs/hotspot/sandbox.md, "Directory listings"): the interpreter's
            // `File` model decides the listing, with its own gate and counting, from whether
            // there is a filter (`Models.listing` sends `"filter"` for one, never the filter).
            let file = invoke_path("toFile", "()Ljava/io/File;", host)?;
            let filter = match args.get(1) {
                Some(Value::Ref(Some(_))) => Value::Ref(Some("filter".into())),
                _ => Value::Ref(None),
            };
            let operands: &[Value] = if call.descriptor.starts_with("()") {
                &[]
            } else {
                std::slice::from_ref(&filter)
            };
            let value = runtime.invoke_virtual_with_args(
                &call.owner,
                &call.name,
                &call.descriptor,
                file,
                operands,
                host,
            )?;
            // An answered listing is an array, which lives in the interpreter's own run: the
            // names come from the same rule over the files the host keeps.
            return match value {
                Value::Host(h) if h.kind() == HostKind::Array => text
                    .as_deref()
                    .and_then(|text| host.io_listing(text))
                    .map(|names| {
                        Answer::Entries(
                            names
                                .into_iter()
                                .map(|name| Value::Ref(Some(name)))
                                .collect(),
                        )
                    })
                    .ok_or_else(|| NativeError::UnknownHostCall(call.clone())),
                value => Ok(Answer::Value(value)),
            };
        }
        "java/io/File" => {
            let file = invoke_path("toFile", "()Ljava/io/File;", host)?;
            runtime.invoke_virtual_with_args(
                &call.owner,
                &call.name,
                &call.descriptor,
                file,
                &[],
                host,
            )?
        }
        "java/nio/file/Path" => invoke_path(&call.name, &call.descriptor, host)?,
        _ => {
            // H6 review round 2: a whole-file read of a file a counted call may have written
            // counts here, before `VfsCalls` would carry the placeholder into its own
            // `Base64`/stream code. Review round 6 (R5-M1): so does `readAllBytes` of a
            // directory, which the model counts (JDK 25: `IOException: Is a directory`).
            if matches!(call.name.as_str(), "readAllBytes" | "list")
                && text.as_deref().is_some_and(|text| {
                    host.io_file_unknown(text)
                        || (call.name == "readAllBytes" && host.io_is_directory(text))
                })
            {
                return host.unknown_operand_call(call).map(Answer::Value);
            }
            if let Some(value) = vfs_helper(host, call, &path, &args)? {
                return file_answer(host, call, counted_path(call, text.as_deref(), value));
            }
            args[0] = path;
            // The native file sites in this branch take lexical paths and empty option arrays.
            args.resize(params.len(), Value::Ref(None));
            for (param, value) in params.iter().zip(&mut args) {
                if param.starts_with('[') {
                    *value = Value::Host(HostRef::new(
                        HostKind::UnknownArray,
                        format!("{param}#empty"),
                    ));
                } else if param == "Ljava/nio/charset/Charset;" {
                    *value = Value::Ref(Some("charset/UTF-8".into()));
                }
            }
            runtime.invoke_static_site_with_args(
                &call.owner,
                &call.name,
                &call.descriptor,
                &args,
                host,
            )?
        }
    };
    file_answer(host, call, counted_path(call, text.as_deref(), ret))
}

/// `File.list` and `listFiles`, each of whose descriptors `Models.listing` sends (fileio round
/// 11).
fn listing_call(call: &MethodRef) -> bool {
    call.owner == "java/io/File" && matches!(call.name.as_str(), "list" | "listFiles")
}

/// Whether a `Files`/`File` call replaces, removes or rewrites a whole file: the calls the
/// interpreter's unknown-file gate counts under an open writer (`io_unknown_file_gate`).
fn whole_file_change(call: &MethodRef) -> bool {
    match call.owner.as_str() {
        "java/nio/file/Files" => matches!(
            call.name.as_str(),
            "write"
                | "writeString"
                | "delete"
                | "deleteIfExists"
                | "move"
                | "copy"
                | "createFile"
                | "newBufferedWriter"
                | "newByteChannel"
                | "setLastModifiedTime"
                | "setAttribute"
        ),
        "java/io/File" => matches!(
            call.name.as_str(),
            "delete" | "renameTo" | "createNewFile" | "setLastModified"
        ),
        _ => false,
    }
}

/// A `Path` or `File` call that never reads the file system (`toAbsolutePath`, the `File`
/// path text getters): no stream rule applies to it.
fn pure_path_call(call: &MethodRef) -> bool {
    match call.owner.as_str() {
        "java/nio/file/Path" => call.name != "toRealPath",
        "java/io/File" => matches!(call.name.as_str(), "getAbsolutePath" | "getCanonicalPath"),
        _ => false,
    }
}

/// The path texts a `Files`/`File` call names: a `File` call's receiver (`values[0]`), and
/// each `Path` or `File` operand. The bridge sends every operand as its text.
fn path_operands<'a>(call: &MethodRef, values: &'a [Value]) -> impl Iterator<Item = &'a str> {
    let (params, _) = split_method(&call.descriptor);
    let file_receiver = call.owner == "java/io/File";
    let mut kinds = Vec::with_capacity(values.len());
    if file_receiver {
        kinds.push(true);
    }
    kinds.extend(
        params
            .iter()
            .map(|param| param == "Ljava/nio/file/Path;" || param == "Ljava/io/File;"),
    );
    values
        .iter()
        .zip(kinds)
        .filter_map(|(value, is_path)| match value {
            Value::Ref(Some(text)) if is_path => Some(text.as_str()),
            _ => None,
        })
}

/// `Files.copy(InputStream, Path)`: the bridge sends the target first, then the bytes, so the
/// operands do not follow the descriptor as [`path_operands`] reads it.
fn resource_copy_target<'a>(call: &MethodRef, values: &'a [Value]) -> Option<&'a str> {
    match values {
        [Value::Ref(Some(target)), ..]
            if call.owner == "java/nio/file/Files"
                && call.name == "copy"
                && call.descriptor.starts_with("(Ljava/io/InputStream;") =>
        {
            Some(target)
        }
        _ => None,
    }
}

/// What a `Files`, `File` or `Path` call does to the files it names (`worker_files.rs`).
fn file_effect(call: &MethodRef, write: bool) -> bridge::FileEffect {
    use bridge::FileEffect;
    let name = call.name.as_str();
    match call.owner.as_str() {
        // `Models` refuses any attribute before it sends this call.
        "java/nio/file/Files" if name == "createDirectories" => FileEffect::Directories,
        // `toRealPath`. A worker's stays under rule E3, which counts it.
        "java/nio/file/Path" if !off_dispatch() => FileEffect::Exists,
        _ if write => FileEffect::Change,
        _ => match name {
            "exists" | "notExists" | "readAttributes" | "isDirectory" | "isRegularFile"
            | "isFile" | "isSymbolicLink" | "isReadable" | "isWritable" | "isExecutable"
            | "isHidden" | "canRead" | "canWrite" | "canExecute" | "isSameFile"
            | "getCanonicalPath" | "getCanonicalFile" | "toURI" => FileEffect::Exists,
            "list" | "listFiles" | "newDirectoryStream" => FileEffect::List,
            "walk" | "find" => FileEffect::Walk,
            _ => FileEffect::Read,
        },
    }
}

/// What a stream call does to the stream's file (`worker_files.rs`).
fn stream_effect(
    s: &mut bridge::State,
    access: i32,
    call: &MethodRef,
    operands: &[Operand<'_>],
    stream: Option<&str>,
) -> bridge::FileEffect {
    use bridge::FileEffect;
    let writer = call.owner.contains("Writer");
    match call.name.as_str() {
        _ if matches!(access, IO_POISON | IO_SCOPED) => FileEffect::Change,
        _ if access == IO_CONSTRUCTOR => {
            if writer || call.owner.contains("Output") {
                // The JDK's own `newOutputStream` with CREATE, WRITE and TRUNCATE_EXISTING.
                let truncates = match operands.last() {
                    Some(Operand::Value(Value::Int(append)))
                        if call.descriptor.ends_with("Z)V") =>
                    {
                        *append == 0
                    }
                    _ => !call.descriptor.ends_with("Z)V"),
                };
                if truncates && off_dispatch() {
                    FileEffect::Open
                } else {
                    FileEffect::Change
                }
            } else {
                FileEffect::Read
            }
        }
        "newInputStream" if default_input_path(access, call, operands).is_some() => {
            FileEffect::Input
        }
        "newOutputStream" => match operands.get(1) {
            Some(Operand::Array(_, options)) if s.model_context().truncating_options(options) => {
                FileEffect::Open
            }
            _ => FileEffect::Change,
        },
        "newBufferedWriter" => FileEffect::Change,
        "write" | "append" | "truncate" => FileEffect::Bytes,
        // An encoder still holds characters. A worker's other writers opened under rule E3.
        "flush" if writer => FileEffect::Bytes,
        "flush" => FileEffect::Flush,
        "close" if writer && (!off_dispatch() || stream.is_some_and(|m| s.ordered_stream(m))) => {
            FileEffect::Bytes
        }
        "close" => FileEffect::Close,
        _ => FileEffect::Read,
    }
}

/// A counted `Files` write or create answers the path it was given, as the JDK's always does
/// (`write`, `writeString`, `createDirectories`, …): the count stands, and the mod gets the
/// JDK's own answer rather than a refusal at return.
fn counted_path(call: &MethodRef, text: Option<&str>, value: Value) -> Value {
    let counted = matches!(&value, Value::Host(h) if h.kind() == HostKind::UnknownValue);
    if counted
        && call.owner == "java/nio/file/Files"
        && call.descriptor.starts_with("(Ljava/nio/file/Path;")
        && call.descriptor.ends_with(")Ljava/nio/file/Path;")
        && matches!(
            call.name.as_str(),
            "write" | "writeString" | "createDirectories" | "createDirectory" | "createFile"
        )
        && let Some(text) = text
    {
        return Value::Ref(Some(text.to_owned()));
    }
    value
}

fn file_answer(host: &StdHost, call: &MethodRef, value: Value) -> Result<Answer, NativeError> {
    if matches!(call.name.as_str(), "readAllLines" | "list") && value != Value::Ref(None) {
        return host
            .mutable_collection_values(&value)
            .map(Answer::Entries)
            .ok_or_else(|| NativeError::UnknownHostCall(call.clone()));
    }
    Ok(Answer::Value(value))
}

fn vfs_helper(
    host: &mut StdHost,
    call: &MethodRef,
    path: &Value,
    args: &[Value],
) -> Result<Option<Value>, NativeError> {
    let (name, descriptor) = match call.name.as_str() {
        "list" => ("list", "(Ljava/nio/file/Path;)Ljava/util/List;"),
        "readAllBytes" => ("readBytes", "(Ljava/nio/file/Path;)Ljava/lang/String;"),
        // Fileio round 11b: `Files.write(path, lines, ..)`. `Models` sends the text JDK 25
        // writes for the lines (or counted the call); `VfsCalls.writeLines` cuts it back into
        // lines for the interpreter's own `Files.write` (`Runtime::io_files_write_lines`), with
        // the options' flags. (Round 4 counted it: it had written an empty file.)
        "write"
            if call
                .descriptor
                .starts_with("(Ljava/nio/file/Path;Ljava/lang/Iterable;") =>
        {
            (
                "writeLines",
                "(Ljava/nio/file/Path;Ljava/lang/String;I)Ljava/nio/file/Path;",
            )
        }
        "writeString" | "write" => {
            let name =
                if call.name == "write" && call.descriptor.starts_with("(Ljava/nio/file/Path;[B") {
                    "writeBytes"
                } else if call.name == "write" {
                    return host.unknown_operand_call(call).map(Some);
                } else if call.descriptor.contains("Ljava/nio/charset/Charset;") {
                    "writeUtf8"
                } else {
                    "writeString"
                };
            (
                name,
                "(Ljava/nio/file/Path;Ljava/lang/String;I)Ljava/nio/file/Path;",
            )
        }
        _ => return Ok(None),
    };
    let operands = if matches!(name, "readBytes" | "list") {
        vec![path.clone()]
    } else {
        let flags = match args.get(2) {
            Some(Value::Ref(Some(text))) => text.parse().unwrap_or_default(),
            _ => 0,
        };
        vec![path.clone(), args[1].clone(), Value::Int(flags)]
    };
    VFS.get()
        .expect("VFS helper installed with sandbox natives")
        .invoke_method_with_args(VFS_CLASS, name, descriptor, None, &operands, host)
        .map(Some)
}

fn to_java<'l>(
    env: &mut JNIEnv<'l>,
    call: &MethodRef,
    answer: Answer,
) -> jni::errors::Result<JObject<'l>> {
    let (_, ty) = split_method(&call.descriptor);
    match answer {
        Answer::Bytes(bytes) => Ok(env.byte_array_from_slice(&bytes)?.into()),
        Answer::Entries(values) => {
            let array =
                env.new_object_array(values.len() as i32, "java/lang/String", JObject::null())?;
            for (i, value) in values.into_iter().enumerate() {
                if let Value::Ref(Some(text)) = value {
                    let text = env.new_string(text)?;
                    env.set_object_array_element(&array, i as i32, &text)?;
                    env.delete_local_ref(text)?;
                }
            }
            Ok(array.into())
        }
        Answer::Value(value) => match value {
            Value::Void | Value::Ref(None) => Ok(JObject::null()),
            Value::Ref(Some(s)) => Ok(env.new_string(s)?.into()),
            Value::Int(i) if ty == "Z" => env
                .call_static_method(
                    "java/lang/Boolean",
                    "valueOf",
                    "(Z)Ljava/lang/Boolean;",
                    &[JValue::Bool(u8::from(i != 0))],
                )?
                .l(),
            Value::Int(i) => env
                .call_static_method(
                    "java/lang/Integer",
                    "valueOf",
                    "(I)Ljava/lang/Integer;",
                    &[JValue::Int(i)],
                )?
                .l(),
            Value::Long(i) => env
                .call_static_method(
                    "java/lang/Long",
                    "valueOf",
                    "(J)Ljava/lang/Long;",
                    &[JValue::Long(i)],
                )?
                .l(),
            Value::Host(h)
                if matches!(h.kind(), HostKind::Path | HostKind::Url | HostKind::Uuid) =>
            {
                Ok(env.new_string(h.key())?.into())
            }
            // #705: the model counted a call and holds no Java answer for it.
            // Refuse at return (docs/hotspot/README.md, "counted placeholders"),
            // rather than as an unsupported result. The refusal names the counted
            // call that produced the placeholder, as the interpreter's
            // `UnknownValueUsed` does: its key is that call's `[owner, name,
            // descriptor]`. It is this sandbox call itself when the model counted
            // it, and an earlier call when the model answered with a value it had
            // kept.
            Value::Host(h) if h.kind() == HostKind::UnknownValue => {
                let producer = serde_json::from_str::<[String; 3]>(h.key())
                    .map(|[owner, name, descriptor]| MethodRef {
                        owner,
                        name,
                        descriptor,
                    })
                    .unwrap_or_else(|_| call.clone());
                raise(env, call, NativeError::UnknownValueUsed { call: producer });
                Ok(JObject::null())
            }
            other => {
                raise(
                    env,
                    call,
                    NativeError::Metadata(format!("unsupported sandbox result {other:?}")),
                );
                Ok(JObject::null())
            }
        },
    }
}

/// The interpreter's exception as a Java object, with its message exactly: a `null` message
/// stays `null` (`IndexOutOfBoundsException` from a native read has none), and a class with
/// no `(String)` constructor (`ClosedChannelException`) is made with its no-argument one when
/// there is no message. `None` leaves the failure pending for the caller to clear.
fn java_exception<'l>(
    env: &mut JNIEnv<'l>,
    class: &str,
    message: Option<&str>,
) -> Option<jni::objects::JThrowable<'l>> {
    let text = match message {
        Some(text) => env.new_string(text).ok()?.into(),
        None => JObject::null(),
    };
    let made = env.new_object(class, "(Ljava/lang/String;)V", &[JValue::Object(&text)]);
    let made = match made {
        Ok(object) => object,
        Err(_) if message.is_none() => {
            env.exception_clear().ok()?;
            env.new_object(class, "()V", &[]).ok()?
        }
        Err(_) => return None,
    };
    Some(jni::objects::JThrowable::from(made))
}

fn raise(env: &mut JNIEnv<'_>, call: &MethodRef, error: NativeError) {
    if let NativeError::UncaughtException { class, message, .. } = &error {
        if class == "java/nio/charset/MalformedInputException"
            && let Some(length) = message
                .as_deref()
                .and_then(|text| text.strip_prefix("Input length = "))
                .and_then(|text| text.parse::<i32>().ok())
            && let Ok(exception) = env.new_object(class, "(I)V", &[JValue::Int(length)])
        {
            let _ = env.throw(jni::objects::JThrowable::from(exception));
            return;
        }
        if let Some(exception) = java_exception(env, class, message.as_deref()) {
            let _ = env.throw(exception);
            return;
        }
        let _ = env.exception_clear();
    }
    let message = format!("{}#{}{}: {error}", call.owner, call.name, call.descriptor);
    let _ = env.throw_new("decaf/rt/Refused", message);
}

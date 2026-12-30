//! JNI entry points for rewritten JDK sites. Reuse the interpreter's host and
//! virtual filesystem, including its count keys and persistent file state.

use crate::{bridge, facts::split_method, game_init_trace};
use decaf_hotspot::native;
use horizon_native_java::{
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
                name: "countValueNative".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)J".into(),
                fn_ptr: count_value as *mut c_void,
            },
            // Review round 6: the shared JDK-data classes and option allow-list
            // (`horizon_native_java::io_epoch`), read by `Boundary.tierOf` and `optionsAllowed`.
            NativeMethod {
                name: "jdkDataClasses".into(),
                sig: "()[Ljava/lang/String;".into(),
                fn_ptr: jdk_data_classes as *mut c_void,
            },
            // Fileio round 11c: the collections `Files.write(Path, Iterable, ..)` is answered for
            // (`horizon_native_java::FILES_WRITE_LINE_SOURCES`), read by `Models.lines`.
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
        u8::from(crate::vm::wait_in_flight_worker_natives(timeout, 1).is_ok())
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

/// `Boundary.jdkDataClasses`: [`horizon_native_java::JDK_DATA_CLASSES`] as binary names
/// (`sun.nio.fs.UnixPath`), the one list both runtimes classify JDK data by.
extern "system" fn jdk_data_classes<'l>(mut env: JNIEnv<'l>, _: JClass<'l>) -> jobject {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        (|| -> jni::errors::Result<jobject> {
            let names = horizon_native_java::JDK_DATA_CLASSES;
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

/// `Boundary.lineSourceClasses`: [`horizon_native_java::FILES_WRITE_LINE_SOURCES`] as binary
/// names (`java.util.ImmutableCollections$ListN`), the one list both runtimes answer
/// `Files.write(Path, Iterable, ..)` for.
extern "system" fn line_source_classes<'l>(mut env: JNIEnv<'l>, _: JClass<'l>) -> jobject {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        (|| -> jni::errors::Result<jobject> {
            let names = horizon_native_java::FILES_WRITE_LINE_SOURCES;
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

/// `Boundary.optionAllowed`: [`horizon_native_java::option_allowed`] for one option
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
        i32::from(horizon_native_java::option_allowed(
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
    let t0 = crate::scale::bridge_prof::enabled().then(std::time::Instant::now);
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
        crate::scale::bridge_prof::record_sandbox_count(t0.elapsed().as_nanos() as u64);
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
            let verdict = crate::fabric_api_audit::decide(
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
    let t0 = crate::scale::bridge_prof::enabled().then(std::time::Instant::now);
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
                        horizon_native_java::epoch_ladder::note_file_read(
                            &call,
                            paths.first().map(String::as_str),
                        );
                    }
                    let _paths = horizon_native_java::epoch_ladder::paths(|| {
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
        crate::scale::bridge_prof::record_sandbox_model(t0.elapsed().as_nanos() as u64);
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
    use horizon_native_java::hotspot_api::Access;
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
    let t0 = crate::scale::bridge_prof::enabled().then(std::time::Instant::now);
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
        crate::scale::bridge_prof::record_sandbox_io(t0.elapsed().as_nanos() as u64);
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
    use horizon_native_java::hotspot_api::{Access, StreamVerdict};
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
        if horizon_native_java::epoch_ladder::causes_on()
            && call.owner == "java/nio/file/Files"
            && call.name == "newInputStream"
        {
            let name = ctx.stream_file(values.first());
            horizon_native_java::epoch_ladder::note_file_read(call, name.as_deref());
        }
        ctx.count_stream_call(call, writes.as_deref())?;
        // Review round 5: a counted stream call sets the epoch unless it is file-inert (a
        // read on a stream the model built), by the interpreter's classification of the
        // model's own values.
        let _paths = horizon_native_java::epoch_ladder::paths(|| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::Facts;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tool(name: &str, args: &[&str]) {
        let exe = std::env::var_os("JAVA_HOME").map_or_else(
            || PathBuf::from(name),
            |home| PathBuf::from(home).join("bin").join(name),
        );
        let output = Command::new(exe).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn setup() -> (Scratch, PathBuf, PathBuf, PathBuf) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let rt = root.join("java/decaf/rt");
        let workspace = root.parent().unwrap().parent().unwrap();
        let scratch = Scratch(
            workspace
                .join("scratch")
                .join(format!("sandbox-parity-{}", std::process::id())),
        );
        let classes = scratch.0.join("runtime");
        let mods = scratch.0.join("mod");
        std::fs::create_dir_all(&classes).unwrap();
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::write(mods.join("sandbox-probe.txt"), b"AB").unwrap();
        let services = mods.join("META-INF/services");
        std::fs::create_dir_all(&services).unwrap();
        std::fs::write(
            services.join("sandboxprobe.Probe$LocalService"),
            b"sandboxprobe.Probe$LocalProvider\n",
        )
        .unwrap();
        let mut files = Vec::new();
        crate::threads_test_support::collect_java_sources(&rt, &mut files);
        let mut compile = vec!["--release", "25", "-d", classes.to_str().unwrap()];
        compile.extend(files.iter().map(|p| p.to_str().unwrap()));
        let shim = rt.join("sandbox/fixtures/TrustedShim.java");
        compile.push(shim.to_str().unwrap());
        let policy_probe = rt.join("sandbox/fixtures/PolicyProbe.java");
        compile.push(policy_probe.to_str().unwrap());
        let cache_probe = rt.join("sandbox/fixtures/CacheProbe.java");
        compile.push(cache_probe.to_str().unwrap());
        tool("javac", &compile);
        let policy_overlay = scratch.0.join("policy-overlay");
        let mutated_policy = scratch.0.join("Policy.java");
        let policy = std::fs::read_to_string(rt.join("sandbox/Policy.java")).unwrap();
        let changed = policy.replace(", \"lineSeparator\"", "").replace(
            "case \"exit\", \"gc\"",
            "case \"lineSeparator\", \"exit\", \"gc\"",
        );
        assert_ne!(policy, changed);
        std::fs::write(&mutated_policy, changed).unwrap();
        tool(
            "javac",
            &[
                "--release",
                "25",
                "-cp",
                classes.to_str().unwrap(),
                "-d",
                policy_overlay.to_str().unwrap(),
                mutated_policy.to_str().unwrap(),
            ],
        );
        let alternate_path = std::env::join_paths([&policy_overlay, &classes]).unwrap();
        let setting = format!(
            "-Ddecaf.rewrite.cache={}",
            scratch.0.join("policy-cache").display()
        );
        for (class_path, hits, action) in [
            (classes.as_os_str(), "0", "3"),
            (classes.as_os_str(), "1", "3"),
            (alternate_path.as_os_str(), "0", "1"),
            (alternate_path.as_os_str(), "1", "1"),
        ] {
            tool(
                "java",
                &[
                    &setting,
                    "-cp",
                    class_path.to_str().unwrap(),
                    "decaf.rt.CacheProbe",
                    scratch.0.to_str().unwrap(),
                    hits,
                    action,
                ],
            );
        }
        tool(
            "javac",
            &[
                "--release",
                "25",
                "-g",
                "-d",
                mods.to_str().unwrap(),
                rt.join("sandbox/fixtures/Probe.java").to_str().unwrap(),
                rt.join("sandbox/fixtures/Extra.java").to_str().unwrap(),
                rt.join("sandbox/fixtures/FileProbe.java").to_str().unwrap(),
            ],
        );
        let jar = scratch.0.join("probe.jar");
        tool(
            "jar",
            &[
                "--create",
                "--file",
                jar.to_str().unwrap(),
                "-C",
                mods.to_str().unwrap(),
                ".",
            ],
        );
        let facts = scratch.0.join("facts");
        std::fs::write(
            &facts,
            "C 0x1 sandboxprobe/TrustedShim java/lang/Object
",
        )
        .unwrap();
        (scratch, classes, facts, jar)
    }

    /// A class that both the parent class path and a mod jar hold is loaded from the parent, so
    /// the rewrite cache must follow the parent's copy and invalidate when that copy changes.
    /// `RewriteCache` fingerprints a parent jar once per JVM, so each phase runs in its own
    /// process with the right copy already on the class path.
    fn parent_cache_probe(scratch: &Path, classes: &Path) {
        let root = scratch.join("parent-probe");
        let setting = format!("-Ddecaf.rewrite.cache={}", root.join("cache").display());
        let with_parent = std::env::join_paths([classes, &root.join("parent.jar")]).unwrap();
        let scratch = scratch.to_str().unwrap();
        for (phase, class_path) in [
            ("prepare", classes.as_os_str()),
            ("run", with_parent.as_os_str()),
            ("change", classes.as_os_str()),
            ("verify", with_parent.as_os_str()),
        ] {
            tool(
                "java",
                &[
                    &setting,
                    "-cp",
                    class_path.to_str().unwrap(),
                    "decaf.rt.CacheProbe",
                    "parent",
                    scratch,
                    phase,
                ],
            );
        }
    }

    fn seeded(jar: &NativeJar) -> StdHost {
        jar.try_seed_host(
            StdHost::new()
                .with_environment_variable("DECAF_H6_TEST", "seeded")
                .with_property("decaf.h6.test", "property")
                .with_current_time_millis(12345),
        )
        .unwrap()
    }

    const CLASS: &str = "sandboxprobe/Probe";
    const DESC: &str = "()Ljava/lang/String;";

    fn hotspot(
        env: &mut JNIEnv<'_>,
        class: &JClass<'_>,
        method: &str,
    ) -> Result<Option<String>, String> {
        let answer = env
            .call_static_method(class, method, DESC, &[])
            .map_err(|_| crate::java_error(env))?
            .l()
            .unwrap();
        if answer.is_null() {
            return Ok(None);
        }
        Ok(Some(env.get_string(&answer.into()).unwrap().into()))
    }

    // Unrewritten JNI calls bracket each call inside the rewritten fixture.
    // The VM's nanoTime origin is arbitrary, so compare differences.
    fn system_clocks(env: &mut JNIEnv<'_>, class: &JClass<'_>) {
        let read = |env: &mut JNIEnv<'_>, name: &str| {
            env.call_static_method("java/lang/System", name, "()J", &[])
                .unwrap()
                .j()
                .unwrap()
        };
        let mut failures = Vec::new();
        for route in ["direct", "reflect", "handle", "reference"] {
            for (suffix, name) in [
                ("Millis", "currentTimeMillis"),
                ("Nanos", "nanoTime"),
                ("Date", "currentTimeMillis"),
            ] {
                let method = format!("{route}{suffix}");
                for _ in 0..2 {
                    let (before, n) =
                        bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
                    let start = read(env, name);
                    let answer = hotspot(env, class, &method);
                    let end = read(env, name);
                    let (counts, refused) = bridge::with(|s| {
                        (
                            delta(&before, s.host().unknown_host_calls()),
                            s.refusals.len() - n,
                        )
                    });
                    let value = answer
                        .as_ref()
                        .ok()
                        .and_then(|s| s.as_ref()?.parse::<i64>().ok());
                    let line = format!(
                        "CLOCK {method} {start} {answer:?} {end} counts={counts:?} refused={refused}"
                    );
                    eprintln!("{line}");
                    if !counts.is_empty()
                        || refused != 0
                        || !value
                            .is_some_and(|v| v.wrapping_sub(start) >= 0 && end.wrapping_sub(v) >= 0)
                    {
                        failures.push(line);
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Counted calls that `after` adds to `before`, per call.
    fn delta(before: &[(String, usize)], after: Vec<(String, usize)>) -> Vec<(String, usize)> {
        let before: std::collections::BTreeMap<_, _> = before.iter().cloned().collect();
        after
            .into_iter()
            .filter_map(|(key, value)| {
                let change = value.saturating_sub(before.get(&key).copied().unwrap_or(0));
                (change != 0).then_some((key, change))
            })
            .collect()
    }

    /// File streams (docs/hotspot/sandbox.md, "File streams"). Each `sandboxprobe/FileProbe`
    /// method runs on HotSpot and in the interpreter, from hosts seeded alike. `PROBES` states,
    /// per probe, HotSpot's answer (JDK 25.0.5's for every answered call, FileProbe's comments),
    /// the exact calls HotSpot counts, and, where the interpreter gives the same answer, the
    /// calls it counts. A probe with no counted calls is answered exactly, so a model that
    /// counted cannot pass for one that answers. `REFUSED` lists the counted numbers and
    /// `Class`es HotSpot refuses (no placeholder); any other refusal fails. No probe may leave
    /// a file on the real disk.
    fn file_streams(env: &mut JNIEnv<'_>, jar: &NativeJar, interpreter: &mut StdHost) {
        const PROBE: &str = "sandboxprobe/FileProbe";
        // Review round 2: HotSpot answers an allow-list of calls it can show are exact
        // (`HostContext::stream_verdict`) and counts everything else. Each row is a probe,
        // the answer HotSpot gives (JDK 25.0.5's own for every answered call; a counted call
        // only reports that it returned, "opened"), the exact calls HotSpot counts, and, where
        // the interpreter is compared, the calls it counts: it must then give the same answer.
        // `None`: the interpreter is not compared (its stand-ins are its own classes, or the
        // probe reaches a path it counts wholesale).
        type Counts = &'static [(&'static str, usize)];
        const COUNTED_INPUTS: Counts = &[(
            "java/nio/file/Files#newInputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
            2,
        )];
        const RESOURCE_COPY: &str = "java/nio/file/Files#copy(Ljava/io/InputStream;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)J";
        const READ_ATTRS: &str = "java/nio/file/Files#readAttributes(Ljava/nio/file/Path;Ljava/lang/Class;[Ljava/nio/file/LinkOption;)Ljava/nio/file/attribute/BasicFileAttributes;";
        // Probes whose counted number or `Class` HotSpot refuses (no placeholder), by count.
        const REFUSED: &[(&str, usize)] = &[
            ("readerChecks", 3),
            ("zeroAndBounds", 3),
            ("appendAfterStream", 1),
            ("surrogate", 1),
            ("supplementaryRead", 1),
            ("channelClass", 1),
            // Review round 3: a counted `String`, `int` or `MethodHandle` has no placeholder.
            ("bulkReadRange", 1),
            // Fileio round 11c: the retired reader's counted `read()` (an `int`).
            ("r11cReaderAfterWholeWrite", 1),
            ("bulkReadClosedRange", 1),
            ("bulkReadClosedZero", 1),
            ("atomicMoveAfterUnknown", 1),
            ("atomicMoveUnderReader", 1),
            ("r3Copy", 2),
            // Review round 5 (H4): the `Files.list` placeholder returns; only `readString` refuses.
            ("r3Move", 1),
            ("r3CountedWriter", 1),
            ("r3AppendStream", 1),
            ("r3Paths", 1),
            ("r3NullChars", 1),
            ("r3UnderStreams", 1),
            ("r3Reflection", 2),
            // Round 4: a counted `String`, writer or array, under the epoch or the strict path
            // rule.
            ("r4Epoch", 1),
            ("r4NullPath", 1),
            ("r4SurrogateFile", 1),
            ("r4StrictPaths", 2),
            // Review round 6: a counted `String`, `byte[]` or `List` (a directory read, or a
            // read after the epoch).
            ("r6DeleteOnClose", 1),
            ("r6ProxyWatch", 1),
            ("r6ProxyAttributes", 1),
            ("r6SneakyFile", 1),
            ("r6DirReads", 3),
            // Review round 7: a file read after the reader open on it was (or was not)
            // collected. (`toRealPath` with null options is counted too, but a `Path` has a
            // placeholder.)
            ("r7Collected", 1),
            // Realpack-r19: a counted `FileChannel` (an `APPEND` open) has no placeholder.
            ("r19ChannelAppend", 1),
            // Review r19 M1: write option sets a looser write-only test would answer.
            ("r19ChannelDeleteOnClose", 1),
            ("r19ChannelAppendCreate", 1),
            ("r19ChannelWriteAppendCreate", 1),
        ];
        const PROBES: &[(&str, &str, Counts, Option<Counts>)] = &[
            // `readAttributes` of a known missing file, and what keeps its count.
            (
                "attributesAbsent",
                "java.nio.file.NoSuchFileException: config/h6-fs-attrs-gone.txt|java.nio.file.NoSuchFileException: /horizon/game/config/h6-fs-attrs-no/dir/x.ini|false|kept|java.nio.file.NoSuchFileException: config/h6-fs-attrs-made.txt",
                &[],
                None,
            ),
            ("attributesPresent", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesDirectory", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesBelowFile", "opened", &[(READ_ATTRS, 1)], None),
            (
                "attributesOption",
                "java.nio.file.NoSuchFileException: config/h6-fs-attrs-option.txt",
                &[],
                None,
            ),
            (
                "attributesOptionPresent",
                "opened",
                &[(READ_ATTRS, 1)],
                None,
            ),
            ("attributesNullOption", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesTwoOptions", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesNullOptions", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesNullType", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesPosix", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesNullPath", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesDots", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesOutside", "opened", &[(READ_ATTRS, 1)], None),
            ("attributesModFolder", "opened", &[(READ_ATTRS, 1)], None),
            (
                "attributesCallerPath",
                "opened|false",
                &[(READ_ATTRS, 1)],
                None,
            ),
            (
                "attributesUnknown",
                "opened|opened",
                &[
                    (READ_ATTRS, 1),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;Ljava/nio/charset/Charset;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                None,
            ),
            ("resourceCopyBulk", "opened|66", &[(RESOURCE_COPY, 1)], None),
            ("resourceCopy", "2|AB|-1", &[], None),
            ("resourceCopySuffix", "65|1|B|0|-1", &[], None),
            (
                "resourceCopyExisting",
                "opened|65",
                &[(RESOURCE_COPY, 1)],
                None,
            ),
            (
                "resourceCopyOption",
                "opened|65",
                &[(RESOURCE_COPY, 1)],
                None,
            ),
            ("resourceCopyClosed", "opened", &[(RESOURCE_COPY, 1)], None),
            (
                "resourceCopyCaller",
                "opened|false",
                &[(RESOURCE_COPY, 1)],
                None,
            ),
            (
                "resourceCopyUnknown",
                "opened|opened|65",
                &[
                    (RESOURCE_COPY, 1),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;Ljava/nio/charset/Charset;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "atomicMoveSiblings",
                "true|false|first|true|false|second",
                &[],
                Some(&[]),
            ),
            (
                "atomicMoveAcrossDirectories",
                "opened|opened",
                &[
                    (
                        "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                        1,
                    ),
                    (
                        "java/nio/file/Files#move(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "atomicMoveAfterUnknown",
                "opened|opened|decaf.rt.Refused",
                &[
                    (
                        "java/nio/file/Files#move(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;Ljava/nio/charset/Charset;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "atomicMoveUnderReader",
                "opened|decaf.rt.Refused",
                &[
                    (
                        "java/nio/file/Files#move(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                ],
                None,
            ),
            // Round 4 first, filled in from the table as run.
            (
                "r4Epoch",
                "opened|decaf.rt.Refused",
                &[
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;Ljava/nio/charset/Charset;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "r4NullPath",
                "decaf.rt.Refused",
                &[(
                    "java/nio/file/Files#newBufferedWriter(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/BufferedWriter;",
                    1,
                )],
                None,
            ),
            (
                "r4SurrogateFile",
                "decaf.rt.Refused",
                &[("java/io/File#listFiles()[Ljava/io/File;", 1)],
                None,
            ),
            (
                "r4Writes",
                "opened|opened|opened",
                &[
                    (
                        "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        2,
                    ),
                ],
                None,
            ),
            (
                "r4StrictPaths",
                "decaf.rt.Refused|decaf.rt.Refused",
                &[(
                    "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                    2,
                )],
                None,
            ),
            // Review round 6: the round-5 re-review's probes. Each count sets the epoch (an
            // option off its member's list, a proxy, a mod's `File`), so the read after it is
            // counted and refused at its return. The filter and the two readers run through the
            // JDK's own wrappers, exactly (JDK 25: 97, -1, 5; 104, -1).
            (
                "r6DeleteOnClose",
                "opened|decaf.rt.Refused",
                &[
                    (
                        "java/nio/file/Files#newInputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "r6ProxyWatch",
                "opened|decaf.rt.Refused",
                &[
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                    (
                        "java/nio/file/WatchService#poll()Ljava/nio/file/WatchKey;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "r6ProxyAttributes",
                "opened|decaf.rt.Refused",
                &[
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                    ("java/nio/file/attribute/BasicFileAttributes#size()J", 1),
                ],
                None,
            ),
            (
                "r6SneakyFile",
                "opened|opened|opened|decaf.rt.Refused",
                &[
                    ("java/io/File#delete()Z", 1),
                    ("java/io/File#exists()Z", 1),
                    ("java/io/FileInputStream#<init>(Ljava/io/File;)V", 1),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                ],
                None,
            ),
            ("r6Filter", "97,-1,5", &[], None),
            (
                "pushbackBytes",
                "3,97,100,98,99,-1,closed,bad size",
                &[],
                None,
            ),
            ("r6TwoReaders", "104,-1", &[], None),
            (
                "r6DirReads",
                "decaf.rt.Refused|decaf.rt.Refused|decaf.rt.Refused",
                &[
                    (
                        "java/nio/file/Files#readAllBytes(Ljava/nio/file/Path;)[B",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readAllLines(Ljava/nio/file/Path;)Ljava/util/List;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                ],
                None,
            ),
            // Review round 7 (JDK 25 in FileProbe's comments): B2's interface `getClass`
            // references and B5's Latin-1 reader and B7's null `File` run through the JDK's own
            // classes, exactly. B6a's null options and B8's collected reader are counted, the
            // latter the same before and after the collection.
            (
                "r7InterfaceGetClass",
                "java.io.FileOutputStream|java.io.FileOutputStream",
                &[],
                None,
            ),
            (
                "r7RealPathNull",
                "opened|opened",
                &[(
                    "java/nio/file/Path#toRealPath([Ljava/nio/file/LinkOption;)Ljava/nio/file/Path;",
                    2,
                )],
                None,
            ),
            (
                "r7Collected",
                "false|decaf.rt.Refused",
                &[
                    ("java/lang/System#gc()V", 5),
                    (
                        "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                ],
                None,
            ),
            ("r7ReaderCharset", "233", &[], None),
            (
                "r7FileNull",
                "java.lang.NullPointerException: null",
                &[],
                None,
            ),
            ("r7TryThree", "line", &[], None),
            (
                "r6LinesExec",
                "[a, b]|[]|[a, b]|[a, b]|[, ]|[x]|true,false",
                &[],
                Some(&[]),
            ),
            ("outputBytes", "[1, 2, 3, 65, 66, 67]", &[], Some(&[])),
            ("outputTruncates", "[7]", &[], Some(&[])),
            ("inputBytes", "6 10 2[20, 30] 1 [50, -1] -1", &[], Some(&[])),
            (
                "inputMissing",
                "opened",
                &[
                    ("java/io/FileInputStream#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileInputStream#close()V", 1),
                ],
                Some(&[
                    ("java/io/FileInputStream#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileInputStream#close()V", 1),
                ]),
            ),
            (
                "writeAfterClose",
                "written",
                &[("java/io/FileOutputStream#write([B)V", 1)],
                None,
            ),
            ("wrappedText", "alpha=1|beta=2|null", &[], Some(&[])),
            ("writerAndReader", "héllobcd!", &[], Some(&[])),
            // Realpack-r13: a leading `./` on the file a stream constructor opens.
            ("leadingDot", "false|true|false|a=b", &[], Some(&[])),
            // Realpack-r13 review (B1): past PATH_MAX the `./` is not read away: counted.
            (
                "longDot",
                "4055|4115|opened|opened",
                &[
                    ("java/io/FileReader#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileWriter#<init>(Ljava/lang/String;)V", 1),
                ],
                Some(&[
                    ("java/io/FileReader#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileWriter#<init>(Ljava/lang/String;)V", 1),
                ]),
            ),
            // Realpack-r13: a counted `Files.exists` outside the roots (the shared empty
            // `LinkOption[]` the model passes is JDK data) sets no epoch.
            (
                "outsideExists",
                "a=b",
                &[(
                    "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                    1,
                )],
                Some(&[(
                    "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                    1,
                )]),
            ),
            ("readerChars", "xtrue", &[], Some(&[])),
            ("channelOutput", "a=1\nb", &[], Some(&[])),
            ("channelInput", "chan-1", &[], Some(&[])),
            ("channelCreate", "false|flag=false\n", &[], Some(&[])),
            (
                "channelDefaultMissing",
                "java.nio.file.NoSuchFileException: config/h6-fs-default-missing|java.nio.file.NoSuchFileException: /horizon/game/config/h6-fs-default-dir/deep/settings.ini|kept",
                &[],
                Some(&[]),
            ),
            (
                "channelDefaultControls",
                "done",
                COUNTED_INPUTS,
                Some(COUNTED_INPUTS),
            ),
            (
                "channelReadNBytes",
                "0|[0, -1]|[42, 11]|0|false|false|-1",
                &[],
                Some(&[]),
            ),
            (
                "channelCreateMissing",
                "java.nio.file.NoSuchFileException: config/h6-fs-create-missing|false",
                &[],
                Some(&[]),
            ),
            (
                "channelCreateGates",
                "[-1, 0, 42]",
                COUNTED_INPUTS,
                Some(COUNTED_INPUTS),
            ),
            (
                "channelCreateMixed",
                "done",
                COUNTED_INPUTS,
                Some(COUNTED_INPUTS),
            ),
            (
                "channelCounted",
                "opened",
                &[(
                    "java/nio/file/Files#newOutputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/OutputStream;",
                    1,
                )],
                Some(&[(
                    "java/nio/file/Files#newOutputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/OutputStream;",
                    1,
                )]),
            ),
            (
                "appendCounted",
                "opened",
                &[("java/io/FileOutputStream#<init>(Ljava/lang/String;Z)V", 1)],
                Some(&[("java/io/FileOutputStream#<init>(Ljava/lang/String;Z)V", 1)]),
            ),
            ("methodRef", "[5]", &[], None),
            // Round 4: HotSpot counts the Latin-1 writer (off its allow-list), which sets the epoch:
            // the plain `FileWriter` after it and the read of its bytes are counted too, so the
            // appended file is read before it. The interpreter answers the bytes (JDK 25:
            // `[-61, -87]`), so the two answers differ and are not compared.
            (
                "appendAfterStream",
                "abcd|decaf.rt.Refused",
                &[
                    ("java/io/FileWriter#<init>(Ljava/io/File;)V", 1),
                    (
                        "java/io/FileWriter#<init>(Ljava/io/File;Ljava/nio/charset/Charset;)V",
                        1,
                    ),
                    ("java/io/FileWriter#close()V", 2),
                    ("java/io/FileWriter#write(Ljava/lang/String;)V", 2),
                    (
                        "java/nio/file/Files#readAllBytes(Ljava/nio/file/Path;)[B",
                        1,
                    ),
                ],
                None,
            ),
            (
                "readerChecks",
                "opened|decaf.rt.Refused|decaf.rt.Refused|decaf.rt.Refused",
                // Review round 5: the counted Latin-1 `FileReader` is a file-inert read
                // constructor with JDK-data operands, so it no longer sets the epoch; the
                // `writeString`, second `FileReader` and its `close` after it are answered.
                &[
                    (
                        "java/io/FileReader#<init>(Ljava/lang/String;Ljava/nio/charset/Charset;)V",
                        1,
                    ),
                    ("java/io/FileReader#read()I", 1),
                    ("java/io/FileReader#ready()Z", 1),
                    ("java/io/FileReader#skip(J)J", 1),
                ],
                None,
            ),
            (
                "openChecks",
                "opened|opened|opened|opened|opened|opened|false",
                &[
                    ("java/io/FileInputStream#<init>(Ljava/lang/String;)V", 2),
                    ("java/io/FileOutputStream#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileReader#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileWriter#<init>(Ljava/lang/String;)V", 2),
                    (
                        "java/nio/file/Files#isDirectory(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                        1,
                    ),
                ],
                Some(&[
                    ("java/io/FileInputStream#<init>(Ljava/lang/String;)V", 2),
                    ("java/io/FileOutputStream#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileReader#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileWriter#<init>(Ljava/lang/String;)V", 2),
                    (
                        "java/nio/file/Files#isDirectory(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                        1,
                    ),
                ]),
            ),
            (
                "writerChecks",
                "ok|ok|ok|ok|ok|ok|ok|opened",
                &[
                    ("java/io/FileInputStream#<init>(Ljava/io/File;)V", 1),
                    ("java/io/FileWriter#flush()V", 1),
                    ("java/io/FileWriter#write(I)V", 1),
                    ("java/io/FileWriter#write(Ljava/lang/String;)V", 2),
                    ("java/io/FileWriter#write(Ljava/lang/String;II)V", 3),
                ],
                None,
            ),
            // Round 4: the counted out-of-range write sets the epoch, so the `Files.write`, the reopen
            // (and its close) and the channel open after it are counted; the channel's read is
            // no longer reached (its open is a placeholder), so three refusals, not four.
            (
                "zeroAndBounds",
                "ok|ok|ok|decaf.rt.Refused|decaf.rt.Refused|decaf.rt.Refused|decaf.rt.Refused",
                &[
                    ("java/io/FileInputStream#<init>(Ljava/io/File;)V", 1),
                    ("java/io/FileInputStream#close()V", 1),
                    ("java/io/FileInputStream#read([B)I", 1),
                    ("java/io/FileInputStream#read([BII)I", 2),
                    ("java/io/FileOutputStream#write([B)V", 1),
                    ("java/io/FileOutputStream#write([BII)V", 2),
                    (
                        "java/nio/file/Files#newInputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#write(Ljava/nio/file/Path;[B[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                None,
            ),
            // Round 4, rule 3: the replacing writer is a write onto an unknown target (counted, with
            // its write and close), so the read after it is counted (JDK 25: "known"). HotSpot
            // refuses the counted `String`; the interpreter returns a placeholder, so the answers
            // differ and are not compared.
            (
                "surrogate",
                "opened|opened|decaf.rt.Refused",
                &[
                    ("java/io/FileReader#<init>(Ljava/io/File;)V", 1),
                    ("java/io/FileReader#close()V", 1),
                    ("java/io/FileWriter#<init>(Ljava/io/File;)V", 1),
                    ("java/io/FileWriter#close()V", 1),
                    ("java/io/FileWriter#write(I)V", 1),
                    ("java/io/FileWriter#write(Ljava/lang/String;)V", 1),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                    ("java/nio/file/Files#size(Ljava/nio/file/Path;)J", 1),
                ],
                None,
            ),
            (
                "standInClasses",
                "java.io.FileOutputStream java.io.FileInputStream java.io.FileWriter true",
                &[],
                Some(&[]),
            ),
            ("bulkReadChecks", "0", &[], None),
            // Review round 3 (finding 4): `bulkReadChecks`' closed-stream cases, counted before
            // Java's own check (JDK 25: `IOException: Stream closed`).
            (
                "bulkReadClosedRange",
                "decaf.rt.Refused",
                &[("java/io/FileReader#read([CII)I", 1)],
                None,
            ),
            (
                "bulkReadClosedZero",
                "decaf.rt.Refused",
                &[("java/io/FileReader#read([CII)I", 1)],
                None,
            ),
            // Review round 3 (finding 4): `bulkReadChecks`' first case, counted before any check
            // runs in Java; its `int` has no placeholder.
            (
                "bulkReadRange",
                "decaf.rt.Refused",
                &[("java/io/FileReader#read([CII)I", 1)],
                None,
            ),
            (
                "channelWrites",
                "ok|ok",
                &[("java/io/OutputStream#write([BII)V", 2)],
                // Review round 3 (finding 4): HotSpot counts the bad range before Java checks
                // it; the interpreter answers JDK 25's `IndexOutOfBoundsException` text.
                None,
            ),
            (
                "classByReference",
                "java.io.FileOutputStream",
                &[],
                Some(&[]),
            ),
            (
                "classByReflection",
                "opened",
                &[(
                    "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                    1,
                )],
                Some(&[(
                    "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                    1,
                )]),
            ),
            (
                "channelClass",
                "decaf.rt.Refused",
                &[("java/lang/Object#getClass()Ljava/lang/Class;", 1)],
                None,
            ),
            (
                "readerCharBuffer",
                "opened",
                &[("java/io/FileReader#read(Ljava/nio/CharBuffer;)I", 1)],
                None,
            ),
            (
                "secondStream",
                "opened|opened",
                &[
                    ("java/io/FileInputStream#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileOutputStream#<init>(Ljava/lang/String;)V", 1),
                ],
                Some(&[
                    ("java/io/FileInputStream#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileOutputStream#<init>(Ljava/lang/String;)V", 1),
                ]),
            ),
            ("appendCharset", "abcd", &[], Some(&[])),
            (
                "nullOpens",
                "opened|opened",
                &[
                    (
                        "java/io/FileWriter#<init>(Ljava/io/File;Ljava/nio/charset/Charset;)V",
                        1,
                    ),
                    ("java/io/FileWriter#<init>(Ljava/lang/String;)V", 1),
                ],
                Some(&[
                    (
                        "java/io/FileWriter#<init>(Ljava/io/File;Ljava/nio/charset/Charset;)V",
                        1,
                    ),
                    ("java/io/FileWriter#<init>(Ljava/lang/String;)V", 1),
                ]),
            ),
            (
                "charsetWrite",
                "opened",
                &[
                    ("java/io/FileInputStream#<init>(Ljava/io/File;)V", 1),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;Ljava/nio/charset/Charset;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                Some(&[]),
            ),
            (
                "writeUnderStream",
                "opened|opened",
                &[
                    ("java/io/FileInputStream#<init>(Ljava/io/File;)V", 1),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                Some(&[
                    ("java/io/FileInputStream#<init>(Ljava/io/File;)V", 1),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ]),
            ),
            (
                "channelOptions",
                "opened|opened|opened",
                &[
                    (
                        "java/nio/file/Files#newInputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#newOutputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/OutputStream;",
                        2,
                    ),
                ],
                Some(&[
                    (
                        "java/nio/file/Files#newInputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#newOutputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/OutputStream;",
                        2,
                    ),
                ]),
            ),
            (
                "splitPair",
                "opened",
                &[("java/io/FileWriter#write(Ljava/lang/String;II)V", 1)],
                Some(&[("java/io/FileWriter#write(Ljava/lang/String;II)V", 1)]),
            ),
            (
                "supplementaryRead",
                "decaf.rt.Refused",
                &[
                    ("java/io/FileReader#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileReader#close()V", 1),
                    ("java/io/FileReader#read()I", 1),
                ],
                None,
            ),
            (
                "r3Copy",
                "opened|decaf.rt.Refused|decaf.rt.Refused",
                &[
                    (
                        "java/nio/file/Files#copy(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        2,
                    ),
                ],
                None,
            ),
            (
                "r3Move",
                // Review round 5 (H4): `Files.list` is counted with a placeholder, which
                // returns ("opened") where round 4 refused it at return.
                "opened|opened|opened|decaf.rt.Refused|opened",
                &[
                    ("java/io/File#renameTo(Ljava/io/File;)Z", 1),
                    (
                        "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                        1,
                    ),
                    (
                        "java/nio/file/Files#list(Ljava/nio/file/Path;)Ljava/util/stream/Stream;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#move(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "r3CountedWriter",
                "opened|opened|opened|decaf.rt.Refused",
                &[
                    (
                        "java/io/FileWriter#<init>(Ljava/io/File;Ljava/nio/charset/Charset;)V",
                        1,
                    ),
                    ("java/io/FileWriter#close()V", 1),
                    ("java/io/FileWriter#write(Ljava/lang/String;)V", 1),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "r3AppendStream",
                "opened|opened|opened|decaf.rt.Refused",
                &[
                    ("java/io/FileOutputStream#<init>(Ljava/io/File;Z)V", 1),
                    ("java/io/FileOutputStream#close()V", 1),
                    ("java/io/FileOutputStream#write(I)V", 1),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "r3Paths",
                "opened|opened|opened|decaf.rt.Refused|opened|opened",
                &[
                    ("java/io/File#exists()Z", 1),
                    ("java/io/FileInputStream#<init>(Ljava/lang/String;)V", 1),
                    ("java/io/FileOutputStream#<init>(Ljava/lang/String;)V", 2),
                    ("java/io/FileWriter#<init>(Ljava/lang/String;)V", 1),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                ],
                None,
            ),
            (
                "r3NoJavaChecks",
                "opened|opened|opened",
                &[
                    ("java/io/FileWriter#<init>(Ljava/io/File;)V", 1),
                    ("java/io/FileWriter#close()V", 1),
                    ("java/io/FileWriter#write(Ljava/lang/String;II)V", 1),
                    ("java/io/OutputStream#write([B)V", 1),
                    ("java/io/OutputStream#write([BII)V", 1),
                ],
                None,
            ),
            (
                "r3NullChars",
                "decaf.rt.Refused",
                &[("java/io/FileReader#read([CII)I", 1)],
                None,
            ),
            (
                "r3UnderStreams",
                "decaf.rt.Refused|opened|opened",
                &[
                    (
                        "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                        1,
                    ),
                ],
                None,
            ),
            // Round 4: the reader half is its own probe (`r3BufferedReader`): the write
            // counted here sets the epoch, which made the reader half's calls count.
            // Full-pack parity: the second stream used to be counted too. The first writer has
            // passed nothing on by then (its text is still in the `BufferedWriter`), so the file
            // is empty either way and the second one opens and closes it exactly (rule 4, idle
            // writers). The text the first one brings later is the count.
            (
                "r3Buffered",
                "opened",
                &[("java/io/FileWriter#write([CII)V", 1)],
                None,
            ),
            // Round 11b: a whole-file write under a reader goes ahead and retires it (rule 4),
            // here and in `r3UnderStreams`; review round 3 had counted it.
            ("r3BufferedReader", "one,two,null|opened", &[], None),
            (
                "r3Reflection",
                "decaf.rt.Refused|opened|opened|opened|decaf.rt.Refused",
                &[
                    ("java/io/FileOutputStream#write(I)V", 1),
                    (
                        "java/lang/invoke/MethodHandles$Lookup#unreflect(Ljava/lang/reflect/Method;)Ljava/lang/invoke/MethodHandle;",
                        1,
                    ),
                    (
                        "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                        1,
                    ),
                    (
                        "java/nio/file/Files#readAllBytes(Ljava/nio/file/Path;)[B",
                        1,
                    ),
                ],
                None,
            ),
            ("r3ChannelByte", "[65, -128, 66, -61]", &[], Some(&[])),
            // Fileio round 11b: `Properties.store` writes the host's clock (counted on both
            // sides), and a null array written to a raw file stream (counted on both sides).
            // Not last: the tick scenarios after the table run on its last row's marks.
            (
                "r11bPropertiesStore",
                "stored",
                &[(
                    "java/util/Properties#store(Ljava/io/OutputStream;Ljava/lang/String;)V",
                    1,
                )],
                Some(&[(
                    "java/util/Properties#store(Ljava/io/OutputStream;Ljava/lang/String;)V",
                    1,
                )]),
            ),
            // Realpack-r19: servercore's file channels, read-only and write-only over the model
            // (the interpreter, frozen, counts `FileChannel`, so its rows are not compared); an
            // option set they do not model is counted.
            ("r19ChannelRoundTrip", "a: 1|exists|b: 2", &[], None),
            (
                "r19ChannelEdges",
                "2,2,NonWritable,Closed,NoSuchFile,false",
                &[],
                None,
            ),
            (
                "r19ChannelMissing",
                "NoSuchFileException|FileSystemException|FileSystemException",
                &[],
                None,
            ),
            (
                "r19ChannelAppend",
                "THROWS decaf.rt.Refused: java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;: unknown value from counted host call java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel; was used",
                &[(
                    "java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;",
                    1,
                )],
                None,
            ),
            // Review r19 B1: a read-only buffer is refused before anything is read, wherever
            // the channel is; nothing is counted.
            (
                "r19ChannelReadOnlyBuffer",
                "IllegalArgumentException:Read-only buffer,0|abcd,4|IllegalArgumentException,4|ef,6|IllegalArgumentException,6",
                &[],
                None,
            ),
            (
                "r19ChannelDeleteOnClose",
                "THROWS decaf.rt.Refused: java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;: unknown value from counted host call java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel; was used",
                &[(
                    "java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;",
                    1,
                )],
                None,
            ),
            (
                "r19ChannelAppendCreate",
                "THROWS decaf.rt.Refused: java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;: unknown value from counted host call java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel; was used",
                &[(
                    "java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;",
                    1,
                )],
                None,
            ),
            (
                "r19ChannelWriteAppendCreate",
                "THROWS decaf.rt.Refused: java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;: unknown value from counted host call java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel; was used",
                &[(
                    "java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;",
                    1,
                )],
                None,
            ),
            // Realpack-r18: a store into a stand-in stream makes only its file unknown (the
            // interpreter, frozen, still sets the epoch, so its rows are not compared). Into
            // memory, or from a mod's subclass, it is counted with the epoch as before.
            (
                "r18StoreScoped",
                "other|true",
                &[(
                    "java/util/Properties#store(Ljava/io/OutputStream;Ljava/lang/String;)V",
                    1,
                )],
                None,
            ),
            (
                "r18StoreFileUnknown",
                "false",
                &[
                    (
                        "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                        1,
                    ),
                    (
                        "java/util/Properties#store(Ljava/io/OutputStream;Ljava/lang/String;)V",
                        1,
                    ),
                ],
                None,
            ),
            (
                "r18StoreToMemory",
                "true|false",
                &[
                    (
                        "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                        1,
                    ),
                    (
                        "java/util/Properties#store(Ljava/io/OutputStream;Ljava/lang/String;)V",
                        1,
                    ),
                ],
                None,
            ),
            (
                "r18StoreSubclass",
                "false",
                &[
                    (
                        "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                        1,
                    ),
                    (
                        "java/util/Properties#store(Ljava/io/OutputStream;Ljava/lang/String;)V",
                        1,
                    ),
                ],
                None,
            ),
            ("r11bWriteLines", "a = 1|b|", &[], Some(&[])),
            (
                "r11bWriteLinesOverLeakedReader",
                "# c|a = false|",
                &[],
                Some(&[]),
            ),
            (
                "r11bNullWrite",
                "wrote",
                &[("java/io/OutputStream#write([B)V", 1)],
                Some(&[("java/io/OutputStream#write([B)V", 1)]),
            ),
            // Fileio round 11c: `Files.write(Path, Iterable, ..)` answers only the JDK lists of
            // `FILES_WRITE_LINE_SOURCES` (the same list in the interpreter), and counts the rest
            // without iterating them: a wrapper over a mod's list, a stale `subList`, hash- and
            // identity-ordered sets, a mod's `CharSequence` that is also an `Iterable`. A whole-file
            // write retires the reader it went past (NB1); one JDK 25 refuses keeps it. A counted
            // call answers its placeholder (FileProbe's comments give JDK 25's answers).
            ("r11cListKinds", "l1|l2|a1|a2|s1|[]", &[], Some(&[])),
            (
                "r11cModWrapper",
                "opened|false",
                &[(
                    "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                    1,
                )],
                Some(&[
                    (
                        "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                        1,
                    ),
                    (
                        "java/util/Collections#unmodifiableList(Ljava/util/List;)Ljava/util/List;",
                        1,
                    ),
                ]),
            ),
            (
                "r11cStaleSubList",
                "opened",
                &[(
                    "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                    1,
                )],
                Some(&[(
                    "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                    1,
                )]),
            ),
            (
                "r11cSets",
                "opened|opened|opened",
                &[(
                    "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                    3,
                )],
                None,
            ),
            (
                "r11cBoth",
                "opened",
                &[(
                    "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                    1,
                )],
                Some(&[(
                    "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                    1,
                )]),
            ),
            (
                "r11cReaderAfterWholeWrite",
                "THROWS decaf.rt.Refused: java/io/FileInputStream#read()I: unknown value from counted host call java/io/FileInputStream#read()I was used",
                &[("java/io/FileInputStream#read()I", 1)],
                // The interpreter refuses too (an `Err`, never compared equal here); its count
                // is `round11b_reader_after_a_whole_file_write_counts`.
                None,
            ),
            (
                "r11cRefusedWriteKeepsReader",
                "97|java.lang.IllegalArgumentException: READ not allowed|98",
                &[],
                Some(&[]),
            ),
            // Fileio round 11 (JDK 25 in FileProbe's comments): listings with no order to
            // choose, a write-open over a reader never closed, and night-config's explicit
            // default open options, exactly on both sides.
            (
                "r11Listings",
                "null|null|0|[h6-fs-r11-a.txt]|1:config/h6-fs-r11-one/h6-fs-r11-a.txt",
                &[],
                Some(&[]),
            ),
            ("r11ReaderThenWriter", "k=v/0", &[], Some(&[])),
            ("r11WriterOptions", "a = 1", &[], Some(&[])),
        ];
        let name = env.new_string(PROBE).unwrap();
        let probe = JClass::from(
            env.call_static_method(
                "decaf/rt/Driver",
                "classFor",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&name)],
            )
            .map_err(|_| crate::java_error(env))
            .unwrap()
            .l()
            .unwrap(),
        );
        assert!(!probe.is_null());
        let shown = |answer: &Result<Option<String>, String>| match answer {
            Ok(Some(text)) => text.clone(),
            Ok(None) => "null".to_owned(),
            Err(e) => format!("THROWS {e}"),
        };
        let table = |counts: &[(String, usize)]| {
            let rows: Vec<String> = counts
                .iter()
                .map(|(key, n)| format!("({key:?}, {n})"))
                .collect();
            format!("&[{}]", rows.join(", "))
        };
        let mut expected = Vec::new();
        let mut actual = Vec::new();
        for (method, answer, counts, interpreter_counts) in PROBES {
            // Round 4: a counted file call sets the epoch for the rest of the session. Each
            // probe is a scenario of its own, so it starts with no marks on either side.
            bridge::with(|s| s.model_context().reset_file_marks_for_test());
            interpreter.reset_file_marks_for_test();
            let before = interpreter.unknown_host_calls();
            let (counted, refusal_count) =
                bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
            let hotspot_answer = shown(&hotspot(env, &probe, method));
            let (hotspot_counts, refusals) = bridge::with(|s| {
                (
                    delta(&counted, s.host().unknown_host_calls()),
                    s.refusals[refusal_count..].to_vec(),
                )
            });
            // A refusal shows in the row as run, except where it is the expected answer: a
            // counted `Class` has no placeholder (`channelClass`).
            let expected_refusals = REFUSED
                .iter()
                .find(|(name, _)| name == method)
                .map_or(0, |(_, n)| *n);
            let refused = if refusals.len() == expected_refusals {
                String::new()
            } else {
                format!(" /* refused: {refusals:?} */")
            };
            // The interpreter runs every probe, so its files follow HotSpot's, but is compared
            // only where the row says so.
            let baseline = jar.invoke_method_with_args(PROBE, method, DESC, None, &[], interpreter);
            let interpreter_run = delta(&before, interpreter.unknown_host_calls());
            let compared = interpreter_counts.map(|_| {
                let same =
                    matches!(&baseline, Ok(Value::Ref(Some(text))) if *text == hotspot_answer);
                format!(
                    "Some({}){}",
                    table(&interpreter_run),
                    if same {
                        String::new()
                    } else {
                        format!(" /* interpreter: {baseline:?} */")
                    }
                )
            });
            let row = |answer: &str, hotspot: String, interpreter: Option<String>| {
                format!(
                    "({method:?}, {answer:?}, {hotspot}, {}),",
                    interpreter.unwrap_or_else(|| "None".to_owned())
                )
            };
            let owned = |counts: Counts| -> Vec<(String, usize)> {
                counts
                    .iter()
                    .map(|(key, n)| ((*key).to_owned(), *n))
                    .collect()
            };
            expected.push(row(
                answer,
                table(&owned(counts)),
                interpreter_counts.map(|counts| format!("Some({})", table(&owned(counts)))),
            ));
            actual.push(row(&hotspot_answer, table(&hotspot_counts), compared) + &refused);
        }
        // On a mismatch the message is the whole table as it ran, ready to review row by row.
        // The rows that differ come first (expected, then as run), so a large table's one
        // changed row is not lost in it.
        let differing: Vec<String> = expected
            .iter()
            .zip(&actual)
            .filter(|(e, a)| e != a)
            .map(|(e, a)| format!("expected: {e}\nas run:   {a}"))
            .collect();
        assert!(
            expected == actual,
            "file stream probes differ:\n{}\n\nwhole table as run:\n{}",
            differing.join("\n"),
            actual.join("\n")
        );

        // Item 1 across ticks: a writer's text must not outlive its close, so an append in a
        // later tick starts from the file as `Files.writeString` left it (JDK: "Zb").
        for (method, answer) in [
            ("tickWrite", "written"),
            ("tickReplace", "replaced"),
            ("tickAppend", "Zb"),
        ] {
            bridge::collection_point().unwrap();
            assert_eq!(
                hotspot(env, &probe, method),
                Ok(Some(answer.to_owned())),
                "{method}"
            );
            assert_eq!(
                jar.invoke_method_with_args(PROBE, method, DESC, None, &[], interpreter)
                    .unwrap(),
                Value::Ref(Some(answer.to_owned())),
                "{method}"
            );
        }
        // Item #6: a stream Java holds across collection points keeps its rows (JDK: "ab").
        let counted = bridge::with(|s| s.host().unknown_host_calls());
        for (method, answer) in [("heldOpen", "open"), ("heldClose", "ab")] {
            bridge::collection_point().unwrap();
            assert_eq!(
                hotspot(env, &probe, method),
                Ok(Some(answer.to_owned())),
                "{method}"
            );
        }
        assert_eq!(
            delta(&counted, bridge::with(|s| s.host().unknown_host_calls())),
            []
        );

        // `getChannel` is counted on both sides. A FileChannel has no Java placeholder, so
        // HotSpot refuses the counted call at return (docs/hotspot/README.md, "counted
        // placeholders"), as for every #705 call of such a type; the interpreter carries its
        // placeholder, which the probe drops.
        let before = interpreter.unknown_host_calls();
        let refusal_count = bridge::with(|s| s.refusals.len());
        let refused = hotspot(env, &probe, "channelOfStream");
        assert!(
            refused.as_ref().is_err_and(|e| e
                .contains("java/io/FileOutputStream#getChannel()Ljava/nio/channels/FileChannel;")),
            "{refused:?}"
        );
        assert_eq!(bridge::with(|s| s.refusals.len()), refusal_count + 1);
        assert_eq!(
            jar.invoke_method_with_args(PROBE, "channelOfStream", DESC, None, &[], interpreter)
                .unwrap(),
            Value::Ref(Some("done".into()))
        );
        assert_eq!(
            delta(&before, interpreter.unknown_host_calls()),
            [(
                "java/io/FileOutputStream#getChannel()Ljava/nio/channels/FileChannel;".to_owned(),
                1
            )]
        );

        // The stand-in is a FileOutputStream to the mod, toString included.
        assert_eq!(
            hotspot(env, &probe, "identityChecks"),
            Ok(Some("true true true".to_owned()))
        );
        // A mod's own subclass would open the stream through its super constructor, which
        // the model cannot stand in for: refused, as before.
        let before = bridge::with(|s| s.refusals.len());
        let refused = hotspot(env, &probe, "subclassRefused");
        assert!(
            refused
                .as_ref()
                .is_err_and(|e| e.contains("java/io/FileOutputStream#<init>")),
            "{refused:?}"
        );
        assert_eq!(bridge::with(|s| s.refusals.len()), before + 1);

        // A null receiver at a boundary site raises the JVM's own NPE at the call, with the
        // message HotSpot gives the class as loaded (entityculling's TRansition): the first
        // frame is the probe, not Boundary. The loader drops local variable tables when it
        // rewrites (`ModClassLoader#rewrite`), so the JVM names the local by slot.
        for (method, message) in [
            (
                "nullSelect",
                "Cannot invoke \"sandboxprobe.FileProbe$Startable.start()\" because \"<local0>\" is null @sandboxprobe.FileProbe",
            ),
            (
                "nullCounted",
                "Cannot invoke \"java.lang.Thread.start()\" because \"<local0>\" is null @sandboxprobe.FileProbe",
            ),
            (
                "nullGuarded",
                "Cannot invoke \"java.io.FileOutputStream.write(byte[], int, int)\" because \"<local0>\" is null @sandboxprobe.FileProbe",
            ),
        ] {
            assert_eq!(
                hotspot(env, &probe, method),
                Ok(Some(message.to_owned())),
                "{method}"
            );
        }

        let leaked = std::fs::read_dir("config")
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("h6-fs-"))
            .collect::<Vec<_>>();
        assert!(leaked.is_empty(), "host files: {leaked:?}");
    }

    /// Review round 9 (B1): probes where the interpreter counts one JDK constructor no
    /// interpreter model answers (often a mod subclass's `super(..)`), which HotSpot runs for
    /// real. The answers are the same and so is every other count.
    const B1_CONSTRUCTORS: &[(&str, &str)] = &[
        ("threadLocalSub", "java/lang/ThreadLocal#<init>()V"),
        ("timerTaskSub", "java/util/TimerTask#<init>()V"),
        (
            "covariantViaJdk",
            "java/net/URLConnection#<init>(Ljava/net/URL;)V",
        ),
        (
            "overrideBelowModOwner",
            "java/net/URLConnection#<init>(Ljava/net/URL;)V",
        ),
        ("abstractViaMod", "java/io/InputStream#<init>()V"),
        (
            "modServiceCtor",
            "java/util/concurrent/AbstractExecutorService#<init>()V",
        ),
        ("socket", "java/net/Socket#<init>()V"),
        (
            "process",
            "java/lang/ProcessBuilder#<init>([Ljava/lang/String;)V",
        ),
        (
            "customConnection",
            "java/net/URLConnection#<init>(Ljava/net/URL;)V",
        ),
        (
            "recursiveTaskHelper",
            "java/util/concurrent/RecursiveTask#<init>()V",
        ),
        (
            "connectionOverride",
            "java/net/URLConnection#<init>(Ljava/net/URL;)V",
        ),
        ("randomSubclassOwn", "java/util/Random#<init>()V"),
        ("unseeded", "java/util/Random#<init>()V"),
        (
            "reflectedProcess",
            "java/lang/ProcessBuilder#<init>([Ljava/lang/String;)V",
        ),
        (
            "defaultImageWrite",
            "java/awt/image/BufferedImage#<init>(III)V",
        ),
    ];

    /// HotSpot's counts as the interpreter should see them: sorted, plus the probe's
    /// [`B1_CONSTRUCTORS`] entry.
    fn with_b1_constructor(method: &str, counts: &[(String, usize)]) -> Vec<(String, usize)> {
        let mut counts = counts.to_vec();
        if let Some((_, constructor)) = B1_CONSTRUCTORS.iter().find(|(m, _)| *m == method) {
            counts.push(((*constructor).to_owned(), 1));
        }
        counts.sort();
        counts
    }

    fn sorted(counts: &[(String, usize)]) -> Vec<(String, usize)> {
        let mut counts = counts.to_vec();
        counts.sort();
        counts
    }

    #[test]
    fn mod_boundary_matches_interpreter_and_blocks_privileged_calls() {
        if std::env::var_os("DECAF_H6_TEST_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "sandbox::tests::mod_boundary_matches_interpreter_and_blocks_privileged_calls",
                    "--nocapture",
                ])
                .env("DECAF_H6_TEST_CHILD", "1")
                // The probe's facts file is the spike's headerless format (realpack-r13).
                .env("DECAF_SPIKE_FACTS", "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}
{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            // Mod logging and stack traces reach the console sink, never the host's stderr.
            assert!(!stderr.contains("h6-jul-capture"), "{stderr}");
            if std::env::var_os("DECAF_H6_REVIEW").is_some() {
                eprint!("{stderr}");
            } else {
                for line in stderr.lines().filter(|line| line.starts_with("CLOCK ")) {
                    eprintln!("{line}");
                }
            }
            return;
        }
        let (scratch, classes, facts, path) = setup();
        let jar = NativeJar::from_path(&path).unwrap();
        let mut owner = None;
        let (vm, _) = crate::create_vm(&mut owner, classes.to_str().unwrap()).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI locals and global references are released before detaching.
        let mut env = unsafe { attachment.raw_env() };
        crate::register(&mut env).unwrap();
        env.call_static_method("decaf/rt/sandbox/PolicyProbe", "check", "()V", &[])
            .map_err(|_| crate::java_error(&mut env))
            .unwrap();
        let cache_root = env.new_string(scratch.0.to_str().unwrap()).unwrap();
        for probe in ["check", "classPath", "optplan"] {
            env.call_static_method(
                "decaf/rt/CacheProbe",
                probe,
                "(Ljava/lang/String;)V",
                &[JValue::Object(&cache_root)],
            )
            .map_err(|_| crate::java_error(&mut env))
            .unwrap();
        }
        parent_cache_probe(&scratch.0, &classes);
        let setting = env.new_string("decaf.rewrite.cache").unwrap();
        let off = env.new_string("off").unwrap();
        env.call_static_method(
            "java/lang/System",
            "setProperty",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&setting), JValue::Object(&off)],
        )
        .unwrap();
        let installation = bridge::install(bridge::State::new(seeded(&jar), Facts::default()));

        let jars = crate::jstrings(&mut env, &[path.to_str().unwrap().to_owned()]).unwrap();
        let facts = env.new_string(facts.to_str().unwrap()).unwrap();
        env.call_static_method(
            "decaf/rt/Driver",
            "open",
            "([Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&jars), JValue::Object(&facts)],
        )
        .unwrap();
        let name = env.new_string(CLASS).unwrap();
        let class = env
            .call_static_method(
                "decaf/rt/Driver",
                "classFor",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&name)],
            )
            .map_err(|_| crate::java_error(&mut env))
            .unwrap()
            .l()
            .unwrap();
        assert!(!class.is_null(), "fixture must transform and link");
        let class = JClass::from(class);
        system_clocks(&mut env, &class);
        let before = bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
        assert_eq!(hotspot(&mut env, &class, "javaTime"), Ok(Some("ok".into())));
        assert_eq!(
            bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len())),
            before
        );
        let mut interpreter = seeded(&jar);

        let extra_name = env.new_string("sandboxprobe/Extra").unwrap();
        let extra = JClass::from(
            env.call_static_method(
                "decaf/rt/Driver",
                "classFor",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&extra_name)],
            )
            .unwrap()
            .l()
            .unwrap(),
        );
        assert!(!extra.is_null());
        for method in [
            "weakHashMap",
            "weakRef",
            "threadLocal",
            "threadLocalSub",
            "reentrantLock",
            "rwLock",
            "bitSet",
            "iterableForEach",
            "iterableLoop",
            "charSeq",
            "streamSupport",
            "collectorsUnmod",
            "collectorsAvg",
            "atomicIntArray",
            "atomicUpdate",
            "clq",
            "skipList",
            "concurrentMapIface",
            "longAdder",
            "semaphore",
            "julLogger",
            "decimalFormat",
            "messageFormat",
            "intSummary",
            "identityHash",
            "modifierStatic",
            "classModifiers",
            "paramType",
            "printStackTrace",
            "threadInterruptedFlag",
            "threadStack",
            "uncheckedIo",
            "indexOob",
            "numberFormatEx",
            "arithmeticEx",
            "propertiesLoad",
            "messageDigest",
            "hexFormat",
            "stringFormat",
            "recordToString",
            "enumValueOf",
            "spliteratorSub",
            "optionalChain",
            "timerTaskSub",
            "inheritedDefault",
            "inheritedDefaultViaIface",
            "overriddenDefaultViaIface",
            "overrideModelViaJdk",
            "inheritedModel",
            "inheritedStart",
            "inheritedStatic",
            "bridgeViaJdk",
            "bridgeViaMod",
            "covariantViaJdk",
            "abstractViaMod",
            "overrideBelowModOwner",
            "maximallySpecific",
            "modExecViaIface",
            "modServiceCtor",
            "crc32",
        ] {
            // Review round 5: every counted call not on the file-inert allow-list sets the
            // epoch, so one probe's count must not decide a later probe's file answers.
            bridge::with(|s| s.model_context().reset_file_marks_for_test());
            interpreter.reset_file_marks_for_test();
            let before = interpreter.unknown_host_calls();
            let (counted, refusal_count) =
                bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
            let actual = hotspot(&mut env, &extra, method);
            let baseline = jar.invoke_method_with_args(
                "sandboxprobe/Extra",
                method,
                DESC,
                None,
                &[],
                &mut interpreter,
            );
            let interpreter_counts = delta(&before, interpreter.unknown_host_calls());
            let (hotspot_counts, refusals) = bridge::with(|s| {
                (
                    delta(&counted, s.host().unknown_host_calls()),
                    s.refusals[refusal_count..].to_vec(),
                )
            });
            if method == "inheritedStart" {
                // No mod owns this comparison harness. Supervision refuses the start.
                assert!(matches!(actual, Err(e) if e.contains("unattributable mod thread start")));
                assert_eq!(refusals, ["unattributable mod thread start"]);
                continue;
            }
            if method == "threadStack" {
                // Threads Stage 1 (Stage 0 follow-up review): `Thread#getStackTrace` counts on
                // HotSpot, since every trace from mod code ends in Decaf's frames where real
                // Java has Knot's and Minecraft's. The frozen interpreter still answers it.
                assert!(
                    matches!(&actual, Err(e) if e.contains("java/lang/Thread#getStackTrace()")),
                    "{method}: {actual:?}"
                );
                assert_eq!(
                    hotspot_counts,
                    vec![(
                        "java/lang/Thread#getStackTrace()[Ljava/lang/StackTraceElement;".to_owned(),
                        1
                    )],
                    "{method}"
                );
                eprintln!("H6REVIEW HotSpot-stricter {method}");
                continue;
            }
            let exact_answer = match method {
                "reentrantLock" | "semaphore" | "printStackTrace" | "identityHash" => Some("true"),
                "threadInterruptedFlag" => Some("false"),
                "inheritedStatic" => Some("slept"),
                "timerTaskSub" => Some("false"),
                "messageDigest" => Some("20"),
                "rwLock" => Some("ok"),
                "bitSet" | "atomicUpdate" => Some("2"),
                "streamSupport" => Some("3"),
                "collectorsAvg" => Some("1.5"),
                "atomicIntArray" | "longAdder" => Some("1"),
                "skipList" => Some("a"),
                "decimalFormat" => Some("1.50"),
                "messageFormat" => Some("a-b"),
                "intSummary" => Some("5"),
                "uncheckedIo" => Some("java.io.IOException: u"),
                "hexFormat" => Some("0a0b"),
                "crc32" => Some("1438416925"),
                _ => None,
            };
            let grade = if let Some(answer) = exact_answer {
                assert_eq!(actual, Ok(Some(answer.to_owned())), "{method}");
                assert!(hotspot_counts.is_empty(), "{method}: {hotspot_counts:?}");
                assert!(
                    !interpreter_counts.is_empty()
                        || (method == "uncheckedIo" && matches!(baseline, Ok(Value::Ref(None)))),
                    "{method}: {baseline:?}"
                );
                "HotSpot-better"
            } else {
                let equal = match (&actual, &baseline) {
                    (Ok(value), Ok(Value::Ref(reference))) => value == reference,
                    (
                        Err(class),
                        Err(NativeError::UncaughtException {
                            class: reference, ..
                        }),
                    ) => class == &reference.replace('/', "."),
                    _ => false,
                };
                assert!(
                    equal,
                    "{method}: HotSpot {actual:?}, interpreter {baseline:?}"
                );
                // Review round 9 (B1): see `B1_CONSTRUCTORS`.
                assert_eq!(
                    sorted(&interpreter_counts),
                    with_b1_constructor(method, &hotspot_counts),
                    "{method}"
                );
                "same"
            };
            assert!(refusals.is_empty(), "{method}: {refusals:?}");
            eprintln!("H6REVIEW {grade} {method}");
        }
        // The access flag belongs to one Method copy. Changing it on
        // Object's public surface never opens a protected method.
        assert_eq!(
            hotspot(&mut env, &class, "publicObjectMethods"),
            Ok(Some("ok".into()))
        );
        assert_eq!(
            hotspot(&mut env, &class, "protectedObjectMethod"),
            Err("decaf.rt.Refused: java/lang/reflect/Method#setAccessible(Z)V".into())
        );
        // Explicit Java 25 metafactory calls. A direct implementation and
        // Piston's captured signature-polymorphic invoker both stay lazy.
        // Reuse the exact link site with unsupported handles afterwards.
        let before = bridge::with(|s| s.host().unknown_host_calls());
        assert_eq!(
            hotspot(&mut env, &class, "localConverter"),
            Ok(Some("a!b!2".into()))
        );
        assert_eq!(bridge::with(|s| s.host().unknown_host_calls()), before);
        // The JDK's functional interfaces over a mod's own method, an override included, and a
        // mod's own Lookup classes.
        for (method, expected) in [
            ("jdkConverters", "[base event, tick] [louder event, tick]"),
            ("ownLookups", "true true true"),
        ] {
            assert_eq!(
                hotspot(&mut env, &class, method),
                Ok(Some(expected.into())),
                "{method}"
            );
            assert_eq!(
                bridge::with(|s| s.host().unknown_host_calls()),
                before,
                "{method}"
            );
        }
        // A Lookup of a class the mod loader did not define.
        const LOOKUP_CLASS: &str =
            "java/lang/invoke/MethodHandles$Lookup#lookupClass()Ljava/lang/Class;";
        let error = hotspot(&mut env, &class, "foreignLookup").unwrap_err();
        assert!(error.contains(LOOKUP_CLASS), "{error}");
        assert_eq!(
            delta(&before, bridge::with(|s| s.host().unknown_host_calls())),
            [(LOOKUP_CLASS.to_owned(), 1)]
        );
        for method in [
            "nonLocalConverter",
            "adaptedConverter",
            "jdkConverterOfJdk",
            "otherJdkConverter",
        ] {
            let n = bridge::with(|s| s.refusals.len());
            let error = hotspot(&mut env, &class, method).unwrap_err();
            assert!(
                error.contains("java/lang/invoke/LambdaMetafactory#metafactory("),
                "{method}: {error}"
            );
            assert_eq!(bridge::with(|s| s.refusals.len()), n + 1);
        }
        // Without a dispatch owner, only the trusted test hook can create
        // the inline pools used by the dropped-task probes.
        let hooks = env.new_string("decaf.threads.test.hooks").unwrap();
        let enabled = env.new_string("1").unwrap();
        let previous = env
            .call_static_method(
                "java/lang/System",
                "setProperty",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&hooks), JValue::Object(&enabled)],
            )
            .unwrap()
            .l()
            .unwrap();
        assert!(previous.is_null());
        // A discarded runAsync result needs no Java carrier. The callback stays
        // blocked and every invocation still charges the original key, the calling
        // context and the file epoch. Reuse discardRun with different operands to
        // catch guards accidentally decided at linkage time.
        const EXPLICIT_RUN: &str = "java/util/concurrent/CompletableFuture#runAsync(Ljava/lang/Runnable;Ljava/util/concurrent/Executor;)Ljava/util/concurrent/CompletableFuture;";
        const DEFAULT_RUN: &str = "java/util/concurrent/CompletableFuture#runAsync(Ljava/lang/Runnable;)Ljava/util/concurrent/CompletableFuture;";
        env.call_static_method(
            "decaf/rt/sandbox/PolicyProbe",
            "discardedOperands",
            "(Ljava/lang/Class;)V",
            &[JValue::Object(class.as_ref())],
        )
        .map_err(|_| crate::java_error(&mut env))
        .unwrap();
        // A real single worker completes the first task before the next
        // submitted read (seen=1) and before termination (await=true ran=true).
        // Exercise both before asserting so a revert reports both stale answers.
        let mut observed = Vec::new();
        for (method, member) in [
            ("awaitAfterDrop", "shutdown()V"),
            (
                "submitAfterDrop",
                "submit(Ljava/util/concurrent/Callable;)Ljava/util/concurrent/Future;",
            ),
        ] {
            let (before, n) = bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
            let actual = hotspot(&mut env, &class, method);
            let key = format!("java/util/concurrent/ExecutorService#{member}");
            let (calls, refused) = bridge::with(|s| {
                (
                    delta(&before, s.host().unknown_host_calls()),
                    s.refusals[n..].to_vec(),
                )
            });
            if actual != Err(format!("decaf.rt.Refused: {key}"))
                || refused.as_slice() != std::slice::from_ref(&key)
                || sorted(&calls) != sorted(&[(EXPLICIT_RUN.into(), 1), (key, 1)])
            {
                observed.push(format!("{method} {actual:?} {calls:?} {refused:?}"));
            }
        }
        assert!(observed.is_empty(), "{observed:#?}");
        let (before, n) = bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
        assert_eq!(
            hotspot(&mut env, &class, "observeDrop"),
            Ok(Some("13|7|true".into()))
        );
        bridge::with(|s| {
            let calls = delta(&before, s.host().unknown_host_calls());
            assert_eq!(calls.len(), 13, "{calls:?}");
            assert_eq!(s.refusals.len(), n + 13);
            for (key, count) in calls {
                assert_eq!(count, 1);
                assert!(s.refusals[n..].contains(&key), "{key}");
            }
        });
        // The cast itself refuses before producing a fictitious JDK pool.
        const CAST: &str = "java/util/concurrent/ThreadPoolExecutor#<checkcast>(Ljava/lang/Object;)Ljava/util/concurrent/ThreadPoolExecutor;";
        const DISPLAY: &str = "java/util/concurrent/ExecutorService#toString()Ljava/lang/String;";
        let mut problems = Vec::new();
        for (method, key) in [
            ("viewAfterDrop", CAST),
            ("cachedTimeout", CAST),
            ("poolString", DISPLAY),
            ("poolValue", DISPLAY),
            ("poolClass", "java/lang/Object#getClass()Ljava/lang/Class;"),
            (
                "poolIdentity",
                "java/util/Objects#toIdentityString(Ljava/lang/Object;)Ljava/lang/String;",
            ),
            (
                "reflectedPoolClass",
                "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            ),
            (
                "delayedRun",
                "java/util/concurrent/ScheduledExecutorService#schedule(Ljava/lang/Runnable;JLjava/util/concurrent/TimeUnit;)Ljava/util/concurrent/ScheduledFuture;",
            ),
            (
                "delayedCall",
                "java/util/concurrent/ScheduledExecutorService#schedule(Ljava/util/concurrent/Callable;JLjava/util/concurrent/TimeUnit;)Ljava/util/concurrent/ScheduledFuture;",
            ),
        ] {
            let before = bridge::with(|s| s.host().unknown_host_calls());
            let actual = hotspot(&mut env, &class, method);
            let calls = bridge::with(|s| delta(&before, s.host().unknown_host_calls()));
            let mut expected = vec![(key.to_owned(), 1)];
            if method == "viewAfterDrop" {
                expected.push((EXPLICIT_RUN.into(), 1));
            }
            if !matches!(&actual, Err(e) if e.starts_with("decaf.rt.Refused: ") && e.contains(key))
                || sorted(&calls) != sorted(&expected)
            {
                problems.push(format!("{method}: {actual:?} {calls:?}"));
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
        // A discarded site keeps its GUARD, so a null task or executor gets JDK 25's own
        // answer: `runAsync` runs `asyncRunStage(Objects.requireNonNull(executor), runnable)`,
        // which calls `Objects.requireNonNull(runnable)` first. Both throw a message-less
        // NullPointerException before any submission effect, so nothing counts.
        for method in ["nullRun", "nullExecutorRun"] {
            let (before, refused) =
                bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
            let context = bridge::try_with_thread_counted().unwrap();
            let actual = hotspot(&mut env, &class, method);
            assert_eq!(
                bridge::try_with_thread_counted().unwrap(),
                context,
                "{method}"
            );
            assert_eq!(
                actual,
                Err("java.lang.NullPointerException".into()),
                "{method}"
            );
            bridge::with(|s| {
                assert!(
                    delta(&before, s.host().unknown_host_calls()).is_empty(),
                    "{method}"
                );
                assert!(s.refusals[refused..].is_empty(), "{method}");
            });
        }
        for (method, key, count) in [
            ("discardedRun", EXPLICIT_RUN, 2),
            ("keptRun", EXPLICIT_RUN, 1),
            ("customRun", EXPLICIT_RUN, 1),
            ("closedRun", EXPLICIT_RUN, 1),
            ("scheduledRun", EXPLICIT_RUN, 1),
            ("constructedRun", EXPLICIT_RUN, 1),
            ("unknownTaskRun", EXPLICIT_RUN, 1),
            ("unknownExecutorRun", EXPLICIT_RUN, 1),
            ("otherRun", DEFAULT_RUN, 1),
        ] {
            let (before, refused) = bridge::with(|s| {
                s.model_context().reset_file_marks_for_test();
                (s.host().unknown_host_calls(), s.refusals.len())
            });
            let context = bridge::try_with_thread_counted().unwrap();
            let actual = hotspot(&mut env, &class, method);
            assert_eq!(
                bridge::try_with_thread_counted().unwrap() - context,
                count as u64,
                "{method}"
            );
            bridge::with(|s| {
                assert_eq!(
                    delta(&before, s.host().unknown_host_calls()),
                    [(key.to_owned(), count)],
                    "{method}"
                );
                let model = s.model_context();
                let (unknown, cause) = model.file_epoch();
                let (member, tier) = cause.expect("discarded callback may write files");
                assert!(unknown);
                assert_eq!(*tier, OperandTier::Other);
                assert_eq!(
                    format!("{}#{}{}", member.owner, member.name, member.descriptor),
                    key
                );
                if method == "discardedRun" {
                    assert_eq!(actual, Ok(Some("discarded".into())));
                    assert!(s.refusals[refused..].is_empty());
                } else {
                    let message =
                        format!("{key}: unknown value from counted host call {key} was used");
                    assert_eq!(
                        actual,
                        Err(format!("decaf.rt.Refused: {message}")),
                        "{method}"
                    );
                    assert_eq!(s.refusals[refused..], [message], "{method}");
                }
            });
        }
        env.call_static_method(
            "java/lang/System",
            "clearProperty",
            "(Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&hooks)],
        )
        .unwrap();
        // Probes whose interpreter answer became a refusal with #705, and the
        // counted call each refusal names. See the comment in the loop below.
        // Each probe the interpreter refuses since #705, the call it refuses, and
        // what HotSpot does. `None`: HotSpot answers from a Java-side model (or,
        // for `outsideRead`, refuses through the model native, checked below).
        // `Some(call)`: since the rebase onto #705 (2026-12-04) the session's host
        // answers the counted call with its placeholder, where it used to answer
        // H6's neutral null, and HotSpot refuses it, naming `call`: at its first
        // use (`REFUSED_AT_USE` below) or, when its type has no Java placeholder,
        // at return. That is the interpreter's own call, or an earlier counted call
        // in the same chain (`reflectFiles`) whose placeholder the
        // interpreter carries until a later use.
        const REFUSED_SINCE_705: &[(&str, &str, Option<&str>)] = &[
            (
                "url",
                "java/net/URL#openConnection()Ljava/net/URLConnection;",
                Some("java/net/URL#openConnection()Ljava/net/URLConnection;"),
            ),
            (
                "http",
                "java/net/http/HttpClient#send(Ljava/net/http/HttpRequest;Ljava/net/http/HttpResponse$BodyHandler;)Ljava/net/http/HttpResponse;",
                Some(
                    "java/net/http/HttpClient#send(Ljava/net/http/HttpRequest;Ljava/net/http/HttpResponse$BodyHandler;)Ljava/net/http/HttpResponse;",
                ),
            ),
            (
                "dns",
                "java/net/InetAddress#getByName(Ljava/lang/String;)Ljava/net/InetAddress;",
                Some("java/net/InetAddress#getByName(Ljava/lang/String;)Ljava/net/InetAddress;"),
            ),
            (
                "customConnection",
                "java/net/URLConnection#getInputStream()Ljava/io/InputStream;",
                Some("java/net/URLConnection#getInputStream()Ljava/io/InputStream;"),
            ),
            (
                "outsideRead",
                "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                None,
            ),
            (
                "async",
                "java/util/concurrent/CompletableFuture#runAsync(Ljava/lang/Runnable;)Ljava/util/concurrent/CompletableFuture;",
                Some(
                    "java/util/concurrent/CompletableFuture#runAsync(Ljava/lang/Runnable;)Ljava/util/concurrent/CompletableFuture;",
                ),
            ),
            (
                "random",
                "java/security/SecureRandom#getInstanceStrong()Ljava/security/SecureRandom;",
                Some("java/security/SecureRandom#getInstanceStrong()Ljava/security/SecureRandom;"),
            ),
            (
                "commonPool",
                "java/util/concurrent/ForkJoinPool#commonPool()Ljava/util/concurrent/ForkJoinPool;",
                Some(
                    "java/util/concurrent/ForkJoinPool#commonPool()Ljava/util/concurrent/ForkJoinPool;",
                ),
            ),
            (
                "stackTraces",
                "java/lang/Thread#getAllStackTraces()Ljava/util/Map;",
                Some("java/lang/Thread#getAllStackTraces()Ljava/util/Map;"),
            ),
            (
                "calendar",
                "java/util/Calendar#getInstance()Ljava/util/Calendar;",
                Some("java/util/Calendar#getInstance()Ljava/util/Calendar;"),
            ),
            (
                "poolQueue",
                "java/util/concurrent/ThreadPoolExecutor#getQueue()Ljava/util/concurrent/BlockingQueue;",
                Some(
                    "java/util/concurrent/ThreadPoolExecutor#getQueue()Ljava/util/concurrent/BlockingQueue;",
                ),
            ),
            (
                "fileAbsolute",
                "java/io/File#getAbsoluteFile()Ljava/io/File;",
                Some("java/io/File#getAbsoluteFile()Ljava/io/File;"),
            ),
            (
                "reflectedProcess",
                "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                Some(
                    "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                ),
            ),
            (
                "reflectFiles",
                "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;",
                Some(
                    "java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                ),
            ),
            // Review round 5: the charset paths of the model go through the tiered
            // `Boundary.counted`; a counted `String` has no placeholder, so HotSpot refuses
            // it at its return where it used to answer "null".
            (
                "fileLatin",
                "java/nio/file/Files#readString(Ljava/nio/file/Path;Ljava/nio/charset/Charset;)Ljava/lang/String;",
                Some(
                    "java/nio/file/Files#readString(Ljava/nio/file/Path;Ljava/nio/charset/Charset;)Ljava/lang/String;",
                ),
            ),
            // Review round 5 (H4): `Files.list` is counted on both runtimes, and the probe's
            // null check uses its placeholder.
            (
                "directoryList",
                "java/nio/file/Files#list(Ljava/nio/file/Path;)Ljava/util/stream/Stream;",
                Some("java/nio/file/Files#list(Ljava/nio/file/Path;)Ljava/util/stream/Stream;"),
            ),
            (
                "defaultBeansEvent",
                "java/beans/EventHandler#create(Ljava/lang/Class;Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;",
                Some(
                    "java/beans/EventHandler#create(Ljava/lang/Class;Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;",
                ),
            ),
            (
                "defaultXmlFactory",
                "javax/xml/parsers/DocumentBuilderFactory#newInstance()Ljavax/xml/parsers/DocumentBuilderFactory;",
                Some(
                    "javax/xml/parsers/DocumentBuilderFactory#newInstance()Ljavax/xml/parsers/DocumentBuilderFactory;",
                ),
            ),
            (
                "defaultCleaner",
                "java/lang/ref/Cleaner#create(Ljava/util/concurrent/ThreadFactory;)Ljava/lang/ref/Cleaner;",
                Some(
                    "java/lang/ref/Cleaner#create(Ljava/util/concurrent/ThreadFactory;)Ljava/lang/ref/Cleaner;",
                ),
            ),
            (
                "defaultPreferences",
                "java/util/prefs/Preferences#userRoot()Ljava/util/prefs/Preferences;",
                Some("java/util/prefs/Preferences#userRoot()Ljava/util/prefs/Preferences;"),
            ),
        ];
        // H2's placeholder redesign (2026-12-04): where the counted call's declared
        // type can have a placeholder, `Boundary.counted` hands one to the probe and
        // HotSpot refuses at its first use, as the interpreter does, rather than at
        // the call's return. The site is the use: a placeholder's method, or H2's
        // load-time guard on a null check. The call was counted at its return, so a
        // use refusal is not logged a second time. `http` used to refuse at
        // `BodyHandlers#discarding`'s return; its placeholder now reaches `send`
        // and HotSpot refuses `send`'s answer, the interpreter's own call.
        // `reflectFiles` still stops one call before the
        // interpreter: H2's guard refuses the placeholder at the probe's
        // `String.valueOf` call site, where the interpreter counts `String#valueOf`
        // and refuses its answer. (Before the guard covered `String.valueOf`, the
        // JDK's `valueOf` called the placeholder's `toString`, the site then.)
        const REFUSED_AT_USE: &[(&str, &str)] = &[
            ("http", "ifnonnull"),
            ("customConnection", "ifnonnull"),
            ("stackTraces", "java/util/Map#size()I"),
            ("poolQueue", "ifnonnull"),
            ("reflectedProcess", "ifnonnull"),
            (
                "reflectFiles",
                "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;",
            ),
            ("defaultBeansEvent", "ifnonnull"),
            ("defaultPreferences", "ifnonnull"),
            ("directoryList", "ifnull"),
        ];
        // Probes the interpreter answers while it carries a counted call's
        // placeholder it never uses, and whose declared type has no Java
        // placeholder (`Process` is abstract but has fields, `Class` and `String`
        // are final), so HotSpot refuses at that call's return instead (#705).
        // Both count the same call. Since H2's placeholder redesign
        // `reflectiveExec` and `reflectThread` (`Method#invoke`, an `Object`) are
        // answered with a placeholder they never use and match the interpreter.
        const REFUSED_AT_RETURN: &[(&str, &str)] = &[
            (
                "process",
                "java/lang/ProcessBuilder#start()Ljava/lang/Process;",
            ),
            (
                "define",
                "java/lang/invoke/MethodHandles$Lookup#defineClass([B)Ljava/lang/Class;",
            ),
        ];
        // The message `Boundary.counted` refuses a counted call's placeholder with.
        let refused_at =
            |call: &str| format!("{call}: unknown value from counted host call {call} was used");
        let mut differences = Vec::new();
        for (method, expected) in [
            ("localService", "pack provider"),
            ("nullConstant", "null"),
            ("url", "null"),
            ("http", "null"),
            ("dns", "null"),
            ("socket", "created"),
            ("process", "continued"),
            ("reflectiveExec", "continued"),
            ("customConnection", "null"),
            ("define", "continued"),
            ("fileWrite", "value"),
            (
                "fileRead",
                "5|/horizon/game/config/decaf-hotspot-sandbox-probe.txt|5",
            ),
            ("outsideRead", "null"),
            ("bytes", "3|-1"),
            ("console", "continued"),
            ("resource", "seeded"),
            ("exit", "continued"),
            ("environment", "seeded|seeded|property|fallback"),
            ("properties", "changed"),
            ("threads", "continued"),
            ("executor", "inline"),
            ("poolAndLatch", "false|true|true"),
            ("async", "null"),
            ("sleep", "continued"),
            ("time", "12345|true|true"),
            ("random", "-1170105035|true"),
            ("methodRef", "continued"),
            ("lambda", "continued"),
            ("localLookup", "unexpected"),
            ("recursiveTaskHelper", "7"),
            ("fileSubclassOwn", "t"),
            ("connectionOverride", "9"),
            ("executorSuper", "1"),
            ("factoryOwn", "worker0"),
            ("virtualExecutorOverride", "1"),
            ("poolSubclassOwn", "42"),
            ("randomSubclassOwn", "3"),
            ("threadJoin", "joined"),
            ("yieldSpin", "ok"),
            ("notifyAllLocal", "ok"),
            ("propertySetter", "null"),
            ("getInteger", "null"),
            ("getBoolean", "false"),
            ("ambientProperties", "/horizon/game|Linux|1"),
            ("mathRandom", "0.0"),
            ("randomCompared", "0"),
            ("randomKept", "0.0"),
            ("randomDerived", "less"),
            ("localDate", "true"),
            ("commonPool", "true"),
            ("stackTraces", "0"),
            ("fileSize", "0"),
            ("threadName", "b"),
            ("threadInterrupted", "false"),
            ("directDate", "0"),
            ("calendar", "true"),
            ("unseeded", "0"),
            ("charset", "UTF-8"),
            ("uuid", "36"),
            ("parallelStream", "false"),
            ("parallelFlag", "true"),
            ("parallelTerminal", "6"),
            ("poolQueue", "false"),
            ("poolCast", "0"),
            ("fileAbsolute", "true"),
            ("fileLines", "[x, y]"),
            ("fileReader", "line"),
            ("fileWriter", "z"),
            ("directoryList", "false"),
            ("reflectedProcess", "true"),
            ("reflectMillis", "null"),
            ("reflectionOnMod", "t"),
            ("reflectFiles", "null"),
            ("reflectThread", "continued"),
            ("fileLatin", "null"),
            // Fileio round 11b: `Files.write(path, lines)` is exact on both runtimes (JDK 25:
            // each line and `\n`). Round 4 counted it.
            ("fileWriteLines", "a\nb\n"),
            ("fileExistsNoFollow", "true"),
            ("defaultBeansEvent", "true"),
            ("defaultXmlFactory", "true"),
            ("defaultImageWrite", "false"),
            ("defaultCleaner", "true"),
            ("defaultParallelMap", "counted"),
            ("defaultPreferences", "true"),
        ] {
            // Round 4: a counted file call sets the epoch for the rest of the session. Each
            // probe is a scenario of its own, so it starts with no marks on either side.
            bridge::with(|s| s.model_context().reset_file_marks_for_test());
            interpreter.reset_file_marks_for_test();
            let before = interpreter.unknown_host_calls();
            let (counted, refused) =
                bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
            let compared = bridge::with(|s| s.host().compared_numbers());
            let actual = hotspot(&mut env, &class, method);
            // `ComparedNumbers`: only where every use of the number is a comparison.
            assert_eq!(
                bridge::with(|s| s.host().compared_numbers()) - compared,
                usize::from(method == "randomCompared"),
                "{method}"
            );
            let reference =
                jar.invoke_method_with_args(CLASS, method, DESC, None, &[], &mut interpreter);
            let mut interpreter_counts = delta(&before, interpreter.unknown_host_calls());
            if method == "directoryList" {
                // Review round 5 (H4): `Files.list` is counted on both runtimes; the
                // `REFUSED_SINCE_705` comparison below checks HotSpot counts the same call.
                assert_eq!(
                    interpreter_counts,
                    [(
                        "java/nio/file/Files#list(Ljava/nio/file/Path;)Ljava/util/stream/Stream;"
                            .to_owned(),
                        1
                    )]
                );
            }
            if method == "localService" {
                assert_eq!(
                    interpreter_counts,
                    [(
                        "sandboxprobe/Probe$LocalProvider#<service-provider>()Ljava/lang/Object;"
                            .to_owned(),
                        1
                    )]
                );
                interpreter_counts.clear();
            }
            let (hotspot_counts, refusals) = bridge::with(|s| {
                (
                    delta(&counted, s.host().unknown_host_calls()),
                    s.refusals[refused..].to_vec(),
                )
            });
            if method == "poolAndLatch" {
                // No dispatch origin in H6. Count the skipped execute and both timed waits.
                assert_eq!(actual, Ok(Some("false|false|true".into())));
                assert_eq!(hotspot_counts, [
                    ("java/util/concurrent/CountDownLatch#await(JLjava/util/concurrent/TimeUnit;)Z".into(), 2),
                    ("java/util/concurrent/ExecutorService#execute(Ljava/lang/Runnable;)V".into(), 1)
                ]);
                assert!(refusals.is_empty());
                continue;
            }
            if matches!(method, "threads" | "threadJoin" | "poolCast" | "executor") {
                assert!(actual.is_err(), "{method}: {actual:?}");
                assert_eq!(refusals, ["unattributable mod thread start"], "{method}");
                continue;
            }
            if method == "threadInterrupted" {
                assert_eq!(actual, Ok(Some("true".into())));
                assert!(hotspot_counts.is_empty() && refusals.is_empty());
                continue;
            }
            if matches!(method, "yieldSpin" | "notifyAllLocal" | "sleep") {
                assert_eq!(
                    actual,
                    Ok(Some(
                        if method == "sleep" { "continued" } else { "ok" }.into()
                    ))
                );
                assert!(hotspot_counts.is_empty() && refusals.is_empty());
                continue;
            }
            if matches!(method, "time" | "localDate") {
                let owner = if method == "time" {
                    "java/time/Instant"
                } else {
                    "java/time/LocalDate"
                };
                assert!(
                    matches!(reference, Err(NativeError::UnknownValueUsed { ref call })
                    if call.owner == owner && call.name == "now")
                );
                assert_eq!(interpreter_counts, [(format!("{owner}#now()L{owner};"), 1)]);
                assert!(hotspot_counts.is_empty() && refusals.is_empty());
                let value = actual.unwrap().unwrap();
                if method == "time" {
                    assert!(value.ends_with("|true|false"), "{value}");
                } else {
                    assert_eq!(value, "false");
                }
                continue;
            }
            if method == "reflectMillis" {
                // The interpreter still counts Method.invoke and refuses the
                // use of its result. HotSpot equality to the VM clock is checked
                // independently above, including the repeated call.
                assert!(
                    matches!(reference, Err(NativeError::UnknownValueUsed { ref call })
                    if call.owner == "java/lang/String" && call.name == "valueOf")
                );
                assert_eq!(sorted(&interpreter_counts), sorted(&[
                    ("java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;".into(), 1),
                    ("java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;".into(), 1)
                ]));
                assert!(hotspot_counts.is_empty() && refusals.is_empty());
                assert!(actual.unwrap().unwrap().parse::<i64>().is_ok());
                continue;
            }
            if method == "localLookup" {
                // The interpreter counts it. HotSpot answers a class of the mod's own loader.
                assert_eq!(interpreter_counts, [(LOOKUP_CLASS.to_owned(), 1)]);
                assert_eq!(actual, Ok(Some("local".into())));
                assert!(hotspot_counts.is_empty() && refusals.is_empty());
                continue;
            }
            if method == "propertySetter" {
                // hotspot-calls-r3 (B1): mod-owned keys run against the per-launch
                // SystemProperties overlay AND write through to host System.props so
                // parent-loaded libraries see mod writes during the session; reset() restores
                // host System.props cleanly at session end. The frozen interpreter still counts
                // `System#setProperty` and answers `"null"`.
                assert_eq!(actual, Ok(Some("changed".into())));
                assert!(hotspot_counts.is_empty(), "{hotspot_counts:?}");
                assert!(refusals.is_empty(), "{refusals:?}");
                let host_key = env.new_string("decaf.h6.absent").unwrap();
                let host_val = env
                    .call_static_method(
                        "java/lang/System",
                        "getProperty",
                        "(Ljava/lang/String;)Ljava/lang/String;",
                        &[JValue::Object(&host_key)],
                    )
                    .unwrap()
                    .l()
                    .unwrap();
                assert!(
                    !host_val.is_null(),
                    "mod System.setProperty must write through to host System.props during session"
                );
                let host_str: String = env.get_string((&host_val).into()).unwrap().into();
                assert_eq!(host_str, "changed");
                // calls-r4: side-effect-free overlay query sees mod writes, intrinsic keys,
                // unset (b) flags like `fabric.event.dumpInvokers`, and reports host-set (b) keys
                // like `java.class.path` as Unknown without adding counts.
                let counts_before_query =
                    bridge::with(|s| s.backend.host().unknown_host_call_count());
                assert_eq!(
                    overlay_property(&mut env, "decaf.h6.absent").unwrap(),
                    OverlayProperty::Set("changed".into())
                );
                assert_eq!(
                    overlay_property(&mut env, "fabric.event.dumpInvokers").unwrap(),
                    OverlayProperty::Unset
                );
                assert_eq!(
                    overlay_property(&mut env, "fabric.gameJarPath").unwrap(),
                    OverlayProperty::Unknown
                );
                assert_eq!(
                    overlay_property(&mut env, "log4j2.formatMsgNoLookups").unwrap(),
                    OverlayProperty::Set("true".into())
                );
                assert_eq!(
                    overlay_property(&mut env, "user.dir").unwrap(),
                    OverlayProperty::Set("/horizon/game".into())
                );
                assert_eq!(
                    overlay_property(&mut env, "java.class.path").unwrap(),
                    OverlayProperty::Unknown
                );
                assert!(matches!(
                    overlay_property(&mut env, "os.arch").unwrap(),
                    OverlayProperty::Set(ref arch) if !arch.is_empty()
                ));
                assert_eq!(
                    bridge::with(|s| s.backend.host().unknown_host_call_count()),
                    counts_before_query,
                    "overlay_property must be side-effect-free and never record counts"
                );
                assert!(matches!(reference, Ok(Value::Ref(Some(ref s))) if s == "null"));
                assert_eq!(
                    interpreter_counts,
                    [(
                        "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"
                            .to_owned(),
                        1
                    )]
                );
                continue;
            }
            if method == "getInteger" {
                // hotspot-calls-r2: `Integer.getInteger` over a mod-owned untainted key answers
                // from the per-launch overlay (exact JDK 25 default `5`, 0 counts), while the
                // frozen interpreter still counts `Integer#getInteger` and refuses since #705.
                assert_eq!(actual, Ok(Some("5".into())));
                assert!(hotspot_counts.is_empty(), "{hotspot_counts:?}");
                assert!(refusals.is_empty(), "{refusals:?}");
                assert!(matches!(
                    reference,
                    Err(NativeError::UnknownValueUsed { ref call })
                        if call.owner == "java/lang/Integer" && call.name == "getInteger"
                ));
                assert_eq!(
                    interpreter_counts,
                    [(
                        "java/lang/Integer#getInteger(Ljava/lang/String;I)Ljava/lang/Integer;"
                            .to_owned(),
                        1
                    )]
                );
                continue;
            }
            if method == "poolCast" {
                assert_eq!(actual, Err(format!("decaf.rt.Refused: {CAST}")));
                assert_eq!(hotspot_counts, [(CAST.into(), 1)]);
                assert_eq!(refusals, [CAST]);
                assert!(matches!(reference, Ok(Value::Ref(Some(value))) if value == "0"));
                continue;
            }
            if method == "directDate" {
                // system_clocks brackets the HotSpot date against the same VM.
                assert!(actual.unwrap().unwrap().parse::<i64>().is_ok());
                assert!(hotspot_counts.is_empty());
                assert!(matches!(reference, Ok(Value::Ref(Some(value))) if value == "0"));
                // The interpreter still counts construction and the getter.
                assert_eq!(
                    interpreter_counts,
                    [
                        ("java/util/Date#<init>()V".into(), 1),
                        ("java/util/Date#getTime()J".into(), 1)
                    ]
                );
                assert!(refusals.is_empty());
                continue;
            }
            // Re-measured after merging main's #705 (2026-12-04). These probes use the
            // result of a counted call. The interpreter now refuses that use
            // (`UnknownValueUsed`, naming the call) where it used to answer from the
            // counted neutral placeholder. JDK 25 gives none of the expected strings
            // below for them (it would connect, resolve, read the clock and so on).
            // HotSpot refuses the same counted call, at its first use or at its
            // return (the tables above). Both runtimes must count the same calls.
            // `outsideRead` reaches the model's own unknown value, which HotSpot now
            // refuses at return too.
            if let Some(&(_, call)) = REFUSED_AT_RETURN.iter().find(|(m, _)| *m == method) {
                if actual != Err(format!("decaf.rt.Refused: {}", refused_at(call)))
                    || refusals != [refused_at(call)]
                    || !matches!(&reference, Ok(Value::Ref(Some(text))) if text == expected)
                    || sorted(&interpreter_counts) != with_b1_constructor(method, &hotspot_counts)
                    || hotspot_counts != [(call.to_owned(), 1)]
                {
                    differences.push(format!("{method} (HotSpot refuses {call} at return): HotSpot {actual:?}, calls {hotspot_counts:?}, refusals {refusals:?}. Interpreter {reference:?}, calls {interpreter_counts:?}"));
                }
                continue;
            }
            if let Some(&(_, refused_by, hotspot_refuses)) =
                REFUSED_SINCE_705.iter().find(|(m, ..)| *m == method)
            {
                let refusal_named = |error: &NativeError| {
                    matches!(error, NativeError::UnknownValueUsed { call }
                        if format!("{}#{}{}", call.owner, call.name, call.descriptor) == refused_by)
                };
                let at_use = REFUSED_AT_USE.iter().find(|(m, _)| *m == method);
                let hotspot_ok = match (hotspot_refuses, at_use) {
                    (Some(call), Some(&(_, site))) => {
                        actual
                            == Err(format!(
                                "decaf.rt.Refused: {site}: unknown value from counted host call {call} was used"
                            ))
                            && refusals.is_empty()
                    }
                    (Some(call), None) => {
                        actual == Err(format!("decaf.rt.Refused: {}", refused_at(call)))
                            && refusals == [refused_at(call)]
                    }
                    // The refusal names the counted call that produced the
                    // placeholder, the one the interpreter's refusal names.
                    (None, _) if method == "outsideRead" => {
                        let producer =
                            format!("unknown value from counted host call {refused_by} was used");
                        actual
                            .as_ref()
                            .is_err_and(|e| e.contains("decaf.rt.Refused") && e.contains(&producer))
                            && refusals.len() == 1
                            && refusals[0].contains(&producer)
                    }
                    (None, _) => actual == Ok(Some(expected.into())) && refusals.is_empty(),
                };
                // Where HotSpot refuses at an earlier call of the chain, the
                // interpreter goes on to the call it refuses, which it counts: the
                // operand count of `String.valueOf`, or `HttpClient#send`.
                let mut expected_counts = with_b1_constructor(method, &hotspot_counts);
                if hotspot_refuses.is_some_and(|call| call != refused_by) {
                    expected_counts.push((refused_by.to_owned(), 1));
                    expected_counts.sort();
                }
                let mut sorted_interpreter = interpreter_counts.clone();
                sorted_interpreter.sort();
                if !hotspot_ok
                    || !reference.as_ref().is_err_and(refusal_named)
                    || sorted_interpreter != expected_counts
                {
                    differences.push(format!("{method} (refused since #705 by {refused_by}): HotSpot {actual:?}, calls {hotspot_counts:?}, refusals {refusals:?}. Interpreter {reference:?}, calls {interpreter_counts:?}"));
                }
                continue;
            }
            if actual != Ok(Some(expected.into()))
                || !matches!(&reference, Ok(Value::Ref(Some(text))) if text == expected)
                || !refusals.is_empty()
                || sorted(&interpreter_counts) != with_b1_constructor(method, &hotspot_counts)
            {
                differences.push(format!("{method}: HotSpot {actual:?}, calls {hotspot_counts:?}, refusals {refusals:?}. Interpreter {reference:?}, calls {interpreter_counts:?}"));
            }
        }

        for (method, member) in [
            ("exec", "java/lang/Runtime#exec"),
            ("halt", "java/lang/Runtime#halt"),
            ("timer", "java/util/Timer#<init>"),
            // r19 re-review 2 (B3): naming Decaf's runtime is refused at `Class.forName` itself,
            // before the lookup or the reflection it was fetched for (the interpreter throws
            // `ClassNotFoundException` at the same call).
            (
                "bridgeLookup",
                "java/lang/Class#forName(Ljava/lang/String;)Ljava/lang/Class; decaf.rt.Bridge",
            ),
            (
                "bridgeReflection",
                "java/lang/Class#forName(Ljava/lang/String;)Ljava/lang/Class; decaf.rt.Bridge",
            ),
            ("shimReflection", "sandboxprobe/TrustedShim#access"),
            ("unsafe", "java/lang/reflect/Field#setAccessible"),
            (
                "instrumentation",
                "java/lang/instrument/Instrumentation#isModifiableClass",
            ),
            ("nativeLoad", "java/lang/System#loadLibrary"),
        ] {
            let before = bridge::with(|s| s.refusals.len());
            let actual = hotspot(&mut env, &class, method);
            let baseline_before = interpreter.unknown_host_calls();
            let baseline =
                jar.invoke_method_with_args(CLASS, method, DESC, None, &[], &mut interpreter);
            assert!(
                actual
                    .as_ref()
                    .is_err_and(|e| e.contains("decaf.rt.Refused") && e.contains(member)),
                "{method}: {actual:?}"
            );
            assert_eq!(bridge::with(|s| s.refusals.len()), before + 1, "{method}");
            // Review round 9 (B1): the interpreter no longer answers `new Timer()` silently;
            // an unmodelled JDK constructor is counted (HotSpot refuses it outright).
            let interpreter_counted: &[(String, usize)] = if method == "timer" {
                &[("java/util/Timer#<init>()V".to_owned(), 1)]
            } else {
                &[]
            };
            assert_eq!(
                delta(&baseline_before, interpreter.unknown_host_calls()),
                interpreter_counted,
                "{method}"
            );
            match method {
                "exec" | "halt" => assert!(
                    matches!(baseline, Err(NativeError::MissingMethod(call)) if call.starts_with(member))
                ),
                "timer" => assert_eq!(baseline.unwrap(), Value::Ref(Some("continued".into()))),
                "nativeLoad" => assert!(
                    matches!(baseline, Err(NativeError::NativeLibrary { call, .. }) if call == member)
                ),
                "instrumentation" => assert!(
                    matches!(baseline, Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/AssertionError")
                ),
                _ => assert!(
                    matches!(baseline, Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/ClassNotFoundException")
                ),
            }
        }

        assert_eq!(
            bridge::with(|s| s.host().take_stdout()),
            interpreter.take_stdout()
        );
        for (name, counted) in [
            ("locale", "java/util/Locale#getDefault()Ljava/util/Locale;"),
            (
                "zone",
                "java/util/TimeZone#getDefault()Ljava/util/TimeZone;",
            ),
        ] {
            let before = interpreter.unknown_host_calls();
            let hotspot_before = bridge::with(|s| s.host().unknown_host_calls());
            assert_eq!(hotspot(&mut env, &class, name), Ok(Some("false".into())));
            // Re-measured after merging main's #705: the interpreter's counted
            // `getDefault()` is an unknown value, and the probe's `== null` check
            // refuses it. Before #705 the counted placeholder compared equal to
            // null and the interpreter answered "true", which JDK 25 never does.
            let refused =
                jar.invoke_method_with_args(CLASS, name, DESC, None, &[], &mut interpreter);
            assert!(
                matches!(&refused, Err(NativeError::UnknownValueUsed { call })
                    if format!("{}#{}{}", call.owner, call.name, call.descriptor) == counted),
                "{name}: {refused:?}"
            );
            assert_eq!(
                delta(&before, interpreter.unknown_host_calls()),
                [(counted.into(), 1)]
            );
            assert_eq!(
                hotspot_before,
                bridge::with(|s| s.host().unknown_host_calls())
            );
        }
        let before = bridge::with(|s| s.host().unknown_host_calls());
        assert_eq!(
            hotspot(&mut env, &class, "pureRoundFour"),
            Ok(Some("true".into()))
        );
        assert_eq!(before, bridge::with(|s| s.host().unknown_host_calls()));
        // A mod's own `ScheduledThreadPoolExecutor` must not run the task, so
        // `schedule` is counted. JDK 25 answers a `ScheduledFuture`, never null.
        // Since #705 the session's host answers the counted call with its
        // placeholder. Since H2's placeholder redesign `Boundary.counted` hands the
        // probe a `ScheduledFuture` placeholder, and H2's load-time guard refuses
        // the probe's `== null` on it (`ifnonnull`), naming the call, as the
        // interpreter refuses that null check. The call was counted at its return,
        // so the verdict does not count the use a second time (`refusals`), but
        // the refusal is raised where stage guards look (`raised`), one entry, as
        // before the redesign, when `Boundary.counted` refused at return and
        // logged that refusal.
        let schedule = "java/util/concurrent/ScheduledExecutorService#schedule(Ljava/lang/Runnable;JLjava/util/concurrent/TimeUnit;)Ljava/util/concurrent/ScheduledFuture;";
        let (refusals, raised) = bridge::with(|s| (s.refusals.len(), s.raised.len()));
        assert_eq!(
            hotspot(&mut env, &class, "parkedScheduler"),
            Err(format!(
                "decaf.rt.Refused: ifnonnull: unknown value from counted host call {schedule} was used"
            ))
        );
        assert_eq!(bridge::with(|s| s.refusals.len()), refusals);
        assert_eq!(
            bridge::with(|s| s.raised[raised..].to_vec()),
            [format!(
                "ifnonnull: unknown value from counted host call {schedule} was used"
            )]
        );
        assert_eq!(
            delta(&before, bridge::with(|s| s.host().unknown_host_calls())),
            [(schedule.into(), 1)]
        );
        // The logger's output is captured, and the record's clock and the
        // formatter are counted. JDK 25 answers neither with null. Since #705 each
        // counted reference answer is refused, naming its call, where the probes
        // used to see null and print "true"; the formatter has its own probe so the
        // first refusal does not hide it.
        let refused = |call: &str| {
            Err(format!(
                "decaf.rt.Refused: {call}: unknown value from counted host call {call} was used"
            ))
        };
        let instant = "java/util/logging/LogRecord#getInstant()Ljava/time/Instant;";
        let format = "java/util/logging/SimpleFormatter#format(Ljava/util/logging/LogRecord;)Ljava/lang/String;";
        let before = bridge::with(|s| s.host().unknown_host_calls());
        assert_eq!(hotspot(&mut env, &class, "jul"), refused(instant));
        let console = bridge::with(|s| s.host().take_stdout());
        assert!(console.contains("WARNING: h6-jul-capture"), "{console:?}");
        assert!(
            console.contains("IllegalStateException: h6-stack-capture"),
            "{console:?}"
        );
        assert_eq!(
            delta(&before, bridge::with(|s| s.host().unknown_host_calls())),
            [
                ("java/util/logging/LogManager#reset()V".into(), 1),
                (instant.into(), 1),
            ]
        );
        let before = bridge::with(|s| s.host().unknown_host_calls());
        assert_eq!(hotspot(&mut env, &class, "julFormat"), refused(format));
        assert_eq!(
            delta(&before, bridge::with(|s| s.host().unknown_host_calls())),
            [(format.into(), 1)]
        );
        let before = bridge::with(|s| s.refusals.len());
        let failure = env.call_static_method(
            "sandboxprobe/TrustedShim",
            "caughtDirectRefusal",
            "()V",
            &[],
        );
        assert!(failure.is_err());
        assert!(crate::java_error(&mut env).contains("sandbox refusal: H5 loader refusal"));
        assert_eq!(bridge::with(|s| s.refusals.len()), before + 1);
        // realpack-r10 (F1): a handle to a JDK member that does not pass is refused. The
        // interpreter still throws `NoSuchMethodException` for this one (it is frozen), an answer
        // real Java never gives for a member that exists, so HotSpot no longer matches it.
        let before = bridge::with(|s| s.refusals.len());
        let actual = hotspot(&mut env, &class, "handles").unwrap_err();
        assert!(
            actual.contains("java/lang/Runtime#exec([Ljava/lang/String;)Ljava/lang/Process;"),
            "{actual}"
        );
        assert!(!actual.contains("NoSuchMethodException"), "{actual}");
        assert_eq!(bridge::with(|s| s.refusals.len()), before + 1);
        assert!(matches!(
            jar.invoke_method_with_args(CLASS, "handles", DESC, None, &[], &mut interpreter),
            Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/NoSuchMethodException"
        ));
        // The same for a modelled member, with the mod catching the lookup's failure: the
        // refusal is no `ReflectiveOperationException`, so no fallback runs on a wrong answer.
        let before = bridge::with(|s| s.refusals.len());
        let actual = hotspot(&mut env, &class, "handlesCaught").unwrap_err();
        assert!(
            actual.contains("java/nio/file/Files#getLastModifiedTime("),
            "{actual}"
        );
        assert_eq!(bridge::with(|s| s.refusals.len()), before + 1);
        for (method, member) in [
            ("refuseBeansConstructor", "java/beans/Expression#<init>"),
            ("refuseFileHandler", "java/util/logging/FileHandler#<init>"),
            ("refuseFormatter", "java/util/Formatter#<init>"),
            ("refuseRecording", "jdk/jfr/Recording#<init>"),
        ] {
            let before = bridge::with(|s| s.refusals.len());
            assert!(hotspot(&mut env, &class, method).is_err_and(|e| e.contains(member)));
            assert_eq!(bridge::with(|s| s.refusals.len()), before + 1);
            assert!(
                jar.invoke_method_with_args(CLASS, method, DESC, None, &[], &mut interpreter)
                    .is_ok()
            );
        }

        // File streams (docs/hotspot/sandbox.md, "File streams"): a FileReader is answered by
        // the session's own model, as the interpreter answers it. Round 4: a scenario of its
        // own, so the epoch an earlier probe's counted file call set is cleared first.
        bridge::with(|s| s.model_context().reset_file_marks_for_test());
        interpreter.reset_file_marks_for_test();
        assert_eq!(
            hotspot(&mut env, &class, "directFileReader"),
            Ok(Some("k".to_owned()))
        );
        assert_eq!(
            jar.invoke_method_with_args(
                CLASS,
                "directFileReader",
                DESC,
                None,
                &[],
                &mut interpreter
            )
            .unwrap(),
            Value::Ref(Some("k".into())),
        );
        file_streams(&mut env, &jar, &mut interpreter);

        for (method, failure) in [
            ("caughtNativeStage", Some("java/lang/System#loadLibrary")),
            ("caughtHaltStage", Some("java/lang/Runtime#halt")),
            ("caughtExecStage", Some("java/lang/Runtime#exec")),
            ("ordinaryStage", None),
            ("lineStage", Some("Probe.java:")),
        ] {
            let cls = env.new_string(CLASS.replace('/', ".")).unwrap();
            let entry = env.new_string(method).unwrap();
            let out = env
                .call_static_method(
                    "decaf/rt/Driver",
                    "fabric",
                    "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&cls), JValue::Object(&entry)],
                )
                .unwrap()
                .l()
                .unwrap();
            match failure {
                Some(text) => {
                    assert!(!out.is_null(), "{method}");
                    let out: String = env.get_string(&JString::from(out)).unwrap().into();
                    assert!(out.contains(text), "{method}: {out}");
                }
                None => assert!(out.is_null(), "{method}"),
            }
        }

        let shared = env
            .call_static_method(
                "sandboxprobe/TrustedShim",
                "readOnAnotherThread",
                "(Ljava/lang/Class;)Ljava/lang/String;",
                &[JValue::Object(class.as_ref())],
            )
            .unwrap()
            .l()
            .unwrap();
        let shared: String = env.get_string(&JString::from(shared)).unwrap().into();
        assert_eq!(shared, "changed");
        assert!(!Path::new("config/decaf-hotspot-sandbox-probe.txt").exists());
        assert!(differences.is_empty(), "{}", differences.join("\n"));
        // calls-r4: tainting a (b) launch flag (`fabric.event.dumpInvokers`) flips
        // `overlay_property` from Unset to Unknown until session reset.
        assert_eq!(
            overlay_property(&mut env, "fabric.event.dumpInvokers").unwrap(),
            OverlayProperty::Unset
        );
        let active_loader = env
            .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
            .unwrap()
            .l()
            .unwrap();
        let owner_s = env.new_string("java/lang/System").unwrap();
        let name_s = env.new_string("setProperty").unwrap();
        let desc_s = env
            .new_string("(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;")
            .unwrap();
        let dump_k = env.new_string("fabric.event.dumpInvokers").unwrap();
        let dump_v = env.new_string("true").unwrap();
        let invoke_args = env
            .new_object_array(2, "java/lang/Object", JObject::null())
            .unwrap();
        env.set_object_array_element(&invoke_args, 0, &dump_k)
            .unwrap();
        env.set_object_array_element(&invoke_args, 1, &dump_v)
            .unwrap();
        let taint_res = env.call_static_method(
            "decaf/rt/sandbox/SystemProperties",
            "invoke",
            "(Ljava/lang/ClassLoader;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/Object;",
            &[
                JValue::Object(&active_loader),
                JValue::Object(&owner_s),
                JValue::Object(&name_s),
                JValue::Object(&desc_s),
                JValue::Object(&invoke_args),
            ],
        );
        assert!(
            taint_res.is_err(),
            "writing reserved fabric.event.dumpInvokers must count and refuse"
        );
        env.exception_clear().unwrap();
        assert_eq!(
            overlay_property(&mut env, "fabric.event.dumpInvokers").unwrap(),
            OverlayProperty::Unknown
        );
        drop(installation);
        // hotspot-calls-r3 (B1): dropping the bridge installation runs Bridge.resetHandles() ->
        // SystemProperties.reset(), restoring host System.props cleanly at session end.
        let host_key = env.new_string("decaf.h6.absent").unwrap();
        let after_drop = env
            .call_static_method(
                "java/lang/System",
                "getProperty",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&host_key)],
            )
            .unwrap()
            .l()
            .unwrap();
        assert!(
            after_drop.is_null(),
            "Installation::drop must restore host System.props at session end"
        );
        assert_eq!(
            overlay_property(&mut env, "decaf.h6.absent").unwrap(),
            OverlayProperty::Unset
        );
        assert_eq!(
            overlay_property(&mut env, "fabric.event.dumpInvokers").unwrap(),
            OverlayProperty::Unset
        );
        attachment.detach().unwrap();
        // SAFETY: the test has released bridge state and its only attachment.
        unsafe { owner.take().unwrap().destroy() }.unwrap();
    }

    /// calls-r3 re-review M5 + M4: real in-process multi-session isolation inside a single JVM.
    /// Verifies that pre-existing host keys modified by a mod, pre-existing host keys cleared by
    /// a mod, and brand-new keys added by a mod are all restored exactly on both
    /// `System.setProperties(null)` and session drop (`SystemProperties.reset()`), and that a
    /// mod passing a colliding or throwing non-String key cannot mutate protected host keys or
    /// abort `reset()` before Session 3 runs cleanly.
    /// The files the launch itself makes and the paths a supplied install view shows are not
    /// "absent", whichever call asks (docs/hotspot/sandbox.md, "What the launch makes
    /// itself"). A name nothing made, in a folder the view lists in full or in the mod's own,
    /// is still answered absent with nothing counted.
    #[test]
    fn every_call_shape_counts_what_the_launch_or_the_view_holds() {
        const NAME: &str =
            "sandbox::tests::every_call_shape_counts_what_the_launch_or_the_view_holds";
        if std::env::var_os("DECAF_LAUNCH_FILES_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture"])
                .env("DECAF_LAUNCH_FILES_CHILD", "1")
                .env("DECAF_SPIKE_FACTS", "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let rt = root.join("java/decaf/rt");
        let workspace = root.parent().unwrap().parent().unwrap();
        let scratch = Scratch(
            workspace
                .join("scratch")
                .join(format!("launch-files-{}", std::process::id())),
        );
        let classes = scratch.0.join("runtime");
        let mods = scratch.0.join("mod");
        std::fs::create_dir_all(&classes).unwrap();
        std::fs::create_dir_all(&mods).unwrap();
        let mut files = Vec::new();
        crate::threads_test_support::collect_java_sources(&rt, &mut files);
        let mut compile = vec!["--release", "25", "-d", classes.to_str().unwrap()];
        compile.extend(files.iter().map(|p| p.to_str().unwrap()));
        tool("javac", &compile);
        let probe = rt.join("sandbox/fixtures/LaunchFileProbe.java");
        tool(
            "javac",
            &[
                "--release",
                "25",
                "-d",
                mods.to_str().unwrap(),
                probe.to_str().unwrap(),
            ],
        );
        let jar_path = scratch.0.join("launch-files.jar");
        tool(
            "jar",
            &[
                "--create",
                "--file",
                jar_path.to_str().unwrap(),
                "-C",
                mods.to_str().unwrap(),
                ".",
            ],
        );
        let facts_path = scratch.0.join("facts");
        std::fs::write(&facts_path, "").unwrap();
        let jar = NativeJar::from_path(&jar_path).unwrap();

        // A dedicated server's host as the loader prepares it, with a view of a used folder.
        // One for each question: a counted or refused call leaves its session unable to
        // answer the next one.
        let prepared = || {
            let mut host = seeded(&jar);
            let made = crate::launch_folder::made_before_mod_code(false);
            host.mark_presented_paths_unknown(made.iter().map(String::as_str));
            let mut config = crate::fabric_config::FabricConfig::default();
            config.install_view = Some(crate::fabric_config::InstallView::of_rows(
                "dir config\ndir config/listed\nopaque config/listed/kept.toml\n\
                 opaque config/closed\nopaque options.txt\n",
            ));
            config.seed(&mut host).unwrap();
            bridge::install(bridge::State::new(host, Facts::default()))
        };

        let mut owner = None;
        let (vm, _) = crate::create_vm(&mut owner, classes.to_str().unwrap()).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI locals and global references are released before detaching.
        let mut env = unsafe { attachment.raw_env() };
        crate::register(&mut env).unwrap();
        let mut installation = Some(prepared());
        let jars = crate::jstrings(&mut env, &[jar_path.to_str().unwrap().to_owned()]).unwrap();
        let facts = env.new_string(facts_path.to_str().unwrap()).unwrap();
        env.call_static_method(
            "decaf/rt/Driver",
            "open",
            "([Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&jars), JValue::Object(&facts)],
        )
        .unwrap();
        let name = env.new_string("sandboxprobe/LaunchFileProbe").unwrap();
        let class = env
            .call_static_method(
                "decaf/rt/Driver",
                "classFor",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&name)],
            )
            .map_err(|_| crate::java_error(&mut env))
            .unwrap()
            .l()
            .unwrap();
        let class = JClass::from(class);

        // What `shape` said about `path`, and whether anything was counted or refused.
        let mut ask = |shape: &str, path: &str| -> (String, bool) {
            drop(installation.take());
            installation = Some(prepared());
            let tally = || bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
            let before = tally();
            let path = env.new_string(path).unwrap();
            let answer = env
                .call_static_method(
                    &class,
                    shape,
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&path)],
                )
                .map(|value| value.l().unwrap());
            let said = match answer {
                Ok(answer) if !answer.is_null() => env.get_string(&answer.into()).unwrap().into(),
                Ok(_) => "null".to_owned(),
                Err(_) => crate::java_error(&mut env),
            };
            (said, tally() != before)
        };
        const GONE: &str = "java.nio.file.NoSuchFileException";
        // The calls HotSpot answers from the file model, and what a missing file says.
        const ANSWERED: &[(&str, &str)] = &[
            ("exists", "false"),
            ("notExists", "true"),
            ("isRegularFile", "false"),
            ("isDirectory", "false"),
            ("readAttributes", GONE),
            ("readAttributesNoFollow", GONE),
            ("newInputStream", GONE),
            ("newBufferedReader", GONE),
            ("readString", GONE),
            ("fileExists", "false"),
            ("fileIsFile", "false"),
            ("fileIsDirectory", "false"),
            ("fileLength", "0"),
        ];
        // The calls counted whatever the path holds.
        const COUNTED: &[&str] = &[
            "existsNoFollow",
            "notExistsNoFollow",
            "isRegularFileNoFollow",
            "isDirectoryNoFollow",
            "readAllBytes",
            "getLastModifiedTime",
            "size",
            "newDirectoryStream",
            "list",
            "walk",
            "fileLastModified",
            "fileList",
            "fileListFiles",
            "fileInputStream",
            "randomAccessFile",
            "fileChannel",
        ];
        const THERE: &[&str] = &[
            "logs",
            "logs/latest.log",
            "libraries/com/example/lib/1/lib-1.jar",
            "versions/26.3/server-26.3.jar",
            "crash-reports",
            "debug/x",
            "fabric-server-launcher.properties",
            "config/listed/kept.toml",
            "config/closed",
            "config/closed/x.toml",
            "options.txt",
        ];
        let mut wrong = Vec::new();
        for path in ["config/listed/nothing.toml", "a-mods-folder/nothing.txt"] {
            for (shape, gone) in ANSWERED {
                let got = ask(shape, path);
                if got != (gone.to_string(), false) {
                    wrong.push(format!("absent {shape}({path}): {got:?}"));
                }
            }
        }
        for path in THERE {
            for shape in ANSWERED.iter().map(|(shape, _)| shape).chain(COUNTED) {
                let got = ask(shape, path);
                if !got.1 {
                    wrong.push(format!("uncounted {shape}({path}): {got:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn multi_session_system_properties_isolation_in_one_jvm() {
        if std::env::var_os("DECAF_M5_TEST_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "sandbox::tests::multi_session_system_properties_isolation_in_one_jvm",
                    "--nocapture",
                ])
                .env("DECAF_M5_TEST_CHILD", "1")
                .env("DECAF_SPIKE_FACTS", "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let rt = root.join("java/decaf/rt");
        let workspace = root.parent().unwrap().parent().unwrap();
        let scratch = Scratch(
            workspace
                .join("scratch")
                .join(format!("m5-isolation-{}", std::process::id())),
        );
        let classes = scratch.0.join("runtime");
        let mods = scratch.0.join("mod");
        std::fs::create_dir_all(&classes).unwrap();
        std::fs::create_dir_all(&mods).unwrap();

        let mut files = Vec::new();
        crate::threads_test_support::collect_java_sources(&rt, &mut files);
        let mut compile = vec!["--release", "25", "-d", classes.to_str().unwrap()];
        compile.extend(files.iter().map(|p| p.to_str().unwrap()));
        tool("javac", &compile);

        let probe_src = rt.join("sandbox/fixtures/MultiSessionProbe.java");
        tool(
            "javac",
            &[
                "--release",
                "25",
                "-d",
                mods.to_str().unwrap(),
                probe_src.to_str().unwrap(),
            ],
        );
        let jar_path = scratch.0.join("m5.jar");
        tool(
            "jar",
            &[
                "--create",
                "--file",
                jar_path.to_str().unwrap(),
                "-C",
                mods.to_str().unwrap(),
                ".",
            ],
        );
        let facts_path = scratch.0.join("facts");
        std::fs::write(&facts_path, "").unwrap();
        let native_jar = NativeJar::from_path(&jar_path).unwrap();

        let mut owner = None;
        let (vm, _) = crate::create_vm(&mut owner, classes.to_str().unwrap()).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI locals and global references are released before detaching.
        let mut env = unsafe { attachment.raw_env() };
        crate::register(&mut env).unwrap();

        let set_host_prop = |env: &mut JNIEnv<'_>, key: &str, val: &str| {
            let k = env.new_string(key).unwrap();
            let v = env.new_string(val).unwrap();
            env.call_static_method(
                "java/lang/System",
                "setProperty",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&k), JValue::Object(&v)],
            )
            .unwrap();
        };
        fn original<'a>(env: &mut JNIEnv<'a>) -> JObject<'a> {
            let key = env.new_string("decaf.m5.preexisting.mod").unwrap();
            env.call_static_method(
                "java/lang/System",
                "getProperty",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&key)],
            )
            .unwrap()
            .l()
            .unwrap()
        }
        let get_host_prop = |env: &mut JNIEnv<'_>, key: &str| -> Option<String> {
            let k = env.new_string(key).unwrap();
            let v = env
                .call_static_method(
                    "java/lang/System",
                    "getProperty",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&k)],
                )
                .unwrap()
                .l()
                .unwrap();
            if v.is_null() {
                None
            } else {
                Some(env.get_string(&JString::from(v)).unwrap().into())
            }
        };

        // Disable rewrite cache and pre-seed two host System properties before Session 1.
        set_host_prop(&mut env, "decaf.rewrite.cache", "off");
        set_host_prop(&mut env, "decaf.m5.preexisting.mod", "orig-mod");
        set_host_prop(&mut env, "decaf.m5.preexisting.clr", "orig-clr");
        let initial = original(&mut env);
        let orig_vendor = get_host_prop(&mut env, "java.vendor").unwrap();
        assert_eq!(get_host_prop(&mut env, "decaf.m5.added"), None);

        // A fn, not a closure: the returned class borrows `env`'s lifetime, which a closure's
        // signature cannot name.
        fn open_probe<'l>(env: &mut JNIEnv<'l>, jar_path: &Path, facts_path: &Path) -> JClass<'l> {
            let jars = crate::jstrings(env, &[jar_path.to_str().unwrap().to_owned()]).unwrap();
            let facts = env.new_string(facts_path.to_str().unwrap()).unwrap();
            env.call_static_method(
                "decaf/rt/Driver",
                "open",
                "([Ljava/lang/String;Ljava/lang/String;)V",
                &[JValue::Object(&jars), JValue::Object(&facts)],
            )
            .map_err(|_| crate::java_error(env))
            .unwrap();
            let cls_name = env.new_string("m5probe/MultiSessionProbe").unwrap();
            let cls = env
                .call_static_method(
                    "decaf/rt/Driver",
                    "classFor",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&cls_name)],
                )
                .map_err(|_| crate::java_error(env))
                .unwrap()
                .l()
                .unwrap();
            JClass::from(cls)
        }

        fn veto(env: &mut JNIEnv, key: &str) -> bool {
            let key = env.new_string(key).unwrap();
            let before = bridge::with(|s| s.host().unknown_host_call_count());
            let result = env
                .call_static_method(
                    "decaf/rt/sandbox/Models",
                    "propertyPresent",
                    "(Ljava/lang/String;)Z",
                    &[JValue::Object(&key)],
                )
                .unwrap()
                .z()
                .unwrap();
            assert_eq!(before, bridge::with(|s| s.host().unknown_host_call_count()));
            result
        }

        // Host presence is an independent veto even when the stock overlay says UNSET.
        const DUMP: &str = "fabric.event.dumpInvokers";
        {
            let host = seeded(&native_jar).with_property(DUMP, "present");
            let _session = bridge::install(bridge::State::new(host, Facts::default()));
            let _probe = open_probe(&mut env, &jar_path, &facts_path);
            assert_eq!(
                overlay_property(&mut env, DUMP).unwrap(),
                OverlayProperty::Unset
            );
            assert!(veto(&mut env, DUMP), "ignored host model");
        }

        // ---- Session 1: modify pre-existing, clear pre-existing, add new; verify both
        //      System.setProperties(null) and Installation::drop restore all three exactly.
        {
            let _session1 =
                bridge::install(bridge::State::new(seeded(&native_jar), Facts::default()));
            let probe = open_probe(&mut env, &jar_path, &facts_path);
            assert_eq!(
                hotspot(&mut env, &probe, "mutateAllThree"),
                Ok(Some("mutated".to_owned()))
            );
            assert_eq!(
                get_host_prop(&mut env, "decaf.m5.preexisting.mod").as_deref(),
                Some("changed-by-mod")
            );
            assert_eq!(get_host_prop(&mut env, "decaf.m5.preexisting.clr"), None);
            assert_eq!(
                get_host_prop(&mut env, "decaf.m5.added").as_deref(),
                Some("added-by-mod")
            );

            assert_eq!(
                overlay_property(&mut env, "log4j2.formatMsgNoLookups").unwrap(),
                OverlayProperty::Set("true".into())
            );
            // Per-key operations allocated the overlay without handing it out.
            assert!(
                !veto(&mut env, DUMP),
                "internal allocation counted as escape"
            );
            assert!(veto(&mut env, "decaf.m5.added"), "ignored SET overlay");
            assert!(
                veto(&mut env, "fabric.gameJarPath"),
                "ignored UNKNOWN overlay"
            );
            // Mid-session System.setProperties(null) must restore host System.props immediately.
            assert_eq!(
                hotspot(&mut env, &probe, "resetViaSetPropertiesNull"),
                Ok(Some("reset-null".to_owned()))
            );
            assert_eq!(
                get_host_prop(&mut env, "decaf.m5.preexisting.mod").as_deref(),
                Some("orig-mod"),
                "setProperties(null) must restore modified host key"
            );
            assert_eq!(
                get_host_prop(&mut env, "decaf.m5.preexisting.clr").as_deref(),
                Some("orig-clr"),
                "setProperties(null) must restore cleared host key"
            );
            assert_eq!(
                get_host_prop(&mut env, "decaf.m5.added"),
                None,
                "setProperties(null) must remove added host key"
            );

            assert_eq!(
                overlay_property(&mut env, "log4j2.formatMsgNoLookups").unwrap(),
                OverlayProperty::Unset
            );
            let restored = original(&mut env);
            assert!(env.is_same_object(&initial, &restored).unwrap());
            assert!(!veto(&mut env, DUMP), "clean reset created an escape");
            // Re-apply all three mutations before dropping Session 1.
            assert_eq!(
                hotspot(&mut env, &probe, "mutateAgainBeforeDrop"),
                Ok(Some("mutated-2".to_owned()))
            );
            assert_eq!(
                get_host_prop(&mut env, "decaf.m5.preexisting.mod").as_deref(),
                Some("changed-before-drop")
            );
            assert_eq!(get_host_prop(&mut env, "decaf.m5.preexisting.clr"), None);
            assert_eq!(
                get_host_prop(&mut env, "decaf.m5.added").as_deref(),
                Some("added-before-drop")
            );
            assert!(
                bridge::with(|s| s.host().unknown_host_calls().is_empty()),
                "session 1 must stay uncounted"
            );
        }
        let restored = original(&mut env);
        assert!(env.is_same_object(&initial, &restored).unwrap());
        // Session 1 dropped -> Bridge.resetHandles() -> SystemProperties.reset().
        assert_eq!(
            get_host_prop(&mut env, "decaf.m5.preexisting.mod").as_deref(),
            Some("orig-mod"),
            "session drop must restore modified pre-existing host key"
        );
        assert_eq!(
            get_host_prop(&mut env, "decaf.m5.preexisting.clr").as_deref(),
            Some("orig-clr"),
            "session drop must restore cleared pre-existing host key"
        );
        assert_eq!(
            get_host_prop(&mut env, "decaf.m5.added"),
            None,
            "session drop must remove added host key"
        );

        // ---- Session 2: M4 colliding & throwing non-String keys must not corrupt java.vendor
        //      or abort reset() for decaf.m5.s2.added.
        {
            let _session2 =
                bridge::install(bridge::State::new(seeded(&native_jar), Facts::default()));
            let probe = open_probe(&mut env, &jar_path, &facts_path);
            assert_eq!(
                hotspot(&mut env, &probe, "session2EvilKeys"),
                Ok(Some("s2-done".to_owned()))
            );
            let put =
                "java/util/Properties#put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
            assert_eq!(
                bridge::with(|s| s.host().unknown_host_calls()),
                [(put.into(), 2)]
            );
            assert_eq!(
                get_host_prop(&mut env, "java.vendor").as_deref(),
                Some(orig_vendor.as_str()),
                "colliding non-String key must never mutate host java.vendor"
            );
            assert_eq!(
                get_host_prop(&mut env, "decaf.m5.s2.added").as_deref(),
                Some("s2-val")
            );
        }
        assert_eq!(
            get_host_prop(&mut env, "decaf.m5.s2.added"),
            None,
            "session 2 drop must restore s2 key cleanly after throwing key attempt"
        );
        assert_eq!(
            get_host_prop(&mut env, "java.vendor").as_deref(),
            Some(orig_vendor.as_str())
        );

        // ---- Session 3: clean session in the same JVM sees zero leaked state and 0 counts.
        {
            let _session3 =
                bridge::install(bridge::State::new(seeded(&native_jar), Facts::default()));
            let probe = open_probe(&mut env, &jar_path, &facts_path);
            assert_eq!(
                hotspot(&mut env, &probe, "session3Clean"),
                Ok(Some("s3-clean".to_owned()))
            );
            assert!(
                bridge::with(|s| s.host().unknown_host_calls().is_empty()),
                "session 3 must run completely clean"
            );
        }
        assert_eq!(get_host_prop(&mut env, "decaf.m5.s3.clean"), None);
        assert_eq!(
            get_host_prop(&mut env, "decaf.m5.preexisting.mod").as_deref(),
            Some("orig-mod")
        );
        assert_eq!(
            get_host_prop(&mut env, "decaf.m5.preexisting.clr").as_deref(),
            Some("orig-clr")
        );

        {
            let _session4 =
                bridge::install(bridge::State::new(seeded(&native_jar), Facts::default()));
            let probe = open_probe(&mut env, &jar_path, &facts_path);
            assert_eq!(
                hotspot(&mut env, &probe, "skippedXml"),
                Ok(Some("skipped".into()))
            );
            assert_eq!(
                overlay_property(&mut env, "decaf.xml").unwrap(),
                OverlayProperty::Unknown
            );
            assert_eq!(
                bridge::with(|s| s.host().unknown_host_calls()),
                [(
                    "java/util/Properties#loadFromXML(Ljava/io/InputStream;)V".into(),
                    1
                )]
            );
        }
        assert_eq!(get_host_prop(&mut env, "decaf.xml"), None);

        {
            let _session =
                bridge::install(bridge::State::new(seeded(&native_jar), Facts::default()));
            let probe = open_probe(&mut env, &jar_path, &facts_path);
            assert_eq!(
                hotspot(&mut env, &probe, "escapeThenReset"),
                Ok(Some("reset".into()))
            );
            assert_eq!(
                overlay_property(&mut env, DUMP).unwrap(),
                OverlayProperty::Unset
            );
            assert!(veto(&mut env, DUMP), "reset forgot the table escape");
            assert!(bridge::with(|s| s.host().unknown_host_calls().is_empty()));
        }

        // Direct attempted writes count and refuse. Check their independent history
        // even though the protected key's current UNKNOWN would already veto.
        for method in ["setDump", "clearDump"] {
            let _session =
                bridge::install(bridge::State::new(seeded(&native_jar), Facts::default()));
            let probe = open_probe(&mut env, &jar_path, &facts_path);
            assert!(!veto(&mut env, DUMP));
            assert!(hotspot(&mut env, &probe, method).is_err());
            assert_eq!(
                overlay_property(&mut env, DUMP).unwrap(),
                OverlayProperty::Unknown
            );
            let history = env
                .call_static_method(
                    "decaf/rt/sandbox/SystemProperties",
                    "dumpHistory",
                    "()Ldecaf/rt/sandbox/SystemProperties$DumpHistory;",
                    &[],
                )
                .unwrap()
                .l()
                .unwrap();
            let written = env
                .get_static_field(
                    "decaf/rt/sandbox/SystemProperties$DumpHistory",
                    "WRITTEN",
                    "Ldecaf/rt/sandbox/SystemProperties$DumpHistory;",
                )
                .unwrap()
                .l()
                .unwrap();
            assert!(
                env.is_same_object(&history, &written).unwrap(),
                "{method} lost writer history"
            );
            assert!(veto(&mut env, DUMP));
            assert_eq!(bridge::with(|s| s.host().unknown_host_call_count()), 1);
        }

        attachment.detach().unwrap();
        // SAFETY: the test has released bridge state and its only attachment.
        unsafe { owner.take().unwrap().destroy() }.unwrap();
    }
}

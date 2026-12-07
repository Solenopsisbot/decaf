//! JNI entry points for rewritten JDK sites. Reuse the interpreter's host and
//! virtual filesystem, including its count keys and persistent file state.

use crate::{bridge, facts::split_method};
use decaf_hotspot::native;
use horizon_native_java::{
    ClassFile, Host, HostKind, HostRef, MethodRef, NativeError, NativeJar, StdHost, Value,
};
use jni::objects::{JByteArray, JClass, JObject, JObjectArray, JString, JValue};
use jni::sys::jobject;
use jni::{JNIEnv, NativeMethod};
use std::ffi::c_void;
use std::sync::OnceLock;

static VFS: OnceLock<NativeJar> = OnceLock::new();
const VFS_CLASS: &str = "decaf/rt/sandbox/VfsCalls";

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
                name: "count".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I".into(),
                fn_ptr: count as *mut c_void,
            },
            NativeMethod {
                name: "model".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;)Ljava/lang/Object;"
                    .into(),
                fn_ptr: model as *mut c_void,
            },
        ],
    )
    .map_err(|e| format!("RegisterNatives (sandbox): {e}"))
}

extern "system" fn log_refusal(mut env: JNIEnv<'_>, _: JClass<'_>, what: JString<'_>) {
    native::boundary(&mut env, (), |env| {
        if let Ok(text) = env.get_string(&what) {
            bridge::log_refusal(text.into());
        }
    });
}

extern "system" fn log_raised(mut env: JNIEnv<'_>, _: JClass<'_>, what: JString<'_>) {
    native::boundary(&mut env, (), |env| {
        if let Ok(text) = env.get_string(&what) {
            bridge::log_raised(text.into());
        }
    });
}

/// Borrow the bridge state for a sandbox native. Mod code can reach one from a
/// thread the bridge did not admit, such as a JDK thread that runs a callback.
/// That thread gets the refusal every other native gives it, counted; failing
/// there would be an uncounted `InternalError`.
fn with_state<R>(env: &mut JNIEnv<'_>, f: impl FnOnce(&mut bridge::State) -> R) -> Option<R> {
    match bridge::try_with(f) {
        Ok(value) => Some(value),
        Err(fail) => {
            bridge::reject(env, fail);
            None
        }
    }
}

/// [`with_state`] for a native that answers from the host: a session a panic poisoned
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

extern "system" fn refusal_count(mut env: JNIEnv<'_>, _: JClass<'_>) -> i32 {
    native::boundary(&mut env, 0, |env| {
        with_state(env, |s| s.raised.len() as i32).unwrap_or(0)
    })
}

extern "system" fn refusal_at(mut env: JNIEnv<'_>, _: JClass<'_>, index: i32) -> jni::sys::jstring {
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
        let text = with_state(env, |s| s.raised.get(index as usize).cloned()).flatten();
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
    native::boundary(&mut env, (), |env| {
        if let Ok(text) = env.get_string(&text) {
            let text = String::from(text);
            // The refusal reaches the mod's write, as it would from any
            // native on a thread the bridge did not admit.
            let _ = with_state(env, |s| s.host().write_console(&text));
        }
    })
}

extern "system" fn count<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
) -> i32 {
    native::boundary(&mut env, 0, |env| {
        let Ok(call) = member(env, owner, name, desc) else {
            return 0;
        };
        let Some(answer) = with_model(env, |s| s.host().unknown_operand_call(&call)) else {
            return 0;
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
    native::boundary(&mut env, std::ptr::null_mut(), |env| {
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
            let Some(answer) = with_model(env, |s| answer(s.host(), &call, values)) else {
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
    })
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
    let path = match args.first() {
        Some(Value::Ref(Some(path))) => Value::Host(HostRef::new(HostKind::Path, path)),
        _ => Value::Ref(None),
    };
    let runtime = NativeJar::default();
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
            if let Some(value) = vfs_helper(host, call, &path, &args)? {
                return file_answer(host, call, value);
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
    file_answer(host, call, ret)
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
        "write"
            if call
                .descriptor
                .starts_with("(Ljava/nio/file/Path;Ljava/lang/Iterable;")
                && !call.descriptor.contains("Ljava/nio/charset/Charset;") =>
        {
            ("writeLines", "(Ljava/nio/file/Path;I)Ljava/nio/file/Path;")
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
        if name == "writeLines" {
            vec![path.clone(), Value::Int(flags)]
        } else {
            vec![path.clone(), args[1].clone(), Value::Int(flags)]
        }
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
        if env
            .throw_new(class, message.as_deref().unwrap_or_default())
            .is_ok()
        {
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
        let files = [rt.clone(), rt.join("sandbox")]
            .into_iter()
            .flat_map(|dir| std::fs::read_dir(dir).unwrap())
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "java"))
            .collect::<Vec<_>>();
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
        let changed = policy.replace("\"currentTimeMillis\", ", "").replace(
            "case \"exit\", \"setProperty\"",
            "case \"currentTimeMillis\", \"exit\", \"setProperty\"",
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
        let mut interpreter = seeded(&jar);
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
            let exact_answer = match method {
                "reentrantLock" | "semaphore" | "printStackTrace" | "identityHash" => Some("true"),
                "threadInterruptedFlag" => Some("false"),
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
                "inheritedModel" => Some("false"),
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
                assert_eq!(hotspot_counts, interpreter_counts, "{method}");
                "same"
            };
            assert!(refusals.is_empty(), "{method}: {refusals:?}");
            eprintln!("H6REVIEW {grade} {method}");
        }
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
        // in the same chain (`reflectedTime`, `reflectFiles`) whose placeholder the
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
                "time",
                "java/time/Instant#now()Ljava/time/Instant;",
                Some("java/time/Instant#now()Ljava/time/Instant;"),
            ),
            (
                "random",
                "java/security/SecureRandom#getInstanceStrong()Ljava/security/SecureRandom;",
                Some("java/security/SecureRandom#getInstanceStrong()Ljava/security/SecureRandom;"),
            ),
            (
                "localLookup",
                "java/lang/invoke/MethodHandles$Lookup#lookupClass()Ljava/lang/Class;",
                Some("java/lang/invoke/MethodHandles$Lookup#lookupClass()Ljava/lang/Class;"),
            ),
            (
                "getInteger",
                "java/lang/Integer#getInteger(Ljava/lang/String;I)Ljava/lang/Integer;",
                Some("java/lang/Integer#getInteger(Ljava/lang/String;I)Ljava/lang/Integer;"),
            ),
            (
                "localDate",
                "java/time/LocalDate#now()Ljava/time/LocalDate;",
                Some("java/time/LocalDate#now()Ljava/time/LocalDate;"),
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
                "reflectedTime",
                "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;",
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
            (
                "fileLatin",
                "java/nio/file/Files#readString(Ljava/nio/file/Path;Ljava/nio/charset/Charset;)Ljava/lang/String;",
                None,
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
        // `reflectedTime` and `reflectFiles` still stop one call before the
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
                "reflectedTime",
                "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;",
            ),
            (
                "reflectFiles",
                "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;",
            ),
            ("defaultBeansEvent", "ifnonnull"),
            ("defaultPreferences", "ifnonnull"),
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
            (
                "propertySetter",
                "java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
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
            ("localDate", "true"),
            ("commonPool", "true"),
            ("stackTraces", "0"),
            ("fileSize", "0"),
            ("threadName", "b"),
            ("threadInterrupted", "false"),
            ("date", "0"),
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
            ("reflectedTime", "null"),
            ("reflectionOnMod", "t"),
            ("reflectFiles", "null"),
            ("reflectThread", "continued"),
            ("fileLatin", "null"),
            ("fileWriteLines", ""),
            ("fileExistsNoFollow", "true"),
            ("defaultBeansEvent", "true"),
            ("defaultXmlFactory", "true"),
            ("defaultImageWrite", "false"),
            ("defaultCleaner", "true"),
            ("defaultParallelMap", "counted"),
            ("defaultPreferences", "true"),
        ] {
            let before = interpreter.unknown_host_calls();
            let (counted, refused) =
                bridge::with(|s| (s.host().unknown_host_calls(), s.refusals.len()));
            let actual = hotspot(&mut env, &class, method);
            let reference =
                jar.invoke_method_with_args(CLASS, method, DESC, None, &[], &mut interpreter);
            let mut interpreter_counts = delta(&before, interpreter.unknown_host_calls());
            if method == "directoryList" {
                assert_eq!(
                    interpreter_counts,
                    [("java/util/stream/Stream#close()V".to_owned(), 1)]
                );
                interpreter_counts.clear();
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
            if method == "date" {
                assert_eq!(actual, Ok(Some("0".into())));
                assert_eq!(hotspot_counts, [("java/util/Date#<init>()V".into(), 1)]);
                assert!(matches!(reference, Ok(Value::Ref(Some(value))) if value == "0"));
                assert_eq!(
                    interpreter_counts,
                    [("java/util/Date#getTime()J".into(), 1)]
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
                    || hotspot_counts != interpreter_counts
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
                let mut expected_counts = hotspot_counts.clone();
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
                || hotspot_counts != interpreter_counts
            {
                differences.push(format!("{method}: HotSpot {actual:?}, calls {hotspot_counts:?}, refusals {refusals:?}. Interpreter {reference:?}, calls {interpreter_counts:?}"));
            }
        }

        for (method, member) in [
            ("exec", "java/lang/Runtime#exec"),
            ("halt", "java/lang/Runtime#halt"),
            ("timer", "java/util/Timer#<init>"),
            (
                "bridgeLookup",
                "java/lang/invoke/MethodHandles#privateLookupIn",
            ),
            ("bridgeReflection", "java/lang/reflect/Field#setAccessible"),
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
            assert!(
                delta(&baseline_before, interpreter.unknown_host_calls()).is_empty(),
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
        let actual = hotspot(&mut env, &class, "handles").unwrap_err();
        assert!(
            actual.contains(
                "java.lang.NoSuchMethodException: no such method: java.lang.Runtime.exec"
            ),
            "{actual}"
        );
        assert!(matches!(
            jar.invoke_method_with_args(CLASS, "handles", DESC, None, &[], &mut interpreter),
            Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/NoSuchMethodException"
        ));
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

        assert!(
            hotspot(&mut env, &class, "directFileReader")
                .is_err_and(|e| e.contains("java/io/FileReader#<init>"))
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
        drop(installation);
        attachment.detach().unwrap();
        // SAFETY: the test has released bridge state and its only attachment.
        unsafe { owner.take().unwrap().destroy() }.unwrap();
    }
}

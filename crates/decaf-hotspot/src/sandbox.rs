//! JNI entry points for rewritten JDK sites. Reuse the interpreter's host and
//! virtual filesystem, including its count keys and persistent file state.

use crate::{bridge, facts::split_method};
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
                name: "writeConsole".into(),
                sig: "(Ljava/lang/String;)V".into(),
                fn_ptr: write_console as *mut c_void,
            },
            NativeMethod {
                name: "count".into(),
                sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V".into(),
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
    if let Ok(text) = env.get_string(&text) {
        let text = String::from(text);
        bridge::with(|s| s.host.write_console(&text));
    }
}

extern "system" fn count<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
) {
    if let Ok(call) = member(&mut env, owner, name, desc)
        && let Err(e) = bridge::with(|s| s.host.unknown_operand_call(&call))
    {
        raise(&mut env, &call, e);
    }
}

extern "system" fn model<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
    args: JObjectArray<'l>,
) -> jobject {
    let result = (|| -> jni::errors::Result<JObject<'l>> {
        let call = member(&mut env, owner, name, desc)?;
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
        let answer = bridge::with(|s| answer(&mut s.host, &call, values));
        match answer {
            Ok(answer) => to_java(&mut env, &call, answer),
            Err(e) => {
                raise(&mut env, &call, e);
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
        ("java/lang/System" | "java/lang/Boolean", _, _) => host.invoke(call, &args)?,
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
                return Ok(Answer::Value(value));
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
    Ok(Answer::Value(ret))
}

fn vfs_helper(
    host: &mut StdHost,
    call: &MethodRef,
    path: &Value,
    args: &[Value],
) -> Result<Option<Value>, NativeError> {
    let (name, descriptor) = match call.name.as_str() {
        "readAllBytes" => ("readBytes", "(Ljava/nio/file/Path;)Ljava/lang/String;"),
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
    let operands = if name == "readBytes" {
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
            Value::Host(h) if matches!(h.kind(), HostKind::Path | HostKind::Url) => {
                Ok(env.new_string(h.key())?.into())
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
    bridge::with(|s| s.refusals.push(message.clone()));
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
        tool("javac", &compile);
        tool(
            "javac",
            &[
                "--release",
                "25",
                "-g",
                "-d",
                mods.to_str().unwrap(),
                rt.join("sandbox/fixtures/Probe.java").to_str().unwrap(),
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
        let (_scratch, classes, facts, path) = setup();
        let jar = NativeJar::from_path(&path).unwrap();
        let (vm, _) = crate::create_vm(classes.to_str().unwrap()).unwrap();
        let mut env = vm.attach_current_thread_permanently().unwrap();
        crate::register(&mut env).unwrap();
        bridge::install(bridge::State::new(seeded(&jar), Facts::default()));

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

        let mut differences = Vec::new();
        for (method, expected) in [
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
        ] {
            let before = interpreter.unknown_host_calls();
            let (counted, refused) =
                bridge::with(|s| (s.host.unknown_host_calls(), s.refusals.len()));
            let actual = hotspot(&mut env, &class, method);
            let reference =
                jar.invoke_method_with_args(CLASS, method, DESC, None, &[], &mut interpreter);
            let interpreter_counts = delta(&before, interpreter.unknown_host_calls());
            let (hotspot_counts, refusals) = bridge::with(|s| {
                (
                    delta(&counted, s.host.unknown_host_calls()),
                    s.refusals[refused..].to_vec(),
                )
            });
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
            bridge::with(|s| s.host.take_stdout()),
            interpreter.take_stdout()
        );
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
        assert!(!Path::new("config/decaf-hotspot-sandbox-probe.txt").exists());
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }
}

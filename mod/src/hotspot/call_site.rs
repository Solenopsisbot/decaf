//! The Java call site of a file mark, for a client's `--fabric-epoch-ladder`.
//!
//! Every native Java calls returns through [`crate::hotspot::native::boundary`]. With the cause list on
//! (`crate::runtime::epoch_ladder::enable_causes`) and a mark noted inside the call, [`leave`]
//! reads the stack there: after the answer is settled, without the bridge state, and with a
//! pending exception set aside and thrown again. It calls only `java.base` methods on an object
//! of its own, so no mod code runs and nothing is counted. A stack that cannot be read is no site.

use crate::runtime::epoch_ladder::Native;
use jni::JNIEnv;
use jni::objects::{JObject, JObjectArray, JString};

/// Frames kept, innermost first.
const FRAMES: usize = 8;

#[cold]
#[inline(never)]
pub(crate) fn leave(env: &mut JNIEnv, native: Native) {
    let site = if native.wants_site() {
        crate::hotspot::native::catch(|| crate::hotspot::bridge::set_aside_pending(env, read)).flatten()
    } else {
        None
    };
    native.leave(site.as_deref());
}

fn read(env: &mut JNIEnv) -> Option<Vec<String>> {
    let frames = env
        .with_local_frame(16, |env| -> jni::errors::Result<Vec<String>> {
            let here = env.new_object("java/lang/Throwable", "()V", &[])?;
            let trace = env
                .call_method(
                    &here,
                    "getStackTrace",
                    "()[Ljava/lang/StackTraceElement;",
                    &[],
                )?
                .l()?;
            let trace = JObjectArray::from(trace);
            let mut kept = Vec::new();
            for i in 0..env.get_array_length(&trace)? {
                if kept.len() == FRAMES {
                    break;
                }
                let element = env.get_object_array_element(&trace, i)?;
                let class = text(env, &element, "getClassName")?.unwrap_or_default();
                if !bridge_frame(&class) {
                    let method = text(env, &element, "getMethodName")?.unwrap_or_default();
                    let file = text(env, &element, "getFileName")?;
                    let line = env
                        .call_method(&element, "getLineNumber", "()I", &[])?
                        .i()?;
                    kept.push(frame(&class, &method, file.as_deref(), line));
                }
                env.delete_local_ref(element)?;
            }
            Ok(kept)
        })
        .ok();
    // Reading the stack may itself have thrown, such as at the end of the stack.
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    frames.filter(|frames| !frames.is_empty())
}

fn text(env: &mut JNIEnv, element: &JObject, getter: &str) -> jni::errors::Result<Option<String>> {
    let value = env
        .call_method(element, getter, "()Ljava/lang/String;", &[])?
        .l()?;
    if value.is_null() {
        return Ok(None);
    }
    let value = JString::from(value);
    let text: String = env.get_string(&value)?.into();
    env.delete_local_ref(value)?;
    Ok(Some(text))
}

/// Decaf's own Java, and the JDK's linkage of a call, stand between the caller and the native.
fn bridge_frame(class: &str) -> bool {
    ["decaf.rt.", "java.lang.invoke.", "jdk.internal."]
        .iter()
        .any(|package| class.starts_with(package))
}

/// As `StackTraceElement` prints it, without loader and module.
fn frame(class: &str, method: &str, file: Option<&str>, line: i32) -> String {
    let place = match (file, line) {
        (_, -2) => "Native Method".to_owned(),
        (Some(file), line) if line >= 0 => format!("{file}:{line}"),
        (Some(file), _) => file.to_owned(),
        (None, _) => "Unknown Source".to_owned(),
    };
    format!("{class}.{method}({place})")
}

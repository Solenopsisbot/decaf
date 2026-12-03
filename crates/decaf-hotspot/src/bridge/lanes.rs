//! Scalar JNI ABI. Register contents are decoded by the linked Java
//! descriptor. No descriptor parsing, JNI object reads or heap argument
//! buffers are needed for a warm primitive/handle call.

use super::{Backend, Fail, Handles, State, native_call, null_receiver, object_for_id};
use crate::bridge::routes::{Route, RouteKind};
use horizon_native_java::Value;
use jni::objects::JClass;
use jni::sys::{jint, jlong, jobject};
use jni::{JNIEnv, NativeMethod};
use std::ffi::c_void;
use std::sync::Arc;

fn handle(state: &Handles, id: jlong) -> Result<&Value, Fail> {
    state
        .get(id)
        .ok_or_else(|| Fail::Refuse(format!("stale or unlinked handle {id}")))
}

fn value(handles: &Handles, ty: u8, bits: jlong) -> Result<Value, Fail> {
    Ok(match ty {
        b'Z' if matches!(bits, 0 | 1) => Value::Int(bits as i32),
        b'B' | b'C' | b'S' | b'I' => Value::Int(bits as i32),
        b'J' => Value::Long(bits),
        b'F' => Value::Float(f64::from(f32::from_bits(bits as u32))),
        b'D' => Value::Float(f64::from_bits(bits as u64)),
        b'L' | b'[' if bits == 0 => Value::Ref(None),
        b'L' | b'[' => handle(handles, bits)?.clone(),
        _ => return Err(Fail::Refuse("invalid scalar argument".into())),
    })
}

fn bits(ty: u8, result: Value) -> Result<jlong, Fail> {
    Ok(match (ty, result) {
        (b'V', _) => 0,
        (b'Z' | b'B' | b'C' | b'S' | b'I', Value::Int(x)) => i64::from(x),
        (b'J', Value::Long(x)) => x,
        (b'F', Value::Float(x)) => i64::from((x as f32).to_bits()),
        (b'D', Value::Float(x)) => x.to_bits() as i64,
        _ => {
            return Err(Fail::Refuse(
                "host returned a value of the wrong scalar type".into(),
            ));
        }
    })
}

fn dispatch<const N: usize>(
    backend: &mut Backend,
    handles: &Handles,
    route: &Route,
    recv: jlong,
    args: [jlong; N],
) -> Result<Value, Fail> {
    let receiver = match (route.kind, recv) {
        (RouteKind::Static | RouteKind::StaticField, 0) => None,
        (RouteKind::Static | RouteKind::StaticField, _) => {
            return Err(Fail::Refuse("static route has a receiver".into()));
        }
        (_, 0) => return Err(null_receiver()),
        (_, id) => Some(handle(handles, id)?),
    };
    let codes = &route.param_codes;
    if codes.len() != N {
        return Err(Fail::Refuse(
            "route arity does not match scalar entry point".into(),
        ));
    }
    if N == 1 && matches!(codes[0], b'L' | b'[') && args[0] != 0 {
        let arg = handle(handles, args[0])?;
        return backend.dispatch(route, receiver, std::slice::from_ref(arg));
    }
    let mut values: [Value; N] = std::array::from_fn(|_| Value::Void);
    for ((out, &ty), arg) in values.iter_mut().zip(codes).zip(args) {
        *out = value(handles, ty, arg)?;
    }
    backend.dispatch(route, receiver, &values)
}

pub(super) fn invoke<const N: usize>(
    state: &mut State,
    id: jint,
    recv: jlong,
    args: [jlong; N],
) -> Result<jlong, Fail> {
    let route = state
        .routes
        .get(id)
        .ok_or_else(|| Fail::Refuse(format!("invalid route {id}")))?;
    if route.reference_result() {
        return Err(Fail::Refuse(
            "reference route through scalar result entry point".into(),
        ));
    }
    bits(
        route.result_code,
        dispatch(&mut state.backend, &state.handles, route, recv, args)?,
    )
}

macro_rules! lane {
    ($scalar:ident, $object:ident; $($arg:ident),*) => {
        extern "system" fn $scalar(mut env: JNIEnv, _class: JClass, id: jint, recv: jlong, $($arg: jlong),*) -> jlong {
            native_call(&mut env, 0, |s| s.member_text(id), |s, _| {
                invoke(s, id, recv, [$($arg),*])
            })
        }

        extern "system" fn $object(mut env: JNIEnv, _class: JClass, id: jint, recv: jlong, $($arg: jlong),*) -> jobject {
            native_call(&mut env, std::ptr::null_mut(), |s| s.member_text(id), |s, env| {
                let route = Arc::clone(s.route(id)?);
                if !route.reference_result() {
                    return Err(Fail::Refuse("scalar route through reference result entry point".into()));
                }
                let args = [$($arg),*];
                let answer = if route.shape_union {
                    let &[first, rest] = args.as_slice() else {
                        return Err(Fail::Refuse("shape union expects two arguments".into()));
                    };
                    if recv != 0 {
                        return Err(Fail::Refuse("static route has a receiver".into()));
                    }
                    let first = value(&s.handles, b'L', first)?;
                    let array = object_for_id(env, rest)?;
                    if rest != 0 && array.is_null() {
                        return Err(Fail::Refuse("stale shape array handle".into()));
                    }
                    s.shape_union(env, &route, &first, array)?
                } else {
                    dispatch(&mut s.backend, &s.handles, &route, recv, args)?
                };
                s.encode_value(env, answer, &route.result).map(jni::objects::JObject::into_raw)
            })
        }
    }
}

lane!(invoke0, object0;);
lane!(invoke1, object1; a);
lane!(invoke2, object2; a, b);
lane!(invoke3, object3; a, b, c);

pub(super) fn natives() -> [NativeMethod; 8] {
    [
        super::native("invoke0", "(IJ)J", invoke0 as *mut c_void),
        super::native("invoke1", "(IJJ)J", invoke1 as *mut c_void),
        super::native("invoke2", "(IJJJ)J", invoke2 as *mut c_void),
        super::native("invoke3", "(IJJJJ)J", invoke3 as *mut c_void),
        super::native("object0", "(IJ)Ljava/lang/Object;", object0 as *mut c_void),
        super::native("object1", "(IJJ)Ljava/lang/Object;", object1 as *mut c_void),
        super::native(
            "object2",
            "(IJJJ)Ljava/lang/Object;",
            object2 as *mut c_void,
        ),
        super::native(
            "object3",
            "(IJJJJ)Ljava/lang/Object;",
            object3 as *mut c_void,
        ),
    ]
}

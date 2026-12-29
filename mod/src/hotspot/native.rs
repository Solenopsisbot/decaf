//! Outermost boundary for callbacks registered with HotSpot.
use jni::JNIEnv;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Catch an unwind for either JNI or a status-returning foreign callback.
#[inline]
pub fn catch<T>(body: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => Some(value),
        Err(payload) => {
            discard_panic(payload);
            None
        }
    }
}

#[cold]
#[inline(never)]
fn discard_panic(payload: Box<dyn std::any::Any + Send>) {
    crate::hotspot::bridge::stack_window::panicked();
    // Even dropping a user-defined panic payload may unwind.
    if let Err(second) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
        std::mem::forget(second);
    }
}

#[inline]
pub fn boundary<'local, T: Copy>(
    env: &mut JNIEnv<'local>,
    fallback: T,
    body: impl FnOnce(&mut JNIEnv<'local>) -> T,
) -> T {
    let Some(_native) = crate::hotspot::vm::enter_worker_native() else {
        return fallback;
    };
    let ladder = crate::runtime::epoch_ladder::enter();
    let value = match catch(|| crate::hotspot::bridge::native_body(|| body(env))) {
        Some(value) => value,
        None => {
            throw_panic(env);
            fallback
        }
    };
    if let Some(native) = ladder {
        crate::hotspot::call_site::leave(env, native);
    }
    value
}

#[cold]
#[inline(never)]
fn throw_panic(env: &mut JNIEnv) {
    if !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new("java/lang/InternalError", "panic in Decaf JNI native");
    }
}

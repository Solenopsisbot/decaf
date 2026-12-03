//! Outermost boundary for every native registered with HotSpot.
use jni::JNIEnv;
use std::panic::{AssertUnwindSafe, catch_unwind};

pub fn boundary<'local, T: Copy>(
    env: &mut JNIEnv<'local>,
    fallback: T,
    body: impl FnOnce(&mut JNIEnv<'local>) -> T,
) -> T {
    match catch_unwind(AssertUnwindSafe(|| body(env))) {
        Ok(value) => value,
        Err(payload) => {
            // Even dropping a user-defined panic payload may unwind.
            if let Err(second) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
                std::mem::forget(second);
            }
            if !env.exception_check().unwrap_or(true) {
                let _ = env.throw_new("java/lang/InternalError", "panic in Decaf JNI native");
            }
            fallback
        }
    }
}

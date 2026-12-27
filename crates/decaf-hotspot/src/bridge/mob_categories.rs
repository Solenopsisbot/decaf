//! ServerCore's `IMobCategory` on the constants of `MobCategory`, for `GameMixins.categoryExtended`.
//!
//! `StdHost::jvm_category_extended` holds the proof. This module only names the constant: the
//! object must be one of the pinned shim's enum, and `Enum.name()` is final and calls no mod code.
use super::*;
use horizon_native_java::entity_builder::MOB_CATEGORY;
use horizon_native_java::hotspot_api::CategoryWrite;
use jni::sys::jdouble;

/// `Bridge.categoryCapacity`: not modelled.
const NO_CAPACITY: jlong = jlong::MIN;

/// `Bridge.categoryExtended(category)`.
pub(super) extern "system" fn extended<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    object: JObject<'l>,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| {
        let answer = retrying(env, |state, env| {
            let name = state.category_constant_name(env, &object)?;
            Ok(name.is_some_and(|name| state.backend.host().jvm_category_extended(&name)))
        });
        match answer {
            Ok(extended) => jboolean::from(extended),
            Err(fail) => {
                native_failure(env, fail, |_| format!("{MOB_CATEGORY} as IMobCategory"));
                0
            }
        }
    })
}

/// `Bridge.categoryCapacity(category)`: `servercore$getOriginalCapacity`.
pub(super) extern "system" fn capacity<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    object: JObject<'l>,
) -> jlong {
    worker_boundary(&mut env, NO_CAPACITY, |env| {
        let answer = retrying(env, |state, env| {
            let Some(name) = state.category_constant_name(env, &object)? else {
                return Ok(None);
            };
            let capacity = state.backend.host().jvm_category_capacity(&name);
            state.backend.host_calls += u64::from(capacity.is_some());
            Ok(capacity)
        });
        match answer {
            Ok(capacity) => capacity.map_or(NO_CAPACITY, jlong::from),
            Err(fail) => {
                native_failure(env, fail, |_| {
                    format!("{MOB_CATEGORY}#servercore$getOriginalCapacity")
                });
                NO_CAPACITY
            }
        }
    })
}

/// `Bridge.recordCategoryWrite(category, field, value)`: one store of ServerCore's setters. False
/// when it is not modelled, with nothing counted.
pub(super) extern "system" fn record_write<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    object: JObject<'l>,
    field: jint,
    value: jdouble,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| {
        // An int reaches here as a double, which holds it exactly.
        let write = match field {
            0 => CategoryWrite::Capacity(value as i32),
            1 => CategoryWrite::DespawnDistance(value as i32),
            2 => CategoryWrite::SpawnInterval(value as i32),
            3 => CategoryWrite::Scale(value),
            _ => return 0,
        };
        let answer = retrying(env, |state, env| {
            let Some(name) = state.category_constant_name(env, &object)? else {
                return Ok(false);
            };
            // The count comes last, so a retry finds nothing half done.
            let recorded = state.backend.host().jvm_category_write(&name, write);
            state.backend.host_calls += u64::from(recorded);
            Ok(recorded)
        });
        match answer {
            Ok(recorded) => jboolean::from(recorded),
            Err(fail) => {
                native_failure(env, fail, |_| format!("{MOB_CATEGORY} as IMobCategory"));
                0
            }
        }
    })
}

impl State {
    /// The name of `object`, when it is a constant of the pinned surface's `MobCategory`.
    fn category_constant_name(
        &mut self,
        env: &mut JNIEnv,
        object: &JObject,
    ) -> Result<Option<String>, Fail> {
        if object.is_null()
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.is_instance_of(env, object, MOB_CATEGORY)?
        {
            return Ok(None);
        }
        let name: JString = env
            .call_method(object, "name", "()Ljava/lang/String;", &[])?
            .l()?
            .into();
        Ok(Some(string_value(env, &name)?))
    }
}

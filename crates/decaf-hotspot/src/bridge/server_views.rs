//! The Java view and its iterators own a shared one-slot array. Rust keeps
//! only a weak link. A closed level has no general-purpose bridge handle in
//! the gap. Only a successful next() on its original cursor can return it.
use super::{BRIDGE_VM, Fail, State};
use horizon_native_java::events::ServerLevels;
use jni::{
    JNIEnv,
    objects::{JObject, JObjectArray, JValue},
};

const MEMBERS: &str = "decaf$serverLevels";
const ARRAY: &str = "[Ljava/lang/Object;";
const LEVEL: &str = "Lnet/minecraft/server/level/ServerLevel;";

/// Install a complete live visit, including STOPPING. Call outside bridge::with.
#[allow(dead_code, reason = "in-game owner API")]
pub fn set_server_levels(
    env: &mut JNIEnv<'_>,
    levels: Option<&ServerLevels>,
) -> Result<(), String> {
    update_levels(env, levels, false)
}

/// Seal membership before any STOPPED dispatch, even for an empty batch or failed open.
/// As for set_server_levels, the owner must have released the state borrow.
#[allow(dead_code, reason = "in-game owner API")]
pub fn begin_server_stopped(
    env: &mut JNIEnv<'_>,
    levels: Option<&ServerLevels>,
) -> Result<(), String> {
    update_levels(env, levels, true)
}

/// The SDK reported a new failed attempt with no real start. Retire any
/// previous world and allow only this attempt's STOPPED dispatch window.
#[allow(dead_code, reason = "in-game owner API")]
pub fn begin_failed_server_stopped(_env: &mut JNIEnv<'_>) -> Result<(), String> {
    super::try_with_model(|state| {
        let host = state.backend.host();
        if host.failed_server_stopped() {
            return Ok(());
        }
        host.begin_failed_server_stopped();
        state.release_server_models();
        state.server_stopped = false;
        state.detach_level_views()
    })
    .map_err(|error| format!("failed server retirement unavailable: {error:?}"))?
}

fn update_levels(
    env: &mut JNIEnv<'_>,
    levels: Option<&ServerLevels>,
    stopping: bool,
) -> Result<(), String> {
    // Install once. Only the JNI materialization can ask retrying to run a
    // class initializer, with the state released, then resume the refresh.
    let mut installed = false;
    super::retrying(env, |state, env| {
        if !installed {
            let host = state
                .backend
                .session
                .as_mut()
                .ok_or(Fail::Inactive)?
                .host_mut();
            if host.server_views_stopped() {
                return Ok(());
            }
            if stopping {
                host.begin_server_stopped(levels);
            } else {
                let before = host.server_level_revision();
                host.set_server_levels(levels);
                if before == host.server_level_revision() {
                    return Ok(());
                }
            }
            installed = true;
        }
        env.with_local_frame(16, |env| -> Result<(), Fail> {
            if let Some(owner) = state.level_view_owner.as_ref()
                && let Some(array) = owner.upgrade_local(env)?
            {
                state.fill_level_view(env, &JObjectArray::from(array))?;
            }
            Ok(())
        })
    })
    .map_err(|error| {
        let reason = format!("server level view unavailable: {error:?}");
        if installed {
            let _ = super::try_with(|state| {
                state.backend.host().invalidate_server_levels();
                if !matches!(error, Fail::Poisoned(_) | Fail::Counted) {
                    state.counted_refusal(reason.clone());
                }
            });
        }
        reason
    })
}

impl State {
    // Called after invalidating all old view tokens. The original holders may
    // still exist in mod fields. Remove their references before world 2.
    pub(super) fn detach_level_views(&mut self) -> Result<(), String> {
        let Some(owner) = self.level_view_owner.take() else {
            return Ok(());
        };
        let clear = || -> Result<(), Fail> {
            let vm = BRIDGE_VM.lock().unwrap_or_else(|e| e.into_inner());
            let env = vm.as_ref().ok_or(Fail::Jni)?.get_env()?;
            if env.exception_check()? {
                return Err(Fail::Jni);
            }
            if let Some(obj) = owner.upgrade_local(&env)? {
                let array = JObjectArray::from(obj);
                env.set_object_array_element(&array, 0, JObject::null())?;
                env.delete_local_ref(array)?;
            }
            Ok(())
        };
        clear().map_err(|e| self.counted_refusal(format!("retiring server level view: {e:?}")))
    }

    fn fill_level_view(&mut self, env: &mut JNIEnv<'_>, holder: &JObjectArray) -> Result<(), Fail> {
        // Retain the old array until its replacement is complete. GC must not
        // collect an element while resolving the same level in a new visit.
        let Some(members) = self.backend.host().server_level_members() else {
            env.set_object_array_element(holder, 0, JObject::null())?;
            return Ok(());
        };
        if self.server_stopped {
            return Err(Fail::Refuse("cannot rebuild a closed level view".into()));
        }
        let array = env.new_object_array(
            i32::try_from(members.len()).map_err(|_| Fail::Jni)?,
            "java/lang/Object",
            JObject::null(),
        )?;
        for (i, member) in members.into_iter().enumerate() {
            // During STOPPED the map still owns these exact levels. The only
            // bypass is this private conversion of the verified membership.
            let obj = self.encode_admitted_value(env, member, LEVEL)?;
            env.set_object_array_element(&array, i as i32, &obj)?;
            env.delete_local_ref(obj)?;
        }
        env.set_object_array_element(holder, 0, &array)?;
        env.delete_local_ref(array)?;
        Ok(())
    }

    pub(super) fn attach_level_view(
        &mut self,
        env: &mut JNIEnv<'_>,
        carrier: &JObject,
    ) -> Result<(), Fail> {
        let existing = self
            .level_view_owner
            .as_ref()
            .map(|w| w.upgrade_local(env))
            .transpose()?
            .flatten();
        let holder = if let Some(existing) = existing {
            JObjectArray::from(existing)
        } else {
            let holder = env.new_object_array(1, "java/lang/Object", JObject::null())?;
            self.fill_level_view(env, &holder)?;
            self.level_view_owner = env.new_weak_ref(&holder)?;
            holder
        };
        env.set_field(carrier, MEMBERS, ARRAY, JValue::Object(&holder))?;
        env.delete_local_ref(holder)?;
        Ok(())
    }

    // The holder is reachable only through a view or cursor from this scope.
    // Test JNI identity directly, never by a swept handle or a dimension key.
    pub(super) fn retained_level_identity(
        &self,
        env: &mut JNIEnv<'_>,
        object: &JObject,
    ) -> Result<bool, Fail> {
        let Some(owner) = &self.level_view_owner else {
            return Ok(false);
        };
        env.with_local_frame(4, |env| {
            let Some(holder) = owner.upgrade_local(env)? else {
                return Ok(false);
            };
            let array = env.get_object_array_element(JObjectArray::from(holder), 0)?;
            if array.is_null() {
                return Ok(false);
            }
            let array = JObjectArray::from(array);
            for index in 0..env.get_array_length(&array)? {
                let member = env.get_object_array_element(&array, index)?;
                if env.is_same_object(&member, object)? {
                    return Ok(true);
                }
                env.delete_local_ref(member)?;
            }
            Ok(false)
        })
    }

    pub(super) fn retained_level<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        recv: &JObject,
        index: usize,
    ) -> Result<JObject<'l>, Fail> {
        let missing = || Fail::Refuse("unverified closed level view".into());
        let holder = env.get_field(recv, MEMBERS, ARRAY)?.l()?;
        let owner = self.level_view_owner.as_ref().ok_or_else(missing)?;
        if holder.is_null() || !owner.is_same_object(env, &holder)? {
            return Err(missing());
        }
        let array = env.get_object_array_element(JObjectArray::from(holder), 0)?;
        if array.is_null() {
            return Err(missing());
        }
        let level = env.get_object_array_element(JObjectArray::from(array), index as i32)?;
        if level.is_null() {
            return Err(missing());
        }
        Ok(level)
    }
}

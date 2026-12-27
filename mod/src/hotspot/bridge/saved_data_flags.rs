//! The dirty flag of a mod's own 26.3 `SavedData`, such as JourneyMap's `PlayerData`.
//!
//! 26.3's class is one `private boolean dirty` (bytecode of `26.3.jar`): the constructor only
//! calls `Object`'s, `setDirty()` is a virtual `setDirty(true)`, `setDirty(boolean)` stores the
//! field and `isDirty()` reads it. The flag is kept in that field of the JVM object. A mod's
//! overrides run as the JVM selects them: this module answers only calls that reached the
//! game's own body.
//!
//! The mod loader names a call by the class the mod's bytecode names (`SymbolicCall.java`), so
//! `playerData.setDirty()` arrives as `PlayerData.setDirty()V`. The receiver decides, not that
//! name.
//!
//! Only an object whose constructor was answered here has a known flag. That leaves out every
//! object of the game's own subclasses, whose code sets the flag unseen, and any mod's subclass
//! of those: their shim constructors do not call `SavedData()`. Such a call is counted and
//! refused, and not left to `facade_saved_data.rs`, which would answer it from its own set.
//!
//! Nothing here reads, makes or writes saved data.
use super::*;

const OWNER: &str = "net/minecraft/world/level/saveddata/SavedData";
/// `Handles::record`: `SavedData()` was answered for this handle generation.
const KIND_SAVED_DATA: u8 = 40;

/// `setDirty()`: the object's virtual `setDirty(true)`, which may be the mod's. Run released.
pub(crate) struct Call<'l> {
    data: JObject<'l>,
}

impl<'l> Call<'l> {
    /// What the mod's override throws stays pending, and what it counts is its own.
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        env.call_method(&self.data, "setDirty", "(Z)V", &[JValue::Bool(1)])?;
        Ok(JObject::null())
    }
}

/// Whether `route` may name one of the class's members, perhaps through a subclass.
fn candidate(route: &Route) -> bool {
    let own = route.member.owner == OWNER;
    match route.kind {
        RouteKind::Virtual => {
            match (route.member.name.as_str(), route.member.descriptor.as_str()) {
                ("setDirty", "()V" | "(Z)V") | ("isDirty", "()Z") => true,
                ("<init>", _) => own,
                _ => false,
            }
        }
        RouteKind::InstanceField => own && route.member.name == "dirty",
        _ => false,
    }
}

impl State {
    /// Answers a member of a mod's own `SavedData`, or counts and refuses. `None` for a call that
    /// is not the class's, and for a counted call's placeholder, which the ordinary path names.
    pub(super) fn saved_data_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if !candidate(route)
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let Some(receiver) = receiver.filter(|value| placeholder_call(value).is_none()) else {
            return Ok(None);
        };
        if route.member.owner != OWNER
            && (!java_allocated(receiver) || !self.is_instance_of(env, recv, OWNER)?)
        {
            return Ok(None);
        }
        let answer = self.saved_data_member(env, route, receiver, recv, args)?;
        self.backend.host_calls += 1;
        if answer.is_none() {
            self.backend
                .session()
                .enter()
                .record_unknown_host_call(&route.member)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        Ok(answer)
    }

    /// `None` when the flag or the body is not known to be the game's.
    fn saved_data_member<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: &Value,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if !java_allocated(receiver)
            || !self.saved_data_flag_surface(env)?
            || !self.is_instance_of(env, recv, OWNER)?
            || !self.backend.host().jvm_saved_data_exact()
        {
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let made = self.handles.record(id);
        let done = |value| Ok(Some(Produced::Value(value, Arc::clone(&route.result))));
        if route.is_constructor {
            if made != 0 || route.member.descriptor != "()V" || arity != 0 {
                return Ok(None);
            }
            // The JVM made the field false, as in the game.
            self.handles.mark_record(id, KIND_SAVED_DATA);
            return done(Value::Void);
        }
        if made != KIND_SAVED_DATA {
            return Ok(None);
        }
        // By the game's class: a mod's class may have a `dirty` of its own.
        let class = <&JClass>::from(self.jclasses[OWNER].as_obj());
        let field = env.get_field_id(class, "dirty", "Z")?;
        match (
            route.kind,
            route.member.name.as_str(),
            route.member.descriptor.as_str(),
            arity,
        ) {
            (RouteKind::Virtual, "setDirty", "()V", 0) => Ok(Some(Produced::SavedData(Call {
                data: env.new_local_ref(recv)?,
            }))),
            (RouteKind::Virtual, "setDirty", "(Z)V", 1) => {
                let dirty = self.record_operand(env, args.unwrap(), 0, "Z")?.z()?;
                env.set_field_unchecked(recv, field, JValue::Bool(dirty.into()))?;
                done(Value::Void)
            }
            (RouteKind::Virtual, "isDirty", "()Z", 0)
            | (RouteKind::InstanceField, "dirty", "Z", 0) => {
                let ty = jni::signature::ReturnType::Primitive(jni::signature::Primitive::Boolean);
                let dirty = env.get_field_unchecked(recv, field, ty)?.z()?;
                done(Value::Int(dirty.into()))
            }
            _ => Ok(None),
        }
    }

    /// The pinned shim class, checked once per session (`Carriers.isSavedDataSurface`).
    fn saved_data_flag_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.saved_data_flag_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isSavedDataSurface", "()Z", &[])?
            .z()?;
        self.item_values.saved_data_flag_surface = Some(known);
        Ok(known)
    }
}

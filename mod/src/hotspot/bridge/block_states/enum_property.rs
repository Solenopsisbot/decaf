//! The JVM owns enum class initialization, constants and string labels.
//! Read the verified methods with the state released, exactly once, then
//! resume ordinary typed encoding in the same session.

use super::*;

type Entries<'l> = Vec<(JObject<'l>, String)>;

pub(crate) struct EnumProperty<'l> {
    route: Arc<Route>,
    args: Vec<Value>,
    class: JObject<'l>,
    provided: Option<JObjectArray<'l>>,
    plan: hotspot_api::blocks::EnumPlan,
    session: u64,
}

impl State {
    pub(in crate::hotspot::bridge) fn enum_property<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Arc<Route>,
        recv: &JObject,
        raw: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<Option<EnumProperty<'l>>, Fail> {
        if route.kind != RouteKind::Static
            || !recv.is_null()
            || route.member.owner != ENUM_PROPERTY
            || route.member.name != "create"
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let session = self.session_id;
        let Some(plan) =
            self.backend
                .model_context()
                .enum_property_plan(session, &route.member, args)
        else {
            return Ok(None);
        };
        let Some(raw) = raw else { return Ok(None) };
        if env.get_array_length(raw)? as usize != args.len() {
            return Ok(None);
        }
        let name = env.get_object_array_element(raw, 0)?;
        let class = env.get_object_array_element(raw, 1)?;
        use sha2::{Digest, Sha256};
        let digest = match plan.source() {
            Some(bytes) => JObject::from(env.new_string(format!("{:x}", Sha256::digest(bytes)))?),
            None => JObject::null(),
        };
        if name.is_null()
            || class.is_null()
            || !self.is_instance_of(env, &name, "java/lang/String")?
            || !self.is_instance_of(env, &class, "java/lang/Class")?
            || !Self::captured_property_shim(env, ENUM_PROPERTY)?
            || !env
                .call_static_method(
                    "decaf/rt/Carriers",
                    "isPropertyEnum",
                    "(Ljava/lang/Class;Ljava/lang/String;)Z",
                    &[JValue::Object(&class), JValue::Object(&digest)],
                )?
                .z()?
        {
            return Ok(None);
        }
        let provided = if args.len() == 3 {
            let array = env.get_object_array_element(raw, 2)?;
            if array.is_null() || !self.is_instance_of(env, &array, "[Ljava/lang/Enum;")? {
                return Ok(None);
            }
            Some(JObjectArray::from(array))
        } else {
            None
        };
        Ok(Some(EnumProperty {
            provided,
            route: Arc::clone(route),
            args: args.to_vec(),
            class,
            plan,
            session,
        }))
    }
}

impl<'l> EnumProperty<'l> {
    fn entries(&self, env: &mut JNIEnv<'l>) -> Result<Option<Entries<'l>>, Fail> {
        // Read the caller's actual selected objects. Only the captured
        // direction enum also admits a declaration-order subset.
        // Both 26.3 overloads obtain the enum universe. The constructor
        // builds its index from that universe, not just from ordinals.
        if let Some(raw) = &self.provided {
            let count = env.get_array_length(raw)?;
            if !self.plan.accepts_length(count as usize) {
                return Ok(None);
            }
            for i in 0..count {
                let element = env.get_object_array_element(raw, i)?;
                if element.is_null() {
                    return Ok(None);
                }
                env.delete_local_ref(element)?;
            }
        }
        // A pinned shim may declare unrelated methods with types outside
        // the launch classpath (Direction and JOML). Class.getEnumConstants
        // reflectively resolves those signatures. Its values() target is
        // known here, and the generated method clones the same universe.
        let values = if let Some(owner) = self.plan.captured_class() {
            let class = JClass::from(env.new_local_ref(&self.class)?);
            env.call_static_method(class, "values", format!("()[L{owner};"), &[])?
                .l()?
        } else {
            env.call_method(
                &self.class,
                "getEnumConstants",
                "()[Ljava/lang/Object;",
                &[],
            )?
            .l()?
        };
        if values.is_null() {
            return Ok(None);
        }
        let universe = JObjectArray::from(values);
        if env.get_array_length(&universe)? as usize != self.plan.size() {
            return Ok(None);
        }
        let array = self.provided.as_ref().unwrap_or(&universe);
        let count = env.get_array_length(array)?;
        if !self.plan.accepts_length(count as usize) {
            return Ok(None);
        }
        env.ensure_local_capacity(count + 8)?;
        let mut entries = Vec::with_capacity(self.plan.size());
        let mut previous = -1;
        for index in 0..count {
            let object = env.get_object_array_element(array, index)?;
            if object.is_null() {
                return Ok(None);
            }
            let actual = env.get_object_class(&object)?;
            if !env.is_same_object(&actual, &self.class)? {
                return Ok(None);
            }
            let ordinal = env.call_method(&object, "ordinal", "()I", &[])?.i()?;
            if ordinal <= previous || ordinal as usize >= self.plan.size() {
                return Ok(None);
            }
            let canonical = env.get_object_array_element(&universe, ordinal)?;
            if !env.is_same_object(&canonical, &object)? {
                return Ok(None);
            }
            env.delete_local_ref(canonical)?;
            previous = ordinal;
            env.delete_local_ref(actual)?;
            let getter = if self.plan.captured() {
                "name"
            } else {
                "getSerializedName"
            };
            let result = env
                .call_method(&object, getter, "()Ljava/lang/String;", &[])?
                .l()?;
            if result.is_null() {
                return Ok(None);
            }
            let name = JString::from(result);
            let serialized = string_value(env, &name)?;
            env.delete_local_ref(name)?;
            entries.push((object, serialized));
        }
        Ok(Some(entries))
    }

    pub(in crate::hotspot::bridge) fn run(self, env: &mut JNIEnv<'l>) -> Result<(Value, Arc<str>), Fail> {
        let entries = self.entries(env)?;
        let answer = retrying(env, |state, env| {
            if self.session != state.session_id || !state.routes.uses_facts(&state.facts) {
                return Err(Fail::Refuse("enum property changed session".into()));
            }
            if let Some(entries) = &entries {
                let constants = entries
                    .iter()
                    .map(|(raw, name)| {
                        let object = state.decode_value(env, raw, "Ljava/lang/Enum;")?;
                        Ok((object, name.clone()))
                    })
                    .collect::<Result<Vec<_>, Fail>>()?;
                if let Some(value) = self.plan.finish(self.session, &constants) {
                    state.backend.host_calls += 1;
                    return Ok(value);
                }
            }
            // Preserve the ordinary unknown route and its accounting on
            // invalid runtime labels, domains or constant objects.
            let arrays = state.boxed_arrays(env, &self.route, &self.args)?;
            state
                .backend
                .dispatch(&self.route, None, &self.args, &arrays)
        })?;
        Ok((answer, Arc::clone(&self.route.result)))
    }
}

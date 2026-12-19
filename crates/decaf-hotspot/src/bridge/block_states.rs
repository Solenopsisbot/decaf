//! Materialize a verified block definition as one Java object graph.
//! Java owns the cycle, so repeated reads keep reference identity even
//! across a collection and a discarded unregistered block is collectible.

use super::*;
use hotspot_api::blocks::{BlockHooks, DEFINITION, PropertySource, STATE};
mod enum_property;
pub(crate) use enum_property::EnumProperty;

const BLOCK: &str = "net/minecraft/world/level/block/Block";
const DEF_DESC: &str = "Lnet/minecraft/world/level/block/state/StateDefinition;";
const STATE_DESC: &str = "Lnet/minecraft/world/level/block/state/BlockState;";
const LIST: &str = "com/google/common/collect/ImmutableList";

pub(super) fn state_handle(handle: &HostRef) -> bool {
    matches!(
        handle.kind(),
        HostKind::JvmBlockDefinition | HostKind::JvmBlockState
    )
}

impl State {
    fn captured_property_shim(env: &mut JNIEnv, class: &str) -> Result<bool, Fail> {
        let name = env.new_string(class)?;
        let verified = env
            .call_static_method(
                "decaf/rt/Carriers",
                "isCapturedBlockStateProperty",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(&name)],
            )?
            .z()?;
        env.delete_local_ref(name)?;
        Ok(verified)
    }

    /// A primitive decoder accepts other numeric boxes, and even Boolean.
    /// Only Integer is the ABI used by the shim for the two bounds.
    pub(super) fn property_operands(
        &mut self,
        env: &mut JNIEnv,
        raw: &JObjectArray,
        count: usize,
    ) -> Result<bool, Fail> {
        if !matches!(count, 1 | 3) || env.get_array_length(raw)? as usize != count {
            return Ok(false);
        }
        for index in 0..count {
            let class = if index == 0 {
                "java/lang/String"
            } else {
                "java/lang/Integer"
            };
            let arg = env.get_object_array_element(raw, index as i32)?;
            if arg.is_null() || !self.is_instance_of(env, &arg, class)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Only actual boxed ABI operands from the pinned factory qualify.
    /// Unknown calls, incorrect arities and unsupported domains continue
    /// through the ordinary model route.
    pub(super) fn created_property(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        recv: &JObject,
        raw: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<Option<Value>, Fail> {
        if route.kind != RouteKind::Static
            || !recv.is_null()
            || route.member.name != "create"
            || !matches!(
                route.member.owner.as_str(),
                BOOLEAN_PROPERTY | INTEGER_PROPERTY
            )
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let Some(raw) = raw else { return Ok(None) };
        let Some(value) = hotspot_api::blocks::factory(self.session_id, &route.member, args) else {
            return Ok(None);
        };
        if route.member.owner == INTEGER_PROPERTY
            && !self.backend.host().can_capture_property_bounds()
            && !env
                .call_static_method(
                    "decaf/rt/IntegerBounds",
                    "verified",
                    "([Ljava/lang/Object;)Z",
                    &[JValue::Object(raw)],
                )?
                .z()?
        {
            return Ok(None);
        }
        if !self.property_operands(env, raw, args.len())? {
            return Ok(None);
        }
        if !matches!(&value,Value::Host(property) if self.exact_shim_class(property).is_some()) {
            return Ok(None);
        }
        self.backend.host_calls += 1;
        Ok(Some(value))
    }

    /// Include intermediate vanilla classes, even when the constructor
    /// reference is to a more specific base. No mod methods run here.
    pub(super) fn constructor_hooks(
        &mut self,
        env: &mut JNIEnv,
        recv: &JObject,
        ctor: &MethodRef,
    ) -> Result<BlockHooks, Fail> {
        let mut bases = Vec::new();
        let mut class = env.get_object_class(recv)?;
        while let Some(parent) = env.get_superclass(&class)? {
            env.delete_local_ref(class)?;
            class = parent;
            let name = JString::from(
                env.call_method(&class, "getName", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            let internal = string_value(env, &name)?.replace('.', "/");
            env.delete_local_ref(name)?;
            if internal == "java/lang/Object" {
                break;
            }
            bases.push(internal);
        }
        env.delete_local_ref(class)?;
        let hooks = self
            .backend
            .model_context()
            .block_hooks(ctor, &bases)
            .map_err(native_fail)?;
        if hooks.graph || hooks.register {
            self.backend.host_calls += 1;
        }
        Ok(hooks)
    }

    fn count_block_call(&mut self, member: &MethodRef) -> Result<(), Fail> {
        self.backend.host_calls += 1;
        self.backend
            .model_context()
            .record_unknown_host_call(member)
            .map_err(native_fail)
    }

    /// Called after the ordinary constructor route, including its counts.
    /// Read only static final fields declared in the already-initialized
    /// receiver chain. Use the actual JVM objects, never alias guesses
    /// from field names or a synthesized run of the mod's initializer.
    pub(super) fn capture_block_definition(
        &mut self,
        env: &mut JNIEnv,
        (route, hooks): (&Route, BlockHooks),
        receiver: &Value,
        recv: &JObject,
        args: &[Value],
        raw: Option<&JObjectArray>,
    ) -> Result<(), Fail> {
        if !java_allocated(receiver)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(());
        }
        if args.len() == 2 {
            let Some(raw) = raw else { return Ok(()) };
            if env.get_array_length(raw)? != 2 {
                return Ok(());
            }
            let supplier = env.get_object_array_element(raw, 1)?;
            if supplier.is_null()
                || !self.is_instance_of(env, &supplier, "java/util/function/Supplier")?
            {
                return Ok(());
            }
        }
        let Some(plan) =
            self.backend
                .model_context()
                .block_declaration(hooks, &route.member, receiver, args)
        else {
            return Ok(());
        };
        if !self.is_instance_of(env, recv, BLOCK)? {
            return Ok(());
        }
        let mut values = Vec::with_capacity(plan.fields().len());
        let mut chain = vec![env.get_object_class(recv)?];
        for source in plan.fields() {
            let value = match source {
                PropertySource::Captured(value) => value.clone(),
                PropertySource::Static { depth, field } => {
                    while chain.len() <= *depth {
                        let Some(parent) =
                            env.get_superclass(chain.last().expect("receiver class"))?
                        else {
                            return Ok(());
                        };
                        chain.push(parent);
                    }
                    let cls = &chain[*depth];
                    let name = JString::from(
                        env.call_method(cls, "getName", "()Ljava/lang/String;", &[])?
                            .l()?,
                    );
                    let actual: String = env.get_string(&name)?.into();
                    if actual.replace('.', "/") != field.owner {
                        return Ok(());
                    }
                    let object = env
                        .get_static_field(cls, &field.name, &field.descriptor)?
                        .l()?;
                    let value = self.decode_value(env, &object, &field.descriptor)?;
                    env.delete_local_ref(object)?;
                    value
                }
            };
            let Value::Host(p) = &value else {
                return Ok(());
            };
            let Some(class) = self.exact_shim_class(p) else {
                return Ok(());
            };
            if !matches!(
                p.kind(),
                HostKind::BlockStateProperty | HostKind::JvmProperty
            ) || (matches!(source, PropertySource::Captured(_))
                && !Self::captured_property_shim(env, class)?)
            {
                return Ok(());
            }
            values.push(value);
        }
        plan.finish(self.backend.host(), &values);
        Ok(())
    }

    /// Leave unsupported uses on the usual counted path, including a
    /// String spelling an enum marker. Only the boxed route sees the JVM
    /// object that proves an enum operand really is one.
    pub(super) fn block_answer(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        raw: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<Option<Value>, Fail> {
        let Some(value @ Value::Host(handle)) = receiver else {
            return Ok(None);
        };
        let typed = state_handle(handle);
        if !typed
            && !(java_allocated(value)
                && matches!(
                    route.member.name.as_str(),
                    "stateDefinition"
                        | "getStateDefinition"
                        | "registerDefaultState"
                        | "defaultBlockState"
                ))
        {
            return Ok(None);
        }
        if !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !matches!(route.kind, RouteKind::InstanceField | RouteKind::Virtual)
            || route.is_constructor
        {
            return Ok(None);
        }
        if let Some(call) = args.iter().find_map(placeholder_call) {
            return Err(Fail::Placeholder(call));
        }
        if matches!(args.first(),Some(Value::Host(h)) if h.kind()==HostKind::JvmProperty && !h.property_created_in(self.session_id))
        {
            return Ok(None);
        }
        if route.member.name == "registerDefaultState"
            && route.member.descriptor == "(Lnet/minecraft/world/level/block/state/BlockState;)V"
            && self.backend.host().hooked_default_write(value)
        {
            self.count_block_call(&route.member)?;
            // A counted void call publishes no default. Every observation
            // of this owner's default stays on the refusal path.
            return Ok(Some(Value::Void));
        }
        if typed
            && (matches!(args, [_, Value::Ref(Some(_))])
                || matches!(args,[_,Value::Host(h)] if h.kind()==HostKind::JarObject))
        {
            let Some(raw) = raw else { return Ok(None) };
            let operand = env.get_object_array_element(raw, 1)?;
            if operand.is_null() || !self.is_instance_of(env, &operand, "java/lang/Enum")? {
                return Ok(None);
            }
        }
        if let Some(answer) = self
            .backend
            .host()
            .jvm_block_call(&route.member, value, args)
            .map_err(native_fail)?
        {
            self.backend.host_calls += 1;
            return Ok(Some(answer));
        }
        Ok(None)
    }

    /// Hand the state back before any class initializer can run, then
    /// validate the complete inheritance surface once for the whole graph.
    /// Every allocation still goes through encode_single's normal exact
    /// shim gate. The fields are those of the declaring shims even if a
    /// mod subclass shadows Block.stateDefinition.
    pub(super) fn encode_block_graph<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        requested: &Value,
        ty: &str,
    ) -> Result<JObject<'l>, Fail> {
        let Value::Host(handle) = requested else {
            return Err(Fail::Refuse("untyped block graph".into()));
        };
        self.require_initialized(DEFINITION)?;
        self.require_initialized(STATE)?;
        self.require_initialized(LIST)?;
        if !env
            .call_static_method("decaf/rt/Carriers", "isBlockStateSurface", "()Z", &[])?
            .z()?
        {
            return Err(Fail::Refuse("unaudited block state shim hierarchy".into()));
        }
        let (block, definition, states) = self
            .backend
            .host()
            .jvm_block_graph(handle)
            .ok_or_else(|| Fail::Refuse("incomplete block state graph".into()))?;
        let Some(id) = self.handles.id(&block) else {
            return Err(Fail::Refuse("unlinked block".into()));
        };
        let owner = self.object_for(env, id)?;
        if owner.is_null() || !self.is_instance_of(env, &owner, BLOCK)? {
            return Err(Fail::Refuse("block owner is not live".into()));
        }
        let field = env.get_field_id(BLOCK, "stateDefinition", DEF_DESC)?;
        if !env
            .get_field_unchecked(&owner, field, jni::signature::ReturnType::Object)?
            .l()?
            .is_null()
        {
            return Err(Fail::Refuse("block definition already bound".into()));
        }
        let requested_type = ty
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .unwrap_or(ty);
        let def = self.encode_single(env, definition.clone(), DEF_DESC, true)?;
        env.set_field(&def, "owner", "Ljava/lang/Object;", JValue::Object(&owner))?;
        let objects = env.new_object_array(states.len() as i32, STATE, JObject::null())?;
        let mut result = if requested == &definition {
            Some(env.new_local_ref(&def)?)
        } else {
            None
        };
        for (i, state) in states.into_iter().enumerate() {
            let wanted = requested == &state;
            let object = self.encode_single(env, state, STATE_DESC, true)?;
            env.set_field(
                &object,
                "owner",
                "Ljava/lang/Object;",
                JValue::Object(&owner),
            )?;
            env.set_object_array_element(&objects, i as i32, &object)?;
            if wanted {
                result = Some(object)
            } else {
                env.delete_local_ref(object)?
            }
        }
        let result = result.ok_or_else(|| Fail::Refuse("nonmember block state".into()))?;
        if !self.is_instance_of(env, &result, requested_type)? {
            return Err(Fail::Refuse(format!("block state does not implement {ty}")));
        }
        let list = env
            .call_static_method(
                LIST,
                "copyOf",
                "([Ljava/lang/Object;)Lcom/google/common/collect/ImmutableList;",
                &[JValue::Object(&objects)],
            )?
            .l()?;
        env.set_field(
            &def,
            "states",
            "Lcom/google/common/collect/ImmutableList;",
            JValue::Object(&list),
        )?;
        env.set_field_unchecked(&owner, field, JValue::Object(&def))?;
        Ok(result)
    }
}

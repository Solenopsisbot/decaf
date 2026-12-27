//! JVM-owned 26.3 attribute builders: a mod's own `Attribute`, `AttributeSupplier.Builder`,
//! `LivingEntity.createLivingAttributes()` and the `Mob`, `Monster`, `Animal` and `AbstractHorse`
//! factories that call it.
//!
//! The factories are replayed call by call from their 26.3 bytecode
//! (`crate::runtime::living_attributes`). Where the launch puts BetterEnd's pinned handler at
//! the return of `createLivingAttributes()`, the mod's own `EndAttributes` method runs there, on
//! the real builder and with the state released: its class initializer registers the mod's
//! attribute, and what it throws or is refused reaches the caller.
//!
//! **What a builder keeps.** `add` checks what the game would read and returns the builder. The
//! instances it would hold are not kept, because nothing here can say what they are: a vanilla
//! attribute's default is not modelled. So `build()`, `FabricDefaultAttributeRegistry.register`,
//! `AttributeSupplier`'s members and both fields stay with the host, which counts them. **No
//! attribute reaches the game through this module.** Once a builder is given to `build` or
//! `register` it is frozen in the game, and a later `add` is counted too.
//!
//! A counted placeholder is refused as a holder, and so is a holder whose attribute was made by a
//! counted constructor. The getters of a mod's `Attribute`, `setSentiment` and `getStyle` stay
//! counted.
use super::*;
use crate::runtime::living_attributes::{Factory, LIVING_ATTRIBUTES, ReturnHandler};
use jni::objects::JClass;

const ATTRIBUTE: &str = "net/minecraft/world/entity/ai/attributes/Attribute";
const ATTRIBUTES: &str = "net/minecraft/world/entity/ai/attributes/Attributes";
const SUPPLIER: &str = "net/minecraft/world/entity/ai/attributes/AttributeSupplier";
const BUILDER: &str = "net/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder";
const FABRIC: &str =
    "net/fabricmc/fabric/api/object/builder/v1/entity/FabricDefaultAttributeRegistry";
const HOLDER_DESC: &str = "Lnet/minecraft/core/Holder;";
const OBJECT_DESC: &str = "Ljava/lang/Object;";
const BUILDER_DESC: &str = "Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;";
const CREATE: &str = "()Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;";
const ADD: &str = "(Lnet/minecraft/core/Holder;)Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;";
const ADD_BASE: &str = "(Lnet/minecraft/core/Holder;D)Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;";
const HANDLER: &str = "(Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;)Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;";
const REGISTER: &str = "(Lnet/minecraft/world/entity/EntityType;Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;)V";
const SET_SYNCABLE: &str = "(Z)Lnet/minecraft/world/entity/ai/attributes/Attribute;";

/// `Handles::record` kinds: a constructed `Attribute`, an open `Builder`, and one the game froze.
const KIND_ATTRIBUTE: u8 = 32;
const KIND_BUILDER: u8 = 33;
const KIND_FROZEN: u8 = 34;

pub(crate) enum Call<'l> {
    /// `AttributeSupplier.builder()`: `new Builder()`, through its own constructor route.
    New,
    /// `createLivingAttributes()`, then what each later factory up to `factory` adds.
    Create {
        factory: Factory,
        handler: Option<ReturnHandler>,
        session: u64,
    },
    /// `add(holder)` of a holder that is no vanilla constant.
    Add {
        receiver: JObject<'l>,
        holder: JObject<'l>,
    },
}

/// The handler's class, from the loader the mods run in.
fn mod_class<'l>(env: &mut JNIEnv<'l>, name: &str) -> Result<JClass<'l>, Fail> {
    let loader = env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")?
        .l()?;
    if loader.is_null() {
        return Err(Fail::Refuse(
            "no mod loader for an attribute handler".into(),
        ));
    }
    let name = env.new_string(name)?;
    Ok(env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )?
        .l()?
        .into())
}

fn constant<'l>(env: &mut JNIEnv<'l>, name: &str) -> Result<JObject<'l>, Fail> {
    Ok(env
        .call_static_method(
            ATTRIBUTES,
            format!("$decaf$get${name}"),
            format!("(){HOLDER_DESC}"),
            &[],
        )?
        .l()?)
}

/// `builder.add(Attributes.name)`, or `add(Attributes.name, base)`, through the builder's route.
fn add(env: &mut JNIEnv, builder: &JObject, name: &str, base: Option<f64>) -> Result<(), Fail> {
    let holder = constant(env, name)?;
    let same = match base {
        None => env.call_method(builder, "add", ADD, &[JValue::Object(&holder)])?,
        Some(base) => env.call_method(
            builder,
            "add",
            ADD_BASE,
            &[JValue::Object(&holder), JValue::Double(base)],
        )?,
    }
    .l()?;
    env.delete_local_ref(same)?;
    env.delete_local_ref(holder)?;
    Ok(())
}

/// The 26.3 bodies, with `handler` at the return of `createLivingAttributes()`.
fn create<'l>(
    env: &mut JNIEnv<'l>,
    factory: Factory,
    handler: Option<(&JClass, &str)>,
) -> Result<JObject<'l>, Fail> {
    let builder = env
        .call_static_method(SUPPLIER, "builder", CREATE, &[])?
        .l()?;
    for name in LIVING_ATTRIBUTES {
        add(env, &builder, name, None)?;
    }
    if let Some((class, name)) = handler {
        // The Mixin's handler drops the result (`pop`) and leaves the return value alone.
        let dropped = env
            .call_static_method(class, name, HANDLER, &[JValue::Object(&builder)])?
            .l()?;
        env.delete_local_ref(dropped)?;
    }
    for (name, base) in factory.chain().iter().flat_map(|step| step.adds()) {
        add(env, &builder, name, *base)?;
    }
    Ok(builder)
}

/// Whether `attribute` runs 26.3's own `getDefaultValue()`, which the instance's constructor calls.
fn own_default(env: &mut JNIEnv, attribute: &JObject) -> Result<bool, Fail> {
    let class = env.get_object_class(attribute)?;
    let name = env.new_string("getDefaultValue")?;
    let none = env.new_object_array(0, "java/lang/Class", JObject::null())?;
    let method = env
        .call_method(
            &class,
            "getMethod",
            "(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;",
            &[JValue::Object(&name), JValue::Object(&none)],
        )?
        .l()?;
    let declaring = env
        .call_method(&method, "getDeclaringClass", "()Ljava/lang/Class;", &[])?
        .l()?;
    let attribute = env.find_class(ATTRIBUTE)?;
    Ok(env.is_same_object(&declaring, &attribute)?)
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::New => Ok(env.new_object(BUILDER, "()V", &[])?),
            Self::Create {
                factory,
                handler,
                session,
            } => {
                let class = match handler {
                    Some(handler) => Some((mod_class(env, handler.class)?, handler.name)),
                    None => None,
                };
                let builder = create(
                    env,
                    factory,
                    class.as_ref().map(|(class, name)| (class, *name)),
                )?;
                retrying(env, |state, _| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale attribute builder".into()));
                    }
                    state.item_values.attribute_handler_ran |= handler.is_some();
                    Ok(())
                })?;
                Ok(builder)
            }
            Self::Add { receiver, holder } => {
                // `AttributeInstance.<init>`: `holder.value().getDefaultValue()`.
                let before = item_values::counted_total(env)?;
                let value = env
                    .call_method(&holder, "value", format!("(){OBJECT_DESC}"), &[])?
                    .l()?;
                if item_values::counted_total(env)? != before || value.is_null() {
                    return Err(Fail::Refuse("the holder's attribute is not known".into()));
                }
                retrying(env, |state, env| {
                    state.refuse_placeholder_object(env, &value, OBJECT_DESC)?;
                    let known = state.is_instance_of(env, &value, ATTRIBUTE)? && {
                        let decoded = state.decode_value(env, &value, OBJECT_DESC)?;
                        state
                            .handles
                            .id(&decoded)
                            .is_some_and(|id| state.handles.record(id) == KIND_ATTRIBUTE)
                    };
                    if !known {
                        return Err(Fail::Refuse(
                            "the holder's value is no attribute a mod constructed".into(),
                        ));
                    }
                    Ok(())
                })?;
                if !own_default(env, &value)? {
                    return Err(Fail::Refuse(
                        "a mod's attribute overrides getDefaultValue".into(),
                    ));
                }
                Ok(receiver)
            }
        }
    }
}

impl State {
    /// The pinned shim classes, checked once per session (`Carriers.isAttributeBuilderSurface`).
    /// The replay loads no factory's class, but each one's route and superclass are those files'.
    fn attribute_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.attribute_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isAttributeBuilderSurface", "()Z", &[])?
            .z()?;
        self.item_values.attribute_surface = Some(known);
        Ok(known)
    }

    pub(super) fn attribute_builder_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let (owner, name, desc) = (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str());
        let factory = Factory::of(owner, name);
        if factory.is_none()
            && !matches!(
                (owner, name),
                (SUPPLIER, "builder")
                    | (BUILDER, "<init>" | "add" | "build")
                    | (ATTRIBUTE, "<init>" | "setSyncable")
                    | (FABRIC, "register")
            )
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.attribute_surface(env)?
        {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        if route.kind == RouteKind::Static {
            if !recv.is_null() {
                return Ok(None);
            }
            if owner == FABRIC {
                // Counted by the host. In the game it builds the supplier, which freezes this.
                if desc == REGISTER && arity == 2 {
                    let builder = env.get_object_array_element(args.unwrap(), 1)?;
                    self.freeze_attribute_builder(env, &builder)?;
                }
                return Ok(None);
            }
            if desc != CREATE || arity != 0 {
                return Ok(None);
            }
            let call = if let Some(factory) = factory {
                let Some(handler) = self.backend.host().living_attributes(factory) else {
                    return Ok(None);
                };
                // In the game the handler's class has registered its attribute by the freeze. A
                // first run after it would register too late.
                if handler.is_some()
                    && !self.entity_types_open()
                    && !self.item_values.attribute_handler_ran
                {
                    return Ok(None);
                }
                Call::Create {
                    factory,
                    handler,
                    session: self.session_id,
                }
            } else if owner == SUPPLIER {
                Call::New
            } else {
                return Ok(None);
            };
            self.backend.host_calls += 1;
            return Ok(Some(Produced::AttributeBuilder(call)));
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || !java_allocated(receiver)
            || !self.is_instance_of(env, recv, owner)?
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
        let made = self.handles.record(id);
        let answer = match (owner, name, desc, arity) {
            // `Object.<init>` and four stores. `sentiment` is left to its counted getter.
            (ATTRIBUTE, "<init>", "(Ljava/lang/String;D)V", 2)
                if made == 0 && self.backend.host().attribute_member_exact(r) =>
            {
                let args = args.unwrap();
                let text = self.record_operand(env, args, 0, "Ljava/lang/String;")?;
                let default = self.record_operand(env, args, 1, "D")?;
                env.set_field(recv, "defaultValue", "D", default.borrow())?;
                env.set_field(recv, "descriptionId", "Ljava/lang/String;", text.borrow())?;
                self.handles.mark_record(id, KIND_ATTRIBUTE);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            }
            // `syncable = value; return this`.
            (ATTRIBUTE, "setSyncable", SET_SYNCABLE, 1)
                if made == KIND_ATTRIBUTE && self.backend.host().attribute_member_exact(r) =>
            {
                let value = self.record_operand(env, args.unwrap(), 0, "Z")?;
                env.set_field(recv, "syncable", "Z", value.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            }
            (BUILDER, "<init>", "()V", 0)
                if made == 0 && self.backend.host().attribute_builder_exact() =>
            {
                self.handles.mark_record(id, KIND_BUILDER);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            }
            (BUILDER, "add", ADD, 1) | (BUILDER, "add", ADD_BASE, 2)
                if made == KIND_BUILDER && self.backend.host().attribute_builder_exact() =>
            {
                let holder = self
                    .record_operand(env, args.unwrap(), 0, HOLDER_DESC)?
                    .l()?;
                if holder.is_null() {
                    return Err(Fail::Refuse("null attribute holder".into()));
                }
                let value = self.decode_value(env, &holder, HOLDER_DESC)?;
                if self.backend.host().is_vanilla_attribute_holder(&value) {
                    Produced::GlobalObject(env.new_local_ref(recv)?)
                } else {
                    Produced::AttributeBuilder(Call::Add {
                        receiver: env.new_local_ref(recv)?,
                        holder,
                    })
                }
            }
            (BUILDER, "build", _, _) => {
                self.freeze_attribute_builder(env, recv)?;
                return Ok(None);
            }
            _ => return Ok(None),
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }

    /// The game's `build()` ends what `add` may do to this builder without a check.
    fn freeze_attribute_builder(&mut self, env: &mut JNIEnv, object: &JObject) -> Result<(), Fail> {
        if object.is_null() || !self.is_instance_of(env, object, BUILDER)? {
            return Ok(());
        }
        let value = self.decode_value(env, object, BUILDER_DESC)?;
        if let Some(id) = self.handles.id(&value)
            && self.handles.record(id) == KIND_BUILDER
        {
            self.handles.mark_record(id, KIND_FROZEN);
        }
        Ok(())
    }
}

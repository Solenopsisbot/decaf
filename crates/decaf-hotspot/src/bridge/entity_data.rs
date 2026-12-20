//! `SynchedEntityData.defineId` on HotSpot (wave 1220 P4), with the accessor it returns as a real
//! JVM `EntityDataAccessor` holding the exact serializer object the mod passed.
//!
//! 26.3 `defineId(Class, EntityDataSerializer)` (`javap -c -p`, logging aside: the debug-only
//! caller check never runs at the server's INFO level) is
//! `id = ID_REGISTRY.define(clazz); if (id > 254) throw new IllegalArgumentException("Data value
//! id is too big with " + id + "! (Max is 254)"); return serializer.createAccessor(id);`.
//! `ClassTreeIdRegistry.define` answers the nearest class in `clazz`'s superclass chain that has
//! defined an id, plus one (0 if none has), and stores it for `clazz` before that check
//! (`StdHost::take_entity_data_id`). `EntityDataSerializer.createAccessor` is an interface
//! default, `new EntityDataAccessor<>(id, this)`, which every vanilla serializer inherits; and
//! the accessor is a record whose canonical constructor stores both fields.
//!
//! The registry's answer depends on what ran before: every superclass's initializer, vanilla
//! ones included. It is exact here only when
//!
//! * the caller is `clazz` itself (the frame after the shim's), so the JVM has initialized
//!   every superclass, and each mod superclass's own `defineId` calls have already come
//!   through this model;
//! * every vanilla class in the chain is in the captured JDK 25 pool table
//!   (`vanilla_entity_data_pool`), which is what its vanilla initializer defines; and
//! * no selected game-target mixin may change a vanilla initializer's pool
//!   (`GameMixins.syncedData`; HotSpot never applies one, the real game would).
//!
//! Otherwise the call is counted here ([`State::entity_data_answer`]), never passed on to the
//! host's older uncounted `entity_registration::define_id`, and the class's pool, with every
//! subclass's, is unknown from then on (`StdHost::forget_entity_data_ids`): the real registry
//! took an id there.
use super::*;

const SYNCHED: &str = "net/minecraft/network/syncher/SynchedEntityData";
const ACCESSOR: &str = "net/minecraft/network/syncher/EntityDataAccessor";
const SERIALIZER: &str = "net/minecraft/network/syncher/EntityDataSerializer";
const SERIALIZER_DESC: &str = "Lnet/minecraft/network/syncher/EntityDataSerializer;";
const DEFINE_ID: &str = "(Ljava/lang/Class;Lnet/minecraft/network/syncher/EntityDataSerializer;)Lnet/minecraft/network/syncher/EntityDataAccessor;";
const ACCESSOR_CTOR: &str = "(ILnet/minecraft/network/syncher/EntityDataSerializer;)V";
const ID_REGISTRY: &str = "net/minecraft/util/ClassTreeIdRegistry";

/// `GameMixins.targetedType`: a selected game-target mixin names the runtime class of `object`,
/// a superclass or an interface of either, so a method the JVM dispatches on `object` (the
/// serializer's `createAccessor`) may not be its 26.3 body.
fn targeted_type(env: &mut JNIEnv, object: &JObject) -> Result<bool, Fail> {
    Ok(env
        .call_static_method(
            "decaf/rt/GameMixins",
            "targetedType",
            "(Ljava/lang/Object;)Z",
            &[JValue::Object(object)],
        )?
        .z()?)
}

pub(crate) enum Call<'l> {
    /// `serializer.createAccessor(id)`, dispatched by the JVM on the mod's own serializer object.
    CreateAccessor { serializer: JObject<'l>, id: i32 },
    /// The interface default's body: `new EntityDataAccessor<>(id, this)`.
    NewAccessor { serializer: JObject<'l>, id: i32 },
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::CreateAccessor { serializer, id } => Ok(env
                .call_method(
                    &serializer,
                    "createAccessor",
                    format!("(I)L{ACCESSOR};"),
                    &[JValue::Int(id)],
                )?
                .l()?),
            Self::NewAccessor { serializer, id } => {
                // The record's own constructor route stores the fields; a counted one would
                // hand back an accessor with id 0 and no serializer.
                let before = item_values::counted_total(env)?;
                let made = env.new_object(
                    ACCESSOR,
                    ACCESSOR_CTOR,
                    &[JValue::Int(id), JValue::Object(&serializer)],
                )?;
                if item_values::counted_total(env)? != before {
                    return Err(Fail::Refuse("entity data accessor was counted".into()));
                }
                Ok(made)
            }
        }
    }
}

impl State {
    fn entity_data_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.entity_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isEntityDataSurface", "()Z", &[])?
            .z()?;
        self.item_values.entity_surface = Some(known);
        Ok(known)
    }

    /// `class` and its superclasses below `Object`, as internal names; `None` if a game-target
    /// mixin may change one's synced data pool, or if the walk reaches a null superclass before
    /// `java.lang.Object` (an interface or primitive class, or `Object` itself): 26.3's
    /// `ClassTreeIdRegistry.getLastIdFor` never tests for null and throws `NullPointerException`
    /// there, storing nothing (review P1-2, JDK 25 run of the real class).
    fn synced_data_chain(
        &mut self,
        env: &mut JNIEnv,
        class: &JObject,
    ) -> Result<Option<Vec<String>>, Fail> {
        let mut chain = Vec::new();
        let mut current = env.new_local_ref(class)?;
        loop {
            let name: JString = env
                .call_method(&current, "getName", "()Ljava/lang/String;", &[])?
                .l()?
                .into();
            let dotted: String = env.get_string(&name)?.into();
            if dotted == "java.lang.Object" {
                return Ok((!chain.is_empty()).then_some(chain));
            }
            let tainted = env
                .call_static_method(
                    "decaf/rt/GameMixins",
                    "syncedData",
                    "(Ljava/lang/String;)Z",
                    &[JValue::Object(&name)],
                )?
                .z()?;
            if tainted {
                return Ok(None);
            }
            chain.push(dotted.replace('.', "/"));
            current = env
                .call_method(&current, "getSuperclass", "()Ljava/lang/Class;", &[])?
                .l()?;
            if current.is_null() {
                return Ok(None);
            }
        }
    }

    /// The id `ClassTreeIdRegistry.define(class)` takes, taken in the host's registry, when the
    /// checks in the module docs hold; `None` (no id taken) otherwise.
    fn define_data_id(
        &mut self,
        env: &mut JNIEnv,
        class: &JObject,
        serializer: &JObject,
    ) -> Result<Option<u16>, Fail> {
        // A null serializer throws from `createAccessor`, after the id is taken.
        if serializer.is_null() || !self.is_instance_of(env, serializer, SERIALIZER)? {
            return Ok(None);
        }
        let caller = env
            .call_static_method(
                "decaf/rt/GameMixins",
                "syncedDataCaller",
                "()Ljava/lang/Class;",
                &[],
            )?
            .l()?;
        if caller.is_null() || !env.is_same_object(&caller, class)? {
            return Ok(None);
        }
        let Some(chain) = self.synced_data_chain(env, class)? else {
            return Ok(None);
        };
        self.refuse_placeholder_object(env, serializer, SERIALIZER_DESC)?;
        Ok(self.backend.host().take_entity_data_id(&chain))
    }

    /// The models of this module. On the pinned surface a `defineId` call they do not answer is
    /// counted here (review P2-1): passed on, it would reach the host's older
    /// `entity_registration::define_id`, which answers an approximate id without counting.
    pub(super) fn entity_data_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let define = r.owner == SYNCHED
            && r.name == "defineId"
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts);
        let answer = self.entity_data_model(env, route, receiver, recv, args)?;
        if answer.is_none() && define {
            self.backend.host_calls += 1;
            self.backend
                .model_context()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        Ok(answer)
    }

    fn entity_data_model<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let owner = r.owner.as_str();
        if !matches!(owner, SYNCHED | ACCESSOR | SERIALIZER)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        if owner == SYNCHED && r.name != "defineId"
            || owner == SERIALIZER && r.name != "createAccessor"
        {
            return Ok(None);
        }
        if !self.entity_data_surface(env)? {
            return Ok(None);
        }
        // A selected game-target mixin on any class whose 26.3 bytecode these answers stand for
        // leaves the call unanswered: passed on to the host, or for `defineId` counted by
        // `entity_data_answer`, after the class's pool is marked unknown below. `createAccessor` is an interface call resolved on
        // the serializer object's own class chain: that chain is checked (`targeted_type`) where
        // the serializer is known. `EntityDataSerializers` is none of these: its constants are
        // objects the JVM handed the mod, and `defineId` never reaches the class.
        let mut targeted =
            self.mixin_targeted(env, &[SYNCHED, ACCESSOR, SERIALIZER, ID_REGISTRY])?;
        if owner == SERIALIZER {
            targeted |= targeted_type(env, recv)?;
        }
        if targeted && owner != SYNCHED {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let desc = r.descriptor.as_str();
        if owner == SYNCHED {
            if route.kind != RouteKind::Static || !recv.is_null() || desc != DEFINE_ID || arity != 2
            {
                return Ok(None);
            }
            let args = args.unwrap();
            let class = env.get_object_array_element(args, 0)?;
            let serializer = env.get_object_array_element(args, 1)?;
            // A null class throws in the registry before any id is taken; counted.
            if class.is_null() || !self.is_instance_of(env, &class, "java/lang/Class")? {
                return Ok(None);
            }
            let name: JString = env
                .call_method(&class, "getName", "()Ljava/lang/String;", &[])?
                .l()?
                .into();
            let name = String::from(env.get_string(&name)?).replace('.', "/");
            // From here the real registry takes an id for `class` whatever happens next, so a
            // call not answered leaves its pool unknown.
            let answer = if targeted || targeted_type(env, &serializer)? {
                Ok(None)
            } else {
                self.define_data_id(env, &class, &serializer)
            };
            let id = match answer {
                Ok(Some(id)) => id,
                other => {
                    self.backend.host().forget_entity_data_ids(&name);
                    return other.map(|_| None);
                }
            };
            self.backend.host_calls += 1;
            if id > 254 {
                return Err(Fail::Throw {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(format!("Data value id is too big with {id}! (Max is 254)")),
                });
            }
            return Ok(Some(Produced::EntityData(Call::CreateAccessor {
                serializer,
                id: i32::from(id),
            })));
        }
        if route.kind != RouteKind::Virtual || recv.is_null() {
            return Ok(None);
        }
        let answer = if owner == SERIALIZER {
            // Reaching this route means the receiver's class inherits the default (or calls it
            // with `EntityDataSerializer.super`): its body is exact for any serializer.
            if desc != format!("(I)L{ACCESSOR};")
                || arity != 1
                || !self.is_instance_of(env, recv, SERIALIZER)?
            {
                return Ok(None);
            }
            self.refuse_placeholder_object(env, recv, SERIALIZER_DESC)?;
            let id = self.record_operand(env, args.unwrap(), 0, "I")?.i()?;
            Produced::EntityData(Call::NewAccessor {
                serializer: env.new_local_ref(recv)?,
                id,
            })
        } else {
            let Some(receiver) = receiver else {
                return Ok(None);
            };
            if !java_allocated(receiver) || !self.is_instance_of(env, recv, ACCESSOR)? {
                return Ok(None);
            }
            let Some(id) = self
                .handles
                .id(receiver)
                .filter(|id| self.handles.java_origin(*id))
            else {
                return Ok(None);
            };
            let made = self.handles.record(id) == item_values::kind::ACCESSOR;
            let name = r.name.as_str();
            if route.is_constructor {
                if self.handles.record(id) != 0 || desc != ACCESSOR_CTOR || arity != 2 {
                    return Ok(None);
                }
                let args = args.unwrap();
                let index = self.record_operand(env, args, 0, "I")?;
                let serializer = self.record_operand(env, args, 1, SERIALIZER_DESC)?;
                env.set_field(recv, "id", "I", index.borrow())?;
                env.set_field(recv, "serializer", SERIALIZER_DESC, serializer.borrow())?;
                self.handles.mark_record(id, item_values::kind::ACCESSOR);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            } else if !made || arity > 1 {
                return Ok(None);
            } else if name == "id" && desc == "()I" && arity == 0 {
                item_values::read_field(env, recv, "id", "I", route)?
            } else if name == "hashCode" && desc == "()I" && arity == 0 {
                // `return this.id;`
                item_values::read_field(env, recv, "id", "I", route)?
            } else if name == "serializer" && desc == format!("(){SERIALIZER_DESC}") && arity == 0 {
                item_values::read_field(env, recv, "serializer", SERIALIZER_DESC, route)?
            } else if name == "equals" && desc == "(Ljava/lang/Object;)Z" && arity == 1 {
                // `this == o || o != null && getClass() == o.getClass() && id == o.id`; the class
                // is final, so the class test is `instanceof`.
                let other = env.get_object_array_element(args.unwrap(), 0)?;
                let equal = if env.is_same_object(recv, &other)? {
                    true
                } else if other.is_null() || !self.is_instance_of(env, &other, ACCESSOR)? {
                    false
                } else {
                    let value = self.decode_value(env, &other, &format!("L{ACCESSOR};"))?;
                    let ours = self
                        .handles
                        .id(&value)
                        .filter(|o| self.handles.java_origin(*o))
                        .is_some_and(|o| self.handles.record(o) == item_values::kind::ACCESSOR);
                    if !ours {
                        return Ok(None);
                    }
                    env.get_field(recv, "id", "I")?.i()? == env.get_field(&other, "id", "I")?.i()?
                };
                Produced::Value(Value::Int(i32::from(equal)), Arc::clone(&route.result))
            } else {
                return Ok(None);
            }
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }
}

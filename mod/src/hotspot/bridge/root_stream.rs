//! Mirror 26.3's root byId walk while its complete order is established.
//! Hand Java the very same objects as the static fields and positive lookups.
use super::*;

const STREAMS: &str = "decaf/rt/RegistryStreams";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Walk {
    Unknown,
    Initial,
    Issued,
}

pub(super) fn candidate(route: &Route) -> bool {
    matches!(
        route.member.name.as_str(),
        "stream" | "register" | "registerForHolder" | "registerSimple" | "buildAndRegister"
    )
}

impl State {
    pub(crate) fn install_root_walk(&mut self, additions: Option<&[&str]>) {
        self.root_walk = if additions.is_some() {
            Walk::Initial
        } else {
            Walk::Unknown
        };
        self.backend
            .host()
            .install_root_additions(additions.unwrap_or_default());
    }

    /// Positive lookups only. This starts no root walk ([`Self::install_root_walk`]).
    pub(crate) fn install_unrun_root_entries(&mut self, rows: &[(&str, &str, &str)]) {
        self.backend.host().install_unrun_root_entries(rows);
    }

    pub(super) fn root_route<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        target: Option<&Value>,
        arity: usize,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let member = &route.member;
        if route.simple_registry_factory()
            || (member.name == "buildAndRegister"
                && member.owner == "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder")
            || (matches!(member.name.as_str(), "register" | "registerForHolder")
                && member.owner.starts_with("net/minecraft/core/")
                && target.is_some_and(StdHost::is_registry_root))
        {
            // A fastutil iterator can see an append after stream creation.
            // Revoke outstanding walks, even on an attempted, counted write.
            if self.root_walk == Walk::Issued {
                env.call_static_method(STREAMS, "invalidate", "()V", &[])?;
            }
            self.root_walk = Walk::Unknown;
            return Ok(None);
        }
        if member.name != "stream"
            || arity != 0
            || route.kind != RouteKind::Virtual
            || !matches!(
                member.owner.as_str(),
                "net/minecraft/core/Registry"
                    | "net/minecraft/core/WritableRegistry"
                    | "net/minecraft/core/MappedRegistry"
            )
            || member.descriptor != "()Ljava/util/stream/Stream;"
            || self.registry_initialization != Some(true)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let Some(values) =
            target.and_then(|root| self.backend.host().initial_registry_values(root))
        else {
            return Ok(None);
        };
        self.require_initialized("net/minecraft/core/MappedRegistry")?;
        self.require_initialized("net/minecraft/core/DefaultedMappedRegistry")?;
        let array =
            env.new_object_array(values.len() as i32, "java/lang/Object", JObject::null())?;
        for (index, registry) in values.into_iter().enumerate() {
            let object = self.encode_value(env, registry, "Lnet/minecraft/core/Registry;")?;
            env.set_object_array_element(&array, index as i32, &object)?;
            env.delete_local_ref(object)?;
        }
        let stream = env
            .call_static_method(
                STREAMS,
                "stream",
                "([Ljava/lang/Object;)Ljava/util/stream/Stream;",
                &[JValue::Object(&array)],
            )?
            .l()?;
        self.root_walk = Walk::Issued;
        Ok(Some(Produced::GlobalObject(stream)))
    }
}

// A direct stream is consumed by Provider.create. Java map construction can
// call back through Registry.key, so collect only after releasing STATE.
pub(super) fn provider(route: &Route) -> bool {
    matches!(
        route.member.owner.as_str(),
        "net/minecraft/core/HolderLookup$Provider" | "net/minecraft/core/HolderLookup$Provider$1"
    ) && matches!(
        (
            route.kind,
            route.member.name.as_str(),
            route.member.descriptor.as_str()
        ),
        (
            RouteKind::Static,
            "create",
            "(Ljava/util/stream/Stream;)Lnet/minecraft/core/HolderLookup$Provider;"
        ) | (
            RouteKind::Virtual,
            "createSerializationContext",
            "(Lcom/mojang/serialization/DynamicOps;)Lnet/minecraft/resources/RegistryOps;"
        ) | (
            RouteKind::Virtual,
            "lookup",
            "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;"
        ) | (
            RouteKind::Virtual,
            "listRegistryKeys",
            "()Ljava/util/stream/Stream;"
        )
    )
}

pub(crate) struct Lookup<'l> {
    method: String,
    receiver: JObject<'l>,
    arg: JObject<'l>,
}

impl<'l> Lookup<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let method = env.new_string(self.method)?;
        Ok(env
            .call_static_method(
                STREAMS,
                "lookup",
                "(Ljava/lang/String;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                &[
                    JValue::Object(&method),
                    JValue::Object(&self.receiver),
                    JValue::Object(&self.arg),
                ],
            )?
            .l()?)
    }
}

impl State {
    pub(super) fn root_lookup<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: &JObject,
        arg: JObject<'l>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let create = route.kind == RouteKind::Static;
        if create != receiver.is_null()
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !env
                .call_static_method(
                    STREAMS,
                    "owns",
                    "(Ljava/lang/Object;Z)Z",
                    &[
                        JValue::Object(if create { &arg } else { receiver }),
                        JValue::Bool(create as u8),
                    ],
                )?
                .z()?
        {
            return Ok(None);
        }
        self.refuse_if_placeholder_jobject(env, &arg)?;
        Ok(Some(Produced::RootLookup(Lookup {
            method: route.member.name.clone(),
            receiver: env.new_local_ref(receiver)?,
            arg,
        })))
    }
}

// Release DelegatingOps and both nested builder shims all use Bridge.call
// (boxed), including compressMaps. Only direct forwards are admitted.
// The Encoder overloads instead call encodeStart/encode with the wrapper.
pub(super) fn delegating(route: &Route) -> bool {
    let member = &route.member;
    route.kind == RouteKind::Virtual
        && !route.is_constructor
        && matches!(
            member.owner.as_str(),
            "net/minecraft/resources/DelegatingOps"
                | "net/minecraft/resources/DelegatingOps$DelegateRecordBuilder"
                | "net/minecraft/resources/DelegatingOps$DelegateListBuilder"
        )
        && !member
            .descriptor
            .contains("Lcom/mojang/serialization/Encoder;")
        && !member.name.starts_with("lambda$")
}

pub(crate) struct Forward<'l> {
    method: String,
    desc: String,
    receiver: JObject<'l>,
    args: JObjectArray<'l>,
}

impl<'l> Forward<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let method = env.new_string(self.method)?;
        let desc = env.new_string(self.desc)?;
        Ok(env.call_static_method(STREAMS,"delegate","(Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            &[JValue::Object(&method),JValue::Object(&desc),JValue::Object(&self.receiver),JValue::Object(&self.args)])?.l()?)
    }
}

impl State {
    pub(super) fn root_forward<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let Some(args) = args.filter(|a| !a.is_null()) else {
            return Ok(None);
        };
        if receiver.is_null()
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || env.get_array_length(args)? as usize != route.params.len()
            || !env
                .call_static_method(
                    STREAMS,
                    "owns",
                    "(Ljava/lang/Object;Z)Z",
                    &[JValue::Object(receiver), JValue::Bool(0)],
                )?
                .z()?
            || !self.is_instance_of(env, receiver, &route.member.owner)?
        {
            return Ok(None);
        }
        for i in 0..route.params.len() {
            let arg = env.get_object_array_element(args, i as i32)?;
            self.refuse_if_placeholder_jobject(env, &arg)?;
        }
        Ok(Some(Produced::RootForward(Forward {
            method: route.member.name.clone(),
            desc: route.member.descriptor.clone(),
            receiver: env.new_local_ref(receiver)?,
            args: JObjectArray::from(env.new_local_ref(args)?),
        })))
    }
}

/// The host value behind a shim object, unless Java made the object.
fn game_value<'l>(
    s: &mut State,
    env: &mut JNIEnv<'l>,
    object: &JObject,
) -> Result<Option<Value>, Fail> {
    let Answer::Long(id) = s.upcall(env, Upcall::Describe, &[JValue::Object(object).as_jni()])?
    else {
        return Err(Fail::Jni);
    };
    Ok(s.handles
        .get(id)
        .filter(|_| !s.handles.java_origin(id))
        .cloned())
}

// Registry.byNameCodec encodes registered values through wrapAsHolder,
// reference.key().identifier() and RegistrationInfo.BUILT_IN. The private
// DFU graph only needs that identifier. Never call mod equality or follow
// a guessed default for an unregistered item.
pub(super) extern "system" fn vanilla_item_key<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    registry: JObject<'l>,
    item: JObject<'l>,
) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |_| "registry codec item key".into(),
        |s, env| {
            if registry.is_null()
                || item.is_null()
                || !s.facts.pinned_fabric_surface()
                || !s.routes.uses_facts(&s.facts)
            {
                return Ok(std::ptr::null_mut());
            }
            let (Some(registry), Some(item)) =
                (game_value(s, env, &registry)?, game_value(s, env, &item)?)
            else {
                return Ok(std::ptr::null_mut());
            };
            let Some(key) = s.backend.host().vanilla_item_codec_key(&registry, &item) else {
                return Ok(std::ptr::null_mut());
            };
            if !s
                .backend
                .answers_for(super::registration_effects::VANILLA_ITEM_KEY_MEMBERS)
            {
                return Ok(std::ptr::null_mut());
            }
            Ok(
                s.encode_value(env, key, "Lnet/minecraft/resources/Identifier;")?
                    .into_raw(),
            )
        },
    )
}

// The decode of the same codec for a vanilla name: Registry.get(Identifier)
// finds the bound reference and the codec hands out its value.
pub(super) extern "system" fn vanilla_item<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    registry: JObject<'l>,
    id: JObject<'l>,
) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |_| "registry codec item".into(),
        |s, env| {
            if registry.is_null()
                || id.is_null()
                || !s.facts.pinned_fabric_surface()
                || !s.routes.uses_facts(&s.facts)
            {
                return Ok(std::ptr::null_mut());
            }
            let (Some(registry), Some(id)) =
                (game_value(s, env, &registry)?, game_value(s, env, &id)?)
            else {
                return Ok(std::ptr::null_mut());
            };
            let Some(item) = s.backend.host().vanilla_item_codec_value(&registry, &id) else {
                return Ok(std::ptr::null_mut());
            };
            if !s
                .backend
                .answers_for(super::registration_effects::VANILLA_ITEM_READ_MEMBERS)
            {
                return Ok(std::ptr::null_mut());
            }
            Ok(
                s.encode_value(env, item, "Lnet/minecraft/world/item/Item;")?
                    .into_raw(),
            )
        },
    )
}

/// The names `Ingredient.CODEC` writes for a list of vanilla items, or null.
pub(super) extern "system" fn ingredient_keys<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    ingredient: JObject<'l>,
) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |_| "ingredient codec keys".into(),
        |s, env| {
            if ingredient.is_null()
                || !s.facts.pinned_fabric_surface()
                || !s.routes.uses_facts(&s.facts)
            {
                return Ok(std::ptr::null_mut());
            }
            let Some(ingredient) = game_value(s, env, &ingredient)? else {
                return Ok(std::ptr::null_mut());
            };
            let Some(keys) = s.backend.host().vanilla_ingredient_codec_keys(&ingredient) else {
                return Ok(std::ptr::null_mut());
            };
            if !s
                .backend
                .answers_for(super::registration_effects::VANILLA_ITEM_KEY_MEMBERS)
            {
                return Ok(std::ptr::null_mut());
            }
            let out =
                env.new_object_array(keys.len() as i32, "java/lang/Object", JObject::null())?;
            for (i, key) in keys.into_iter().enumerate() {
                let key = s.encode_value(env, key, "Lnet/minecraft/resources/Identifier;")?;
                env.set_object_array_element(&out, i as i32, &key)?;
                env.delete_local_ref(key)?;
            }
            Ok(out.into_raw())
        },
    )
}

/// The ingredient `Ingredient.CODEC` reads from a list of names, or null.
pub(super) extern "system" fn ingredient_of_keys<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    keys: JObjectArray<'l>,
) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |_| "ingredient codec value".into(),
        |s, env| {
            if keys.is_null() || !s.facts.pinned_fabric_surface() || !s.routes.uses_facts(&s.facts)
            {
                return Ok(std::ptr::null_mut());
            }
            let mut ids = Vec::new();
            for i in 0..env.get_array_length(&keys)? {
                let key = env.get_object_array_element(&keys, i)?;
                if key.is_null() {
                    return Ok(std::ptr::null_mut());
                }
                let Some(id) = game_value(s, env, &key)? else {
                    return Ok(std::ptr::null_mut());
                };
                env.delete_local_ref(key)?;
                ids.push(id);
            }
            let Some(ingredient) = s.backend.host().vanilla_ingredient_codec_value(&ids) else {
                return Ok(std::ptr::null_mut());
            };
            if !s
                .backend
                .answers_for(super::registration_effects::VANILLA_ITEM_READ_MEMBERS)
            {
                return Ok(std::ptr::null_mut());
            }
            Ok(s.encode_value(
                env,
                ingredient,
                "Lnet/minecraft/world/item/crafting/Ingredient;",
            )?
            .into_raw())
        },
    )
}

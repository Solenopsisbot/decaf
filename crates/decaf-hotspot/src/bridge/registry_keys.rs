//! `registry.keySet().contains(id)` for an id the session saw a mod register.
//!
//! Architectury's `RegistrarImpl.contains` asks this before it hands a registered entry to its
//! listener (Better Archeology's brushes). The 26.3 body of `MappedRegistry.keySet` is
//! `Collections.unmodifiableSet(byLocation.keySet())`, over a `HashMap` from identifier to holder,
//! and `Identifier` compares its two strings.
//!
//! The call itself stays counted, with the effects any counted call has. Its placeholder
//! (`decaf.rt.placeholder.RegistryKeys`) answers `contains` alone, with `true` alone. Vanilla's own
//! ids and those of a call Decaf did not see are not in the host's table, so an id without a row
//! says nothing, and is refused.
//!
//! The answer is that `register` put the id in the map and nothing took it out:
//! - `register` ends in `byLocation.put(key.identifier(), holder)`. It throws before that for a
//!   frozen registry, an id or a value it already has, and an object the registry made no intrusive
//!   holder for. So the row has to be the only one of its id, its object must be in no other row,
//!   and a Java constructor must have made it in this session
//!   ([`StdHost::sole_built_in_entry`](horizon_native_java::StdHost::sole_built_in_entry),
//!   [`java_allocated`]). A vanilla object may be in the registry already.
//! - 26.3 never removes an entry. Two of the pack's Mixins can. Core Lib's drops an id at the head of
//!   `register` while its override flag is set, and the same call puts the id back. Fabric's `unmap`
//!   restores the entries from before a remap. Both are reached through an interface the Mixin adds.
//!   Any sign of that ends the answers for the session ([`exposes`], `Bridge.exposeRegistryKeys`).
//! - Every other Mixin that may be on the classes involved has to be one whose bytes were read
//!   (`helper_mixins.rs`), checked live for each query. The registry must not be frozen.
use super::*;
use horizon_native_java::StdHost;

const MAPPED_REGISTRY: &str = "net/minecraft/core/MappedRegistry";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const IDENTIFIER_DESC: &str = "Lnet/minecraft/resources/Identifier;";
const PLACEHOLDER: &str = "decaf/rt/placeholder/RegistryKeys";

/// The classes whose code decides what the map holds. One without a Mixin needs no proof.
const OWNERS: [&str; 8] = [
    MAPPED_REGISTRY,
    "net/minecraft/core/DefaultedMappedRegistry",
    "net/minecraft/core/DefaultedRegistry",
    "net/minecraft/core/Registry",
    "net/minecraft/core/registries/BuiltInRegistries",
    "net/minecraft/core/Holder$Reference",
    "net/minecraft/resources/ResourceKey",
    IDENTIFIER,
];

/// Whether entering `member` may take an id out of a registry, or hands out the map itself. How
/// the call ends does not matter, since a call Decaf refuses is one the game runs.
pub(super) fn exposes(member: &MethodRef) -> bool {
    match member.owner.as_str() {
        MAPPED_REGISTRY
        | "net/minecraft/core/DefaultedMappedRegistry"
        | "net/minecraft/core/DefaultedRegistry"
        | "net/minecraft/core/WritableRegistry"
        | "net/minecraft/core/Registry"
        | "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry"
        | "com/supermartijn642/core/extensions/CoreLibMappedRegistry" => matches!(
            member.name.as_str(),
            "byLocation" | "remap" | "unmap" | "supermartijn642corelibSetRegisterOverrides"
        ),
        _ => false,
    }
}

/// `Bridge.exposeRegistryKeys()`. Every supervised thread may say so. Outside a session there is
/// nothing to mark.
pub(super) extern "system" fn expose_keys<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) {
    worker_boundary(&mut env, (), |_| {
        let _ = access_context(|state| {
            state.backend.registry_keys_exposed = true;
            Ok(())
        });
    });
}

/// `Bridge.registryKeyPresent(session, registry, key)`. False says only that it is not known.
pub(super) extern "system" fn key_present<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    session: jlong,
    registry: JObject<'l>,
    key: JObject<'l>,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| {
        let present = retrying(env, |state, env| {
            state.registry_key_present(env, session as u64, &registry, &key)
        });
        match present {
            Ok(present) => jboolean::from(present),
            Err(fail) => {
                native_failure(env, fail, |_| {
                    "java/util/Set#contains(Ljava/lang/Object;)Z".into()
                });
                0
            }
        }
    })
}

impl State {
    /// The placeholder that answers `contains`, in place of the ordinary one `answer` stands for.
    /// `None` leaves that one, which refuses every use.
    pub(super) fn counted_registry_keys<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        answer: &Value,
    ) -> Result<Option<JObject<'l>>, Fail> {
        if route.kind != RouteKind::Virtual || !StdHost::registry_key_set(&route.member) {
            return Ok(None);
        }
        let key = placeholder_key(&route.member);
        let counted = matches!(answer, Value::Host(h)
            if h.kind() == HostKind::UnknownValue && h.key() == key);
        let registry = receiver.is_some_and(|value| {
            matches!(value, Value::Host(h) if h.kind() == HostKind::Registry)
                && self
                    .handles
                    .id(value)
                    .is_some_and(|id| !self.handles.java_origin(id))
        });
        if !counted || !registry || self.backend.host_only || !self.pinned_fabric_surface() {
            return Ok(None);
        }
        let call = env.new_string(placeholder_member(&key))?;
        let key = env.new_string(key)?;
        let keys = env
            .call_static_method(
                PLACEHOLDER,
                "of",
                "(JLjava/lang/Object;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;",
                &[
                    JValue::Long(self.session_id as jlong),
                    JValue::Object(recv),
                    JValue::Object(&key),
                    JValue::Object(&call),
                ],
            )?
            .l()?;
        Ok(Some(keys))
    }

    /// Whether the game's `registry` surely holds `key` now.
    fn registry_key_present(
        &mut self,
        env: &mut JNIEnv,
        session: u64,
        registry: &JObject,
        key: &JObject,
    ) -> Result<bool, Fail> {
        if session != self.session_id
            || registry.is_null()
            || key.is_null()
            || self.backend.host_only
            || self.backend.registry_keys_exposed
            || !self.entity_types_open()
            || !self.pinned_fabric_surface()
            || !self.is_instance_of(env, key, IDENTIFIER)?
            || !self.backend.answers_for(&[
                (MAPPED_REGISTRY, "keySet", "()Ljava/util/Set;"),
                (IDENTIFIER, "hashCode", "()I"),
                (IDENTIFIER, "equals", "(Ljava/lang/Object;)Z"),
            ])
        {
            return Ok(false);
        }
        self.ensure_models_bound()?;
        let Answer::Long(id) =
            self.upcall(env, Upcall::Describe, &[JValue::Object(registry).as_jni()])?
        else {
            return Err(Fail::Jni);
        };
        // A mod's own `new MappedRegistry` is not the built-in one.
        let Some(registry) = self
            .handles
            .get(id)
            .filter(|_| !self.handles.java_origin(id))
            .cloned()
        else {
            return Ok(false);
        };
        let key = self.decode_value(env, key, IDENTIFIER_DESC)?;
        if !self
            .backend
            .host()
            .sole_built_in_entry(&registry, &key)
            .is_some_and(java_allocated)
        {
            return Ok(false);
        }
        self.registry_keys_unedited(env)
    }

    /// Whether every Mixin that may be on [`OWNERS`] is one that leaves the answer alone.
    pub(super) fn registry_keys_unedited(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        let member = MethodRef {
            owner: MAPPED_REGISTRY.into(),
            name: "keySet".into(),
            descriptor: "()Ljava/util/Set;".into(),
        };
        for owner in OWNERS {
            let proof = self
                .backend
                .session()
                .enter()
                .factory_helper_edit(&member, owner);
            if let Some(mut edit) = proof {
                if self.helper_refusal(env, &mut edit)?.is_some() {
                    return Ok(false);
                }
                continue;
            }
            if !block_entities::owner_known(env, owner)
                || self.mixin_targeted(env, &[owner])?
                || self.backend.host().entity_owner_hooked(owner)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_members_that_may_take_an_id_out_expose_the_keys() {
        let member = |owner: &str, name: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "()V".into(),
        };
        for (owner, name) in [
            (
                "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry",
                "unmap",
            ),
            (
                "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry",
                "remap",
            ),
            (MAPPED_REGISTRY, "unmap"),
            (MAPPED_REGISTRY, "byLocation"),
            (
                "com/supermartijn642/core/extensions/CoreLibMappedRegistry",
                "supermartijn642corelibSetRegisterOverrides",
            ),
        ] {
            assert!(exposes(&member(owner, name)), "{owner}#{name}");
            assert!(!exposes(&member("demo/Registry", name)), "{name}");
            // Entering the call is enough, routed or counted at the mod's own site.
            let mut state = State::new(StdHost::with_counted_history(), Facts::default());
            assert!(!state.backend.registry_keys_exposed);
            state.note_counted_poi_write(&member(owner, name));
            assert!(state.backend.registry_keys_exposed, "{owner}#{name}");
        }
        for name in ["register", "keySet", "getValue", "containsKey", "freeze"] {
            assert!(!exposes(&member(MAPPED_REGISTRY, name)), "{name}");
        }
    }
}

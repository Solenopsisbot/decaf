//! BlockItemId.create allocates a record. Its components are interned
//! ResourceKeys. A weak interner alone would let a key disappear while its
//! record is still live, changing both identity and the record's hash.

use super::{
    Fail, GlobalRef, HashMap, JNIEnv, JObject, JValue, Produced, Route, RouteKind, State, Value,
    hotspot_api,
};

pub(super) const BLOCK_ITEM_ID: &str = "net/minecraft/references/BlockItemId";
pub(super) const RESOURCE_KEY: &str = "net/minecraft/resources/ResourceKey";
const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
const ID: &str = "Lnet/minecraft/resources/Identifier;";
const CREATE: &str = "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;";

/// Edges owned by live Java receivers, keyed by generation-aware handle id.
/// Neither table holds its owner. Reaping a record lets both keys go, reaping
/// a key lets its original location go. Sharing a key shares its location.
#[derive(Default)]
pub(super) struct References {
    verified: bool,
    records: HashMap<i64, [GlobalRef; 2]>,
    locations: HashMap<i64, (Value, GlobalRef)>,
}

impl References {
    pub(super) fn hold(&mut self, record: i64, keys: [GlobalRef; 2]) {
        self.records.insert(record, keys);
    }

    pub(super) fn release(&mut self, owner: i64) {
        self.records.remove(&owner);
        self.locations.remove(&owner);
    }

    /// Java 25's two-component record hash, in declaration order. Both exact
    /// ResourceKey instances inherit Object.hashCode, checked at materialization.
    pub(super) fn hash(
        &self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: i64,
    ) -> Result<Option<i32>, Fail> {
        if route.kind != RouteKind::Virtual
            || route.member.name != "hashCode"
            || route.member.descriptor != "()I"
            || route.member.owner != BLOCK_ITEM_ID
        {
            return Ok(None);
        }
        let Some(keys) = self.records.get(&receiver) else {
            return Ok(None);
        };
        let mut hash = 0_i32;
        for key in keys {
            let part = env
                .call_static_method(
                    "java/lang/System",
                    "identityHashCode",
                    "(Ljava/lang/Object;)I",
                    &[JValue::Object(key.as_obj())],
                )?
                .i()?;
            hash = hash.wrapping_mul(31).wrapping_add(part);
        }
        Ok(Some(hash))
    }
}

impl State {
    /// Verify once per installation, before materializing either component.
    pub(super) fn block_item_keys(
        &mut self,
        env: &mut JNIEnv,
        value: &Value,
    ) -> Result<[GlobalRef; 2], Fail> {
        if !self.block_items.verified {
            let cls = self.carriers[BLOCK_ITEM_ID].jclass.as_obj();
            if !env
                .call_static_method(
                    "decaf/rt/Carriers",
                    "isBlockItemIdShim",
                    "(Ljava/lang/Class;)Z",
                    &[JValue::Object(cls)],
                )?
                .z()?
            {
                return Err(Fail::Refuse("unaudited BlockItemId shim".into()));
            }
            self.block_items.verified = true;
        }
        let Value::Host(h) = value else {
            return Err(Fail::Refuse("missing BlockItemId".into()));
        };
        let Some([block, item]) = hotspot_api::block_item_components(h) else {
            return Err(Fail::Refuse("unverified BlockItemId components".into()));
        };
        let mut keep = |(key, id): (Value, Value)| -> Result<GlobalRef, Fail> {
            let obj = self.encode_block_item_key(env, &key, &id)?;
            let reference = env.new_global_ref(&obj)?;
            env.delete_local_ref(obj)?;
            Ok(reference)
        };
        Ok([keep(block)?, keep(item)?])
    }

    /// The first intern determines which Identifier a live key owns. An
    /// earlier direct create may already have interned the key for another
    /// equal, independently allocated identifier. Never overwrite that edge.
    pub(super) fn encode_block_item_key<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        key: &Value,
        identifier: &Value,
    ) -> Result<JObject<'l>, Fail> {
        let location = self.encode_value(env, identifier.clone(), ID)?;
        let old = self.handles.id(key);
        let obj = self.encode_value(env, key.clone(), KEY)?;
        let id = self
            .handles
            .id(key)
            .ok_or_else(|| Fail::Refuse("unlinked block/item key".into()))?;
        if old != Some(id) && !self.should_session_pin(key) {
            let reference = env.new_global_ref(&location)?;
            self.block_items
                .locations
                .insert(id, (identifier.clone(), reference));
        }
        env.delete_local_ref(location)?;
        Ok(obj)
    }

    /// Promote the existing weak key only after a registration. A fresh
    /// Identifier with the same spelling cannot replace the first location.
    pub(super) fn retain_registered_key(
        &mut self,
        env: &mut JNIEnv,
        key: &Value,
    ) -> Result<(), Fail> {
        let Some(id) = self.handles.id(key) else {
            return Ok(());
        };
        let Some((location, _)) = self.block_items.locations.get(&id) else {
            return Ok(());
        };
        if self
            .backend
            .host()
            .retain_block_item_location(key, location)
        {
            let obj = self.object_for(env, id)?;
            if obj.is_null() {
                return Err(Fail::Refuse("collected registered key".into()));
            }
            self.pin_for_session(env, id, &obj)?;
            env.delete_local_ref(obj)?;
        }
        Ok(())
    }

    /// Run only after ordinary dispatch, including its counting, placeholder
    /// and lifecycle checks. Restore an original location only when it agrees
    /// with the host's answer. Other registries keep their existing behavior.
    pub(super) fn block_item_key_result<'l>(
        &self,
        route: &Route,
        receiver: Option<i64>,
        argument: Option<&Value>,
        answer: &Value,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if !self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
            return Ok(None);
        }
        match (
            route.kind,
            route.member.name.as_str(),
            route.member.descriptor.as_str(),
        ) {
            (RouteKind::Static, "create", CREATE) => Ok(argument
                .filter(|id| hotspot_api::block_item_key_matches(answer, id))
                .map(|id| Produced::BlockItemKey(answer.clone(), id.clone()))),
            (RouteKind::Virtual, "identifier", "()Lnet/minecraft/resources/Identifier;") => {
                let Some(receiver) = receiver else {
                    return Ok(None);
                };
                let Some((original, _)) = self.block_items.locations.get(&receiver) else {
                    return Ok(None);
                };
                let Some(key) = self.handles.get(receiver) else {
                    return Err(Fail::Refuse("stale block/item key".into()));
                };
                if super::placeholder_call(answer).is_some() {
                    return Ok(None);
                }
                if !hotspot_api::block_item_key_matches(key, answer) {
                    return Err(Fail::Refuse("mismatched block/item key location".into()));
                }
                Ok(Some(Produced::Value(
                    original.clone(),
                    route.result.clone(),
                )))
            }
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Facts, Handles, PinPolicy, exact_shim_entry, requires_exact_shim};
    use super::*;
    use horizon_native_java::{Host, HostKind, HostRef, MethodRef, StdHost};

    #[test]
    fn block_item_factory_preserves_origins_and_rejects_text_only_handles() {
        let mut host = StdHost::with_counted_history();
        let factory = MethodRef {
            owner: BLOCK_ITEM_ID.into(),
            name: "create".into(),
            descriptor: "(Lnet/minecraft/resources/Identifier;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/references/BlockItemId;".into(),
        };
        let id = |key: &str| Value::Host(HostRef::new(HostKind::Identifier, key));
        let args = [id("demo:tile"), id("demo:tile_item")];
        let a = host.invoke(&factory, &args).unwrap();
        let b = host.invoke(&factory, &args).unwrap();
        assert_eq!(a, b);
        let Value::Host(h) = &a else { panic!() };
        assert!(!h.canonical());
        assert!(requires_exact_shim(h.kind()));
        assert!(matches!(
            exact_shim_entry(BLOCK_ITEM_ID).unwrap().pin,
            PinPolicy::ValueObject(_)
        ));
        let mut handles = Handles::default();
        handles.insert(1, a.clone(), false);
        handles.insert(2, b.clone(), false);
        assert_eq!(handles.id(&a), Some(1));
        assert_eq!(handles.id(&b), Some(2));
        handles.remove(1);
        assert_eq!(handles.id(&a), None);
        assert_eq!(handles.id(&b), Some(2));
        let components = hotspot_api::block_item_components(h).unwrap();
        for (index, (key, original)) in components.iter().enumerate() {
            let name = ["block", "item"][index];
            let actual = host
                .invoke_instance(
                    &MethodRef {
                        owner: BLOCK_ITEM_ID.into(),
                        name: name.into(),
                        descriptor: format!("(){KEY}"),
                    },
                    &a,
                    &[],
                )
                .unwrap();
            assert_eq!(&actual, key);
            assert!(hotspot_api::block_item_key_matches(key, &args[index]));
            assert!(!hotspot_api::block_item_key_matches(key, &args[1 - index]));
            handles.insert(3, original.clone(), false);
            assert_eq!(handles.id(&args[index]), Some(3));
        }
        assert_ne!(components[0].0, components[1].0);
        assert_eq!(host.unknown_host_call_count(), 0);
        let forged = HostRef::new(HostKind::BlockItemId, h.key());
        assert_eq!(&forged, h);
        assert!(hotspot_api::block_item_components(&forged).is_none());
        let mut state = State::new(host, Facts::default());
        assert!(state.exact_shim_class(h).is_none());
        assert!(state.exact_shim_class(&forged).is_none());
    }
}

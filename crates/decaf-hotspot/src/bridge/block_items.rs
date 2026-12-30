//! BlockItemId.create allocates a record. Its components are interned
//! ResourceKeys. A weak interner alone would let a key disappear while its
//! record is still live, changing both identity and the record's hash.

use std::sync::Arc;

use super::{
    Fail, GlobalRef, HashMap, JNIEnv, JObject, JValue, Route, RouteKind, State, Value, hotspot_api,
};

pub(super) const BLOCK_ITEM_ID: &str = "net/minecraft/references/BlockItemId";
pub(super) const TAG_KEY: &str = "net/minecraft/tags/TagKey";
pub(super) const RESOURCE_KEY: &str = "net/minecraft/resources/ResourceKey";
const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
const ID: &str = "Lnet/minecraft/resources/Identifier;";

/// Edges owned by live Java receivers, indexed by generation-aware handle.
/// No edge holds its owner. A key holds the two Identifiers, never the
/// registry key that supplied the registry name. A tag holds the registry
/// key itself and its location.
#[derive(Default)]
pub(super) struct References {
    verified: bool,
    records: HashMap<i64, [GlobalRef; 2]>,
    fields: HashMap<i64, [Option<GlobalRef>; 2]>,
}

impl References {
    pub(super) fn hold(&mut self, record: i64, keys: [GlobalRef; 2]) {
        self.records.insert(record, keys);
    }

    pub(super) fn hold_fields(&mut self, owner: i64, fields: [Option<GlobalRef>; 2]) {
        self.fields.insert(owner, fields);
    }

    pub(super) fn release(&mut self, owner: i64) {
        self.records.remove(&owner);
        self.fields.remove(&owner);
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

/// A completed built-in Identifier or String registration. Unlike the argument of
/// a ResourceKey overload, this key may still need a Java carrier.
pub(crate) struct Registration {
    session: u64,
    route: Arc<Route>,
    key: Value,
    ids: [i64; 3],
}

impl Registration {
    pub(super) fn finish(self, env: &mut JNIEnv, answer: Value) -> Result<(Value, Arc<str>), Fail> {
        // The key and its fields can each request initialization. Finish
        // promotion before checking the answer. Encoding the returned object
        // (possibly a new holder) has its own retry loop in native_object.
        let answer = super::retrying(env, |state, env| {
            if self.session != state.session_id {
                return Err(Fail::Refuse("stale registration".into()));
            }
            // Hold a local across promotion, including on the first intern.
            let local = state.encode_value(env, self.key.clone(), KEY)?;
            state.retain_registered_key(env, &self.key)?;
            env.delete_local_ref(local)?;

            let answer = state.count_unshimmed_loader(&self.route, answer.clone())?;
            let answer = state.downgrade_unshimmed_answer(env, &self.route, answer)?;
            state.keep_model_arguments(env, &self.route, 0, &self.ids, &answer)?;
            Ok(answer)
        })?;
        Ok((answer, Arc::clone(&self.route.result)))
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

    /// BlockItemId and Registry.register also intern keys without calling
    /// the public Java factory. Give these the same field provenance.
    pub(super) fn encode_block_item_key<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        key: &Value,
        identifier: &Value,
    ) -> Result<JObject<'l>, Fail> {
        let key = self
            .backend
            .host()
            .bind_resource_key(key.clone(), None, identifier);
        self.encode_value(env, key, KEY)
    }

    /// Initializing one static also roots its already interned siblings.
    /// A stale Rust slot alone cannot establish that a JVM generation survived.
    pub(crate) fn promote_static_keys(&mut self, env: &mut JNIEnv) -> Result<(), Fail> {
        for key in self.backend.host().take_static_key_candidates() {
            let Some(id) = self.handles.id(&key) else {
                continue;
            };
            let obj = self.object_for(env, id)?;
            if !obj.is_null() {
                self.pin_for_session(env, id, &obj)?;
                env.delete_local_ref(obj)?;
                if let Some(live) = self.handles.get(id) {
                    self.backend.host().retain_static_key_fields(live);
                }
            }
        }
        Ok(())
    }

    /// Both transports arrive here after ordinary dispatch, checks and
    /// weak-handle reuse. Only a new generation acquires the caller's fields.
    /// A pinned key can still own fields with no independent session root.
    pub(super) fn key_references(
        &mut self,
        env: &mut JNIEnv,
        key: &Value,
    ) -> Result<Option<[Option<GlobalRef>; 2]>, Fail> {
        let Value::Host(handle) = key else {
            return Ok(None);
        };
        let Some(fields) = handle.key_fields() else {
            return Ok(None);
        };
        let tag = handle.kind() == super::HostKind::TagKey;
        if !self.pinned_fabric_surface() {
            return Ok(None);
        }
        let mut refs = [None, None];
        for ((slot, field), ty) in refs
            .iter_mut()
            .zip(fields)
            .zip([if tag { KEY } else { ID }, ID])
        {
            if !self.should_session_pin(field) {
                let obj = self.encode_value(env, field.clone(), ty)?;
                *slot = Some(env.new_global_ref(&obj)?);
                env.delete_local_ref(obj)?;
            }
        }
        Ok(Some(refs))
    }

    /// Boxed and scalar registrations must promote the same live generation.
    /// A holder result is distinct from the object that was registered.
    pub(super) fn retain_registration(
        &mut self,
        env: &mut JNIEnv,
        route: &Arc<Route>,
        receiver: Option<&Value>,
        args: &[Value],
        lanes: Option<&[i64]>,
        answer: &Value,
    ) -> Result<Option<Registration>, Fail> {
        let counted = super::placeholder_call(answer).is_some();
        self.doubt_rows_of(env, route, receiver, args, !counted)?;
        if counted {
            return Ok(None);
        }
        self.retain_registered_value(env, route, receiver, args, lanes, answer)?;
        if !self.pinned_fabric_surface() {
            return Ok(None);
        }
        let holder = route.simple_registry_insertion()
            && route.member.name == "registerForHolder"
            && matches!(answer, Value::Host(h) if h.kind() == super::HostKind::RegistryHolder);
        if let [registry, argument, object] = args {
            let key = if holder || route.returns_object_for_identifier(answer, args) {
                self.backend
                    .host()
                    .registration_key(registry, argument)
                    .map(|key| self.backend.host().bind_resource_key(key, None, argument))
            } else if route.kind == RouteKind::Static {
                self.backend
                    .host()
                    .string_entity_registration_key(&route.member, args, answer)
            } else {
                None
            };
            if let Some(key) = key {
                let ids = match lanes {
                    Some(&[a, b, c]) => [a, b, c],
                    _ => [registry, argument, object].map(|v| self.handles.id(v).unwrap_or(0)),
                };
                return Ok(Some(Registration {
                    session: self.session_id,
                    route: Arc::clone(route),
                    key,
                    ids,
                }));
            }
        }
        if let Some(key) = args.get(usize::from(route.kind == RouteKind::Static)) {
            self.retain_registered_key(env, key)?;
        }
        Ok(None)
    }

    /// `MappedRegistry` keeps every registered value (`byId`, `byValue` and the holder) for as
    /// long as it lives, and the static registries and the ones a mod put in the root live for
    /// the run. The caller may drop the value and read it back later, as Architectury's
    /// `RegistrySupplier` does, or walk the registry. The host keeps only an id and the handle is
    /// weak, so without this root the answer depended on when Java collected. Root the very object
    /// the host just recorded, whatever its class (a `String` never gets here,
    /// [`State::refuse_string_value`]):
    /// many registries hold functional interfaces (`StructureType`), so a value may be a lambda.
    /// A registration that was counted, refused or thrown recorded nothing and roots nothing. The
    /// session drops the root with every other one of [`State`]'s.
    fn retain_registered_value(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        lanes: Option<&[i64]>,
        answer: &Value,
    ) -> Result<(), Fail> {
        // `Registry.register*(registry, key, value)`, or `MappedRegistry#register(key, value, info)`.
        let (registry, index) = match (route.kind, receiver) {
            (RouteKind::Static, None) => (args.first(), 2),
            (RouteKind::Virtual, Some(registry)) => (Some(registry), 1),
            _ => return Ok(()),
        };
        let (Some(registry), Some(object), 3) = (registry, args.get(index), args.len()) else {
            return Ok(());
        };
        let answered = match (answer, object) {
            (Value::Host(answer), _) if answer.kind() == super::HostKind::RegistryHolder => true,
            (Value::Host(answer), Value::Host(object)) => answer.origin() == object.origin(),
            _ => answer == object,
        };
        if !answered
            || !self
                .backend
                .host()
                .is_current_registration(registry, object)
        {
            return Ok(());
        }
        let id = match lanes {
            Some(ids) => ids.get(index).copied(),
            None => self.handles.id(object),
        };
        // A boxed primitive has no handle, and the host makes its box again by value.
        let Some(id) = id.filter(|id| *id != 0 && !self.session_pins.contains_key(id)) else {
            return Ok(());
        };
        let local = self.object_for(env, id)?;
        if local.is_null() {
            return Err(Fail::Refuse("collected registered object".into()));
        }
        self.pin_for_session(env, id, &local)?;
        env.delete_local_ref(local)?;
        Ok(())
    }

    /// A `String` crosses as its text: the host's row and the reverse handle index know no more,
    /// so a read would answer whichever equal `String` crossed last, or a new one. The identity
    /// of a registered `String` cannot be proved, so writing one into a registry that keeps its
    /// entries is refused, before the host records anything. Call this before the dispatch.
    /// `object` gives the Java argument at an index; a marker that is no Java `String` passes.
    pub(super) fn refuse_string_value<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        object: impl FnOnce(&mut JNIEnv<'l>, usize) -> Result<JObject<'l>, Fail>,
    ) -> Result<(), Fail> {
        // The same two shapes as [`Self::retain_registered_value`], by their declared owners: the
        // member called on `WritableRegistry` stays counted.
        let owner = route.member.owner.as_str();
        let (registry, index) = match (route.kind, receiver) {
            (RouteKind::Static, None) if owner == "net/minecraft/core/Registry" => {
                (args.first(), 2)
            }
            (RouteKind::Virtual, Some(registry)) if owner != "net/minecraft/core/Registry" => {
                (Some(registry), 1)
            }
            _ => return Ok(()),
        };
        if !super::registration_effects::registration_route(route)
            || args.len() != 3
            || !matches!(args[index], Value::Ref(Some(_)))
            || !registry.is_some_and(|r| self.backend.host().holds_for_the_run(r))
        {
            return Ok(());
        }
        let value = object(env, index)?;
        let text = !value.is_null() && self.is_instance_of(env, &value, "java/lang/String")?;
        env.delete_local_ref(value)?;
        if text {
            return Err(Fail::Refuse(
                "String registry value: its Java object identity cannot be kept".into(),
            ));
        }
        Ok(())
    }

    /// Promote the existing weak key only after a registration. A fresh
    /// Identifier with the same spelling cannot replace the first location.
    fn retain_registered_key(&mut self, env: &mut JNIEnv, key: &Value) -> Result<(), Fail> {
        let Some(id) = self.handles.id(key) else {
            return Ok(());
        };
        let Some(Value::Host(handle)) = self.handles.get(id) else {
            return Ok(());
        };
        let Some([_, location]) = handle.resource_key_fields() else {
            return Ok(());
        };
        if self
            .backend
            .host()
            .retain_registered_location(key, location)
        {
            let winner = Value::Host(handle.clone());
            let obj = self.object_for(env, id)?;
            if obj.is_null() {
                return Err(Fail::Refuse("collected registered key".into()));
            }
            self.pin_for_session(env, id, &obj)?;
            self.backend.host().retain_block_entity_key(&winner);
            env.delete_local_ref(obj)?;
        }
        Ok(())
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

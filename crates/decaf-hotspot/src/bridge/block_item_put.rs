//! `item.registerBlocks(Item.BY_BLOCK, item)`, made by a mod that registers its item without
//! `Items.registerItem` (Wover's `TerrainMarkerBlock` and `SpaceMarkerBlock`).
//!
//! 26.3's `BlockItem.registerBlocks(map, item)` is `map.put(getBlock(), item)`. What `BY_BLOCK`
//! holds is unknown, but the write doesn't depend on it: the map is a `HashMap`, the previous row
//! is dropped, and the host keeps the new one (`StdHost::put_block_item`). The host knows the
//! constructor's block and the selected Mixins. This module asks the JVM what the mod's classes
//! override: the item's `getBlock`, which names the key, and what `HashMap.put` calls on the block.
//!
//! Fabric's `BlockItemTracker` makes the same call for every registered `BlockItem`. An item with a
//! `registerBlocks` of its own (Farmer's Delight's tomato seeds) then runs that method inside
//! `Registry.register`, so the bridge runs it there too ([`write_rows`]), with a map that takes the
//! rows of a mod's own blocks and refuses everything else (`placeholder/BlockItemRows.java`). An
//! item whose constructor or `getBlock` is not vanilla's is not run: the host gives up vanilla's
//! rows instead.

use super::*;
use horizon_native_java::vanilla_block_item::is_vanilla_block_item_class;

const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";
const GET_BLOCK: [(&str, &str); 1] = [("getBlock", "()Lnet/minecraft/world/level/block/Block;")];
const ROW_METHODS: [(&str, &str); 2] = [
    (
        "registerBlocks",
        "(Ljava/util/Map;Lnet/minecraft/world/item/Item;)V",
    ),
    GET_BLOCK[0],
];
const ROWS: &str = "decaf/rt/placeholder/BlockItemRows";
/// Whether a session has an item in [`State::row_writers`]: asked after every bridge call.
static PENDING: AtomicBool = AtomicBool::new(false);
const KEY_METHODS: [(&str, &str); 2] = [("hashCode", "()I"), ("equals", "(Ljava/lang/Object;)Z")];

/// Whether `object`'s class has its own version of one of `base`'s `methods`. HotSpot gives an
/// inherited method the ID it has in `base`. Unlike `Class.getMethod`, this loads no class.
pub(super) fn overrides(
    env: &mut JNIEnv,
    object: &JObject,
    base: &JClass,
    methods: &[(&str, &str)],
) -> Result<bool, Fail> {
    let class = env.get_object_class(object)?;
    let mut own = false;
    for (name, descriptor) in methods {
        let found = env.get_method_id(&class, name, descriptor)?.into_raw();
        own |= found != env.get_method_id(base, name, descriptor)?.into_raw();
    }
    env.delete_local_ref(class)?;
    Ok(own)
}

/// The internal names of `object`'s class and its superclasses, without `Object`.
pub(super) fn class_chain(env: &mut JNIEnv, object: &JObject) -> Result<Vec<String>, Fail> {
    let mut names = Vec::new();
    let mut class = env.get_object_class(object)?;
    while let Some(parent) = env.get_superclass(&class)? {
        let name = JString::from(
            env.call_method(&class, "getName", "()Ljava/lang/String;", &[])?
                .l()?,
        );
        names.push(string_value(env, &name)?.replace('.', "/"));
        env.delete_local_ref(name)?;
        env.delete_local_ref(class)?;
        class = parent;
    }
    env.delete_local_ref(class)?;
    Ok(names)
}

/// Whether registering `object` may write rows of `Item.BY_BLOCK` under other blocks than the ones
/// its constructor was given: it is a `BlockItem` whose class has a mod's own `registerBlocks`,
/// which Fabric's `BlockItemTracker` calls (Farmer's Delight's tomato seeds), or `getBlock`.
fn writes_own_rows(env: &mut JNIEnv, object: &JObject) -> Result<bool, Fail> {
    let mut class = env.get_object_class(object)?;
    let mut own = false;
    loop {
        let name = JString::from(
            env.call_method(&class, "getName", "()Ljava/lang/String;", &[])?
                .l()?,
        );
        let vanilla = is_vanilla_block_item_class(&string_value(env, &name)?.replace('.', "/"));
        env.delete_local_ref(name)?;
        if vanilla {
            let answer = own && overrides(env, object, &class, &ROW_METHODS)?;
            env.delete_local_ref(class)?;
            return Ok(answer);
        }
        own = true;
        let parent = env.get_superclass(&class)?;
        env.delete_local_ref(class)?;
        match parent {
            Some(parent) => class = parent,
            None => return Ok(false),
        }
    }
}

/// Run the own `registerBlocks` of the items just registered, as `BlockItemTracker` does inside the
/// registration. What the mod's method throws leaves the registration, as in the game.
pub(super) fn write_rows(env: &mut JNIEnv) -> Result<(), Fail> {
    if !PENDING.load(Ordering::Relaxed) {
        return Ok(());
    }
    let items = with_active_state(|state| {
        PENDING.store(false, Ordering::Relaxed);
        Ok(std::mem::take(&mut state.row_writers))
    })?;
    for item in items {
        let run = write_rows_of(env, &item);
        if !matches!(run, Ok(true)) {
            with_active_state(|state| {
                state.backend.host().doubt_vanilla_block_items();
                Ok(())
            })?;
        }
        run?;
    }
    Ok(())
}

/// Which registry a registration call targets, for Fabric's `BlockItemTracker` (which
/// listens exclusively to `BuiltInRegistries.ITEM` in `fabric-registry-sync-v0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegistrationTarget {
    ItemRegistry,
    OtherRegistry,
    Unknown,
}

fn target_registry(route: &Route, receiver: Option<&Value>, args: &[Value]) -> RegistrationTarget {
    let registry = match (route.kind, receiver) {
        (RouteKind::Static, None) if route.member.owner == "net/minecraft/core/Registry" => {
            args.first()
        }
        (RouteKind::Virtual, Some(r)) if route.member.owner != "net/minecraft/core/Registry" => {
            Some(r)
        }
        _ => None,
    };
    match registry {
        Some(Value::Host(handle)) if handle.kind() == HostKind::Registry => {
            match handle.key().get(1..) {
                Some("minecraft:item") if handle.canonical() => RegistrationTarget::ItemRegistry,
                Some(id) if id != "minecraft:item" => RegistrationTarget::OtherRegistry,
                _ => RegistrationTarget::Unknown,
            }
        }
        _ => RegistrationTarget::Unknown,
    }
}

/// Whether every row the method wrote is known.
fn write_rows_of(env: &mut JNIEnv, item: &GlobalRef) -> Result<bool, Fail> {
    let map = env
        .call_static_method(ROWS, "create", "()Ljava/lang/Object;", &[])?
        .l()?;
    let operands = [JValue::Object(&map), JValue::Object(item.as_obj())];
    mod_call(|| env.call_method(item, ROW_METHODS[0].0, ROW_METHODS[0].1, &operands))?;
    Ok(!env.call_method(&map, "refused", "()Z", &[])?.z()?)
}

/// `Bridge.putBlockItemRow(block, item)`.
pub(super) extern "system" fn put_row<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    block: JObject<'l>,
    item: JObject<'l>,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| {
        match retrying(env, |state, env| state.put_row(env, &block, &item)) {
            Ok(first) => jboolean::from(first),
            Err(fail) => {
                native_failure(env, fail, |_| "Item.BY_BLOCK.put".into());
                0
            }
        }
    })
}

impl State {
    /// Before the answer of a registration with the operands `args` goes back to the mod: an item
    /// that may write other rows ([`writes_own_rows`]) is left for [`write_rows`], or the host
    /// gives up vanilla's rows. `registered`: the host recorded the registration.
    ///
    /// Fabric's `BlockItemTracker` listens exclusively to `BuiltInRegistries.ITEM`. Registrations
    /// into any other known registry do not run `registerBlocks` and do not affect `Item.BY_BLOCK`.
    /// When the target registry is unknown/counted, `registerBlocks` is never run speculatively,
    /// and vanilla block-item rows are doubted conservatively.
    pub(super) fn doubt_rows_of(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        registered: bool,
    ) -> Result<(), Fail> {
        let target = target_registry(route, receiver, args);
        if target == RegistrationTarget::OtherRegistry {
            return Ok(());
        }
        let run_tracker = target == RegistrationTarget::ItemRegistry && registered;
        for arg in args.iter().filter(|arg| java_allocated(arg)) {
            let Some(id) = self.handles.id(arg) else {
                self.backend.host().doubt_vanilla_block_items();
                continue;
            };
            let object = self.object_for(env, id)?;
            if object.is_null() {
                self.backend.host().doubt_vanilla_block_items();
            } else if writes_own_rows(env, &object)? {
                if run_tracker && self.rows_run(env, arg, &object)? {
                    self.row_writers.push(env.new_global_ref(&object)?);
                    PENDING.store(true, Ordering::Relaxed);
                } else {
                    self.backend.host().doubt_vanilla_block_items();
                }
            }
            env.delete_local_ref(object)?;
        }
        Ok(())
    }

    /// Whether `item`'s own `registerBlocks` can run: what it inherits files the block that
    /// `BlockItem`'s constructor was given, a mod's own.
    fn rows_run(&mut self, env: &mut JNIEnv, item: &Value, object: &JObject) -> Result<bool, Fail> {
        // The tracker is part of the pinned registry sync, which adds it in the bootstrap.
        if !self.delayed_freeze
            || !self.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(false);
        }
        let Ok(block) = self.backend.host().check_block_item_rows(item) else {
            return Ok(false);
        };
        // Also caches the class.
        if !java_allocated(&block) || !self.is_instance_of(env, object, BLOCK_ITEM)? {
            return Ok(false);
        }
        let block_item = <&JClass>::from(self.jclasses[BLOCK_ITEM].as_obj());
        if overrides(env, object, block_item, &GET_BLOCK)? {
            return Ok(false);
        }
        let Some(id) = self.handles.id(&block) else {
            return Ok(false);
        };
        let key = self.object_for(env, id)?;
        let plain = !key.is_null() && self.plain_key(env, &key)?;
        env.delete_local_ref(key)?;
        Ok(plain)
    }

    /// Whether a `HashMap` finds `block` by its identity alone, running none of a mod's code.
    pub(super) fn plain_key(&mut self, env: &mut JNIEnv, block: &JObject) -> Result<bool, Fail> {
        let object = env.find_class("java/lang/Object")?;
        // A full bucket orders `Comparable` keys by their own `compareTo`.
        let plain = !overrides(env, block, &object, &KEY_METHODS)?
            && !self.is_instance_of(env, block, "java/lang/Comparable")?;
        env.delete_local_ref(object)?;
        let classes = class_chain(env, block)?;
        Ok(plain && self.backend.host().keyed_by_identity(&classes))
    }

    /// A mod's `Item.BY_BLOCK.put(block, item)`: keep the row. Whether the block had none before.
    fn put_row(&mut self, env: &mut JNIEnv, block: &JObject, item: &JObject) -> Result<bool, Fail> {
        let refuse = || Fail::Refuse("Item.BY_BLOCK.put of a row the host cannot keep".into());
        if block.is_null() || item.is_null() {
            return Err(refuse());
        }
        let key = self.decode_value(env, block, "Lnet/minecraft/world/level/block/Block;")?;
        let value = self.decode_value(env, item, "Lnet/minecraft/world/item/Item;")?;
        let Some(id) = self.handles.id(&value) else {
            return Err(refuse());
        };
        if !java_allocated(&key)
            || !java_allocated(&value)
            || !self.is_instance_of(env, block, "net/minecraft/world/level/block/Block")?
            || !self.is_instance_of(env, item, "net/minecraft/world/item/Item")?
            || !self.plain_key(env, block)?
        {
            return Err(refuse());
        }
        let first = self.backend.host().block_has_no_item(&key);
        // The map holds the item for as long as the game runs.
        self.pin_for_session(env, id, item)?;
        self.backend.host().put_block_item(&value, &key);
        self.backend.host_calls += 1;
        Ok(first)
    }

    /// Make the write if this call is the supported one. `false` changed nothing: the call's own
    /// route then refuses the unknown map.
    pub(super) fn block_item_put(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: &[Value],
    ) -> Result<bool, Fail> {
        if route.member.name != "registerBlocks" || route.kind != RouteKind::Virtual {
            return Ok(false);
        }
        // The ordinary refusal names the counted map, which does not identify
        // which requirement for writing through it failed. Log only the first
        // missed preflight per process and leave all refusal accounting intact.
        let decline = |reason: &'static str| {
            static FIRST: std::sync::Once = std::sync::Once::new();
            FIRST.call_once(|| eprintln!("decaf: BlockItem.registerBlocks declined: {reason}"));
            Ok(false)
        };
        let Some(item) = receiver.filter(|value| java_allocated(value)) else {
            return decline("receiver");
        };
        if !self.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
            return decline("surface");
        }
        let block = match self
            .backend
            .host()
            .check_block_item_put(&route.member, item, args)
        {
            Ok(block) if java_allocated(&block) => block,
            Ok(_) => return decline("block origin"),
            Err(reason) => return decline(reason),
        };
        let (Some(item_id), Some(block_id)) = (self.handles.id(item), self.handles.id(&block))
        else {
            return decline("handles");
        };
        // Also caches the class for the comparison below.
        if !self.is_instance_of(env, recv, BLOCK_ITEM)? {
            return decline("item class");
        }
        let key = self.object_for(env, block_id)?;
        if key.is_null() {
            return decline("block object");
        }
        let block_item = <&JClass>::from(self.jclasses[BLOCK_ITEM].as_obj());
        let plain = !overrides(env, recv, block_item, &GET_BLOCK)? && self.plain_key(env, &key)?;
        env.delete_local_ref(key)?;
        if !plain {
            return decline("key or method overrides");
        }
        // The map holds the item for as long as the game runs.
        self.pin_for_session(env, item_id, recv)?;
        self.backend.host().put_block_item(item, &block);
        self.backend.host_calls += 1;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_native_java::{Host, HostKind, HostRef};

    fn make_route(kind: RouteKind, owner: &str, name: &str, descriptor: &str) -> Arc<Route> {
        let mut state = State::new(StdHost::with_counted_history(), Facts::default())
            .with_routes([RouteSpec {
                kind,
                member: MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            }])
            .unwrap();
        state.ensure_models_bound().unwrap();
        Arc::clone(state.route(0).unwrap())
    }

    #[test]
    fn target_registry_distinguishes_item_other_and_unknown() {
        let static_reg = make_route(
            RouteKind::Static,
            "net/minecraft/core/Registry",
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let virtual_reg = make_route(
            RouteKind::Virtual,
            "net/minecraft/core/MappedRegistry",
            "register",
            "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;Lnet/minecraft/core/RegistrationInfo;)Lnet/minecraft/core/Holder$Reference;",
        );
        let mut host = StdHost::with_counted_history();
        let item_reg = host
            .get_static(&MethodRef {
                owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
                name: "ITEM".into(),
                descriptor: "Lnet/minecraft/core/DefaultedRegistry;".into(),
            })
            .unwrap();
        let block_reg = host
            .get_static(&MethodRef {
                owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
                name: "BLOCK".into(),
                descriptor: "Lnet/minecraft/core/DefaultedRegistry;".into(),
            })
            .unwrap();
        let custom_reg = Value::Host(HostRef::new(HostKind::Registry, "1demo:custom"));
        let unknown_reg = placeholder_value(&MethodRef {
            owner: "demo/Regs".into(),
            name: "mystery".into(),
            descriptor: "()Lnet/minecraft/core/Registry;".into(),
        });
        let id = Value::Host(HostRef::new(HostKind::Identifier, "demo:seeds"));
        let val = Value::Host(HostRef::new(HostKind::JarObject, "demo/Seeds"));

        // Positive: BuiltInRegistries.ITEM (static and virtual) runs BlockItemTracker.
        assert_eq!(
            target_registry(
                &static_reg,
                None,
                &[item_reg.clone(), id.clone(), val.clone()]
            ),
            RegistrationTarget::ItemRegistry
        );
        assert_eq!(
            target_registry(&virtual_reg, Some(&item_reg), &[id.clone(), val.clone()]),
            RegistrationTarget::ItemRegistry
        );

        // Negative twin 1: known non-ITEM registries (built-in or custom) must NOT run registerBlocks.
        assert_eq!(
            target_registry(
                &static_reg,
                None,
                &[block_reg.clone(), id.clone(), val.clone()]
            ),
            RegistrationTarget::OtherRegistry
        );
        assert_eq!(
            target_registry(&static_reg, None, &[custom_reg, id.clone(), val.clone()]),
            RegistrationTarget::OtherRegistry
        );
        assert_eq!(
            target_registry(&virtual_reg, Some(&block_reg), &[id.clone(), val.clone()]),
            RegistrationTarget::OtherRegistry
        );

        // Negative twin 2: unknown/counted or Java-object registries stay Unknown (never run
        // registerBlocks speculatively; conservatively doubt vanilla rows).
        assert_eq!(
            target_registry(&static_reg, None, &[unknown_reg, id.clone(), val.clone()]),
            RegistrationTarget::Unknown
        );
        assert_eq!(
            target_registry(&static_reg, None, &[val.clone(), id, val]),
            RegistrationTarget::Unknown
        );
    }
}

//! `item.registerBlocks(Item.BY_BLOCK, item)`, made by a mod that registers its item without
//! `Items.registerItem` (Wover's `TerrainMarkerBlock` and `SpaceMarkerBlock`).
//!
//! 26.3's `BlockItem.registerBlocks(map, item)` is `map.put(getBlock(), item)`. What `BY_BLOCK`
//! holds is unknown, but the write doesn't depend on it: the map is a `HashMap`, the previous row
//! is dropped, and the host keeps the new one (`StdHost::put_block_item`). The host knows the
//! constructor's block and the selected Mixins. This module asks the JVM what the mod's classes
//! override: the item's `getBlock`, which names the key, and what `HashMap.put` calls on the block.

use super::*;

const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";
const GET_BLOCK: [(&str, &str); 1] = [("getBlock", "()Lnet/minecraft/world/level/block/Block;")];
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

impl State {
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
        let object = env.find_class("java/lang/Object")?;
        // A full bucket orders `Comparable` keys by their own `compareTo`.
        let plain = !overrides(env, recv, block_item, &GET_BLOCK)?
            && !overrides(env, &key, &object, &KEY_METHODS)?
            && !self.is_instance_of(env, &key, "java/lang/Comparable")?;
        let classes = class_chain(env, &key)?;
        env.delete_local_ref(object)?;
        env.delete_local_ref(key)?;
        if !plain || !self.backend.host().keyed_by_identity(&classes) {
            return decline("key or method overrides");
        }
        // The map holds the item for as long as the game runs.
        self.pin_for_session(env, item_id, recv)?;
        self.backend.host().put_block_item(item, &block);
        self.backend.host_calls += 1;
        Ok(true)
    }
}

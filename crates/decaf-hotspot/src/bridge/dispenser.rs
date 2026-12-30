//! `DispenserBlock.DISPENSER_REGISTRY.get(Items.BRUSH)`, which Better Archeology asks before it gives
//! its own brushes the same behavior.
//!
//! The read of the map stays counted. Its placeholder (`decaf.rt.placeholder.DispenserBehaviors`)
//! answers `get` alone, and only for the vanilla brush, with one object that stands for the behavior
//! the game registered. The host says when that entry must be there
//! ([`StdHost::brush_behavior`](horizon_native_java::StdHost::brush_behavior)). Any other key is
//! refused, never called absent: nothing here knows what else the map holds.
//!
//! The object's class is not claimed. `getClass`, `dispense` and every other use of it is counted or
//! refused as for any game object of an unknown class. `registerBehavior` stays a counted call, so
//! no mod's registration is said to have reached a dispenser.
//!
//! The answers end for the session once a call the bridge saw may have replaced the entry:
//! - `registerBehavior` or `registerProjectileBehavior` of anything but an item of the mod's own
//!   whose `asItem` is `Item`'s, or a vanilla item that is not the brush;
//! - `DispenseItemBehavior.bootStrap`, which stores new behaviors;
//! - a use of the map that is refused, since the game would go on from there, and the map handed
//!   to a game call.
use super::*;

const ITEM: &str = "net/minecraft/world/item/Item";
const ITEM_DESC: &str = "Lnet/minecraft/world/item/Item;";
const BEHAVIOR_DESC: &str = "Lnet/minecraft/core/dispenser/DispenseItemBehavior;";

/// The key of a counted read of the map, as [`placeholder_key`] writes it.
pub(super) const MAP_KEY: &str =
    r#"["net/minecraft/world/level/block/DispenserBlock","DISPENSER_REGISTRY","Ljava/util/Map;"]"#;

/// Whether entering `member` may write the brush's entry, its operands aside.
pub(super) fn exposes(member: &MethodRef) -> bool {
    registers(member)
        || member.owner == "net/minecraft/core/dispenser/DispenseItemBehavior"
            && member.name == "bootStrap"
}

/// The two calls that put an entry in the map, under whichever class a mod names: its own
/// subclass of the block inherits them.
pub(super) fn registers(member: &MethodRef) -> bool {
    matches!(
        member.name.as_str(),
        "registerBehavior" | "registerProjectileBehavior"
    ) && member
        .descriptor
        .starts_with("(Lnet/minecraft/world/level/ItemLike;")
}

/// The id of the vanilla item `value` stands for.
fn vanilla_item(value: &Value) -> Option<&str> {
    let Value::Host(handle) = value else {
        return None;
    };
    (handle.kind() == HostKind::GameRegistryObject)
        .then(|| {
            handle
                .key()
                .strip_prefix("game/item/")
                .or_else(|| handle.key().strip_prefix("client/item/"))
        })
        .flatten()
        .filter(|id| id.starts_with("minecraft:"))
}

fn is_brush(value: &Value) -> bool {
    vanilla_item(value) == Some("minecraft:brush")
}

/// `Bridge.exposeDispenserBrush()`, before a use of the map is refused. Every supervised thread may
/// say so. Outside a session there is nothing to mark.
pub(super) extern "system" fn expose_brush<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) {
    worker_boundary(&mut env, (), |_| {
        let _ = access_context(|state| {
            state.backend.brush_behavior_exposed = true;
            Ok(())
        });
    });
}

/// `Bridge.dispenserBrushBehavior(key)`. Null says only that it is not known.
pub(super) extern "system" fn brush_behavior<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    key: JObject<'l>,
) -> jobject {
    worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        match retrying(env, |state, env| state.dispenser_brush(env, &key)) {
            Ok(Some(behavior)) => behavior.into_raw(),
            Ok(None) => std::ptr::null_mut(),
            Err(fail) => {
                native_failure(env, fail, |_| {
                    "java/util/Map#get(Ljava/lang/Object;)Ljava/lang/Object;".into()
                });
                std::ptr::null_mut()
            }
        }
    })
}

impl State {
    fn dispenser_brush<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        key: &JObject,
    ) -> Result<Option<JObject<'l>>, Fail> {
        if key.is_null()
            || self.backend.host_only
            || self.backend.brush_behavior_exposed
            || !self.pinned_fabric_surface()
            || !self.is_instance_of(env, key, ITEM)?
        {
            return Ok(None);
        }
        self.ensure_models_bound()?;
        if !self.backend.answers_for(&[(
            "net/minecraft/world/level/block/DispenserBlock",
            "DISPENSER_REGISTRY",
            "Ljava/util/Map;",
        )]) {
            return Ok(None);
        }
        let key = self.decode_value(env, key, ITEM_DESC)?;
        let java = self
            .handles
            .id(&key)
            .is_some_and(|id| self.handles.java_origin(id));
        if java || !is_brush(&key) {
            return Ok(None);
        }
        let Some(behavior) = self.backend.host().brush_behavior() else {
            return Ok(None);
        };
        self.encode_value(env, behavior, BEHAVIOR_DESC).map(Some)
    }

    /// Whether the open registration (`State::enter_boxed_route`) surely puts its behavior under
    /// another key than the brush.
    pub(super) fn registers_other_item(
        &mut self,
        env: &mut JNIEnv,
        args: Option<&JObjectArray>,
    ) -> Result<bool, Fail> {
        let Some(args) = args.filter(|args| !args.is_null()) else {
            return Ok(false);
        };
        if env.get_array_length(args)? == 0 {
            return Ok(false);
        }
        let item = env.get_object_array_element(args, 0)?;
        if item.is_null() || !self.is_instance_of(env, &item, ITEM)? {
            return Ok(false);
        }
        let value = self.decode_value(env, &item, ITEM_DESC)?;
        if vanilla_item(&value).is_some() {
            return Ok(!is_brush(&value));
        }
        if !java_allocated(&value) {
            return Ok(false);
        }
        // `Item.asItem` returns `this`. A mod's own override may return the brush.
        // is_instance_of cached Item above. Compare inherited HotSpot method
        // IDs without reflecting on the mod's class while holding bridge state.
        let base = <&JClass>::from(self.jclasses[ITEM].as_obj());
        let own = block_item_put::overrides(
            env,
            &item,
            base,
            &[("asItem", "()Lnet/minecraft/world/item/Item;")],
        );
        if own.is_err() {
            block_entities::clear_pending_exception(env);
        }
        Ok(matches!(own, Ok(false)))
    }
}

pub(super) fn is_registry(value: &Value) -> bool {
    matches!(value, Value::Host(h) if h.kind() == HostKind::UnknownValue && h.key() == MAP_KEY)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISPENSER: &str = "net/minecraft/world/level/block/DispenserBlock";
    const MAP: &str = "DISPENSER_REGISTRY";
    const REGISTER: &str = "(Lnet/minecraft/world/level/ItemLike;Lnet/minecraft/core/dispenser/DispenseItemBehavior;)V";

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn a_registration_exposes_the_brush_until_its_item_is_known() {
        let state = || {
            let mut state = State::new(StdHost::new(), Facts::default())
                .with_routes([RouteSpec {
                    kind: RouteKind::Static,
                    member: member(DISPENSER, "registerBehavior", REGISTER),
                }])
                .unwrap();
            state.ensure_models_bound().unwrap();
            state
        };
        // The boxed entry waits for the operand, unless the entry was already in doubt.
        let mut boxed = state();
        boxed.enter_boxed_route(0, None).unwrap();
        assert!(!boxed.backend.brush_behavior_exposed);
        assert!(boxed.backend.brush_register_open);
        let mut unseen = state();
        unseen.backend.brush_behavior_exposed = true;
        unseen.enter_boxed_route(0, None).unwrap();
        assert!(unseen.backend.brush_behavior_exposed);
        assert!(!unseen.backend.brush_register_open);
        // A lane, and a call counted at the mod's own site, have no operand to ask.
        let mut lane = state();
        let route = Arc::clone(lane.route(0).unwrap());
        lane.backend.note_hooked_route_entry(&route);
        assert!(lane.backend.brush_behavior_exposed);
        let mut counted = state();
        counted.note_counted_poi_write(&member(
            "net/minecraft/world/level/block/DropperBlock",
            "registerProjectileBehavior",
            "(Lnet/minecraft/world/level/ItemLike;)V",
        ));
        assert!(counted.backend.brush_behavior_exposed);
        assert!(registers(&member(
            "demo/OwnDispenser",
            "registerBehavior",
            REGISTER
        )));
        // A second bootstrap has no item to ask.
        let start = member(
            "net/minecraft/core/dispenser/DispenseItemBehavior",
            "bootStrap",
            "()V",
        );
        assert!(exposes(&start) && !registers(&start));
        let mut again = state();
        again.note_counted_poi_write(&start);
        assert!(again.backend.brush_behavior_exposed);
        for (owner, name) in [
            (DISPENSER, MAP),
            (DISPENSER, "getDispenseMethod"),
            ("demo/Blocks", "register"),
        ] {
            assert!(!exposes(&member(owner, name, REGISTER)), "{owner}#{name}");
        }
    }

    #[test]
    fn other_namespaces_cannot_prove_a_vanilla_item() {
        for side in ["game", "client"] {
            let other = HostRef::new(
                HostKind::GameRegistryObject,
                format!("{side}/item/test:other"),
            );
            assert_eq!(vanilla_item(&Value::Host(other)), None);
        }
    }

    #[test]
    fn only_the_vanilla_brush_is_the_brush() {
        let item = |kind, key: &str| Value::Host(HostRef::new(kind, key));
        for key in ["game/item/minecraft:brush", "client/item/minecraft:brush"] {
            assert!(is_brush(&item(HostKind::GameRegistryObject, key)));
        }
        for value in [
            item(HostKind::GameRegistryObject, "game/item/minecraft:stick"),
            item(HostKind::GameRegistryObject, "game/block/minecraft:brush"),
            item(HostKind::GameTransient, "game/item/minecraft:brush"),
            Value::Ref(Some("game/item/minecraft:brush".into())),
            Value::Ref(None),
        ] {
            assert!(!is_brush(&value), "{value:?}");
        }
    }

    #[test]
    fn the_map_key_is_the_counted_read() {
        assert_eq!(
            MAP_KEY,
            placeholder_key(&member(DISPENSER, MAP, "Ljava/util/Map;"))
        );
    }
}

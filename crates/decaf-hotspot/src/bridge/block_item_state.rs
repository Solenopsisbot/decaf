//! `BlockItemStateProperties.EMPTY`, and `EMPTY.with(BeehiveBlock.HONEY_LEVEL, 0)`.
//!
//! FriendsAndFoes gives each of its beehive items
//! `component(DataComponents.BLOCK_STATE, BlockItemStateProperties.EMPTY.with(HONEY_LEVEL, 0))`.
//! Both values used to count, and `with` on an unknown receiver refuses.
//!
//! `EMPTY` is one session-pinned object. `with` answers a new one each time, as 26.3 does, and only
//! when all of this holds:
//!
//! * the surface is the pinned one, and the launch's Mixins leave the code these calls run as it is
//!   (`hotspot_api/block_item_state.rs`);
//! * the receiver is the object of `EMPTY`, not an equal one;
//! * the property is the object of `BlockStateProperties.LEVEL_HONEY`, which `HONEY_LEVEL` copies;
//! * the value is `Integer` 0 and the mod's own call instruction pushes that constant
//!   (`decaf.rt.StateLiterals`), since a counted call may have answered a made-up 0.
//!
//! Anything else takes its route. `Backend::dispatch_answer` answers `equals` between these
//! objects and refuses, counted, every other member of one, so no neutral value stands in for what
//! it holds. `component` accepts the value and still counts what the declared item leaves out.
use super::*;

pub(super) const BLOCK_ITEM_STATE: &str =
    "net/minecraft/world/item/component/BlockItemStateProperties";

/// Whether `value` is one of the objects answered here.
pub(super) fn own(value: &Value) -> bool {
    matches!(value, Value::Host(h) if h.block_item_states().is_some())
}

/// Whether a call of `r` reads what such an object holds: any member of one, or the `equals` of
/// another record given one.
pub(super) fn reads_own(r: &MethodRef, receiver: Option<&Value>, args: &[Value]) -> bool {
    receiver.is_some_and(own)
        || (r.owner == BLOCK_ITEM_STATE && r.name == "equals" && args.iter().any(own))
}

impl State {
    /// `None` leaves the call to its route, which counts it.
    pub(super) fn block_item_state_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if r.owner != BLOCK_ITEM_STATE || self.backend.host_only || !self.pinned_fabric_surface() {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let value = match route.kind {
            RouteKind::StaticField => {
                if !self
                    .routes
                    .fact_static_field(&r.owner, &r.name, &r.descriptor)
                {
                    return Ok(None);
                }
                let Some(value) = self.backend.model_context().empty_block_item_state(r) else {
                    return Ok(None);
                };
                if !recv.is_null() || args.is_some() {
                    return Err(Fail::Refuse(
                        "malformed BlockItemStateProperties static field read".into(),
                    ));
                }
                value
            }
            RouteKind::Virtual => {
                let (Some(receiver), Some(args)) = (receiver, args) else {
                    return Ok(None);
                };
                if !hotspot_api::block_item_state_with(r) || env.get_array_length(args)? != 2 {
                    return Ok(None);
                }
                let property = env.get_object_array_element(args, 0)?;
                let decoded = self.decode_value(env, &property, &route.params[0])?;
                env.delete_local_ref(property)?;
                let Some(value) = self
                    .backend
                    .model_context()
                    .honey_block_item_state(r, receiver, &decoded)
                else {
                    return Ok(None);
                };
                let zero = env
                    .call_static_method(
                        "decaf/rt/StateLiterals",
                        "verified",
                        "([Ljava/lang/Object;)Z",
                        &[JValue::Object(args)],
                    )?
                    .z()?;
                if !zero {
                    return Ok(None);
                }
                value
            }
            _ => return Ok(None),
        };
        let value = self.downgrade_unshimmed_answer(env, route, value)?;
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(value, Arc::clone(&route.result))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::Shim;

    /// The class name or a key alone gives no object, no pin and no answer.
    #[test]
    fn a_handle_no_answer_made_has_no_carrier() {
        let mut facts = Facts::default();
        facts.insert_class(BLOCK_ITEM_STATE, Shim::default());
        let mut state = State::new(StdHost::with_counted_history(), facts);
        let equals = MethodRef {
            owner: BLOCK_ITEM_STATE.into(),
            name: "equals".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };
        for handle in [
            HostRef::new(HostKind::BlockItemState, "empty"),
            HostRef::new(HostKind::BlockItemState, "honey_level=0/1"),
            // A mod's own `new BlockItemStateProperties(map)`.
            HostRef::new(HostKind::JarObject, format!("{BLOCK_ITEM_STATE}#01")),
        ] {
            assert_eq!(handle.class(), Some(BLOCK_ITEM_STATE));
            assert!(state.exact_shim_class(&handle).is_none(), "{handle:?}");
            let value = Value::Host(handle);
            assert!(!state.should_session_pin(&value), "{value:?}");
            assert!(!own(&value), "{value:?}");
            assert!(!reads_own(&equals, Some(&value), &[Value::Ref(None)]));
        }
    }

    /// Every member of an answered object is guarded, and so is another record's `equals` of one.
    #[test]
    fn every_read_of_an_answered_object_is_guarded() {
        let mut facts = Facts::default();
        facts.insert_class(BLOCK_ITEM_STATE, Shim::default());
        let mut state = State::new(StdHost::with_counted_history(), facts);
        let member = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let field = member(BLOCK_ITEM_STATE, "EMPTY", &format!("L{BLOCK_ITEM_STATE};"));
        let empty = state
            .backend
            .model_context()
            .empty_block_item_state(&field)
            .expect("no Mixins in this session");
        assert!(own(&empty));
        // These facts are not the pinned surface, so even this object gets no Java class.
        let Value::Host(handle) = &empty else {
            panic!("{empty:?}");
        };
        assert!(state.exact_shim_class(handle).is_none());
        assert!(!state.should_session_pin(&empty));

        let equals = member(BLOCK_ITEM_STATE, "equals", "(Ljava/lang/Object;)Z");
        let is_empty = member(BLOCK_ITEM_STATE, "isEmpty", "()Z");
        let mods = Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{BLOCK_ITEM_STATE}#01"),
        ));
        assert!(reads_own(&is_empty, Some(&empty), &[]));
        assert!(reads_own(&equals, Some(&empty), &[Value::Ref(None)]));
        assert!(reads_own(
            &equals,
            Some(&mods),
            std::slice::from_ref(&empty)
        ));
        assert!(!reads_own(&is_empty, Some(&mods), &[]));
        // `Item$Properties.component` takes one as a value and is not a read of it.
        let component = member(
            "net/minecraft/world/item/Item$Properties",
            "component",
            "()V",
        );
        assert!(!reads_own(&component, Some(&mods), &[empty]));
    }
}

//! `ItemStack.EMPTY`, read as a static field.
//!
//! Farmer's Delight reads it in the initializer of a class its item components need. The host
//! answered the field, and no Java object could stand for the answer.
//!
//! 26.3 makes one `ItemStack` for the field, so the first read makes one bare `ItemStack` shim, held
//! for the session, and each read answers it. Java's own identity, `equals` and `hashCode` are the
//! game's: `ItemStack` overrides neither. Its members go to the host, which answers or counts them.
//!
//! The host's models also say "empty" with this value where the game may hold another empty stack:
//! one that was shrunk to nothing is not `EMPTY`. So the value crosses as this object from the field
//! only, and from the item frame that `exact_game_class` proves. Everywhere else it is refused, as
//! it was before there was an object.
use super::*;

/// How far the field has been read.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum EmptyStack {
    #[default]
    Unread,
    /// The value being encoded now is the field's.
    Reading,
    Read,
}

pub(super) fn candidate(route: &Route) -> bool {
    route.kind == RouteKind::StaticField
        && route.member.owner == ITEM_STACK
        && route.member.name == "EMPTY"
}

/// Whether `value` is the host's one value for an empty stack.
fn empty(value: &Value) -> bool {
    matches!(value, Value::Host(h) if h.kind() == HostKind::GameValue && h.key() == "client/stack/empty")
}

impl State {
    /// The field's object. `None` leaves the read to the host's answer, which has no Java class.
    pub(super) fn empty_stack_field<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if self.backend.host_only
            || !self.pinned_fabric_surface()
            || !self
                .routes
                .fact_static_field(&r.owner, &r.name, &r.descriptor)
        {
            return Ok(None);
        }
        let value = self.backend.dispatch(route, None, &[], &[])?;
        // Counted, where a Mixin may have replaced the field.
        if !empty(&value) {
            return Ok(Some(Produced::Value(value, Arc::clone(&route.result))));
        }
        let before = std::mem::replace(&mut self.empty_stack, EmptyStack::Reading);
        let object = self.encode_value(env, value, &route.result);
        self.empty_stack = if object.is_ok() {
            EmptyStack::Read
        } else {
            before
        };
        Ok(Some(Produced::GlobalObject(object?)))
    }

    /// Whether `handle` is the field's value, being read now.
    pub(super) fn reads_empty_stack(&self, handle: &HostRef) -> bool {
        self.empty_stack == EmptyStack::Reading && empty(&Value::Host(handle.clone()))
    }

    /// Whether `value` says an empty stack that need not be the object of the field, which is live.
    pub(super) fn other_empty_stack(&mut self, value: &Value) -> bool {
        self.empty_stack == EmptyStack::Read
            && empty(value)
            && !matches!(value, Value::Host(h) if self.exact_game_class(h) == Some(ITEM_STACK))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_field_gives_the_empty_stack_a_class() {
        let mut state = State::new(StdHost::with_counted_history(), Facts::default());
        let value = Value::Host(HostRef::new(HostKind::GameValue, "client/stack/empty"));
        let Value::Host(handle) = &value else {
            unreachable!()
        };
        let air = HostRef::new(HostKind::GameValue, "client/stack/other");
        for (phase, reads, other) in [
            (EmptyStack::Unread, false, false),
            (EmptyStack::Reading, true, false),
            (EmptyStack::Read, false, true),
        ] {
            state.empty_stack = phase;
            assert_eq!(state.reads_empty_stack(handle), reads, "{phase:?}");
            assert!(!state.reads_empty_stack(&air), "{phase:?}");
            assert_eq!(state.other_empty_stack(&value), other, "{phase:?}");
            assert!(!state.other_empty_stack(&Value::Host(air.clone())));
        }
    }
}

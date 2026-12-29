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

/// Whether the model answered `EMPTY.getOrDefault(type, fallback)` with a boxed fallback.
///
/// The host keeps only a box's value, and encoding it again makes another object. The game gives
/// back the reference it was handed, so both transports do that instead. A counted or refused call
/// has no such answer and stays as it was. Bits are compared, so a `NaN` is itself.
pub(super) fn answered_boxed_fallback(
    route: &Route,
    receiver: Option<&Value>,
    fallback: &Value,
    answer: &Value,
) -> bool {
    route.member.name == "getOrDefault"
        && route.member.descriptor
            == "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Ljava/lang/Object;"
        && receiver.is_some_and(empty)
        && match (fallback, answer) {
            (Value::Float(a), Value::Float(b)) => a.to_bits() == b.to_bits(),
            (Value::Int(_) | Value::Long(_) | Value::Boxed(_), _) => fallback == answer,
            _ => false,
        }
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
    fn only_an_answered_box_of_the_empty_stack_keeps_its_reference() {
        let mut state = State::new(StdHost::with_counted_history(), Facts::default());
        let id = state
            .routes
            .link(RouteSpec {
                kind: RouteKind::Virtual,
                member: MethodRef {
                    owner: ITEM_STACK.into(),
                    name: "getOrDefault".into(),
                    descriptor: "(Lnet/minecraft/core/component/DataComponentType;\
                                 Ljava/lang/Object;)Ljava/lang/Object;"
                        .into(),
                },
            })
            .unwrap();
        let route = state.route(id).unwrap();
        let empty = Value::Host(HostRef::new(HostKind::GameValue, "client/stack/empty"));
        let other = Value::Host(HostRef::new(HostKind::GameValue, "client/stack/other"));
        let same = |receiver, fallback: &Value, answer: &Value| {
            answered_boxed_fallback(route, Some(receiver), fallback, answer)
        };
        for value in [
            Value::Int(100_000),
            Value::Long(100_000),
            Value::Float(f64::NAN),
            Value::Boxed(Boxed::Integer(100_000)),
            Value::Boxed(Boxed::Float(f32::NAN.to_bits())),
            Value::Boxed(Boxed::Boolean(true)),
            Value::Boxed(Boxed::Short(1000)),
            Value::Boxed(Boxed::Byte(5)),
            Value::Boxed(Boxed::Character(4096)),
        ] {
            assert!(same(&empty, &value, &value), "{value:?}");
            assert!(!same(&other, &value, &value), "{value:?}");
            assert!(!same(&empty, &value, &Value::Ref(None)), "{value:?}");
        }
        assert!(!same(&empty, &Value::Int(1), &Value::Int(2)));
        assert!(!same(&empty, &Value::Float(0.0), &Value::Float(-0.0)));
        assert!(!same(&empty, &Value::Ref(None), &Value::Ref(None)));
    }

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

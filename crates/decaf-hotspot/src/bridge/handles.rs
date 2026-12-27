//! Java owns reachability and slot reuse. Each populated slot belongs to one
//! generation. Rust holds the Decaf value and no strong Java reference.

use horizon_native_java::{HostKind, HostRef, Value};
use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

/// The reverse indexes are looked up on every reference a call crosses, so
/// they hash with a multiply-rotate hasher (the one rustc uses) instead of
/// SipHash. Their keys come from the host's models, not from an attacker.
type Fast<K> = HashMap<K, i64, BuildHasherDefault<FxHasher>>;

#[derive(Default)]
pub(super) struct Handles {
    slots: Vec<Option<Slot>>,
    hosts: Fast<Identity>,
    text: Fast<String>,
    /// The slots of [`HostRef::is_dig_stop`] positions, which `hosts` files by origin.
    /// HostRef equality uses the kind and coordinate key. Identity remains in `hosts`.
    dig_stops: HashMap<HostRef, Vec<i64>>,
    /// A stack may move or be retained by Java. Never mint a second object for the same
    /// item from a different firing while the previous stack might still be live.
    event_stacks: HashMap<String, Vec<i64>>,
}

struct Slot {
    live: i64,
    value: Value,
    /// Rust minted this value for a Java object that nothing else holds: a mod
    /// object, a lambda, an array. A host value adopted onto a Java wrapper is
    /// not one, since the value itself can make a new wrapper.
    java_origin: bool,
    /// Set only for an eligible counted enum lookup, lost on slot reuse.
    deferred_lookup: bool,
    /// An equipment constructor populated every field in this generation.
    equipment: bool,
    /// The JVM-owned item or entity value (`item_values::Kind`, `0` for none) whose canonical
    /// constructor populated every field in this generation.
    record: u8,
    /// No number that record's constructor was given may come from a counted call.
    known_numbers: bool,
}

/// What makes two host values one Java object, as a reverse-index key.
enum Identity {
    Key(HostRef),
    Origin(HostKind, u64),
    /// A game static's own object (`BlockPos.ZERO`, [`HostRef::static_root`]): one per root,
    /// never shadowed by an equal value from another producer.
    Static(HostKind, &'static str),
}

/// [`Identity`] borrowed from a handle, so a lookup clones nothing.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum View<'a> {
    Key(&'a HostRef),
    Origin(HostKind, u64),
    Static(HostKind, &'static str),
}

impl<'a> View<'a> {
    fn of(handle: &'a HostRef) -> Self {
        if let Some(root) = handle.static_root() {
            return Self::Static(handle.kind(), root);
        }
        if !handle.canonical()
            && (matches!(
                handle.kind(),
                HostKind::Identifier
                    | HostKind::BlockItemId
                    | HostKind::CommandRequirement
                    | HostKind::FileToIdConverter
                    | HostKind::Optional
                    | HostKind::Path
            ) || handle.chat_value_class().is_some()
                || handle.has_food_snapshot()
                || handle.is_event_allocation()
                || handle.is_dig_stop())
        {
            Self::Origin(handle.kind(), handle.origin())
        } else {
            // On other handles the semantic key may name a singleton or an
            // unknown alias. Materialization checks that identity is known.
            Self::Key(handle)
        }
    }
}

impl From<&HostRef> for Identity {
    fn from(handle: &HostRef) -> Self {
        match View::of(handle) {
            View::Key(handle) => Self::Key(handle.clone()),
            View::Origin(kind, origin) => Self::Origin(kind, origin),
            View::Static(kind, root) => Self::Static(kind, root),
        }
    }
}

/// An owned key and a borrowed view hash and compare alike, so the map can be
/// asked with a view (`HashMap::get` through [`Borrow`]).
trait Lookup {
    fn view(&self) -> View<'_>;
}

impl Lookup for Identity {
    fn view(&self) -> View<'_> {
        match self {
            Self::Key(handle) => View::Key(handle),
            Self::Origin(kind, origin) => View::Origin(*kind, *origin),
            Self::Static(kind, root) => View::Static(*kind, root),
        }
    }
}

impl Lookup for View<'_> {
    fn view(&self) -> View<'_> {
        *self
    }
}

impl<'a> Borrow<dyn Lookup + 'a> for Identity {
    fn borrow(&self) -> &(dyn Lookup + 'a) {
        self
    }
}

impl Hash for dyn Lookup + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.view().hash(state);
    }
}

impl PartialEq for dyn Lookup + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.view() == other.view()
    }
}

impl Eq for dyn Lookup + '_ {}

impl Hash for Identity {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.view().hash(state);
    }
}

impl PartialEq for Identity {
    fn eq(&self, other: &Self) -> bool {
        self.view() == other.view()
    }
}

impl Eq for Identity {}

/// rustc's FxHasher: a word at a time, rotate, xor, multiply.
#[derive(Default, Clone, Copy)]
struct FxHasher(u64);

impl FxHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.add(u64::from_le_bytes(*word));
        }
        if !rest.is_empty() {
            let mut word = [0; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }

    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }

    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    fn write_isize(&mut self, i: isize) {
        self.add(i as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

impl Handles {
    pub(super) fn get(&self, id: i64) -> Option<&Value> {
        let slot = self.slots.get(id as u32 as usize)?.as_ref()?;
        (slot.live == id).then_some(&slot.value)
    }

    /// Whether the value behind `id` was minted for a Java object.
    pub(super) fn java_origin(&self, id: i64) -> bool {
        self.slots
            .get(id as u32 as usize)
            .and_then(|slot| slot.as_ref())
            .is_some_and(|slot| slot.live == id && slot.java_origin)
    }

    /// Permission belongs to one handle generation, never to the common #705 key.
    /// A cached placeholder shared with any unaudited producer remains ineligible.
    pub(super) fn lookup_provenance(&mut self, id: i64, fresh: bool, eligible: bool) {
        if let Some(Some(slot)) = self.slots.get_mut(id as u32 as usize)
            && slot.live == id
            && !slot.java_origin
            && matches!(&slot.value, Value::Host(h) if h.kind() == HostKind::UnknownValue)
        {
            slot.deferred_lookup = eligible && (fresh || slot.deferred_lookup);
        }
    }

    pub(super) fn equipment(&self, id: i64) -> bool {
        self.slots
            .get(id as u32 as usize)
            .and_then(|slot| slot.as_ref())
            .is_some_and(|slot| slot.live == id && slot.java_origin && slot.equipment)
    }

    pub(super) fn mark_equipment(&mut self, id: i64, complete: bool) {
        if let Some(Some(slot)) = self.slots.get_mut(id as u32 as usize)
            && slot.live == id
            && slot.java_origin
        {
            slot.equipment = complete;
        }
    }

    /// The [`Slot::record`] kind of a Java-origin handle in this generation, `0` for none.
    pub(super) fn record(&self, id: i64) -> u8 {
        self.slots
            .get(id as u32 as usize)
            .and_then(|slot| slot.as_ref())
            .filter(|slot| slot.live == id && slot.java_origin)
            .map_or(0, |slot| slot.record)
    }

    pub(super) fn mark_record(&mut self, id: i64, kind: u8) {
        if let Some(Some(slot)) = self.slots.get_mut(id as u32 as usize)
            && slot.live == id
            && slot.java_origin
        {
            slot.record = kind;
        }
    }

    /// Whether [`Self::mark_known_numbers`] was called for this generation's record.
    pub(super) fn known_numbers(&self, id: i64) -> bool {
        self.slots
            .get(id as u32 as usize)
            .and_then(|slot| slot.as_ref())
            .is_some_and(|slot| slot.live == id && slot.record != 0 && slot.known_numbers)
    }

    pub(super) fn mark_known_numbers(&mut self, id: i64) {
        if let Some(Some(slot)) = self.slots.get_mut(id as u32 as usize)
            && slot.live == id
            && slot.java_origin
        {
            slot.known_numbers = true;
        }
    }

    pub(super) fn can_defer_lookup(&self, id: i64) -> bool {
        self.slots
            .get(id as u32 as usize)
            .and_then(|slot| slot.as_ref())
            .is_some_and(|slot| slot.live == id && slot.deferred_lookup && !slot.java_origin)
    }

    pub(super) fn id(&self, value: &Value) -> Option<i64> {
        match value {
            Value::Host(handle) => self.hosts.get(&View::of(handle) as &dyn Lookup).copied(),
            Value::Ref(Some(text)) => self.text.get(text).copied(),
            _ => None,
        }
    }

    /// The slots `value` may already be the object of, though [`Self::id`] names none: a
    /// finished dig's position and an equal one of unknown origin are filed apart. A caller
    /// about to make an object for `value` must refuse while one of these lives.
    pub(super) fn unproven_equals(&self, value: &Value) -> Vec<i64> {
        let Value::Host(new) = value else {
            return Vec::new();
        };
        let equals: Vec<i64> = if let Some(item) = new.event_stack_item() {
            let Some(stacks) = self.event_stacks.get(item) else {
                return Vec::new();
            };
            stacks.clone()
        } else if new.is_dig_stop() {
            let filed = self.hosts.get(&View::Key(new) as &dyn Lookup);
            filed.copied().into_iter().collect()
        } else if !self.dig_stops.is_empty() && matches!(View::of(new), View::Key(_)) {
            let Some(same_location) = self.dig_stops.get(new) else {
                return Vec::new();
            };
            same_location.clone()
        } else {
            return Vec::new();
        };
        let unknown = |id: &i64| match self.get(*id) {
            Some(Value::Host(old)) => new.same_object(old).is_none(),
            _ => false,
        };
        equals.into_iter().filter(unknown).collect()
    }

    pub(super) fn insert(&mut self, id: i64, value: Value, java_origin: bool) -> Option<Value> {
        let slot = id as u32 as usize;
        if slot >= self.slots.len() {
            self.slots.resize_with(slot + 1, || None);
        }
        let retired = self.slots[slot].as_ref().map(|old| old.live);
        let previous = retired.and_then(|id| self.remove(id));
        match &value {
            Value::Host(handle) => {
                self.hosts.insert(handle.into(), id);
                if let Some(item) = handle.event_stack_item() {
                    self.event_stacks
                        .entry(item.to_owned())
                        .or_default()
                        .push(id);
                }
                if handle.is_dig_stop() {
                    self.dig_stops.entry(handle.clone()).or_default().push(id);
                }
            }
            Value::Ref(Some(text)) => {
                self.text.insert(text.clone(), id);
            }
            _ => {}
        }
        self.slots[slot] = Some(Slot {
            live: id,
            value,
            java_origin,
            deferred_lookup: false,
            equipment: false,
            record: 0,
            known_numbers: false,
        });
        previous
    }

    /// Every live handle whose value `matches`, in slot order. A full scan: for a rare event
    /// (a server stopping, `State::end_server`), never a crossing.
    pub(super) fn ids_where(&self, matches: impl Fn(&Value) -> bool) -> Vec<i64> {
        self.slots
            .iter()
            .flatten()
            .filter(|slot| matches(&slot.value))
            .map(|slot| slot.live)
            .collect()
    }

    pub(super) fn remove(&mut self, id: i64) -> Option<Value> {
        let slot = self.slots.get_mut(id as u32 as usize)?;
        if !matches!(slot, Some(old) if old.live == id) {
            return None;
        }
        let Slot { value, .. } = slot.take()?;
        match &value {
            Value::Host(handle) => {
                if let Some(item) = handle.event_stack_item()
                    && let Some(ids) = self.event_stacks.get_mut(item)
                {
                    ids.retain(|slot| *slot != id);
                    if ids.is_empty() {
                        self.event_stacks.remove(item);
                    }
                }
                if handle.is_dig_stop()
                    && let Some(ids) = self.dig_stops.get_mut(handle)
                {
                    ids.retain(|stop| *stop != id);
                    if ids.is_empty() {
                        self.dig_stops.remove(handle);
                    }
                }
                let identity = View::of(handle);
                let identity = &identity as &dyn Lookup;
                if self.hosts.get(identity) == Some(&id) {
                    self.hosts.remove(identity);
                }
            }
            Value::Ref(Some(text)) if self.text.get(text) == Some(&id) => {
                self.text.remove(text);
            }
            _ => {}
        }
        Some(value)
    }
}

#[cfg(test)]
mod static_root_tests {
    use super::*;
    use horizon_native_java::{Host, MethodRef, StdHost};

    fn zero(host: &mut StdHost) -> Value {
        host.get_static(&MethodRef {
            owner: "net/minecraft/core/BlockPos".into(),
            name: "ZERO".into(),
            descriptor: "Lnet/minecraft/core/BlockPos;".into(),
        })
        .unwrap()
    }

    /// w1220-p1: every `BlockPos.ZERO` read finds the slot of the first one, and an equal
    /// position from another producer neither finds it nor replaces it.
    #[test]
    fn a_static_root_has_its_own_slot() {
        let mut host = StdHost::new();
        let (first, second) = (zero(&mut host), zero(&mut host));
        let (Value::Host(a), Value::Host(b)) = (&first, &second) else {
            panic!("{first:?}");
        };
        assert_eq!(a.static_root(), Some("BlockPos.ZERO"));
        assert_eq!(a.same_object(b), Some(true));
        assert!(host.is_strongly_reachable_handle(a));
        let fresh = Value::Host(HostRef::new(HostKind::GameValue, "block-pos/0,0,0"));
        let Value::Host(f) = &fresh else {
            unreachable!()
        };
        // Equal by fields, `==` unknown: never claimed as ZERO, never as a fresh object.
        assert_eq!(first, fresh);
        assert_eq!(a.same_object(f), None);
        let mut handles = Handles::default();
        handles.insert(5, first.clone(), false);
        assert_eq!(handles.id(&second), Some(5));
        assert_eq!(handles.id(&fresh), None);
        handles.insert(6, fresh.clone(), false);
        assert_eq!(handles.id(&second), Some(5));
        assert_eq!(handles.id(&fresh), Some(6));
        assert_eq!(handles.remove(6), Some(fresh));
        assert_eq!(handles.id(&second), Some(5));
    }
}

#[cfg(test)]
mod event_allocation_tests {
    use super::*;

    /// Two clicks on one block face are two hits and two positions, each with its own slot
    /// while both live. An equal value of another producer takes neither.
    #[test]
    fn each_click_has_its_own_slot() {
        let click = || HostRef::event_block_hit("game/block-hit/7,2,3/UP", "block-pos/7,2,3");
        let (a, b) = (click(), click());
        let mut handles = Handles::default();
        for (first, second) in [
            (a.clone(), b.clone()),
            (
                a.event_hit_pos().unwrap().clone(),
                b.event_hit_pos().unwrap().clone(),
            ),
        ] {
            let plain = Value::Host(HostRef::new(first.kind(), first.key()));
            let (first, second) = (Value::Host(first), Value::Host(second));
            assert_eq!(first, second);
            handles.insert(5, first.clone(), false);
            assert_eq!(handles.id(&first), Some(5));
            assert_eq!(handles.id(&second), None);
            assert_eq!(handles.id(&plain), None);
            handles.insert(6, second.clone(), false);
            assert_eq!(handles.id(&first), Some(5));
            assert_eq!(handles.id(&second), Some(6));
            handles.remove(5);
            assert_eq!(handles.id(&first), None);
            assert_eq!(handles.id(&second), Some(6));
            handles.remove(6);
        }
    }
}

#[cfg(test)]
mod dig_position_tests {
    use super::*;

    #[test]
    fn a_dig_stop_only_competes_with_slots_at_its_own_position() {
        let mut handles = Handles::default();
        for i in 1..=10000 {
            handles.insert(
                i,
                Value::Host(HostRef::dig_stop_pos([i as i32, 65, 7])),
                false,
            );
        }
        let at = |x| {
            Value::Host(HostRef::new(
                HostKind::GameValue,
                format!("block-pos/{x},65,7"),
            ))
        };
        assert_eq!(handles.dig_stops.len(), 10000);
        assert!(handles.unproven_equals(&at(0)).is_empty());
        assert_eq!(handles.unproven_equals(&at(5000)), [5000]);
        handles.remove(5000);
        assert!(handles.unproven_equals(&at(5000)).is_empty());
        assert_eq!(handles.unproven_equals(&at(4999)), [4999]);
        assert_eq!(handles.unproven_equals(&at(5001)), [5001]);
        for i in 1..=10000 {
            handles.remove(i);
        }
        assert!(handles.dig_stops.is_empty());
    }

    /// A finished dig's position has its own slot beside its attack's. An equal position of
    /// unknown origin is reported against it, whichever of the two came first.
    #[test]
    fn a_dig_stop_has_its_own_slot_and_unknown_positions_still_clash() {
        let stop = || Value::Host(HostRef::dig_stop_pos([7, 2, 3]));
        let plain = Value::Host(HostRef::new(HostKind::GameValue, "block-pos/7,2,3"));
        let elsewhere = Value::Host(HostRef::new(HostKind::GameValue, "block-pos/7,2,4"));
        let none: [i64; 0] = [];
        let (first, second) = (stop(), stop());
        assert_eq!(first, plain);
        let mut handles = Handles::default();
        handles.insert(5, plain.clone(), false);
        assert_eq!(handles.id(&first), None);
        assert_eq!(handles.unproven_equals(&first), [5]);
        handles.remove(5);
        assert_eq!(handles.unproven_equals(&first), none);

        handles.insert(6, first.clone(), false);
        handles.insert(7, second.clone(), false);
        assert_eq!(handles.id(&first), Some(6));
        assert_eq!(handles.id(&second), Some(7));
        assert_eq!(handles.unproven_equals(&stop()), none);
        assert_eq!(handles.id(&plain), None);
        assert_eq!(handles.unproven_equals(&plain), [6, 7]);
        assert_eq!(handles.unproven_equals(&elsewhere), none);
        // A click's position is filed by its own origin, as before.
        let hit = HostRef::event_block_hit("game/block-hit/7,2,3/UP", "block-pos/7,2,3");
        let click = Value::Host(hit.event_hit_pos().unwrap().clone());
        assert_eq!(handles.unproven_equals(&click), none);
        handles.remove(6);
        assert_eq!(handles.unproven_equals(&plain), [7]);
        // A reused slot forgets the position it held.
        handles.insert(7, elsewhere, false);
        assert_eq!(handles.unproven_equals(&plain), none);
    }
}

#[cfg(test)]
mod command_requirement_tests {
    use super::*;
    use horizon_native_java::{Host, MethodRef, StdHost};

    /// Two `Commands.hasPermission` calls on one check are two objects, each with its own
    /// slot while both live. The key as text takes neither, and gives no level.
    #[test]
    fn each_factory_call_has_its_own_slot() {
        let check = "Lnet/minecraft/server/permissions/PermissionCheck;";
        let member = |name: &str, descriptor: String| MethodRef {
            owner: "net/minecraft/commands/Commands".into(),
            name: name.into(),
            descriptor,
        };
        let mut host = StdHost::new();
        let args = [host
            .get_static(&member("LEVEL_GAMEMASTERS", check.into()))
            .unwrap()];
        let factory = member(
            "hasPermission",
            format!("({check})Lnet/minecraft/server/permissions/PermissionProviderCheck;"),
        );
        let make = || host.registration_predicate(&factory, &args).unwrap();
        let (first, second) = (make(), make());
        let Value::Host(a) = &first else {
            panic!("{first:?}");
        };
        let text = HostRef::new(a.kind(), a.key());
        assert_eq!(host.registration_level(&text), None);
        let text = Value::Host(text);
        assert_eq!(first, second);
        let mut handles = Handles::default();
        handles.insert(5, first.clone(), false);
        assert_eq!(handles.id(&first.clone()), Some(5));
        assert_eq!(handles.id(&second), None);
        assert_eq!(handles.id(&text), None);
        handles.insert(6, second.clone(), false);
        assert_eq!(handles.id(&first), Some(5));
        assert_eq!(handles.id(&second), Some(6));
        // A collected result lets go of its own slot only.
        handles.remove(5);
        assert_eq!(handles.id(&first), None);
        assert_eq!(handles.id(&second), Some(6));
        assert_eq!(handles.id(&text), None);
    }
}

#[cfg(test)]
mod deferred_lookup_tests {
    use super::*;

    #[test]
    fn lookup_permission_never_spreads_to_unverified_aliases_or_new_generations() {
        let mut handles = Handles::default();
        let lookup = Value::Host(HostRef::new(HostKind::UnknownValue, "opaque"));
        handles.insert(7, lookup.clone(), false);
        handles.lookup_provenance(7, true, true);
        handles.lookup_provenance(7, false, true);
        assert!(handles.can_defer_lookup(7));
        handles.lookup_provenance(7, false, false);
        handles.lookup_provenance(7, false, true);
        assert!(!handles.can_defer_lookup(7));
        let next = (1_i64 << 32) | 7;
        handles.insert(next, lookup.clone(), false);
        handles.lookup_provenance(next, true, true);
        assert!(!handles.can_defer_lookup(7));
        assert!(handles.can_defer_lookup(next));
        handles.insert(7, lookup, true);
        handles.lookup_provenance(7, true, true);
        assert!(!handles.can_defer_lookup(7));
        assert!(!handles.can_defer_lookup(next));
    }
}

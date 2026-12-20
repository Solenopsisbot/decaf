//! Exact bounded model of `Collections.newSetFromMap` over the host's
//! existing mutable collection handles.

use crate::runtime::{Boxed, Host, MethodRef, NativeError, StdHost, Value, expect_ref};

const SET_CLASS: &str = "java/util/Collections$SetFromMap";

impl StdHost {
    /// The JDK's live `SetFromMap` factory. Unsupported map implementations
    /// stay counted; the existing mutable map table remains the source of
    /// truth for supported views.
    pub(crate) fn new_set_from_map(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != "java/util/Collections"
            || r.name != "newSetFromMap"
            || r.descriptor != "(Ljava/util/Map;)Ljava/util/Set;"
        {
            return None;
        }
        let Some(map) = args.first().and_then(expect_ref) else {
            return Some(Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: Some(
                    "Cannot invoke \"java.util.Map.isEmpty()\" because \"map\" is null".into(),
                ),
                frame: None,
            }));
        };
        // A `Collections.synchronizedMap` wrapper is modelled as an empty
        // stand-in map of the wrapper's kind, not as the map it wraps: a set
        // over it would write to the stand-in and answer `containsKey`,
        // `size` and the non-empty check from it. Counted, empty or not.
        if self.synchronized_views.contains_key(map) {
            return None;
        }
        let values = self.mutable_collections.get(map)?;
        if !values.is_empty() {
            return Some(Err(NativeError::UncaughtException {
                class: "java/lang/IllegalArgumentException".into(),
                message: Some("Map is non-empty".into()),
                frame: None,
            }));
        }
        let class = map.split_once('#').map_or(map.as_str(), |(class, _)| class);
        // `SetFromMap` delegates every operation to the map. The bounded host
        // can prove the exact order/equality/mod-count contract only for these
        // map implementations, and an `IdentityHashMap` for the calls the
        // identity model answers (`invoke_identity_set_from_map`; the rest
        // of its calls are counted); every other Map stays counted (#316).
        if !matches!(
            class,
            "java/util/HashMap"
                | "java/util/LinkedHashMap"
                | "java/util/IdentityHashMap"
                | "java/util/concurrent/ConcurrentHashMap"
        ) {
            return None;
        }
        let marker = crate::runtime::jar_object::collection_key_for(
            SET_CLASS,
            crate::runtime::jar_object::CollectionFamily::Neutral,
            self.next_set_from_map as usize,
        );
        self.next_set_from_map = self.next_set_from_map.saturating_add(1);
        self.mutable_collections.insert(marker.clone(), Vec::new());
        self.set_from_map_views
            .insert(marker.clone(), map.to_owned());
        Some(Ok(crate::runtime::jar_object::collection(marker)))
    }

    pub(crate) fn set_from_map_remove_if(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        _args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if r.name != "removeIf" || r.descriptor != "(Ljava/util/function/Predicate;)Z" {
            return None;
        }
        // `Runtime::set_from_map_remove_if_runtime` runs jar/lambda predicates.
        // Reaching the host directly means the predicate cannot be run: count
        // and taint the set and backing map without mutating from a placeholder (#598).
        if let Some(marker) = crate::runtime::jar_object::object_key(receiver).map(str::to_owned) {
            self.mark_host_collection_uncertain(&marker);
            if let Some(map) = self.set_from_map_views.get(&marker).cloned() {
                self.mark_host_collection_uncertain(&map);
            }
        }
        Some(self.unknown_host_call(r))
    }

    pub(crate) fn set_from_map_retain_all(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if r.name != "retainAll" || r.descriptor != "(Ljava/util/Collection;)Z" {
            return None;
        }
        let marker = crate::runtime::jar_object::object_key(receiver)?.to_owned();
        let map = self.set_from_map_views.get(&marker)?.clone();
        // Members of an `IdentityHashMap` compare by `==`, not by value.
        if map.starts_with("java/util/IdentityHashMap#") {
            return Some(self.unknown_host_call(r));
        }
        let source = args.first()?;
        let retained = match crate::runtime::runtime_collection_values(self, source) {
            Ok(values) => values,
            Err(error) => return Some(Err(error)),
        };
        let values = self.mutable_collections.get_mut(&map)?;
        let mut changed = false;
        let mut kept = Vec::with_capacity(values.len());
        for pair in values.as_chunks::<2>().0 {
            let keep = retained.iter().any(|value| value == &pair[0]);
            changed |= !keep;
            if keep {
                kept.extend(pair.iter().cloned());
            }
        }
        *values = kept;
        Some(Ok(Value::Int(changed as i32)))
    }

    /// Mutators that SetFromMap must route to its backing map. Reads and
    /// iteration use `set_from_map_values` through `mutable_values`.
    pub(crate) fn set_from_map_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        // The table is keyed by the host handle's identity. A String spelling
        // the key is deliberately rejected before this lookup (#156 P12b).
        let Value::Host(handle) = receiver else {
            return None;
        };
        if handle.kind() != crate::runtime::host_ref::HostKind::Collection {
            return None;
        }
        let map = self.set_from_map_views.get(handle.key())?.clone();
        // Members of an `IdentityHashMap` compare by `==`, not by value: the
        // arms below that look a member up are counted for it.
        if map.starts_with("java/util/IdentityHashMap#")
            && matches!(r.name.as_str(), "add" | "remove" | "addAll" | "removeAll")
        {
            return Some(self.unknown_host_call(r));
        }
        let chm = self.is_chm_set(receiver);
        let values = self.mutable_collections.get_mut(&map)?;
        let position = |values: &[Value], key: &Value| -> Option<Option<usize>> {
            Some(
                values
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .position(|pair| pair[0] == *key),
            )
        };
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("add", "(Ljava/lang/Object;)Z") => {
                let key = args.first()?.clone();
                if chm && matches!(key, Value::Ref(None)) {
                    return Some(Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: Some("null".into()),
                        frame: None,
                    }));
                }
                let Some(position) = position(values, &key) else {
                    return Some(self.unknown_host_call(r));
                };
                if position.is_some() {
                    return Some(Ok(Value::Int(0)));
                }
                values.extend([key, Value::Boxed(Boxed::Boolean(true))]);
                Some(Ok(Value::Int(1)))
            }
            ("remove", "(Ljava/lang/Object;)Z") => {
                let key = args.first()?;
                if chm && matches!(key, Value::Ref(None)) {
                    return Some(Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot invoke \"Object.hashCode()\" because \"key\" is null".into(),
                        ),
                        frame: None,
                    }));
                }
                let Some(position) = position(values, key) else {
                    return Some(self.unknown_host_call(r));
                };
                let Some(index) = position else {
                    return Some(Ok(Value::Int(0)));
                };
                values.drain(index * 2..index * 2 + 2);
                Some(Ok(Value::Int(1)))
            }
            ("clear", "()V") => {
                values.clear();
                Some(Ok(Value::Void))
            }
            // `AbstractCollection.addAll` / `AbstractSet.removeAll` on a
            // `ConcurrentHashMap`-backed set: the result and the set after it
            // do not depend on either collection's order. A null element
            // throws part-way, at a point that does, so it stays counted;
            // so does an argument the host holds no elements for.
            ("addAll" | "removeAll", "(Ljava/util/Collection;)Z") if chm => {
                let source = args.first()?.clone();
                let Ok(others) = crate::runtime::runtime_collection_values(self, &source) else {
                    return Some(self.unknown_host_call(r));
                };
                if matches!(source, Value::Ref(None))
                    || others.iter().any(|value| matches!(value, Value::Ref(None)))
                {
                    return Some(self.unknown_host_call(r));
                }
                let values = self.mutable_collections.get_mut(&map)?;
                let mut changed = false;
                if r.name == "addAll" {
                    for key in others {
                        let present = values.as_chunks::<2>().0.iter().any(|pair| pair[0] == key);
                        if !present {
                            values.extend([key, Value::Boxed(Boxed::Boolean(true))]);
                            changed = true;
                        }
                    }
                } else {
                    let mut kept = Vec::with_capacity(values.len());
                    for pair in values.as_chunks::<2>().0 {
                        let drop = others.iter().any(|value| value == &pair[0]);
                        changed |= drop;
                        if !drop {
                            kept.extend(pair.iter().cloned());
                        }
                    }
                    *values = kept;
                }
                Some(Ok(Value::Int(i32::from(changed))))
            }
            _ => None,
        }
    }
}

pub(crate) fn known_set_hash(value: &Value) -> Option<i32> {
    match value {
        Value::Int(value) => Some(*value),
        Value::Long(value) => Some((*value ^ ((*value as u64) >> 32) as i64) as i32),
        Value::Float(value) => Some(value.to_bits() as i32),
        Value::Ref(None) => Some(0),
        Value::Ref(Some(marker)) if !marker.contains('#') && !marker.contains('/') => {
            Some(crate::runtime::jdk_model::java_string_hash(marker))
        }
        _ => None,
    }
}

pub(crate) fn is_set_value(value: &Value) -> bool {
    let Some(marker) = expect_ref(value) else {
        return false;
    };
    let class = marker
        .split_once('#')
        .map_or(marker.as_str(), |(class, _)| class);
    class == "set"
        || crate::runtime::is_set_owner(class)
        || matches!(
            class,
            "java/util/ImmutableCollections$Set12"
                | "java/util/ImmutableCollections$SetN"
                | "java/util/Collections$EmptySet"
                | "java/util/Collections$SingletonSet"
                | "java/util/Collections$UnmodifiableSet"
                | "com/google/common/collect/RegularImmutableSet"
                | "com/google/common/collect/SingletonImmutableSet"
        )
}

/// The calls on a `ConcurrentHashMap`-backed set whose answer depends on the
/// map's iteration order, which only a JVM's hash table layout decides: they
/// are counted, never answered. Membership, size, equality and `hashCode` do
/// not depend on order and are answered.
pub(crate) fn chm_set_ordered_read(name: &str, descriptor: &str) -> bool {
    matches!(
        (name, descriptor),
        ("iterator", "()Ljava/util/Iterator;")
            | ("toArray", "()[Ljava/lang/Object;")
            | ("toArray", "([Ljava/lang/Object;)[Ljava/lang/Object;")
            | ("toArray", "(Ljava/util/function/IntFunction;)[Ljava/lang/Object;")
            // Runs the action in iteration order (#548 review).
            | ("forEach", "(Ljava/util/function/Consumer;)V")
            // Tests the predicate in iteration order: a predicate's side
            // effects would show it (#548 re-review).
            | ("removeIf", "(Ljava/util/function/Predicate;)Z")
            | ("stream", "()Ljava/util/stream/Stream;")
            | ("parallelStream", "()Ljava/util/stream/Stream;")
            | ("spliterator", "()Ljava/util/Spliterator;")
            | ("toString", "()Ljava/lang/String;")
    )
}

#[cfg(test)]
mod tests {
    use crate::runtime::host_ref::HostKind;
    use crate::runtime::jar_object::{self, CollectionFamily};
    use crate::runtime::{Host, MethodRef, StdHost, Value};

    fn factory() -> MethodRef {
        MethodRef {
            owner: "java/util/Collections".into(),
            name: "newSetFromMap".into(),
            descriptor: "(Ljava/util/Map;)Ljava/util/Set;".into(),
        }
    }

    fn call(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: "java/util/Set".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// A `MethodHandle` call on a JDK receiver reaches the host directly,
    /// skipping the runtime's identity model: the host's value comparison
    /// must not answer for an `IdentityHashMap`-backed set.
    #[test]
    fn the_host_counts_what_it_would_compare_by_value_on_an_identity_backed_set() {
        let mut host = StdHost::new();
        let map_key = jar_object::collection_key_for(
            "java/util/IdentityHashMap",
            CollectionFamily::Neutral,
            9002,
        );
        host.mutable_collections.insert(map_key.clone(), Vec::new());
        let map = jar_object::collection(map_key.clone());
        let set = host
            .new_set_from_map(&factory(), std::slice::from_ref(&map))
            .expect("IdentityHashMap is supported")
            .expect("empty backing map succeeds");
        assert!(host.is_identity_set_from_map(&set));
        let key = Value::Ref(Some("k".into()));
        let object = "(Ljava/lang/Object;)Z";
        let collection = "(Ljava/util/Collection;)Z";
        for (name, descriptor) in [
            ("add", object),
            ("contains", object),
            ("remove", object),
            ("removeAll", collection),
            ("retainAll", collection),
        ] {
            let before = host.unknown_host_call_count();
            let _ = host.invoke_instance(&call(name, descriptor), &set, std::slice::from_ref(&key));
            assert_eq!(
                host.unknown_host_call_count(),
                before + 1,
                "{name} on an identity-backed set must be counted"
            );
        }
        assert!(host.mutable_collections.get(&map_key).unwrap().is_empty());
        // The map's own calls stay answered, with nothing counted.
        let before = host.unknown_host_call_count();
        assert_eq!(
            host.invoke_instance(&call("size", "()I"), &set, &[])
                .expect("size"),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&call("isEmpty", "()Z"), &set, &[])
                .expect("isEmpty"),
            Value::Int(1)
        );
        host.invoke_instance(&call("clear", "()V"), &set, &[])
            .expect("clear");
        assert_eq!(host.unknown_host_call_count(), before);
    }

    #[test]
    fn a_string_spelling_the_exact_set_marker_cannot_mutate_the_backing_map() {
        let mut host = StdHost::new();
        let map_key =
            jar_object::collection_key_for("java/util/HashMap", CollectionFamily::Neutral, 9001);
        host.mutable_collections.insert(map_key.clone(), Vec::new());
        let map = jar_object::collection(map_key.clone());
        let set = host
            .new_set_from_map(&factory(), std::slice::from_ref(&map))
            .expect("HashMap is supported")
            .expect("empty backing map succeeds");
        let (marker, handle_kind) = match &set {
            Value::Host(handle) => (handle.key().to_owned(), handle.kind()),
            other => panic!("expected host set, got {other:?}"),
        };
        assert_eq!(handle_kind, HostKind::Collection);
        let forged = Value::Ref(Some(marker.clone()));
        let add = MethodRef {
            owner: "java/util/Set".into(),
            name: "add".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };
        let _ = host
            .invoke_instance(&add, &forged, &[Value::Ref(Some("forged".into()))])
            .expect("the forged String remains an ordinary counted receiver");
        assert!(host.mutable_collections.get(&map_key).unwrap().is_empty());
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(call, _)| call == "java/util/Set#add(Ljava/lang/Object;)Z")
        );
    }
}

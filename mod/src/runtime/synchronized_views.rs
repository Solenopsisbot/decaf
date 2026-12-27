//! `Collections.synchronizedMap`, `synchronizedList` and `synchronizedSet`, as
//! JDK 25 builds them: a view that runs every call on the collection it wraps.
//!
//! JDK 25's `SynchronizedMap`/`SynchronizedList`/`SynchronizedSet` keep the
//! wrapped collection (`Objects.requireNonNull(m)`, so a null throws an NPE with
//! no message) and forward each member to it inside `synchronized (mutex)`.
//! The runtime runs one thread, so the lock changes nothing observable: a
//! write through the view is a write to the wrapped collection and the other
//! way round, and `equals`/`hashCode`/`toString` are the wrapped collection's.
//! Forge Config API Port and night-config keep their registries in such views;
//! unanswered, the view was an empty stand-in and every write through it was
//! lost.
//!
//! A view is a collection marker of the wrapped kind (so `instanceof Map`
//! holds) recorded in `StdHost::synchronized_views` against the collection it
//! wraps. `StdHost::invoke_instance` forwards every call on it, and the
//! value readers (`mutable_values`) and writers (`replace_mutable_collection`)
//! the interpreter's own collection code uses resolve it the same way.
//!
//! Named departures: the view is a different object from the wrapped
//! collection (`==` is false, as in the JDK), but its class is the wrapped
//! kind's rather than `Collections$SynchronizedMap`, and `keySet()`,
//! `values()`, `entrySet()` and `iterator()` answer the wrapped collection's
//! own views rather than synchronized wrappers of them (the same elements and
//! writes; only their identity and class differ). `subList` delegates to the
//! wrapped list and records `Collections$SynchronizedRandomAccessList` /
//! `Collections$SynchronizedList` in `sub_list_class_names` so `getClass()`
//! and `instanceof` keep the JDK 25 wrapper class while writes and `modCount`
//! checks reach the wrapped list. Guava may return an existing list, so its
//! ranges instead receive a distinct synchronized view. `synchronizedCollection` and the
//! sorted/navigable overloads stay counted.

use super::*;

impl StdHost {
    /// `Collections.synchronized{Map,List,Set}`; `None` for any other call.
    pub(crate) fn synchronized_view(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let kind = match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            ("java/util/Collections", "synchronizedMap", "(Ljava/util/Map;)Ljava/util/Map;") => {
                "map"
            }
            ("java/util/Collections", "synchronizedList", "(Ljava/util/List;)Ljava/util/List;") => {
                "list"
            }
            ("java/util/Collections", "synchronizedSet", "(Ljava/util/Set;)Ljava/util/Set;") => {
                "set"
            }
            _ => return None,
        };
        // The wrapped collection: a host marker, or a collection a jar
        // `new`ed (an object, `jar_object.rs`).
        let Some(wrapped) = args.first().filter(|value| expect_ref(value).is_some()) else {
            return Some(Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            }));
        };
        // A view of a view wraps the innermost collection.
        let wrapped = self
            .synchronized_receiver(wrapped)
            .unwrap_or_else(|| wrapped.clone());
        if kind == "list" {
            let source_class = expect_ref(&wrapped)
                .and_then(|key| self.sub_list_class_names.get(key).map(String::as_str))
                .or_else(|| crate::runtime::jar_object::object_class(&wrapped));
            let random_access = source_class.is_some_and(|class| {
                crate::runtime::jdk_model::class_instance_of(class, "java/util/RandomAccess")
                    || crate::runtime::java_immutable::cast_supertypes(class)
                        .contains(&"java/util/RandomAccess")
            });
            let class = if random_access {
                "java/util/Collections$SynchronizedRandomAccessList"
            } else {
                "java/util/Collections$SynchronizedList"
            };
            return Some(Ok(self.synchronized_list_as(class, wrapped)));
        }
        let view = self.empty_collection(kind);
        if let Some(marker) = expect_ref(&view) {
            self.synchronized_views.insert(marker.to_owned(), wrapped);
        }
        Some(Ok(view))
    }

    pub(crate) fn synchronized_list_as(&mut self, class: &str, wrapped: Value) -> Value {
        let values = self.mutable_values(&wrapped).unwrap_or_default();
        let view = self.new_collection(class, values);
        if let Some(marker) = expect_ref(&view) {
            self.synchronized_views.insert(marker.to_owned(), wrapped);
        }
        view
    }

    /// The collection a synchronized view wraps, or `marker` itself.
    pub(crate) fn synchronized_target<'a>(&'a self, marker: &'a str) -> &'a str {
        self.synchronized_views
            .get(marker)
            .and_then(expect_ref)
            .map_or(marker, String::as_str)
    }

    /// The wrapped collection when `receiver` is a synchronized view.
    pub(crate) fn synchronized_receiver(&self, receiver: &Value) -> Option<Value> {
        // List, set and map wrappers are typed collection objects. The
        // same text in a Java String must retain String dispatch.
        let marker = crate::runtime::jar_object::object_key(receiver)?;
        self.synchronized_views.get(marker).cloned()
    }
}

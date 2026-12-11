//! Fail-fast iteration: `ConcurrentModificationException` where JDK 25's
//! `modCount` checks throw it.
//!
//! The host hands out iterators over a snapshot of a collection, so a loop
//! that changed the collection kept going over the old contents: an
//! `ArrayList` for-each that added inside the loop printed every element
//! instead of throwing, a `HashMap` key loop that removed a later key still
//! visited it. Java's fail-fast iterators (`ArrayList`, `LinkedList`,
//! `Vector`, `HashMap`/`HashSet`/`LinkedHash*`, `TreeMap`/`TreeSet`,
//! `PriorityQueue`, `IdentityHashMap`) throw on the next `next()` after any
//! structural change they did not make themselves.
//!
//! This module remembers, for each iterator a host collection hands out, the
//! `modCount` (`mod_count.rs`) it started from, of the collection it
//! checks: the collection itself, or the root of a view (a `keySet()` copy's
//! map, a `subList`'s list, an unmodifiable view's list). Then:
//!
//! - **`next()`** throws `ConcurrentModificationException` when that
//!   `modCount` moved, even if the contents came back the same. A member
//!   that may or may not have moved it (`ensureCapacity`) makes the step
//!   counted. As a backstop, a size or key-set change no tracked member
//!   made also throws.
//! - **`hasNext()`** of a cursor iterator reads the live size, as
//!   `ArrayList.Itr` (`cursor != size`), `LinkedList.ListItr` and
//!   `PriorityQueue.Itr` (`cursor < size`) do: removing the second-to-last
//!   element ends an `ArrayList` for-each without an exception, on a JVM too.
//!   A node iterator (hash, tree) keeps the `next` node it found, which the
//!   host's snapshot already answers.
//! - **`ArrayDeque`** has no `modCount`: its iterator reads the live array
//!   and throws only when it meets a slot a removal emptied, which depends
//!   on the array's layout. A step after a change is counted.
//! - **`ArrayList`/`Vector.forEach`** stops after the call that changed the
//!   list and throws; `LinkedList.forEach` (`Iterable.forEach`) stops at the
//!   next `next()`.
//! - **`ArrayList`/`Vector.removeIf`** is JDK 25's: it tests every element
//!   first (survivors up to the first match, then the rest into a bit set),
//!   throws if `modCount` moved, and only then removes.
//!   **`LinkedList.removeIf`** is `Collection.removeIf`: it removes through
//!   the iterator as it goes, so a predicate that throws leaves the earlier
//!   removals done.
//!
//! An `ArrayDeque` iterator's own `remove()` is JDK 25's `delete(lastRet)`
//! (`array_deque.rs`); `descendingIterator()` is `DescendingIterator`, which
//! walks the same live array backwards. Any other iterator's own `remove()`
//! is not modelled by the host (counted).

use super::*;
use mod_count::{ModStamp, ModVerdict};
use std::sync::Arc;

/// A guarded iterator: what it walks, whose `modCount` it checks, and that
/// count when the iterator was made.
#[derive(Clone, Debug, PartialEq)]
pub struct IteratorGuard {
    source: String,
    /// The collection whose `modCount` the iterator checks.
    root: String,
    /// `ArrayList.Itr`'s `cursor != size` (`Some(true)`), the other cursor
    /// iterators' `cursor < size` (`Some(false)`), or a node iterator.
    cursor: Option<bool>,
    expected: ModStamp,
    /// The host collection generation observed alongside `expected`. A
    /// generation lets a tracked host skip the O(n) structure backstop on
    /// every `next()`. The backstop still runs after a generation change so
    /// non-structural writes (`Map.Entry.setValue`) keep their JDK semantics.
    collection_generation: Option<u64>,
    /// The key snapshot, shared by every step of the iterator (and traced by
    /// the collector through `root_texts`). `Arc`, not `Rc`: the guard lives
    /// in `StdHost`, which the mod crate needs to be `Send`.
    structure: Arc<[String]>,
    /// `ArrayDeque`: no `modCount`.
    deque: bool,
    /// An `ArrayDeque` iterator whose layout is known: its `cursor` slot,
    /// `remaining` count and `lastRet` slot (`array_deque.rs`).
    deque_cursor: Option<DequeCursor>,
    /// An iterator over a fastutil map, which reads the map live and never
    /// fails fast: `structure` is the map's key sequence it last saw, and a
    /// step after the map changed is counted (`guard_fastutil_iterator`).
    pub(crate) fastutil: bool,
}

impl IteratorGuard {
    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        out.push(self.source.as_str());
        out.push(self.root.as_str());
        for entry in self.structure.iter() {
            out.push(entry.as_str());
        }
    }
}

/// `ArrayDeque.DeqIterator`'s fields: `cursor`, `remaining` and `lastRet`
/// (`None` for `-1`), and whether it is the `DescendingIterator`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DequeCursor {
    cursor: usize,
    remaining: usize,
    last_ret: Option<usize>,
    descending: bool,
}

/// How a fail-fast collection iterates.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FailFast {
    /// `ArrayList`/`Vector`/`Stack`: `cursor != size`, element sequence.
    ArrayList,
    /// `LinkedList`/`PriorityQueue`: `cursor < size`, element sequence.
    Cursor,
    /// A map: its keys.
    MapKeys,
    /// A hash or tree set: its elements, as a set.
    SetElements,
    /// `ArrayDeque`: no `modCount`.
    Deque,
}

fn fail_fast(class: &str) -> Option<FailFast> {
    Some(match class {
        "java/util/ArrayList" | "java/util/Vector" | "java/util/Stack" => FailFast::ArrayList,
        "java/util/LinkedList" | "java/util/PriorityQueue" | "java/util/Collections$CopiesList" => {
            FailFast::Cursor
        }
        "java/util/HashMap"
        | "java/util/LinkedHashMap"
        | "java/util/TreeMap"
        | "java/util/IdentityHashMap"
        | "java/util/WeakHashMap" => FailFast::MapKeys,
        "java/util/HashSet"
        | "java/util/LinkedHashSet"
        | "java/util/TreeSet"
        | "java/util/Collections$SetFromMap" => FailFast::SetElements,
        "java/util/ArrayDeque" => FailFast::Deque,
        _ => return None,
    })
}

fn concurrent_modification() -> NativeError {
    NativeError::UncaughtException {
        class: "java/util/ConcurrentModificationException".into(),
        message: None,
        frame: None,
    }
}

impl<H: Host> Runtime<'_, H> {
    /// The fail-fast collection `value` iterates (a view copy's map, an
    /// unmodifiable view's collection), and how.
    fn fail_fast_source(&self, value: &Value) -> Option<(Value, FailFast)> {
        let marker = expect_ref(value)?;
        let source = self
            .host
            .set_from_map_source(value)
            .or_else(|| {
                self.host
                    .view_copy_source(marker)
                    .or_else(|| self.host.unmodifiable_view_source(marker))
                    .map(|source| crate::runtime::jar_object::stored_value(&source))
            })
            .unwrap_or_else(|| value.clone());
        // `CopyOnWriteArrayList` and `COWSubList` iterate snapshots rather than
        // failing fast during iteration (`host_list_iterator.rs` handles their
        // `iterator()`/`listIterator()`, and `removeIf` is handled explicitly
        // below so its post-predicate `es != getArray()` check still throws CME).
        if self.is_copy_on_write_list(&source) {
            return None;
        }
        let class = self.host_collection_class(&source)?;
        Some((source, fail_fast(&class)?))
    }

    /// A collection's structure: its elements in order, or a map's keys.
    fn structure_of(&self, source: &Value, how: FailFast) -> Result<Vec<String>, NativeError> {
        // Compared as their encoded items (#156 P14b keeps `Value`s here).
        let items: Vec<String> = runtime_collection_values(self.host, source)?
            .iter()
            .map(collection_item_marker)
            .collect();
        Ok(match how {
            FailFast::MapKeys => items.into_iter().step_by(2).collect(),
            FailFast::SetElements => {
                let mut items = items;
                items.sort();
                items
            }
            FailFast::ArrayList | FailFast::Cursor | FailFast::Deque => items,
        })
    }

    /// Read a cursor's live list in place when it has a direct row. Host-made
    /// views and compressed lists keep their ordinary materialisation rules.
    fn cursor_elements(&self, source: &Value) -> Result<Cow<'_, [Value]>, NativeError> {
        if let Value::Host(handle) = source
            && handle.kind() == HostKind::JarObject
            && let Some(values) = self.host.collection_slice(handle.key())
        {
            return Ok(Cow::Borrowed(values));
        }
        runtime_collection_values(self.host, source).map(Cow::Owned)
    }

    /// Whether the size or the key set moved since `before`: a change
    /// only a structural modification makes.
    fn resized(
        &self,
        source: &Value,
        how: FailFast,
        before: &[String],
    ) -> Result<bool, NativeError> {
        Ok(match how {
            FailFast::MapKeys => {
                let mut now = self.structure_of(source, how)?;
                let mut before = before.to_vec();
                now.sort();
                before.sort();
                now != before
            }
            FailFast::SetElements => self.structure_of(source, how)? != before,
            _ => self.cursor_elements(source)?.len() != before.len(),
        })
    }

    /// `modCount != expectedModCount` for a guarded loop over `source`.
    fn mod_verdict(
        &self,
        root: &str,
        expected: ModStamp,
        source: &Value,
        how: FailFast,
        structure: &[String],
    ) -> Result<ModVerdict, NativeError> {
        let verdict = self.mod_stamp(root).verdict(expected);
        if verdict == ModVerdict::Same && self.resized(source, how, structure)? {
            return Ok(ModVerdict::Changed);
        }
        Ok(verdict)
    }

    /// `iterator()`, `hasNext()`/`next()` of a guarded iterator, and the
    /// fail-fast `forEach`/`removeIf` of the lists. `Ok(None)` leaves the
    /// call to the rest of the dispatch.
    pub(crate) fn invoke_iteration_guard(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(receiver) = receiver.filter(|_| matches!(opcode, 0xb6 | 0xb9)) else {
            return Ok(None);
        };
        // A collection by its key, or an iterator handle by its table key (`host_iterator.rs`).
        let Some(marker) = expect_ref(receiver)
            .or_else(|| crate::runtime::host_iterator::marker(receiver))
            .cloned()
        else {
            return Ok(None);
        };
        if matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            ("hasNext", "()Z") | ("next", "()Ljava/lang/Object;") | ("remove", "()V")
        ) && let Some(guard) = self.host.iterator_guard(&marker)
            && guard.fastutil
        {
            return self.fastutil_iterator_step(r, receiver, &marker, guard, args);
        }
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("iterator", "()Ljava/util/Iterator;") => {
                // The entry set of the linked fastutil map the model answers, typed as a
                // `Set`: the entries of every iterator over one host copy are the same objects
                // (`invoke_fastutil_entry_iterator`), so a second iterator counts, whichever
                // type either was made through.
                if self.is_linked_object2boolean_entry_view(receiver)
                    && self.host.note_fastutil_entry_set_iterated(receiver, true)
                {
                    return self.host.unknown_operand_call(r).map(|_| None);
                }
                let Some((source, how)) = self.fail_fast_source(receiver) else {
                    return Ok(None);
                };
                let source_marker = expect_ref(&source).cloned().unwrap_or_default();
                let root = self.mod_count_root(&source_marker);
                let structure = self.structure_of(&source, how)?;
                let expected = self.capture_mod_count(&source);
                let collection_generation = self.host.collection_generation(&source_marker);
                let deque = !self.has_mod_count(&source);
                // `DeqIterator`: `cursor = head`, `remaining = size()`.
                let deque_cursor = (how == FailFast::Deque)
                    .then(|| self.host.deque_layout(&source_marker))
                    .flatten()
                    .map(|layout| DequeCursor {
                        cursor: layout.head(),
                        remaining: structure.len(),
                        last_ret: None,
                        descending: false,
                    });
                let iterator = self.host.invoke_instance(r, receiver, args)?;
                if let Some(iterator) = crate::runtime::host_iterator::marker(&iterator) {
                    self.host.store_iterator_guard(
                        iterator,
                        IteratorGuard {
                            source: source_marker,
                            root,
                            cursor: match how {
                                FailFast::ArrayList => Some(true),
                                FailFast::Cursor => Some(false),
                                _ => None,
                            },
                            expected,
                            collection_generation,
                            structure: structure.into(),
                            deque,
                            deque_cursor,
                            fastutil: false,
                        },
                    );
                }
                Ok(Some(iterator))
            }
            ("hasNext", "()Z") => {
                let Some(guard) = self.host.iterator_guard(&marker) else {
                    return Ok(None);
                };
                if let Some(deque) = guard.deque_cursor {
                    return Ok(Some(Value::Int(i32::from(deque.remaining > 0))));
                }
                let Some(not_equal) = guard.cursor else {
                    return Ok(None);
                };
                let Some(cursor) = self.host.iterator_cursor(&marker) else {
                    return Ok(None);
                };
                let source = crate::runtime::jar_object::stored_value(&guard.source);
                let size = self.cursor_elements(&source)?.len();
                let more = if not_equal {
                    cursor != size
                } else {
                    cursor < size
                };
                Ok(Some(Value::Int(i32::from(more))))
            }
            ("descendingIterator", "()Ljava/util/Iterator;") => {
                self.deque_descending_iterator(receiver)
            }
            ("remove", "()V") => {
                let Some(mut guard) = self.host.iterator_guard(&marker) else {
                    return Ok(None);
                };
                if guard.deque_cursor.is_some() {
                    return self.deque_remove(r, &marker, guard).map(Some);
                }
                let Some(can_remove) = self.host.host_iterator_can_remove(&marker) else {
                    return Ok(None);
                };
                if !can_remove {
                    return Ok(None);
                }
                match self.mod_stamp(&guard.root).verdict(guard.expected) {
                    ModVerdict::Same => {}
                    ModVerdict::Changed => return Err(concurrent_modification()),
                    ModVerdict::Unknown => return self.host.unknown_operand_call(r).map(Some),
                }
                let answer = self.host.invoke_instance(r, receiver, args)?;
                let source = crate::runtime::jar_object::stored_value(&guard.source);
                let how = self
                    .fail_fast_source(&source)
                    .map_or(FailFast::MapKeys, |(_, how)| how);
                guard.expected = self.capture_mod_count(&source);
                guard.collection_generation = self.host.collection_generation(&guard.source);
                guard.structure = self.structure_of(&source, how)?.into();
                self.host.store_iterator_guard(&marker, guard);
                Ok(Some(answer))
            }
            ("next", "()Ljava/lang/Object;") => {
                let Some(mut guard) = self.host.iterator_guard(&marker) else {
                    return Ok(None);
                };
                if guard.deque_cursor.is_some() {
                    return self.deque_next(r, &marker, guard).map(Some);
                }
                let source = crate::runtime::jar_object::stored_value(&guard.source);
                let how = match guard.cursor {
                    Some(true) => FailFast::ArrayList,
                    Some(false) => FailFast::Cursor,
                    None => self
                        .fail_fast_source(&source)
                        .map_or(FailFast::MapKeys, |(_, how)| how),
                };
                let mod_verdict = self.mod_stamp(&guard.root).verdict(guard.expected);
                let generation = self.host.collection_generation(&guard.source);
                let generation_unchanged =
                    generation.is_some() && generation == guard.collection_generation;
                let verdict = if mod_verdict == ModVerdict::Same && !generation_unchanged {
                    let resized = self.resized(&source, how, &guard.structure)?;
                    guard.collection_generation = generation;
                    self.host.store_iterator_guard(&marker, guard.clone());
                    if resized {
                        ModVerdict::Changed
                    } else {
                        ModVerdict::Same
                    }
                } else {
                    mod_verdict
                };
                match verdict {
                    // A cursor iterator reads the live array (`elementData[
                    // cursor]`): a `set` since the snapshot shows.
                    ModVerdict::Same if guard.cursor.is_some() => {
                        let cursor = self.host.iterator_cursor(&marker);
                        let live = self.cursor_elements(&source)?;
                        // `Collections.CopiesList` inherits `AbstractList.Itr.next`.
                        // Its `get` uses `Objects.checkIndex`, so an empty list's
                        // exhausted iterator wraps that IOOBE as the cause of its
                        // NoSuchElementException (rather than the host iterator's
                        // message-less neutral exception).
                        if self.host_collection_class(&source).as_deref()
                            == Some("java/util/Collections$CopiesList")
                            && cursor.is_some_and(|cursor| cursor >= live.len())
                        {
                            let index = cursor.unwrap_or(live.len());
                            return Err(NativeError::UncaughtException {
                                class: "java/util/NoSuchElementException".into(),
                                message: Some(format!(
                                    "java.lang.IndexOutOfBoundsException: Index {index} out of bounds for length {}",
                                    live.len()
                                )),
                                frame: None,
                            });
                        }
                        let element = cursor.and_then(|cursor| live.get(cursor).cloned());
                        let stepped = self.host.invoke_instance(r, receiver, args)?;
                        Ok(Some(element.unwrap_or(stepped)))
                    }
                    ModVerdict::Same => Ok(None),
                    ModVerdict::Changed if !guard.deque => Err(concurrent_modification()),
                    _ => self.host.unknown_operand_call(r).map(|_| None),
                }
            }
            ("forEach", "(Ljava/util/function/Consumer;)V") if self.is_array_deque(receiver) => {
                let action = args.first().cloned().unwrap_or(Value::Ref(None));
                self.deque_for_each(r, receiver, &action)
            }
            ("forEach", "(Ljava/util/function/Consumer;)V") => {
                if self.is_copy_on_write_list(receiver) {
                    let callback = args.first().cloned().unwrap_or(Value::Ref(None));
                    if callback == Value::Ref(None) {
                        return Err(NativeError::UncaughtException {
                            class: "java/lang/NullPointerException".into(),
                            message: None,
                            frame: None,
                        });
                    }
                    // Snapshot traversal is handled by `collection_callback.rs`.
                    return Ok(None);
                }
                let Some((source, how)) = self.fail_fast_source(receiver) else {
                    return Ok(None);
                };
                if !matches!(how, FailFast::ArrayList | FailFast::Cursor)
                    || self.host_collection_class(&source).as_deref()
                        == Some("java/util/PriorityQueue")
                {
                    return Ok(None);
                }
                let callback = args.first().cloned().unwrap_or(Value::Ref(None));
                self.list_for_each(&source, how, &callback).map(Some)
            }
            ("removeIf", "(Ljava/util/function/Predicate;)Z") => {
                if self.is_copy_on_write_list(receiver) {
                    let callback = args.first().cloned().unwrap_or(Value::Ref(None));
                    return self
                        .array_list_remove_if(receiver, &callback, true)
                        .map(Some);
                }
                let Some((source, how)) = self.fail_fast_source(receiver) else {
                    return Ok(None);
                };
                let callback = args.first().cloned().unwrap_or(Value::Ref(None));
                // `LinkedList`, `Vector`, and `Stack` sub-lists use
                // `AbstractList$SubList` / `RandomAccessSubList`, which inherit
                // `Collection.removeIf` (one-pass iterator removal) rather than
                // `ArrayList$SubList.removeIf` (two-pass live `elementData`
                // compaction).
                let abstract_sub_list = expect_ref(&source).is_some_and(|marker| {
                    self.host.sub_list_link(marker).is_some()
                        && matches!(
                            self.host_collection_class(&crate::runtime::jar_object::stored_value(
                                &self.mod_count_root(marker),
                            ))
                            .as_deref(),
                            Some("java/util/LinkedList" | "java/util/Vector" | "java/util/Stack")
                        )
                });
                if abstract_sub_list {
                    return self.iterator_remove_if(&source, &callback).map(Some);
                }
                match how {
                    FailFast::ArrayList => self
                        .array_list_remove_if(&source, &callback, false)
                        .map(Some),
                    FailFast::Cursor
                        if self.host_collection_class(&source).as_deref()
                            == Some("java/util/LinkedList") =>
                    {
                        self.iterator_remove_if(&source, &callback).map(Some)
                    }
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }

    /// Whether `entry_set` is the host's entry-set view of an
    /// `Object2BooleanLinkedOpenHashMap` (the class `is_linked_fastutil_entry_set` answers).
    fn is_linked_object2boolean_entry_view(&self, entry_set: &Value) -> bool {
        let Some(marker) = expect_ref(entry_set) else {
            return false;
        };
        self.host.view_copy_kind(marker).as_deref() == Some("entrySet")
            && self.host.view_copy_source(marker).is_some_and(|map| {
                crate::runtime::jar_object::marker_class(&map)
                    == Some(crate::runtime::library_dispatch::LINKED_OBJECT2BOOLEAN_MAP)
            })
    }

    /// Whether `entry_set` is the entry set of a linked fastutil hash map
    /// (`FastSortedEntrySet`) whose host table is exactly the Java map: the
    /// host's `entrySet()` view of an `Object2BooleanLinkedOpenHashMap` (its
    /// own class, not a subclass and not the custom-strategy map, whose
    /// `Hash.Strategy` the host ignores) made by its no-arg constructor
    /// (a copy constructor leaves the host table empty), holding only `String`
    /// keys (the host compares any other object's keys by identity, where
    /// fastutil runs the key's `equals`).
    pub(crate) fn is_linked_fastutil_entry_set(&self, entry_set: &Value) -> bool {
        let Some(marker) = expect_ref(entry_set) else {
            return false;
        };
        if self.host.view_copy_kind(marker).as_deref() != Some("entrySet") {
            return false;
        }
        let Some(map) = self.host.view_copy_source(marker) else {
            return false;
        };
        if crate::runtime::jar_object::marker_class(&map)
            != Some(crate::runtime::library_dispatch::LINKED_OBJECT2BOOLEAN_MAP)
        {
            return false;
        }
        let map = crate::runtime::jar_object::stored_value(&map);
        if !self.host.is_exact_fastutil_map(&map) {
            return false;
        }
        let Some(live) = self.host.mutable_collection_entries(&map) else {
            return false;
        };
        if !live.chunks(2).all(|pair| {
            matches!(pair.first(), Some(Value::Ref(Some(text)))
                if crate::runtime::value_class::is_plain_string(text))
        }) {
            return false;
        }
        // The Java entry set is a live view of the map; the host's is a copy made when the
        // program asked for it, which the fastutil put/remove/clear do not refresh. It is the
        // map's view now only if it holds the map's keys in the map's order and every entry
        // still reads (an entry reads only while the map is unchanged since it was made): a
        // copy kept across a change of the map is counted.
        let Ok(copy) = self.collection_elements(entry_set) else {
            return false;
        };
        copy.len() * 2 == live.len()
            && copy.iter().zip(live.chunks(2)).all(|(entry, pair)| {
                self.host
                    .map_entry_parts(entry)
                    .is_some_and(|(key, _)| Some(&key) == pair.first())
            })
    }

    /// Where a call may change what the host's table of an exact fastutil map
    /// ([`Self::is_linked_fastutil_entry_set`]) holds from what the Java map holds: the map
    /// stops being exact, for good, and its entry set's iterator is counted from then on.
    ///
    /// The host's table keeps a key that is a lone surrogate as U+FFFD, so two Java keys can be
    /// one host key, and a key removed again leaves no trace: a call with a U+FFFD in its text
    /// arguments ends exactness (a genuine U+FFFD too: conservative). A `put` of a null value
    /// is a `NullPointerException` in Java (the unboxing) which the host stores as `false`.
    /// Only the calls the oracle rows use (`put`/`remove`/`get`/`clear`/`size`/... and their
    /// primitive forms) keep a map exact; any other call on it (a bulk write, `compute`,
    /// `merge`) and a wrapper made around it (`Collections.synchronizedMap`, `Object2BooleanMaps`)
    /// ends it, as their writes are not followed here.
    pub(crate) fn note_fastutil_map_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) {
        let ends = match receiver {
            None => {
                let wrapper = r.owner == "java/util/Collections"
                    || r.owner.starts_with("it/unimi/dsi/fastutil/");
                if wrapper {
                    for argument in args {
                        if self.host.is_exact_fastutil_map(argument) {
                            self.host.mark_exact_fastutil_map(argument, false);
                        }
                    }
                }
                return;
            }
            Some(receiver) if self.host.is_exact_fastutil_map(receiver) => {
                let name = r.name.as_str();
                let written = matches!(
                    name,
                    "put" | "putBoolean" | "remove" | "removeBoolean" | "clear"
                );
                let read = matches!(
                    name,
                    "get"
                        | "getBoolean"
                        | "getOrDefault"
                        | "containsKey"
                        | "containsValue"
                        | "size"
                        | "isEmpty"
                        | "object2BooleanEntrySet"
                        | "defaultReturnValue"
                        | "hashCode"
                        | "toString"
                        | "getClass"
                );
                // The host's table compares keys as text. A jar object or host handle argument
                // (`new String("x")`, a record, a boxed value made by the jar) may be Java-equal
                // to a key the table holds as other text, so `remove(Object)` would leave the key
                // in the table where Java removes it: the map stops being exact.
                let incomparable = |value: &Value| match value {
                    Value::Ref(Some(text)) => {
                        text.contains('\u{FFFD}') || crate::runtime::jar_object::spells_key(value)
                    }
                    Value::Host(_) => true,
                    _ => false,
                };
                (!written && !read)
                    || args.iter().any(incomparable)
                    || (name == "put" && matches!(args.get(1), Some(Value::Ref(None))))
            }
            Some(_) => false,
        };
        if ends && let Some(receiver) = receiver {
            self.host.mark_exact_fastutil_map(receiver, false);
        }
    }

    /// Guard the iterator over the entry set `entry_set` of a fastutil map
    /// (`iterator`, a host iterator over its snapshot) with the map's key
    /// sequence now. fastutil's iterators read their map live and never throw
    /// `ConcurrentModificationException`, so a step after the map changed
    /// (other than through this iterator's own `remove`) is counted, not
    /// answered from the snapshot.
    pub(crate) fn guard_fastutil_iterator(
        &mut self,
        iterator: &Value,
        entry_set: &Value,
    ) -> Result<(), NativeError> {
        let (Some(iterator), Some(marker)) = (
            crate::runtime::host_iterator::marker(iterator),
            expect_ref(entry_set),
        ) else {
            return Ok(());
        };
        let Some(source) = self.host.view_copy_source(marker) else {
            return Ok(());
        };
        let structure =
            self.structure_of(&crate::runtime::jar_object::stored_value(&source), FailFast::MapKeys)?;
        self.host.store_iterator_guard(
            iterator,
            IteratorGuard {
                root: source.clone(),
                source,
                cursor: None,
                expected: ModStamp::default(),
                collection_generation: None,
                structure: structure.into(),
                deque: false,
                deque_cursor: None,
                fastutil: true,
            },
        );
        Ok(())
    }

    /// `hasNext`, `next` and `remove` of an iterator guarded by
    /// [`Self::guard_fastutil_iterator`]: the host's answer while the map's
    /// key sequence is the one the iterator last saw, counted after any other
    /// change. `remove` is the iterator's own change, so the sequence it
    /// leaves becomes the one the iterator expects.
    fn fastutil_iterator_step(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        marker: &str,
        guard: IteratorGuard,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let source = crate::runtime::jar_object::stored_value(&guard.source);
        if self.structure_of(&source, FailFast::MapKeys)?.as_slice() != &*guard.structure {
            return self.host.unknown_operand_call(r).map(|_| None);
        }
        if r.name != "remove" {
            return Ok(None);
        }
        let step = MethodRef {
            owner: "java/util/Iterator".into(),
            name: r.name.clone(),
            descriptor: r.descriptor.clone(),
        };
        let answer = self.host.invoke_instance(&step, receiver, args)?;
        let structure = self.structure_of(&source, FailFast::MapKeys)?;
        self.host.store_iterator_guard(
            marker,
            IteratorGuard {
                structure: structure.into(),
                ..guard
            },
        );
        Ok(Some(answer))
    }

    /// `ArrayList.forEach`: `for (i = 0; modCount == expectedModCount && i
    /// < size; i++) accept(es[i])`, then the check; `LinkedList` through its
    /// iterator (`nextIndex < size`, then `next()`'s check).
    fn list_for_each(
        &mut self,
        source: &Value,
        how: FailFast,
        callback: &Value,
    ) -> Result<Value, NativeError> {
        let marker = expect_ref(source).cloned().unwrap_or_default();
        let root = self.mod_count_root(&marker);
        let expected = self.mod_stamp(&root);
        let structure = self.structure_of(source, how)?;
        // `ArrayList` reads its size once.
        let size = structure.len();
        let mut index = 0;
        loop {
            let verdict = self.mod_verdict(&root, expected, source, how, &structure)?;
            let live = self.collection_elements(source)?;
            let done = match how {
                FailFast::ArrayList => verdict != ModVerdict::Same || index >= size,
                _ => index >= live.len() || verdict != ModVerdict::Same,
            };
            if done {
                return match verdict {
                    ModVerdict::Same => Ok(Value::Void),
                    ModVerdict::Changed => Err(concurrent_modification()),
                    ModVerdict::Unknown => {
                        let counted = MethodRef {
                            owner: self.host_collection_class(source).unwrap_or_default(),
                            name: "forEach".into(),
                            descriptor: "(Ljava/util/function/Consumer;)V".into(),
                        };
                        self.host
                            .unknown_operand_call(&counted)
                            .map(|_| Value::Void)
                    }
                };
            }
            let Some(element) = live.get(index).cloned() else {
                return Ok(Value::Void);
            };
            self.run_functional(
                (
                    "java/util/function/Consumer",
                    "accept",
                    "(Ljava/lang/Object;)V",
                ),
                callback,
                &[element],
            )?;
            index += 1;
        }
    }

    /// Count a list member whose `modCount` check could not be answered.
    fn count_list_member(
        &mut self,
        source: &Value,
        name: &str,
        descriptor: &str,
    ) -> Result<(), NativeError> {
        let counted = MethodRef {
            owner: self.host_collection_class(source).unwrap_or_default(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        self.host.unknown_operand_call(&counted).map(|_| ())
    }

    /// `ArrayList.removeIf` / `ArrayList$SubList.removeIf` / `Vector.bulkRemove`
    /// (`snapshot = false`: reads and compacts live `elementData`, so a
    /// non-structural `set` made inside the predicate is seen by later steps
    /// and survives compaction), and `CopyOnWriteArrayList.bulkRemove` /
    /// `COWSubList.removeIf` (`snapshot = true`: tests against the initial
    /// array snapshot and throws CME if `getArray()` moved).
    fn array_list_remove_if(
        &mut self,
        source: &Value,
        predicate: &Value,
        snapshot: bool,
    ) -> Result<Value, NativeError> {
        if *predicate == Value::Ref(None) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        let marker = expect_ref(source).cloned().unwrap_or_default();
        let root = self.mod_count_root(&marker);
        let expected = self.mod_stamp(&root);
        let structure = self.structure_of(source, FailFast::ArrayList)?;
        // `end = size` is read once; for live array lists, `es[i]` reads the
        // live backing array so non-structural `set` writes during the
        // predicate are visible and preserved.
        let initial = self.collection_elements(source)?;
        let end = initial.len();
        let mut doomed = vec![false; end];
        let mut first = end;
        for index in 0..end {
            let element = if snapshot || self.mod_stamp(&root) != expected {
                initial[index].clone()
            } else {
                self.collection_elements(source)?
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| initial[index].clone())
            };
            if self.predicate_holds(predicate, &element)? {
                doomed[index] = true;
                first = index;
                break;
            }
        }
        for index in first.saturating_add(1)..end {
            let element = if snapshot || self.mod_stamp(&root) != expected {
                initial[index].clone()
            } else {
                self.collection_elements(source)?
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| initial[index].clone())
            };
            if self.predicate_holds(predicate, &element)? {
                doomed[index] = true;
            }
        }
        // A resize no tracked member made is a change too.
        if self.resized(source, FailFast::ArrayList, &structure)? {
            return Err(concurrent_modification());
        }
        let counted = MethodRef {
            owner: self.host_collection_class(source).unwrap_or_default(),
            name: "removeIf".into(),
            descriptor: "(Ljava/util/function/Predicate;)Z".into(),
        };
        if !self.check_mod_count(&counted, source, expected)? {
            return Ok(Value::Int(0));
        }
        if first >= end {
            return Ok(Value::Int(0));
        }
        // Re-read live elements for non-snapshot lists so any non-structural
        // `set` made by the predicate survives compaction.
        let final_elements = if snapshot {
            initial
        } else {
            self.collection_elements(source)?
        };
        let kept: Vec<Value> = final_elements
            .into_iter()
            .zip(doomed)
            .filter(|(_, doomed)| !doomed)
            .map(|(element, _)| element)
            .collect();
        self.host.replace_mutable_collection(source, kept);
        Ok(Value::Int(1))
    }

    /// `Collection.removeIf` on a `LinkedList`: `while (it.hasNext()) if
    /// (filter.test(it.next())) it.remove()`. Each removal happens (and
    /// bumps `modCount`) before the next test, so a predicate that throws
    /// leaves the earlier ones done; `next()` and `remove()` throw after a
    /// change the predicate made.
    fn iterator_remove_if(
        &mut self,
        source: &Value,
        predicate: &Value,
    ) -> Result<Value, NativeError> {
        if *predicate == Value::Ref(None) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        let marker = expect_ref(source).cloned().unwrap_or_default();
        let root = self.mod_count_root(&marker);
        let mut expected = self.mod_stamp(&root);
        let mut structure = self.structure_of(source, FailFast::Cursor)?;
        let mut next_index = 0;
        let mut removed = false;
        let check = |this: &mut Self, expected: ModStamp, structure: &[String]| match this
            .mod_verdict(&root, expected, source, FailFast::Cursor, structure)?
        {
            ModVerdict::Same => Ok(true),
            ModVerdict::Changed => Err(concurrent_modification()),
            ModVerdict::Unknown => this
                .count_list_member(source, "removeIf", "(Ljava/util/function/Predicate;)Z")
                .map(|()| false),
        };
        loop {
            let mut live = self.collection_elements(source)?;
            // `hasNext`: `nextIndex < size`.
            if next_index >= live.len() {
                return Ok(Value::Int(i32::from(removed)));
            }
            if !check(self, expected, &structure)? {
                return Ok(Value::Int(i32::from(removed)));
            }
            let element = live[next_index].clone();
            next_index += 1;
            if !self.predicate_holds(predicate, &element)? {
                continue;
            }
            // `it.remove()`: the check, `unlink`, `expectedModCount++`.
            if !check(self, expected, &structure)? {
                return Ok(Value::Int(i32::from(removed)));
            }
            live = self.collection_elements(source)?;
            next_index -= 1;
            live.remove(next_index);
            self.host.replace_mutable_collection(source, live);
            expected = self.own_structural_change(source);
            structure = self.structure_of(source, FailFast::Cursor)?;
            removed = true;
        }
    }

    /// `DeqIterator.next()`: the live array's slot at `cursor`, a
    /// `ConcurrentModificationException` if a removal emptied it, then the
    /// next slot (of the array as it is now); the `DescendingIterator`'s
    /// goes the other way. `lastRet` is the slot it read.
    fn deque_next(
        &mut self,
        r: &MethodRef,
        marker: &str,
        mut guard: IteratorGuard,
    ) -> Result<Value, NativeError> {
        let Some(mut deque) = guard.deque_cursor else {
            return Ok(Value::Ref(None));
        };
        if deque.remaining == 0 {
            return Err(NativeError::UncaughtException {
                class: "java/util/NoSuchElementException".into(),
                message: None,
                frame: None,
            });
        }
        let source = crate::runtime::jar_object::stored_value(&guard.source);
        let Some(layout) = self.host.deque_layout(&guard.source) else {
            // The layout is no longer known: the host's snapshot, counted.
            self.host.unknown_operand_call(r)?;
            return self
                .host
                .invoke_instance(r, &crate::runtime::jar_object::stored_value(marker), &[]);
        };
        let live = self.collection_elements(&source)?;
        let element = layout.slot(deque.cursor, &live);
        if element == Value::Ref(None) {
            return Err(concurrent_modification());
        }
        deque.last_ret = Some(deque.cursor);
        deque.cursor = if deque.descending {
            layout.prev_slot(deque.cursor)
        } else {
            layout.next_slot(deque.cursor)
        };
        deque.remaining -= 1;
        guard.deque_cursor = Some(deque);
        self.host.store_iterator_guard(marker, guard);
        Ok(element)
    }

    /// `DeqIterator.remove()`: `delete(lastRet)`, then `postDelete`. The
    /// element removed is the one in the slot `lastRet`, shifted as
    /// `array_deque.rs` follows; the cursor steps back over a shift of the
    /// elements after it (forward), or forward over one that did not shift
    /// them (descending), so it still names the next element to return. A
    /// slot outside the live range, or a deque whose layout is not known, is
    /// counted and the deque left as the host holds it.
    fn deque_remove(
        &mut self,
        r: &MethodRef,
        marker: &str,
        mut guard: IteratorGuard,
    ) -> Result<Value, NativeError> {
        let Some(mut deque) = guard.deque_cursor else {
            return Ok(Value::Void);
        };
        let Some(last) = deque.last_ret else {
            return Err(NativeError::UncaughtException {
                class: "java/lang/IllegalStateException".into(),
                message: None,
                frame: None,
            });
        };
        let source = crate::runtime::jar_object::stored_value(&guard.source);
        let live = self.collection_elements(&source)?;
        let deleted = self
            .host
            .deque_layout(&guard.source)
            .and_then(|layout| layout.delete(last, live.len()).map(|done| (layout, done)));
        let Some((layout, (index, after, left_shifted))) = deleted else {
            // `delete` outside the live range moves slots the model does
            // not hold: the layout is lost.
            self.host.store_deque_layout(&guard.source, None);
            return self.host.unknown_operand_call(r).map(|_| Value::Void);
        };
        let mut kept = live;
        kept.remove(index);
        self.host.replace_mutable_collection(&source, kept);
        self.host.store_deque_layout(&guard.source, Some(after));
        // `postDelete`.
        if deque.descending {
            if !left_shifted {
                deque.cursor = layout.next_slot(deque.cursor);
            }
        } else if left_shifted {
            deque.cursor = layout.prev_slot(deque.cursor);
        }
        deque.last_ret = None;
        guard.deque_cursor = Some(deque);
        self.host.store_iterator_guard(marker, guard);
        Ok(Value::Void)
    }

    /// `ArrayDeque.descendingIterator()`: `DescendingIterator`, whose
    /// `cursor` starts at the slot before `tail`. Counted when the layout is
    /// unknown.
    fn deque_descending_iterator(
        &mut self,
        receiver: &Value,
    ) -> Result<Option<Value>, NativeError> {
        let Some((source, FailFast::Deque)) = self.fail_fast_source(receiver) else {
            return Ok(None);
        };
        let source_marker = expect_ref(&source).cloned().unwrap_or_default();
        let Some(layout) = self.host.deque_layout(&source_marker) else {
            return Ok(None);
        };
        let root = self.mod_count_root(&source_marker);
        let structure = self.structure_of(&source, FailFast::Deque)?;
        let expected = self.capture_mod_count(&source);
        let collection_generation = self.host.collection_generation(&source_marker);
        let deque = !self.has_mod_count(&source);
        let mut values = runtime_collection_values(self.host, &source)?;
        let size = values.len();
        values.reverse();
        // The snapshot is only the host's fallback; the guard reads the array.
        let Some(iterator) = self.host.new_host_iterator(values, None) else {
            return Ok(None);
        };
        if let Some(marker) = crate::runtime::host_iterator::marker(&iterator).cloned() {
            self.host
                .set_host_iterator_origin(&marker, receiver.clone());
            self.host.store_iterator_guard(
                &marker,
                IteratorGuard {
                    source: source_marker,
                    root,
                    cursor: None,
                    expected,
                    collection_generation,
                    structure: structure.into(),
                    deque,
                    deque_cursor: Some(DequeCursor {
                        cursor: layout.prev_slot(layout.tail(size)),
                        remaining: size,
                        last_ret: None,
                        descending: true,
                    }),
                    fastutil: false,
                },
            );
        }
        Ok(Some(iterator))
    }

    /// `DeqIterator.forEachRemaining`: `remaining = 0` first, then the live
    /// array from `cursor` to the `tail` read at the start (a
    /// `ConcurrentModificationException` if that slot is empty or `tail`
    /// moved); `lastRet` is the last slot it handed over. The
    /// `DescendingIterator`'s walk is answered only while the action leaves
    /// the deque alone and the slots from `cursor` down to `head` are the
    /// ones remaining; any other case is counted.
    fn deque_for_each_remaining(
        &mut self,
        r: &MethodRef,
        marker: &str,
        mut guard: IteratorGuard,
        deque: DequeCursor,
        action: &Value,
    ) -> Result<Option<Value>, NativeError> {
        const ACCEPT: (&str, &str, &str) = (
            "java/util/function/Consumer",
            "accept",
            "(Ljava/lang/Object;)V",
        );
        let source = crate::runtime::jar_object::stored_value(&guard.source);
        if deque.remaining == 0 {
            return Ok(Some(Value::Void));
        }
        let remaining = deque.remaining;
        guard.deque_cursor = Some(DequeCursor {
            remaining: 0,
            ..deque
        });
        self.host.store_iterator_guard(marker, guard.clone());
        let Some(layout) = self.host.deque_layout(&guard.source) else {
            return self.host.unknown_operand_call(r).map(|_| None);
        };
        let live = self.collection_elements(&source)?;
        let end = layout.tail(live.len());
        let cursor = deque.cursor;
        if deque.descending {
            // The slots `cursor`, `cursor - 1`, ... down to `head`, all full.
            let from_head = layout.distance_from_head(cursor);
            if from_head >= live.len()
                || from_head + 1 != remaining
                || layout.slot(cursor, &live) == Value::Ref(None)
            {
                return self.host.unknown_operand_call(r).map(|_| None);
            }
        } else {
            let span = (end + layout.capacity_of() - cursor) % layout.capacity_of();
            if layout.slot(cursor, &live) == Value::Ref(None) || span != remaining {
                return Err(concurrent_modification());
            }
        }
        let mut slot = cursor;
        let mut last = cursor;
        for _ in 0..remaining {
            let live = self.collection_elements(&source)?;
            let Some(now) = self
                .host
                .deque_layout(&guard.source)
                .filter(|now| now.capacity_of() == layout.capacity_of())
            else {
                return self.host.unknown_operand_call(r).map(|_| None);
            };
            if deque.descending && (now != layout || live.len() != layout_size(layout, end)) {
                // The action changed the deque under a walk this model
                // only follows while it holds still.
                return self.host.unknown_operand_call(r).map(|_| None);
            }
            self.run_functional(ACCEPT, action, &[now.slot(slot, &live)])?;
            last = slot;
            slot = if deque.descending {
                layout.prev_slot(slot)
            } else {
                layout.next_slot(slot)
            };
        }
        let live = self.collection_elements(&source)?.len();
        let now = self.host.deque_layout(&guard.source);
        if deque.descending && (now != Some(layout) || live != layout_size(layout, end)) {
            return self.host.unknown_operand_call(r).map(|_| None);
        }
        if now.is_some_and(|now| now.tail(live) != end) {
            return Err(concurrent_modification());
        }
        // `lastRet` is set once the walk is over.
        guard.deque_cursor = Some(DequeCursor {
            remaining: 0,
            last_ret: Some(last),
            ..deque
        });
        self.host.store_iterator_guard(marker, guard);
        Ok(Some(Value::Void))
    }

    /// `forEachRemaining(action)` on a guarded iterator, with JDK 25's
    /// `modCount` checks: `ArrayList.Itr`/`Vector.Itr` and
    /// `LinkedList.ListItr` test it in the loop condition and once more
    /// after the loop (so a change made at the last element still throws);
    /// the `Iterator.forEachRemaining` default (hash, tree, `PriorityQueue`)
    /// is `while (hasNext()) action.accept(next())`; `ArrayDeque`'s checks
    /// the first slot and `tail`. `Ok(None)`: not a guarded iterator.
    pub(crate) fn guarded_for_each_remaining(
        &mut self,
        r: &MethodRef,
        iterator: &Value,
        action: &Value,
    ) -> Result<Option<Value>, NativeError> {
        let Some(marker) = crate::runtime::host_iterator::marker(iterator).cloned() else {
            return Ok(None);
        };
        let Some(guard) = self.host.iterator_guard(&marker) else {
            return Ok(None);
        };
        let source = crate::runtime::jar_object::stored_value(&guard.source);
        let class = self.host_collection_class(&source).unwrap_or_default();
        const ACCEPT: (&str, &str, &str) = (
            "java/util/function/Consumer",
            "accept",
            "(Ljava/lang/Object;)V",
        );
        let check = |this: &mut Self, guard: &IteratorGuard| -> Result<(), NativeError> {
            match this.mod_stamp(&guard.root).verdict(guard.expected) {
                ModVerdict::Same => Ok(()),
                ModVerdict::Changed => Err(concurrent_modification()),
                ModVerdict::Unknown => this.host.unknown_operand_call(r).map(|_| ()),
            }
        };
        if let Some(deque) = guard.deque_cursor {
            return self.deque_for_each_remaining(r, &marker, guard, deque, action);
        }
        let Some(start) = self.host.iterator_cursor(&marker) else {
            return Ok(None);
        };
        match class.as_str() {
            "java/util/ArrayList" | "java/util/Vector" | "java/util/Stack" => {
                // `size` read once; the cursor is written after the loop.
                let size = self.collection_elements(&source)?.len();
                let mut index = start;
                while index < size
                    && self.mod_stamp(&guard.root).verdict(guard.expected) == ModVerdict::Same
                {
                    let element = self
                        .collection_elements(&source)?
                        .get(index)
                        .cloned()
                        .unwrap_or(Value::Ref(None));
                    if let Err(error) = self.run_functional(ACCEPT, action, &[element]) {
                        self.host.set_host_iterator_cursor(&marker, start);
                        return Err(error);
                    }
                    index += 1;
                }
                self.host.set_host_iterator_cursor(&marker, index);
                check(self, &guard)?;
            }
            "java/util/LinkedList" => {
                // `nextIndex < size` reads the live size; it advances after
                // each `accept`.
                let mut index = start;
                while self.mod_stamp(&guard.root).verdict(guard.expected) == ModVerdict::Same {
                    let live = self.collection_elements(&source)?;
                    let Some(element) = live.get(index).cloned() else {
                        break;
                    };
                    self.run_functional(ACCEPT, action, &[element])?;
                    index += 1;
                    self.host.set_host_iterator_cursor(&marker, index);
                }
                check(self, &guard)?;
            }
            _ => {
                // `while (hasNext()) action.accept(next())`.
                let has_next = MethodRef {
                    owner: "java/util/Iterator".into(),
                    name: "hasNext".into(),
                    descriptor: "()Z".into(),
                };
                let next = MethodRef {
                    owner: "java/util/Iterator".into(),
                    name: "next".into(),
                    descriptor: "()Ljava/lang/Object;".into(),
                };
                loop {
                    let more =
                        match self.invoke_iteration_guard(&has_next, 0xb9, Some(iterator), &[])? {
                            Some(answer) => answer,
                            None => self.host.invoke_instance(&has_next, iterator, &[])?,
                        };
                    if more != Value::Int(1) {
                        break;
                    }
                    let element =
                        match self.invoke_iteration_guard(&next, 0xb9, Some(iterator), &[])? {
                            Some(element) => element,
                            None => self.host.host_iterator_next(&marker)?,
                        };
                    self.run_functional(ACCEPT, action, &[element])?;
                }
            }
        }
        Ok(Some(Value::Void))
    }
}

/// How many elements a deque of `layout` holds when its `tail` is `end`.
fn layout_size(layout: array_deque::DequeLayout, end: usize) -> usize {
    (end + layout.capacity_of() - layout.head()) % layout.capacity_of()
}

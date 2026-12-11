//! `HashMap`, `HashSet`, `LinkedHashMap` and `LinkedHashSet` as JDK 25 runs
//! them: their iteration order and their lookups.
//!
//! The host keeps a hash collection's entries in a list, in insertion order,
//! and finds a key by its marker. Two answers were silently wrong:
//!
//! - **Order.** A `HashMap`/`HashSet` iterates its bucket table, not its
//!   insertion order: `HashSet` of `"pear","b","apple","a"` iterates
//!   `apple,a,pear,b`, `HashMap` keys `300,17,5` iterate `17,5,300`.
//! - **Lookups with jar keys.** A record or any jar class with its own
//!   `equals`/`hashCode` is found by value on a JVM, but only through its
//!   hash: `HashMap.getNode` calls `key.hashCode()` once and `key.equals(k)`
//!   only for the nodes of its bin whose stored hash equals the key's. A
//!   class that overrides `equals` but not `hashCode` is therefore usually
//!   *not* found by an equal key, an `equals` that answers `true` for
//!   everything does not merge keys of different hashes, and an `equals`
//!   that throws only throws for a same-hash key.
//!
//! [`hash_table`](crate::runtime::hash_table) keeps the table the JDK would have for
//! each collection. Before any call that has one as its receiver or an
//! argument, [`Runtime::resync_hash_table`] reconciles it with the host's
//! list (entries some other path added or removed) and puts the list in the
//! table's order. The members that look a key up are answered here, with
//! the jar's `hashCode` and `equals` run exactly as `HashMap` runs them:
//! `get`/`getOrDefault`/`containsKey`/`put`/`putIfAbsent`/`remove`/
//! `replace`/`containsValue`/`putAll`/`clear`, a set's `add`/`contains`/
//! `remove`/`addAll`, `hashCode`, and the constructors (which size the
//! table). `compute*`/`merge`, the bulk set members, `equals` and the
//! streams' hash collections are [`hash_bulk`](crate::runtime::hash_bulk)'s.
//!
//! What no run can reproduce is counted instead of answered:
//!
//! - a key whose hash is an identity hash (`Object.hashCode`, an enum
//!   constant) has no known bin, so the collection's **iteration order** is
//!   unknown, and a call that shows it (`iterator`, `forEach`, `keySet`,
//!   `toString`, `stream`, passing it to another collection...) is counted;
//! - a lookup by a key whose class has its own `equals` but keeps
//!   `Object.hashCode` is counted (whether `equals` runs depends on the
//!   identity hashes);
//! - a bin that would become a red-black tree, and a `LinkedHashMap` in
//!   access order is tracked through the linked list and its access touches.

use super::*;
use hash_table::HashTable;
use mod_count::{ModStamp, ModVerdict};
use object_methods::Equality;

/// What a hash collection is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TableKind {
    pub(crate) map: bool,
    pub(crate) linked: bool,
}

/// The JDK class a hash collection is, by the class name.
fn table_kind_of(class: &str) -> Option<TableKind> {
    Some(match class {
        "java/util/HashMap" => TableKind {
            map: true,
            linked: false,
        },
        "java/util/LinkedHashMap" => TableKind {
            map: true,
            linked: true,
        },
        "java/util/concurrent/ConcurrentHashMap" => TableKind {
            map: true,
            linked: false,
        },
        "java/util/HashSet" => TableKind {
            map: false,
            linked: false,
        },
        "java/util/LinkedHashSet" => TableKind {
            map: false,
            linked: true,
        },
        _ => return None,
    })
}

/// `ConcurrentHashMap` rejects null keys and values before any hash-table
/// mutation. The ordinary JDK map path accepts both, so this check is tied to
/// the receiver's concrete class by the caller.
fn concurrent_map_rejects_null(r: &MethodRef, args: &[Value]) -> bool {
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("put" | "putIfAbsent" | "replace" | "merge" | "containsValue", _) => {
            args.iter().any(|value| matches!(value, Value::Ref(None)))
        }
        ("remove" | "get" | "getOrDefault" | "containsKey", _) => args
            .first()
            .is_some_and(|value| matches!(value, Value::Ref(None))),
        ("computeIfAbsent" | "computeIfPresent" | "compute", _) => args
            .first()
            .is_some_and(|value| matches!(value, Value::Ref(None))),
        _ => false,
    }
}

/// Where a key is, as `HashMap.getNode` would find it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Lookup {
    /// The node of this stored key.
    Found(Value),
    Absent,
    /// The answer depends on identity hashes or a tree bin.
    Unknown,
}

/// Members whose answer does not depend on iteration order (with pure
/// values: the modelled ones count themselves when an impure value would
/// show the order).
fn order_insensitive(name: &str) -> bool {
    matches!(
        name,
        "<init>"
            | "size"
            | "isEmpty"
            | "get"
            | "getOrDefault"
            | "containsKey"
            | "contains"
            | "put"
            | "add"
            | "remove"
            | "putIfAbsent"
            | "replace"
            | "clear"
            | "containsValue"
            | "equals"
            | "hashCode"
            | "computeIfAbsent"
            | "computeIfPresent"
            | "compute"
            | "merge"
            | "putAll"
            | "addAll"
            | "containsAll"
            | "removeAll"
            | "retainAll"
    )
}

impl<H: Host> Runtime<'_, H> {
    /// The hash collection `value` is: a host row of one of the four classes,
    /// or of a jar class extending one.
    pub(crate) fn hash_table_kind(&self, value: &Value) -> Option<TableKind> {
        // A `String` is no table, whatever it spells.
        if crate::runtime::jar_object::spells_key(value) {
            return None;
        }
        let marker = expect_ref(value)?;
        // A map's `keySet()`/`values()`/`entrySet()` copy stands in for the
        // map's view (`HashMap$KeySet`): its class is the host's stand-in, and
        // its order is the map's, so it has no table of its own (#156 P14d1).
        if self.host.is_view_copy(marker) {
            return None;
        }
        let (class, _) = marker.split_once('#')?;
        let mut class = class.to_owned();
        let mut kind = table_kind_of(&class);
        if kind.is_none() {
            // Only an object of a jar class extending one.
            crate::runtime::jar_object::object_key(value)?;
            for _ in 0..MAX_SUPERCLASS_WALK {
                match self.class(&class) {
                    Some(file) if !file.super_name.is_empty() => class = file.super_name.clone(),
                    _ => break,
                }
            }
            kind = table_kind_of(&class);
        }
        let kind = kind?;
        // The Guava factory hands out a host Collection handle. Keep its
        // exact ConcurrentHashMap semantics, but do not turn every jar-owned
        // ConcurrentHashMap constructor into a synthetic hash table: those
        // objects still need the ordinary counted path used before this PR.
        if class == "java/util/concurrent/ConcurrentHashMap"
            && !matches!(
                value,
                Value::Host(handle)
                    if handle.kind() == crate::runtime::host_ref::HostKind::Collection
            )
        {
            return None;
        }
        self.host.has_mutable_collection(marker).then_some(kind)
    }

    /// The table of `marker`, made from the host's list when this runtime
    /// has not seen the collection built (its entries put in list order).
    pub(crate) fn take_table(&mut self, marker: &str, kind: TableKind) -> HashTable {
        self.host.take_hash_table(marker).unwrap_or_else(|| {
            let mut table = HashTable::new(None, 0.75);
            table.linked = kind.linked;
            table
        })
    }

    /// Reconcile the table of `value` with the host's list (entries another
    /// path added or removed), and put the list in the table's order.
    pub(crate) fn resync_hash_table(&mut self, value: &Value) -> Result<(), NativeError> {
        let Some(kind) = self.hash_table_kind(value) else {
            return Ok(());
        };
        let Some(marker) = expect_ref(value).cloned() else {
            return Ok(());
        };
        let mut table = self.take_table(&marker, kind);
        // Nothing touched the list since the table last mirrored it
        // (`collection_store.rs`): nothing to reconcile (#203).
        let generation = self.host.collection_generation(&marker);
        if generation.is_some() && table.synced == generation {
            if table.linked && table.positions.is_none() {
                self.index_positions(&marker, kind, &mut table);
            }
            self.host.store_hash_table(&marker, table);
            return Ok(());
        }
        let result = self.resync_with(value, kind, &mut table);
        table.synced = if result.is_ok() {
            self.host.collection_generation(&marker)
        } else {
            None
        };
        table.positions = None;
        if table.linked && table.synced.is_some() {
            self.index_positions(&marker, kind, &mut table);
        }
        self.host.store_hash_table(&marker, table);
        result
    }

    /// An insertion-ordered table's key positions in its list (one pass).
    fn index_positions(&self, marker: &str, kind: TableKind, table: &mut HashTable) {
        let step = if kind.map { 2 } else { 1 };
        table.positions = self.host.collection_slice(marker).map(|list| {
            list.iter()
                .step_by(step)
                .enumerate()
                .map(|(index, key)| (collection_item_marker(key), index))
                .collect()
        });
    }

    /// Where a stored key sits in the host's list (its first slot) when the
    /// table mirrors the list in its own order, synced at the list's current
    /// generation: its rank times the entry's width, without reading the
    /// list. `None` otherwise (the caller searches the list).
    pub(crate) fn synced_position(
        &self,
        marker: &str,
        table: &HashTable,
        stored: &Value,
        step: usize,
    ) -> Option<usize> {
        let generation = self.host.collection_generation(marker)?;
        if table.synced != Some(generation) {
            return None;
        }
        if table.linked {
            let positions = table.positions.as_ref()?;
            return Some(positions.get(&collection_item_marker(stored))? * step);
        }
        if !table.ordered() {
            return None;
        }
        Some(table.rank_of(&collection_item_marker(stored))? * step)
    }

    /// After this module changed the list and the table together: they
    /// still mirror each other if they did before, at the list's new
    /// generation.
    pub(crate) fn keep_synced(&self, marker: &str, table: &mut HashTable, was_synced: bool) {
        table.synced = if was_synced {
            self.host.collection_generation(marker)
        } else {
            None
        };
    }

    /// Whether the table mirrors the list now (see [`Self::keep_synced`]).
    pub(crate) fn is_synced(&self, marker: &str, table: &HashTable) -> bool {
        let generation = self.host.collection_generation(marker);
        generation.is_some() && table.synced == generation
    }

    /// Put a new key's entry into the host's list where the table placed
    /// it: at its rank when the list is kept in the table's order and no
    /// resize reordered everything, else at the end (an insertion-ordered or
    /// unknown-order table keeps it there; a resized one is reordered by the
    /// next reconciliation). `capacity`: the table's before the insertion.
    /// Answers whether the list still mirrors the table.
    pub(crate) fn place_new_entry(
        &mut self,
        marker: &str,
        table: &mut HashTable,
        key: &Value,
        entry: Vec<Value>,
        capacity: usize,
        was_synced: bool,
    ) -> Result<bool, NativeError> {
        // Where the entry goes, and whether the list then mirrors the table.
        let (rank, mirrors) = if !was_synced {
            (None, false)
        } else if !table.ordered() {
            // An insertion-ordered table, or one whose order is unknown: the
            // reconciliation leaves the list's order as it is, at the end.
            (None, true)
        } else if table.capacity() == capacity {
            match table.rank_of(&collection_item_marker(key)) {
                Some(rank) => (Some(rank), true),
                None => (None, false),
            }
        } else {
            // A resize reordered the whole table: the next reconciliation
            // sorts the list (once per doubling).
            (None, false)
        };
        let step = entry.len();
        let item = collection_item_marker(key);
        let Some(list) = self.host.collection_vec_mut(marker) else {
            return Err(NativeError::Metadata(format!(
                "hash collection {marker} has no host list"
            )));
        };
        // An insertion-ordered table's new key is its list's last entry.
        if table.linked {
            let at = list.len() / step;
            match (&mut table.positions, rank, mirrors) {
                (Some(positions), None, true) => {
                    positions.insert(item, at);
                }
                _ => table.positions = None,
            }
        }
        match rank {
            Some(rank) if rank * step <= list.len() => {
                list.splice(rank * step..rank * step, entry);
                Ok(mirrors)
            }
            Some(_) => {
                list.extend(entry);
                Ok(false)
            }
            None => {
                list.extend(entry);
                Ok(mirrors)
            }
        }
    }

    fn resync_with(
        &mut self,
        value: &Value,
        kind: TableKind,
        table: &mut HashTable,
    ) -> Result<(), NativeError> {
        let entries = self.collection_elements(value)?;
        let step = if kind.map { 2 } else { 1 };
        let keys: Vec<String> = entries
            .iter()
            .step_by(step)
            .map(collection_item_marker)
            .collect();
        let present: std::collections::BTreeSet<&String> = keys.iter().collect();
        for stale in table.order() {
            if !present.contains(&stale) {
                table.remove(&stale);
            }
        }
        for (index, key) in keys.iter().enumerate() {
            if table.contains(key) {
                // The list's own value: the object the node stands for.
                table.refresh_named(key, &entries[index * step]);
                continue;
            }
            // Added by a path that did not run its `hashCode`: a pure key's
            // hash is computed now (unobservably), any other key's position
            // is unknown.
            let entry = &entries[index * step];
            let hash = if self.pure_equality(entry) {
                self.java_hash(entry)?
            } else {
                None
            };
            table.insert(entry, hash)?;
        }
        if table.linked {
            // The host row is the live linked list. This also recovers the
            // order after a backing-map operation that bypassed this table
            // mirror, such as a SetFromMap write.
            table.linked_order = keys.clone();
        }
        if table.order_unknown() {
            self.host
                .mark_nondeterministic("java-random-hash-collection-order");
        }
        if table.linked || table.order_unknown() {
            return Ok(());
        }
        let order = table.order();
        if order == keys {
            return Ok(());
        }
        let position: BTreeMap<&String, usize> =
            keys.iter().enumerate().map(|(i, key)| (key, i)).collect();
        let mut sorted = Vec::with_capacity(entries.len());
        for key in &order {
            let Some(&index) = position.get(key) else {
                continue;
            };
            sorted.extend_from_slice(&entries[index * step..index * step + step]);
        }
        self.host.replace_mutable_collection(value, sorted);
        Ok(())
    }

    /// `HashMap.removeNode(hash(key), key)`'s search: the bin is walked in order and
    /// `key.equals(k)` runs for every earlier node of equal hash, so a jar key's `equals` is
    /// called as the JDK calls it (`table_lookup`). `Ok(None)` when running those `equals`
    /// counted a call: the walk's answer is then not Java's.
    pub(crate) fn remove_node_walk(
        &mut self,
        table: &HashTable,
        key: &Value,
    ) -> Result<Option<String>, NativeError> {
        let item = collection_item_marker(key);
        let Some(stored) = table.stored_hash(&item) else {
            return Ok(Some(item));
        };
        let counted = self.host.counted_unknown_calls();
        let walked = self.table_lookup(table, key, Some(hash_table::spread(stored)))?;
        if self.host.counted_unknown_calls() > counted {
            return Ok(None);
        }
        Ok(Some(match walked {
            Lookup::Found(node) => collection_item_marker(&node),
            _ => item,
        }))
    }

    /// `HashMap.getNode`'s search for `key`, whose `hashCode()` is `hash`,
    /// calling `key.equals(k)` for each same-hash node of its bin in order.
    pub(crate) fn table_lookup(
        &mut self,
        table: &HashTable,
        key: &Value,
        hash: Option<i32>,
    ) -> Result<Lookup, NativeError> {
        self.table_lookup_with(table, key, hash, false)
    }

    /// [`Self::table_lookup`] for a member that only reads or removes
    /// (`get`, `containsKey`, `contains`, `remove`): the same object stored
    /// under the hash it had before it changed is a miss, as in the JDK. An
    /// insert keeps it unknown instead (the host's list holds one entry per
    /// object, and the JDK would add a second node).
    pub(crate) fn table_lookup_read(
        &mut self,
        table: &HashTable,
        key: &Value,
        hash: Option<i32>,
    ) -> Result<Lookup, NativeError> {
        self.table_lookup_with(table, key, hash, true)
    }

    fn table_lookup_with(
        &mut self,
        table: &HashTable,
        key: &Value,
        hash: Option<i32>,
        displaced_misses: bool,
    ) -> Result<Lookup, NativeError> {
        let marker = collection_item_marker(key);
        let Some(hash) = hash else {
            // An identity-hashed (or unhashable) key. With `Object.equals`
            // (or a box's), only the same value matches, wherever it is.
            // Its own `equals` runs only for a node of equal hash: unknown,
            // unless there is no node at all.
            if table.len() > 0
                && matches!(
                    self.equality_of(key),
                    Equality::Jar {
                        equals: Some(_),
                        ..
                    }
                )
            {
                return Ok(Lookup::Unknown);
            }
            // A handle whose hash the row cannot give: Java's hash may still
            // put it in a stored handle's bucket (two `Collector.of` records
            // of the same lambdas are equal, with equal hashes). Its row's
            // `equals` decides against every stored handle of its kind, an
            // equal key never a match by itself; one the row cannot decide
            // makes the lookup unknown (counted), never a silent split.
            if let Value::Host(handle) = key {
                // A chat component whose hash is unknown (styled, arguments):
                // Java finds a stored component only where the hash it has now
                // equals the one that component had when it was added, which
                // no answer here can show. Counted among components.
                if handle.kind() == crate::runtime::host_ref::HostKind::Component {
                    let components = table.keys().iter().any(crate::runtime::host_component::is_component);
                    return Ok(if components {
                        Lookup::Unknown
                    } else {
                        Lookup::Absent
                    });
                }
                let mut unknown = false;
                // The stored handles themselves: the same object added
                // twice is proved the same (`p.key == key`). Any handle: two
                // kinds may be equal (Gson's canonical `ParameterizedType` and
                // the JDK's, #209); the key's row answers for every other kind
                // (`false`) quickly.
                for stored in table.keys() {
                    if !matches!(&stored, Value::Host(_)) {
                        continue;
                    }
                    match handle.equals(&stored, &mut object_methods::RuntimeNested::new(self))? {
                        // An equal key whose hash is unknown here is found only where Java's
                        // hashes surely agree: the very same object, or a kind whose equal
                        // values always hash alike. Anything that may hold a Gson element
                        // (`JsonPrimitive` `1` and `1.0` are equal with different hashes),
                        // directly or inside a list, entry or `Optional`, may sit in another
                        // bucket in Java: unknown (#221 review 5, B9).
                        Some(true)
                            if object_methods::identical(key, &stored)
                                || keeps_hash_contract(handle.kind()) =>
                        {
                            return Ok(Lookup::Found(stored));
                        }
                        Some(true) => unknown = true,
                        Some(false) => {}
                        None => unknown = true,
                    }
                }
                return Ok(if unknown {
                    Lookup::Unknown
                } else {
                    Lookup::Absent
                });
            }
            if !table.contains(&marker) {
                return Ok(Lookup::Absent);
            }
            return Ok(Lookup::Found(key.clone()));
        };
        if table.lookups_unknown() && !self.pure_equality(key) {
            return Ok(Lookup::Unknown);
        }
        for stored in table.candidates(hash) {
            // `p.key == key`: identity, which the stored handle's origin
            // proves and equal handle keys alone do not.
            if object_methods::identical(&stored, key) {
                return Ok(Lookup::Found(stored));
            }
            if *key != Value::Ref(None) && self.java_equals(key, &stored)? {
                return Ok(Lookup::Found(stored));
            }
        }
        // The same object under another stored hash (a key mutated after it
        // was put): the JDK misses it, the host's list would find it.
        if table.contains(&marker) && !displaced_misses {
            return Ok(Lookup::Unknown);
        }
        Ok(Lookup::Absent)
    }

    /// The value a map holds for its stored key `stored`: read at the key's
    /// rank when the table mirrors the list (#203), else searched.
    pub(crate) fn value_of(
        &self,
        receiver: &Value,
        table: &HashTable,
        stored: &Value,
    ) -> Result<Value, NativeError> {
        if let Some(marker) = expect_ref(receiver)
            && let Some(position) = self.synced_position(marker, table, stored, 2)
            && let Some(list) = self.host.collection_slice(marker)
            && let Some(value) = list.get(position + 1)
        {
            return Ok(value.clone());
        }
        let entries = self.collection_elements(receiver)?;
        Ok(Self::stored_value(&entries, stored))
    }

    /// The value stored for `key` in a map's host list.
    pub(crate) fn stored_value(entries: &[Value], key: &Value) -> Value {
        let marker = collection_item_marker(key);
        entries
            .chunks(2)
            .find(|pair| collection_item_marker(&pair[0]) == marker)
            .map_or(Value::Ref(None), |pair| {
                pair.get(1).cloned().unwrap_or(Value::Ref(None))
            })
    }

    /// Count `r` as unknown, keeping the host's answer.
    pub(crate) fn count_and_continue(
        &mut self,
        r: &MethodRef,
    ) -> Result<Option<Value>, NativeError> {
        self.host.unknown_operand_call(r)?;
        Ok(None)
    }

    /// Hash collections: resync every one the call touches, count a call
    /// that would show an unknown order, and answer the members that look a
    /// key up. `args[0]` may be replaced by the stored key it `equals`
    /// (`compute*`/`merge`), for the rest of the dispatch to find.
    fn refresh_set_from_map(&mut self, value: &Value) -> Result<(), NativeError> {
        if self.host.is_set_from_map(value)
            && let Some(map) = self.host.set_from_map_source(value)
        {
            self.resync_hash_table(&map)?;
        }
        Ok(())
    }

    pub(crate) fn invoke_hash_collection(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &mut [Value],
    ) -> Result<Option<Value>, NativeError> {
        // A SetFromMap's order is its backing HashMap/LinkedHashMap's order.
        // Refresh the table for both the receiver and any collection argument,
        // so copying/printing the view sees the same live order as the map.
        if let Some(receiver) = receiver.filter(|_| matches!(opcode, 0xb6 | 0xb7 | 0xb9)) {
            self.refresh_set_from_map(receiver)?;
        }
        for arg in args.iter() {
            self.refresh_set_from_map(arg)?;
        }
        if let Some(answer) = self.map_view_copy(r, opcode, receiver, args)? {
            return Ok(answer);
        }
        let receiver_kind = receiver
            .filter(|_| matches!(opcode, 0xb6 | 0xb7 | 0xb9))
            .and_then(|value| {
                // A constructor runs before the host has a row for it.
                if r.name == "<init>" {
                    table_kind_of(&r.owner)
                } else {
                    self.hash_table_kind(value)
                }
            });
        // A hash collection passed to anything: in order first, and counted
        // when that order is unknown (its order reaches the callee), unless
        // the receiver is a hash collection taking it in (`putAll`/`addAll`/
        // a copy constructor, which then inherits the unknown order).
        let mut tainted_argument = false;
        for arg in args.iter() {
            // A `Set.of`/`Map.of` of two or more iterates in a random order.
            if self.random_order(arg) {
                tainted_argument = true;
                continue;
            }
            if self.hash_table_kind(arg).is_none() {
                continue;
            }
            self.resync_hash_table(arg)?;
            if let Some(marker) = expect_ref(arg)
                && let Some(table) = self.host.take_hash_table(marker)
            {
                let order_unknown = table.order_unknown();
                if order_unknown {
                    self.host
                        .mark_nondeterministic("java-random-hash-collection-order");
                }
                tainted_argument |= order_unknown;
                self.host.store_hash_table(marker, table);
            }
        }
        let Some(kind) = receiver_kind else {
            if tainted_argument && self.shows_argument_order(r) {
                return self.count_and_continue(r);
            }
            return self.snapshot_set_contains(r, opcode, receiver, args);
        };
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        let is_concurrent_hash_map = self.host_collection_class(receiver).as_deref()
            == Some("java/util/concurrent/ConcurrentHashMap");
        if is_concurrent_hash_map && concurrent_map_rejects_null(r, args) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        let Some(marker) = expect_ref(receiver).cloned() else {
            return Ok(None);
        };
        if r.name == "<init>" {
            if table_kind_of(&r.owner).is_none() {
                return Ok(None);
            }
            return self.construct_hash_collection(r, receiver, &marker, kind, args);
        }
        if is_concurrent_hash_map
            && matches!(
                r.name.as_str(),
                "computeIfAbsent" | "computeIfPresent" | "compute" | "merge" | "replaceAll"
            )
        {
            return self.invoke_concurrent_hash_map_callback(r, receiver, &marker, args);
        }
        self.resync_hash_table(receiver)?;
        if kind.map
            && matches!(
                r.name.as_str(),
                "computeIfAbsent" | "computeIfPresent" | "compute" | "merge"
            )
        {
            // `hash_bulk.rs`.
            return self.hash_compute(r, receiver, &marker, kind, args);
        }
        match (r.name.as_str(), r.descriptor.as_str(), &*args) {
            ("removeIf", "(Ljava/util/function/Predicate;)Z", [predicate]) if !kind.map => {
                let predicate = predicate.clone();
                return self
                    .dispatch_hash_remove_if(r, receiver, &marker, kind, &predicate)
                    .map(Some);
            }
            ("replaceAll", "(Ljava/util/function/BiFunction;)V", [function]) if kind.map => {
                let function = function.clone();
                return self
                    .dispatch_hash_replace_all(r, receiver, &marker, &function)
                    .map(Some);
            }
            ("forEach", "(Ljava/util/function/Consumer;)V", [callback])
            | ("forEach", "(Ljava/util/function/BiConsumer;)V", [callback]) => {
                let callback = callback.clone();
                let unknown = self.host.take_hash_table(&marker).map(|table| {
                    let unknown = table.order_unknown();
                    if unknown {
                        self.host
                            .mark_nondeterministic("java-random-hash-collection-order");
                    }
                    self.host.store_hash_table(&marker, table);
                    unknown
                });
                if unknown == Some(true) {
                    return self.count_and_continue(r);
                }
                return self.hash_for_each(r, receiver, kind, &callback).map(Some);
            }
            _ => {}
        }
        let mut table = self.take_table(&marker, kind);
        if tainted_argument && matches!(r.name.as_str(), "putAll" | "addAll") {
            table.tainted = true;
        }
        let result = self.hash_member(r, receiver, kind, &mut table, args);
        self.host.store_hash_table(&marker, table);
        match result? {
            Some(answer) => Ok(Some(answer)),
            None => Ok(None),
        }
    }

    /// A map's `keySet()`/`values()`/`entrySet()`, which the host answers
    /// with a copy rather than a view: the copy is remembered, and a mutator
    /// called on it (which on a JVM writes through to the map) is counted.
    /// `Some(answer)` answers the call; `Some(None)` leaves a counted call
    /// to the host.
    fn map_view_copy(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Option<Value>>, NativeError> {
        let Some(receiver) = receiver.filter(|_| matches!(opcode, 0xb6 | 0xb9)) else {
            return Ok(None);
        };
        let Some(marker) = expect_ref(receiver).cloned() else {
            return Ok(None);
        };
        if self.host.is_view_copy(&marker)
            && r.name == "forEach"
            && r.descriptor == "(Ljava/util/function/Consumer;)V"
            && let (Some(source), Some(kind)) = (
                self.host.view_copy_source(&marker),
                self.host.view_copy_kind(&marker),
            )
        {
            let action = args.first().cloned().unwrap_or(Value::Ref(None));
            let map = crate::runtime::jar_object::stored_value(&source);
            return match self.view_for_each(r, &map, &kind, &action)? {
                Some(answer) => Ok(Some(Some(answer))),
                None => Ok(None),
            };
        }
        if self.host.is_view_copy(&marker)
            && r.name == "removeIf"
            && r.descriptor == "(Ljava/util/function/Predicate;)Z"
        {
            return self
                .map_view_remove_if(r, receiver, &marker, args)
                .map(Some);
        }
        if self.host.is_view_copy(&marker) && java_immutable::is_mutator(&r.name) {
            return self.count_and_continue(r).map(Some);
        }
        // `equals` of a copy holding jar keys: the host compares markers.
        if self.host.is_view_copy(&marker)
            && r.name == "equals"
            && r.descriptor == "(Ljava/lang/Object;)Z"
        {
            let mut values = self.collection_elements(receiver)?;
            values.extend(
                args.first()
                    .and_then(|other| self.collection_elements(other).ok())
                    .unwrap_or_default(),
            );
            if values
                .iter()
                .any(|value| matches!(self.equality_of(value), Equality::Jar { .. }))
            {
                return self.count_and_continue(r).map(Some);
            }
            // A `keySet()`/`entrySet()` copy is an `AbstractSet`: `equals` is `containsAll` of
            // the other set's elements, so a map's nodes and another map's holders with equal
            // contents are equal (`HashMap.entrySet().equals(Map.of(..).entrySet())`).
            if let Some(other) = args.first()
                && self.host_collection_kind(receiver) == Some(object_methods::CollectionKind::Set)
                && self.host_collection_kind(other) == Some(object_methods::CollectionKind::Set)
            {
                let equal = self.abstract_set_equals(receiver, other)?;
                return Ok(Some(Some(Value::Int(i32::from(equal)))));
            }
        }
        if !matches!(r.name.as_str(), "keySet" | "values" | "entrySet")
            || !args.is_empty()
            || !is_map_owner(&r.owner)
            || self.host_collection_kind(receiver) != Some(object_methods::CollectionKind::Map)
        {
            return Ok(None);
        }
        if let Some(kind) = self.hash_table_kind(receiver) {
            self.resync_hash_table(receiver)?;
            let table = self.take_table(&marker, kind);
            let unknown = table.order_unknown();
            if unknown {
                self.host
                    .mark_nondeterministic("java-random-hash-collection-order");
            }
            self.host.store_hash_table(&marker, table);
            if unknown {
                self.host.unknown_operand_call(r)?;
            }
        }
        let copy = self.host.invoke_instance(r, receiver, args)?;
        if let Some(copy) = expect_ref(&copy) {
            self.host.note_view_copy(copy, &marker);
            self.host.note_view_kind(copy, &r.name);
        }
        Ok(Some(Some(copy)))
    }

    /// Re-read every view copy of the map `marker` from it: a `keySet()`/
    /// `values()`/`entrySet()` kept in a variable follows the map, as the
    /// JDK's views do.
    pub(crate) fn refresh_map_views(&mut self, marker: &str) {
        let views = self.host.view_copies_of(marker);
        if views.is_empty() {
            return;
        }
        let Ok(entries) = self.collection_elements(&crate::runtime::jar_object::stored_value(marker)) else {
            return;
        };
        for view in views {
            let contents: Vec<Value> = match self.host.view_copy_kind(&view).as_deref() {
                Some("keySet") => entries.iter().step_by(2).cloned().collect(),
                Some("values") => entries.iter().skip(1).step_by(2).cloned().collect(),
                // The map's nodes (`host_map_entry.rs`): every reading of one is one object.
                Some("entrySet") => self.host.mint_map_entries(
                    &crate::runtime::jar_object::stored_value(marker),
                    &entries,
                    crate::runtime::host_map_entry::EntryMade::Node,
                ),
                _ => continue,
            };
            self.host
                .replace_mutable_collection(&crate::runtime::jar_object::stored_value(&view), contents);
            // An entry view's members hash by their values, which the call may have changed:
            // its table is laid out afresh (Java's `EntrySet` looks keys up in the map).
            if self.host.view_copy_kind(&view).as_deref() == Some("entrySet") {
                let _ = self.host.take_hash_table(&view);
            }
        }
    }

    /// `forEach` on a map's `keySet()`/`values()`/`entrySet()`. `HashMap`'s
    /// and `LinkedHashMap`'s views override it: they walk the live table (or
    /// linked list), reading each value as it is then, and check `modCount`
    /// once at the end; a key removed ahead is not visited, and
    /// `LinkedHashMap` also visits a key added behind (one added to a hash
    /// table is counted: where it lands is the table's business), and stops
    /// when the current key is removed. Other maps' views run
    /// `Iterable.forEach`: the loop's next step throws.
    fn view_for_each(
        &mut self,
        r: &MethodRef,
        map: &Value,
        kind: &str,
        action: &Value,
    ) -> Result<Option<Value>, NativeError> {
        if *action == Value::Ref(None) {
            return Err(concurrent_modification_or_npe(false));
        }
        let Some(marker) = expect_ref(map).cloned() else {
            return Ok(None);
        };
        let class = self.host_collection_class(map).unwrap_or_default();
        let hash = matches!(
            class.as_str(),
            "java/util/HashMap" | "java/util/LinkedHashMap"
        );
        let linked = class == "java/util/LinkedHashMap";
        if !hash && class != "java/util/TreeMap" {
            return Ok(None);
        }
        if let Some(table_kind) = self.hash_table_kind(map) {
            self.resync_hash_table(map)?;
            let table = self.take_table(&marker, table_kind);
            let unknown = table.order_unknown();
            if unknown {
                self.host
                    .mark_nondeterministic("java-random-hash-collection-order");
            }
            self.host.store_hash_table(&marker, table);
            if unknown {
                return self.count_and_continue(r);
            }
        }
        let keys_of = |this: &Self| -> Result<Vec<Value>, NativeError> {
            Ok(this
                .collection_elements(map)?
                .into_iter()
                .step_by(2)
                .collect())
        };
        let snapshot = keys_of(self)?;
        let expected = self.mod_stamp(&marker);
        let mut counted = false;
        let mut index = 0;
        let mut current: Option<Value> = None;
        loop {
            let live = keys_of(self)?;
            let next = if linked {
                // `e = e.after` on the live list.
                match &current {
                    None => live.first().cloned(),
                    Some(key) => match live.iter().position(|k| k == key) {
                        Some(at) => live.get(at + 1).cloned(),
                        None => None,
                    },
                }
            } else {
                // The table (or tree) as it was, without the removed keys.
                let mut found = None;
                while index < snapshot.len() {
                    let key = snapshot[index].clone();
                    index += 1;
                    if !hash && index > 1 && self.mod_stamp(&marker) != expected {
                        // `Iterable.forEach`: the next `next()` throws.
                        return Err(concurrent_modification_or_npe(true));
                    }
                    if !hash || live.contains(&key) {
                        found = Some(key);
                        break;
                    }
                }
                found
            };
            let Some(key) = next else {
                break;
            };
            if hash && !linked && !counted && live.iter().any(|k| !snapshot.contains(k)) {
                // A key added to the table: where it lands decides whether
                // the walk meets it.
                self.host.unknown_operand_call(r)?;
                counted = true;
            }
            let entries = self.collection_elements(map)?;
            let value = Self::stored_value(&entries, &key);
            let element = match kind {
                "keySet" => key.clone(),
                "values" => value,
                _ => self.host.mint_map_entry(
                    Some(map),
                    &key,
                    &value,
                    crate::runtime::host_map_entry::EntryMade::Node,
                ),
            };
            self.run_functional(
                (
                    "java/util/function/Consumer",
                    "accept",
                    "(Ljava/lang/Object;)V",
                ),
                action,
                &[element],
            )?;
            current = Some(key);
        }
        if hash && self.mod_stamp(&marker) != expected {
            return Err(concurrent_modification_or_npe(true));
        }
        Ok(Some(Value::Void))
    }

    /// Whether a call that is handed a collection of unknown order can show
    /// that order: a host model that copies, prints or iterates it. Jar code
    /// (whose own calls on the collection are checked one by one) and the
    /// helpers that only pass the reference on or compare it cannot.
    pub(crate) fn shows_argument_order(&self, r: &MethodRef) -> bool {
        // An `IdentityHashMap` iterates by identity hash: the order its
        // entries came in never shows.
        if r.owner == "java/util/IdentityHashMap" && matches!(r.name.as_str(), "<init>" | "putAll")
        {
            return false;
        }
        // Guava's immutableEnumMap copies an enum keyed map into the
        // enum's deterministic order; it does not expose Map.of's salted
        // iteration order to the host model.
        if r.owner == "com/google/common/collect/Maps" && r.name == "immutableEnumMap" {
            return false;
        }
        if self
            .member_owner(&r.owner, &r.name, &r.descriptor)
            .is_some_and(|(_, jar)| jar)
        {
            return false;
        }
        // `List.add(Object)` stores the reference and never observes an
        // argument collection's iteration order. In particular, a two-entry
        // `MapN` is an opaque element here; counting its salt-dependent
        // layout would both over-count and make a plain add look like a map
        // traversal (#254). `addAll` remains order-sensitive because it
        // copies the source's elements.
        if r.name == "add" && r.descriptor == "(Ljava/lang/Object;)Z" {
            return false;
        }
        !matches!(
            (r.owner.as_str(), r.name.as_str()),
            (
                "java/util/Objects",
                "requireNonNull" | "requireNonNullElse" | "isNull" | "nonNull" | "equals"
            ) | ("java/util/Optional", "of" | "ofNullable")
        ) && !matches!(
            r.name.as_str(),
            "equals" | "containsAll" | "contains" | "containsKey" | "containsValue"
        )
    }

    /// The constructors: the table's initial capacity and load factor, and a
    /// copy constructor's entries.
    fn construct_hash_collection(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        marker: &str,
        kind: TableKind,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let illegal = |message: String| NativeError::UncaughtException {
            class: "java/lang/IllegalArgumentException".into(),
            message: Some(message),
            frame: None,
        };
        let (capacity, load_factor, access_order, source) = match (r.descriptor.as_str(), args) {
            ("()V", []) => (kind.linked.then_some(16), 0.75_f32, false, None),
            ("(I)V", [Value::Int(cap)]) => (Some(*cap), 0.75, false, None),
            ("(IF)V", [Value::Int(cap), Value::Float(load)]) => {
                (Some(*cap), *load as f32, false, None)
            }
            ("(IFZ)V", [Value::Int(cap), Value::Float(load), Value::Int(order)]) if kind.map => {
                (Some(*cap), *load as f32, *order != 0, None)
            }
            ("(Ljava/util/Map;)V", [source]) if kind.map => (None, 0.75, false, Some(source)),
            ("(Ljava/util/Collection;)V", [source]) if !kind.map => {
                (None, 0.75, false, Some(source))
            }
            _ => return Ok(None),
        };
        if let Some(cap) = capacity
            && cap < 0
        {
            return Err(illegal(format!("Illegal initial capacity: {cap}")));
        }
        if load_factor <= 0.0 || load_factor.is_nan() {
            return Err(illegal(format!(
                "Illegal load factor: {}",
                format_java_float32(f64::from(load_factor))
            )));
        }
        // The host's empty row.
        let empty = MethodRef {
            owner: r.owner.clone(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        self.host.invoke_instance(&empty, receiver, &[])?;
        let source = match source {
            None => None,
            Some(Value::Ref(None)) => {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: None,
                    frame: None,
                });
            }
            Some(source) => {
                if self.host_collection_kind(source).is_none() {
                    // A source the host holds no elements for.
                    self.host
                        .store_hash_table(marker, HashTable::new(None, 0.75));
                    return self.count_and_continue(r).map(|_| Some(Value::Void));
                }
                Some(source.clone())
            }
        };
        let capacity = match (&source, kind.map) {
            // `HashSet(c)`/`LinkedHashSet(c)`: `HashMap.newHashMap(max(n, 12))`.
            (Some(source), false) => {
                let size = self.collection_elements(source)?.len();
                Some(hash_table::capacity_for(size.max(12)).min(i64::from(i32::MAX)) as i32)
            }
            _ => capacity,
        };
        let mut table = HashTable::new(capacity, load_factor);
        table.linked = kind.linked;
        table.access_order = access_order;
        let result = match source {
            Some(source) => {
                let tainted = self
                    .hash_table_kind(&source)
                    .and_then(|_| expect_ref(&source).cloned())
                    .and_then(|marker| {
                        let table = self.host.take_hash_table(&marker)?;
                        let unknown = table.order_unknown();
                        if unknown {
                            self.host
                                .mark_nondeterministic("java-random-hash-collection-order");
                        }
                        self.host.store_hash_table(&marker, table);
                        Some(unknown)
                    })
                    .unwrap_or(false);
                table.tainted |= tainted || self.random_order(&source);
                if kind.map {
                    self.put_all(receiver, &mut table, &source)
                } else {
                    self.add_all(receiver, &mut table, &source).map(|_| ())
                }
            }
            None => Ok(()),
        };
        self.host.store_hash_table(marker, table);
        result.map(|()| Some(Value::Void))
    }

    /// `putVal`: put `value` under `key` (`only_if_absent`: keep a non-null
    /// existing value), answering the previous value. The key's `hashCode`
    /// runs first, always.
    pub(crate) fn put_value(
        &mut self,
        receiver: &Value,
        table: &mut HashTable,
        key: &Value,
        value: Value,
        only_if_absent: bool,
    ) -> Result<Option<Value>, NativeError> {
        let hash = self.java_hash(key)?;
        let found = self.table_lookup(table, key, hash)?;
        // The list and the table move together (#203): in place, at the
        // key's rank, while the table mirrors the list.
        if let Some(marker) = expect_ref(receiver).cloned()
            && self.is_synced(&marker, table)
        {
            match &found {
                Lookup::Unknown => return Ok(None),
                Lookup::Found(stored) => {
                    if let Some(position) = self.synced_position(&marker, table, stored, 2) {
                        let list = self.host.collection_vec_mut(&marker).ok_or_else(|| {
                            NativeError::Metadata(format!("hash map {marker} has no host list"))
                        })?;
                        let old = list[position + 1].clone();
                        if !only_if_absent || old == Value::Ref(None) {
                            list[position + 1] = value;
                        }
                        self.keep_synced(&marker, table, true);
                        self.touch_access_order(
                            receiver,
                            TableKind {
                                map: true,
                                linked: table.linked,
                            },
                            table,
                            stored,
                        )?;
                        return Ok(Some(old));
                    }
                }
                Lookup::Absent => {
                    let capacity = table.capacity();
                    table.insert(key, hash)?;
                    let mirrors = self.place_new_entry(
                        &marker,
                        table,
                        key,
                        vec![key.clone(), value],
                        capacity,
                        true,
                    )?;
                    self.keep_synced(&marker, table, mirrors);
                    return Ok(Some(Value::Ref(None)));
                }
            }
        }
        let mut entries = self.collection_elements(receiver)?;
        match found {
            Lookup::Unknown => Ok(None),
            Lookup::Found(stored) => {
                let marker = collection_item_marker(&stored);
                let Some(index) = entries
                    .chunks(2)
                    .position(|pair| collection_item_marker(&pair[0]) == marker)
                else {
                    return Ok(None);
                };
                let old = entries[index * 2 + 1].clone();
                if !only_if_absent || old == Value::Ref(None) {
                    entries[index * 2 + 1] = value;
                    self.host.replace_mutable_collection(receiver, entries);
                }
                self.touch_access_order(
                    receiver,
                    TableKind {
                        map: true,
                        linked: table.linked,
                    },
                    table,
                    &stored,
                )?;
                Ok(Some(old))
            }
            Lookup::Absent => {
                entries.extend([key.clone(), value]);
                self.host.replace_mutable_collection(receiver, entries);
                table.insert(key, hash)?;
                Ok(Some(Value::Ref(None)))
            }
        }
    }

    /// A set's `add`: `map.put(e, PRESENT) == null`. `None` when the lookup
    /// cannot be answered.
    pub(crate) fn set_add(
        &mut self,
        receiver: &Value,
        table: &mut HashTable,
        element: &Value,
    ) -> Result<Option<bool>, NativeError> {
        let hash = self.java_hash(element)?;
        match self.table_lookup(table, element, hash)? {
            Lookup::Unknown => Ok(None),
            Lookup::Found(_) => Ok(Some(false)),
            Lookup::Absent => {
                if let Some(marker) = expect_ref(receiver).cloned()
                    && self.is_synced(&marker, table)
                {
                    let capacity = table.capacity();
                    table.insert(element, hash)?;
                    let mirrors = self.place_new_entry(
                        &marker,
                        table,
                        element,
                        vec![element.clone()],
                        capacity,
                        true,
                    )?;
                    self.keep_synced(&marker, table, mirrors);
                    return Ok(Some(true));
                }
                let mut entries = self.collection_elements(receiver)?;
                entries.push(element.clone());
                self.host.replace_mutable_collection(receiver, entries);
                table.insert(element, hash)?;
                Ok(Some(true))
            }
        }
    }

    /// `getNode(key)`: no hash at all while no table is allocated.
    pub(crate) fn get_node(
        &mut self,
        table: &HashTable,
        key: &Value,
    ) -> Result<Lookup, NativeError> {
        if !table.allocated() {
            return Ok(Lookup::Absent);
        }
        let hash = self.java_hash(key)?;
        self.table_lookup_read(table, key, hash)
    }

    /// Apply `LinkedHashMap.afterNodeAccess` to an existing node. JDK 25
    /// moves a non-tail node to the linked-list tail and increments
    /// `modCount`; touching the tail is a no-op. The hash bins remain in
    /// lookup order, while the host row mirrors the linked list for views and
    /// iterators.
    pub(crate) fn touch_access_order(
        &mut self,
        receiver: &Value,
        kind: TableKind,
        table: &mut HashTable,
        stored: &Value,
    ) -> Result<bool, NativeError> {
        if !table.linked || !table.access_order {
            return Ok(false);
        }
        let item = collection_item_marker(stored);
        let Some(position) = table.linked_order.iter().position(|marker| marker == &item) else {
            return Ok(false);
        };
        if position + 1 == table.linked_order.len() {
            return Ok(false);
        }
        table.linked_order.remove(position);
        table.linked_order.push(item.clone());

        let step = if kind.map { 2 } else { 1 };
        let mut entries = self.collection_elements(receiver)?;
        let Some(index) = entries
            .chunks(step)
            .position(|chunk| collection_item_marker(&chunk[0]) == item)
        else {
            return Ok(false);
        };
        let moved: Vec<Value> = entries.drain(index * step..index * step + step).collect();
        entries.extend(moved);
        self.host.replace_mutable_collection(receiver, entries);

        // A linked-list move is structural for LinkedHashMap's fail-fast
        // checks even though the hash-bin membership is unchanged.
        table.version = table.version.saturating_add(1);
        table.synced =
            expect_ref(receiver).and_then(|marker| self.host.collection_generation(marker));
        table.positions = None;
        if let Some(marker) = expect_ref(receiver).cloned() {
            self.index_positions(&marker, kind, table);
        }
        if let Some(marker) = expect_ref(receiver) {
            self.bump_mod_count(marker, false);
            self.refresh_map_views(marker);
        }
        Ok(true)
    }

    /// `removeNode(hash(key), ...)`: the hash runs even on an empty map.
    /// `matching`: `remove(key, value)`'s `value.equals(v)` test. Answers
    /// the removed key's value, or `None` when nothing matched.
    pub(crate) fn remove_node(
        &mut self,
        receiver: &Value,
        kind: TableKind,
        table: &mut HashTable,
        key: &Value,
        matching: Option<&Value>,
    ) -> Result<Option<Option<Value>>, NativeError> {
        let hash = self.java_hash(key)?;
        let found = if table.allocated() {
            self.table_lookup_read(table, key, hash)?
        } else {
            Lookup::Absent
        };
        let stored = match found {
            Lookup::Unknown => return Ok(None),
            Lookup::Absent => return Ok(Some(None)),
            Lookup::Found(stored) => stored,
        };
        let step = if kind.map { 2 } else { 1 };
        // In place at the key's rank while the table mirrors the list (#203);
        // a removal keeps the others' order.
        if let Some(marker) = expect_ref(receiver).cloned()
            && let Some(position) = self.synced_position(&marker, table, &stored, step)
        {
            let value = if kind.map {
                self.host
                    .collection_slice(&marker)
                    .and_then(|list| list.get(position + 1).cloned())
                    .unwrap_or(Value::Ref(None))
            } else {
                Value::Int(1)
            };
            if let Some(wanted) = matching {
                let matches = value == *wanted
                    || (*wanted != Value::Ref(None) && self.java_equals(wanted, &value)?);
                if !matches {
                    return Ok(Some(None));
                }
            }
            if let Some(list) = self.host.collection_vec_mut(&marker) {
                list.drain(position..position + step);
            }
            table.remove(&collection_item_marker(&stored));
            // The later entries moved up: rebuilt when next needed.
            table.positions = None;
            self.keep_synced(&marker, table, true);
            return Ok(Some(Some(value)));
        }
        let mut entries = self.collection_elements(receiver)?;
        let marker = collection_item_marker(&stored);
        let Some(index) = entries
            .chunks(step)
            .position(|chunk| collection_item_marker(&chunk[0]) == marker)
        else {
            return Ok(Some(None));
        };
        let value = if kind.map {
            entries[index * 2 + 1].clone()
        } else {
            Value::Int(1)
        };
        if let Some(wanted) = matching {
            let matches = value == *wanted
                || (*wanted != Value::Ref(None) && self.java_equals(wanted, &value)?);
            if !matches {
                return Ok(Some(None));
            }
        }
        entries.drain(index * step..index * step + step);
        self.host.replace_mutable_collection(receiver, entries);
        table.remove(&marker);
        Ok(Some(Some(value)))
    }

    /// `putMapEntries(source)`: pre-size, then `putVal` each entry in the
    /// source's order.
    fn put_all(
        &mut self,
        receiver: &Value,
        table: &mut HashTable,
        source: &Value,
    ) -> Result<(), NativeError> {
        let entries = self.collection_elements(source)?;
        table.presize(entries.len() / 2)?;
        // `putMapEntries` walks source.entrySet() through a fail-fast
        // iterator. A wrapper may delegate that iterator to this same map.
        // Keep its stamp so an access-order put of the first entry makes
        // the next next() throw, preserving the move already performed.
        let source_stamp = self.capture_mod_count(source);
        let aliases_receiver = expect_ref(receiver).is_some_and(|marker| {
            expect_ref(source)
                .is_some_and(|source| self.mod_count_root(source) == self.mod_count_root(marker))
        });
        for pair in entries.chunks(2) {
            if aliases_receiver {
                match self.capture_mod_count(source).verdict(source_stamp) {
                    ModVerdict::Same => {}
                    ModVerdict::Changed => return Err(concurrent_modification()),
                    ModVerdict::Unknown => {
                        self.count_and_taint_collection(
                            &MethodRef {
                                owner: "java/util/HashMap".into(),
                                name: "putAll".into(),
                                descriptor: "(Ljava/util/Map;)V".into(),
                            },
                            receiver,
                        )?;
                        return Ok(());
                    }
                }
            }
            let [key, value] = pair else { continue };
            if self
                .put_value(receiver, table, key, value.clone(), false)?
                .is_none()
            {
                // A key whose lookup is unknown: counted, and the pair kept,
                // never merged with an equal-looking key.
                self.host.unknown_operand_call(&MethodRef {
                    owner: "java/util/HashMap".into(),
                    name: "put".into(),
                    descriptor: "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;".into(),
                })?;
                let mut stored = self.collection_elements(receiver)?;
                stored.extend([key.clone(), value.clone()]);
                self.host.replace_mutable_collection(receiver, stored);
                table.tainted = true;
            }
        }
        Ok(())
    }

    /// `AbstractCollection.addAll(source)`: `add` each element in order.
    fn add_all(
        &mut self,
        receiver: &Value,
        table: &mut HashTable,
        source: &Value,
    ) -> Result<bool, NativeError> {
        let elements = self.collection_elements(source)?;
        let mut changed = false;
        for element in &elements {
            match self.set_add(receiver, table, element)? {
                Some(added) => changed |= added,
                None => {
                    // `add` whose lookup is unknown (an `equals` that cannot
                    // be answered): counted, and the element kept, never
                    // merged with an equal-looking one.
                    self.host.unknown_operand_call(&MethodRef {
                        owner: "java/util/HashSet".into(),
                        name: "add".into(),
                        descriptor: "(Ljava/lang/Object;)Z".into(),
                    })?;
                    let mut entries = self.collection_elements(receiver)?;
                    entries.push(element.clone());
                    self.host.replace_mutable_collection(receiver, entries);
                    table.tainted = true;
                    changed = true;
                }
            }
        }
        Ok(changed)
    }

    /// One member call on a hash collection. `Ok(None)` leaves it to the rest
    /// of the dispatch.
    fn hash_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        kind: TableKind,
        table: &mut HashTable,
        args: &mut [Value],
    ) -> Result<Option<Value>, NativeError> {
        let unknown = table.order_unknown();
        if unknown {
            self.host
                .mark_nondeterministic("java-random-hash-collection-order");
        }
        if unknown && !order_insensitive(&r.name) {
            return self.count_and_continue(r);
        }
        let boolean = |flag: bool| Some(Value::Int(i32::from(flag)));
        let desc = r.descriptor.as_str();
        match (kind.map, r.name.as_str(), &*args) {
            (true, "get", [key]) if desc == "(Ljava/lang/Object;)Ljava/lang/Object;" => {
                match self.get_node(table, key)? {
                    Lookup::Found(stored) => {
                        let value = self.value_of(receiver, table, &stored)?;
                        self.touch_access_order(receiver, kind, table, &stored)?;
                        Ok(Some(value))
                    }
                    Lookup::Absent => Ok(Some(Value::Ref(None))),
                    Lookup::Unknown => self.count_and_continue(r),
                }
            }
            (true, "getOrDefault", [key, default]) => {
                let default = default.clone();
                match self.get_node(table, key)? {
                    Lookup::Found(stored) => {
                        let value = self.value_of(receiver, table, &stored)?;
                        self.touch_access_order(receiver, kind, table, &stored)?;
                        Ok(Some(value))
                    }
                    Lookup::Absent => Ok(Some(default)),
                    Lookup::Unknown => self.count_and_continue(r),
                }
            }
            (true, "containsKey", [key]) | (false, "contains", [key])
                if desc == "(Ljava/lang/Object;)Z" =>
            {
                match self.get_node(table, key)? {
                    Lookup::Found(_) => Ok(boolean(true)),
                    Lookup::Absent => Ok(boolean(false)),
                    Lookup::Unknown => self.count_and_continue(r),
                }
            }
            (true, name @ ("put" | "putIfAbsent"), [key, value])
                if desc == "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;" =>
            {
                let (key, value) = (key.clone(), value.clone());
                match self.put_value(receiver, table, &key, value, name == "putIfAbsent")? {
                    Some(old) => Ok(Some(old)),
                    None => self.count_and_continue(r),
                }
            }
            (false, "add", [element]) if desc == "(Ljava/lang/Object;)Z" => {
                let element = element.clone();
                match self.set_add(receiver, table, &element)? {
                    Some(added) => Ok(boolean(added)),
                    None => self.count_and_continue(r),
                }
            }
            (_, "remove", [key])
                if desc == "(Ljava/lang/Object;)Ljava/lang/Object;"
                    || desc == "(Ljava/lang/Object;)Z" =>
            {
                let key = key.clone();
                match self.remove_node(receiver, kind, table, &key, None)? {
                    None => self.count_and_continue(r),
                    Some(removed) if kind.map => Ok(Some(removed.unwrap_or(Value::Ref(None)))),
                    Some(removed) => Ok(boolean(removed.is_some())),
                }
            }
            (true, "remove", [key, value]) if desc == "(Ljava/lang/Object;Ljava/lang/Object;)Z" => {
                let (key, value) = (key.clone(), value.clone());
                match self.remove_node(receiver, kind, table, &key, Some(&value))? {
                    None => self.count_and_continue(r),
                    Some(removed) => Ok(boolean(removed.is_some())),
                }
            }
            (true, "replace", [key, value])
                if desc == "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;" =>
            {
                let (key, value) = (key.clone(), value.clone());
                match self.get_node(table, &key)? {
                    Lookup::Absent => Ok(Some(Value::Ref(None))),
                    Lookup::Unknown => self.count_and_continue(r),
                    Lookup::Found(stored) => {
                        let old = self.set_stored_value(receiver, &stored, value)?;
                        self.touch_access_order(receiver, kind, table, &stored)?;
                        Ok(Some(old))
                    }
                }
            }
            (true, "replace", [key, expected, value]) => {
                let (key, expected, value) = (key.clone(), expected.clone(), value.clone());
                match self.get_node(table, &key)? {
                    Lookup::Absent => Ok(boolean(false)),
                    Lookup::Unknown => self.count_and_continue(r),
                    Lookup::Found(stored) => {
                        let entries = self.collection_elements(receiver)?;
                        let current = Self::stored_value(&entries, &stored);
                        // `(v = e.value) == oldValue || (v != null && v.equals(oldValue))`.
                        let matches = current == expected
                            || (current != Value::Ref(None)
                                && self.java_equals(&current, &expected)?);
                        if matches {
                            self.set_stored_value(receiver, &stored, value)?;
                            self.touch_access_order(receiver, kind, table, &stored)?;
                        }
                        Ok(boolean(matches))
                    }
                }
            }
            (true, "containsValue", [wanted]) => {
                let wanted = wanted.clone();
                if unknown && !self.pure_equality(&wanted) {
                    return self.count_and_continue(r);
                }
                let entries = self.collection_elements(receiver)?;
                for pair in entries.chunks(2) {
                    let Some(stored) = pair.get(1) else { continue };
                    if *stored == wanted
                        || (wanted != Value::Ref(None) && self.java_equals(&wanted, stored)?)
                    {
                        return Ok(boolean(true));
                    }
                }
                Ok(boolean(false))
            }
            (_, "clear", []) => {
                self.host.replace_mutable_collection(receiver, Vec::new());
                table.clear();
                Ok(Some(Value::Void))
            }
            (true, "putAll", [source]) => {
                let source = source.clone();
                if self.host_collection_kind(&source).is_none() {
                    return Ok(None);
                }
                self.put_all(receiver, table, &source)?;
                Ok(Some(Value::Void))
            }
            (false, "addAll", [source]) => {
                let source = source.clone();
                if self.host_collection_kind(&source).is_none() {
                    return Ok(None);
                }
                Ok(boolean(self.add_all(receiver, table, &source)?))
            }
            (_, "hashCode", []) => {
                if unknown {
                    return self.count_and_continue(r);
                }
                match self.java_hash(receiver)? {
                    Some(hash) => Ok(Some(Value::Int(hash))),
                    None => self.count_and_continue(r),
                }
            }
            // `containsAll`/`removeAll`/`retainAll`/`equals` (`hash_bulk.rs`).
            _ => self.hash_bulk_member(r, receiver, kind, table, args),
        }
    }

    /// Replace the value stored under the stored key `stored`, answering the
    /// previous one.
    pub(crate) fn set_stored_value(
        &mut self,
        receiver: &Value,
        stored: &Value,
        value: Value,
    ) -> Result<Value, NativeError> {
        let mut entries = self.collection_elements(receiver)?;
        let marker = collection_item_marker(stored);
        let Some(index) = entries
            .chunks(2)
            .position(|pair| collection_item_marker(&pair[0]) == marker)
        else {
            return Ok(Value::Ref(None));
        };
        let old = std::mem::replace(&mut entries[index * 2 + 1], value);
        self.host.replace_mutable_collection(receiver, entries);
        Ok(old)
    }
}

impl<H: Host> Runtime<'_, H> {
    /// The keys of a hash collection, sorted: what a structural change moves.
    fn key_signature(&self, value: &Value, kind: TableKind) -> Result<Vec<String>, NativeError> {
        let step = if kind.map { 2 } else { 1 };
        let mut keys: Vec<String> = runtime_collection_values(self.host, value)?
            .iter()
            .step_by(step)
            .map(collection_item_marker)
            .collect();
        keys.sort();
        Ok(keys)
    }

    /// `modCount != expectedModCount` for a hash collection (`mod_count.rs`);
    /// a key set that moved without it (a path the counter does not see)
    /// is a change too.
    fn hash_verdict(
        &self,
        receiver: &Value,
        marker: &str,
        kind: TableKind,
        expected: (ModStamp, &[String]),
    ) -> Result<ModVerdict, NativeError> {
        let verdict = self.mod_stamp(marker).verdict(expected.0);
        if verdict == ModVerdict::Same && self.key_signature(receiver, kind)? != expected.1 {
            return Ok(ModVerdict::Changed);
        }
        Ok(verdict)
    }

    #[inline(never)]
    fn dispatch_hash_remove_if(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        marker: &str,
        kind: TableKind,
        predicate: &Value,
    ) -> Result<Value, NativeError> {
        if *predicate == Value::Ref(None) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        if !self
            .host
            .take_hash_table(marker)
            .map(|table| {
                let known =
                    table.len() <= 1 || (!table.order_unknown() && !table.lookups_unknown());
                self.host.store_hash_table(marker, table);
                known
            })
            .unwrap_or(false)
        {
            return self.count_and_taint_collection(r, receiver);
        }
        self.hash_remove_if(receiver, marker, kind, predicate, r)
    }

    #[inline(never)]
    fn dispatch_hash_replace_all(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        marker: &str,
        function: &Value,
    ) -> Result<Value, NativeError> {
        if *function == Value::Ref(None) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        let unknown = self.host.take_hash_table(marker).map(|table| {
            let unknown = table.order_unknown();
            if unknown {
                self.host
                    .mark_nondeterministic("java-random-hash-collection-order");
            }
            self.host.store_hash_table(marker, table);
            unknown
        });
        if unknown == Some(true) {
            return self.count_and_taint_collection(r, receiver);
        }
        // `hash_bulk.rs`.
        self.hash_replace_all(r, receiver, marker, function)
    }

    /// `Collection.removeIf` on a `HashSet`/`LinkedHashSet` (neither
    /// overrides it): the iterator walks the set, and `it.remove()` runs
    /// `removeNode(hash, key)`, which searches the bin again, calling
    /// `key.equals(k)` on every earlier node of equal hash. A predicate that
    /// changes the set makes the next `next()` (or `remove()`) throw
    /// `ConcurrentModificationException`.
    fn hash_remove_if(
        &mut self,
        receiver: &Value,
        marker: &str,
        kind: TableKind,
        predicate: &Value,
        counted: &MethodRef,
    ) -> Result<Value, NativeError> {
        if *predicate == Value::Ref(None) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        // A map's key set walks the keys (`step`: its list holds key, value pairs).
        let step = if kind.map { 2 } else { 1 };
        let elements: Vec<Value> = self
            .collection_elements(receiver)?
            .into_iter()
            .step_by(step)
            .collect();
        let mut expected = self.mod_stamp(marker);
        let mut signature = self.key_signature(receiver, kind)?;
        let mut removed = false;
        for (index, element) in elements.iter().enumerate() {
            // `each.next()` (after the first) checks `modCount`.
            if index > 0 {
                match self.hash_verdict(receiver, marker, kind, (expected, &signature))? {
                    ModVerdict::Same => {}
                    ModVerdict::Changed => return Err(concurrent_modification()),
                    ModVerdict::Unknown => {
                        // Mark the table as unknown since we may have removed entries already.
                        if removed {
                            let mut table = self.take_table(marker, kind);
                            table.tainted = true;
                            self.host.store_hash_table(marker, table);
                        }
                        return self.count_and_taint_collection(counted, receiver);
                    }
                }
            }
            let holds = match self.run_checked_callback(
                "java/util/function/Predicate",
                "test",
                "(Ljava/lang/Object;)Z",
                predicate,
                std::slice::from_ref(element),
            )? {
                crate::runtime::map_compute::CallbackOutcome::Exact(answer) => {
                    matches!(answer, Value::Int(flag) if flag != 0)
                }
                crate::runtime::map_compute::CallbackOutcome::Counted => {
                    // Mark the table as unknown since we may have removed entries already.
                    if removed {
                        let mut table = self.take_table(marker, kind);
                        table.tainted = true;
                        self.host.store_hash_table(marker, table);
                    }
                    return self.count_and_taint_collection(counted, receiver);
                }
            };
            if !holds {
                continue;
            }
            // `each.remove()`: the check, then the re-walk.
            self.resync_hash_table(receiver)?;
            match self.hash_verdict(receiver, marker, kind, (expected, &signature))? {
                ModVerdict::Same => {}
                ModVerdict::Changed => return Err(concurrent_modification()),
                ModVerdict::Unknown => {
                    // Mark the table as unknown since we may have removed entries already.
                    if removed {
                        let mut table = self.take_table(marker, kind);
                        table.tainted = true;
                        self.host.store_hash_table(marker, table);
                    }
                    return self.count_and_taint_collection(counted, receiver);
                }
            }
            let mut table = self.take_table(marker, kind);
            let node = match self.remove_node_walk(&table, element) {
                Ok(Some(node)) => node,
                Ok(None) => {
                    // Mark the table as unknown since we may have removed entries already.
                    table.tainted = true;
                    self.host.store_hash_table(marker, table);
                    return self.count_and_taint_collection(counted, receiver);
                }
                Err(error) => {
                    // Mark the table as unknown since we may have removed entries already.
                    table.tainted = true;
                    self.host.store_hash_table(marker, table);
                    return Err(error);
                }
            };
            table.remove(&node);
            self.host.store_hash_table(marker, table);
            if kind.map {
                // The live entry nodes keep what the removed one held (`host_map_entry.rs`).
                self.host.entries_before_call(
                    marker,
                    "iterator_remove",
                    std::slice::from_ref(element),
                );
            }
            let kept: Vec<Value> = self
                .collection_elements(receiver)?
                .chunks(step)
                .filter(|chunk| collection_item_marker(&chunk[0]) != node)
                .flatten()
                .cloned()
                .collect();
            self.host.replace_mutable_collection(receiver, kept);
            // `removeNode` bumps `modCount`; the iterator takes it.
            self.bump_mod_count(marker, false);
            if kind.map {
                self.host.entries_after_call(marker);
                // A `keySet()`/`values()`/`entrySet()` kept from the map follows it, as the
                // JDK's views do, so the predicate reads the key set as it now is.
                self.refresh_map_views(marker);
            }
            expected = self.mod_stamp(marker);
            signature = self.key_signature(receiver, kind)?;
            removed = true;
        }
        Ok(Value::Int(i32::from(removed)))
    }

    /// `HashMap.forEach`/`HashSet.forEach` (and the linked ones): every
    /// entry in order, then `ConcurrentModificationException` if a callback
    /// changed the collection. The JDK keeps walking the live table after a
    /// change, which this does not model: a change is counted.
    fn hash_for_each(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        kind: TableKind,
        callback: &Value,
    ) -> Result<Value, NativeError> {
        let marker = expect_ref(receiver).cloned().unwrap_or_default();
        let before = (self.mod_stamp(&marker), self.key_signature(receiver, kind)?);
        let step = if kind.map { 2 } else { 1 };
        let mut counted = false;

        // LinkedHashMap's forEach follows the live linked list. An access-order
        // callback can therefore move a later node behind the current node,
        // and that node is still visited before the final modCount check.
        let access_order = self
            .host
            .take_hash_table(&marker)
            .map(|table| {
                let access_order = table.access_order;
                self.host.store_hash_table(&marker, table);
                access_order
            })
            .unwrap_or(false);
        if access_order && kind.map {
            let mut current: Option<Value> = None;
            loop {
                let live = self.collection_elements(receiver)?;
                let keys: Vec<Value> = live
                    .chunks(2)
                    .filter_map(|pair| pair.first().cloned())
                    .collect();
                let next = match &current {
                    None => keys.first().cloned(),
                    Some(key) => keys
                        .iter()
                        .position(|candidate| candidate == key)
                        .and_then(|index| keys.get(index + 1).cloned()),
                };
                let Some(key) = next else { break };
                let entries = self.collection_elements(receiver)?;
                let value = Self::stored_value(&entries, &key);
                self.run_functional(
                    (
                        "java/util/function/BiConsumer",
                        "accept",
                        "(Ljava/lang/Object;Ljava/lang/Object;)V",
                    ),
                    callback,
                    &[key.clone(), value],
                )?;
                if self.key_signature(receiver, kind)? != before.1 {
                    self.host.unknown_operand_call(r)?;
                    counted = true;
                    break;
                }
                current = Some(key);
            }
            return match self.hash_verdict(receiver, &marker, kind, (before.0, &before.1)) {
                Ok(ModVerdict::Same) if !counted => Ok(Value::Void),
                Ok(ModVerdict::Changed) if !counted => Err(concurrent_modification()),
                Ok(_) => Ok(Value::Void),
                Err(error) => Err(error),
            };
        }

        let entries = self.collection_elements(receiver)?;
        for chunk in entries.chunks(step) {
            if kind.map {
                let [key, value] = chunk else { continue };
                self.run_functional(
                    (
                        "java/util/function/BiConsumer",
                        "accept",
                        "(Ljava/lang/Object;Ljava/lang/Object;)V",
                    ),
                    callback,
                    &[key.clone(), value.clone()],
                )?;
            } else {
                self.run_functional(
                    (
                        "java/util/function/Consumer",
                        "accept",
                        "(Ljava/lang/Object;)V",
                    ),
                    callback,
                    &[chunk[0].clone()],
                )?;
            }
            // The JDK walks the live table (or linked list) after a change,
            // even after the last entry (a key added behind it is visited):
            // not modelled, so any change is counted.
            if !counted
                && self.hash_verdict(receiver, &marker, kind, (before.0, &before.1))?
                    != ModVerdict::Same
            {
                self.host.unknown_operand_call(r)?;
                counted = true;
            }
        }
        match self.hash_verdict(receiver, &marker, kind, (before.0, &before.1))? {
            ModVerdict::Same => Ok(Value::Void),
            ModVerdict::Changed => Err(concurrent_modification()),
            // Counted above.
            ModVerdict::Unknown => Ok(Value::Void),
        }
    }
}

fn concurrent_modification() -> NativeError {
    NativeError::UncaughtException {
        class: "java/util/ConcurrentModificationException".into(),
        message: None,
        frame: None,
    }
}

/// `ConcurrentModificationException` (`true`) or `NullPointerException`.
fn concurrent_modification_or_npe(cme: bool) -> NativeError {
    NativeError::UncaughtException {
        class: if cme {
            "java/util/ConcurrentModificationException"
        } else {
            "java/lang/NullPointerException"
        }
        .into(),
        message: None,
        frame: None,
    }
}

/// Whether two equal host values of `kind` always have equal Java hashes, whatever they hold:
/// values (types, tokens, reflective members, ids and keys, `UUID`, `Duration`...) whose
/// `equals` and `hashCode` read the same fields of the same consistent types. A kind that can
/// hold arbitrary objects (a collection, an entry, an `Optional`, a pair, a Gson element, a jar
/// or game object) is not: an equal one may hash differently in Java (#221 review 5, B9).
fn keeps_hash_contract(kind: crate::runtime::host_ref::HostKind) -> bool {
    use crate::runtime::host_ref::HostKind as K;
    matches!(
        kind,
        K::Path
            | K::FmlPath
            | K::Identifier
            | K::ResourceKey
            | K::TagKey
            | K::BlockItemId
            | K::MethodType
            | K::ReflectField
            | K::ReflectMethod
            | K::ReflectConstructor
            | K::Class
            | K::ReflectType
            | K::AnnotatedType
            | K::GsonType
            | K::TypeToken
            | K::GsonTypeToken
            | K::Collector
            | K::Uuid
            | K::Duration
            | K::Uri
            | K::Locale
            | K::TimeUnit
            | K::CodingErrorAction
            | K::UnicodeBlock
            | K::ArtifactVersion
            | K::WorldVersion
            | K::StackTraceElement
            | K::Module
    )
}

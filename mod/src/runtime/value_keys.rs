//! Key lookups by value on the maps and sets that are no `HashMap`:
//! `ConcurrentHashMap` (and `Properties`), `Hashtable`, `WeakHashMap`,
//! `CopyOnWriteArraySet`, and `Collections.newSetFromMap` over them and over
//! a `HashMap`.
//!
//! The host finds a key by its marker, which for a record, a jar class with
//! its own `equals`, a `new UUID(..)`, a list or a `Map.entry` names the one
//! object: an equal key was silently not found. The members that look a key
//! up are answered here for such keys, with `hashCode` and `equals` run as
//! the JDK runs them (read off JDK 25 runs):
//!
//! - `ConcurrentHashMap` and `WeakHashMap` ask `key.equals(stored)`,
//!   `Hashtable` asks `stored.equals(key)` (even for the very same object),
//!   each only for a stored key of the same hash;
//! - `CopyOnWriteArraySet` calls no `hashCode` and asks
//!   `key.equals(element)` element by element;
//! - `WeakHashMap` inherits `Map`'s two-step `putIfAbsent`, `replace` and
//!   `remove(key, value)`, which look the key up twice;
//! - `ConcurrentHashMap.putIfAbsent`/`computeIfAbsent` ask a bin's first
//!   node twice.
//!
//! The stored hash is the one the key had when it was put, kept in a
//! [`HashTable`] used as an index only: the host's list, and so the order
//! these collections iterate in, is left as it was. A key that another path
//! put into the list (a method reference, `Collections.addAll`) is hashed at
//! the next lookup when its hash runs unseen and cannot change, and is found
//! as the same object otherwise. Strings, boxes, enum constants and objects
//! that keep `Object`'s members come here only for a collection that already
//! has an index, to keep it in step.
//!
//! Counted instead of answered: two stored keys of one hash whose `equals`
//! is jar code (which runs first depends on the bin), a key whose stored hash
//! is not known, and a bulk call whose `equals` order follows an iteration
//! order these collections do not have.

use super::*;
use hash_collections::{Lookup, TableKind};
use hash_table::HashTable;
use object_methods::{CollectionKind, Equality, identical};

/// How a collection that is no `HashMap` compares keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyRule {
    /// `ConcurrentHashMap`, and `Properties`, which delegates to one.
    Concurrent,
    Hashtable,
    Weak,
    /// `CopyOnWriteArraySet`.
    Array,
}

/// Where a call's keys are.
#[derive(Clone, Debug)]
struct Target {
    /// The collection whose host list holds the keys.
    list: Value,
    marker: String,
    /// The list's shape: a map's (keys and values) or a set's.
    kind: TableKind,
    /// `None`: a set over a `HashMap`, whose own table answers.
    rule: Option<KeyRule>,
    /// The call is a set's (`add`, `contains`), whatever holds the keys.
    set: bool,
}

/// How deep a key's elements are looked through for jar code.
const MAX_KEY_DEPTH: usize = 4;
/// How many superclasses a key's fields are collected from.
const MAX_CLASS_DEPTH: usize = 16;
const ACC_FINAL: u16 = 0x10;

const TRUE: Value = Value::Boxed(Boxed::Boolean(true));

fn null_pointer(message: Option<&str>) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: message.map(str::to_owned),
        frame: None,
    }
}

fn null_key_hash() -> NativeError {
    null_pointer(Some(
        "Cannot invoke \"Object.hashCode()\" because \"key\" is null",
    ))
}

/// The `NullPointerException` a `ConcurrentHashMap` or `Hashtable` member
/// throws for a `null` key or value.
fn rejected_null(rule: KeyRule, name: &str, args: &[Value]) -> Option<NativeError> {
    let null = |index: usize| args.get(index) == Some(&Value::Ref(None));
    let table = rule == KeyRule::Hashtable;
    let key = || {
        if table {
            null_key_hash()
        } else {
            null_pointer(None)
        }
    };
    match (name, args.len()) {
        ("get" | "containsKey", 1) | ("remove", 1) | ("getOrDefault", 2) => {
            null(0).then(null_key_hash)
        }
        ("containsValue" | "contains", 1) => null(0).then(|| null_pointer(None)),
        ("put" | "putIfAbsent" | "replace", 2) => {
            if null(1) {
                Some(null_pointer(None))
            } else {
                null(0).then(key)
            }
        }
        ("remove", 2) => match (null(0), null(1)) {
            (_, true) if table => Some(null_pointer(None)),
            (true, _) => Some(key()),
            _ => None,
        },
        ("replace", 3) => {
            if null(1) || null(2) {
                Some(null_pointer(None))
            } else {
                null(0).then(key)
            }
        }
        _ => None,
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Whether an equal key of `value` may be another object with another
    /// marker, or its `hashCode`/`equals` are jar code a lookup runs. A
    /// `Path`, an identifier or an `Optional` of a string is one marker per
    /// value, which the host finds as before.
    fn value_key(&self, value: &Value) -> bool {
        match self.equality_of(value) {
            Equality::Null | Equality::Platform | Equality::Identity => false,
            Equality::Jar { .. } => true,
            Equality::Host => {
                if crate::runtime::host_jdk_value::uuid_bits_of(value).is_some()
                    || crate::runtime::host_jdk_value::is_uuid_object(value)
                    || self.host_collection_kind(value).is_some()
                    || object_methods::is_map_entry(value)
                    || self.jar_server_value_key(value).is_some()
                {
                    return true;
                }
                // An object the jar made of a JDK class (`BigDecimal`), unless
                // Java 25's class keeps `Object.equals`.
                crate::runtime::jar_object::object_key(value).is_some()
                    && self.jdk_base_class(value).is_none_or(|class| {
                        crate::runtime::jdk_object_methods::overrides(
                            &class,
                            crate::runtime::jdk_object_methods::Member::Equals,
                        ) != Some(false)
                    })
            }
        }
    }

    /// Whether an element of the set `set` is found by value.
    pub(crate) fn holds_value_keys(&self, set: &Value) -> bool {
        self.collection_elements(set)
            .is_ok_and(|elements| elements.iter().any(|element| self.value_key(element)))
    }

    /// Whether `value`'s `equals` and `hashCode` can run at any time and in
    /// any order without being seen: no jar code, or jar code that only reads
    /// its fields and calls the JDK's value methods on them.
    fn silent_key(&self, value: &Value, depth: usize) -> bool {
        match self.equality_of(value) {
            Equality::Null | Equality::Platform | Equality::Identity => true,
            Equality::Jar { .. } => self.pure_equality(value) || self.silent_object(value, depth),
            Equality::Host => {
                if self.pure_equality(value) {
                    return true;
                }
                let elements = if object_methods::is_map_entry(value) {
                    self.host
                        .map_entry_parts(value)
                        .map(|(key, entry)| vec![key, entry])
                } else if self.host_collection_kind(value).is_some() {
                    self.collection_elements(value).ok()
                } else {
                    return true;
                };
                depth < MAX_KEY_DEPTH
                    && elements.is_some_and(|elements| {
                        elements
                            .iter()
                            .all(|element| self.silent_key(element, depth + 1))
                    })
            }
        }
    }

    fn all_silent(&self, values: &[Value]) -> bool {
        values.iter().all(|value| self.silent_key(value, 0))
    }

    /// The instance fields of the jar class `class` and its jar superclasses,
    /// with their access flags. `None` when a superclass is not the jar's.
    fn instance_fields(&self, class: &str) -> Option<Vec<(MethodRef, u16)>> {
        let mut fields = Vec::new();
        let mut current = class.to_owned();
        for _ in 0..MAX_CLASS_DEPTH {
            let file = self.class(&current)?;
            for field in file.fields.iter().filter(|field| !field.is_static()) {
                let field_ref = MethodRef {
                    owner: current.clone(),
                    name: field.name.to_string(),
                    descriptor: field.descriptor.to_string(),
                };
                fields.push((field_ref, field.access));
            }
            if matches!(
                file.super_name.as_str(),
                "" | "java/lang/Object" | "java/lang/Record"
            ) {
                return Some(fields);
            }
            current = file.super_name.clone();
        }
        None
    }

    /// [`Self::silent_key`] for an object of a jar class.
    fn silent_object(&self, value: &Value, depth: usize) -> bool {
        if depth >= MAX_KEY_DEPTH {
            return false;
        }
        let (Some(class), Equality::Jar { equals, hash_code }) = (
            self.interpreted_object_class(value),
            self.equality_of(value),
        ) else {
            return false;
        };
        let members = [
            (equals, "equals", object_methods::EQUALS),
            (hash_code, "hashCode", object_methods::HASH_CODE),
        ];
        members.iter().all(|(owner, name, descriptor)| {
            owner
                .as_ref()
                .is_none_or(|owner| self.silent_method(&class, owner, name, descriptor, 0))
        }) && self.instance_fields(&class).is_some_and(|fields| {
            fields
                .iter()
                .all(|(field, _)| self.silent_key(&self.record_field(value, field), depth + 1))
        })
    }

    /// Whether the method `name` of the jar class `owner`, run on an object
    /// of class `class`, writes nothing and calls only methods that do the
    /// same.
    fn silent_method(
        &self,
        class: &str,
        owner: &str,
        name: &str,
        descriptor: &str,
        depth: usize,
    ) -> bool {
        let Some(file) = self.class(owner) else {
            return false;
        };
        if object_methods::generated_record_site(file, name, descriptor).is_some() {
            return true;
        }
        let Some(code) = file
            .method(name, descriptor)
            .and_then(|method| method.code.as_ref())
        else {
            return false;
        };
        let (mut casts, mut tests, mut stores, mut arrays) = (false, false, false, false);
        let mut pc = 0;
        while pc < code.len() {
            let Some(length) = crate::runtime::reference_identity::instruction_length(code, pc) else {
                return false;
            };
            let index = || Some(u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]));
            match code[pc] {
                // Constants, locals, the stack, arithmetic, branches,
                // returns, `anewarray`, `arraylength`, `wide`.
                0x00..=0x2d
                | 0x36..=0x4e
                | 0x57..=0xa7
                | 0xaa..=0xb1
                | 0xbd
                | 0xbe
                | 0xc4
                | 0xc6..=0xc8 => {}
                // `aastore`: only into the array a varargs call takes.
                0x53 => stores = true,
                0xb4 => {
                    let Some(field) = index().and_then(|at| file.field_ref(at).ok()) else {
                        return false;
                    };
                    arrays |= field.descriptor.starts_with('[');
                }
                0xc0 => casts = true,
                0xc1 => tests = true,
                0xb6..=0xb9 => {
                    let Some(call) = index().and_then(|at| file.method_ref(at).ok()) else {
                        return false;
                    };
                    tests |= call.name == "getClass";
                    if quiet_jdk_call(&call.owner, &call.name) {
                        pc += length;
                        continue;
                    }
                    // The object's own getters and `super` calls.
                    let from = if code[pc] == 0xb6 && self.class_is_instance(class, &call.owner) {
                        class
                    } else {
                        call.owner.as_str()
                    };
                    let silent = depth < MAX_KEY_DEPTH
                        && matches!(code[pc], 0xb6 | 0xb7)
                        && matches!(
                            self.member_owner(from, &call.name, &call.descriptor),
                            Some((next, true))
                                if self.silent_method(
                                    class,
                                    &next,
                                    &call.name,
                                    &call.descriptor,
                                    depth + 1,
                                )
                        );
                    if !silent {
                        return false;
                    }
                }
                _ => return false,
            }
            pc += length;
        }
        // A cast no test guards can throw for another class's object, which
        // shows the order of the comparisons.
        (!casts || tests) && !(stores && arrays)
    }

    /// Whether `value`'s hash is the same whenever it is asked: silent, and
    /// held in nothing that changes.
    fn stable_state(&self, value: &Value, depth: usize) -> bool {
        match self.equality_of(value) {
            Equality::Null | Equality::Platform | Equality::Identity => true,
            Equality::Jar { .. } => {
                if self.pure_equality(value) {
                    return true;
                }
                if depth >= MAX_KEY_DEPTH || !self.silent_key(value, depth) {
                    return false;
                }
                self.interpreted_object_class(value)
                    .and_then(|class| self.instance_fields(&class))
                    .is_some_and(|fields| {
                        fields.iter().all(|(field, access)| {
                            access & ACC_FINAL != 0
                                && self.stable_state(&self.record_field(value, field), depth + 1)
                        })
                    })
            }
            Equality::Host => {
                crate::runtime::host_jdk_value::is_uuid_object(value)
                    || crate::runtime::host_jdk_value::uuid_bits_of(value).is_some()
                    || self.pure_equality(value)
                    || depth < MAX_KEY_DEPTH
                        && self.host_collection_class(value).is_some_and(|class| {
                            class.starts_with("java/util/ImmutableCollections$")
                        })
                        && self.collection_elements(value).is_ok_and(|elements| {
                            elements
                                .iter()
                                .all(|element| self.stable_state(element, depth + 1))
                        })
            }
        }
    }

    /// The hash of a key that reached the collection by a path that did not
    /// ask for it, where asking now is unseen and cannot have changed.
    fn settled_hash(&mut self, value: &Value) -> Result<Option<i32>, NativeError> {
        if matches!(self.equality_of(value), Equality::Identity) || !self.stable_state(value, 0) {
            return Ok(None);
        }
        self.java_hash(value)
    }

    /// Whether the jar class of `key` keeps `Object.hashCode` under its own
    /// `equals`: another object's identity hash never matches.
    fn own_identity_hash(&self, key: &Value) -> bool {
        matches!(
            self.equality_of(key),
            Equality::Jar {
                hash_code: None,
                ..
            }
        )
    }

    /// [`Self::table_lookup`] in the index of a collection that is no
    /// `HashMap`, for a key of hash `hash`.
    pub(crate) fn value_table_lookup(
        &mut self,
        table: &HashTable,
        rule: KeyRule,
        key: &Value,
        hash: i32,
        reading: bool,
    ) -> Result<Lookup, NativeError> {
        // The very object under this hash, where no comparison can be seen:
        // found without asking the rest of its bin.
        let marker = collection_item_marker(key);
        if table.stored_hash(&marker) == Some(hash_table::spread(hash))
            && !matches!(self.equality_of(key), Equality::Jar { .. })
            && self.host_collection_kind(key).is_none()
        {
            return Ok(Lookup::Found(key.clone()));
        }
        let candidates = table.candidates(hash);
        if candidates.len() > 1 && !(self.silent_key(key, 0) && self.all_silent(&candidates)) {
            return Ok(Lookup::Unknown);
        }
        // The very object, put by a path that asked for no hash: the JDK
        // hashed it then, and only a change since would hide it.
        if let Some(stored) = table.unplaced.get(&marker).cloned()
            && identical(&stored, key)
        {
            if !candidates.is_empty() && !(self.silent_key(key, 0) && self.all_silent(&candidates))
            {
                return Ok(Lookup::Unknown);
            }
            if rule == KeyRule::Hashtable && !self.java_equals(&stored, key)? {
                return Ok(Lookup::Unknown);
            }
            return Ok(Lookup::Found(stored));
        }
        let null = Value::Ref(None);
        for stored in candidates {
            // A `null` key (a `WeakHashMap`'s) is only ever itself.
            if *key == null || stored == null {
                if *key == stored {
                    return Ok(Lookup::Found(stored));
                }
                continue;
            }
            let found = if rule == KeyRule::Hashtable {
                self.java_equals(&stored, key)?
            } else {
                identical(&stored, key) || self.java_equals(key, &stored)?
            };
            if found {
                return Ok(Lookup::Found(stored));
            }
        }
        // Keys of unknown stored hash: unknown where one could be this key.
        for stored in table.unplaced.values().cloned().collect::<Vec<_>>() {
            if matches!(self.equality_of(&stored), Equality::Identity)
                || self.own_identity_hash(&stored)
            {
                continue;
            }
            if !(self.silent_key(key, 0) && self.silent_key(&stored, 0))
                || self.objects_equals(key, &stored)?
            {
                return Ok(Lookup::Unknown);
            }
        }
        // The same object under another stored hash (mutated after it was
        // put): the JDK misses it, an insertion would need a second node for
        // one marker.
        if !reading && table.contains(&marker) {
            return Ok(Lookup::Unknown);
        }
        Ok(Lookup::Absent)
    }

    /// The collection the members of `value` look keys up in, when it is one
    /// this module answers for.
    fn value_target(&mut self, value: &Value) -> Option<Target> {
        let set = self.host.is_set_from_map(value);
        let list = if set {
            self.host.set_from_map_source(value)?
        } else {
            value.clone()
        };
        let marker = expect_ref(&list)?.clone();
        if let Some(kind) = self.hash_table_kind(&list) {
            // A `HashMap` or `HashSet` has its own path; a set over a map
            // uses the map's.
            return (set && kind.map).then_some(Target {
                list,
                marker,
                kind,
                rule: None,
                set,
            });
        }
        let rule = match self.host_collection_class(&list)?.as_str() {
            "java/util/concurrent/ConcurrentHashMap" | "java/util/Properties" => {
                KeyRule::Concurrent
            }
            "java/util/Hashtable" => KeyRule::Hashtable,
            "java/util/WeakHashMap" => KeyRule::Weak,
            "java/util/concurrent/CopyOnWriteArraySet" => KeyRule::Array,
            _ => return None,
        };
        if self.host.is_view_copy(&marker) || !self.host.has_mutable_collection(&marker) {
            return None;
        }
        let array = rule == KeyRule::Array;
        Some(Target {
            list,
            marker,
            kind: TableKind {
                map: !array,
                linked: true,
            },
            rule: Some(rule),
            set: set || array,
        })
    }

    /// The table of `target`, in step with its list.
    fn open_keys(&mut self, target: &Target) -> Result<HashTable, NativeError> {
        let Some(rule) = target.rule else {
            self.resync_hash_table(&target.list)?;
            return Ok(self.take_table(&target.marker, target.kind));
        };
        let old = self.host.take_hash_table(&target.marker);
        let generation = self.host.collection_generation(&target.marker);
        if let Some(table) = &old
            && table.foreign.is_some()
            && generation.is_some()
            && table.synced == generation
        {
            return Ok(old.unwrap_or_else(|| HashTable::new(None, 0.75)));
        }
        let mut table = key_table(Some(rule));
        // `CopyOnWriteArraySet` keeps no hashes.
        if rule != KeyRule::Array {
            // A key that left the list and came back was hashed again.
            let stayed = self.host.stayed_collection_keys(&target.marker);
            let entries = self.collection_elements(&target.list)?;
            for key in entries.iter().step_by(2) {
                let marker = collection_item_marker(key);
                let kept = old.as_ref().filter(|old| {
                    old.contains(&marker)
                        && stayed.as_ref().is_none_or(|keys| keys.contains(&marker))
                });
                let hash = match kept.and_then(|old| old.stored_hash(&marker)) {
                    // Stored spread, which is its own inverse.
                    Some(spread) => Some(hash_table::spread(spread)),
                    None => self.settled_hash(key)?,
                };
                table.insert(key, hash)?;
            }
            self.host.index_collection_keys(&target.marker, 2);
        }
        table.synced = generation;
        Ok(table)
    }

    /// Where `key` is in a collection that is no `HashMap`, and the hash it
    /// was looked up by.
    fn value_find(
        &mut self,
        target: &Target,
        table: &HashTable,
        key: &Value,
        reading: bool,
    ) -> Result<(Lookup, Option<i32>), NativeError> {
        let rule = target.rule.unwrap_or(KeyRule::Concurrent);
        let marker = collection_item_marker(key);
        let jar = matches!(self.equality_of(key), Equality::Jar { .. });
        // The same marker is the same value (a `Path`, a game handle): no
        // jar code to run, unless the key can change under its marker.
        let same_marker = !jar && self.host_collection_kind(key).is_none();
        if rule == KeyRule::Array {
            let elements = self.collection_elements(&target.list)?;
            let null = Value::Ref(None);
            for stored in &elements {
                let found = if *key == null {
                    *stored == null
                } else {
                    self.java_equals(key, stored)?
                };
                if found {
                    return Ok((Lookup::Found(stored.clone()), None));
                }
            }
            let held = same_marker
                && elements
                    .iter()
                    .any(|stored| collection_item_marker(stored) == marker);
            return Ok(if held {
                (Lookup::Found(key.clone()), None)
            } else {
                (Lookup::Absent, None)
            });
        }
        if same_marker && table.contains(&marker) {
            let hash = table.stored_hash(&marker).map(hash_table::spread);
            return Ok((Lookup::Found(key.clone()), hash));
        }
        if self.identity_hashed(key)? {
            return Ok((self.identity_node(target, key)?, None));
        }
        let hash = self.java_hash(key)?;
        // A host value of no known hash is found as the same object.
        if hash.is_none()
            && rule != KeyRule::Hashtable
            && table.contains(&marker)
            && self.host_collection_kind(key).is_none()
        {
            return Ok((Lookup::Found(key.clone()), None));
        }
        let found = if reading {
            self.table_lookup_read(table, key, hash)?
        } else {
            self.table_lookup(table, key, hash)?
        };
        Ok((found, hash))
    }

    /// A lookup by `target`'s own members. `None` when unknown.
    fn target_find(
        &mut self,
        target: &Target,
        table: &HashTable,
        key: &Value,
    ) -> Result<Option<Option<Value>>, NativeError> {
        let found = if self.list_answers(target, table, key)? {
            self.identity_node(target, key)?
        } else if target.rule.is_none() {
            self.get_node(table, key)?
        } else {
            self.value_find(target, table, key, true)?.0
        };
        Ok(match found {
            Lookup::Found(stored) => Some(Some(stored)),
            Lookup::Absent => Some(None),
            Lookup::Unknown => None,
        })
    }

    /// Where the node `stored` starts in the host's list. An index keeps
    /// every key's position, so a large map is not searched per call.
    fn entry_position(
        &self,
        target: &Target,
        table: &mut HashTable,
        stored: &Value,
    ) -> Option<usize> {
        let step = if target.kind.map { 2 } else { 1 };
        let list = self.host.collection_slice(&target.marker)?;
        let marker = collection_item_marker(stored);
        if !matches!(target.rule, None | Some(KeyRule::Array)) {
            let positions = table.positions.get_or_insert_with(|| {
                list.iter()
                    .step_by(step)
                    .enumerate()
                    .map(|(index, key)| (collection_item_marker(key), index))
                    .collect()
            });
            return positions.get(&marker).map(|index| index * step);
        }
        list.iter()
            .step_by(step)
            .position(|key| key == stored || collection_item_marker(key) == marker)
            .map(|index| index * step)
    }

    fn entry_value(&self, target: &Target, table: &mut HashTable, stored: &Value) -> Value {
        self.entry_position(target, table, stored)
            .and_then(|at| self.host.collection_slice(&target.marker)?.get(at + 1))
            .cloned()
            .unwrap_or(Value::Ref(None))
    }

    fn set_entry_value(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        stored: &Value,
        value: Value,
    ) {
        let Some(at) = self.entry_position(target, table, stored) else {
            return;
        };
        if let Some(list) = self.host.collection_vec_mut(&target.marker) {
            list[at + 1] = value;
        }
        self.keys_synced(target, table);
    }

    fn push_entry(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        key: &Value,
        hash: Option<i32>,
        value: Option<Value>,
    ) -> Result<(), NativeError> {
        if target.rule != Some(KeyRule::Array) {
            table.insert(key, hash)?;
        }
        let step = 1 + usize::from(value.is_some());
        if let Some(list) = self.host.collection_vec_mut(&target.marker) {
            if let Some(positions) = &mut table.positions {
                positions.insert(collection_item_marker(key), list.len() / step);
            }
            list.push(key.clone());
            list.extend(value);
        }
        self.keys_synced(target, table);
        Ok(())
    }

    fn drop_entry(&mut self, target: &Target, table: &mut HashTable, stored: &Value) {
        let Some(at) = self.entry_position(target, table, stored) else {
            return;
        };
        let step = if target.kind.map { 2 } else { 1 };
        if let Some(list) = self.host.collection_vec_mut(&target.marker) {
            list.drain(at..at + step);
        }
        let marker = collection_item_marker(stored);
        table.remove(&marker);
        if let Some(positions) = &mut table.positions {
            positions.remove(&marker);
            for index in positions.values_mut() {
                if *index > at / step {
                    *index -= 1;
                }
            }
        }
        self.keys_synced(target, table);
    }

    /// The list and the table changed together.
    fn keys_synced(&mut self, target: &Target, table: &mut HashTable) {
        self.keep_synced(&target.marker, table, true);
        if !matches!(target.rule, None | Some(KeyRule::Array)) {
            self.host
                .index_collection_keys(&target.marker, if target.kind.map { 2 } else { 1 });
        }
    }

    /// `put`/`putIfAbsent`: the previous value. `None` when unknown.
    fn target_put(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        key: &Value,
        value: Value,
        only_if_absent: bool,
    ) -> Result<Option<Value>, NativeError> {
        let by_list = self.list_answers(target, table, key)?;
        let rule = match target.rule {
            Some(rule) => rule,
            None if by_list => KeyRule::Concurrent,
            None => return self.put_value(&target.list, table, key, value, only_if_absent),
        };
        // `Map.putIfAbsent`, which `WeakHashMap` inherits: `get`, then `put`.
        let twice = only_if_absent && rule == KeyRule::Weak && !self.silent_key(key, 0);
        let (mut found, hash) = if by_list {
            (self.identity_node(target, key)?, self.java_hash(key)?)
        } else {
            self.value_find(target, table, key, false)?
        };
        if twice {
            let absent = match &found {
                Lookup::Found(stored) => {
                    self.entry_value(target, table, stored) == Value::Ref(None)
                }
                _ => true,
            };
            if absent && found != Lookup::Unknown {
                found = self.value_find(target, table, key, false)?.0;
            }
        }
        match found {
            Lookup::Unknown => Ok(None),
            Lookup::Found(stored) => {
                let old = self.entry_value(target, table, &stored);
                if !only_if_absent || old == Value::Ref(None) {
                    self.set_entry_value(target, table, &stored, value);
                }
                Ok(Some(old))
            }
            Lookup::Absent => {
                if only_if_absent && !self.second_bin_walk(table, rule, key, hash)? {
                    return Ok(None);
                }
                self.push_entry(target, table, key, hash, Some(value))?;
                Ok(Some(Value::Ref(None)))
            }
        }
    }

    /// `ConcurrentHashMap.putVal` with `onlyIfAbsent`, and
    /// `computeIfAbsent`, look at a bin's first node before they lock it and
    /// walk it: an unequal first node of the same hash is asked twice. `false`
    /// where which node is first is not known.
    fn second_bin_walk(
        &mut self,
        table: &HashTable,
        rule: KeyRule,
        key: &Value,
        hash: Option<i32>,
    ) -> Result<bool, NativeError> {
        let Some(hash) = hash else {
            return Ok(true);
        };
        if rule != KeyRule::Concurrent || self.silent_key(key, 0) {
            return Ok(true);
        }
        let candidates = table.candidates(hash);
        let [first] = candidates.as_slice() else {
            return Ok(true);
        };
        if table.len() != 1 {
            return Ok(false);
        }
        self.java_equals(key, first)?;
        Ok(true)
    }

    /// A set's `add`. `None` when unknown.
    fn target_add(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        element: &Value,
    ) -> Result<Option<bool>, NativeError> {
        if target.rule != Some(KeyRule::Array) {
            // `SetFromMap.add`: `m.put(e, Boolean.TRUE) == null`.
            let old = self.target_put(target, table, element, TRUE, false)?;
            return Ok(old.map(|old| old == Value::Ref(None)));
        }
        Ok(match self.value_find(target, table, element, false)?.0 {
            Lookup::Unknown => None,
            Lookup::Found(_) => Some(false),
            Lookup::Absent => {
                self.push_entry(target, table, element, None, None)?;
                Some(true)
            }
        })
    }

    /// `remove(key)`: the removed value (`None` inside when nothing was).
    /// `None` when unknown.
    fn target_remove(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        key: &Value,
    ) -> Result<Option<Option<Value>>, NativeError> {
        let by_list = self.list_answers(target, table, key)?;
        if target.rule.is_none() && !by_list {
            return self.remove_node(&target.list, target.kind, table, key, None);
        }
        // `WeakHashMap.keySet().remove` is `containsKey`, then `remove`.
        let twice = target.set && target.rule == Some(KeyRule::Weak) && !self.silent_key(key, 0);
        let mut found = if by_list {
            self.identity_node(target, key)?
        } else {
            self.value_find(target, table, key, true)?.0
        };
        if twice && matches!(found, Lookup::Found(_)) {
            found = self.value_find(target, table, key, true)?.0;
        }
        Ok(match found {
            Lookup::Unknown => None,
            Lookup::Absent => Some(None),
            Lookup::Found(stored) => {
                let value = if target.kind.map {
                    self.entry_value(target, table, &stored)
                } else {
                    TRUE
                };
                self.drop_entry(target, table, &stored);
                Some(Some(value))
            }
        })
    }

    /// Whether the value `wanted` a call names is the stored `current`, asked
    /// as `rule`'s `remove(k, v)` and `replace(k, v, w)` ask.
    fn value_matches(
        &mut self,
        rule: KeyRule,
        wanted: &Value,
        current: &Value,
    ) -> Result<bool, NativeError> {
        let null = Value::Ref(None);
        if *wanted == null || *current == null {
            return Ok(*wanted == *current);
        }
        Ok(match rule {
            KeyRule::Hashtable => self.java_equals(current, wanted)?,
            KeyRule::Weak => identical(current, wanted) || self.java_equals(current, wanted)?,
            KeyRule::Concurrent | KeyRule::Array => {
                identical(wanted, current) || self.java_equals(wanted, current)?
            }
        })
    }

    /// The members of a collection this module answers for, called with keys
    /// the host's markers cannot find. `None` leaves the call to the host,
    /// counted when its answer is not known.
    pub(crate) fn value_keyed_call(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(receiver) = receiver.filter(|_| matches!(opcode, 0xb6 | 0xb7 | 0xb9)) else {
            return Ok(None);
        };
        if r.name == "<init>" {
            return self.value_keyed_copy(r, receiver, args);
        }
        match r.name.as_str() {
            "putAll" | "addAll" | "containsAll" | "removeAll" | "retainAll" | "equals" => {}
            // A single key or value: nothing to do (and no collection to
            // look at) unless one is found by value or `null`.
            "get" | "getOrDefault" | "containsKey" | "containsValue" | "contains" | "put"
            | "putIfAbsent" | "replace" | "remove" | "add"
                if args
                    .iter()
                    .any(|value| *value == Value::Ref(None) || self.value_key(value))
                    || self.indexes_keys(receiver) => {}
            _ => return Ok(None),
        }
        if let Some(marker) = expect_ref(receiver).cloned()
            && self.host.is_view_copy(&marker)
        {
            return self.value_keyed_view(r, &marker, args);
        }
        let Some(target) = self.value_target(receiver) else {
            return Ok(None);
        };
        if self.collection_uncertain(receiver) || self.collection_uncertain(&target.list) {
            return Ok(None);
        }
        if !target.set
            && let Some(rule @ (KeyRule::Concurrent | KeyRule::Hashtable)) = target.rule
            && let Some(thrown) = rejected_null(rule, &r.name, args)
        {
            return Err(thrown);
        }
        // `ConcurrentHashMap.containsKey` and `getOrDefault` call `get`, which
        // a jar subclass may override.
        if target.rule == Some(KeyRule::Concurrent)
            && !target.set
            && matches!(r.name.as_str(), "containsKey" | "getOrDefault")
            && let Some(class) = self.interpreted_object_class(receiver)
            && matches!(
                self.member_owner(&class, "get", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                Some((_, true))
            )
        {
            return self.count_and_continue(r);
        }
        if !self.indexed_call(&target, &r.name, args)
            && !self.call_needs_values(&target, &r.name, args)?
        {
            return Ok(None);
        }
        let mut table = self.open_keys(&target)?;
        let answer = if target.set {
            self.value_set_member(r, receiver, &target, &mut table, args)
        } else {
            self.value_map_member(r, receiver, &target, &mut table, args)
        };
        self.host.store_hash_table(&target.marker, table);
        answer
    }

    /// Whether `map` has an index of its keys, which every member that looks
    /// one up or changes the list then keeps in step.
    fn indexes_keys(&mut self, map: &Value) -> bool {
        let Some(marker) = expect_ref(map) else {
            return false;
        };
        let Some(table) = self.host.take_hash_table(marker) else {
            return false;
        };
        let indexed = table.foreign.is_some_and(|rule| rule != KeyRule::Array);
        self.host.store_hash_table(marker, table);
        indexed
    }

    /// Whether the call changes or searches the keys of an indexed
    /// collection: it goes through the index, whatever its key is.
    fn indexed_call(&mut self, target: &Target, name: &str, args: &[Value]) -> bool {
        let keyed = match name {
            "get" | "containsKey" | "put" | "putIfAbsent" | "getOrDefault" | "replace" => {
                !target.set
            }
            "add" | "contains" => target.set,
            "remove" => true,
            _ => false,
        };
        keyed && !args.is_empty() && target.rule.is_some() && self.indexes_keys(&target.list)
    }

    /// Whether the `HashMap` under a set cannot say where `key` is and its
    /// list can: the key is hashed by identity, or the table holds such a key
    /// and no other object in the list equals `key`, no comparison being
    /// seen.
    fn list_answers(
        &mut self,
        target: &Target,
        table: &HashTable,
        key: &Value,
    ) -> Result<bool, NativeError> {
        if target.rule.is_some() {
            return Ok(false);
        }
        if self.identity_hashed(key)? {
            return Ok(true);
        }
        if !table.lookups_unknown() || !self.stable_state(key, 0) {
            return Ok(false);
        }
        let keys: Vec<Value> = self
            .collection_elements(&target.list)?
            .into_iter()
            .step_by(2)
            .collect();
        if !self.all_silent(&keys) {
            return Ok(false);
        }
        for stored in keys {
            if !identical(&stored, key) && self.objects_equals(key, &stored)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether `key` is a jar object hashed by identity, of which the node
    /// that holds an equal one is still known: one with its own `equals` and
    /// `Object.hashCode` is only ever itself, and a record of identity parts
    /// equals what its silent `equals` says, which then hashes alike.
    fn identity_hashed(&mut self, key: &Value) -> Result<bool, NativeError> {
        Ok(self.own_identity_hash(key)
            || matches!(self.equality_of(key), Equality::Jar { .. })
                && self.pure_equality(key)
                && self.java_hash(key)?.is_none())
    }

    /// The node a key that is found by the list alone is in: an
    /// [`Self::identity_hashed`] one, or one [`Self::list_answers`] for.
    fn identity_node(&mut self, target: &Target, key: &Value) -> Result<Lookup, NativeError> {
        let step = if target.kind.map { 2 } else { 1 };
        let list = self
            .host
            .collection_slice(&target.marker)
            .unwrap_or_default();
        if let Some(stored) = list
            .iter()
            .step_by(step)
            .find(|stored| identical(stored, key))
        {
            let stored = stored.clone();
            // `Hashtable` asks `equals` of the very same object too.
            if target.rule == Some(KeyRule::Hashtable) && !self.java_equals(&stored, key)? {
                return Ok(Lookup::Unknown);
            }
            return Ok(Lookup::Found(stored));
        }
        if !self.own_identity_hash(key) {
            let keys: Vec<Value> = list.iter().step_by(step).cloned().collect();
            for stored in keys {
                if self.objects_equals(key, &stored)? {
                    return Ok(Lookup::Found(stored));
                }
            }
        }
        Ok(Lookup::Absent)
    }

    /// Whether any key (or value) the call compares needs more than a marker.
    fn call_needs_values(
        &mut self,
        target: &Target,
        name: &str,
        args: &[Value],
    ) -> Result<bool, NativeError> {
        let step = if target.kind.map { 2 } else { 1 };
        let any_of = |this: &Self, value: &Value, skip: usize, step: usize| {
            this.host_collection_kind(value).is_some()
                && this.collection_elements(value).is_ok_and(|elements| {
                    elements
                        .iter()
                        .skip(skip)
                        .step_by(step)
                        .any(|element| this.value_key(element))
                })
        };
        // The host has no `addAll`/`removeAll` for a set over a `HashMap`,
        // nor an `addAll` for a `CopyOnWriteArraySet`.
        if (target.rule.is_none() && matches!(name, "addAll" | "removeAll"))
            || (target.rule == Some(KeyRule::Array) && name == "addAll")
        {
            return Ok(true);
        }
        Ok(match (name, args) {
            ("putAll" | "addAll" | "containsAll" | "removeAll" | "retainAll", [source]) => {
                let source_step = if self.host_collection_kind(source) == Some(CollectionKind::Map)
                {
                    2
                } else {
                    1
                };
                any_of(self, source, 0, source_step) || any_of(self, &target.list, 0, step)
            }
            ("equals", [other]) => any_of(self, other, 0, 1) || any_of(self, &target.list, 0, 1),
            ("contains", [wanted]) if !target.set => self.value_key(wanted),
            ("remove" | "replace", [key, values @ ..]) if !values.is_empty() => {
                self.value_key(key) || values.iter().any(|value| self.value_key(value))
            }
            (_, [key, ..]) => self.value_key(key),
            _ => false,
        })
    }

    fn value_map_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        target: &Target,
        table: &mut HashTable,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(rule) = target.rule else {
            return Ok(None);
        };
        let boolean = |flag: bool| Ok(Some(Value::Int(i32::from(flag))));
        let null = Value::Ref(None);
        match (r.name.as_str(), args) {
            ("get", [key]) | ("getOrDefault", [key, _]) => {
                match self.target_find(target, table, key)? {
                    Some(Some(stored)) => Ok(Some(self.entry_value(target, table, &stored))),
                    Some(None) => Ok(Some(args.get(1).cloned().unwrap_or(null))),
                    None => self.count_and_continue(r),
                }
            }
            ("containsKey", [key]) => match self.target_find(target, table, key)? {
                Some(found) => boolean(found.is_some()),
                None => self.count_and_continue(r),
            },
            (name @ ("put" | "putIfAbsent"), [key, value]) => {
                let only = name == "putIfAbsent";
                match self.target_put(target, table, key, value.clone(), only)? {
                    Some(old) => Ok(Some(old)),
                    None => self.count_and_continue(r),
                }
            }
            ("remove", [key]) => match self.target_remove(target, table, key)? {
                Some(removed) => Ok(Some(removed.unwrap_or(null))),
                None => self.count_and_continue(r),
            },
            ("remove", [key, value]) => match self.target_find(target, table, key)? {
                None => self.count_and_continue(r),
                Some(None) => boolean(false),
                Some(Some(stored)) => {
                    let current = self.entry_value(target, table, &stored);
                    let matches = self.value_matches(rule, value, &current)?;
                    if matches {
                        // `Map.remove(k, v)`: `remove(k)` looks again.
                        if rule == KeyRule::Weak && !self.silent_key(key, 0) {
                            self.target_find(target, table, key)?;
                        }
                        self.drop_entry(target, table, &stored);
                    }
                    boolean(matches)
                }
            },
            ("replace", [key, value]) => {
                let found = self.target_find(target, table, key)?;
                // `Map.replace`: `get`, then `put` (or `containsKey`).
                if rule == KeyRule::Weak && !self.silent_key(key, 0) && found.is_some() {
                    self.target_find(target, table, key)?;
                }
                match found {
                    None => self.count_and_continue(r),
                    Some(None) => Ok(Some(null)),
                    Some(Some(stored)) => {
                        let old = self.entry_value(target, table, &stored);
                        self.set_entry_value(target, table, &stored, value.clone());
                        Ok(Some(old))
                    }
                }
            }
            ("replace", [key, expected, value]) => match self.target_find(target, table, key)? {
                None => self.count_and_continue(r),
                Some(None) => boolean(false),
                Some(Some(stored)) => {
                    let current = self.entry_value(target, table, &stored);
                    let matches = self.value_matches(rule, expected, &current)?;
                    if matches {
                        if rule == KeyRule::Weak && !self.silent_key(key, 0) {
                            self.target_find(target, table, key)?;
                        }
                        self.set_entry_value(target, table, &stored, value.clone());
                    }
                    boolean(matches)
                }
            },
            ("containsValue" | "contains", [wanted]) => {
                let entries = self.collection_elements(&target.list)?;
                let values: Vec<Value> = entries.iter().skip(1).step_by(2).cloned().collect();
                if values.len() > 1 && !(self.silent_key(wanted, 0) && self.all_silent(&values)) {
                    return self.count_and_continue(r);
                }
                for current in &values {
                    // `WeakHashMap.containsValue` asks the wanted value.
                    let found = if rule == KeyRule::Weak {
                        self.value_matches(KeyRule::Concurrent, wanted, current)?
                    } else {
                        self.value_matches(rule, wanted, current)?
                    };
                    if found {
                        return boolean(true);
                    }
                }
                boolean(false)
            }
            ("putAll", [source]) => {
                if self.host_collection_kind(source) != Some(CollectionKind::Map) {
                    return Ok(None);
                }
                let entries = self.collection_elements(source)?;
                for pair in entries.chunks(2) {
                    let [key, value] = pair else { continue };
                    if rule != KeyRule::Weak
                        && (*key == null || *value == null)
                        && let Some(thrown) = rejected_null(rule, "put", pair)
                    {
                        return Err(thrown);
                    }
                    if self
                        .target_put(target, table, key, value.clone(), false)?
                        .is_none()
                    {
                        return self.count_and_continue(r);
                    }
                }
                Ok(Some(Value::Void))
            }
            ("equals", [other]) => self.value_map_equals(r, receiver, target, table, other),
            _ => Ok(None),
        }
    }

    /// `equals` of a `ConcurrentHashMap`, `Hashtable` or `WeakHashMap`.
    fn value_map_equals(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        target: &Target,
        table: &mut HashTable,
        other: &Value,
    ) -> Result<Option<Value>, NativeError> {
        let boolean = |flag: bool| Ok(Some(Value::Int(i32::from(flag))));
        if identical(receiver, other) {
            return boolean(true);
        }
        match self.host_collection_kind(other) {
            None => return Ok(None),
            Some(CollectionKind::Map) => {}
            Some(_) => return boolean(false),
        }
        let mine = self.collection_elements(&target.list)?;
        let theirs = self.collection_elements(other)?;
        if mine.len() != theirs.len() {
            return boolean(false);
        }
        let silent = self.all_silent(&mine) && self.all_silent(&theirs);
        // Which entry is compared first follows an unmodelled order.
        if !silent && mine.len() > 2 {
            return self.count_and_continue(r);
        }
        let null = Value::Ref(None);
        let concurrent = target.rule == Some(KeyRule::Concurrent);
        for pair in mine.chunks(2) {
            let [key, value] = pair else { continue };
            let Some((present, found)) = self.other_map_get(other, key)? else {
                return self.count_and_continue(r);
            };
            let equal = if *value == null {
                present && found == null
            } else if concurrent {
                found != null && (identical(&found, value) || self.java_equals(&found, value)?)
            } else {
                self.java_equals(value, &found)?
            };
            if !equal {
                return boolean(false);
            }
        }
        // `ConcurrentHashMap.equals` walks the other map too.
        if concurrent && !silent {
            for pair in theirs.chunks(2) {
                let [key, value] = pair else { continue };
                let Some(found) = self.target_find(target, table, key)? else {
                    return self.count_and_continue(r);
                };
                let Some(stored) = found else {
                    return boolean(false);
                };
                let current = self.entry_value(target, table, &stored);
                if !(identical(value, &current) || self.java_equals(value, &current)?) {
                    return boolean(false);
                }
            }
        }
        boolean(true)
    }

    /// `c.contains(element)` for the argument of a bulk call. `None` when
    /// unknown.
    fn source_contains(
        &mut self,
        source: &Value,
        element: &Value,
    ) -> Result<Option<bool>, NativeError> {
        if let Some(target) = self.value_target(source)
            && target.set
        {
            let table = self.open_keys(&target)?;
            let found = self.target_find(&target, &table, element);
            self.host.store_hash_table(&target.marker, table);
            return Ok(found?.map(|found| found.is_some()));
        }
        // `Set.of` finds an equal element by its hash: a scan answers the same
        // where no comparison can be seen.
        if *element != Value::Ref(None)
            && self.value_key(element)
            && self.host_collection_kind(source) == Some(CollectionKind::Set)
            && self
                .host_collection_class(source)
                .is_some_and(|class| class.starts_with("java/util/ImmutableCollections$"))
        {
            let held = self.collection_elements(source)?;
            if self.silent_key(element, 0) && self.all_silent(&held) {
                for item in &held {
                    if self.objects_equals(element, item)? {
                        return Ok(Some(true));
                    }
                }
                return Ok(Some(false));
            }
        }
        self.hash_aware_contains(source, element)
    }

    /// Whether `collection`'s keys are the ones `target` holds.
    fn shares_keys(&mut self, collection: &Value, target: &Target) -> bool {
        expect_ref(collection) == Some(&target.marker)
            || self
                .value_target(collection)
                .is_some_and(|other| other.marker == target.marker)
    }

    /// [`Self::source_contains`] for a set this module answers for.
    pub(crate) fn value_set_contains(
        &mut self,
        set: &Value,
        element: &Value,
    ) -> Option<Result<Option<bool>, NativeError>> {
        self.value_target(set)
            .filter(|target| target.set)
            .map(|_| self.source_contains(set, element))
    }

    /// `m.get(key)` on a map this module answers for: whether present, and
    /// the value. `Ok(None)` for another map.
    pub(crate) fn value_map_get(
        &mut self,
        map: &Value,
        key: &Value,
    ) -> Result<Option<Option<(bool, Value)>>, NativeError> {
        let Some(target) = self.value_target(map).filter(|target| !target.set) else {
            return Ok(None);
        };
        let mut table = self.open_keys(&target)?;
        let found = self.target_find(&target, &table, key);
        let answer = found.map(|found| {
            found.map(|found| match found {
                Some(stored) => (true, self.entry_value(&target, &mut table, &stored)),
                None => (false, Value::Ref(None)),
            })
        });
        self.host.store_hash_table(&target.marker, table);
        answer.map(Some)
    }

    fn value_set_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        target: &Target,
        table: &mut HashTable,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let boolean = |flag: bool| Ok(Some(Value::Int(i32::from(flag))));
        match (r.name.as_str(), args) {
            ("add", [element]) => match self.target_add(target, table, element)? {
                Some(added) => boolean(added),
                None => self.count_and_continue(r),
            },
            ("contains", [element]) => match self.target_find(target, table, element)? {
                Some(found) => boolean(found.is_some()),
                None => self.count_and_continue(r),
            },
            ("remove", [element]) => match self.target_remove(target, table, element)? {
                Some(removed) => boolean(removed.is_some()),
                None => self.count_and_continue(r),
            },
            ("addAll" | "containsAll" | "removeAll" | "retainAll", [source]) => {
                self.value_set_bulk(r, target, table, source)
            }
            ("equals", [other]) => self.value_set_equals(r, receiver, target, table, other),
            _ => Ok(None),
        }
    }

    fn value_set_bulk(
        &mut self,
        r: &MethodRef,
        target: &Target,
        table: &mut HashTable,
        source: &Value,
    ) -> Result<Option<Value>, NativeError> {
        let boolean = |flag: bool| Ok(Some(Value::Int(i32::from(flag))));
        let Some(kind) = self.host_collection_kind(source) else {
            return Ok(None);
        };
        if kind == CollectionKind::Map {
            return Ok(None);
        }
        let theirs = self.collection_elements(source)?;
        let step = if target.kind.map { 2 } else { 1 };
        let mine: Vec<Value> = self
            .collection_elements(&target.list)?
            .into_iter()
            .step_by(step)
            .collect();
        let silent = self.all_silent(&mine) && self.all_silent(&theirs);
        if !silent
            && theirs.len() > 1
            && (self.random_order(source) || self.identity_set_order_unknown(source))
        {
            return self.count_and_continue(r);
        }
        // A `ConcurrentHashMap` throws part-way through a `null` element.
        if target.rule == Some(KeyRule::Concurrent) && theirs.contains(&Value::Ref(None)) {
            return self.count_and_continue(r);
        }
        // The argument is this set (or another over the same map), whose
        // table is out: it holds each of its own elements.
        let itself = self.shares_keys(source, target);
        let mut changed = false;
        match r.name.as_str() {
            "addAll" => {
                for element in &theirs {
                    let Some(added) = self.target_add(target, table, element)? else {
                        return self.count_and_continue(r);
                    };
                    changed |= added;
                }
                boolean(changed)
            }
            "containsAll" => {
                for element in &theirs {
                    let Some(found) = self.target_find(target, table, element)? else {
                        return self.count_and_continue(r);
                    };
                    if found.is_none() {
                        return boolean(false);
                    }
                }
                boolean(true)
            }
            name => {
                let retain = name == "retainAll";
                // `ConcurrentHashMap`'s key set removes the argument's
                // elements; `AbstractSet` does when it is the larger side.
                let by_argument = !retain
                    && match target.rule {
                        Some(KeyRule::Concurrent) => true,
                        Some(KeyRule::Array) => false,
                        _ => mine.len() > theirs.len(),
                    };
                if by_argument {
                    for element in &theirs {
                        let Some(removed) = self.target_remove(target, table, element)? else {
                            return self.count_and_continue(r);
                        };
                        changed |= removed.is_some();
                    }
                    return boolean(changed);
                }
                // The set's own iteration order shows in the calls.
                let ordered = match target.rule {
                    Some(KeyRule::Array) => true,
                    None => !table.order_unknown(),
                    Some(_) => false,
                };
                if !silent && !ordered && mine.len() > 1 {
                    return self.count_and_continue(r);
                }
                for element in &mine {
                    let found = if itself {
                        Some(true)
                    } else {
                        self.source_contains(source, element)?
                    };
                    let Some(contained) = found else {
                        return self.count_and_continue(r);
                    };
                    if contained == retain {
                        continue;
                    }
                    // `it.remove()`: these two maps hash the key again.
                    if !silent && matches!(target.rule, Some(KeyRule::Concurrent | KeyRule::Weak)) {
                        self.java_hash(element)?;
                    }
                    self.drop_entry(target, table, element);
                    changed = true;
                }
                boolean(changed)
            }
        }
    }

    fn value_set_equals(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        target: &Target,
        table: &mut HashTable,
        other: &Value,
    ) -> Result<Option<Value>, NativeError> {
        let boolean = |flag: bool| Ok(Some(Value::Int(i32::from(flag))));
        if identical(receiver, other) {
            return boolean(true);
        }
        match self.host_collection_kind(other) {
            None => return Ok(None),
            Some(CollectionKind::Set) => {}
            Some(_) => return boolean(false),
        }
        let step = if target.kind.map { 2 } else { 1 };
        let mine: Vec<Value> = self
            .collection_elements(&target.list)?
            .into_iter()
            .step_by(step)
            .collect();
        let theirs = self.collection_elements(other)?;
        if mine.len() != theirs.len() {
            return boolean(false);
        }
        if self.shares_keys(other, target) {
            return boolean(true);
        }
        let silent = self.all_silent(&mine) && self.all_silent(&theirs);
        if !silent
            && theirs.len() > 1
            && (self.random_order(other) || self.identity_set_order_unknown(other))
        {
            return self.count_and_continue(r);
        }
        // `CopyOnWriteArraySet.equals` matches each element once.
        if target.rule == Some(KeyRule::Array) {
            let mut open: Vec<Value> = mine;
            for element in &theirs {
                let mut matched = None;
                for (index, held) in open.iter().enumerate() {
                    if self.java_equals(element, held)? {
                        matched = Some(index);
                        break;
                    }
                }
                let Some(index) = matched else {
                    return boolean(false);
                };
                open.remove(index);
            }
            return boolean(true);
        }
        // `ConcurrentHashMap`'s key set checks both ways round.
        let both = !silent && target.rule == Some(KeyRule::Concurrent);
        if both && mine.len() > 1 {
            return self.count_and_continue(r);
        }
        for element in &theirs {
            let Some(found) = self.target_find(target, table, element)? else {
                return self.count_and_continue(r);
            };
            if found.is_none() {
                return boolean(false);
            }
        }
        if both {
            for element in &mine {
                let Some(found) = self.source_contains(other, element)? else {
                    return self.count_and_continue(r);
                };
                if !found {
                    return boolean(false);
                }
            }
        }
        boolean(true)
    }

    /// `contains`/`containsAll` on a map's `keySet()` or `entrySet()`, which
    /// the host hands out as a copy: asked of the map.
    fn value_keyed_view(
        &mut self,
        r: &MethodRef,
        view: &str,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if !matches!(r.name.as_str(), "contains" | "containsAll") {
            return Ok(None);
        }
        let (Some(source), Some(kind), [wanted]) = (
            self.host.view_copy_source(view),
            self.host.view_copy_kind(view),
            args,
        ) else {
            return Ok(None);
        };
        if kind != "keySet" && kind != "entrySet" {
            return Ok(None);
        }
        let map = crate::runtime::jar_object::stored_value(&source);
        let Some(target) = self.value_target(&map).filter(|target| !target.set) else {
            return Ok(None);
        };
        if self.collection_uncertain(&map) {
            return Ok(None);
        }
        let wanted: Vec<Value> = if r.name == "contains" {
            vec![wanted.clone()]
        } else if self.host_collection_kind(wanted).is_some() {
            self.collection_elements(wanted)?
        } else {
            return Ok(None);
        };
        let mut pairs = Vec::with_capacity(wanted.len());
        for element in wanted {
            if kind == "keySet" {
                pairs.push((element, None));
            } else if element == Value::Ref(None) {
                return Ok(Some(Value::Int(0)));
            } else {
                let Some((key, value)) = self.host.map_entry_parts(&element) else {
                    return Ok(None);
                };
                pairs.push((key, Some(value)));
            }
        }
        let rule = target.rule.unwrap_or(KeyRule::Concurrent);
        if kind == "keySet"
            && rule != KeyRule::Weak
            && pairs.iter().any(|(key, _)| *key == Value::Ref(None))
        {
            return Err(null_key_hash());
        }
        if !pairs.iter().any(|(key, value)| {
            self.value_key(key) || value.as_ref().is_some_and(|value| self.value_key(value))
        }) {
            return Ok(None);
        }
        let mut table = self.open_keys(&target)?;
        let answer = self.view_holds(r, &target, &mut table, &pairs);
        self.host.store_hash_table(&target.marker, table);
        answer
    }

    fn view_holds(
        &mut self,
        r: &MethodRef,
        target: &Target,
        table: &mut HashTable,
        pairs: &[(Value, Option<Value>)],
    ) -> Result<Option<Value>, NativeError> {
        let rule = target.rule.unwrap_or(KeyRule::Concurrent);
        for (key, value) in pairs {
            let Some(found) = self.target_find(target, table, key)? else {
                return self.count_and_continue(r);
            };
            let Some(stored) = found else {
                return Ok(Some(Value::Int(0)));
            };
            let Some(value) = value else {
                continue;
            };
            // `WeakHashMap`'s entry set looks twice, then compares the node.
            if rule == KeyRule::Weak && !self.silent_key(key, 0) {
                self.target_find(target, table, key)?;
                self.java_equals(&stored, key)?;
            }
            let current = self.entry_value(target, table, &stored);
            if !self.value_matches(rule, value, &current)? {
                return Ok(Some(Value::Int(0)));
            }
        }
        Ok(Some(Value::Int(1)))
    }

    /// `new ConcurrentHashMap<>(map)` and its kind: the entries are put one
    /// by one, so the keys are hashed (and merged) as the JDK does.
    fn value_keyed_copy(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let array = r.owner == "java/util/concurrent/CopyOnWriteArraySet";
        let map = matches!(
            r.owner.as_str(),
            "java/util/concurrent/ConcurrentHashMap"
                | "java/util/Hashtable"
                | "java/util/WeakHashMap"
        );
        let [source] = args else {
            return Ok(None);
        };
        let fits = (map && r.descriptor == "(Ljava/util/Map;)V")
            || (array && r.descriptor == "(Ljava/util/Collection;)V");
        if !fits || self.host_collection_kind(source).is_none() || self.collection_uncertain(source)
        {
            return Ok(None);
        }
        let step = if map { 2 } else { 1 };
        if !self
            .collection_elements(source)?
            .iter()
            .step_by(step)
            .any(|key| self.value_key(key))
        {
            return Ok(None);
        }
        let empty = MethodRef {
            owner: r.owner.clone(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        self.host.invoke_instance(&empty, receiver, &[])?;
        let Some(target) = self.value_target(receiver) else {
            return Ok(None);
        };
        let mut table = self.open_keys(&target)?;
        let add = MethodRef {
            owner: r.owner.clone(),
            name: if map { "putAll" } else { "addAll" }.into(),
            descriptor: r.descriptor.clone(),
        };
        let answer = if map {
            self.value_map_member(&add, receiver, &target, &mut table, args)
        } else {
            self.value_set_member(&add, receiver, &target, &mut table, args)
        };
        self.host.store_hash_table(&target.marker, table);
        answer.map(|_| Some(Value::Void))
    }

    /// The `compute*`/`merge` lookup of a key this module answers for: the
    /// entry's index among the map's pairs, and the key's hash.
    pub(crate) fn value_compute_lookup(
        &mut self,
        map: &Value,
        key: &Value,
        absent_only: bool,
    ) -> Result<Option<Option<(Option<usize>, Option<i32>)>>, NativeError> {
        if !self.value_key(key) && !self.indexes_keys(map) {
            return Ok(None);
        }
        let Some(target) = self.value_target(map).filter(|target| !target.set) else {
            return Ok(None);
        };
        let mut table = self.open_keys(&target)?;
        let found = self.value_find(&target, &table, key, false);
        let answer = match found {
            Ok((Lookup::Found(stored), hash)) => Ok(Some(
                self.entry_position(&target, &mut table, &stored)
                    .map(|at| (Some(at / 2), hash)),
            )),
            Ok((Lookup::Absent, hash)) => {
                let known = match target.rule {
                    Some(rule) if absent_only => self.second_bin_walk(&table, rule, key, hash),
                    _ => Ok(true),
                };
                known.map(|known| Some(known.then_some((None, hash))))
            }
            Ok((Lookup::Unknown, _)) => Ok(Some(None)),
            Err(error) => Err(error),
        };
        self.host.store_hash_table(&target.marker, table);
        answer
    }

    /// What `compute*`/`merge` leaves in `map`: the new `value` (`None`: the
    /// entry goes) for the node `held`, or for `key` of hash `hash` where
    /// there is none. The list is changed in place.
    pub(crate) fn value_compute_store(
        &mut self,
        map: &Value,
        held: Option<&Value>,
        key: &Value,
        hash: Option<i32>,
        value: Option<Value>,
    ) -> Result<(), NativeError> {
        let Some(target) = self.value_target(map).filter(|target| !target.set) else {
            return Ok(());
        };
        let mut table = self.open_keys(&target)?;
        // The function may have taken the node out meanwhile.
        let held = held.filter(|held| self.entry_position(&target, &mut table, held).is_some());
        let result = match (held, value) {
            (Some(stored), Some(value)) => {
                self.set_entry_value(&target, &mut table, stored, value);
                Ok(())
            }
            (Some(stored), None) => {
                self.drop_entry(&target, &mut table, stored);
                Ok(())
            }
            (None, Some(value)) => self.push_entry(&target, &mut table, key, hash, Some(value)),
            (None, None) => Ok(()),
        };
        self.host.store_hash_table(&target.marker, table);
        result
    }
}

/// An empty index of the keys of a collection that compares them by `rule`.
/// Its order is never read, so it keeps none.
fn key_table(rule: Option<KeyRule>) -> HashTable {
    let mut table = HashTable::new(None, 0.75);
    table.foreign = rule;
    table
}

/// The JDK methods a silent `equals` or `hashCode` may call.
fn quiet_jdk_call(owner: &str, name: &str) -> bool {
    match owner {
        "java/lang/Object" => matches!(name, "getClass" | "hashCode" | "equals"),
        "java/lang/String" => matches!(
            name,
            "hashCode"
                | "equals"
                | "equalsIgnoreCase"
                | "compareTo"
                | "length"
                | "charAt"
                | "isEmpty"
        ),
        "java/lang/Boolean"
        | "java/lang/Byte"
        | "java/lang/Character"
        | "java/lang/Short"
        | "java/lang/Integer"
        | "java/lang/Long"
        | "java/lang/Float"
        | "java/lang/Double" => {
            matches!(
                name,
                "hashCode"
                    | "equals"
                    | "valueOf"
                    | "compare"
                    | "booleanValue"
                    | "byteValue"
                    | "charValue"
                    | "shortValue"
                    | "intValue"
                    | "longValue"
                    | "floatValue"
                    | "doubleValue"
                    | "floatToIntBits"
                    | "floatToRawIntBits"
                    | "doubleToLongBits"
                    | "doubleToRawLongBits"
            )
        }
        "java/util/Objects" => {
            matches!(name, "equals" | "hashCode" | "hash" | "isNull" | "nonNull")
        }
        "java/util/UUID" | "java/util/List" | "java/util/Set" | "java/util/Map"
        | "java/lang/Enum" => matches!(name, "hashCode" | "equals" | "ordinal"),
        _ => false,
    }
}

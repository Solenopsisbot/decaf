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
//! [`HashTable`]. For the maps it is also the JDK's table, whose order the
//! host's list is kept in; a `CopyOnWriteArraySet` keeps its own. A key that another path
//! put into the list (a method reference, `Collections.addAll`) is hashed at
//! the next lookup when its hash runs unseen and cannot change, and is found
//! as the same object otherwise. Strings, boxes, enum constants and objects
//! that keep `Object`'s members come here only for a collection that already
//! has an index, to keep it in step.
//!
//! No garbage collection runs here, so a `WeakHashMap` keeps every entry.
//!
//! Counted instead of answered: two stored keys of one hash whose `equals`
//! is jar code (which runs first depends on the bin), a key whose stored hash
//! is not known, and a bulk call whose `equals` order follows an iteration
//! order these collections do not have.

use super::*;
use hash_collections::{Lookup, TableKind};
use hash_table::{HashTable, Layout};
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

impl KeyRule {
    /// The table such a map keeps, which its order comes from. `None`: it
    /// keeps its elements as they were added.
    fn layout(self) -> Option<Layout> {
        match self {
            Self::Concurrent => Some(Layout::Concurrent),
            Self::Hashtable => Some(Layout::Hashtable),
            Self::Weak => Some(Layout::Weak),
            Self::Array => None,
        }
    }

    /// The table a copy constructor starts with, for `mappings` entries.
    fn copy_table(self, mappings: usize) -> HashTable {
        let mut table = HashTable::for_copy(self.layout().unwrap_or(Layout::HashMap), mappings);
        table.foreign = Some(self);
        table
    }

    /// The table of a new map made with these arguments.
    fn table(self, capacity: Option<i32>, load_factor: f32) -> HashTable {
        let layout = self.layout().unwrap_or(Layout::HashMap);
        let mut table = HashTable::laid_out(layout, capacity, load_factor);
        table.foreign = Some(self);
        table
    }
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
            .is_ok_and(|elements| elements.iter().any(|element| self.found_by_value(element)))
    }

    /// [`Self::value_key`] for an element: an `Optional` compares what it
    /// holds, so one holding such a key is found by value too.
    fn found_by_value(&self, element: &Value) -> bool {
        self.value_key(element)
            || crate::runtime::host_optional::optional_present(element)
                .is_some_and(|held| self.found_by_value(&held))
    }

    /// Whether `value`'s `equals` and `hashCode` can run at any time and in
    /// any order without being seen: no jar code, or jar code that only reads
    /// its fields and calls the JDK's value methods on them.
    pub(crate) fn silent_key(&self, value: &Value, depth: usize) -> bool {
        match self.equality_of(value) {
            Equality::Null | Equality::Platform | Equality::Identity => true,
            Equality::Jar { .. } => self.pure_equality(value) || self.silent_object(value, depth),
            Equality::Host => {
                if self.pure_equality(value) {
                    return true;
                }
                let elements = if let Some(held) = crate::runtime::host_optional::optional_present(value) {
                    Some(vec![held])
                } else if object_methods::is_map_entry(value) {
                    self.host
                        .map_entry_parts(value)
                        .map(|(key, entry)| vec![key, entry])
                } else if self.host_collection_kind(value).is_some()
                    // The host names no kind for a fastutil collection.
                    || self.fastutil_collection_kind(value).is_some()
                {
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
        let Some(fields) = self.instance_fields(&class) else {
            return false;
        };
        let nulls: Vec<&str> = fields
            .iter()
            .filter(|(field, _)| self.record_field(value, field) == Value::Ref(None))
            .map(|(field, _)| field.name.as_str())
            .collect();
        members.iter().all(|(owner, name, descriptor)| {
            owner
                .as_ref()
                .is_none_or(|owner| self.silent_method(&class, owner, name, descriptor, &nulls, 0))
        }) && fields
            .iter()
            .all(|(field, _)| self.silent_key(&self.record_field(value, field), depth + 1))
    }

    /// Whether the method `name` of the jar class `owner`, run on an object
    /// of class `class`, writes nothing and calls only methods that do the
    /// same. `nulls` names the fields that hold `null`, which the method
    /// must not dereference.
    fn silent_method(
        &self,
        class: &str,
        owner: &str,
        name: &str,
        descriptor: &str,
        nulls: &[&str],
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
        let (mut pc, mut last) = (0, 0);
        while pc < code.len() {
            let Some(length) = crate::runtime::reference_identity::instruction_length(code, pc) else {
                return false;
            };
            let index = || Some(u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]));
            match code[pc] {
                // Integer division and remainder throw for a zero divisor: only
                // by a constant, which is pushed as one when it is not zero.
                0x6c | 0x6d | 0x70 | 0x71 if !matches!(last, 0x02 | 0x04..=0x08 | 0x0a | 0x10..=0x14) =>
                {
                    return false;
                }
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
                    if nulls.contains(&field.name.as_str())
                        && !null_tolerated(file, code, pc, &field.name)
                    {
                        return false;
                    }
                }
                0xc0 => {
                    casts = true;
                    arrays |= index()
                        .and_then(|at| class_name(&file.pool, at).ok())
                        .is_none_or(|name| name.starts_with('['));
                }
                0xc1 => tests = true,
                0xb6..=0xb9 => {
                    let Some(call) = index().and_then(|at| file.method_ref(at).ok()) else {
                        return false;
                    };
                    tests |= call.name == "getClass";
                    if quiet_jdk_call(&call.owner, &call.name) {
                        last = code[pc];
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
                                    nulls,
                                    depth + 1,
                                )
                        );
                    if !silent {
                        return false;
                    }
                }
                _ => return false,
            }
            last = code[pc];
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

    /// An entry compared with itself asks its key and value their `equals`,
    /// which [`Self::java_equals`] does not run for the same object.
    fn unseen_self_equals(&self, stored: &Value, key: &Value) -> bool {
        object_methods::is_map_entry(key) && identical(stored, key) && !self.silent_key(key, 0)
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
        if table.stored_hash(&marker) == Some(hash)
            && !self.value_key(key)
            && (rule != KeyRule::Hashtable || self.all_silent(&table.candidates(hash)))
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
            if self.value_key(key) && !self.own_identity_hash(key) && !self.stable_state(key, 0) {
                return Ok(Lookup::Unknown);
            }
            if rule == KeyRule::Hashtable && !self.java_equals(&stored, key)? {
                return Ok(Lookup::Unknown);
            }
            return Ok(Lookup::Found(stored));
        }
        let null = Value::Ref(None);
        for stored in candidates {
            if rule == KeyRule::Hashtable && self.unseen_self_equals(&stored, key) {
                return Ok(Lookup::Unknown);
            }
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
        // `CopyOnWriteArraySet` keeps no hashes.
        if rule == KeyRule::Array {
            let mut table = rule.table(None, 0.75);
            table.synced = generation;
            return Ok(table);
        }
        let mut table = old
            .filter(|old| old.foreign == Some(rule))
            .unwrap_or_else(|| self.new_table(&target.marker, rule));
        // Another path changed the list: what left it leaves the table, and
        // what it added goes in. A key that left and came back was hashed
        // again.
        let stayed = self.host.stayed_collection_keys(&target.marker);
        let entries = self.collection_elements(&target.list)?;
        let present: std::collections::HashSet<String> = entries
            .iter()
            .step_by(2)
            .map(collection_item_marker)
            .collect();
        for marker in table.order() {
            if !present.contains(&marker)
                || stayed.as_ref().is_some_and(|keys| !keys.contains(&marker))
            {
                table.remove(&marker);
            }
        }
        for key in entries.iter().step_by(2) {
            let marker = collection_item_marker(key);
            if table.stored_hash(&marker).is_some() {
                table.refresh_named(&marker, key);
                continue;
            }
            let hash = self.node_hash(rule, key)?;
            if table.contains(&marker) {
                if hash.is_none() {
                    table.refresh_named(&marker, key);
                    continue;
                }
                table.remove(&marker);
            }
            table.insert(key, hash)?;
        }
        table.positions = None;
        self.sort_entries(target, &table)?;
        self.keys_synced(target, &mut table);
        Ok(table)
    }

    /// The table of a map no constructor call was seen for.
    fn new_table(&self, marker: &str, rule: KeyRule) -> HashTable {
        let properties = marker.starts_with("java/util/Properties#");
        rule.table(properties.then_some(8), 0.75)
    }

    /// The hash a node of `key` is kept under. `WeakHashMap` keeps an object
    /// of its own in place of `null`, whose identity hash picks the bin.
    fn node_hash(&mut self, rule: KeyRule, key: &Value) -> Result<Option<i32>, NativeError> {
        if rule == KeyRule::Weak && *key == Value::Ref(None) {
            return Ok(None);
        }
        self.settled_hash(key)
    }

    /// Put the host's list in the order of `table`, where that is known.
    fn sort_entries(&mut self, target: &Target, table: &HashTable) -> Result<(), NativeError> {
        if !table.ordered() {
            return Ok(());
        }
        let entries = self.collection_elements(&target.list)?;
        let mut pairs: std::collections::HashMap<String, &[Value]> = entries
            .chunks(2)
            .map(|pair| (collection_item_marker(&pair[0]), pair))
            .collect();
        let order = table.order();
        let sorted: Vec<Value> = order
            .iter()
            .filter_map(|marker| pairs.remove(marker))
            .flatten()
            .cloned()
            .collect();
        if sorted.len() == entries.len() && sorted != entries {
            self.host.replace_mutable_collection(&target.list, sorted);
        }
        Ok(())
    }

    /// The host's list of `target` after its table took or lost a node: the
    /// table's order again, where growing or a key of known hash changed it.
    fn entries_moved(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        before: (bool, usize),
    ) -> Result<(), NativeError> {
        if table.foreign.is_some_and(|rule| rule != KeyRule::Array) && table.ordered() {
            table.positions = None;
            if before != (true, table.capacity()) {
                self.sort_entries(target, table)?;
            }
        }
        self.keys_synced(target, table);
        Ok(())
    }

    /// Whether the order `map` (or a set over one) is walked in is unknown,
    /// its list being put in that order where it is known. `None`: it is no
    /// map this module lays out.
    pub(crate) fn laid_out_unknown(&mut self, map: &Value) -> Result<Option<bool>, NativeError> {
        // A `Collections` wrapper is walked as the map behind it is.
        if self.collection_uncertain(map) {
            return Ok(None);
        }
        let map = &self.root_map_of_view(map.clone()).0;
        let Some(target) = self
            .value_target(map)
            .filter(|target| target.rule.and_then(KeyRule::layout).is_some())
        else {
            return Ok(None);
        };
        if self.collection_uncertain(map) || self.collection_uncertain(&target.list) {
            return Ok(None);
        }
        let table = self.open_keys(&target)?;
        let unknown = table.order_unknown();
        self.host.store_hash_table(&target.marker, table);
        if unknown {
            self.host
                .mark_nondeterministic("java-random-hash-collection-order");
        }
        Ok(Some(unknown))
    }

    /// The positions of a `Hashtable`'s or a `WeakHashMap`'s entries in the
    /// order their `forEach` meets them, which is not their iterator's.
    pub(crate) fn walked_forwards(
        &mut self,
        map: &Value,
    ) -> Result<Option<Vec<usize>>, NativeError> {
        // `Collections.unmodifiableMap(m).forEach` is `m.forEach`.
        let map = self.unwrap_collection_view_marker(map).map_or_else(
            || map.clone(),
            |marker| crate::runtime::jar_object::stored_value(&marker),
        );
        let Some(target) = self.value_target(&map).filter(|target| {
            !target.set && matches!(target.rule, Some(KeyRule::Hashtable | KeyRule::Weak))
        }) else {
            return Ok(None);
        };
        let table = self.open_keys(&target)?;
        let walked = table.ordered().then(|| table.forwards());
        self.host.store_hash_table(&target.marker, table);
        Ok(walked)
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
        // A key that is one marker per value (a string, a `Path`): the same
        // marker is the same value, with no jar code to run.
        let same_marker = !self.value_key(key);
        // A `SimpleEntry` hashes its key and value, which can be set again or
        // change: not modelled.
        if rule != KeyRule::Array && self.changeable_entry(key)? {
            return Ok((Lookup::Unknown, None));
        }
        if rule == KeyRule::Array {
            let elements = self.collection_elements(&target.list)?;
            let null = Value::Ref(None);
            for stored in &elements {
                if self.unseen_self_equals(stored, key) {
                    return Ok((Lookup::Unknown, None));
                }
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
            let hash = table.stored_hash(&marker);
            // `Hashtable` asks every stored key of the hash its `equals`.
            if rule != KeyRule::Hashtable
                || hash.is_none_or(|hash| self.all_silent(&table.candidates(hash)))
            {
                return Ok((Lookup::Found(key.clone()), hash));
            }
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
        if table.foreign.is_some()
            && let Some(at) = self.synced_position(&target.marker, table, stored, step)
        {
            return Some(at);
        }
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

    /// Whether the list is as `table` left it. When a nested call changed it
    /// meanwhile, positions are looked up in the list itself, and the next
    /// call puts the two back in step.
    fn in_step(&self, target: &Target, table: &mut HashTable) -> bool {
        if matches!(target.rule, None | Some(KeyRule::Array)) {
            return true;
        }
        let in_step = table.synced.is_some()
            && table.synced == self.host.collection_generation(&target.marker);
        if !in_step {
            table.synced = None;
            table.positions = None;
        }
        in_step
    }

    fn set_entry_value(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        stored: &Value,
        value: Value,
    ) {
        if self.keys_stale(target, table) {
            return;
        }
        let in_step = self.in_step(target, table);
        let Some(at) = self.entry_position(target, table, stored) else {
            return;
        };
        if let Some(list) = self.host.collection_vec_mut(&target.marker) {
            list[at + 1] = value;
        }
        if in_step {
            self.keys_synced(target, table);
        }
    }

    fn push_entry(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        key: &Value,
        hash: Option<i32>,
        value: Option<Value>,
    ) -> Result<(), NativeError> {
        if self.keys_stale(target, table) {
            return Ok(());
        }
        let in_step = self.in_step(target, table);
        let before = (table.ordered(), table.capacity());
        if target.rule != Some(KeyRule::Array) {
            let hash =
                hash.filter(|_| target.rule != Some(KeyRule::Weak) || *key != Value::Ref(None));
            table.insert(key, hash)?;
        }
        let step = 1 + usize::from(value.is_some());
        let marker = collection_item_marker(key);
        let laid_out = target.rule.is_some_and(|rule| rule != KeyRule::Array);
        let rank = (in_step && laid_out && table.ordered() && before == (true, table.capacity()))
            .then(|| table.rank_of(&marker))
            .flatten();
        if let Some(list) = self.host.collection_vec_mut(&target.marker) {
            let at = rank.map_or(list.len(), |rank| rank * step);
            if let Some(positions) = &mut table.positions {
                positions.insert(marker, at / step);
            }
            list.splice(at..at, std::iter::once(key.clone()).chain(value));
        }
        if !in_step {
            return Ok(());
        }
        self.entries_moved(target, table, before)
    }

    fn drop_entry(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        stored: &Value,
    ) -> Result<(), NativeError> {
        if self.keys_stale(target, table) {
            return Ok(());
        }
        let in_step = self.in_step(target, table);
        let Some(at) = self.entry_position(target, table, stored) else {
            return Ok(());
        };
        let before = (table.ordered(), table.capacity());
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
        if !in_step {
            return Ok(());
        }
        self.entries_moved(target, table, before)
    }

    /// The end of a write that passed `walked` nodes of a bin and added none.
    fn write_walked(
        &mut self,
        target: &Target,
        table: &mut HashTable,
        walked: usize,
    ) -> Result<(), NativeError> {
        let in_step = self.in_step(target, table);
        let before = (table.ordered(), table.capacity());
        table.after_walk(walked)?;
        if in_step && before != (table.ordered(), table.capacity()) {
            self.entries_moved(target, table, before)?;
        }
        Ok(())
    }

    /// The list and the table changed together.
    fn keys_synced(&mut self, target: &Target, table: &mut HashTable) {
        // A `HashMap` under a set orders the list by its bins, which these
        // changes did not: the next call puts it back in order.
        self.keep_synced(&target.marker, table, target.rule.is_some());
        if !matches!(target.rule, None | Some(KeyRule::Array)) {
            self.host
                .index_collection_keys(&target.marker, if target.kind.map { 2 } else { 1 });
        }
    }

    /// Whether jar code run while the table was out changed the collection (a
    /// `hashCode` that puts into its own map): what was looked up or would be
    /// stored is then of another map.
    fn keys_stale(&self, target: &Target, table: &HashTable) -> bool {
        target.rule.is_some() && self.host.collection_generation(&target.marker) != table.synced
    }

    /// Puts the table of `target` back; `true` when it is stale, which the
    /// next call rebuilds unless an inner one already stored its own.
    fn close_keys(&mut self, target: &Target, mut table: HashTable) -> bool {
        let mut stale = self.keys_stale(target, &table);
        // A table stored meanwhile is that of a call made from jar code.
        let inner = self.host.take_hash_table(&target.marker);
        stale |= inner.is_some();
        if stale {
            if let Some(inner) = inner {
                table = inner;
            } else {
                table.synced = None;
                table.positions = None;
            }
        }
        self.host.store_hash_table(&target.marker, table);
        stale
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
                let walked = table.nodes_walked(None, Some(&collection_item_marker(&stored)));
                self.write_walked(target, table, walked)?;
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
                self.drop_entry(target, table, &stored)?;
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
        let unknown = self.laid_out_unknown(receiver)?;
        if unknown == Some(true) && !hash_collections::order_insensitive(&r.name) {
            return self.count_and_continue(r);
        }
        // `stringPropertyNames` walks the defaults too: each in its own order.
        if r.name == "stringPropertyNames" && self.defaults_order_unknown(receiver)? {
            return self.count_and_continue(r);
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
                    || self.indexes_keys(receiver)
                    || self.asks_stored_values(receiver, &r.name, args) => {}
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
        if let Some(rule @ (KeyRule::Concurrent | KeyRule::Hashtable)) = target.rule {
            // A set over a map calls the map: `put(e, TRUE)`, `containsKey(e)`.
            let thrown = match (target.set, r.name.as_str(), args) {
                (true, "add", [element]) => rejected_null(rule, "put", &[element.clone(), TRUE]),
                (true, "contains", _) => rejected_null(rule, "containsKey", args),
                _ => rejected_null(rule, &r.name, args),
            };
            if let Some(thrown) = thrown {
                return Err(thrown);
            }
        }
        // `ConcurrentHashMap.equals` lets out what a sorted map throws for a key it cannot
        // compare, and the host's scan cannot stand for a comparator.
        if let (Some(KeyRule::Concurrent), false, "equals", [other]) =
            (target.rule, target.set, r.name.as_str(), args)
            && matches!(
                self.host_collection_class(other).as_deref(),
                Some("java/util/TreeMap" | "java/util/concurrent/ConcurrentSkipListMap")
            )
            && !self.compared_alike(other, &target.list)?
        {
            return self.count_and_continue(r);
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
        // `CopyOnWriteArraySet.contains` reads the array it started with.
        let snapshot = target.rule == Some(KeyRule::Array) && r.name == "contains";
        if self.close_keys(&target, table) && !snapshot {
            return self.count_and_continue(r);
        }
        answer
    }

    /// Puts every table `properties` falls back on in its order; `true` when
    /// one of those orders is unknown.
    fn defaults_order_unknown(&mut self, properties: &Value) -> Result<bool, NativeError> {
        let mut unknown = false;
        let mut seen = std::collections::HashSet::new();
        let mut current = expect_ref(properties).cloned();
        while let Some(marker) = current
            && seen.insert(marker.clone())
        {
            current = self.host.properties_defaults_of(&marker);
            if let Some(defaults) = &current {
                let defaults = crate::runtime::jar_object::stored_value(defaults);
                unknown |= self.laid_out_unknown(&defaults)? == Some(true);
            }
        }
        Ok(unknown)
    }

    /// Whether the call is one of a `Hashtable` that compares by the stored
    /// value's `equals`, and a value it asks has its own: any value for a
    /// search, the key's for `remove(k, v)` and `replace(k, v, w)`.
    fn asks_stored_values(&mut self, map: &Value, name: &str, args: &[Value]) -> bool {
        let search = match (name, args.len()) {
            ("contains" | "containsValue", 1) => true,
            ("remove", 2) | ("replace", 3) => false,
            _ => return false,
        };
        if self.host_collection_class(map).as_deref() != Some("java/util/Hashtable") {
            return false;
        }
        if search {
            return self.collection_elements(map).is_ok_and(|entries| {
                entries
                    .iter()
                    .skip(1)
                    .step_by(2)
                    .any(|value| self.value_key(value))
            });
        }
        let get = MethodRef {
            owner: "java/util/Hashtable".into(),
            name: "get".into(),
            descriptor: "(Ljava/lang/Object;)Ljava/lang/Object;".into(),
        };
        self.host
            .invoke_instance(&get, map, &args[..1])
            .is_ok_and(|value| self.value_key(&value))
    }

    /// Whether `map` has an index of its keys, which every member that looks
    /// one up or changes the list then keeps in step.
    fn indexes_keys(&mut self, map: &Value) -> bool {
        // A set over a map is indexed where its map is.
        let source = self
            .host
            .is_set_from_map(map)
            .then(|| self.host.set_from_map_source(map))
            .flatten();
        let Some(marker) = expect_ref(source.as_ref().unwrap_or(map)) else {
            return false;
        };
        let Some(table) = self.host.take_hash_table(marker) else {
            return false;
        };
        let indexed = table.foreign.is_some_and(|rule| rule.layout().is_some());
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
            "remove" | "putAll" => true,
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
        if self.asks_stored_values(&target.list, name, args) {
            return Ok(true);
        }
        // The host compares a `Properties` by identity.
        if name == "equals"
            && self.host_collection_class(&target.list).as_deref() == Some("java/util/Properties")
        {
            return Ok(true);
        }
        // `putAll` into a map that takes no `null`.
        if let ("putAll", [source]) = (name, args)
            && matches!(target.rule, Some(KeyRule::Concurrent | KeyRule::Hashtable))
            && self.host_collection_kind(source) == Some(CollectionKind::Map)
            && self
                .collection_elements(source)?
                .contains(&Value::Ref(None))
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
            ("remove", [_, value]) if rule == KeyRule::Concurrent && *value == null => {
                boolean(false)
            }
            ("remove", [key, value]) => match self.target_find(target, table, key)? {
                None => self.count_and_continue(r),
                Some(None) => boolean(false),
                Some(Some(stored)) => {
                    let current = self.entry_value(target, table, &stored);
                    let matches = self.value_matches(rule, value, &current)?;
                    if matches {
                        // A `null` value is asked for with `containsKey` too.
                        if rule == KeyRule::Weak && current == null && !self.silent_key(key, 0) {
                            self.target_find(target, table, key)?;
                        }
                        // `Map.remove(k, v)`: `remove(k)` looks again.
                        if rule == KeyRule::Weak && !self.silent_key(key, 0) {
                            self.target_find(target, table, key)?;
                        }
                        self.drop_entry(target, table, &stored)?;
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
                        if rule == KeyRule::Weak && old == null && !self.silent_key(key, 0) {
                            self.target_find(target, table, key)?;
                        }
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
                        if rule == KeyRule::Weak && current == null && !self.silent_key(key, 0) {
                            self.target_find(target, table, key)?;
                        }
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
                if self.copy_order_unknown(source)? {
                    return self.count_and_continue(r);
                }
                let entries = self.collection_elements(source)?;
                // `m.putAll(m)`, also through a wrapper: its table is `table`.
                if self.unwrap_collection_view_marker(source).as_ref() != Some(&target.marker) {
                    table.tainted |= self.source_order_unknown(source)?;
                }
                let before = (table.ordered(), table.capacity());
                table.presize(entries.len() / 2)?;
                self.entries_moved(target, table, before)?;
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

    /// Whether the sorted map `sorted` finds the keys of `map` as `equals` would: it is in the
    /// keys' own order, and all of them are strings or boxes of one type.
    fn compared_alike(&self, sorted: &Value, map: &Value) -> Result<bool, NativeError> {
        let mine = self.collection_elements(map)?;
        let theirs = self.collection_elements(sorted)?;
        if mine.is_empty() || theirs.is_empty() {
            return Ok(true);
        }
        // The keys' common type: `None` for one the host cannot compare.
        let kind = |key: &Value| match key {
            Value::Ref(Some(text)) if crate::runtime::value_class::is_plain_string(text) => {
                Some("java/lang/String".to_owned())
            }
            Value::Ref(_) | Value::Host(_) => None,
            boxed => class_of_value(boxed),
        };
        let first = kind(&mine[0]);
        Ok(first.is_some()
            && expect_ref(sorted)
                .is_some_and(|marker| self.host.collection_comparator(marker).is_none())
            && [mine, theirs]
                .iter()
                .all(|map| map.iter().step_by(2).all(|key| kind(key) == first)))
    }

    /// Whether `other` has `value` under `key`, asked as `equals` of `target` does. `None`
    /// where that cannot be told.
    fn other_map_has(
        &mut self,
        target: &Target,
        other: &Value,
        key: &Value,
        value: &Value,
    ) -> Result<Option<bool>, NativeError> {
        let null = Value::Ref(None);
        let Some((present, found)) = self.other_map_get(other, key)? else {
            return Ok(None);
        };
        Ok(Some(if *value == null {
            // `get`, then `containsKey`.
            if target.rule == Some(KeyRule::Weak)
                && !self.silent_key(key, 0)
                && self.other_map_get(other, key)?.is_none()
            {
                return Ok(None);
            }
            present && found == null
        } else if target.rule == Some(KeyRule::Concurrent) {
            found != null && (identical(&found, value) || self.java_equals(&found, value)?)
        } else {
            self.java_equals(value, &found)?
        }))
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
        let silent = self.all_silent(&mine) && self.all_silent(&theirs);
        if mine.len() != theirs.len() {
            // `ConcurrentHashMap.equals` compares entries before it answers.
            if !silent && target.rule == Some(KeyRule::Concurrent) && !theirs.is_empty() {
                return self.count_and_continue(r);
            }
            return boolean(false);
        }
        // Which entry is compared first follows an unmodelled order.
        if !silent && mine.len() > 2 {
            return self.count_and_continue(r);
        }
        let concurrent = target.rule == Some(KeyRule::Concurrent);
        for pair in mine.chunks(2) {
            let [key, value] = pair else { continue };
            let equal = match self.other_map_has(target, other, key, value) {
                // `AbstractMap.equals` and `Hashtable.equals` answer `false` for these.
                Err(error) if !concurrent && hash_bulk::caught_by_abstract_equals(&error) => false,
                equal => match equal? {
                    Some(equal) => equal,
                    None => return self.count_and_continue(r),
                },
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
            let stale = self.close_keys(&target, table);
            return Ok(found?.filter(|_| !stale).map(|found| found.is_some()));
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

    /// Whether putting the entries of the map `source` one by one can show
    /// an order that its list does not have.
    pub(crate) fn copy_order_unknown(&mut self, source: &Value) -> Result<bool, NativeError> {
        let entries = self.collection_elements(source)?;
        Ok(entries.len() > 2
            && !entries.iter().step_by(2).all(|key| self.silent_key(key, 0))
            && self.source_order_unknown(source)?)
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
        let found = self
            .target_find(&target, &table, key)
            .map(|found| found.filter(|_| !self.keys_stale(&target, &table)));
        let answer = found.map(|found| {
            found.map(|found| match found {
                Some(stored) => (true, self.entry_value(&target, &mut table, &stored)),
                None => (false, Value::Ref(None)),
            })
        });
        self.close_keys(&target, table);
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
        if !silent && theirs.len() > 1 && self.source_order_unknown(source)? {
            return self.count_and_continue(r);
        }
        // These maps throw part-way through a `null` element.
        if matches!(target.rule, Some(KeyRule::Concurrent | KeyRule::Hashtable))
            && theirs.contains(&Value::Ref(None))
        {
            return self.count_and_continue(r);
        }
        // The argument is this set (or another over the same map), whose
        // table is out: it holds each of its own elements.
        let itself = self.shares_keys(source, target);
        let mut changed = false;
        match r.name.as_str() {
            "addAll" => {
                for element in &theirs {
                    let added = self.target_add(target, table, element);
                    // `CopyOnWriteArraySet` swaps its array in at the end: a
                    // throw leaves it as it was.
                    if added.is_err()
                        && target.rule == Some(KeyRule::Array)
                        && !self.keys_stale(target, table)
                        && let Some(list) = self.host.collection_vec_mut(&target.marker)
                    {
                        list.truncate(mine.len());
                        self.keys_synced(target, table);
                    }
                    let Some(added) = added? else {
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
                // An empty map with no table yet hashes nothing, and whether it
                // has one is not kept.
                if by_argument
                    && !silent
                    && mine.is_empty()
                    && target.rule == Some(KeyRule::Concurrent)
                {
                    return self.count_and_continue(r);
                }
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
                    _ => !table.order_unknown(),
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
                    self.drop_entry(target, table, element)?;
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
        let silent = self.all_silent(&mine) && self.all_silent(&theirs);
        // `CopyOnWriteArraySet.equals` compares no sizes, and a
        // `ConcurrentHashMap`'s key set looks elements up before it answers.
        if mine.len() != theirs.len()
            && target.rule != Some(KeyRule::Array)
            && (silent || target.rule != Some(KeyRule::Concurrent) || theirs.is_empty())
        {
            return boolean(false);
        }
        if self.shares_keys(other, target) {
            return boolean(true);
        }
        if !silent && theirs.len() > 1 && self.source_order_unknown(other)? {
            return self.count_and_continue(r);
        }
        // `CopyOnWriteArraySet.equals` matches each element once.
        if target.rule == Some(KeyRule::Array) {
            let mut open: Vec<Value> = mine;
            for element in &theirs {
                let mut matched = None;
                for (index, held) in open.iter().enumerate() {
                    if self.objects_equals(element, held)? {
                        matched = Some(index);
                        break;
                    }
                }
                let Some(index) = matched else {
                    return boolean(false);
                };
                open.remove(index);
            }
            return boolean(open.is_empty());
        }
        // `ConcurrentHashMap`'s key set checks both ways round.
        let both = !silent && target.rule == Some(KeyRule::Concurrent);
        for element in &theirs {
            let found = match self.target_find(target, table, element) {
                // `AbstractSet.equals` answers `false` for these.
                Err(error)
                    if target.rule != Some(KeyRule::Concurrent)
                        && hash_bulk::caught_by_abstract_equals(&error) =>
                {
                    return boolean(false);
                }
                found => found?,
            };
            let Some(found) = found else {
                return self.count_and_continue(r);
            };
            if found.is_none() {
                return boolean(false);
            }
        }
        if both {
            // The other way round is in the set's own order.
            if mine.len() > 1 {
                return self.count_and_continue(r);
            }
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
                let parts = match self.host.map_entry_parts(&element) {
                    Some(parts) => Some(parts),
                    None => self.simple_entry_getters(&element)?,
                };
                let Some((key, value)) = parts else {
                    // An entry of the jar's own class.
                    if self
                        .interpreted_object_class(&element)
                        .is_some_and(|class| self.class_is_instance(&class, "java/util/Map$Entry"))
                    {
                        return self.count_and_continue(r);
                    }
                    return Ok(None);
                };
                pairs.push((key, Some(value)));
            }
        }
        let rule = target.rule.unwrap_or(KeyRule::Concurrent);
        // `Hashtable` hashes a `null` key and throws where it comes to it, as
        // the other's key set does.
        let throws = rule == KeyRule::Hashtable || rule == KeyRule::Concurrent && kind == "keySet";
        if !pairs.iter().any(|(key, value)| {
            throws && *key == Value::Ref(None)
                || rule != KeyRule::Concurrent && *value == Some(Value::Ref(None))
                || self.value_key(key)
                || value.as_ref().is_some_and(|value| self.value_key(value))
        }) {
            return Ok(None);
        }
        // Which element is looked up first follows the argument's own order.
        if let [source] = args
            && r.name == "containsAll"
            && pairs.len() > 1
            && !pairs.iter().all(|(key, _)| self.silent_key(key, 0))
            && self.source_order_unknown(source)?
        {
            return self.count_and_continue(r);
        }
        let mut table = self.open_keys(&target)?;
        let answer = self.view_holds(r, &target, &mut table, &pairs);
        if self.close_keys(&target, table) {
            return self.count_and_continue(r);
        }
        answer
    }

    /// Whether `value` is an `AbstractMap.SimpleEntry` the jar made, or a
    /// `SimpleImmutableEntry` of a key or value whose hash can change.
    fn changeable_entry(&mut self, value: &Value) -> Result<bool, NativeError> {
        let class =
            crate::runtime::jar_object::instance_key(value).and_then(crate::runtime::jar_object::marker_class);
        Ok(match class {
            Some(crate::runtime::host_map_entry::SIMPLE_ENTRY) => true,
            Some(crate::runtime::host_map_entry::SIMPLE_IMMUTABLE_ENTRY) => !self
                .simple_entry_getters(value)?
                .is_some_and(|(key, held)| {
                    self.stable_state(&key, 1) && self.stable_state(&held, 1)
                }),
            _ => false,
        })
    }

    /// The key and value of an `AbstractMap.SimpleEntry` (or its immutable
    /// sibling) the jar made.
    fn simple_entry_getters(
        &mut self,
        entry: &Value,
    ) -> Result<Option<(Value, Value)>, NativeError> {
        let mut part = |name: &str| {
            let get = MethodRef {
                owner: "java/util/Map$Entry".into(),
                name: name.into(),
                descriptor: "()Ljava/lang/Object;".into(),
            };
            self.invoke_simple_entry(&get, Some(entry), &[])
        };
        Ok(part("getKey")?.zip(part("getValue")?))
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
            if *key == Value::Ref(None) {
                // A `ConcurrentHashMap`'s entry set answers `false` at once.
                match rule {
                    KeyRule::Hashtable => return Err(null_key_hash()),
                    // `containsAll` answers `false` for a `null` itself.
                    KeyRule::Concurrent if value.is_none() && r.name == "contains" => {
                        return Err(null_key_hash());
                    }
                    KeyRule::Concurrent => return Ok(Some(Value::Int(0))),
                    _ => {}
                }
            }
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
            // These entry sets ask the stored value about a `null` too.
            let matches = if *value == Value::Ref(None)
                && current != Value::Ref(None)
                && rule != KeyRule::Concurrent
            {
                self.java_equals(&current, value)?
            } else {
                self.value_matches(rule, value, &current)?
            };
            if !matches {
                return Ok(Some(Value::Int(0)));
            }
        }
        Ok(Some(Value::Int(1)))
    }

    /// Whether the order `source` hands its entries over in is unknown: that
    /// of the map behind it, where `source` is a view or a wrapper of one.
    fn source_order_unknown(&mut self, source: &Value) -> Result<bool, NativeError> {
        if self.random_order(source) || self.identity_set_order_unknown(source) {
            return Ok(true);
        }
        let root = self.root_map_of_view(source.clone()).0;
        let viewed = expect_ref(&root)
            .filter(|marker| self.host.is_view_copy(marker))
            .and_then(|marker| self.host.view_copy_source(marker))
            .map(|map| {
                self.root_map_of_view(crate::runtime::jar_object::stored_value(&map))
                    .0
            });
        let source = viewed.as_ref().unwrap_or(&root);
        if let Some(unknown) = self.laid_out_unknown(source)? {
            return Ok(unknown);
        }
        if self.hash_table_kind(source).is_none() {
            return Ok(false);
        }
        self.resync_hash_table(source)?;
        let Some(marker) = expect_ref(source).cloned() else {
            return Ok(false);
        };
        Ok(self.host.take_hash_table(&marker).is_some_and(|table| {
            let unknown = table.order_unknown();
            self.host.store_hash_table(&marker, table);
            unknown
        }))
    }

    /// The constructors of the maps and sets this module answers for. A map
    /// takes its table's size from its arguments, and a copy's entries are
    /// put one by one, so the keys are hashed (and merged) as the JDK does.
    fn value_keyed_copy(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.owner == "java/util/concurrent/CopyOnWriteArraySet" {
            return self.array_set_copy(r, receiver, args);
        }
        if r.owner == "java/util/concurrent/CopyOnWriteArrayList"
            && r.descriptor == "([Ljava/lang/Object;)V"
        {
            return self.array_list_of_array(r, receiver, args);
        }
        self.construct_laid_out(r, receiver, args)
    }

    /// `new CopyOnWriteArrayList<>(array)`: a list of its own with the array's elements.
    fn array_list_of_array(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let (Some(marker), [source]) = (expect_ref(receiver).cloned(), args) else {
            return Ok(None);
        };
        let source = self.materialize_host_array(source.clone());
        // A null array, or one an omitted call may have written, is left to
        // the instruction's own checks.
        let Some(elements) = self.owned_array(&source).map(std::borrow::Cow::into_owned) else {
            return Ok(None);
        };
        self.host
            .invoke_instance(&empty_constructor(&r.owner), receiver, &[])?;
        if let Some(list) = self.host.collection_vec_mut(&marker) {
            list.extend(elements);
        }
        Ok(Some(Value::Void))
    }

    /// `new ConcurrentHashMap(...)`, `new Properties(...)`,
    /// `new Hashtable(...)` and `new WeakHashMap(...)`.
    pub(crate) fn construct_laid_out(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let rule = match r.owner.as_str() {
            "java/util/concurrent/ConcurrentHashMap" | "java/util/Properties" => {
                KeyRule::Concurrent
            }
            "java/util/Hashtable" => KeyRule::Hashtable,
            "java/util/WeakHashMap" => KeyRule::Weak,
            _ => return Ok(None),
        };
        let Some(marker) = expect_ref(receiver).cloned() else {
            return Ok(None);
        };
        if r.descriptor == "(Ljava/util/Map;)V"
            && let [source] = args
        {
            return self.copy_laid_out(r, receiver, rule, source);
        }
        let properties = r.owner == "java/util/Properties";
        let (capacity, load_factor) = match (r.descriptor.as_str(), args) {
            ("()V", []) => (properties.then_some(8), 0.75),
            ("(Ljava/util/Properties;)V", [_]) if properties => (Some(8), 0.75),
            ("(I)V", [Value::Int(capacity)]) => (Some(*capacity), 0.75),
            ("(IF)V", [Value::Int(capacity), Value::Float(load)]) => {
                (Some(*capacity), *load as f32)
            }
            (
                "(IFI)V",
                [
                    Value::Int(capacity),
                    Value::Float(load),
                    Value::Int(writers),
                ],
            ) => {
                if *writers <= 0 {
                    return Err(illegal_argument(None));
                }
                // A negative capacity is refused whatever the other is.
                let wanted = if *capacity < 0 {
                    *capacity
                } else {
                    *capacity.max(writers)
                };
                (Some(wanted), *load as f32)
            }
            _ => return Ok(None),
        };
        check_sizes(rule, capacity, load_factor)?;
        let answer = if properties {
            self.host.invoke_instance(r, receiver, args)?
        } else {
            self.host
                .invoke_instance(&empty_constructor(&r.owner), receiver, &[])?
        };
        self.host
            .store_hash_table(&marker, rule.table(capacity, load_factor));
        Ok(Some(answer))
    }

    /// `new ConcurrentHashMap<>(map)` and its kind.
    fn copy_laid_out(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        rule: KeyRule,
        source: &Value,
    ) -> Result<Option<Value>, NativeError> {
        if *source == Value::Ref(None) {
            let name = if rule == KeyRule::Hashtable { "t" } else { "m" };
            return Err(null_pointer(Some(&format!(
                "Cannot invoke \"java.util.Map.size()\" because \"{name}\" is null"
            ))));
        }
        if self.host_collection_kind(source) != Some(CollectionKind::Map)
            || self.collection_uncertain(source)
        {
            return self.count_and_continue(r);
        }
        self.host
            .invoke_instance(&empty_constructor(&r.owner), receiver, &[])?;
        let Some(target) = self.value_target(receiver) else {
            return Ok(None);
        };
        let mappings = self.collection_elements(source)?.len() / 2;
        let mut table = rule.copy_table(mappings);
        table.synced = self.host.collection_generation(&target.marker);
        let add = MethodRef {
            owner: r.owner.clone(),
            name: "putAll".into(),
            descriptor: r.descriptor.clone(),
        };
        let answer = self.value_map_member(
            &add,
            receiver,
            &target,
            &mut table,
            std::slice::from_ref(source),
        );
        if self.close_keys(&target, table) {
            return self.count_and_continue(r);
        }
        answer.map(|_| Some(Value::Void))
    }

    /// `new CopyOnWriteArraySet<>(collection)`.
    fn array_set_copy(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let [source] = args else {
            return Ok(None);
        };
        if r.descriptor != "(Ljava/util/Collection;)V"
            || self.host_collection_kind(source).is_none()
            || self.collection_uncertain(source)
            || !self
                .collection_elements(source)?
                .iter()
                .any(|key| self.value_key(key))
        {
            return Ok(None);
        }
        self.host
            .invoke_instance(&empty_constructor(&r.owner), receiver, &[])?;
        let Some(target) = self.value_target(receiver) else {
            return Ok(None);
        };
        let mut table = self.open_keys(&target)?;
        let add = MethodRef {
            owner: r.owner.clone(),
            name: "addAll".into(),
            descriptor: r.descriptor.clone(),
        };
        let answer = self.value_set_member(&add, receiver, &target, &mut table, args);
        if self.close_keys(&target, table) {
            return self.count_and_continue(r);
        }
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
            Ok(_) if self.keys_stale(&target, &table) => Ok(Some(None)),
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
        let stale = self.close_keys(&target, table);
        answer.map(|answer| if stale { Some(None) } else { answer })
    }

    /// What `compute*`/`merge` leaves in `map`: the new `value` (`None`: the
    /// entry goes) for the node `held`, or for `key` of hash `hash` where
    /// there is none. The list is changed in place. `lengthens` is `false`
    /// for `computeIfPresent`, which never looks at a bin's length.
    pub(crate) fn value_compute_store(
        &mut self,
        map: &Value,
        held: Option<&Value>,
        key: &Value,
        hash: Option<i32>,
        value: Option<Value>,
        lengthens: bool,
    ) -> Result<(), NativeError> {
        let Some(target) = self.value_target(map).filter(|target| !target.set) else {
            return Ok(());
        };
        let mut table = self.open_keys(&target)?;
        // The function may have taken the node out meanwhile.
        let held = held.filter(|held| self.entry_position(&target, &mut table, held).is_some());
        // `push_entry` looks at the length itself.
        let walked = match (held, &value) {
            (None, Some(_)) => 0,
            _ if !lengthens => 0,
            _ => table.nodes_walked(hash, held.map(collection_item_marker).as_deref()),
        };
        let result = match (held, value) {
            (Some(stored), Some(value)) => {
                self.set_entry_value(&target, &mut table, stored, value);
                Ok(())
            }
            (Some(stored), None) => self.drop_entry(&target, &mut table, stored),
            (None, Some(value)) => self.push_entry(&target, &mut table, key, hash, Some(value)),
            (None, None) => Ok(()),
        };
        let result = result.and_then(|()| self.write_walked(&target, &mut table, walked));
        self.host.store_hash_table(&target.marker, table);
        result
    }
}

fn empty_constructor(owner: &str) -> MethodRef {
    MethodRef {
        owner: owner.into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
    }
}

fn illegal_argument(message: Option<String>) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/IllegalArgumentException".into(),
        message,
        frame: None,
    }
}

/// The sizes a constructor refuses, with what it says of them.
fn check_sizes(rule: KeyRule, capacity: Option<i32>, load: f32) -> Result<(), NativeError> {
    let says = |text: String| (rule != KeyRule::Concurrent).then_some(text);
    if let Some(capacity) = capacity.filter(|capacity| *capacity < 0) {
        let name = if rule == KeyRule::Weak {
            "Initial Capacity"
        } else {
            "Capacity"
        };
        return Err(illegal_argument(says(format!(
            "Illegal {name}: {capacity}"
        ))));
    }
    if load <= 0.0 || load.is_nan() {
        let name = if rule == KeyRule::Weak {
            "Load factor"
        } else {
            "Load"
        };
        let load = format_java_float32(f64::from(load));
        return Err(illegal_argument(says(format!("Illegal {name}: {load}"))));
    }
    Ok(())
}

/// Whether the `null` the `getfield` at `at` reads of the field `name` is
/// never dereferenced: the method tests that field against `null` itself, or
/// this value only goes into a varargs array, a reference comparison or a
/// method of `Objects`.
fn null_tolerated(file: &ClassFile, code: &[u8], at: usize, name: &str) -> bool {
    let guarded = |at: usize| matches!(code.get(at + 3), Some(0xc6 | 0xc7));
    let mut pc = 0;
    while pc < code.len() {
        let Some(length) = crate::runtime::reference_identity::instruction_length(code, pc) else {
            return false;
        };
        let index = |pc: usize| Some(u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]));
        if code[pc] == 0xb4
            && guarded(pc)
            && index(pc)
                .and_then(|index| file.field_ref(index).ok())
                .is_some_and(|field| field.name == name)
        {
            return true;
        }
        pc += length;
    }
    // Past what loads the other operand: locals, casts and its fields.
    let mut next = at + 3;
    loop {
        match code.get(next) {
            Some(0x2a..=0x2d) => next += 1,
            Some(0x19) => next += 2,
            Some(0xc0) => next += 3,
            // A field read right after the load of its object; right after
            // the first read it dereferences the `null`.
            Some(0xb4) if next > at + 3 => next += 3,
            _ => break,
        }
    }
    match code.get(next) {
        Some(0x53 | 0xa5 | 0xa6) => true,
        Some(0xb8) => code
            .get(next + 1..next + 3)
            .and_then(|index| {
                file.method_ref(u16::from_be_bytes([index[0], index[1]]))
                    .ok()
            })
            .is_some_and(|call| call.owner == "java/util/Objects"),
        _ => false,
    }
}

/// The JDK methods a silent `equals` or `hashCode` may call.
fn quiet_jdk_call(owner: &str, name: &str) -> bool {
    match owner {
        "java/lang/Object" => matches!(name, "getClass" | "hashCode" | "equals"),
        "java/lang/String" => matches!(
            name,
            "hashCode" | "equals" | "equalsIgnoreCase" | "compareTo" | "length" | "isEmpty"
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

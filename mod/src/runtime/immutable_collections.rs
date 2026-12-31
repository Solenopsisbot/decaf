//! `Set.of`/`Map.of`/`Map.ofEntries` and `IdentityHashMap`, as JDK 25 runs
//! them: what is exact and what no run can reproduce.
//!
//! `Set.of`, `Map.of` and `Map.ofEntries` build `ImmutableCollections`'
//! `Set12`/`SetN`/`Map1`/`MapN`. Their duplicate checks and lookups are
//! deterministic: `Set12` compares `e0.equals(e1)`, and `SetN`/`MapN` place
//! each element by `probe`, linear probing from `floorMod(hashCode, buckets)`
//! over twice as many buckets as elements, calling `equals` on each occupied
//! slot. The host found keys by marker, so `Set.of(new Key(1), new Key(1))`
//! built a two-element set instead of throwing "duplicate element:
//! Key[id=1]". This module runs those bodies and keeps each set's probe
//! layout beside it, so `contains`/`get`/`containsKey`/`containsValue`/
//! `hashCode`/`equals` call the elements' `hashCode` and `equals` as the JDK
//! does.
//!
//! Their **iteration order** is not reproducible: `SetN`/`MapN` iterators
//! start at a slot chosen from `SALT32L`, and `Set12`/`MapN` reverse when
//! `REVERSE`, both random per JVM run. So a call that shows the order of a
//! `Set.of`/`Map.of` with two or more elements (`iterator`, `forEach`,
//! `toString`, `stream`, passing it to a host model) is counted.
//!
//! The varargs factories (`List.of(E...)`, `Set.of(E...)`,
//! `Map.ofEntries(Entry...)`) used to keep the varargs array as one element;
//! their elements are now the array's. `Set.copyOf`/`Map.copyOf` of jar
//! elements (a `HashSet` copy, then `Set.of`) are counted.
//!
//! An `IdentityHashMap` compares keys with `==`. A jar object's identity is
//! its marker, but two equal strings or boxes may or may not be the same
//! object, so a lookup by a string or box whose equal value is a key is
//! counted, as is the map's iteration (identity hashes).

use super::*;
use object_methods::Equality;

// The classes `Set.of`/`Map.of` make (`java_immutable.rs`): one or two
// elements (one entry) are a `Set12` (`Map1`), which compares in order, any
// other count a probed `SetN` (`MapN`).
const SETS: &[&str] = &[
    "java/util/ImmutableCollections$SetN",
    "java/util/ImmutableCollections$Set12",
];
const MAPS: &[&str] = &[
    "java/util/ImmutableCollections$MapN",
    "java/util/ImmutableCollections$Map1",
];
const IDENTITY_MAP: &str = "java/util/IdentityHashMap";
const IDENTITY_SET: &str = "java/util/Collections$SetFromMap";

/// A read-only lookup of a `Collection`, `List` or `Map`.
fn is_lookup(r: &MethodRef) -> bool {
    matches!(
        (r.name.as_str(), r.descriptor.as_str()),
        ("get", "(Ljava/lang/Object;)Ljava/lang/Object;")
            | (
                "getOrDefault",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"
            )
            | (
                "containsKey" | "containsValue" | "contains",
                "(Ljava/lang/Object;)Z"
            )
            | ("containsAll", "(Ljava/util/Collection;)Z")
            | ("indexOf" | "lastIndexOf", "(Ljava/lang/Object;)I")
    )
}

/// A `SetN`/`MapN` probe table: each bucket's element (a map's key), the
/// value itself, so a handle keeps the origin that says which object it is
/// (`Set.of(h, h)` throws). `unknown`: an element with an identity hash sits
/// at a slot no run can name.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ProbeTable {
    slots: Vec<Option<Value>>,
    /// Each slot's key's `hashCode()` as it was when the table was laid out
    /// (`None`: an identity hash no run can name). A stored key is never
    /// hashed again: that would run the key's own `hashCode` a second time.
    hashes: Vec<Option<i32>>,
    unknown: bool,
}

impl ProbeTable {
    /// The hash `slot`'s key had when the table was laid out.
    fn hash_at(&self, slot: usize) -> Option<i32> {
        self.hashes.get(slot).copied().flatten()
    }

    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        for value in self.slots.iter().flatten() {
            crate::runtime::heap::visit_value_texts(value, |t| out.push(t));
        }
    }
}

/// Where `probe` ends.
enum Probe {
    Found(usize),
    Empty(usize),
    Unknown,
}

/// Whether two keys equal by `equals` are proved to hash alike, so that
/// Java's probe from one's slot meets the other: both hashes known and
/// equal, or both unknown but one object. A known hash against an unknown
/// one, or two unknown hashes of different objects, prove nothing: an
/// identity set equals a value set by `equals` and hashes by its keys'
/// identity hashes.
fn proved_hash_alike(
    key_hash: Option<i32>,
    stored_hash: Option<i32>,
    key: &Value,
    stored: &Value,
) -> bool {
    match (key_hash, stored_hash) {
        (Some(key_hash), Some(stored_hash)) => key_hash == stored_hash,
        (None, None) => matches!(
            (key, stored),
            (Value::Host(key), Value::Host(stored)) if key.same_object(stored) == Some(true)
        ),
        _ => false,
    }
}

/// Comparison of two values under Java reference identity (`==`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IdentityMatch {
    Same,
    Different,
    Unknown,
}

/// Key and value allocation provenance tracked for one `IdentityHashMap` (or
/// `IdentityHashSet`), stamped with the host `CollectionStore` generation at
/// which those tokens were stored. Any mutation outside this module (e.g.
/// `Map.Entry.setValue`, `Iterator.remove`, `replaceAll`, view mutators, or
/// `Collections.synchronizedMap`) advances the host generation and
/// automatically invalidates stale tokens on read.
#[derive(Clone, Debug, Default)]
pub(crate) struct IdentityCollectionTokens {
    generation: Option<u64>,
    keys: Vec<reference_identity::CallIdentity>,
    values: Vec<reference_identity::CallIdentity>,
}

/// Classification of an identity collection or view over one for exact
/// `equals`/`hashCode` semantics.
pub(crate) enum IdentityCollectionKind {
    /// `IdentityHashMap` (directly or through `unmodifiableMap`/`synchronizedMap`).
    Map(Value),
    /// `Sets.newIdentityHashSet()` (`Collections$SetFromMap` standalone, or
    /// wrapped by `unmodifiableSet`/`synchronizedSet`).
    Set(Value),
    /// `IdentityHashMap.keySet()` (or wrapped by `unmodifiableSet`/`synchronizedSet`).
    KeySet(Value),
    /// `IdentityHashMap.entrySet()` (or wrapped by `unmodifiableSet`/`synchronizedSet`).
    EntrySet(Value),
    /// `IdentityHashMap.values()` (or wrapped by `unmodifiableCollection`/`synchronizedCollection`).
    Values(Value),
}

/// Per-invocation identity epoch and allocation provenance for
/// `IdentityHashMap` / `IdentityHashSet`.
///
/// Any counted unknown call that is not provably unable to run jar code or
/// touch Java state bumps `epoch`. Each freshly constructed identity
/// collection stores its `(run_id, known_epoch)` inside `CollectionStore` so
/// removal, epoch bumps, and GC prune it automatically; derived handles
/// (views, live entries, iterators, list iterators, enumerations, spliterators,
/// streams and their stages) resolve their root directly from their own
/// host/runtime state with no separate side map.
#[derive(Clone, Debug, Default)]
pub(crate) struct IdentityCollections {
    run_id: u64,
    pub(crate) epoch: u64,
    tokens: std::collections::BTreeMap<String, IdentityCollectionTokens>,
}

fn same_handle(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Host(left), Value::Host(right)) => left.same_object(right) == Some(true),
        _ => a == b && crate::runtime::jar_object::object_key(a).is_some(),
    }
}

/// The JVM's helpful message for `o.equals(..)` on a null `o`
/// (`Set12.contains`, `Map1.get`/`containsKey`/`containsValue`).
fn null_receiver() -> NativeError {
    thrown(
        "java/lang/NullPointerException",
        Some("Cannot invoke \"Object.equals(Object)\" because \"o\" is null".into()),
    )
}

pub(crate) fn contains_all_null(class: Option<&str>) -> NativeError {
    // `AbstractCollection` iterates its argument; the empty list and set only
    // ask it whether it is empty.
    let member = match class {
        Some("java/util/Collections$EmptyList" | "java/util/Collections$EmptySet") => "isEmpty",
        _ => "iterator",
    };
    thrown(
        "java/lang/NullPointerException",
        Some(format!(
            "Cannot invoke \"java.util.Collection.{member}()\" because \"c\" is null"
        )),
    )
}

fn thrown(class: &str, message: Option<String>) -> NativeError {
    NativeError::UncaughtException {
        class: class.into(),
        message,
        frame: None,
    }
}

/// The synthetic field a collection marker carries once a counted call may have changed it
/// (#464): every later call on it is counted too.
const UNCERTAIN_FIELD: &str = "#collectionUncertain";

/// The collection members that may change their collection.
fn mutates(name: &str) -> bool {
    matches!(
        name,
        "put"
            | "putAll"
            | "putIfAbsent"
            | "remove"
            | "replace"
            | "replaceAll"
            | "compute"
            | "computeIfAbsent"
            | "computeIfPresent"
            | "merge"
            | "add"
            | "addAll"
            | "removeAll"
            | "retainAll"
            | "removeIf"
            | "clear"
            | "setValue"
    )
}

impl<H: Host> Runtime<'_, H> {
    fn uncertain_marker(value: &Value) -> Option<&str> {
        match value {
            Value::Host(handle) => Some(handle.key()),
            _ => expect_ref(value).map(String::as_str),
        }
    }

    fn uncertain_key(collection: &Value) -> Option<String> {
        Self::uncertain_marker(collection).map(|marker| format!("{marker}|{UNCERTAIN_FIELD}"))
    }

    fn is_identity_collection(&self, collection: &Value) -> bool {
        matches!(
            self.host_collection_class(collection).as_deref(),
            Some(IDENTITY_MAP | IDENTITY_SET)
        ) && !self.host.is_set_from_map(collection)
    }

    fn collection_known_epoch(&self, marker: &str) -> u64 {
        self.host
            .identity_known_epoch(marker)
            .filter(|&(run_id, _)| run_id == self.identity_collections.run_id)
            .map_or(0, |(_, epoch)| epoch)
    }

    /// Record that a freshly constructed identity collection starts with fully
    /// known contents at the current runtime epoch.
    pub(crate) fn note_fresh_identity_collection(&mut self, collection: &Value) {
        if let Some(marker) = crate::runtime::jar_object::object_key(collection) {
            let epoch = self.identity_collections.epoch;
            if epoch > 0 {
                self.host
                    .set_identity_known_epoch(marker, self.identity_collections.run_id, epoch);
            }
            self.identity_collections.tokens.remove(marker);
        }
    }

    /// Advance the invocation's identity epoch after a counted unknown call
    /// that could have run jar bytecode or mutated Java state, invalidating
    /// every pre-existing identity collection (static, deep, captured, or
    /// host-held) without any reachability walk.
    pub(crate) fn bump_identity_epoch(&mut self) {
        if self.identity_collections.run_id == 0 {
            self.identity_collections.run_id = self.host.next_identity_run();
        } else {
            self.host.clear_identity_known_epochs();
        }
        self.identity_collections.epoch = self.identity_collections.epoch.saturating_add(1);
        self.identity_collections.tokens.clear();
    }

    /// Whether a counted unknown call is provably unable to run jar bytecode or
    /// touch any Java collection or static state: either a host-modelled `final`
    /// pure value-domain JDK class, or a compile-only external static `void`
    /// sink outside the jar, linked jars, platform/JDK/game packages, and
    /// modelled libraries (e.g. host-boundary marks like `HookSink.mark(...)`),
    /// when receiver and arguments contain no jar objects, lambdas, collections,
    /// arrays, or host handles at all.
    pub(crate) fn counted_call_is_identity_inert(
        &self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> bool {
        // A member of the shared pure-JDK allow-list (`pure_jdk.rs`) touches
        // no identity collection: `Thread.setUncaughtExceptionHandler` only
        // stores its handler in the thread, and a JDK constructor over inert
        // operands only fills the new object.
        if self.pure_jdk_call(r, receiver, args).is_some() {
            return true;
        }
        // A reflective method lookup (#741) reads class metadata: it runs no
        // jar code and changes no collection.
        if r.owner == "java/lang/Class"
            && matches!(r.name.as_str(), "getMethod" | "getDeclaredMethod")
        {
            return true;
        }
        let is_inert_operand = |value: &Value| self.pure_jdk_operand(value);
        if !(receiver.is_none_or(is_inert_operand) && args.iter().all(is_inert_operand)) {
            return false;
        }
        if self.has_class(&r.owner)
            || self.linked.contains_key(&r.owner)
            || receiver.is_some_and(crate::runtime::jar_object::is_object)
        {
            return false;
        }
        // Compile-only external static `void` sinks (not in the jar, linked
        // jars, platform/JDK/game packages, or modelled libraries) taking only
        // inert primitive/null/plain-String arguments stay counted in
        // `unknown_host_calls` without bumping the identity epoch and neutering
        // unrelated `IdentityHashMap`s in the same firing (matching
        // `HashMap`/`HashSet` and jar statics).
        if receiver.is_none()
            && !host_models_class(&r.owner)
            && !self.host.models_class(&r.owner)
            && !jvm_dispatch::library_modelled(&r.owner)
            && !r.owner.starts_with("org/spongepowered/")
            && r.descriptor.ends_with(")V")
        {
            return true;
        }
        if !self.host.models_class(&r.owner) {
            return false;
        }
        // Only `final` JDK value classes (no jar subclassing possible; excludes
        // non-final value types such as `BigInteger` / `BigDecimal`), the same
        // list the reachable taint exempts (`pure_jdk.rs`, which justifies each).
        crate::runtime::pure_jdk::is_pure_value_class(&r.owner)
    }

    /// Fast O(1) gate for whether any collection in this runtime or host has
    /// been tainted (or the identity epoch has advanced).
    pub(crate) fn has_any_uncertain_collection(&self) -> bool {
        self.heap_flags & crate::runtime::heap::HEAP_FLAG_UNCERTAIN_COLLECTION != 0
            || self.identity_collections.epoch != 0
            || self.host.has_uncertain_collections()
    }

    /// Whether a counted call may have changed `collection` (#464), either
    /// directly, via a host fallback taint, or via a runtime-wide identity
    /// epoch bump.
    pub(crate) fn collection_uncertain(&self, collection: &Value) -> bool {
        let has_marked = self.heap_flags & crate::runtime::heap::HEAP_FLAG_UNCERTAIN_COLLECTION != 0;
        let has_host_marked = self.host.has_uncertain_collections();
        let current_epoch = self.identity_collections.epoch;
        if !has_marked && !has_host_marked && current_epoch == 0 {
            return false;
        }
        if has_marked
            && self
                .fields
                .contains_key(crate::runtime::reachable_taint::ALL_UNCERTAIN)
            && (self.host_collection_kind(collection).is_some()
                || self.host.holds_collection(collection)
                || self.mutable_entry_reachable(collection)
                || crate::runtime::host_array::array_key(collection).is_some()
                || matches!(collection, Value::Host(handle) if handle.kind() == HostKind::GuavaMultimap))
            && !expect_ref(collection)
                .is_some_and(|marker| self.host.collection_contents_fixed(marker))
            && !crate::runtime::host_array::array_key(collection)
                .is_some_and(|key| self.is_unreachable_static_array(key))
        {
            return true;
        }
        if has_marked
            && Self::uncertain_key(collection).is_some_and(|key| self.fields.contains_key(&key))
        {
            return true;
        }
        // A view of an array an opaque callee may have written (`tainted_arrays.rs`).
        if has_marked && self.views_tainted_array(collection) {
            return true;
        }
        if has_host_marked
            && Self::uncertain_marker(collection)
                .is_some_and(|marker| self.host.is_host_collection_uncertain(marker))
        {
            return true;
        }
        if current_epoch == 0 || !self.is_identity_collection(collection) {
            return false;
        }
        let known = crate::runtime::jar_object::object_key(collection)
            .map(|marker| self.collection_known_epoch(marker))
            .unwrap_or(0);
        known < current_epoch
    }

    /// Resolve an identity collection or ANY handle derived from one (views,
    /// live/wrapped entries, iterators, list iterators, enumerations,
    /// spliterators, streams and their intermediate stages,
    /// `Collections.unmodifiable*`/`synchronized*`/`reversed`/`subList`
    /// wrappers) directly from the handle's own host/runtime state.
    pub(crate) fn identity_root_marker(&self, value: &Value) -> Option<String> {
        self.identity_root_marker_depth(value, 0)
    }

    fn identity_root_marker_depth(&self, value: &Value, depth: usize) -> Option<String> {
        if depth >= MAX_SUPERCLASS_WALK {
            return None;
        }
        match value {
            Value::Void
            | Value::Int(_)
            | Value::Long(_)
            | Value::Float(_)
            | Value::Boxed(_)
            | Value::Ref(None) => return None,
            Value::Ref(Some(text)) if value_class::is_plain_string(text) => return None,
            _ => {}
        }
        if self.collection_uncertain(value) || self.is_identity_collection(value) {
            return Self::uncertain_marker(value).map(str::to_owned);
        }
        // Live or wrapped `Map.Entry` handles (from `forEach`, `iterator().next()`,
        // `toArray(T[])`, `compute`/`merge`, etc.). Detached copies (`SimpleEntry`,
        // `SimpleImmutableEntry`, `KeyValueHolder`) have neither link and return `None`.
        if let Some(inner) = self.host.unwrapped_view_entry(value) {
            return self.identity_root_marker_depth(&inner, depth + 1);
        }
        if let Some(map_marker) = self.host.map_entry_source(value) {
            return self.identity_root_marker_depth(
                &crate::runtime::jar_object::stored_value(&map_marker),
                depth + 1,
            );
        }
        if let Value::Host(handle) = value {
            match handle.kind() {
                crate::runtime::host_ref::HostKind::Iterator => {
                    let origin = self.host.host_iterator_origin(handle.key())?;
                    return self.identity_root_marker_depth(&origin, depth + 1);
                }
                crate::runtime::host_ref::HostKind::ListIterator => {
                    let origin = self.host.list_iterator_source(handle.key())?;
                    return self.identity_root_marker_depth(&origin, depth + 1);
                }
                crate::runtime::host_ref::HostKind::Enumeration => {
                    let origin = self.host.enumeration_source(handle.key())?;
                    return self.identity_root_marker_depth(&origin, depth + 1);
                }
                crate::runtime::host_ref::HostKind::Spliterator => {
                    let origin = self.pipelines.splits.source_of(handle.key())?;
                    return self.identity_root_marker_depth(&origin, depth + 1);
                }
                _ => {}
            }
        }
        if let Some(wrapped) = self.host.synchronized_wrapped(value) {
            return self.identity_root_marker_depth(&wrapped, depth + 1);
        }
        if let Some(source_map) = self.host.set_from_map_source(value) {
            return self.identity_root_marker_depth(&source_map, depth + 1);
        }
        let marker = expect_ref(value)?;
        if let Some((array, _, _, _)) = self.host.array_view_of(marker) {
            return self.identity_root_marker_depth(&crate::runtime::host_array::handle(array), depth + 1);
        }
        if let Some(inner) = self.host.unmodifiable_view_source(marker) {
            return self
                .identity_root_marker_depth(&crate::runtime::jar_object::stored_value(&inner), depth + 1);
        }
        if let Some(source) = self.host.view_copy_source(marker) {
            return self
                .identity_root_marker_depth(&crate::runtime::jar_object::stored_value(&source), depth + 1);
        }
        if let Some(source) = self.bimap_view_source_of(marker) {
            return self.identity_root_marker_depth(&source, depth + 1);
        }
        if let Some(base) = self.host.reversed_view_source(marker) {
            return self
                .identity_root_marker_depth(&crate::runtime::jar_object::stored_value(&base), depth + 1);
        }
        if let Some(link) = self.host.sub_list_link(marker) {
            return self.identity_root_marker_depth(
                &crate::runtime::jar_object::stored_value(link.parent()),
                depth + 1,
            );
        }
        if self.is_live_stream(marker) {
            let root = self.pipelines.root_stream(marker);
            for origin in self.pipelines.source_origins(root).into_iter().flatten() {
                if let Some(found) = self.identity_root_marker_depth(&origin, depth + 1) {
                    return Some(found);
                }
            }
            if let Some(origin) = self
                .streams
                .get(root)
                .and_then(|entry| entry.origin.as_ref())
            {
                return self.identity_root_marker_depth(origin, depth + 1);
            }
        }
        None
    }

    /// Resolve `value` (an identity collection or ANY handle derived from one)
    /// to its root identity collection whenever that root is uncertain.
    pub(crate) fn uncertain_identity_root(&self, value: &Value, r: &MethodRef) -> Option<Value> {
        if !self.has_any_uncertain_collection() {
            return None;
        }
        if r.name == "getClass" {
            return None;
        }
        // `UnmodifiableEntry.setValue` always throws `UnsupportedOperationException`
        // regardless of backing-map contents.
        if r.name == "setValue" && self.host.unwrapped_view_entry(value).is_some() {
            return None;
        }
        // An `Arrays.asList` view cannot change length, and its `set` stores one
        // element whatever the others hold.
        if matches!(r.name.as_str(), "size" | "isEmpty" | "set")
            && crate::runtime::expect_ref(value)
                .is_some_and(|marker| self.host.array_view_of(marker).is_some())
        {
            return None;
        }
        if self.collection_uncertain(value) {
            return Some(value.clone());
        }
        let root_marker = self.identity_root_marker(value)?;
        let root_value = crate::runtime::jar_object::stored_value(&root_marker);
        self.collection_uncertain(&root_value).then_some(root_value)
    }

    /// Resolve `value` or any nested collection, `Map.Entry`, `Optional`,
    /// `Pair`, object array, or jar object instance field reachable from it to
    /// a tainted root collection. Bounded by depth and a `visited` list so
    /// self-containing objects or collections never loop.
    #[inline(never)]
    pub(crate) fn uncertain_reachable(&self, value: &Value, r: &MethodRef) -> Option<Value> {
        if !self.has_any_uncertain_collection() || r.name == "getClass" {
            return None;
        }
        let mut visited = Vec::new();
        self.uncertain_reachable_depth(value, r, 0, &mut visited)
    }

    /// HashMap.containsKey only compares keys. A value's opaque nested
    /// collection cannot affect that search, but unknown map contents or a
    /// key's user-defined equality still can. Restrict this to concrete JDK
    /// maps, whose containsKey cannot be a jar override inspecting values.
    #[inline(never)]
    fn uncertain_receiver_elements(&self, receiver: &Value, r: &MethodRef) -> Option<Value> {
        if r.name == "containsKey"
            && r.descriptor == "(Ljava/lang/Object;)Z"
            && matches!(
                crate::runtime::jar_object::object_class(receiver),
                Some("java/util/HashMap" | "java/util/LinkedHashMap")
            )
            && let Ok(entries) = crate::runtime::runtime_collection_values(self.host, receiver)
        {
            return self.uncertain_identity_root(receiver, r).or_else(|| {
                entries
                    .iter()
                    .step_by(2)
                    .find_map(|key| self.uncertain_reachable(key, r))
            });
        }
        self.uncertain_reachable(receiver, r)
    }

    fn uncertain_reachable_depth(
        &self,
        value: &Value,
        r: &MethodRef,
        depth: usize,
        visited: &mut Vec<String>,
    ) -> Option<Value> {
        if depth >= 16 {
            return None;
        }
        match value {
            Value::Void
            | Value::Int(_)
            | Value::Long(_)
            | Value::Float(_)
            | Value::Boxed(_)
            | Value::Ref(None) => return None,
            Value::Ref(Some(text)) if value_class::is_plain_string(text) => return None,
            _ => {}
        }
        if let Some(root) = self.uncertain_identity_root(value, r) {
            return Some(root);
        }
        if let Some(key) = crate::runtime::host_array::array_key(value)
            && let Some(data) = self.arrays.get(key)
        {
            if visited.iter().any(|seen| seen == key) {
                return None;
            }
            visited.push(key.to_owned());
            for element in data.references() {
                if let Some(root) = self.uncertain_reachable_depth(element, r, depth + 1, visited) {
                    return Some(root);
                }
            }
            return None;
        }
        if let Some((entry_key, entry_val)) = self.host.map_entry_parts(value) {
            return self
                .uncertain_reachable_depth(&entry_key, r, depth + 1, visited)
                .or_else(|| self.uncertain_reachable_depth(&entry_val, r, depth + 1, visited));
        }
        if let Some(inner) = self.host.unwrapped_view_entry(value) {
            return self.uncertain_reachable_depth(&inner, r, depth + 1, visited);
        }
        if let Some(payload) = optional_payload(value) {
            return self.uncertain_reachable_depth(&payload, r, depth + 1, visited);
        }
        if let Some((first, second)) =
            crate::runtime::host_codec::pair_parts(value).or_else(|| self.dfu_pair_subclass_state(value))
        {
            return self
                .uncertain_reachable_depth(&first, r, depth + 1, visited)
                .or_else(|| self.uncertain_reachable_depth(&second, r, depth + 1, visited));
        }
        let marker = expect_ref(value)?;
        if visited.iter().any(|seen| seen == marker) {
            return None;
        }
        let is_collection = self.host_collection_kind(value).is_some()
            || self.host.has_mutable_collection(marker)
            || self.host.is_view_copy(marker);
        let jar_class = crate::runtime::jar_object::object_class(value)
            .or_else(|| {
                self.enum_constants
                    .get(marker)
                    .map(|(class, _)| class.as_str())
            })
            .filter(|class| self.class(class).is_some())
            .map(str::to_owned);
        let commons_pair_left = self
            .fields
            .get(&format!(
                "{marker}|org/apache/commons/lang3/tuple/ImmutablePair#leftLjava/lang/Object;"
            ))
            .cloned();
        if is_collection || jar_class.is_some() || commons_pair_left.is_some() {
            visited.push(marker.to_owned());
        }
        if is_collection && let Ok(elements) = crate::runtime::runtime_collection_values(self.host, value) {
            for element in &elements {
                if let Some(root) = self.uncertain_reachable_depth(element, r, depth + 1, visited) {
                    return Some(root);
                }
            }
        }
        if let Some(left) = commons_pair_left {
            if let Some(root) = self.uncertain_reachable_depth(&left, r, depth + 1, visited) {
                return Some(root);
            }
            if let Some(right) = self.fields.get(&format!(
                "{marker}|org/apache/commons/lang3/tuple/ImmutablePair#rightLjava/lang/Object;"
            )) && let Some(root) = self.uncertain_reachable_depth(right, r, depth + 1, visited)
            {
                return Some(root);
            }
        }
        if let Some(class) = jar_class
            && let Some(instance_key) = crate::runtime::jar_object::instance_key(value)
        {
            return self.uncertain_reachable_jar_fields(instance_key, &class, r, depth, visited);
        }
        None
    }

    /// Walk instance reference/array fields of a jar object (and its jar
    /// superclasses) looking for a tainted collection.
    #[inline(never)]
    fn uncertain_reachable_jar_fields(
        &self,
        instance_key: &str,
        class: &str,
        r: &MethodRef,
        depth: usize,
        visited: &mut Vec<String>,
    ) -> Option<Value> {
        let mut current = class.to_owned();
        for _ in 0..MAX_SUPERCLASS_WALK {
            let Some(file) = self.class(&current) else {
                break;
            };
            for field in &file.fields {
                if field.access & 0x0008 != 0 || !field.descriptor.starts_with(['L', '[']) {
                    continue;
                }
                let mut key = String::with_capacity(
                    instance_key.len()
                        + current.len()
                        + field.name.len()
                        + field.descriptor.len()
                        + 2,
                );
                key.push_str(instance_key);
                key.push('|');
                key.push_str(&current);
                key.push('#');
                key.push_str(&field.name);
                key.push_str(&field.descriptor);
                if let Some(val) = self.fields.get(&key)
                    && let Some(root) = self.uncertain_reachable_depth(val, r, depth + 1, visited)
                {
                    return Some(root);
                }
            }
            if file.super_name.is_empty() || file.super_name == current {
                break;
            }
            current = file.super_name.clone();
        }
        None
    }

    /// Check whether an `Object[]` array directly holds a tainted collection or
    /// derived view/entry handle (for array unpackers such as `List.of(Object[])`,
    /// `Arrays.asList`, `Arrays.copyOf`, `Arrays.stream`, `Collections.addAll`).
    #[inline(never)]
    fn uncertain_direct_array_element(&self, value: &Value, r: &MethodRef) -> Option<Value> {
        let key = crate::runtime::host_array::array_key(value)?;
        if self.collection_uncertain(value) {
            return Some(value.clone());
        }
        let data = self.arrays.get(key)?;
        data.references()
            .iter()
            .find_map(|element| self.uncertain_identity_root(element, r))
    }

    /// Whether this call runs a `java/lang/Object` or `java/lang/Enum` member
    /// that reads only identity, name or ordinal, never instance fields. If
    /// so, a tainted collection reachable through the receiver's fields can't
    /// change its answer, and walking them would only over-count (#687 review
    /// 3).
    ///
    /// The method resolves from the named owner for `invokespecial`
    /// (`super.equals(this)`), and from the receiver's jar class for
    /// `invokevirtual`/`invokeinterface`. Callers only ask after
    /// `resolves_to_jar_body` said no, so no jar class in the chain overrides
    /// the member. The chain must reach `Object` or `Enum` with no other JDK
    /// class in between: a jar class extending `HashMap` inherits a
    /// `toString`/`equals` that DOES read contents, so it gets `false`.
    ///
    /// The members (JDK 25 bytecode):
    /// - `Object.equals`: `this == obj`.
    /// - `Object.hashCode`: the identity hash.
    /// - `Enum.equals`/`hashCode` (final): identity.
    /// - `Enum.toString`/`name`: the `name` field.
    /// - `Enum.ordinal`/`compareTo` (final): `ordinal`.
    ///
    /// `Object.toString` is left out on purpose: it calls `this.hashCode()`
    /// virtually, and a jar override of `hashCode` may read the tainted field.
    #[inline(never)]
    fn identity_only_member(&self, r: &MethodRef, op: u8, receiver: Option<&Value>) -> bool {
        let start = match op {
            0xb7 => r.owner.clone(),
            0xb6 | 0xb9 => match receiver.and_then(|value| self.jar_object_class(value)) {
                Some(class) => class,
                None => return false,
            },
            _ => return false,
        };
        let mut current = start;
        let mut root = None;
        for _ in 0..MAX_SUPERCLASS_WALK {
            if matches!(current.as_str(), "java/lang/Object" | "java/lang/Enum") {
                root = Some(current);
                break;
            }
            // Any other JDK or platform class may read its contents.
            if ["java/", "javax/", "jdk/", "sun/"]
                .iter()
                .any(|prefix| current.starts_with(prefix))
            {
                return false;
            }
            let Some(file) = self.class(&current) else {
                return false;
            };
            if file.super_name.is_empty() || file.super_name == current {
                return false;
            }
            current = file.super_name.clone();
        }
        let Some(root) = root else {
            return false;
        };
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("equals", "(Ljava/lang/Object;)Z") | ("hashCode", "()I") => true,
            ("toString" | "name", "()Ljava/lang/String;") | ("ordinal", "()I") => {
                root == "java/lang/Enum"
            }
            ("compareTo", "(Ljava/lang/Enum;)I" | "(Ljava/lang/Object;)I") => {
                root == "java/lang/Enum"
            }
            _ => false,
        }
    }

    /// Whether `op` calling `r` on `receiver` resolves to a jar bytecode body
    /// (constructor, static method, or virtual/interface override). Those must
    /// execute their bytecode rather than be swallowed as host collection reads.
    #[inline(never)]
    pub(crate) fn resolves_to_jar_body(
        &self,
        r: &MethodRef,
        op: u8,
        receiver: Option<&Value>,
    ) -> bool {
        match op {
            0xb7 | 0xb8 => self
                .member_owner(&r.owner, &r.name, &r.descriptor)
                .is_some_and(|(_, jar)| jar),
            0xb6 | 0xb9 => matches!(
                self.jvm_selection(r, op, receiver),
                Ok(crate::runtime::jvm_dispatch::JvmSelection::Body(_))
            ),
            _ => false,
        }
    }

    /// Count a call dispatched against an uncertain identity collection or any
    /// handle derived from one (views, entries, iterators, spliterators,
    /// streams, wrappers), including when nested inside an enclosing
    /// collection/entry/`Optional`/array whose contents are read (`toString`,
    /// `hashCode`, `equals`, lookups, comparisons, copies), before any model
    /// can answer from stale contents.
    #[inline(never)]
    #[cold]
    pub(crate) fn count_uncertain_bound_callback(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        self.count_if_uncertain_identity_operand(r, 0xb9, Some(receiver), args)
    }

    #[inline(never)]
    pub(crate) fn count_if_uncertain_identity_operand(
        &mut self,
        r: &MethodRef,
        op: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        // A member of an unknown list reached through a method reference or
        // another model, past `dispatch_unknown_arguments` (#745).
        if self.host.has_unknown_contents()
            && matches!(op, 0xb6 | 0xb9)
            && let Some(receiver) = receiver
            && !self.resolves_to_jar_body(r, op, Some(receiver))
            && let Some(answer) = self.unknown_contents_member(r, receiver, args)?
        {
            return Ok(Some(answer));
        }
        if !self.has_any_uncertain_collection() {
            return Ok(None);
        }
        if matches!(op, 0xb6 | 0xb9)
            && let Some(receiver) = receiver
            && let Some(root) = self.uncertain_identity_root(receiver, r)
        {
            return self.count_identity_call(r, &root).map(Some);
        }
        // Let jar constructors, static methods, and virtual overrides execute
        // their own bytecode (for example `new Holder(tainted)` storing a field,
        // `Plain.toString()` reading `this.map`, or a record's generated
        // `ObjectMethods` methods). Any read of a tainted value inside those
        // bodies still counts at the host or collection boundary.
        if self.resolves_to_jar_body(r, op, receiver) {
            return Ok(None);
        }
        // An enclosing collection / Map.Entry / Optional holding a tainted
        // collection whose operation reads element contents (`toString`,
        // `hashCode`, `equals`, searches, copies, sorting).
        if matches!(op, 0xb6 | 0xb9)
            && let Some(receiver) = receiver
            && r.name != "getClass"
        {
            let reads_receiver_elements = matches!(
                r.name.as_str(),
                "toString"
                    | "hashCode"
                    | "equals"
                    | "contains"
                    | "containsKey"
                    | "containsValue"
                    | "indexOf"
                    | "lastIndexOf"
                    | "removeAll"
                    | "retainAll"
                    | "containsAll"
                    | "sort"
                    | "compareTo"
                    | "clone"
                    | "removeFirstOccurrence"
                    | "removeLastOccurrence"
            ) || (r.name == "remove"
                && matches!(
                    r.descriptor.as_str(),
                    "(Ljava/lang/Object;)Z"
                        | "(Ljava/lang/Object;)Ljava/lang/Object;"
                        | "(Ljava/lang/Object;Ljava/lang/Object;)Z"
                ));
            let self_equals = r.name == "equals"
                && args
                    .first()
                    .is_some_and(|other| crate::runtime::object_methods::identical(receiver, other));
            if reads_receiver_elements
                && !self_equals
                && !self.identity_only_member(r, op, Some(receiver))
                && let Some(root) = self.uncertain_receiver_elements(receiver, r)
            {
                if matches!(
                    r.name.as_str(),
                    "remove"
                        | "removeAll"
                        | "retainAll"
                        | "sort"
                        | "removeFirstOccurrence"
                        | "removeLastOccurrence"
                ) {
                    self.mark_collection_uncertain(receiver);
                }
                return self.count_identity_call(r, &root).map(Some);
            }
            // Lookup or insertion of a tainted element (or collection holding
            // one) into a collection/map that hashes or compares the element.
            if let Some(root) = self.uncertain_collection_arg_lookup(r, receiver, args) {
                if matches!(
                    r.name.as_str(),
                    "add"
                        | "offer"
                        | "push"
                        | "put"
                        | "putIfAbsent"
                        | "remove"
                        | "replace"
                        | "compute"
                        | "computeIfAbsent"
                        | "computeIfPresent"
                        | "merge"
                ) {
                    self.mark_collection_uncertain(receiver);
                }
                return self.count_identity_call(r, &root).map(Some);
            }
        }
        let is_hashed_or_sorted_owner =
            r.owner.ends_with("Set") || r.owner.ends_with("Map") || is_map_owner(&r.owner);
        let receiver_is_set_or_map = receiver.is_some_and(|rec| {
            matches!(
                self.host_collection_kind(rec),
                Some(
                    crate::runtime::object_methods::CollectionKind::Set
                        | crate::runtime::object_methods::CollectionKind::Map
                )
            )
        });
        let reads_deep_arg = matches!(
            r.name.as_str(),
            "equals"
                | "deepEquals"
                | "hashCode"
                | "deepHashCode"
                | "hash"
                | "putAll"
                | "containsAll"
                | "removeAll"
                | "retainAll"
                | "ofEntries"
                | "newHashSet"
                | "newLinkedHashSet"
                | "elementsEqual"
                | "deepToString"
                | "toString"
                | "valueOf"
                | "append"
                | "format"
                | "join"
                | "toJson"
                | "toJsonTree"
                | "min"
                | "max"
                | "sort"
                | "binarySearch"
                | "frequency"
                | "disjoint"
                | "compare"
                | "compareTo"
        ) || (matches!(r.name.as_str(), "of" | "copyOf" | "<init>")
            && is_hashed_or_sorted_owner)
            || (r.name == "addAll" && (is_hashed_or_sorted_owner || receiver_is_set_or_map));
        let reads_direct_collection_arg = matches!(
            r.name.as_str(),
            "putAll"
                | "addAll"
                | "copyOf"
                | "copyOfRange"
                | "newArrayList"
                | "<init>"
                | "stream"
                | "concat"
                | "spliterator"
                | "spliteratorUnknownSize"
                | "iterator"
                | "enumeration"
                | "size"
                | "isEmpty"
                | "toArray"
                | "getOnlyElement"
                | "getFirst"
                | "getLast"
        );
        let stores_without_reading = matches!(
            r.name.as_str(),
            "add" | "set" | "put" | "offer" | "push" | "addFirst" | "addLast"
        );
        if r.name != "getClass"
            && !stores_without_reading
            && !self.identity_only_member(r, op, receiver)
            && let Some(root) = args.iter().find_map(|arg| {
                if reads_deep_arg {
                    self.uncertain_reachable(arg, r)
                } else if crate::runtime::host_array::array_key(arg).is_some() {
                    self.uncertain_direct_array_element(arg, r)
                } else if reads_direct_collection_arg {
                    self.uncertain_identity_root(arg, r)
                } else {
                    None
                }
            })
        {
            // Rendering an uncertain collection makes the builder's text
            // unknown, but append/insert still return that same builder.
            // Reuse the counted-text path so a fluent chain stays non-null
            // and later observations cannot read the old text snapshot.
            if matches!(
                (r.owner.as_str(), r.name.as_str()),
                (
                    "java/lang/StringBuilder" | "java/lang/StringBuffer",
                    "append" | "insert"
                )
            ) && let Some(builder) = receiver
                && let Some(key) = jar_object::object_key(builder)
            {
                self.counted_strings.insert(key.to_owned());
                return self.dispatch_counted_string_call(r, receiver, args);
            }
            if matches!(
                r.name.as_str(),
                "putAll" | "addAll" | "removeAll" | "retainAll" | "<init>"
            ) {
                if let Some(receiver) = receiver {
                    self.mark_collection_uncertain(receiver);
                } else if r.name == "addAll"
                    && let Some(target) = args.first()
                {
                    self.mark_collection_uncertain(target);
                }
            }
            // EnumSet.copyOf must taint its new set too, not merely count the
            // read of its uncertain source and leave an exact empty placeholder.
            if r.owner == "java/util/EnumSet" && r.descriptor.ends_with(")Ljava/util/EnumSet;") {
                return self.counted_enum_result(r).map(Some);
            }
            return self.count_identity_call(r, &root).map(Some);
        }
        Ok(None)
    }

    /// Check whether a collection/map method call hashes or compares an
    /// argument that reaches a tainted collection (e.g. `HashSet.add(tainted)`,
    /// `HashMap.put(tainted, v)`, `List.contains(tainted)`).
    #[inline(never)]
    fn uncertain_collection_arg_lookup(
        &self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Value> {
        let class = self.host_collection_class(receiver);
        let is_map = self.host_collection_kind(receiver)
            == Some(crate::runtime::object_methods::CollectionKind::Map)
            || is_map_owner(&r.owner)
            || class.as_deref().is_some_and(is_map_owner);
        if is_map {
            let check_first = matches!(
                r.name.as_str(),
                "put"
                    | "putIfAbsent"
                    | "get"
                    | "getOrDefault"
                    | "containsKey"
                    | "containsValue"
                    | "remove"
                    | "replace"
                    | "compute"
                    | "computeIfAbsent"
                    | "computeIfPresent"
                    | "merge"
                    | "floorKey"
                    | "ceilingKey"
                    | "higherKey"
                    | "lowerKey"
                    | "floorEntry"
                    | "ceilingEntry"
                    | "higherEntry"
                    | "lowerEntry"
                    | "headMap"
                    | "tailMap"
                    | "subMap"
            );
            if check_first
                && let Some(first) = args.first()
                && let Some(root) = self.uncertain_reachable(first, r)
            {
                return Some(root);
            }
            if matches!(r.name.as_str(), "remove" | "replace")
                && args.len() >= 2
                && let Some(second) = args.get(1)
                && let Some(root) = self.uncertain_reachable(second, r)
            {
                return Some(root);
            }
            return None;
        }
        let is_hashed_or_ordered_set = matches!(
            class.as_deref(),
            Some(
                "java/util/HashSet"
                    | "java/util/LinkedHashSet"
                    | "java/util/TreeSet"
                    | "java/util/PriorityQueue"
                    | "java/util/Collections$SetFromMap"
            )
        ) || is_set_owner(&r.owner);
        if is_hashed_or_ordered_set
            && matches!(
                r.name.as_str(),
                "add"
                    | "offer"
                    | "push"
                    | "contains"
                    | "remove"
                    | "floor"
                    | "ceiling"
                    | "higher"
                    | "lower"
                    | "headSet"
                    | "tailSet"
                    | "subSet"
            )
            && let Some(first) = args.first()
        {
            return self.uncertain_reachable(first, r);
        }
        if (matches!(
            r.name.as_str(),
            "contains"
                | "indexOf"
                | "lastIndexOf"
                | "removeFirstOccurrence"
                | "removeLastOccurrence"
        ) || (r.name == "remove" && r.descriptor == "(Ljava/lang/Object;)Z"))
            && let Some(first) = args.first()
        {
            return self.uncertain_reachable(first, r);
        }
        None
    }

    pub(crate) fn identity_collection_kind(&self, value: &Value) -> Option<IdentityCollectionKind> {
        let (root_view, _) = self.root_map_of_view(value.clone());
        match self.host_collection_class(&root_view).as_deref() {
            Some(IDENTITY_MAP) => return Some(IdentityCollectionKind::Map(root_view)),
            Some(IDENTITY_SET) if !self.host.is_set_from_map(&root_view) => {
                return Some(IdentityCollectionKind::Set(root_view));
            }
            _ => {}
        }
        let view = expect_ref(&root_view)?;
        let source = self.host.view_copy_source(view)?;
        let (source_root, _) = self.root_map_of_view(crate::runtime::jar_object::stored_value(&source));
        if self.host_collection_class(&source_root).as_deref() != Some(IDENTITY_MAP) {
            return None;
        }
        match self.host.view_copy_kind(view).as_deref() {
            Some("keySet") => Some(IdentityCollectionKind::KeySet(source_root)),
            Some("entrySet") => Some(IdentityCollectionKind::EntrySet(source_root)),
            Some("values") => Some(IdentityCollectionKind::Values(source_root)),
            _ => None,
        }
    }

    /// Exact JDK 25 `hashCode()` for `IdentityHashMap`, `IdentityHashSet`
    /// (`Sets.newIdentityHashSet()`), and their `keySet`/`entrySet`/`values`
    /// views at every size: `0` when empty or every hashed element is `null`,
    /// otherwise `Some(None)` so the caller counts instead of falling back to
    /// value-based `AbstractMap`/`AbstractSet` hashing. Returns `None` for
    /// non-identity collections.
    pub(crate) fn identity_collection_hash(
        &self,
        value: &Value,
    ) -> Result<Option<Option<i32>>, NativeError> {
        // A `newSetFromMap(new IdentityHashMap<>())` set is `IdentityHashMap.keySet()`
        // to `hashCode`: the keys' identity hashes, summed.
        let kind = match self.identity_collection_kind(value) {
            Some(kind) => kind,
            None => match self.identity_set_from_map_root(value) {
                Some(root) => IdentityCollectionKind::Set(root),
                None => return Ok(None),
            },
        };
        match kind {
            IdentityCollectionKind::Values(_) => Ok(Some(None)),
            IdentityCollectionKind::Map(root) | IdentityCollectionKind::EntrySet(root) => {
                if self.collection_uncertain(&root) {
                    return Ok(Some(None));
                }
                let entries = self.collection_elements(&root)?;
                if entries.iter().all(|v| *v == Value::Ref(None)) {
                    Ok(Some(Some(0)))
                } else {
                    Ok(Some(None))
                }
            }
            IdentityCollectionKind::Set(root) => {
                if self.collection_uncertain(&root) {
                    return Ok(Some(None));
                }
                let elements = self.collection_elements(&root)?;
                if elements.iter().all(|v| *v == Value::Ref(None)) {
                    Ok(Some(Some(0)))
                } else {
                    Ok(Some(None))
                }
            }
            IdentityCollectionKind::KeySet(root) => {
                if self.collection_uncertain(&root) {
                    return Ok(Some(None));
                }
                let entries = self.collection_elements(&root)?;
                if entries.iter().step_by(2).all(|v| *v == Value::Ref(None)) {
                    Ok(Some(Some(0)))
                } else {
                    Ok(Some(None))
                }
            }
        }
    }

    /// Compare `root_a` (an `IdentityHashMap`) with any host `Map` `other`
    /// under `IdentityHashMap.equals` (`==` on both keys and values).
    fn identity_map_equals_host_map(
        &mut self,
        root_a: &Value,
        other: &Value,
        r: &MethodRef,
    ) -> Result<bool, NativeError> {
        if self.collection_uncertain(root_a) || self.uncertain_identity_root(other, r).is_some() {
            self.host.unknown_operand_call(r)?;
            return Ok(false);
        }
        let other_id_root = match self.identity_collection_kind(other) {
            Some(IdentityCollectionKind::Map(root_b)) => Some(root_b),
            _ => None,
        };
        if let Some(root_b) = other_id_root.as_ref()
            && same_handle(root_a, root_b)
        {
            return Ok(true);
        }
        let mine = self.collection_elements(root_a)?;
        let theirs = self.collection_elements(other)?;
        if mine.len() != theirs.len() {
            return Ok(false);
        }
        if mine.is_empty() {
            return Ok(true);
        }
        let n = mine.len() / 2;
        let my_keys: Vec<Value> = mine.iter().step_by(2).cloned().collect();
        let my_vals: Vec<Value> = mine.iter().skip(1).step_by(2).cloned().collect();
        let my_marker = crate::runtime::jar_object::object_key(root_a).map(str::to_owned);
        let (my_kt, my_vt) = self.load_identity_tokens(my_marker.as_deref(), n);
        let (their_kt, their_vt) = if let Some(root_b) = other_id_root.as_ref() {
            let marker_b = crate::runtime::jar_object::object_key(root_b).map(str::to_owned);
            self.load_identity_tokens(marker_b.as_deref(), n)
        } else {
            (vec![None; n], vec![None; n])
        };
        for (i, [tk, tv]) in theirs.as_chunks::<2>().0.iter().enumerate() {
            let Some(pos) = self.identity_position(&my_keys, &my_kt, tk, their_kt[i].as_ref())
            else {
                self.host.unknown_operand_call(r)?;
                return Ok(false);
            };
            let Some(idx) = pos else {
                return Ok(false);
            };
            match self.identity_match(tv, their_vt[i].as_ref(), &my_vals[idx], my_vt[idx].as_ref())
            {
                IdentityMatch::Same => {}
                IdentityMatch::Different => return Ok(false),
                IdentityMatch::Unknown => {
                    self.host.unknown_operand_call(r)?;
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Compare a non-identity host `Map` `a` against an `IdentityHashMap`
    /// `root_b` under `AbstractMap.equals`: for each `(k, v)` in `a`, look up
    /// `k` in `root_b` by `==` (`idMap.get(k)`) and compare values with
    /// `Objects.equals`.
    fn host_map_equals_identity_map(
        &mut self,
        a: &Value,
        root_b: &Value,
        r: &MethodRef,
    ) -> Result<bool, NativeError> {
        if self.collection_uncertain(root_b) {
            self.host.unknown_operand_call(r)?;
            return Ok(false);
        }
        let mine = self.collection_elements(a)?;
        let theirs = self.collection_elements(root_b)?;
        if mine.len() != theirs.len() {
            return Ok(false);
        }
        if mine.is_empty() {
            return Ok(true);
        }
        let n = theirs.len() / 2;
        let their_keys: Vec<Value> = theirs.iter().step_by(2).cloned().collect();
        let their_vals: Vec<Value> = theirs.iter().skip(1).step_by(2).cloned().collect();
        let marker_b = crate::runtime::jar_object::object_key(root_b).map(str::to_owned);
        let (their_kt, _) = self.load_identity_tokens(marker_b.as_deref(), n);
        for [mk, mv] in mine.as_chunks::<2>().0 {
            let Some(pos) = self.identity_position(&their_keys, &their_kt, mk, None) else {
                self.host.unknown_operand_call(r)?;
                return Ok(false);
            };
            let Some(idx) = pos else {
                return Ok(false);
            };
            if !self.objects_equals(mv, &their_vals[idx])? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Exact JDK 25 `equals(Object)` whenever either operand is an identity
    /// collection or a view over one (`IdentityHashMap`, `IdentityHashSet`,
    /// `keySet`, `entrySet`, `values`, and `unmodifiable*`/`synchronized*`
    /// wrappers), in both directions (including `HashMap.equals(IdentityHashMap)`
    /// and `IdentityHashMap.equals(HashMap)`). Returns `Ok(None)` when neither
    /// operand requires identity-collection equality semantics.
    pub(crate) fn identity_collection_equals(
        &mut self,
        a: &Value,
        b: &Value,
        r: &MethodRef,
    ) -> Result<Option<bool>, NativeError> {
        let kind_a = self.identity_collection_kind(a);
        let kind_b = self.identity_collection_kind(b);
        if kind_a.is_none() && kind_b.is_none() {
            return Ok(None);
        }
        match kind_a {
            Some(IdentityCollectionKind::Values(root_a)) => {
                if self.collection_uncertain(&root_a) {
                    self.host.unknown_operand_call(r)?;
                    return Ok(Some(false));
                }
                Ok(Some(same_handle(a, b)))
            }
            Some(IdentityCollectionKind::Map(root_a)) => {
                if self.collection_uncertain(&root_a) {
                    self.host.unknown_operand_call(r)?;
                    return Ok(Some(false));
                }
                if same_handle(a, b) {
                    return Ok(Some(true));
                }
                if *b == Value::Ref(None) {
                    return Ok(Some(false));
                }
                match self.host_collection_kind(b) {
                    Some(object_methods::CollectionKind::Map) => {
                        self.identity_map_equals_host_map(&root_a, b, r).map(Some)
                    }
                    Some(_) => Ok(Some(false)),
                    None if !matches!(self.equality_of(b), Equality::Jar { .. })
                        && !crate::runtime::jar_object::is_object(b) =>
                    {
                        Ok(Some(false))
                    }
                    None => match self.known_instance_of(b, "java/util/Map") {
                        Some(false) => Ok(Some(false)),
                        Some(true) | None => {
                            self.host.unknown_operand_call(r)?;
                            Ok(Some(false))
                        }
                    },
                }
            }
            Some(IdentityCollectionKind::Set(root_a))
            | Some(IdentityCollectionKind::KeySet(root_a)) => {
                if self.collection_uncertain(&root_a) {
                    self.host.unknown_operand_call(r)?;
                    return Ok(Some(false));
                }
                if same_handle(a, b) {
                    return Ok(Some(true));
                }
                if *b == Value::Ref(None) {
                    return Ok(Some(false));
                }
                match self.host_collection_kind(b) {
                    Some(object_methods::CollectionKind::Set) => {}
                    Some(_) => return Ok(Some(false)),
                    None if !matches!(self.equality_of(b), Equality::Jar { .. })
                        && !crate::runtime::jar_object::is_object(b) =>
                    {
                        return Ok(Some(false));
                    }
                    None => match self.known_instance_of(b, "java/util/Set") {
                        Some(false) => return Ok(Some(false)),
                        Some(true) | None => {
                            self.host.unknown_operand_call(r)?;
                            return Ok(Some(false));
                        }
                    },
                }
                if self.uncertain_identity_root(b, r).is_some() {
                    self.host.unknown_operand_call(r)?;
                    return Ok(Some(false));
                }
                let root_b_same_kind = match kind_b {
                    Some(IdentityCollectionKind::Set(rb))
                    | Some(IdentityCollectionKind::KeySet(rb)) => Some(rb),
                    _ => None,
                };
                if let Some(rb) = root_b_same_kind.as_ref()
                    && same_handle(&root_a, rb)
                {
                    return Ok(Some(true));
                }
                let my_keys: Vec<Value> =
                    if self.host_collection_class(&root_a).as_deref() == Some(IDENTITY_MAP) {
                        self.collection_elements(&root_a)?
                            .into_iter()
                            .step_by(2)
                            .collect()
                    } else {
                        self.collection_elements(&root_a)?
                    };
                let their_keys = self.collection_elements(b)?;
                if my_keys.len() != their_keys.len() {
                    return Ok(Some(false));
                }
                if my_keys.is_empty() {
                    return Ok(Some(true));
                }
                let marker_a = crate::runtime::jar_object::object_key(&root_a).map(str::to_owned);
                let (my_kt, _) = self.load_identity_tokens(marker_a.as_deref(), my_keys.len());
                let their_kt = if let Some(rb) = root_b_same_kind.as_ref() {
                    let marker_b = crate::runtime::jar_object::object_key(rb).map(str::to_owned);
                    self.load_identity_tokens(marker_b.as_deref(), their_keys.len())
                        .0
                } else {
                    vec![None; their_keys.len()]
                };
                for (i, item) in their_keys.iter().enumerate() {
                    let Some(pos) =
                        self.identity_position(&my_keys, &my_kt, item, their_kt[i].as_ref())
                    else {
                        self.host.unknown_operand_call(r)?;
                        return Ok(Some(false));
                    };
                    if pos.is_none() {
                        return Ok(Some(false));
                    }
                }
                Ok(Some(true))
            }
            Some(IdentityCollectionKind::EntrySet(root_a)) => {
                if self.collection_uncertain(&root_a) {
                    self.host.unknown_operand_call(r)?;
                    return Ok(Some(false));
                }
                if same_handle(a, b) {
                    return Ok(Some(true));
                }
                if *b == Value::Ref(None) {
                    return Ok(Some(false));
                }
                match self.host_collection_kind(b) {
                    Some(object_methods::CollectionKind::Set) => {}
                    Some(_) => return Ok(Some(false)),
                    None if !matches!(self.equality_of(b), Equality::Jar { .. })
                        && !crate::runtime::jar_object::is_object(b) =>
                    {
                        return Ok(Some(false));
                    }
                    None => match self.known_instance_of(b, "java/util/Set") {
                        Some(false) => return Ok(Some(false)),
                        Some(true) | None => {
                            self.host.unknown_operand_call(r)?;
                            return Ok(Some(false));
                        }
                    },
                }
                if self.uncertain_identity_root(b, r).is_some() {
                    self.host.unknown_operand_call(r)?;
                    return Ok(Some(false));
                }
                if let Some(IdentityCollectionKind::EntrySet(root_b)) = kind_b {
                    return self
                        .identity_map_equals_host_map(&root_a, &root_b, r)
                        .map(Some);
                }
                let mine = self.collection_elements(&root_a)?;
                let their_entries = self.collection_elements(b)?;
                if mine.len() / 2 != their_entries.len() {
                    return Ok(Some(false));
                }
                if their_entries.is_empty() {
                    return Ok(Some(true));
                }
                let n = mine.len() / 2;
                let my_keys: Vec<Value> = mine.iter().step_by(2).cloned().collect();
                let my_vals: Vec<Value> = mine.iter().skip(1).step_by(2).cloned().collect();
                let marker_a = crate::runtime::jar_object::object_key(&root_a).map(str::to_owned);
                let (my_kt, my_vt) = self.load_identity_tokens(marker_a.as_deref(), n);
                for entry in &their_entries {
                    let Some((ek, ev)) = self.host.map_entry_parts(entry) else {
                        if crate::runtime::jar_object::is_object(entry) {
                            self.host.unknown_operand_call(r)?;
                        }
                        return Ok(Some(false));
                    };
                    let Some(pos) = self.identity_position(&my_keys, &my_kt, &ek, None) else {
                        self.host.unknown_operand_call(r)?;
                        return Ok(Some(false));
                    };
                    let Some(idx) = pos else {
                        return Ok(Some(false));
                    };
                    match self.identity_match(&ev, None, &my_vals[idx], my_vt[idx].as_ref()) {
                        IdentityMatch::Same => {}
                        IdentityMatch::Different => return Ok(Some(false)),
                        IdentityMatch::Unknown => {
                            self.host.unknown_operand_call(r)?;
                            return Ok(Some(false));
                        }
                    }
                }
                Ok(Some(true))
            }
            None => match kind_b {
                // Reverse direction: `HashMap.equals(IdentityHashMap)` (and any
                // non-identity host `Map` comparing `.equals(identityMap)`).
                Some(IdentityCollectionKind::Map(root_b))
                    if self.host_collection_kind(a)
                        == Some(object_methods::CollectionKind::Map) =>
                {
                    self.host_map_equals_identity_map(a, &root_b, r).map(Some)
                }
                Some(
                    IdentityCollectionKind::Set(root_b)
                    | IdentityCollectionKind::KeySet(root_b)
                    | IdentityCollectionKind::EntrySet(root_b),
                ) if self.collection_uncertain(&root_b) => {
                    self.host.unknown_operand_call(r)?;
                    Ok(Some(false))
                }
                _ => Ok(None),
            },
        }
    }

    /// Mark `collection` uncertain and drop any tracked identity provenance
    /// tokens so every later read or write on it is counted.
    #[inline(never)]
    pub(crate) fn mark_collection_uncertain(&mut self, collection: &Value) {
        // All Arrays.asList siblings and future views observe this same array.
        if let Some((array, _, _, _)) =
            expect_ref(collection).and_then(|marker| self.host.array_view_of(marker))
            && let Some(key) = Self::uncertain_key(&crate::runtime::host_array::handle(array))
        {
            self.heap_flags |= crate::runtime::heap::HEAP_FLAG_UNCERTAIN_COLLECTION;
            self.fields.insert(key, Value::Int(1));
        }
        if let Some(key) = Self::uncertain_key(collection) {
            self.heap_flags |= crate::runtime::heap::HEAP_FLAG_UNCERTAIN_COLLECTION;
            self.fields.insert(key, Value::Int(1));
        }
        if let Some(marker) = crate::runtime::jar_object::object_key(collection) {
            self.identity_collections.tokens.remove(marker);
        }
    }

    /// Walk through any chain of `Collections.unmodifiable*` and
    /// `Collections.synchronized*` wrappers to the underlying root map.
    /// Also reports whether any unmodifiable wrapper was traversed.
    pub(crate) fn root_map_of_view(&self, mut map: Value) -> (Value, bool) {
        let mut saw_unmodifiable = false;
        for _ in 0..MAX_SUPERCLASS_WALK {
            if let Some(wrapped) = self.host.synchronized_wrapped(&map) {
                map = wrapped;
                continue;
            }
            if let Some(marker) = expect_ref(&map)
                && let Some(inner) = self.host.unmodifiable_view_source(marker)
            {
                saw_unmodifiable = true;
                map = crate::runtime::jar_object::stored_value(&inner);
                continue;
            }
            break;
        }
        (map, saw_unmodifiable)
    }

    /// Concrete class name of a root map behind an `entrySet` view, including
    /// non-`java/util` maps such as Gson's `LinkedTreeMap` and Guava's maps.
    pub(crate) fn map_root_class(&self, map: &Value) -> Option<String> {
        self.host_collection_class(map).or_else(|| {
            let marker = expect_ref(map)?;
            let class = crate::runtime::jar_object::key_class(marker)
                .or_else(|| marker.split_once('#').map(|(class, _)| class))?;
            (!class.is_empty()).then(|| class.to_owned())
        })
    }

    /// Load `(key_tokens, value_tokens)` for `marker`, padded to `len`. Drops
    /// stale tokens automatically whenever the identity epoch moved or the host
    /// collection's generation changed outside this module.
    fn load_identity_tokens(
        &self,
        marker: Option<&str>,
        len: usize,
    ) -> (
        Vec<reference_identity::CallIdentity>,
        Vec<reference_identity::CallIdentity>,
    ) {
        let Some(marker) = marker else {
            return (vec![None; len], vec![None; len]);
        };
        let current_epoch = self.identity_collections.epoch;
        if current_epoch > 0 {
            let known = self.collection_known_epoch(marker);
            if known < current_epoch {
                return (vec![None; len], vec![None; len]);
            }
        }
        let current_gen = self.host.collection_generation(marker);
        let (mut keys, mut values) = self
            .identity_collections
            .tokens
            .get(marker)
            .filter(|entry| entry.generation == current_gen)
            .map(|entry| (entry.keys.clone(), entry.values.clone()))
            .unwrap_or_default();
        keys.resize(len, None);
        values.resize(len, None);
        (keys, values)
    }

    /// Store `(keys, values)` for `marker` stamped with its current host
    /// collection generation.
    fn store_identity_tokens(
        &mut self,
        marker: Option<String>,
        keys: Vec<reference_identity::CallIdentity>,
        values: Vec<reference_identity::CallIdentity>,
    ) {
        let Some(marker) = marker else {
            return;
        };
        let generation = self.host.collection_generation(&marker);
        self.identity_collections.tokens.insert(
            marker,
            IdentityCollectionTokens {
                generation,
                keys,
                values,
            },
        );
        self.host
            .note_identity_token_table_len(self.identity_collections.tokens.len());
    }

    /// `Collections.newSetFromMap(new IdentityHashMap<>())`: the set is a view
    /// of its map, so `add`, `contains` and `remove` are the map's `put`,
    /// `containsKey` and `remove` (JDK 25 answers `put(e, TRUE) == null`,
    /// `containsKey(o)` and `remove(o) != null`), which this module's identity
    /// model runs with the call site's argument identities. `size`, `isEmpty`
    /// and `clear` are the map's own and are answered by the host from the
    /// map's entries. Every other call (iteration, `toString`, `hashCode`,
    /// the bulk operations, streams) depends on identity hashes or on
    /// equality the host's value comparison does not reproduce, and is
    /// counted. `equals` is answered before this hook, by
    /// `invoke_set_from_map_equals` (`abstract_set_equals` over this model's
    /// `size` and `contains`): an element equal by value to a member but with
    /// no allocation token is counted there, as in `contains`. `equals`
    /// reaches this hook only when an operand is uncertain, and is counted.
    /// `Ok(None)` leaves the call to the rest of the dispatch.
    pub(crate) fn invoke_identity_set_from_map(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        identity_args: &[reference_identity::CallIdentity],
    ) -> Result<Option<Value>, NativeError> {
        if !self.host.is_set_from_map(receiver) {
            return Ok(None);
        }
        let Some(map) = self.host.set_from_map_source(receiver) else {
            return Ok(None);
        };
        if self.host_collection_class(&map).as_deref() != Some(IDENTITY_MAP) {
            return Ok(None);
        }
        // `Object` members that never read the elements.
        if r.name == "getClass" && r.descriptor == "()Ljava/lang/Class;" {
            return Ok(None);
        }
        // A counted call may have changed the set or its map: unknown contents.
        if self.has_any_uncertain_collection()
            && (self.collection_uncertain(receiver) || self.collection_uncertain(&map))
        {
            return self.count_identity_set_call(r, receiver, &map).map(Some);
        }
        let first_identity = identity_args.first().cloned().flatten();
        let map_call = |name: &str, descriptor: &str| MethodRef {
            owner: "java/util/Map".to_owned(),
            name: name.to_owned(),
            descriptor: descriptor.to_owned(),
        };
        match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("size", "()I", []) | ("isEmpty", "()Z", []) => {
                let Some(entries) = self.host.mutable_collection_entries(&map) else {
                    return self.count_identity_set_call(r, receiver, &map).map(Some);
                };
                let keys = entries.len() / 2;
                Ok(Some(if r.name == "size" {
                    Value::Int(keys as i32)
                } else {
                    Value::Int(i32::from(keys == 0))
                }))
            }
            // `IdentityHashMap.keySet().hashCode()`: the keys' identity hashes,
            // summed. Exact only while no key has one (none, or only `null`).
            ("hashCode", "()I", []) => match self.identity_collection_hash(receiver)? {
                Some(Some(hash)) => Ok(Some(Value::Int(hash))),
                _ => self.count_identity_set_call(r, receiver, &map).map(Some),
            },
            ("clear", "()V", []) => {
                // The map's token table goes with its entries.
                if let Some(marker) = crate::runtime::jar_object::object_key(&map) {
                    self.identity_collections.tokens.remove(marker);
                }
                Ok(None)
            }
            ("add", "(Ljava/lang/Object;)Z", [element]) => {
                let put = map_call(
                    "put",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                );
                let present = Value::Boxed(Boxed::Boolean(true));
                let Some(previous) = self.identity_map_member(
                    &put,
                    &map,
                    &[element.clone(), present],
                    &[first_identity, None],
                )?
                else {
                    return self.count_identity_set_call(r, receiver, &map).map(Some);
                };
                if unknown_value_call(&previous).is_some() {
                    return Ok(Some(previous));
                }
                Ok(Some(Value::Int(i32::from(previous == Value::Ref(None)))))
            }
            ("contains", "(Ljava/lang/Object;)Z", [element]) => {
                let contains = map_call("containsKey", "(Ljava/lang/Object;)Z");
                match self.identity_map_member(
                    &contains,
                    &map,
                    std::slice::from_ref(element),
                    &[first_identity],
                )? {
                    Some(answer) => Ok(Some(answer)),
                    None => self.count_identity_set_call(r, receiver, &map).map(Some),
                }
            }
            ("remove", "(Ljava/lang/Object;)Z", [element]) => {
                let remove = map_call("remove", "(Ljava/lang/Object;)Ljava/lang/Object;");
                let Some(previous) = self.identity_map_member(
                    &remove,
                    &map,
                    std::slice::from_ref(element),
                    &[first_identity],
                )?
                else {
                    return self.count_identity_set_call(r, receiver, &map).map(Some);
                };
                if unknown_value_call(&previous).is_some() {
                    return Ok(Some(previous));
                }
                Ok(Some(Value::Int(i32::from(previous != Value::Ref(None)))))
            }
            _ => self.count_identity_set_call(r, receiver, &map).map(Some),
        }
    }

    /// Count `r` on an identity-backed `newSetFromMap` set and taint the set
    /// and its map, since a counted call may have changed either.
    fn count_identity_set_call(
        &mut self,
        r: &MethodRef,
        set: &Value,
        map: &Value,
    ) -> Result<Value, NativeError> {
        // Reads that only show the elements leave both contents known.
        let shows_only = matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            ("toString", "()Ljava/lang/String;")
                | ("hashCode", "()I")
                | ("equals", "(Ljava/lang/Object;)Z")
                | ("containsAll", "(Ljava/util/Collection;)Z")
                | ("toArray", "()[Ljava/lang/Object;")
                | ("toArray", "([Ljava/lang/Object;)[Ljava/lang/Object;")
        );
        if !shows_only {
            self.mark_collection_uncertain(map);
        }
        self.count_identity_call(r, set)
    }

    /// `value` when it is a `newSetFromMap` set over an `IdentityHashMap`,
    /// seen through the synchronized and unmodifiable views over it.
    pub(crate) fn identity_set_from_map_root(&self, value: &Value) -> Option<Value> {
        let (root, _) = self.root_map_of_view(value.clone());
        if !self.host.is_set_from_map(&root) {
            return None;
        }
        let map = self.host.set_from_map_source(&root)?;
        (self.host_collection_class(&map).as_deref() == Some(IDENTITY_MAP)).then_some(root)
    }

    /// A call that hands an identity-backed `newSetFromMap` set to code that
    /// looks elements up in it, or keeps a live view of it, is counted:
    /// `removeAll`/`retainAll`/`Collections.disjoint` ask the argument set's
    /// own `contains` (`==` for an identity set, not the value comparison the
    /// host collection models run), and an unmodifiable or checked view made
    /// while the set held fewer than two keys would keep iterating in
    /// insertion order after the set grew. The receiver's own calls are
    /// answered or counted by `invoke_identity_set_from_map`.
    pub(crate) fn count_identity_set_operand(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if args.is_empty() {
            return Ok(None);
        }
        // `containsAll` walks its argument in the argument's order, asking the
        // receiver's own `contains` (value hashes, `equals`) of each element:
        // an identity set of two or more keys has no reproducible order.
        if matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            ("containsAll", "(Ljava/util/Collection;)Z")
        ) && let [set] = args
            && receiver.is_some_and(|receiver| self.identity_set_from_map_root(receiver).is_none())
            && self.identity_set_order_unknown(set)
        {
            return self.host.unknown_operand_call(r).map(Some);
        }
        let lookup = matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            ("removeAll" | "retainAll", "(Ljava/util/Collection;)Z")
        ) || (r.owner == "java/util/Collections"
            && matches!(
                (r.name.as_str(), r.descriptor.as_str()),
                (
                    "disjoint",
                    "(Ljava/util/Collection;Ljava/util/Collection;)Z"
                )
            ));
        let view = r.owner == "java/util/Collections"
            && matches!(
                (r.name.as_str(), r.descriptor.as_str()),
                (
                    "unmodifiableSet" | "unmodifiableCollection",
                    "(Ljava/util/Set;)Ljava/util/Set;"
                        | "(Ljava/util/Collection;)Ljava/util/Collection;"
                ) | (
                    "checkedSet" | "checkedCollection",
                    "(Ljava/util/Set;Ljava/lang/Class;)Ljava/util/Set;"
                        | "(Ljava/util/Collection;Ljava/lang/Class;)Ljava/util/Collection;"
                )
            );
        if !lookup && !view {
            return Ok(None);
        }
        let Some(root) = args
            .iter()
            .find_map(|arg| self.identity_set_from_map_root(arg))
        else {
            return Ok(None);
        };
        if matches!(r.name.as_str(), "removeAll" | "retainAll")
            && let Some(receiver) = receiver
        {
            self.mark_collection_uncertain(receiver);
        }
        self.count_identity_call(r, &root).map(Some)
    }

    /// Count `r`, an identity-collection call whose answer depends on an identity the runtime
    /// doesn't keep, and answer its neutral value. Never fall through to the rest of the
    /// dispatch: a counted call must not also run (#464). A counted mutation leaves `changed`
    /// uncertain, so its later calls are counted rather than answered from contents the call may
    /// have changed.
    #[inline(never)]
    fn count_identity_call(
        &mut self,
        r: &MethodRef,
        changed: &Value,
    ) -> Result<Value, NativeError> {
        let neutral = self.host.unknown_operand_call(r)?;
        // Preserve the printable empty shape of a neutral collection, while
        // counting this rendering too. Never render its stale snapshot.
        if (r.name == "toString" && r.descriptor == "()Ljava/lang/String;")
            || (r.owner == "java/lang/String"
                && r.name == "valueOf"
                && r.descriptor == "(Ljava/lang/Object;)Ljava/lang/String;")
        {
            let text = match self.host_collection_kind(changed) {
                Some(object_methods::CollectionKind::Map) => Some("{}"),
                Some(
                    object_methods::CollectionKind::List | object_methods::CollectionKind::Set,
                ) => Some("[]"),
                None => None,
            };
            if let Some(text) = text {
                return Ok(Value::Ref(Some(text.into())));
            }
        }
        if mutates(&r.name) {
            self.mark_collection_uncertain(changed);
        }
        // Collection iterator factories return a live iterator, even when
        // its contents are unknown. Keep the origin and existing uncertainty
        // flag so hasNext/next count instead of dereferencing a null result
        // or treating an empty placeholder as an exact iterator.
        if return_desc(&r.descriptor) == "Ljava/util/Iterator;"
            && let Some(iterator) = self.host.new_host_iterator(Vec::new(), None)
        {
            if let Some(marker) = host_iterator::marker(&iterator) {
                self.host.set_host_iterator_origin(marker, changed.clone());
            }
            self.mark_collection_uncertain(changed);
            return Ok(iterator);
        }
        if matches!(
            return_desc(&r.descriptor),
            "Ljava/util/stream/Stream;"
                | "Ljava/util/stream/IntStream;"
                | "Ljava/util/stream/LongStream;"
                | "Ljava/util/stream/DoubleStream;"
                | "Ljava/util/stream/BaseStream;"
        ) {
            // Keep a live source without reading a snapshot of uncertain
            // contents. Every stage/terminal follows this origin and counts.
            let stream = self.new_stream(&r.owner, &r.name, Vec::new());
            self.record_stream_kind(&stream, return_desc(&r.descriptor));
            if let Some(marker) = expect_ref(&stream)
                && let Some(entry) = self.streams.get_mut(marker)
            {
                entry.origin = Some(changed.clone());
            }
            self.mark_collection_uncertain(changed);
            return Ok(stream);
        }
        // Every counted collection-valued result is an uncertain projection,
        // including factories introduced by SequencedCollection/Map. Retain
        // the source rather than exposing a fresh exact empty placeholder.
        if self.host_collection_kind(&neutral).is_some() || self.host.holds_collection(&neutral) {
            if let (Some(view), Some(source)) = (expect_ref(&neutral), expect_ref(changed)) {
                self.host.note_view_copy(view, source);
                self.host.note_view_kind(view, &r.name);
                self.host.mark_host_collection_uncertain(view);
            }
            self.mark_collection_uncertain(&neutral);
        }
        if r.name == "next"
            && return_desc(&r.descriptor) == "Ljava/lang/Object;"
            && (self.host_collection_kind(changed) == Some(object_methods::CollectionKind::Map)
                || expect_ref(changed)
                    .and_then(|key| self.host.view_copy_kind(key))
                    .as_deref()
                    == Some("entrySet"))
        {
            let entry = self.new_object("java/util/Map$Entry");
            self.mark_collection_uncertain(&entry);
            return Ok(entry);
        }
        Ok(neutral)
    }

    /// Count `r` and taint `collection` (plus its inverse when it is a
    /// `HashBiMap`), returning the neutral result without mutating the
    /// collection. Every later read of the collection or any view/entry/
    /// iterator derived from it will then be counted too (#598).
    #[inline(never)]
    #[cold]
    pub(crate) fn count_and_taint_collection(
        &mut self,
        r: &MethodRef,
        collection: &Value,
    ) -> Result<Value, NativeError> {
        let neutral = self.host.unknown_operand_call(r)?;
        self.mark_collection_uncertain(collection);
        if let Some(marker) = expect_ref(collection)
            && let Some(partner) = self.bimap_inverse_of(marker)
        {
            self.mark_collection_uncertain(&partner);
        }
        Ok(neutral)
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Count a `java.lang.Object` call whose slot or hash no run can name,
    /// before any further user `equals`/`hashCode` runs.
    fn count_unplaced_probe(&mut self, name: &str, descriptor: &str) -> Result<(), NativeError> {
        self.host.unknown_operand_call(&MethodRef {
            owner: "java/lang/Object".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        })?;
        Ok(())
    }

    /// Whether `handle`'s `equals` may run user code: a jar object, a
    /// collection, or a handle holding a value whose `equals` is not pure. A
    /// handle that compares by its key (a `MethodHandle`, a `Path`) runs none.
    fn handle_equals_may_run_user_code(&self, handle: &crate::runtime::host_ref::HostRef) -> bool {
        crate::runtime::jar_object::is_object_handle(handle)
            || handle
                .values()
                .is_some_and(|held| held.iter().any(|value| !self.pure_equality(value)))
    }

    /// Whether `key`'s unknown hash may have stopped before user code a Java
    /// `hashCode` would have run: a list, set, map or handle hashed element
    /// by element. A pure value, an object keeping `Object.hashCode`, a
    /// stream and an identity collection (the keys' identity hashes) run none.
    fn hash_may_skip_user_code(&mut self, key: &Value) -> Result<bool, NativeError> {
        if self.pure_equality(key) || self.is_live_stream_value(key) {
            return Ok(false);
        }
        if !matches!(self.equality_of(key), Equality::Host) {
            return Ok(false);
        }
        // A handle compared by its key (a `MethodHandle`, a `Path`) holds no
        // user `hashCode`.
        if let Value::Host(handle) = key
            && !self.handle_equals_may_run_user_code(handle)
        {
            return Ok(false);
        }
        Ok(self.identity_collection_hash(key)?.is_none())
    }

    /// `probe(pe)`: `floorMod(pe.hashCode(), buckets)`, then `pe.equals(ee)`
    /// slot by slot until an empty slot.
    fn probe(&mut self, table: &ProbeTable, key: &Value) -> Result<Probe, NativeError> {
        let hash = self.java_hash(key)?;
        self.probe_hashed(table, key, hash)
    }

    /// [`Self::probe`] for a key whose `hashCode()` (`hash`) the caller ran:
    /// the key is hashed once per probe, a stored key never.
    fn probe_hashed(
        &mut self,
        table: &ProbeTable,
        key: &Value,
        hash: Option<i32>,
    ) -> Result<Probe, NativeError> {
        let buckets = table.slots.len();
        let Some(hash) = hash.filter(|_| !table.unknown) else {
            // Without a position, only an answer no probe order can change:
            // a pure key's membership, or a key that keeps `Object.equals`.
            let pure = self.pure_equality(key);
            let identity = matches!(
                self.equality_of(key),
                Equality::Identity | Equality::Platform
            );
            if !pure && !identity {
                // A handle: its row's `equals` against every slot. Equal
                // handles hash alike, so Java's probe from the key's slot
                // meets the equal one before an empty slot, and the same
                // object (its origin, kept in the slot) is proved equal. A
                // chat component is not: it changes in place, and its slot
                // keeps the hash it had when the set was made (#193).
                if let Value::Host(handle) = key
                    && handle.kind() != crate::runtime::host_ref::HostKind::Component
                {
                    if self.handle_equals_may_run_user_code(handle) {
                        // The row's `equals` runs user code (a jar object, a
                        // collection or a handle holding one), and Java runs
                        // it only at the slots its probe visits, which a
                        // position no run can name leaves open. Count here,
                        // before any `equals` runs: a scan of every stored
                        // key would call it where Java does not. Only the
                        // same object, proved to hash alike, is a hit.
                        self.count_unplaced_probe("equals", "(Ljava/lang/Object;)Z")?;
                        for (slot, stored) in table.slots.iter().enumerate() {
                            let Some(stored) = stored else { continue };
                            if let Value::Host(other) = stored
                                && handle.same_object(other) == Some(true)
                                && proved_hash_alike(hash, table.hash_at(slot), key, stored)
                            {
                                return Ok(Probe::Found(slot));
                            }
                        }
                        return Ok(Probe::Unknown);
                    }
                    for (slot, stored) in table.slots.iter().enumerate() {
                        let Some(stored) = stored else { continue };
                        if handle.equals(stored, &mut object_methods::RuntimeNested::new(self))?
                            == Some(true)
                        {
                            // Equal elements hash alike, unless one of them is
                            // or holds an identity set: a set equal to it by
                            // value hashes by value, the identity set by its
                            // keys' identity hashes, and the probe from the
                            // key's slot may or may not meet it. Only the
                            // hashes known (the key's now, the stored key's
                            // when the table was made) or the same object
                            // prove it; otherwise the probe is unknown and
                            // the caller counts it.
                            if proved_hash_alike(hash, table.hash_at(slot), key, stored) {
                                return Ok(Probe::Found(slot));
                            }
                            return Ok(Probe::Unknown);
                        }
                    }
                }
                return Ok(Probe::Unknown);
            }
            for (slot, stored) in table.slots.iter().enumerate() {
                let Some(stored) = stored else { continue };
                if object_methods::identical(stored, key)
                    || (pure && self.java_equals(key, stored)?)
                {
                    return Ok(Probe::Found(slot));
                }
            }
            return Ok(Probe::Unknown);
        };
        if buckets == 0 {
            return Ok(Probe::Empty(0));
        }
        let mut index = i64::from(hash).rem_euclid(buckets as i64) as usize;
        loop {
            let Some(stored) = &table.slots[index] else {
                return Ok(Probe::Empty(index));
            };
            if self.java_equals(key, stored)? {
                return Ok(Probe::Found(index));
            }
            index = (index + 1) % buckets;
        }
    }

    /// Lay out `keys` as `SetN(input)`/`MapN(input)` does, throwing on a
    /// duplicate (`duplicate element: e` / `duplicate key: k`).
    fn lay_out(&mut self, keys: &[Value], what: &str) -> Result<ProbeTable, NativeError> {
        let mut table = ProbeTable {
            slots: vec![None; keys.len() * 2],
            hashes: vec![None; keys.len() * 2],
            unknown: false,
        };
        for key in keys {
            if *key == Value::Ref(None) {
                return Err(thrown("java/lang/NullPointerException", None));
            }
            let hash = self.java_hash(key)?;
            // `List.hashCode` hashes every element, the model stops at the
            // first it cannot hash: the user `hashCode` calls after it never
            // ran. Count that here, before any further user code runs.
            if hash.is_none() && self.hash_may_skip_user_code(key)? {
                self.count_unplaced_probe("hashCode", "()I")?;
            }
            match self.probe_hashed(&table, key, hash)? {
                Probe::Found(_) => {
                    let text = self.value_of_text(key, "Ljava/lang/Object;", "", "of")?;
                    return Err(thrown(
                        "java/lang/IllegalArgumentException",
                        Some(format!("duplicate {what}: {text}")),
                    ));
                }
                Probe::Empty(slot) => {
                    table.slots[slot] = Some(key.clone());
                    table.hashes[slot] = hash;
                }
                Probe::Unknown => {
                    // An identity-hashed element: kept, at a slot no run can
                    // name. A handle is a duplicate of a stored handle its
                    // row's `equals` matches when Java's probe is proved to
                    // meet it: the key and the stored key hash alike (the
                    // hashes known when each was stored, the same object, or
                    // a chat component's equal contents). Equal but not
                    // proved to hash alike (an identity set against a value
                    // set), or an unknown `equals`, is counted: whether Java
                    // throws depends on slots no run can name. Never merged
                    // by key. A handle whose `equals` runs user code was
                    // counted by the probe before any `equals` ran: no scan.
                    if let Value::Host(handle) = key
                        && (handle.kind() == crate::runtime::host_ref::HostKind::Component
                            || !self.handle_equals_may_run_user_code(handle))
                    {
                        let stored_handles: Vec<(usize, Value)> = table
                            .slots
                            .iter()
                            .enumerate()
                            .filter_map(|(slot, stored)| Some((slot, stored.clone()?)))
                            .collect();
                        for (slot, other) in stored_handles {
                            if !matches!(other, Value::Host(_)) {
                                continue;
                            }
                            let equal = handle
                                .equals(&other, &mut object_methods::RuntimeNested::new(self))?;
                            if equal == Some(true)
                                && (handle.kind() == crate::runtime::host_ref::HostKind::Component
                                    || proved_hash_alike(hash, table.hash_at(slot), key, &other))
                            {
                                let text =
                                    self.value_of_text(key, "Ljava/lang/Object;", "", "of")?;
                                return Err(thrown(
                                    "java/lang/IllegalArgumentException",
                                    Some(format!("duplicate {what}: {text}")),
                                ));
                            }
                            if equal != Some(false) {
                                self.count_unplaced_probe("equals", "(Ljava/lang/Object;)Z")?;
                            }
                        }
                    }
                    table.unknown = true;
                    if let Some(free) = table.slots.iter().position(Option::is_none) {
                        table.slots[free] = Some(key.clone());
                        table.hashes[free] = hash;
                    }
                }
            }
        }
        Ok(table)
    }

    /// The host's unmodifiable `kind` (`List`/`Set`/`Map`) over `values`,
    /// through its fixed-arity factory for any count.
    fn host_unmodifiable(&mut self, kind: &str, values: &[Value]) -> Result<Value, NativeError> {
        self.host
            .immutable_collection(&kind.to_ascii_lowercase(), values.to_vec())
            .ok_or_else(|| NativeError::Metadata("immutable collection host missing".into()))
    }

    /// `Set.of(elements)`: `Set12` for one or two, `SetN` otherwise.
    pub(crate) fn set_of(&mut self, elements: &[Value]) -> Result<Value, NativeError> {
        match elements {
            [] => {}
            [one] if *one == Value::Ref(None) => {
                return Err(thrown("java/lang/NullPointerException", None));
            }
            [_] => {}
            [first, second] => {
                // `e0.equals(Objects.requireNonNull(e1))`.
                if *second == Value::Ref(None) || *first == Value::Ref(None) {
                    return Err(thrown("java/lang/NullPointerException", None));
                }
                if self.java_equals(first, second)? {
                    let text = self.value_of_text(first, "Ljava/lang/Object;", "", "of")?;
                    return Err(thrown(
                        "java/lang/IllegalArgumentException",
                        Some(format!("duplicate element: {text}")),
                    ));
                }
            }
            _ => {}
        }
        let table = if elements.len() > 2 {
            Some(self.lay_out(elements, "element")?)
        } else {
            None
        };
        let set = self.host_unmodifiable("Set", elements)?;
        if let Some(marker) = expect_ref(&set) {
            self.host
                .store_probe_table(marker, table.unwrap_or_default());
        }
        Ok(set)
    }

    /// `Map.of(k0, v0, ...)`/`Map.ofEntries`: `Map1` for one pair, `MapN`
    /// otherwise (keys and values must not be null).
    fn map_of(&mut self, pairs: &[Value]) -> Result<Value, NativeError> {
        if pairs.contains(&Value::Ref(None)) {
            return Err(thrown("java/lang/NullPointerException", None));
        }
        let keys: Vec<Value> = pairs.iter().step_by(2).cloned().collect();
        let table = if keys.len() > 1 {
            Some(self.lay_out(&keys, "key")?)
        } else {
            None
        };
        let map = self.host_unmodifiable("Map", pairs)?;
        if let Some(marker) = expect_ref(&map) {
            self.host
                .store_probe_table(marker, table.unwrap_or_default());
        }
        Ok(map)
    }

    /// The factories: `List.of`/`Set.of`/`Map.of` (fixed and varargs),
    /// `Map.ofEntries`, and the counted `Set.copyOf`/`Map.copyOf` of jar
    /// elements.
    pub(crate) fn immutable_factory(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let varargs = r.descriptor.starts_with("([");
        // `List.of((Object[]) null)`, `Set.of`, `Map.ofEntries`: each reads
        // the array's length first.
        if varargs
            && matches!(
                (r.owner.as_str(), r.name.as_str()),
                ("java/util/List" | "java/util/Set", "of") | ("java/util/Map", "ofEntries")
            )
            && args.first() == Some(&Value::Ref(None))
        {
            let name = if r.name == "ofEntries" {
                "entries"
            } else {
                "elements"
            };
            return Err(thrown(
                "java/lang/NullPointerException",
                Some(format!(
                    "Cannot read the array length because \"{name}\" is null"
                )),
            ));
        }
        let array = |runtime: &Self| -> Option<Vec<Value>> {
            let array = args.first()?;
            runtime.array(array).ok().map(std::borrow::Cow::into_owned)
        };
        match (r.owner.as_str(), r.name.as_str()) {
            ("java/util/List", "of") if varargs => {
                let Some(elements) = array(self) else {
                    return Ok(None);
                };
                if elements.contains(&Value::Ref(None)) {
                    return Err(thrown("java/lang/NullPointerException", None));
                }
                self.host
                    .immutable_collection_from("java/util/List", "of", "list", elements)
                    .ok_or_else(|| {
                        NativeError::Metadata("immutable collection host missing".into())
                    })
                    .map(Some)
            }
            ("java/util/Set", "of") => {
                let elements = if varargs {
                    let Some(elements) = array(self) else {
                        return Ok(None);
                    };
                    elements
                } else {
                    args.to_vec()
                };
                self.set_of(&elements).map(Some)
            }
            ("java/util/Map", "of") => self.map_of(args).map(Some),
            ("java/util/Map", "ofEntries") => {
                let Some(entries) = array(self) else {
                    return Ok(None);
                };
                let mut pairs = Vec::with_capacity(entries.len() * 2);
                for entry in &entries {
                    if *entry == Value::Ref(None) {
                        return Err(thrown("java/lang/NullPointerException", None));
                    }
                    if let Some(root) = self.uncertain_identity_root(entry, r) {
                        return self.count_identity_call(r, &root).map(Some);
                    }
                    let Some((key, value)) = self.host.map_entry_parts(entry) else {
                        return Ok(None);
                    };
                    pairs.extend([key, value]);
                }
                self.map_of(&pairs).map(Some)
            }
            ("java/util/Set" | "java/util/Map", "copyOf") => {
                let Some(source) = args.first() else {
                    return Ok(None);
                };
                let elements = self.collection_elements(source).unwrap_or_default();
                let jar = elements.iter().any(|value| {
                    matches!(
                        self.equality_of(value),
                        Equality::Jar {
                            equals: Some(_),
                            ..
                        }
                    )
                });
                if jar {
                    return self.host.unknown_operand_call(r).map(|_| None);
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    /// Whether `value` is a `newSetFromMap` set over an `IdentityHashMap` of
    /// two or more keys, itself or seen through a synchronized or unmodifiable
    /// view: it iterates in the keys' identity-hash order, which no run
    /// reproduces. The host keeps the keys in insertion order, so every path
    /// that walks, prints or copies the set in that order counts instead.
    pub(crate) fn identity_set_order_unknown(&mut self, value: &Value) -> bool {
        if self.host.set_from_map_order_unknown_value(value)
            || self
                .host
                .set_from_map_order_unknown_value(&self.root_map_of_view(value.clone()).0)
        {
            self.host
                .mark_nondeterministic("java-identity-hash-iteration");
            return true;
        }
        false
    }

    /// Whether `value` is a `Set.of`/`Map.of` of two or more elements, whose
    /// iteration order is random per JVM run, or a `newSetFromMap` set over
    /// an `IdentityHashMap` of two or more keys (identity hashes).
    pub(crate) fn random_order(&mut self, value: &Value) -> bool {
        // A `newSetFromMap(new IdentityHashMap<>())` set of two or more
        // elements iterates in identity-hash order, random per JVM run too.
        if self.identity_set_order_unknown(value) {
            return true;
        }
        let Some(marker) = expect_ref(value).cloned() else {
            return false;
        };
        let Some((map, table)) = self.probed_kind(value) else {
            return false;
        };
        self.host.store_probe_table(&marker, table);
        let size = self
            .collection_elements(value)
            .map_or(0, |entries| entries.len());
        let random = size / if map { 2 } else { 1 } >= 2;
        if random {
            self.host
                .mark_nondeterministic("java-random-immutable-iteration");
        }
        random
    }

    /// `null` looked up in a JDK `Set.of`/`Map.of`/`copyOf` collection, or in
    /// a view of one, is a `NullPointerException`. A laid-out `Set.of`/`Map.of`
    /// throws it from its own probe; this is for the `copyOf` and collector
    /// ones, which have no table, and for the map views.
    fn null_hostile_lookup(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let null = Value::Ref(None);
        let looks_up_null = args.first() == Some(&null);
        let may_walk_to_null = r.name == "containsAll"
            && args.first().is_some_and(|other| {
                self.host_collection_kind(other).is_some()
                    && self
                        .collection_elements(other)
                        .is_ok_and(|elements| elements.contains(&null))
            });
        if !looks_up_null && !may_walk_to_null {
            return Ok(None);
        }
        let looked_up = self.root_map_of_view(receiver.clone()).0;
        let view = expect_ref(&looked_up).and_then(|view| {
            let source = self.host.view_copy_source(view)?;
            Some((source, self.host.view_copy_kind(view)))
        });
        let (source, entry_view) = match view {
            Some((source, kind)) => (
                crate::runtime::jar_object::stored_value(&source),
                kind.as_deref() == Some("entrySet"),
            ),
            None => (looked_up, false),
        };
        let (set, unmodifiable) = self.root_map_of_view(source);
        let Some(marker) = expect_ref(&set).cloned() else {
            return Ok(None);
        };
        let jdk = self.host.is_jdk_list_of(&marker);
        let laid_out = match self.probed_kind(&set) {
            Some((_, table)) => {
                self.host.store_probe_table(&marker, table);
                true
            }
            None => false,
        };
        let class = self.host_collection_class(&set);
        let hostile = (jdk || laid_out)
            && class
                .as_deref()
                .is_some_and(|class| SETS.contains(&class) || MAPS.contains(&class));
        // Of the entry sets only `Map1`'s (a `Set.of` of its one entry) throws:
        // `MapN`'s and an unmodifiable map's answer `false` for `null`.
        if !hostile || (entry_view && (unmodifiable || self.collection_elements(&set)?.len() != 2))
        {
            return Ok(None);
        }
        if looks_up_null {
            if r.name == "containsAll" {
                return Err(contains_all_null(class.as_deref()));
            }
            // `Map1` and `Set12` compare with `equals`, `MapN.get` hashes, and
            // the rest (the empty ones too) require the argument to be there.
            let len = self.collection_elements(&set)?.len();
            let map = class.as_deref().is_some_and(|class| MAPS.contains(&class));
            let message = if len == 2 && map || !map && matches!(len, 1 | 2) {
                Some("Cannot invoke \"Object.equals(Object)\" because \"o\" is null")
            } else if map && len > 0 && matches!(r.name.as_str(), "get" | "getOrDefault") {
                Some("Cannot invoke \"Object.hashCode()\" because \"pk\" is null")
            } else {
                None
            };
            Err(thrown(
                "java/lang/NullPointerException",
                message.map(str::to_owned),
            ))
        } else if set == *receiver && laid_out {
            Ok(None)
        } else {
            // Whether `containsAll` reaches the `null` depends on the elements
            // before it.
            self.host.unknown_operand_call(r).map(Some)
        }
    }

    /// `containsAll` on a `copyOf` set or on a `keySet`/`values`/`entrySet`
    /// of an immutable map, when a jar `equals` or a `null` is asked for: one
    /// `contains` after another until one is `false` (`AbstractCollection`),
    /// each compared, refused or counted as that call is on its own. The
    /// host's own matched by identity. `None` when the order to ask in isn't
    /// settled (a collection of two or more that is no list), and for every
    /// other receiver: a laid-out `Set.of` probes for itself.
    fn immutable_contains_all(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let ("containsAll", [wanted]) = (r.name.as_str(), args) else {
            return Ok(None);
        };
        let Some(kind) = self.host_collection_kind(wanted) else {
            return Ok(None);
        };
        let looked_up = self.root_map_of_view(receiver.clone()).0;
        let Some(marker) = expect_ref(&looked_up).cloned() else {
            return Ok(None);
        };
        let immutable = |runtime: &Self, marker: &str| {
            marker.starts_with("java/util/ImmutableCollections$")
                || runtime.host.is_jdk_list_of(marker)
        };
        let applies = match self.host.view_copy_source(&marker) {
            Some(source) => {
                let (map, _) = self.root_map_of_view(crate::runtime::jar_object::stored_value(&source));
                expect_ref(&map).is_some_and(|map| immutable(self, map))
            }
            None => {
                let laid_out = match self.probed_kind(&looked_up) {
                    Some((_, table)) => {
                        self.host.store_probe_table(&marker, table);
                        true
                    }
                    None => false,
                };
                !laid_out
                    && immutable(self, &marker)
                    && self.host_collection_kind(&looked_up)
                        == Some(object_methods::CollectionKind::Set)
            }
        };
        if !applies {
            return Ok(None);
        }
        let wanted = self.collection_elements(wanted)?;
        if (wanted.len() > 1 && kind != object_methods::CollectionKind::List)
            || !wanted.iter().any(|value| self.jar_equals(value))
        {
            return Ok(None);
        }
        for element in wanted {
            let found = self.call_virtual(
                jdk_call::Site::Interface,
                "java/util/Collection",
                "contains",
                "(Ljava/lang/Object;)Z",
                receiver,
                &[element],
            )?;
            if found != Value::Int(1) {
                return Ok(Some(Value::Int(0)));
            }
        }
        Ok(Some(Value::Int(1)))
    }

    /// A method reference to a lookup (`map::get`, `set::contains`) on a JDK
    /// immutable collection or an identity collection, also through the
    /// synchronized and unmodifiable views over them and through a map's
    /// `keySet`/`values`/`entrySet`, runs the direct call's chain, so it
    /// compares as that call does or is counted (#752); the host's own
    /// lookups match by marker alone. So does one on any other JDK collection
    /// that asks for `null` or a value that is not
    /// [`Self::marker_exact`], or whose order is a comparator's. `Ok(None)`
    /// for every other member and receiver.
    pub(crate) fn invoke_lookup_reference(
        &mut self,
        target: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if !is_lookup(target) {
            return Ok(None);
        }
        let mut root = self.root_map_of_view(receiver.clone()).0;
        if let Some(source) = expect_ref(&root).and_then(|view| self.host.view_copy_source(view)) {
            root = self
                .root_map_of_view(crate::runtime::jar_object::stored_value(&source))
                .0;
        }
        let immutable = expect_ref(&root).is_some_and(|marker| {
            marker.starts_with("java/util/ImmutableCollections$")
                || self.host.is_jdk_list_of(marker)
        });
        let exact = |runtime: &Self, value: &Value| {
            *value != Value::Ref(None) && runtime.marker_exact(value)
        };
        let needs_equals = match (target.name.as_str(), args) {
            ("containsAll", [wanted]) => {
                self.host_collection_kind(wanted).is_none()
                    || !self
                        .collection_elements(wanted)
                        .is_ok_and(|wanted| wanted.iter().all(|value| exact(self, value)))
            }
            (_, [needle, ..]) => !exact(self, needle),
            _ => false,
        };
        // A jar class's own collection is left to its own body below.
        let by_equals = target.owner.starts_with("java/util/")
            && (needs_equals || self.sorted_lookup(receiver));
        if !immutable && !by_equals && !self.tracks_identity_args(receiver) {
            return Ok(None);
        }
        // `ArrayList::contains` names a class, `List::contains` an interface.
        let site = if matches!(
            target.owner.as_str(),
            "java/util/Collection"
                | "java/util/SequencedCollection"
                | "java/util/List"
                | "java/util/Set"
                | "java/util/Map"
                | "java/util/Queue"
                | "java/util/Deque"
        ) {
            jdk_call::Site::Interface
        } else {
            jdk_call::Site::Virtual
        };
        self.call_virtual(
            site,
            &target.owner,
            &target.name,
            &target.descriptor,
            receiver,
            args,
        )
        .map(Some)
    }

    /// The class of a `Set.of`/`Map.of` this module laid out.
    fn probed_kind(&mut self, value: &Value) -> Option<(bool, ProbeTable)> {
        let marker = expect_ref(value)?;
        let class = marker.split_once('#').map(|(class, _)| class)?;
        let map = if SETS.contains(&class) {
            false
        } else if MAPS.contains(&class) {
            true
        } else {
            return None;
        };
        let table = self.host.take_probe_table(marker)?;
        Some((map, table))
    }

    /// `Set.of`/`Map.of`/`Map.ofEntries`/`List.of`, `IdentityHashMap`, and the
    /// members of a laid-out `Set.of`/`Map.of`. `Ok(None)` leaves the call to
    /// the rest of the dispatch.
    pub(crate) fn invoke_immutable_collection(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
        identity_args: &[reference_identity::CallIdentity],
    ) -> Result<Option<Value>, NativeError> {
        if opcode == 0xb8 {
            if let Some(answer) = self.immutable_factory(r, args)? {
                return Ok(Some(answer));
            }
            return self.unordered_argument(r, args);
        }
        if opcode == 0xb7
            && r.owner == IDENTITY_MAP
            && r.name == "<init>"
            && let Some(receiver) = receiver
        {
            self.note_fresh_identity_collection(receiver);
            return self.unordered_argument(r, args);
        }
        let Some(receiver) = receiver.filter(|_| matches!(opcode, 0xb6 | 0xb9)) else {
            return self.unordered_argument(r, args);
        };
        // A counted call may have changed this collection or its root (#464): its contents are unknown.
        if let Some(root) = self.uncertain_identity_root(receiver, r) {
            return self.count_identity_call(r, &root).map(Some);
        }
        if is_lookup(r) {
            // A lookup through `unmodifiable*` views is the root's own.
            let (root, unmodifiable) = self.root_map_of_view(receiver.clone());
            let class = self.host_collection_class(&root);
            if unmodifiable
                && class.as_deref().is_some_and(|class| {
                    class == IDENTITY_MAP || SETS.contains(&class) || MAPS.contains(&class)
                })
            {
                return self.invoke_immutable_collection(
                    r,
                    opcode,
                    Some(&root),
                    args,
                    identity_args,
                );
            }
            if let Some(answer) = self.immutable_contains_all(r, receiver, args)? {
                return Ok(Some(answer));
            }
            if let Some(answer) = self.null_hostile_lookup(r, receiver, args)? {
                return Ok(Some(answer));
            }
        }
        // Exact identity `hashCode()` / `equals(Object)` for identity collections
        // and views at every size (including empty and single-entry maps/sets,
        // and cross-map comparisons such as `HashMap.equals(IdentityHashMap)`).
        if r.name == "hashCode"
            && r.descriptor == "()I"
            && args.is_empty()
            && let Some(hash) = self.identity_collection_hash(receiver)?
        {
            return match hash {
                Some(code) => Ok(Some(Value::Int(code))),
                None => self.host.unknown_operand_call(r).map(Some),
            };
        }
        if r.name == "equals"
            && r.descriptor == "(Ljava/lang/Object;)Z"
            && let [other] = args
            && let Some(equal) = self.identity_collection_equals(receiver, other, r)?
        {
            return Ok(Some(Value::Int(i32::from(equal))));
        }
        // SetFromMap is a live mutable view; its retain/remove operations must
        // reach the backing map through hash collection dispatch.
        if self.host.is_set_from_map(receiver) {
            return Ok(None);
        }
        if crate::runtime::host_map_entry::is_identity_entry(receiver)
            && let Some(answer) = self.identity_entry_member(r, receiver, args, identity_args)?
        {
            return Ok(Some(answer));
        }
        if let ("equals", "(Ljava/lang/Object;)Z", [other]) =
            (r.name.as_str(), r.descriptor.as_str(), args)
            && matches!(
                other,
                Value::Host(handle)
                    if matches!(
                        handle.kind(),
                        crate::runtime::host_ref::HostKind::KotlinEnumEntries
                            | crate::runtime::host_ref::HostKind::KotlinEmptyCollection
                    )
            )
            && let (Some(left_kind), Some(right_kind)) = (
                self.host_collection_kind(receiver),
                self.host_collection_kind(other),
            )
            && left_kind == right_kind
        {
            let left = self.collection_elements(receiver)?;
            let right = self.collection_elements(other)?;
            if left_kind == object_methods::CollectionKind::List {
                if left.len() != right.len() {
                    return Ok(Some(Value::Int(0)));
                }
                for (left, right) in left.iter().zip(&right) {
                    if !self.objects_equals(left, right)? {
                        return Ok(Some(Value::Int(0)));
                    }
                }
                return Ok(Some(Value::Int(1)));
            }
            return Ok(Some(Value::Int(
                (left.is_empty() && right.is_empty()) as i32,
            )));
        }
        if self.host_collection_class(receiver).as_deref() == Some(IDENTITY_MAP) {
            return self.identity_map_member(r, receiver, args, identity_args);
        }
        // Gson's `LinkedTreeMap` (a `fromJson` read's map) keeps `Map`'s
        // default `compute`/`merge` bodies too, which the host's map model
        // cannot run over a jar function (#337). With a plain `String` key its
        // `compareTo` lookup is the `equals` one, so the stored key equal to
        // `key` is found as `identity_compute` finds it. Any other key is left
        // to the host, which counts it (#253 re-check B5).
        if self.host_collection_class(receiver).as_deref() == Some(gson_tree::TREE_MAP)
            && matches!(args.first(), Some(Value::Ref(Some(key))) if value_class::is_plain_string(key))
        {
            let entries = match self.host.mutable_collection_entries(receiver) {
                Some(entries) => entries,
                None => self.collection_elements(receiver)?,
            };
            if let Some(answer) =
                self.identity_compute(r, receiver, &entries, args, identity_args, false)?
            {
                return Ok(Some(answer));
            }
        }
        if self.host_collection_class(receiver).as_deref() == Some(IDENTITY_SET)
            && !self.host.is_set_from_map(receiver)
        {
            return self.identity_set_member(r, receiver, args, identity_args);
        }
        if let Some(answer) = self.identity_view_member(r, receiver, args, identity_args)? {
            return Ok(answer);
        }
        let Some(marker) = expect_ref(receiver).cloned() else {
            return Ok(None);
        };
        let Some((map, table)) = self.probed_kind(receiver) else {
            return self.unordered_argument(r, args);
        };
        let result = self.probed_member(r, receiver, map, &table, args);
        self.host.store_probe_table(&marker, table);
        result
    }

    /// `Sets.newIdentityHashSet()` is `Collections.newSetFromMap` over an
    /// `IdentityHashMap`: set membership compares handles with `==`, never
    /// their `equals` methods.
    fn identity_set_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        identity_args: &[reference_identity::CallIdentity],
    ) -> Result<Option<Value>, NativeError> {
        let marker = crate::runtime::jar_object::object_key(receiver).map(str::to_owned);
        if r.name == "clear" {
            if let Some(marker) = marker.as_deref() {
                self.identity_collections.tokens.remove(marker);
            }
            return Ok(None);
        }
        let Some(value) = args.first() else {
            return Ok(None);
        };
        let mut values = self.collection_elements(receiver)?;
        let (mut tokens, _) = self.load_identity_tokens(marker.as_deref(), values.len());
        let wanted = identity_args.first().cloned().flatten();
        let Some(position) = self.identity_position(&values, &tokens, value, wanted.as_ref())
        else {
            return self.count_identity_call(r, receiver).map(Some);
        };
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("add", "(Ljava/lang/Object;)Z") => {
                if position.is_some() {
                    Ok(Some(Value::Int(0)))
                } else {
                    values.push(value.clone());
                    tokens.push(wanted);
                    self.host.replace_mutable_collection(receiver, values);
                    self.store_identity_tokens(marker, tokens, Vec::new());
                    Ok(Some(Value::Int(1)))
                }
            }
            ("contains", "(Ljava/lang/Object;)Z") => {
                Ok(Some(Value::Int(position.is_some() as i32)))
            }
            ("remove", "(Ljava/lang/Object;)Z") => {
                let Some(index) = position else {
                    return Ok(Some(Value::Int(0)));
                };
                values.remove(index);
                tokens.remove(index);
                self.host.replace_mutable_collection(receiver, values);
                self.store_identity_tokens(marker, tokens, Vec::new());
                Ok(Some(Value::Int(1)))
            }
            _ => Ok(None),
        }
    }

    /// A `Set.of`/`Map.of` of two or more elements passed to a host model
    /// that may show its order: counted.
    pub(crate) fn unordered_argument(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if !self.shows_argument_order(r) {
            return Ok(None);
        }
        for arg in args {
            let Some(marker) = expect_ref(arg).cloned() else {
                continue;
            };
            let _ = &marker;
            if self.random_order(arg) {
                return self.host.unknown_operand_call(r).map(|_| None);
            }
        }
        Ok(None)
    }

    /// The members of a `Set.of`/`Map.of`.
    fn probed_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        map: bool,
        table: &ProbeTable,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if (map
            && matches!(
                r.name.as_str(),
                "put"
                    | "putAll"
                    | "putIfAbsent"
                    | "remove"
                    | "replace"
                    | "replaceAll"
                    | "compute"
                    | "computeIfAbsent"
                    | "computeIfPresent"
                    | "merge"
                    | "clear"
            ))
            || (!map
                && matches!(
                    r.name.as_str(),
                    "add" | "remove" | "clear" | "removeAll" | "retainAll"
                ))
        {
            return Err(thrown("java/lang/UnsupportedOperationException", None));
        }
        let entries = self.collection_elements(receiver)?;
        let size = if map {
            entries.len() / 2
        } else {
            entries.len()
        };
        let boolean = |flag: bool| Some(Value::Int(i32::from(flag)));
        let value_at = |entries: &[Value], key: &Value| -> Value {
            let marker = collection_item_marker(key);
            entries
                .chunks(2)
                .find(|pair| collection_item_marker(&pair[0]) == marker)
                .and_then(|pair| pair.get(1).cloned())
                .unwrap_or(Value::Ref(None))
        };
        // A key's slot: `Set12`/`Map1` compare in order; `SetN`/`MapN` probe.
        let find =
            |runtime: &mut Self, key: &Value| -> Result<Option<Option<Value>>, NativeError> {
                let step = if map { 2 } else { 1 };
                let stored: Vec<Value> = entries.iter().step_by(step).cloned().collect();
                if *key == Value::Ref(None) {
                    // `SetN`/`MapN`: `Objects.requireNonNull(o)`; `Set12`/`Map1`:
                    // `o.equals(..)`.
                    return Err(if table.slots.is_empty() {
                        null_receiver()
                    } else {
                        thrown("java/lang/NullPointerException", None)
                    });
                }
                if !table.slots.is_empty() {
                    return Ok(match runtime.probe(table, key)? {
                        Probe::Found(slot) => match &table.slots[slot] {
                            Some(stored) => Some(Some(stored.clone())),
                            None => Some(None),
                        },
                        Probe::Empty(_) => Some(None),
                        Probe::Unknown => None,
                    });
                }
                // `Set12.contains`: `o.equals(e0) || e1.equals(o)`; `Map1`:
                // `o.equals(k0)`.
                if let Some(first) = stored.first()
                    && runtime.java_equals(key, first)?
                {
                    return Ok(Some(Some(first.clone())));
                }
                if let Some(second) = stored.get(1)
                    && runtime.java_equals(second, key)?
                {
                    return Ok(Some(Some(second.clone())));
                }
                Ok(Some(None))
            };
        match (map, r.name.as_str(), r.descriptor.as_str(), args) {
            (false, "contains", "(Ljava/lang/Object;)Z", [key])
            | (true, "containsKey", "(Ljava/lang/Object;)Z", [key]) => {
                if size == 0 {
                    if *key == Value::Ref(None) {
                        return Err(thrown("java/lang/NullPointerException", None));
                    }
                    return Ok(boolean(false));
                }
                match find(self, key)? {
                    Some(found) => Ok(boolean(found.is_some())),
                    None => self.host.unknown_operand_call(r).map(|_| None),
                }
            }
            (true, "get", "(Ljava/lang/Object;)Ljava/lang/Object;", [key])
            | (true, "getOrDefault", _, [key, _]) => {
                let default = args.get(1).cloned().unwrap_or(Value::Ref(None));
                if size == 0 {
                    if *key == Value::Ref(None) {
                        return Err(thrown("java/lang/NullPointerException", None));
                    }
                    return Ok(Some(default));
                }
                match find(self, key)? {
                    Some(Some(stored)) => Ok(Some(value_at(&entries, &stored))),
                    Some(None) => Ok(Some(default)),
                    None => self.host.unknown_operand_call(r).map(|_| None),
                }
            }
            (_, "hashCode", "()I", []) => {
                // `Set12`/`Map1`: in element order; `SetN`/`MapN`: slot order.
                let mut keys: Vec<Value> = if table.slots.is_empty() || table.unknown {
                    entries
                        .iter()
                        .step_by(if map { 2 } else { 1 })
                        .cloned()
                        .collect()
                } else {
                    table.slots.iter().flatten().cloned().collect()
                };
                if table.unknown && keys.iter().any(|key| !self.pure_equality(key)) {
                    return self.host.unknown_operand_call(r).map(|_| None);
                }
                let mut hash = 0_i32;
                for key in keys.drain(..) {
                    let Some(part) = self.java_hash(&key)? else {
                        return self.host.unknown_operand_call(r).map(|_| None);
                    };
                    let part = if map {
                        let Some(value) = self.java_hash(&value_at(&entries, &key))? else {
                            return self.host.unknown_operand_call(r).map(|_| None);
                        };
                        part ^ value
                    } else {
                        part
                    };
                    hash = hash.wrapping_add(part);
                }
                Ok(Some(Value::Int(hash)))
            }
            (false, "equals", "(Ljava/lang/Object;)Z", [other]) => {
                // `AbstractImmutableSet.equals`: `contains(e)` for each of the
                // other set's elements, in its order.
                if other == receiver {
                    return Ok(boolean(true));
                }
                if self.host_collection_kind(other) != Some(object_methods::CollectionKind::Set) {
                    return Ok(None);
                }
                let theirs = self.collection_elements(other)?;
                if theirs.len() != size {
                    return Ok(boolean(false));
                }
                // The elements' `hashCode`/`equals` run in the other set's
                // order: an identity set has no reproducible one.
                if self.identity_set_order_unknown(other) {
                    return self.host.unknown_operand_call(r).map(|_| None);
                }
                for element in &theirs {
                    if *element == Value::Ref(None) {
                        return Ok(boolean(false));
                    }
                    match find(self, element)? {
                        Some(Some(_)) => {}
                        Some(None) => return Ok(boolean(false)),
                        None => return self.host.unknown_operand_call(r).map(|_| None),
                    }
                }
                Ok(boolean(true))
            }
            (false, "containsAll", "(Ljava/util/Collection;)Z", [other]) => {
                // `AbstractCollection.containsAll`: `contains(e)` for each of
                // the other's elements, in its order.
                if self.host_collection_kind(other).is_none() || self.random_order(other) {
                    return Ok(None);
                }
                for element in self.collection_elements(other)? {
                    if size == 0 {
                        if element == Value::Ref(None) {
                            return Err(thrown("java/lang/NullPointerException", None));
                        }
                        return Ok(boolean(false));
                    }
                    match find(self, &element)? {
                        Some(Some(_)) => {}
                        Some(None) => return Ok(boolean(false)),
                        None => return self.host.unknown_operand_call(r).map(|_| None),
                    }
                }
                Ok(boolean(true))
            }
            (true, "containsValue", "(Ljava/lang/Object;)Z", [wanted]) => {
                // `Map1`: `o.equals(v0)`; `MapN`: `requireNonNull(o)`, then
                // `o.equals(v)` in slot order.
                if *wanted == Value::Ref(None) {
                    return Err(if table.slots.is_empty() && size == 1 {
                        null_receiver()
                    } else {
                        thrown("java/lang/NullPointerException", None)
                    });
                }
                let keys: Vec<Value> = if table.slots.is_empty() {
                    entries.iter().step_by(2).cloned().collect()
                } else {
                    if table.unknown && !self.pure_equality(wanted) {
                        return self.host.unknown_operand_call(r).map(|_| None);
                    }
                    table.slots.iter().flatten().cloned().collect()
                };
                for key in &keys {
                    let stored = value_at(&entries, key);
                    if self.java_equals(wanted, &stored)? {
                        return Ok(boolean(true));
                    }
                }
                Ok(boolean(false))
            }
            // `getClass()` names the class, never the order (a `SetN` is an
            // object now, #156 P14c, so its `getClass` arrives here).
            (_, "size" | "isEmpty" | "getClass", _, []) => Ok(None),
            // Anything else may show the order: random for two or more.
            _ if size >= 2 => self.host.unknown_operand_call(r).map(|_| None),
            _ => Ok(None),
        }
    }

    /// Whether `a == b` is unknown where the host compares `a.equals(b)`: two
    /// equal strings or boxes (one object or two), or two equal host handles
    /// of a kind that is not canonical from different constructions
    /// (`HostRef::same_object`). Where it is known, the host's equality
    /// answer is the identity answer: unequal values are different objects,
    /// and an equal handle that is the same object is a hit.
    fn identity_unknown(&self, a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Host(left), Value::Host(right)) => left.same_object(right).is_none(),
            _ => self.equality_of(a) == Equality::Platform && a == b,
        }
    }

    /// Whether `receiver` is an identity-based collection, a view over one, or
    /// a live `IdentityHashMap` entry, so argument allocation provenance needs
    /// to be collected for calls on it.
    pub(crate) fn tracks_identity_args(&self, receiver: &Value) -> bool {
        if crate::runtime::host_map_entry::is_identity_entry(receiver) {
            return true;
        }
        if matches!(
            self.host_collection_class(&self.root_map_of_view(receiver.clone()).0)
                .as_deref(),
            Some(IDENTITY_MAP | IDENTITY_SET)
        ) {
            return true;
        }
        expect_ref(&self.root_map_of_view(receiver.clone()).0)
            .and_then(|view| self.host.view_copy_source(view))
            .is_some_and(|source| {
                let (root, _) = self.root_map_of_view(crate::runtime::jar_object::stored_value(&source));
                self.host_collection_class(&root).as_deref() == Some(IDENTITY_MAP)
            })
    }

    /// Compare two values by Java object identity (`==`), using optional
    /// bytecode allocation provenance (`ValueIdentity`).
    fn identity_match(
        &self,
        a: &Value,
        tok_a: Option<&reference_identity::ValueIdentity>,
        b: &Value,
        tok_b: Option<&reference_identity::ValueIdentity>,
    ) -> IdentityMatch {
        if a != b {
            return IdentityMatch::Different;
        }
        match (a, b) {
            (Value::Host(left), Value::Host(right)) => match left.same_object(right) {
                Some(true) => IdentityMatch::Same,
                Some(false) => IdentityMatch::Different,
                None => IdentityMatch::Unknown,
            },
            _ if self.equality_of(a) != Equality::Platform => IdentityMatch::Same,
            _ => match (tok_a, tok_b) {
                (
                    Some(reference_identity::ValueIdentity::Fresh(left)),
                    Some(reference_identity::ValueIdentity::Fresh(right)),
                ) => {
                    if left == right {
                        IdentityMatch::Same
                    } else {
                        IdentityMatch::Different
                    }
                }
                (
                    Some(reference_identity::ValueIdentity::Interned(left)),
                    Some(reference_identity::ValueIdentity::Interned(right)),
                ) => {
                    if left == right {
                        IdentityMatch::Same
                    } else {
                        IdentityMatch::Different
                    }
                }
                (
                    Some(reference_identity::ValueIdentity::CachedBox {
                        class: lc,
                        bits: lb,
                    }),
                    Some(reference_identity::ValueIdentity::CachedBox {
                        class: rc,
                        bits: rb,
                    }),
                ) => {
                    if lc == rc && lb == rb {
                        IdentityMatch::Same
                    } else {
                        IdentityMatch::Different
                    }
                }
                (
                    Some(reference_identity::ValueIdentity::CachedBox { .. }),
                    Some(reference_identity::ValueIdentity::Fresh(_)),
                )
                | (
                    Some(reference_identity::ValueIdentity::Fresh(_)),
                    Some(reference_identity::ValueIdentity::CachedBox { .. }),
                ) => IdentityMatch::Different,
                (
                    Some(reference_identity::ValueIdentity::Fresh(_)),
                    Some(reference_identity::ValueIdentity::Interned(text)),
                )
                | (
                    Some(reference_identity::ValueIdentity::Interned(text)),
                    Some(reference_identity::ValueIdentity::Fresh(_)),
                ) => {
                    if self.string_pool.is_intern_ambiguous(text) {
                        IdentityMatch::Unknown
                    } else {
                        IdentityMatch::Different
                    }
                }
                _ => IdentityMatch::Unknown,
            },
        }
    }

    /// Find `wanted` by Java reference identity among `stored_items` (with
    /// parallel `stored_tokens`). Returns `None` when any stored item's
    /// identity with `wanted` is unknown (so the caller must count the call),
    /// `Some(Some(index))` on a proven match, or `Some(None)` when every
    /// stored item is provably a different object.
    fn identity_position(
        &self,
        stored_items: &[Value],
        stored_tokens: &[reference_identity::CallIdentity],
        wanted: &Value,
        wanted_token: Option<&reference_identity::ValueIdentity>,
    ) -> Option<Option<usize>> {
        let mut found = None;
        for (index, stored) in stored_items.iter().enumerate() {
            let stored_token = stored_tokens.get(index).and_then(Option::as_ref);
            match self.identity_match(wanted, wanted_token, stored, stored_token) {
                IdentityMatch::Same => {
                    if found.is_none() {
                        found = Some(index);
                    }
                }
                IdentityMatch::Different => {}
                IdentityMatch::Unknown => return None,
            }
        }
        Some(found)
    }

    /// `compute`/`computeIfAbsent`/`computeIfPresent`/`merge` on an
    /// `IdentityHashMap` (`by_identity == true`), whose stored key equal to
    /// `key` (if any) is compared by reference identity, or on Gson's
    /// `LinkedTreeMap` with a plain `String` key (`by_identity == false`,
    /// #337), whose `compareTo` lookup is content equality. `Ok(None)` for
    /// every other member.
    fn identity_compute(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        entries: &[Value],
        args: &[Value],
        identity_args: &[reference_identity::CallIdentity],
        by_identity: bool,
    ) -> Result<Option<Value>, NativeError> {
        let name = r.name.as_str();
        let (key, function, incoming) = match (name, args) {
            ("merge", [key, value, function]) => (key, function, Some(value)),
            ("compute" | "computeIfAbsent" | "computeIfPresent", [key, function]) => {
                (key, function, None)
            }
            _ => return Ok(None),
        };
        let null_pointer = || thrown("java/lang/NullPointerException", None);
        if *function == Value::Ref(None) || incoming == Some(&Value::Ref(None)) {
            return Err(null_pointer());
        }
        let marker = by_identity
            .then(|| crate::runtime::jar_object::object_key(receiver).map(str::to_owned))
            .flatten();
        let key_token = if by_identity {
            identity_args.first().cloned().flatten()
        } else {
            None
        };
        let old_index = if by_identity {
            let stored_keys: Vec<Value> = entries.iter().step_by(2).cloned().collect();
            let (tokens, _) = self.load_identity_tokens(marker.as_deref(), stored_keys.len());
            let Some(found) =
                self.identity_position(&stored_keys, &tokens, key, key_token.as_ref())
            else {
                return self.count_identity_call(r, receiver).map(Some);
            };
            found
        } else {
            entries.chunks(2).position(|pair| pair[0] == *key)
        };
        let old = old_index.map_or(Value::Ref(None), |index| entries[index * 2 + 1].clone());
        let from_callback = !(name == "merge" && old == Value::Ref(None));
        let new = match name {
            // `v = get(k); if (v == null) { nv = f(k); if (nv != null) put }`.
            "computeIfAbsent" if old != Value::Ref(None) => return Ok(Some(old)),
            "computeIfAbsent" => match self.run_checked_callback(
                "java/util/function/Function",
                "apply",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                function,
                std::slice::from_ref(key),
            )? {
                crate::runtime::map_compute::CallbackOutcome::Exact(v) => v,
                crate::runtime::map_compute::CallbackOutcome::Counted => {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
            },
            // `if ((old = get(k)) != null) { nv = f(k, old); put or remove }`.
            "computeIfPresent" if old == Value::Ref(None) => return Ok(Some(Value::Ref(None))),
            "computeIfPresent" | "compute" => match self.run_checked_callback(
                "java/util/function/BiFunction",
                "apply",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                function,
                &[key.clone(), old.clone()],
            )? {
                crate::runtime::map_compute::CallbackOutcome::Exact(v) => v,
                crate::runtime::map_compute::CallbackOutcome::Counted => {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
            },
            // `nv = old == null ? value : f(old, value)`.
            _ if old == Value::Ref(None) => incoming.cloned().unwrap_or(Value::Ref(None)),
            _ => match self.run_checked_callback(
                "java/util/function/BiFunction",
                "apply",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                function,
                &[old.clone(), incoming.cloned().unwrap_or(Value::Ref(None))],
            )? {
                crate::runtime::map_compute::CallbackOutcome::Exact(v) => v,
                crate::runtime::map_compute::CallbackOutcome::Counted => {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
            },
        };
        if by_identity && self.collection_uncertain(receiver) {
            return self.count_identity_call(r, receiver).map(Some);
        }
        // The function may have changed the map: reload both the entries and
        // (for `IdentityHashMap`) the identity side tables so `put`/`remove`
        // act on the map as it is now.
        let mut entries = match self.host.mutable_collection_entries(receiver) {
            Some(entries) => entries,
            None => self.collection_elements(receiver)?,
        };
        if !by_identity {
            let current_index = entries.chunks(2).position(|pair| pair[0] == *key);
            match (current_index, new == Value::Ref(None)) {
                (Some(index), true) => {
                    if name == "compute" || old != Value::Ref(None) {
                        entries.drain(index * 2..index * 2 + 2);
                    }
                }
                (Some(index), false) => entries[index * 2 + 1] = new.clone(),
                (None, true) => {}
                (None, false) => entries.extend([key.clone(), new.clone()]),
            }
            self.host.replace_mutable_collection(receiver, entries);
            return Ok(Some(new));
        }
        let reloaded_keys: Vec<Value> = entries.iter().step_by(2).cloned().collect();
        let (mut tokens, mut value_tokens) =
            self.load_identity_tokens(marker.as_deref(), reloaded_keys.len());
        let Some(current_index) =
            self.identity_position(&reloaded_keys, &tokens, key, key_token.as_ref())
        else {
            return self.count_identity_call(r, receiver).map(Some);
        };
        let new_value_token = if from_callback {
            None
        } else {
            identity_args.get(1).cloned().flatten()
        };
        match (current_index, new == Value::Ref(None)) {
            (Some(index), true) => {
                // `compute`: `if (old != null || containsKey(k)) remove(k)`;
                // the others remove only a present non-null value.
                if name == "compute" || old != Value::Ref(None) {
                    entries.drain(index * 2..index * 2 + 2);
                    tokens.remove(index);
                    value_tokens.remove(index);
                }
            }
            (Some(index), false) => {
                entries[index * 2 + 1] = new.clone();
                value_tokens[index] = new_value_token;
            }
            (None, true) => {}
            (None, false) => {
                entries.extend([key.clone(), new.clone()]);
                tokens.push(key_token);
                value_tokens.push(new_value_token);
            }
        }
        self.host.replace_mutable_collection(receiver, entries);
        self.store_identity_tokens(marker, tokens, value_tokens);
        Ok(Some(new))
    }

    /// A member of a live `IdentityHashMap$EntryIterator$Entry`: keep the
    /// backing map's value-provenance table in sync with `setValue`, count any
    /// call when the backing map is uncertain, and count+mark uncertain when
    /// duplicate equal-valued keys make `setValue`'s target slot ambiguous.
    fn identity_entry_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        identity_args: &[reference_identity::CallIdentity],
    ) -> Result<Option<Value>, NativeError> {
        let Some(map_marker) = self.host.map_entry_source(receiver) else {
            return Ok(None);
        };
        let map_value = crate::runtime::jar_object::stored_value(&map_marker);
        if self.host_collection_class(&map_value).as_deref() != Some(IDENTITY_MAP) {
            return Ok(None);
        }
        if self.collection_uncertain(&map_value) {
            return self.count_identity_call(r, &map_value).map(Some);
        }
        if r.name != "setValue" || r.descriptor != "(Ljava/lang/Object;)Ljava/lang/Object;" {
            return Ok(None);
        }
        let Some(entries) = self.host.mutable_collection_entries(&map_value) else {
            return Ok(None);
        };
        let Some((entry_key, _)) = self.host.map_entry_parts(receiver) else {
            return Ok(None);
        };
        let mut matching = entries
            .chunks(2)
            .enumerate()
            .filter_map(|(index, pair)| (pair.first() == Some(&entry_key)).then_some(index));
        let Some(index) = matching.next() else {
            // Detached/removed entry: let host handle (count or update detached state).
            return Ok(None);
        };
        if matching.next().is_some() {
            // Multiple entries have equal-valued keys (e.g. distinct `new String("k")`
            // instances), so `StdHost::map_entry_set_value`'s value-equality lookup
            // cannot identify which slot belongs to this entry.
            return self.count_identity_call(r, &map_value).map(Some);
        }
        let pair_count = entries.len() / 2;
        let (keys, mut values) = self.load_identity_tokens(Some(&map_marker), pair_count);
        let before_gen = self.host.collection_generation(&map_marker);
        let old = self.host.invoke_instance(r, receiver, args)?;
        let after_gen = self.host.collection_generation(&map_marker);
        if after_gen != before_gen {
            values[index] = identity_args.first().cloned().flatten();
            self.store_identity_tokens(Some(map_marker.clone()), keys, values);
            self.refresh_map_views(&map_marker);
        }
        Ok(Some(old))
    }

    /// A member of a `keySet()`/`values()`/`entrySet()` copy of an
    /// `IdentityHashMap` (`hash_collections.rs` notes each copy's map): the
    /// map compares keys, values and entries' parts with `==`, so an argument
    /// whose identity with an equal stored one is unknown or disagrees with
    /// the host view copy's equality lookup is counted. `None` for any other
    /// receiver, or when the copy's equality answer is the identity one.
    fn identity_view_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        identity_args: &[reference_identity::CallIdentity],
    ) -> Result<Option<Option<Value>>, NativeError> {
        // A lookup through an unmodifiable view of the view is the view's own.
        let looked_up = match (r.name.as_str(), r.descriptor.as_str()) {
            ("contains", "(Ljava/lang/Object;)Z")
            | ("containsAll", "(Ljava/util/Collection;)Z") => {
                self.root_map_of_view(receiver.clone()).0
            }
            _ => receiver.clone(),
        };
        let Some(view) = expect_ref(&looked_up) else {
            return Ok(None);
        };
        let Some(source) = self.host.view_copy_source(view) else {
            return Ok(None);
        };
        let (source, saw_unmodifiable) =
            self.root_map_of_view(crate::runtime::jar_object::stored_value(&source));
        if self.host_collection_class(&source).as_deref() != Some(IDENTITY_MAP) {
            return Ok(None);
        }
        if self.collection_uncertain(&source) {
            return self
                .count_identity_call(r, &source)
                .map(|value| Some(Some(value)));
        }
        let entries = match self.host.mutable_collection_entries(&source) {
            Some(entries) => entries,
            None => self.collection_elements(&source)?,
        };
        let keys: Vec<Value> = entries.iter().step_by(2).cloned().collect();
        let values: Vec<Value> = entries.iter().skip(1).step_by(2).cloned().collect();
        let source_marker = crate::runtime::jar_object::object_key(&source).map(str::to_owned);
        let (key_tokens, value_tokens) =
            self.load_identity_tokens(source_marker.as_deref(), keys.len());
        // The arguments as the copy's elements: one, or a collection's.
        let mut wanted = Vec::new();
        for (arg_index, arg) in args.iter().enumerate() {
            match self.host_collection_kind(arg) {
                Some(_) => {
                    for element in self.collection_elements(arg).unwrap_or_default() {
                        wanted.push((element, None));
                    }
                }
                None => wanted.push((arg.clone(), identity_args.get(arg_index).cloned().flatten())),
            }
        }
        // `AbstractCollection.containsAll` iterates its argument first.
        if (r.name.as_str(), r.descriptor.as_str(), args)
            == (
                "containsAll",
                "(Ljava/util/Collection;)Z",
                &[Value::Ref(None)],
            )
        {
            let class = self.host_collection_class(&looked_up);
            return Err(contains_all_null(class.as_deref()));
        }
        let kind = self.host.view_copy_kind(view);
        let unknown = |runtime: &Self, value: &Value, among: &[Value]| {
            among
                .iter()
                .any(|stored| runtime.identity_unknown(value, stored))
        };
        if let Some(found) = self.identity_view_lookup(
            r,
            args,
            identity_args,
            kind.as_deref(),
            (&keys, &key_tokens),
            (&values, &value_tokens),
        ) {
            return match found {
                Some(found) => Ok(Some(Some(Value::Int(i32::from(found))))),
                None => self
                    .count_identity_call(r, &source)
                    .map(|value| Some(Some(value))),
            };
        }
        // Falling through delegates to the host's equality-based view copy, so
        // any equal-valued stored entry that is not provably the same object
        // (either unknown or a distinct allocation with equal text) must be
        // counted instead of letting equality answer wrongly.
        let ambiguous = wanted
            .iter()
            .any(|(value, wanted_token)| match kind.as_deref() {
                Some("keySet") => keys.iter().enumerate().any(|(index, stored)| {
                    if stored != value {
                        return false;
                    }
                    let stored_token = key_tokens.get(index).and_then(Option::as_ref);
                    self.identity_match(value, wanted_token.as_ref(), stored, stored_token)
                        != IdentityMatch::Same
                }),
                Some("values") => values.iter().enumerate().any(|(index, stored)| {
                    if stored != value {
                        return false;
                    }
                    let stored_token = value_tokens.get(index).and_then(Option::as_ref);
                    self.identity_match(value, wanted_token.as_ref(), stored, stored_token)
                        != IdentityMatch::Same
                }),
                Some("entrySet") => self
                    .host
                    .map_entry_parts(value)
                    .is_some_and(|(key, value)| {
                        unknown(self, &key, &keys) || unknown(self, &value, &values)
                    }),
                _ => false,
            });
        if ambiguous {
            return self
                .count_identity_call(r, &source)
                .map(|value| Some(Some(value)));
        }
        if !saw_unmodifiable
            && r.name == "removeIf"
            && r.descriptor == "(Ljava/util/function/Predicate;)Z"
        {
            if let Some(marker) = source_marker.as_deref() {
                self.identity_collections.tokens.remove(marker);
            }
            let view = view.clone();
            return self.map_view_remove_if(r, receiver, &view, args).map(Some);
        }
        if !saw_unmodifiable && mutates(&r.name) && !matches!(r.name.as_str(), "add" | "addAll") {
            if let Some(marker) = source_marker.as_deref() {
                self.identity_collections.tokens.remove(marker);
            }
            return self
                .count_identity_call(r, &source)
                .map(|value| Some(Some(value)));
        }
        Ok(None)
    }

    /// `contains`/`containsAll` on an `IdentityHashMap`'s `keySet`, `values` or
    /// `entrySet` compare with `==`, never with the elements' `equals`, also
    /// through the synchronized and unmodifiable views over them (#752). The
    /// outer `None` leaves the call to the rest of the dispatch; the inner one
    /// is an identity the runtime doesn't keep, so the call is counted.
    fn identity_view_lookup(
        &self,
        r: &MethodRef,
        args: &[Value],
        identity_args: &[reference_identity::CallIdentity],
        kind: Option<&str>,
        (keys, key_tokens): (&[Value], &[reference_identity::CallIdentity]),
        (values, value_tokens): (&[Value], &[reference_identity::CallIdentity]),
    ) -> Option<Option<bool>> {
        let kind = kind.filter(|kind| matches!(*kind, "keySet" | "values" | "entrySet"))?;
        let wanted: Vec<(Value, reference_identity::CallIdentity)> =
            match (r.name.as_str(), r.descriptor.as_str(), args) {
                ("contains", "(Ljava/lang/Object;)Z", [element]) => {
                    vec![(element.clone(), identity_args.first().cloned().flatten())]
                }
                ("containsAll", "(Ljava/util/Collection;)Z", [other]) => {
                    self.host_collection_kind(other)?;
                    self.collection_elements(other)
                        .ok()?
                        .into_iter()
                        .map(|element| (element, None))
                        .collect()
                }
                _ => return None,
            };
        // An `entrySet` lookup calls `getKey`/`getValue` of a `Map.Entry` it
        // doesn't know, which may throw or answer anything. `containsAll`
        // stops at the first absent element, so such an entry is counted
        // where Java meets it: in a list's order, or anywhere in a collection
        // whose order may differ from the host's (a salted `Set.of`).
        let parts = |element: &Value| {
            self.host
                .map_entry_parts(element)
                .or_else(|| self.simple_entry_parts(element))
        };
        let runs_code = |element: &Value| {
            kind == "entrySet"
                && *element != Value::Ref(None)
                && parts(element).is_none()
                && self.known_instance_of(element, "java/util/Map$Entry") != Some(false)
        };
        if let [other] = args
            && self.host_collection_kind(other) != Some(object_methods::CollectionKind::List)
            && wanted.iter().any(|(element, _)| runs_code(element))
        {
            return Some(None);
        }
        let mut all = Some(true);
        for (element, token) in &wanted {
            if runs_code(element) {
                return Some(None);
            }
            let token = token.as_ref();
            let found = match kind {
                "keySet" => self
                    .identity_position(keys, key_tokens, element, token)
                    .map(|position| position.is_some()),
                "values" => self
                    .identity_position(values, value_tokens, element, token)
                    .map(|position| position.is_some()),
                _ => match parts(element) {
                    Some((key, value)) => {
                        let mut found = Some(false);
                        for (index, (stored_key, stored_value)) in
                            keys.iter().zip(values).enumerate()
                        {
                            let key_token = key_tokens.get(index).and_then(Option::as_ref);
                            let value_token = value_tokens.get(index).and_then(Option::as_ref);
                            match (
                                self.identity_match(&key, None, stored_key, key_token),
                                self.identity_match(&value, None, stored_value, value_token),
                            ) {
                                (IdentityMatch::Same, IdentityMatch::Same) => {
                                    found = Some(true);
                                    break;
                                }
                                (IdentityMatch::Different, _) | (_, IdentityMatch::Different) => {}
                                _ => found = None,
                            }
                        }
                        found
                    }
                    // `null` or not a `Map.Entry`: never contained.
                    None => Some(false),
                },
            };
            match found {
                // One element proven absent settles `containsAll`.
                Some(false) => return Some(Some(false)),
                Some(true) => {}
                None => all = None,
            }
        }
        Some(all)
    }

    /// `IdentityHashMap`: a lookup by a key whose identity with an equal key
    /// is unknown ([`Self::identity_match`]), and the iteration of two or
    /// more keys, are counted. A handle put twice is one key.
    fn identity_map_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        identity_args: &[reference_identity::CallIdentity],
    ) -> Result<Option<Value>, NativeError> {
        let marker = crate::runtime::jar_object::object_key(receiver).map(str::to_owned);
        if r.name == "clear" {
            if let Some(marker) = marker.as_deref() {
                self.identity_collections.tokens.remove(marker);
            }
            return Ok(None);
        }
        // The stored keys themselves: a handle's construction survives only
        // in the `Value`, not in its marker.
        let entries = match self.host.mutable_collection_entries(receiver) {
            Some(entries) => entries,
            None => self.collection_elements(receiver)?,
        };
        let keyed = matches!(
            r.name.as_str(),
            "get"
                | "containsKey"
                | "put"
                | "remove"
                | "putIfAbsent"
                | "getOrDefault"
                | "replace"
                | "computeIfAbsent"
                | "computeIfPresent"
                | "compute"
                | "merge"
        );
        if keyed {
            let Some(key) = args.first() else {
                return Ok(None);
            };
            let key_token = identity_args.first().cloned().flatten();
            let stored_keys: Vec<Value> = entries.iter().step_by(2).cloned().collect();
            let (mut tokens, mut value_tokens) =
                self.load_identity_tokens(marker.as_deref(), stored_keys.len());
            let Some(position) =
                self.identity_position(&stored_keys, &tokens, key, key_token.as_ref())
            else {
                return self.count_identity_call(r, receiver).map(Some);
            };
            match r.name.as_str() {
                "get" | "getOrDefault" | "containsKey" | "remove" | "put" | "putIfAbsent"
                | "replace" => {
                    let contains = position.is_some();
                    if r.name == "containsKey" {
                        return Ok(Some(Value::Int(contains as i32)));
                    }
                    if r.name == "get" {
                        return Ok(Some(
                            position
                                .map_or(Value::Ref(None), |index| entries[index * 2 + 1].clone()),
                        ));
                    }
                    if r.name == "getOrDefault" {
                        return Ok(Some(position.map_or_else(
                            || args.get(1).cloned().unwrap_or(Value::Ref(None)),
                            |index| entries[index * 2 + 1].clone(),
                        )));
                    }
                    let mut updated = entries.clone();
                    let value = args.get(1).cloned().unwrap_or(Value::Ref(None));
                    match r.name.as_str() {
                        "remove" => {
                            if args.len() == 2 {
                                let Some(index) = position else {
                                    return Ok(Some(Value::Int(0)));
                                };
                                let wanted_token = identity_args.get(1).and_then(Option::as_ref);
                                let stored_token = value_tokens.get(index).and_then(Option::as_ref);
                                let matches = match self.identity_match(
                                    &value,
                                    wanted_token,
                                    &updated[index * 2 + 1],
                                    stored_token,
                                ) {
                                    IdentityMatch::Same => true,
                                    IdentityMatch::Different => false,
                                    IdentityMatch::Unknown => {
                                        return self.count_identity_call(r, receiver).map(Some);
                                    }
                                };
                                if matches {
                                    updated.drain(index * 2..index * 2 + 2);
                                    tokens.remove(index);
                                    value_tokens.remove(index);
                                    self.host.replace_mutable_collection(receiver, updated);
                                    self.store_identity_tokens(marker, tokens, value_tokens);
                                }
                                return Ok(Some(Value::Int(matches as i32)));
                            }
                            let Some(index) = position else {
                                return Ok(Some(Value::Ref(None)));
                            };
                            let old = updated[index * 2 + 1].clone();
                            updated.drain(index * 2..index * 2 + 2);
                            tokens.remove(index);
                            value_tokens.remove(index);
                            self.host.replace_mutable_collection(receiver, updated);
                            self.store_identity_tokens(marker, tokens, value_tokens);
                            return Ok(Some(old));
                        }
                        "put" => {
                            if let Some(index) = position {
                                let old = updated[index * 2 + 1].clone();
                                updated[index * 2 + 1] = value;
                                value_tokens[index] = identity_args.get(1).cloned().flatten();
                                self.host.replace_mutable_collection(receiver, updated);
                                self.store_identity_tokens(marker, tokens, value_tokens);
                                return Ok(Some(old));
                            }
                            updated.extend([key.clone(), value]);
                            tokens.push(key_token);
                            value_tokens.push(identity_args.get(1).cloned().flatten());
                            self.host.replace_mutable_collection(receiver, updated);
                            self.store_identity_tokens(marker, tokens, value_tokens);
                            return Ok(Some(Value::Ref(None)));
                        }
                        "putIfAbsent" => {
                            if contains {
                                return Ok(Some(updated[position.unwrap() * 2 + 1].clone()));
                            }
                            updated.extend([key.clone(), value]);
                            tokens.push(key_token);
                            value_tokens.push(identity_args.get(1).cloned().flatten());
                            self.host.replace_mutable_collection(receiver, updated);
                            self.store_identity_tokens(marker, tokens, value_tokens);
                            return Ok(Some(Value::Ref(None)));
                        }
                        "replace" => {
                            let Some(index) = position else {
                                return Ok(Some(if args.len() == 3 {
                                    Value::Int(0)
                                } else {
                                    Value::Ref(None)
                                }));
                            };
                            let old = updated[index * 2 + 1].clone();
                            if args.len() == 3 {
                                let wanted_token = identity_args.get(1).and_then(Option::as_ref);
                                let stored_token = value_tokens.get(index).and_then(Option::as_ref);
                                let matches = match self.identity_match(
                                    &value,
                                    wanted_token,
                                    &old,
                                    stored_token,
                                ) {
                                    IdentityMatch::Same => true,
                                    IdentityMatch::Different => false,
                                    IdentityMatch::Unknown => {
                                        return self.count_identity_call(r, receiver).map(Some);
                                    }
                                };
                                if matches {
                                    updated[index * 2 + 1] = args[2].clone();
                                    value_tokens[index] = identity_args.get(2).cloned().flatten();
                                    self.host.replace_mutable_collection(receiver, updated);
                                    self.store_identity_tokens(marker, tokens, value_tokens);
                                }
                                return Ok(Some(Value::Int(matches as i32)));
                            }
                            updated[index * 2 + 1] = value;
                            value_tokens[index] = identity_args.get(1).cloned().flatten();
                            self.host.replace_mutable_collection(receiver, updated);
                            self.store_identity_tokens(marker, tokens, value_tokens);
                            return Ok(Some(old));
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            return self.identity_compute(r, receiver, &entries, args, identity_args, true);
        }
        // `putAll(map)`/`new IdentityHashMap<>(map)`: each of the source's
        // keys is put by identity.
        if matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            ("putAll", "(Ljava/util/Map;)V") | ("<init>", "(Ljava/util/Map;)V")
        ) {
            let Some(source) = args.first() else {
                return Ok(None);
            };
            let incoming = self.collection_elements(source).unwrap_or_default();
            let ambiguous = incoming.iter().step_by(2).any(|key| {
                entries
                    .iter()
                    .step_by(2)
                    .any(|stored| self.identity_unknown(key, stored))
            });
            if ambiguous {
                return self.count_identity_call(r, receiver).map(Some);
            }
            if let Some(marker) = marker.as_deref() {
                self.identity_collections.tokens.remove(marker);
            }
            return Ok(None);
        }
        if r.name == "containsValue" {
            let Some(value) = args.first() else {
                return Ok(None);
            };
            let stored: Vec<Value> = entries.iter().skip(1).step_by(2).cloned().collect();
            let ambiguous = stored
                .iter()
                .any(|stored| self.identity_unknown(value, stored));
            let (_, tokens) = self.load_identity_tokens(marker.as_deref(), stored.len());
            let token = identity_args.first().and_then(Option::as_ref);
            let matches: Vec<IdentityMatch> = stored
                .iter()
                .zip(&tokens)
                .map(|(stored, held)| self.identity_match(value, token, stored, held.as_ref()))
                .collect();
            // One stored value proved to be `value` itself (the same literal
            // or cached box) settles it, whatever the others are; every one
            // proved another object answers `false`, though the host's markers
            // may be equal.
            if matches.contains(&IdentityMatch::Same) && ambiguous {
                return Ok(Some(Value::Int(1)));
            }
            if matches
                .iter()
                .all(|found| *found == IdentityMatch::Different)
            {
                return Ok(Some(Value::Int(0)));
            }
            if ambiguous {
                return self.count_identity_call(r, receiver).map(Some);
            }
            return Ok(None);
        }
        if r.name == "replaceAll" {
            return self
                .identity_replace_all(r, receiver, marker.as_deref(), &entries, args)
                .map(Some);
        }
        if matches!(r.name.as_str(), "size" | "isEmpty" | "clear" | "<init>") || entries.len() < 4 {
            return Ok(None);
        }
        self.host.unknown_operand_call(r).map(|_| None)
    }

    /// `IdentityHashMap.replaceAll`: exact for 0 or 1 entries (writing the new
    /// value before the `modCount` CME check as JDK 25 does), counted+tainted
    /// for 2+ entries (unmodelled identity-hash iteration order) or any inner
    /// counted callback.
    #[inline(never)]
    fn identity_replace_all(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        marker: Option<&str>,
        entries: &[Value],
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let function = args.first().cloned().unwrap_or(Value::Ref(None));
        if function == Value::Ref(None) {
            return Err(thrown("java/lang/NullPointerException", None));
        }
        if entries.is_empty() {
            return Ok(Value::Void);
        }
        if entries.len() == 2
            && let Some(map_marker) = marker
        {
            let key = entries[0].clone();
            let val = entries[1].clone();
            let mc = self.mod_stamp(map_marker);
            let replaced = match self.run_checked_callback(
                "java/util/function/BiFunction",
                "apply",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                &function,
                &[key.clone(), val],
            )? {
                crate::runtime::map_compute::CallbackOutcome::Exact(v) => v,
                crate::runtime::map_compute::CallbackOutcome::Counted => {
                    return self.count_and_taint_collection(r, receiver);
                }
            };
            if self.collection_uncertain(receiver) {
                return self.count_and_taint_collection(r, receiver);
            }
            let mut live = match self.host.mutable_collection_entries(receiver) {
                Some(entries) => entries,
                None => self.collection_elements(receiver)?,
            };
            let (tokens, mut value_tokens) =
                self.load_identity_tokens(Some(map_marker), live.len() / 2);
            if let Some(pos) = live.chunks(2).position(|pair| pair[0] == key) {
                live[pos * 2 + 1] = replaced;
                if let Some(slot) = value_tokens.get_mut(pos) {
                    *slot = None;
                }
                self.host.replace_mutable_collection(receiver, live);
                self.store_identity_tokens(Some(map_marker.to_owned()), tokens, value_tokens);
            }
            return match self.mod_stamp(map_marker).verdict(mc) {
                mod_count::ModVerdict::Same => Ok(Value::Void),
                mod_count::ModVerdict::Changed => {
                    Err(thrown("java/util/ConcurrentModificationException", None))
                }
                mod_count::ModVerdict::Unknown => self.count_and_taint_collection(r, receiver),
            };
        }
        self.count_and_taint_collection(r, receiver)
    }
}

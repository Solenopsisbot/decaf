//! Host-map callback operations (`compute`, `computeIfAbsent`,
//! `computeIfPresent`, `merge`, `replaceAll`, map-view `removeIf`, and
//! `SetFromMap.removeIf`) plus `Map.entry` / `Map.Entry.copyOf`.
//!
//! Every remapping function / predicate is executed through
//! [`Runtime::run_checked_callback`], which dispatches jar classes, lambdas,
//! capturing lambdas, method references, and composed callbacks via the normal
//! virtual/interface dispatch chain and compares `counted_unknown_calls()`
//! before and after. Whenever a callback cannot be run or executes an inner
//! counted host call, the enclosing map operation is counted, does **not**
//! mutate the map from any placeholder, and taints the map via
//! [`Runtime::count_and_taint_collection`] so every later read counts too
//! (#598).

use super::*;
use crate::runtime::hash_collections::TableKind;
use crate::runtime::mod_count::ModVerdict;
use crate::runtime::object_methods::Equality;

const FUNCTION_IFACE: &str = "java/util/function/Function";
const FUNCTION_DESC: &str = "(Ljava/lang/Object;)Ljava/lang/Object;";
const BIFUNCTION_IFACE: &str = "java/util/function/BiFunction";
const BIFUNCTION_DESC: &str = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
const PREDICATE_IFACE: &str = "java/util/function/Predicate";
const PREDICATE_DESC: &str = "(Ljava/lang/Object;)Z";

/// Outcome of invoking a functional-interface callback inside a collection/map
/// model.
pub(crate) enum CallbackOutcome {
    /// Completed with zero new unknown host calls.
    Exact(Value),
    /// The callback could not be run, or an unknown host call occurred inside
    /// it (`counted_unknown_calls()` grew). The caller must not act on any
    /// placeholder result, must count the enclosing operation, and must taint
    /// the collection.
    Counted,
}

fn thrown(class: &str, message: Option<String>) -> NativeError {
    NativeError::UncaughtException {
        class: class.into(),
        message,
        frame: None,
    }
}

fn npe() -> NativeError {
    thrown("java/lang/NullPointerException", None)
}

/// JDK 25 `EnumMap.typeCheck(K key)` dereferences `key.getClass()`.
fn enum_map_null_key_npe() -> NativeError {
    thrown(
        "java/lang/NullPointerException",
        Some("Cannot invoke \"Object.getClass()\" because \"key\" is null".into()),
    )
}

/// JDK 25 `Hashtable.{compute,computeIfAbsent,computeIfPresent,merge}`
/// dereference `key.hashCode()` right after `Objects.requireNonNull(fn)`.
fn hashtable_null_key_npe() -> NativeError {
    thrown(
        "java/lang/NullPointerException",
        Some("Cannot invoke \"Object.hashCode()\" because \"key\" is null".into()),
    )
}

fn cme() -> NativeError {
    thrown("java/util/ConcurrentModificationException", None)
}

/// Which map-compute semantics a host map follows (for maps not handled by
/// `hash_bulk.rs`, `tree_map.rs`, `immutable_collections.rs`, or
/// `guava_model.rs`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum OtherMapKind {
    /// `java.util.Hashtable`: forbids null keys and null values (except
    /// `merge` allows null value when key is absent in JDK 25), checks
    /// `modCount` -> CME after every remapping callback and after each
    /// `replaceAll` entry; bucket order unmodelled for `size >= 2`.
    Hashtable,
    /// `java.util.WeakHashMap`: inherits `Map` defaults for `compute*`/`merge`
    /// (allows nulls, no CME); overrides `replaceAll` (allows null values,
    /// checks `modCount` -> CME after each entry; bucket order unmodelled for
    /// `size >= 2`).
    WeakHashMap,
    /// `java.util.concurrent.ConcurrentHashMap` / `java.util.Properties`:
    /// forbids null keys and null values everywhere; recursive mutation inside
    /// `compute*`/`merge` or `replaceAll` is counted+tainted (depends on bin
    /// lock / `ReservationNode`); bucket order unmodelled for `size >= 2`.
    ConcurrentHashMap,
    /// `java.util.EnumMap`: inherits all five from `java.util.Map`; allows
    /// null values, forbids null keys on `put`, iterates in enum ordinal order.
    EnumMap,
}

fn other_map_kind(class: &str) -> Option<OtherMapKind> {
    match class {
        "java/util/Hashtable" => Some(OtherMapKind::Hashtable),
        "java/util/WeakHashMap" => Some(OtherMapKind::WeakHashMap),
        "java/util/concurrent/ConcurrentHashMap" | "java/util/Properties" => {
            Some(OtherMapKind::ConcurrentHashMap)
        }
        "java/util/EnumMap" => Some(OtherMapKind::EnumMap),
        _ => None,
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Invoke `iface.name desc` on `callback` (lambdas, capturing lambdas,
    /// method references, composed callbacks, jar classes, `Pattern.asPredicate`,
    /// or host-modelled functional constants) without pushing a synthetic
    /// `jdk_call::run_site` `invoke_frame`, and report whether any unknown host
    /// call occurred during the invocation.
    #[inline(never)]
    pub(crate) fn run_checked_callback(
        &mut self,
        iface: &str,
        name: &str,
        desc: &str,
        callback: &Value,
        args: &[Value],
    ) -> Result<CallbackOutcome, NativeError> {
        let before = self.host.counted_unknown_calls();
        let result = match self.invoke_callback(callback, args) {
            Ok(Some(value)) => Ok(value),
            Ok(None) => self.run_checked_callback_fallback(iface, name, desc, callback, args),
            Err(error) => Err(error),
        };
        if let Err(NativeError::Metadata(ref message)) = result
            && message.contains(crate::runtime::jdk_call::ABANDONED)
        {
            return Err(result.unwrap_err());
        }
        if self.host.counted_unknown_calls() > before {
            if crate::runtime::host_jdk_constant::predicate_text(callback).is_some() {
                return Err(NativeError::Metadata(crate::runtime::jdk_call::ABANDONED.into()));
            }
            return Ok(CallbackOutcome::Counted);
        }
        match result {
            Ok(value) => Ok(CallbackOutcome::Exact(value)),
            Err(error) => Err(error),
        }
    }

    /// Non-lambda path for [`Self::run_checked_callback`]: `Pattern.asPredicate`,
    /// jar classes implementing `Function`/`BiFunction`/`Predicate`, JDK skeleton
    /// defaults, or host-modelled functional constants / unrunnable callbacks.
    #[inline(never)]
    #[cold]
    fn run_checked_callback_fallback(
        &mut self,
        iface: &str,
        name: &str,
        desc: &str,
        callback: &Value,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let r = MethodRef {
            owner: iface.to_owned(),
            name: name.to_owned(),
            descriptor: desc.to_owned(),
        };
        if *callback == Value::Ref(None) {
            return Err(crate::runtime::null_checks::invoke_on_null(&r));
        }
        if crate::runtime::host_jdk_constant::predicate_text(callback).is_some() {
            return match self.invoke_regex(&r, Some(callback), args)? {
                Some(answer) => Ok(answer),
                None => self.host.invoke_instance(&r, callback, args),
            };
        }
        match self.jvm_dispatch_or_count(&r, 0xb9, Some(callback))? {
            Some(crate::runtime::jvm_dispatch::Dispatched::Body(body)) => {
                return self.invoke(&body, name, desc, Some(callback.clone()), args);
            }
            Some(crate::runtime::jvm_dispatch::Dispatched::Counted(value)) => return Ok(value),
            None => {}
        }
        if let Some(value) =
            self.count_if_uncertain_identity_operand(&r, 0xb9, Some(callback), args)?
        {
            return Ok(value);
        }
        if let Some(value) = self.invoke_jdk_skeleton(&r, 0xb9, Some(callback), args)? {
            return Ok(value);
        }
        self.host.invoke_instance(&r, callback, args)
    }

    /// Resolve a known enum constant's ordinal (either host-modelled or
    /// declared in a jar enum class).
    pub(crate) fn known_enum_ordinal(&mut self, value: &Value) -> Option<i32> {
        if let Some(name) = crate::runtime::host_path::fml_path_name(value) {
            return crate::runtime::enum_universes_263::fml_path_ordinal(name);
        }
        if let Value::Host(handle) = value
            && let Some(values) = handle
                .class()
                .and_then(crate::runtime::host_jdk_constant::enum_values)
        {
            return values
                .iter()
                .position(|constant| constant == value)
                .map(|index| index as i32);
        }
        self.enum_ordinal_of(value).or_else(|| {
            expect_ref(value)
                .cloned()
                .and_then(|marker| self.declared_enum_ordinal(&marker).ok().flatten())
                .and_then(|v| match v {
                    Value::Int(ord) => Some(ord),
                    _ => None,
                })
        })
    }

    /// Sort a flat `[k, v, ...]` `EnumMap` entry list into enum ordinal order.
    /// Returns `true` when every key had a known ordinal (or `entries.len() < 4`).
    fn sort_enum_map_entries(&mut self, entries: &mut Vec<Value>) -> bool {
        if entries.len() < 4 {
            return true;
        }
        let mut keyed = Vec::with_capacity(entries.len() / 2);
        for pair in entries.chunks(2) {
            if let [k, v] = pair {
                let Some(ord) = self.known_enum_ordinal(k) else {
                    return false;
                };
                keyed.push((ord, k.clone(), v.clone()));
            }
        }
        keyed.sort_by_key(|(ord, _, _)| *ord);
        entries.clear();
        for (_, k, v) in keyed {
            entries.push(k);
            entries.push(v);
        }
        true
    }

    /// Look up `key` in `entries` (`[k0, v0, ...]`). Returns `Ok(None)` when
    /// lookup cannot be decided without the map's unmodelled bucket table
    /// (jar-equality key with multiple stored entries).
    fn find_entry_index(
        &mut self,
        entries: &[Value],
        key: &Value,
        map_kind: OtherMapKind,
    ) -> Result<Option<Option<usize>>, NativeError> {
        if map_kind == OtherMapKind::EnumMap {
            if *key == Value::Ref(None) {
                return Ok(Some(None));
            }
            return Ok(Some(entries.chunks(2).position(|pair| pair[0] == *key)));
        }
        let jar_key = matches!(self.equality_of(key), Equality::Jar { .. })
            || entries
                .iter()
                .step_by(2)
                .any(|k| matches!(self.equality_of(k), Equality::Jar { .. }));
        if jar_key && entries.len() > 2 {
            // Multiple keys with jar equals/hashCode: bucket order decides
            // which `equals` runs first.
            return Ok(None);
        }
        for (idx, pair) in entries.chunks(2).enumerate() {
            if self.objects_equals(key, &pair[0])? {
                return Ok(Some(Some(idx)));
            }
        }
        Ok(Some(None))
    }

    /// Answer `Map.entry`, `Map.Entry.copyOf`, `EnumMap.put` (keeping ordinal
    /// order), and `compute`/`computeIfAbsent`/`computeIfPresent`/`merge`/
    /// `replaceAll` on host maps not handled by `hash_bulk.rs`, `tree_map.rs`,
    /// `immutable_collections.rs`, or `guava_model.rs`.
    #[inline(never)]
    pub(super) fn invoke_map_compute(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.owner == "java/util/Map"
            && r.name == "entry"
            && r.descriptor == "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Map$Entry;"
        {
            let [key, value] = args else {
                return Ok(None);
            };
            // `new KeyValueHolder(k, v)`: `Objects.requireNonNull` of both.
            if *key == Value::Ref(None) || *value == Value::Ref(None) {
                return Err(npe());
            }
            let entry = self.host.mint_map_entry(
                None,
                key,
                value,
                crate::runtime::host_map_entry::EntryMade::Holder,
            );
            return Ok(Some(entry));
        }
        // `Map.Entry.copyOf(e)`: a `KeyValueHolder` itself, else `Map.entry(e.getKey(),
        // e.getValue())`.
        if r.owner == "java/util/Map$Entry"
            && r.name == "copyOf"
            && r.descriptor == "(Ljava/util/Map$Entry;)Ljava/util/Map$Entry;"
        {
            let [entry] = args else {
                return Ok(None);
            };
            if *entry == Value::Ref(None) {
                return Err(npe());
            }
            if crate::runtime::host_map_entry::is_key_value_holder(entry) {
                return Ok(Some(entry.clone()));
            }
            let Some((key, value)) = self.host.map_entry_parts(entry) else {
                return Ok(None);
            };
            if key == Value::Ref(None) || value == Value::Ref(None) {
                return Err(npe());
            }
            let copy = self.host.mint_map_entry(
                None,
                &key,
                &value,
                crate::runtime::host_map_entry::EntryMade::Holder,
            );
            return Ok(Some(copy));
        }
        if !matches!(
            r.name.as_str(),
            "put"
                | "putAll"
                | "compute"
                | "computeIfAbsent"
                | "computeIfPresent"
                | "merge"
                | "replaceAll"
        ) {
            return Ok(None);
        }
        let Some(map) = receiver else {
            return Ok(None);
        };
        let Some(marker) = expect_ref(map).cloned() else {
            return Ok(None);
        };
        let Some(class) = self.host_collection_class(map) else {
            return Ok(None);
        };
        if !is_map_owner(&class) {
            return Ok(None);
        }
        if class == "java/util/EnumMap" && r.name == "putAll" {
            let Some(source) = args.first() else {
                return self.count_and_taint_collection(r, map).map(Some);
            };
            if self.collection_uncertain(source)
                || crate::runtime::jar_object::object_class(source)
                    .is_some_and(|class| self.class(class).is_some())
            {
                return self.count_and_taint_collection(r, map).map(Some);
            }
            let Some(incoming) = self.host.mutable_collection_values(source) else {
                return self.count_and_taint_collection(r, map).map(Some);
            };
            if incoming.len() % 2 != 0 {
                return self.count_and_taint_collection(r, map).map(Some);
            }
            let mut entries = self.collection_elements(map)?;
            for pair in incoming.as_chunks::<2>().0 {
                if self.enum_map_knows_key(map, &pair[0])? != Some(true) {
                    return self.count_and_taint_collection(r, map).map(Some);
                }
                if let Some(index) = entries
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .position(|entry| entry[0] == pair[0])
                {
                    entries[index * 2 + 1] = pair[1].clone();
                } else {
                    entries.extend_from_slice(pair);
                }
            }
            if !self.sort_enum_map_entries(&mut entries) {
                return self.count_and_taint_collection(r, map).map(Some);
            }
            self.host.replace_mutable_collection(map, entries);
            return Ok(Some(Value::Void));
        }
        if class == "java/util/EnumMap"
            && matches!(
                r.name.as_str(),
                "put" | "compute" | "computeIfAbsent" | "computeIfPresent" | "merge"
            )
            && let Some(key) = args.first()
            && self.enum_map_knows_key(map, key)? == Some(false)
            && (*key != Value::Ref(None) || self.host.unknown_call_count() != 0)
        {
            return self.count_and_taint_collection(r, map).map(Some);
        }
        // Keep `EnumMap` entries in enum ordinal order on `put`.
        if class == "java/util/EnumMap"
            && r.name == "put"
            && matches!(
                r.descriptor.as_str(),
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"
                    | "(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;"
            )
            && let [key, value] = args
        {
            if *key == Value::Ref(None) {
                return Err(enum_map_null_key_npe());
            }
            let mut entries = self.collection_elements(map)?;
            let old = if let Some(idx) = entries.chunks(2).position(|pair| pair[0] == *key) {
                std::mem::replace(&mut entries[idx * 2 + 1], value.clone())
            } else {
                entries.extend([key.clone(), value.clone()]);
                if !self.sort_enum_map_entries(&mut entries) {
                    return self.count_and_taint_collection(r, map).map(Some);
                }
                Value::Ref(None)
            };
            self.host.replace_mutable_collection(map, entries);
            return Ok(Some(old));
        }
        if !matches!(
            r.name.as_str(),
            "compute" | "computeIfAbsent" | "computeIfPresent" | "merge" | "replaceAll"
        ) {
            return Ok(None);
        }
        if !self.host.has_mutable_collection(&marker) {
            return Ok(None);
        }
        let Some(kind) = other_map_kind(&class) else {
            // Unmodelled host map class: count and taint rather than letting
            // `StdHost` invent or mutate from a placeholder.
            return self.count_and_taint_collection(r, map).map(Some);
        };
        if r.name == "replaceAll" {
            return self.other_map_replace_all_run(r, map, &marker, kind, args);
        }
        self.other_map_compute(r, map, &marker, kind, args)
    }

    /// `compute`/`computeIfAbsent`/`computeIfPresent`/`merge` for `Hashtable`,
    /// `WeakHashMap`, `ConcurrentHashMap`/`Properties`, and `EnumMap`.
    #[inline(never)]
    fn other_map_compute(
        &mut self,
        r: &MethodRef,
        map: &Value,
        marker: &str,
        kind: OtherMapKind,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let name = r.name.as_str();
        let (key, function, incoming) = match (name, args) {
            ("merge", [key, value, function]) => (key, function, Some(value)),
            ("compute" | "computeIfAbsent" | "computeIfPresent", [key, function]) => {
                (key, function, None)
            }
            _ => return Ok(None),
        };
        // Upfront null checks matching JDK 25 bytecode for each map class.
        match kind {
            OtherMapKind::ConcurrentHashMap => {
                if *key == Value::Ref(None)
                    || *function == Value::Ref(None)
                    || incoming == Some(&Value::Ref(None))
                {
                    return Err(npe());
                }
            }
            OtherMapKind::Hashtable => {
                // `Hashtable`: `Objects.requireNonNull(fn)` (no message), then
                // `key.hashCode()` (helpful NPE naming `"key"`).
                // Note: JDK 25 `Hashtable.merge` does NOT check `value == null`
                // upfront (absent returns `null` without inserting; present
                // passes `null` to `remappingFunction`).
                if *function == Value::Ref(None) {
                    return Err(npe());
                }
                if *key == Value::Ref(None) {
                    return Err(hashtable_null_key_npe());
                }
            }
            OtherMapKind::WeakHashMap | OtherMapKind::EnumMap => {
                if *function == Value::Ref(None) || incoming == Some(&Value::Ref(None)) {
                    return Err(npe());
                }
            }
        }
        // A record, a `new UUID(..)` and the like are found by value
        // (`value_keys.rs`), with the hash kept for an insertion. Such a map
        // is read and changed in place, not copied.
        let absent_only = name == "computeIfAbsent";
        let keyed = self.value_compute_lookup(map, key, absent_only)?;
        let entries = match keyed {
            Some(_) => Vec::new(),
            None => self.collection_elements(map)?,
        };
        let (found_idx, hash) = match keyed {
            Some(Some(found)) => found,
            Some(None) => return self.count_and_taint_collection(r, map).map(Some),
            None => match self.find_entry_index(&entries, key, kind)? {
                Some(found_idx) => (found_idx, None),
                None => return self.count_and_taint_collection(r, map).map(Some),
            },
        };
        let (held, old) = match found_idx {
            Some(idx) => {
                let list = match keyed {
                    Some(_) => self.host.collection_slice(marker).unwrap_or_default(),
                    None => &entries,
                };
                (Some(list[idx * 2].clone()), list[idx * 2 + 1].clone())
            }
            None => (None, Value::Ref(None)),
        };
        let null = Value::Ref(None);

        // Short-circuit cases where JDK 25 never invokes the function.
        match name {
            "computeIfAbsent" if old != null => return Ok(Some(old)),
            "computeIfPresent" if old == null => return Ok(Some(null)),
            "merge" if old == null => {
                let val = incoming.cloned().unwrap_or(null.clone());
                if val == null {
                    // `Hashtable.merge(k, null, fn)` on absent key returns null without inserting.
                    return Ok(Some(null));
                }
                if kind == OtherMapKind::EnumMap && *key == null {
                    return Err(enum_map_null_key_npe());
                }
                // `Map.merge`, which `WeakHashMap` inherits: `put` looks again.
                if keyed.is_some() {
                    if kind == OtherMapKind::WeakHashMap {
                        self.value_compute_lookup(map, key, false)?;
                    }
                    self.value_compute_store(map, held.as_ref(), key, hash, Some(val.clone()))?;
                    return Ok(Some(val));
                }
                let mut live = self.collection_elements(map)?;
                if let Some(idx) = found_idx {
                    live[idx * 2 + 1] = val.clone();
                } else {
                    live.extend([key.clone(), val.clone()]);
                    if kind == OtherMapKind::EnumMap && !self.sort_enum_map_entries(&mut live) {
                        return self.count_and_taint_collection(r, map).map(Some);
                    }
                }
                self.host.replace_mutable_collection(map, live);
                return Ok(Some(val));
            }
            _ => {}
        }

        let (iface, desc, call_args) = match name {
            "computeIfAbsent" => (FUNCTION_IFACE, FUNCTION_DESC, vec![key.clone()]),
            "computeIfPresent" | "compute" => (
                BIFUNCTION_IFACE,
                BIFUNCTION_DESC,
                vec![key.clone(), old.clone()],
            ),
            _ => (
                BIFUNCTION_IFACE,
                BIFUNCTION_DESC,
                vec![old.clone(), incoming.cloned().unwrap_or(null.clone())],
            ),
        };

        let mc = self.mod_stamp(marker);
        let gen_before = self.host.collection_generation(marker);
        let new_val = match self.run_checked_callback(iface, "apply", desc, function, &call_args)? {
            CallbackOutcome::Exact(v) => v,
            CallbackOutcome::Counted => {
                return self.count_and_taint_collection(r, map).map(Some);
            }
        };

        // Post-callback structural-modification checks per JDK 25 map class.
        match kind {
            OtherMapKind::Hashtable => match self.mod_stamp(marker).verdict(mc) {
                ModVerdict::Same => {}
                ModVerdict::Changed => return Err(cme()),
                ModVerdict::Unknown => {
                    return self.count_and_taint_collection(r, map).map(Some);
                }
            },
            OtherMapKind::ConcurrentHashMap => {
                if self.host.collection_generation(marker) != gen_before {
                    // Recursive mutation inside `ConcurrentHashMap.compute*`/`merge`:
                    // JDK 25 throws `IllegalStateException("Recursive update")` on
                    // `ReservationNode` or same-bin lock conflicts, which depends on
                    // bin layout. Count and taint rather than guessing.
                    return self.count_and_taint_collection(r, map).map(Some);
                }
            }
            OtherMapKind::WeakHashMap | OtherMapKind::EnumMap => {
                // `Map` defaults: reload map and call `put`/`remove` on live state.
            }
        }

        if keyed.is_some() {
            // `WeakHashMap`'s defaults `put`/`remove` by key; the other two
            // keep the node they found.
            if kind == OtherMapKind::WeakHashMap && !(name == "computeIfAbsent" && new_val == null)
            {
                self.value_compute_lookup(map, key, false)?;
            }
            // A `null` result removes, except `computeIfAbsent`'s and a
            // `Hashtable.compute` of a `null` value.
            let kept = new_val == null
                && (name == "computeIfAbsent"
                    || name == "compute" && old == null && kind == OtherMapKind::Hashtable);
            if !kept {
                let stored = (new_val != null).then(|| new_val.clone());
                self.value_compute_store(map, held.as_ref(), key, hash, stored)?;
            }
            return Ok(Some(new_val));
        }
        let mut live = self.collection_elements(map)?;
        let Some(live_idx) = self.find_entry_index(&live, key, kind)? else {
            return self.count_and_taint_collection(r, map).map(Some);
        };
        if new_val == null {
            match name {
                "computeIfAbsent" => {
                    // `Map.computeIfAbsent` / `Hashtable.computeIfAbsent` / `CHM`:
                    // null result never removes an existing `key -> null` entry.
                }
                "compute" => {
                    if let Some(idx) = live_idx
                        && (old != null || kind != OtherMapKind::Hashtable)
                    {
                        live.drain(idx * 2..idx * 2 + 2);
                        self.host.replace_mutable_collection(map, live);
                    }
                }
                _ => {
                    // `computeIfPresent` / `merge`: remove key if present.
                    if let Some(idx) = live_idx {
                        live.drain(idx * 2..idx * 2 + 2);
                        self.host.replace_mutable_collection(map, live);
                    }
                }
            }
            return Ok(Some(null));
        }
        if kind == OtherMapKind::EnumMap && *key == null {
            return Err(enum_map_null_key_npe());
        }
        if let Some(idx) = live_idx {
            live[idx * 2 + 1] = new_val.clone();
        } else {
            live.extend([key.clone(), new_val.clone()]);
            if kind == OtherMapKind::EnumMap && !self.sort_enum_map_entries(&mut live) {
                return self.count_and_taint_collection(r, map).map(Some);
            }
        }
        self.host.replace_mutable_collection(map, live);
        Ok(Some(new_val))
    }

    /// `replaceAll` for `Hashtable`, `WeakHashMap`, `ConcurrentHashMap`,
    /// `Properties`, and `EnumMap`.
    #[inline(never)]
    fn other_map_replace_all_run(
        &mut self,
        r: &MethodRef,
        map: &Value,
        marker: &str,
        kind: OtherMapKind,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let [function] = args else {
            return Ok(None);
        };
        if *function == Value::Ref(None) {
            return Err(npe());
        }
        let mut entries = self.collection_elements(map)?;
        if entries.is_empty() {
            return Ok(Some(Value::Void));
        }
        if kind == OtherMapKind::EnumMap {
            if !self.sort_enum_map_entries(&mut entries) {
                return self.count_and_taint_collection(r, map).map(Some);
            }
            self.host.replace_mutable_collection(map, entries.clone());
            let keys: Vec<Value> = entries.iter().step_by(2).cloned().collect();
            let mut generation = self.host.collection_generation(marker);
            for key in keys {
                let live = self.collection_elements(map)?;
                let Some(idx) = live.chunks(2).position(|pair| pair[0] == key) else {
                    return self.count_and_taint_collection(r, map).map(Some);
                };
                let val = live[idx * 2 + 1].clone();
                let replaced = match self.run_checked_callback(
                    BIFUNCTION_IFACE,
                    "apply",
                    BIFUNCTION_DESC,
                    function,
                    &[key.clone(), val],
                )? {
                    CallbackOutcome::Exact(v) => v,
                    CallbackOutcome::Counted => {
                        return self.count_and_taint_collection(r, map).map(Some);
                    }
                };
                if self.host.collection_generation(marker) != generation {
                    return self.count_and_taint_collection(r, map).map(Some);
                }
                let mut live = self.collection_elements(map)?;
                if let Some(idx) = live.chunks(2).position(|pair| pair[0] == key) {
                    live[idx * 2 + 1] = replaced;
                    self.host.replace_mutable_collection(map, live);
                    generation = self.host.collection_generation(marker);
                }
            }
            return Ok(Some(Value::Void));
        }
        // `Hashtable`, `WeakHashMap`, `ConcurrentHashMap`: bucket iteration
        // order is only deterministic for 1 entry.
        if entries.len() > 2 {
            return self.count_and_taint_collection(r, map).map(Some);
        }
        let key = entries[0].clone();
        let val = entries[1].clone();
        let mc = self.mod_stamp(marker);
        let gen_before = self.host.collection_generation(marker);
        let replaced = match self.run_checked_callback(
            BIFUNCTION_IFACE,
            "apply",
            BIFUNCTION_DESC,
            function,
            &[key.clone(), val],
        )? {
            CallbackOutcome::Exact(v) => v,
            CallbackOutcome::Counted => {
                return self.count_and_taint_collection(r, map).map(Some);
            }
        };
        if matches!(
            kind,
            OtherMapKind::Hashtable | OtherMapKind::ConcurrentHashMap
        ) && replaced == Value::Ref(None)
        {
            return Err(npe());
        }
        if kind == OtherMapKind::ConcurrentHashMap
            && self.host.collection_generation(marker) != gen_before
        {
            return self.count_and_taint_collection(r, map).map(Some);
        }
        // JDK 25 `Hashtable.replaceAll` and `WeakHashMap.replaceAll` store
        // `e.value = newVal` BEFORE checking `modCount != expectedModCount`.
        let mut live = self.collection_elements(map)?;
        if let Some(idx) = live.chunks(2).position(|pair| pair[0] == key) {
            live[idx * 2 + 1] = replaced;
            self.host.replace_mutable_collection(map, live);
        }
        if matches!(kind, OtherMapKind::Hashtable | OtherMapKind::WeakHashMap) {
            match self.mod_stamp(marker).verdict(mc) {
                ModVerdict::Same => {}
                ModVerdict::Changed => return Err(cme()),
                ModVerdict::Unknown => {
                    return self.count_and_taint_collection(r, map).map(Some);
                }
            }
        }
        Ok(Some(Value::Void))
    }

    /// `ConcurrentHashMap` (`Maps.newConcurrentMap()`) entry point from
    /// `hash_collections.rs` so both `new ConcurrentHashMap<>()` and
    /// `Maps.newConcurrentMap()` follow identical CHM semantics.
    #[inline(never)]
    pub(crate) fn invoke_concurrent_hash_map_callback(
        &mut self,
        r: &MethodRef,
        map: &Value,
        marker: &str,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let answer = if r.name == "replaceAll" {
            self.other_map_replace_all_run(r, map, marker, OtherMapKind::ConcurrentHashMap, args)
        } else {
            self.other_map_compute(r, map, marker, OtherMapKind::ConcurrentHashMap, args)
        };
        // Drop any cached hash table mirror so the next `resync_hash_table`
        // rebuilds cleanly from the updated entries.
        let _ = self.host.take_hash_table(marker);
        answer
    }

    /// `keySet().removeIf(Predicate)`, `values().removeIf(Predicate)`, and
    /// `entrySet().removeIf(Predicate)` on a map view copy. Runs the predicate
    /// in the backing map's exact iteration order, removes matching entries
    /// from the backing map (updating `HashTable` / `RedBlackTree` / `modCount`
    /// / live entries / views), and counts+taints the backing map whenever the
    /// iteration order is unknown or a callback is unrunnable / inner-counted.
    #[inline(never)]
    pub(crate) fn map_view_remove_if(
        &mut self,
        r: &MethodRef,
        _view: &Value,
        view_marker: &str,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(predicate) = args.first().cloned() else {
            return Ok(None);
        };
        let (Some(source_marker), Some(view_kind)) = (
            self.host.view_copy_source(view_marker),
            self.host.view_copy_kind(view_marker),
        ) else {
            return Ok(None);
        };
        self.remove_if_on_map_source(r, &source_marker, &view_kind, &predicate)
            .map(Some)
    }

    /// `Collections$SetFromMap.removeIf(Predicate)` run through the interpreter
    /// (replacing `StdHost::set_from_map_remove_if`'s broken host callback).
    #[inline(never)]
    pub(crate) fn set_from_map_remove_if_runtime(
        &mut self,
        r: &MethodRef,
        set: &Value,
        predicate: &Value,
    ) -> Result<Value, NativeError> {
        if *predicate == Value::Ref(None) {
            return Err(npe());
        }
        let Some(map) = self.host.set_from_map_source(set) else {
            return self.count_and_taint_collection(r, set);
        };
        let Some(map_marker) = expect_ref(&map).cloned() else {
            return self.count_and_taint_collection(r, set);
        };
        if self.host.is_chm_set(set) {
            return self.count_and_taint_collection(r, &map);
        }
        self.remove_if_on_map_source(r, &map_marker, "keySet", predicate)
    }

    fn remove_if_on_map_source(
        &mut self,
        r: &MethodRef,
        source_marker: &str,
        view_kind: &str,
        predicate: &Value,
    ) -> Result<Value, NativeError> {
        let map = crate::runtime::jar_object::stored_value(source_marker);
        let class = self.host_collection_class(&map).unwrap_or_default();
        // Immutable/unmodifiable map views that refuse `removeIf` upfront
        // (even for a `null` predicate) in JDK 25 / Guava 33.x:
        // - Guava `ImmutableMap` / `ImmutableBiMap` views (`ImmutableCollection.removeIf`)
        // - `Collections.singletonMap` views (`SingletonSet` / `AbstractImmutableSet`)
        // - `Collections.unmodifiableMap` views (`UnmodifiableCollection.removeIf`)
        // - `Map.of` (`Map1`/`MapN`) `entrySet()` (`Set12` / `AbstractImmutableSet`)
        if matches!(
            class.as_str(),
            "com/google/common/collect/RegularImmutableMap"
                | "com/google/common/collect/SingletonImmutableMap"
                | "com/google/common/collect/RegularImmutableBiMap"
                | "com/google/common/collect/SingletonImmutableBiMap"
                | "java/util/Collections$SingletonMap"
                | "java/util/Collections$UnmodifiableMap"
        ) || (view_kind == "entrySet"
            && matches!(
                class.as_str(),
                "java/util/ImmutableCollections$Map1" | "java/util/ImmutableCollections$MapN"
            ))
        {
            return Err(thrown("java/lang/UnsupportedOperationException", None));
        }
        if *predicate == Value::Ref(None) {
            return Err(npe());
        }

        // Check whether iteration order is known and bring entries into order.
        let (fail_fast, is_hash, is_tree, lazy_bucket_scan) = match class.as_str() {
            "java/util/HashMap" | "java/util/LinkedHashMap" => {
                self.resync_hash_table(&map)?;
                let known = self
                    .host
                    .take_hash_table(source_marker)
                    .map(|table| {
                        let ok = table.len() <= 1
                            || (!table.order_unknown() && !table.lookups_unknown());
                        self.host.store_hash_table(source_marker, table);
                        ok
                    })
                    .unwrap_or(false);
                if !known {
                    return self.count_and_taint_collection(r, &map);
                }
                (true, true, false, false)
            }
            "java/util/TreeMap" => {
                let comparator = self.host.collection_comparator(source_marker);
                let entries = self.collection_elements(&map)?;
                let mut tree = self.take_tree(source_marker, &entries, true);
                if let Err(err) = self.resync_tree(&mut tree, &comparator, &entries, true) {
                    self.host.store_red_black_tree(source_marker, tree);
                    return Err(err);
                }
                let tainted = tree.tainted;
                self.host.store_red_black_tree(source_marker, tree);
                if tainted {
                    return self.count_and_taint_collection(r, &map);
                }
                (true, false, true, false)
            }
            "java/util/EnumMap" => {
                let mut entries = self.collection_elements(&map)?;
                if !self.sort_enum_map_entries(&mut entries) {
                    return self.count_and_taint_collection(r, &map);
                }
                self.host.replace_mutable_collection(&map, entries);
                (false, false, false, false)
            }
            "java/util/Hashtable" | "java/util/WeakHashMap" | "java/util/IdentityHashMap" => {
                let entries = self.collection_elements(&map)?;
                if entries.is_empty() {
                    return Ok(Value::Int(0));
                }
                if entries.len() > 2 {
                    return self.count_and_taint_collection(r, &map);
                }
                // JDK 25's `Hashtable`, `WeakHashMap`, and `IdentityHashMap`
                // iterators scan remaining buckets lazily in `hasNext()`, so a
                // structural modification inside the predicate can trigger a
                // CME (and for `IdentityHashMap` depends on identity hashes).
                (true, false, false, true)
            }
            "java/util/concurrent/ConcurrentHashMap" | "java/util/Properties" => {
                let entries = self.collection_elements(&map)?;
                if entries.is_empty() {
                    return Ok(Value::Int(0));
                }
                if entries.len() > 2 {
                    return self.count_and_taint_collection(r, &map);
                }
                (false, false, false, false)
            }
            "java/util/ImmutableCollections$Map1" | "java/util/ImmutableCollections$MapN" => {
                // `Map.of().keySet()`/`values()` inherit `AbstractMap`'s views
                // and `Collection.removeIf`: `Objects.requireNonNull(filter)`
                // already ran above; empty returns `false`; 1-entry `Map1` tests
                // its single element and throws `UnsupportedOperationException("remove")`
                // from `Iterator.remove()` only if the predicate holds; multi-entry
                // `MapN` has salted random order and is counted.
                let entries = self.collection_elements(&map)?;
                if entries.is_empty() {
                    return Ok(Value::Int(0));
                }
                if entries.len() > 2 {
                    return self.host.unknown_operand_call(r);
                }
                let element = if view_kind == "values" {
                    entries[1].clone()
                } else {
                    entries[0].clone()
                };
                return match self.run_checked_callback(
                    PREDICATE_IFACE,
                    "test",
                    PREDICATE_DESC,
                    predicate,
                    &[element],
                )? {
                    CallbackOutcome::Exact(Value::Int(flag)) if flag != 0 => Err(thrown(
                        "java/lang/UnsupportedOperationException",
                        Some("remove".into()),
                    )),
                    CallbackOutcome::Exact(_) => Ok(Value::Int(0)),
                    CallbackOutcome::Counted => self.host.unknown_operand_call(r),
                };
            }
            _ => {
                return self.count_and_taint_collection(r, &map);
            }
        };

        let entries = self.collection_elements(&map)?;
        let snapshot: Vec<(Value, Value)> = if is_hash {
            // `SetFromMap.removeIf` delegates to the backing map's key-set
            // iterator. The host row may still reflect insertion order after
            // a direct SetFromMap write, so derive the predicate order from
            // the hash model that already lays out HashMap and LinkedHashMap.
            let linked = class == "java/util/LinkedHashMap";
            let table = self.take_table(source_marker, TableKind { map: true, linked });
            let order = table.order();
            self.host.store_hash_table(source_marker, table);
            order
                .into_iter()
                .filter_map(|marker| {
                    entries
                        .chunks(2)
                        .find(|pair| collection_item_marker(&pair[0]) == marker)
                        .and_then(|pair| pair.get(1).cloned().map(|value| (pair[0].clone(), value)))
                })
                .collect()
        } else {
            entries
                .chunks(2)
                .filter_map(|pair| Some((pair.first()?.clone(), pair.get(1)?.clone())))
                .collect()
        };
        if snapshot.is_empty() {
            return Ok(Value::Int(0));
        }

        let mut expected = self.mod_stamp(source_marker);
        let mut generation = self.host.collection_generation(source_marker);
        let mut removed = false;

        for (index, (key, _)) in snapshot.iter().enumerate() {
            if index > 0 {
                if fail_fast {
                    match self.mod_stamp(source_marker).verdict(expected) {
                        ModVerdict::Same => {}
                        ModVerdict::Changed => {
                            self.refresh_map_views(source_marker);
                            return Err(cme());
                        }
                        ModVerdict::Unknown => {
                            return self.count_and_taint_collection(r, &map);
                        }
                    }
                } else if self.host.collection_generation(source_marker) != generation {
                    return self.count_and_taint_collection(r, &map);
                }
            }
            let live_entries = self.collection_elements(&map)?;
            let item_marker = collection_item_marker(key);
            let live_val = live_entries
                .chunks(2)
                .find(|pair| collection_item_marker(&pair[0]) == item_marker)
                .and_then(|pair| pair.get(1).cloned())
                .unwrap_or(Value::Ref(None));
            let element = match view_kind {
                "keySet" => key.clone(),
                "values" => live_val,
                _ => self.host.mint_map_entry(
                    Some(&map),
                    key,
                    &live_val,
                    crate::runtime::host_map_entry::EntryMade::Node,
                ),
            };
            let holds = match self.run_checked_callback(
                PREDICATE_IFACE,
                "test",
                PREDICATE_DESC,
                predicate,
                &[element],
            )? {
                CallbackOutcome::Exact(answer) => matches!(answer, Value::Int(flag) if flag != 0),
                CallbackOutcome::Counted => {
                    return self.count_and_taint_collection(r, &map);
                }
            };
            if !holds {
                if lazy_bucket_scan
                    && self.mod_stamp(source_marker).verdict(expected) != ModVerdict::Same
                {
                    return self.count_and_taint_collection(r, &map);
                }
                continue;
            }
            if fail_fast {
                match self.mod_stamp(source_marker).verdict(expected) {
                    ModVerdict::Same => {}
                    ModVerdict::Changed => {
                        self.refresh_map_views(source_marker);
                        return Err(cme());
                    }
                    ModVerdict::Unknown => {
                        return self.count_and_taint_collection(r, &map);
                    }
                }
            } else if self.host.collection_generation(source_marker) != generation {
                return self.count_and_taint_collection(r, &map);
            }
            // For HashMap/LinkedHashMap, use bin-walking logic like HashMap.removeNode.
            // For other map types, use simple position-based removal.
            let node_marker = if is_hash {
                match self.host.take_hash_table(source_marker) {
                    Some(table) => {
                        // The walk runs on a copy, so an `equals` that reads the map sees its table.
                        let walk_table = table.clone();
                        self.host.store_hash_table(source_marker, table);
                        match self.remove_node_walk(&walk_table, key)? {
                            Some(node) => node,
                            None => return self.count_and_taint_collection(r, &map),
                        }
                    }
                    None => item_marker.clone(),
                }
            } else {
                item_marker.clone()
            };
            // An `equals` in the walk may have written to the map: a structural change
            // is counted, and the removal applies to the entries as they are now (a
            // `setValue` made during the walk stays).
            let changed = if fail_fast {
                self.mod_stamp(source_marker).verdict(expected) != ModVerdict::Same
            } else {
                self.host.collection_generation(source_marker) != generation
            };
            if changed {
                return self.count_and_taint_collection(r, &map);
            }
            // Remove `key` from backing map and keep secondary structures in sync.
            let mut live = self.collection_elements(&map)?;

            if let Some(pos) = live
                .chunks(2)
                .position(|pair| collection_item_marker(&pair[0]) == node_marker)
            {
                self.host
                    .entries_before_call(source_marker, "removeIf", &[]);
                live.drain(pos * 2..pos * 2 + 2);
                self.host.replace_mutable_collection(&map, live);
                if is_hash && let Some(mut table) = self.host.take_hash_table(source_marker) {
                    table.remove(&node_marker);
                    table.synced = None;
                    table.positions = None;
                    self.host.store_hash_table(source_marker, table);
                }
                if is_tree {
                    let _ = self.host.take_red_black_tree(source_marker);
                }
                self.bump_mod_count(source_marker, false);
                self.host.entries_after_call(source_marker);
                expected = self.mod_stamp(source_marker);
                generation = self.host.collection_generation(source_marker);
                self.refresh_map_views(source_marker);
                removed = true;
            }
        }
        self.refresh_map_views(source_marker);
        Ok(Value::Int(i32::from(removed)))
    }
}

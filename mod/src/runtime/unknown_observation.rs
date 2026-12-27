//! Refuse before host models compare opaque references, including references
//! retained in a collection by an earlier invocation. Keep these walks outside
//! `invoke_frame`, and skip them on hosts that have never received a marker.
use crate::runtime::{Host, MethodRef, NativeError, Value, unknown_value_call};
use std::collections::BTreeSet;

/// Whether this value can hide an opaque reference from the direct check.
/// Mutable/nested holders remain conservative even when currently empty.
#[inline(never)]
pub(crate) fn may_need_walk(value: &Value) -> bool {
    let Value::Host(handle) = value else {
        return false;
    };
    match handle.kind() {
        crate::runtime::HostKind::Class => false,
        crate::runtime::HostKind::JarObject => handle.class().is_none_or(|class| {
            !crate::runtime::jdk_closure::in_jdk_package(class) || crate::runtime::is_collection_owner(class)
        }),
        _ => true,
    }
}

#[inline(never)]
pub(crate) fn observes(r: &MethodRef) -> bool {
    matches!(
        r.name.as_str(),
        "equals"
            | "deepEquals"
            | "hashCode"
            | "deepHashCode"
            | "hash"
            | "isNull"
            | "nonNull"
            | "requireNonNull"
            | "requireNonNullElse"
            | "contains"
            | "containsAll"
            | "add"
            | "addAll"
            | "frequency"
            | "disjoint"
            | "min"
            | "max"
            | "indexOfSubList"
            | "lastIndexOfSubList"
            | "elementsEqual"
            | "indexOf"
            | "lastIndexOf"
            | "remove"
            | "removeFirstOccurrence"
            | "removeLastOccurrence"
            | "removeAll"
            | "retainAll"
            | "containsKey"
            | "containsValue"
            | "getOrDefault"
            | "put"
            | "putAll"
            | "putIfAbsent"
            | "replace"
            | "replaceAll"
            | "compute"
            | "computeIfAbsent"
            | "computeIfPresent"
            | "merge"
            | "compare"
            | "compareTo"
            | "binarySearch"
            | "sort"
            | "mismatch"
    ) || (r.name == "get" && (r.owner.contains("Map") || r.owner.contains("Table")))
        || (matches!(
            r.name.as_str(),
            "of" | "copyOf" | "ofEntries" | "newHashSet" | "newLinkedHashSet"
        ) && crate::runtime::is_collection_owner(&r.owner))
        || (r.name == "<init>"
            && (crate::runtime::is_set_owner(&r.owner)
                || crate::runtime::is_map_owner(&r.owner)
                || (crate::runtime::is_queue_owner(&r.owner) && !crate::runtime::is_list_owner(&r.owner))))
}

/// List insertion stores elements unchanged. A Set reached through Collection
/// still compares its elements; use the receiver's concrete class here.
#[inline(never)]
#[cold]
pub(crate) fn observes_values(r: &MethodRef, receiver: Option<&Value>) -> bool {
    observes(r)
        && !(matches!(r.name.as_str(), "add" | "addAll")
            && receiver
                .and_then(|value| match value {
                    Value::Host(h) => h.class(),
                    _ => None,
                })
                .is_some_and(crate::runtime::is_list_owner))
}

#[inline(never)]
#[cold]
pub(crate) fn check_host<H: Host + ?Sized>(
    host: &mut H,
    r: &MethodRef,
    receiver: Option<&Value>,
    args: &[Value],
) -> Result<(), NativeError> {
    if let Some(receiver) = receiver {
        crate::runtime::refuse_unknown_value(receiver)?;
    }
    let stores = (r.owner == "java/util/Collections"
        && matches!(
            r.name.as_str(),
            "singletonList" | "singletonMap" | "nCopies"
        ))
        || (matches!(r.name.as_str(), "add" | "set")
            && receiver
                .and_then(|v| match v {
                    Value::Host(h) => h.class(),
                    _ => None,
                })
                .is_some_and(crate::runtime::is_list_owner));
    if !stores && (host.models_class(&r.owner) || crate::runtime::jvm_dispatch::library_modelled(&r.owner)) {
        crate::runtime::refuse_unknown_values(args)?;
    }
    check(host, r, receiver, args)
}

/// An embedder can forward a marker produced by a different host. Record
/// that fact before a jar body stores it without making another host call.
#[inline(never)]
#[cold]
pub(crate) fn note<H: Host + ?Sized>(host: &mut H, receiver: Option<&Value>, args: &[Value]) {
    if receiver
        .into_iter()
        .chain(args)
        .any(crate::runtime::is_unknown_value)
    {
        host.note_unknown_values();
    }
}

#[inline(never)]
#[cold]
pub(crate) fn check<H: Host + ?Sized>(
    host: &mut H,
    r: &MethodRef,
    receiver: Option<&Value>,
    args: &[Value],
) -> Result<(), NativeError> {
    note(host, receiver, args);
    if !(host.models_class(&r.owner) || crate::runtime::jvm_dispatch::library_modelled(&r.owner))
        || !observes_values(r, receiver)
    {
        return Ok(());
    }
    for v in receiver.into_iter().chain(args) {
        value(host, v)?;
    }
    Ok(())
}

#[inline(never)]
#[cold]
pub(crate) fn value<H: Host + ?Sized>(host: &H, v: &Value) -> Result<(), NativeError> {
    value_with_arrays(host, v, |_| None)
}

#[inline(never)]
#[cold]
pub(crate) fn value_with_arrays<H: Host + ?Sized>(
    host: &H,
    v: &Value,
    mut arrays: impl FnMut(&Value) -> Option<Vec<Value>>,
) -> Result<(), NativeError> {
    if let Some(call) = unknown_value_call(v) {
        return Err(NativeError::UnknownValueUsed { call });
    }
    if !host.has_unknown_values() || !host.may_contain_unknown_values(v) {
        return Ok(());
    }
    if let Some(call) = find(host, v, &mut BTreeSet::new(), &mut arrays) {
        return Err(NativeError::UnknownValueUsed { call });
    }
    Ok(())
}

#[inline(never)]
#[cold]
fn find<H: Host + ?Sized>(
    host: &H,
    v: &Value,
    seen: &mut BTreeSet<(crate::runtime::HostKind, String)>,
    arrays: &mut impl FnMut(&Value) -> Option<Vec<Value>>,
) -> Option<MethodRef> {
    // Use an explicit worklist: Java containers may be arbitrarily nested or
    // cyclic, and this check must not consume the interpreter's native stack.
    let mut pending = vec![v.clone()];
    while let Some(v) = pending.pop() {
        if let Some(call) = unknown_value_call(&v) {
            return Some(call);
        }
        let Value::Host(handle) = &v else {
            continue;
        };
        if !seen.insert((handle.kind(), handle.key().to_owned())) {
            continue;
        }
        if !host.may_contain_unknown_values(&v) {
            continue;
        }
        if let Some(items) = arrays(&v) {
            pending.extend(items);
        }
        host.collection_any(&v, &mut |item| {
            pending.push(item.clone());
            false
        });
        if let Some((key, value)) = host.map_entry_parts(&v) {
            pending.extend([key, value]);
        }
        // Held container values participate in equality. Callback captures
        // and jar fields live in separate tables and are not traversed.
        pending.extend(handle.held().iter().cloned());
    }
    None
}

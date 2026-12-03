//! Refuse before host models compare opaque references, including references
//! retained in a collection by an earlier invocation. Keep these walks outside
//! `invoke_frame`, and skip them on hosts that have never received a marker.
use crate::runtime::{Host, MethodRef, NativeError, Value, unknown_value_call};
use std::collections::BTreeSet;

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
            | "indexOf"
            | "lastIndexOf"
            | "remove"
            | "removeAll"
            | "retainAll"
            | "containsKey"
            | "containsValue"
            | "getOrDefault"
            | "put"
            | "putIfAbsent"
            | "replace"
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
        || (r.name == "add" && r.owner.contains("Set"))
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
    if !observes(r) {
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
    if !host.has_unknown_values() {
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

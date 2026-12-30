//! Single private refusal and bridge-counter recording primitives for `decaf-hotspot`.
//!
//! `RefusalList` and `BridgeCounterMap` keep their underlying collections private to this
//! module. Outside this module, code can only read them (via `Deref` / read-only accessors)
//! and must record every refusal, constructor count, or poison count through
//! [`record_refusal_primitive`] or [`record_bridge_count_primitive`], which apply
//! session-file taint on the host whenever session files are declared unless an explicit
//! [`NoSessionTaint`] proof is supplied.

use std::collections::BTreeMap;
use std::ops::Deref;

use crate::runtime::{NoSessionTaint, StdHost};

/// Append-only list of refusal strings whose inner `Vec<String>` is private to this module.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RefusalList(Vec<String>);

impl RefusalList {
    pub fn as_slice(&self) -> &[String] {
        &self.0
    }
}

impl Deref for RefusalList {
    type Target = [String];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Bridge-local counter table (`constructor_counts`, `poison_counts`) whose inner map and
/// running total are private to this module.
#[derive(Clone, Debug, Default)]
pub(super) struct BridgeCounterMap {
    counts: BTreeMap<String, usize>,
    total: usize,
}

impl BridgeCounterMap {
    pub(super) fn total(&self) -> usize {
        self.total
    }

    pub(super) fn iter(&self) -> std::collections::btree_map::Iter<'_, String, usize> {
        self.counts.iter()
    }
}

/// The single private refusal-recording primitive in `decaf-hotspot`.
///
/// Every refusal (from `Refusal::record`, `SECOND_SERVER`, `State::counted_refusal`, or
/// `loader::neoforge::refuse`) reaches `refusals` / `raised` only through this function.
/// Whenever `!already_counted`, it applies session-file taint on `host` unless a real
/// [`NoSessionTaint`] proof is passed.
pub(super) fn record_refusal_primitive(
    refusals: &mut RefusalList,
    raised: &mut RefusalList,
    host: Option<&mut StdHost>,
    text: String,
    already_counted: bool,
    record_in_raised: bool,
    proof: Option<NoSessionTaint>,
) {
    if !already_counted {
        if let Some(host) = host {
            host.note_refusal_taint(proof);
        }
        refusals.0.push(text.clone());
    }
    if record_in_raised {
        raised.0.push(text);
    }
}

/// The single private bridge-counter primitive in `decaf-hotspot` (for `constructor_counts`
/// and `poison_counts`). Always taints declared session files on `host` when a count is added.
pub(super) fn record_bridge_count_primitive(
    map: &mut BridgeCounterMap,
    host: Option<&mut StdHost>,
    key: String,
    once: bool,
) {
    if once {
        if let std::collections::btree_map::Entry::Vacant(entry) = map.counts.entry(key) {
            entry.insert(1);
            map.total += 1;
            if let Some(host) = host {
                host.note_refusal_taint(None);
            }
        }
    } else {
        *map.counts.entry(key).or_default() += 1;
        map.total += 1;
        if let Some(host) = host {
            host.note_refusal_taint(None);
        }
    }
}

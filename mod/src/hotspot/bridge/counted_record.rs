//! Single private refusal, bridge-counter, and session-ledger recording primitives for
//! `decaf-hotspot`.
//!
//! `RefusalList`, `BridgeCounterMap`, and `LedgerCounters` keep every underlying collection and
//! counter private to this module (and deliberately omit `Default` so `std::mem::take` cannot
//! replace them). Outside this module, code can only read them via read-only accessors and must
//! record every refusal, constructor count, poison count, or off-thread/outside/reentrant ledger
//! counter through the primitives here, which unconditionally apply session-file taint whenever
//! declared session files or folders exist.

use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;

use crate::runtime::StdHost;

use super::{AttributedEvent, ExecContextId};

/// Append-only list of refusal strings whose inner `Vec<String>` is private to this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusalList(Vec<String>);

impl RefusalList {
    pub(super) fn new() -> Self {
        Self(Vec::new())
    }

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
#[derive(Clone, Debug)]
pub(super) struct BridgeCounterMap {
    counts: BTreeMap<String, usize>,
    total: usize,
}

impl BridgeCounterMap {
    pub(super) fn new() -> Self {
        Self {
            counts: BTreeMap::new(),
            total: 0,
        }
    }

    pub(super) fn total(&self) -> usize {
        self.total
    }

    pub(super) fn iter(&self) -> std::collections::btree_map::Iter<'_, String, usize> {
        self.counts.iter()
    }
}

/// All counter and refusal collections owned by `SessionLedger`, kept private to this module.
/// Every write method atomically notifies `note_buffered_loader_count()` so declared session
/// files are tainted before the next `State` entry.
#[derive(Debug)]
pub(super) struct LedgerCounters {
    context_refusals: HashMap<ExecContextId, Vec<String>>,
    context_counted: HashMap<ExecContextId, u64>,
    off_thread_refusals: Vec<AttributedEvent>,
    off_thread_counts: BTreeMap<(Vec<String>, String), usize>,
    off_thread_bridge_refusals: Vec<AttributedEvent>,
    late_events: Vec<AttributedEvent>,
    teardown_diagnostics: Vec<AttributedEvent>,
    outside_context_refusals: usize,
    reentrant_refusals: usize,
}

impl LedgerCounters {
    pub(super) fn new() -> Self {
        Self {
            context_refusals: HashMap::new(),
            context_counted: HashMap::new(),
            off_thread_refusals: Vec::new(),
            off_thread_counts: BTreeMap::new(),
            off_thread_bridge_refusals: Vec::new(),
            late_events: Vec::new(),
            teardown_diagnostics: Vec::new(),
            outside_context_refusals: 0,
            reentrant_refusals: 0,
        }
    }

    pub(super) fn context_refusals(&self) -> &HashMap<ExecContextId, Vec<String>> {
        &self.context_refusals
    }

    pub(super) fn context_counted(&self) -> &HashMap<ExecContextId, u64> {
        &self.context_counted
    }

    pub(super) fn off_thread_refusals(&self) -> &[AttributedEvent] {
        &self.off_thread_refusals
    }

    pub(super) fn off_thread_counts(&self) -> &BTreeMap<(Vec<String>, String), usize> {
        &self.off_thread_counts
    }

    pub(super) fn off_thread_bridge_refusals(&self) -> &[AttributedEvent] {
        &self.off_thread_bridge_refusals
    }

    pub(super) fn late_events(&self) -> &[AttributedEvent] {
        &self.late_events
    }

    pub(super) fn outside_context_refusals(&self) -> usize {
        self.outside_context_refusals
    }

    pub(super) fn reentrant_refusals(&self) -> usize {
        self.reentrant_refusals
    }

    pub(super) fn record_context_counted(&mut self, exec_ctx: ExecContextId, delta: u64) {
        if delta > 0 {
            super::note_buffered_loader_count();
        }
        *self.context_counted.entry(exec_ctx).or_insert(0) += delta;
    }

    pub(super) fn push_context_refusal(&mut self, exec_ctx: ExecContextId, text: String) {
        super::note_buffered_loader_count();
        self.context_refusals
            .entry(exec_ctx)
            .or_default()
            .push(text);
    }

    pub(super) fn take_context_window(&mut self, key: ExecContextId) -> (u64, Vec<String>) {
        let counted = self.context_counted.remove(&key).unwrap_or(0);
        let refusals = self.context_refusals.remove(&key).unwrap_or_default();
        (counted, refusals)
    }

    pub(super) fn merge_context_window(
        &mut self,
        exec_ctx: ExecContextId,
        counted_delta: u64,
        refusals: Vec<String>,
    ) -> usize {
        if counted_delta > 0 {
            super::note_buffered_loader_count();
            *self.context_counted.entry(exec_ctx).or_insert(0) += counted_delta;
        }
        if refusals.is_empty() {
            return 0;
        }
        super::note_buffered_loader_count();
        let window = self.context_refusals.entry(exec_ctx).or_default();
        let start = window.len();
        window.extend(refusals);
        start
    }

    pub(super) fn record_off_thread_count(&mut self, mods: Vec<String>, key: String) {
        super::note_buffered_loader_count();
        *self.off_thread_counts.entry((mods, key)).or_default() += 1;
    }

    pub(super) fn push_off_thread_refusal(&mut self, event: AttributedEvent) {
        super::note_buffered_loader_count();
        self.off_thread_refusals.push(event);
    }

    pub(super) fn push_off_thread_bridge_refusal(&mut self, event: AttributedEvent) {
        super::note_buffered_loader_count();
        self.off_thread_bridge_refusals.push(event);
    }

    pub(super) fn push_late_event(&mut self, event: AttributedEvent) {
        super::note_buffered_loader_count();
        self.late_events.push(event);
    }

    pub(super) fn push_teardown_diagnostic(&mut self, event: AttributedEvent) {
        super::note_buffered_loader_count();
        self.teardown_diagnostics.push(event);
    }

    pub(super) fn record_outside_context_refusal(&mut self) {
        super::note_buffered_loader_count();
        self.outside_context_refusals += 1;
    }

    pub(super) fn record_reentrant_refusal(&mut self) {
        super::note_buffered_loader_count();
        self.reentrant_refusals += 1;
    }
}

/// The single private refusal-recording primitive in `decaf-hotspot`.
///
/// Every refusal (from `Refusal::record`, `SECOND_SERVER`, `State::counted_refusal`, or
/// `loader::neoforge::refuse`) reaches `refusals` / `raised` only through this function.
/// Whenever `!already_counted`, it unconditionally taints declared session files (directly
/// on `host` if present, or via `note_buffered_loader_count()` if `host` is `None`).
pub(super) fn record_refusal_primitive(
    refusals: &mut RefusalList,
    raised: &mut RefusalList,
    host: Option<&mut StdHost>,
    text: String,
    already_counted: bool,
    record_in_raised: bool,
) {
    if !already_counted {
        if let Some(host) = host {
            host.note_refusal_taint();
        } else {
            super::note_buffered_loader_count();
        }
        refusals.0.push(text.clone());
    }
    if record_in_raised {
        raised.0.push(text);
    }
}

/// The single private bridge-counter primitive in `decaf-hotspot` (for `constructor_counts`
/// and `poison_counts`). Always taints declared session files when a count is added (directly
/// on `host` if present, or via `note_buffered_loader_count()` if `host` is `None`).
pub(super) fn record_bridge_count_primitive(
    map: &mut BridgeCounterMap,
    host: Option<&mut StdHost>,
    key: String,
    once: bool,
) {
    let added = if once {
        if let std::collections::btree_map::Entry::Vacant(entry) = map.counts.entry(key) {
            entry.insert(1);
            map.total += 1;
            true
        } else {
            false
        }
    } else {
        *map.counts.entry(key).or_default() += 1;
        map.total += 1;
        true
    };
    if added {
        if let Some(host) = host {
            host.note_refusal_taint();
        } else {
            super::note_buffered_loader_count();
        }
    }
}

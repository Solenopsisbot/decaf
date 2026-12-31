//! The host's mutable collections by marker, each with a generation (#203).
//!
//! A hash collection's bucket table (`hash_table.rs`) mirrors the host's list
//! of its entries. Before #203 every member call reconciled the two
//! (`Runtime::resync_hash_table`), an O(n) pass (O(n²) with the table's
//! linear lookups) even when nothing had touched the list. The store gives
//! every collection a generation that moves on **every** mutable access:
//! `insert`, `get_mut`, `entry`, `remove` (`retain_markers` drops whole
//! collections and changes no kept one). There is no other way to
//! change a list (no `DerefMut`), so a table synced at generation `g` still
//! mirrors its list while the generation is `g`, and the reconciliation can
//! be skipped. Reads go through `Deref` to the map and move nothing. A
//! mutable access that changes nothing only costs the next call a
//! reconciliation.

use std::collections::{BTreeMap, HashMap, HashSet, btree_map};

use crate::runtime::{Value, collection_item_marker};
use std::cell::{Cell, RefCell};

#[derive(Clone, Debug, Default)]
pub struct CollectionStore {
    map: BTreeMap<String, Vec<Value>>,
    unknown_contents: RefCell<HashMap<String, bool>>,
    /// Backing capacity for the plain ArrayList/Vector rows this host owns:
    /// `(capacity, vector)`. Hash tables keep their own lazy table state.
    capacities: BTreeMap<String, (usize, bool)>,
    generations: HashMap<String, u64>,
    next: u64,
    /// The collections someone mirrors elsewhere (an `Arrays.asList` view's
    /// array, `array_views.rs`), and how many mutable accesses reached one:
    /// while that count stands still, no mirror needs a look.
    watched: HashSet<String>,
    watched_writes: u64,
    /// Per-collection known `(run_id, epoch)` for `IdentityHashMap` /
    /// `IdentityHashSet`, stored directly on the host collection store so
    /// `remove`, epoch bumps, and `retain_markers` (GC) prune entries
    /// automatically without any separate runtime side map.
    next_identity_run: u64,
    identity_epochs: HashMap<String, (u64, u64)>,
    /// The lists someone is looking for reads of, innermost last, each with
    /// whether one happened.
    read_watches: Vec<(String, Cell<bool>)>,
    /// The lists whose keys an index holds elsewhere (`value_keys.rs`).
    indexed: HashMap<String, Indexed>,
    /// The fastutil trees made in natural key order (`fastutil_order.rs`).
    /// The list itself stays in insertion order.
    natural_trees: HashSet<String>,
}

/// What an index last saw of its list.
#[derive(Clone, Debug)]
struct Indexed {
    /// The list's entry width: a map's 2, a set's 1.
    step: usize,
    len: usize,
    /// Once the list has shrunk: the keys that were in it at every access
    /// since. `None` while it has not.
    stayed: Option<HashSet<String>>,
}

impl std::ops::Deref for CollectionStore {
    type Target = BTreeMap<String, Vec<Value>>;

    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl CollectionStore {
    pub(crate) fn mutation_epoch(&self) -> u64 {
        self.next
    }

    fn bump(&mut self, marker: &str) -> u64 {
        self.unknown_contents.get_mut().remove(marker);
        self.next += 1;
        let next = self.next;
        // Seen before this access changes the list: what the last one left.
        if !self.indexed.is_empty()
            && let Some(indexed) = self.indexed.get_mut(marker)
        {
            let list = self.map.get(marker).map_or(&[][..], Vec::as_slice);
            if list.len() < indexed.len {
                let now = list
                    .iter()
                    .step_by(indexed.step)
                    .map(collection_item_marker);
                let mut now: HashSet<String> = now.collect();
                if let Some(stayed) = &indexed.stayed {
                    now.retain(|key| stayed.contains(key));
                }
                indexed.stayed = Some(now);
            }
            indexed.len = list.len();
        }
        if !self.watched.is_empty() && self.watched.contains(marker) {
            self.watched_writes += 1;
        }
        match self.generations.get_mut(marker) {
            Some(generation) => *generation = next,
            None => {
                self.generations.insert(marker.to_owned(), next);
            }
        }
        next
    }

    /// Classification of this row, not of the host as a whole. Mutable
    /// borrows invalidate it before exposing the vector, so the next read
    /// sees every inserted placeholder. A nested mutable container is always
    /// conservative: a later write to that child cannot invalidate a clean parent.
    pub(crate) fn may_contain_unknown(&self, marker: &str) -> Option<bool> {
        let values = self.map.get(marker)?;
        if let Some(unknown) = self.unknown_contents.borrow().get(marker) {
            return Some(*unknown);
        }
        let unknown = values.iter().any(crate::runtime::unknown_observation::may_need_walk);
        self.unknown_contents
            .borrow_mut()
            .insert(marker.to_owned(), unknown);
        Some(unknown)
    }

    /// The generation of `marker`'s list: it changes whenever the list may
    /// have (`0` for a marker never written).
    pub(crate) fn generation(&self, marker: &str) -> u64 {
        self.note_read(marker);
        self.generations.get(marker).copied().unwrap_or(0)
    }

    pub(crate) fn insert(&mut self, marker: String, values: Vec<Value>) -> Option<Vec<Value>> {
        self.bump(&marker);
        self.map.insert(marker, values)
    }

    pub(crate) fn remove(&mut self, marker: &str) -> Option<Vec<Value>> {
        self.bump(marker);
        self.capacities.remove(marker);
        self.identity_epochs.remove(marker);
        self.indexed.remove(marker);
        self.natural_trees.remove(marker);
        self.map.remove(marker)
    }

    /// Allocate a fresh per-invocation run identifier for identity-epoch tracking
    /// and drop any stale entries from earlier runs or earlier epochs.
    pub(crate) fn next_identity_run(&mut self) -> u64 {
        self.next_identity_run = self.next_identity_run.saturating_add(1);
        self.identity_epochs.clear();
        self.next_identity_run
    }

    /// Clear per-collection identity-epoch entries after an epoch bump (every
    /// pre-existing collection had an older epoch and defaults to `0 < epoch`).
    pub(crate) fn clear_identity_epochs(&mut self) {
        self.identity_epochs.clear();
    }

    /// `(run_id, epoch)` at which `marker`'s identity-collection contents were
    /// last known, if recorded during an active bumped invocation.
    pub(crate) fn collection_identity_epoch(&self, marker: &str) -> Option<(u64, u64)> {
        self.identity_epochs.get(marker).copied()
    }

    /// Record the `(run_id, epoch)` at which `marker` was freshly constructed.
    pub(crate) fn set_collection_identity_epoch(
        &mut self,
        marker: String,
        run_id: u64,
        epoch: u64,
    ) {
        if epoch == 0 {
            self.identity_epochs.remove(&marker);
        } else {
            self.identity_epochs.insert(marker, (run_id, epoch));
        }
    }

    /// Number of live per-collection identity-epoch entries tracked in this store.
    pub(crate) fn identity_epoch_count(&self) -> usize {
        self.identity_epochs.len()
    }

    pub(crate) fn capacity(&self, marker: &str) -> Option<(usize, bool)> {
        self.capacities.get(marker).copied()
    }

    pub(crate) fn set_capacity(&mut self, marker: String, capacity: usize, vector: bool) {
        self.capacities.insert(marker, (capacity, vector));
    }

    /// Whether `marker` is a fastutil tree in natural key order.
    pub(crate) fn set_natural_tree(&mut self, marker: &str, natural: bool) {
        if natural {
            self.natural_trees.insert(marker.to_owned());
        } else {
            self.natural_trees.remove(marker);
        }
    }

    pub(crate) fn is_natural_tree(&self, marker: &str) -> bool {
        self.natural_trees.contains(marker)
    }

    /// The list of `marker`. Shadows the map's `get`, so that a watch sees it.
    pub(crate) fn get(&self, marker: &str) -> Option<&Vec<Value>> {
        self.note_read(marker);
        self.map.get(marker)
    }

    /// Look for reads of `marker`'s list, or of its generation, until
    /// [`Self::unwatch_reads`].
    pub(crate) fn watch_reads(&mut self, marker: &str) {
        self.read_watches
            .push((marker.to_owned(), Cell::new(false)));
    }

    /// End the innermost watch, and answer whether its list was read.
    pub(crate) fn unwatch_reads(&mut self) -> bool {
        self.read_watches.pop().is_some_and(|(_, read)| read.get())
    }

    fn note_read(&self, marker: &str) {
        for (watched, read) in &self.read_watches {
            if watched == marker {
                read.set(true);
            }
        }
    }

    pub(crate) fn get_mut(&mut self, marker: &str) -> Option<&mut Vec<Value>> {
        if self.map.contains_key(marker) {
            self.bump(marker);
        }
        self.map.get_mut(marker)
    }

    pub(crate) fn entry(&mut self, marker: String) -> btree_map::Entry<'_, String, Vec<Value>> {
        self.bump(&marker);
        self.map.entry(marker)
    }

    /// An index of `marker`'s keys, of entry width `step`, is in step with
    /// the list now.
    pub(crate) fn index_keys(&mut self, marker: &str, step: usize) {
        let len = self.map.get(marker).map_or(0, Vec::len);
        let indexed = Indexed {
            step,
            len,
            stayed: None,
        };
        match self.indexed.get_mut(marker) {
            Some(held) => *held = indexed,
            None => {
                self.indexed.insert(marker.to_owned(), indexed);
            }
        }
    }

    /// After a removal: the indexed keys that never left the list since
    /// [`Self::index_keys`]. `None` when none was removed before the last
    /// access.
    pub(crate) fn stayed_keys(&mut self, marker: &str) -> Option<HashSet<String>> {
        self.indexed.get_mut(marker)?.stayed.take()
    }

    /// Watch `marker`: a mutable access to it moves [`Self::watched_writes`].
    pub(crate) fn watch(&mut self, marker: &str) {
        self.watched.insert(marker.to_owned());
    }

    /// How many mutable accesses reached a watched collection so far.
    pub(crate) fn watched_writes(&self) -> u64 {
        self.watched_writes
    }

    /// Keep the collections whose marker `keep` accepts, dropping the others whole (the
    /// heap's collector): no kept list changes, so no kept generation moves and no watched
    /// collection is written.
    pub(crate) fn retain_markers(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.map.retain(|marker, _| keep(marker));
        self.unknown_contents
            .get_mut()
            .retain(|marker, _| self.map.contains_key(marker));
        self.watched.retain(|marker| self.map.contains_key(marker));
        self.generations
            .retain(|marker, _| self.map.contains_key(marker));
        self.capacities
            .retain(|marker, _| self.map.contains_key(marker));
        self.identity_epochs
            .retain(|marker, _| self.map.contains_key(marker));
        self.indexed
            .retain(|marker, _| self.map.contains_key(marker));
        // A set nothing was added to has a mark and no list.
        self.natural_trees.retain(|marker| keep(marker));
    }
}

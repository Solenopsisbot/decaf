//! A process-wide table that stores equal immutable values once.
//!
//! A modpack parses and indexes the same data many times over: the same
//! constant-pool text in thousands of classes ([`crate::runtime::pool_text`]), the same
//! linked Mixin class metadata in every root's runtime index
//! (`interface_mixins`). [`Interner::intern`] hands back the `Arc` already held
//! for an equal value, so every holder shares one allocation. Values are
//! compared by `Eq`, never by address, so interning never changes what a
//! holder reads.

use crate::runtime::fx_hash::FxHashSet;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

/// Smallest table size worth sweeping: below it a sweep costs more than the
/// entries it could free.
const MIN_SWEEP: usize = 1 << 12;

struct Table<T> {
    set: FxHashSet<Arc<T>>,
    /// Table size at which the next sweep runs.
    sweep_at: usize,
}

/// See the module docs. Use one `static` per value type.
pub(crate) struct Interner<T> {
    table: Mutex<Option<Table<T>>>,
}

impl<T: Eq + Hash> Interner<T> {
    pub(crate) const fn new() -> Self {
        Self {
            table: Mutex::new(None),
        }
    }

    /// `value` as a shared `Arc`: the one already interned when an equal value
    /// is live, otherwise `value` itself, which later equal values then share.
    ///
    /// Entries only the table still holds are dropped whenever the table has
    /// doubled since its last sweep, so values whose holders were dropped (a
    /// refused jar, a finished test runtime) are released, at constant
    /// amortised cost per call.
    pub(crate) fn intern(&self, value: T) -> Arc<T> {
        // Every operation on the set is one insert or one retain, so a lock a
        // panic poisoned still guards a consistent set.
        let mut guard = self
            .table
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let table = guard.get_or_insert_with(|| Table {
            set: FxHashSet::default(),
            sweep_at: MIN_SWEEP,
        });
        if let Some(existing) = table.set.get(&value) {
            return Arc::clone(existing);
        }
        if table.set.len() >= table.sweep_at {
            table.set.retain(|held| Arc::strong_count(held) > 1);
            table.set.shrink_to_fit();
            table.sweep_at = (table.set.len() * 2).max(MIN_SWEEP);
        }
        let fresh = Arc::new(value);
        table.set.insert(Arc::clone(&fresh));
        fresh
    }

    /// Drop now every entry only the table still holds, as the next growth sweep would, and
    /// give back the table's spare capacity. Interning answers the same afterwards: a value
    /// nobody holds is interned afresh the next time it comes.
    ///
    /// Only tests call it now: the constant-pool text table it served moved to its own
    /// sharded table (`pool_text`, plan #10), which sweeps every shard the same way.
    #[cfg(test)]
    pub(crate) fn sweep(&self) {
        let mut guard = self
            .table
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(table) = guard.as_mut() {
            table.set.retain(|held| Arc::strong_count(held) > 1);
            table.set.shrink_to_fit();
            table.sweep_at = (table.set.len() * 2).max(MIN_SWEEP);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_values_share_one_allocation() {
        static TABLE: Interner<Vec<u32>> = Interner::new();
        let a = TABLE.intern(vec![1, 2, 3]);
        let b = TABLE.intern(vec![1, 2, 3]);
        let c = TABLE.intern(vec![1, 2, 4]);
        assert!(Arc::ptr_eq(&a, &b));
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!(*c, vec![1, 2, 4]);
    }

    #[test]
    fn a_sweep_releases_values_nobody_else_holds() {
        static TABLE: Interner<u64> = Interner::new();
        let kept = TABLE.intern(u64::MAX);
        for value in 0..(MIN_SWEEP as u64 * 3) {
            drop(TABLE.intern(value));
        }
        let guard = TABLE.table.lock().unwrap();
        let set = &guard.as_ref().unwrap().set;
        assert!(set.len() < MIN_SWEEP * 2, "dropped values were swept");
        assert!(set.contains(&kept), "a held value is never swept");
    }

    #[test]
    fn an_explicit_sweep_keeps_exactly_the_held_values() {
        static TABLE: Interner<u32> = Interner::new();
        let kept = TABLE.intern(7);
        drop(TABLE.intern(8));
        TABLE.sweep();
        {
            let guard = TABLE.table.lock().unwrap();
            let set = &guard.as_ref().unwrap().set;
            assert_eq!(set.len(), 1);
            assert!(set.contains(&kept));
        }
        assert!(Arc::ptr_eq(&kept, &TABLE.intern(7)));
    }
}

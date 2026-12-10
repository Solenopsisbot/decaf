//! Realpack-r15: the virtual file system's tables (`io_files`, `io_file_bytes`, `io_dirs`),
//! shared copy-on-write between a runtime and its host.
//!
//! `HostSession::with_host_io` hands the session's files to the host, a nested runtime takes
//! them from the host, stores them back, and the session takes them back: four copies of every
//! file per `Files`/`File` call when these were plain maps, so a pack doing thousands of file
//! calls paid for its whole file state each time (docs/hotspot/scale.md, "with_host_io's
//! cost"). A [`CowIo`] clone shares the table; the first write to a shared table copies it
//! once ([`std::sync::Arc::make_mut`]), and a table nobody else holds is written in place.
//! Reads and writes look exactly like the map's own (`Deref`/`DerefMut`), so every model that
//! reads or writes a file is unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

/// A table shared until written (module doc).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CowIo<T>(Arc<T>);

impl<T> Clone for CowIo<T> {
    /// Shares the table: no file is copied.
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> CowIo<T> {
    /// Whether `self` and `other` are the same table, not merely equal ones: a host handed
    /// back the table it holds need not re-check it.
    pub fn same_table(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> From<T> for CowIo<T> {
    fn from(table: T) -> Self {
        Self(Arc::new(table))
    }
}

impl<T> Deref for CowIo<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> DerefMut for CowIo<T> {
    /// The table to write: this one if nobody else holds it, otherwise a copy made now.
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

// `for (path, text) in &files`, as on the map itself. One impl per table: a generic one over
// `&T: IntoIterator` sends inference elsewhere in the crate into a loop.
impl<'a, V> IntoIterator for &'a CowIo<BTreeMap<String, V>> {
    type Item = (&'a String, &'a V);
    type IntoIter = std::collections::btree_map::Iter<'a, String, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a CowIo<BTreeSet<String>> {
    type Item = &'a String;
    type IntoIter = std::collections::btree_set::Iter<'a, String>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// Virtual file texts, by canonical path.
pub type IoFiles = CowIo<BTreeMap<String, String>>;
/// Virtual file bytes, by canonical path.
pub type IoFileBytes = CowIo<BTreeMap<String, Vec<u8>>>;
/// Virtual directories, by canonical path.
pub type IoDirs = CowIo<BTreeSet<String>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_shares_until_one_side_writes() {
        let mut a: IoFiles = BTreeMap::from([("a".to_owned(), "1".to_owned())]).into();
        let b = a.clone();
        assert!(a.same_table(&b));
        a.insert("b".into(), "2".into());
        assert!(!a.same_table(&b), "the write copied");
        assert_eq!(b.len(), 1, "the other holder kept its table");
        assert_eq!(a.len(), 2);
        let before = a.clone();
        drop(before);
        let table: *const _ = &*a;
        a.insert("c".into(), "3".into());
        assert!(
            std::ptr::eq(table, &*a),
            "an unshared table is written in place"
        );
    }
}

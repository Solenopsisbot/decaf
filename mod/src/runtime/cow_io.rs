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

    /// Unwrap the inner table when unshared, otherwise clone it.
    pub fn into_inner(self) -> T
    where
        T: Clone,
    {
        Arc::unwrap_or_clone(self.0)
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

/// Virtual file paths and `?unknown-*` / `?open-reader:` marks, by marker/key.
pub type IoPaths = CowIo<BTreeMap<String, String>>;
/// Virtual file texts, by canonical path.
pub type IoFiles = CowIo<BTreeMap<String, String>>;
/// Virtual file bytes, by canonical path.
pub type IoFileBytes = CowIo<BTreeMap<String, Vec<u8>>>;
/// Virtual directories, by canonical path.
pub type IoDirs = CowIo<BTreeSet<String>>;

/// What differs between two [`crate::runtime::FilesSnapshot`]s, for a diagnostic. No file contents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilesChange {
    /// `(path, what)`, by path. `what` is `text`, `bytes`, `directory`, `contents_unknown` or
    /// `path_unknown`; a path can have several.
    pub paths: Vec<(String, &'static str)>,
    /// Changed rows of any other kind, such as a stream's.
    pub other_rows: usize,
}

impl crate::runtime::FilesSnapshot {
    /// Every path added, removed or changed from `self` to `after`. A file rewritten with
    /// equal contents is no change.
    pub fn changed_since(&self, after: &Self) -> FilesChange {
        fn keys<V: PartialEq>(
            before: &BTreeMap<String, V>,
            after: &BTreeMap<String, V>,
        ) -> BTreeSet<String> {
            before
                .keys()
                .chain(after.keys())
                .filter(|key| before.get(*key) != after.get(*key))
                .cloned()
                .collect()
        }
        let mut change = FilesChange::default();
        let texts = keys(&self.files, &after.files);
        let bytes = keys(&self.file_bytes, &after.file_bytes);
        let dirs = self.dirs.symmetric_difference(&after.dirs).cloned();
        change.paths.extend(texts.into_iter().map(|p| (p, "text")));
        change.paths.extend(bytes.into_iter().map(|p| (p, "bytes")));
        change.paths.extend(dirs.map(|p| (p, "directory")));
        for key in keys(&self.paths, &after.paths) {
            if let Some(path) = key.strip_prefix("?unknown-file:") {
                change.paths.push((path.to_owned(), "contents_unknown"));
            } else if let Some(path) = key.strip_prefix("?unknown-path:") {
                change.paths.push((path.to_owned(), "path_unknown"));
            } else {
                change.other_rows += 1;
            }
        }
        change.paths.sort();
        change
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_names_every_path_and_kind() {
        let before = crate::runtime::FilesSnapshot {
            files: BTreeMap::from([
                ("/a".to_owned(), "1".to_owned()),
                ("/same".to_owned(), "1".to_owned()),
            ])
            .into(),
            dirs: BTreeSet::from(["/gone".to_owned()]).into(),
            ..Default::default()
        };
        let mut after = before.clone();
        assert_eq!(before.changed_since(&after), FilesChange::default());
        after.files.insert("/a".into(), "2".into());
        after.file_bytes.insert("/b".into(), vec![1]);
        after.dirs.remove("/gone");
        for row in ["?unknown-path:/", "?unknown-file:/a", "stream/1"] {
            after.paths.insert(row.into(), String::new());
        }
        let change = before.changed_since(&after);
        assert_eq!(
            change.paths,
            [
                ("/", "path_unknown"),
                ("/a", "contents_unknown"),
                ("/a", "text"),
                ("/b", "bytes"),
                ("/gone", "directory"),
            ]
            .map(|(path, what)| (path.to_owned(), what))
        );
        assert_eq!(change.other_rows, 1);
    }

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

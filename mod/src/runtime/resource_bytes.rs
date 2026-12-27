//! One jar resource's bytes, shared by every table that answers for it.
//!
//! A resource a jar holds is reachable from the jar itself
//! (`NativeJar::resource_bytes`), from the host it seeds or links into
//! (`StdHost::resource_bytes`), from the linked-class table's classpath lookup
//! and from that table's per-jar `data/` layer. Each of those used to own a
//! copy of the payload. They now share one immutable [`ResourceBytes`]; the
//! lookup order, datapack layer order and size limits stay with the tables.

use crate::runtime::jar_bytes::JarBytes;
use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

/// An immutable resource payload; cloning shares it.
///
/// Reads as `[u8]` (a payload the jar stores deflated is inflated on first
/// read, see [`JarBytes`]), compares by content and prints like the
/// `Vec<u8>` it replaces.
#[derive(Clone, PartialEq, Eq)]
pub struct ResourceBytes(Arc<JarBytes>);

impl ResourceBytes {
    /// The bytes as a slice (the `Vec::as_slice` spelling callers already use).
    pub fn as_slice(&self) -> &[u8] {
        self.0.bytes()
    }

    /// The payload length, without inflating it.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The bytes for one use, without caching a copy of bytes kept on disk
    /// ([`JarBytes::transient`]).
    pub(crate) fn transient(&self) -> std::borrow::Cow<'_, [u8]> {
        self.0.transient()
    }

    /// Whether the payload lives in its jar file until read (lazyjars).
    #[cfg(test)]
    pub(crate) fn is_disk_backed(&self) -> bool {
        self.0.is_disk_backed()
    }

    /// Whether a disk-backed payload has been read back and kept (lazyjars).
    #[cfg(test)]
    pub(crate) fn is_read_back(&self) -> bool {
        self.0.is_read_back()
    }

    pub(crate) fn from_jar(bytes: JarBytes) -> Self {
        Self(Arc::new(bytes))
    }

    /// Borrow the underlying disk-backed [`crate::runtime::jar_bytes::FileSlice`], if present.
    pub(crate) fn file_slice(&self) -> Option<&crate::runtime::jar_bytes::FileSlice> {
        self.0.file_slice()
    }

    /// Borrow the underlying inline plain bytes, if stored inline (`Repr::Plain`).
    pub(crate) fn plain_bytes(&self) -> Option<&[u8]> {
        self.0.plain_bytes()
    }

    /// Re-allocate this payload on the current thread's allocator arena,
    /// preserving sharing across maps that point to the same underlying bytes.
    pub(crate) fn rehome(
        &self,
        sources: &mut std::collections::HashMap<usize, Arc<crate::runtime::jar_bytes::JarSource>>,
        seen: &mut std::collections::HashMap<usize, Self>,
    ) -> Self {
        let key = Arc::as_ptr(&self.0) as usize;
        if let Some(existing) = seen.get(&key) {
            return existing.clone();
        }
        let fresh = Self(Arc::new(self.0.rehome(sources)));
        seen.insert(key, fresh.clone());
        fresh
    }
}

impl Deref for ResourceBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.0.bytes()
    }
}

impl AsRef<[u8]> for ResourceBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.bytes()
    }
}

impl From<Vec<u8>> for ResourceBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self::from_jar(JarBytes::plain(bytes))
    }
}

impl From<&[u8]> for ResourceBytes {
    fn from(bytes: &[u8]) -> Self {
        Self::from_jar(JarBytes::plain(bytes))
    }
}

impl<const N: usize> From<&[u8; N]> for ResourceBytes {
    fn from(bytes: &[u8; N]) -> Self {
        Self::from_jar(JarBytes::plain(&bytes[..]))
    }
}

impl PartialEq<[u8]> for ResourceBytes {
    fn eq(&self, other: &[u8]) -> bool {
        self.0.bytes() == other
    }
}

impl PartialEq<Vec<u8>> for ResourceBytes {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.0.bytes() == other.as_slice()
    }
}

impl fmt::Debug for ResourceBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0.bytes(), f)
    }
}

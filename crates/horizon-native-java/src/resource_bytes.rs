//! One jar resource's bytes, shared by every table that answers for it.
//!
//! A resource a jar holds is reachable from the jar itself
//! (`NativeJar::resource_bytes`), from the host it seeds or links into
//! (`StdHost::resource_bytes`), from the linked-class table's classpath lookup
//! and from that table's per-jar `data/` layer. Each of those used to own a
//! copy of the payload. They now share one immutable [`ResourceBytes`]; the
//! lookup order, datapack layer order and size limits stay with the tables.

use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

/// An immutable resource payload; cloning shares it.
///
/// Reads as `[u8]`, compares by content and prints like the `Vec<u8>` it
/// replaces.
#[derive(Clone, PartialEq, Eq)]
pub struct ResourceBytes(Arc<[u8]>);

impl ResourceBytes {
    /// The bytes as a slice (the `Vec::as_slice` spelling callers already use).
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

impl Deref for ResourceBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for ResourceBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl From<Vec<u8>> for ResourceBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self(Arc::from(bytes))
    }
}

impl From<&[u8]> for ResourceBytes {
    fn from(bytes: &[u8]) -> Self {
        Self(Arc::from(bytes))
    }
}

impl<const N: usize> From<&[u8; N]> for ResourceBytes {
    fn from(bytes: &[u8; N]) -> Self {
        Self(Arc::from(&bytes[..]))
    }
}

impl PartialEq<[u8]> for ResourceBytes {
    fn eq(&self, other: &[u8]) -> bool {
        *self.0 == *other
    }
}

impl PartialEq<Vec<u8>> for ResourceBytes {
    fn eq(&self, other: &Vec<u8>) -> bool {
        *self.0 == **other
    }
}

impl fmt::Debug for ResourceBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

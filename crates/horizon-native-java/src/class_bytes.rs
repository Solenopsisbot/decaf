//! Shared, immutable byte storage for parsed class files.
//!
//! A modpack parses tens of thousands of classes and keeps every one for the
//! life of the process. The class file's own bytes are already retained (the
//! weaver and the on-demand attribute readers re-read them), so a method's
//! bytecode is a range of that one backing instead of a second copy, and
//! cloning a class or a method shares the backing instead of copying it.

use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

/// One method's `Code` bytes.
///
/// Usually a range of the class file the method was parsed from
/// ([`Bytecode::range_of`]); a synthetic method built in memory owns its bytes
/// ([`Bytecode::from`]). Either way it reads as a `[u8]` slice, compares by
/// content, and prints exactly like the `Vec<u8>` it replaces.
#[derive(Clone)]
pub struct Bytecode {
    backing: Arc<[u8]>,
    start: usize,
    end: usize,
}

impl Bytecode {
    /// `code` as a range of `backing`, sharing it, when `code` lies inside
    /// `backing`'s allocation; otherwise an owned copy. Parsing always passes a
    /// sub-slice of the backing, so the copy is only a safety net.
    pub(crate) fn range_of(backing: &Arc<[u8]>, code: &[u8]) -> Self {
        let base = backing.as_ptr() as usize;
        let at = code.as_ptr() as usize;
        match at.checked_sub(base) {
            Some(start) if start + code.len() <= backing.len() => Self {
                backing: Arc::clone(backing),
                start,
                end: start + code.len(),
            },
            _ => Self::from(code),
        }
    }

    /// `Some(code)` for a synthetic method literal, so `code: Bytecode::some(vec![..])`
    /// reads like the `code: Some(vec![..])` it replaces.
    pub fn some(code: impl Into<Bytecode>) -> Option<Self> {
        Some(code.into())
    }

    /// The bytes as a slice (the `Vec::as_slice` spelling callers already use).
    pub fn as_slice(&self) -> &[u8] {
        self
    }
}

impl Deref for Bytecode {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.backing[self.start..self.end]
    }
}

impl AsRef<[u8]> for Bytecode {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl From<Vec<u8>> for Bytecode {
    fn from(bytes: Vec<u8>) -> Self {
        let end = bytes.len();
        Self {
            backing: Arc::from(bytes),
            start: 0,
            end,
        }
    }
}

impl From<&[u8]> for Bytecode {
    fn from(bytes: &[u8]) -> Self {
        Self {
            backing: Arc::from(bytes),
            start: 0,
            end: bytes.len(),
        }
    }
}

impl PartialEq for Bytecode {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Bytecode {}

impl PartialEq<[u8]> for Bytecode {
    fn eq(&self, other: &[u8]) -> bool {
        **self == *other
    }
}

impl PartialEq<Vec<u8>> for Bytecode {
    fn eq(&self, other: &Vec<u8>) -> bool {
        **self == **other
    }
}

impl fmt::Debug for Bytecode {
    /// The same text `Vec<u8>`'s `Debug` printed, so a diagnostic that formats
    /// a method does not change.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parsed_range_shares_the_backing_and_reads_its_bytes() {
        let backing: Arc<[u8]> = Arc::from(&[1u8, 2, 3, 4, 5][..]);
        let code = Bytecode::range_of(&backing, &backing[1..4]);
        assert_eq!(code.as_slice(), &[2, 3, 4]);
        assert!(Arc::ptr_eq(&code.backing, &backing));
        assert_eq!(format!("{code:?}"), format!("{:?}", vec![2u8, 3, 4]));
    }

    #[test]
    fn a_slice_outside_the_backing_is_copied() {
        let backing: Arc<[u8]> = Arc::from(&[1u8, 2, 3][..]);
        let other = [9u8, 8];
        let code = Bytecode::range_of(&backing, &other);
        assert_eq!(code.as_slice(), &[9, 8]);
        assert!(!Arc::ptr_eq(&code.backing, &backing));
        assert_eq!(code, Bytecode::from(vec![9, 8]));
    }
}

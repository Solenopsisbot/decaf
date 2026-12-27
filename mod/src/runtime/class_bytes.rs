//! Shared, immutable byte storage for parsed class files.
//!
//! A modpack parses tens of thousands of classes and keeps every one for the
//! life of the process. The class file's own bytes are already retained (the
//! weaver and the on-demand attribute readers re-read them), so a method's
//! bytecode is a range of that one backing instead of a second copy, and
//! cloning a class or a method shares the backing instead of copying it.

use crate::runtime::jar_bytes::JarBytes;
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
    backing: Arc<JarBytes>,
    /// The range of `backing` (a class file holds at most 4 GiB, and a `Code`
    /// body at most 64 KiB, so `u32` offsets keep a method small).
    start: u32,
    end: u32,
}

impl Bytecode {
    /// `code`, a sub-slice of `base`, as the same range of `backing`, which
    /// holds `base`'s bytes (possibly still deflated, see [`JarBytes`]).
    /// Parsing always passes a sub-slice of the bytes it parses; anything
    /// else is copied.
    pub(crate) fn range_of(backing: &Arc<JarBytes>, base: &[u8], code: &[u8]) -> Self {
        let at = (code.as_ptr() as usize).checked_sub(base.as_ptr() as usize);
        match at {
            Some(start)
                if start + code.len() <= base.len()
                    && base.len() == backing.len()
                    && u32::try_from(start + code.len()).is_ok() =>
            {
                // The range must read back exactly `code`. Checked without
                // inflating (that would keep an inflated copy in debug builds
                // only): bytes still deflated were checked whole against the
                // entry when `JarBytes::from_entry` kept them.
                debug_assert!(
                    backing
                        .peek()
                        .is_none_or(|held| held.get(start..start + code.len()) == Some(code)),
                    "a code range of its backing reads the method's code"
                );
                Self {
                    backing: Arc::clone(backing),
                    start: start as u32,
                    end: (start + code.len()) as u32,
                }
            }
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
        &self.backing.bytes()[self.start as usize..self.end as usize]
    }
}

impl AsRef<[u8]> for Bytecode {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl From<Vec<u8>> for Bytecode {
    fn from(bytes: Vec<u8>) -> Self {
        Self::from(bytes.as_slice())
    }
}

impl From<&[u8]> for Bytecode {
    /// Owned bytes; a synthetic method's code is far below 4 GiB, and longer
    /// input is cut to what a `u32` range can address rather than wrapping.
    fn from(bytes: &[u8]) -> Self {
        let end = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        Self {
            backing: Arc::new(JarBytes::plain(&bytes[..end as usize])),
            start: 0,
            end,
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
        let base = [1u8, 2, 3, 4, 5];
        let backing = Arc::new(JarBytes::plain(&base[..]));
        let code = Bytecode::range_of(&backing, &base, &base[1..4]);
        assert_eq!(code.as_slice(), &[2, 3, 4]);
        assert!(Arc::ptr_eq(&code.backing, &backing));
        assert_eq!(format!("{code:?}"), format!("{:?}", vec![2u8, 3, 4]));
    }

    #[test]
    fn a_slice_outside_the_parsed_bytes_is_copied() {
        let base = [1u8, 2, 3];
        let backing = Arc::new(JarBytes::plain(&base[..]));
        let other = [9u8, 8];
        let code = Bytecode::range_of(&backing, &base, &other);
        assert_eq!(code.as_slice(), &[9, 8]);
        assert!(!Arc::ptr_eq(&code.backing, &backing));
        assert_eq!(code, Bytecode::from(vec![9, 8]));
    }
}

//! Interned `CONSTANT_Utf8` text shared across every parsed class.
//!
//! Class names, descriptors, member names and attribute names repeat across
//! the classes of one jar and across the jars of a pack (`java/lang/Object`,
//! `Code`, `()V`, every Minecraft type a mod touches). A constant pool used to
//! own a `String` per entry; it now holds a [`PoolText`], one pointer to text
//! that every pool with the same entry shares.
//!
//! The text is exactly what the decoder produced, so reading a pool entry
//! answers what it did before. Interning only changes who owns the bytes.

use crate::runtime::interner::Interner;
use std::borrow::Borrow;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

/// One constant pool's UTF-8 text: a thin, shared, immutable string.
///
/// Also the type of [`crate::runtime::Method`] and [`crate::runtime::Field`] names and
/// descriptors, which are the same pool entries.
///
/// `Arc<String>` rather than `Arc<str>` keeps the pointer one word wide, so a
/// pool slot ([`crate::runtime::Cp`]) stays two words. It reads as `str`, compares and
/// hashes by content, and its `Debug` is the `String` one, so a diagnostic that
/// prints a pool entry (`Utf8("…")`) does not change.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PoolText(Arc<String>);

impl PoolText {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl Deref for PoolText {
    type Target = str;

    fn deref(&self) -> &str {
        self.0.as_str()
    }
}

impl Borrow<str> for PoolText {
    fn borrow(&self) -> &str {
        self.0.as_str()
    }
}

impl Hash for PoolText {
    /// Hashes as the `str` it holds, which [`Borrow<str>`] requires.
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.as_str().hash(state);
    }
}

impl fmt::Debug for PoolText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0.as_str(), f)
    }
}

impl fmt::Display for PoolText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.0.as_str(), f)
    }
}

impl AsRef<str> for PoolText {
    fn as_ref(&self) -> &str {
        self.0.as_str()
    }
}

impl PartialEq<PoolText> for str {
    fn eq(&self, other: &PoolText) -> bool {
        self == other.0.as_str()
    }
}

impl PartialEq<PoolText> for &str {
    fn eq(&self, other: &PoolText) -> bool {
        *self == other.0.as_str()
    }
}

impl PartialEq<PoolText> for String {
    fn eq(&self, other: &PoolText) -> bool {
        self.as_str() == other.0.as_str()
    }
}

impl From<PoolText> for String {
    fn from(text: PoolText) -> Self {
        text.0.as_str().to_owned()
    }
}

impl From<&PoolText> for String {
    fn from(text: &PoolText) -> Self {
        text.0.as_str().to_owned()
    }
}

impl From<String> for PoolText {
    fn from(text: String) -> Self {
        Self(Arc::new(text))
    }
}

impl From<&str> for PoolText {
    fn from(text: &str) -> Self {
        Self(Arc::new(text.to_owned()))
    }
}

impl PartialEq<str> for PoolText {
    fn eq(&self, other: &str) -> bool {
        self.0.as_str() == other
    }
}

impl PartialEq<&str> for PoolText {
    fn eq(&self, other: &&str) -> bool {
        self.0.as_str() == *other
    }
}

impl PartialEq<String> for PoolText {
    fn eq(&self, other: &String) -> bool {
        *self.0 == *other
    }
}

/// The process-wide table [`intern`] shares text through.
static TEXT: Interner<String> = Interner::new();

/// `text` as shared [`PoolText`]: the copy already interned when one is live,
/// otherwise `text` itself, which later pools then share.
pub(crate) fn intern(mut text: String) -> PoolText {
    text.shrink_to_fit();
    PoolText(TEXT.intern(text))
}

/// Scale-2 (docs/hotspot/scale.md): release now the interned text no live pool holds, which
/// the table otherwise keeps until it next doubles. For an embedder that has just dropped most
/// of the classes it parsed (`LinkedClassTable::make_dormant`); no answer changes.
pub fn release_unused() {
    TEXT.sweep();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_text_shares_one_allocation_and_reads_the_same() {
        let a = intern("demo/pool_text/Shared".to_owned());
        let b = intern(String::from("demo/pool_text/Shared"));
        assert!(Arc::ptr_eq(&a.0, &b.0));
        assert_eq!(&*a, "demo/pool_text/Shared");
        assert_eq!(
            format!("{a:?}"),
            format!("{:?}", "demo/pool_text/Shared".to_owned())
        );
        assert_eq!(a, "demo/pool_text/Shared");
    }

    #[test]
    fn a_pool_slot_stays_two_words() {
        assert_eq!(
            std::mem::size_of::<PoolText>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<crate::runtime::Cp>(),
            2 * std::mem::size_of::<u64>()
        );
    }
}

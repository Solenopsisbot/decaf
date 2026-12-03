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

use crate::fx_hash::FxHashSet;
use std::borrow::Borrow;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::{Arc, Mutex};

/// One constant pool's UTF-8 text: a thin, shared, immutable string.
///
/// `Arc<String>` rather than `Arc<str>` keeps the pointer one word wide, so a
/// pool slot ([`crate::Cp`]) stays two words. It reads as `str`, compares and
/// hashes by content, and its `Debug` is the `String` one, so a diagnostic that
/// prints a pool entry (`Utf8("…")`) does not change.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PoolText(Arc<String>);

impl PoolText {
    pub(crate) fn as_str(&self) -> &str {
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
struct Interner {
    set: FxHashSet<PoolText>,
    /// Table size at which the next [`Interner::sweep`] runs.
    sweep_at: usize,
}

/// Smallest table size worth sweeping: below it a sweep costs more than the
/// entries it could free.
const MIN_SWEEP: usize = 1 << 16;

impl Interner {
    /// Drop entries only the table still holds, once the table has doubled
    /// since the last sweep. Classes that were dropped (a jar the loader
    /// refused, a test's runtime) then release their text; the amortised cost
    /// stays constant per interned string.
    fn sweep(&mut self) {
        if self.set.len() < self.sweep_at {
            return;
        }
        self.set.retain(|text| Arc::strong_count(&text.0) > 1);
        self.set.shrink_to_fit();
        self.sweep_at = (self.set.len() * 2).max(MIN_SWEEP);
    }
}

static INTERNER: Mutex<Option<Interner>> = Mutex::new(None);

/// `text` as shared [`PoolText`]: the copy already interned when one is live,
/// otherwise `text` itself, which later pools then share.
pub(crate) fn intern(text: String) -> PoolText {
    // A panic while the lock was held cannot leave the set inconsistent
    // (every operation on it is a single insert or retain), so a poisoned
    // lock is still usable.
    let mut guard = INTERNER.lock().unwrap_or_else(|poison| poison.into_inner());
    let interner = guard.get_or_insert_with(|| Interner {
        set: FxHashSet::default(),
        sweep_at: MIN_SWEEP,
    });
    if let Some(existing) = interner.set.get(text.as_str()) {
        return existing.clone();
    }
    interner.sweep();
    let mut text = text;
    text.shrink_to_fit();
    let fresh = PoolText::from(text);
    interner.set.insert(fresh.clone());
    fresh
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
            std::mem::size_of::<crate::Cp>(),
            2 * std::mem::size_of::<u64>()
        );
    }
}

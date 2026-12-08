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

use crate::runtime::fx_hash::{FxHashSet, FxHasher};
use std::borrow::{Borrow, Cow};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::{Arc, Mutex};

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

/// How many independently locked parts [`TEXT`] has.
///
/// Plan #10 (docs/hotspot/optimisation-plan.md): resolve parses a pack's jars on every
/// core, and every `CONSTANT_Utf8` entry of every class passes through here. One lock made
/// `intern` plus the futex behind it about 20% of resolve's CPU at 200 mods. A text always
/// lands in the same shard (chosen by its hash), so sharding changes who waits, never which
/// `Arc` a text shares.
const SHARDS: usize = 16;

/// Smallest shard size worth sweeping: below it a sweep costs more than the entries it
/// could free (as in [`crate::runtime::interner`]).
const MIN_SWEEP: usize = 1 << 10;

/// A table entry that hashes and compares as the `str` it holds, so a lookup can take a
/// borrowed `&str` and allocate only when the text is new.
struct Key(Arc<String>);

impl Borrow<str> for Key {
    fn borrow(&self) -> &str {
        self.0.as_str()
    }
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.as_str().hash(state);
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_str() == other.0.as_str()
    }
}

impl Eq for Key {}

struct Shard {
    set: FxHashSet<Key>,
    /// Shard size at which the next sweep runs.
    sweep_at: usize,
}

/// The process-wide table [`intern`] shares text through, in [`SHARDS`] parts.
static TEXT: [Mutex<Option<Shard>>; SHARDS] = [const { Mutex::new(None) }; SHARDS];

/// The shard `text` always lives in.
///
/// The set inside a shard hashes with the same Fx hash: its bucket index takes the low
/// bits and its tag the top seven, so the shard takes bits 40.. which neither uses at any
/// realistic size.
fn shard_of(text: &str) -> &'static Mutex<Option<Shard>> {
    let mut hasher = FxHasher::default();
    text.hash(&mut hasher);
    &TEXT[(hasher.finish() >> 40) as usize % SHARDS]
}

/// `text`'s shared copy: the one a live pool already holds, or `text` itself (made owned
/// only then).
fn intern_cow(text: Cow<'_, str>) -> PoolText {
    intern_shared(text)
}

/// [`intern_str`], named for text that is kept (a [`crate::runtime::jar_classes::ClassSummary`]'s).
pub(crate) fn intern_kept(text: &str) -> PoolText {
    intern_shared(Cow::Borrowed(text))
}

fn intern_shared(text: Cow<'_, str>) -> PoolText {
    // Every operation on a shard is one lookup, one insert or one retain, so a lock a
    // panic poisoned still guards a consistent set.
    let mut guard = shard_of(&text)
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let shard = guard.get_or_insert_with(|| Shard {
        set: FxHashSet::default(),
        sweep_at: MIN_SWEEP,
    });
    if let Some(existing) = shard.set.get(&*text) {
        return PoolText(Arc::clone(&existing.0));
    }
    // Entries only the table still holds are dropped whenever the shard has doubled since
    // its last sweep, so text whose pools were dropped is released, at constant amortised
    // cost per call.
    if shard.set.len() >= shard.sweep_at {
        shard.set.retain(|held| Arc::strong_count(&held.0) > 1);
        shard.set.shrink_to_fit();
        shard.sweep_at = (shard.set.len() * 2).max(MIN_SWEEP);
    }
    let mut owned = text.into_owned();
    // Only text that is kept is trimmed. A hit never reallocates; it used to, before the
    // lookup, for every entry of every pool.
    if owned.capacity() > owned.len() {
        owned.shrink_to_fit();
    }
    let fresh = Arc::new(owned);
    shard.set.insert(Key(Arc::clone(&fresh)));
    PoolText(fresh)
}

/// `text` as shared [`PoolText`]: the copy already interned when one is live,
/// otherwise `text` itself, which later pools then share.
pub(crate) fn intern(text: String) -> PoolText {
    intern_cow(Cow::Owned(text))
}

/// [`intern`] for borrowed text: it is copied only when no live pool holds it yet. The
/// class parser's common case, an all-ASCII entry, reads straight from the class bytes.
pub(crate) fn intern_str(text: &str) -> PoolText {
    intern_cow(Cow::Borrowed(text))
}

/// Scale-2 (docs/hotspot/scale.md): release now the interned text no live pool holds, which
/// the table otherwise keeps until it next doubles. For an embedder that has just dropped most
/// of the classes it parsed (`LinkedClassTable::make_dormant`); no answer changes.
pub fn release_unused() {
    for shard in &TEXT {
        let mut guard = shard.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(shard) = guard.as_mut() {
            shard.set.retain(|held| Arc::strong_count(&held.0) > 1);
            shard.set.shrink_to_fit();
            shard.sweep_at = (shard.set.len() * 2).max(MIN_SWEEP);
        }
    }
}

/// How many texts the table holds, for tests.
#[cfg(test)]
fn held() -> usize {
    TEXT.iter()
        .map(|shard| {
            shard
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .as_ref()
                .map_or(0, |shard| shard.set.len())
        })
        .sum()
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

    /// Borrowed and owned text land on the same shared copy, a hit never allocates a second
    /// copy, and a sweep keeps exactly what a pool still holds, in every shard.
    #[test]
    fn borrowed_and_owned_text_share_one_copy_across_shards() {
        let texts: Vec<String> = (0..64)
            .map(|i| format!("demo/pool_text/Sharded{i}"))
            .collect();
        let owned: Vec<PoolText> = texts.iter().map(|t| intern(t.clone())).collect();
        for (text, held) in texts.iter().zip(&owned) {
            let borrowed = intern_str(text);
            assert!(Arc::ptr_eq(&borrowed.0, &held.0), "{text}");
            assert_eq!(
                borrowed.0.capacity(),
                borrowed.0.len(),
                "kept text is trimmed"
            );
        }
        // A long-capacity owned string is trimmed only when it is the one kept.
        let mut roomy = String::with_capacity(256);
        roomy.push_str("demo/pool_text/Roomy");
        let kept = intern(roomy);
        assert_eq!(kept.0.capacity(), kept.0.len());
        drop(owned);
        release_unused();
        assert!(held() >= 1, "a held text survives the sweep");
        assert!(Arc::ptr_eq(&intern_str("demo/pool_text/Roomy").0, &kept.0));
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

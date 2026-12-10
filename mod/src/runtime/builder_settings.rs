//! The recorded chain of one `Item$Properties` / `BlockBehaviour$Properties` builder (and of the
//! `Item` / `Block` built from it): its modelled settings and the `ResourceKey` its last `setId`
//! stored.
//!
//! Review15 F2: a row used to be a `BTreeMap<String, String>` (one ~540-byte B-tree node for any
//! non-empty map) cloned onto every object built from the builder, plus a separate
//! `property_builder_ids` row per builder and per object, about 1.5 KB per block or item at the
//! peak of a call. A row is now one shared [`Arc<BuilderSettings>`]: a sorted, exactly-sized
//! slice of settings plus the id. A constructor shares its builder's `Arc` instead of copying
//! it; a builder that changes after it built something copies its settings first
//! ([`Arc::make_mut`]), so the object keeps exactly what its constructor read, as the game's
//! constructor reads the builder once.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::runtime::Value;

/// Settings kept per builder. Builders in the wild set a handful; past this a new setting is
/// dropped rather than growing host state, and the call that set it is counted.
pub(crate) const MAX_BUILDER_PROPERTIES: usize = 16;

/// One builder table row (`StdHost::item_property_builders` / `block_property_builders`).
pub(crate) type BuilderRow = Arc<BuilderSettings>;

/// A builder's recorded settings and id. Compared by content.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BuilderSettings {
    /// `(setting, recorded text)`, sorted by setting name, at most [`MAX_BUILDER_PROPERTIES`].
    /// A boxed slice is exactly sized; builders set a few settings, so each insert reallocating
    /// costs nothing that matters. Setting names are mostly static (`stacksTo`), so they borrow;
    /// a component setting names its type's marker and owns its text.
    entries: Box<[(Cow<'static, str>, String)]>,
    /// The `ResourceKey` the builder's last non-null `setId` stored (MC 26.3: `putfield id`;
    /// `setId(null)` clears it). On an object's row: the key its constructor read. See
    /// `StdHost::item_property_builders` for what a future model must read here.
    id: Option<Value>,
}

impl BuilderSettings {
    /// The recorded text of `setting`.
    pub(crate) fn get(&self, setting: &str) -> Option<&String> {
        self.find(setting).ok().map(|index| &self.entries[index].1)
    }

    pub(crate) fn contains_key(&self, setting: &str) -> bool {
        self.find(setting).is_ok()
    }

    /// Every setting, in name order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &String)> {
        self.entries
            .iter()
            .map(|(setting, text)| (setting.as_ref(), text))
    }

    /// Record `setting` (replacing its earlier text). Past [`MAX_BUILDER_PROPERTIES`] distinct
    /// settings a new one is dropped and this answers `false`: the record no longer holds the
    /// builder's whole chain, so the caller counts the call.
    #[must_use]
    pub(crate) fn insert(&mut self, setting: Cow<'static, str>, text: String) -> bool {
        match self.find(&setting) {
            Ok(index) => self.entries[index].1 = text,
            Err(index) if self.entries.len() < MAX_BUILDER_PROPERTIES => {
                let mut entries = std::mem::take(&mut self.entries).into_vec();
                entries.insert(index, (setting, text));
                self.entries = entries.into_boxed_slice();
            }
            Err(_) => return false,
        }
        true
    }

    /// The key the last non-null `setId` stored.
    pub(crate) fn id(&self) -> Option<&Value> {
        self.id.as_ref()
    }

    pub(crate) fn set_id(&mut self, id: Option<Value>) {
        self.id = id;
    }

    /// The settings as a map, for the public record readers.
    pub(crate) fn to_map(&self) -> BTreeMap<String, String> {
        self.iter()
            .map(|(setting, text)| (setting.to_owned(), text.clone()))
            .collect()
    }

    /// What this record takes on the heap with its `Arc` (header, the struct, the slice and
    /// every owned text), for the resident bound (`heap.rs` `heap_bytes`). The id's own bytes
    /// are the caller's to add (`value_bytes`).
    pub(crate) fn heap_bytes(&self) -> usize {
        // `Arc`'s strong and weak counts precede the value.
        2 * std::mem::size_of::<usize>()
            + std::mem::size_of::<Self>()
            + std::mem::size_of_val(&*self.entries)
            + self
                .entries
                .iter()
                .map(|(setting, text)| {
                    let owned = match setting {
                        Cow::Borrowed(_) => 0,
                        Cow::Owned(text) => text.capacity(),
                    };
                    owned + text.capacity()
                })
                .sum::<usize>()
    }

    fn find(&self, setting: &str) -> Result<usize, usize> {
        self.entries
            .binary_search_by(|(name, _)| name.as_ref().cmp(setting))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_stay_sorted_bounded_and_shared_until_written() {
        let mut settings = BuilderSettings::default();
        assert!(settings.insert("stacksTo".into(), "16".into()));
        assert!(settings.insert("durability".into(), "32".into()));
        assert!(settings.insert("stacksTo".into(), "1".into()));
        assert_eq!(
            settings.iter().collect::<Vec<_>>(),
            [
                ("durability", &"32".to_owned()),
                ("stacksTo", &"1".to_owned())
            ]
        );
        let kept = (0..MAX_BUILDER_PROPERTIES)
            .map(|index| settings.insert(Cow::Owned(format!("extra{index:02}")), String::new()))
            .filter(|kept| *kept)
            .count();
        assert_eq!(
            kept,
            MAX_BUILDER_PROPERTIES - 2,
            "past the bound a new setting is refused"
        );
        assert_eq!(settings.iter().count(), MAX_BUILDER_PROPERTIES);
        assert!(settings.contains_key("stacksTo"));
        // A setting it already holds is still updated at the bound.
        assert!(settings.insert("stacksTo".into(), "2".into()));

        // Copy-on-write: the object keeps what its builder held when it was built.
        let mut builder: BuilderRow = Arc::new(settings);
        let object = Arc::clone(&builder);
        assert!(Arc::make_mut(&mut builder).insert("stacksTo".into(), "64".into()));
        assert_eq!(object.get("stacksTo").map(String::as_str), Some("2"));
        assert_eq!(builder.get("stacksTo").map(String::as_str), Some("64"));
    }
}

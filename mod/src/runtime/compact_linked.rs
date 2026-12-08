//! Compact post-resolve storage for dormant disk-backed [`crate::runtime::LinkedClassTable`]
//! classes and resources (Optimisation Pass 3, `docs/hotspot/optimisation-plan-3.md`).
//!
//! During resolve, [`crate::runtime::LinkedClassTable`] holds a `BTreeMap<Arc<str>, LinkedClass>`
//! with per-class [`crate::runtime::jar_classes::ClassSummary`] and `Arc<JarBytes>` handles so
//! whole-pack Mixin scans and supertype walks avoid re-parsing. Once resolve finishes and
//! HotSpot runs mod bytecode, ~99.75% of linked classes and resources are never read again,
//! yet those ~220k small heap allocations plus retained `pool_text` strings cost ~27 MiB
//! of live `malloc` and ~21 MiB of glibc arena slack at 200 mods.
//!
//! [`CompactLinkedClasses`] and [`CompactLinkedResources`] pack every disk-backed dormant
//! entry into one contiguous string buffer and one sorted flat slice (32 bytes/entry,
//! binary-searched by name) backed by a deduplicated table of rehomed [`JarSource`] handles.
//! Any entry read later is revived lazily from its [`FileSlice`] with the exact same
//! `JarSource` identity, modification-time, length, and CRC-32 checks as before.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use crate::runtime::jar_bytes::{FileSlice, JarBytes, JarSource};
use crate::runtime::jar_classes::JarClass;
use crate::runtime::{ClassFile, ResourceBytes};

const FLAG_DEFLATED: u8 = 1 << 0;
const FLAG_IN_MIXIN_CONFIG_JAR: u8 = 1 << 1;
const FLAG_DORMANT: u8 = 1 << 2;

const RES_FLAG_DEFLATED: u8 = 1 << 0;
const RES_FLAG_PREFIX_RESOURCE_BYTES: u8 = 1 << 1;
const RES_FLAG_INLINE: u8 = 1 << 2;

const PREFIX_JAR_RESOURCE: &str = "jar-resource/";
const PREFIX_RESOURCE_BYTES: &str = "resource-bytes/";

/// One disk-backed dormant linked class packed into 32 bytes.
#[derive(Clone, Copy)]
struct CompactClassEntry {
    offset: u64,
    name_start: u32,
    stored: u32,
    len: u32,
    crc32: u32,
    name_len: u16,
    source_idx: u16,
    flags: u8,
}

/// Flat sorted table of disk-backed dormant linked classes with lazy on-demand revival.
pub(crate) struct CompactLinkedClasses {
    names: Box<str>,
    sources: Box<[Arc<JarSource>]>,
    entries: Box<[CompactClassEntry]>,
    /// Slots materialized on first `get`/`slot` access (typically <0.3% of entries).
    /// Entries are insert-only while `&self` is borrowed and never moved in memory
    /// because each slot lives behind its own `Box<JarClass>`.
    revived: Mutex<HashMap<usize, Box<JarClass>>>,
}

impl fmt::Debug for CompactLinkedClasses {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let revived_len = self.revived.lock().map_or(0, |g| g.len());
        f.debug_struct("CompactLinkedClasses")
            .field("entries", &self.entries.len())
            .field("sources", &self.sources.len())
            .field("revived", &revived_len)
            .finish()
    }
}

impl Clone for CompactLinkedClasses {
    fn clone(&self) -> Self {
        let revived = {
            let guard = self.revived.lock().unwrap_or_else(|p| p.into_inner());
            let mut cloned = HashMap::with_capacity(guard.len());
            for (&idx, slot) in guard.iter() {
                cloned.insert(idx, Box::new((**slot).clone()));
            }
            Mutex::new(cloned)
        };
        Self {
            names: self.names.clone(),
            sources: self.sources.clone(),
            entries: self.entries.clone(),
            revived,
        }
    }
}

impl CompactLinkedClasses {
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    fn name_at(&self, entry: &CompactClassEntry) -> &str {
        let start = entry.name_start as usize;
        let end = start + entry.name_len as usize;
        &self.names[start..end]
    }

    #[inline]
    fn find(&self, name: &str) -> Option<usize> {
        self.entries
            .binary_search_by(|entry| self.name_at(entry).cmp(name))
            .ok()
    }

    pub(crate) fn contains_key(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    pub(crate) fn in_mixin_config_jar(&self, name: &str) -> Option<bool> {
        let idx = self.find(name)?;
        Some((self.entries[idx].flags & FLAG_IN_MIXIN_CONFIG_JAR) != 0)
    }

    pub(crate) fn mark_in_mixin_config_jar(&mut self, name: &str) -> bool {
        let Some(idx) = self.find(name) else {
            return false;
        };
        self.entries[idx].flags |= FLAG_IN_MIXIN_CONFIG_JAR;
        true
    }

    #[cfg(test)]
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| self.name_at(entry))
    }

    pub(crate) fn slot_at(&self, idx: usize) -> &JarClass {
        let mut guard = self.revived.lock().unwrap_or_else(|p| p.into_inner());
        let boxed = guard.entry(idx).or_insert_with(|| {
            let entry = &self.entries[idx];
            let slice = FileSlice::from_parts(
                Arc::clone(&self.sources[entry.source_idx as usize]),
                entry.offset,
                entry.stored,
                entry.len,
                entry.crc32,
                (entry.flags & FLAG_DEFLATED) != 0,
            );
            Box::new(JarClass::from_compact_slice(slice))
        });
        // SAFETY: `Box<JarClass>` owns a stable heap allocation that is never moved,
        // overwritten, or removed while `&self` is borrowed; entries are dropped only
        // in `&mut self` (`make_dormant`) or `Drop`.
        let ptr: *const JarClass = &**boxed;
        unsafe { &*ptr }
    }

    pub(crate) fn slot(&self, name: &str) -> Option<&JarClass> {
        let idx = self.find(name)?;
        Some(self.slot_at(idx))
    }

    pub(crate) fn get(
        &self,
        name: &str,
        caller: &'static std::panic::Location<'static>,
        on_revive: impl FnOnce(),
    ) -> Option<&ClassFile> {
        let idx = self.find(name)?;
        let dormant = (self.entries[idx].flags & FLAG_DORMANT) != 0;
        let slot = self.slot_at(idx);
        Some(slot.get_counting(caller, || {
            if dormant {
                on_revive();
            }
        }))
    }

    pub(crate) fn iter_slots(&self) -> impl Iterator<Item = (&str, &JarClass)> {
        self.entries
            .iter()
            .enumerate()
            .map(|(idx, entry)| (self.name_at(entry), self.slot_at(idx)))
    }

    pub(crate) fn entries_for_rehome(
        &self,
    ) -> impl Iterator<Item = (&str, FileSlice, bool, bool)> {
        self.entries.iter().map(|entry| {
            let slice = FileSlice::from_parts(
                Arc::clone(&self.sources[entry.source_idx as usize]),
                entry.offset,
                entry.stored,
                entry.len,
                entry.crc32,
                (entry.flags & FLAG_DEFLATED) != 0,
            );
            (
                self.name_at(entry),
                slice,
                (entry.flags & FLAG_IN_MIXIN_CONFIG_JAR) != 0,
                (entry.flags & FLAG_DORMANT) != 0,
            )
        })
    }

    pub(crate) fn make_dormant(&mut self) -> usize {
        self.revived
            .get_mut()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        for entry in &mut self.entries {
            entry.flags |= FLAG_DORMANT;
        }
        self.entries.len()
    }
}

/// Builder that packs sorted disk-backed dormant classes into a [`CompactLinkedClasses`].
#[derive(Default)]
pub(crate) struct CompactClassesBuilder {
    names: String,
    sources: Vec<Arc<JarSource>>,
    source_index: HashMap<usize, u16>,
    entries: Vec<CompactClassEntry>,
}

impl CompactClassesBuilder {
    pub(crate) fn with_capacity(class_count: usize) -> Self {
        Self {
            names: String::with_capacity(class_count.saturating_mul(48)),
            sources: Vec::new(),
            source_index: HashMap::new(),
            entries: Vec::with_capacity(class_count),
        }
    }

    /// Try to append `name` (must be strictly greater than any previously appended name).
    /// Returns `false` if any field overflows the compact layout so the caller keeps it in
    /// the fallback map.
    pub(crate) fn try_push(
        &mut self,
        name: &str,
        slice: &FileSlice,
        in_mixin_config_jar: bool,
        dormant: bool,
    ) -> bool {
        let Ok(name_start) = u32::try_from(self.names.len()) else {
            return false;
        };
        let Ok(name_len) = u16::try_from(name.len()) else {
            return false;
        };
        if name_start.checked_add(u32::from(name_len)).is_none() {
            return false;
        }
        let ptr_key = Arc::as_ptr(&slice.source) as usize;
        let source_idx = if let Some(&idx) = self.source_index.get(&ptr_key) {
            idx
        } else {
            let Ok(idx) = u16::try_from(self.sources.len()) else {
                return false;
            };
            self.sources.push(Arc::clone(&slice.source));
            self.source_index.insert(ptr_key, idx);
            idx
        };
        self.names.push_str(name);
        let mut flags = 0u8;
        if slice.deflated {
            flags |= FLAG_DEFLATED;
        }
        if in_mixin_config_jar {
            flags |= FLAG_IN_MIXIN_CONFIG_JAR;
        }
        if dormant {
            flags |= FLAG_DORMANT;
        }
        self.entries.push(CompactClassEntry {
            offset: slice.offset,
            name_start,
            stored: slice.stored,
            len: slice.len,
            crc32: slice.crc32,
            name_len,
            source_idx,
            flags,
        });
        true
    }

    pub(crate) fn finish(self) -> Option<CompactLinkedClasses> {
        if self.entries.is_empty() {
            return None;
        }
        let names = self.names.into_boxed_str();
        let mut entries = self.entries;
        let is_sorted = entries.windows(2).all(|w| {
            let a = &names[w[0].name_start as usize..w[0].name_start as usize + w[0].name_len as usize];
            let b = &names[w[1].name_start as usize..w[1].name_start as usize + w[1].name_len as usize];
            a < b
        });
        if !is_sorted {
            entries.sort_by(|a, b| {
                let sa = &names[a.name_start as usize..a.name_start as usize + a.name_len as usize];
                let sb = &names[b.name_start as usize..b.name_start as usize + b.name_len as usize];
                sa.cmp(sb)
            });
        }
        Some(CompactLinkedClasses {
            names,
            sources: self.sources.into_boxed_slice(),
            entries: entries.into_boxed_slice(),
            revived: Mutex::new(HashMap::new()),
        })
    }
}

/// One disk-backed linked resource packed into 32 bytes.
#[derive(Clone, Copy)]
struct CompactResourceEntry {
    offset: u64,
    marker_start: u32,
    stored: u32,
    len: u32,
    crc32: u32,
    marker_len: u16,
    source_idx: u16,
    flags: u8,
}

/// Flat sorted table of linked resources whose marker is either `jar-resource/<name>` or
/// `resource-bytes/<name>`. Disk-backed entries point into `sources` via [`FileSlice`] fields;
/// small inline entries (`RES_FLAG_INLINE`) point into one contiguous `inline_bytes` buffer.
/// Storing the full marker once in `markers` lets `resource_marker` return `&str` with zero
/// allocation while `name` is simply a fixed-offset sub-slice of the same bytes.
#[derive(Clone)]
pub(crate) struct CompactLinkedResources {
    markers: Box<str>,
    sources: Box<[Arc<JarSource>]>,
    inline_bytes: Box<[u8]>,
    entries: Box<[CompactResourceEntry]>,
}

pub(crate) enum CompactResourcePayload<'a> {
    File(FileSlice),
    Inline(&'a [u8]),
}

impl fmt::Debug for CompactLinkedResources {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompactLinkedResources")
            .field("entries", &self.entries.len())
            .field("sources", &self.sources.len())
            .field("inline_bytes", &self.inline_bytes.len())
            .finish()
    }
}

impl CompactLinkedResources {
    #[inline]
    fn marker_at(&self, entry: &CompactResourceEntry) -> &str {
        let start = entry.marker_start as usize;
        let end = start + entry.marker_len as usize;
        &self.markers[start..end]
    }

    #[inline]
    fn name_at(&self, entry: &CompactResourceEntry) -> &str {
        let prefix = if (entry.flags & RES_FLAG_PREFIX_RESOURCE_BYTES) != 0 {
            PREFIX_RESOURCE_BYTES.len()
        } else {
            PREFIX_JAR_RESOURCE.len()
        };
        let start = entry.marker_start as usize + prefix;
        let end = entry.marker_start as usize + entry.marker_len as usize;
        &self.markers[start..end]
    }

    #[inline]
    fn find(&self, name: &str) -> Option<usize> {
        self.entries
            .binary_search_by(|entry| self.name_at(entry).cmp(name))
            .ok()
    }

    pub(crate) fn contains_key(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    pub(crate) fn marker(&self, name: &str) -> Option<&str> {
        let idx = self.find(name)?;
        Some(self.marker_at(&self.entries[idx]))
    }

    pub(crate) fn payload(&self, name: &str) -> Option<ResourceBytes> {
        let idx = self.find(name)?;
        let entry = &self.entries[idx];
        if (entry.flags & RES_FLAG_INLINE) != 0 {
            let start = entry.offset as usize;
            let end = start + entry.len as usize;
            return Some(ResourceBytes::from(&self.inline_bytes[start..end]));
        }
        let slice = FileSlice::from_parts(
            Arc::clone(&self.sources[entry.source_idx as usize]),
            entry.offset,
            entry.stored,
            entry.len,
            entry.crc32,
            (entry.flags & RES_FLAG_DEFLATED) != 0,
        );
        Some(ResourceBytes::from_jar(JarBytes::from_file_slice(slice)))
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| self.name_at(entry))
    }

    pub(crate) fn entries_for_rehome(
        &self,
    ) -> impl Iterator<Item = (&str, &str, CompactResourcePayload<'_>)> {
        self.entries.iter().map(|entry| {
            let payload = if (entry.flags & RES_FLAG_INLINE) != 0 {
                let start = entry.offset as usize;
                let end = start + entry.len as usize;
                CompactResourcePayload::Inline(&self.inline_bytes[start..end])
            } else {
                let slice = FileSlice::from_parts(
                    Arc::clone(&self.sources[entry.source_idx as usize]),
                    entry.offset,
                    entry.stored,
                    entry.len,
                    entry.crc32,
                    (entry.flags & RES_FLAG_DEFLATED) != 0,
                );
                CompactResourcePayload::File(slice)
            };
            (self.name_at(entry), self.marker_at(entry), payload)
        })
    }
}

/// Builder that packs sorted disk-backed and small inline resources with standard markers
/// into a [`CompactLinkedResources`].
#[derive(Default)]
pub(crate) struct CompactResourcesBuilder {
    markers: String,
    sources: Vec<Arc<JarSource>>,
    source_index: HashMap<usize, u16>,
    inline_bytes: Vec<u8>,
    entries: Vec<CompactResourceEntry>,
}

impl CompactResourcesBuilder {
    pub(crate) fn with_capacity(count: usize) -> Self {
        Self {
            markers: String::with_capacity(count.saturating_mul(60)),
            sources: Vec::new(),
            source_index: HashMap::new(),
            inline_bytes: Vec::new(),
            entries: Vec::with_capacity(count),
        }
    }

    fn marker_prefix_flag(name: &str, marker: &str) -> Option<u8> {
        if marker.strip_prefix(PREFIX_JAR_RESOURCE) == Some(name) {
            Some(0)
        } else if marker.strip_prefix(PREFIX_RESOURCE_BYTES) == Some(name) {
            Some(RES_FLAG_PREFIX_RESOURCE_BYTES)
        } else {
            None
        }
    }

    pub(crate) fn try_push_file(
        &mut self,
        name: &str,
        marker: &str,
        slice: &FileSlice,
    ) -> bool {
        let Some(prefix_flag) = Self::marker_prefix_flag(name, marker) else {
            return false;
        };
        let Ok(marker_start) = u32::try_from(self.markers.len()) else {
            return false;
        };
        let Ok(marker_len) = u16::try_from(marker.len()) else {
            return false;
        };
        if marker_start.checked_add(u32::from(marker_len)).is_none() {
            return false;
        }
        let ptr_key = Arc::as_ptr(&slice.source) as usize;
        let source_idx = if let Some(&idx) = self.source_index.get(&ptr_key) {
            idx
        } else {
            let Ok(idx) = u16::try_from(self.sources.len()) else {
                return false;
            };
            self.sources.push(Arc::clone(&slice.source));
            self.source_index.insert(ptr_key, idx);
            idx
        };
        self.markers.push_str(marker);
        let mut flags = prefix_flag;
        if slice.deflated {
            flags |= RES_FLAG_DEFLATED;
        }
        self.entries.push(CompactResourceEntry {
            offset: slice.offset,
            marker_start,
            stored: slice.stored,
            len: slice.len,
            crc32: slice.crc32,
            marker_len,
            source_idx,
            flags,
        });
        true
    }

    pub(crate) fn try_push_inline(&mut self, name: &str, marker: &str, bytes: &[u8]) -> bool {
        let Some(prefix_flag) = Self::marker_prefix_flag(name, marker) else {
            return false;
        };
        let Ok(marker_start) = u32::try_from(self.markers.len()) else {
            return false;
        };
        let Ok(marker_len) = u16::try_from(marker.len()) else {
            return false;
        };
        if marker_start.checked_add(u32::from(marker_len)).is_none() {
            return false;
        }
        let Ok(offset) = u64::try_from(self.inline_bytes.len()) else {
            return false;
        };
        let Ok(len) = u32::try_from(bytes.len()) else {
            return false;
        };
        self.markers.push_str(marker);
        self.inline_bytes.extend_from_slice(bytes);
        self.entries.push(CompactResourceEntry {
            offset,
            marker_start,
            stored: 0,
            len,
            crc32: 0,
            marker_len,
            source_idx: 0,
            flags: prefix_flag | RES_FLAG_INLINE,
        });
        true
    }

    pub(crate) fn finish(self) -> Option<CompactLinkedResources> {
        if self.entries.is_empty() {
            return None;
        }
        let markers = self.markers.into_boxed_str();
        let mut entries = self.entries;
        let name_of = |e: &CompactResourceEntry| -> &str {
            let pfx = if (e.flags & RES_FLAG_PREFIX_RESOURCE_BYTES) != 0 {
                PREFIX_RESOURCE_BYTES.len()
            } else {
                PREFIX_JAR_RESOURCE.len()
            };
            &markers[e.marker_start as usize + pfx..e.marker_start as usize + e.marker_len as usize]
        };
        let is_sorted = entries.windows(2).all(|w| name_of(&w[0]) < name_of(&w[1]));
        if !is_sorted {
            entries.sort_by(|a, b| name_of(a).cmp(name_of(b)));
        }
        Some(CompactLinkedResources {
            markers,
            sources: self.sources.into_boxed_slice(),
            inline_bytes: self.inline_bytes.into_boxed_slice(),
            entries: entries.into_boxed_slice(),
        })
    }
}

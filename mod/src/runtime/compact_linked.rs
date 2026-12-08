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
use std::ptr::NonNull;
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

const DATA_FLAG_DEFLATED: u8 = 1 << 0;
const DATA_FLAG_INLINE: u8 = 1 << 1;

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
    /// Slots materialized on first `get`/`slot` access (typically <0.3% of entries),
    /// keyed by entry index.
    ///
    /// Each value is a `Box::into_raw` pointer this table owns. Nothing else holds it:
    /// the only other access is the `&JarClass` that [`Self::slot_at`] hands out. A
    /// pointer is freed exactly once, by [`Self::free_revived`], from `make_dormant`
    /// (`&mut self`) or `Drop`. Entries are never replaced or removed while `&self` is
    /// borrowed, so those references stay valid for as long as the borrow lasts.
    revived: Mutex<HashMap<usize, NonNull<JarClass>>>,
}

// SAFETY: `CompactLinkedClasses` owns every `NonNull` in `revived`. Each came from
// `Box::into_raw`, nothing else aliases it, and it is freed once, by `free_revived`.
// Sending the table moves that ownership, which is sound because `JarClass: Send`.
// Sharing the table hands out only `&JarClass` from `slot_at`, which is sound because
// `JarClass: Sync` (checked at compile time below). Map mutation happens only under the
// `Mutex` or through `&mut self`, so two threads never mutate the map at once.
unsafe impl Send for CompactLinkedClasses {}
// SAFETY: see the `Send` impl above.
unsafe impl Sync for CompactLinkedClasses {}

/// Fails to compile if `JarClass` stops being `Send + Sync`, which the impls above rely on.
const _: fn() = assert_jar_class_send_sync;
fn assert_jar_class_send_sync() {
    fn check<T: Send + Sync>() {}
    check::<JarClass>();
}

/// Box `class` and return an owning pointer to it. The caller must free it with
/// [`CompactLinkedClasses::free_revived`] (or `Box::from_raw`), exactly once.
fn into_owned_ptr(class: JarClass) -> NonNull<JarClass> {
    let raw = Box::into_raw(Box::new(class));
    // SAFETY: `Box::into_raw` never returns null.
    unsafe { NonNull::new_unchecked(raw) }
}

impl Drop for CompactLinkedClasses {
    fn drop(&mut self) {
        Self::free_revived(self.revived.get_mut().unwrap_or_else(|p| p.into_inner()));
    }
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
            for (&idx, &slot) in guard.iter() {
                // SAFETY: `slot` is a live box owned by `self.revived`. The lock we hold
                // keeps it from being freed while we read it.
                let copy = unsafe { slot.as_ref() }.clone();
                cloned.insert(idx, into_owned_ptr(copy));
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
        // Look up before inserting, so an entry that already exists is returned as it is
        // and never replaced. The lock is held through construction, so a second thread
        // reviving this index waits here and then finds the first thread's entry. The
        // insert below therefore never has a loser to free.
        let ptr = if let Some(&ptr) = guard.get(&idx) {
            ptr
        } else {
            let entry = &self.entries[idx];
            let slice = FileSlice::from_parts(
                Arc::clone(&self.sources[entry.source_idx as usize]),
                entry.offset,
                entry.stored,
                entry.len,
                entry.crc32,
                (entry.flags & FLAG_DEFLATED) != 0,
            );
            let fresh = into_owned_ptr(JarClass::from_compact_slice(slice));
            guard.insert(idx, fresh);
            fresh
        };
        // SAFETY: `ptr` is a live box that this table owns. It is freed only in
        // `free_revived`, which needs `&mut self` (`make_dormant`) or runs in `Drop`.
        // The returned reference borrows `&self`, so the box outlives it. The reference
        // is shared (`&JarClass`), and `JarClass: Sync` is checked at compile time.
        unsafe { ptr.as_ref() }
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

    pub(crate) fn entries_for_rehome(&self) -> impl Iterator<Item = (&str, FileSlice, bool, bool)> {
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
        Self::free_revived(self.revived.get_mut().unwrap_or_else(|p| p.into_inner()));
        for entry in &mut self.entries {
            entry.flags |= FLAG_DORMANT;
        }
        self.entries.len()
    }

    /// Free every revived slot and empty `revived`. It takes the map by `&mut`, so no
    /// `&JarClass` from [`Self::slot_at`] can still be alive. Each pointer is removed
    /// from the map as it is freed, so none is freed twice.
    fn free_revived(revived: &mut HashMap<usize, NonNull<JarClass>>) {
        for (_, ptr) in revived.drain() {
            // SAFETY: `ptr` came from `into_owned_ptr`, and `drain` removes it from the map,
            // so this is its only free. The `&mut` borrow means no reference to it exists.
            drop(unsafe { Box::from_raw(ptr.as_ptr()) });
        }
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
            let a =
                &names[w[0].name_start as usize..w[0].name_start as usize + w[0].name_len as usize];
            let b =
                &names[w[1].name_start as usize..w[1].name_start as usize + w[1].name_len as usize];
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

    pub(crate) fn try_push_file(&mut self, name: &str, marker: &str, slice: &FileSlice) -> bool {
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

/// One disk-backed or small inline `data/` resource packed into 32 bytes.
#[derive(Clone, Copy)]
struct CompactDataEntry {
    offset: u64,
    name_start: u32,
    stored: u32,
    len: u32,
    crc32: u32,
    name_len: u16,
    source_idx: u16,
    flags: u8,
}

/// Flat sorted table of a single jar's `data/` resources.
///
/// Mirrors [`CompactLinkedResources`] without marker prefixes so per-jar data-pack layers
/// (`LinkedClassTable::data_layers`) avoid tens of thousands of per-entry `BTreeMap` nodes,
/// heap `String`s, and `Arc<JarBytes>` allocations on large real packs.
#[derive(Clone)]
pub(crate) struct CompactDataResources {
    names: Box<str>,
    sources: Box<[Arc<JarSource>]>,
    inline_bytes: Box<[u8]>,
    entries: Box<[CompactDataEntry]>,
}

impl fmt::Debug for CompactDataResources {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompactDataResources")
            .field("entries", &self.entries.len())
            .field("sources", &self.sources.len())
            .field("inline_bytes", &self.inline_bytes.len())
            .finish()
    }
}

impl CompactDataResources {
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    fn name_at(&self, entry: &CompactDataEntry) -> &str {
        let start = entry.name_start as usize;
        let end = start + entry.name_len as usize;
        &self.names[start..end]
    }

    #[inline]
    pub(crate) fn name_at_idx(&self, idx: usize) -> &str {
        self.name_at(&self.entries[idx])
    }

    #[inline]
    pub(crate) fn payload_at_idx(&self, idx: usize) -> ResourceBytes {
        let entry = &self.entries[idx];
        if (entry.flags & DATA_FLAG_INLINE) != 0 {
            let start = entry.offset as usize;
            let end = start + entry.len as usize;
            return ResourceBytes::from(&self.inline_bytes[start..end]);
        }
        let slice = FileSlice::from_parts(
            Arc::clone(&self.sources[entry.source_idx as usize]),
            entry.offset,
            entry.stored,
            entry.len,
            entry.crc32,
            (entry.flags & DATA_FLAG_DEFLATED) != 0,
        );
        ResourceBytes::from_jar(JarBytes::from_file_slice(slice))
    }

    #[inline]
    fn find(&self, name: &str) -> Option<usize> {
        self.entries
            .binary_search_by(|entry| self.name_at(entry).cmp(name))
            .ok()
    }

    pub(crate) fn get(&self, name: &str) -> Option<ResourceBytes> {
        let idx = self.find(name)?;
        Some(self.payload_at_idx(idx))
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| self.name_at(entry))
    }

    pub(crate) fn entries_for_rehome(
        &self,
    ) -> impl Iterator<Item = (&str, CompactResourcePayload<'_>)> {
        self.entries.iter().map(|entry| {
            let payload = if (entry.flags & DATA_FLAG_INLINE) != 0 {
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
                    (entry.flags & DATA_FLAG_DEFLATED) != 0,
                );
                CompactResourcePayload::File(slice)
            };
            (self.name_at(entry), payload)
        })
    }
}

/// Builder that packs a single jar's sorted disk-backed and small inline `data/` resources
/// into a [`CompactDataResources`] with exact capacity to avoid heap-arena reallocation slack.
#[derive(Default)]
pub(crate) struct CompactDataResourcesBuilder {
    names: String,
    sources: Vec<Arc<JarSource>>,
    source_index: HashMap<usize, u16>,
    inline_bytes: Vec<u8>,
    entries: Vec<CompactDataEntry>,
}

impl CompactDataResourcesBuilder {
    pub(crate) fn with_exact_capacity(
        entry_count: usize,
        names_bytes: usize,
        inline_bytes: usize,
    ) -> Self {
        Self {
            names: String::with_capacity(names_bytes),
            sources: Vec::new(),
            source_index: HashMap::new(),
            inline_bytes: Vec::with_capacity(inline_bytes),
            entries: Vec::with_capacity(entry_count),
        }
    }

    pub(crate) fn try_push_file(&mut self, name: &str, slice: &FileSlice) -> bool {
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
        let flags = if slice.deflated {
            DATA_FLAG_DEFLATED
        } else {
            0
        };
        self.entries.push(CompactDataEntry {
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

    pub(crate) fn try_push_inline(&mut self, name: &str, bytes: &[u8]) -> bool {
        let Ok(name_start) = u32::try_from(self.names.len()) else {
            return false;
        };
        let Ok(name_len) = u16::try_from(name.len()) else {
            return false;
        };
        if name_start.checked_add(u32::from(name_len)).is_none() {
            return false;
        }
        let Ok(offset) = u64::try_from(self.inline_bytes.len()) else {
            return false;
        };
        let Ok(len) = u32::try_from(bytes.len()) else {
            return false;
        };
        self.names.push_str(name);
        self.inline_bytes.extend_from_slice(bytes);
        self.entries.push(CompactDataEntry {
            offset,
            name_start,
            stored: 0,
            len,
            crc32: 0,
            name_len,
            source_idx: 0,
            flags: DATA_FLAG_INLINE,
        });
        true
    }

    pub(crate) fn finish(self) -> Option<CompactDataResources> {
        if self.entries.is_empty() {
            return None;
        }
        let names = self.names.into_boxed_str();
        let mut entries = self.entries;
        let name_of = |e: &CompactDataEntry| -> &str {
            &names[e.name_start as usize..e.name_start as usize + e.name_len as usize]
        };
        let is_sorted = entries.windows(2).all(|w| name_of(&w[0]) < name_of(&w[1]));
        if !is_sorted {
            entries.sort_by(|a, b| name_of(a).cmp(name_of(b)));
        }
        Some(CompactDataResources {
            names,
            sources: self.sources.into_boxed_slice(),
            inline_bytes: self.inline_bytes.into_boxed_slice(),
            entries: entries.into_boxed_slice(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::jar_bytes::JarSource;

    /// A table of two disk-backed dormant classes, both on one real (tiny) file. Revival only
    /// stores the slice and never reads the file, so the file's contents do not matter.
    /// Returns the table and the file's path; the caller removes the file after the table
    /// is dropped, since the table holds the file open.
    fn two_class_table(tag: &str) -> (CompactLinkedClasses, std::path::PathBuf) {
        let path =
            std::env::temp_dir().join(format!("compact-linked-{tag}-{}", std::process::id()));
        std::fs::write(&path, b"unused").unwrap();
        let source = Arc::new(JarSource::open(&path).unwrap());
        let slice = FileSlice::from_parts(source, 0, 6, 6, 0, false);
        let mut builder = CompactClassesBuilder::with_capacity(2);
        assert!(builder.try_push("a/A", &slice, false, true));
        assert!(builder.try_push("b/B", &slice, false, true));
        (builder.finish().unwrap(), path)
    }

    fn addr(class: &JarClass) -> usize {
        class as *const JarClass as usize
    }

    #[test]
    fn concurrent_revival_of_one_index_hands_every_thread_the_same_slot() {
        let (table, path) = two_class_table("race");
        // Eight threads revive index 1 at once. Each gets back the address of the slot it was
        // handed, and every thread must see the same one.
        let addresses: Vec<usize> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| addr(table.slot_at(1))))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(
            addresses.iter().all(|&a| a == addresses[0]),
            "threads got different slots for one index: {addresses:?}"
        );
        assert_eq!(addr(table.slot_at(1)), addresses[0]);
        // Exactly one box was made for that index, so no loser's box was inserted and left
        // behind.
        assert_eq!(table.revived.lock().unwrap().len(), 1);
        drop(table);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn make_dormant_frees_slots_and_clone_gets_its_own() {
        let (mut table, path) = two_class_table("dormant");
        let first = addr(table.slot_at(0));
        let copy = table.clone();
        // The clone holds its own box, not the original's pointer.
        assert_eq!(copy.revived.lock().unwrap().len(), 1);
        assert_ne!(addr(copy.slot_at(0)), first);

        assert_eq!(table.make_dormant(), 2);
        assert!(table.revived.get_mut().unwrap().is_empty());
        // A slot read after `make_dormant` is revived again, into a fresh box.
        let _ = table.slot_at(0);
        assert_eq!(table.revived.get_mut().unwrap().len(), 1);

        drop(copy);
        drop(table);
        let _ = std::fs::remove_file(&path);
    }
}

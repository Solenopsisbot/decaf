//! Route IDs are positions among the M/F rows emitted with a particular shim jar.
//!
//! Plan #6: when caching is enabled (the default unless `DECAF_FACTS_CACHE=off`),
//! [`Facts::read`] compiles the text facts file once into a compact binary index
//! (`<cache>/facts/<sha256>.factsbin`) and mmaps it read-only. Warm launches skip
//! parsing the ~23 MiB text file and building the ~11 MiB in-memory route hash table;
//! command registration also checks the complete mapped index against its release pin.

use jni::signature::TypeSignature;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// One referenced member, borrowed from [`Facts`]'s compact interned store.
#[derive(Debug, Clone, Copy)]
pub struct MemberRef<'a> {
    pub field: bool,
    pub is_static: bool,
    pub owner: &'a str,
    pub name: &'a str,
    pub desc: &'a str,
    /// Stable ID of `desc` inside [`Facts`]'s string table (`0..facts.string_count()`).
    pub desc_id: u32,
}

const FLAG_FIELD: u8 = 1 << 0;
const FLAG_STATIC: u8 = 1 << 1;

const CLASS_NEEDS_ADAPTER: u8 = 1 << 0;
const CLASS_IS_ENUM: u8 = 1 << 1;
const CLASS_IS_INTERFACE: u8 = 1 << 2;

const HEADER_FLAG_FULL_SURFACE: u32 = 1 << 0;
const HEADER_FLAG_ROUTES_VALIDATED: u32 = 1 << 1;

const MAGIC: &[u8; 8] = b"DCFB0002";
const TRAILER: &[u8; 8] = b"DCFBEND2";
const HEADER_SIZE: usize = 88;
const MEMBER_RECORD_SIZE: usize = 16;
const CLASS_RECORD_SIZE: usize = 16;
const EMPTY_SLOT: u32 = u32::MAX;

const XXH64_PRIME1: u64 = 0x9E37_79B1_85EB_CA87;
const XXH64_PRIME2: u64 = 0xC2B2_AE3D_27D4_EB4F;
const XXH64_PRIME3: u64 = 0x1656_67B1_9E37_79F9;
const XXH64_PRIME4: u64 = 0x85EB_CA77_C2B2_AE63;
const XXH64_PRIME5: u64 = 0x27D4_EB2F_1656_67C5;

/// Streaming 64-bit XXH64 checksum (seed 0) for verifying cached `facts.bin` files
/// on open without adding any external crate dependency.
struct Xxh64 {
    total_len: u64,
    v1: u64,
    v2: u64,
    v3: u64,
    v4: u64,
    mem: [u8; 32],
    memsize: usize,
}

impl Xxh64 {
    #[inline]
    fn new() -> Self {
        Self {
            total_len: 0,
            v1: XXH64_PRIME1.wrapping_add(XXH64_PRIME2),
            v2: XXH64_PRIME2,
            v3: 0,
            v4: 0u64.wrapping_sub(XXH64_PRIME1),
            mem: [0; 32],
            memsize: 0,
        }
    }

    #[inline]
    fn round(acc: u64, input: u64) -> u64 {
        acc.wrapping_add(input.wrapping_mul(XXH64_PRIME2))
            .rotate_left(31)
            .wrapping_mul(XXH64_PRIME1)
    }

    #[inline]
    fn merge_round(acc: u64, val: u64) -> u64 {
        let val = Self::round(0, val);
        (acc ^ val)
            .wrapping_mul(XXH64_PRIME1)
            .wrapping_add(XXH64_PRIME4)
    }

    #[inline]
    fn stripe(&mut self, block: &[u8]) {
        self.v1 = Self::round(self.v1, read_u64(block, 0));
        self.v2 = Self::round(self.v2, read_u64(block, 8));
        self.v3 = Self::round(self.v3, read_u64(block, 16));
        self.v4 = Self::round(self.v4, read_u64(block, 24));
    }

    fn update(&mut self, mut input: &[u8]) {
        self.total_len = self.total_len.wrapping_add(input.len() as u64);
        if self.memsize + input.len() < 32 {
            self.mem[self.memsize..self.memsize + input.len()].copy_from_slice(input);
            self.memsize += input.len();
            return;
        }
        if self.memsize > 0 {
            let need = 32 - self.memsize;
            self.mem[self.memsize..32].copy_from_slice(&input[..need]);
            let block = self.mem;
            self.stripe(&block);
            self.memsize = 0;
            input = &input[need..];
        }
        let (chunks, rem) = input.as_chunks::<32>();
        for chunk in chunks {
            self.stripe(chunk);
        }
        if !rem.is_empty() {
            self.mem[..rem.len()].copy_from_slice(rem);
            self.memsize = rem.len();
        }
    }

    fn finish(self) -> u64 {
        let mut h = if self.total_len >= 32 {
            let mut h = self
                .v1
                .rotate_left(1)
                .wrapping_add(self.v2.rotate_left(7))
                .wrapping_add(self.v3.rotate_left(12))
                .wrapping_add(self.v4.rotate_left(18));
            h = Self::merge_round(h, self.v1);
            h = Self::merge_round(h, self.v2);
            h = Self::merge_round(h, self.v3);
            Self::merge_round(h, self.v4)
        } else {
            XXH64_PRIME5
        };
        h = h.wrapping_add(self.total_len);
        let mut p = 0;
        while p + 8 <= self.memsize {
            let k1 = Self::round(0, read_u64(&self.mem, p));
            h ^= k1;
            h = h
                .rotate_left(27)
                .wrapping_mul(XXH64_PRIME1)
                .wrapping_add(XXH64_PRIME4);
            p += 8;
        }
        if p + 4 <= self.memsize {
            h ^= u64::from(read_u32(&self.mem, p)).wrapping_mul(XXH64_PRIME1);
            h = h
                .rotate_left(23)
                .wrapping_mul(XXH64_PRIME2)
                .wrapping_add(XXH64_PRIME3);
            p += 4;
        }
        while p < self.memsize {
            h ^= u64::from(self.mem[p]).wrapping_mul(XXH64_PRIME5);
            h = h.rotate_left(11).wrapping_mul(XXH64_PRIME1);
            p += 1;
        }
        h ^= h >> 33;
        h = h.wrapping_mul(XXH64_PRIME2);
        h ^= h >> 29;
        h = h.wrapping_mul(XXH64_PRIME3);
        h ^ (h >> 32)
    }
}

/// Whole-file XXH64 checksum covering every byte except the 8-byte checksum slot at `16..24`.
fn facts_checksum(data: &[u8]) -> u64 {
    let mut h = Xxh64::new();
    h.update(&data[..16]);
    h.update(&data[24..]);
    h.finish()
}

#[derive(Debug, Clone, Copy)]
struct CompactMember {
    owner: u32,
    name: u32,
    desc: u32,
    flags: u8,
}

/// One shim class (owned form, used while parsing `facts.txt` and in unit tests).
#[derive(Debug, Clone, Default)]
pub struct Shim {
    pub needs_adapter: bool,
    pub is_enum: bool,
    /// Declared with `ACC_INTERFACE`: a method on it is an interface call.
    pub is_interface: bool,
    /// Enum constants in declaration order (real fields of the generated enum).
    pub constants: Vec<String>,
}

/// Borrowed view of one shim class inside [`Facts`].
#[derive(Debug, Clone, Copy)]
pub struct ShimRef<'a> {
    pub needs_adapter: bool,
    pub is_enum: bool,
    pub is_interface: bool,
    constants: EnumConsts<'a>,
}

impl<'a> ShimRef<'a> {
    pub fn constants(&self) -> EnumConsts<'a> {
        self.constants
    }
}

#[derive(Debug, Clone, Copy)]
pub enum EnumConsts<'a> {
    Owned(&'a [String]),
    Mapped {
        mapped: &'a MappedFacts,
        start: usize,
        end: usize,
    },
}

impl<'a> Iterator for EnumConsts<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Owned(slice) => {
                let (first, rest) = slice.split_first()?;
                *slice = rest;
                Some(first.as_str())
            }
            Self::Mapped { mapped, start, end } => {
                if *start >= *end {
                    return None;
                }
                let idx = *start;
                *start += 1;
                let str_id = mapped.try_enum_const_str_id(idx)?;
                mapped.try_string(str_id).ok()
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.len();
        (len, Some(len))
    }
}

impl ExactSizeIterator for EnumConsts<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Owned(slice) => slice.len(),
            Self::Mapped { start, end, .. } => end.saturating_sub(*start),
        }
    }
}

/// Open-fd file identity recorded when a `facts.bin` mapping is created so end-of-launch
/// verification can detect in-place overwrites or truncations via `fstat` on the open fd
/// without being disturbed by a concurrent temp+fsync+rename rebuild onto a new inode.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    dev: u64,
    ino: u64,
    len: u64,
    mtime_sec: i64,
    mtime_nsec: i64,
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
impl FileIdentity {
    fn of(file: &File) -> std::io::Result<Self> {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        Ok(Self {
            dev: meta.dev(),
            ino: meta.ino(),
            len: meta.len(),
            mtime_sec: meta.mtime(),
            mtime_nsec: meta.mtime_nsec(),
        })
    }
}

/// Read-only memory-mapped (on linux-gnu) or heap-buffered binary `facts.bin`.
///
/// On Linux, `PROT_READ | MAP_PRIVATE` shares clean file-backed pages with the kernel page cache
/// (it is **not** a snapshot; `MADV_DONTNEED` also causes subsequent reads to fault back from the
/// backing inode). Soundness and honesty therefore rely on three invariants:
///
/// 1. Every Decaf writer of `.factsbin` creates a temp file in the same directory, calls
///    `sync_all()`, and atomically `rename`s (`persist`) it into place — never writing in place.
///    A concurrent rebuild replaces the directory entry with a new inode while our open `file`
///    descriptor and mapping remain bound to the original, untouched inode.
/// 2. The backing `File` descriptor stays open for the lifetime of the mapping with its recorded
///    `(dev, ino, len, mtime)`. At the end of every launch/report, [`MappedFacts::verify_integrity`]
///    re-checks `fstat` on the open fd and re-hashes the mapped bytes with XXH64 (followed by
///    `MADV_DONTNEED`); any mismatch poisons the session (`bridge::POISONED_BY_FACTS`) so the run
///    is reported as `refused` and never as clean.
/// 3. External third-party truncation of Decaf's private cache file in place while a launch is
///    running can still deliver `SIGBUS` on a page fault (a loud crash, never a silent wrong
///    answer); protecting against hostile third-party in-place truncation of Decaf's own cache
///    directory is out of scope.
struct MmapBytes {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    file: File,
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    identity: FileIdentity,
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    ptr: *mut libc::c_void,
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    len: usize,
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    buf: Box<[u8]>,
}

// SAFETY: `MmapBytes` owns the `PROT_READ | MAP_PRIVATE` mapping and its backing `File` handle,
// only performs read-only accesses to the mapped bytes, and unmaps before closing the file in
// `Drop`. No Decaf code writes through the mapping or mutates the backing inode in place.
unsafe impl Send for MmapBytes {}
unsafe impl Sync for MmapBytes {}

impl MmapBytes {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    fn open(path: &Path) -> std::io::Result<Self> {
        use std::os::unix::io::AsRawFd;
        let file = File::open(path)?;
        let identity = FileIdentity::of(&file)?;
        let len = usize::try_from(identity.len)
            .map_err(|_| std::io::Error::other("facts.bin exceeds address space"))?;
        if len < HEADER_SIZE + TRAILER.len() {
            return Err(std::io::Error::other("facts.bin truncated"));
        }
        // SAFETY: `file` is open and readable and stays open in `Self` until after `munmap` in
        // `Drop`; `len > 0` matches the file's length from `fstat`. Clean `MAP_PRIVATE` pages
        // share the page cache (see type-level doc comment on temp+fsync+rename writers,
        // end-of-launch verification, and third-party in-place truncation SIGBUS).
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self {
            file,
            identity,
            ptr,
            len,
        })
    }

    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    fn open(path: &Path) -> std::io::Result<Self> {
        let buf = fs::read(path)?.into_boxed_slice();
        if buf.len() < HEADER_SIZE + TRAILER.len() {
            return Err(std::io::Error::other("facts.bin truncated"));
        }
        Ok(Self { buf })
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            // SAFETY: `ptr` was returned by `mmap` for `len` bytes and remains mapped until `Drop`.
            // All Decaf writers replace `.factsbin` via temp+fsync+rename rather than writing in
            // place; third-party in-place overwrites are detected at end-of-launch verification
            // (and third-party in-place truncation may SIGBUS, which is documented as out of scope).
            unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
        }
        #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
        {
            &self.buf
        }
    }

    /// Re-check the open fd's `(dev, ino, len, mtime)` against the identity recorded at open.
    ///
    /// Runs `fstat` on the retained open fd (never re-opening the path), so a concurrent atomic
    /// temp+fsync+rename rebuild onto a new inode leaves this identity unchanged while an
    /// in-place write or truncation of our mapped inode is detected cleanly before touching bytes.
    fn verify_identity(&self) -> Result<(), String> {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            let current =
                FileIdentity::of(&self.file).map_err(|e| format!("facts.bin fstat failed: {e}"))?;
            if current != self.identity {
                return Err(format!(
                    "facts.bin backing file identity changed (opened dev={} ino={} len={} mtime={}.{:09}, \
                     now dev={} ino={} len={} mtime={}.{:09})",
                    self.identity.dev,
                    self.identity.ino,
                    self.identity.len,
                    self.identity.mtime_sec,
                    self.identity.mtime_nsec,
                    current.dev,
                    current.ino,
                    current.len,
                    current.mtime_sec,
                    current.mtime_nsec,
                ));
            }
        }
        Ok(())
    }

    /// Release clean file-backed PTEs from process RSS after whole-file checksum verification
    /// so untouched pages of `facts.bin` stay out of RSS while remaining warm in kernel page cache.
    fn advise_dontneed(&self) {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            // SAFETY: `ptr` and `len` are a valid `PROT_READ | MAP_PRIVATE` file-backed mapping.
            // `MADV_DONTNEED` on clean file-backed pages only unmaps PTEs and faults them back
            // from the backing inode on future reads.
            unsafe {
                let _ = libc::madvise(self.ptr, self.len, libc::MADV_DONTNEED);
            }
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
impl Drop for MmapBytes {
    fn drop(&mut self) {
        // SAFETY: `ptr` and `len` came from the matching `mmap` call in `MmapBytes::open`, and
        // `Drop::drop` runs before `self.file` is dropped.
        unsafe {
            libc::munmap(self.ptr, self.len);
        }
    }
}

impl std::fmt::Debug for MmapBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MmapBytes")
            .field("len", &self.as_slice().len())
            .finish()
    }
}

#[derive(Debug)]
pub struct MappedFacts {
    bytes: MmapBytes,
    checksum: u64,
    checksum_verified: bool,
    flags: u32,
    digest_str_id: u32,
    string_bytes_len: usize,
    string_count: usize,
    member_count: usize,
    class_count: usize,
    enum_const_count: usize,
    mc_class_count: usize,
    hash_cap: usize,
    off_strings: usize,
    off_offsets: usize,
    off_members: usize,
    off_classes: usize,
    off_enum_consts: usize,
    off_mc_classes: usize,
    off_member_hash: usize,
}

#[inline]
fn read_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
}

#[inline]
fn read_u64(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes(buf[off..off + 8].try_into().unwrap())
}

impl MappedFacts {
    fn open(path: &Path) -> Result<Self, String> {
        let bytes = MmapBytes::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let data = bytes.as_slice();
        if data.len() < HEADER_SIZE + TRAILER.len() {
            return Err("facts.bin header truncated".into());
        }
        if &data[0..8] != MAGIC {
            return Err("facts.bin bad magic".into());
        }
        if &data[data.len() - TRAILER.len()..] != TRAILER {
            return Err("facts.bin bad trailer".into());
        }
        let expected_len = usize::try_from(read_u64(data, 8))
            .map_err(|_| "facts.bin length exceeds address space".to_owned())?;
        if expected_len != data.len() {
            return Err("facts.bin length mismatch".into());
        }
        // Verify the whole-file checksum before trusting any header field or flag
        // (including `HEADER_FLAG_ROUTES_VALIDATED`).
        let stored_checksum = read_u64(data, 16);
        if stored_checksum != facts_checksum(data) {
            return Err("facts.bin checksum mismatch".into());
        }
        // Re-check fd identity after hashing so an in-place write racing with `open` is rejected.
        bytes.verify_identity()?;
        let checksum_verified = true;
        let flags = read_u32(data, 24);
        let digest_str_id = read_u32(data, 28);
        let string_bytes_len = read_u32(data, 32) as usize;
        let string_count = read_u32(data, 36) as usize;
        let member_count = read_u32(data, 40) as usize;
        let class_count = read_u32(data, 44) as usize;
        let enum_const_count = read_u32(data, 48) as usize;
        let mc_class_count = read_u32(data, 52) as usize;
        let hash_cap = read_u32(data, 56) as usize;
        let off_strings = read_u32(data, 60) as usize;
        let off_offsets = read_u32(data, 64) as usize;
        let off_members = read_u32(data, 68) as usize;
        let off_classes = read_u32(data, 72) as usize;
        let off_enum_consts = read_u32(data, 76) as usize;
        let off_mc_classes = read_u32(data, 80) as usize;
        let off_member_hash = read_u32(data, 84) as usize;

        let check_span = |off: usize, len: usize| -> Result<(), String> {
            let end = off
                .checked_add(len)
                .ok_or_else(|| "facts.bin offset overflow".to_owned())?;
            if off < HEADER_SIZE || end > data.len() - TRAILER.len() {
                return Err("facts.bin section out of bounds".into());
            }
            Ok(())
        };
        check_span(off_strings, string_bytes_len)?;
        check_span(
            off_offsets,
            string_count
                .checked_add(1)
                .and_then(|n| n.checked_mul(4))
                .ok_or_else(|| "facts.bin offsets overflow".to_owned())?,
        )?;
        check_span(
            off_members,
            member_count
                .checked_mul(MEMBER_RECORD_SIZE)
                .ok_or_else(|| "facts.bin members overflow".to_owned())?,
        )?;
        check_span(
            off_classes,
            class_count
                .checked_mul(CLASS_RECORD_SIZE)
                .ok_or_else(|| "facts.bin classes overflow".to_owned())?,
        )?;
        check_span(
            off_enum_consts,
            enum_const_count
                .checked_mul(4)
                .ok_or_else(|| "facts.bin enum_consts overflow".to_owned())?,
        )?;
        check_span(
            off_mc_classes,
            mc_class_count
                .checked_mul(4)
                .ok_or_else(|| "facts.bin mc_classes overflow".to_owned())?,
        )?;
        if hash_cap != 0 && !hash_cap.is_power_of_two() {
            return Err("facts.bin hash_cap is not a power of two".into());
        }
        // Strict inequality guarantees at least one `EMPTY_SLOT` in a valid hash table.
        if member_count > 0 && hash_cap <= member_count {
            return Err("facts.bin hash_cap must exceed member_count".into());
        }
        check_span(
            off_member_hash,
            hash_cap
                .checked_mul(4)
                .ok_or_else(|| "facts.bin member_hash overflow".to_owned())?,
        )?;
        if digest_str_id != EMPTY_SLOT && (digest_str_id as usize) >= string_count {
            return Err("facts.bin digest_str_id out of bounds".into());
        }
        if read_u32(data, off_offsets) != 0
            || read_u32(data, off_offsets + string_count * 4) as usize != string_bytes_len
        {
            return Err("facts.bin invalid string offset sentinels".into());
        }

        let mapped = Self {
            bytes,
            checksum: stored_checksum,
            checksum_verified,
            flags,
            digest_str_id,
            string_bytes_len,
            string_count,
            member_count,
            class_count,
            enum_const_count,
            mc_class_count,
            hash_cap,
            off_strings,
            off_offsets,
            off_members,
            off_classes,
            off_enum_consts,
            off_mc_classes,
            off_member_hash,
        };
        // Validate digest UTF-8 if present (1 short string).
        if digest_str_id != EMPTY_SLOT {
            let _ = mapped.try_string(digest_str_id)?;
        }
        // Drop the page-table entries touched during the checksum scan so untouched pages
        // stay out of process RSS until needed.
        mapped.bytes.advise_dontneed();
        Ok(mapped)
    }

    /// End-of-launch integrity verification: re-check the retained fd's `(dev, ino, len, mtime)`
    /// via `fstat` and re-hash the mapped bytes with XXH64 against the checksum verified at open,
    /// then drop the touched PTEs with `MADV_DONTNEED`.
    pub fn verify_integrity(&self) -> Result<(), String> {
        // Check fd identity before touching mapped bytes so an in-place truncation fails cleanly
        // here rather than faulting with SIGBUS during the scan.
        self.bytes.verify_identity()?;
        let data = self.bytes.as_slice();
        let actual = facts_checksum(data);
        self.bytes.advise_dontneed();
        if actual != self.checksum {
            return Err(format!(
                "facts.bin checksum changed during launch (expected {:#018x}, got {:#018x})",
                self.checksum, actual
            ));
        }
        // Re-check fd identity after scanning to narrow any write racing with the end of the scan.
        self.bytes.verify_identity()?;
        Ok(())
    }

    #[inline]
    fn try_string(&self, id: u32) -> Result<&str, String> {
        let idx = id as usize;
        if idx >= self.string_count {
            return Err("facts.bin string id out of bounds".into());
        }
        let data = self.bytes.as_slice();
        let start = read_u32(data, self.off_offsets + idx * 4) as usize;
        let end = read_u32(data, self.off_offsets + (idx + 1) * 4) as usize;
        if start > end || end > self.string_bytes_len {
            return Err("facts.bin corrupted string offsets".into());
        }
        std::str::from_utf8(&data[self.off_strings + start..self.off_strings + end])
            .map_err(|_| "facts.bin non-UTF-8 string".into())
    }

    #[inline]
    fn try_member_raw(&self, index: usize) -> Option<CompactMember> {
        if index >= self.member_count {
            return None;
        }
        let data = self.bytes.as_slice();
        let base = self.off_members + index * MEMBER_RECORD_SIZE;
        Some(CompactMember {
            owner: read_u32(data, base),
            name: read_u32(data, base + 4),
            desc: read_u32(data, base + 8),
            flags: data[base + 12],
        })
    }

    #[inline]
    fn try_member(&self, index: usize) -> Option<MemberRef<'_>> {
        let m = self.try_member_raw(index)?;
        Some(MemberRef {
            field: m.flags & FLAG_FIELD != 0,
            is_static: m.flags & FLAG_STATIC != 0,
            owner: self.try_string(m.owner).ok()?,
            name: self.try_string(m.name).ok()?,
            desc: self.try_string(m.desc).ok()?,
            desc_id: m.desc,
        })
    }

    #[inline]
    fn try_class_record(&self, index: usize) -> Option<(u32, u32, u32, u8)> {
        if index >= self.class_count {
            return None;
        }
        let data = self.bytes.as_slice();
        let base = self.off_classes + index * CLASS_RECORD_SIZE;
        Some((
            read_u32(data, base),
            read_u32(data, base + 4),
            read_u32(data, base + 8),
            data[base + 12],
        ))
    }

    #[inline]
    fn try_enum_const_str_id(&self, index: usize) -> Option<u32> {
        if index >= self.enum_const_count {
            return None;
        }
        Some(read_u32(
            self.bytes.as_slice(),
            self.off_enum_consts + index * 4,
        ))
    }

    fn class_index(&self, name: &str) -> Option<usize> {
        let mut lo = 0usize;
        let mut hi = self.class_count;
        while lo < hi {
            let mid = lo + ((hi - lo) >> 1);
            let (name_id, _, _, _) = self.try_class_record(mid)?;
            match self.try_string(name_id).ok()?.cmp(name) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(mid),
            }
        }
        None
    }

    fn class(&self, name: &str) -> Option<ShimRef<'_>> {
        let idx = self.class_index(name)?;
        let (_, const_start, const_len, flags) = self.try_class_record(idx)?;
        let start = const_start as usize;
        let end = start.checked_add(const_len as usize)?;
        if end > self.enum_const_count {
            return None;
        }
        Some(ShimRef {
            needs_adapter: flags & CLASS_NEEDS_ADAPTER != 0,
            is_enum: flags & CLASS_IS_ENUM != 0,
            is_interface: flags & CLASS_IS_INTERFACE != 0,
            constants: EnumConsts::Mapped {
                mapped: self,
                start,
                end,
            },
        })
    }

    fn minecraft_classes(&self) -> Vec<&str> {
        let data = self.bytes.as_slice();
        let mut out = Vec::with_capacity(self.mc_class_count);
        for i in 0..self.mc_class_count {
            let cls_idx = read_u32(data, self.off_mc_classes + i * 4) as usize;
            if let Some((name_id, _, _, _)) = self.try_class_record(cls_idx)
                && let Ok(name) = self.try_string(name_id)
            {
                out.push(name);
            }
        }
        out
    }

    fn lookup_member(
        &self,
        field: bool,
        is_static: bool,
        owner: &str,
        name: &str,
        desc: &str,
    ) -> Option<u32> {
        if self.hash_cap == 0 {
            return None;
        }
        let kind_bits = (u8::from(field) * FLAG_FIELD) | (u8::from(is_static) * FLAG_STATIC);
        let mask = self.hash_cap - 1;
        let mut slot = (member_hash(kind_bits, owner, name, desc) as usize) & mask;
        let data = self.bytes.as_slice();
        // Bound the probe count to `hash_cap` as defence in depth so even a forged table
        // lacking an `EMPTY_SLOT` can never loop forever.
        for _ in 0..self.hash_cap {
            let id = read_u32(data, self.off_member_hash + slot * 4);
            if id == EMPTY_SLOT {
                return None;
            }
            if let Some(m) = self.try_member_raw(id as usize)
                && (m.flags & (FLAG_FIELD | FLAG_STATIC)) == kind_bits
                && self.try_string(m.owner).ok() == Some(owner)
                && self.try_string(m.name).ok() == Some(name)
                && self.try_string(m.desc).ok() == Some(desc)
            {
                return Some(id);
            }
            slot = (slot + 1) & mask;
        }
        None
    }

    fn full_surface_digest(&self) -> Option<&str> {
        if self.flags & HEADER_FLAG_FULL_SURFACE == 0 || self.digest_str_id == EMPTY_SLOT {
            return None;
        }
        self.try_string(self.digest_str_id).ok()
    }

    fn is_routes_validated(&self) -> bool {
        self.checksum_verified && (self.flags & HEADER_FLAG_ROUTES_VALIDATED != 0)
    }
}

#[derive(Debug, Default)]
struct OwnedFacts {
    strings: String,
    /// Byte offsets into `strings`: string `id` is `&strings[offsets[id]..offsets[id + 1]]`.
    offsets: Vec<u32>,
    members: Vec<CompactMember>,
    classes: HashMap<String, Shim>,
    full_surface_digest: Option<String>,
    routes_validated: bool,
}

/// Compact facts table, either memory-mapped from a cached binary `facts.bin` or owned in RAM.
#[derive(Debug)]
pub struct Facts(FactsRepr, bool);

#[derive(Debug)]
enum FactsRepr {
    Owned(OwnedFacts),
    Mapped(MappedFacts),
}

impl Default for Facts {
    fn default() -> Self {
        Self(FactsRepr::Owned(OwnedFacts::default()), false)
    }
}

const ACC_STATIC: u32 = 0x0008;
const ACC_INTERFACE: u32 = 0x0200;
const ACC_ABSTRACT: u32 = 0x0400;
const ACC_ENUM: u32 = 0x4000;

fn flags(text: &str) -> u32 {
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap_or(0)
}

#[inline]
fn member_hash(kind_bits: u8, owner: &str, name: &str, desc: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    h ^= u64::from(kind_bits);
    h = h.wrapping_mul(0x100000001b3);
    for part in [owner.as_bytes(), name.as_bytes(), desc.as_bytes()] {
        for &b in part {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^ (h >> 33)
}

/// Validate a member descriptor exactly as [`crate::bridge::routes`] requires so
/// a cached `facts.bin` is only written and marked validated when every row is
/// guaranteed valid.
pub(crate) fn validate_member_descriptor(
    field: bool,
    desc: &str,
) -> Result<(Vec<String>, String), String> {
    let (params, result) = if !field {
        if !desc.starts_with('(') {
            return Err(format!("invalid method descriptor {desc}"));
        }
        TypeSignature::from_str(desc).map_err(|e| e.to_string())?;
        split_method(desc)
    } else {
        TypeSignature::from_str(format!("(){desc}")).map_err(|e| e.to_string())?;
        (Vec::new(), desc.to_owned())
    };
    if result.is_empty() || params.iter().any(String::is_empty) {
        return Err(format!("invalid descriptor {desc}"));
    }
    Ok((params, result))
}

fn cache_dir() -> Option<PathBuf> {
    if std::env::var_os("DECAF_FACTS_CACHE").is_some_and(|v| v == "off") {
        return None;
    }
    if let Some(dir) = std::env::var_os("DECAF_CACHE_DIR") {
        let p = PathBuf::from(dir);
        if !p.as_os_str().is_empty() {
            return Some(p.join("facts"));
        }
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/decaf/hotspot/facts"))
}

fn hex_digest(digest: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Ephemeral open-addressed interning table used only while [`Facts::read`] parses `facts.txt`.
struct StringPool {
    strings: String,
    offsets: Vec<u32>,
    buckets: Vec<u32>,
}

impl StringPool {
    const EMPTY: u32 = u32::MAX;

    fn new() -> Self {
        let mut offsets = Vec::with_capacity(65_536);
        offsets.push(0);
        Self {
            strings: String::with_capacity(2 * 1024 * 1024),
            offsets,
            buckets: vec![Self::EMPTY; 1 << 16],
        }
    }

    #[inline]
    fn hash(s: &str) -> u64 {
        // 64-bit FNV-1a: fast, deterministic, zero dependencies.
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in s.as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^ (h >> 33)
    }

    #[inline]
    fn get(&self, id: u32) -> &str {
        let idx = id as usize;
        let start = self.offsets[idx] as usize;
        let end = self.offsets[idx + 1] as usize;
        &self.strings[start..end]
    }

    #[inline]
    fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    fn grow(&mut self) {
        let new_cap = self.buckets.len() * 2;
        let mask = new_cap - 1;
        let mut new_buckets = vec![Self::EMPTY; new_cap];
        for id in 0..self.len() as u32 {
            let mut slot = (Self::hash(self.get(id)) as usize) & mask;
            while new_buckets[slot] != Self::EMPTY {
                slot = (slot + 1) & mask;
            }
            new_buckets[slot] = id;
        }
        self.buckets = new_buckets;
    }

    fn intern(&mut self, s: &str) -> Result<u32, String> {
        if self.len() * 2 >= self.buckets.len() {
            self.grow();
        }
        let mask = self.buckets.len() - 1;
        let mut slot = (Self::hash(s) as usize) & mask;
        loop {
            let existing = self.buckets[slot];
            if existing == Self::EMPTY {
                let id = u32::try_from(self.len())
                    .map_err(|_| "facts string count exceeds u32".to_owned())?;
                if id == Self::EMPTY {
                    return Err("facts string count exceeds u32".to_owned());
                }
                self.strings.push_str(s);
                let end = u32::try_from(self.strings.len())
                    .map_err(|_| "facts string table exceeds 4 GiB".to_owned())?;
                self.offsets.push(end);
                self.buckets[slot] = id;
                return Ok(id);
            }
            if self.get(existing) == s {
                return Ok(existing);
            }
            slot = (slot + 1) & mask;
        }
    }

    fn into_compact(mut self) -> (String, Vec<u32>) {
        drop(self.buckets);
        self.strings.shrink_to_fit();
        self.offsets.shrink_to_fit();
        (self.strings, self.offsets)
    }
}

fn align8(n: usize) -> usize {
    (n + 7) & !7
}

fn write_binary_cache(
    dir: &Path,
    dest: &Path,
    pool: &mut StringPool,
    members: &[CompactMember],
    classes: &HashMap<String, Shim>,
    full_surface_digest: Option<&str>,
) -> Result<(), String> {
    // 1. Validate every distinct (field?, desc) pair before writing the cache.
    //    If any row fails validation, refuse to cache so Routes::from_facts reports
    //    the exact first failing row.
    if i32::try_from(members.len()).is_err() {
        return Err("member count exceeds i32".into());
    }
    let mut checked = vec![0u8; pool.len()];
    for m in members {
        let field = m.flags & FLAG_FIELD != 0;
        let bit = if field { 2u8 } else { 1u8 };
        let slot = &mut checked[m.desc as usize];
        if *slot & bit == 0 {
            validate_member_descriptor(field, pool.get(m.desc))?;
            *slot |= bit;
        }
    }

    // 2. Intern optional full-surface digest, sorted class names, and enum constants.
    let digest_str_id = match full_surface_digest {
        Some(d) => pool.intern(d)?,
        None => EMPTY_SLOT,
    };
    let mut sorted_classes: Vec<(&str, &Shim)> =
        classes.iter().map(|(k, v)| (k.as_str(), v)).collect();
    sorted_classes.sort_unstable_by_key(|(a, _)| *a);

    let mut bin_classes: Vec<(u32, u32, u32, u8)> = Vec::with_capacity(sorted_classes.len());
    let mut enum_consts: Vec<u32> = Vec::new();
    let mut mc_classes: Vec<u32> = Vec::new();
    for (idx, (name, shim)) in sorted_classes.into_iter().enumerate() {
        let name_id = pool.intern(name)?;
        let const_start = u32::try_from(enum_consts.len())
            .map_err(|_| "facts enum constant count exceeds u32".to_owned())?;
        for c in &shim.constants {
            enum_consts.push(pool.intern(c)?);
        }
        let const_len = u32::try_from(shim.constants.len())
            .map_err(|_| "facts enum constant count exceeds u32".to_owned())?;
        let mut cflags = 0u8;
        if shim.needs_adapter {
            cflags |= CLASS_NEEDS_ADAPTER;
        }
        if shim.is_enum {
            cflags |= CLASS_IS_ENUM;
        }
        if shim.is_interface {
            cflags |= CLASS_IS_INTERFACE;
        }
        bin_classes.push((name_id, const_start, const_len, cflags));
        if name.starts_with("net/minecraft/") {
            mc_classes.push(idx as u32);
        }
    }

    // 3. Build first-wins open-addressed member hash table (load factor <= 0.5).
    let hash_cap = if members.is_empty() {
        0usize
    } else {
        (members.len().saturating_mul(2))
            .next_power_of_two()
            .max(16)
    };
    let mut member_hash_table = vec![EMPTY_SLOT; hash_cap];
    if hash_cap > 0 {
        let mask = hash_cap - 1;
        for (id, m) in members.iter().enumerate() {
            let kind_bits = m.flags & (FLAG_FIELD | FLAG_STATIC);
            let owner = pool.get(m.owner);
            let name = pool.get(m.name);
            let desc = pool.get(m.desc);
            let mut slot = (member_hash(kind_bits, owner, name, desc) as usize) & mask;
            loop {
                let existing = member_hash_table[slot];
                if existing == EMPTY_SLOT {
                    member_hash_table[slot] = id as u32;
                    break;
                }
                let em = members[existing as usize];
                if (em.flags & (FLAG_FIELD | FLAG_STATIC)) == kind_bits
                    && em.owner == m.owner
                    && em.name == m.name
                    && em.desc == m.desc
                {
                    // Duplicate member: keep first row ID.
                    break;
                }
                slot = (slot + 1) & mask;
            }
        }
    }

    // 4. Compute 8-byte aligned section offsets.
    let string_bytes = pool.strings.as_bytes();
    let string_count = pool.len();
    let off_strings = HEADER_SIZE;
    let off_offsets = align8(off_strings + string_bytes.len());
    let off_members = align8(off_offsets + (string_count + 1) * 4);
    let off_classes = align8(off_members + members.len() * MEMBER_RECORD_SIZE);
    let off_enum_consts = align8(off_classes + bin_classes.len() * CLASS_RECORD_SIZE);
    let off_mc_classes = align8(off_enum_consts + enum_consts.len() * 4);
    let off_member_hash = align8(off_mc_classes + mc_classes.len() * 4);
    let end_hash = off_member_hash + hash_cap * 4;
    let total_len = end_hash + TRAILER.len();

    let to_u32 = |v: usize| -> Result<u32, String> {
        u32::try_from(v).map_err(|_| "facts.bin exceeds 4 GiB".to_owned())
    };
    let mut header_flags = HEADER_FLAG_ROUTES_VALIDATED;
    if full_surface_digest.is_some() {
        header_flags |= HEADER_FLAG_FULL_SURFACE;
    }

    let mut buf = Vec::with_capacity(total_len);
    buf.extend_from_slice(MAGIC);
    buf.extend_from_slice(&(total_len as u64).to_le_bytes());
    buf.extend_from_slice(&0u64.to_le_bytes()); // checksum placeholder at 16..24
    buf.extend_from_slice(&header_flags.to_le_bytes());
    buf.extend_from_slice(&digest_str_id.to_le_bytes());
    buf.extend_from_slice(&to_u32(string_bytes.len())?.to_le_bytes());
    buf.extend_from_slice(&to_u32(string_count)?.to_le_bytes());
    buf.extend_from_slice(&to_u32(members.len())?.to_le_bytes());
    buf.extend_from_slice(&to_u32(bin_classes.len())?.to_le_bytes());
    buf.extend_from_slice(&to_u32(enum_consts.len())?.to_le_bytes());
    buf.extend_from_slice(&to_u32(mc_classes.len())?.to_le_bytes());
    buf.extend_from_slice(&to_u32(hash_cap)?.to_le_bytes());
    buf.extend_from_slice(&to_u32(off_strings)?.to_le_bytes());
    buf.extend_from_slice(&to_u32(off_offsets)?.to_le_bytes());
    buf.extend_from_slice(&to_u32(off_members)?.to_le_bytes());
    buf.extend_from_slice(&to_u32(off_classes)?.to_le_bytes());
    buf.extend_from_slice(&to_u32(off_enum_consts)?.to_le_bytes());
    buf.extend_from_slice(&to_u32(off_mc_classes)?.to_le_bytes());
    buf.extend_from_slice(&to_u32(off_member_hash)?.to_le_bytes());
    debug_assert_eq!(buf.len(), HEADER_SIZE);

    buf.extend_from_slice(string_bytes);
    buf.resize(off_offsets, 0);
    for &off in &pool.offsets {
        buf.extend_from_slice(&off.to_le_bytes());
    }
    buf.resize(off_members, 0);
    for m in members {
        buf.extend_from_slice(&m.owner.to_le_bytes());
        buf.extend_from_slice(&m.name.to_le_bytes());
        buf.extend_from_slice(&m.desc.to_le_bytes());
        buf.extend_from_slice(&[m.flags, 0, 0, 0]);
    }
    buf.resize(off_classes, 0);
    for &(name_id, cstart, clen, cflags) in &bin_classes {
        buf.extend_from_slice(&name_id.to_le_bytes());
        buf.extend_from_slice(&cstart.to_le_bytes());
        buf.extend_from_slice(&clen.to_le_bytes());
        buf.extend_from_slice(&[cflags, 0, 0, 0]);
    }
    buf.resize(off_enum_consts, 0);
    for &cid in &enum_consts {
        buf.extend_from_slice(&cid.to_le_bytes());
    }
    buf.resize(off_mc_classes, 0);
    for &mc in &mc_classes {
        buf.extend_from_slice(&mc.to_le_bytes());
    }
    buf.resize(off_member_hash, 0);
    for &slot in &member_hash_table {
        buf.extend_from_slice(&slot.to_le_bytes());
    }
    buf.extend_from_slice(TRAILER);
    debug_assert_eq!(buf.len(), total_len);
    let checksum = facts_checksum(&buf);
    buf[16..24].copy_from_slice(&checksum.to_le_bytes());

    let mut stage = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    stage.write_all(&buf).map_err(|e| e.to_string())?;
    stage.as_file().sync_all().map_err(|e| e.to_string())?;
    stage.persist(dest).map_err(|e| e.error.to_string())?;
    Ok(())
}

/// Shim releases this runtime refuses to run, by the surface digest in their `facts.txt`
/// header, with the release and artifact they are.
///
/// `70d9b323f` predates `4cb0b2114`: its stubs call `Bridge.refuse` and
/// `Bridge.refuseConstructor` as returning `RuntimeException`, and the runtime's return
/// `decaf.rt.Refused`. So every refuse site throws `NoSuchMethodError` instead of counting.
/// Uncaught, that fails the stage; but a mod that catches `Throwable`, `Error` or
/// `LinkageError` swallows it, the bridge never records the refusal, and the launch can end
/// ran-clean on a call it never answered. A run on such a surface cannot be trusted, so every
/// launch path refuses it before the VM or the pack ([`Facts::stale_release`]). Regenerating
/// a release with `build.py --abi boxed` gives it a new digest (`fdcd7c055` for Fabric and
/// Servux; docs/hotspot/shims.md, "Pinned releases"). The digests are the `# decaf-shims 1`
/// headers of `decaf-hotspot-shims/70d9b323f/{fabric,servux,neoforge}.tgz` (r21 review F5).
pub const STALE_SURFACES: &[(&str, &str)] = &[
    (
        "a38186c5b7f1b00e3ddecb61dd7ab89ddba1a742c1daade72d90b2c68ef4a436",
        "Fabric shim release 70d9b323f",
    ),
    (
        "8ac2c32df81e63a3679abd9ed39280c7c182db2cf682417e79a884eeb63fcef9",
        "Servux shim release 70d9b323f",
    ),
    (
        "b8440b0423862e692c5784b8fa4811f7eeeaeee5658c04484d25a1314ba47b10",
        "NeoForge shim release 70d9b323f",
    ),
];

/// The stage a refused census names for a stale surface (`hotspot_parity.py` keeps it).
pub const STALE_SURFACE_STAGE: &str = "shims";

/// Why a launch on the stale `release` is refused.
pub fn stale_surface_reason(release: &str) -> String {
    format!(
        "stale {release}: its refuse sites throw NoSuchMethodError instead of \
         counting; regenerate it with build.py --abi boxed (docs/hotspot/shims.md, \
         \"Pinned releases\")"
    )
}

/// The stale release the facts file at `path` was generated as, if it is one. A file that
/// cannot be read is none: the launch reports that where it reads the facts itself.
pub fn stale_release_at(path: &str) -> Option<&'static str> {
    Facts::read(path).ok()?.stale_release()
}

// The fdcd7c055 text and its deterministic DCFB0002 projection. The surface
// header alone does not identify the M/F row order used by the generated stubs.
const COMMAND_SOURCE_SHA256: &str =
    "7a993f1f2cec769a375b863303b1d4bbc9a2f74b4fbbd9623bdfa9c7437fc7a8";
const COMMAND_INDEX_SHA256: &str =
    "35393004f2808995c0ceea925d5a2541ed7739cb5c7af05edd0d33b63af78ce8";

impl Facts {
    // A valid cache entry for another input can have the same header and a
    // valid internal checksum. Check the bytes of the mapping we will use.
    // On a mismatch, let the caller fall back to parsing the original text.
    fn cached_index(path: &Path, source: &str) -> Option<Self> {
        let mapped = MappedFacts::open(path).ok()?;
        let pinned = source == COMMAND_SOURCE_SHA256;
        if pinned
            && hex_digest(&Sha256::digest(mapped.bytes.as_slice()).into()) != COMMAND_INDEX_SHA256
        {
            return None;
        }
        Some(Self(FactsRepr::Mapped(mapped), pinned))
    }

    pub fn read(path: &str) -> Result<Self, String> {
        Self::read_with_cache(path, cache_dir())
    }

    fn read_with_cache(path: &str, cache: Option<PathBuf>) -> Result<Self, String> {
        let src = Path::new(path);
        let cache_entry = cache.and_then(|dir| {
            fs::create_dir_all(&dir).ok()?;
            let source = hex_digest(&crate::file_digest::cached(&dir, src).ok()?);
            let bin_path = dir.join(format!("{source}.factsbin"));
            Some((dir, bin_path, source))
        });
        if let Some((_, bin_path, source)) = &cache_entry
            && let Some(facts) = Self::cached_index(bin_path, source)
        {
            return Ok(facts);
        }

        // Hash the same lines we parse, including their original terminators.
        // Do not publish the result under a different snapshot's cache key.
        let mut hasher = Sha256::new();
        let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut pool = StringPool::new();
        let mut members = Vec::new();
        let mut classes = HashMap::new();
        let mut line = String::with_capacity(256);
        let mut first_line = true;
        let mut full_surface = false;
        let mut full_surface_digest: Option<String> = None;

        loop {
            line.clear();
            let n = reader
                .read_line(&mut line)
                .map_err(|e| format!("{path}: {e}"))?;
            if n == 0 {
                break;
            }
            hasher.update(line.as_bytes());
            let text = line.trim_end_matches(['\r', '\n']);
            if first_line {
                first_line = false;
                if let Some(rest) = text.strip_prefix("# decaf-shims 1 ") {
                    full_surface = true;
                    full_surface_digest = Some(rest.to_owned());
                }
            }
            let mut parts = text.split(' ');
            match parts.next() {
                Some("C") => {
                    let (Some(flag_text), Some(owner), Some(super_name)) =
                        (parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    let f = flags(flag_text);
                    classes.insert(
                        owner.to_owned(),
                        Shim {
                            needs_adapter: f & ACC_INTERFACE != 0
                                || (full_surface && f & ACC_ABSTRACT != 0),
                            is_interface: f & ACC_INTERFACE != 0,
                            is_enum: f & ACC_ENUM != 0 && super_name == "java/lang/Enum",
                            constants: Vec::new(),
                        },
                    );
                }
                Some(kind @ ("M" | "F")) => {
                    let (Some(flag_text), Some(owner), Some(name), Some(desc)) =
                        (parts.next(), parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    let mut member_flags = 0u8;
                    if kind == "F" {
                        member_flags |= FLAG_FIELD;
                    }
                    if flags(flag_text) & ACC_STATIC != 0 {
                        member_flags |= FLAG_STATIC;
                    }
                    let owner = pool.intern(owner)?;
                    let name = pool.intern(name)?;
                    let desc = pool.intern(desc)?;
                    members.push(CompactMember {
                        owner,
                        name,
                        desc,
                        flags: member_flags,
                    });
                }
                Some("E") => {
                    let (Some(owner), Some(constant)) = (parts.next(), parts.next()) else {
                        continue;
                    };
                    if let Some(shim) = classes.get_mut(owner) {
                        shim.constants.push(constant.to_owned());
                    }
                }
                _ => {}
            }
        }

        // Write and immediately mmap the binary cache so even cold launches drop the
        // ~8 MiB owned parse structures and ~11 MiB route hash table.
        let parsed = hex_digest(&hasher.finalize().into());
        if let Some((dir, bin_path, source)) = cache_entry
            && source == parsed
            && write_binary_cache(
                &dir,
                &bin_path,
                &mut pool,
                &members,
                &classes,
                full_surface_digest.as_deref(),
            )
            .is_ok()
            && let Some(facts) = Self::cached_index(&bin_path, &source)
        {
            return Ok(facts);
        }

        members.shrink_to_fit();
        classes.shrink_to_fit();
        let (strings, offsets) = pool.into_compact();
        Ok(Self(
            FactsRepr::Owned(OwnedFacts {
                strings,
                offsets,
                members,
                classes,
                full_surface_digest,
                routes_validated: false,
            }),
            parsed == COMMAND_SOURCE_SHA256,
        ))
    }

    #[inline]
    pub fn member_count(&self) -> usize {
        match &self.0 {
            FactsRepr::Owned(o) => o.members.len(),
            FactsRepr::Mapped(m) => m.member_count,
        }
    }

    #[inline]
    pub fn string_count(&self) -> usize {
        match &self.0 {
            FactsRepr::Owned(o) => o.offsets.len().saturating_sub(1),
            FactsRepr::Mapped(m) => m.string_count,
        }
    }

    #[inline]
    pub fn is_routes_validated(&self) -> bool {
        match &self.0 {
            FactsRepr::Owned(o) => o.routes_validated,
            FactsRepr::Mapped(m) => m.is_routes_validated(),
        }
    }

    #[inline]
    pub fn has_member_hash(&self) -> bool {
        matches!(&self.0, FactsRepr::Mapped(_))
    }

    /// Re-verify the mapped `facts.bin` cache's file identity (`fstat` on the retained open fd)
    /// and XXH64 checksum at end-of-launch/report time. Owned in-memory facts always succeed.
    pub fn verify_integrity(&self) -> Result<(), String> {
        match &self.0 {
            FactsRepr::Owned(_) => Ok(()),
            FactsRepr::Mapped(m) => m.verify_integrity(),
        }
    }

    #[inline]
    pub fn lookup_member(
        &self,
        field: bool,
        is_static: bool,
        owner: &str,
        name: &str,
        desc: &str,
    ) -> Option<u32> {
        match &self.0 {
            FactsRepr::Mapped(m) => m.lookup_member(field, is_static, owner, name, desc),
            FactsRepr::Owned(_) => None,
        }
    }

    pub(crate) fn pinned_fabric_surface(&self) -> bool {
        self.1
            && self.full_surface_digest()
                == Some("c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd")
    }

    pub fn full_surface_digest(&self) -> Option<&str> {
        match &self.0 {
            FactsRepr::Owned(o) => o.full_surface_digest.as_deref(),
            FactsRepr::Mapped(m) => m.full_surface_digest(),
        }
    }

    /// The stale release these facts were generated as, if they are one ([`STALE_SURFACES`]).
    pub fn stale_release(&self) -> Option<&'static str> {
        let digest = self.full_surface_digest()?;
        STALE_SURFACES
            .iter()
            .find(|&&(stale, _)| stale == digest)
            .map(|&(_, release)| release)
    }

    pub fn class(&self, name: &str) -> Option<ShimRef<'_>> {
        match &self.0 {
            FactsRepr::Owned(o) => o.classes.get(name).map(|s| ShimRef {
                needs_adapter: s.needs_adapter,
                is_enum: s.is_enum,
                is_interface: s.is_interface,
                constants: EnumConsts::Owned(&s.constants),
            }),
            FactsRepr::Mapped(m) => m.class(name),
        }
    }

    pub fn contains_class(&self, name: &str) -> bool {
        match &self.0 {
            FactsRepr::Owned(o) => o.classes.contains_key(name),
            FactsRepr::Mapped(m) => m.class_index(name).is_some(),
        }
    }

    pub fn minecraft_classes(&self) -> Vec<&str> {
        match &self.0 {
            FactsRepr::Owned(o) => o
                .classes
                .keys()
                .filter(|name| name.starts_with("net/minecraft/"))
                .map(String::as_str)
                .collect(),
            FactsRepr::Mapped(m) => m.minecraft_classes(),
        }
    }

    /// Insert one shim class directly (for in-memory benchmarks and tests).
    #[allow(dead_code, reason = "used by bridge::bench and tests")]
    pub fn insert_class(&mut self, name: impl Into<String>, shim: Shim) {
        self.1 = false;
        match &mut self.0 {
            FactsRepr::Owned(o) => {
                o.classes.insert(name.into(), shim);
            }
            FactsRepr::Mapped(_) => panic!("cannot mutate a memory-mapped Facts table"),
        }
    }

    /// Set the full-surface digest directly (for in-memory bridge tests).
    #[allow(dead_code, reason = "used by bridge::bench and tests")]
    pub fn set_full_surface_digest(&mut self, digest: impl Into<String>) {
        self.1 = false;
        match &mut self.0 {
            FactsRepr::Owned(o) => {
                o.full_surface_digest = Some(digest.into());
            }
            FactsRepr::Mapped(_) => panic!("cannot mutate a memory-mapped Facts table"),
        }
    }

    /// Open a binary `facts.bin` directly (for adversarial unit tests).
    #[cfg(test)]
    pub(crate) fn open_binary_for_test(path: &Path) -> Result<Self, String> {
        MappedFacts::open(path).map(|m| Self(FactsRepr::Mapped(m), false))
    }

    /// Re-sign a mutated `facts.bin` buffer's XXH64 checksum (for defence-in-depth tests).
    #[cfg(test)]
    pub(crate) fn resign_binary_for_test(buf: &mut [u8]) {
        let checksum = facts_checksum(buf);
        buf[16..24].copy_from_slice(&checksum.to_le_bytes());
    }

    #[inline]
    pub fn try_member(&self, index: usize) -> Option<MemberRef<'_>> {
        match &self.0 {
            FactsRepr::Owned(o) => {
                let m = *o.members.get(index)?;
                let get = |id: u32| -> Option<&str> {
                    let idx = id as usize;
                    let start = *o.offsets.get(idx)? as usize;
                    let end = *o.offsets.get(idx + 1)? as usize;
                    o.strings.get(start..end)
                };
                Some(MemberRef {
                    field: m.flags & FLAG_FIELD != 0,
                    is_static: m.flags & FLAG_STATIC != 0,
                    owner: get(m.owner)?,
                    name: get(m.name)?,
                    desc: get(m.desc)?,
                    desc_id: m.desc,
                })
            }
            FactsRepr::Mapped(m) => m.try_member(index),
        }
    }

    #[cfg(test)]
    pub fn members(&self) -> impl Iterator<Item = MemberRef<'_>> + '_ {
        (0..self.member_count()).filter_map(|i| self.try_member(i))
    }

    /// Append one member row directly (for unit tests constructing small in-memory tables).
    #[cfg(test)]
    pub fn push_member(
        &mut self,
        field: bool,
        is_static: bool,
        owner: &str,
        name: &str,
        desc: &str,
    ) {
        let FactsRepr::Owned(o) = &mut self.0 else {
            panic!("cannot push_member on a memory-mapped Facts table");
        };
        let mut push_str = |s: &str| -> u32 {
            if o.offsets.is_empty() {
                o.offsets.push(0);
            }
            let id = (o.offsets.len() - 1) as u32;
            o.strings.push_str(s);
            o.offsets
                .push(u32::try_from(o.strings.len()).expect("facts string table overflow"));
            id
        };
        let owner = push_str(owner);
        let name = push_str(name);
        let desc = push_str(desc);
        let mut member_flags = 0u8;
        if field {
            member_flags |= FLAG_FIELD;
        }
        if is_static {
            member_flags |= FLAG_STATIC;
        }
        o.members.push(CompactMember {
            owner,
            name,
            desc,
            flags: member_flags,
        });
    }
}

/// A method descriptor's parameter types and return type, as descriptor strings.
pub fn split_method(desc: &str) -> (Vec<String>, String) {
    let bytes = desc.as_bytes();
    let mut at = 1;
    let mut params = Vec::new();
    while at < bytes.len() && bytes[at] != b')' {
        let start = at;
        while bytes[at] == b'[' {
            at += 1;
        }
        if bytes[at] == b'L' {
            while bytes[at] != b';' {
                at += 1;
            }
        }
        at += 1;
        params.push(desc[start..at].to_owned());
    }
    (params, desc[at + 1..].to_owned())
}

#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// While held, [`Facts::read`] caches under `<dir>/facts` rather than the shared
/// `~/.cache/decaf/hotspot/facts`, and `DECAF_FACTS_CACHE` is unset. Holds [`ENV_LOCK`];
/// restores both variables on drop. For tests that read facts files they wrote themselves, so
/// no other test's cache entries can answer for them.
#[cfg(test)]
pub(crate) struct PrivateFactsCache {
    _env: std::sync::MutexGuard<'static, ()>,
    cache_dir: Option<std::ffi::OsString>,
    facts_cache: Option<std::ffi::OsString>,
}

#[cfg(test)]
impl PrivateFactsCache {
    pub(crate) fn under(dir: &Path) -> Self {
        // A test that panicked while holding the lock leaves nothing half-set (drop restores).
        let env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let held = Self {
            _env: env,
            cache_dir: std::env::var_os("DECAF_CACHE_DIR"),
            facts_cache: std::env::var_os("DECAF_FACTS_CACHE"),
        };
        // SAFETY: serialized by `ENV_LOCK` across the tests that set these variables.
        unsafe {
            std::env::remove_var("DECAF_FACTS_CACHE");
            std::env::set_var("DECAF_CACHE_DIR", dir);
        }
        held
    }
}

#[cfg(test)]
impl Drop for PrivateFactsCache {
    fn drop(&mut self) {
        // SAFETY: still serialized by the held `ENV_LOCK` guard (dropped after this body).
        unsafe {
            match self.cache_dir.take() {
                Some(v) => std::env::set_var("DECAF_CACHE_DIR", v),
                None => std::env::remove_var("DECAF_CACHE_DIR"),
            }
            if let Some(v) = self.facts_cache.take() {
                std::env::set_var("DECAF_FACTS_CACHE", v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_descriptors() {
        let (p, r) = split_method("(I[JLjava/lang/String;[[Lx/Y;Z)Lx/Z;");
        assert_eq!(p, ["I", "[J", "Ljava/lang/String;", "[[Lx/Y;", "Z"]);
        assert_eq!(r, "Lx/Z;");
    }

    #[test]
    fn unrelated_index_cannot_supply_command_facts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("other.txt");
        let text = concat!(
            "# decaf-shims 1 c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd\n",
            "C 0x0001 pkg/Other java/lang/Object\n",
            "M 0x0001 pkg/Other read ()I\n",
        );
        fs::write(&path, text).unwrap();
        let cache = dir.path().join("cache");
        let other = Facts::read_with_cache(path.to_str().unwrap(), Some(cache.clone())).unwrap();
        assert!(matches!(other.0, FactsRepr::Mapped(_)));
        assert!(!other.pinned_fabric_surface());
        let digest = hex_digest(&Sha256::digest(text.as_bytes()).into());
        let index = cache.join(format!("{digest}.factsbin"));
        assert!(Facts::cached_index(&index, &digest).is_some());
        assert!(Facts::cached_index(&index, COMMAND_SOURCE_SHA256).is_none());
    }

    #[test]
    #[ignore = "requires the pinned fdcd7c055 Fabric DECAF_MODMETA_SHIMS"]
    fn command_facts_preserve_field_order_with_and_without_cache() {
        let path =
            PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap()).join("facts.txt");
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        for setting in [None, Some(cache.clone()), Some(cache)] {
            let mapped = setting.is_some();
            let facts = Facts::read_with_cache(path.to_str().unwrap(), setting).unwrap();
            assert_eq!(matches!(facts.0, FactsRepr::Mapped(_)), mapped);
            assert!(facts.pinned_fabric_surface());
            for (id, name) in [
                (63954, "LEVEL_GAMEMASTERS"),
                (63955, "LEVEL_ADMINS"),
                (63956, "LEVEL_OWNERS"),
            ] {
                let row = facts.try_member(id).unwrap();
                assert!(row.field && row.is_static);
                assert_eq!(row.owner, "net/minecraft/commands/Commands");
                assert_eq!(row.name, name);
                assert_eq!(
                    row.desc,
                    "Lnet/minecraft/server/permissions/PermissionCheck;"
                );
            }
        }
    }

    #[test]
    fn compact_pool_deduplicates_strings() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("facts.txt");
        std::fs::write(
            &file,
            "# decaf-shims 1 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n\
             C 0x0001 pkg/Foo java/lang/Object\n\
             M 0x0001 pkg/Foo bar ()V\n\
             M 0x0009 pkg/Foo baz ()V\n\
             F 0x0009 pkg/Foo bar I\n",
        )
        .unwrap();
        // SAFETY: serialized by `ENV_LOCK` across facts unit tests.
        unsafe { std::env::set_var("DECAF_FACTS_CACHE", "off") };
        let facts = Facts::read(file.to_str().unwrap()).unwrap();
        unsafe { std::env::remove_var("DECAF_FACTS_CACHE") };
        assert_eq!(facts.member_count(), 3);
        // Unique strings across all 3 rows: "pkg/Foo", "bar", "()V", "baz", "I" => 5.
        assert_eq!(facts.string_count(), 5);
        assert_eq!(
            facts.try_member(0).unwrap().desc_id,
            facts.try_member(1).unwrap().desc_id
        );
        assert_eq!(facts.try_member(2).unwrap().owner, "pkg/Foo");
        let m2 = facts.try_member(2).unwrap();
        assert!(m2.field && m2.is_static);
    }

    #[test]
    fn binary_cache_round_trip_corruption_fallback_and_invalid_descriptor() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let file = dir.path().join("facts.txt");
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        std::fs::write(
            &file,
            format!(
                "# decaf-shims 1 {digest}\n\
                 C 0x0401 net/minecraft/world/Item java/lang/Object\n\
                 C 0x0201 net/minecraft/core/Registry java/lang/Object\n\
                 C 0x4011 net/fabricmc/api/EnvType java/lang/Enum\n\
                 E net/fabricmc/api/EnvType CLIENT\n\
                 E net/fabricmc/api/EnvType SERVER\n\
                 M 0x0001 net/minecraft/world/Item use ()V\n\
                 M 0x0001 net/minecraft/world/Item use ()V\n\
                 M 0x0009 net/minecraft/world/Item of (I)Lnet/minecraft/world/Item;\n\
                 F 0x0009 net/minecraft/world/Item AIR Lnet/minecraft/world/Item;\n"
            ),
        )
        .unwrap();

        unsafe {
            std::env::remove_var("DECAF_FACTS_CACHE");
            std::env::set_var("DECAF_CACHE_DIR", &cache);
        }

        // First read writes and mmaps the binary cache.
        let first = Facts::read(file.to_str().unwrap()).unwrap();
        assert!(first.has_member_hash());
        assert!(first.is_routes_validated());
        assert_eq!(first.full_surface_digest(), Some(digest));
        assert_eq!(first.member_count(), 4);
        // Duplicate member resolves to first row ID (0, not 1).
        assert_eq!(
            first.lookup_member(false, false, "net/minecraft/world/Item", "use", "()V"),
            Some(0)
        );
        assert_eq!(
            first.lookup_member(
                false,
                true,
                "net/minecraft/world/Item",
                "of",
                "(I)Lnet/minecraft/world/Item;"
            ),
            Some(2)
        );
        assert_eq!(
            first.lookup_member(
                true,
                true,
                "net/minecraft/world/Item",
                "AIR",
                "Lnet/minecraft/world/Item;"
            ),
            Some(3)
        );
        assert_eq!(
            first.lookup_member(false, false, "net/minecraft/world/Item", "missing", "()V"),
            None
        );
        let item = first.class("net/minecraft/world/Item").unwrap();
        assert!(item.needs_adapter && !item.is_interface && !item.is_enum);
        let reg = first.class("net/minecraft/core/Registry").unwrap();
        assert!(reg.needs_adapter && reg.is_interface);
        let env = first.class("net/fabricmc/api/EnvType").unwrap();
        assert!(env.is_enum);
        assert_eq!(
            env.constants().collect::<Vec<_>>(),
            vec!["CLIENT", "SERVER"]
        );
        let mut mc = first.minecraft_classes();
        mc.sort_unstable();
        assert_eq!(
            mc,
            vec!["net/minecraft/core/Registry", "net/minecraft/world/Item"]
        );

        // Second read hits the cached facts.bin directly.
        let second = Facts::read(file.to_str().unwrap()).unwrap();
        assert!(second.has_member_hash());
        assert_eq!(second.try_member(3).unwrap().name, "AIR");
        assert!(first.verify_integrity().is_ok());
        assert!(second.verify_integrity().is_ok());

        // Replace the cached .factsbin atomically (temp+fsync+rename) with corrupt bytes:
        // live mappings stay intact on their original inode, and a new Facts::read recovers.
        let bin_file = fs::read_dir(cache.join("facts"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "factsbin"))
            .expect("cached factsbin file");
        atomic_replace_file(&bin_file, b"CORRUPT");
        assert!(first.verify_integrity().is_ok());
        assert!(second.verify_integrity().is_ok());
        let recovered = Facts::read(file.to_str().unwrap()).unwrap();
        assert!(recovered.has_member_hash());
        assert_eq!(recovered.member_count(), 4);
        assert!(recovered.verify_integrity().is_ok());

        // Malformed descriptor: must NOT be marked validated or cached as valid.
        let bad_file = dir.path().join("bad-facts.txt");
        fs::write(&bad_file, "M 0x0001 probe/Owner bad I\n").unwrap();
        let bad = Facts::read(bad_file.to_str().unwrap()).unwrap();
        assert!(!bad.is_routes_validated());
        assert!(!bad.has_member_hash());

        unsafe { std::env::remove_var("DECAF_CACHE_DIR") };
    }

    /// Replace `dest` atomically via temp file in the same directory + `sync_all` + `persist`,
    /// obeying the `facts.bin` writer contract (never writing in place over a mapped inode).
    fn atomic_replace_file(dest: &Path, bytes: &[u8]) {
        let dir = dest.parent().expect("dest parent dir");
        let mut stage = tempfile::NamedTempFile::new_in(dir).unwrap();
        stage.write_all(bytes).unwrap();
        stage.as_file().sync_all().unwrap();
        stage.persist(dest).unwrap();
    }

    #[test]
    fn xxh64_matches_reference_vectors_and_streaming_splits() {
        let hash = |bytes: &[u8]| {
            let mut h = Xxh64::new();
            h.update(bytes);
            h.finish()
        };
        // Official XXH64 seed-0 reference vector for empty input.
        assert_eq!(hash(b""), 0xef46_db37_51d8_e999);
        // Streaming splits must match single-shot hashing for all lengths across 32-byte stripes.
        let sample: Vec<u8> = (0..137u8)
            .map(|i| i.wrapping_mul(37).wrapping_add(11))
            .collect();
        let whole = hash(&sample);
        for split in [0, 1, 7, 15, 16, 24, 31, 32, 33, 64, 100, 136, 137] {
            let mut h = Xxh64::new();
            h.update(&sample[..split]);
            h.update(&sample[split..]);
            assert_eq!(h.finish(), whole, "mismatch at split {split}");
        }
        // Flipping any byte changes the checksum.
        for pos in [0, 1, 15, 31, 32, 63, 136] {
            let mut flipped = sample.clone();
            flipped[pos] ^= 1;
            assert_ne!(hash(&flipped), whole, "bit flip undetected at {pos}");
        }
    }

    fn resign_facts_bin(buf: &mut [u8]) {
        let checksum = facts_checksum(buf);
        buf[16..24].copy_from_slice(&checksum.to_le_bytes());
    }

    /// Blocking #2: all four adversarial `facts.bin` corruption modes must fall back cleanly
    /// to `facts.txt` via the whole-file checksum, and defence-in-depth invariants must also
    /// prevent hangs or panics even if a crafted binary carries a matching checksum.
    #[test]
    fn adversarial_corrupted_facts_bin_falls_back_cleanly() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let file = dir.path().join("facts.txt");
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        fs::write(
            &file,
            format!(
                "# decaf-shims 1 {digest}\n\
                 C 0x0001 net/minecraft/world/Item java/lang/Object\n\
                 C 0x4011 net/fabricmc/api/EnvType java/lang/Enum\n\
                 E net/fabricmc/api/EnvType CLIENT\n\
                 M 0x0001 net/minecraft/world/Item use ()V\n\
                 M 0x0009 net/minecraft/world/Item of (I)Lnet/minecraft/world/Item;\n\
                 F 0x0009 net/minecraft/world/Item AIR Lnet/minecraft/world/Item;\n"
            ),
        )
        .unwrap();

        unsafe {
            std::env::remove_var("DECAF_FACTS_CACHE");
            std::env::set_var("DECAF_CACHE_DIR", &cache);
        }

        // Seed a valid facts.bin cache file, then drop the live mapping before replacing.
        let seeded = Facts::read(file.to_str().unwrap()).unwrap();
        assert!(seeded.has_member_hash());
        drop(seeded);
        let bin_file = fs::read_dir(cache.join("facts"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "factsbin"))
            .expect("cached factsbin file");
        let good_bytes = fs::read(&bin_file).unwrap();
        let off_strings = read_u32(&good_bytes, 60) as usize;
        let string_bytes_len = read_u32(&good_bytes, 32) as usize;
        let hash_cap = read_u32(&good_bytes, 56) as usize;
        let off_member_hash = read_u32(&good_bytes, 84) as usize;

        let verify_clean_fallback = |mutated: &[u8], label: &str| {
            atomic_replace_file(&bin_file, mutated);
            // Direct MappedFacts::open must reject the corrupted checksum.
            assert!(
                MappedFacts::open(&bin_file).is_err(),
                "{label}: corrupted checksum must fail open"
            );
            // Facts::read must fall back to facts.txt and rebuild a valid table.
            let rebuilt = Facts::read(file.to_str().unwrap()).unwrap();
            assert!(rebuilt.has_member_hash(), "{label}: rebuilt mapped facts");
            assert!(rebuilt.is_routes_validated(), "{label}: rebuilt validated");
            assert_eq!(rebuilt.member_count(), 3, "{label}");
            assert_eq!(
                rebuilt.lookup_member(false, false, "net/minecraft/world/Item", "use", "()V"),
                Some(0),
                "{label}"
            );
            assert_eq!(
                rebuilt.lookup_member(false, false, "net/minecraft/world/Item", "absent", "()V"),
                None,
                "{label}"
            );
            assert_eq!(rebuilt.try_member(0).unwrap().desc, "()V", "{label}");
        };

        // Case 1: every member_hash slot filled (no EMPTY_SLOT).
        let mut all_full = good_bytes.clone();
        for slot in 0..hash_cap {
            let at = off_member_hash + slot * 4;
            all_full[at..at + 4].copy_from_slice(&0u32.to_le_bytes());
        }
        verify_clean_fallback(&all_full, "all member_hash slots full");

        // Defence in depth for Case 1 (forged valid checksum):
        // (a) hash_cap == member_count is rejected on open even with a valid checksum.
        let mut tight_cap = good_bytes.clone();
        tight_cap[56..60].copy_from_slice(&2u32.to_le_bytes());
        resign_facts_bin(&mut tight_cap);
        let forged_path = dir.path().join("forged.factsbin");
        atomic_replace_file(&forged_path, &tight_cap);
        assert!(
            MappedFacts::open(&forged_path).is_err(),
            "hash_cap <= member_count must be rejected even with valid checksum"
        );
        // (b) hash_cap > member_count with all slots filled + valid checksum terminates cleanly.
        resign_facts_bin(&mut all_full);
        atomic_replace_file(&forged_path, &all_full);
        {
            let mapped_full = MappedFacts::open(&forged_path).unwrap();
            assert_eq!(
                mapped_full.lookup_member(
                    false,
                    false,
                    "net/minecraft/world/Item",
                    "absent",
                    "()V"
                ),
                None
            );
        }

        // Case 2: member ID >= member_count in member_hash.
        let mut oob_id = good_bytes.clone();
        for slot in 0..hash_cap {
            let at = off_member_hash + slot * 4;
            oob_id[at..at + 4].copy_from_slice(&999_999u32.to_le_bytes());
        }
        verify_clean_fallback(&oob_id, "member id >= member_count");
        // Defence in depth with forged checksum: must not panic.
        resign_facts_bin(&mut oob_id);
        atomic_replace_file(&forged_path, &oob_id);
        {
            let mapped_oob = MappedFacts::open(&forged_path).unwrap();
            assert_eq!(
                mapped_oob.lookup_member(false, false, "net/minecraft/world/Item", "use", "()V"),
                None
            );
            assert!(mapped_oob.try_member(999_999).is_none());
        }

        // Case 3: flipped byte in string table creating invalid UTF-8.
        let mut bad_utf8 = good_bytes.clone();
        assert!(string_bytes_len > 0);
        // Corrupt the bytes of "()V" (guaranteed present inside the string table).
        let needle = b"()V";
        let rel = bad_utf8[off_strings..off_strings + string_bytes_len]
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("descriptor in string table");
        bad_utf8[off_strings + rel] = 0xFF;
        verify_clean_fallback(&bad_utf8, "invalid UTF-8 in string table");
        // Defence in depth with forged checksum: fallible decoding returns None, never panics.
        resign_facts_bin(&mut bad_utf8);
        atomic_replace_file(&forged_path, &bad_utf8);
        {
            let mapped_utf8 = MappedFacts::open(&forged_path).unwrap();
            assert!(mapped_utf8.try_member(0).is_none());
            assert_eq!(
                mapped_utf8.lookup_member(false, false, "net/minecraft/world/Item", "use", "()V"),
                None
            );
        }

        // Case 4: HEADER_FLAG_ROUTES_VALIDATED set with corrupt descriptor ("()V" -> "XXX").
        let mut bad_desc = good_bytes.clone();
        bad_desc[off_strings + rel..off_strings + rel + 3].copy_from_slice(b"XXX");
        assert_ne!(
            read_u32(&bad_desc, 24) & HEADER_FLAG_ROUTES_VALIDATED,
            0,
            "HEADER_FLAG_ROUTES_VALIDATED must be set"
        );
        verify_clean_fallback(&bad_desc, "ROUTES_VALIDATED with corrupt descriptor");

        unsafe { std::env::remove_var("DECAF_CACHE_DIR") };
    }

    /// Concurrent rebuild through temp+fsync+rename replaces the directory entry with a new inode,
    /// leaving an already-open `MappedFacts` bound to the original inode: reads and
    /// `verify_integrity()` both stay intact.
    #[test]
    fn concurrent_atomic_rebuild_leaves_live_mapping_intact() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let file = dir.path().join("facts.txt");
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        fs::write(
            &file,
            format!(
                "# decaf-shims 1 {digest}\n\
                 C 0x0001 net/minecraft/world/Item java/lang/Object\n\
                 M 0x0001 net/minecraft/world/Item use ()V\n"
            ),
        )
        .unwrap();

        unsafe {
            std::env::remove_var("DECAF_FACTS_CACHE");
            std::env::set_var("DECAF_CACHE_DIR", &cache);
        }

        let live = Facts::read(file.to_str().unwrap()).unwrap();
        assert!(live.has_member_hash());
        let bin_file = fs::read_dir(cache.join("facts"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "factsbin"))
            .expect("cached factsbin file");

        // Simulate a concurrent process atomically replacing the cache file (temp+fsync+rename),
        // even with different bytes, and then rebuilding it again through `Facts::read`.
        atomic_replace_file(&bin_file, b"replaced by another process");
        assert!(
            live.verify_integrity().is_ok(),
            "live mapping must remain valid across atomic rename replacement"
        );
        assert_eq!(
            live.lookup_member(false, false, "net/minecraft/world/Item", "use", "()V"),
            Some(0)
        );
        assert_eq!(live.try_member(0).unwrap().desc, "()V");

        let rebuilt = Facts::read(file.to_str().unwrap()).unwrap();
        assert!(rebuilt.has_member_hash());
        assert!(live.verify_integrity().is_ok());
        assert!(rebuilt.verify_integrity().is_ok());

        unsafe { std::env::remove_var("DECAF_CACHE_DIR") };
    }

    /// In-place mutation of the mapped `.factsbin` inode (byte flip, preserved-mtime flip,
    /// forged-checksum overwrite, or truncation) is caught cleanly by `verify_integrity()`.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn in_place_mutation_detected_by_verify_integrity() {
        use std::io::{Seek, SeekFrom};

        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let file = dir.path().join("facts.txt");
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        fs::write(
            &file,
            format!(
                "# decaf-shims 1 {digest}\n\
                 C 0x0001 net/minecraft/world/Item java/lang/Object\n\
                 M 0x0001 net/minecraft/world/Item use ()V\n"
            ),
        )
        .unwrap();

        unsafe {
            std::env::remove_var("DECAF_FACTS_CACHE");
            std::env::set_var("DECAF_CACHE_DIR", &cache);
        }

        let live = Facts::read(file.to_str().unwrap()).unwrap();
        assert!(live.has_member_hash());
        assert!(live.verify_integrity().is_ok());
        let bin_file = fs::read_dir(cache.join("facts"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "factsbin"))
            .expect("cached factsbin file");
        let orig_bytes = fs::read(&bin_file).unwrap();
        let orig_mtime = fs::metadata(&bin_file).unwrap().modified().unwrap();

        // 1. Same-size byte flip in place, restoring original mtime so XXH64 must catch it.
        let mut flipped = orig_bytes.clone();
        let off_strings = read_u32(&flipped, 60) as usize;
        flipped[off_strings] ^= 0x01;
        {
            let mut f = fs::OpenOptions::new().write(true).open(&bin_file).unwrap();
            f.seek(SeekFrom::Start(0)).unwrap();
            f.write_all(&flipped).unwrap();
            f.set_modified(orig_mtime).unwrap();
        }
        let err = live.verify_integrity().unwrap_err();
        assert!(err.contains("checksum changed"), "unexpected err: {err}");

        // 2. Re-signed forged checksum in place with original mtime: still caught because
        //    verify_integrity compares against the checksum recorded at open().
        resign_facts_bin(&mut flipped);
        {
            let mut f = fs::OpenOptions::new().write(true).open(&bin_file).unwrap();
            f.seek(SeekFrom::Start(0)).unwrap();
            f.write_all(&flipped).unwrap();
            f.set_modified(orig_mtime).unwrap();
        }
        let err = live.verify_integrity().unwrap_err();
        assert!(err.contains("checksum changed"), "unexpected err: {err}");

        // 3. Restore original bytes with a different mtime: caught by fstat identity check.
        {
            let mut f = fs::OpenOptions::new().write(true).open(&bin_file).unwrap();
            f.seek(SeekFrom::Start(0)).unwrap();
            f.write_all(&orig_bytes).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(7))
                .unwrap();
        }
        let err = live.verify_integrity().unwrap_err();
        assert!(
            err.contains("backing file identity changed"),
            "unexpected err: {err}"
        );

        // 4. Truncation in place: caught cleanly via fstat length check BEFORE hashing (no SIGBUS).
        {
            let f = fs::OpenOptions::new().write(true).open(&bin_file).unwrap();
            f.set_len(16).unwrap();
        }
        let err = live.verify_integrity().unwrap_err();
        assert!(
            err.contains("backing file identity changed"),
            "unexpected err: {err}"
        );

        unsafe { std::env::remove_var("DECAF_CACHE_DIR") };
    }
}

//! Bytes a jar entry holds, kept compressed until something reads them.
//!
//! A pack keeps every parsed class's file bytes (the weaver and the on-demand
//! attribute readers re-read them, and method bytecode is a range of them) and
//! every resource payload, but most of them are never read again after the
//! jar loads: most classes never run, most resources are never opened. A jar
//! stores most entries deflated, so [`JarBytes`] keeps the entry's own
//! deflated bytes (exactly as the jar holds them) and inflates them the first
//! time they are read, keeping the result.
//!
//! Exactness: the jar read inflates every entry once anyway (zip checks its
//! CRC-32 and the loader checks the size limits on the real bytes), so the
//! deflated bytes kept here are ones that already inflated to the verified
//! result. A later inflation runs the same decoder over the same bytes and is
//! checked against the same CRC-32 and length.
//!
//! # Disk-backed entries (lazyjars)
//!
//! A jar read with [`crate::runtime::NativeJar::from_path_lazy`] keeps not even the
//! deflated bytes: each entry becomes a [`FileSlice`] (where its stored data
//! starts in the jar file, how long it is, how it is compressed, its CRC-32
//! and inflated length), and the first read fetches and inflates it from the
//! jar file. The read still inflates every entry once at load (that is what
//! validates the jar and reports its errors in order), so only where the
//! bytes live changes, never what they are.
//!
//! The jar file can change after it was read. A [`JarSource`] therefore:
//!
//! - keeps the file open for as long as any entry may be read, so a jar
//!   replaced by rename or deleted (a nested jar's temporary copy included)
//!   still reads the inode that was read at load;
//! - records the file's identity (length and modification time) when it is
//!   opened, and checks it before and after every read, so a jar rewritten in
//!   place is noticed; a file whose modification time cannot be read is not
//!   kept on disk at all ([`JarSource::trustworthy`]);
//! - checks every read against the entry's CRC-32 and length.
//!
//! The CRC-32 is a check against accident (a jar rewritten within one
//! timestamp tick at the same length, a torn write), not against an adversary:
//! someone who can write the pack's jar files and wants to swap an entry for
//! one with the same CRC-32 can. They could equally edit the jar before Decaf
//! read it, so this guards the honesty of the answers, not a trust boundary.
//!
//! When any check fails the read is **refused**: it is counted
//! ([`jar_source_refusals`]) and panics with a message starting
//! [`REFUSAL_PREFIX`] ([`is_jar_source_refusal`] tells such a panic apart),
//! and never answers with bytes other than the ones the jar held when it was
//! read. A model session that it unwinds out of poisons itself
//! ([`crate::runtime::hotspot_api::HostSession`]), because the unwind went through the
//! interpreter's own bookkeeping; Decaf-on-HotSpot also catches the panic at
//! its bridge (`bridge::with_active_state`), counts it in the launch's verdict
//! and refuses every later model call of that session.

use std::io::Read;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// See the module docs.
pub struct JarBytes(Repr);

enum Repr {
    Plain(Box<[u8]>),
    Deflated {
        deflated: Box<[u8]>,
        crc32: u32,
        len: usize,
        inflated: OnceLock<Box<[u8]>>,
    },
    /// Read from the jar file on first use (see the module docs).
    File {
        slice: FileSlice,
        inflated: OnceLock<Box<[u8]>>,
    },
}

/// Reads refused because the jar file changed, or no longer gave the entry's
/// bytes, since it was read ([`JarSource`]); process-wide.
static JAR_SOURCE_REFUSALS: AtomicU64 = AtomicU64::new(0);

/// How many disk-backed jar reads were refused because the jar file changed
/// after it was read (see the module docs). Each one panicked instead of
/// answering.
pub fn jar_source_refusals() -> u64 {
    JAR_SOURCE_REFUSALS.load(Ordering::Relaxed)
}

/// What every jar-source refusal's panic message starts with.
pub const REFUSAL_PREFIX: &str = "refused to read ";

/// Whether a caught panic's payload is a jar-source refusal ([`JarSource`]'s, see the module
/// docs), as opposed to any other panic. A catcher uses it to name what it counts.
pub fn is_jar_source_refusal(payload: &(dyn std::any::Any + Send)) -> bool {
    let text = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied());
    text.is_some_and(|text| text.starts_with(REFUSAL_PREFIX))
}

/// What identifies the content of an open file: its length and modification
/// time, which every write moves. (Not the change time: unlinking or renaming
/// over the file moves that too, and an open handle still reads the same bytes
/// then.) Content written within one timestamp tick at the same length is
/// still caught by each entry's CRC-32 check ([`FileSlice`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

impl FileIdentity {
    fn of(file: &std::fs::File) -> std::io::Result<Self> {
        let meta = file.metadata()?;
        Ok(Self {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

/// One jar file that disk-backed entries ([`FileSlice`]) read from, kept open
/// for as long as any of them lives (see the module docs).
pub struct JarSource {
    /// Declared before `keep`, so the handle closes before what `keep` holds is dropped (a
    /// directory guard cannot remove a directory with an open file in it on Windows).
    file: std::fs::File,
    path: String,
    identity: FileIdentity,
    /// Whatever must outlive every read of this file: for a nested jar's private copy, the
    /// guard that deletes the copy's directory ([`JarSource::keeping`]). Dropped last.
    keep: Option<Arc<dyn std::any::Any + Send + Sync>>,
}

impl std::fmt::Debug for JarSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JarSource")
            .field("path", &self.path)
            .finish()
    }
}

impl JarSource {
    /// Whether this platform can read an entry back at an offset without
    /// moving a shared cursor. Elsewhere jars stay in memory.
    pub(crate) const SUPPORTED: bool = cfg!(any(unix, windows));

    /// Open `path` and record its identity, before anything reads it.
    pub(crate) fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let identity = FileIdentity::of(&file)?;
        Ok(Self {
            file,
            path: path.to_string_lossy().into_owned(),
            identity,
            keep: None,
        })
    }

    /// This source, also keeping `keep` alive until the last entry that reads it is dropped,
    /// and dropping it only after the file is closed.
    pub(crate) fn keeping(mut self, keep: Option<Arc<dyn std::any::Any + Send + Sync>>) -> Self {
        self.keep = keep;
        self
    }

    /// Whether the file's identity can notice an in-place rewrite: its modification time
    /// could be read. Without it only a change of length would be noticed, so a jar whose
    /// file gives none keeps its bytes in memory instead.
    pub(crate) fn trustworthy(&self) -> bool {
        self.identity.modified.is_some()
    }

    /// The open file, for the jar read itself.
    pub(crate) fn file(&self) -> &std::fs::File {
        &self.file
    }

    /// Whether the file still has the identity it had when it was opened.
    pub(crate) fn unchanged(&self) -> bool {
        FileIdentity::of(&self.file).is_ok_and(|now| now == self.identity)
    }

    /// `len` bytes at `offset`, without moving the file's cursor.
    #[cfg(unix)]
    pub(crate) fn read_at(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        use std::os::unix::fs::FileExt;
        let mut out = vec![0u8; len];
        self.file.read_exact_at(&mut out, offset)?;
        Ok(out)
    }

    /// `len` bytes at `offset`. Windows' positioned read moves the cursor, but
    /// nothing else reads this handle once the jar read is done.
    #[cfg(windows)]
    pub(crate) fn read_at(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        use std::os::windows::fs::FileExt;
        let mut out = vec![0u8; len];
        let mut done = 0;
        while done < len {
            let n = self
                .file
                .seek_read(&mut out[done..], offset + done as u64)?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            done += n;
        }
        Ok(out)
    }

    #[cfg(not(any(unix, windows)))]
    pub(crate) fn read_at(&self, _offset: u64, _len: usize) -> std::io::Result<Vec<u8>> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    /// Count and refuse a read (see the module docs).
    fn refuse(&self, why: &str) -> ! {
        JAR_SOURCE_REFUSALS.fetch_add(1, Ordering::Relaxed);
        panic!(
            "{REFUSAL_PREFIX}{}: {why}; it is not read as if it still held the bytes it held when it was loaded",
            self.path
        )
    }
}

/// Where one jar entry's stored data is in its jar file ([`JarSource`]).
#[derive(Clone)]
pub(crate) struct FileSlice {
    pub(crate) source: Arc<JarSource>,
    /// Offset of the entry's stored (possibly deflated) data in the file.
    pub(crate) offset: u64,
    pub(crate) stored: u32,
    pub(crate) len: u32,
    pub(crate) crc32: u32,
    pub(crate) deflated: bool,
}

impl FileSlice {
    /// Construct a slice directly from validated fields previously captured by [`Self::new`].
    pub(crate) fn from_parts(
        source: Arc<JarSource>,
        offset: u64,
        stored: u32,
        len: u32,
        crc32: u32,
        deflated: bool,
    ) -> Self {
        Self {
            source,
            offset,
            stored,
            len,
            crc32,
            deflated,
        }
    }
    /// The slice for an entry whose stored data starts at `offset` and is
    /// `stored` bytes long, compressed with `method`, inflating to `len` bytes
    /// with `crc32`. `None` for a method other than stored or deflated, a size
    /// past `u32`, stored data that would run past the end of the file, or a
    /// stored (uncompressed) entry whose stored length is not its length: such
    /// an entry stays in memory. (A central directory may overstate a deflated
    /// entry's stored size; zip's own read stops at the end of the deflate
    /// stream and never notices, but a slice that long cannot be read back.)
    pub(crate) fn new(
        source: &Arc<JarSource>,
        offset: u64,
        stored: u64,
        len: usize,
        crc32: u32,
        method: zip::CompressionMethod,
    ) -> Option<Self> {
        let deflated = match method {
            zip::CompressionMethod::Stored => false,
            zip::CompressionMethod::Deflated => true,
            _ => return None,
        };
        if offset.checked_add(stored)? > source.identity.len || (!deflated && stored != len as u64)
        {
            return None;
        }
        Some(Self {
            source: Arc::clone(source),
            offset,
            stored: u32::try_from(stored).ok()?,
            len: u32::try_from(len).ok()?,
            crc32,
            deflated,
        })
    }

    /// The entry's bytes, or why they could not be read exactly.
    fn try_read(&self) -> Result<Box<[u8]>, &'static str> {
        if !self.source.unchanged() {
            return Err("the jar file changed on disk after it was read");
        }
        let raw = self
            .source
            .read_at(self.offset, self.stored as usize)
            .map_err(|_| "the jar file no longer holds the entry's data")?;
        let len = self.len as usize;
        let bytes = if self.deflated {
            JarBytes::try_inflate(&raw, self.crc32, len)
                .ok_or("the entry's data no longer inflates to its CRC-32 and length")?
        } else if raw.len() == len && crc32fast::hash(&raw) == self.crc32 {
            raw.into_boxed_slice()
        } else {
            return Err("the entry's data no longer matches its CRC-32 and length");
        };
        // A write that landed while the bytes were read.
        if !self.source.unchanged() {
            return Err("the jar file changed on disk while it was read");
        }
        Ok(bytes)
    }

    /// The entry's bytes; a read that cannot give exactly them is refused.
    fn read(&self) -> Box<[u8]> {
        self.try_read()
            .unwrap_or_else(|why| self.source.refuse(why))
    }
}

/// The local file header [`JarBytes::inflate`] puts in front of kept deflated
/// bytes so zip's own stream reader (`read_zipfile_from_stream`) decodes and
/// checks them, rather than a second decoder this crate would have to keep in
/// step with zip's.
fn local_header(crc32: u32, deflated: usize, len: usize) -> Vec<u8> {
    let mut header = Vec::with_capacity(31);
    header.extend_from_slice(&0x0403_4b50u32.to_le_bytes()); // local file header
    header.extend_from_slice(&20u16.to_le_bytes()); // version needed: deflate
    header.extend_from_slice(&0u16.to_le_bytes()); // flags: sizes in this header
    header.extend_from_slice(&8u16.to_le_bytes()); // method: deflated
    header.extend_from_slice(&0u16.to_le_bytes()); // time
    header.extend_from_slice(&0x0021u16.to_le_bytes()); // date: 1980-01-01
    header.extend_from_slice(&crc32.to_le_bytes());
    header.extend_from_slice(&(deflated as u32).to_le_bytes());
    header.extend_from_slice(&(len as u32).to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes()); // name length
    header.extend_from_slice(&0u16.to_le_bytes()); // extra length
    header.push(b'x');
    header
}

impl JarBytes {
    /// Bytes held as they are.
    pub(crate) fn plain(bytes: impl Into<Box<[u8]>>) -> Self {
        Self(Repr::Plain(bytes.into()))
    }

    /// The bytes `inflated` that a jar entry stores as `deflated` (its raw,
    /// still-compressed data) with `crc32`, keeping only `deflated` when that is
    /// clearly smaller. `inflated` must be what zip's reader produced for the
    /// entry, so the kept bytes are known to inflate to it.
    pub(crate) fn from_entry(inflated: &[u8], deflated: Option<Vec<u8>>, crc32: u32) -> Self {
        match deflated {
            // Small entries, and entries that barely compress (PNG, fonts),
            // are not worth inflating again.
            Some(deflated)
                if worth_deflating(inflated.len())
                    && deflated.len().saturating_mul(8) < inflated.len().saturating_mul(7) =>
            {
                let kept = Self(Repr::Deflated {
                    deflated: deflated.into_boxed_slice(),
                    crc32,
                    len: inflated.len(),
                    inflated: OnceLock::new(),
                });
                // Every jar a debug build loads (the whole test suite) checks
                // that the kept bytes inflate back to what the jar read gave.
                if cfg!(debug_assertions) {
                    let Repr::Deflated {
                        deflated,
                        crc32,
                        len,
                        ..
                    } = &kept.0
                    else {
                        unreachable!()
                    };
                    assert_eq!(
                        &*Self::inflate(deflated, *crc32, *len),
                        inflated,
                        "kept deflated bytes inflate to the entry the jar read gave"
                    );
                }
                kept
            }
            _ => Self::plain(inflated),
        }
    }

    /// Bytes from the jar file on first read ([`FileSlice`]), where `inflated`
    /// is what the jar read just produced for the entry. Entries shorter than
    /// [`MIN_FILE_LEN`] stay in memory: the slice would cost about as much.
    pub(crate) fn from_file_entry(inflated: &[u8], slice: FileSlice) -> Self {
        if inflated.len() < MIN_FILE_LEN || slice.len as usize != inflated.len() {
            return Self::plain(inflated);
        }
        // Every jar a debug build reads this way checks that the slice reads
        // back exactly what the jar read gave.
        if cfg!(debug_assertions) {
            assert_eq!(
                slice.try_read().as_deref(),
                Ok(inflated),
                "a disk-backed jar entry reads back the bytes the jar read gave"
            );
        }
        Self(Repr::File {
            slice,
            inflated: OnceLock::new(),
        })
    }

    /// The same bytes without the copy an earlier read kept, when they can be
    /// read again from the jar file; otherwise `this` itself. For a holder that
    /// keeps bytes it will most likely never read again (a dormant linked class).
    pub(crate) fn uncached(this: &Arc<Self>) -> Arc<Self> {
        match &this.0 {
            Repr::File { slice, inflated } if inflated.get().is_some() => {
                Arc::new(Self(Repr::File {
                    slice: slice.clone(),
                    inflated: OnceLock::new(),
                }))
            }
            _ => Arc::clone(this),
        }
    }

    /// Deduplicate and re-allocate a [`JarSource`] handle onto the current thread's arena.
    pub(crate) fn rehome_source(
        src: &Arc<JarSource>,
        sources: &mut std::collections::HashMap<usize, Arc<JarSource>>,
    ) -> Arc<JarSource> {
        let key = Arc::as_ptr(src) as usize;
        if let Some(existing) = sources.get(&key) {
            return Arc::clone(existing);
        }
        let fresh = match src.file.try_clone() {
            Ok(file) => Arc::new(JarSource {
                file,
                path: src.path.clone(),
                identity: src.identity,
                keep: src.keep.clone(),
            }),
            Err(_) => Arc::clone(src),
        };
        sources.insert(key, Arc::clone(&fresh));
        fresh
    }

    /// Borrow the underlying disk-backed [`FileSlice`], if these bytes live in a jar file.
    pub(crate) fn file_slice(&self) -> Option<&FileSlice> {
        match &self.0 {
            Repr::File { slice, .. } => Some(slice),
            _ => None,
        }
    }

    /// Borrow the underlying plain in-memory bytes, if stored inline (`Repr::Plain`).
    pub(crate) fn plain_bytes(&self) -> Option<&[u8]> {
        match &self.0 {
            Repr::Plain(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// Reconstruct a disk-backed [`JarBytes`] from a validated [`FileSlice`].
    pub(crate) fn from_file_slice(slice: FileSlice) -> Self {
        Self(Repr::File {
            slice,
            inflated: OnceLock::new(),
        })
    }

    /// Re-allocate this backing on the current thread's allocator arena so a
    /// long-lived dormant class or resource does not pin pages in a short-lived
    /// parse worker or resolve arena. Shared [`JarSource`] handles are
    /// deduplicated by pointer through `sources`.
    pub(crate) fn rehome(
        &self,
        sources: &mut std::collections::HashMap<usize, Arc<JarSource>>,
    ) -> Self {
        let clone_inflated = |cell: &OnceLock<Box<[u8]>>| {
            cell.get()
                .map(|bytes| OnceLock::from(Box::<[u8]>::from(bytes.as_ref())))
                .unwrap_or_default()
        };
        match &self.0 {
            Repr::Plain(bytes) => Self(Repr::Plain(bytes.as_ref().into())),
            Repr::Deflated {
                deflated,
                crc32,
                len,
                inflated,
            } => Self(Repr::Deflated {
                deflated: deflated.as_ref().into(),
                crc32: *crc32,
                len: *len,
                inflated: clone_inflated(inflated),
            }),
            Repr::File { slice, inflated } => Self(Repr::File {
                slice: FileSlice {
                    source: Self::rehome_source(&slice.source, sources),
                    offset: slice.offset,
                    stored: slice.stored,
                    len: slice.len,
                    crc32: slice.crc32,
                    deflated: slice.deflated,
                },
                inflated: clone_inflated(inflated),
            }),
        }
    }

    /// Whether the bytes live in the jar file until read ([`FileSlice`]).
    #[cfg(test)]
    pub(crate) fn is_disk_backed(&self) -> bool {
        matches!(self.0, Repr::File { .. })
    }

    /// Whether disk-backed bytes have been read back and kept ([`FileSlice`]).
    #[cfg(test)]
    pub(crate) fn is_read_back(&self) -> bool {
        matches!(&self.0, Repr::File { inflated, .. } if inflated.get().is_some())
    }

    fn inflate(deflated: &[u8], crc32: u32, len: usize) -> Box<[u8]> {
        // The same decoder already inflated these exact bytes, CRC-checked,
        // when the jar loaded; anything else is a broken invariant, not jar
        // input, and must not turn into silently different bytes.
        Self::try_inflate(deflated, crc32, len).unwrap_or_else(|| {
            panic!("kept jar entry bytes no longer inflate to the {len} bytes they held at load")
        })
    }

    /// `deflated` inflated and checked against `crc32` and `len`, or `None`.
    fn try_inflate(deflated: &[u8], crc32: u32, len: usize) -> Option<Box<[u8]>> {
        let mut stream = std::io::Cursor::new(
            [
                local_header(crc32, deflated.len(), len).as_slice(),
                deflated,
            ]
            .concat(),
        );
        let mut out = Vec::with_capacity(len);
        let read = zip::read::read_zipfile_from_stream(&mut stream)
            .ok()
            .flatten()
            .map(|mut entry| entry.read_to_end(&mut out));
        matches!(read, Some(Ok(n)) if n == len).then(|| out.into_boxed_slice())
    }

    /// The bytes, inflated on first use.
    pub(crate) fn bytes(&self) -> &[u8] {
        match &self.0 {
            Repr::Plain(bytes) => bytes,
            Repr::Deflated {
                deflated,
                crc32,
                len,
                inflated,
            } => inflated.get_or_init(|| Self::inflate(deflated, *crc32, *len)),
            Repr::File { slice, inflated } => inflated.get_or_init(|| slice.read()),
        }
    }

    /// The bytes for one use, without keeping a copy when they live on disk
    /// and no earlier read cached them: for a large payload read once and
    /// thrown away (a nested jar's archive, during discovery).
    pub(crate) fn transient(&self) -> std::borrow::Cow<'_, [u8]> {
        match &self.0 {
            Repr::File { slice, inflated } => match inflated.get() {
                Some(bytes) => std::borrow::Cow::Borrowed(bytes),
                None => std::borrow::Cow::Owned(slice.read().into_vec()),
            },
            _ => std::borrow::Cow::Borrowed(self.bytes()),
        }
    }

    /// The bytes if they are already at hand (held plain, or inflated by an
    /// earlier read), without inflating.
    pub(crate) fn peek(&self) -> Option<&[u8]> {
        match &self.0 {
            Repr::Plain(bytes) => Some(bytes),
            Repr::Deflated { inflated, .. } | Repr::File { inflated, .. } => {
                inflated.get().map(|bytes| &**bytes)
            }
        }
    }

    /// The length, without inflating.
    pub(crate) fn len(&self) -> usize {
        match &self.0 {
            Repr::Plain(bytes) => bytes.len(),
            Repr::Deflated { len, .. } => *len,
            Repr::File { slice, .. } => slice.len as usize,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl std::ops::Deref for JarBytes {
    type Target = [u8];

    /// [`JarBytes::bytes`]: inflates on first use.
    fn deref(&self) -> &[u8] {
        self.bytes()
    }
}

impl PartialEq for JarBytes {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.bytes() == other.bytes()
    }
}

impl Eq for JarBytes {}

impl std::fmt::Debug for JarBytes {
    /// The bytes, printed as the `Vec<u8>` this replaced printed them.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.bytes(), f)
    }
}

/// Entries shorter than this stay plain: the saving would not pay for the
/// inflation.
const MIN_DEFLATED_LEN: usize = 256;

/// Entries shorter than this stay in memory even in a disk-backed jar: a
/// [`FileSlice`] costs about this much.
pub(crate) const MIN_FILE_LEN: usize = 128;

/// Whether an entry of `len` inflated bytes may be kept deflated, so a reader
/// can skip fetching the stored bytes of one that cannot.
pub(crate) fn worth_deflating(len: usize) -> bool {
    len >= MIN_DEFLATED_LEN && u32::try_from(len).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// `(inflated, deflated, crc32)` of one entry a real zip writer deflated.
    fn deflated_entry(payload: &[u8]) -> (Vec<u8>, Vec<u8>, u32) {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(
            "e",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(payload).unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut inflated = Vec::new();
        let crc = {
            let mut entry = archive.by_index(0).unwrap();
            entry.read_to_end(&mut inflated).unwrap();
            entry.crc32()
        };
        let mut deflated = Vec::new();
        archive
            .by_index_raw(0)
            .unwrap()
            .read_to_end(&mut deflated)
            .unwrap();
        (inflated, deflated, crc)
    }

    #[test]
    fn kept_deflated_bytes_read_back_exactly() {
        let payload: Vec<u8> = (0..20_000u32)
            .flat_map(|i| (i % 251).to_le_bytes())
            .collect();
        let (inflated, deflated, crc) = deflated_entry(&payload);
        assert!(deflated.len() < inflated.len() / 2);
        let kept = JarBytes::from_entry(&inflated, Some(deflated), crc);
        assert!(matches!(kept.0, Repr::Deflated { .. }));
        assert_eq!(kept.len(), payload.len());
        assert_eq!(kept.bytes(), payload.as_slice());
        assert_eq!(
            kept.bytes(),
            payload.as_slice(),
            "the second read reuses the first"
        );
    }

    #[test]
    fn small_or_incompressible_entries_stay_plain() {
        let (inflated, deflated, crc) = deflated_entry(b"tiny");
        let kept = JarBytes::from_entry(&inflated, Some(deflated), crc);
        assert!(matches!(kept.0, Repr::Plain(_)));
        assert_eq!(kept.bytes(), b"tiny");

        // A linear congruential stream: deflate cannot shrink it by an eighth.
        let mut seed = 0x2545_f491_u32;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 24) as u8
            })
            .collect();
        let (inflated, deflated, crc) = deflated_entry(&noise);
        let kept = JarBytes::from_entry(&inflated, Some(deflated), crc);
        assert!(matches!(kept.0, Repr::Plain(_)));
        assert_eq!(kept.bytes(), noise.as_slice());
    }
}

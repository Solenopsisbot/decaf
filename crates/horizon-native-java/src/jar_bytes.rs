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

use std::io::Read;
use std::sync::OnceLock;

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

    fn inflate(deflated: &[u8], crc32: u32, len: usize) -> Box<[u8]> {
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
        // The same decoder already inflated these exact bytes, CRC-checked,
        // when the jar loaded; anything else is a broken invariant, not jar
        // input, and must not turn into silently different bytes.
        assert!(
            matches!(read, Some(Ok(n)) if n == len),
            "kept jar entry bytes no longer inflate to the {len} bytes they held at load"
        );
        out.into_boxed_slice()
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
        }
    }

    /// The bytes if they are already at hand (held plain, or inflated by an
    /// earlier read), without inflating.
    pub(crate) fn peek(&self) -> Option<&[u8]> {
        match &self.0 {
            Repr::Plain(bytes) => Some(bytes),
            Repr::Deflated { inflated, .. } => inflated.get().map(|bytes| &**bytes),
        }
    }

    /// The length, without inflating.
    pub(crate) fn len(&self) -> usize {
        match &self.0 {
            Repr::Plain(bytes) => bytes.len(),
            Repr::Deflated { len, .. } => *len,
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

//! Content digests for host-owned, immutable pack files on a local filesystem.
//!
//! [`cached`] keeps a digest per file under a cache directory so a launch does not re-hash every
//! large jar and facts file. A cache key can only be as good as what it is built from, and a wrong
//! digest here is an honesty problem, not just a slow path: the facts cache maps another file's
//! `facts.bin` under it, and the archive key accepts another pack's archive. The file's identity
//! (device, inode, length, modification, change and, where the filesystem has one, birth time)
//! repeats when a deleted file's inode is reused for a new file of the same length within one
//! coarse timestamp tick, or when a file is rewritten in place with the same length within one
//! tick. Both happened in tests (the stale-surface flake of wave 1220: the NeoForge test's facts
//! digest came back for the Fabric test's file). So:
//!
//! * a file of at most [`DIRECT_HASH_LIMIT`] bytes is hashed in full every time and never looked
//!   up; its digest can't come from another file;
//! * a larger file's key also carries a SHA-256 of its first and last [`KEY_SAMPLE`] bytes, read
//!   again after hashing to catch a write during the hash. Two files of the same length then
//!   alias only if they share their identity stamp *and* both ends, and differ only in the middle.
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

/// Files up to this size are hashed in full on every call rather than cached. 1 MiB keeps the
/// per-launch cost small (the settled 198 pack: 124 of its 200 jars, 41 MB) while taking every
/// small facts file and jar out of the identity-reuse question entirely.
const DIRECT_HASH_LIMIT: u64 = 1 << 20;

/// Bytes read from each end of a larger file into its cache key. A jar's tail holds its central
/// directory (every entry's CRC-32 and size); a facts file's head holds its surface digest.
const KEY_SAMPLE: u64 = 64 << 10;

pub(crate) fn hash(mut file: fs::File) -> io::Result<[u8; 32]> {
    let mut h = Sha256::new();
    io::copy(&mut file, &mut h)?;
    Ok(h.finalize().into())
}

#[cfg(unix)]
fn identity(file: &fs::File) -> io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    // Birth time (statx on Linux) changes when an inode is reused for a new file; it is absent on
    // filesystems that don't record it, which leaves the other fields and the end sample.
    let born = m
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(-1, |d| d.as_nanos() as i128);
    Ok(format!(
        "{}:{}:{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
        born
    ))
}

#[cfg(windows)]
fn identity(file: &fs::File) -> io::Result<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_BASIC_INFO, FILE_ID_INFO, FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx,
    };
    let mut basic = FILE_BASIC_INFO::default();
    let mut id = FILE_ID_INFO::default();
    // SAFETY: both output pointers refer to the matching Win32 information structure.
    unsafe {
        for (kind, ptr, len) in [
            (
                FileBasicInfo,
                (&raw mut basic).cast(),
                std::mem::size_of_val(&basic),
            ),
            (FileIdInfo, (&raw mut id).cast(), std::mem::size_of_val(&id)),
        ] {
            if GetFileInformationByHandleEx(file.as_raw_handle(), kind, ptr, len as u32) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(format!(
        "{}:{:x?}:{}:{}:{}",
        id.VolumeSerialNumber,
        id.FileId.Identifier,
        file.metadata()?.len(),
        basic.LastWriteTime,
        basic.ChangeTime
    ))
}

/// SHA-256 of the file's length and its first and last [`KEY_SAMPLE`] bytes. Leaves the shared
/// file offset at 0, so a following [`hash`] of a clone reads the whole file.
fn ends(file: &fs::File) -> io::Result<[u8; 32]> {
    let mut f = file;
    let len = f.metadata()?.len();
    let mut h = Sha256::new().chain_update(len.to_le_bytes());
    for start in [0, len.saturating_sub(KEY_SAMPLE)] {
        f.seek(SeekFrom::Start(start))?;
        let mut part = Vec::with_capacity(KEY_SAMPLE as usize);
        f.take(KEY_SAMPLE).read_to_end(&mut part)?;
        h.update(&part);
    }
    f.seek(SeekFrom::Start(0))?;
    Ok(h.finalize().into())
}

pub(crate) fn cached(dir: &Path, path: &Path) -> io::Result<[u8; 32]> {
    cached_with(dir, path, identity)
}

/// [`cached`] with the identity stamp supplied, so tests can stand in for the worst case the
/// real stamp allows (two different files with the same stamp).
fn cached_with(
    dir: &Path,
    path: &Path,
    identity: impl Fn(&fs::File) -> io::Result<String>,
) -> io::Result<[u8; 32]> {
    let file = fs::File::open(path)?;
    let Ok(stamp) = identity(&file) else {
        return hash(file);
    };
    if file.metadata()?.len() <= DIRECT_HASH_LIMIT {
        return hash(file);
    }
    let sample = ends(&file)?;
    let name = format!(
        "{:x}",
        Sha256::new()
            .chain_update(stamp.as_bytes())
            .chain_update([0])
            .chain_update(sample)
            .finalize()
    );
    let entry = dir.join(&name);
    // Bind the cached value to its filename and detect partial or damaged records.
    let checksum = |digest: &[u8]| {
        Sha256::new()
            .chain_update(&name)
            .chain_update(digest)
            .finalize()
    };
    if let Ok(record) = fs::read(&entry)
        && record.len() == 64
        && checksum(&record[..32])[..] == record[32..]
    {
        return Ok(record[..32].try_into().unwrap());
    }
    let digest = hash(file.try_clone()?)?;
    if identity(&file)? != stamp || ends(&file)? != sample {
        return Err(io::Error::other("file changed during hashing"));
    }
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    stage.write_all(&digest)?;
    stage.write_all(&checksum(&digest))?;
    stage.persist(entry)?;
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One stamp for every file: the worst case the real identity allows, an inode reused for a
    /// new file of the same length within one timestamp tick (or a same-length in-place rewrite
    /// within one tick).
    fn reused(_: &fs::File) -> io::Result<String> {
        Ok("dev:ino:len:mtime:ctime:born".into())
    }

    fn sha(bytes: &[u8]) -> [u8; 32] {
        Sha256::digest(bytes).into()
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    /// A small file's digest is its own whatever its stamp, and nothing is stored for it. The two
    /// files differ only in the middle, past both end samples, so only hashing tells them apart.
    #[test]
    fn a_small_file_is_hashed_whatever_its_identity() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir(&cache).unwrap();
        let len = 512 << 10;
        let a = vec![7u8; len];
        let mut b = a.clone();
        b[len / 2] = 8;
        let pa = write(dir.path(), "a", &a);
        let pb = write(dir.path(), "b", &b);
        assert_eq!(cached_with(&cache, &pa, reused).unwrap(), sha(&a));
        assert_eq!(cached_with(&cache, &pb, reused).unwrap(), sha(&b));
        assert_eq!(
            fs::read_dir(&cache).unwrap().count(),
            0,
            "cached a small file"
        );
    }

    /// A large file's key carries both ends: files with one stamp that differ in their first or
    /// last byte each get their own digest, and a repeated lookup is a hit with the same answer.
    #[test]
    fn a_large_file_s_key_carries_both_ends() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir(&cache).unwrap();
        let len = 2 << 20;
        let a = vec![7u8; len];
        let mut tail = a.clone();
        tail[len - 1] = 8;
        let mut head = a.clone();
        head[0] = 8;
        let pa = write(dir.path(), "a", &a);
        let pt = write(dir.path(), "tail", &tail);
        let ph = write(dir.path(), "head", &head);
        assert_eq!(cached_with(&cache, &pa, reused).unwrap(), sha(&a));
        assert_eq!(cached_with(&cache, &pt, reused).unwrap(), sha(&tail));
        assert_eq!(cached_with(&cache, &ph, reused).unwrap(), sha(&head));
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 3);
        assert_eq!(cached_with(&cache, &pa, reused).unwrap(), sha(&a));
        assert_eq!(
            fs::read_dir(&cache).unwrap().count(),
            3,
            "the repeat was not a hit"
        );
    }

    /// The real identity is what [`cached`] uses: a large file gets its true digest, twice.
    #[test]
    fn the_real_identity_answers_the_file_s_digest() {
        let dir = tempfile::tempdir().unwrap();
        let bytes: Vec<u8> = (0..(3u32 << 19)).map(|i| (i % 251) as u8).collect();
        let path = write(dir.path(), "big", &bytes);
        assert_eq!(cached(dir.path(), &path).unwrap(), sha(&bytes));
        assert_eq!(cached(dir.path(), &path).unwrap(), sha(&bytes));
    }
}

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
//! * **The racy-git rule.** A record is stored only when the file's change time (ctime) is at
//!   least [`RACY_MARGIN`] older than the wall-clock time taken before hashing began; otherwise the
//!   digest is returned and nothing is stored. This is what makes a record sound. Userspace can't
//!   set ctime, so any change at or after that time (an in-place edit, a write during the hash, a
//!   new file on a reused inode) gives a later ctime than the stored one, and the stamp misses.
//!   A change with the stored ctime happened before hashing began, so the digest already covers
//!   it. A file changed in the last two seconds is simply hashed in full until it ages; pack files
//!   never are. What remains is a wall clock stepped back by more than the margin, and a
//!   filesystem that doesn't keep ctime at all (Windows reports none as 0, which never stores).
//!   Wave 1220b's review, P2-1: without the rule a same-size edit to the middle of a large file
//!   within one coarse tick (kernels before 6.13, FUSE, NFS, filesystems with no birth time)
//!   kept both the stamp and both end samples.
//! * A file of at most [`DIRECT_HASH_LIMIT`] bytes is hashed in full every time and never looked
//!   up.
//! * A larger file's key also carries a SHA-256 of its first and last [`KEY_SAMPLE`] bytes, read
//!   again after hashing. This is belt and braces only: most large jars' central directories are
//!   longer than the sample, and a facts file's member rows sit in the unsampled middle.
//! * The record name starts from [`KEY_VERSION`], so records stored before the rule are never read.
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Files up to this size are hashed in full on every call rather than cached. 1 MiB keeps the
/// per-launch cost small (the settled 198 pack: 124 of its 200 jars, 41 MB) while taking every
/// small facts file and jar out of the identity-reuse question entirely.
const DIRECT_HASH_LIMIT: u64 = 1 << 20;

/// Bytes read from each end of a larger file into its cache key. A jar's tail holds the *end* of
/// its central directory (54 of the settled pack's 76 jars over 1 MiB have a longer one); a facts
/// file's head holds its surface digest. A cheap extra check, not what makes a record sound.
const KEY_SAMPLE: u64 = 64 << 10;

/// How much older than the start of hashing a file's change time must be before its digest is
/// stored: git's racy-index rule, with room for coarse timestamp ticks (FAT's are 2 s for mtime;
/// Linux's are 1–10 ms before multigrain timestamps).
const RACY_MARGIN: Duration = Duration::from_secs(2);

/// The first bytes hashed into every record name. `v3`: records stored by 2f13c6956, before the
/// racy-git rule, must never answer.
const KEY_VERSION: &[u8] = b"v3\0";

/// What [`cached`] keys a record on: the identity fields as text, and the change time the racy-git
/// rule reads (`None` where the filesystem gives none, which never stores).
#[derive(PartialEq)]
struct Stamp {
    key: String,
    changed: Option<SystemTime>,
}

pub(crate) fn hash(mut file: fs::File) -> io::Result<[u8; 32]> {
    let mut h = Sha256::new();
    io::copy(&mut file, &mut h)?;
    Ok(h.finalize().into())
}

#[cfg(unix)]
fn identity(file: &fs::File) -> io::Result<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    // Birth time (statx on Linux) changes when an inode is reused for a new file; it is absent on
    // filesystems that don't record it, which leaves the other fields and the end sample.
    let born = m
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(-1, |d| d.as_nanos() as i128);
    let changed = u64::try_from(m.ctime())
        .ok()
        .map(|s| UNIX_EPOCH + Duration::new(s, m.ctime_nsec() as u32));
    Ok(Stamp {
        key: format!(
            "{}:{}:{}:{}:{}:{}:{}:{}",
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
            born
        ),
        changed,
    })
}

#[cfg(windows)]
fn identity(file: &fs::File) -> io::Result<Stamp> {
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
    // ChangeTime counts 100 ns from 1601-01-01; a filesystem that doesn't keep it reports 0.
    const UNIX_EPOCH_AS_FILETIME: i64 = 116_444_736_000_000_000;
    let changed = basic
        .ChangeTime
        .checked_sub(UNIX_EPOCH_AS_FILETIME)
        .filter(|_| basic.ChangeTime > 0)
        .and_then(|ticks| u64::try_from(ticks).ok())
        .map(|ticks| UNIX_EPOCH + Duration::from_nanos(ticks.saturating_mul(100)));
    Ok(Stamp {
        key: format!(
            "{}:{:x?}:{}:{}:{}",
            id.VolumeSerialNumber,
            id.FileId.Identifier,
            file.metadata()?.len(),
            basic.LastWriteTime,
            basic.ChangeTime
        ),
        changed,
    })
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
    // Taken before anything is read: an earlier start only makes the racy-git rule stricter.
    cached_with(dir, path, identity, SystemTime::now())
}

/// [`cached`] with the identity stamp and the start-of-hashing time supplied, so tests can stand
/// in for the worst case the real stamp allows (two contents under one stamp, in one tick).
fn cached_with(
    dir: &Path,
    path: &Path,
    identity: impl Fn(&fs::File) -> io::Result<Stamp>,
    started: SystemTime,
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
            .chain_update(KEY_VERSION)
            .chain_update(stamp.key.as_bytes())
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
    // The racy-git rule (module docs): only a file whose last change is safely before the start
    // of hashing may answer later lookups.
    let settled = stamp
        .changed
        .and_then(|changed| changed.checked_add(RACY_MARGIN))
        .is_some_and(|safe| safe <= started);
    if !settled {
        return Ok(digest);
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

    /// One identity for every file, last changed long ago: the worst case the real identity
    /// allows for a settled file, an inode reused for a new file of the same length within one
    /// timestamp tick (or a same-length in-place rewrite within one tick).
    fn reused(_: &fs::File) -> io::Result<Stamp> {
        Ok(Stamp {
            key: "dev:ino:len:mtime:ctime:born".into(),
            changed: Some(UNIX_EPOCH + Duration::from_secs(1_000_000)),
        })
    }

    fn sha(bytes: &[u8]) -> [u8; 32] {
        Sha256::digest(bytes).into()
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn records(cache: &Path) -> usize {
        fs::read_dir(cache).unwrap().count()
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
        let now = SystemTime::now();
        assert_eq!(cached_with(&cache, &pa, reused, now).unwrap(), sha(&a));
        assert_eq!(cached_with(&cache, &pb, reused, now).unwrap(), sha(&b));
        assert_eq!(records(&cache), 0, "cached a small file");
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
        let now = SystemTime::now();
        assert_eq!(cached_with(&cache, &pa, reused, now).unwrap(), sha(&a));
        assert_eq!(cached_with(&cache, &pt, reused, now).unwrap(), sha(&tail));
        assert_eq!(cached_with(&cache, &ph, reused, now).unwrap(), sha(&head));
        assert_eq!(records(&cache), 3);
        assert_eq!(cached_with(&cache, &pa, reused, now).unwrap(), sha(&a));
        assert_eq!(records(&cache), 3, "the repeat was not a hit");
    }

    /// The racy-git rule (wave 1220b review, P2-1): a large file edited in place in its middle,
    /// keeping its length, its identity stamp (one coarse tick: the stub gives both reads the same
    /// stamp and change time) and both end samples, gets its fresh digest. Nothing is stored
    /// while the change time is within the margin of the start of hashing; at the margin it is.
    #[test]
    fn a_same_tick_middle_edit_gets_the_fresh_digest() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir(&cache).unwrap();
        let started = SystemTime::now();
        let tick = |changed: SystemTime| {
            move |_: &fs::File| {
                Ok(Stamp {
                    key: "dev:ino:len:mtime:ctime:born".into(),
                    changed: Some(changed),
                })
            }
        };
        let len = 2 << 20;
        let a = vec![7u8; len];
        let path = write(dir.path(), "facts", &a);
        let just_now = tick(started - Duration::from_millis(1));
        assert_eq!(
            cached_with(&cache, &path, just_now, started).unwrap(),
            sha(&a)
        );
        // Same length, same ends, one byte changed in place in the middle.
        let mut b = a.clone();
        b[len / 2] = 8;
        {
            let mut f = fs::OpenOptions::new().write(true).open(&path).unwrap();
            f.seek(SeekFrom::Start(len as u64 / 2)).unwrap();
            f.write_all(&[8]).unwrap();
        }
        assert_eq!(fs::read(&path).unwrap(), b);
        assert_eq!(
            cached_with(&cache, &path, just_now, started).unwrap(),
            sha(&b)
        );
        assert_eq!(records(&cache), 0, "stored a record inside the racy margin");
        let aged = tick(started - RACY_MARGIN);
        assert_eq!(cached_with(&cache, &path, aged, started).unwrap(), sha(&b));
        assert_eq!(records(&cache), 1, "a settled file was not stored");
    }

    /// A record stored before the racy-git rule (2f13c6956's name: no [`KEY_VERSION`]) is never
    /// read, even when it is well formed for the file's current stamp and ends.
    #[test]
    fn a_record_from_before_the_rule_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir(&cache).unwrap();
        let bytes = vec![7u8; 2 << 20];
        let path = write(dir.path(), "jar", &bytes);
        let file = fs::File::open(&path).unwrap();
        let old_name = format!(
            "{:x}",
            Sha256::new()
                .chain_update(reused(&file).unwrap().key.as_bytes())
                .chain_update([0])
                .chain_update(ends(&file).unwrap())
                .finalize()
        );
        let stale = [9u8; 32];
        let checksum = Sha256::new()
            .chain_update(&old_name)
            .chain_update(stale)
            .finalize();
        fs::write(cache.join(&old_name), [&stale[..], &checksum[..]].concat()).unwrap();
        let now = SystemTime::now();
        assert_eq!(
            cached_with(&cache, &path, reused, now).unwrap(),
            sha(&bytes)
        );
    }

    /// The real identity is what [`cached`] uses: a large file gets its true digest, twice, and a
    /// file written just now is not stored (its change time is inside the margin).
    #[test]
    fn the_real_identity_answers_the_file_s_digest() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir(&cache).unwrap();
        let bytes: Vec<u8> = (0..(3u32 << 19)).map(|i| (i % 251) as u8).collect();
        let path = write(dir.path(), "big", &bytes);
        assert_eq!(cached(&cache, &path).unwrap(), sha(&bytes));
        assert_eq!(cached(&cache, &path).unwrap(), sha(&bytes));
        assert_eq!(records(&cache), 0, "stored a file changed just now");
    }
}

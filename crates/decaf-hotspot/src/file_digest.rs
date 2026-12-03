//! Content digests for host-owned, immutable pack files on a local filesystem.
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub(crate) fn hash(mut file: fs::File) -> io::Result<[u8; 32]> {
    let mut h = Sha256::new();
    io::copy(&mut file, &mut h)?;
    Ok(h.finalize().into())
}

#[cfg(unix)]
fn identity(file: &fs::File) -> io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    Ok(format!(
        "{}:{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec()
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

pub(crate) fn cached(dir: &Path, path: &Path) -> io::Result<[u8; 32]> {
    let file = fs::File::open(path)?;
    let Ok(stamp) = identity(&file) else {
        return hash(file);
    };
    let name = format!("{:x}", Sha256::digest(stamp.as_bytes()));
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
    if identity(&file)? != stamp {
        return Err(io::Error::other("file changed during hashing"));
    }
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    stage.write_all(&digest)?;
    stage.write_all(&checksum(&digest))?;
    stage.persist(entry)?;
    Ok(digest)
}

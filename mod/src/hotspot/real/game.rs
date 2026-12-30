//! The user's game jar: the `server.jar` that bundles the pinned 26.3 game and its libraries.

use crate::hotspot::loader::builtin_roots::INDEX_GAME_JAR_SHA256;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Where the bundle holds the game jar that the loader extracts and runs.
const BUNDLED: &str = "META-INF/versions/26.3/server-26.3.jar";

#[derive(Clone, Debug)]
pub(super) struct Checked {
    pub path: PathBuf,
    /// The bundle's own SHA-256, for the report. Only the game jar inside is pinned.
    pub sha256: String,
}

pub(super) fn sha256(mut from: impl Read) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let n = from.read(&mut buffer)?;
        if n == 0 {
            return Ok(format!("{:x}", hash.finalize()));
        }
        hash.update(&buffer[..n]);
    }
}

/// Accept `path` only as the bundle of the pinned game jar. The stop and the names in
/// [`super::GAME`] are facts of that game jar and of no other.
pub(super) fn check(path: &Path) -> Result<Checked, String> {
    check_against(path, INDEX_GAME_JAR_SHA256)
}

fn check_against(path: &Path, expected: &str) -> Result<Checked, String> {
    let fail = |e: &dyn std::fmt::Display| format!("the game jar {}: {e}", path.display());
    let path_text = super::text(path)?;
    if !path.is_file() {
        return Err(fail(&"no such file"));
    }
    let open = || File::open(path).map_err(|e| fail(&e));
    let whole = sha256(open()?).map_err(|e| fail(&e))?;
    let mut jar = zip::ZipArchive::new(open()?).map_err(|e| fail(&e))?;
    let found = match jar.by_name(BUNDLED) {
        Ok(entry) => sha256(entry).map_err(|e| fail(&e))?,
        Err(_) if whole == expected => {
            return Err(fail(
                &"this is the bare game jar; give the server.jar that also bundles its libraries",
            ));
        }
        Err(_) => return Err(fail(&format!("it bundles no {BUNDLED}"))),
    };
    if found != expected {
        return Err(fail(&format!(
            "its game jar has SHA-256 {found}, not the pinned {expected}"
        )));
    }
    Ok(Checked {
        path: PathBuf::from(path_text),
        sha256: whole,
    })
}

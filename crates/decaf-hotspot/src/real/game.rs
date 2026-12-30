//! The user's game jar: the `server.jar` that bundles the pinned 26.3 game and its libraries.

use crate::loader::builtin_roots::INDEX_GAME_JAR_SHA256;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn only_the_bundle_of_the_pinned_game_jar_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let game = zip_of(&[("a", b"game")]);
        let expected = format!("{:x}", Sha256::digest(&game));
        let ask = |name: &str, bytes: Option<&[u8]>| {
            let path = dir.path().join(name);
            if let Some(bytes) = bytes {
                std::fs::write(&path, bytes).unwrap();
            }
            check_against(&path, &expected)
        };
        let bundle = zip_of(&[(BUNDLED, &game)]);
        let taken = ask("server.jar", Some(&bundle)).unwrap();
        assert_eq!(taken.sha256, format!("{:x}", Sha256::digest(&bundle)));
        for (name, bytes, says) in [
            ("missing.jar", None, "no such file"),
            ("bare.jar", Some(game.clone()), "bare game jar"),
            ("empty.jar", Some(zip_of(&[("b", b"x")])), "bundles no"),
            (
                "other.jar",
                Some(zip_of(&[(BUNDLED, b"another game")])),
                "not the pinned",
            ),
            ("text.jar", Some(b"text".to_vec()), "game jar"),
        ] {
            let why = ask(name, bytes.as_deref()).unwrap_err();
            assert!(why.contains(says), "{name}: {why}");
        }
        // The real pin refuses the same bundle.
        assert!(check(&taken.path).unwrap_err().contains("not the pinned"));
    }
}

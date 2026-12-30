//! What a launch did to its game folder: every file before and after, compared.
//!
//! `eula.txt` in the game folder is the user's statement and the game's to read. It is listed by
//! its size and times alone; Decaf never opens it.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Files larger than this are told apart by identity before the launch, not by content.
const HASHED_BEFORE: u64 = 1 << 20;

pub(super) const EULA: &str = "eula.txt";

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Seen {
    size: u64,
    inode: u64,
    changed_ns: i128,
    written_ns: i128,
    sha256: Option<String>,
    link: Option<String>,
}

/// The files of a folder by relative path, and its folders.
#[derive(Clone, Debug, Default)]
pub(super) struct Folder {
    files: BTreeMap<String, Seen>,
    folders: std::collections::BTreeSet<String>,
    root: std::path::PathBuf,
}

/// Read `root`. Links are named and never followed.
pub(super) fn scan(root: &Path) -> Result<Folder, String> {
    let mut found = Folder {
        root: root.into(),
        ..Folder::default()
    };
    let mut open = vec![root.to_owned()];
    while let Some(folder) = open.pop() {
        // A file or folder may go while the launch's own threads still run.
        let Ok(entries) = std::fs::read_dir(&folder) else {
            if folder == root {
                return Err(format!("{}: not a readable folder", root.display()));
            }
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let name = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            if meta.is_dir() {
                found.folders.insert(name);
                open.push(path);
                continue;
            }
            let sha256 = (meta.is_file() && meta.len() <= HASHED_BEFORE && name != EULA)
                .then(|| digest(&path))
                .flatten();
            found.files.insert(
                name,
                Seen {
                    size: meta.len(),
                    inode: meta.ino(),
                    changed_ns: i128::from(meta.ctime()) * 1_000_000_000
                        + i128::from(meta.ctime_nsec()),
                    written_ns: i128::from(meta.mtime()) * 1_000_000_000
                        + i128::from(meta.mtime_nsec()),
                    sha256,
                    link: meta
                        .is_symlink()
                        .then(|| std::fs::read_link(&path).ok())
                        .flatten()
                        .map(|to| to.to_string_lossy().into_owned()),
                },
            );
        }
    }
    Ok(found)
}

fn digest(path: &Path) -> Option<String> {
    super::game::sha256(std::fs::File::open(path).ok()?).ok()
}

/// Every file `after` has that `before` had not, or had another way, and every file gone. `state`
/// is `created`, `changed`, `rewritten` (the same bytes written again), `touched` or `deleted`.
/// `touched` is the same file with the same size and time of its last write, and another change time:
/// another link to it, or other permissions. A large file that something wrote and then gave its old
/// time back reads the same; its content before the launch is not known.
pub(super) fn changes(before: &Folder, after: &Folder) -> Value {
    let mut rows = Vec::new();
    for (name, now) in &after.files {
        let was = before.files.get(name);
        if was == Some(now) {
            continue;
        }
        let sha256 = match &now.sha256 {
            Some(sha256) => Some(sha256.clone()),
            None if name == EULA || now.link.is_some() => None,
            None => digest(&after.root.join(name)),
        };
        let state = match was {
            None => "created",
            Some(was)
                if (was.inode, was.size, was.written_ns)
                    == (now.inode, now.size, now.written_ns)
                    && (was.sha256.is_none() || was.sha256 == sha256) =>
            {
                "touched"
            }
            Some(was) if was.sha256.is_some() && was.sha256 == sha256 => "rewritten",
            Some(_) => "changed",
        };
        let mut row = json!({"file": name, "state": state, "bytes": now.size, "sha256": sha256});
        if let Some(link) = &now.link {
            row["link"] = json!(link);
        }
        rows.push(row);
    }
    for name in before.files.keys() {
        if !after.files.contains_key(name) {
            rows.push(json!({"file": name, "state": "deleted", "bytes": null, "sha256": null}));
        }
    }
    let folders: Vec<&String> = after.folders.difference(&before.folders).collect();
    json!({"files": rows, "folders_created": folders})
}

/// Whether the launch left `eula.txt` as it was, present or absent.
pub(super) fn eula_untouched(before: &Folder, after: &Folder) -> bool {
    before.files.get(EULA) == after.files.get(EULA)
}

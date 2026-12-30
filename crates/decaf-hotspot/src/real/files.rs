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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_compared_by_content() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            // Another file each time, so that its identity differs whatever the clock says.
            let _ = std::fs::remove_file(&path);
            std::fs::write(path, text).unwrap();
        };
        for name in [
            "config/same",
            "config/again",
            "config/new_text",
            "config/gone",
            "mods/small.jar",
        ] {
            write(name, "a");
        }
        write("mods/large.jar", &"a".repeat(HASHED_BEFORE as usize + 1));
        write(EULA, "eula=false");
        let before = scan(dir.path()).unwrap();
        assert_eq!(
            changes(&before, &scan(dir.path()).unwrap())["files"],
            json!([])
        );
        let keep = dir.path().join("kept-inode");
        std::fs::hard_link(dir.path().join("config/again"), keep).unwrap();
        write("config/again", "a");
        write("config/new_text", "b");
        write("logs/latest.log", "x");
        // Another process links the mod jars elsewhere: their change times move, nothing else.
        let elsewhere = tempfile::tempdir_in(dir.path().parent().unwrap()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        for name in ["small.jar", "large.jar"] {
            let from = dir.path().join("mods").join(name);
            std::fs::hard_link(from, elsewhere.path().join(name)).unwrap();
        }
        std::fs::remove_file(dir.path().join("config/gone")).unwrap();
        std::fs::remove_file(dir.path().join("kept-inode")).unwrap();
        let after = scan(dir.path()).unwrap();
        let found = changes(&before, &after);
        let state = |name: &str| {
            found["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["file"] == name)
                .map(|row| row["state"].as_str().unwrap().to_owned())
        };
        assert_eq!(state("config/same"), None);
        assert_eq!(state("config/again").as_deref(), Some("rewritten"));
        assert_eq!(state("config/new_text").as_deref(), Some("changed"));
        assert_eq!(state("config/gone").as_deref(), Some("deleted"));
        assert_eq!(state("logs/latest.log").as_deref(), Some("created"));
        assert_eq!(state("mods/small.jar").as_deref(), Some("touched"));
        assert_eq!(state("mods/large.jar").as_deref(), Some("touched"));
        assert_eq!(found["folders_created"], json!(["logs"]));
        assert!(eula_untouched(&before, &after));
        assert_eq!(state(EULA), None);
        write(EULA, "eula=other");
        let after = scan(dir.path()).unwrap();
        assert!(!eula_untouched(&before, &after));
        let row = &changes(&before, &after)["files"];
        let row = row.as_array().unwrap().iter().find(|r| r["file"] == EULA);
        assert_eq!(row.unwrap()["sha256"], Value::Null, "never opened");
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        assert!(scan(Path::new("/nonexistent-real-startup")).is_err());
    }
}

//! `Files.readAttributes(path, BasicFileAttributes.class)`, `Files.isDirectory`
//! / `isRegularFile` and `File.isDirectory` / `isFile`, answered from the file
//! model as JDK 25 answers them on Linux.
//!
//! night-config's `FileWatcher.addOrPutWatch` (Forge Config API Port's
//! `ConfigTracker.openConfig`) asks `Files.readAttributes(path,
//! BasicFileAttributes.class).isDirectory()` of the config it just wrote. The
//! call was counted and answered null, so the very next `isDirectory()` threw
//! an NPE (scholar, particular and ArmorPoser on the #124 stack). `Files
//! .isDirectory`/`isRegularFile` answered false for every path, uncounted, and
//! `File.isDirectory` false and `File.isFile` true for a directory the run
//! made: silent wrong answers for paths the model holds.
//!
//! **What the model knows.** It keeps the files a jar host wrote (`io_files`) and,
//! since this module, the directories it made (`io_dirs`: `createDirectory`,
//! `createDirectories`, `File.mkdir`, `File.mkdirs`). A path is
//!
//! * a directory when the run made it, when it is the working directory
//!   (`""`, `"."`), when it is the parent (at any depth) of a file or
//!   directory the model holds, or when it is one of the folders the
//!   loader hands out (`/horizon/game`, `/horizon/config`, `/horizon/mods`,
//!   `/horizon/defaultconfigs`) or one of their parents: a game always has
//!   those;
//! * a regular file when the run wrote it. Jar resources live on a separate class path.
//! * missing otherwise. The model's filesystem holds nothing else
//!   (`Files.exists` answers false for every other path), so JDK 25 throws
//!   `NoSuchFileException(<path>)`.
//!
//! **`Path.toRealPath()`** answers an absolute path in normal form that
//! exists with itself (the model has no links), and throws as JDK 25 does
//! for a missing one; see [`Runtime::real_path`].
//!
//! **`readAttributes(path, type, options...)`**, checked against JDK 25.0.5
//! (Temurin, `UnixFileSystemProvider.readAttributes` and a program run on
//! elysium):
//!
//! * a null path throws the helpful NPE `Cannot invoke
//!   "java.nio.file.Path.getFileSystem()" because "path" is null`;
//! * a null `type` throws a bare NPE; any type but `BasicFileAttributes` or
//!   `PosixFileAttributes` throws a bare `UnsupportedOperationException`;
//!   `PosixFileAttributes` (owner, group, permissions) is counted;
//! * a `LinkOption` is counted (the model has no constant for one);
//! * a missing path throws `NoSuchFileException(<path>)`;
//! * otherwise a new attributes object (`readAttributes` twice gives two
//!   objects), a snapshot taken at the call.
//!
//! On that object, `isDirectory`, `isRegularFile`, `isSymbolicLink` (false:
//! the model has no links) and `isOther` (false) are exact. `size`,
//! `lastModifiedTime`, `lastAccessTime`, `creationTime` and `fileKey` are
//! counted. The model keeps decoded text and each writer's encoded bytes. File.length
//! uses the latter, so UTF-8 and the six standard JDK charsets have their
//! Java byte lengths. Times and the inode belong to the machine.
//!
//! UTF-16 writer makes `"ab"` six bytes long). A directory's size is the
//! filesystem's (8192 on the oracle's). Times and the inode belong to the
//! machine.

use super::*;

const FILES: &str = "java/nio/file/Files";
const BASIC: &str = "java/nio/file/attribute/BasicFileAttributes";
const POSIX: &str = "java/nio/file/attribute/PosixFileAttributes";
/// The class JDK 25's `readAttributes(path, BasicFileAttributes.class)`
/// answers on Linux.
const ATTRIBUTES_CLASS: &str = "sun/nio/fs/UnixFileAttributes$UnixAsBasicFileAttributes";
/// The synthetic field holding a snapshot's kind (`1` directory, `0` file).
const DIRECTORY_FIELD: &str = "#isDirectory";

/// The folders the loader answers `getGameDir`/`getConfigDir`/`getModsDir`
/// (and NeoForge's `FMLPaths`) with.
pub(crate) const LOADER_DIRECTORIES: &[&str] = &[
    "/horizon/game",
    "/horizon/config",
    "/horizon/mods",
    "/horizon/defaultconfigs",
];

/// What [`Runtime::delete_path`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Deletion {
    Deleted,
    Missing,
    /// A directory that still holds entries: `DirectoryNotEmptyException`.
    NotEmpty,
    /// A loader folder or the working directory, whose contents are the game's.
    Unknown,
}

/// What the file model knows a path to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileKind {
    Directory,
    RegularFile,
    Missing,
}

fn thrown(class: &str, message: Option<String>) -> NativeError {
    NativeError::UncaughtException {
        class: class.into(),
        message,
        frame: None,
    }
}

/// The NPE `Files.provider(path)` throws for a null path.
fn null_path() -> NativeError {
    thrown(
        "java/lang/NullPointerException",
        Some(
            "Cannot invoke \"java.nio.file.Path.getFileSystem()\" because \"path\" is null".into(),
        ),
    )
}

/// Whether `ancestor` is a proper parent of `path`, by path text.
pub(crate) fn is_parent_of(ancestor: &str, path: &str) -> bool {
    let ancestor = ancestor.trim_end_matches('/');
    path.strip_prefix(ancestor)
        .is_some_and(|rest| rest.starts_with('/') && rest.len() > 1)
        || (ancestor.is_empty() && path.starts_with('/') && path.len() > 1)
}

impl<H: Host> Runtime<'_, H> {
    /// What `path` is in the file model (see the module docs).
    pub(crate) fn file_kind(&mut self, path: &str) -> FileKind {
        let absolute = host_path::sandbox_canonical(path);
        let path = absolute.trim_end_matches('/');
        // The working directory (`Path.of("")`, `Path.of(".")`) always exists.
        if path.is_empty()
            || path == "."
            || self.io_dirs.contains(path)
            || LOADER_DIRECTORIES
                .iter()
                .any(|root| *root == path || is_parent_of(path, root))
            || self.io_dirs.iter().any(|known| is_parent_of(path, known))
            || self.io_files.keys().any(|known| is_parent_of(path, known))
        {
            return FileKind::Directory;
        }
        if self.io_files.contains_key(path) {
            return FileKind::RegularFile;
        }
        FileKind::Missing
    }

    /// Whether a proper ancestor of the canonical `path` is a regular file the model holds:
    /// Java then fails any call below it with `ENOTDIR` (`FileSystemException: <path>: Not a
    /// directory`, or `(Not a directory)` for a stream), not the "missing" the model says.
    pub(crate) fn fs_under_file(&mut self, path: &str) -> bool {
        let mut ancestor = path;
        while let Some((parent, _)) = ancestor.rsplit_once('/') {
            if parent.is_empty() {
                break;
            }
            if self.file_kind(parent) == FileKind::RegularFile {
                return true;
            }
            ancestor = parent;
        }
        false
    }

    /// Whether a `Files` or `File` call named `name` on the path `display` (as the program
    /// spelt it) is counted, never answered. The model answers a path whose text says which file
    /// it names (`io_plain_path`: no `..`, last `.`, NUL, empty segment or over-long name, which
    /// the file system resolves by the directories it passes through, not by the text), and
    /// beyond that only the states it can tell from what it holds:
    ///
    /// * `createFile`, `createDirectory`: a missing target below a directory the model knows
    ///   (Java throws `FileAlreadyExistsException`, `NoSuchFileException` or `Not a directory`
    ///   for the rest);
    /// * `createDirectories`: a directory that exists, or a missing target none of whose
    ///   ancestors is a file (a file, or a path below one, is Java's exception);
    /// * `delete`, `deleteIfExists`: a missing path below a file is `Not a directory`.
    pub(crate) fn fs_path_refused(&mut self, name: &str, display: &str) -> bool {
        // The working directory itself (`.`, or the empty path for the kind queries) is a
        // directory that always exists: the kind queries on it are answered.
        if (display == "." || display.is_empty())
            && matches!(name, "isRegularFile" | "isDirectory" | "readAttributes")
        {
            return false;
        }
        if !Self::io_plain_path(display) {
            return true;
        }
        let path = host_path::sandbox_canonical(display);
        match name {
            "createFile" | "createDirectory" => {
                self.file_kind(&path) != FileKind::Missing || !self.io_parent_is_directory(&path)
            }
            "createDirectories" => match self.file_kind(&path) {
                FileKind::Directory => false,
                FileKind::RegularFile => true,
                FileKind::Missing => self.fs_under_file(&path),
            },
            "delete" | "deleteIfExists" => {
                self.file_kind(&path) == FileKind::Missing && self.fs_under_file(&path)
            }
            _ => false,
        }
    }

    /// The `Files` calls on one path whose answer depends on what the path is (the file
    /// system's), which [`Self::fs_path_refused`] holds to plain paths.
    pub(crate) fn fs_files_call(name: &str) -> bool {
        matches!(
            name,
            "exists"
                | "notExists"
                | "isRegularFile"
                | "isDirectory"
                | "isReadable"
                | "isSymbolicLink"
                | "isExecutable"
                | "readAttributes"
                | "delete"
                | "deleteIfExists"
                | "createFile"
                | "createDirectory"
                | "createDirectories"
        )
    }

    /// Delete `path` from the model as a JDK 25 `unlink`/`rmdir` would: a
    /// missing path and a directory that still holds entries are left alone.
    /// A loader folder's contents are the game's, so deleting one is
    /// [`Deletion::Unknown`].
    pub(crate) fn delete_path(&mut self, path: &str) -> Deletion {
        let absolute = host_path::sandbox_canonical(path);
        let path = absolute.trim_end_matches('/');
        match self.file_kind(path) {
            FileKind::Missing => return Deletion::Missing,
            FileKind::Directory => {
                if LOADER_DIRECTORIES
                    .iter()
                    .any(|root| *root == path || is_parent_of(path, root))
                    || path.is_empty()
                    || path == "."
                {
                    return Deletion::Unknown;
                }
                let holds = self.io_dirs.iter().any(|known| is_parent_of(path, known))
                    || self.io_files.keys().any(|known| is_parent_of(path, known));
                if holds {
                    return Deletion::NotEmpty;
                }
            }
            FileKind::RegularFile => {}
        }
        self.watch_deleted(path);
        self.io_dirs.remove(path);
        self.io_files.remove(path);
        self.io_file_bytes.remove(path);
        Deletion::Deleted
    }

    /// Answer `Files.readAttributes`/`isDirectory`/`isRegularFile` or a call on
    /// an attributes snapshot; `Ok(None)` for any other call.
    pub(super) fn invoke_file_attributes(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if let Some(marker) = receiver
            .and_then(crate::runtime::jar_object::object_key)
            .filter(|marker| crate::runtime::jar_object::key_class(marker) == Some(ATTRIBUTES_CLASS))
        {
            return self.attributes_call(r, marker);
        }
        // `UnixPath.equals`/`hashCode` are the path kind's row (`host_path.rs`).
        if r.owner == "java/nio/file/Path"
            && let Some(receiver) = receiver.filter(|value| host_path::path_key(value).is_some())
            && (r.name.as_str(), r.descriptor.as_str())
                == (
                    "toRealPath",
                    "([Ljava/nio/file/LinkOption;)Ljava/nio/file/Path;",
                )
        {
            return self.real_path(r, Some(receiver), args.first());
        }
        if r.owner != FILES {
            return Ok(None);
        }
        // A path inside a mod's own root is the jar's content, which
        // `jar_root_files` answers.
        if args
            .first()
            .is_some_and(|path| path_text(path).starts_with(library_dispatch::MOD_ROOT_PREFIX))
        {
            return Ok(None);
        }
        // A path the model cannot tell from the file system's (`fs_path_refused`) is counted.
        if Self::fs_files_call(&r.name)
            && r.descriptor.starts_with("(Ljava/nio/file/Path;")
            && let Some(path) = args
                .first()
                .filter(|path| !matches!(path, Value::Ref(None)))
            && self.fs_path_refused(&r.name, path_text(path))
        {
            return self.host.unknown_operand_call(r).map(Some);
        }
        match (r.name.as_str(), r.descriptor.as_str()) {
            (
                "readAttributes",
                "(Ljava/nio/file/Path;Ljava/lang/Class;[Ljava/nio/file/LinkOption;)Ljava/nio/file/attribute/BasicFileAttributes;",
            ) => self.read_attributes(r, args).map(Some),
            (
                "isDirectory" | "isRegularFile",
                "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
            ) => {
                let path = match StdHost::argument(r, args, 0)? {
                    Value::Ref(None) => return Err(null_path()),
                    value => path_text(value).to_owned(),
                };
                if !self.no_link_options(args.get(1)) {
                    return self.host.unknown_operand_call(r).map(Some);
                }
                let wanted = if r.name == "isDirectory" {
                    FileKind::Directory
                } else {
                    FileKind::RegularFile
                };
                Ok(Some(Value::Int(i32::from(self.file_kind(&path) == wanted))))
            }
            _ => Ok(None),
        }
    }

    /// `Path.toRealPath()`: the model has no links, so an absolute path in
    /// normal form that exists is its own real path. JDK 25 (`realpath(3)`)
    /// throws `NoSuchFileException(<path>)` for a missing path and
    /// `FileSystemException("<path>: Not a directory")` for one below a regular
    /// file. A relative path (the model has no working directory to resolve
    /// it against), a `.`/`..` segment and a `LinkOption` are counted.
    fn real_path(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        options: Option<&Value>,
    ) -> Result<Option<Value>, NativeError> {
        let Some(display_path) = receiver.and_then(host_path::path_key).map(str::to_owned) else {
            return Ok(None);
        };
        if display_path.starts_with(library_dispatch::MOD_ROOT_PREFIX) {
            return Ok(None);
        }
        if !self.no_link_options(options) || !self.host.sandbox_paths() {
            return self.host.unknown_operand_call(r).map(Some);
        }
        let path = host_path::sandbox_canonical(&display_path);
        if self.file_kind(&path) != FileKind::Missing {
            return Ok(Some(path_value(&path)));
        }
        let mut ancestor = path.as_str();
        while let Some((parent, _)) = ancestor.rsplit_once('/') {
            if parent.is_empty() {
                break;
            }
            if self.file_kind(parent) == FileKind::RegularFile {
                return Err(thrown(
                    "java/nio/file/FileSystemException",
                    Some(format!("{display_path}: Not a directory")),
                ));
            }
            ancestor = parent;
        }
        Err(thrown(
            "java/nio/file/NoSuchFileException",
            Some(display_path),
        ))
    }

    /// Whether `options`, a `LinkOption[]`, is empty. A `LinkOption` (the
    /// model has no constant for one, so the jar's value never reaches here)
    /// or a null array is counted by the caller.
    fn no_link_options(&mut self, options: Option<&Value>) -> bool {
        match options {
            None => true,
            Some(Value::Ref(None)) => false,
            Some(value) => self.array(value).is_ok_and(|items| {
                items.iter().all(|item| match item {
                    Value::Ref(Some(marker)) => {
                        marker.contains("java/nio/file/LinkOption/NOFOLLOW_LINKS")
                    }
                    _ => false,
                })
            }),
        }
    }

    fn read_attributes(&mut self, r: &MethodRef, args: &[Value]) -> Result<Value, NativeError> {
        let path = match StdHost::argument(r, args, 0)? {
            Value::Ref(None) => return Err(null_path()),
            value => path_text(value).to_owned(),
        };
        match StdHost::argument(r, args, 1)? {
            Value::Ref(None) => return Err(thrown("java/lang/NullPointerException", None)),
            class if crate::runtime::host_class::class_name(class) == Some(BASIC) => {}
            class if crate::runtime::host_class::class_name(class) == Some(POSIX) => {
                return self.host.unknown_operand_call(r);
            }
            _ => return Err(thrown("java/lang/UnsupportedOperationException", None)),
        }
        if !self.no_link_options(args.get(2)) {
            return self.host.unknown_operand_call(r);
        }
        let directory = match self.file_kind(&path) {
            FileKind::Missing => {
                return Err(thrown("java/nio/file/NoSuchFileException", Some(path)));
            }
            kind => kind == FileKind::Directory,
        };
        let snapshot = self.new_object(ATTRIBUTES_CLASS);
        if let Some(marker) = expect_ref(&snapshot) {
            self.fields.insert(
                format!("{marker}|{DIRECTORY_FIELD}"),
                Value::Int(i32::from(directory)),
            );
        }
        Ok(snapshot)
    }

    /// A call on a snapshot `read_attributes` made.
    fn attributes_call(
        &mut self,
        r: &MethodRef,
        marker: &str,
    ) -> Result<Option<Value>, NativeError> {
        let directory = matches!(
            self.fields.get(&format!("{marker}|{DIRECTORY_FIELD}")),
            Some(Value::Int(1))
        );
        Ok(Some(match (r.name.as_str(), r.descriptor.as_str()) {
            ("isDirectory", "()Z") => Value::Int(i32::from(directory)),
            ("isRegularFile", "()Z") => Value::Int(i32::from(!directory)),
            ("isSymbolicLink" | "isOther", "()Z") => Value::Int(0),
            // Bytes, times and the inode are not the model's to know.
            ("size", "()J")
            | (
                "lastModifiedTime" | "lastAccessTime" | "creationTime",
                "()Ljava/nio/file/attribute/FileTime;",
            )
            | ("fileKey", "()Ljava/lang/Object;") => {
                return self.host.unknown_operand_call(r).map(Some);
            }
            _ => return Ok(None),
        }))
    }
}

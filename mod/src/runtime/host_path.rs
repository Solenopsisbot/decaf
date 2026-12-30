//! `java.nio.file.Path` and NeoForge's `FMLPaths` constants as host handles
//! (#156 P2), written from the JDK 25 sources (`sun.nio.fs.UnixPath`) and
//! checked against a Java 25 run (`tests/fixture_host_values_p2.rs`).
//!
//! A path used to be the text `path:<p>`, so the jar string `"path:/x"` was
//! the path `/x` to every reader (`Files.exists("path:/x"...)` aside, it
//! printed as `/x`, was `instanceof Path` and `equals` the real path).
//!
//! * **Path**: key = the path text as `UnixPath` keeps it
//!   (`normalizeAndCheck`: repeated slashes one, no trailing slash but the
//!   root's), so two spellings of one path are one key, which is exactly what
//!   `UnixPath.equals` compares (the bytes of that text). Class
//!   `sun/nio/fs/UnixPath`. Not canonical: `Path.of("x")` twice is two
//!   objects. `hashCode` is `UnixPath.hashCode` over the path's bytes in
//!   `sun.jnu.encoding`; that encoding is the machine's locale, so a non-ASCII
//!   path's hash is counted (only ASCII is the same everywhere).
//! * **FMLPaths**: an enum constant of `net.neoforged.fml.loading.FMLPaths`,
//!   key = its name (`GAMEDIR`). Canonical. `toString` is `Enum.toString`
//!   (the name: `FMLPaths` does not override it), `hashCode` the identity
//!   hash (counted). `get()` answers the virtual root the loader hands out
//!   (`neoforge_loader.rs`).

use crate::runtime::Value;
use crate::runtime::host_ref::{ClassHierarchy, HostKind, HostRef, Methods, instance_of_class};

/// `self == other` as `Object.equals` answers it: `None` when only the JVM
/// knows (equal keys of a kind that is not canonical, two constructions).
pub(crate) fn identity_equals(handle: &HostRef, other: &Value) -> Option<bool> {
    match other {
        Value::Host(other) => handle.same_object(other),
        _ => Some(false),
    }
}

/// `UnixPath`'s supertypes (and itself), for `instanceof`/`checkcast`.
const PATH_TYPES: &[&str] = &[
    "sun/nio/fs/UnixPath",
    "java/nio/file/Path",
    "java/lang/Comparable",
    "java/lang/Iterable",
    "java/nio/file/Watchable",
    "java/lang/Object",
];

/// A path as `UnixPath` (and `java.io.File`'s `UnixFileSystem.normalize`)
/// keeps it: repeated slashes collapsed and a trailing slash dropped, the
/// root `/` kept.
/// The virtual working directory used by the census backend. Relative paths
/// are resolved here and never touch the process filesystem.
pub(crate) const SANDBOX_CWD: &str = "/horizon/game";

/// Resolve a path against the virtual sandbox cwd. This is the absolute path
/// Java's File.getAbsolutePath/Path.toAbsolutePath sees for this host.
/// The model has no links, so callers use the same value for canonical paths.
pub(crate) fn sandbox_absolute(path: &str) -> String {
    let path = unix_normal(path);
    if path.is_empty() {
        return SANDBOX_CWD.into();
    }
    if path.starts_with('/') {
        path
    } else {
        format!("{SANDBOX_CWD}/{path}")
    }
}

/// The directories `raw`'s `..` segments leave that are neither the file `raw` names nor above
/// it, absolute, in order: what the call depends on besides its file (`config/new/../a` needs
/// `config/new`). A directory above the file is part of the file's own path, and a `.` stays on it.
pub(crate) fn dot_dot_directories(raw: &str) -> Vec<String> {
    let mut left = Vec::new();
    if !dotted(raw) {
        return left;
    }
    let file = sandbox_canonical(raw);
    let mut at = String::new();
    for segment in sandbox_absolute(raw).split('/').skip(1) {
        match segment {
            "." => {}
            ".." => {
                let above = file
                    .strip_prefix(&at)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
                if !above {
                    left.push(at.clone());
                }
                at.truncate(at.rfind('/').unwrap_or(0));
            }
            _ => {
                at.push('/');
                at.push_str(segment);
            }
        }
    }
    left
}

/// Lexically resolve dot segments for the sandbox's canonical path. No
/// symlinks exist in this backend, so Java's realpath result is this lexical
/// form for paths the kernel can walk. A file call is answered for a `.` or
/// `..` only after `Runtime::io_dot_segments_resolve` showed it can.
pub(crate) fn sandbox_canonical(path: &str) -> String {
    let absolute = sandbox_absolute(path);
    let mut parts: Vec<&str> = Vec::new();
    for part in absolute.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if !parts.is_empty() {
                    parts.pop();
                }
            }
            part => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

/// Whether `raw`, a path's text as Java holds it, is one the kernel takes segment by
/// segment: no empty segment, no NUL and no U+FFFD, and within Linux's `NAME_MAX` and
/// `PATH_MAX` as written. It may hold `.` and `..` segments ([`dotted`]).
pub(crate) fn well_formed(raw: &str) -> bool {
    const NAME_MAX: usize = 255;
    const PATH_MAX: usize = 4095;
    if raw.is_empty() || raw.contains(['\0', '\u{fffd}']) || raw.len() > PATH_MAX {
        return false;
    }
    let body = raw.strip_prefix('/').unwrap_or(raw);
    !body
        .split('/')
        .any(|segment| segment.is_empty() || segment.len() > NAME_MAX)
}

/// Whether `raw` holds a `.` or `..` segment.
pub(crate) fn dotted(raw: &str) -> bool {
    raw.split('/').any(|segment| matches!(segment, "." | ".."))
}

/// Whether `raw`'s last segment is `.` or `..`: the text then names a directory through
/// itself, which `rmdir` and `unlink` refuse where they take the directory's own name.
pub(crate) fn ends_in_dot(raw: &str) -> bool {
    matches!(raw.rsplit('/').next(), Some("." | ".."))
}

/// [`well_formed`] with no `.` or `..` segment: folding it ([`sandbox_canonical`]) drops
/// nothing.
pub(crate) fn strictly_spelled(raw: &str) -> bool {
    well_formed(raw) && !dotted(raw)
}

/// Recover the caller-facing spelling for an absolute sandbox path in an
/// exception message. Absolute paths outside the sandbox stay absolute.
pub(crate) fn sandbox_display(path: &str) -> String {
    path.strip_prefix(SANDBOX_CWD)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path)
        .to_owned()
}

pub(crate) fn unix_normal(path: &str) -> String {
    let mut normal = String::with_capacity(path.len());
    for c in path.chars() {
        if !(c == '/' && normal.ends_with('/')) {
            normal.push(c);
        }
    }
    if normal.len() > 1 && normal.ends_with('/') {
        normal.pop();
    }
    normal
}

/// Whether text a `Path` is made of encodes the same on every machine.
/// `UnixPath` encodes it in `sun.jnu.encoding`, the machine's locale: Java 25
/// threw `InvalidPathException` for `Path.of("/é")` under the POSIX locale and
/// made the path under `C.UTF-8`. Only ASCII is the same everywhere, so the
/// callers count a path made of anything else (and still answer it).
pub(crate) fn encodable(text: &str) -> bool {
    text.is_ascii()
}

/// A path's name elements as `UnixPath` counts them: the text between separators
/// (repeated and trailing ones ignored); the empty path is one empty name and the
/// root alone has none.
fn names(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return vec![""];
    }
    text.split('/').filter(|name| !name.is_empty()).collect()
}

/// `UnixPath.startsWith(Path)` for two ASCII paths with no NUL: both absolute or
/// both relative, and the prefix's names are the leading names of `path`
/// (whole names: `a/bc` does not start with `a/b`; the empty path is the one
/// empty name, so only the empty path starts with it). Purely lexical (no
/// filesystem, no `..` resolution).
pub(crate) fn starts_with(path: &str, prefix: &str) -> bool {
    path.starts_with('/') == prefix.starts_with('/') && names(path).starts_with(&names(prefix))
}

/// `Path.of(text)`: a new path object.
pub(crate) fn path_value(text: &str) -> Value {
    Value::Host(HostRef::new(HostKind::Path, unix_normal(text)))
}

/// The text of a `Path` handle, `None` for any other value.
pub(crate) fn path_key(value: &Value) -> Option<&str> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::Path => Some(handle.key()),
        _ => None,
    }
}

/// The path text a call's `Path` (or, for the `java.io` overloads that take
/// one, `String`) argument names: a path handle's text, a string as it is,
/// `""` for anything else. A string is never read as a path handle.
pub(crate) fn path_text(value: &Value) -> &str {
    match value {
        Value::Ref(Some(text)) => text,
        value => path_key(value).unwrap_or_default(),
    }
}

/// `UnixPath.hashCode`: `31 * h + (byte & 0xff)` over the path's bytes.
fn path_hash(path: &str) -> Option<i32> {
    path.is_ascii().then(|| {
        path.bytes().fold(0i32, |hash, byte| {
            hash.wrapping_mul(31).wrapping_add(i32::from(byte))
        })
    })
}

/// `UnixPath.compareTo`: the first differing byte's difference
/// (`b & 0xff`), else the length difference. Bytes are `sun.jnu.encoding`'s,
/// so only two ASCII paths compare the same everywhere; `None` (counted)
/// otherwise, or for anything that is no path (Java's `ClassCastException`).
fn path_compare(path: &str, other: &Value) -> Option<i32> {
    let other = path_key(other)?;
    if !path.is_ascii() || !other.is_ascii() {
        return None;
    }
    Some(
        path.bytes()
            .zip(other.bytes())
            .find(|(a, b)| a != b)
            .map_or(path.len() as i32 - other.len() as i32, |(a, b)| {
                i32::from(a) - i32::from(b)
            }),
    )
}

pub(crate) const PATH: Methods = Methods {
    to_string: |handle, _| Ok(Some(handle.key().to_owned())),
    hash_code: |handle, _| Ok(path_hash(handle.key())),
    // `obj instanceof UnixPath p && compareTo(p) == 0`: the same bytes.
    equals: |handle, other, _| Ok(Some(path_key(other) == Some(handle.key()))),
    instance_of: |_, wanted, _| Some(PATH_TYPES.contains(&wanted)),
    crosses_jars: |_, _| true,
    compare_to: Some(|handle, other, _| Ok(path_compare(handle.key(), other))),
};

/// `FMLPaths`.
pub(crate) const FML_PATHS_CLASS: &str = "net/neoforged/fml/loading/FMLPaths";

/// `FMLPaths.<name>`, for the constants the loader answers.
pub(crate) fn fml_path_value(name: &str) -> Value {
    Value::Host(HostRef::new(HostKind::FmlPath, name))
}

/// The constant's name, `None` for any other value.
pub(crate) fn fml_path_name(value: &Value) -> Option<&str> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::FmlPath => Some(handle.key()),
        _ => None,
    }
}

pub(crate) const FML_PATHS: Methods = Methods {
    to_string: |handle, _| Ok(Some(handle.key().to_owned())),
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| Ok(identity_equals(handle, other)),
    instance_of: fml_paths_instance_of,
    crosses_jars: |_, _| true,
    // `Enum.compareTo` is the ordinal difference; the model keeps no
    // ordinals for `FMLPaths`: counted.
    compare_to: None,
};

/// An enum constant: its class, `Enum` and `Enum`'s interfaces.
fn fml_paths_instance_of(
    handle: &HostRef,
    wanted: &str,
    hierarchy: &dyn ClassHierarchy,
) -> Option<bool> {
    if matches!(
        wanted,
        "java/lang/Enum"
            | "java/lang/Comparable"
            | "java/io/Serializable"
            | "java/lang/constant/Constable"
    ) {
        return Some(true);
    }
    instance_of_class(handle, wanted, hierarchy)
}

#[cfg(test)]
mod tests {
    use super::dot_dot_directories;

    #[test]
    fn only_a_directory_beside_the_file_is_a_separate_dependency() {
        for (path, left) in [
            ("./config/a.json", &[][..]),
            ("config/./a.json", &[]),
            ("config/sub/../sub/a.json", &[]),
            ("config/sub/..", &["/horizon/game/config/sub"]),
            ("config/new/../a.json", &["/horizon/game/config/new"]),
            (
                "saves/a/b/../../c",
                &["/horizon/game/saves/a/b", "/horizon/game/saves/a"],
            ),
        ] {
            assert_eq!(dot_dot_directories(path), left, "{path}");
        }
    }
}

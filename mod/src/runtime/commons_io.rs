//! The Commons IO file-text calls a config bootstrap writes its defaults
//! through (`write`/`writeStringToFile`, with or without a `Charset`) and
//! reads them back with.
//!
//! BiomesOPlenty checks for its `biome_toggles.json`, writes the defaults
//! when it is absent, then reads the file back and parses it. The runtime's
//! virtual file table is the only file system a jar may touch, so these two
//! calls answer from it: `write` stores the Java text, `readFileToString`
//! returns it.
//!
//! Version: the answers are commons-io 2.20.0's, the one the game ships
//! (`tests/fixtures/file-directory-answers`, a Java 25 run against that jar). The
//! interpreter cannot read a version off its classpath, so it answers only
//! for the game's own copy: a jar that carries `FileUtils` itself (of any
//! version) is left to its own code.

use crate::runtime::{Host, MethodRef, NativeError, Runtime, Value, expect_ref, file_attributes::FileKind};

const FILE_UTILS: &str = "org/apache/commons/io/FileUtils";

impl<H: Host> Runtime<'_, H> {
    pub(super) fn invoke_commons_io(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.owner != FILE_UTILS || self.has_class(FILE_UTILS) {
            return Ok(None);
        }
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("readFileToString", "(Ljava/io/File;)Ljava/lang/String;")
            | (
                "readFileToString",
                "(Ljava/io/File;Ljava/nio/charset/Charset;)Ljava/lang/String;",
            ) => {
                let Some(file) = args.first() else {
                    return Ok(None);
                };
                let Some(path) = self.io_path_of(file) else {
                    return Ok(None);
                };
                // `file.toPath()`'s text: the `File`'s own, as it kept it.
                let Some(shown) = self.io_path_raw(file).map(str::to_owned) else {
                    return Ok(None);
                };
                self.read_file_to_string(&path, shown, args.get(1))
            }
            ("write", "(Ljava/io/File;Ljava/lang/CharSequence;)V")
            | ("write", "(Ljava/io/File;Ljava/lang/CharSequence;Ljava/nio/charset/Charset;)V")
            | ("writeStringToFile", "(Ljava/io/File;Ljava/lang/String;)V")
            | (
                "writeStringToFile",
                "(Ljava/io/File;Ljava/lang/String;Ljava/nio/charset/Charset;)V",
            ) => {
                let Some(path) = args.first().and_then(|value| self.io_path_of(value)) else {
                    return Ok(None);
                };
                // A `String`'s text only: a `StringBuilder` (or any other
                // `CharSequence`) writes its contents, which its marker is
                // not. Counted by the host instead.
                let Some(text) = args.get(1).and_then(|value| match value {
                    Value::Ref(Some(text)) if crate::runtime::value_class::is_plain_string(text) => {
                        Some(text)
                    }
                    _ => None,
                }) else {
                    return Ok(None);
                };
                // The table holds Java text as UTF-8 bytes would read back;
                // another charset's bytes differ unless the text is ASCII.
                // A U+FFFD may be a lone surrogate lost on its way here, which
                // Java writes as `?`.
                if !decodes_alike(args.get(2), text) || text.contains('\u{fffd}') {
                    return Ok(None);
                }
                // commons-io may make parent folders and opens its own stream:
                // not events the model can name (`watch_service.rs`).
                self.watch_change(&path, crate::runtime::watch_service::Change::Unmodelled);
                self.io_store_file_with_charset_args(path, text.clone(), args)?;
                Ok(Some(Value::Void))
            }
            _ => Ok(None),
        }
    }

    /// `FileUtils.readFileToString` of canonical `path`, which the `File` spells `shown`:
    /// `Files.newInputStream(file.toPath())` drained through the charset's decoder.
    fn read_file_to_string(
        &mut self,
        path: &str,
        shown: String,
        charset: Option<&Value>,
    ) -> Result<Option<Value>, NativeError> {
        match self.file_kind(path) {
            // The stream opens, and its first read throws `IOException` in the OS's words.
            FileKind::Directory => Ok(None),
            FileKind::Missing => {
                // Below a regular file it is a `FileSystemException` in the OS's words.
                let mut below = path;
                while let Some((parent, _)) = below.rsplit_once('/').filter(|(p, _)| !p.is_empty())
                {
                    if self.file_kind(parent) == FileKind::RegularFile {
                        return Ok(None);
                    }
                    below = parent;
                }
                Err(NativeError::UncaughtException {
                    class: "java/nio/file/NoSuchFileException".into(),
                    message: Some(shown),
                    frame: None,
                })
            }
            FileKind::RegularFile => {
                // A file the model holds no bytes of (a jar's seeded resource) is counted,
                // as are bytes that are no UTF-8: Java replaces them as its decoder does,
                // not as Rust does.
                let bytes = self
                    .io_file_bytes
                    .get(path)
                    .map(Vec::as_slice)
                    .or_else(|| self.io_files.get(path).map(String::as_bytes));
                let Some(text) = bytes.and_then(|bytes| std::str::from_utf8(bytes).ok()) else {
                    return Ok(None);
                };
                // Another charset decodes those bytes into other text unless they are
                // ASCII: left to the host, which counts it.
                if !decodes_alike(charset, text) {
                    return Ok(None);
                }
                Ok(Some(Value::Ref(Some(text.to_owned()))))
            }
        }
    }
}

/// Whether text written or read with `charset` (none: the JVM default, UTF-8
/// since Java 18) is the same text the UTF-8 table holds: UTF-8 itself, or an
/// ASCII-compatible charset over ASCII text. Anything else changes the text
/// (`h\u{e9}llo` in ISO-8859-1 reads back in UTF-8 as `h\u{fffd}llo`) and
/// is counted, never stored as is.
fn decodes_alike(charset: Option<&Value>, text: &str) -> bool {
    match charset {
        None | Some(Value::Ref(None)) => true,
        Some(value) => match expect_ref(value).map(String::as_str) {
            Some("charset/UTF-8") => true,
            Some("charset/US-ASCII" | "charset/ISO-8859-1") => text.is_ascii(),
            _ => false,
        },
    }
}

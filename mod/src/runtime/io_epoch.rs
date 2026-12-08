//! Round 4 of the file-model review (docs/hotspot/sandbox.md, "Files"): the **epoch**.
//!
//! Before round 4 a counted call marked the paths it named unknown, one operand at a time.
//! Every round found another operand shape that named a file without looking like one (a
//! stream handed to commons-io, a relative symlink target, a `String` handed to night-config,
//! a `URI` handed to `FileSystems`). The rule is now coarse: a counted call that *can* touch
//! files makes the whole modelled file system unknown, and from then on every file call is
//! counted. One flag, no operand analysis: the `?unknown-path:/` row
//! ([`Runtime::io_set_epoch`]), which persists with the files like every other mark.
//!
//! A counted call can touch files when
//!
//! 1. its owner is in the I/O family ([`io_family_owner`]): the JDK's file, channel, stream,
//!    zip, process and reflection packages, and every parent library package that reaches a
//!    file API (found by scanning the parent jars' constant pools for `java/io/File*`,
//!    `java/nio/file/`, `FileChannel` and `RandomAccessFile`; see the list's comments);
//! 2. its receiver or an operand is, or holds, a `Path`, `File`, `URI`, `URL`,
//!    `FileDescriptor`, channel or stream ([`Runtime::io_value_names_files`]; decaf-hotspot's
//!    `Boundary.namesFiles` for real Java objects);
//! 3. it is a parent library member taking text (a `String`, `CharSequence`, `Object` or an
//!    array of those) and its package is not on the known non-file list
//!    ([`io_library_text_call`]): night-config's `FileConfig.of(String)` names a file by
//!    its text alone.
//!
//! A member that only reads the file system ([`read_only_file_member`]) never sets it: it
//! changed nothing.

use super::*;

/// The JDK side of the I/O family: owners whose members can create, write, move or delete a
/// file, or hand out something that can (a stream, a channel, a reflective call that may be
/// any of these). Generous on purpose: a counted call here makes every later file call
/// counted, never answered wrongly.
const JDK_IO_PREFIXES: &[&str] = &[
    "java/io/",
    "java/nio/file/",
    "java/nio/channels/",
    "java/util/Formatter",
    "java/util/Scanner",
    "java/util/zip/",
    "java/util/jar/",
    "java/util/logging/",
    "java/util/prefs/",
    "java/lang/ProcessBuilder",
    "java/lang/Process",
    "java/lang/Runtime",
    // A counted reflective call (`Method.invoke`, a `MethodHandle`) may be any member,
    // with any operands nested in its `Object[]` (review round 3, L2).
    "java/lang/reflect/",
    "java/lang/invoke/",
    "java/net/URL",
    "java/net/JarURLConnection",
    "javax/imageio/",
    "javax/sound/",
    "javax/xml/",
    "javax/tools/",
    "jdk/nio/",
    "sun/nio/",
];

/// The parent libraries' side of the I/O family. From a constant-pool scan of the game's
/// library jars (round 4) for `java/io/File`, `java/nio/file/`, `FileChannel` and
/// `RandomAccessFile`, plus every library `LibraryPolicy` already counts as a whole (its
/// `COUNT` and `REFUSE` families: files, sockets, appenders, natives).
const LIBRARY_IO_PREFIXES: &[&str] = &[
    // Guava: `Files`, `MoreFiles`, `ByteSink`, `CharSink`; `ClassPath` scans jars and folders.
    "com/google/common/io/",
    "com/google/common/reflect/ClassPath",
    // commons-io (all of it), commons-codec's `DigestUtils(File)` and CLI.
    "org/apache/commons/io/",
    "org/apache/commons/codec/",
    // commons-lang3's environment readers (`SystemUtils`: the working and home folders).
    "org/apache/commons/lang3/SystemUtils",
    "org/apache/commons/lang3/SystemProperties",
    "org/apache/commons/lang3/RuntimeEnvironment",
    // fastutil: `BinIO`, `TextIO`, its buffered streams, and the memory-mapped big lists.
    "it/unimi/dsi/fastutil/io/",
    "it/unimi/dsi/fastutil/bytes/ByteMappedBigList",
    "it/unimi/dsi/fastutil/chars/CharMappedBigList",
    "it/unimi/dsi/fastutil/shorts/ShortMappedBigList",
    "it/unimi/dsi/fastutil/ints/IntMappedBigList",
    "it/unimi/dsi/fastutil/longs/LongMappedBigList",
    "it/unimi/dsi/fastutil/floats/FloatMappedBigList",
    "it/unimi/dsi/fastutil/doubles/DoubleMappedBigList",
    // night-config: `FileConfig`, its writers, parsers and file watcher.
    "com/electronwill/nightconfig/",
    // log4j's appenders and its process id reader; jopt-simple's path converters; lz4's
    // native-library extraction.
    "org/apache/logging/log4j/core/",
    "org/apache/logging/log4j/util/ProcessIdUtil",
    "joptsimple/util/",
    "net/jpountz/",
    // Everything else `LibraryPolicy` counts or refuses whole.
    "io/netty/",
    "org/apache/",
    "org/lwjgl/",
    "oshi/",
    "com/sun/jna/",
    "com/google/common/util/concurrent/",
    "com/mojang/authlib/",
    "com/mojang/util/",
    "com/mojang/logging/",
    "com/mojang/blocklist/",
    "com/mojang/patchy/",
    "com/mojang/text2speech/",
    "com/mojang/jtracy/",
    "com/fasterxml/",
    "com/ibm/icu/",
    "com/jcraft/",
    "com/microsoft/",
    "com/nimbusds/",
    "net/minidev/",
];

/// The parent libraries that have no file API: a counted member of one of these that takes
/// text is still no file call. Every other parent library package is
/// ([`io_library_text_call`]). A prefix here never overrides [`LIBRARY_IO_PREFIXES`].
const NON_FILE_LIBRARY_PREFIXES: &[&str] = &[
    "com/google/gson/",
    "com/google/common/",
    "com/google/thirdparty/",
    "com/google/errorprone/",
    "com/google/j2objc/",
    "it/unimi/dsi/fastutil/",
    "org/joml/",
    "org/slf4j/",
    "org/apache/logging/log4j/",
    "org/apache/commons/lang3/",
    "com/mojang/brigadier/",
    "com/mojang/datafixers/",
    "com/mojang/serialization/",
    "org/objectweb/asm/",
    "org/checkerframework/",
    "org/jspecify/",
    "net/jcip/annotations/",
    "oshi/util/tuples/",
];

/// Every parent library, by the prefixes decaf-hotspot's `LibraryPolicy.FAMILIES` lists
/// (kept in step by hand; the test `library_policy_covers_the_parent_libraries` fails for a
/// parent package no family covers).
const LIBRARY_PREFIXES: &[&str] = &[
    "org/spongepowered/",
    "com/llamalad7/mixinextras/",
    "org/objectweb/asm/",
    "org/lwjgl/",
    "oshi/",
    "com/sun/jna/",
    "com/google/",
    "org/apache/",
    "io/netty/",
    "it/unimi/dsi/fastutil/",
    "org/joml/",
    "org/slf4j/",
    "com/mojang/brigadier/",
    "com/mojang/datafixers/",
    "com/mojang/serialization/",
    "com/electronwill/nightconfig/",
    "com/mojang/authlib/",
    "com/mojang/util/",
    "com/mojang/logging/",
    "com/mojang/blocklist/",
    "com/mojang/patchy/",
    "com/mojang/text2speech/",
    "com/mojang/jtracy/",
    "com/fasterxml/",
    "com/ibm/icu/",
    "com/jcraft/",
    "com/microsoft/",
    "com/nimbusds/",
    "joptsimple/",
    "net/jpountz/",
    "net/minidev/",
    "net/jcip/annotations/",
    "org/checkerframework/",
    "org/jspecify/",
];

fn prefixed(owner: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| owner.starts_with(prefix))
}

/// Rule 1: whether `owner` (internal name) is in the I/O family.
pub(crate) fn io_family_owner(owner: &str) -> bool {
    prefixed(owner, JDK_IO_PREFIXES) || prefixed(owner, LIBRARY_IO_PREFIXES)
}

/// Rule 3: a parent library member, outside the I/O family and the non-file list, that takes
/// text: a `String` may be a file name.
pub(crate) fn io_library_text_call(r: &MethodRef) -> bool {
    prefixed(&r.owner, LIBRARY_PREFIXES)
        && !prefixed(&r.owner, NON_FILE_LIBRARY_PREFIXES)
        && crate::runtime::jdk_string_builder::parameters(&r.descriptor)
            .iter()
            .any(|param| {
                matches!(
                    *param,
                    "Ljava/lang/String;"
                        | "Ljava/lang/CharSequence;"
                        | "Ljava/lang/Object;"
                        | "[Ljava/lang/String;"
                        | "[Ljava/lang/CharSequence;"
                        | "[Ljava/lang/Object;"
                )
            })
}

/// Members that only read the file system: counted, they changed nothing, so they never set
/// the epoch. decaf-hotspot's `Boundary.readOnlyFileMember` keeps the same list.
pub(crate) fn read_only_file_member(owner: &str, name: &str) -> bool {
    match owner {
        "java/nio/file/Files" => matches!(
            name,
            "size"
                | "exists"
                | "notExists"
                | "isDirectory"
                | "isRegularFile"
                | "isSymbolicLink"
                | "isReadable"
                | "isWritable"
                | "isExecutable"
                | "isHidden"
                | "isSameFile"
                | "mismatch"
                | "readString"
                | "readAllBytes"
                | "readAllLines"
                | "lines"
                | "getLastModifiedTime"
                | "getAttribute"
                | "readAttributes"
                | "getOwner"
                | "getPosixFilePermissions"
                | "probeContentType"
                | "readSymbolicLink"
                | "getFileStore"
                | "list"
                | "walk"
                | "find"
                | "newDirectoryStream"
                | "newInputStream"
                | "newBufferedReader"
        ),
        "java/io/File" => matches!(
            name,
            "exists"
                | "isFile"
                | "isDirectory"
                | "isHidden"
                | "length"
                | "lastModified"
                | "canRead"
                | "canWrite"
                | "canExecute"
                | "list"
                | "listFiles"
                | "getCanonicalPath"
                | "getCanonicalFile"
                | "toURI"
                | "getTotalSpace"
                | "getFreeSpace"
                | "getUsableSpace"
        ),
        "java/nio/file/Path" => matches!(name, "toRealPath" | "toUri"),
        // A watch service reports changes; none of its members makes one.
        "java/nio/file/WatchService" | "java/nio/file/WatchKey" | "java/nio/file/WatchEvent" => {
            true
        }
        // Attribute snapshots (`BasicFileAttributes.size()`, `PosixFileAttributes.owner()`)
        // and file times read what a stat already returned.
        _ if owner.starts_with("java/nio/file/attribute/")
            && (owner.ends_with("Attributes") || owner == "java/nio/file/attribute/FileTime") =>
        {
            true
        }
        _ => false,
    }
}

/// Rules 1 and 3 by the member alone: whether a counted call of `r` sets the epoch whatever
/// its operands are. Rule 2 (the operands) is [`Runtime::io_value_names_files`] here and
/// `Boundary.namesFiles` on HotSpot.
pub(crate) fn io_epoch_member(r: &MethodRef) -> bool {
    !read_only_file_member(&r.owner, &r.name)
        && (io_family_owner(&r.owner) || io_library_text_call(r))
}

/// Classes whose objects name a file, a stream or a channel (rule 2).
fn names_files_class(class: &str) -> bool {
    matches!(
        class,
        "java/io/File" | "java/net/URI" | "java/net/URL" | "java/io/FileDescriptor"
    ) || class.starts_with("java/nio/channels/")
        || class.starts_with("java/nio/file/")
        || class.starts_with("java/util/zip/")
        || class.starts_with("java/util/jar/")
        || matches!(class, "java/util/Scanner" | "java/util/Formatter")
        || (class.starts_with("java/io/")
            && ["Stream", "Reader", "Writer"]
                .iter()
                .any(|kind| class.ends_with(kind)))
}

impl<H: Host> Runtime<'_, H> {
    /// Rule 1's flag: the whole modelled file system is unknown.
    pub(crate) fn io_set_epoch(&mut self) {
        self.io_mark_path_unknown("/");
    }

    /// Rule 2: whether `value` is, or holds (in an array or a host collection, a few levels
    /// deep), a `Path`, a `File`, a `URI`, a `URL`, a `FileDescriptor`, a channel or a
    /// stream: anything a counted call could reach a file through.
    /// Whether `marker` is a stream this model built over text or memory, never a file: a
    /// `Scanner` or reader whose text it holds, or a writer whose sink is `mem:` (the standard
    /// streams included), and which is not in the file-stream registry.
    pub(crate) fn io_in_memory_stream(&self, marker: &str) -> bool {
        if self.io_stream_paths.contains_key(marker) || self.io_paths.contains_key(marker) {
            return false;
        }
        self.scanners.contains_key(marker)
            || self.string_readers.contains_key(marker)
            || self
                .io_sink_key(marker)
                .is_some_and(|key| key.starts_with("mem:"))
    }

    pub(crate) fn io_value_names_files(&self, value: &Value, depth: usize) -> bool {
        if depth > 4 {
            return false;
        }
        if host_path::path_key(value).is_some() || host_service::stream_marker(value).is_some() {
            return true;
        }
        if let Some(marker) = expect_ref(value) {
            if self.io_stream_paths.contains_key(marker)
                || (!marker.starts_with('?') && self.io_paths.contains_key(marker))
            {
                return true;
            }
            // A stream the model built in memory (a `Scanner` or `StringReader` over text, a
            // `StringWriter`, a `PrintWriter` over one) reaches no file.
            if self.io_in_memory_stream(marker) {
                return false;
            }
        }
        if let Some(class) = jar_object::object_class(value)
            && names_files_class(class)
        {
            return true;
        }
        if let Some(elements) = self.owned_array(value) {
            return elements
                .iter()
                .any(|element| self.io_value_names_files(element, depth + 1));
        }
        if let Some(elements) = self.host.mutable_collection_values(value) {
            return elements
                .iter()
                .any(|element| self.io_value_names_files(element, depth + 1));
        }
        false
    }

    /// Round 4, after a counted call (`post_dispatch_counted_taint`): set the epoch when the
    /// call can touch files (the module docs' three rules), and close a stream whose counted
    /// `close` closed it in Java.
    pub(crate) fn io_counted_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) {
        if r.name == "close"
            && r.descriptor == "()V"
            && let Some(marker) = receiver.and_then(expect_ref)
            && self.io_stream_paths.contains_key(marker)
        {
            self.io_closed.insert(marker.clone());
        }
        // A stream whose constructor was counted holds whatever Java made of it: every call
        // on it is counted (`io_unknown_file_gate`, step 0).
        if r.name == "<init>"
            && names_files_class(&r.owner)
            && let Some(marker) = receiver.and_then(expect_ref)
        {
            self.io_counted_streams.insert(marker.clone());
        }
        if read_only_file_member(&r.owner, &r.name) {
            return;
        }
        // A member of a stream the model built over text or memory (`Scanner("a b").next()`)
        // reaches no file, whatever its owner, unless an operand does.
        if r.name != "<init>"
            && receiver
                .and_then(expect_ref)
                .is_some_and(|marker| self.io_in_memory_stream(marker))
            && !args.iter().any(|value| self.io_value_names_files(value, 0))
        {
            return;
        }
        if io_epoch_member(r)
            || receiver
                .into_iter()
                .chain(args)
                .any(|value| self.io_value_names_files(value, 0))
        {
            self.io_set_epoch();
        }
    }
}

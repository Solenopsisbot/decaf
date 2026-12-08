//! The file model's **epoch** (docs/hotspot/sandbox.md, "Files"), review round 5.
//!
//! When a call is counted, the sandbox did not run it, so it cannot know what the real call
//! did to the file system. Round 4 tried to work that out per call, with a deny-list of
//! owners and an operand walk that looked for file-like values. Every review found another
//! way past it (a `String` handed to night-config, a `URI`, a stream given to commons-io).
//! Round 5 turns the rule around:
//!
//! > **Every counted call sets the epoch**, unless its member is on the file-inert
//! > allow-list below ([`file_inert_tier`]) *and* its receiver and operands are no richer
//! > than the entry allows ([`OperandTier`]).
//!
//! The epoch is the `?unknown-path:/` row ([`Runtime::io_set_epoch`]). Once it is set the
//! whole modelled file system is unknown, so every later file call is counted. It persists
//! with the files, like every other mark.
//!
//! An entry may only name a member that **cannot run caller-supplied code**. That is why an
//! entry carries a tier as well as a member. No operand or receiver may be a lambda or
//! functional interface, a `Runnable`, `Callable` or `Thread`, a mod-defined type, or a
//! non-final JDK type a mod could subclass. Any operand that is not of a known inert type
//! sets the epoch. A member that takes a callback, such as `Files.find(..., BiPredicate)` or
//! `File.listFiles(FileFilter)`, fails on its operand automatically.
//!
//! Both runtimes use this one definition:
//!
//! - the interpreter classifies its own values ([`Runtime::io_operand_tier`]);
//! - decaf-hotspot classifies the real Java objects (`Boundary.operandTier`) and passes the
//!   tier to the `count` native, which calls `HostContext::note_counted_call`.
//!
//! **Measuring**: with `DECAF_EPOCH_TRACE=<file>` set, the first member that sets the epoch
//! in a process is appended to that file ([`trace_epoch`]). `tools/hotspot_parity.py`
//! reports it per row as `epoch_first`.

use super::*;

/// How rich a counted call's receiver and operands are, from the most inert to the least.
/// An allow-list entry names the richest tier its member stays file-inert with.
///
/// The numbers are the wire values of decaf-hotspot's `Boundary.PURE`, `JDK_DATA` and
/// `OTHER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OperandTier {
    /// Primitives, boxes, `null` and plain `String`s ([`Runtime::pure_jdk_operand`]). None
    /// of them can reach anything mutable or callable.
    Pure = 0,
    /// Plus JDK data objects that hold no code and have no subclasses a mod could provide:
    ///
    /// - JDK `enum` constants and `Charset`s;
    /// - a `java.io.File` of exactly that class, a `URI`, or a `Path` of a JDK file system;
    /// - `FileTime`, the attribute snapshots and the watch service objects;
    /// - arrays whose elements are all of these, primitives included.
    ///
    /// Each runtime classifies its own values: decaf-hotspot reads real Java classes
    /// (`Boundary.operandTier`; a JDK class is one from the boot or platform loader that is
    /// not hidden), the interpreter its value kinds ([`Runtime::io_operand_tier`]). The
    /// interpreter classifies its watch objects (host values it built) as JDK data too, but
    /// not attribute snapshots, which stay [`OperandTier::Other`]: more is counted, never less. A
    /// stream the interpreter's model built itself, over a file or a text, is JDK data as the
    /// receiver of a read. Only the interpreter knows what such a stream wraps; on HotSpot a
    /// JDK stream object is [`OperandTier::Other`].
    JdkData = 1,
    /// Anything else: a mod object, a lambda, a non-JDK class, a stream whose source the
    /// sandbox did not build, a collection. Never file-inert.
    Other = 2,
}

impl OperandTier {
    /// The tier decaf-hotspot passed over JNI. An unknown number is [`OperandTier::Other`].
    pub fn from_wire(tier: i32) -> Self {
        match tier {
            0 => OperandTier::Pure,
            1 => OperandTier::JdkData,
            _ => OperandTier::Other,
        }
    }
}

/// The JDK input owners whose read-side members are file-inert on a model-built stream
/// (allow-list entry D). Reading moves the stream's position and nothing else, and the
/// stream's own source is a file or a text the model opened. A read on any other stream
/// could run a mod's `read()` override somewhere down its chain, so the receiver must be
/// [`OperandTier::JdkData`] (the interpreter's model streams), never a jar object.
const INPUT_OWNERS: &[&str] = &[
    "java/io/InputStream",
    "java/io/FileInputStream",
    "java/io/BufferedInputStream",
    "java/io/Reader",
    "java/io/FileReader",
    "java/io/InputStreamReader",
    "java/io/BufferedReader",
    "java/io/StringReader",
];

/// The read-side members of [`INPUT_OWNERS`]. `transferTo(OutputStream)` and
/// `read(CharBuffer)` are left out: they write into a caller's object.
fn input_read_member(name: &str) -> bool {
    matches!(
        name,
        "read"
            | "readLine"
            | "readAllBytes"
            | "readNBytes"
            | "skip"
            | "skipNBytes"
            | "available"
            | "ready"
            | "mark"
            | "reset"
            | "markSupported"
            | "close"
    )
}

/// `Scanner`'s reading members (entry E). The receiver must be a scanner the model built
/// over a `String` or a `File` ([`OperandTier::JdkData`] receiver). On HotSpot a real
/// `Scanner` object is [`OperandTier::Other`], so it never matches there.
fn scanner_read_member(name: &str) -> bool {
    name.starts_with("next")
        || name.starts_with("hasNext")
        || matches!(
            name,
            "close" | "delimiter" | "locale" | "radix" | "ioException" | "match"
        )
}

/// **The allow-list.** For a counted call of `r`, the richest [`OperandTier`] (receiver
/// included) with which the call is still file-inert, or `None` when `r` is not listed and
/// a counted call of it always sets the epoch.
///
/// - **A. Pure JDK values** ([`pure_jdk::is_pure_value_class`]: the boxes, `Math`,
///   `StrictMath`, `String`, `MathContext`, `RoundingMode`, the `java.time` values, `UUID`),
///   at [`OperandTier::Pure`]. Each of these classes is `final`, and with pure operands
///   no caller code can reach it. `pure_jdk.rs` gives the per-class argument.
/// - **B. Members that only read the file system** ([`read_only_file_member`]: stats,
///   whole-file reads, listings, `toRealPath`), at [`OperandTier::JdkData`]. Counted, they
///   changed nothing. `Files.find` and `newDirectoryStream(Path, Filter)` take a callback,
///   which is [`OperandTier::Other`], so they fall out. The read-only stream constructors,
///   `FileInputStream(..)` and `FileReader(..)`, are here too: they only open the file to
///   read it. A `FileDescriptor` operand is no JDK data, so `FileInputStream(fd)` falls out.
/// - **C. Watch services and attribute snapshots** (also in [`read_only_file_member`]), at
///   [`OperandTier::JdkData`]. They report what a stat or the OS already saw.
/// - **D. Reads on a model-built input stream** ([`INPUT_OWNERS`], [`input_read_member`])
///   and **E. a model-built `Scanner`'s reads** ([`scanner_read_member`]), at
///   [`OperandTier::JdkData`]. The receiver qualifies only in the interpreter
///   ([`Runtime::io_operand_tier`]).
///
/// The list grows only with members argued here to be file-inert.
pub(crate) fn file_inert_tier(r: &MethodRef) -> Option<OperandTier> {
    if pure_jdk::is_pure_value_class(&r.owner) {
        return Some(OperandTier::Pure);
    }
    if read_only_file_member(&r.owner, &r.name) {
        return Some(OperandTier::JdkData);
    }
    if INPUT_OWNERS.contains(&r.owner.as_str()) && input_read_member(&r.name) {
        return Some(OperandTier::JdkData);
    }
    // B, for the stream constructors: opening a file to read it changes nothing.
    if r.name == "<init>"
        && matches!(
            r.owner.as_str(),
            "java/io/FileInputStream" | "java/io/FileReader"
        )
    {
        return Some(OperandTier::JdkData);
    }
    if r.owner == "java/util/Scanner" && scanner_read_member(&r.name) {
        return Some(OperandTier::JdkData);
    }
    None
}

/// The rule itself: whether a counted call of `r`, whose receiver and operands classify as
/// `tier`, sets the epoch. Every counted call does, unless it is on the allow-list with a
/// tier at least as rich as `tier`.
pub(crate) fn counted_call_sets_epoch(r: &MethodRef, tier: OperandTier) -> bool {
    !file_inert_tier(r).is_some_and(|max| tier <= max)
}

/// Members that only read the file system. A counted call of one changed nothing (entries
/// B and C of [`file_inert_tier`]). The file gate uses the list too: these members never
/// write, and they tolerate a missing path below the one they name. HotSpot asks the same
/// list through `HostContext::note_counted_call`.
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

/// Classes whose counted constructor leaves a stream holding whatever Java made of it. Every
/// later call on such a stream is counted (`io_unknown_file_gate`, step 0). This is
/// bookkeeping for the stream registry only; whether the call sets the epoch is the
/// allow-list's question.
fn stream_class(class: &str) -> bool {
    class.starts_with("java/nio/channels/")
        || class.starts_with("java/util/zip/")
        || class.starts_with("java/util/jar/")
        || matches!(class, "java/util/Scanner" | "java/util/Formatter")
        || (class.starts_with("java/io/")
            && ["Stream", "Reader", "Writer", "RandomAccessFile"]
                .iter()
                .any(|kind| class.ends_with(kind)))
}

/// Measurement hook (review round 5). With `DECAF_EPOCH_TRACE=<file>` set, append the first
/// member that sets the epoch in this process, with its tier, to that file. Only the first
/// is written, so the file names what turned each parity row's file answers into counts.
/// A failed write is ignored, because the trace must never change an answer.
pub(crate) fn trace_epoch(cause: &MethodRef, tier: OperandTier) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WRITTEN: AtomicBool = AtomicBool::new(false);
    let Some(path) = std::env::var_os("DECAF_EPOCH_TRACE") else {
        return;
    };
    if WRITTEN.swap(true, Ordering::Relaxed) {
        return;
    }
    use std::io::Write as _;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(
            file,
            "{}#{}{} {:?}",
            cause.owner, cause.name, cause.descriptor, tier
        );
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Sets the epoch: from now on the whole modelled file system is unknown. `cause` is the
    /// counted call that set it, for [`trace_epoch`].
    pub(crate) fn io_set_epoch(&mut self, cause: &MethodRef, tier: OperandTier) {
        if !self.io_file_unknown("/") {
            trace_epoch(cause, tier);
        }
        self.io_mark_path_unknown("/");
    }

    /// Whether `marker` is a stream the model built itself, over a file it opened or a text
    /// it holds: a registered file stream whose constructor was answered (directly, or as a
    /// wrapper whose innermost stream was), a model `Scanner`, or a `StringReader`. Only such
    /// a receiver can be [`OperandTier::JdkData`]. A stream over a mod's object is never
    /// registered as answered, because its constructor was counted (`io_counted_streams`).
    fn io_model_stream(&self, marker: &str) -> bool {
        if self.scanners.contains_key(marker) || self.string_readers.contains_key(marker) {
            return true;
        }
        let root = self.io_stream_root(marker);
        self.io_stream_paths.contains_key(marker)
            && !self.io_counted_streams.contains(marker)
            && !self.io_counted_streams.contains(root)
            && (self.io_stream_paths.contains_key(root)
                || self.string_readers.contains_key(root)
                || self.scanners.contains_key(root))
    }

    /// The [`OperandTier`] of one value. `receiver` admits the model-built streams
    /// ([`Self::io_model_stream`]), which are JDK data only as the object a read is made on.
    pub(crate) fn io_operand_tier(
        &self,
        value: &Value,
        receiver: bool,
        depth: usize,
    ) -> OperandTier {
        if self.pure_jdk_operand(value) {
            return OperandTier::Pure;
        }
        if depth > 4 {
            return OperandTier::Other;
        }
        // A host `Path` (the default file system's, never a mod's implementation), and the
        // model's watch services, keys, events and event kinds (JDK objects it built).
        let watch = |kind: HostKind| {
            matches!(
                kind,
                HostKind::WatchService
                    | HostKind::WatchKey
                    | HostKind::WatchEvent
                    | HostKind::WatchKind
            )
        };
        if host_path::path_key(value).is_some()
            || matches!(value, Value::Host(handle) if watch(handle.kind()))
        {
            return OperandTier::JdkData;
        }
        if receiver
            && let Some(marker) = host_service::stream_marker(value)
                .map(String::as_str)
                .or_else(|| expect_ref(value).map(String::as_str))
            && self.io_model_stream(marker)
        {
            return OperandTier::JdkData;
        }
        if let Some(class) = jar_object::object_class(value) {
            // Exactly these final or value classes. A mod's `File` subclass has its own class.
            return if matches!(
                class,
                "java/io/File" | "java/net/URI" | "java/nio/file/attribute/FileTime"
            ) {
                OperandTier::JdkData
            } else {
                OperandTier::Other
            };
        }
        if let Value::Ref(Some(text)) = value
            && (text.starts_with("charset/") || text.starts_with("enum/java/"))
        {
            return OperandTier::JdkData;
        }
        if let Some(elements) = self.owned_array(value) {
            return elements
                .iter()
                .map(|element| self.io_operand_tier(element, false, depth + 1))
                .fold(OperandTier::JdkData, Ord::max);
        }
        OperandTier::Other
    }

    /// The [`OperandTier`] of a whole call of `r`: the richest of its receiver and operands.
    /// A constructor's receiver is the new object, which holds nothing yet, so it is left out.
    pub(crate) fn io_call_tier(
        &self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> OperandTier {
        let receiver = receiver.filter(|_| r.name != "<init>");
        let mut tier = receiver.map_or(OperandTier::Pure, |value| {
            self.io_operand_tier(value, true, 0)
        });
        for value in args {
            if tier == OperandTier::Other {
                break;
            }
            tier = tier.max(self.io_operand_tier(value, false, 0));
        }
        tier
    }

    /// After a counted call (`post_dispatch_counted_taint`). Sets the epoch unless the call is
    /// file-inert ([`counted_call_sets_epoch`]). Also keeps the stream registry's books: a
    /// counted `close` closed the stream in Java, and a counted stream constructor leaves a
    /// stream whose every later call is counted.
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
        if r.name == "<init>"
            && stream_class(&r.owner)
            && let Some(marker) = receiver.and_then(expect_ref)
        {
            self.io_counted_streams.insert(marker.clone());
        }
        // A jar or linked class under a JDK name is not the JDK's class.
        let jdk_owner = !self.has_class(&r.owner) && !self.linked.contains_key(&r.owner);
        let tier = self.io_call_tier(r, receiver, args);
        if !jdk_owner || counted_call_sets_epoch(r, tier) {
            self.io_set_epoch(r, tier);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn every_counted_call_sets_the_epoch_unless_listed() {
        // Not listed: game classes, library text calls, executors, reflection.
        for (owner, name, desc) in [
            (
                "net/minecraft/client/Minecraft",
                "getInstance",
                "()Lnet/minecraft/client/Minecraft;",
            ),
            (
                "com/electronwill/nightconfig/core/file/FileConfig",
                "of",
                "(Ljava/lang/String;)Lcom/electronwill/nightconfig/core/file/FileConfig;",
            ),
            (
                "java/util/concurrent/ExecutorService",
                "invokeAny",
                "(Ljava/util/Collection;)Ljava/lang/Object;",
            ),
            (
                "java/lang/reflect/Method",
                "invoke",
                "(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            ),
            (
                "java/nio/file/Files",
                "writeString",
                "(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
            ),
            ("java/io/BufferedWriter", "write", "(Ljava/lang/String;)V"),
            (
                "java/io/InputStream",
                "transferTo",
                "(Ljava/io/OutputStream;)J",
            ),
        ] {
            assert!(
                counted_call_sets_epoch(&member(owner, name, desc), OperandTier::Pure),
                "{owner}#{name}"
            );
        }
    }

    #[test]
    fn listed_members_stay_inert_only_up_to_their_tier() {
        let clamp = member("java/lang/Math", "clamp", "(FFF)F");
        assert!(!counted_call_sets_epoch(&clamp, OperandTier::Pure));
        assert!(counted_call_sets_epoch(&clamp, OperandTier::JdkData));
        let exists = member(
            "java/nio/file/Files",
            "exists",
            "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        );
        assert!(!counted_call_sets_epoch(&exists, OperandTier::JdkData));
        // `Files.find(..., BiPredicate)`: the predicate is never JDK data.
        let find = member(
            "java/nio/file/Files",
            "find",
            "(Ljava/nio/file/Path;ILjava/util/function/BiPredicate;[Ljava/nio/file/FileVisitOption;)Ljava/util/stream/Stream;",
        );
        assert!(counted_call_sets_epoch(&find, OperandTier::Other));
        let read = member("java/io/BufferedReader", "readLine", "()Ljava/lang/String;");
        assert!(!counted_call_sets_epoch(&read, OperandTier::JdkData));
        assert!(counted_call_sets_epoch(&read, OperandTier::Other));
        assert_eq!(OperandTier::from_wire(7), OperandTier::Other);
    }
}

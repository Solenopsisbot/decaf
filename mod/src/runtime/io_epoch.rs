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
//! > than the entry allows ([`OperandTier`]), or HotSpot supplies a separate proof
//! > for the exact implementation in this invocation.
//!
//! The game proof (`HostContext::call_file_inert_game`) is local to one bridge
//! route. It must rule out callbacks even when the caller supplies rich operands.
//! The interpreter and worker contexts receive no such proof.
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

/// **The JDK-data classes** (review round 6, R5-H2/H4/H6): an operand or receiver is
/// [`OperandTier::JdkData`] only when its runtime class is *exactly* one of these, by
/// internal name. Never a subclass, a `Proxy`, a hidden class, or a class some other loader
/// defined under one of these names (decaf-hotspot also requires the boot or platform loader;
/// the interpreter never builds these classes from a jar). Each holds data and no caller code:
///
/// - `File`, `URI`, `FileTime` and the JDK's own `Path` classes (`UnixPath`, the zip file
///   system's `ZipPath`);
/// - the charsets JDK 25 defines in `java.base` that the sandbox passes on;
/// - the option, permission and time-unit enums file members take (an enum constant with a
///   body has a class of its own, which is not listed);
/// - the attribute snapshots, file owner and watch objects Linux's provider returns.
///
/// Both runtimes read this one list: the interpreter for its jar objects and enum texts
/// ([`Runtime::io_operand_tier`]), decaf-hotspot through the `Boundary.jdkDataClasses` native.
/// The JDK 25.0.4.1 class of each was printed on Linux, not guessed.
pub const JDK_DATA_CLASSES: &[&str] = &[
    "java/io/File",
    "java/net/URI",
    "java/nio/file/attribute/FileTime",
    "sun/nio/fs/UnixPath",
    "jdk/nio/zipfs/ZipPath",
    "sun/nio/cs/UTF_8",
    "sun/nio/cs/ISO_8859_1",
    "sun/nio/cs/US_ASCII",
    "sun/nio/cs/UTF_16",
    "sun/nio/cs/UTF_16BE",
    "sun/nio/cs/UTF_16LE",
    "sun/nio/cs/UTF_32",
    "sun/nio/cs/UTF_32BE",
    "sun/nio/cs/UTF_32LE",
    "sun/nio/cs/CESU_8",
    "sun/nio/cs/MS1252",
    "sun/nio/cs/ISO_8859_15",
    "java/nio/file/StandardOpenOption",
    "java/nio/file/LinkOption",
    "java/nio/file/StandardCopyOption",
    "java/nio/file/FileVisitOption",
    "java/nio/file/AccessMode",
    "java/nio/file/attribute/PosixFilePermission",
    "java/util/concurrent/TimeUnit",
    "sun/nio/fs/UnixFileAttributes",
    "sun/nio/fs/UnixFileAttributes$UnixAsBasicFileAttributes",
    "sun/nio/fs/UnixUserPrincipals$User",
    "sun/nio/fs/LinuxWatchService",
    "sun/nio/fs/LinuxWatchService$LinuxWatchKey",
    "sun/nio/fs/AbstractWatchKey$Event",
    "java/nio/file/StandardWatchEventKinds$StdWatchEventKind",
];

/// Fileio round 11c: the collections `Files.write(Path, Iterable, [Charset,] OpenOption...)`
/// (ferrite-core's config save) is answered for, by exact class. JDK 25 opens and truncates the
/// file first, then iterates the operand, so the model may read the lines ahead of the open only
/// where iterating changes nothing and cannot throw: a JDK list whose iterator walks its own
/// array or nodes in index order, runs no other object's code, and checks no outer list's
/// modification count. A view, a wrapper (`Collections.unmodifiable*`, `synchronized*`,
/// `checked*`: each runs the wrapped collection's iterator, which may be a mod's), a `subList`
/// (its iterator throws `ConcurrentModificationException` once the parent changed), a
/// hash-ordered or identity-ordered set (`Set.of`, `HashSet`, `ConcurrentHashMap`'s key sets,
/// `IdentityHashMap`'s), a library collection (Guava's) and a jar's own class are all counted,
/// and nothing is iterated. `LinkedHashSet` is left out too: the interpreter makes
/// `ConcurrentHashMap.newKeySet()` one, so its class does not prove insertion order there.
///
/// Both runtimes read this one list: the interpreter for a plain collection row of that class
/// (`Host::line_source_values`), decaf-hotspot through the `Boundary.lineSourceClasses` native
/// (`Models.lines`). JDK 25's class names, internal form.
pub const FILES_WRITE_LINE_SOURCES: &[&str] = &[
    "java/util/ArrayList",
    "java/util/LinkedList",
    "java/util/Arrays$ArrayList",
    "java/util/ImmutableCollections$List12",
    "java/util/ImmutableCollections$ListN",
    "java/util/Collections$SingletonList",
    "java/util/Collections$EmptyList",
];

/// Whether internal class name `class` is exactly one of [`JDK_DATA_CLASSES`].
pub fn is_jdk_data_class(class: &str) -> bool {
    JDK_DATA_CLASSES.contains(&class)
}

/// **Option allow-list** (review round 6, R5-H1). A `Files` member that takes `OpenOption`,
/// `CopyOption` or `LinkOption` varargs is answered only when every option is on its list
/// here. Any other option (`DELETE_ON_CLOSE`, a mod's own option, `NOFOLLOW_LINKS` on an
/// open or a copy) counts the call and sets the epoch, whatever the member's allow-list
/// entry says. `option` is the constant as `<enum class>/<NAME>`
/// (`java/nio/file/StandardOpenOption/READ`).
///
/// - The stats (`exists`, `readAttributes`, ...) allow `NOFOLLOW_LINKS`: the model keeps no
///   symbolic links (creating one is a counted write that sets the epoch), so for every path
///   it answers, following a link and not following one give the same answer.
/// - `newInputStream` allows `READ`, the default it adds itself. The singleton `CREATE`
///   exception is checked on the entire array in `io_options_allowed`, never per element.
/// - The writers allow the options `open_options.rs` checks as JDK 25 does. Within them it
///   answers only the exact combinations (create-or-truncate, `writeString`'s own) and counts
///   the rest. `SYNC`, `DSYNC` and `SPARSE` are listed: they decide when the bytes reach the
///   disk and how they are laid out there, never what the file holds, which is all the model
///   answers (Sound Physics' configs save with `CREATE, SYNC, TRUNCATE_EXISTING`). `READ` is
///   listed because the model throws JDK 25's `IllegalArgumentException("READ not allowed")`
///   before anything opens.
/// - `copy` allows `REPLACE_EXISTING`; `move` allows `REPLACE_EXISTING` and `ATOMIC_MOVE`,
///   which the file gate answers only when the source is missing (`NoSuchFileException`).
///   A `StandardCopyOption` the JDK *rejects* on a member is listed too, because the JDK
///   throws before it touches a file and the model throws the same (`files_move.rs`,
///   `files_copy.rs`, oracled by the `files_move` and `files_copy` fixtures):
///   `copy(Path, Path)` rejects `ATOMIC_MOVE` ("Unsupported copy option: ATOMIC_MOVE"),
///   `move` rejects `COPY_ATTRIBUTES` ("Unsupported option: COPY_ATTRIBUTES"), and
///   `copy(InputStream, Path)` rejects both ("ATOMIC_MOVE not supported"). `COPY_ATTRIBUTES`
///   on `copy(Path, Path)` is honoured by the JDK and counts.
/// - `Path.toRealPath` allows `NOFOLLOW_LINKS`, for the stats' reason.
///
/// `descriptor` tells `copy(InputStream, Path, ..)` from `copy(Path, Path, ..)`.
pub fn option_allowed(owner: &str, name: &str, descriptor: &str, option: &str) -> bool {
    const NOFOLLOW: &str = "java/nio/file/LinkOption/NOFOLLOW_LINKS";
    let open = |names: &[&str]| {
        option
            .strip_prefix("java/nio/file/StandardOpenOption/")
            .is_some_and(|constant| names.contains(&constant))
    };
    let copy = |names: &[&str]| {
        option
            .strip_prefix("java/nio/file/StandardCopyOption/")
            .is_some_and(|constant| names.contains(&constant))
    };
    match (owner, name) {
        (
            "java/nio/file/Files",
            "exists"
            | "notExists"
            | "isDirectory"
            | "isRegularFile"
            | "readAttributes"
            | "getAttribute"
            | "getLastModifiedTime"
            | "getPosixFilePermissions"
            | "getOwner",
        )
        | ("java/nio/file/Path", "toRealPath") => option == NOFOLLOW,
        ("java/nio/file/Files", "newInputStream") => open(&["READ"]),
        (
            "java/nio/file/Files",
            "newOutputStream" | "newBufferedWriter" | "write" | "writeString",
        ) => open(&[
            "READ",
            "WRITE",
            "APPEND",
            "TRUNCATE_EXISTING",
            "CREATE",
            "CREATE_NEW",
            "SPARSE",
            "SYNC",
            "DSYNC",
        ]),
        ("java/nio/file/Files", "copy") if descriptor.starts_with("(Ljava/io/InputStream;") => {
            copy(&["REPLACE_EXISTING", "ATOMIC_MOVE", "COPY_ATTRIBUTES"])
        }
        ("java/nio/file/Files", "copy") => copy(&["REPLACE_EXISTING", "ATOMIC_MOVE"]),
        ("java/nio/file/Files", "move") => {
            copy(&["REPLACE_EXISTING", "ATOMIC_MOVE", "COPY_ATTRIBUTES"])
        }
        _ => false,
    }
}

/// Whether descriptor parameter `param` is an option varargs array.
pub(crate) fn option_array_param(param: &str) -> bool {
    matches!(
        param,
        "[Ljava/nio/file/OpenOption;"
            | "[Ljava/nio/file/CopyOption;"
            | "[Ljava/nio/file/LinkOption;"
    )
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
/// - **F. Mixin's service lookup** ([`MIXIN_GET_SERVICE`]), exactly
///   `org.spongepowered.asm.service.MixinService.getService()`, at [`OperandTier::Pure`]
///   (it takes no operand). In the sponge-mixin the game's Fabric Loader 0.20.1 ships
///   (0.17.5+mixin.0.8.7, `fetch_mixin.sh`), it is `getInstance().getServiceInstance()`:
///   `getInstance` returns the static singleton, and `getServiceInstance` (synchronized) its
///   `service` field. Only while that field is null does it run `initService`, the
///   `ServiceLoader` lookup. On Fabric, Knot initialises Mixin (`MixinBootstrap.init`) before
///   any config plugin runs, so a plugin's call is a field read, and the service it answers
///   is the one already built. Config plugins call it to reach the bytecode provider
///   (`getBytecodeProvider().getClassNode`), so every jar whose plugin does used to set the
///   epoch in the interpreter's run of its plugins. Exact class: the entry names the parent's
///   class, and a jar that ships its own `MixinService` sets the epoch anyway (the
///   interpreter's jar-owner check, [`Runtime::io_counted_call`]; on HotSpot,
///   `FabricClassLoader` loads `org.spongepowered` parent-first, and `LibraryPolicy` passes
///   the parent's `getService`).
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
    let (owner, name, descriptor) = MIXIN_GET_SERVICE;
    if r.owner == owner && r.name == name && r.descriptor == descriptor {
        return Some(OperandTier::Pure);
    }
    // H. JDK 25 Runtime is final. maxMemory() is a no-argument native heap
    // capacity query. No callback, file access or request for collection. The
    // launch-dependent long stays counted (HotSpot's model passes JdkData).
    if r.owner == "java/lang/Runtime" && r.name == "maxMemory" && r.descriptor == "()J" {
        return Some(OperandTier::JdkData);
    }
    // G. Thread-protocol & thread-identity keys (`docs/hotspot/threads.md`, M19):
    // reading thread identity/toString, polling a future, timed waits, and window-end
    // lifecycle keys neither mutate nor depend on VFS state, so counting them must not
    // taint the file epoch (which would re-trigger Kiwi's Mixin-selection refusal).
    if thread_protocol_file_inert(r) {
        return Some(OperandTier::Other);
    }
    None
}

/// Entry F of [`file_inert_tier`]: Mixin's `MixinService.getService()`, by exact owner, name
/// and descriptor.
const MIXIN_GET_SERVICE: (&str, &str, &str) = (
    "org/spongepowered/asm/service/MixinService",
    "getService",
    "()Lorg/spongepowered/asm/service/IMixinService;",
);

/// Thread-protocol and thread-identity count keys that are strictly file-inert (M19).
///
/// Skipping an executor callback can omit writes. In particular invokeAny and timed
/// invokeAll count skipped work here. A supervision-only observation of an executed task
/// uses the explicit file-inert path at the source, never this shared allow-list.
fn thread_protocol_file_inert(r: &MethodRef) -> bool {
    match (r.owner.as_str(), r.name.as_str()) {
        (
            "java/lang/Thread",
            "getId"
            | "threadId"
            | "getName"
            | "setName"
            | "isDaemon"
            | "setDaemon"
            | "toString"
            | "getContextClassLoader"
            | "getUncaughtExceptionHandler",
        ) => true,
        ("java/lang/Thread", "getStackTrace") => r.descriptor == "()[Ljava/lang/StackTraceElement;",
        ("java/lang/Thread", "currentThread") => r.descriptor == "()Ljava/lang/Thread;",
        ("java/lang/Thread", "join") => r.descriptor == "(J)V" || r.descriptor == "(JI)V",
        ("java/util/logging/LogRecord", "getThreadID" | "getLongThreadID") => true,
        ("java/util/concurrent/ForkJoinWorkerThread", "getPool" | "getPoolIndex" | "getClass") => {
            true
        }
        (
            "java/util/concurrent/Future"
            | "java/util/concurrent/CompletableFuture"
            | "java/util/concurrent/FutureTask",
            "isDone"
            | "state"
            | "getNow"
            | "resultNow"
            | "exceptionNow"
            | "isCompletedExceptionally"
            | "isCancelled",
        ) => true,
        (
            "java/util/concurrent/Future"
            | "java/util/concurrent/CompletableFuture"
            | "java/util/concurrent/FutureTask",
            "get",
        ) => r
            .descriptor
            .starts_with("(JLjava/util/concurrent/TimeUnit;)"),
        ("java/util/concurrent/CountDownLatch", "await") => {
            r.descriptor == "(JLjava/util/concurrent/TimeUnit;)Z"
        }
        (
            "java/util/concurrent/ExecutorService"
            | "java/util/concurrent/ThreadPoolExecutor"
            | "java/util/concurrent/ScheduledThreadPoolExecutor",
            "awaitTermination",
        ) => true,
        ("java/util/concurrent/TimeUnit", "timedJoin" | "timedWait") => true,
        (
            "java/util/concurrent/CompletableFuture" | "java/util/concurrent/CompletionStage",
            "anyOf"
            | "thenApply"
            | "thenAccept"
            | "thenRun"
            | "handle"
            | "whenComplete"
            | "exceptionally"
            | "exceptionallyCompose"
            | "thenCombine"
            | "thenCompose"
            | "thenAcceptBoth"
            | "runAfterBoth"
            | "applyToEither"
            | "acceptEither"
            | "runAfterEither",
        ) => true,
        ("java/util/concurrent/ExecutorCompletionService", "take" | "poll") => true,
        (
            "java/util/concurrent/ThreadPoolExecutor"
            | "java/util/concurrent/ScheduledThreadPoolExecutor"
            | "java/util/concurrent/ForkJoinPool"
            | "java/util/concurrent/CompletableFuture"
            | "java/util/concurrent/FutureTask"
            | "java/util/concurrent/locks/ReentrantLock"
            | "java/util/concurrent/locks/ReentrantReadWriteLock"
            | "java/util/concurrent/locks/ReentrantReadWriteLock$ReadLock"
            | "java/util/concurrent/locks/ReentrantReadWriteLock$WriteLock"
            | "java/util/concurrent/CountDownLatch"
            | "java/util/concurrent/Semaphore"
            | "java/util/concurrent/Phaser"
            | "java/util/concurrent/locks/StampedLock"
            | "java/util/concurrent/locks/AbstractQueuedSynchronizer",
            "toString",
        ) => true,
        ("java/util/concurrent/Executors", "newCachedThreadPool") => true,
        ("hotspot", name) => {
            name.starts_with("mod thread ")
                || name.starts_with("scheduled delayed/periodic task")
                || name.starts_with("saturable pool")
                || name.starts_with("unbounded thread pool")
        }
        _ => false,
    }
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
/// Review round 8 (F3): a JDK class that is itself a stream, reader, writer, channel or
/// scanner, whose counted primitive results are refused. Narrower than [`stream_class`], which
/// takes all of `java.util.zip` (`Adler32`, `CRC32` and `Deflater` are no streams).
fn stream_type(class: &str) -> bool {
    class.starts_with("java/nio/channels/")
        // Review round 9 (B4.3): `StreamTokenizer.nextToken` reads its reader like a stream
        // (`while (st.nextToken() != TT_EOF)` spins on a counted `0`).
        || matches!(
            class,
            "java/util/Scanner" | "java/io/RandomAccessFile" | "java/io/StreamTokenizer"
        )
        || ((class.starts_with("java/io/")
            || class.starts_with("java/util/zip/")
            || class.starts_with("java/util/jar/"))
            && ["Stream", "Reader", "Writer"]
                .iter()
                .any(|kind| class.ends_with(kind)))
}

pub(crate) fn stream_class(class: &str) -> bool {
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

/// **The first-mark ladder** (w1220 P5, stage 1.3): an opt-in, bounded record of every attempt
/// to set the epoch, so "which slot first marks the root, and which members would still mark
/// once it is known" can be read off any tip instead of a hand-applied patch.
///
/// Diagnostic only. Nothing reads it to decide an answer, it never changes a mark, and it is
/// off unless the embedder calls [`ladder::enable`] (decaf-hotspot's `--fabric-epoch-ladder`).
/// It is process-wide like [`trace_epoch`]: the root mark it describes belongs to the one
/// session a launch opens.
///
/// - Every [`Runtime::io_set_epoch`] call is one attempt, whether the root was already
///   unknown or not. A direct mark of `/` that no counted call names (a poisoned stream,
///   `HostContext::mark_path_unknown("/")`) is recorded as [`ladder::DIRECT`] when it is the
///   transition.
/// - Rows carry the label of the slot that was current ([`ladder::slot`]): `open`, an
///   entrypoint index, `end`.
/// - [`ladder::enable_causes`] (a client launch) also keeps each distinct cause with its rule,
///   stage, paths and Java call site, the ones an earlier mark hides included: an answer or a
///   direct mark that finds the root already unknown makes no attempt, but is a cause.
/// - The first [`ladder::ROWS`] attempts are kept in order, and every transition (known to
///   unknown) up to [`ladder::TRANSITIONS`]. Beyond those only the per-slot, per-member
///   counts grow, which are bounded by the members a launch can name.
pub mod ladder {
    use super::{MethodRef, OperandTier};
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::ThreadId;

    /// Ordered attempts kept.
    pub const ROWS: usize = 512;
    /// Transitions kept. A root mark is never reset in a launch; only the plugin runs' file
    /// snapshot restores (`StdHost::restore_files`) can make a second one.
    pub const TRANSITIONS: usize = 64;
    /// The member text of a direct root mark.
    pub const DIRECT: &str = "<direct root mark>";

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Row {
        /// Attempt number, from 0, in the order the process made them.
        pub seq: u64,
        pub slot: String,
        /// `owner#name descriptor`, or [`DIRECT`].
        pub member: String,
        /// `Pure`, `JdkData`, `Other`, or empty for [`DIRECT`].
        pub tier: String,
        /// Whether the root was already unknown before this attempt.
        pub already: bool,
    }

    #[derive(Clone, Debug, Default)]
    pub struct Ladder {
        pub slot: String,
        pub next: u64,
        pub rows: Vec<Row>,
        pub transitions: Vec<Row>,
        /// `(slot, [(member, attempts)])` in the order slots and members first appeared.
        pub by_slot: Vec<(String, Vec<(String, u64)>)>,
        /// The full cause list ([`enable_causes`]); `None` leaves the ladder as it always was.
        pub causes: Option<Causes>,
        /// Record only this thread's attempts (unit tests, which share the process).
        owner: Option<ThreadId>,
    }

    /// Distinct causes kept. Later ones only raise [`Causes::dropped`].
    pub const CAUSES: usize = 16384;
    /// Keep the original budget for rows that can contain a Java stack. Frequent hooks
    /// can otherwise crowd out the later entrypoints, even with the per-member limit.
    pub const DETAILED_CAUSES: usize = 4096;
    /// Call sites read for one member, by one rule, in one slot. Later attempts of it are
    /// still counted, under [`Site::Limit`].
    pub const SITES: u32 = 64;

    /// Which rule marked the files, or would have if they were still known.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum Source {
        /// A counted call that is not file-inert.
        Counted,
        /// A callback the bootstrap pass counted instead of ran.
        Bootstrap,
        /// The first bootstrap mark, set again once Mixin selection is done.
        Held,
        /// A registration whose listeners are not proven file-inert.
        Registration,
        /// An answered game member that a selected Mixin may hook.
        Hooked,
        /// The root marked with no call to name.
        Direct,
        /// One path marked, not the root.
        Path,
    }

    impl Source {
        pub fn text(self) -> &'static str {
            match self {
                Self::Counted => "counted_call",
                Self::Bootstrap => "bootstrap_callback",
                Self::Held => "held_bootstrap_mark",
                Self::Registration => "registration_listeners",
                Self::Hooked => "mixin_hooked_answer",
                Self::Direct => "direct_root_mark",
                Self::Path => "path_mark",
            }
        }
    }

    /// Where the JVM made the call.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    pub enum Site {
        /// Made outside a native call from Java (the interpreter or the loader), or the
        /// stack could not be read.
        None,
        /// The per-member or launch-wide stack budget was exhausted.
        Limit,
        /// Innermost first.
        Frames(Vec<String>),
    }

    /// One distinct reason the files are unknown: rule, member, paths, place and call site.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    pub struct Cause {
        /// The first attempt's number, from 0, counting every noted cause.
        pub seq: u64,
        pub slot: String,
        /// What the slot was running, as the embedder names it ([`stage`]).
        pub stage: String,
        pub source: Source,
        pub member: String,
        pub tier: String,
        /// Whether the root (for [`Source::Path`], the path) was unknown before the first one.
        pub already: bool,
        /// The virtual paths the call named, where the model was given them.
        pub paths: Vec<String>,
        /// Made off the thread that runs the stages. `slot` is then only when, not who.
        pub worker: bool,
        pub site: Site,
        pub attempts: u64,
    }

    /// Bounded observations of counted reads. They are not file mutations or additional marks.
    pub const READ_LIMIT: usize = 1024;

    #[derive(Clone, Debug)]
    pub struct CountedRead {
        pub slot: String,
        pub stage: String,
        pub member: String,
        pub path: Option<String>,
        pub worker: bool,
    }

    #[derive(Clone, Debug, Default)]
    pub struct Causes {
        pub counted_reads: Vec<CountedRead>,
        pub reads_dropped: u64,
        pub kept: Vec<Cause>,
        /// Attempts whose cause came after the first [`CAUSES`].
        pub dropped: u64,
        pub noted: u64,
        /// Java fast paths taken after the root was unknown, which name no member here.
        pub unnamed_fast_calls: u64,
        stage: String,
        runner: Option<ThreadId>,
        /// Noted inside a native call at this depth, waiting for its call site.
        pending: Vec<(ThreadId, u32, Cause)>,
        index: HashMap<Cause, usize>,
        read: HashMap<(String, String, Source), u32>,
    }

    impl Causes {
        fn observe_read(&mut self, slot: &str, member: &MethodRef, path: Option<&str>) {
            if self.counted_reads.len() >= READ_LIMIT {
                self.reads_dropped += 1;
                return;
            }
            // Do not record a path outside the virtual game, arbitrary payloads or overlong names.
            let path = path.filter(|p| p.starts_with("/horizon/game/") && p.len() <= 4095);
            self.counted_reads.push(CountedRead {
                slot: slot.to_owned(),
                stage: self.stage.clone(),
                member: format!("{}#{}{}", member.owner, member.name, member.descriptor),
                path: path.map(str::to_owned),
                worker: self
                    .runner
                    .is_some_and(|runner| runner != std::thread::current().id()),
            });
        }

        fn wants_site(&self, thread: ThreadId, depth: u32) -> bool {
            if self.kept.len() >= DETAILED_CAUSES {
                return false;
            }
            self.pending.iter().any(|(owner, at, cause)| {
                *owner == thread
                    && *at >= depth
                    && self
                        .read
                        .get(&(cause.slot.clone(), cause.member.clone(), cause.source))
                        .is_none_or(|n| *n < SITES)
            })
        }

        /// Give `thread`'s causes from `depth` inwards their call site.
        fn settle(&mut self, thread: ThreadId, depth: u32, site: Option<&[String]>) {
            let (ready, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
                .into_iter()
                .partition(|(owner, at, _)| *owner == thread && *at >= depth);
            self.pending = waiting;
            for (_, _, mut cause) in ready {
                // Retain the stage, member, worker and paths. Limit only the site and
                // avoid allocating another read counter once stacks are no longer read.
                if self.kept.len() >= DETAILED_CAUSES {
                    cause.site = Site::Limit;
                    self.keep(cause);
                    continue;
                }
                let read = self
                    .read
                    .entry((cause.slot.clone(), cause.member.clone(), cause.source))
                    .or_default();
                cause.site = if *read >= SITES {
                    Site::Limit
                } else if let Some(frames) = site {
                    *read += 1;
                    Site::Frames(frames.to_vec())
                } else {
                    Site::None
                };
                self.keep(cause);
            }
        }

        fn keep(&mut self, cause: Cause) {
            let key = Cause {
                seq: 0,
                already: false,
                ..cause.clone()
            };
            if let Some(at) = self.index.get(&key) {
                self.kept[*at].attempts += 1;
            } else if self.kept.len() < CAUSES {
                self.index.insert(key, self.kept.len());
                self.kept.push(cause);
            } else {
                self.dropped += 1;
            }
        }
    }

    #[test]
    fn epoch_ladder_retains_later_slots_after_stack_saturation() {
        let mut causes = Causes::default();
        let owner = std::thread::current().id();
        let sample = |seq: usize, slot: usize| Cause {
            seq: seq as u64,
            slot: slot.to_string(),
            stage: "client".into(),
            source: Source::Hooked,
            member: "test#method()V".into(),
            tier: "Other".into(),
            already: seq != 0,
            paths: vec!["/horizon/game/config/a".into()],
            worker: false,
            site: Site::None,
            attempts: 1,
        };
        for i in 0..DETAILED_CAUSES - 1 {
            causes.keep(sample(i, i));
        }
        for i in DETAILED_CAUSES - 1..=DETAILED_CAUSES {
            causes.pending.push((owner, 1, sample(i, i)));
        }
        assert!(causes.wants_site(owner, 1));
        causes.settle(owner, 1, Some(&["first".into()]));
        assert_eq!(
            causes.kept[DETAILED_CAUSES - 1].site,
            Site::Frames(vec!["first".into()])
        );
        let later = DETAILED_CAUSES;
        assert_eq!(causes.kept[later].site, Site::Limit);
        causes.pending.push((owner, 1, sample(later + 1, later)));
        assert!(!causes.wants_site(owner, 1));
        causes.settle(owner, 1, None);
        assert_eq!(causes.kept[later].attempts, 2);
        let mut other = sample(later + 2, later);
        other.paths[0].push('b');
        causes.pending.push((owner, 1, other));
        causes.settle(owner, 1, None);
        assert_eq!(causes.kept.len(), later + 2);
        assert_eq!(causes.read.len(), 1);
        for i in later + 2..=CAUSES {
            causes.keep(sample(i + 1, i));
        }
        assert_eq!(causes.kept.len(), CAUSES);
        assert_eq!(causes.dropped, 1);
    }

    /// Whether the cause list is recording.
    static CAUSES_ON: AtomicBool = AtomicBool::new(false);

    thread_local! {
        /// Native calls from Java this thread is inside of.
        static DEPTH: Cell<u32> = const { Cell::new(0) };
        /// The paths the call being classified names ([`paths`]).
        static PATHS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    static LADDER: Mutex<Option<Ladder>> = Mutex::new(None);
    /// Whether a ladder is recording: the one check an attempt pays when it is off.
    static ON: AtomicBool = AtomicBool::new(false);

    fn with<R>(f: impl FnOnce(&mut Ladder) -> R) -> Option<R> {
        let mut guard = LADDER
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_mut().map(f)
    }

    /// Start recording, discarding any earlier ladder. The current slot is `slot`.
    pub fn enable(slot: &str) {
        start(slot, None);
    }

    /// [`enable`] for the calling thread's attempts only.
    #[cfg(test)]
    pub(crate) fn enable_for_this_thread(slot: &str) {
        start(slot, Some(std::thread::current().id()));
    }

    fn start(slot: &str, owner: Option<ThreadId>) {
        let mut guard = LADDER
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(Ladder {
            slot: slot.to_owned(),
            owner,
            ..Ladder::default()
        });
        CAUSES_ON.store(false, Ordering::Release);
        ON.store(true, Ordering::Release);
    }

    /// Also keep every distinct cause, those hidden behind an earlier mark included, in the
    /// ladder already started. It reads marks and never makes one. `at` names the first stage.
    pub fn enable_causes(at: &str) {
        if with(|ladder| ladder.causes = Some(Causes::default())).is_some() {
            stage(at);
            CAUSES_ON.store(true, Ordering::Release);
        }
    }

    pub fn causes_on() -> bool {
        CAUSES_ON.load(Ordering::Acquire)
    }

    /// Name what runs from now on, on this thread. No effect without a cause list.
    pub fn stage(label: &str) {
        with(|ladder| {
            if let Some(causes) = &mut ladder.causes {
                causes.stage = label.to_owned();
                causes.runner = Some(std::thread::current().id());
            }
        });
    }

    /// A native call from Java, open until dropped. The causes noted inside it get the site
    /// [`Native::leave`] is given.
    pub struct Native {
        depth: u32,
    }

    /// Java called a native. `None` without a cause list, at the cost of one load.
    #[inline]
    pub fn enter() -> Option<Native> {
        causes_on().then(|| {
            let depth = DEPTH.get() + 1;
            DEPTH.set(depth);
            Native { depth }
        })
    }

    impl Native {
        /// Whether a cause noted inside this call still needs its site.
        pub fn wants_site(&self) -> bool {
            let thread = std::thread::current().id();
            with(|ladder| {
                ladder
                    .causes
                    .as_ref()
                    .is_some_and(|causes| causes.wants_site(thread, self.depth))
            })
            .unwrap_or(false)
        }

        pub fn leave(self, site: Option<&[String]>) {
            let thread = std::thread::current().id();
            with(|ladder| {
                if let Some(causes) = &mut ladder.causes {
                    causes.settle(thread, self.depth, site);
                }
            });
        }
    }

    impl Drop for Native {
        fn drop(&mut self) {
            DEPTH.set(self.depth - 1);
        }
    }

    /// Separate diagnostic of reads that the host has already counted. Never request a
    /// stack for one of these and never add a cause or change a model decision.
    pub fn note_file_read(call: &MethodRef, path: Option<&str>) {
        if !causes_on()
            || call.owner != "java/nio/file/Files"
            || !matches!(
                call.name.as_str(),
                "readString" | "newInputStream" | "newBufferedReader"
            )
            || !call.descriptor.starts_with("(Ljava/nio/file/Path;")
        {
            return;
        }
        with(|ladder| {
            if ladder
                .owner
                .is_some_and(|owner| owner != std::thread::current().id())
            {
                return;
            }
            if let Some(causes) = &mut ladder.causes {
                causes.observe_read(&ladder.slot, call, path);
            }
        });
    }

    #[test]
    fn epoch_ladder_counts_read_observations_separately_and_bounds_paths() {
        let mut causes = Causes::default();
        let read = MethodRef {
            owner: "java/nio/file/Files".into(),
            name: "readString".into(),
            descriptor: "(Ljava/nio/file/Path;)Ljava/lang/String;".into(),
        };
        causes.observe_read("5", &read, Some("/horizon/game/config/file.toml"));
        causes.observe_read("6", &read, Some("/outside.txt"));
        let long = format!("/horizon/game/{}", "a".repeat(4096));
        causes.observe_read("7", &read, Some(&long));
        for _ in 3..READ_LIMIT + 2 {
            causes.observe_read("8", &read, None);
        }
        assert_eq!(causes.counted_reads.len(), READ_LIMIT);
        assert_eq!(causes.reads_dropped, 2);
        assert_eq!(
            causes.counted_reads[0].path.as_deref(),
            Some("/horizon/game/config/file.toml")
        );
        assert!(causes.counted_reads[1..].iter().all(|r| r.path.is_none()));
        assert_eq!(causes.noted, 0);
        assert!(causes.kept.is_empty() && causes.pending.is_empty());
    }

    /// Names the paths of the calls classified while it lives.
    pub struct Paths(Option<Vec<String>>);

    /// `named` is only asked with a cause list.
    pub fn paths(named: impl FnOnce() -> Vec<String>) -> Paths {
        Paths(causes_on().then(|| {
            let mut named = named();
            named.dedup();
            PATHS.with(|paths| paths.replace(named))
        }))
    }

    impl Drop for Paths {
        fn drop(&mut self) {
            if let Some(outer) = self.0.take() {
                PATHS.with(|paths| *paths.borrow_mut() = outer);
            }
        }
    }

    fn note_cause(source: Source, member: String, tier: String, already: bool, paths: Vec<String>) {
        let thread = std::thread::current().id();
        let depth = DEPTH.get();
        with(|ladder| {
            if ladder.owner.is_some_and(|owner| owner != thread) {
                return;
            }
            let slot = ladder.slot.clone();
            let Some(causes) = &mut ladder.causes else {
                return;
            };
            let cause = Cause {
                seq: causes.noted,
                slot,
                stage: causes.stage.clone(),
                source,
                member,
                tier,
                already,
                paths,
                worker: causes.runner.is_some_and(|runner| runner != thread),
                site: Site::None,
                attempts: 1,
            };
            causes.noted += 1;
            if depth == 0 {
                causes.keep(cause);
            } else {
                causes.pending.push((thread, depth, cause));
            }
        });
    }

    /// `cause` would have marked the root, which is already unknown, and makes no attempt.
    /// Only the cause list has it.
    pub(crate) fn note_hidden(cause: &MethodRef, tier: OperandTier, source: Source) {
        if causes_on() {
            note_cause(
                source,
                format!("{}#{}{}", cause.owner, cause.name, cause.descriptor),
                format!("{tier:?}"),
                true,
                PATHS.with(|paths| paths.borrow().clone()),
            );
        }
    }

    /// A direct root mark that found the root already unknown.
    pub(crate) fn note_hidden_direct() {
        if causes_on() {
            note_cause(
                Source::Direct,
                DIRECT.to_owned(),
                String::new(),
                true,
                PATHS.with(|paths| paths.borrow().clone()),
            );
        }
    }

    /// `path` alone became unknown. `contents`: only what it holds, not whether it exists.
    pub(crate) fn note_path(path: &str, contents: bool, already: bool) {
        if causes_on() {
            let member = if contents {
                "<file contents unknown>"
            } else {
                "<path unknown>"
            };
            note_cause(
                Source::Path,
                member.to_owned(),
                String::new(),
                already,
                vec![path.to_owned()],
            );
        }
    }

    /// A Java fast path answered after the root was unknown, without naming its member.
    pub fn note_unnamed_fast_call() {
        if causes_on() {
            with(|ladder| {
                if let Some(causes) = &mut ladder.causes {
                    causes.unnamed_fast_calls += 1;
                }
            });
        }
    }

    /// Keep recording into the ladder already started, now under `slot`; start one at `slot`
    /// when none is recording. w1220 P5 stage 2: decaf-hotspot starts the ladder at the
    /// bootstrap pass (slot `bootstrap`), before the slot `open` its runner names.
    pub fn continue_at(slot: &str) {
        if with(|ladder| ladder.slot = slot.to_owned()).is_none() {
            start(slot, None);
        }
    }

    /// Name the slot later attempts belong to. No effect when recording is off.
    pub fn slot(label: &str) {
        with(|ladder| ladder.slot = label.to_owned());
    }

    /// Stop recording and hand back what was recorded.
    pub fn take() -> Option<Ladder> {
        let mut guard = LADDER
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ON.store(false, Ordering::Release);
        CAUSES_ON.store(false, Ordering::Release);
        let mut ladder = guard.take()?;
        if let Some(causes) = &mut ladder.causes {
            for (_, _, cause) in std::mem::take(&mut causes.pending) {
                causes.keep(cause);
            }
        }
        Some(ladder)
    }

    /// True only while an opt-in epoch trace is running.
    pub fn on() -> bool {
        ON.load(Ordering::Acquire)
    }

    fn note(member: String, tier: String, already: bool) {
        with(|ladder| {
            if ladder
                .owner
                .is_some_and(|owner| owner != std::thread::current().id())
            {
                return;
            }
            let row = Row {
                seq: ladder.next,
                slot: ladder.slot.clone(),
                member,
                tier,
                already,
            };
            ladder.next += 1;
            match ladder.by_slot.last_mut() {
                Some((slot, _)) if *slot == row.slot => {}
                _ => ladder.by_slot.push((row.slot.clone(), Vec::new())),
            }
            let members = &mut ladder.by_slot.last_mut().expect("pushed above").1;
            match members.iter_mut().find(|(member, _)| *member == row.member) {
                Some((_, n)) => *n += 1,
                None => members.push((row.member.clone(), 1)),
            }
            if !already && ladder.transitions.len() < TRANSITIONS {
                ladder.transitions.push(row.clone());
            }
            if ladder.rows.len() < ROWS {
                ladder.rows.push(row);
            }
        });
    }

    pub(crate) fn note_attempt(
        cause: &MethodRef,
        tier: OperandTier,
        already: bool,
        source: Source,
    ) {
        if !on() {
            return;
        }
        let member = format!("{}#{}{}", cause.owner, cause.name, cause.descriptor);
        let tier = format!("{tier:?}");
        if causes_on() {
            let paths = PATHS.with(|paths| paths.borrow().clone());
            note_cause(source, member.clone(), tier.clone(), already, paths);
        }
        note(member, tier, already);
    }

    pub(crate) fn note_direct() {
        if on() {
            if causes_on() {
                let paths = PATHS.with(|paths| paths.borrow().clone());
                note_cause(
                    Source::Direct,
                    DIRECT.to_owned(),
                    String::new(),
                    false,
                    paths,
                );
            }
            note(DIRECT.to_owned(), String::new(), false);
        }
    }
}

/// One entry of [`PROVEN_NON_MUTATING`]: an exact JDK 25 `(owner, name, descriptor)` pair
/// proven unable to change any file's bytes, existence, name, length, or position-dependent
/// later writes, and unable to run mod or library code that does, provided the call's operand
/// evidence satisfies `max_tier` and the owner is not shadowed by a jar class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProvenNonMutating {
    pub owner: &'static str,
    pub name: &'static str,
    pub descriptor: &'static str,
    /// Richest [`OperandTier`] allowed for this entry to remain non-mutating.
    /// Calls with no operand evidence (`OperandTier::Other`) never match.
    pub max_tier: OperandTier,
    /// One-line proof why the real JDK 25 method cannot mutate files or run code that does,
    /// and why the entry is present.
    #[allow(dead_code)]
    pub reason: &'static str,
}

/// Positive allow-list of exact JDK 25 calls proven non-mutating for declared session config
/// files and session folders when their operand evidence satisfies `max_tier`.
///
/// Every entry was checked against JDK 25 (`Temurin-25.0.4.1+1-LTS` via
/// `~/jdks/jdk-25/bin/javap -p -s java.nio.file.Files`; project pins `25.0.5+8`).
/// No descriptor-shape matchers are permitted; every counted or refused call NOT matching an
/// entry here (or lacking its operand evidence) taints declared session files and folders at
/// the counter itself (`session_counter::CountedCalls::record_count_primitive`).
pub const PROVEN_NON_MUTATING: &[ProvenNonMutating] = &[
    // 1-10. Read-only java/nio/file/Files queries (exact descriptors on final class Files,
    // gated on OperandTier::JdkData proving the Path is a Decaf/JDK default or zip Path and
    // every LinkOption is an allowed JDK constant). Needed by session-config tests that read
    // or stat sibling/unmodelled paths after the global epoch without tainting declared files
    // (e.g. `nested_session_config_answers_only_the_declared_files`,
    // `commons_io_reads_a_known_file_from_the_model`, and `io_epoch` unit tests).
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "readString",
        descriptor: "(Ljava/nio/file/Path;)Ljava/lang/String;",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class; fixed-UTF-8 whole-file read on a proven JDK default/zip Path (tier <= JdkData) cannot run mod Path/FileSystemProvider code or alter any file or channel position.",
    },
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "readAllBytes",
        descriptor: "(Ljava/nio/file/Path;)[B",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class; whole-file byte read on a proven JDK default/zip Path (tier <= JdkData) cannot run mod Path/FileSystemProvider code or alter any file or channel position.",
    },
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "readAllLines",
        descriptor: "(Ljava/nio/file/Path;)Ljava/util/List;",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class; fixed-UTF-8 whole-file line read on a proven JDK default/zip Path (tier <= JdkData) cannot run mod Path/FileSystemProvider code or alter any file or channel position.",
    },
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "exists",
        descriptor: "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class and final LinkOption enum; read-only stat/lstat on a proven JDK default/zip Path with allowed LinkOptions (tier <= JdkData) cannot run mod code or alter any file.",
    },
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "notExists",
        descriptor: "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class and final LinkOption enum; read-only stat/lstat on a proven JDK default/zip Path with allowed LinkOptions (tier <= JdkData) cannot run mod code or alter any file.",
    },
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "isDirectory",
        descriptor: "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class and final LinkOption enum; read-only directory stat on a proven JDK default/zip Path with allowed LinkOptions (tier <= JdkData) cannot run mod code or alter any file.",
    },
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "isRegularFile",
        descriptor: "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class and final LinkOption enum; read-only regular-file stat on a proven JDK default/zip Path with allowed LinkOptions (tier <= JdkData) cannot run mod code or alter any file.",
    },
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "isSymbolicLink",
        descriptor: "(Ljava/nio/file/Path;)Z",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class; read-only lstat check on a proven JDK default/zip Path (tier <= JdkData) cannot run mod Path/FileSystemProvider code or alter any file.",
    },
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "isReadable",
        descriptor: "(Ljava/nio/file/Path;)Z",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class; read-only access check on a proven JDK default/zip Path (tier <= JdkData) cannot run mod Path/FileSystemProvider code or alter any file.",
    },
    ProvenNonMutating {
        owner: "java/nio/file/Files",
        name: "isExecutable",
        descriptor: "(Ljava/nio/file/Path;)Z",
        max_tier: OperandTier::JdkData,
        reason: "final JDK class; read-only access check on a proven JDK default/zip Path (tier <= JdkData) cannot run mod Path/FileSystemProvider code or alter any file.",
    },
];

impl ProvenNonMutating {
    pub fn matches(&self, r: &MethodRef, tier: OperandTier) -> bool {
        r.owner == self.owner
            && r.name == self.name
            && r.descriptor == self.descriptor
            && tier <= self.max_tier
    }
}

/// Whether `r` with operand evidence `tier` is on [`PROVEN_NON_MUTATING`], the positive list
/// of exact JDK 25 calls proven unable to change any file (directly or through code they run).
/// Calls lacking operand evidence (`OperandTier::Other`) always return `false`.
pub fn is_proven_non_mutating_call(r: &MethodRef, tier: OperandTier) -> bool {
    PROVEN_NON_MUTATING
        .iter()
        .any(|entry| entry.matches(r, tier))
}

/// Whether a counted or refused call to `r` with operand evidence `tier` must taint declared
/// session config files and session folders.
///
/// Inverted (fail-closed) rule: every counted or refused call taints unless `r` and `tier`
/// match an entry on [`PROVEN_NON_MUTATING`].
#[cfg(test)]
pub fn is_session_mutation_call(r: &MethodRef, tier: OperandTier) -> bool {
    !is_proven_non_mutating_call(r, tier)
}

impl<H: Host> Runtime<'_, H> {
    /// Operand evidence tier for session-file taint proofs. Stricter than [`Self::io_call_tier`]
    /// on missing arguments (an empty or short `args` slice provides no operand evidence and
    /// therefore yields [`OperandTier::Other`]) and on `java/nio/file/Path` parameters (which
    /// must be `null`, a Decaf-made `HostKind::Path`, or an exact non-shadowed JDK `UnixPath` /
    /// `ZipPath`).
    pub(crate) fn io_session_tier(
        &self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> OperandTier {
        let params = crate::runtime::jdk_string_builder::parameters(&r.descriptor);
        if args.len() != params.len() {
            return OperandTier::Other;
        }
        for (param, arg) in params.iter().zip(args) {
            if *param == "Ljava/nio/file/Path;" {
                let proven_jdk_path = *arg == Value::Ref(None)
                    || host_path::path_key(arg).is_some()
                    || jar_object::object_class(arg).is_some_and(|class| {
                        matches!(class, "sun/nio/fs/UnixPath" | "jdk/nio/zipfs/ZipPath")
                            && !self.has_class(class)
                            && !self.linked.contains_key(class)
                    });
                if !proven_jdk_path {
                    return OperandTier::Other;
                }
            }
        }
        self.io_call_tier(r, receiver, args)
    }

    // Session files survive a global comparison failure only across operations that cannot
    // have mutated them. Every counted or refused call taints declared session files and
    // folders unless `NoSessionTaint::prove` succeeds.
    pub(crate) fn io_session_mutation(&self, r: &MethodRef, tier: OperandTier) -> bool {
        if self.host.session_config_paths().is_none() && self.host.session_folder_paths().is_none()
        {
            return false;
        }
        let jdk_owner = !self.has_class(&r.owner) && !self.linked.contains_key(&r.owner);
        crate::runtime::NoSessionTaint::prove(r, tier, jdk_owner).is_none()
    }

    /// Apply confined session-file taint for a concrete-target file operation with non-empty
    /// canonical `paths` and return the [`crate::runtime::ConfinedSessionTaint`] token proving the
    /// confined marks were applied. Returns `None` if `paths` is empty or `r` is not a
    /// concrete-target file operation (forcing the counter to taint all declared session files).
    pub(crate) fn io_taint_confined_paths(
        &mut self,
        r: &MethodRef,
        paths: &[String],
    ) -> Option<crate::runtime::ConfinedSessionTaint> {
        if paths.is_empty() {
            return None;
        }
        if let ("java/nio/file/Files", "createTempFile", [directory]) =
            (r.owner.as_str(), r.name.as_str(), paths)
        {
            self.io_taint_created_in(directory);
            return Some(crate::runtime::ConfinedSessionTaint::new_confined_after_taint());
        }
        if Runtime::<StdHost>::io_changes_files(r) {
            self.io_taint_counted_paths(r, paths);
            return Some(crate::runtime::ConfinedSessionTaint::new_confined_after_taint());
        }
        None
    }

    /// Record a counted file/IO call with its exact operand evidence and confined target paths,
    /// passing the resulting [`crate::runtime::CountSessionTaint`] proof into the host's single counter
    /// primitive.
    pub(crate) fn count_io_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let jdk_owner = !self.has_class(&r.owner) && !self.linked.contains_key(&r.owner);
        let tier = self.io_session_tier(r, receiver, args);
        let taint = if let Some(proof) = crate::runtime::NoSessionTaint::prove(r, tier, jdk_owner) {
            crate::runtime::CountSessionTaint::ProvenNonMutating(proof)
        } else if Runtime::<StdHost>::io_changes_files(r) {
            let paths: Vec<_> = self
                .io_call_path_entries(r, receiver, args)
                .into_iter()
                .map(|p| p.canonical)
                .collect();
            self.io_taint_confined_paths(r, &paths)
                .map(crate::runtime::CountSessionTaint::Confined)
                .unwrap_or(crate::runtime::CountSessionTaint::TaintAll)
        } else {
            crate::runtime::CountSessionTaint::TaintAll
        };
        self.host.unknown_operand_call_with_taint(r, taint)
    }

    pub(crate) fn io_taint_counted_paths(&mut self, r: &MethodRef, paths: &[String]) {
        if !paths.is_empty()
            && matches!(
                (r.owner.as_str(), r.name.as_str()),
                ("java/io/File", "mkdir" | "mkdirs")
                    | (
                        "java/nio/file/Files",
                        "createDirectory" | "createDirectories"
                    )
            )
        {
            for path in paths {
                if self.host.session_config_file(path) {
                    self.io_mark_path_unknown(path);
                }
                // At or below a session folder it may have made the folder itself.
                if let Some(folder) = self.host.session_folder_of(path).map(str::to_owned) {
                    self.io_mark_path_unknown(&folder);
                }
            }
        } else {
            self.io_taint_session_files(paths);
        }
    }

    /// `Files.createTempFile` opens a new name directly in `directory` with
    /// `CREATE_NEW`, so it cannot change a file that is there. A declared name
    /// the model does not hold may be the one it created. So may a missing
    /// parent of a declared name further down, which would then be a file.
    /// A session folder is uncertain when the new name is in it, or can be the folder.
    pub(crate) fn io_taint_created_in(&mut self, directory: &str) {
        let folders: Vec<String> = self
            .host
            .session_folder_paths()
            .into_iter()
            .flatten()
            .filter(|folder| {
                self.host.session_folder_of(directory) == Some(folder.as_str())
                    || (folder.rsplit_once('/').map(|(parent, _)| parent) == Some(directory)
                        && !file_attributes::known_directory(&self.io_dirs, &self.io_files, folder))
            })
            .cloned()
            .collect();
        for folder in folders {
            self.io_mark_path_unknown(&folder);
        }
        let Some(files) = self.host.session_config_paths() else {
            return;
        };
        let absent: Vec<_> = files
            .iter()
            .filter(|file| {
                let Some(name) = file
                    .strip_prefix(directory)
                    .and_then(|rest| rest.strip_prefix('/'))
                else {
                    return false;
                };
                // The entry of `directory` that is the file or leads to it.
                let below = name.find('/').map_or(0, |end| name.len() - end);
                let entry = &file[..file.len() - below];
                !self.io_files.contains_key(file.as_str())
                    && !self.io_file_bytes.contains_key(file.as_str())
                    && (below == 0
                        || !file_attributes::known_directory(&self.io_dirs, &self.io_files, entry))
            })
            .cloned()
            .collect();
        for path in absent {
            self.io_mark_path_unknown(&path);
        }
    }

    /// Session folders too: a change at, above or below one leaves all of it uncertain.
    pub(crate) fn io_taint_session_files(&mut self, paths: &[String]) {
        let files = self.host.session_config_paths().into_iter().flatten();
        let folders = self.host.session_folder_paths().into_iter().flatten();
        let affected: Vec<String> = files
            .chain(folders)
            .filter(|file| {
                let file = std::path::Path::new(file);
                paths.is_empty()
                    || paths.iter().any(|path| {
                        let other = std::path::Path::new(path);
                        file.starts_with(other) || other.starts_with(file)
                    })
            })
            .cloned()
            .collect();
        for path in affected {
            self.io_mark_path_unknown(&path);
        }
    }

    /// Sets the epoch: from now on the whole modelled file system is unknown. `cause` is the
    /// counted call that set it, for [`trace_epoch`].
    pub(crate) fn io_set_epoch(&mut self, cause: &MethodRef, tier: OperandTier) {
        self.io_set_epoch_from(cause, tier, ladder::Source::Counted);
    }

    /// [`Self::io_set_epoch`], naming the rule that set it for the ladder's cause list.
    pub(crate) fn io_set_epoch_from(
        &mut self,
        cause: &MethodRef,
        tier: OperandTier,
        source: ladder::Source,
    ) {
        let already = self.io_file_unknown("/");
        ladder::note_attempt(cause, tier, already, source);
        if !already {
            trace_epoch(cause, tier);
            self.host.observe_file_epoch(cause, tier);
        }
        // Not `io_mark_path_unknown`, which records an untraced root mark as a direct one.
        self.io_insert_unknown_path("/");
    }

    /// Whether `marker` is a stream the model built itself, over a file it opened or a text
    /// it holds: a registered file stream whose constructor was answered (directly, or as a
    /// wrapper whose innermost stream was), a model `Scanner`, or a `StringReader`. Only such
    /// a receiver can be [`OperandTier::JdkData`]. A stream over a mod's object is never
    /// registered as answered, because its constructor was counted (`io_counted_streams`).
    fn io_model_stream(&self, marker: &str) -> bool {
        // Review round 6 (R5-H4): a mod's subclass of a stream class is never a model stream,
        // whatever rows its super constructor left.
        if self.io_mod_class_marker(marker) {
            return false;
        }
        // Fileio round 11b (B1): a reader a write-open retired lost its text and scanner rows
        // (`Runtime::io_retire_readers_on`), but is still the stream the model built: a read on
        // it is counted, and stays file-inert as it was before the retirement.
        if self.scanners.contains_key(marker)
            || self.string_readers.contains_key(marker)
            || self.io_retired_by_write_open(marker)
        {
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
        // Realpack-r13: a shared empty array (`<class>#empty`, matched by its key's suffix).
        // In the interpreter that key is never a mod's own allocation: every `new X[n]`,
        // `new LinkOption[0]` for an empty varargs call included, gets its own `<class>#N` key
        // (already JDK data through `owned_array` below). `#empty` is the stand-in for the array
        // an unmodelled or counted call returned (`host_array`, `neutral_unmodelled_result`),
        // which may stand for a non-empty one. decaf-hotspot's file model also passes it for
        // every option array a `Files` member takes (`sandbox.rs` `file()`), because HotSpot
        // sends option arrays as text.
        //
        // JDK data is sound for it because the tier feeds only the epoch (`io_counted_call`,
        // HotSpot's `note_counted_values`), and only through `file_inert_tier`, whose members
        // all only read. So the question is whether an inert read-only member, given this
        // stand-in, could miss a file change. It cannot:
        // - A stand-in from a counted call that is not file-inert: that call already set the
        //   epoch when it was counted.
        // - A stand-in from an inert producer (the pure value classes, read-only file members,
        //   input-stream and `Scanner` reads): those return only arrays of pure or JDK-data
        //   values.
        // - HotSpot's option stand-in: `Models.vfs`/`FileStreams` refuse any option that is
        //   not a JDK constant, and `Boundary.optionsAllowed` makes a mod's option array Other
        //   on HotSpot's own count, so it stands only for JDK constants.
        // Whoever widens `file_inert_tier` (say, to a member that returns mod objects in an
        // array) must re-check the second case.
        //
        // Without this, every counted `Files.exists(path)` outside the modelled roots
        // (modernfix's `~/.minecraft/global/modernfix-global-mixins.properties`) was tier Other.
        // It set the file epoch inside the model's own run, and the mark leaked back to
        // HotSpot, where it counted every later config read during Mixin selection
        // (docs/hotspot/scale.md, realpack-r13).
        if host_array::array_key(value).is_some_and(host_array::is_shared_empty) {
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
            // Exactly a JDK-data class (review round 6). A mod's `File` subclass has its own
            // class, and so does a jar class under a JDK name.
            return if is_jdk_data_class(class)
                && !self.has_class(class)
                && !self.linked.contains_key(class)
            {
                OperandTier::JdkData
            } else {
                OperandTier::Other
            };
        }
        if let Value::Ref(Some(text)) = value {
            // A charset the model built (`charset/UTF-8`): `Charset.forName` and the
            // `StandardCharsets` constants give only the JDK's own, and a mod's `Charset`
            // subclass is a jar object (above), never this text.
            if text.starts_with("charset/") {
                return OperandTier::JdkData;
            }
            // A JDK enum constant (`enum/java/nio/file/StandardOpenOption/READ`), only of the
            // listed enum classes.
            if let Some(constant) = text.strip_prefix("enum/")
                && let Some((class, _)) = constant.rsplit_once('/')
                && is_jdk_data_class(class)
            {
                return OperandTier::JdkData;
            }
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
        // Review round 6 (R5-H1): an option not on the member's list makes the call's tier
        // `Other`, so the counted call sets the epoch (`DELETE_ON_CLOSE` unlinks the file).
        if !self.io_options_allowed(r, args) {
            return OperandTier::Other;
        }
        // Review round 6 (R5-H4): the new object of a mod's subclass is the mod's.
        if r.name == "<init>" && receiver.is_some_and(|value| self.io_mod_object(value)) {
            return OperandTier::Other;
        }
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

    /// Review round 6 (R5-H4/H6): whether `value` is an object of a class a jar defines or
    /// links (a mod's subclass of `FileInputStream`, `StringReader` or `File`). The file model
    /// answers only for the JDK's own classes; a mod's subclass may override what the JDK
    /// calls virtually (`getPath`, `read(byte[], int, int)`, `skip`), so every call it makes
    /// or takes part in is counted and sets the epoch.
    pub(crate) fn io_mod_object(&self, value: &Value) -> bool {
        jar_object::object_key(value).is_some_and(|key| self.io_mod_class_marker(key))
    }

    /// [`Self::io_mod_object`] for an object marker (`demo/EvilFIS#3`, or `EvilFIS#3` for a
    /// class in the default package: review round 7, B1). Plain text such as a path
    /// `config/a#1` names no jar class, so it is never one.
    pub(crate) fn io_mod_class_marker(&self, marker: &str) -> bool {
        jar_object::key_class(marker)
            .is_some_and(|class| self.has_class(class) || self.linked.contains_key(class))
    }

    /// The first JDK class above the jar class `class` (`java/io/FilterInputStream` for a
    /// mod's `class LittleEndian extends FilterInputStream`), `None` when the walk ends without
    /// one.
    pub(crate) fn io_jdk_base(&self, class: &str) -> Option<String> {
        let mut current = class.to_owned();
        for _ in 0..64 {
            match self.class(&current) {
                Some(file) if !file.super_name.is_empty() => current = file.super_name.clone(),
                Some(_) => return None,
                None => return Some(current),
            }
        }
        None
    }

    /// Review round 6 (R5-H4): whether a call `r` on `value`, a mod's object, would run a JDK
    /// body the model answers for: `r` is a constructor (the `super(..)` call) or a member the
    /// mod's class does not declare itself, and the first JDK class above the mod's is a
    /// concrete one (`FileInputStream`, `StringReader`, `File`), not one of the abstract
    /// stream bases a mod implements itself. `File`'s constructors are the exception: they
    /// only normalise the path text and call nothing a subclass can override, so the
    /// `super(..)` call stays answered (HotSpot runs the JDK's own there too).
    pub(crate) fn io_mod_receiver_runs_jdk_body(&self, r: &MethodRef, value: &Value) -> bool {
        let Some(class) = jar_object::object_key(value).and_then(jar_object::key_class) else {
            return false;
        };
        if r.name != "<init>"
            && self
                .member_owner(class, &r.name, &r.descriptor)
                .is_some_and(|(_, jar_owned)| jar_owned)
        {
            return false;
        }
        let Some(current) = self.io_jdk_base(class) else {
            return false;
        };
        if r.name == "<init>" && current == "java/io/File" {
            return false;
        }
        !matches!(
            current.as_str(),
            "java/lang/Object"
                | "java/io/InputStream"
                | "java/io/OutputStream"
                | "java/io/Reader"
                | "java/io/Writer"
        )
    }

    /// Review round 7 (F3): whether a counted call is a stream or reader call whose primitive
    /// result must be refused rather than answered with the host's neutral `0`/`false`. A
    /// stream call is one declared on a stream class ([`stream_class`]) or on the interfaces
    /// streams answer through (`DataInput`, `ObjectInput`, `Readable`), or one whose receiver
    /// is an object of a stream class, or a mod's subclass of one (called through its own
    /// class's name).
    pub(crate) fn io_refuses_counted_primitive(
        &self,
        r: &MethodRef,
        receiver: Option<&Value>,
    ) -> bool {
        let result = crate::runtime::result_descriptor(&r.descriptor);
        if result == "V" || result.starts_with(['L', '[']) {
            return false;
        }
        let Some(receiver) = receiver else {
            return false;
        };
        if stream_type(&r.owner)
            || matches!(
                r.owner.as_str(),
                "java/io/DataInput" | "java/io/ObjectInput" | "java/lang/Readable"
            )
        {
            return true;
        }
        jar_object::object_key(receiver)
            .and_then(jar_object::key_class)
            .is_some_and(|class| {
                stream_type(class)
                    || self
                        .io_jdk_base(class)
                        .is_some_and(|base| stream_type(&base))
            })
    }

    /// On JDK 25 Unix, CREATE has no effect when opening for input alone. Match the
    /// complete call so mixed and repeated options keep their existing epoch rules.
    pub(crate) fn io_create_input(&self, r: &MethodRef, args: &[Value]) -> bool {
        let [path, options] = args else {
            return false;
        };
        r.owner == "java/nio/file/Files"
            && r.name == "newInputStream"
            && r.descriptor
                == "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;"
            && host_path::path_key(path).is_some()
            && matches!(
                self.owned_array(options).as_deref(),
                Some([Value::Ref(Some(marker))])
                    if marker == "enum/java/nio/file/StandardOpenOption/CREATE"
            )
    }

    /// Review round 6 (R5-H1): whether every option `r` takes in `args` is on
    /// [`option_allowed`]'s list for `r`. Anything that is not one of the JDK's constants (a
    /// mod's option, a placeholder) is not. Review round 7 (B6): neither is a `null` option
    /// array or a `null` element. The JDK throws its own `NullPointerException` for them, at a
    /// point and with a text that differ by member (`Files.exists` reads the array's length,
    /// `Files.copy(InputStream, ..)` names "options contains 'null'"), so the call is counted;
    /// the one exception is a `null` element of `copy`/`move` and of the `Path` writers, whose
    /// models throw it exactly.
    pub(crate) fn io_options_allowed(&self, r: &MethodRef, args: &[Value]) -> bool {
        if self.io_create_input(r, args) {
            return true;
        }
        for (param, value) in crate::runtime::jdk_string_builder::parameters(&r.descriptor)
            .into_iter()
            .zip(args)
        {
            if !option_array_param(param) {
                continue;
            }
            if *value == Value::Ref(None) {
                return false;
            }
            if self.io_empty_array(value) {
                continue;
            }
            let Some(elements) = self.owned_array(value) else {
                return false;
            };
            // `Files.copy` and `Files.move` model a `null` element exactly (`files_copy.rs`:
            // "options contains 'null'" for a stream source; `files_move.rs`: a bare NPE, the
            // `files_copy` and `files_move` fixtures), and so do the writers taking a `Path`
            // and `OpenOption`s (`open_options.rs`: a bare NPE, after a `READ` that comes first
            // in the array; the `open_options` fixture). Their `null` *array* is still counted
            // above: `copy`/`move` read it as no options, where JDK 25 throws.
            let null_modelled = r.owner == "java/nio/file/Files"
                && (matches!(r.name.as_str(), "copy" | "move")
                    || (matches!(
                        r.name.as_str(),
                        "newOutputStream" | "newBufferedWriter" | "write" | "writeString"
                    ) && r.descriptor.starts_with("(Ljava/nio/file/Path;")));
            for element in elements.iter() {
                match element {
                    Value::Ref(None) if null_modelled => {}
                    Value::Ref(Some(text))
                        if text.strip_prefix("enum/").is_some_and(|option| {
                            option_allowed(&r.owner, &r.name, &r.descriptor, option)
                        }) => {}
                    _ => return false,
                }
            }
        }
        true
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
            // Review round 9 (B1): a mod's subclass reaches a JDK stream constructor through its
            // own `super(..)` (`class TextReader extends Reader`). The object is the mod's, and
            // its overrides are its own code: it is no stream the model lost. Only an object of
            // a JDK class is.
            if !self.io_mod_class_marker(marker) {
                self.io_counted_streams.insert(marker.clone());
            }
            // Review round 6 (R5-H5): a stream the model follows, handed to a counted stream
            // constructor (`GZIPInputStream(fis)`), feeds a wrapper Java reads ahead through:
            // it and its file are no longer the model's.
            let wrapped: Vec<String> = args
                .iter()
                .filter_map(expect_ref)
                .filter(|inner| self.io_known_stream(inner))
                .cloned()
                .collect();
            for inner in wrapped {
                self.io_poison_stream(&inner);
            }
        }
        let session_tier = self.io_session_tier(r, receiver, args);
        if self.io_session_mutation(r, session_tier) {
            let paths: Vec<_> = if Runtime::<StdHost>::io_changes_files(r) {
                self.io_call_path_entries(r, receiver, args)
                    .into_iter()
                    .map(|p| p.canonical)
                    .collect()
            } else {
                Vec::new()
            };
            self.io_taint_counted_paths(r, &paths);
        }
        // A jar or linked class under a JDK name is not the JDK's class.
        let jdk_owner = !self.has_class(&r.owner) && !self.linked.contains_key(&r.owner);
        let tier = self.io_call_tier(r, receiver, args);
        if !jdk_owner || (counted_call_sets_epoch(r, tier) && !self.host.file_inert_game_count(r)) {
            let _paths = ladder::paths(|| {
                receiver
                    .into_iter()
                    .chain(args)
                    .filter_map(|value| {
                        host_path::path_key(value)
                            .map(host_path::sandbox_canonical)
                            .or_else(|| self.file_path(value).map(host_path::sandbox_canonical))
                    })
                    .collect()
            });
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
                "java/util/concurrent/ExecutorService",
                "invokeAll",
                "(Ljava/util/Collection;JLjava/util/concurrent/TimeUnit;)Ljava/util/List;",
            ),
            (
                "java/util/concurrent/ExecutorService",
                "submit",
                "(Ljava/util/concurrent/Callable;)Ljava/util/concurrent/Future;",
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
    fn heap_limit_query_is_inert_by_exact_member() {
        let limit = member("java/lang/Runtime", "maxMemory", "()J");
        assert!(!counted_call_sets_epoch(&limit, OperandTier::JdkData));
        assert!(counted_call_sets_epoch(&limit, OperandTier::Other));
        for call in [
            member("demo/Runtime", "maxMemory", "()J"),
            member("java/lang/Runtime", "maxMemory", "(I)J"),
            member("java/lang/Runtime", "gc", "()V"),
            member("java/util/Queue", "poll", "()Ljava/lang/Object;"),
        ] {
            assert!(counted_call_sets_epoch(&call, OperandTier::Pure));
        }
    }

    /// Realpack-r17: entry F is Mixin's `getService()` by exact owner, name and descriptor.
    #[test]
    fn mixin_get_service_is_inert_by_exact_member() {
        let service = "org/spongepowered/asm/service/MixinService";
        let desc = "()Lorg/spongepowered/asm/service/IMixinService;";
        assert!(!counted_call_sets_epoch(
            &member(service, "getService", desc),
            OperandTier::Pure
        ));
        for (owner, name, desc) in [
            (
                service,
                "getInstance",
                "()Lorg/spongepowered/asm/service/MixinService;",
            ),
            (service, "getService", "()Ljava/lang/Object;"),
            (
                "org/spongepowered/asm/service/IMixinService",
                "getService",
                desc,
            ),
            (
                "com/example/shadow/org/spongepowered/asm/service/MixinService",
                "getService",
                desc,
            ),
        ] {
            assert!(
                counted_call_sets_epoch(&member(owner, name, desc), OperandTier::Pure),
                "{owner}#{name}{desc}"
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

    /// Realpack-r13: decaf-hotspot's file model answers `Files.exists(path, LinkOption...)`
    /// with a host `Path` and the shared empty `LinkOption[]`. Counted (the path is outside
    /// the modelled roots), the call is file-inert and must not set the epoch; a writing
    /// member given the very same operands still must.
    #[test]
    fn shared_empty_option_array_is_jdk_data_for_the_epoch() {
        let exists = member(
            "java/nio/file/Files",
            "exists",
            "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        );
        let delete = member(
            "java/nio/file/Files",
            "deleteIfExists",
            "(Ljava/nio/file/Path;)Z",
        );
        let path = Value::Host(HostRef::new(
            HostKind::Path,
            "/horizon/home/.minecraft/global/modernfix-global-mixins.properties",
        ));
        let empty = Value::Host(HostRef::new(
            HostKind::UnknownArray,
            "[Ljava/nio/file/LinkOption;#empty",
        ));
        NativeJar::default()
            .with_persistent_runtime(&mut StdHost::new(), &[], |rt| {
                let args = [path.clone(), empty.clone()];
                assert_eq!(rt.io_call_tier(&exists, None, &args), OperandTier::JdkData);
                rt.io_counted_call(&exists, None, &args);
                assert!(
                    !rt.io_file_unknown("/"),
                    "a counted Files.exists set the file epoch"
                );
                // A non-inert counted call with a shared empty array still sets it.
                let createdirs = member(
                    "java/nio/file/Files",
                    "createDirectories",
                    "(Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
                );
                let attrs = Value::Host(HostRef::new(
                    HostKind::UnknownArray,
                    "[Ljava/nio/file/attribute/FileAttribute;#empty",
                ));
                rt.io_counted_call(&createdirs, None, &[path.clone(), attrs]);
                assert!(rt.io_file_unknown("/"), "a counted createDirectories set no epoch");
                Ok(Value::Void)
            })
            .unwrap();
        NativeJar::default()
            .with_persistent_runtime(&mut StdHost::new(), &[], |rt| {
                rt.io_counted_call(&delete, None, std::slice::from_ref(&path));
                assert!(
                    rt.io_file_unknown("/"),
                    "a counted deleteIfExists set no epoch"
                );
                Ok(Value::Void)
            })
            .unwrap();
    }

    #[test]
    fn session_mutation_covers_all_file_writing_models_and_keeps_reads_clean() {
        let mutating = [
            // Guava com/google/common/io/*
            (
                "com/google/common/io/CharSink",
                "write",
                "(Ljava/lang/CharSequence;)V",
            ),
            (
                "com/google/common/io/CharSink",
                "writeLines",
                "(Ljava/lang/Iterable;)V",
            ),
            ("com/google/common/io/ByteSink", "write", "([B)V"),
            ("com/google/common/io/Files", "write", "([BLjava/io/File;)V"),
            (
                "com/google/common/io/Files",
                "append",
                "(Ljava/lang/CharSequence;Ljava/io/File;Ljava/nio/charset/Charset;)V",
            ),
            (
                "com/google/common/io/Files",
                "move",
                "(Ljava/io/File;Ljava/io/File;)V",
            ),
            ("com/google/common/io/Files", "touch", "(Ljava/io/File;)V"),
            (
                "com/google/common/io/MoreFiles",
                "deleteRecursively",
                "(Ljava/nio/file/Path;[Lcom/google/common/io/RecursiveDeleteOption;)V",
            ),
            (
                "com/google/common/io/MoreFiles",
                "touch",
                "(Ljava/nio/file/Path;)V",
            ),
            // Commons IO org/apache/commons/io/*
            (
                "org/apache/commons/io/FileUtils",
                "writeStringToFile",
                "(Ljava/io/File;Ljava/lang/String;Ljava/nio/charset/Charset;)V",
            ),
            (
                "org/apache/commons/io/IOUtils",
                "write",
                "(Ljava/lang/String;Ljava/io/OutputStream;Ljava/nio/charset/Charset;)V",
            ),
            (
                "org/apache/commons/io/IOUtils",
                "copy",
                "(Ljava/io/InputStream;Ljava/io/OutputStream;)I",
            ),
            (
                "org/apache/commons/io/file/PathUtils",
                "delete",
                "(Ljava/nio/file/Path;)Lorg/apache/commons/io/file/Counters$PathCounters;",
            ),
            (
                "org/apache/commons/io/output/FileWriterWithEncoding",
                "<init>",
                "(Ljava/io/File;Ljava/nio/charset/Charset;)V",
            ),
            // NightConfig, Jackson, Gson writers, fastutil io, Log4j core, Mixin dumpers
            (
                "com/electronwill/nightconfig/core/file/FileConfig",
                "save",
                "()V",
            ),
            (
                "com/electronwill/nightconfig/core/io/ConfigWriter",
                "write",
                "(Lcom/electronwill/nightconfig/core/UnmodifiableConfig;Ljava/nio/file/Path;Lcom/electronwill/nightconfig/core/io/WritingMode;)V",
            ),
            (
                "com/electronwill/nightconfig/toml/TomlWriter",
                "write",
                "(Lcom/electronwill/nightconfig/core/UnmodifiableConfig;Ljava/nio/file/Path;Lcom/electronwill/nightconfig/core/io/WritingMode;)V",
            ),
            (
                "com/fasterxml/jackson/databind/ObjectMapper",
                "writeValue",
                "(Ljava/io/File;Ljava/lang/Object;)V",
            ),
            (
                "com/fasterxml/jackson/databind/ObjectWriter",
                "writeValue",
                "(Ljava/io/File;Ljava/lang/Object;)V",
            ),
            (
                "com/google/gson/Gson",
                "toJson",
                "(Ljava/lang/Object;Ljava/lang/Appendable;)V",
            ),
            (
                "com/google/gson/stream/JsonWriter",
                "value",
                "(Ljava/lang/String;)Lcom/google/gson/stream/JsonWriter;",
            ),
            (
                "com/google/gson/TypeAdapter",
                "write",
                "(Lcom/google/gson/stream/JsonWriter;Ljava/lang/Object;)V",
            ),
            (
                "it/unimi/dsi/fastutil/io/BinIO",
                "storeBytes",
                "([BLjava/io/File;)V",
            ),
            (
                "it/unimi/dsi/fastutil/io/TextIO",
                "storeInts",
                "([ILjava/io/File;)V",
            ),
            (
                "org/apache/logging/log4j/core/appender/FileAppender",
                "append",
                "(Lorg/apache/logging/log4j/core/LogEvent;)V",
            ),
            (
                "org/spongepowered/asm/util/Bytecode",
                "dumpClass",
                "(Lorg/objectweb/asm/tree/ClassNode;)V",
            ),
            (
                "org/spongepowered/asm/mixin/MixinEnvironment",
                "setOption",
                "(Lorg/spongepowered/asm/mixin/MixinEnvironment$Option;Z)V",
            ),
            // JDK NIO channels, filesystems, zipfs, attribute views
            (
                "java/nio/channels/FileChannel",
                "open",
                "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;",
            ),
            (
                "java/nio/channels/FileChannel",
                "write",
                "(Ljava/nio/ByteBuffer;J)I",
            ),
            (
                "java/nio/channels/FileChannel",
                "truncate",
                "(J)Ljava/nio/channels/FileChannel;",
            ),
            (
                "java/nio/channels/FileChannel",
                "transferFrom",
                "(Ljava/nio/channels/ReadableByteChannel;JJ)J",
            ),
            (
                "java/nio/channels/FileChannel",
                "map",
                "(Ljava/nio/channels/FileChannel$MapMode;JJ)Ljava/nio/MappedByteBuffer;",
            ),
            (
                "java/nio/channels/AsynchronousFileChannel",
                "write",
                "(Ljava/nio/ByteBuffer;JLjava/lang/Object;Ljava/nio/channels/CompletionHandler;)V",
            ),
            (
                "java/nio/channels/AsynchronousFileChannel",
                "truncate",
                "(J)Ljava/nio/channels/AsynchronousFileChannel;",
            ),
            (
                "java/nio/channels/SeekableByteChannel",
                "truncate",
                "(J)Ljava/nio/channels/SeekableByteChannel;",
            ),
            (
                "java/nio/channels/WritableByteChannel",
                "write",
                "(Ljava/nio/ByteBuffer;)I",
            ),
            (
                "java/nio/channels/Channels",
                "newWriter",
                "(Ljava/nio/channels/WritableByteChannel;Ljava/nio/charset/Charset;)Ljava/io/Writer;",
            ),
            (
                "java/nio/file/FileSystems",
                "newFileSystem",
                "(Ljava/net/URI;Ljava/util/Map;)Ljava/nio/file/FileSystem;",
            ),
            ("java/nio/file/FileSystem", "close", "()V"),
            (
                "jdk/nio/zipfs/ZipFileSystem",
                "newByteChannel",
                "(Ljava/nio/file/Path;Ljava/util/Set;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/channels/SeekableByteChannel;",
            ),
            (
                "java/nio/file/attribute/BasicFileAttributeView",
                "setTimes",
                "(Ljava/nio/file/attribute/FileTime;Ljava/nio/file/attribute/FileTime;Ljava/nio/file/attribute/FileTime;)V",
            ),
            // JDK java.io, Properties, Zip, Formatter, RandomAccessFile, ImageIO, Process, Reflection/MH
            (
                "java/io/File",
                "createTempFile",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/io/File;)Ljava/io/File;",
            ),
            ("java/io/FileOutputStream", "write", "([B)V"),
            ("java/io/FileWriter", "write", "(Ljava/lang/String;)V"),
            ("java/io/PrintWriter", "<init>", "(Ljava/io/File;)V"),
            ("java/io/PrintStream", "<init>", "(Ljava/io/File;)V"),
            (
                "java/io/RandomAccessFile",
                "<init>",
                "(Ljava/io/File;Ljava/lang/String;)V",
            ),
            ("java/io/RandomAccessFile", "write", "([B)V"),
            ("java/io/RandomAccessFile", "setLength", "(J)V"),
            ("java/util/Formatter", "<init>", "(Ljava/io/File;)V"),
            ("java/util/Formatter", "<init>", "(Ljava/io/OutputStream;)V"),
            (
                "java/util/Formatter",
                "format",
                "(Ljava/lang/String;[Ljava/lang/Object;)Ljava/util/Formatter;",
            ),
            (
                "java/io/FileInputStream",
                "transferTo",
                "(Ljava/io/OutputStream;)J",
            ),
            ("java/io/FileReader", "transferTo", "(Ljava/io/Writer;)J"),
            (
                "java/io/ObjectOutputStream",
                "<init>",
                "(Ljava/io/OutputStream;)V",
            ),
            (
                "java/util/Properties",
                "store",
                "(Ljava/io/Writer;Ljava/lang/String;)V",
            ),
            (
                "java/util/Properties",
                "save",
                "(Ljava/io/OutputStream;Ljava/lang/String;)V",
            ),
            (
                "java/util/zip/ZipOutputStream",
                "putNextEntry",
                "(Ljava/util/zip/ZipEntry;)V",
            ),
            (
                "java/util/jar/JarOutputStream",
                "putNextEntry",
                "(Ljava/util/zip/ZipEntry;)V",
            ),
            (
                "java/util/logging/FileHandler",
                "<init>",
                "(Ljava/lang/String;)V",
            ),
            (
                "java/util/prefs/Preferences",
                "exportNode",
                "(Ljava/io/OutputStream;)V",
            ),
            (
                "javax/imageio/ImageIO",
                "write",
                "(Ljava/awt/image/RenderedImage;Ljava/lang/String;Ljava/io/File;)Z",
            ),
            (
                "javax/xml/transform/Transformer",
                "transform",
                "(Ljavax/xml/transform/Source;Ljavax/xml/transform/Result;)V",
            ),
            ("java/lang/ProcessBuilder", "start", "()Ljava/lang/Process;"),
            (
                "java/lang/Runtime",
                "exec",
                "(Ljava/lang/String;)Ljava/lang/Process;",
            ),
            ("java/lang/Class", "newInstance", "()Ljava/lang/Object;"),
            ("java/lang/invoke/MethodHandle", "invokeExact", "()V"),
        ];
        // Under the inverted (fail-closed) rule, only entries proven unable to change any
        // file or run mod/library code stay clean. Of the 15 prior candidates, only the two
        // final-class read-only `Files` queries remain non-mutating; the other 13 now taint.
        let non_mutating = [
            (
                "java/nio/file/Files",
                "readString",
                "(Ljava/nio/file/Path;)Ljava/lang/String;",
            ),
            (
                "java/nio/file/Files",
                "exists",
                "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
            ),
        ];
        let formerly_non_mutating_now_tainting = [
            ("java/lang/System", "gc", "()V"),
            ("demo/Plugin", "skipped", "()V"),
            ("java/io/File", "exists", "()Z"),
            ("java/io/FileInputStream", "<init>", "(Ljava/io/File;)V"),
            ("java/io/FileReader", "<init>", "(Ljava/io/File;)V"),
            ("java/io/FileOutputStream", "close", "()V"),
            (
                "java/nio/file/Path",
                "toRealPath",
                "([Ljava/nio/file/LinkOption;)Ljava/nio/file/Path;",
            ),
            (
                "java/nio/channels/FileChannel",
                "read",
                "(Ljava/nio/ByteBuffer;)I",
            ),
            ("java/nio/channels/FileChannel", "size", "()J"),
            ("java/nio/channels/AsynchronousFileChannel", "size", "()J"),
            (
                "com/google/gson/Gson",
                "fromJson",
                "(Ljava/lang/String;Ljava/lang/Class;)Ljava/lang/Object;",
            ),
            ("it/unimi/dsi/fastutil/ints/IntArrayList", "add", "(I)Z"),
            (
                "org/apache/logging/log4j/LogManager",
                "getLogger",
                "()Lorg/apache/logging/log4j/Logger;",
            ),
        ];

        // Interpreter path: every mutating route is flagged by io_session_mutation, proven
        // non-mutators stay clean, formerly unproved entries now taint, and a counted Guava
        // CharSink.write taints declared session config files and declared session folders.
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &BTreeMap::from([("foo.json".into(), "old".into())]),
            &BTreeSet::from(["foo.json".into()]),
        )
        .unwrap();
        host.declare_session_folders(&BTreeSet::from(["packs".into()]))
            .unwrap();
        NativeJar::default()
            .with_persistent_runtime(&mut host, &[], |rt| {
                let mut missing = Vec::new();
                for (owner, name, desc) in mutating
                    .into_iter()
                    .chain(formerly_non_mutating_now_tainting)
                {
                    if !rt.io_session_mutation(&member(owner, name, desc), OperandTier::Pure) {
                        missing.push(format!("{owner}#{name}{desc}"));
                    }
                }
                assert!(
                    missing.is_empty(),
                    "missing session mutation for {} route(s): {missing:?}",
                    missing.len()
                );
                let mut unexpected = Vec::new();
                for (owner, name, desc) in non_mutating {
                    if rt.io_session_mutation(&member(owner, name, desc), OperandTier::JdkData) {
                        unexpected.push(format!("{owner}#{name}{desc}"));
                    }
                    assert!(
                        rt.io_session_mutation(&member(owner, name, desc), OperandTier::Other),
                        "Files entry without JDK Path evidence must taint: {owner}#{name}{desc}"
                    );
                }
                assert!(
                    unexpected.is_empty(),
                    "unexpected session mutation for: {unexpected:?}"
                );
                assert!(!rt.io_file_unknown("/horizon/game/config/foo.json"));
                assert!(!rt.io_file_unknown("/horizon/game/packs"));
                rt.io_counted_call(
                    &member(
                        "com/google/common/io/CharSink",
                        "write",
                        "(Ljava/lang/CharSequence;)V",
                    ),
                    None,
                    &[],
                );
                assert!(rt.io_file_unknown("/horizon/game/config/foo.json"));
                assert!(rt.io_file_unknown("/horizon/game/packs"));
                Ok(Value::Void)
            })
            .unwrap();
    }

    #[test]
    fn b1_b2_b3_review_routes_taint_session_files() {
        let review_routes = [
            // B1: FileChannel#transferTo and channel position(long)
            (
                "java/nio/channels/FileChannel",
                "transferTo",
                "(JJLjava/nio/channels/WritableByteChannel;)J",
            ),
            (
                "java/nio/channels/FileChannel",
                "position",
                "(J)Ljava/nio/channels/FileChannel;",
            ),
            (
                "java/nio/channels/SeekableByteChannel",
                "position",
                "(J)Ljava/nio/channels/SeekableByteChannel;",
            ),
            // B2: java.util.logging.LogManager reconfiguration
            (
                "java/util/logging/LogManager",
                "readConfiguration",
                "(Ljava/io/InputStream;)V",
            ),
            ("java/util/logging/LogManager", "readConfiguration", "()V"),
            (
                "java/util/logging/LogManager",
                "updateConfiguration",
                "(Ljava/util/function/Function;)V",
            ),
            (
                "java/util/logging/LogManager",
                "updateConfiguration",
                "(Ljava/io/InputStream;Ljava/util/function/BiFunction;)V",
            ),
            // B3: Refused native-code and foreign-memory entrypoints
            ("java/lang/System", "load", "(Ljava/lang/String;)V"),
            ("java/lang/System", "loadLibrary", "(Ljava/lang/String;)V"),
            ("java/lang/Runtime", "load", "(Ljava/lang/String;)V"),
            ("java/lang/Runtime", "loadLibrary", "(Ljava/lang/String;)V"),
            (
                "com/sun/jna/Native",
                "load",
                "(Ljava/lang/String;Ljava/lang/Class;)Ljava/lang/Object;",
            ),
            (
                "org/lwjgl/system/MemoryUtil",
                "memAlloc",
                "(I)Ljava/nio/ByteBuffer;",
            ),
            ("oshi/SystemInfo", "<init>", "()V"),
            (
                "java/lang/foreign/Linker",
                "nativeLinker",
                "()Ljava/lang/foreign/Linker;",
            ),
        ];

        for (owner, name, desc) in review_routes {
            let call = member(owner, name, desc);
            assert!(
                is_session_mutation_call(&call, OperandTier::Pure),
                "review route must taint: {owner}#{name}{desc}"
            );
            let mut host = StdHost::new();
            host.seed_fabric_files(
                &BTreeMap::from([("foo.json".into(), "old".into())]),
                &BTreeSet::from(["foo.json".into()]),
            )
            .unwrap();
            host.declare_session_folders(&BTreeSet::from(["packs".into()]))
                .unwrap();
            NativeJar::default()
                .with_persistent_runtime(&mut host, &[], |rt| {
                    rt.io_counted_call(&call, None, &[]);
                    assert!(
                        rt.io_file_unknown("/horizon/game/config/foo.json"),
                        "config file untainted after {owner}#{name}{desc}"
                    );
                    assert!(
                        rt.io_file_unknown("/horizon/game/packs"),
                        "session folder untainted after {owner}#{name}{desc}"
                    );
                    Ok(Value::Void)
                })
                .unwrap();
        }
    }

    #[test]
    fn arbitrary_unknown_library_calls_taint_session_files() {
        let unknown_calls = [
            // Made-up library and mod classes
            ("com/example/imaginary/ConfigHelper", "flush", "()V"),
            (
                "org/acme/storage/BlobStore",
                "sync",
                "(Ljava/lang/String;)Z",
            ),
            ("net/moddev/secret/Helper", "touch", "()V"),
            // Unsafe overloads on otherwise pure value / collection / Files classes
            (
                "java/lang/String",
                "valueOf",
                "(Ljava/lang/Object;)Ljava/lang/String;",
            ),
            ("java/lang/String", "getBytes", "(Ljava/lang/String;)[B"),
            (
                "java/lang/String",
                "format",
                "(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;",
            ),
            (
                "java/lang/String",
                "join",
                "(Ljava/lang/CharSequence;Ljava/lang/Iterable;)Ljava/lang/String;",
            ),
            (
                "java/lang/Integer",
                "parseInt",
                "(Ljava/lang/CharSequence;III)I",
            ),
            (
                "java/lang/Integer",
                "getInteger",
                "(Ljava/lang/String;)Ljava/lang/Integer;",
            ),
            (
                "java/lang/Character",
                "codePointAt",
                "(Ljava/lang/CharSequence;I)I",
            ),
            (
                "java/util/ImmutableCollections$List12",
                "contains",
                "(Ljava/lang/Object;)Z",
            ),
            (
                "java/util/ImmutableCollections$MapN",
                "get",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
            ),
            (
                "java/nio/file/Files",
                "readString",
                "(Ljava/nio/file/Path;Ljava/nio/charset/Charset;)Ljava/lang/String;",
            ),
            (
                "java/nio/file/Files",
                "newInputStream",
                "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
            ),
            (
                "java/nio/file/Files",
                "find",
                "(Ljava/nio/file/Path;ILjava/util/function/BiPredicate;[Ljava/nio/file/FileVisitOption;)Ljava/util/stream/Stream;",
            ),
        ];

        for (owner, name, desc) in unknown_calls {
            let call = member(owner, name, desc);
            assert!(
                is_session_mutation_call(&call, OperandTier::Pure),
                "unknown/unproven call must taint: {owner}#{name}{desc}"
            );
            let mut host = StdHost::new();
            host.seed_fabric_files(
                &BTreeMap::from([("foo.json".into(), "old".into())]),
                &BTreeSet::from(["foo.json".into()]),
            )
            .unwrap();
            host.declare_session_folders(&BTreeSet::from(["packs".into()]))
                .unwrap();
            NativeJar::default()
                .with_persistent_runtime(&mut host, &[], |rt| {
                    rt.io_counted_call(&call, None, &[]);
                    assert!(
                        rt.io_file_unknown("/horizon/game/config/foo.json"),
                        "config file untainted after {owner}#{name}{desc}"
                    );
                    assert!(
                        rt.io_file_unknown("/horizon/game/packs"),
                        "session folder untainted after {owner}#{name}{desc}"
                    );
                    Ok(Value::Void)
                })
                .unwrap();
        }
    }

    #[test]
    fn every_proven_non_mutating_entry_does_not_taint_session_files() {
        assert!(!PROVEN_NON_MUTATING.is_empty());
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &BTreeMap::from([("foo.json".into(), "old".into())]),
            &BTreeSet::from(["foo.json".into()]),
        )
        .unwrap();
        host.declare_session_folders(&BTreeSet::from(["packs".into()]))
            .unwrap();
        NativeJar::default()
            .with_persistent_runtime(&mut host, &[], |rt| {
                let jdk_path = Value::Host(HostRef::new(
                    HostKind::Path,
                    "/horizon/game/config/other.json",
                ));
                let empty_link_options = rt.new_array_value("[Ljava/nio/file/LinkOption;", vec![]);
                for entry in PROVEN_NON_MUTATING {
                    assert!(
                        !entry.reason.is_empty(),
                        "missing reason for {}#{}{}",
                        entry.owner,
                        entry.name,
                        entry.descriptor
                    );
                    let call = member(entry.owner, entry.name, entry.descriptor);
                    let args: Vec<Value> = crate::runtime::jdk_string_builder::parameters(&call.descriptor)
                        .into_iter()
                        .map(|param| match param {
                            "Ljava/nio/file/Path;" => jdk_path.clone(),
                            "[Ljava/nio/file/LinkOption;" => empty_link_options.clone(),
                            other => panic!("unexpected param {other} in PROVEN_NON_MUTATING"),
                        })
                        .collect();
                    let tier = rt.io_session_tier(&call, None, &args);
                    assert!(
                        tier <= entry.max_tier,
                        "expected real operand evidence tier <= {:?}, got {tier:?} for {call:?}",
                        entry.max_tier
                    );
                    assert!(
                        entry.matches(&call, tier),
                        "entry does not match itself with real operands: {call:?}"
                    );
                    assert!(
                        !is_session_mutation_call(&call, tier),
                        "proven non-mutating entry tainted: {call:?}"
                    );
                    assert!(
                        !rt.io_session_mutation(&call, tier),
                        "runtime flagged proven non-mutating entry: {call:?}"
                    );
                    let _ = rt.count_io_call(&call, None, &args)?;
                    rt.io_counted_call(&call, None, &args);
                    assert!(
                        !rt.io_file_unknown("/horizon/game/config/foo.json"),
                        "config file tainted by proven non-mutating entry {call:?}"
                    );
                    assert!(
                        !rt.io_file_unknown("/horizon/game/packs"),
                        "session folder tainted by proven non-mutating entry {call:?}"
                    );
                }
                Ok(Value::Void)
            })
            .unwrap();

        // Negative cases required by review B1 and B2:
        // 1. Files.exists without operand evidence (args: &[]) must taint.
        {
            let mut host = StdHost::new();
            host.seed_fabric_files(
                &BTreeMap::from([("foo.json".into(), "old".into())]),
                &BTreeSet::from(["foo.json".into()]),
            )
            .unwrap();
            let exists = member(
                "java/nio/file/Files",
                "exists",
                "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
            );
            assert!(is_session_mutation_call(&exists, OperandTier::Other));
            NativeJar::default()
                .with_persistent_runtime(&mut host, &[], |rt| {
                    let _ = rt.count_io_call(&exists, None, &[])?;
                    assert!(
                        rt.io_file_unknown("/horizon/game/config/foo.json"),
                        "Files.exists without operand evidence must taint foo.json"
                    );
                    Ok(Value::Void)
                })
                .unwrap();
        }
        // 2. Files.exists and Files.readString with a mod-implemented Path must taint.
        for call in [
            member(
                "java/nio/file/Files",
                "exists",
                "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
            ),
            member(
                "java/nio/file/Files",
                "readString",
                "(Ljava/nio/file/Path;)Ljava/lang/String;",
            ),
        ] {
            let mut host = StdHost::new();
            host.seed_fabric_files(
                &BTreeMap::from([("foo.json".into(), "old".into())]),
                &BTreeSet::from(["foo.json".into()]),
            )
            .unwrap();
            NativeJar::default()
                .with_persistent_runtime(&mut host, &[], |rt| {
                    let evil_path = rt.new_object("demo/EvilPath");
                    let args = if call.name == "exists" {
                        vec![
                            evil_path,
                            rt.new_array_value("[Ljava/nio/file/LinkOption;", vec![]),
                        ]
                    } else {
                        vec![evil_path]
                    };
                    assert_eq!(rt.io_session_tier(&call, None, &args), OperandTier::Other);
                    let _ = rt.count_io_call(&call, None, &args)?;
                    assert!(
                        rt.io_file_unknown("/horizon/game/config/foo.json"),
                        "mod Path on {call:?} must taint foo.json"
                    );
                    Ok(Value::Void)
                })
                .unwrap();
        }
        // 3. Inherited Object monitor methods and private String#lookupCharset must taint.
        for (owner, name, desc) in [
            ("java/lang/String", "notify", "()V"),
            ("java/lang/Integer", "wait", "(J)V"),
            (
                "java/lang/String",
                "lookupCharset",
                "(Ljava/lang/String;)Ljava/nio/charset/Charset;",
            ),
            ("java/lang/Boolean", "notifyAll", "()V"),
            ("java/lang/String", "clone", "()Ljava/lang/Object;"),
            ("java/lang/String", "finalize", "()V"),
        ] {
            let call = member(owner, name, desc);
            assert!(
                is_session_mutation_call(&call, OperandTier::Pure),
                "must taint: {owner}#{name}{desc}"
            );
            let mut host = StdHost::new();
            host.seed_fabric_files(
                &BTreeMap::from([("foo.json".into(), "old".into())]),
                &BTreeSet::from(["foo.json".into()]),
            )
            .unwrap();
            NativeJar::default()
                .with_persistent_runtime(&mut host, &[], |rt| {
                    let _ = rt.host.unknown_operand_call(&call)?;
                    assert!(
                        rt.io_file_unknown("/horizon/game/config/foo.json"),
                        "{owner}#{name}{desc} must taint foo.json at the counter"
                    );
                    Ok(Value::Void)
                })
                .unwrap();
        }
    }
}

package decaf.rt.sandbox;

import decaf.rt.Bridge;
import decaf.rt.GameMixins;
import decaf.rt.ModClassLoader;
import java.io.OutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import decaf.rt.sandbox.Policy.Action;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.invoke.CallSite;
import java.lang.invoke.ConstantCallSite;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.AccessibleObject;
import java.lang.reflect.Array;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Member;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.HashSet;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.Executor;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;

/** Links only rewritten sites. Ordinary mod invocations never enter this class. */
public final class Boundary {
    /**
     * The method handles behind linked sites. A holder, not {@code Boundary}'s own initializer: a
     * served-from-cache mod may never link a site, so a cold JVM must not load
     * {@code java.lang.invoke} for classes that only log.
     */
    private static final class Handles {
        static final MethodHandle DISPATCH;
        static final MethodHandle EXACT_RECEIVER;
        static final MethodHandle RECEIVER_TARGET;
        static final MethodHandle REFLECTION_PASSES;
        static final MethodHandle CLASS_REFLECTION_PASSES;
        static final MethodHandle NO_UNVERIFIED_HIDDEN;
        static final MethodHandle HANDS_NO_LOADER;
        static final MethodHandle RUNS_DIRECT;

        static {
            try {
                var lookup = MethodHandles.lookup();
                DISPATCH = lookup.findVirtual(Site.class, "invoke",
                        MethodType.methodType(Object.class, Object[].class));
                EXACT_RECEIVER = lookup.findStatic(Boundary.class, "sameReceiverClass",
                        MethodType.methodType(boolean.class, Class.class, Object.class));
                RECEIVER_TARGET = lookup.findVirtual(Site.class, "receiverTarget",
                        MethodType.methodType(MethodHandle.class, Object.class));
                REFLECTION_PASSES = lookup.findVirtual(Site.class, "reflectionPasses",
                        MethodType.methodType(boolean.class, Member.class, Object.class));
                CLASS_REFLECTION_PASSES = lookup.findStatic(Boundary.class, "classReflectionPasses",
                        MethodType.methodType(boolean.class, String.class, Class.class));
                NO_UNVERIFIED_HIDDEN = lookup.findStatic(Boundary.class, "noUnverifiedHidden",
                        MethodType.methodType(boolean.class));
                HANDS_NO_LOADER = lookup.findStatic(Boundary.class, "handsNoLoader",
                        MethodType.methodType(boolean.class, Object.class));
                RUNS_DIRECT = lookup.findVirtual(Site.class, "runsDirect",
                        MethodType.methodType(boolean.class, Object.class));
            } catch (ReflectiveOperationException e) {
                throw new ExceptionInInitializerError(e);
            }
        }
    }

    private Boundary() {}

    /**
     * Counts a call the sandbox does not let through and answers the shape of its
     * neutral result: 1 a list, 2 a set, 3 a map, 4 an array, 0 nothing modelled,
     * or {@link #PLACEHOLDER}. A caller that answers for itself ignores the shape.
     *
     * <p>Review round 5 (docs/hotspot/sandbox.md, "Files"; the interpreter's
     * {@code io_epoch.rs}): every counted call sets the file model's epoch, so the whole
     * modelled file system is unknown from then on, unless its member is on the shared
     * file-inert allow-list at {@code tier}, the richest of its receiver and operands
     * ({@link #operandTier}).
     */
    static int count(String owner, String name, String desc, int tier) {
        return count(owner, name, desc, tier, null);
    }

    private static int count(String owner, String name, String desc, int tier, String[] paths) {
        // M1: the weaver attributes a count during Mixin selection to its plugin (PluginCalls).
        PluginCalls.counted(owner + "#" + name + desc);
        int shape = countNative(owner, name, desc, tier, paths);
        if (shape == LATE_COUNT) throw decaf.rt.Refused.alreadyCounted(owner + "#" + name + desc + ": post-close count");
        return shape;
    }

    // Only a supervision operation with no host result can ignore a late
    // shape. Every other caller must refuse instead of fabricating an answer.
    private static final int LATE_COUNT = -2;
    static native int countNative(String owner, String name, String desc, int tier, String[] paths);

    /**
     * {@link #count} for a widened write of an entity builder's {@code dimensions} or
     * {@code lootTable}, or of a block builder's {@code mapColor}. The host first forgets the value
     * it recorded for {@code builder}: the write is not applied, so nothing built later may use the
     * replaced size, loot table or color.
     */
    static void countBuilderWrite(Object builder, Object value, String owner, String name, String desc) {
        PluginCalls.counted(owner + "#" + name + desc);
        // A null write fails at the next dereference. A placeholder proves neither outcome.
        int present = value == null ? 0 : decaf.rt.Placeholders.isPlaceholder(value) ? -1 : 1;
        // The call site already rejected a null receiver. A placeholder can alias
        // a tracked builder, so send no specific receiver in that case.
        Object known = decaf.rt.Placeholders.isPlaceholder(builder) ? null : builder;
        if (countBuilderWriteNative(known, present, owner, name, desc) == LATE_COUNT) {
            throw decaf.rt.Refused.alreadyCounted(owner + "#" + name + desc + ": post-close count");
        }
    }

    private static native int countBuilderWriteNative(Object builder, int present, String owner, String name, String desc);

    /**
     * {@code Math.random()} where {@code decaf.rt.ComparedNumbers} proved that the method only compares
     * the number. It is counted as at any other site, and the host notes that no number came of it.
     */
    public static double comparedRandom() {
        PluginCalls.counted("java/lang/Math#random()D");
        if (countCompared("java/lang/Math", "random", "()D") == LATE_COUNT) {
            throw decaf.rt.Refused.alreadyCounted("java/lang/Math#random()D: post-close count");
        }
        return 0.0;
    }

    private static native int countCompared(String owner, String name, String desc);

    /** {@link #count(String, String, String, int)} for a call whose operands were not classified: {@link #OTHER}. */
    static int count(String owner, String name, String desc) {
        return count(owner, name, desc, OTHER);
    }

    /**
     * Operand tiers (the interpreter's {@code OperandTier}, by wire value). {@link #PURE}:
     * primitives, boxes, {@code null} and {@code String}s. {@link #JDK_DATA}: also objects whose
     * runtime class is exactly one of {@code io_epoch::JDK_DATA_CLASSES} (review round 6: an
     * exact {@code java.io.File}, {@code UnixPath}, the JDK's charsets, option enums, attribute
     * snapshots and watch objects; never a subclass or a proxy) and arrays of these or of
     * primitives. {@link #OTHER}: anything else, a JDK stream included (it may wrap a mod's).
     */
    static final int PURE = 0, JDK_DATA = 1, OTHER = 2;

    /**
     * Review round 5: the {@link #count} tier of a call's receiver and operands ({@code args},
     * the receiver first for an instance member), the richest of them. Nothing here runs a
     * mod's code: only classes, {@code instanceof} and array elements are read.
     */
    static int operandTier(Object[] args) {
        return operandTier(null, null, null, args);
    }

    /**
     * Review round 6 (R5-H1): {@link #operandTier(Object[])} for a call of {@code owner#name desc}. An
     * option not on the member's list ({@code io_epoch::option_allowed}: {@code DELETE_ON_CLOSE},
     * a mod's own option) makes the call {@link #OTHER}, so the counted call sets the epoch.
     */
    static int operandTier(String owner, String name, String desc, Object[] args) {
        if (owner != null && !optionsAllowed(owner, name, desc, args)) return OTHER;
        int tier = PURE;
        for (Object arg : args) {
            tier = Math.max(tier, tierOf(arg, 0));
            if (tier == OTHER) break;
        }
        return tier;
    }

    /**
     * Review round 6 (R5-H1): whether every option among {@code args} (the elements of an
     * {@code OpenOption[]}, {@code CopyOption[]} or {@code LinkOption[]}) is one of the JDK's own
     * constants on {@code owner#name}'s list; a mod's option never is. Review round 7 (B6): a
     * {@code null} option array or a {@code null} element is not either. The JDK throws its own
     * {@code NullPointerException} for them, at a point and with a text that differ by member,
     * so the call is counted. {@code args} may start with the receiver; the option parameters
     * are found from {@code desc}, counted from the end.
     */
    static boolean optionsAllowed(String owner, String name, String desc, Object[] args) {
        var params = java.lang.constant.MethodTypeDesc.ofDescriptor(desc).parameterList();
        int offset = args.length - params.size();
        for (int i = 0; i < params.size(); i++) {
            String type = params.get(i).descriptorString();
            if (!(type.equals("[Ljava/nio/file/OpenOption;") || type.equals("[Ljava/nio/file/CopyOption;")
                    || type.equals("[Ljava/nio/file/LinkOption;"))) continue;
            if (offset + i < 0 || !(args[offset + i] instanceof Object[] options)) return false;
            for (Object option : options) {
                if (option == null) return false;
                Class<?> kind = option.getClass();
                if (!(option instanceof Enum<?> constant) || kind.getClassLoader() != null
                        || !JdkData.CLASSES.contains(kind.getName())) return false;
                String key = kind.getName().replace('.', '/') + "/" + constant.name();
                if (optionAllowed(owner, name, desc, key) == 0) return false;
            }
        }
        return true;
    }

    private static native String[] jdkDataClasses();
    private static native String[] lineSourceClasses();
    private static native int optionAllowed(String owner, String name, String desc, String option);

    /** The shared JDK-data classes, read once the natives are registered. */
    private static final class JdkData {
        static final java.util.Set<String> CLASSES = java.util.Set.of(jdkDataClasses());
    }

    /** Fileio round 11c: the shared line-source classes, read once the natives are registered. */
    private static final class LineSources {
        static final java.util.Set<String> CLASSES = java.util.Set.of(lineSourceClasses());
    }

    /**
     * Fileio round 11c: whether {@code value}'s runtime class is exactly one of
     * {@code io_epoch::FILES_WRITE_LINE_SOURCES}, defined by the boot loader: a JDK list that
     * iterating runs no other object's code for and cannot make throw. Only the class is read.
     */
    static boolean lineSource(Object value) {
        if (value == null) return false;
        Class<?> type = value.getClass();
        return type.getClassLoader() == null && !type.isHidden()
                && LineSources.CLASSES.contains(type.getName());
    }

    private static int tierOf(Object value, int depth) {
        if (value == null || value instanceof String || value instanceof Boolean || value instanceof Character
                || value instanceof Byte || value instanceof Short || value instanceof Integer
                || value instanceof Long || value instanceof Float || value instanceof Double) {
            return PURE;
        }
        if (depth > 4) return OTHER;
        Class<?> type = value.getClass();
        if (type.isArray()) {
            if (type.getComponentType().isPrimitive()) return JDK_DATA;
            int tier = JDK_DATA;
            for (Object element : (Object[]) value) {
                tier = Math.max(tier, tierOf(element, depth + 1));
                if (tier == OTHER) break;
            }
            return tier;
        }
        // Review round 6 (R5-H2): JDK data only when the runtime class is EXACTLY one of the
        // shared list (`io_epoch::JDK_DATA_CLASSES`), defined by the boot or platform loader,
        // and neither hidden (a lambda's class) nor a `Proxy` class: `Proxy.newProxyInstance`
        // with a null loader defines `jdk.proxy1.$Proxy*` in the boot loader, and its handler
        // is a mod's code. A subclass of a listed class has a name of its own.
        ClassLoader loader = type.getClassLoader();
        if (type.isHidden() || java.lang.reflect.Proxy.isProxyClass(type)
                || (loader != null && loader != ClassLoader.getPlatformClassLoader())) return OTHER;
        return JdkData.CLASSES.contains(type.getName()) ? JDK_DATA : OTHER;
    }

    /**
     * The host answered the counted call with a placeholder (#705). {@link #counted} hands
     * the mod a placeholder object that refuses every use, as the interpreter refuses it.
     */
    static final int PLACEHOLDER = -1;

    /**
     * H7 adversarial round (docs/hotspot/mixin.md): count a host effect that trusted library
     * code would have had and Decaf skipped. {@code decaf.rt.mixin.impl.MixinFiles} compiles
     * calls to this into Mixin's redefined file-writing methods.
     */
    public static void countTrusted(String owner, String name, String desc) {
        count(owner, name, desc);
    }

    /** IMBlocker's checked in-memory client resource and the two pinned Gson calls. */
    public static void countVersion(String owner, String name, String desc) {
        if (decaf.rt.fabric.IMBlockerVersion.pinnedClientRead()) {
            countInert(owner, name, desc);
        } else {
            countTrusted(owner, name, desc);
        }
    }

    /** Lattice's folded client version read. It counts either way, and only a proven read leaves files known. */
    public static void countWorldVersion(String owner, String name, String desc) {
        boolean pinned = false;
        try {
            pinned = decaf.rt.fabric.LatticeVersion.pinnedClientRead();
        } finally {
            if (pinned) {
                countInert(owner, name, desc);
            } else {
                countTrusted(owner, name, desc);
            }
        }
    }

    /**
     * Realpack-r20 (docs/hotspot/fabric-api-audit.md): count an audited Fabric API entrypoint
     * the host serves. Counted either way; the file epoch is left alone only when every audit
     * condition holds. {@code mixins}: the launch's {@code Weaving.auditRows}, or null when
     * unknown. Null when the entry applied, else why not.
     */
    public static String countAuditedTrusted(String owner, String name, String desc, int slot, String[] mixins) {
        boolean dump = Models.propertyPresent(SystemProperties.DUMP_KEY);
        return countAudited(owner, name, desc, slot, dump, mixins);
    }

    private static native String countAudited(String owner, String name, String desc, int slot, boolean propertySet, String[] mixins);

    private static native void writeConsole(String text);

    static void writeConsole(byte[] bytes, int off, int len) {
        writeConsole(new String(bytes, off, len, StandardCharsets.UTF_8));
    }

    private static byte[] vfsClass() throws java.io.IOException {
        try (var stream = Boundary.class.getResourceAsStream("VfsCalls.class")) {
            return Objects.requireNonNull(stream).readAllBytes();
        }
    }

    /**
     * Stage 0 (S0-m2): unbuffered thread-safe {@link PrintStream} writing straight through
     * {@link #writeConsole}. Standard {@link PrintStream} buffers characters in an internal
     * {@code BufferedWriter} whose write index is not reset when {@code writeConsole} throws
     * {@link decaf.rt.Refused} (an {@code Error}, not {@code IOException}), which would leak the
     * refused thread's bytes into the next writer's output. Every public write/print/format/append
     * path here calls {@link #writeConsole} directly under {@code synchronized (this)} with zero
     * intermediate character buffer.
     *
     * <p>Each stream also stands for its standard descriptor. Closing that descriptor, through this
     * stream or through a {@code FileOutputStream} over it ({@link FileStreams.Output}), marks the
     * JDK's one {@code FileDescriptor} object as closed: a later write through a file stream throws
     * and one through a print stream is lost and sets its trouble flag (JDK 25, docs/hotspot/sandbox.md,
     * "File streams"). The close itself is counted, since the game's own log goes to the same
     * descriptor and the host keeps that.
     */
    static final class ConsoleStream extends PrintStream {
        private static final OutputStream SINK = new OutputStream() {
            @Override public void write(int b) {
                writeConsole(new String(new byte[] {(byte) b}, StandardCharsets.UTF_8));
            }
            @Override public void write(byte[] bytes, int offset, int length) {
                Objects.checkFromIndexSize(offset, length, bytes.length);
                writeConsole(new String(bytes, offset, length, StandardCharsets.UTF_8));
            }
        };

        /** The descriptor is closed. Guarded by this, as the other three are. */
        private boolean descriptorClosed;
        /** This print stream is closed, which closes the descriptor too. */
        private boolean closed;
        /** The JDK's stream holds a byte of {@code write(int)} it has not handed to the descriptor. */
        private boolean pending;
        private boolean trouble;

        ConsoleStream() {
            super(SINK, false, StandardCharsets.UTF_8);
        }

        /** A new launch is a new process. */
        synchronized void reopen() {
            descriptorClosed = closed = pending = trouble = false;
        }

        synchronized boolean descriptorClosed() {
            return descriptorClosed;
        }

        /** Close the descriptor, counted as {@code owner}'s {@code close()}. Closing it again does nothing. */
        synchronized void closeDescriptor(String owner) {
            if (descriptorClosed) return;
            count(owner, "close", "()V", OTHER);
            descriptorClosed = true;
        }

        /** Whether a write of {@code empty} or some bytes reaches the descriptor. */
        private boolean open(boolean empty) {
            if (!descriptorClosed) {
                if (!empty) pending = false;
                return true;
            }
            if (closed || !empty) trouble = true;
            return false;
        }

        private synchronized void emit(String text) {
            if (open(text.isEmpty())) writeConsole(text);
        }

        @Override public synchronized void flush() {
            if (closed || descriptorClosed && pending) trouble = true;
            if (!descriptorClosed) pending = false;
        }
        @Override public synchronized void close() {
            if (closed) return;
            flush();
            closeDescriptor("java/io/PrintStream");
            closed = true;
        }
        @Override public synchronized boolean checkError() {
            if (!closed) flush();
            return trouble;
        }

        @Override public synchronized void write(int b) {
            if (closed) {
                trouble = true;
                return;
            }
            // Only a line feed is handed on at once. The host shows any byte now.
            pending = b != '\n' || descriptorClosed;
            if (descriptorClosed) {
                if (b == '\n') trouble = true;
                return;
            }
            writeConsole(new String(new byte[] {(byte) b}, StandardCharsets.UTF_8));
        }
        @Override public synchronized void write(byte[] buf, int off, int len) {
            Objects.checkFromIndexSize(off, len, buf.length);
            // The JDK's stream is flushed after every array, an empty one included.
            if (len == 0) flush();
            if (open(len == 0)) writeConsole(new String(buf, off, len, StandardCharsets.UTF_8));
        }
        @Override public void writeBytes(byte[] buf) {
            write(buf, 0, buf.length);
        }

        @Override public void print(boolean b) { emit(String.valueOf(b)); }
        @Override public void print(char c) { emit(String.valueOf(c)); }
        @Override public void print(int i) { emit(String.valueOf(i)); }
        @Override public void print(long l) { emit(String.valueOf(l)); }
        @Override public void print(float f) { emit(String.valueOf(f)); }
        @Override public void print(double d) { emit(String.valueOf(d)); }
        @Override public void print(char[] s) { emit(String.valueOf(s)); }
        @Override public void print(String s) { emit(String.valueOf(s)); }
        @Override public void print(Object obj) { emit(String.valueOf(obj)); }

        @Override public void println() { emit(System.lineSeparator()); }
        @Override public void println(boolean x) { emit(String.valueOf(x) + System.lineSeparator()); }
        @Override public void println(char x) { emit(String.valueOf(x) + System.lineSeparator()); }
        @Override public void println(int x) { emit(String.valueOf(x) + System.lineSeparator()); }
        @Override public void println(long x) { emit(String.valueOf(x) + System.lineSeparator()); }
        @Override public void println(float x) { emit(String.valueOf(x) + System.lineSeparator()); }
        @Override public void println(double x) { emit(String.valueOf(x) + System.lineSeparator()); }
        @Override public void println(char[] x) { emit(String.valueOf(x) + System.lineSeparator()); }
        @Override public void println(String x) { emit(String.valueOf(x) + System.lineSeparator()); }
        @Override public void println(Object x) { emit(String.valueOf(x) + System.lineSeparator()); }

        @Override public PrintStream printf(String format, Object... args) {
            return format(format, args);
        }
        @Override public PrintStream printf(java.util.Locale l, String format, Object... args) {
            return format(l, format, args);
        }
        @Override public PrintStream format(String format, Object... args) {
            emit(String.format(format, args));
            return this;
        }
        @Override public PrintStream format(java.util.Locale l, String format, Object... args) {
            emit(String.format(l, format, args));
            return this;
        }

        @Override public PrintStream append(CharSequence csq) {
            emit(String.valueOf(csq));
            return this;
        }
        @Override public PrintStream append(CharSequence csq, int start, int end) {
            CharSequence cs = csq == null ? "null" : csq;
            emit(cs.subSequence(start, end).toString());
            return this;
        }
        @Override public PrintStream append(char c) {
            emit(String.valueOf(c));
            return this;
        }
    }

    /** Stage 0: shared thread-safe unbuffered PrintStream pair. */
    private static final ConsoleStream CONSOLE_OUT = new ConsoleStream();
    private static final ConsoleStream CONSOLE_ERR = new ConsoleStream();

    public static PrintStream console(boolean error) {
        return consoleStream(error);
    }

    static ConsoleStream consoleStream(boolean error) {
        return error ? CONSOLE_ERR : CONSOLE_OUT;
    }

    static boolean isConsoleStream(Object o) {
        return o instanceof ConsoleStream;
    }

    /** A new launch starts, in a process whose standard descriptors are open. */
    public static void reopenConsole() {
        CONSOLE_OUT.reopen();
        CONSOLE_ERR.reopen();
    }
    public static native int refusalCount();
    /** Realpack-r16: counted calls in this execution context; -1 when there is no session. */
    static native long countedCalls();
    /** Counted calls and raised refusals so far, on every thread; -1 when there is no session. */
    static native long sessionSkips();
    /** The part of {@link #sessionSkips} that mod threads made; -1 when there is no session. */
    static native long threadSkips();
    /** Note in the report that {@code what} was forgotten only because of a mod thread's call. */
    static native void lostToThread(String what);
    /**
     * Realpack-r16 review B2: whole-file model calls and file-stream calls so far, on any thread
     * ({@code FILE_CALLS} in {@code sandbox.rs}).
     */
    static native long fileCalls();
    public static native String refusalAt(int index);
    public static native void logRefusal(String message);
    /** H2: a refusal of a use the host already counted, also fails the owning stage on a worker. */
    public static native void logRaised(String message);

    /** Wrap a trusted loader's call into one mod entrypoint or event listener. */
    public static void stageGuard(Runnable action) {
        int before = refusalCount();
        action.run();
        // realpack-r16: the stage's deferred async-write handlers, before its refusals are read.
        AsyncFiles.drainAtStepEnd();
        String reason = refusalAt(before);
        if (reason != null) throw new IllegalStateException("sandbox refusal: " + reason);
    }

    private static boolean loggingReady;

    /** Install a root handler before loading a mod. JVM startup rejects user logging configuration. */
    public static synchronized void initializeLogging() throws java.io.IOException {
        if (loggingReady) return;
        // The game's slf4j/Log4j binding, before any mod class loads (docs/hotspot/sandbox.md,
        // "Game logging"). A launcher has already installed its side's configuration; anything
        // else that opens a loader gets the dedicated server's.
        decaf.rt.logging.GameLogging.ensure();
        var manager = java.util.logging.LogManager.getLogManager();
        manager.readConfiguration(new java.io.ByteArrayInputStream(new byte[0]));
        var root = java.util.logging.Logger.getLogger("");
        // The JDK's own start-up puts a handler on the host's stderr. Keep none of it.
        for (var existing : root.getHandlers()) root.removeHandler(existing);
        var handler = new java.util.logging.ConsoleHandler() {
            @Override protected void setOutputStream(OutputStream ignored) {
                super.setOutputStream(console(true));
            }
        };
        handler.setFormatter(new java.util.logging.Formatter() {
            @Override public String format(java.util.logging.LogRecord record) {
                var text = new java.io.StringWriter();
                var out = new java.io.PrintWriter(text);
                out.println(record.getLevel().getName() + ": " + formatMessage(record));
                if (record.getThrown() != null) record.getThrown().printStackTrace(out);
                return text.toString();
            }
        });
        // realpack-r5b: a handler that fails (a record whose throwable's `toString` throws, a
        // formatter error) reports to its ErrorManager, and the JDK's default one prints to the
        // host's real `System.err`. The contained one (JulErrors, realpack-r6) prints what the
        // JDK's would, once, to the contained stderr, and never lets a second failure out.
        handler.setErrorManager(new JulErrors.Contained());
        JulErrors.register(handler);
        root.addHandler(handler);
        loggingReady = true;
    }

    /**
     * r5b re-review B3': the rewrite's hook right after a mod's {@code new Gson()}, which makes it
     * filtered ({@link GameGson}). A {@code Gson} that can't be filtered is refused, counted.
     */
    public static void madeGson(Object gson) {
        try {
            GameGson.madeDefault(gson);
        } catch (ReflectiveOperationException | RuntimeException e) {
            throw Bridge.refuse("com/google/gson/Gson: a Gson the sandbox can't filter (" + e + ") (r5b B3')");
        }
    }

    /** realpack-r6 NB1: the rewrite's hook after a mod's JUL handler constructor (JulErrors). */
    public static void containHandler(java.util.logging.Handler handler) {
        JulErrors.contain(handler);
    }

    /**
     * The handler for a mod's {@code new URL(spec)}: null for the JDK's own, on the manifest of a
     * selected jar. An http URL in a process without a network gets {@link Offline.Handler}, which
     * keeps its host from leaving when JDK code hashes, compares or opens the URL later.
     */
    public static java.net.URLStreamHandler urlHandler(String spec) {
        if (CALLER_WALKER.getCallerClass().getClassLoader() instanceof ModClassLoader mod
                && mod.fabricSources() != null && mod.fabricSources().isManifest(spec)) return null;
        if (Offline.web(spec) && Offline.process()) return Offline.handler(spec);
        throw Bridge.refuse("java/net/URL#<init>(Ljava/lang/String;)V");
    }

    /** The rewrite's check before {@code new DatagramSocket()}, which binds a port the kernel picks. */
    public static void checkOfflineSocket() {
        if (!Offline.process()) throw Bridge.refuse("java/net/DatagramSocket#<init>()V");
    }

    public static void refuseSubclass(String key) {
        throw Bridge.refuse(key);
    }

    /**
     * The rewrite's check before {@code new ServerSocket(port)}. Port 0 asks the kernel for a free
     * port, whoever else is running. Whether a named port is free depends on what the game and its
     * host have bound by then, which this process does not reproduce. The socket listens on every
     * interface, so a process with a network gets none.
     */
    public static void checkEphemeralPort(int port) {
        if (port != 0 || !Offline.process()) throw Bridge.refuse("java/net/ServerSocket#<init>(I)V");
        randomSource("java/net/ServerSocket#<init>(I)V");
    }

    /**
     * Note in the report that {@code source} gave the mod a value no other launch gives. It counts
     * nothing: real Java's value is random too. Where the host cannot note it, there is no report.
     */
    public static native void randomSource(String source);

    private static final int ASM_COMPUTE_FRAMES = 2;

    /**
     * B2: plain {@code new ClassWriter(COMPUTE_FRAMES)} (or {@code setFlags(COMPUTE_FRAMES)}, or a
     * mod subclass that overrides {@code getClassLoader()}) computes frames via
     * {@code ClassWriter.getCommonSuperClass} internally inside ASM using AppClassLoader (or an
     * unknown loader), which diverges from real Knot on libraries, shims and loader types.
     */
    public static void checkClassWriter(Object writer, int flags) {
        if ((flags & ASM_COMPUTE_FRAMES) == 0 || writer == null) return;
        Class<?> cls = writer.getClass();
        if (cls.getName().equals("org.objectweb.asm.ClassWriter")
                || !(cls.getClassLoader() instanceof ModClassLoader)
                || overridesClassWriterLoader(cls)
                || !overridesGetCommonSuperClass(cls)) {
            RealLoads.asmDivergent("org/objectweb/asm/ClassWriter", "getCommonSuperClass");
            countInert("org/objectweb/asm/ClassWriter", "getCommonSuperClass",
                    "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;");
        }
    }

    private static boolean overridesGetCommonSuperClass(Class<?> cls) {
        for (Class<?> at = cls; at != null && !at.getName().equals("org.objectweb.asm.ClassWriter");
                at = at.getSuperclass()) {
            try {
                at.getDeclaredMethod("getCommonSuperClass", String.class, String.class);
                return true;
            } catch (NoSuchMethodException ignored) {
            } catch (LinkageError | SecurityException unreadable) {
                return false;
            }
        }
        return false;
    }

    private static boolean overridesClassWriterLoader(Class<?> cls) {
        for (Class<?> at = cls; at != null && !at.getName().equals("org.objectweb.asm.ClassWriter");
                at = at.getSuperclass()) {
            try {
                at.getDeclaredMethod("getClassLoader");
                return true;
            } catch (NoSuchMethodException ignored) {
            } catch (LinkageError | SecurityException unreadable) {
                return true;
            }
        }
        return false;
    }

    private static boolean isInstanceByName(Object value, String binaryName) {
        if (value == null) return false;
        for (Class<?> at = value.getClass(); at != null; at = at.getSuperclass()) {
            if (at.getName().equals(binaryName)) return true;
        }
        return false;
    }

    private static String asmElementInternal(Object value) {
        if (value == null) return null;
        if (value instanceof String s) {
            return DecafNames.element(s).replace('.', '/');
        }
        try {
            if (isInstanceByName(value, "org.objectweb.asm.tree.analysis.BasicValue")) {
                value = value.getClass().getMethod("getType").invoke(value);
                if (value == null) return null;
            }
            if (value.getClass().getName().equals("org.objectweb.asm.Type")) {
                String desc = (String) value.getClass().getMethod("getDescriptor").invoke(value);
                if (desc == null) return null;
                int start = 0;
                while (start < desc.length() && desc.charAt(start) == '[') start++;
                if (start < desc.length() && desc.charAt(start) == 'L' && desc.endsWith(";")) {
                    return desc.substring(start + 1, desc.length() - 1);
                }
                return null;
            }
        } catch (ReflectiveOperationException | RuntimeException unread) {
            // Fail closed on unreadable ASM Type/BasicValue.
            return "decaf/unknown";
        }
        return null;
    }

    private static volatile Field ANALYZER_INTERPRETER;

    private static boolean analyzerUsesSimpleVerifier(Object analyzer) {
        if (analyzer == null) return false;
        try {
            Field f = ANALYZER_INTERPRETER;
            if (f == null) {
                Class<?> at = analyzer.getClass();
                while (at != null && !at.getName().equals("org.objectweb.asm.tree.analysis.Analyzer")) {
                    at = at.getSuperclass();
                }
                if (at == null) return true;
                f = at.getDeclaredField("interpreter");
                f.setAccessible(true);
                ANALYZER_INTERPRETER = f;
            }
            return isInstanceByName(f.get(analyzer), "org.objectweb.asm.tree.analysis.SimpleVerifier");
        } catch (ReflectiveOperationException | RuntimeException unread) {
            // Fail closed if ASM's Analyzer field cannot be inspected.
            return true;
        }
    }

    /**
     * B2: whether an ASM {@code ClassWriter}, {@code SimpleVerifier}, or {@code Analyzer} lookup
     * touches a loader/launcher type or resolves differently from real Knot on AppClassLoader.
     */
    private static boolean asmHierarchyCounts(String owner, String name, Object receiver, Object[] args) {
        if (owner.equals("org/objectweb/asm/ClassWriter")
                || isInstanceByName(receiver, "org.objectweb.asm.ClassWriter")) {
            if (name.equals("setFlags")) {
                if (args.length > 1 && args[1] instanceof Integer flags) checkClassWriter(receiver, flags);
                return false;
            }
            if (name.equals("getCommonSuperClass")) {
                boolean plainOrCustom = receiver == null
                        || receiver.getClass().getName().equals("org.objectweb.asm.ClassWriter")
                        || !(receiver.getClass().getClassLoader() instanceof ModClassLoader)
                        || overridesClassWriterLoader(receiver.getClass());
                for (int i = 1; i < args.length; i++) {
                    String internal = asmElementInternal(args[i]);
                    if (internal == null) continue;
                    if (internal.equals("net/fabricmc/loader/impl/launch/knot/KnotClassDelegate$ClassLoaderAccess")
                            || internal.startsWith("decaf/")) {
                        RealLoads.asmDivergent("org/objectweb/asm/ClassWriter", name);
                        return true;
                    }
                    if (plainOrCustom && (RealLoads.launcher(internal) || RealLoads.appLoaderResolvesKnot(internal))) {
                        RealLoads.asmDivergent("org/objectweb/asm/ClassWriter", name);
                        return true;
                    }
                }
                return false;
            }
        }
        // B-KS3: match SimpleVerifier by runtime type regardless of static owner (SimpleVerifier,
        // BasicVerifier, BasicInterpreter, Interpreter, or mod interface via SELECT). Count all
        // SimpleVerifier verification/hierarchy operations broadly: SimpleVerifier resolves types
        // through its ClassLoader field inside ASM without crossing the boundary.
        if (isInstanceByName(receiver, "org.objectweb.asm.tree.analysis.SimpleVerifier")) {
            if (!name.equals("setClassLoader") && !name.equals("hashCode")
                    && !name.equals("equals") && !name.equals("toString")) {
                RealLoads.asmDivergent("org/objectweb/asm/tree/analysis/SimpleVerifier", name);
                return true;
            }
            return false;
        }
        if ((owner.equals("org/objectweb/asm/tree/analysis/Frame")
                || isInstanceByName(receiver, "org.objectweb.asm.tree.analysis.Frame"))
                && (name.equals("execute") || name.equals("merge"))) {
            for (int i = 1; i < args.length; i++) {
                if (isInstanceByName(args[i], "org.objectweb.asm.tree.analysis.SimpleVerifier")) {
                    RealLoads.asmDivergent("org/objectweb/asm/tree/analysis/Frame", name);
                    return true;
                }
            }
            return false;
        }
        if ((owner.equals("org/objectweb/asm/tree/analysis/Analyzer")
                || isInstanceByName(receiver, "org.objectweb.asm.tree.analysis.Analyzer"))
                && (name.equals("analyze") || name.equals("analyzeAndComputeMaxs"))) {
            if (analyzerUsesSimpleVerifier(receiver)) {
                RealLoads.asmDivergent("org/objectweb/asm/tree/analysis/Analyzer", name);
                return true;
            }
        }
        return false;
    }

    public static void checkInlineConstructor(String key) {
        if (InlineExecutor.inTask()) throw Bridge.refuse(key);
    }

    public static Object castExecutor(Object value) {
        if (!(value instanceof InlineExecutor)) return value;
        // A made-up pool cannot preserve factory settings, aliases or identity.
        // Refuse before a JDK method can observe an invented view.
        String owner = "java/util/concurrent/ThreadPoolExecutor";
        String desc = "(Ljava/lang/Object;)Ljava/util/concurrent/ThreadPoolExecutor;";
        count(owner, "<checkcast>", desc);
        throw Bridge.refuse(owner + "#<checkcast>" + desc);
    }

    // Resolve the symbolic field with the caller's access rights and exact descriptor.
    // A getter does not initialize the class. Keep the symbolic owner in the event.
    public static CallSite linkStaticField(MethodHandles.Lookup caller, String name, MethodType type,
            Class<?> owner) throws ReflectiveOperationException {
        MethodHandle getter;
        try {
            getter = caller.findStaticGetter(owner, name, type.returnType());
        } catch (NoSuchFieldException e) {
            throw new NoSuchFieldError(e.getMessage());
        } catch (IllegalAccessException e) {
            throw new IllegalAccessError(e.getMessage());
        }
        String declaring = internal(caller.revealDirect(getter).getDeclaringClass());
        String desc = type.returnType().descriptorString();
        if (LibraryPolicy.countedStaticField(declaring, name, desc)) {
            var count = MethodHandles.lookup().findStatic(Boundary.class, "countedField",
                    MethodType.methodType(Object.class, String.class, String.class, String.class));
            getter = MethodHandles.insertArguments(count, 0, internal(owner), name, desc).asType(type);
        }
        return new ConstantCallSite(getter);
    }

    /**
     * calls-r3 review (P1): counts a rewritten {@code GETSTATIC} of a launch-dependent static
     * field on a parent-loaded library (e.g. {@code org.apache.commons.lang3.SystemUtils#USER_DIR}).
     */
    public static Object countedField(String owner, String name, String desc) {
        // The declared type, so a type that cannot have a placeholder (a final enum such as
        // Guava's StandardSystemProperty) refuses at the read instead of failing Rewrite's
        // checkcast with a ClassCastException the mod could catch.
        Class<?> result = desc.equals("Ljava/lang/String;") ? String.class : Object.class;
        if ((desc.startsWith("L") || desc.startsWith("[")) && !desc.equals("Ljava/lang/String;")) {
            try {
                // An array type (Guava's private `$VALUES`) resolves to its array class, which
                // has no placeholder either.
                String binary = desc.startsWith("[") ? desc.replace('/', '.')
                        : desc.substring(1, desc.length() - 1).replace('/', '.');
                result = Class.forName(binary, false, Boundary.class.getClassLoader());
            } catch (ClassNotFoundException | LinkageError e) {
                result = Object.class;
            }
        }
        return counted(owner, name, desc, result);
    }

    public static void unseeded(java.util.Random random) {
        Models.unseeded(random);
    }

    static native Object model(String owner, String name, String desc, String[] args);

    /**
     * H6 (docs/hotspot/sandbox.md, "File streams"): run one JDK file-stream member in the model
     * session, as the interpreter runs it: {@link FileStreams}' {@code VIRTUAL} on the stream
     * named by {@code receiver}, {@code STATIC}, or {@code CONSTRUCTOR}, which answers the new
     * stream's marker. {@code forget} names streams Java collected since the last call.
     */
    static native Object io(int access, String owner, String name, String desc, String receiver,
            Object[] args, String[] forget);

    /**
     * H7 adversarial round (docs/hotspot/mixin.md): the resource Decaf's host answers for
     * {@code path}, as a mod's {@code ClassLoader.getResourceAsStream} gets it ({@link Models}),
     * for Mixin's service. Null when the host has none.
     */
    public static byte[] hostResource(String path) {
        return (byte[]) model("java/lang/ClassLoader", "getSystemResourceAsStream",
                "(Ljava/lang/String;)Ljava/io/InputStream;", new String[] {path});
    }

    public static CallSite link(MethodHandles.Lookup caller, String ignored, MethodType type,
            String owner, String name, String desc, int action, int kind) throws ReflectiveOperationException {
        Action plan = Action.values()[action];
        MethodType memberType = MethodType.fromMethodDescriptorString(desc, caller.lookupClass().getClassLoader());
        Class<?> declaring = Class.forName(owner.replace('/', '.'), false, caller.lookupClass().getClassLoader());
        MethodHandle original = null;
        if (plan == Action.GUARD) {
            original = (switch (kind) {
                case 1 -> caller.findStatic(declaring, name, memberType);
                case 2 -> caller.findSpecial(declaring, name, memberType, caller.lookupClass());
                default -> caller.findVirtual(type.parameterType(0), name, memberType);
            }).asFixedArity();
        }
        // H7 adversarial round: trusted() also keeps library owners (Mixin, ASM) counted.
        if (plan == Action.COUNT && !Policy.trusted(owner) &&
                (kind == 2 || kind == 0 && Modifier.isFinal(type.parameterType(0).getModifiers()))) {
            MethodHandle direct = woven(caller, declaring, name, desc, memberType, type, kind);
            if (direct != null) return new ConstantCallSite(direct);
        }
        Site site = new Site(caller, owner, name, desc, plan, kind, original, type, memberType);
        return site.callSite;
    }

    /**
     * H7 (docs/hotspot/mixin.md): {@code Rewrite} plans COUNT for a call on a mod class
     * only when the class's hierarchy holds a mixin target and the raw hierarchy declares no
     * such method, so a mixin may add it, or add an interface whose JDK default it reaches.
     * A virtual site re-selects on each receiver class. This is the same choice for a site
     * with one possible target: an {@code invokespecial}, or a receiver type that is final.
     * Linking runs when the call first executes, after its owner is loaded and woven, so
     * select the method now: the call runs it directly unless Java would run a JDK or
     * internal method, and null keeps the counted site. A selection that fails also counts.
     */
    private static MethodHandle woven(MethodHandles.Lookup caller, Class<?> declaring, String name, String desc,
            MethodType memberType, MethodType type, int kind) {
        // invokespecial on a superclass selects from the caller's direct superclass (JVMS
        // invokespecial with ACC_SUPER); on an interface, from that interface.
        Class<?> start = kind == 0 ? type.parameterType(0) :
                !declaring.isInterface() && declaring.isAssignableFrom(caller.lookupClass())
                        ? caller.lookupClass().getSuperclass() : declaring;
        Method method = start == null ? null : selected(start, name, desc);
        if (method == null || Policy.trusted(internal(method.getDeclaringClass()))) return null;
        try {
            MethodHandle target = kind == 2
                    ? caller.findSpecial(declaring, name, memberType, caller.lookupClass())
                    : caller.findVirtual(type.parameterType(0), name, memberType);
            return target.asFixedArity().asType(type);
        } catch (ReflectiveOperationException | IllegalArgumentException e) {
            return null;
        }
    }

    private static Object nullReceiver() {
        throw new NullPointerException();
    }

    /**
     * Realpack-r20 (Policy.serviceClassExact): whether {@code type} is Decaf's Mixin service
     * class, {@code net.fabricmc.loader.impl.launch.knot.MixinServiceKnot} as the runtime's own
     * loader defines it (by name and loader, so the sandbox never loads Mixin to ask).
     */
    static boolean isMixinServiceClass(Object type) {
        // Re-review 2 B2: an array of it (`arrayType()`, `MixinServiceKnot[].class`,
        // `Array.newInstance(...).getClass()`) shares its loader, module and resources.
        return type instanceof Class<?> array && DecafNames.element(array) instanceof Class<?> c
                && c.getClassLoader() == Boundary.class.getClassLoader()
                && c.getName().equals(MIXIN_SERVICE_NAME);
    }

    private static final String MIXIN_SERVICE_NAME = Policy.MIXIN_SERVICE.replace('/', '.');

    /** Identify the real stand-in without linking the optional Mixin runtime. */
    static boolean isMixinLogger(Object value) {
        return value != null && value.getClass().getClassLoader() == Boundary.class.getClassLoader()
                && value.getClass().getName().equals("decaf.rt.mixin.impl.Log");
    }

    /** Whether the runtime declares {@code type}: {@code decaf/...}, or the Mixin service under Fabric's name. */
    private static boolean runtimeDeclared(Class<?> type) {
        type = DecafNames.element(type);
        String name = internal(type);
        return name.startsWith("decaf/") || name.equals(Policy.MIXIN_SERVICE) && isMixinServiceClass(type);
    }

    private static boolean sameReceiverClass(Class<?> expected, Object receiver) {
        return receiver != null && receiver.getClass() == expected;
    }

    private static boolean isShimmedGameClass(Class<?> target) {
        if (target == null) return false;
        target = DecafNames.element(target);
        if (target.isPrimitive()) return false;
        String internal = internal(target);
        return isGameClassName(internal)
                && decaf.rt.Driver.loader instanceof ModClassLoader mcl
                && mcl.isShim(internal);
    }

    private static boolean classReflectionDenied(String name, Class<?> target) {
        if (target == null) return false;
        if (!Policy.serviceClassExact(name) && isMixinServiceClass(target)) return true;
        return Policy.hiddenClassShape(name) && target.isHidden()
                && decaf.rt.DfuCodecs.isUnverifiedHiddenClass(target);
    }

    private static boolean classReflectionPluginGameShape(String name, Class<?> target) {
        return PluginCalls.inWindow() && Policy.pluginGameClassShape(name) && isShimmedGameClass(target);
    }

    private static boolean classReflectionPasses(String name, Class<?> target) {
        return !classReflectionDenied(name, target) && !classReflectionPluginGameShape(name, target)
                && !RealLoads.loaderShape(name, target) && RealLoads.knotAnswer(name, target) == null
                && !RealLoads.proxyModule(name, target);
    }

    private static boolean noUnverifiedHidden() {
        return !decaf.rt.DfuCodecs.hasUnverifiedHiddenClasses() && !PluginCalls.inWindow();
    }

    private static boolean handsNoLoader(Object argument) {
        return !RealLoads.handsLoader(argument);
    }

    /** A class lookup only loads through a loader it is handed: it reads no more than {@code loadClass}. */
    private static boolean handsLoader(Object[] args, boolean lookup) {
        for (Object arg : args) {
            if (RealLoads.handsLoader(arg) && !(lookup && arg instanceof ClassLoader)) return true;
        }
        return false;
    }

    private static boolean isBoundaryGlueFrame(String className) {
        return className.equals("decaf.rt.sandbox.Boundary")
                || className.startsWith("decaf.rt.sandbox.Boundary$")
                || className.startsWith("java.lang.invoke.");
    }

    /**
     * Private walker for the {@code StackWalker#getCallerClass} guard: default options plus
     * {@code RETAIN_CLASS_REFERENCE}, so reflection, method-handle and hidden frames are already
     * gone, as they are from the JDK's own {@code getCallerClass} answer.
     */
    private static final StackWalker CALLER_WALKER =
            StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);

    /**
     * The class {@code getCallerClass} answers for the mod frame that called it: past this guard's
     * own frames, the first frame is the mod's (the method that called {@code getCallerClass}),
     * and the next frame that is not Boundary dispatch is its caller. A frame the guard can't
     * stand behind gives {@code null}, which counts:
     * <ul>
     * <li>no such frame;
     * <li>the mod frame is one of the rewrite's method-reference forwarders: in the game the
     *     lambda proxy (a hidden frame) calls {@code getCallerClass}, so the real answer is one
     *     frame further out (as in {@link MojangLogging}).
     * </ul>
     * A {@code decaf.} answer (an entrypoint called by the launcher) counts at the call site.
     */
    private static Class<?> callerOfGuardedSite(java.util.stream.Stream<StackWalker.StackFrame> frames) {
        WalkPath path = new WalkPath(frames);
        var it = path.frames.iterator();
        StackWalker.StackFrame site = null;
        while (it.hasNext()) {
            StackWalker.StackFrame f = it.next();
            if (!isBoundaryGlueFrame(f.getClassName())) {
                site = f;
                break;
            }
        }
        if (site == null || isForwarder(site)) return null;
        while (it.hasNext()) {
            StackWalker.StackFrame caller = it.next();
            // The virtual target can be a mod override. Its caller is the
            // method applying the reference, even on the first dispatch.
            // Reflection can also leave Boundary dispatch between the target
            // and the mod method that invoked it.
            if (isBoundaryGlueFrame(caller.getClassName())) continue;
            if (path.uncertain.contains(caller)) return null;
            if (path.injected.contains(caller) || isForwarder(caller)) continue;
            return caller.getDeclaringClass();
        }
        return null;
    }

    /**
     * M-stack: whether a trace a mod is about to observe holds any {@code decaf.} frame. Every
     * one counts, the launcher tail included ({@code decaf.rt.fabric.Entrypoints},
     * {@code decaf.rt.Driver}, {@code decaf.rt.neoforge.Lifecycle}): in the game that tail is the
     * loader's and the game's frames, which Decaf can't give, and it doesn't fake them. Review r5
     * (item 2): the tail used to be trimmed off first, so a trace taken in an entrypoint passed
     * with Decaf's launcher frames in it.
     */
    private static boolean hasDecafRuntimeFrame(StackTraceElement[] trace) {
        if (trace == null || trace.length == 0) return false;
        for (int i = 0; i < trace.length; i++) {
            StackTraceElement el = trace[i];
            if (el != null && (el.getClassName().startsWith("decaf.")
                    || isForwarderMethod(el.getMethodName())
                    || RealLoads.knotDefinesFrameOnKnot(el))) {
                return true;
            }
        }
        return false;
    }

    private static boolean namesLoggerForCaller(Method factory) {
        if (!factory.getDeclaringClass().getName().equals("org.apache.logging.log4j.LogManager")
                || !factory.getName().equals("getLogger") && !factory.getName().equals("getFormatterLogger")) {
            return false;
        }
        Class<?>[] parameters = factory.getParameterTypes();
        return parameters.length == 0
                || parameters.length == 1 && parameters[0].getName().endsWith("MessageFactory");
    }

    private static boolean isForwarderMethod(String name) {
        return name != null && name.startsWith(Rewrite.FORWARDER_PREFIX);
    }

    // Rewrite skips occupied names. An ordinary user method with the same
    // prefix is still visible. Both callers use a private retaining walker.
    private static boolean isForwarder(StackWalker.StackFrame frame) {
        if (!isForwarderMethod(frame.getMethodName())) return false;
        try {
            Method m = frame.getDeclaringClass().getDeclaredMethod(
                    frame.getMethodName(), frame.getMethodType().parameterArray());
            return m.isSynthetic() && Modifier.isStatic(m.getModifiers());
        } catch (ReflectiveOperationException | LinkageError | SecurityException unavailable) {
            // Do not guess when another method's signature cannot be resolved.
            throw new UnknownFrame();
        }
    }

    private static final class UnknownFrame extends RuntimeException {}

    /**
     * JDK 25 invokes a sequential stream head's forEach action straight from
     * StackFrameTraverser.forEachRemaining. Our extra filter introduces two
     * accept calls there. Recognise them only on a guarded traversal, never
     * on an ordinary stream or on a filter the mod added. The physical JDK
     * traverser frame is still present, with the mod walker's own options.
     */
    private static final class WalkPath {
        private static final String TRAVERSER = "java.lang.StackStreamFactory$StackFrameTraverser";
        final List<StackWalker.StackFrame> frames;
        final Set<StackWalker.StackFrame> injected = java.util.Collections.newSetFromMap(new IdentityHashMap<>());
        final Set<StackWalker.StackFrame> uncertain = java.util.Collections.newSetFromMap(new IdentityHashMap<>());

        WalkPath(java.util.stream.Stream<StackWalker.StackFrame> stream) {
            frames = stream.toList();
            // A filtered spliterator can fill its buffer and return from
            // StackFrameTraverser.tryAdvance *before* invoking the action.
            // There is then no original caller frame to expose. Charge a
            // nested observation only when it actually reaches that wrapper
            // under our active walk. Ordinary stream traversals stay visible.
            boolean guarded = false;
            for (int i = frames.size() - 1; i >= 0; i--) {
                if (i > 0 && at(i, TRAVERSER, "consumeFrames")
                        && frames.get(i - 1).getDeclaringClass() == WalkFrames.class) guarded = true;
                if (guarded && frames.get(i).getClassName().startsWith("java.util.stream.StreamSpliterators$")) {
                    uncertain.add(frames.get(i));
                }
            }
            for (int i = 2; i < frames.size(); i++) {
                if (!at(i, TRAVERSER, "forEachRemaining") && !at(i, TRAVERSER, "tryAdvance")) continue;
                int end = i + 1;
                while (end < frames.size() && !at(end, TRAVERSER, "consumeFrames")) end++;
                if (end == frames.size() || frames.get(end - 1).getDeclaringClass() != WalkFrames.class) continue;
                if (!at(i - 1, "java.util.stream.ReferencePipeline$2$1", "accept")) {
                    // A different pipeline shape cannot be attributed safely.
                    for (int j = i - 1; j >= 0 && isStream(j); j--) uncertain.add(frames.get(j));
                    continue;
                }
                injected.add(frames.get(i - 1));
                if (at(i, TRAVERSER, "forEachRemaining")
                        && at(i - 2, "java.util.stream.ForEachOps$ForEachOp$OfRef", "accept")) {
                    injected.add(frames.get(i - 2));
                }
                // Spliterator.forEachRemaining can use consumer::accept
                // instead of a terminal sink. Both paths have the additional
                // filtered pipeline below the traverser.
                for (int j = i + 1; j < end && isStream(j); j++) uncertain.add(frames.get(j));
            }
        }

        private boolean at(int i, String cls, String method) {
            var f = frames.get(i);
            return f.getClassName().equals(cls) && f.getMethodName().equals(method);
        }

        private boolean isStream(int i) {
            return frames.get(i).getClassName().startsWith("java.util.stream.");
        }
    }

    /**
     * Virtual dispatch can run a mod override directly under a forwarder, without
     * a Boundary frame in between. Align application and stream frames with a
     * private walk retaining method information even for DROP_METHOD_INFO.
     * Hidden proxies and reflection frames do not advance the cursor. Return the
     * mod's own frames, preserving its access restrictions and stream lifetime.
     */
    private static final class WalkFrames implements java.util.function.Predicate<StackWalker.StackFrame> {
        private final boolean hideDecaf;
        private final WalkPath path;
        private final java.util.Iterator<StackWalker.StackFrame> application;
        private StackWalker.StackFrame pending;
        private boolean leading = true;
        private boolean afterForwarder;
        boolean counts;

        WalkFrames(boolean hideDecaf) {
            this.hideDecaf = hideDecaf;
            path = CALLER_WALKER.walk(WalkPath::new);
            application = path.frames.stream().filter(f -> aligned(f.getClassName())).iterator();
        }

        // The lambda immediately above consumeFrames marks *our* traversal.
        Object walk(StackWalker walker, java.util.function.Function<
                java.util.stream.Stream<StackWalker.StackFrame>, Object> fn) {
            return walker.walk(stream -> fn.apply(stream.filter(this)));
        }

        private static boolean aligned(String cls) {
            return cls.indexOf('/') < 0 && !cls.startsWith("decaf.")
                    && (cls.startsWith("java.util.stream.") || !Policy.jdk(cls.replace('.', '/')));
        }

        private StackWalker.StackFrame peekApplication() {
            if (pending == null && application.hasNext()) pending = application.next();
            return pending;
        }

        @Override
        public boolean test(StackWalker.StackFrame f) {
            String cls = f.getClassName();
            if (leading && isBoundaryGlueFrame(cls)) return false;
            leading = false;
            if (cls.startsWith("decaf.")) {
                counts = true;
                return !hideDecaf;
            }
            // A visible proxy following a forwarder belongs to rewritten code.
            // Hidden method-handle frames can also precede the forwarder when
            // the target was selected virtually.
            if ((afterForwarder && cls.indexOf('/') >= 0) || cls.startsWith("java.lang.invoke.")) counts = true;
            afterForwarder = false;
            if (cls.startsWith("java.util.stream.StreamSpliterators$WrappingSpliterator$$Lambda/")) {
                // JDK 25 bulk traversal wraps consumer::accept. A hidden
                // adapter directly above our filter may be ours alone, or
                // also present in the original stream (unordered adds a
                // stage with no sink frame). Don't drop it or trust it.
                // The private walker omits it, so only peek at the sink.
                StackWalker.StackFrame sink = peekApplication();
                if (sink == null || path.injected.contains(sink)) counts = true;
                return true;
            }
            if (!aligned(cls)) {
                if (cls.indexOf('/') >= 0 && RealLoads.knotDefinesHiddenOnKnot(cls)) {
                    counts = true;
                } else if (cls.startsWith("jdk.proxy") && RealLoads.isKnotLaunch()) {
                    // B-KS7 / Finding 3: a proxy frame defined on AppClassLoader for a library
                    // interface reports 'app' instead of 'knot'. Check the private retaining walk
                    // and fail closed if the proxy's loader is not proven non-Knot.
                    boolean provenNonKnot = false;
                    for (var pf : path.frames) {
                        if (pf.getClassName().equals(cls)) {
                            provenNonKnot = !RealLoads.knotDefinesOnKnot(pf.getDeclaringClass());
                            break;
                        }
                    }
                    if (!provenNonKnot) counts = true;
                }
                return true;
            }
            StackWalker.StackFrame original = peekApplication();
            pending = null;
            if (original == null || !cls.equals(original.getClassName())) {
                counts = true;
                return !hideDecaf;
            }
            if (path.injected.contains(original)) return false;
            if (path.uncertain.contains(original)) counts = true;
            try {
                if (isForwarder(original)) {
                    afterForwarder = true;
                    return false;
                }
            } catch (UnknownFrame unavailable) {
                counts = true;
                return !hideDecaf;
            }
            // Finding 3 (B5): a consumed frame whose class real Knot would define (library or shim)
            // reports loader 'app' here instead of 'knot', so count it.
            if (RealLoads.knotDefinesOnKnot(original.getDeclaringClass())) counts = true;
            return true;
        }
    }

    private static boolean reasonOwner(Class<?> type) {
        return type == java.nio.file.FileSystemException.class || type == java.net.URISyntaxException.class
                || type == java.nio.file.InvalidPathException.class;
    }

    private static boolean reasonFormatter(Class<?> type) {
        return java.nio.file.FileSystemException.class.isAssignableFrom(type)
                || java.net.URISyntaxException.class.isAssignableFrom(type)
                || java.nio.file.InvalidPathException.class.isAssignableFrom(type);
    }

    /**
     * The guard must never call mod accessors to predict the JDK's private
     * trace. Even with plain accessors, a mod's formatting callback can change
     * the chain between printing the header and enumerating suppressed errors.
     * Check declarations through the full hierarchy before reading the chain.
     * An inherited JDK formatter can also call a mod override indirectly.
     */
    private static final ClassValue<Boolean> TRACE_OVERRIDDEN = new ClassValue<>() {
        @Override
        protected Boolean computeValue(Class<?> type) {
            try {
                for (Class<?> c = type; c != null && c != Throwable.class; c = c.getSuperclass()) {
                    for (Method m : c.getDeclaredMethods()) {
                        if (m.getParameterCount() == 0 && switch (m.getName()) {
                            case "getStackTrace", "toString", "getLocalizedMessage" -> true;
                            case "getCause" -> c != java.lang.reflect.InvocationTargetException.class;
                            // These JDK message implementations call getReason
                            // virtually. Allow the original declaration only.
                            case "getReason" -> reasonFormatter(type) && !reasonOwner(c);
                            case "getMessage" -> !reasonOwner(c) && c != NullPointerException.class;
                            default -> false;
                        }) return Boolean.TRUE;
                        if (m.getName().equals("printStackTrace") && m.getParameterCount() == 1
                                && (m.getParameterTypes()[0] == PrintStream.class
                                    || m.getParameterTypes()[0] == java.io.PrintWriter.class)) return Boolean.TRUE;
                    }
                }
                return Boolean.FALSE;
            } catch (LinkageError | SecurityException e) {
                return Boolean.TRUE;
            }
        }
    };

    /**
     * M-stack verdict for a throwable a mod hands to {@code printStackTrace} or a stack-trace
     * reader: true (count) if the throwable, its causes or its suppressed throwables (the ones
     * the JDK prints) hold a Decaf frame or can run mod code during inspection
     * or formatting. Suppression is read through the final getSuppressed method.
     */
    private static boolean printedTraceCounts(Throwable root) {
        if (root == null) return false;
        IdentityHashMap<Throwable, Boolean> seen = new IdentityHashMap<>();
        Deque<Throwable> queue = new ArrayDeque<>();
        queue.add(root);
        while (!queue.isEmpty()) {
            Throwable cur = queue.poll();
            if (cur == null || seen.put(cur, Boolean.TRUE) != null) continue;
            if (TRACE_OVERRIDDEN.get(cur.getClass())) return true;
            if (hasDecafRuntimeFrame(cur.getStackTrace())) return true;
            Throwable cause = cur.getCause();
            if (cause != null) queue.add(cause);
            for (Throwable suppressed : cur.getSuppressed()) {
                if (suppressed != null) queue.add(suppressed);
            }
        }
        return false;
    }

    // A plain PrintWriter can wrap a mod Writer whose first write changes the
    // suppressed chain. Only register exact JDK pairs observed at construction.
    // Both key types inherit Object equality and the weak set retains no sink.
    private static final Set<Object> MEMORY_PRINTERS =
            java.util.Collections.newSetFromMap(new java.util.WeakHashMap<>());

    public static synchronized void memoryPrinter(Object printer, Object sink) {
        if (sink == null) return;
        if ((printer.getClass() == java.io.PrintWriter.class && sink.getClass() == java.io.StringWriter.class)
                || (printer.getClass() == PrintStream.class && sink.getClass() == java.io.ByteArrayOutputStream.class)) {
            MEMORY_PRINTERS.add(printer);
        }
    }

    private static synchronized boolean unknownPrinter(Object arg) {
        if (!(arg instanceof java.io.PrintWriter || arg instanceof PrintStream)) return false;
        return (arg.getClass() != java.io.PrintWriter.class && arg.getClass() != PrintStream.class)
                || !MEMORY_PRINTERS.contains(arg);
    }

    // Commons builds the root-cause list with ArrayList.contains. A cause's
    // equals can replace its trace after our check. JDK printing uses identity,
    // as do our own checks. Inspect this hook only on the Commons cause path,
    // after printedTraceCounts has verified the accessors for the whole graph.
    private static boolean customCauseEquality(Throwable root) {
        var seen = new IdentityHashMap<Throwable, Boolean>();
        try {
            for (Throwable t = root.getCause(); t != null && seen.put(t, true) == null; t = t.getCause()) {
                if (t.getClass().getMethod("equals", Object.class).getDeclaringClass() != Object.class) return true;
            }
            return false;
        } catch (ReflectiveOperationException | LinkageError | SecurityException unavailable) {
            return true;
        }
    }

    private static boolean traceReaderCounts(String method, Object[] args, int fromIndex) {
        boolean rootCause = switch (method) {
            case "getRootCauseStackTrace", "getRootCauseStackTraceList", "printRootCauseStackTrace" -> true;
            default -> false;
        };
        if (args == null) return false;
        for (int i = fromIndex; i < args.length; i++) {
            if (unknownPrinter(args[i]) || (args[i] instanceof Throwable t
                    && (printedTraceCounts(t) || (rootCause && customCauseEquality(t))))) {
                return true;
            }
        }
        return false;
    }

    /**
     * B1″(b): whether any argument (starting at {@code fromIndex}) directly or transitively
     * references an unverified Decaf hidden class (either as a {@link Class} or an instance).
     * Only does any work when {@link decaf.rt.DfuCodecs#hasUnverifiedHiddenClasses()} is
     * {@code true}, so a session that never built an unverified hidden class pays nothing.
     *
     * <p>A receiver ({@code receiverIndex}, or -1 for a static call) is not walked the way an
     * argument is: it only counts when its own class is an unverified hidden class or it is a
     * type carrier ({@link java.lang.reflect.Type}, or Gson's/Guava's {@code TypeToken}). Walking
     * a {@code Gson} receiver's internals would find its unmodifiable factory list and count
     * every call, and a receiver can only have absorbed a hidden class through an earlier guarded
     * call, which was already counted (and returned a placeholder instead of running).
     *
     * <p>The walk itself fails closed and never runs foreign code. It reads fields reflectively
     * and iterates only JDK containers whose iteration is pure ({@link #PURE_JDK_CONTAINERS});
     * any other JDK container, a field it cannot open, or a graph past the depth or size budget
     * counts the call, because "no hidden class found" would then be a guess.
     */
    private static boolean argsContainUnverifiedHidden(Object[] args, int fromIndex, int receiverIndex) {
        if (!decaf.rt.DfuCodecs.hasUnverifiedHiddenClasses() || args == null) return false;
        IdentityHashMap<Object, Boolean> seen = new IdentityHashMap<>();
        for (int i = fromIndex; i < args.length; i++) {
            Object arg = args[i];
            if (i == receiverIndex && arg != null && !typeCarrier(arg)) {
                Class<?> cls = arg.getClass();
                if (cls.isHidden() && decaf.rt.DfuCodecs.isUnverifiedHiddenClass(cls)) return true;
                continue;
            }
            if (containsUnverifiedHidden(arg, seen, 0)) return true;
        }
        return false;
    }

    /** A receiver whose state is a type: walking it is how a hidden class would be read. */
    private static boolean typeCarrier(Object obj) {
        if (obj instanceof java.lang.reflect.Type) return true;
        for (Class<?> cur = obj.getClass(); cur != null; cur = cur.getSuperclass()) {
            String n = cur.getName();
            if (n.equals("com.google.gson.reflect.TypeToken") || n.equals("com.google.common.reflect.TypeToken")) {
                return true;
            }
        }
        return false;
    }

    /** The walk's budget: past either, the walk counts instead of guessing. */
    private static final int WALK_MAX_DEPTH = 16, WALK_MAX_OBJECTS = 4096;

    /**
     * JDK containers whose iteration runs no code but the JDK's own: their iterators read the
     * backing array or nodes directly. A wrapper or view ({@code Collections.unmodifiableList},
     * {@code keySet()}, a {@code TreeMap} sub-map, ...) may delegate to a mod's collection, so
     * it is not here and counts.
     */
    private static final Set<String> PURE_JDK_CONTAINERS = Set.of(
            "java.util.ArrayList", "java.util.LinkedList", "java.util.ArrayDeque",
            "java.util.HashMap", "java.util.LinkedHashMap", "java.util.TreeMap",
            "java.util.HashSet", "java.util.LinkedHashSet", "java.util.TreeSet",
            "java.util.IdentityHashMap", "java.util.Arrays$ArrayList",
            "java.util.ImmutableCollections$List12", "java.util.ImmutableCollections$ListN",
            "java.util.ImmutableCollections$Set12", "java.util.ImmutableCollections$SetN",
            "java.util.ImmutableCollections$Map1", "java.util.ImmutableCollections$MapN",
            "java.util.Collections$EmptyList", "java.util.Collections$EmptySet",
            "java.util.Collections$EmptyMap", "java.util.Collections$SingletonList",
            "java.util.Collections$SingletonSet", "java.util.Collections$SingletonMap",
            "java.util.concurrent.ConcurrentHashMap", "java.util.concurrent.CopyOnWriteArrayList",
            "java.util.KeyValueHolder", "java.util.AbstractMap$SimpleEntry",
            "java.util.AbstractMap$SimpleImmutableEntry");

    private static boolean containsUnverifiedHidden(Object obj, IdentityHashMap<Object, Boolean> seen, int depth) {
        if (obj == null) return false;
        if (depth > WALK_MAX_DEPTH || seen.size() > WALK_MAX_OBJECTS) return true;
        if (obj instanceof Class<?> cls) {
            return cls.isHidden() && decaf.rt.DfuCodecs.isUnverifiedHiddenClass(cls);
        }
        Class<?> cls = obj.getClass();
        if (cls.isHidden() && decaf.rt.DfuCodecs.isUnverifiedHiddenClass(cls)) {
            return true;
        }
        if (obj instanceof String || obj instanceof Number || obj instanceof Boolean
                || obj instanceof Character || cls.isEnum()) {
            return false;
        }
        if (seen.put(obj, Boolean.TRUE) != null) return false;
        if (cls.isArray()) {
            if (cls.getComponentType().isPrimitive()) return false;
            for (Object elem : (Object[]) obj) {
                if (containsUnverifiedHidden(elem, seen, depth + 1)) return true;
            }
            return false;
        }
        if (cls.getClassLoader() != null) return fieldsContainUnverifiedHidden(obj, cls, seen, depth);
        // A JDK object: its fields are closed to reflection, so only what the JDK exposes purely.
        if (obj instanceof java.lang.reflect.ParameterizedType pt) {
            if (containsUnverifiedHidden(pt.getRawType(), seen, depth + 1)
                    || containsUnverifiedHidden(pt.getOwnerType(), seen, depth + 1)) {
                return true;
            }
            for (var arg : pt.getActualTypeArguments()) {
                if (containsUnverifiedHidden(arg, seen, depth + 1)) return true;
            }
            return false;
        }
        if (obj instanceof java.lang.reflect.GenericArrayType gat) {
            return containsUnverifiedHidden(gat.getGenericComponentType(), seen, depth + 1);
        }
        if (obj instanceof java.lang.reflect.WildcardType wt) {
            for (var b : wt.getUpperBounds()) {
                if (containsUnverifiedHidden(b, seen, depth + 1)) return true;
            }
            for (var b : wt.getLowerBounds()) {
                if (containsUnverifiedHidden(b, seen, depth + 1)) return true;
            }
            return false;
        }
        if (obj instanceof java.lang.reflect.TypeVariable<?>) return false;
        boolean container = obj instanceof Iterable<?> || obj instanceof Map<?, ?> || obj instanceof Map.Entry<?, ?>
                || obj instanceof java.util.Optional<?> || obj instanceof java.util.concurrent.atomic.AtomicReference<?>
                || obj instanceof java.lang.ref.Reference<?>;
        if (!container) return false; // a JDK leaf (a Writer, a Path, a UUID, ...) holds no mod object
        if (!PURE_JDK_CONTAINERS.contains(cls.getName())) {
            if (obj instanceof java.util.Optional<?> opt) return containsUnverifiedHidden(opt.orElse(null), seen, depth + 1);
            if (obj instanceof java.util.concurrent.atomic.AtomicReference<?> ref) {
                return containsUnverifiedHidden(ref.get(), seen, depth + 1);
            }
            return true; // a wrapper, view or unknown JDK container: count rather than run its iterator
        }
        if (obj instanceof Map<?, ?> map) {
            for (Map.Entry<?, ?> entry : map.entrySet()) {
                if (containsUnverifiedHidden(entry.getKey(), seen, depth + 1)
                        || containsUnverifiedHidden(entry.getValue(), seen, depth + 1)) {
                    return true;
                }
            }
            return false;
        }
        if (obj instanceof Map.Entry<?, ?> entry) {
            return containsUnverifiedHidden(entry.getKey(), seen, depth + 1)
                    || containsUnverifiedHidden(entry.getValue(), seen, depth + 1);
        }
        for (Object elem : (Iterable<?>) obj) {
            if (containsUnverifiedHidden(elem, seen, depth + 1)) return true;
        }
        return false;
    }

    /**
     * A mod or library object: every instance field, read reflectively (no getter, iterator or
     * {@code toString} of the object runs). A field that will not open counts the call.
     */
    private static boolean fieldsContainUnverifiedHidden(Object obj, Class<?> cls,
            IdentityHashMap<Object, Boolean> seen, int depth) {
        for (Class<?> cur = cls; cur != null && cur != Object.class; cur = cur.getSuperclass()) {
            if (cur.getClassLoader() == null) {
                // A JDK superclass (AbstractList, Thread, ...): its own fields are closed. Only
                // the abstract collection bases hold no instance state a subclass could hide in.
                String n = cur.getName();
                if (n.startsWith("java.util.Abstract") || n.equals("java.lang.Number")
                        || n.equals("java.lang.Record") || n.equals("java.lang.Enum")) {
                    break;
                }
                return true;
            }
            for (Field f : cur.getDeclaredFields()) {
                if (Modifier.isStatic(f.getModifiers()) || f.getType().isPrimitive()) continue;
                if (!f.trySetAccessible()) return true;
                try {
                    if (containsUnverifiedHidden(f.get(obj), seen, depth + 1)) return true;
                } catch (IllegalAccessException closed) {
                    return true;
                }
            }
        }
        return false;
    }

    /** P2-B: bounded, non-executing walk testing whether any argument reaches a shimmed game class. */
    private static boolean argsContainShimmedGameClass(Object[] args, int fromIndex, int receiverIndex) {
        if (args == null) return false;
        IdentityHashMap<Object, Boolean> seen = new IdentityHashMap<>();
        for (int i = fromIndex; i < args.length; i++) {
            Object arg = args[i];
            if (i == receiverIndex && arg != null && !typeCarrier(arg)) {
                if (isShimmedGameClass(arg.getClass())) return true;
                continue;
            }
            if (containsShimmedGameClass(arg, seen, 0)) return true;
        }
        return false;
    }

    private static boolean containsShimmedGameClass(Object obj, IdentityHashMap<Object, Boolean> seen, int depth) {
        if (obj == null) return false;
        if (depth > WALK_MAX_DEPTH || seen.size() > WALK_MAX_OBJECTS) return true;
        if (obj instanceof Class<?> cls) return isShimmedGameClass(cls);
        Class<?> cls = obj.getClass();
        if (isShimmedGameClass(cls)) return true;
        if (obj instanceof String || obj instanceof Number || obj instanceof Boolean
                || obj instanceof Character || cls.isEnum()) {
            return false;
        }
        if (seen.put(obj, Boolean.TRUE) != null) return false;
        if (cls.isArray()) {
            if (cls.getComponentType().isPrimitive()) return false;
            for (Object elem : (Object[]) obj) {
                if (containsShimmedGameClass(elem, seen, depth + 1)) return true;
            }
            return false;
        }
        if (cls.getClassLoader() != null) return fieldsContainShimmedGameClass(obj, cls, seen, depth);
        if (obj instanceof java.lang.reflect.ParameterizedType pt) {
            if (containsShimmedGameClass(pt.getRawType(), seen, depth + 1)
                    || containsShimmedGameClass(pt.getOwnerType(), seen, depth + 1)) {
                return true;
            }
            for (var arg : pt.getActualTypeArguments()) {
                if (containsShimmedGameClass(arg, seen, depth + 1)) return true;
            }
            return false;
        }
        if (obj instanceof java.lang.reflect.GenericArrayType gat) {
            return containsShimmedGameClass(gat.getGenericComponentType(), seen, depth + 1);
        }
        if (obj instanceof java.lang.reflect.WildcardType wt) {
            for (var b : wt.getUpperBounds()) {
                if (containsShimmedGameClass(b, seen, depth + 1)) return true;
            }
            for (var b : wt.getLowerBounds()) {
                if (containsShimmedGameClass(b, seen, depth + 1)) return true;
            }
            return false;
        }
        if (obj instanceof java.lang.reflect.TypeVariable<?>) return false;
        boolean container = obj instanceof Iterable<?> || obj instanceof Map<?, ?> || obj instanceof Map.Entry<?, ?>
                || obj instanceof java.util.Optional<?> || obj instanceof java.util.concurrent.atomic.AtomicReference<?>
                || obj instanceof java.lang.ref.Reference<?>;
        if (!container) return false;
        if (!PURE_JDK_CONTAINERS.contains(cls.getName())) {
            if (obj instanceof java.util.Optional<?> opt) return containsShimmedGameClass(opt.orElse(null), seen, depth + 1);
            if (obj instanceof java.util.concurrent.atomic.AtomicReference<?> ref) {
                return containsShimmedGameClass(ref.get(), seen, depth + 1);
            }
            return true;
        }
        if (obj instanceof Map<?, ?> map) {
            for (Map.Entry<?, ?> entry : map.entrySet()) {
                if (containsShimmedGameClass(entry.getKey(), seen, depth + 1)
                        || containsShimmedGameClass(entry.getValue(), seen, depth + 1)) {
                    return true;
                }
            }
            return false;
        }
        if (obj instanceof Map.Entry<?, ?> entry) {
            return containsShimmedGameClass(entry.getKey(), seen, depth + 1)
                    || containsShimmedGameClass(entry.getValue(), seen, depth + 1);
        }
        for (Object elem : (Iterable<?>) obj) {
            if (containsShimmedGameClass(elem, seen, depth + 1)) return true;
        }
        return false;
    }

    private static boolean fieldsContainShimmedGameClass(Object obj, Class<?> cls,
            IdentityHashMap<Object, Boolean> seen, int depth) {
        for (Class<?> cur = cls; cur != null && cur != Object.class; cur = cur.getSuperclass()) {
            if (cur.getClassLoader() == null) {
                String n = cur.getName();
                if (n.startsWith("java.util.Abstract") || n.equals("java.lang.Number")
                        || n.equals("java.lang.Record") || n.equals("java.lang.Enum")) {
                    break;
                }
                return true;
            }
            for (Field f : cur.getDeclaredFields()) {
                if (Modifier.isStatic(f.getModifiers()) || f.getType().isPrimitive()) continue;
                if (!f.trySetAccessible()) return true;
                try {
                    if (containsShimmedGameClass(f.get(obj), seen, depth + 1)) return true;
                } catch (IllegalAccessException closed) {
                    return true;
                }
            }
        }
        return false;
    }

    private static final class Site {
        final MethodHandles.Lookup lookup;
        final String owner, name, desc;
        final Action plan;
        final boolean isStatic, isVirtual;
        final MethodHandle original, originalArray, slow;
        /** SELECT only: the call as written, shared by every receiver that runs it directly. */
        final MethodHandle selectDirect;
        final Class<?> result;
        final MethodType type, memberType;
        final CallSite callSite;
        private final ClassValue<MethodHandle> targets = new ClassValue<>() {
            @Override protected MethodHandle computeValue(Class<?> receiver) {
                if (plan == Action.SELECT) return select(receiver);
                if (plan == Action.MODEL && gsonFactory(owner, name, desc)) return factoryTarget(receiver);
                if (Policy.trusted(internal(receiver))) {
                    return slow;
                }
                Method method = selected(receiver, name, desc);
                if (method == null || Policy.trusted(internal(method.getDeclaringClass()))) return slow;
                try {
                    MethodHandle target = original != null ? original :
                            lookup.findVirtual(type.parameterType(0), name, memberType).asFixedArity();
                    install(receiver, target);
                    return target.asType(type);
                } catch (ReflectiveOperationException inaccessible) {
                    return slow;
                }
            }
        };
        private final ClassValue<ConcurrentHashMap<Member, MemberRule>> memberRules = new ClassValue<>() {
            @Override protected ConcurrentHashMap<Member, MemberRule> computeValue(Class<?> owner) {
                return new ConcurrentHashMap<>();
            }
        };
        private volatile MemberRule lastMember;
        private int guards;

        Site(MethodHandles.Lookup lookup, String owner, String name, String desc, Action plan,
                int kind, MethodHandle original, MethodType type, MethodType memberType)
                throws ReflectiveOperationException {
            this.lookup = lookup;
            this.owner = owner;
            this.name = name;
            this.desc = desc;
            this.plan = plan;
            this.original = original;
            originalArray = original == null ? null : original.asSpreader(Object[].class, type.parameterCount())
                    .asType(MethodType.methodType(Object.class, Object[].class));
            this.type = type;
            this.memberType = memberType;
            isStatic = kind == 1;
            // A SELECT site always selects per receiver class, even through a final type.
            isVirtual = kind == 0 && (plan == Action.SELECT || !Modifier.isFinal(type.parameterType(0).getModifiers()));
            result = type.returnType();
            slow = Handles.DISPATCH.bindTo(this).asCollector(Object[].class, type.parameterCount()).asType(type);
            // A lookup or unreflect site already has the caller's access-checked handle.
            selectDirect = plan != Action.SELECT ? null : original != null ? original
                    : lookup.findVirtual(type.parameterType(0), name, memberType).asFixedArity().asType(type);
            if (isVirtual) {
                MethodHandle selector = Handles.RECEIVER_TARGET.bindTo(this)
                        .asType(MethodType.methodType(MethodHandle.class, type.parameterType(0)));
                MethodHandle fallback = MethodHandles.foldArguments(MethodHandles.exactInvoker(type), selector);
                if (plan == Action.SELECT) {
                    // Past the exact-class guards (a megamorphic site), a receiver that runs the
                    // call directly still gets one constant, inlinable target; only a receiver
                    // whose selection is a gated JDK method pays for the invoker.
                    MethodHandle test = Handles.RUNS_DIRECT.bindTo(this)
                            .asType(MethodType.methodType(boolean.class, type.parameterType(0)));
                    fallback = MethodHandles.guardWithTest(test, selectDirect, fallback);
                }
                callSite = new java.lang.invoke.MutableCallSite(fallback);
            } else if (plan == Action.GUARD && (owner.equals("java/lang/reflect/Field") && name.equals("get") ||
                    owner.equals("java/lang/reflect/Method") && name.equals("invoke"))) {
                MethodHandle test = Handles.REFLECTION_PASSES.bindTo(this)
                        .asType(MethodType.methodType(boolean.class, type.parameterType(0), Object.class));
                callSite = new ConstantCallSite(MethodHandles.guardWithTest(test, original.asType(type), slow));
            } else if (plan == Action.GUARD && !isStatic && owner.equals("java/lang/Class") && !name.equals("newInstance")
                    && !GameMixins.query(name)) {
                MethodHandle test = Handles.CLASS_REFLECTION_PASSES.bindTo(name)
                        .asType(MethodType.methodType(boolean.class, type.parameterType(0)));
                callSite = new ConstantCallSite(MethodHandles.guardWithTest(test, original.asType(type), slow));
            } else if (plan == Action.GUARD && LibraryPolicy.hiddenOnly(owner, name, desc)
                    && (isStatic || Modifier.isFinal(type.parameterType(0).getModifiers()))) {
                MethodHandle test = MethodHandles.dropArguments(Handles.NO_UNVERIFIED_HIDDEN, 0, type.parameterList());
                MethodHandle direct = original.asType(type);
                for (int i = 0; i < type.parameterCount(); i++) {
                    if (!mayHandLoader(type.parameterType(i))) continue;
                    MethodHandle none = Handles.HANDS_NO_LOADER
                            .asType(MethodType.methodType(boolean.class, type.parameterType(i)));
                    direct = MethodHandles.guardWithTest(MethodHandles.dropArguments(none, 0,
                            type.parameterList().subList(0, i)), direct, slow);
                }
                callSite = new ConstantCallSite(MethodHandles.guardWithTest(test, direct, slow));
            } else {
                callSite = new ConstantCallSite(slow);
            }
        }

        /** Whether a value of this static type can be the mod loader, its class, or an array of either. */
        private static boolean mayHandLoader(Class<?> declared) {
            return declared.isAssignableFrom(ModClassLoader.class) || declared.isAssignableFrom(Class.class)
                    || declared.isArray() && !declared.getComponentType().isPrimitive()
                            && mayHandLoader(DecafNames.element(declared));
        }

        private MethodHandle receiverTarget(Object receiver) {
            if (receiver == null) return nullTarget();
            return targets.get(receiver.getClass());
        }

        private boolean runsDirect(Object receiver) {
            // A null receiver takes the call as written, so the JVM raises its own
            // NullPointerException; it selects nothing first (H6, entityculling's TRansition).
            return receiver == null || targets.get(receiver.getClass()) == selectDirect;
        }

        private volatile MethodHandle nullTarget;

        /** The call as written, for a receiver the plan lets through ({@link GameCommands}). */
        private Object asWritten(Object[] args) throws Throwable {
            return nullTarget().invokeWithArguments(args);
        }

        /**
         * The call as written, for a null receiver: the JVM throws its NullPointerException
         * before it selects a method, so nothing gated runs. A rewritten mod site checks for null
         * itself first ({@code Rewrite.nullGuard}), so this serves the other ways into a site
         * (a method reference's forwarder). A member this lookup cannot reach virtually throws
         * a plain NullPointerException instead, also before anything runs.
         */
        private MethodHandle nullTarget() {
            MethodHandle target = nullTarget;
            if (target != null) return target;
            try {
                target = lookup.findVirtual(type.parameterType(0), name, memberType).asFixedArity().asType(type);
            } catch (ReflectiveOperationException | IllegalArgumentException e) {
                try {
                    MethodHandle thrower = MethodHandles.lookup().findStatic(Boundary.class, "nullReceiver",
                            MethodType.methodType(Object.class));
                    target = MethodHandles.dropArguments(thrower, 0, type.parameterList()).asType(type);
                } catch (ReflectiveOperationException impossible) {
                    throw new AssertionError(impossible);
                }
            }
            nullTarget = target;
            return target;
        }

        /**
         * H7 adversarial round (docs/hotspot/mixin.md, "Dispatch through a mod interface"): the
         * target of a SELECT site for one receiver class. Java selects the method the receiver
         * class inherits; when the JDK declares it, the call gets that member's own policy, as
         * if the mod had called it on the JDK class: a counted {@code Thread.start}, a modelled
         * {@code File.exists}. A mod method, a PASS JDK method and a proxy's handler run
         * directly. Kind 3 builds the per-member site without a second selection.
         */
        private MethodHandle select(Class<?> receiver) {
            // H2 (docs/hotspot/bridge.md, "Placeholders"): a generated placeholder's every
            // method refuses its use with the interpreter's text, so it runs directly. Its class
            // is the runtime's own (decaf/rt/placeholder/): without this, `published` would hand
            // its method the policy of the JDK or library method it implements.
            if (decaf.rt.Placeholder.class.isAssignableFrom(receiver)) {
                install(receiver, selectDirect);
                return selectDirect;
            }
            Method method = java.lang.reflect.Proxy.isProxyClass(receiver) ? null : published(selected(receiver, name, desc));
            String declaring = method == null ? "" : internal(method.getDeclaringClass());
            try {
                MethodHandle target = selectDirect;
                if (Policy.trusted(declaring)) {
                    Action action = memberAction(method);
                    if (action != Action.PASS) {
                        MethodHandle original = action == Action.GUARD ? selectDirect : null;
                        target = new Site(lookup, declaring, name, desc, action, 3, original, type, memberType)
                                .callSite.getTarget();
                    }
                }
                install(receiver, target);
                return target;
            } catch (ReflectiveOperationException e) {
                // The original instruction linked against this same member, so this cannot
                // happen for verified code; never fall back to running it unchecked.
                throw new IncompatibleClassChangeError(owner + "#" + name + desc + ": " + e);
            }
        }

        private synchronized void install(Class<?> receiver, MethodHandle target) {
            if (guards == 4) return;
            var site = (java.lang.invoke.MutableCallSite) callSite;
            MethodHandle test = Handles.EXACT_RECEIVER.bindTo(receiver).asType(MethodType.methodType(boolean.class, type.parameterType(0)));
            site.setTarget(MethodHandles.guardWithTest(test, target.asType(type), site.getTarget()));
            java.lang.invoke.MutableCallSite.syncAll(new java.lang.invoke.MutableCallSite[] {site});
            guards++;
        }

        /** {@code java} reads {@code JDK_JAVA_OPTIONS} and an embedded JVM does not. */
        private static final boolean JDK_JAVA_OPTIONS_SET = System.getenv("JDK_JAVA_OPTIONS") != null;

        /** Whether this is {@code Class.forName} of the bootstrap loader, the one it names null. */
        private boolean bootstrapAsked(Object[] args) {
            return !JDK_JAVA_OPTIONS_SET
                    && owner.equals("java/lang/Class") && name.equals("forName")
                    && desc.equals("(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;")
                    && args[2] == null;
        }

        Object invoke(Object[] args) throws Throwable {
            if (!isStatic && args[0] == null) return nullTarget().invokeWithArguments(args);
            // H2: a counted call's placeholder as the receiver of a gated JDK member is a use,
            // refused as the interpreter refuses an unknown receiver, before any plan runs.
            if (!isStatic && decaf.rt.Placeholders.isPlaceholder(args[0])) {
                throw decaf.rt.Placeholders.used(args[0], owner + "#" + name + desc);
            }
            if (!namesClasses()) return answer(args);
            noteNames(args);
            ModClassLoader mods = lookup.lookupClass().getClassLoader() instanceof ModClassLoader m ? m : null;
            long missesBefore = mods != null ? mods.threadMissingLoads() : 0;
            try {
                return answer(args);
            } catch (ClassNotFoundException | NoClassDefFoundError | TypeNotPresentException failed) {
                // Any loader may have been asked. The declared launch may have the class.
                // A mod's own subclass has a getMessage of its own, which is its code and which
                // the real launch does not call here: only the JDK's types are read.
                if (bootstrapAsked(args)) {
                    // The same loader there, with the same classes: the answer is the launch's.
                } else if (failed instanceof TypeNotPresentException tnp
                        && failed.getClass().getClassLoader() == null && tnp.typeName() != null) {
                    RealLoads.failed(lookup.lookupClass(), tnp.typeName(), missesBefore);
                } else if (failed.getClass().getClassLoader() == null && failed.getMessage() != null) {
                    RealLoads.failed(lookup.lookupClass(), failed.getMessage(), missesBefore);
                } else {
                    RealLoads.unread();
                    if (mods == null || mods.threadMissingLoads() == missesBefore) {
                        Boundary.countInert(owner, name, desc);
                    }
                }
                throw failed;
            }
        }

        private Object answer(Object[] args) throws Throwable {
            // realpack-r16 (AsyncFiles): a deferred nightconfig write handler runs at the first
            // mod call site where this thread holds nothing it could need; `Object.wait()` on its
            // own guard runs it as the real wait would (released, notified), and its own
            // `notify` on that guard, which no thread waits on, has no effect.
            if (plan == Action.GUARD && !isStatic && owner.equals("java/lang/Object") && desc.equals("()V")) {
                if (name.equals("wait") && AsyncFiles.waitOn(args[0])) return null;
                if ((name.equals("notify") || name.equals("notifyAll")) && AsyncFiles.notifyFromHandler(args[0])) {
                    return null;
                }
            }
            if (AsyncFiles.any()) AsyncFiles.drainIfFree();
            // `getResource`, `getProtectionDomain`: beside the loader's class are Decaf's files.
            if (plan == Action.MODEL && !isStatic && args[0] instanceof Class<?> read
                    && RealLoads.loaderShape(name, read)) {
                RealLoads.loaderRead(name);
                // The model itself counts the other.
                if (!name.equals("getProtectionDomain")) countInert(owner, name, desc);
            }
            // Modelled library members still observe their ordinary inline-task and
            // hidden-reader guards, including through a captured handle.
            if (plan == Action.MODEL && (GameGson.model(owner, name, desc) || GameCommands.member(owner, name))) {
                if ((InlineExecutor.inTask() && LibraryPolicy.inlineSensitive(owner, name, desc))
                        || (LibraryPolicy.unverifiedHiddenClassReader(owner, name)
                            && argsContainUnverifiedHidden(args, 0, isStatic ? -1 : 0))) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
                if (PluginCalls.inWindow() && LibraryPolicy.unverifiedHiddenClassReader(owner, name)
                        && argsContainShimmedGameClass(args, 0, isStatic ? -1 : 0)) {
                    countInert(owner, name, desc);
                }
            }
            return switch (plan) {
                case COUNT -> {
                    if (owner.startsWith("java/beans/")) {
                        Object answer = KiwiMetadata.answer(lookup.lookupClass(), isStatic, owner,
                                name, desc, args);
                        if (answer != KiwiMetadata.MISS) yield answer;
                    }
                    Object watch = WatchServices.answer(lookup.lookupClass(), isStatic, owner, name, desc, args);
                    if (watch != WatchServices.MISS) yield watch;
                    if (!isStatic && args[0] instanceof SystemProperties.OverlayProperties table
                            && name.equals("loadFromXML") && desc.equals("(Ljava/io/InputStream;)V")) {
                        table.skippedMutation();
                    }
                    if (isStatic && args.length == 0 && owner.equals(NettyTemp.PLATFORM)
                            && (NettyTemp.exact(lookup.lookupClass().getClassLoader(), name, desc)
                                || NettyTemp.clientExact(lookup.lookupClass().getClassLoader(), name, desc))) {
                        yield NettyTemp.answer(name, desc);
                    }
                    if (isStatic && args.length == 0 && owner.equals(NettyTemp.PLATFORM)
                            && NettyTemp.clientPlatform(lookup.lookupClass().getClassLoader(), name, desc)) {
                        yield NettyTemp.answerClient(name, desc);
                    }
                    if (TempFiles.answers(lookup.lookupClass().getClassLoader(), owner, name, desc, args)) {
                        yield TempFiles.answer(name, desc, args);
                    }
                    // A store into a stand-in stream makes only that file unknown.
                    if (FileStreams.storeIntoStandIn(owner, name, desc, args)) yield FileStreams.store(args);
                    // Rewrite.discardRun consumes the POP (see discardedRunCount).
                    if (result == void.class && memberType.returnType() != void.class
                            && isStatic && Rewrite.explicitRun(owner, name, desc)) {
                        yield discardedRunCount(owner, name, desc, args);
                    }
                    Class<?> answer = result;
                    if (result == void.class && memberType.returnType() != void.class) {
                        answer = memberType.returnType();
                    }
                    // The skipped call may have moved a channel the model still answers.
                    FileChannels.skipped(isStatic, name, desc, args);
                    yield countedWithOperands(owner, name, desc, answer, args);
                }
                case REFUSE -> {
                    if (owner.equals("java/lang/invoke/MethodHandleProxies")) GameMixins.combinator(name, args);
                    if (isStatic && owner.equals(JnaPlatform.OWNER)
                            && JnaPlatform.exact(lookup.lookupClass(), name, desc)) {
                        yield JnaPlatform.answer(name, desc);
                    }
                    FileChannels.skipped(isStatic, name, desc, args);
                    throw Bridge.refuse(owner + "#" + name + desc);
                }
                // H10 in-game round 4: a read of the game command dispatcher's tree is counted;
                // the same call on a mod's own dispatcher or node runs as written.
                case MODEL -> GameCommands.member(owner, name)
                        ? GameCommands.invoke(owner, name, desc, result, args, this::asWritten)
                        : GameGson.model(owner, name, desc)
                        ? GameGson.invoke(owner, args, this::asWritten)
                        : GameMarkers.lookup(owner, name)
                        ? GameMarkers.invoke(lookup.lookupClass().getClassLoader(), owner, name, desc, args)
                        : MojangLogging.modeled(owner, name, desc)
                        ? MojangLogging.getLogger(lookup.lookupClass(), owner, name, desc)
                        : GuavaSinks.modeled(owner, name, desc)
                        ? GuavaSinks.invoke(lookup.lookupClass().getClassLoader(), owner, name, desc, result, args)
                        : CommonsFiles.modeled(owner, name, desc)
                        ? CommonsFiles.invoke(lookup.lookupClass().getClassLoader(), owner, name, desc, result, args)
                        : Models.invoke(lookup.lookupClass().getClassLoader(), owner, name, desc, args);
                case GUARD -> {
                    // A channel among a reflective call's own operands. The call either ran, or
                    // was counted or refused. (A channel it is made on is poisoned.)
                    if (!owner.startsWith("java/lang/reflect/") || !FileChannels.holds(args)) yield guarded(args);
                    long before = sessionSkips();
                    try {
                        yield guarded(args);
                    } finally {
                        if (before < 0 || sessionSkips() != before) FileChannels.lose(args);
                    }
                }
                case PASS, INIT, SELECT -> throw new AssertionError("unclassified sandbox site");
            };
        }

        /** Whether {@link #noteNames} has anything to read here: 0 is not asked yet, 1 no, 2 yes. */
        private byte names;

        private boolean namesClasses() {
            if (names == 0) {
                names = (byte) (name.equals("resolveConstantDesc")
                        || name.equals("fromMethodDescriptorString") && owner.equals("java/lang/invoke/MethodType")
                        || LibraryPolicy.classLookup(owner, name, desc) ? 2 : 1);
            }
            return names == 2;
        }

        /**
         * The classes this call names, before its plan answers, counts or refuses it. Through a
         * parent loader such a call never asks the mod loader, so {@link RealLoads} is told here. It
         * reads strings and JDK values and runs no mod code. {@link GameTouch} only reports.
         */
        private void noteNames(Object[] args) {
            Class<?> caller = lookup.lookupClass();
            String door = owner + "#" + name;
            if (name.equals("fromMethodDescriptorString") && owner.equals("java/lang/invoke/MethodType")) {
                if (args[0] instanceof String descriptor) described(door, caller, descriptor);
            } else if (name.equals("resolveConstantDesc")) {
                String descriptor = isStatic ? null
                        : args[0] instanceof java.lang.constant.ClassDesc cd ? cd.descriptorString()
                        : args[0] instanceof java.lang.constant.MethodTypeDesc md ? md.descriptorString()
                        : args[0] instanceof Enum.EnumDesc<?> ed ? ed.constantType().descriptorString() : null;
                described(door, caller, descriptor);
            } else if (LibraryPolicy.classLookup(owner, name, desc)) {
                // Class.forName, ClassLoader's and Lookup's lookups, Mixin's class provider and the
                // library wrappers: every member that answers a class.
                boolean bulk = LibraryPolicy.bulkClassLookup(owner, name, desc);
                for (int i = isStatic ? 0 : 1; i < args.length; i++) {
                    if (args[i] instanceof String className) {
                        noteName(door, caller, className);
                    } else if (bulk && args[i] != null) {
                        noteNames(door, caller, args[i]);
                    }
                }
            }
        }

        private static void described(String door, Class<?> caller, String descriptor) {
            GameTouch.described(door, caller, descriptor);
            RealLoads.described(caller, descriptor);
        }

        private static void unread() {
            GameTouch.unread();
            RealLoads.unread();
        }

        /** The names in a list, unless reading it could run mod code. */
        private void noteNames(String door, Class<?> caller, Object list) {
            if (!(list instanceof java.util.Collection<?> names)
                    || !PURE_JDK_CONTAINERS.contains(list.getClass().getName())) {
                unread();
                return;
            }
            Object[] copy;
            try {
                copy = names.toArray();
            } catch (RuntimeException changed) {
                // Another thread is writing it. The call itself will meet that too.
                unread();
                return;
            }
            for (Object each : copy) {
                if (each instanceof String className) noteName(door, caller, className);
            }
        }

        private void noteName(String door, Class<?> caller, String className) {
            if (!owner.startsWith("java/")) {
                // As classLookupNameTargetsGameClass: Commons Lang drops whitespace and reads "[]".
                className = className.replaceAll("\\p{javaWhitespace}+", "");
                while (className.endsWith("[]")) className = className.substring(0, className.length() - 2);
            }
            GameTouch.named(door, caller, className);
            RealLoads.named(caller, className);
        }

        private Object guarded(Object[] args) throws Throwable {
            Object receiver = isStatic ? null : args[0];
            if (owner.equals("java/util/Timer") && receiver instanceof java.util.Timer timer)
                return ModThreads.timerCall(timer, name, originalArray, args);
            if (owner.equals("java/lang/Thread") && receiver instanceof Thread t) {
                if (name.equals("start")) return ModThreads.start(t, originalArray, args);
                if (name.equals("join")) {
                    if (args.length != 1) ModThreads.countThreadProtocol(owner, name, desc);
                    Object value = (Object) originalArray.invokeExact(args);
                    if (args.length == 1) ModThreads.joined(t);
                    return value;
                }
                if (name.equals("isAlive") || name.equals("getState"))
                    ModThreads.pollThread(t, name, desc);
                else ModThreads.requireOwned(t);
                return (Object) originalArray.invokeExact(args);
            }
            if (owner.equals("java/util/concurrent/locks/LockSupport")) {
                if (args[0] != null) ModThreads.requireOwned((Thread) args[0]);
                return (Object) originalArray.invokeExact(args);
            }
            // A guarded Object.getClass must still go through the stand-in mapping below.
            if ((owner.equals("java/lang/Object")
                    && (name.equals("wait") || name.equals("notify") || name.equals("notifyAll")))
                    || owner.equals("java/util/concurrent/TimeUnit")
                    || owner.equals("java/util/concurrent/CountDownLatch")) {
                if (name.startsWith("timed") || ((name.equals("await") || name.equals("wait")) && args.length > 1))
                    ModThreads.countThreadProtocol(owner, name, desc);
                return (Object) originalArray.invokeExact(args);
            }
            if (owner.equals("java/util/concurrent/ConcurrentHashMap")) {
                if ((long) args[1] != Long.MAX_VALUE) return counted(owner, name, desc, result);
                return (Object) originalArray.invokeExact(args);
            }
            if (owner.equals("java/util/concurrent/CompletableFuture")
                    || owner.equals("java/util/concurrent/CompletionStage")
                    || (receiver instanceof java.util.concurrent.Future<?> && owner.endsWith("Future"))
                    || owner.equals("java/util/concurrent/FutureTask")) {
                // Both ForkJoinTask.get overloads are final. A Future view cannot
                // turn those counted calls into waits on an untracked task.
                if (name.equals("get") && receiver instanceof java.util.concurrent.ForkJoinTask<?>)
                    return counted("java/util/concurrent/ForkJoinTask", name, desc, result);
                return ModThreads.futureCall(owner, name, desc, result, originalArray, args);
            }
            if (owner.equals("java/util/concurrent/ThreadFactory") && name.equals("newThread")
                    && desc.equals("(Ljava/lang/Runnable;)Ljava/lang/Thread;")
                    && ModThreads.defaultFactory(receiver))
                return ModThreads.defaultFactoryThread((ThreadFactory) receiver, (Runnable) args[1]);
            if (receiver instanceof java.util.concurrent.ExecutorService pool && ModThreads.supervised(pool)) {
                switch (name) {
                    case "getThreadFactory": return ModThreads.unwrapFactory(((ThreadPoolExecutor) pool).getThreadFactory());
                    case "setThreadFactory":
                        ModThreads.setFactory((ThreadPoolExecutor) pool, (ThreadFactory) args[1]);
                        return null;
                    case "schedule", "scheduleAtFixedRate", "scheduleWithFixedDelay":
                        return ModThreads.schedule((java.util.concurrent.ScheduledExecutorService) pool, name, desc, args);
                    case "setExecuteExistingDelayedTasksAfterShutdownPolicy",
                            "getExecuteExistingDelayedTasksAfterShutdownPolicy",
                            "setContinueExistingPeriodicTasksAfterShutdownPolicy",
                            "getContinueExistingPeriodicTasksAfterShutdownPolicy",
                            "setRemoveOnCancelPolicy", "getRemoveOnCancelPolicy": break;
                    case "submit": return ModThreads.submit(pool, desc, args);
                    case "execute": ModThreads.execute(pool, (Runnable) args[1]); return null;
                    case "awaitTermination": ModThreads.countThreadProtocol(owner, name, desc); break;
                    case "shutdown", "isShutdown", "isTerminated", "getCorePoolSize": break;
                    default: return counted(owner, name, desc, result);
                }
                return (Object) originalArray.invokeExact(args);
            }
            // A simulated pool task has neither the caller's monitor ownership
            // nor access to its thread-local map. Do not even run initialValue.
            if (InlineExecutor.inTask()) {
                if (Policy.inlineIdentity(owner, name) || LibraryPolicy.inlineSensitive(owner, name, desc)) {
                    return counted(owner, name, desc, result);
                }
            } else if (Policy.inlineIdentity(owner, name) || LibraryPolicy.inlineOnly(owner, name, desc)) {
                return (Object) originalArray.invokeExact(args);
            }
            if (receiver instanceof AccessibleObject && receiver instanceof Member member) {
                if (name.equals("setAccessible") || name.equals("trySetAccessible")) {
                    if (name.equals("trySetAccessible") || Boolean.TRUE.equals(args[1])) {
                        // Public Object methods are already accessible in every module.
                        // Only change this Method's override flag. Invocation and
                        // handle acquisition keep their own member checks.
                        boolean publicObject = member instanceof Method method
                                && method.getDeclaringClass() == Object.class
                                && Modifier.isPublic(method.getModifiers());
                        if (!publicObject && !realMixinAccessibleMember(member) && !publicKeyConstructor(member)
                                && !decaf.rt.fabric.LoaderStorage.answers(member)) {
                            requireLocal(member.getDeclaringClass());
                        }
                    }
                } else if (args.length > 1 && FileStreams.standIn(args[1])) {
                    // H6 review round 2: reflection on a stand-in stream would see the
                    // stand-in's own class and members. Counted. Review round 3: the call may
                    // have written through the stream, so the stream is poisoned (every later
                    // call counted) and its file's contents are unknown.
                    FileStreams.poison(args[1]);
                    return counted(owner, name, desc, result);
                } else {
                    Object target = args.length > 1 ? args[1] : null;
                    if (GameMixins.reflective(member)) GameMixins.conversions(member, name, args);
                    if (name.equals("invoke") && member.getDeclaringClass() == Class.class
                            && GameMixins.query(member.getName()) && target instanceof Class<?> cls) {
                        // Use the checked snapshot even if a caller mutates the supplied array.
                        Object[] supplied = args[2] instanceof Object[] a ? a.clone() : null;
                        args[2] = supplied;
                        GameMixins.observe(member.getName(), cls, supplied != null && supplied.length == 1 ? supplied[0] : null);
                    }
                    if ((name.equals("get") || name.equals("newInstance"))
                            && decaf.rt.fabric.LoaderStorage.answers(member)) {
                        // The driver runs what is added to the storage on the dispatch thread.
                        if (!ModThreads.onDispatch()) throw Bridge.refuse(memberKey(member));
                        if (member instanceof Constructor<?> entry) {
                            return decaf.rt.fabric.LoaderStorage.construct(entry, (Object[]) args[1]);
                        }
                        // The shim's own field holds nothing. The read is for the JDK's checks.
                        Object ignored = (Object) originalArray.invokeExact(args);
                        return decaf.rt.fabric.LoaderStorage.read((Field) member, target);
                    }
                    var decision = reflectionRule(member).decision(target);
                    if (decision.denied && name.equals("get") && member instanceof Field field
                            && !InlineExecutor.inTask()) {
                        MethodHandle getter = shimConstantGetter(field);
                        if (getter != null) return shimConstant(field, getter);
                    }
                    if (decision.denied) throw Bridge.refuse(memberKey(decision.member));
                    if (name.equals("invoke") && decision.action == Action.MODEL
                            && decision.member instanceof Method method && sourceLookup(method.getDeclaringClass(),
                                    method.getName(), descriptor(method))) {
                        // Snapshot the array once. Only valid public calls can be
                        // answered here. Let Method.invoke diagnose invalid shapes.
                        Object[] supplied = args[2] == null ? new Object[0] : ((Object[]) args[2]).clone();
                        if (!method.getDeclaringClass().isInstance(target)
                                || supplied.length != method.getParameterCount()
                                || (supplied.length == 1 && supplied[0] != null && !(supplied[0] instanceof String))) {
                            args[2] = supplied;
                            return (Object) originalArray.invokeExact(args);
                        }
                        try {
                            return Models.invoke(lookup.lookupClass().getClassLoader(),
                                    internal(method.getDeclaringClass()), method.getName(), descriptor(method),
                                    supplied.length == 0 ? new Object[]{target} : new Object[]{target, supplied[0]});
                        } catch (Throwable failure) {
                            throw new java.lang.reflect.InvocationTargetException(failure);
                        }
                    }
                    if (decision.action == Action.MODEL && member instanceof Field field
                            && MixinNodes.models(field.getDeclaringClass(), field.getName())) {
                        // The raw setter never runs. Validate the live copy even on a cached site.
                        if (!MixinNodes.publish(lookup.lookupClass().getClassLoader(), field, target, args[2])) {
                            throw Bridge.refuse(memberKey(field));
                        }
                        return null;
                    }
                    if (decision.action == Action.INIT && member instanceof Constructor<?> ctor
                            && GameGson.made(internal(ctor.getDeclaringClass()), "<init>", descriptor(ctor))) {
                        if (InlineExecutor.inTask()) return counted(owner, name, desc, result);
                        Object gson = (Object) originalArray.invokeExact(args);
                        madeGson(gson);
                        return gson;
                    }
                    if (decision.action == Action.MODEL && decision.member instanceof Method selected
                            && GameGson.model(internal(selected.getDeclaringClass()),
                                    selected.getName(), descriptor(selected))) {
                        return invokeGson(selected, args);
                    }
                    // Its logger is named for its caller, which through reflection is this class here.
                    if (name.equals("invoke") && member instanceof Method factory && namesLoggerForCaller(factory)) {
                        countInert(internal(factory.getDeclaringClass()), factory.getName(), descriptor(factory));
                    }
                    if (decision.action == Action.MODEL && name.equals("invoke")
                            && decision.member instanceof Method selected
                            && GameCommands.registers(internal(selected.getDeclaringClass()), selected.getName())) {
                        if (InlineExecutor.inTask() && LibraryPolicy.inlineSensitive(
                                internal(selected.getDeclaringClass()), selected.getName(), descriptor(selected))) {
                            return counted(owner, name, desc, result);
                        }
                        GameCommands.requireOpen(target);
                        return (Object) originalArray.invokeExact(args);
                    }
                    if (decision.action == Action.MODEL && member.getDeclaringClass() == java.util.Objects.class
                            && member.getName().equals("toIdentityString") && name.equals("invoke")) {
                        // Read the caller's argument once. Leave invalid arity and null handling
                        // (including InvocationTargetException) to Method.invoke itself.
                        if (args[2] instanceof Object[] supplied && supplied.length == 1) {
                            Object value = supplied[0];
                            if (value != null) return Models.identityString(value);
                            args[2] = new Object[] {null};
                        }
                        return (Object) originalArray.invokeExact(args);
                    }
                    if (!decision.passes(target)) {
                        if (name.equals("invoke") && member.getDeclaringClass() == java.util.Properties.class
                                && member.getName().equals("loadFromXML")
                                && target instanceof SystemProperties.OverlayProperties table) {
                            table.skippedMutation();
                        }
                        // A reflection reader can also be a class lookup or use caller thread
                        // state. Argument checks alone do not cover either observation.
                        if (decision.action == Action.GUARD && decision.member instanceof Method selected) {
                            String type = internal(selected.getDeclaringClass());
                            if (LibraryPolicy.library(type)
                                    && (LibraryPolicy.classLookup(type, selected.getName(), descriptor(selected))
                                        || (InlineExecutor.inTask() && LibraryPolicy.inlineSensitive(
                                                type, selected.getName(), descriptor(selected))))) {
                                return counted(owner, name, desc, result);
                            }
                        }
                        if (decision.action == Action.GUARD
                                && LibraryPolicy.unverifiedHiddenClassReader(
                                        internal(member.getDeclaringClass()), member.getName())) {
                            if (argsContainUnverifiedHidden(args, 1, 1)) {
                                return counted(owner, name, desc, result);
                            }
                            if (handsLoader(args, false)) {
                                RealLoads.loaderHanded(internal(member.getDeclaringClass()), member.getName());
                                countInert(internal(member.getDeclaringClass()), member.getName(), descriptor(member));
                            }
                            if (PluginCalls.inWindow() && argsContainShimmedGameClass(args, 1, 1)) {
                                countInert(internal(member.getDeclaringClass()), member.getName(),
                                        descriptor(member));
                            }
                        } else if (decision.action == Action.GUARD
                                && LibraryPolicy.stackTraceReader(
                                        internal(member.getDeclaringClass()), member.getName())) {
                            // Method.invoke(target, Object... arguments) keeps the reader's
                            // arguments in a single array. The static target is ignored.
                            if (args.length > 2 && args[2] instanceof Object[] actual
                                    && traceReaderCounts(member.getName(), actual, 0)) {
                                return counted(owner, name, desc, result);
                            }
                        } else if (decision.action == Action.GUARD
                                && StackWalker.StackFrame.class.isAssignableFrom(member.getDeclaringClass())
                                && member.getName().equals("getByteCodeIndex")) {
                            // Method.invoke checks access to the package-private JDK frame
                            // classes before calling the accessor. Through the public interface
                            // it wraps the class-only UnsupportedOperationException. Discard a
                            // successful index, which can describe the rewritten method.
                            Object ignored = (Object) originalArray.invokeExact(args);
                            return counted(owner, name, desc, result);
                        } else if (decision.action == Action.GUARD
                                && Throwable.class.isAssignableFrom(member.getDeclaringClass())
                                && (member.getName().equals("getStackTrace")
                                        || member.getName().equals("printStackTrace"))) {
                            Object targetObj = args.length > 1 ? args[1] : null;
                            if (member.getName().equals("printStackTrace")) {
                                if (targetObj instanceof Throwable t && (printedTraceCounts(t)
                                        || (args.length > 2 && args[2] instanceof Object[] actual
                                            && actual.length == 1 && unknownPrinter(actual[0])))) {
                                    return counted(owner, name, desc, result);
                                }
                            } else if (targetObj instanceof Throwable t && hasDecafRuntimeFrame(t.getStackTrace())) {
                                // Only the JDK's getStackTrace() reaches here: the rule selects by
                                // the receiver's class, so a mod override is the mod's own method
                                // and passes. Calling it runs no mod code.
                                return counted(owner, name, desc, result);
                            }
                        } else if (decision.action == Action.GUARD
                                && member.getDeclaringClass() == Class.class
                                && member instanceof Method selected && !Modifier.isStatic(selected.getModifiers())
                                && target instanceof Class<?> cls
                                && !classReflectionDenied(selected.getName(), cls)
                                && !classReflectionPasses(selected.getName(), cls)) {
                            String read = selected.getName();
                            if (RealLoads.loaderShape(read, cls)) RealLoads.loaderRead(read);
                            if (RealLoads.loaderShape(read, cls) || classReflectionPluginGameShape(read, cls)) {
                                countInert("java/lang/Class", read, descriptor(selected));
                            }
                            if (RealLoads.proxyModule(read, cls)) {
                                RealLoads.proxyRead(read);
                                countInert("java/lang/Class", read, descriptor(selected));
                            }
                            Object answer = RealLoads.knotAnswer(read, cls);
                            if (answer != null) return answer;
                        } else if (decision.action == Action.GUARD && member instanceof Method selected
                                && Policy.loaderState(internal(member.getDeclaringClass()), member.getName())) {
                            if (RealLoads.loaderState(member.getName(), target)) {
                                RealLoads.loaderStateRead(internal(member.getDeclaringClass()), member.getName());
                                countInert(internal(member.getDeclaringClass()), member.getName(), descriptor(selected));
                            }
                        } else {
                            // A counted reflective call may be any member: it sets the epoch
                            // (review round 5: reflection is on no allow-list).
                            return counted(owner, name, desc, result);
                        }
                    }
                    if (formatMember(decision.member)) return invokeFormatter((Method) decision.member, args);
                }
            } else if (isStatic && owner.startsWith("java/lang/reflect/") && name.equals("setAccessible")) {
                if (Boolean.TRUE.equals(args[1])) {
                    for (AccessibleObject target : (AccessibleObject[]) args[0]) {
                        Member member = (Member) target;
                        if (!realMixinAccessibleMember(member)) requireLocal(member.getDeclaringClass());
                    }
                }
            } else if (receiver instanceof MethodHandles.Lookup lk && name.equals("lookupClass")) {
                Class<?> seen = lk.lookupClass();
                return ownLookupClass(seen) ? seen : counted(owner, name, desc, result);
            } else if (receiver instanceof MethodHandles.Lookup lk) {
                boolean mixinLookup = internal(DecafNames.element(lk.lookupClass())).startsWith("org/spongepowered/asm/mixin/");
                // Re-review 2 B3: `findClass` resolves a name in the lookup class's loader, where
                // Decaf's runtime is parent-first: by any spelling, refused.
                if (name.equals("findClass") && args[1] instanceof String className) {
                    if (DecafNames.unsupportedLookup(className)) {
                        throw Bridge.refuse(owner + "#" + name + desc + " " + className);
                    }
                    if (PluginCalls.inWindow()
                            && gameClassLookup(lookup.lookupClass().getClassLoader(), className)) {
                        countInert(owner, name, desc);
                    }
                }
                // R4 P2-1: route Class GameMixins.query handles (including getInterfaces,
                // getGenericInterfaces, getAnnotatedInterfaces) through Site (Action.GUARD) so
                // GameMixins.observe, classReflectionDenied, and classReflectionPluginGameShape
                // all execute on every invocation.
                if (!mixinLookup && name.equals("unreflect") && args[1] instanceof Method method
                        && method.getDeclaringClass() == Class.class && GameMixins.query(method.getName())) {
                    return guardedHandle(lk, args, Class.class, method.getName(),
                            descriptor(method), false, Action.GUARD);
                }
                if (!mixinLookup && args.length > 2 && args[2] instanceof String query && GameMixins.query(query)
                        && name.equals("findVirtual") && args[1] == Class.class) {
                    String mtDesc = args.length > 3 && args[3] instanceof MethodType mt
                            ? mt.toMethodDescriptorString() : "";
                    return guardedHandle(lk, args, Class.class, query, mtDesc, false, Action.GUARD);
                }
                if (!mixinLookup && args.length > 2 && args[2] instanceof String query && GameMixins.query(query)
                        && name.equals("bind") && args[1] instanceof Class<?>) {
                    MethodHandle bound = (MethodHandle) (Object) originalArray.invokeExact(args);
                    MethodHandle virtual = MethodHandles.dropArguments(bound, 0, Class.class);
                    Site site = new Site(lk, "java/lang/Class", query, bound.type().toMethodDescriptorString(),
                            Action.GUARD, 0, virtual, virtual.type(), bound.type());
                    return site.callSite.dynamicInvoker().bindTo(args[1]);
                }
                if (args[1] instanceof Member target) {
                    // Review round 3: `unreflect(Object.class.getMethod("getClass"))` is the
                    // handle `findVirtual` counts below: it would see a stand-in's own class.
                    if (target instanceof Method method && method.getName().equals("getClass")
                            && method.getParameterCount() == 0) {
                        return counted(owner, name, desc, result);
                    }
                    if (mixinLookup || internal(target.getDeclaringClass()).startsWith("org/spongepowered/asm/mixin/")) {
                        if (!realMixinUnreflectAllowed(name, target)) {
                            throw Bridge.refuse(memberKey(target));
                        }
                        if (name.equals("unreflectGetter")
                                && MixinNodes.models(target.getDeclaringClass(), target.getName())) {
                            return MixinNodes.getter((MethodHandle) (Object) originalArray.invokeExact(args));
                        }
                    } else if (memberAction(target) != Action.PASS && !GameCommands.ownRegister(name,
                            target.getDeclaringClass(), target.getName(), null) || shim(target.getDeclaringClass())) {
                        if (name.equals("unreflect") && target instanceof Method method
                                && (sourceLookup(method.getDeclaringClass(), method.getName(), descriptor(method))
                                    || conditionalLibraryMethod(method.getDeclaringClass(), method.getName(), descriptor(method)))) {
                            return guardedHandle(lk, args, method.getDeclaringClass(), method.getName(),
                                    descriptor(method), Modifier.isStatic(method.getModifiers()), memberAction(method));
                        }
                        throw Bridge.refuse(memberKey(target));
                    } else if (name.equals("unreflect") && target instanceof Method method
                            && !Modifier.isStatic(method.getModifiers())
                            && selectsInterface(method.getDeclaringClass(), method.getName(), descriptor(method))) {
                        return guardedHandle(lk, args, method.getDeclaringClass(), method.getName(),
                                descriptor(method), false, Action.SELECT);
                    }
                } else {
                    Class<?> target = args[1] instanceof Class<?> cls ? cls : args[1].getClass();
                    String member = name.equals("findConstructor") ? "<init>" :
                            args.length > 2 && args[2] instanceof String text ? text : "";
                    String type = "";
                    for (Object arg : args) {
                        if (arg instanceof MethodType mt) type = mt.toMethodDescriptorString();
                    }
                    // bind takes a receiver, even when that receiver is itself a Class.
                    if (name.equals("bind") && !mixinLookup && args[1] instanceof Class<?>
                            && sourceLookup(Class.class, member, type)) {
                        MethodHandle bound = (MethodHandle) (Object) originalArray.invokeExact(args);
                        MethodHandle virtual = MethodHandles.dropArguments(bound, 0, Class.class);
                        Site site = new Site(lk, "java/lang/Class", member, type, Action.MODEL, 0,
                                virtual, virtual.type(), bound.type());
                        return site.callSite.dynamicInvoker().bindTo(args[1]);
                    }
                    // H6 review round 2: a handle to `getClass` would see a stand-in stream's
                    // own class. Counted, like the reflective call.
                    if (member.equals("getClass") && type.equals("()Ljava/lang/Class;")) {
                        return counted(owner, name, desc, result);
                    }
                    // M1 (calls-r1 review): a Lookup obtained via privateLookupIn on one of the
                    // four real sponge-mixin classes may perform ONLY the exact allow-listed
                    // findGetter/findSetter/findVirtual operations — never in/bind/accessClass/
                    // findClass/findVarHandle or any non-listed member.
                    if (mixinLookup) {
                        if (!realMixinLookupAllowed(name, target, member, type, args)) {
                            throw Bridge.refuse(member.isEmpty()
                                    ? owner + "#" + name + desc
                                    : internal(target) + "#" + member + type);
                        }
                    } else if (internal(DecafNames.element(target)).startsWith("org/spongepowered/asm/mixin/")) {
                        boolean allowed = realMixinLookupAllowed(name, target, member, type, args)
                                || ((name.equals("findVirtual") || name.equals("findStatic"))
                                        && action(target, member, type) == Action.PASS && !shim(target));
                        if (!allowed) {
                            throw Bridge.refuse(member.isEmpty()
                                    ? owner + "#" + name + desc
                                    : internal(target) + "#" + member + type);
                        }
                    } else if (action(target, member, type) != Action.PASS
                            && !GameCommands.ownRegister(name, target, member, args[1]) || shim(target)) {
                        if ((name.equals("findVirtual") || name.equals("findStatic"))
                                && (name.equals("findVirtual") && sourceLookup(target, member, type)
                                    || conditionalLibraryMethod(target, member, type))) {
                            return guardedHandle(lk, args, target, member, type, name.equals("findStatic"), action(target, member, type));
                        }
                        // realpack-r10 (F1): a handle to a JDK member that does not pass is refused,
                        // like every other lookup here. `findVirtual` and `findStatic` used to throw
                        // `NoSuchMethodException` (the interpreter's answer for `Runtime#exec`), which
                        // real Java never throws for a member that exists: a mod that caught it ran
                        // on a wrong answer.
                        throw Bridge.refuse(internal(target) + "#" + member + type);
                    } else if (name.equals("findVirtual") && selectsInterface(target, member, type)) {
                        return guardedHandle(lk, args, target, member, type, false, Action.SELECT);
                    } else if ((name.equals("findStaticGetter") || name.equals("findStaticVarHandle")
                            || name.equals("findStaticSetter")) && args[3] instanceof Class<?> fieldType
                            && LibraryPolicy.possibleInheritedField(member, fieldType.descriptorString())) {
                        // Check before VarHandle acquisition, which can initialize the class.
                        var getter = lk.findStaticGetter(target, member, fieldType);
                        String declaring = internal(lk.revealDirect(getter).getDeclaringClass());
                        String desc = fieldType.descriptorString();
                        if (LibraryPolicy.countedStaticField(declaring, member, desc)) {
                            throw Bridge.refuse(declaring + "#" + member + desc);
                        }
                    }
                    if (name.equals("findGetter") && MixinNodes.models(target, member)) {
                        return MixinNodes.getter((MethodHandle) (Object) originalArray.invokeExact(args));
                    }
                }
            } else if (isStatic && owner.equals("java/lang/reflect/Array") && name.equals("newInstance")) {
                GameMixins.requireWoven((Class<?>) args[0], name);
            } else if (isStatic && owner.equals("java/util/Arrays")) {
                GameMixins.requireWoven((Class<?>) args[args.length - 1], name);
            } else if (isStatic && owner.equals("java/lang/reflect/Array") && name.equals("set")) {
                if (args[0] instanceof Object[] array && (int) args[1] >= 0 && (int) args[1] < array.length)
                    GameMixins.check(array.getClass().componentType(), args[2]);
            } else if (isStatic && owner.equals("java/lang/reflect/Proxy") && name.equals("getInvocationHandler")) {
                // hotspot-calls-r3 (docs/hotspot/sandbox.md, "Proxy#getInvocationHandler"):
                // return the exact InvocationHandler identity for proxies whose handler belongs to
                // the caller's ModClassLoader (mod and bundled-library proxies such as dazzleconf);
                // refuse Decaf runtime/stand-in proxies (e.g. ParallelStreams) and shim handlers;
                // count JDK/parent-library proxies (e.g. AnnotationInvocationHandler). Placeholders
                // refuse as unknown value used rather than throwing IllegalArgumentException.
                Object proxy = args[0];
                if (decaf.rt.Placeholders.isPlaceholder(proxy)) {
                    decaf.rt.Placeholders.check(proxy, owner + "#" + name + desc);
                }
                if (proxy != null && java.lang.reflect.Proxy.isProxyClass(proxy.getClass())) {
                    java.lang.reflect.InvocationHandler handler =
                            java.lang.reflect.Proxy.getInvocationHandler(proxy);
                    if (handler != null) {
                        Class<?> handlerType = handler.getClass();
                        if (handlerType.getName().startsWith("decaf.rt.") || shim(handlerType)) {
                            throw Bridge.refuse(owner + "#" + name + desc);
                        }
                        if (handlerType.getClassLoader() != lookup.lookupClass().getClassLoader()) {
                            return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                        }
                    }
                    return handler;
                }
            } else if (isStatic && owner.equals("java/lang/invoke/LambdaMetafactory")) {
                if (!localLambda(args)) throw Bridge.refuse(owner + "#" + name + desc);
            } else if (isStatic && owner.equals("java/lang/invoke/MethodHandles") && name.equals("privateLookupIn")) {
                Class<?> target = (Class<?>) args[0];
                if (!isRealMixinLookupTarget(target)) requireLocal(target);
            } else if (owner.equals("java/lang/invoke/MethodHandles") || owner.equals("java/lang/invoke/MethodHandle")) {
                GameMixins.combinator(name, args);
            } else if (receiver instanceof Module module && name.equals("addReads")) {
                // docs/hotspot/sandbox.md ("Reflection and module reads"): only the caller's own
                // mod-loader unnamed module (matches Fabric Knot's single unnamed module, where
                // JDK 25 Module#addReads is a pure no-op after requireNonNull(other)). Named
                // modules and Decaf's parent unnamed module (shims, stand-ins, decaf.rt) stay
                // refused as either receiver or target.
                if (module.isNamed() || module.getClassLoader() != lookup.lookupClass().getClassLoader()) {
                    throw Bridge.refuse(owner + "#" + name + desc);
                }
                if (args[1] instanceof Module other && other != module && !other.isNamed()) {
                    throw Bridge.refuse(owner + "#" + name + desc);
                }
            } else if (Policy.classLoaderLookup(owner, name)) {
                // Re-review 2 B3: every loader a mod reaches delegates `decaf.` names to Decaf's
                // runtime (parent-first, FabricClassLoader), arrays through their element. Knot
                // has no such class. Any name argument counts (`findClass(module, name)`).
                for (int i = isStatic ? 0 : 1; i < args.length; i++) {
                    if (args[i] instanceof String className) {
                        if (DecafNames.unsupportedLookup(className)) {
                            throw Bridge.refuse(owner + "#" + name + desc + " " + className);
                        }
                        // P2-3: count a plugin looking up a game class answered from a shim or absent.
                        if (PluginCalls.inWindow()
                                && gameClassLookup(lookup.lookupClass().getClassLoader(), className)) {
                            countInert(owner, name, desc);
                        }
                    }
                }
            } else if (owner.equals("java/lang/invoke/MethodType")) {
                if (args[0] instanceof String descriptor) {
                    if (DecafNames.unsupportedDescriptor(descriptor)) {
                        throw Bridge.refuse(owner + "#" + name + desc + " " + descriptor);
                    }
                    if (PluginCalls.inWindow()
                            && descriptorGameClassLookup(lookup.lookupClass().getClassLoader(), descriptor)) {
                        countInert(owner, name, desc);
                    }
                }
            } else if (name.equals("resolveConstantDesc")
                    && (owner.startsWith("java/lang/constant/") || owner.equals("java/lang/Enum$EnumDesc"))) {
                // A class, method type, or enum descriptor resolves every class it names; the other
                // constant descriptors' owners are refused (Policy), so one reached through
                // `ConstantDesc` is too.
                String descriptor = receiver instanceof java.lang.constant.ClassDesc cd ? cd.descriptorString()
                        : receiver instanceof java.lang.constant.MethodTypeDesc md ? md.descriptorString()
                        : receiver instanceof Enum.EnumDesc<?> ed ? ed.constantType().descriptorString() : null;
                if (descriptor == null && receiver instanceof java.lang.constant.ConstantDesc
                        && !(receiver instanceof String || receiver instanceof Number)) {
                    throw Bridge.refuse(owner + "#" + name + desc);
                }
                if (descriptor != null) {
                    if (DecafNames.unsupportedDescriptor(descriptor)) {
                        throw Bridge.refuse(owner + "#" + name + desc + " " + descriptor);
                    }
                    if (PluginCalls.inWindow()
                            && descriptorGameClassLookup(lookup.lookupClass().getClassLoader(), descriptor)) {
                        countInert(owner, name, desc);
                    }
                }
            } else if (receiver instanceof Class<?> target && name.equals("newInstance")) {
                if (action(target, "<init>", "()V") != Action.PASS || shim(target)) {
                    throw Bridge.refuse(internal(target) + "#<init>()V");
                }
            } else if (receiver instanceof Class<?> target) {
                if (GameMixins.query(name)) GameMixins.observe(name, target, args.length > 1 ? args[1] : null);
                if (classReflectionDenied(name, target)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
                if (RealLoads.loaderShape(name, target)) {
                    RealLoads.loaderRead(name);
                    countInert(owner, name, desc);
                } else if (classReflectionPluginGameShape(name, target)) {
                    countInert(owner, name, desc);
                }
                if (RealLoads.proxyModule(name, target)) {
                    RealLoads.proxyRead(name);
                    countInert(owner, name, desc);
                }
                Object answer = RealLoads.knotAnswer(name, target);
                if (answer != null) return answer;
            } else if (Policy.loaderState(owner, name)) {
                if (RealLoads.loaderState(name, receiver)) {
                    RealLoads.loaderStateRead(owner, name);
                    countInert(owner, name, desc);
                }
            } else if (owner.startsWith("java/util/logging/")) {
                // realpack-r6 NB1 (JulErrors): a handler still holding the JDK's ErrorManager
                // (a mod subclass's constructor window) is refused; `addHandler` checks its argument.
                JulErrors.require(owner.equals("java/util/logging/Logger") ? args[1] : receiver,
                        owner + "#" + name + desc);
            } else if (owner.equals("java/nio/charset/Charset")) {
                if (isStatic && name.equals("forName")) {
                    String charsetName = (String) args[0];
                    if (charsetName == null) {
                        // JDK 25 Charset.lookup(null) throws IAE for both forName(String) and
                        // forName(String, Charset) (the 2-arg overload catches only IllegalCharsetNameException).
                        throw new IllegalArgumentException("Null charset name");
                    }
                    if (!isLegalCharsetName(charsetName)) {
                        // calls-r3 review m1: JDK 25 Charset.checkName rejects empty and non-ASCII
                        // or illegal names (e.g. "UnicodeBigUnmar\u212aed" with Kelvin sign) before
                        // any CharsetProvider lookup. 1-arg throws IllegalCharsetNameException;
                        // 2-arg catches it and returns the fallback.
                        if (args.length == 2) return args[1];
                        throw new java.nio.charset.IllegalCharsetNameException(charsetName);
                    }
                    java.nio.charset.Charset standard = standardCharset(charsetName);
                    if (standard != null) return standard;
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
                // realpack-r14 (Policy's `encode(CharBuffer)`): only a charset the JDK defines
                // (the boot loader's class) answers. A backstop: a mod subclass's constructor
                // (`Charset#<init>`) is refused, but were one to get here its encoder would be
                // the mod's, and it is counted, as the COUNT plan it had before.
                if (!(receiver instanceof java.nio.charset.Charset charset)
                        || charset.getClass().getClassLoader() != null) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals(FileChannels.OWNER)) {
                // realpack-r19: only the channel the modelled `open` answered (`FileChannels`).
                return FileChannels.guarded(receiver, name, desc, args, result);
            } else if (owner.equals("java/nio/channels/Channels")) {
                return FileChannels.channels(name, desc, args, result);
            } else if (owner.equals(AsyncFiles.OWNER)) {
                // realpack-r16: only the channel the modelled `open` answered (`AsyncFiles`).
                return AsyncFiles.guarded(receiver, name, desc, args, result);
            } else if (owner.equals("java/nio/charset/CharsetDecoder")) {
                // Only a JDK-defined CharsetDecoder (boot loader) runs; a mod subclass is refused
                // at `<init>` and counted here as a backstop.
                if (!(receiver instanceof java.nio.charset.CharsetDecoder decoder)
                        || decoder.getClass().getClassLoader() != null) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals("java/nio/file/FileSystem")) {
                // realpack-r7: only a jar root's file system answers (`JarRoots`); any other's
                // member is counted, as the COUNT plan it had before.
                if (!JarRoots.ownsFileSystem(receiver)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals("java/nio/file/DirectoryStream")) {
                // realpack-r7: only a stream the JDK opened over a jar root (`JarRoots`). A
                // mod's own `DirectoryStream` never gets here (its own method is selected), and
                // any other JDK stream comes from a counted call, so this is a backstop.
                if (!JarRoots.ownsStream(receiver)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (FileStreams.modelledClass(owner) != null) {
                // H6 ("File streams"): only a modelled stream answers, from its overrides.
                if (!isStatic && !FileStreams.modelled(receiver)) return counted(owner, name, desc, result);
            } else if (isStatic && owner.equals("org/spongepowered/asm/mixin/Mixins")
                    && (name.equals("addConfiguration") || name.equals("addConfigurations"))) {
                // P1-1: after Mixins.addConfiguration/addConfigurations runs outside selection,
                // mark the launch selection uncertain immediately even if no later class loads.
                Object answer = originalArray.invokeExact(args);
                if (decaf.rt.Driver.loader instanceof decaf.rt.ModClassLoader mcl) {
                    mcl.noteLateMixinConfig();
                }
                return answer;
            } else if (!isStatic && owner.equals("org/spongepowered/asm/mixin/extensibility/IMixinConfig")
                    && name.equals("getTargets") && desc.equals("()Ljava/util/Set;")) {
                // P2-1: when Decaf left mixins out of the weave (configs.excluded > 0),
                // IMixinConfig.getTargets() returns fewer targets than Fabric. Count file-inertly.
                if (decaf.rt.Driver.loader instanceof decaf.rt.ModClassLoader mcl
                        && mcl.hasExcludedMixins()) {
                    return countedInert(owner, name, desc, result);
                }
            } else if (!isStatic && name.equals("getClassNode")
                    && (owner.equals("org/spongepowered/asm/service/IClassBytecodeProvider")
                        || owner.equals(Policy.MIXIN_SERVICE))) {
                // P2-3: count a request for game-class bytes that Decaf answers from a shim or
                // cannot find (leaving mod classes, real parent libraries, and Decaf refusals alone).
                if (receiver != null && isMixinServiceClass(receiver.getClass())
                        && args.length > 1 && args[1] instanceof String className
                        && !DecafNames.isDecafName(className) && !DecafNames.unsupportedMixinBytes(className)
                        && gameOrShimBytes(lookup.lookupClass().getClassLoader(), className)) {
                    countInert(owner, name, desc);
                }
            } else if (owner.equals("org/apache/commons/lang3/SystemUtils")) {
                String key = switch (name) {
                    case "getJavaHome", "getJavaHomePath" -> "java.home";
                    case "getJavaIoTmpDir", "getJavaIoTmpDirPath" -> "java.io.tmpdir";
                    case "getUserHome", "getUserHomePath" -> "user.home";
                    case "getUserName" -> "user.name";
                    default -> null;
                };
                if (key == null || !SystemProperties.canLibraryRead(lookup.lookupClass().getClassLoader(), key)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals("org/apache/commons/lang3/SystemProperties")) {
                ClassLoader loader = lookup.lookupClass().getClassLoader();
                String namedKey = LibraryPolicy.lang3IntrinsicPropertyKey(name);
                if (namedKey != null) {
                    if (!SystemProperties.canLibraryRead(loader, namedKey)) {
                        return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                    }
                } else if (args.length > 0 && args[0] instanceof String key) {
                    if (!SystemProperties.canLibraryRead(loader, key)) {
                        return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                    }
                } else if (args.length > 1 && args[0] instanceof Class<?> cls && args[1] instanceof String suffix) {
                    String simple = cls.getSimpleName() + "." + suffix;
                    String full = cls.getName() + "." + suffix;
                    if (!SystemProperties.canLibraryRead(loader, suffix)
                            || !SystemProperties.canLibraryRead(loader, simple)
                            || !SystemProperties.canLibraryRead(loader, full)) {
                        return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                    }
                } else if (args.length > 1 && args[0] == null && args[1] instanceof String suffix) {
                    if (!SystemProperties.canLibraryRead(loader, suffix)
                            || !SystemProperties.canLibraryRead(loader, "." + suffix)) {
                        return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                    }
                }
            } else if (owner.equals("org/apache/logging/log4j/util/PropertiesUtil")) {
                ClassLoader loader = lookup.lookupClass().getClassLoader();
                if (name.equals("isOsWindows")) {
                    if (!SystemProperties.canLibraryRead(loader, "os.name")) {
                        return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                    }
                } else if (isGlobalLog4jProperties(receiver)) {
                    if (!log4jPropertyCallAllowed(loader, name, args)) {
                        return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                    }
                }
            } else if (owner.equals("org/apache/logging/log4j/util/SystemPropertiesPropertySource")) {
                ClassLoader loader = lookup.lookupClass().getClassLoader();
                int keyIdx = isStatic ? 0 : 1;
                String key = args.length > keyIdx && args[keyIdx] instanceof String s ? s : null;
                if (!SystemProperties.canLibraryRead(loader, key)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals("org/slf4j/helpers/Util")) {
                // calls-r3 re-review (M2): slf4j Util.safeGetSystemProperty /
                // safeGetBooleanSystemProperty read System.getProperty directly; enforce the
                // exact (a)/(b)/(c) property rule (null/empty pass through to throw slf4j's IAE).
                Object rawKey = args.length > 0 ? args[0] : null;
                if (decaf.rt.Placeholders.isPlaceholder(rawKey)) {
                    decaf.rt.Placeholders.check(rawKey, owner + "#" + name + desc);
                }
                String key = (String) rawKey;
                if (key != null && !key.isEmpty()
                        && !SystemProperties.canLibraryRead(lookup.lookupClass().getClassLoader(), key)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals("io/netty/util/internal/SystemPropertyUtil")) {
                Object rawKey = args.length > 0 ? args[0] : null;
                if (decaf.rt.Placeholders.isPlaceholder(rawKey)) {
                    decaf.rt.Placeholders.check(rawKey, owner + "#" + name + desc);
                }
                String key = (String) rawKey;
                if (key != null && !key.isEmpty()
                        && !SystemProperties.canLibraryRead(lookup.lookupClass().getClassLoader(), key)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals("org/apache/commons/io/FilenameUtils")) {
                if (!isStatic || !pinnedCommonsIo(lookup.lookupClass().getClassLoader(),
                        "org.apache.commons.io.FilenameUtils")) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
                if (decaf.rt.Placeholders.isPlaceholder(args[0])) {
                    decaf.rt.Placeholders.check(args[0], owner + "#" + name + desc);
                }
            } else if (owner.equals("org/apache/commons/io/IOUtils")) {
                // calls-r4 (carpet): decode read-only jar-resource streams with exact JDK charsets
                // file-inertly; keep non-jar streams and non-standard CharsetProvider names counted.
                Object rawStream = args[0];
                if (decaf.rt.Placeholders.isPlaceholder(rawStream)) {
                    decaf.rt.Placeholders.check(rawStream, owner + "#" + name + desc);
                }
                if (args.length == 2 && decaf.rt.Placeholders.isPlaceholder(args[1])) {
                    decaf.rt.Placeholders.check(args[1], owner + "#" + name + desc);
                }
                // Match commons-io evaluation order: Charsets.toCharset(...) runs before reading input.
                if (desc.equals("(Ljava/io/InputStream;Ljava/lang/String;)Ljava/lang/String;")) {
                    String csName = (String) args[1];
                    if (csName != null) {
                        if (!isLegalCharsetName(csName)) {
                            throw new java.nio.charset.IllegalCharsetNameException(csName);
                        }
                        if (standardCharset(csName) == null) {
                            return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                        }
                    }
                } else if (desc.equals("(Ljava/io/InputStream;Ljava/nio/charset/Charset;)Ljava/lang/String;")) {
                    if (args[1] != null
                            && (!(args[1] instanceof java.nio.charset.Charset cs)
                                    || cs.getClass().getClassLoader() != null)) {
                        return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                    }
                }
                if (rawStream != null && !Models.isJarResourceStream(rawStream)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals("java/util/concurrent/ThreadPoolExecutor")
                    && (name.equals("allowCoreThreadTimeOut") || name.equals("allowsCoreThreadTimeOut"))) {
                // Only real JDK pools reach these flag accessors.
                return (Object) originalArray.invokeExact(args);
            } else if (owner.equals("java/util/concurrent/ScheduledThreadPoolExecutor")) {
                // Policy flag getters/setters only on the exact JDK class; mod subclasses stay counted.
                if (receiver.getClass() != java.util.concurrent.ScheduledThreadPoolExecutor.class
                        || !name.endsWith("Policy")) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals("java/net/ServerSocket")) {
                // The rewrite makes only the JDK's own class, on an ephemeral port.
                if (receiver.getClass() != java.net.ServerSocket.class) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (owner.equals("java/net/JarURLConnection")) {
                if (lookup.lookupClass().getClassLoader() instanceof ModClassLoader mod && mod.fabricSources() != null) {
                    var opened = mod.fabricSources().readManifest((java.net.URLConnection) receiver);
                    if (opened != null) return opened.manifest();
                }
                return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
            } else if (owner.equals("java/net/DatagramSocket") || owner.equals("java/net/URLConnection")
                    || owner.equals("java/net/HttpURLConnection")) {
                if (!Offline.answers(receiver, name)) {
                    return countedWithOperands(owner, name, desc, result, args);
                }
            } else if (receiver instanceof Executor || receiver instanceof ThreadFactory ||
                    receiver instanceof java.net.http.HttpClient || receiver instanceof java.net.http.HttpClient.Builder) {
                if (!Models.isLocalModel(receiver)) {
                    return counted(owner, name, desc, result);
                }
            } else if (receiver instanceof StackWalker.StackFrame frame && name.equals("getByteCodeIndex")) {
                // Preserve DROP_METHOD_INFO's exception. A successful index names
                // transformed bytecode and cannot be mapped back after the walk.
                frame.getByteCodeIndex();
                return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
            } else if (owner.equals("java/lang/StackWalker")) {
                if (receiver instanceof StackWalker walker) {
                    if (name.equals("getCallerClass")) {
                        // Review r5 (B1): delegate, don't reimplement. The JDK's own call throws
                        // its own UnsupportedOperationException (its message, not ours) when the
                        // mod's walker lacks RETAIN_CLASS_REFERENCE. Its answer is discarded: from
                        // here it would name this guard's caller, not the mod's.
                        walker.getCallerClass();
                        // The answer is then found on a private walker with default options:
                        // getCallerClass drops reflection, method-handle and hidden frames
                        // whatever options the mod's walker has, and so do default options.
                        Class<?> callerCls;
                        try {
                            callerCls = CALLER_WALKER.walk(Boundary::callerOfGuardedSite);
                        } catch (UnknownFrame unavailable) {
                            callerCls = null;
                        }
                        if (callerCls == null || callerCls.getName().startsWith("decaf.")) {
                            return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                        }
                        return callerCls;
                    } else if (name.equals("walk") && args.length > 1 && args[1] != null) {
                        @SuppressWarnings("unchecked")
                        var fn = (java.util.function.Function<
                                java.util.stream.Stream<StackWalker.StackFrame>, Object>) args[1];
                        WalkFrames frames = new WalkFrames(false);
                        boolean normal = false;
                        try {
                            Object out = frames.walk(walker, fn);
                            normal = true;
                            if (frames.counts) {
                                return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                            }
                            return out;
                        } finally {
                            if (!normal && frames.counts) {
                                count(owner, name, desc, operandTier(owner, name, desc, args));
                            }
                        }
                    } else if (name.equals("forEach") && args.length > 1 && args[1] != null) {
                        @SuppressWarnings("unchecked")
                        var action = (java.util.function.Consumer<StackWalker.StackFrame>) args[1];
                        WalkFrames frames = new WalkFrames(true);
                        boolean normal = false;
                        try {
                            frames.walk(walker, stream -> {
                                stream.forEach(action);
                                return null;
                            });
                            normal = true;
                            if (frames.counts) {
                                return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                            }
                            return null;
                        } finally {
                            if (!normal && frames.counts) {
                                count(owner, name, desc, operandTier(owner, name, desc, args));
                            }
                        }
                    }
                }
            } else if (receiver instanceof Throwable t
                    && (name.equals("getStackTrace") || name.equals("printStackTrace"))) {
                if (name.equals("printStackTrace")) {
                    if (printedTraceCounts(t) || (args.length > 1 && unknownPrinter(args[1]))) {
                        return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                    }
                } else {
                    // invokeExact needs the handle's own (Object[])Object type at the call site.
                    StackTraceElement[] trace = (StackTraceElement[]) (Object) originalArray.invokeExact(args);
                    if (hasDecafRuntimeFrame(trace)) {
                        return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                    }
                    return trace;
                }
            } else if (LibraryPolicy.stackTraceReader(owner, name)) {
                if (traceReaderCounts(name, args, isStatic ? 0 : 1)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (LibraryPolicy.unverifiedHiddenClassReader(owner, name)) {
                if (argsContainUnverifiedHidden(args, 0, isStatic ? -1 : 0)) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
                if (PluginCalls.inWindow() && argsContainShimmedGameClass(args, 0, isStatic ? -1 : 0)) {
                    countInert(owner, name, desc);
                }
                if (handsLoader(args, LibraryPolicy.classLookup(owner, name, desc))) {
                    RealLoads.loaderHanded(owner, name);
                    countInert(owner, name, desc);
                }
            } else if (asmHierarchyCounts(owner, name, receiver, args)) {
                return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
            }
            // B-LN1: snapshot bulkClassLookup input before invocation so any swallowed miss
            // (null slot in the returned list) is checked against the exact input name.
            boolean isBulkLookup = isStatic && LibraryPolicy.bulkClassLookup(owner, name, desc);
            Object[] bulkInput = null;
            boolean bulkInputUnreadable = false;
            if (isBulkLookup && args.length > 0 && args[0] != null) {
                if (args[0] instanceof java.util.Collection<?> col
                        && PURE_JDK_CONTAINERS.contains(args[0].getClass().getName())) {
                    try {
                        bulkInput = col.toArray();
                    } catch (RuntimeException changed) {
                        bulkInputUnreadable = true;
                    }
                } else {
                    bulkInputUnreadable = true;
                }
            }
            // R4 P1-2: before invoking a library class-lookup wrapper inside PluginCalls.inWindow(),
            // inspect String (and bulkClassLookup collection) arguments so calls that throw CNFE on
            // another loader or return [null] for an unshimmed game / absent loader class still count.
            boolean countedClassLookup = false;
            if (PluginCalls.inWindow() && LibraryPolicy.classLookup(owner, name, desc)
                    && classLookupArgsTargetGameClass(lookup.lookupClass().getClassLoader(),
                            owner, name, desc, isStatic, args)) {
                countInert(owner, name, desc);
                countedClassLookup = true;
            }
            Object answer = (Object) originalArray.invokeExact(args);
            // B-KS1 / B-KS4: wrap every non-exact / readsFields / polymorphic MethodHandle returned
            // by MethodHandles.Lookup so LoaderWatch / holdsLoader runs at every invocation site.
            if (receiver instanceof MethodHandles.Lookup lk && answer instanceof MethodHandle mh) {
                answer = RealLoads.wrapLookupHandle(lk, name, args, mh);
            }
            // The JDK infers a record's source from the stack at its first reading.
            if (answer instanceof String source && owner.equals("java/util/logging/LogRecord")
                    && (source.startsWith("decaf.") || isForwarderMethod(source))) {
                countInert(owner, name, desc);
            }
            if (receiver instanceof Field field && name.equals("get")
                    && MixinNodes.models(field.getDeclaringClass(), field.getName())) {
                answer = MixinNodes.exposed(answer, args[1]);
            }
            // calls-r4 ruling 1: every name-to-class route (ClassLoader#loadClass and find*,
            // MethodType.fromMethodDescriptorString, resolveConstantDesc, Lookup#findClass, a
            // library member returning Class) is GUARD; none may hand mod code Guava's
            // StandardSystemProperty, an array class of it, a constant or a MethodType naming it.
            if (exposesStandardSystemProperty(answer)) return counted(owner, name, desc, result);
            // B-LN2: single audited post-check for every name-to-class and descriptor-to-class
            // entry point (ClassLoader lookups, MethodType.fromMethodDescriptorString,
            // ConstantDesc#resolveConstantDesc, Lookup#findClass, and library class lookups).
            ClassLoader callerLoader = lookup.lookupClass().getClassLoader();
            if (Policy.classLoaderLookup(owner, name)) {
                ClassLoader asked = name.equals("findSystemClass")
                        ? Boundary.class.getClassLoader() : (ClassLoader) receiver;
                if (RealLoads.auditClassLookup(callerLoader, asked, answer)) {
                    return counted(owner, name, desc, result);
                }
            } else if (owner.equals("java/lang/invoke/MethodType") && name.equals("fromMethodDescriptorString")) {
                // JDK 25 MethodType.fromMethodDescriptorString defaults a null loader to
                // ClassLoader.getSystemClassLoader() (AppClassLoader).
                ClassLoader asked = args.length > 1 && args[1] instanceof ClassLoader cl
                        ? cl : Boundary.class.getClassLoader();
                if (RealLoads.auditClassLookup(callerLoader, asked, answer)) {
                    return counted(owner, name, desc, result);
                }
            } else if (name.equals("resolveConstantDesc")
                    && (owner.startsWith("java/lang/constant/") || owner.equals("java/lang/Enum$EnumDesc"))) {
                ClassLoader asked = args.length > 1 && args[1] instanceof MethodHandles.Lookup lk
                        ? lk.lookupClass().getClassLoader() : null;
                if (RealLoads.auditClassLookup(callerLoader, asked, answer)) {
                    return counted(owner, name, desc, result);
                }
            } else if (receiver instanceof MethodHandles.Lookup lk && name.equals("findClass")) {
                if (RealLoads.auditClassLookup(callerLoader, lk.lookupClass().getClassLoader(), answer)) {
                    return counted(owner, name, desc, result);
                }
            } else if (!isBulkLookup && LibraryPolicy.classLookup(owner, name, desc)
                    && (desc.contains("Ljava/lang/String;") || desc.contains("Ljava/lang/ClassLoader;"))) {
                ClassLoader asked = null;
                boolean hasLoaderParam = false;
                for (int i = isStatic ? 0 : 1; i < args.length; i++) {
                    if (args[i] instanceof ClassLoader cl) {
                        asked = cl;
                        hasLoaderParam = true;
                        break;
                    }
                }
                if (!hasLoaderParam && !desc.contains("Ljava/lang/ClassLoader;")) {
                    ClassLoader tccl = ModThreads.getContextClassLoader(InlineExecutor.currentThread());
                    asked = tccl != null ? tccl : Boundary.class.getClassLoader();
                }
                if (RealLoads.auditClassLookup(callerLoader, asked, answer)) {
                    return counted(owner, name, desc, result);
                }
            }
            // B-LN1: Commons Lang convertClassNamesToClasses builds a fresh list with null for
            // unresolved names. Audit every slot: any swallowed miss not proven absent counts,
            // and any resolved class is checked through the same audit gate.
            if (isBulkLookup && answer instanceof List<?> classes) {
                if (bulkInputUnreadable || (bulkInput != null && bulkInput.length != classes.size())) {
                    return counted(owner, name, desc, result);
                }
                for (int i = 0; i < classes.size(); i++) {
                    Object entry = classes.get(i);
                    if (exposesStandardSystemProperty(entry)) return counted(owner, name, desc, result);
                    if (entry == null) {
                        if (bulkInput == null) return counted(owner, name, desc, result);
                        Object raw = bulkInput[i];
                        if (raw != null && (!(raw instanceof String rawName)
                                || RealLoads.swallowedClassMiss(lookup.lookupClass(), rawName))) {
                            return counted(owner, name, desc, result);
                        }
                    } else if (RealLoads.auditClassLookup(callerLoader, callerLoader, entry)) {
                        return counted(owner, name, desc, result);
                    }
                }
            }
            // P2-B: inside PluginCalls.inWindow(), a library class-lookup wrapper resolving a
            // shimmed game class counts file-inertly.
            if (!countedClassLookup && PluginCalls.inWindow() && LibraryPolicy.classLookup(owner, name, desc)) {
                if (exposesShimmedGameClass(answer)) {
                    countInert(owner, name, desc);
                } else if (isStatic && LibraryPolicy.bulkClassLookup(owner, name, desc)
                        && answer instanceof List<?> classes) {
                    for (Object entry : classes) {
                        if (exposesShimmedGameClass(entry)) {
                            countInert(owner, name, desc);
                            break;
                        }
                    }
                }
            }
            // A library receiver (e.g. Mixin's ILogger) can put Object.getClass on
            // the GUARD path. Apply the same stand-in mapping as Rewrite's PASS path
            // after checking the raw result, including for method references.
            if (!isStatic && name.equals("getClass") && desc.equals("()Ljava/lang/Class;")) {
                return FileStreams.jdkClass((Class<?>) answer);
            }
            return answer;
        }

        // Match Rewrite.resolvedSite for passing virtual calls through JDK interfaces or
        // polymorphic mod/library interfaces declaring gated JDK or library signatures.
        private static boolean selectsInterface(Class<?> target, String member, String desc) {
            String owner = internal(target);
            if (target.isInterface() && Policy.jdk(owner) && GatedMembers.interfaceSelects(owner, member, desc)) {
                return true;
            }
            return (target.isInterface() || Modifier.isAbstract(target.getModifiers()))
                    && (GatedMembers.gated(member, desc) || LibraryPolicy.gatedVirtual(member, desc));
        }

        private static boolean gsonFactory(String owner, String name, String desc) {
            return owner.equals("com/google/gson/TypeAdapterFactory") && GameGson.model(owner, name, desc);
        }

        // Enumerating a mod factory's methods can load absent client-only signature types.
        // Resolve just create, including inherited implementations. Never invoke or expose
        // this metadata lookup's handle: the caller's interface operation retains its access.
        private static Class<?> factoryOwner(Class<?> receiver, MethodType type) {
            try {
                if (Modifier.isPublic(receiver.getModifiers())) {
                    var access = MethodHandles.publicLookup();
                    var method = access.findVirtual(receiver, "create", type);
                    try {
                        return access.revealDirect(method).getDeclaringClass();
                    } catch (IllegalArgumentException inaccessibleOwner) {
                        // A public subclass can inherit a public final method from a
                        // package-private base. Only the metadata needs package access.
                    }
                }
                var access = MethodHandles.privateLookupIn(receiver, MethodHandles.lookup());
                return access.revealDirect(access.findVirtual(receiver, "create", type)).getDeclaringClass();
            } catch (ReflectiveOperationException | IllegalArgumentException e) {
                throw Bridge.refuse(internal(receiver) + "#create" + type.toMethodDescriptorString());
            }
        }

        private MethodHandle factoryTarget(Class<?> receiver) {
            String declaring = internal(factoryOwner(receiver, memberType));
            try {
                MethodHandle target;
                if (!Policy.trusted(declaring)) {
                    target = original != null ? original :
                            lookup.findVirtual(type.parameterType(0), name, memberType).asFixedArity();
                } else if (GameGson.model(declaring, name, desc)) {
                    // Dispatch through the public interface, but apply the selected factory's
                    // inline and provenance checks on every invocation, even after caching.
                    target = new Site(lookup, declaring, name, desc, plan, 3, original, type, memberType)
                            .callSite.getTarget();
                } else {
                    return slow;
                }
                install(receiver, target);
                return target.asType(type);
            } catch (ReflectiveOperationException e) {
                throw new IncompatibleClassChangeError(declaring + "#" + name + desc + ": " + e);
            }
        }

        private static boolean sourceLookup(Class<?> type, String member, String desc) {
            return type == Class.class && member.equals("getProtectionDomain")
                    && desc.equals("()Ljava/security/ProtectionDomain;")
                    || (type == Class.class || type == ClassLoader.class) && member.equals("getResource")
                    && desc.equals("(Ljava/lang/String;)Ljava/net/URL;");
        }

        private boolean conditionalLibraryMethod(Class<?> target, String member, String desc) {
            String owner = internal(target);
            // Checked per call: a handle found while the tree is open can be called after.
            if (GameCommands.registers(owner, member)) {
                return name.equals("findVirtual") || name.equals("unreflect");
            }
            // The abstract factory has no INLINE row. Its receiver still selects a mod
            // override or a library factory that must check the supplied Gson on every call.
            boolean factory = gsonFactory(owner, member, desc) && LibraryPolicy.library(owner)
                    && (name.equals("findVirtual") || name.equals("unreflect"));
            if (shim(target) || !(factory || LibraryPolicy.inlineHandle(owner, member, desc))) return false;
            Action action = LibraryPolicy.action(owner, member, desc);
            return action == Action.GUARD || (action == Action.MODEL && GameGson.model(owner, member, desc));
        }

        // Let the original lookup perform its access checks. A captured handle may cross
        // the task boundary in either direction, so dispatch every invocation through
        // the same site as the corresponding direct call, including virtual overrides.
        private MethodHandle guardedHandle(MethodHandles.Lookup caller, Object[] args,
                Class<?> target, String member, String desc, boolean isStatic, Action plan) throws Throwable {
            MethodHandle handle = (MethodHandle) (Object) originalArray.invokeExact(args);
            MethodType type = handle.type();
            MethodType memberType = isStatic ? type : type.dropParameterTypes(0, 1);
            Site site = new Site(caller, internal(target), member, desc, plan, isStatic ? 1 : 0,
                    handle.asFixedArity(), type, memberType);
            MethodHandle invocation = site.callSite.dynamicInvoker();
            // Handle calls lack the formatting checks emitted around a direct invocation.
            // Apply them per call so a bound message is checked only when formatted.
            if (!isStatic && member.equals("getFormattedMessage") && desc.equals("()Ljava/lang/String;")) {
                var local = MethodHandles.lookup();
                var receiver = type.parameterType(0);
                MethodHandle before = local.findStatic(Site.class, "checkedMessage",
                        MethodType.methodType(Object.class, Object.class));
                invocation = MethodHandles.filterArguments(invocation, 0,
                        before.asType(MethodType.methodType(receiver, receiver)));
                invocation = MethodHandles.filterReturnValue(invocation, local.findStatic(ModThreads.class,
                        "checkString", MethodType.methodType(String.class, String.class)));
            }
            MethodHandle guarded = invocation.withVarargs(handle.isVarargsCollector());
            RealLoads.boundaryHandle(guarded, internal(target), member);
            return RealLoads.wrapLookupHandle(caller, name, args, guarded);
        }

        private static Object checkedMessage(Object receiver) {
            ModThreads.checkLogMessage(receiver, null, "getFormattedMessage");
            return receiver;
        }

        private boolean reflectionPasses(Member member, Object receiver) {
            if (member == null || FileStreams.standIn(receiver)) return false;
            if (member.getDeclaringClass() == Class.class && GameMixins.query(member.getName())
                    || GameMixins.reflective(member)) return false;
            if (member instanceof Method factory && namesLoggerForCaller(factory)) return false;
            if (member instanceof Field && member.getName().equals("classNode")
                    && MixinNodes.models(member.getDeclaringClass(), member.getName())) return false;
            var decision = reflectionRule(member).decision(receiver);
            return !decision.denied && decision.passes(receiver) && !formatMember(decision.member);
        }

        // Keep lookup policy independent. Method.invoke must also run the conversion guard
        // for a PASS target, after access policy and virtual target selection.
        private static boolean formatMember(Member member) {
            if (!(member instanceof Method method)) return false;
            Class<?> type = method.getDeclaringClass();
            return switch (method.getName()) {
                case "format", "formatted", "printf" -> type == String.class || type == java.util.Formatter.class
                        || type == java.text.Format.class || type == java.text.MessageFormat.class
                        || type == PrintStream.class || type == java.io.PrintWriter.class
                        || type.getName().equals("org.apache.logging.log4j.message.ParameterizedMessage");
                case "getFormattedMessage", "formatTo" ->
                        type.getName().equals("org.apache.logging.log4j.message.ParameterizedMessage");
                default -> false;
            };
        }

        // Keep Method.invoke as the actual call (access, conversions and exception wrapping).
        // Check the same snapshot we pass to it: the caller may retain its varargs array.
        private Object invokeGson(Method method, Object[] args) throws Throwable {
            String type = internal(method.getDeclaringClass());
            String operation = method.getName();
            if (InlineExecutor.inTask() && LibraryPolicy.inlineSensitive(type, operation, descriptor(method))) {
                return counted(owner, name, desc, result);
            }
            Object[] supplied = (Object[]) args[2];
            int n = supplied == null ? 0 : supplied.length;
            if (!method.getDeclaringClass().isInstance(args[1]) || n != method.getParameterCount()) {
                return (Object) originalArray.invokeExact(args);
            }
            Object[] call = new Object[n + 1];
            call[0] = args[1];
            if (n != 0) {
                Object[] snapshot = supplied.clone();
                args[2] = snapshot;
                Class<?>[] types = method.getParameterTypes();
                for (int i = 0; i < n; i++) {
                    if (snapshot[i] != null && !types[i].isPrimitive() && !types[i].isInstance(snapshot[i])) {
                        return (Object) originalArray.invokeExact(args);
                    }
                    call[i + 1] = snapshot[i];
                }
            }
            if (LibraryPolicy.unverifiedHiddenClassReader(type, operation)
                    && argsContainUnverifiedHidden(args, 1, 1)) {
                return counted(owner, name, desc, result);
            }
            if (PluginCalls.inWindow() && LibraryPolicy.unverifiedHiddenClassReader(type, operation)
                    && argsContainShimmedGameClass(args, 1, 1)) {
                countInert(type, operation, descriptor(method));
            }
            return GameGson.invoke(type, call, ignored -> (Object) originalArray.invokeExact(args));
        }

        private Object invokeFormatter(Method method, Object[] args) throws Throwable {
            Object target = args[1];
            Object[] parameters = (Object[]) args[2];
            int n = parameters == null ? 0 : parameters.length;
            if (n != method.getParameterCount()) return (Object) originalArray.invokeExact(args);
            Class<?> type = method.getDeclaringClass();
            String operation = method.getName();
            int start = -1;
            if (type == String.class || type == java.util.Formatter.class
                    || type == PrintStream.class || type == java.io.PrintWriter.class) {
                Object pattern = n == 1 ? target : parameters[n - 2];
                if (pattern instanceof String text && parameters[n - 1] instanceof Object[] values) {
                    var call = type == PrintStream.class || type == java.io.PrintWriter.class
                            ? ModThreads.printArguments(target, values, text, null, operation, n == 3)
                            : ModThreads.formatArguments(text, values);
                    // The mod may retain both argument arrays. Replace only our own operands.
                    Object[] copy = java.util.Arrays.copyOf(parameters, n, Object[].class);
                    if (n == 1) args[1] = call.pattern();
                    else copy[n - 2] = call.pattern();
                    copy[n - 1] = call.arguments();
                    args[2] = copy;
                }
            } else if (type == java.text.Format.class || type == java.text.MessageFormat.class) {
                if (n == 3 && parameters[1] instanceof StringBuffer out &&
                        (parameters[2] == null || parameters[2] instanceof java.text.FieldPosition)) {
                    Object[] copy = java.util.Arrays.copyOf(parameters, n, Object[].class);
                    copy[0] = ModThreads.messageArguments(target, copy[0], out, (java.text.FieldPosition) copy[2]);
                    args[2] = copy;
                }
            } else if (operation.equals("formatTo") && parameters[0] instanceof StringBuilder out) {
                start = ModThreads.startLog(target, out, null);
            } else if (operation.equals("getFormattedMessage")) {
                ModThreads.checkLogMessage(target, null, operation);
            } else if (operation.equals("format") && parameters[1] instanceof Object[] values) {
                ModThreads.checkLogArguments(values);
            }
            Object value = (Object) originalArray.invokeExact(args);
            if (start >= 0) ModThreads.finishLog((StringBuilder) parameters[0], start);
            return value instanceof String text ? ModThreads.checkString(text) : value;
        }

        private MemberRule reflectionRule(Member member) {
            MemberRule last = lastMember;
            if (last != null && last.direct.member == member) return last;
            var rule = memberRules.get(member.getDeclaringClass()).computeIfAbsent(member, MemberRule::new);
            lastMember = rule;
            return rule;
        }

        private record MemberDecision(Member member, Action action, boolean denied) {
            // Both reflection paths must test the value on every invocation. Class objects
            // all have the same runtime class, so a cached decision cannot distinguish them.
            boolean passes(Object receiver) {
                if (action == Action.GUARD && member.getDeclaringClass() == Class.class
                        && member instanceof Method method && !Modifier.isStatic(method.getModifiers())
                        && !method.getName().equals("newInstance")) {
                    return !(receiver instanceof Class<?> c) || classReflectionPasses(method.getName(), c);
                }
                // Object.getClass is final, so reflective invocation never selects an override
                // and never runs the direct call's FileStreams.jdkClass filter.
                if (action == Action.PASS) return !(member.getDeclaringClass() == Object.class
                        && member.getName().equals("getClass")
                        && (isMixinLogger(receiver) || receiver instanceof InlineExecutor));
                String owner = internal(member.getDeclaringClass());
                if (InlineExecutor.inTask()) return false;
                if (Policy.inlineIdentity(owner, member.getName())) return true;
                if (action != Action.GUARD && action != Action.INIT) return false;
                String name = member instanceof Constructor<?> ? "<init>" : member.getName();
                return LibraryPolicy.inlineOnly(owner, name, descriptor(member));
            }
        }

        // IMBlocker's 26.3 fallback after the old KEYSYM field fails to link.
        // This public constructor runs the exact same shim body, including
        // Bridge.call, as invokespecial. No field or non-public access.
        private boolean publicKeyConstructor(Member member) {
            if (!(member instanceof Constructor<?> ctor) || !Modifier.isPublic(ctor.getModifiers())) return false;
            Class<?> type = ctor.getDeclaringClass();
            if (type.getClassLoader() != Boundary.class.getClassLoader() || !Modifier.isPublic(type.getModifiers())
                    || !type.getName().equals("net.minecraft.client.KeyMapping") || !shim(type)
                    || !descriptor(ctor).equals("(Ljava/lang/String;ILnet/minecraft/client/KeyMapping$Category;)V")) {
                return false;
            }
            try {
                return type.getDeclaredConstructor(decaf.rt.Marker.class).isSynthetic();
            } catch (NoSuchMethodException missing) {
                return false;
            }
        }

        private MemberDecision memberDecision(Member member) {
            Class<?> owner = member.getDeclaringClass();
            boolean shim = shim(owner);
            if (shim && publicKeyConstructor(member)) return new MemberDecision(member, Action.PASS, false);
            // A shim's constant field is the JVM's own answer: HotSpot reads it from the
            // class's ConstantValue, exactly as the real class would. Any other member of a
            // shim is answered by the host, which reflection would bypass.
            boolean constant = shim && member instanceof Field field && isConstant(field);
            // M1 (calls-r1 review): reflective Field#get/set on sponge-mixin classes must obey
            // the exact read/write allow-list (both fast-path reflectionPasses and slow path),
            // so `Field#set` on read-only fields like `TargetClassContext#mixins` is refused.
            boolean mixinFieldDenied = member instanceof Field field
                    && internal(owner).startsWith("org/spongepowered/asm/mixin/")
                    && !realMixinFieldAllowed(field, name.startsWith("set"));
            // A single in-memory model, never a PASS or a raw setter. The same parent and
            // read permissions apply, and publish checks scope and identity on each call.
            if (mixinFieldDenied && member instanceof Field field && name.equals("set")
                    && desc.equals("(Ljava/lang/Object;Ljava/lang/Object;)V")
                    && MixinNodes.models(owner, field.getName()) && realMixinFieldAllowed(field, false)) {
                return new MemberDecision(member, Action.MODEL, shim || Policy.internal(internal(owner)));
            }
            return new MemberDecision(member, memberAction(member),
                    mixinFieldDenied || (shim && !constant) || Policy.internal(internal(owner)));
        }

        /**
         * The accessor that a mod's own {@code getstatic} of the shim field {@code field} calls
         * ({@code ShimFields.resolve}), or null when {@code Field.get} might check access or the
         * field holds no reference. Wover walks {@code ArmorMaterials.class.getFields()}.
         */
        private MethodHandle shimConstantGetter(Field field) {
            Class<?> owner = field.getDeclaringClass();
            int flags = Modifier.PUBLIC | Modifier.STATIC | Modifier.FINAL;
            if ((field.getModifiers() & flags) != flags || !Modifier.isPublic(owner.getModifiers())
                    || owner.isMemberClass() || field.getType().isPrimitive() || !shim(owner)) return null;
            try {
                // Links this one method: no other class the shim names is loaded.
                return MethodHandles.publicLookup().findStatic(owner, "$decaf$get$" + field.getName(),
                        MethodType.methodType(field.getType()));
            } catch (NoSuchMethodException | IllegalAccessException missing) {
                return null;
            }
        }

        /** The value of {@code getstatic}: an unknown one refuses here as it does there. */
        private static Object shimConstant(Field field, MethodHandle getter) throws Throwable {
            Object value = (Object) getter.invoke();
            if (value == null) throw Bridge.refuse("counted static field " + memberKey(field));
            return value;
        }

        /** Whether a static field of `type` carries a constant value, read from the class file. */
        private static boolean isConstant(Field field) {
            if (!Modifier.isStatic(field.getModifiers())) return false;
            Class<?> owner = field.getDeclaringClass();
            byte[] bytes;
            try (var in = owner.getClassLoader().getResourceAsStream(owner.getName().replace('.', '/') + ".class")) {
                if (in == null) return false;
                bytes = in.readAllBytes();
            } catch (java.io.IOException e) {
                return false;
            }
            for (var candidate : ClassFile.of().parse(bytes).fields()) {
                if (candidate.fieldName().stringValue().equals(field.getName())
                        && candidate.fieldType().stringValue().equals(field.getType().descriptorString())) {
                    return candidate.findAttribute(Attributes.constantValue()).isPresent();
                }
            }
            return false;
        }

        private final class MemberRule {
            final MemberDecision direct;
            private final Class<?> owner;
            private final boolean virtual;
            private final ClassValue<MemberDecision> receivers = new ClassValue<>() {
                @Override protected MemberDecision computeValue(Class<?> receiver) {
                    if (direct.action == Action.MODEL && direct.member instanceof Method method
                            && gsonFactory(internal(owner), method.getName(), descriptor(method))) {
                        MethodType type = MethodType.methodType(method.getReturnType(), method.getParameterTypes());
                        receiver = factoryOwner(receiver, type);
                        if (!Policy.trusted(internal(receiver))) {
                            return new MemberDecision(method, Action.PASS, shim(receiver));
                        }
                    }
                    var override = selected(receiver, direct.member.getName(), descriptor(direct.member));
                    return override == null ? direct : memberDecision(override);
                }
            };

            MemberRule(Member member) {
                direct = memberDecision(member);
                owner = member.getDeclaringClass();
                virtual = member instanceof Method && !Modifier.isStatic(member.getModifiers()) &&
                        !Modifier.isPrivate(member.getModifiers()) && !Modifier.isFinal(member.getModifiers());
            }

            MemberDecision decision(Object receiver) {
                // The public ClassLoader method on the private Fabric implementation
                // must use the same presented URL as the direct site.
                if (owner == ClassLoader.class && direct.member.getName().equals("getResource")
                        && receiver instanceof ModClassLoader mod && mod.fabricSources() != null) return direct;
                if (direct.denied || !virtual || receiver == null ||
                        receiver.getClass() == owner || !owner.isInstance(receiver)) return direct;
                return receivers.get(receiver.getClass());
            }
        }

        private boolean shim(Class<?> type) {
            return lookup.lookupClass().getClassLoader() instanceof ModClassLoader loader && loader.isShim(internal(type));
        }

        /**
         * Whether a {@code Lookup}'s class is the one real Fabric shows: a class of the caller's
         * own loader that stands for itself, or the {@code Object} of {@code publicLookup()}.
         * {@code BootstrapTail} runs a handler from a class of its own beside its game target, so
         * nothing under a game package is answered, nor a shim, a stand-in or a hidden class.
         */
        private boolean ownLookupClass(Class<?> seen) {
            if (seen == Object.class) return true;
            String name = internal(seen);
            return seen.getClassLoader() == lookup.lookupClass().getClassLoader() && !seen.isHidden()
                    && !shim(seen) && !name.startsWith("net/minecraft/") && !name.startsWith("com/mojang/")
                    && Policy.direct(name, "", "") == Action.PASS;
        }

        // Explicit metafactory calls have runtime operands. Unlike a normal
        // invokedynamic bootstrap, no rewrite pass can inspect the implementation
        // in advance. Keep this check per invocation, including on warm sites.
        private boolean localLambda(Object[] args) {
            if (!(lookup.lookupClass().getClassLoader() instanceof ModClassLoader loader)
                    || !(args[0] instanceof MethodHandles.Lookup caller)
                    || caller.lookupClass() != lookup.lookupClass() || !caller.hasFullPrivilegeAccess()
                    || !(args[1] instanceof String method) || !(args[2] instanceof MethodType factory)
                    || !(args[3] instanceof MethodType sam) || !(args[4] instanceof MethodHandle impl)
                    || !(args[5] instanceof MethodType instantiated)) return false;
            Class<?> iface = factory.returnType();
            if (!iface.isInterface()) return false;
            boolean local = iface.getClassLoader() == loader && !shim(iface) && !Policy.internal(internal(iface));
            // The JDK's own functional interfaces, whose one abstract method the caller implements.
            boolean jdk = iface == Runnable.class
                    || iface.getClassLoader() == null && iface.getPackageName().equals("java.util.function");
            if (!local && !jdk) return false;
            try {
                Method declaration = iface.getDeclaredMethod(method, sam.parameterArray());
                if (!Modifier.isAbstract(declaration.getModifiers())
                        || declaration.getReturnType() != sam.returnType()
                        || memberAction(declaration) != Action.PASS) return false;

                // Piston binds a MethodHandle supplied later by its caller. The
                // JDK 25 invoker is exactly MethodHandle.invoke at that signature.
                // It neither resolves a member nor grants access to a new handle.
                if (factory.parameterCount() == 1 && factory.parameterType(0) == MethodHandle.class
                        && sam.equals(instantiated) && impl == MethodHandles.invoker(sam)) return true;

                var info = caller.revealDirect(impl);
                Class<?> target = info.getDeclaringClass();
                if (target.getClassLoader() != loader || shim(target) || Policy.internal(internal(target))
                        || target.isHidden()) return false;
                // An override of a mod class's method is a mod subclass's: that loader defined and
                // rewrote it too, so whichever body the JVM selects is one the mod could call itself.
                int kind = info.getReferenceKind();
                if (kind != java.lang.invoke.MethodHandleInfo.REF_invokeStatic
                        && kind != java.lang.invoke.MethodHandleInfo.REF_invokeVirtual) return false;
                return action(target, info.getName(), info.getMethodType().toMethodDescriptorString()) == Action.PASS;
            } catch (NoSuchMethodException | IllegalArgumentException | LinkageError unavailable) {
                return false;
            }
        }

        private void requireLocal(Class<?> target) {
            target = DecafNames.element(target);
            if (target.getClassLoader() != lookup.lookupClass().getClassLoader() ||
                    Policy.direct(internal(target), "", "") != Action.PASS) {
                throw Bridge.refuse(owner + "#" + name + desc);
            }
        }

        /**
         * Whether {@code target} is a real parent-loaded {@code sponge-mixin} class backing Decaf's
         * Mixin transformer (never a Decaf shim, stand-in, {@code decaf.rt.*}, JDK boot class, or
         * shaded/non-sponge-mixin copy — pinned to {@code MixinBootstrap}'s {@code CodeSource}
         * jar location).
         */
        private boolean isRealParentMixinClass(Class<?> target) {
            // Re-review 2 B2: an array class is never one (`privateLookupIn` rejects it).
            if (target.isArray()) return false;
            ClassLoader modLoader = lookup.lookupClass().getClassLoader();
            ClassLoader targetLoader = target.getClassLoader();
            if (modLoader == null || targetLoader == null || targetLoader != modLoader.getParent()
                    || shim(target) || Policy.internal(internal(target))) {
                return false;
            }
            java.net.URL mixinLocation = spongeMixinLocation(targetLoader);
            if (mixinLocation == null) return false;
            var pd = target.getProtectionDomain();
            var cs = pd == null ? null : pd.getCodeSource();
            var targetLocation = cs == null ? null : cs.getLocation();
            return targetLocation != null && mixinLocation.equals(targetLocation);
        }

        /**
         * Exact-member read/write allow-list for fields on real parent-loaded {@code sponge-mixin}
         * classes (docs/hotspot/sandbox.md, "Reflection and module reads").
         * Read-only: {@code Extensions#extensions}, {@code TargetClassContext#mixins},
         * {@code MixinInfo$State#classNode}. Read/write: {@code Extensions#activeExtensions}.
         */
        private boolean realMixinFieldAllowed(Field field, boolean write) {
            Class<?> declaring = field.getDeclaringClass();
            if (!isRealParentMixinClass(declaring)) return false;
            String cls = internal(declaring);
            String m = field.getName();
            String ft = internal(field.getType());
            if (write) {
                return cls.equals("org/spongepowered/asm/mixin/transformer/ext/Extensions")
                        && m.equals("activeExtensions") && ft.equals("java/util/List");
            }
            return isAllowListedMixinField(cls, m, ft);
        }

        /** Exact-member allow-list for reflective method access on real {@code sponge-mixin}. */
        private boolean realMixinMethodAllowed(Method method) {
            Class<?> declaring = method.getDeclaringClass();
            if (!isRealParentMixinClass(declaring)) return false;
            if (!internal(declaring).equals("org/spongepowered/asm/mixin/transformer/MixinInfo")) return false;
            String m = method.getName();
            String d = descriptor(method);
            return m.equals("getState") && d.equals("()Lorg/spongepowered/asm/mixin/transformer/MixinInfo$State;")
                    || m.equals("remapClassName") && d.equals("(Ljava/lang/String;)Ljava/lang/String;");
        }

        /**
         * Exact-member allow-list for {@code Lookup.unreflect*} on a Mixin lookup or Mixin member.
         * {@code unreflectVarHandle}, {@code unreflectSpecial}, and {@code unreflectConstructor}
         * stay refused.
         */
        private boolean realMixinUnreflectAllowed(String lookupMethod, Member target) {
            if (lookupMethod.equals("unreflectGetter") && target instanceof Field f) {
                return realMixinFieldAllowed(f, false);
            }
            if (lookupMethod.equals("unreflectSetter") && target instanceof Field f) {
                return realMixinFieldAllowed(f, true);
            }
            if (lookupMethod.equals("unreflect") && target instanceof Method m) {
                return realMixinMethodAllowed(m);
            }
            return false;
        }

        /**
         * Exact-class, exact-member allow-list for {@code setAccessible}/{@code trySetAccessible}
         * into real parent-loaded {@code sponge-mixin} state (docs/hotspot/sandbox.md, "Reflection
         * and module reads"). Every other Mixin member, shim, stand-in, JDK, and {@code decaf.rt}
         * member stays refused.
         */
        private boolean realMixinAccessibleMember(Member member) {
            if (member instanceof Field field) return realMixinFieldAllowed(field, false);
            if (member instanceof Method method) return realMixinMethodAllowed(method);
            return false;
        }

        /**
         * Exact-class allow-list for {@code MethodHandles#privateLookupIn} into real parent-loaded
         * {@code sponge-mixin} classes (docs/hotspot/sandbox.md, "Reflection and module reads").
         * Every subsequent {@code Lookup} call is gated by {@link #realMixinLookupAllowed} /
         * {@link #realMixinUnreflectAllowed}.
         */
        private boolean isRealMixinLookupTarget(Class<?> target) {
            if (!isRealParentMixinClass(target)) return false;
            return switch (internal(target)) {
                case "org/spongepowered/asm/mixin/transformer/ext/Extensions",
                        "org/spongepowered/asm/mixin/transformer/TargetClassContext",
                        "org/spongepowered/asm/mixin/transformer/MixinInfo",
                        "org/spongepowered/asm/mixin/transformer/MixinInfo$State" -> true;
                default -> false;
            };
        }

        /**
         * Exact-member allow-list for {@code MethodHandles.Lookup#findGetter}, {@code findSetter},
         * and {@code findVirtual} on the four real {@code sponge-mixin} classes above
         * (mixinconstraints {@code MixinHacks} pattern). Any other member or write stays refused.
         */
        private boolean realMixinLookupAllowed(String lookupMethod, Class<?> target, String member,
                String methodDesc, Object[] args) {
            if (!isRealMixinLookupTarget(target)) return false;
            String cls = internal(target);
            if (lookupMethod.equals("findGetter") && args.length == 4 && args[3] instanceof Class<?> fieldType) {
                return isAllowListedMixinField(cls, member, internal(fieldType));
            }
            if (lookupMethod.equals("findSetter") && args.length == 4 && args[3] instanceof Class<?> fieldType) {
                return cls.equals("org/spongepowered/asm/mixin/transformer/ext/Extensions")
                        && member.equals("activeExtensions")
                        && internal(fieldType).equals("java/util/List");
            }
            if (lookupMethod.equals("findVirtual")) {
                return cls.equals("org/spongepowered/asm/mixin/transformer/MixinInfo")
                        && member.equals("getState")
                        && methodDesc.equals("()Lorg/spongepowered/asm/mixin/transformer/MixinInfo$State;");
            }
            return false;
        }
    }

    /**
     * Exact allow-list of the 6 JLS/Javadoc-mandated {@link StandardCharsets} singletons indexed
     * by canonical name and every JDK alias (ASCII case-insensitive). In JDK 25,
     * {@code Charset.lookup2} resolves standard charsets before {@code ServiceLoader<CharsetProvider>},
     * so no mod-provided {@code CharsetProvider} can override them.
     */
    private static final java.util.Map<String, java.nio.charset.Charset> STANDARD_CHARSETS =
            buildStandardCharsets();

    private static java.util.Map<String, java.nio.charset.Charset> buildStandardCharsets() {
        var map = new java.util.HashMap<String, java.nio.charset.Charset>();
        for (java.nio.charset.Charset cs : new java.nio.charset.Charset[] {
            StandardCharsets.US_ASCII,
            StandardCharsets.ISO_8859_1,
            StandardCharsets.UTF_8,
            StandardCharsets.UTF_16BE,
            StandardCharsets.UTF_16LE,
            StandardCharsets.UTF_16,
        }) {
            map.put(asciiLower(cs.name()), cs);
            for (String alias : cs.aliases()) {
                map.put(asciiLower(alias), cs);
            }
        }
        return java.util.Map.copyOf(map);
    }

    /** Matches JDK 25 {@code Charset.checkName(String)}: ASCII-only charset name grammar. */
    private static boolean isLegalCharsetName(String s) {
        int n = s.length();
        if (n == 0) return false;
        for (int i = 0; i < n; i++) {
            char c = s.charAt(i);
            if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')) continue;
            if (i != 0 && (c == '-' || c == '+' || c == ':' || c == '_' || c == '.')) continue;
            return false;
        }
        return true;
    }

    /** ASCII-only lowercasing; never folds non-ASCII characters such as U+212A Kelvin sign. */
    private static String asciiLower(String s) {
        StringBuilder out = null;
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c >= 'A' && c <= 'Z') {
                if (out == null) {
                    out = new StringBuilder(s.length());
                    out.append(s, 0, i);
                }
                out.append((char) (c + ('a' - 'A')));
            } else if (out != null) {
                out.append(c);
            }
        }
        return out == null ? s : out.toString();
    }

    private static java.nio.charset.Charset standardCharset(String name) {
        if (!isLegalCharsetName(name)) return null;
        return STANDARD_CHARSETS.get(asciiLower(name));
    }

    private static volatile ClassLoader mixinCodeSourceLoader;
    private static volatile java.net.URL mixinCodeSourceLocation;

    private static java.net.URL spongeMixinLocation(ClassLoader parent) {
        if (parent == null) return null;
        if (mixinCodeSourceLoader == parent && mixinCodeSourceLocation != null) return mixinCodeSourceLocation;
        try {
            Class<?> boot = Class.forName("org.spongepowered.asm.launch.MixinBootstrap", false, parent);
            if (boot.getClassLoader() != parent) return null;
            var pd = boot.getProtectionDomain();
            var cs = pd == null ? null : pd.getCodeSource();
            var loc = cs == null ? null : cs.getLocation();
            if (loc != null) {
                mixinCodeSourceLoader = parent;
                mixinCodeSourceLocation = loc;
            }
            return loc;
        } catch (ClassNotFoundException | SecurityException e) {
            return null;
        }
    }

    private static boolean isAllowListedMixinField(String cls, String fieldName, String fieldTypeInternal) {
        return switch (cls) {
            case "org/spongepowered/asm/mixin/transformer/ext/Extensions" ->
                    (fieldName.equals("extensions") || fieldName.equals("activeExtensions"))
                            && fieldTypeInternal.equals("java/util/List");
            case "org/spongepowered/asm/mixin/transformer/TargetClassContext" ->
                    fieldName.equals("mixins") && fieldTypeInternal.equals("java/util/SortedSet");
            case "org/spongepowered/asm/mixin/transformer/MixinInfo$State" ->
                    fieldName.equals("classNode") && fieldTypeInternal.equals("org/objectweb/asm/tree/ClassNode");
            default -> false;
        };
    }

    private static volatile Object globalLog4jProperties;

    private static boolean isGlobalLog4jProperties(Object receiver) {
        if (receiver == null) return false;
        Object cached = globalLog4jProperties;
        if (cached != null) return receiver == cached;
        try {
            Object global = receiver.getClass().getMethod("getProperties").invoke(null);
            if (global != null) globalLog4jProperties = global;
            return receiver == global;
        } catch (ReflectiveOperationException e) {
            return true;
        }
    }

    private static volatile MethodHandle log4jTokenize;

    private static boolean hasLog4jTokens(ClassLoader loader, String key) {
        try {
            MethodHandle mh = log4jTokenize;
            if (mh == null) {
                ClassLoader cl = loader != null ? loader : Boundary.class.getClassLoader();
                Class<?> util = Class.forName("org.apache.logging.log4j.util.PropertySource$Util", false, cl);
                mh = MethodHandles.publicLookup().findStatic(util, "tokenize",
                        MethodType.methodType(java.util.List.class, CharSequence.class));
                log4jTokenize = mh;
            }
            java.util.List<?> tokens = (java.util.List<?>) mh.invokeExact((CharSequence) key);
            return tokens != null && !tokens.isEmpty();
        } catch (Throwable e) {
            // Fail closed if Log4j's tokenizer cannot be consulted.
            return true;
        }
    }

    private static boolean canLog4jReadKey(ClassLoader loader, String key) {
        if (key == null) return true;
        // calls-r3 re-review (M2): Log4j PropertiesUtil$Environment consults
        // EnvironmentPropertySource (System.getenv(key)) and PropertySource.Util.tokenize(key)
        // (matching log4j*, org.apache.logging.log4j.*, AsyncLogger*, and legacy cached names).
        // Count whenever the host environment defines key or Log4j tokenizes it.
        if (java.lang.System.getenv().containsKey(key)) return false;
        if (key.regionMatches(true, 0, "log4j", 0, 5)
                || key.regionMatches(true, 0, "org.apache.logging.", 0, 19)) {
            return false;
        }
        if (hasLog4jTokens(loader, key)) return false;
        return SystemProperties.canLibraryRead(loader, key);
    }

    /**
     * calls-r3 re-review (M2), calls-r4 ruling 1: Guava {@code StandardSystemProperty#toString()}
     * returns {@code key() + "=" + value()}, reading Decaf's host {@code System.getProperty}. Mod
     * code never gets a constant (every way to one is gated), so this is a backstop at the
     * indirect toString sites ({@code Object#toString}, {@code String.valueOf},
     * {@code Objects.toString}, {@code StringBuilder}/{@code StringBuffer#append},
     * {@code StringConcatFactory}): any constant counts, intrinsic or not.
     */
    public static void checkStandardSystemPropertyToString(Object operand) {
        if (!(operand instanceof Enum<?> e)) return;
        if (!standardSystemPropertyClass(e.getDeclaringClass())) return;
        counted(LibraryPolicy.STANDARD_SYSTEM_PROPERTY, "toString", "()Ljava/lang/String;", String.class);
    }

    /**
     * calls-r4 ruling 1: whether a value would hand mod code Guava's {@code StandardSystemProperty}:
     * the class or an array class of it, a {@code Class[]} holding one, a constant (or an array
     * of them), or a {@code MethodType} naming it. Compared by name, so the check never loads
     * the class.
     */
    static boolean exposesStandardSystemProperty(Object value) {
        if (value == null) return false;
        if (value instanceof Class<?> type) return standardSystemPropertyClass(type);
        if (value instanceof Class<?>[] types) {
            for (Class<?> type : types) if (type != null && standardSystemPropertyClass(type)) return true;
            return false;
        }
        if (value instanceof MethodType type) {
            if (standardSystemPropertyClass(type.returnType())) return true;
            for (Class<?> p : type.parameterArray()) if (standardSystemPropertyClass(p)) return true;
            return false;
        }
        if (value instanceof Enum<?> e && standardSystemPropertyClass(e.getDeclaringClass())) return true;
        return standardSystemPropertyClass(value.getClass());
    }

    private static boolean standardSystemPropertyClass(Class<?> type) {
        while (type.isArray()) type = type.getComponentType();
        return type.getName().equals("com.google.common.base.StandardSystemProperty");
    }

    /** R4 P1-2: pre-call check for library classLookup / bulkClassLookup string & list arguments. */
    private static boolean classLookupArgsTargetGameClass(ClassLoader loader, String owner, String name,
            String desc, boolean isStatic, Object[] args) {
        if (args == null) return false;
        boolean bulk = LibraryPolicy.bulkClassLookup(owner, name, desc);
        for (int i = isStatic ? 0 : 1; i < args.length; i++) {
            Object arg = args[i];
            if (arg instanceof String className) {
                if (classLookupNameTargetsGameClass(loader, className)) return true;
            } else if (bulk && arg instanceof Iterable<?> list) {
                if (!PURE_JDK_CONTAINERS.contains(arg.getClass().getName())) return true;
                for (Object elem : list) {
                    if (elem instanceof String className && classLookupNameTargetsGameClass(loader, className)) {
                        return true;
                    }
                }
            }
        }
        return false;
    }

    private static boolean classLookupNameTargetsGameClass(ClassLoader loader, String className) {
        if (className == null || className.isEmpty()) return false;
        // Commons Lang ClassUtils.getClass deletes whitespace and accepts trailing "[]" array syntax.
        String cleaned = className.replaceAll("\\p{javaWhitespace}+", "");
        int end = cleaned.length();
        while (end >= 2 && cleaned.startsWith("[]", end - 2)) end -= 2;
        return gameClassLookup(loader, cleaned.substring(0, end));
    }

    /** P2-B: whether a library class-lookup answer exposes a shimmed game class. */
    private static boolean exposesShimmedGameClass(Object value) {
        if (value == null) return false;
        if (value instanceof Class<?> type) return isShimmedGameClass(type);
        if (value instanceof Class<?>[] types) {
            for (Class<?> type : types) if (type != null && isShimmedGameClass(type)) return true;
            return false;
        }
        if (value instanceof MethodType type) {
            if (isShimmedGameClass(type.returnType())) return true;
            for (Class<?> p : type.parameterArray()) if (isShimmedGameClass(p)) return true;
            return false;
        }
        if (value instanceof Enum<?> e && isShimmedGameClass(e.getDeclaringClass())) return true;
        return isShimmedGameClass(value.getClass());
    }

    private static boolean log4jPropertyCallAllowed(ClassLoader loader, String methodName, Object[] args) {
        if (args.length < 2) return false;
        if (args[1] instanceof String key) {
            if (!canLog4jReadKey(loader, key)) return false;
            if (methodName.equals("getCharsetProperty")) {
                String value = java.lang.System.getProperty(key);
                if (value != null && standardCharset(value) == null) return false;
            }
            return true;
        }
        if (args[1] instanceof String[] prefixes) {
            String suffix = args.length > 2 && args[2] instanceof String s ? s : null;
            if (!canLog4jReadKey(loader, suffix)) return false;
            for (String prefix : prefixes) {
                if (!canLog4jReadKey(loader, prefix)) return false;
                if (prefix != null && suffix != null && !canLog4jReadKey(loader, prefix + suffix)) return false;
            }
            return true;
        }
        return false;
    }

    private static Action memberAction(Member m) {
        String name = m instanceof Constructor<?> ? "<init>" : m.getName();
        Class<?> owner = m.getDeclaringClass();
        String ownerName = internal(owner);
        if (m instanceof Field field) {
            if (ownerName.startsWith("org/spongepowered/asm/mixin/")) {
                return isAllowListedMixinField(ownerName, name, internal(field.getType()))
                        ? Action.PASS : Action.REFUSE;
            }
            if (Modifier.isStatic(field.getModifiers())
                    && LibraryPolicy.countedStaticField(ownerName, name, field.getType().descriptorString())) {
                return Action.COUNT;
            }
            if (!Policy.internal(ownerName) && !(owner == System.class && consoleField(name))) {
                return Action.PASS;
            }
        }
        return Policy.direct(ownerName, name, descriptor(m));
    }

    private static boolean consoleField(String name) {
        return name.equals("in") || name.equals("out") || name.equals("err");
    }

    private static String memberKey(Member m) {
        return internal(m.getDeclaringClass()) + "#" + (m instanceof Constructor<?> ? "<init>" : m.getName())
                + descriptor(m);
    }

    static String descriptor(Member m) {
        return switch (m) {
            case Method method -> MethodType.methodType(method.getReturnType(), method.getParameterTypes()).descriptorString();
            case Constructor<?> constructor -> MethodType.methodType(void.class, constructor.getParameterTypes()).descriptorString();
            case Field field -> field.getType().descriptorString();
            default -> throw new AssertionError("unknown reflection member");
        };
    }

    /**
     * The method the JVM selects for {@code name desc} on a receiver of class {@code owner}
     * (JVMS 5.4.6): the first declaration up the class chain, else the one non-abstract
     * method among the maximally specific superinterface methods.
     *
     * <p>H7 adversarial round 2: this took the first {@code getMethods()} match, which can be
     * a mod interface's abstract redeclaration instead of the JDK default the JVM runs. With
     * {@code class OrderBag implements PS, Collection}, where {@code PS} declares an abstract
     * {@code parallelStream()}, the boundary saw {@code PS}'s method (mod code, run directly)
     * while the JVM ran {@code Collection.parallelStream}: a real ForkJoin with no count.
     * Where the JVM would throw instead (two non-abstract candidates), a gated one is
     * returned, so the boundary applies its policy rather than run the call as written.
     */
    /**
     * H7 adversarial round 2: the declaration whose policy a selected {@code method} gets.
     * Decaf's runtime implements library and JDK interfaces for mods (the Mixin service a
     * mod reaches through {@code MixinService.getService()}), and a {@code decaf/rt} owner
     * itself always refuses. So a method Decaf declares answers with the policy of the
     * library or JDK method it implements, the one the mod's call names: a SELECT site on
     * {@code IMixinService#getBytecodeProvider} that reaches Decaf's {@code Service} passes,
     * as the direct call did. A Decaf method that implements nothing outside Decaf keeps
     * its own (refusing) declaration.
     */
    private static Method published(Method method) {
        if (method == null || !runtimeDeclared(method.getDeclaringClass())) return method;
        String desc = descriptor(method);
        Set<Class<?>> seen = new HashSet<>();
        Deque<Class<?>> queue = new ArrayDeque<>(List.of(method.getDeclaringClass()));
        while (!queue.isEmpty()) {
            Class<?> type = queue.poll();
            if (!seen.add(type)) continue;
            if (!runtimeDeclared(type)) {
                for (Method candidate : type.getDeclaredMethods()) {
                    int modifiers = candidate.getModifiers();
                    if (!Modifier.isStatic(modifiers) && !Modifier.isPrivate(modifiers)
                            && candidate.getName().equals(method.getName()) && descriptor(candidate).equals(desc)) {
                        return candidate;
                    }
                }
            }
            if (type.getSuperclass() != null) queue.add(type.getSuperclass());
            queue.addAll(List.of(type.getInterfaces()));
        }
        return method;
    }

    private static Method selected(Class<?> owner, String name, String desc) {
        for (Class<?> type = owner; type != null; type = type.getSuperclass()) {
            for (Method method : type.getDeclaredMethods()) {
                if (!Modifier.isPrivate(method.getModifiers()) && !Modifier.isStatic(method.getModifiers()) &&
                        method.getName().equals(name) && descriptor(method).equals(desc)) return method;
            }
        }
        List<Method> candidates = new ArrayList<>();
        Set<Class<?>> seen = new HashSet<>();
        Deque<Class<?>> queue = new ArrayDeque<>();
        for (Class<?> type = owner; type != null; type = type.getSuperclass()) queue.addAll(List.of(type.getInterfaces()));
        while (!queue.isEmpty()) {
            Class<?> iface = queue.poll();
            if (!seen.add(iface)) continue;
            for (Method method : iface.getDeclaredMethods()) {
                if (!Modifier.isPrivate(method.getModifiers()) && !Modifier.isStatic(method.getModifiers()) &&
                        method.getName().equals(name) && descriptor(method).equals(desc)) candidates.add(method);
            }
            queue.addAll(List.of(iface.getInterfaces()));
        }
        // Maximally specific: no other candidate is declared in a subinterface of this one's.
        List<Method> concrete = new ArrayList<>();
        for (Method method : candidates) {
            Class<?> declaring = method.getDeclaringClass();
            boolean shadowed = candidates.stream().anyMatch(other -> other.getDeclaringClass() != declaring &&
                    declaring.isAssignableFrom(other.getDeclaringClass()));
            if (!shadowed && !Modifier.isAbstract(method.getModifiers())) concrete.add(method);
        }
        if (concrete.size() > 1) {
            for (Method method : concrete) {
                if (Policy.trusted(internal(method.getDeclaringClass())) && memberAction(method) != Action.PASS) return method;
            }
        }
        return concrete.isEmpty() ? null : concrete.get(0);
    }

    private static Action action(Class<?> owner, String member, String descriptor) {
        Action direct = Policy.direct(internal(owner), member, descriptor);
        if (direct != Action.PASS || member.equals("<init>") || !descriptor.startsWith("(")) return direct;
        for (Class<?> type = owner; type != null; type = type.getSuperclass()) {
            for (Method method : type.getDeclaredMethods()) {
                if (method.getName().equals(member) && descriptor(method).equals(descriptor)) {
                    return memberAction(method);
                }
            }
        }
        Method inherited = selected(owner, member, descriptor);
        return inherited == null ? direct : memberAction(inherited);
    }

    private static String internal(Class<?> type) {
        return type.getName().replace('.', '/');
    }

    /**
     * The count of an immediately discarded explicit-executor
     * {@code CompletableFuture.runAsync(Runnable, Executor)} (Rewrite.discardRun consumed the
     * POP) on an executor that is not a real supervised pool: neither the executor nor the task
     * is invoked. The answer is void (the omitted work counted, nothing left to refuse on use)
     * only for a real task on the exact open model pool ({@link InlineExecutor#discard}, which
     * then refuses that service's later work). Otherwise the declared CompletableFuture, which
     * has no placeholder, so the call refuses. A real supervised pool runs the task instead
     * ({@link ModThreads#futureCall}).
     */
    static Object discardedRunCount(String owner, String name, String desc, Object[] args) {
        Class<?> answer = args.length == 2 && args[0] instanceof Runnable
                && !decaf.rt.Placeholders.isPlaceholder(args[0])
                && args[1] != null && args[1].getClass() == InlineExecutor.class
                && ((InlineExecutor) args[1]).discard()
                ? void.class : java.util.concurrent.CompletableFuture.class;
        return counted(owner, name, desc, answer, operandTier(owner, name, desc, args));
    }

    /** Whether {@code name} is the pinned parent jar's: only its reviewed members are answered
     * (LibraryPolicy's two string operations and CommonsFiles).
     * A mod copy makes the launch ambiguous, even if Decaf would resolve the parent first. */
    static boolean pinnedCommonsIo(ClassLoader caller, String name) {
        if (!(caller instanceof ModClassLoader loader)) return false;
        try {
            if (loader.findResource(name.replace('.', '/') + ".class") != null) return false;
            Class<?> type = Class.forName(name, false, loader);
            if (type.getClassLoader() != Boundary.class.getClassLoader()) return false;
            var source = type.getProtectionDomain().getCodeSource();
            if (source == null || !"file".equals(source.getLocation().getProtocol())) return false;
            var jar = java.nio.file.Path.of(source.getLocation().toURI());
            if (!java.nio.file.Files.isRegularFile(jar, java.nio.file.LinkOption.NOFOLLOW_LINKS)) return false;
            try (var in = java.nio.file.Files.newInputStream(jar)) {
                return Sha256.hex(in.readNBytes(563971 + 1)).equals(
                        "df90bba0fe3cb586b7f164e78fe8f8f4da3f2dd5c27fa645f888100ccc25dd72");
            }
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    // Preserve the destinations of known file operations even when the
    // normal whole-file model declined the call. Never ask a mod for a path.
    static Object countedWithOperands(String owner, String name, String desc, Class<?> result, Object[] args) {
        String[] paths = null;
        if (owner.equals("java/nio/file/Files") && (name.equals("move") || name.equals("copy"))) {
            if (desc.startsWith("(Ljava/nio/file/Path;Ljava/nio/file/Path;")) {
                paths = Models.plainPaths(args, 0, 2);
                // A copy only reads its source. Both must be JDK paths before the
                // effect is confined, since a mod's own Path could run its code.
                if (paths != null && name.equals("copy")) paths = new String[] {paths[1]};
            } else if (desc.startsWith("(Ljava/io/InputStream;Ljava/nio/file/Path;")) {
                paths = Models.plainPaths(args, 1, 1);
            }
        } else if (owner.equals("java/nio/file/Files") && name.equals("createTempFile")
                && desc.startsWith("(Ljava/nio/file/Path;")
                && args[3] instanceof Object[] attributes && attributes.length == 0) {
            // The new name is unknown but it is in this directory. An attribute
            // could be the mod's, so any keeps the unconfined effect.
            paths = Models.plainPaths(args, 0, 1);
        } else if (owner.equals("org/apache/commons/io/FileUtils")
                && name.equals("write") && desc.startsWith("(Ljava/io/File;")) {
            paths = Models.plainPaths(args, 0, 1);
        }
        return countedAt(owner, name, desc, result, args, paths);
    }

    /**
     * Counted, naming the only {@code paths} the call could have changed. The caller proved that
     * from its operands. {@code null}: it could not, and every declared file is unknown.
     */
    static Object countedAt(String owner, String name, String desc, Class<?> result, Object[] args, String[] paths) {
        int shape = count(owner, name, desc, operandTier(owner, name, desc, args), paths);
        return neutral(shape, owner, name, desc, result);
    }

    static Object counted(String owner, String name, String desc, Class<?> result) {
        return counted(owner, name, desc, result, OTHER);
    }

    /** {@link #counted(String, String, String, Class)} for operands of a known {@link #count} tier. */
    static Object counted(String owner, String name, String desc, Class<?> result, int tier) {
        return neutral(count(owner, name, desc, tier), owner, name, desc, result);
    }

    /**
     * H10 in-game round 4: {@link #count} for a call {@link GameCommands} argued file-inert,
     * which leaves the file model's epoch alone ({@code sandbox.rs}, {@code count_file_inert}).
     */
    static native int countFileInert(String owner, String name, String desc);

    /**
     * A lookup by name found {@code internal} and would initialize it, but the caller gets it as it
     * is. In the real game its initializer runs now ({@code bridge/bootstrap_hold.rs}).
     */
    static native void initializedByName(String internal);

    /** {@link RealLoads}. Like {@link #initializedByName}, it takes no lock but its own. */
    static native void realLaunchSign(int kind, String what);

    /**
     * Where the reference launch's class path, apart from the mods' jars, may hold the resource
     * {@code name}: the bits {@link ClassResources} reads ({@code loader/launch_classpath.rs}).
     */
    static native int launchSources(String name);

    /**
     * P2-3: whether {@code internal} is in a game or Fabric API package whose real classes live in
     * Minecraft's or Fabric API's jar rather than in a mod jar. Excludes Fabric Loader API
     * ({@code net/fabricmc/api/}, {@code net/fabricmc/loader/}), which Decaf serves verbatim.
     */
    private static boolean isGameClassName(String internal) {
        return internal.startsWith("net/minecraft/")
                || internal.startsWith("com/mojang/")
                || internal.startsWith("net/fabricmc/fabric/");
    }

    /**
     * P2-3: whether a request for class bytes ({@code getClassNode}, {@code getResourceAsStream},
     * {@code getResource}, {@code getResources}, {@code getSystemResource*}) of {@code className}
     * is answered from a Decaf shim or cannot be found for a game or Fabric Loader internal class
     * (not already proven absent on this side). Real mod classes, JDK classes, and real parent
     * libraries (e.g. {@code com/mojang/brigadier/*}) answer {@code false}.
     */
    static boolean gameOrShimBytes(ClassLoader loader, String className) {
        if (className == null || className.isEmpty()) return false;
        ModClassLoader mcl = loader instanceof ModClassLoader m ? m
                : decaf.rt.Driver.loader instanceof ModClassLoader m ? m : null;
        if (mcl == null) return false;
        String internal = DecafNames.normalized(DecafNames.element(className).replace('.', '/'));
        if (mcl.isAbsentOnSide(internal)) return false;
        if (mcl.isShim(internal)) return true;
        return (isGameClassName(internal) || internal.startsWith("net/fabricmc/loader/"))
                && mcl.getResource(internal + ".class") == null;
    }

    /**
     * P2-3 / P1-2: whether a class lookup ({@code findClass}, {@code Class.forName},
     * {@code ClassLoader.loadClass}, {@code Lookup.findClass}) of {@code className} resolves a
     * game class from a shim or misses an unshimmed game or Fabric Loader internal class (not
     * proven absent on this side). Present Fabric Loader API classes ({@code net/fabricmc/api/*},
     * present {@code net/fabricmc/loader/*}) are served verbatim and answer {@code false}.
     */
    static boolean gameClassLookup(ClassLoader loader, String className) {
        if (className == null || className.isEmpty()) return false;
        ModClassLoader mcl = loader instanceof ModClassLoader m ? m
                : decaf.rt.Driver.loader instanceof ModClassLoader m ? m : null;
        if (mcl == null) return false;
        String internal = DecafNames.normalized(DecafNames.element(className).replace('.', '/'));
        if (mcl.isAbsentOnSide(internal)) return false;
        if (isGameClassName(internal)) {
            return mcl.isShim(internal) || mcl.getResource(internal + ".class") == null;
        }
        return internal.startsWith("net/fabricmc/loader/") && mcl.getResource(internal + ".class") == null;
    }

    /** P2-1: whether a JVM descriptor names any class matching {@link #gameClassLookup}. */
    static boolean descriptorGameClassLookup(ClassLoader loader, String descriptor) {
        return DecafNames.namesType(descriptor, type -> gameClassLookup(loader, type));
    }

    /**
     * P1-2: when {@link ModClassLoader#loadClass} fails with {@code ClassNotFoundException} inside
     * a Mixin config plugin window for an unshimmed game class or absent Fabric Loader internal
     * class (direct bytecode {@code ldc}/reference or dynamic lookup), count file-inertly inside
     * the window immediately so {@code Decisions.window} attributes it before {@code Counted.decided}.
     */
    public static boolean countMissingPluginLoad(String binaryName) {
        if (binaryName == null || binaryName.isEmpty()) return false;
        ModClassLoader mcl = decaf.rt.Driver.loader instanceof ModClassLoader m ? m : null;
        if (mcl == null) return false;
        String internal = DecafNames.normalized(DecafNames.element(binaryName).replace('.', '/'));
        if (mcl.isAbsentOnSide(internal)) return false;
        if (!isGameClassName(internal) && !internal.startsWith("net/fabricmc/loader/")) return false;
        countInert(internal, "<load>", "()V");
        return true;
    }

    /**
     * File-inert {@link #count} that still notifies {@link PluginCalls} so a read-only Mixin
     * query counted during selection attributes to its plugin window without poisoning the file
     * model's epoch for unrelated mods.
     */
    static int countInert(String owner, String name, String desc) {
        PluginCalls.counted(owner + "#" + name + desc);
        int shape = countFileInert(owner, name, desc);
        if (shape == LATE_COUNT) throw decaf.rt.Refused.alreadyCounted(owner + "#" + name + desc + ": post-close count");
        return shape;
    }

    /**
     * {@link #countInert} for a call whose answer the caller makes itself: a value the mod can use,
     * that is not the reference launch's. From here every number the mod computes may rest on it, as
     * after a counted number. Answers {@link #sessionSkips} from right before this count.
     */
    static long countValue(String owner, String name, String desc) {
        PluginCalls.counted(owner + "#" + name + desc);
        long before = countValueNative(owner, name, desc);
        if (before == LATE_COUNT) throw decaf.rt.Refused.alreadyCounted(owner + "#" + name + desc + ": post-close count");
        return before;
    }

    private static native long countValueNative(String owner, String name, String desc);

    /** {@link #counted(String, String, String, Class)} through {@link #countInert}. */
    static Object countedInert(String owner, String name, String desc, Class<?> result) {
        return neutral(countInert(owner, name, desc), owner, name, desc, result);
    }

    /** {@link #counted(String, String, String, Class)} through {@link #countFileInert}. */
    static Object countedFileInert(String owner, String name, String desc, Class<?> result) {
        int shape = countFileInert(owner, name, desc);
        if (shape == LATE_COUNT) throw decaf.rt.Refused.alreadyCounted(owner + "#" + name + desc + ": post-close count");
        return neutral(shape, owner, name, desc, result);
    }

    /** The neutral answer of a counted call of {@code shape} ({@link #count}). */
    private static Object neutral(int shape, String owner, String name, String desc, Class<?> result) {
        if (shape == PLACEHOLDER && !result.isPrimitive()) {
            // H2 (docs/hotspot/bridge.md, "Placeholders"): a placeholder of the declared type
            // that refuses every use, or, when the type cannot have one, the refusal at return.
            return decaf.rt.Placeholders.forCall(result, owner, name, desc);
        }
        if (shape == 4 && result.isArray()) return Array.newInstance(result.getComponentType(), 0);
        if (shape == 1) {
            if (result.isAssignableFrom(ArrayList.class)) return new ArrayList<>();
            if (result.isAssignableFrom(java.util.LinkedList.class)) return new java.util.LinkedList<>();
            if (result.isAssignableFrom(java.util.concurrent.LinkedBlockingDeque.class))
                return new java.util.concurrent.LinkedBlockingDeque<>();
            if (result == java.util.concurrent.CopyOnWriteArrayList.class)
                return new java.util.concurrent.CopyOnWriteArrayList<>();
            if (result == java.util.Stack.class) return new java.util.Stack<>();
            if (result == java.util.Vector.class) return new java.util.Vector<>();
        }
        if (shape == 2) {
            if (result.isAssignableFrom(java.util.LinkedHashSet.class)) return new java.util.LinkedHashSet<>();
            if (result.isAssignableFrom(java.util.TreeSet.class)) return new java.util.TreeSet<>();
            if (result == java.util.concurrent.CopyOnWriteArraySet.class)
                return new java.util.concurrent.CopyOnWriteArraySet<>();
            if (result == java.util.concurrent.ConcurrentSkipListSet.class)
                return new java.util.concurrent.ConcurrentSkipListSet<>();
        }
        if (shape == 3) {
            if (result.isAssignableFrom(java.util.LinkedHashMap.class)) return new java.util.LinkedHashMap<>();
            if (result.isAssignableFrom(java.util.TreeMap.class)) return new java.util.TreeMap<>();
            if (result.isAssignableFrom(java.util.concurrent.ConcurrentHashMap.class))
                return new java.util.concurrent.ConcurrentHashMap<>();
            if (result == java.util.concurrent.ConcurrentSkipListMap.class)
                return new java.util.concurrent.ConcurrentSkipListMap<>();
            if (result == java.util.Properties.class) return new java.util.Properties();
            if (result == java.util.Hashtable.class) return new java.util.Hashtable<>();
            if (result == java.util.WeakHashMap.class) return new java.util.WeakHashMap<>();
            if (result == java.util.IdentityHashMap.class) return new java.util.IdentityHashMap<>();
        }
        if (result == boolean.class) return false;
        if (result == char.class) return (char) 0;
        if (result == byte.class) return (byte) 0;
        if (result == short.class) return (short) 0;
        if (result == int.class) return 0;
        if (result == long.class) return 0L;
        if (result == float.class) return 0F;
        if (result == double.class) return 0D;
        return null;
    }
}

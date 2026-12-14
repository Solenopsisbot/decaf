package decaf.rt.sandbox;

import decaf.rt.Bridge;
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
import java.util.List;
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
        static final MethodHandle RUNS_DIRECT;
        static final MethodHandle NOT_MIXIN_SERVICE_CLASS;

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
                RUNS_DIRECT = lookup.findVirtual(Site.class, "runsDirect",
                        MethodType.methodType(boolean.class, Object.class));
                NOT_MIXIN_SERVICE_CLASS = lookup.findStatic(Boundary.class, "notMixinServiceClass",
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
        int shape = countNative(owner, name, desc, tier);
        if (shape == LATE_COUNT) throw decaf.rt.Refused.alreadyCounted(owner + "#" + name + desc + ": post-close count");
        return shape;
    }

    // Only a supervision operation with no host result can ignore a late
    // shape. Every other caller must refuse instead of fabricating an answer.
    private static final int LATE_COUNT = -2;
    static native int countNative(String owner, String name, String desc, int tier);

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
     */
    private static final class ConsoleStream extends PrintStream {
        private static final OutputStream SINK = new OutputStream() {
            @Override public void write(int b) {
                writeConsole(new String(new byte[] {(byte) b}, StandardCharsets.UTF_8));
            }
            @Override public void write(byte[] bytes, int offset, int length) {
                Objects.checkFromIndexSize(offset, length, bytes.length);
                writeConsole(new String(bytes, offset, length, StandardCharsets.UTF_8));
            }
        };

        ConsoleStream() {
            super(SINK, false, StandardCharsets.UTF_8);
        }

        private synchronized void emit(String text) {
            writeConsole(text);
        }

        @Override public void flush() {}
        @Override public void close() {}

        @Override public synchronized void write(int b) {
            writeConsole(new String(new byte[] {(byte) b}, StandardCharsets.UTF_8));
        }
        @Override public synchronized void write(byte[] buf, int off, int len) {
            Objects.checkFromIndexSize(off, len, buf.length);
            writeConsole(new String(buf, off, len, StandardCharsets.UTF_8));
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
    private static final PrintStream CONSOLE_OUT = new ConsoleStream();
    private static final PrintStream CONSOLE_ERR = new ConsoleStream();

    public static PrintStream console(boolean error) {
        return error ? CONSOLE_ERR : CONSOLE_OUT;
    }
    public static native int refusalCount();
    /** Realpack-r16: the session's counted host calls so far; -1 when there is no session. */
    static native long countedCalls();
    /**
     * Realpack-r16 review B2: whole-file model calls and file-stream calls so far, on any thread
     * ({@code FILE_CALLS} in {@code sandbox.rs}).
     */
    static native long fileCalls();
    public static native String refusalAt(int index);
    public static native void logRefusal(String message);
    /** H2: a refusal of a use the host already counted, seen by {@link #stageGuard} only. */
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

    /** realpack-r6 NB1: the rewrite's hook after a mod's JUL handler constructor (JulErrors). */
    public static void containHandler(java.util.logging.Handler handler) {
        JulErrors.contain(handler);
    }

    public static void checkInlineConstructor(String key) {
        if (InlineExecutor.inTask()) throw Bridge.refuse(key);
    }

    public static Object castExecutor(Object value) {
        if (!(value instanceof InlineExecutor executor)) return value;
        count("java/util/concurrent/ThreadPoolExecutor", "<checkcast>",
                "(Ljava/lang/Object;)Ljava/util/concurrent/ThreadPoolExecutor;");
        var pool = new ThreadPoolExecutor(0, 1, 0, java.util.concurrent.TimeUnit.SECONDS,
                new java.util.concurrent.LinkedBlockingQueue<>());
        InlineExecutor.linkPool(pool, executor);
        return pool;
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

    public static void unseededDate() {
        count("java/util/Date", "<init>", "()V");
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

    private static boolean notMixinServiceClass(Object receiver) {
        return !isMixinServiceClass(receiver);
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
            } else if (plan == Action.GUARD && kind != 1 && owner.equals("java/lang/Class")
                    && !name.equals("newInstance")) {
                // Realpack-r20 (Policy.serviceClassExact): a `Class` member that may differ on
                // the Mixin service's class runs as written on every other receiver.
                MethodHandle test = Handles.NOT_MIXIN_SERVICE_CLASS
                        .asType(MethodType.methodType(boolean.class, type.parameterType(0)));
                callSite = new ConstantCallSite(MethodHandles.guardWithTest(test, original.asType(type), slow));
            } else {
                callSite = new ConstantCallSite(slow);
            }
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

        Object invoke(Object[] args) throws Throwable {
            if (!isStatic && args[0] == null) return nullTarget().invokeWithArguments(args);
            // H2: a counted call's placeholder as the receiver of a gated JDK member is a use,
            // refused as the interpreter refuses an unknown receiver, before any plan runs.
            if (!isStatic && decaf.rt.Placeholders.isPlaceholder(args[0])) {
                throw decaf.rt.Placeholders.used(args[0], owner + "#" + name + desc);
            }
            // realpack-r16 (AsyncFiles): a deferred nightconfig write handler runs at the first
            // mod call site where this thread holds nothing it could need; `Object.wait()` on its
            // own guard runs it as the real wait would (released, notified), and its own
            // `notify` on that guard, which no thread waits on, has no effect.
            if (plan == Action.COUNT && !isStatic && owner.equals("java/lang/Object") && desc.equals("()V")) {
                if (name.equals("wait") && AsyncFiles.waitOn(args[0])) return null;
                if ((name.equals("notify") || name.equals("notifyAll")) && AsyncFiles.notifyFromHandler(args[0])) {
                    return null;
                }
            }
            if (AsyncFiles.any()) AsyncFiles.drainIfFree();
            return switch (plan) {
                case COUNT -> {
                    if (!isStatic && args[0] instanceof SystemProperties.OverlayProperties table
                            && name.equals("loadFromXML") && desc.equals("(Ljava/io/InputStream;)V")) {
                        table.skippedMutation();
                    }
                    // A store into a stand-in stream makes only that file unknown.
                    if (FileStreams.storeIntoStandIn(owner, name, desc, args)) yield FileStreams.store(args);
                    yield counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
                case REFUSE -> throw Bridge.refuse(owner + "#" + name + desc);
                case MODEL -> GameMarkers.lookup(owner, name)
                        ? GameMarkers.invoke(lookup.lookupClass().getClassLoader(), owner, name, desc, args)
                        : MojangLogging.modeled(owner, name, desc)
                        ? MojangLogging.getLogger(lookup.lookupClass(), owner, name, desc)
                        : Models.invoke(lookup.lookupClass().getClassLoader(), owner, name, desc, args);
                case GUARD -> guarded(args);
                case PASS, INIT, SELECT -> throw new AssertionError("unclassified sandbox site");
            };
        }

        private Object guarded(Object[] args) throws Throwable {
            Object receiver = isStatic ? null : args[0];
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
                        if (!realMixinAccessibleMember(member)) requireLocal(member.getDeclaringClass());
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
                    var decision = reflectionRule(member).decision(target);
                    if (decision.denied) throw Bridge.refuse(memberKey(decision.member));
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
                        // A counted reflective call may be any member: it sets the epoch
                        // (review round 5: reflection is on no allow-list).
                        return counted(owner, name, desc, result);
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
            } else if (receiver instanceof MethodHandles.Lookup lk) {
                boolean mixinLookup = internal(DecafNames.element(lk.lookupClass())).startsWith("org/spongepowered/asm/mixin/");
                // Re-review 2 B3: `findClass` resolves a name in the lookup class's loader, where
                // Decaf's runtime is parent-first: by any spelling, refused.
                if (name.equals("findClass") && args[1] instanceof String className && DecafNames.unsupportedLookup(className)) {
                    throw Bridge.refuse(owner + "#" + name + desc + " " + className);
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
                    } else if (memberAction(target) != Action.PASS || shim(target.getDeclaringClass())) {
                        if (name.equals("unreflect") && target instanceof Method method
                                && conditionalLibraryMethod(method.getDeclaringClass(), method.getName(), descriptor(method))) {
                            return guardedHandle(lk, args, method.getDeclaringClass(), method.getName(),
                                    descriptor(method), Modifier.isStatic(method.getModifiers()), Action.GUARD);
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
                    } else if (action(target, member, type) != Action.PASS || shim(target)) {
                        if ((name.equals("findVirtual") || name.equals("findStatic"))
                                && conditionalLibraryMethod(target, member, type)) {
                            return guardedHandle(lk, args, target, member, type, name.equals("findStatic"), Action.GUARD);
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
                }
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
            } else if (isStatic && owner.equals("java/lang/invoke/MethodHandles")) {
                Class<?> target = (Class<?>) args[0];
                if (!isRealMixinLookupTarget(target)) requireLocal(target);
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
            } else if (owner.equals("java/lang/Class") && !name.equals("newInstance") && isMixinServiceClass(receiver)) {
                // Realpack-r20: what reflection sees of the Mixin service's class beyond its
                // name and shape (Policy.serviceClassExact) is Decaf's: counted.
                return counted(owner, name, desc, result);
            } else if (Policy.classLoaderLookup(owner, name)) {
                // Re-review 2 B3: every loader a mod reaches delegates `decaf.` names to Decaf's
                // runtime (parent-first, FabricClassLoader), arrays through their element. Knot
                // has no such class. Any name argument counts (`findClass(module, name)`).
                for (int i = isStatic ? 0 : 1; i < args.length; i++) {
                    if (args[i] instanceof String className && DecafNames.unsupportedLookup(className)) {
                        throw Bridge.refuse(owner + "#" + name + desc + " " + className);
                    }
                }
            } else if (owner.equals("java/lang/invoke/MethodType")) {
                if (args[0] instanceof String descriptor && DecafNames.unsupportedDescriptor(descriptor)) {
                    throw Bridge.refuse(owner + "#" + name + desc + " " + descriptor);
                }
            } else if (name.equals("resolveConstantDesc") && owner.startsWith("java/lang/constant/")) {
                // A class or method type descriptor resolves every class it names; the other
                // constant descriptors' owners are refused (Policy), so one reached through
                // `ConstantDesc` is too.
                String descriptor = receiver instanceof java.lang.constant.ClassDesc cd ? cd.descriptorString()
                        : receiver instanceof java.lang.constant.MethodTypeDesc md ? md.descriptorString() : null;
                if (descriptor == null && receiver instanceof java.lang.constant.ConstantDesc
                        && !(receiver instanceof String || receiver instanceof Number)) {
                    throw Bridge.refuse(owner + "#" + name + desc);
                }
                if (descriptor != null && DecafNames.unsupportedDescriptor(descriptor)) {
                    throw Bridge.refuse(owner + "#" + name + desc + " " + descriptor);
                }
            } else if (receiver instanceof Class<?> target && name.equals("newInstance")) {
                if (action(target, "<init>", "()V") != Action.PASS || shim(target)) {
                    throw Bridge.refuse(internal(target) + "#<init>()V");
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
            } else if (owner.equals("java/util/concurrent/ScheduledThreadPoolExecutor")) {
                // Policy flag getters/setters only on the exact JDK class; mod subclasses stay counted.
                if (receiver.getClass() != java.util.concurrent.ScheduledThreadPoolExecutor.class) {
                    return counted(owner, name, desc, result, operandTier(owner, name, desc, args));
                }
            } else if (receiver instanceof Executor || receiver instanceof ThreadFactory ||
                    receiver instanceof java.net.http.HttpClient || receiver instanceof java.net.http.HttpClient.Builder) {
                if (receiver.getClass() == ThreadPoolExecutor.class) {
                    // JDK construction validates the parameters but creates no workers.
                    // Work through the Executor interface uses the interpreter's inline rule.
                    args[0] = InlineExecutor.forPool((ThreadPoolExecutor) receiver);
                } else if (!Models.isLocalModel(receiver)) {
                    return counted(owner, name, desc, result);
                }
            }
            Object answer = (Object) originalArray.invokeExact(args);
            // calls-r4 ruling 1: every name-to-class route (ClassLoader#loadClass and find*,
            // MethodType.fromMethodDescriptorString, resolveConstantDesc, Lookup#findClass, a
            // library member returning Class) is GUARD; none may hand mod code Guava's
            // StandardSystemProperty, an array class of it, a constant or a MethodType naming it.
            if (exposesStandardSystemProperty(answer)) return counted(owner, name, desc, result);
            // Commons Lang 3.20.0 builds a fresh list, with null for unresolved names.
            // Never traverse arbitrary mod-supplied results.
            if (isStatic && LibraryPolicy.bulkClassLookup(owner, name, desc) && answer instanceof List<?> classes) {
                for (Object entry : classes) {
                    if (exposesStandardSystemProperty(entry)) return counted(owner, name, desc, result);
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

        // Match Rewrite.resolvedSite for a passing virtual call through a JDK interface.
        private static boolean selectsInterface(Class<?> target, String member, String desc) {
            String owner = internal(target);
            return target.isInterface() && Policy.jdk(owner) && GatedMembers.interfaceSelects(owner, member, desc);
        }

        private boolean conditionalLibraryMethod(Class<?> target, String member, String desc) {
            String owner = internal(target);
            return !shim(target) && LibraryPolicy.inlineOnly(owner, member, desc)
                    && LibraryPolicy.action(owner, member, desc) == Action.GUARD;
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
            return invocation.withVarargs(handle.isVarargsCollector());
        }

        private static Object checkedMessage(Object receiver) {
            ModThreads.checkLogMessage(receiver, null, "getFormattedMessage");
            return receiver;
        }

        private boolean reflectionPasses(Member member, Object receiver) {
            if (member == null || FileStreams.standIn(receiver)) return false;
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
                    return receiver instanceof Class<?> && !isMixinServiceClass(receiver);
                }
                // Object.getClass is final, so reflective invocation never selects an override
                // and never runs the direct call's FileStreams.jdkClass filter.
                if (action == Action.PASS) return !(member.getDeclaringClass() == Object.class
                        && member.getName().equals("getClass") && isMixinLogger(receiver));
                String owner = internal(member.getDeclaringClass());
                if (InlineExecutor.inTask()) return false;
                if (Policy.inlineIdentity(owner, member.getName())) return true;
                if (action != Action.GUARD && action != Action.INIT) return false;
                String name = member instanceof Constructor<?> ? "<init>" : member.getName();
                return LibraryPolicy.inlineOnly(owner, name, descriptor(member));
            }
        }

        private MemberDecision memberDecision(Member member) {
            Class<?> owner = member.getDeclaringClass();
            boolean shim = shim(owner);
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
            return new MemberDecision(member, memberAction(member),
                    mixinFieldDenied || (shim && !constant) || Policy.internal(internal(owner)));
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
                if (direct.denied || !virtual || receiver == null ||
                        receiver.getClass() == owner || !owner.isInstance(receiver)) return direct;
                return receivers.get(receiver.getClass());
            }
        }

        private boolean shim(Class<?> type) {
            return lookup.lookupClass().getClassLoader() instanceof ModClassLoader loader && loader.isShim(internal(type));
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

    private static String descriptor(Member m) {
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

    static Object counted(String owner, String name, String desc, Class<?> result) {
        return counted(owner, name, desc, result, OTHER);
    }

    /** {@link #counted(String, String, String, Class)} for operands of a known {@link #count} tier. */
    static Object counted(String owner, String name, String desc, Class<?> result, int tier) {
        int shape = count(owner, name, desc, tier);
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

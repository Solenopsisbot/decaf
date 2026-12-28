package decaf.rt.sandbox;

import decaf.rt.Bridge;
import decaf.rt.Placeholders;
import java.io.File;
import java.io.FileDescriptor;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.FileReader;
import java.io.FileWriter;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.invoke.MethodType;
import java.lang.ref.PhantomReference;
import java.lang.ref.ReferenceQueue;
import java.nio.CharBuffer;
import java.nio.channels.FileChannel;
import java.nio.charset.Charset;
import java.nio.file.LinkOption;
import java.nio.file.NoSuchFileException;
import java.nio.file.OpenOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * H6 (docs/hotspot/sandbox.md, "File streams"): JDK file streams for mod code, answered by the
 * interpreter's own file model.
 *
 * <p>The interpreter answers {@code new FileOutputStream(file)}, {@code FileInputStream},
 * {@code FileWriter}, {@code FileReader} and {@code Files.newOutputStream}/{@code newInputStream}
 * from its virtual file system, keeping each stream's open file, position and closed flag in its
 * runtime. On HotSpot, {@link Rewrite} turns a mod's {@code new FileOutputStream(...)} into
 * {@code new FileStreams.Output(...)}, the same for the other three, and {@link Models} answers
 * the two {@code Files} factories with {@link ChannelOutput} and {@link ChannelInput}. Each of
 * these is a subclass of the JDK type that never opens a host file: its constructor hands the JDK
 * superclass an invalid {@link FileDescriptor} (no system call), and it overrides every public,
 * non-final method of the JDK class. Each override runs the same member, by the same owner, name
 * and descriptor, through {@code Boundary.io} in the model session (H4's {@code HostSession}),
 * where the interpreter's {@code invoke_io} answers it, counts it, or throws its exception. So a
 * mod, and a real JDK wrapper around the stream ({@code OutputStreamWriter}, {@code
 * BufferedReader}, Gson), get the interpreter's answer for every member they can reach.
 *
 * <p>The interpreter's stream object is named by its marker, which the Java object keeps. The
 * session holds it until the Java object is collected: a {@link PhantomReference} queues the
 * marker, and the next {@code Boundary.io} call tells the session to drop that stream's rows.
 *
 * <p>Where an override composes the interpreter's answers instead of passing the member through,
 * the JDK defines the member that way and the interpreter has no model for it, so the
 * composition is the JDK's own answer; each such method says so.
 */
public final class FileStreams {
    private FileStreams() {}

    /** {@code Boundary.io}'s answer for a counted call whose interpreter answer is a placeholder. */
    static final Object COUNTED = new Object();

    /** {@code Boundary.io}'s answer for a constructor whose open finds no file, or no folder to create one in. */
    static final Object MISSING = new Object();

    /**
     * The text the JDK puts after a path that is not there, as {@code open} fails in this process:
     * {@code strerror}'s, in the launch's own locale. The JDK makes it here for a path of ours.
     * Null where it cannot be read so (Windows words a missing file and a missing folder apart).
     */
    private static final class NotThere {
        static final String REASON = reason();

        private static String reason() {
            if (File.separatorChar != '/') return null;
            String absent = "/decaf-no-such-folder/file";
            try (var in = new FileInputStream(absent)) {
                return null;
            } catch (IOException e) {
                String text = e.getMessage();
                return text != null && text.startsWith(absent + " (") && text.endsWith(")")
                        ? text.substring(absent.length()) : null;
            }
        }
    }

    static final int VIRTUAL = 0;
    static final int STATIC = 1;
    static final int CONSTRUCTOR = 2;
    /** Review round 3: decide the member without running it (sandbox.rs {@code IO_VERDICT}). */
    static final int VERDICT = 3;
    /** Review round 3: the stream was reached by reflection (sandbox.rs {@code IO_POISON}). */
    static final int POISON = 4;
    /**
     * Realpack-r18: a counted {@code Properties.store} ran into this stream, so its file holds
     * the host clock (sandbox.rs {@code IO_SCOPED}). The file's contents are unknown; nothing
     * else is.
     */
    static final int SCOPED = 5;

    private static final ReferenceQueue<Object> COLLECTED = new ReferenceQueue<>();
    private static final Set<Tracked> LIVE = ConcurrentHashMap.newKeySet();

    private static final class Tracked extends PhantomReference<Object> {
        final String marker;

        Tracked(Object stream, String marker) {
            super(stream, COLLECTED);
            this.marker = marker;
        }
    }

    /** The JDK classes whose construction {@link Rewrite} turns into these, by internal name. */
    static String modelledClass(String owner) {
        return switch (owner) {
            case "java/io/FileOutputStream" -> "decaf/rt/sandbox/FileStreams$Output";
            case "java/io/FileInputStream" -> "decaf/rt/sandbox/FileStreams$Input";
            case "java/io/FileWriter" -> "decaf/rt/sandbox/FileStreams$TextOutput";
            case "java/io/FileReader" -> "decaf/rt/sandbox/FileStreams$TextInput";
            default -> null;
        };
    }

    /** Whether {@code receiver} is any stand-in, a {@code Files} channel stream's included. */
    static boolean standIn(Object receiver) {
        return modelled(receiver) || receiver instanceof ChannelOutput || receiver instanceof ChannelInput
                || receiver instanceof AsyncFiles.Channel || receiver instanceof FileChannels.Channel;
    }

    /** Whether {@code receiver} is a modelled stream, whose methods answer from the model. */
    static boolean modelled(Object receiver) {
        return receiver instanceof Output || receiver instanceof Input || receiver instanceof TextOutput
                || receiver instanceof TextInput;
    }

    private static String[] collected() {
        List<String> out = null;
        for (var ref = COLLECTED.poll(); ref != null; ref = COLLECTED.poll()) {
            Tracked tracked = (Tracked) ref;
            LIVE.remove(tracked);
            if (out == null) out = new ArrayList<>();
            out.add(tracked.marker);
        }
        return out == null ? null : out.toArray(new String[0]);
    }

    private static String track(Object stream, String marker) {
        LIVE.add(new Tracked(stream, marker));
        return marker;
    }

    /**
     * What {@code getClass()} answers for {@code type}, as the rewrite emits it after every
     * {@code getClass()} call in mod code: the JDK class a stand-in stands for, or the class
     * itself. {@code getClass() == FileOutputStream.class}, {@code getName()} and the like then
     * see the JDK type. The channel streams' JDK classes are internal to {@code java.base}.
     */
    public static Class<?> jdkClass(Class<?> type) {
        if (type == null) return null;
        if (ModThreads.isStageClass(type)) return java.util.concurrent.CompletableFuture.class;
        // Stage 1 (B2'b, m9): CommonPoolWorker stands in for ForkJoinPool's internal
        // InnocuousForkJoinWorkerThread; exposing its real class would leak Decaf's class name.
        if (ModThreads.isCommonPoolWorkerClass(type)) {
            return (Class<?>) Boundary.counted(
                    "java/util/concurrent/ForkJoinWorkerThread", "getClass", "()Ljava/lang/Class;", Class.class);
        }
        if (type == SystemProperties.OverlayProperties.class) return java.util.Properties.class;
        if (type.getName().startsWith("decaf.rt.sandbox.SystemProperties$")) {
            // calls-r3 review M2: guarded views, entries, and iterators stand in for JDK private
            // classes (Collections$SynchronizedSet, ConcurrentHashMap$MapEntry, ...), so count
            // getClass() rather than leaking decaf.rt.sandbox.* class names.
            return (Class<?>) Boundary.counted("java/lang/Object", "getClass", "()Ljava/lang/Class;", Class.class);
        }
        // Realpack-r16 review B1: the asynchronous channel's stand-in. The JDK's class
        // (`sun.nio.ch.SimpleAsynchronousFileChannelImpl`) is not its superclass, so, as for
        // the channel streams below, counted rather than mapped.
        if (type == AsyncFiles.Channel.class || type == FileChannels.Channel.class || Watches.standIn(type)
                || FileKinds.standIn(type)
                || InlineExecutor.class.isAssignableFrom(type)) {
            return (Class<?>) Boundary.counted("java/lang/Object", "getClass", "()Ljava/lang/Class;", Class.class);
        }
        if (type.getEnclosingClass() != FileStreams.class) {
            // Review r19 B2: the Mixin logger (`decaf.rt.mixin.impl.Log`), which the service's
            // `getLogger` hands mods uncounted, would leak a `decaf.` name where Fabric's is
            // `MixinLogger`: counted. (Realpack-r20: the service itself is
            // `net.fabricmc.loader.impl.launch.knot.MixinServiceKnot`, Fabric's name and shape,
            // and its class passes; what reflection sees beyond that is counted at the boundary,
            // Policy.serviceClassExact.)
            // (Other `decaf.` classes a mod can reach are other lanes' documented residuals,
            // e.g. the bridge's `decaf.impl.carrier.*` carriers; placeholders and
            // `decaf.rt.Refused` only follow a counted call.)
            if (type.getName().startsWith("decaf.rt.mixin.impl.")) {
                return (Class<?>) Boundary.counted("java/lang/Object", "getClass", "()Ljava/lang/Class;", Class.class);
            }
            return type;
        }
        if (type == Output.class) return FileOutputStream.class;
        if (type == Input.class) return FileInputStream.class;
        if (type == TextOutput.class) return FileWriter.class;
        if (type == TextInput.class) return FileReader.class;
        // The channel streams' JDK classes (`sun.nio.ch.ChannelOutputStream`) are not their
        // superclasses, so `isInstance`, `cast` and the like on the mapped class would answer
        // wrongly: counted instead (review round 2).
        if (type == ChannelOutput.class || type == ChannelInput.class) {
            return (Class<?>) Boundary.counted("java/lang/Object", "getClass", "()Ljava/lang/Class;", Class.class);
        }
        return type;
    }

    /** {@code Object::getClass} as a method reference ({@code Rewrite}'s forwarder). */
    public static Class<?> classOf(Object receiver) {
        return jdkClass(receiver.getClass());
    }

    /**
     * Review round 3 (finding 8): a counted reflective call reached {@code stream}. What it did
     * is unknown, so every later call on the stream is counted, and its file's contents are
     * unknown to the session.
     */
    static void poison(Object stream) {
        // Realpack-r19: a file channel's stream is what the reflection could reach through it.
        if (stream instanceof FileChannels.Channel channel) stream = channel.stream();
        String marker = switch (stream) {
            case Output s -> s.marker;
            case Input s -> s.marker;
            case TextOutput s -> s.marker;
            case TextInput s -> s.marker;
            case ChannelOutput s -> s.marker;
            case ChannelInput s -> s.marker;
            default -> null;
        };
        if (marker != null) {
            Boundary.io(POISON, "java/lang/Object", "poison", "()V", marker, new Object[0], collected());
        }
    }

    private static final String STORE_DESC = "(Ljava/io/OutputStream;Ljava/lang/String;)V";

    /**
     * Realpack-r18 (docs/hotspot/sandbox.md, "Properties.store"): whether a counted call is
     * {@code Properties.store(OutputStream, String)} on an exact {@code java.util.Properties}
     * into a stand-in output stream of the file model ({@code new FileOutputStream},
     * {@code Files.newOutputStream}).
     *
     * <p>{@code store} is counted because JDK 25 writes {@code "#" + new Date().toString()},
     * the host clock in the host's zone (Policy, fileio round 11b). That value goes nowhere
     * but into {@code out}: {@code store} wraps {@code out} in an {@code OutputStreamWriter}
     * (ISO-8859-1) and a {@code BufferedWriter}, writes the comment, the date and each entry,
     * flushes, and returns. On an exact {@code Properties} nothing it calls is a mod's
     * (a subclass could override {@code entrySet}, the iteration it reads). Into a stand-in,
     * every byte reaches the model through the stand-in's own members, which answer or count
     * each write as they would for the mod. So the clock can reach only that stream's file,
     * and only that file needs to become unknown. Any other target (a mod's stream, a JDK
     * wrapper, a {@code ByteArrayOutputStream} whose bytes the mod reads back) keeps the old
     * rule: counted, and the file epoch is set.
     */
    static boolean storeIntoStandIn(String owner, String name, String desc, Object[] args) {
        return owner.equals("java/util/Properties") && name.equals("store") && desc.equals(STORE_DESC)
                && args.length == 3 && args[0] != null && args[0].getClass() == java.util.Properties.class
                && (args[1] instanceof Output || args[1] instanceof ChannelOutput);
    }

    /**
     * Realpack-r18: run the JDK's own {@code store} (its writes go through the stand-in), then
     * count it with the stream's file, and only that file, made unknown ({@code SCOPED}). The
     * count is made whether {@code store} returned or threw, and the JDK's exception is the
     * mod's, as it would be.
     */
    static Object store(Object[] args) throws IOException {
        String marker = args[1] instanceof Output s ? s.marker : ((ChannelOutput) args[1]).marker;
        try {
            ((java.util.Properties) args[0]).store((OutputStream) args[1], (String) args[2]);
        } finally {
            // M1: a store tells a config plugin nothing, so it does not taint its decisions.
            PluginCalls.effectOnly(() -> Boundary.io(SCOPED, "java/util/Properties", "store", STORE_DESC, marker,
                    new Object[0], collected()));
        }
        return null;
    }

    /**
     * Review round 3 (finding 4): whether the session answers this member of the stream
     * ({@code HostContext::stream_verdict}), asked before Java runs any of the JDK's own steps
     * for it (a check, a loop over {@code read()}). A member it does not answer is counted
     * there, and its result is the counted call's ({@link #COUNTED}).
     */
    private static Object verdict(String marker, String owner, String name, String desc, Object... args) {
        return Boundary.io(VERDICT, owner, name, desc, marker, operands(args), collected());
    }

    /**
     * Review round 3: the stand-ins {@code Files.newBufferedWriter} and {@code newBufferedReader}
     * wrap ({@link Models}). Their constructors declare the JDK's checked exceptions; one the
     * session raises passes through unchanged.
     */
    static FileWriter textOutput(File file) {
        try {
            return new TextOutput(file);
        } catch (FileNotFoundException e) {
            // `Files` fails on the same open with its own exception, which names only the path.
            throw FileStreams.<RuntimeException>sneaky(new NoSuchFileException(file.getPath()));
        } catch (IOException e) {
            throw FileStreams.<RuntimeException>sneaky(e);
        }
    }

    static FileReader textInput(File file) {
        try {
            return new TextInput(file);
        } catch (FileNotFoundException e) {
            throw FileStreams.<RuntimeException>sneaky(new NoSuchFileException(file.getPath()));
        }
    }

    @SuppressWarnings("unchecked")
    private static <T extends Throwable> T sneaky(Throwable t) throws T {
        throw (T) t;
    }

    /**
     * Review round 6 (R5-H6): the marker of a stand-in whose constructor was counted. It names
     * no session, so every later call on the stream is counted, with tier OTHER (the `io`
     * native's "stream this session cannot see").
     */
    private static final String COUNTED_STREAM = "-1|counted";

    /** Construct the interpreter's object for {@code stream}; its marker. */
    private static String open(Object stream, String owner, String desc, Object... args) {
        // Review round 6 (R5-H6): a mod's `File` subclass names whatever its `getPath` says;
        // only an exact `java.io.File` is answered. The constructor is counted (OTHER: the
        // epoch is set) and so is every call on the stream.
        for (Object arg : args) {
            if (arg instanceof File file && file.getClass() != File.class) {
                Boundary.count(owner, "<init>", desc, Boundary.OTHER);
                return track(stream, COUNTED_STREAM);
            }
        }
        Object marker = Boundary.io(CONSTRUCTOR, owner, "<init>", desc, null, operands(args), collected());
        if (marker == MISSING) {
            if (NotThere.REASON == null) {
                Boundary.count(owner, "<init>", desc, Boundary.OTHER);
                return track(stream, COUNTED_STREAM);
            }
            // The JDK names the file by its `File`'s path.
            String path = args[0] instanceof File file ? file.getPath() : new File((String) args[0]).getPath();
            throw FileStreams.<RuntimeException>sneaky(new FileNotFoundException(path + NotThere.REASON));
        }
        return track(stream, (String) marker);
    }

    /** One member of the stream named {@code marker}, by the owner the interpreter answers it for. */
    private static Object call(String marker, String owner, String name, String desc, Object... args) {
        Object result = Boundary.io(VIRTUAL, owner, name, desc, marker, operands(args), collected());
        if (result != COUNTED) return result;
        Class<?> type = MethodType.fromMethodDescriptorString(desc, FileStreams.class.getClassLoader()).returnType();
        return Placeholders.forCall(type, owner, name, desc);
    }

    private static int intCall(String marker, String owner, String name, String desc, Object... args) {
        Object result = call(marker, owner, name, desc, args);
        return result == null ? 0 : ((Number) result).intValue();
    }

    private static long longCall(String marker, String owner, String name, String desc, Object... args) {
        Object result = call(marker, owner, name, desc, args);
        return result == null ? 0 : ((Number) result).longValue();
    }

    private static boolean booleanCall(String marker, String owner, String name, String desc) {
        return Boolean.TRUE.equals(call(marker, owner, name, desc));
    }

    /** A member whose operand cannot cross to the interpreter (a mod's stream or writer): counted, as the interpreter counts it. */
    private static long countedLong(String owner, String name, String desc) {
        return ((Number) Boundary.counted(owner, name, desc, long.class)).longValue();
    }

    /**
     * {@code Files.newOutputStream(path, options)} and {@code Files.newInputStream(path, options)}
     * ({@link Models}): the interpreter checks the options, opens the file or throws, and answers
     * a stream object, or counts the call (an option set it does not model).
     */
    static Object openChannel(String name, String desc, Path path, OpenOption[] options) {
        String owner = "java/nio/file/Files";
        Object result = Boundary.io(STATIC, owner, name, desc, null, operands(new Object[] {path, options}),
                collected());
        if (result == COUNTED) {
            Class<?> type = name.equals("newOutputStream") ? OutputStream.class : InputStream.class;
            return Placeholders.forCall(type, owner, name, desc);
        }
        if (result == null) return null;
        String marker = (String) result;
        return name.equals("newOutputStream") ? new ChannelOutput(marker) : new ChannelInput(marker);
    }

    /**
     * Java operands as {@code Boundary.io} reads them by the member's parameter types: a
     * {@code File} as its path, a {@code Path} as its text (default file system only), a charset as
     * the interpreter's {@code charset/<name>} marker, an option array as the options' markers,
     * any other {@code CharSequence} as its text, and {@code boolean}/{@code char} as an
     * {@code Integer}.
     */
    private static Object[] operands(Object[] args) {
        Object[] out = new Object[args.length];
        for (int i = 0; i < args.length; i++) {
            Object arg = args[i];
            out[i] = switch (arg) {
                case null -> null;
                case String text -> text;
                case File file -> file.getPath();
                case Path path -> Models.pathText(path);
                case Charset charset -> "charset/" + charset.name();
                case OpenOption[] options -> optionMarkers(options);
                case Boolean flag -> flag ? 1 : 0;
                case Character c -> (int) c;
                case CharSequence text -> text.toString();
                default -> arg;
            };
        }
        return out;
    }

    private static String[] optionMarkers(OpenOption[] options) {
        String[] markers = new String[options.length];
        for (int i = 0; i < options.length; i++) {
            markers[i] = switch (options[i]) {
                case null -> null;
                case StandardOpenOption option -> "enum/java/nio/file/StandardOpenOption/" + option.name();
                case LinkOption option -> "enum/java/nio/file/LinkOption/" + option.name();
                // Review round 6 (R5-H1): a mod's own option is on no member's list: the model
                // counts the call, which sets the epoch.
                default -> "mod-option/" + options[i].getClass().getName();
            };
        }
        return markers;
    }

    static String identity(String type, Object stream) {
        // Object.toString as the JDK class prints it: these classes stand in for it.
        return type + "@" + Integer.toHexString(stream.hashCode());
    }

    /** {@code new FileOutputStream(...)}. */
    public static final class Output extends FileOutputStream {
        private static final String OWNER = "java/io/FileOutputStream";
        private final String marker;
        /** The host console a stream over a standard descriptor writes to, or null for a file. */
        private final Boundary.ConsoleStream console;

        /**
         * {@code new FileOutputStream(FileDescriptor.out)} (or {@code .err}): the process's own
         * standard output, which for mod code is the host console, as {@code System.out} is. Any
         * other descriptor names something this stream cannot show, and stays refused as every
         * construction over a descriptor was: a null one too, since a counted {@code getFD()} is
         * where a mod would have got it.
         */
        public Output(FileDescriptor fd) {
            super(new FileDescriptor());
            if (fd == null || fd != FileDescriptor.out && fd != FileDescriptor.err) {
                throw decaf.rt.Bridge.refuse(OWNER + "#<init>(Ljava/io/FileDescriptor;)V");
            }
            console = Boundary.consoleStream(fd == FileDescriptor.err);
            // A member the console does not answer is counted under a marker of no session.
            marker = track(this, COUNTED_STREAM);
        }

        public Output(String name) throws FileNotFoundException { this("(Ljava/lang/String;)V", name); }
        public Output(String name, boolean append) throws FileNotFoundException {
            this("(Ljava/lang/String;Z)V", name, append);
        }
        public Output(File file) throws FileNotFoundException { this("(Ljava/io/File;)V", file); }
        public Output(File file, boolean append) throws FileNotFoundException {
            this("(Ljava/io/File;Z)V", file, append);
        }

        private Output(String desc, Object... args) {
            super(new FileDescriptor());
            console = null;
            marker = open(this, OWNER, desc, args);
        }

        @Override public void write(int b) throws IOException {
            if (console == null) call(marker, OWNER, "write", "(I)V", b);
            else print(new byte[] {(byte) b}, 0, 1);
        }
        @Override public void write(byte[] b) throws IOException {
            // A null array: counted, as the JDK's message names its own local.
            if (console != null && b != null) write(b, 0, b.length);
            else call(marker, OWNER, "write", "([B)V", (Object) b);
        }
        @Override public void write(byte[] b, int off, int len) throws IOException {
            if (console == null) {
                call(marker, OWNER, "write", "([BII)V", b, off, len);
                return;
            }
            // The JDK's native write (io_util.c, writeBytes): both exceptions carry no message.
            if (b == null) throw new NullPointerException();
            if (off < 0 || len < 0 || b.length - off < len) throw new IndexOutOfBoundsException();
            if (len != 0) print(b, off, len);
        }
        /** Bytes for the descriptor, which this stream has no buffer before. */
        private void print(byte[] b, int off, int len) throws IOException {
            synchronized (console) {
                // The native write's check, after the array's own (io_util.c).
                if (console.descriptorClosed()) throw new IOException("Stream Closed");
                Boundary.writeConsole(b, off, len);
            }
        }
        /** {@code FileOutputStream} buffers nothing and inherits {@code OutputStream.flush}, a no-op. */
        @Override public void flush() {
            if (console == null) call(marker, OWNER, "flush", "()V");
        }
        /**
         * Closing the stream over a standard descriptor closes the process's descriptor for every
         * stream over it ({@code Boundary.ConsoleStream}). The first close is counted, and later
         * ones do nothing.
         */
        @Override public void close() {
            if (console == null) call(marker, OWNER, "close", "()V");
            else console.closeDescriptor(OWNER);
        }
        @Override public FileChannel getChannel() {
            return (FileChannel) call(marker, OWNER, "getChannel", "()Ljava/nio/channels/FileChannel;");
        }
        @Override public String toString() { return identity("java.io.FileOutputStream", this); }
    }

    /** {@code new FileInputStream(...)}. */
    public static final class Input extends FileInputStream {
        private static final String OWNER = "java/io/FileInputStream";
        private final String marker;

        public Input(String name) throws FileNotFoundException { this("(Ljava/lang/String;)V", name); }
        public Input(File file) throws FileNotFoundException { this("(Ljava/io/File;)V", file); }

        private Input(String desc, Object... args) {
            super(new FileDescriptor());
            marker = open(this, OWNER, desc, args);
        }

        @Override public int read() { return intCall(marker, OWNER, "read", "()I"); }
        @Override public int read(byte[] b) { return intCall(marker, OWNER, "read", "([B)I", (Object) b); }
        @Override public int read(byte[] b, int off, int len) {
            return intCall(marker, OWNER, "read", "([BII)I", b, off, len);
        }
        @Override public byte[] readAllBytes() { return (byte[]) call(marker, OWNER, "readAllBytes", "()[B"); }
        @Override public byte[] readNBytes(int len) { return (byte[]) call(marker, OWNER, "readNBytes", "(I)[B", len); }
        @Override public int readNBytes(byte[] b, int off, int len) {
            return intCall(marker, OWNER, "readNBytes", "([BII)I", b, off, len);
        }
        @Override public long skip(long n) { return longCall(marker, OWNER, "skip", "(J)J", n); }
        @Override public void skipNBytes(long n) { call(marker, OWNER, "skipNBytes", "(J)V", n); }
        @Override public int available() { return intCall(marker, OWNER, "available", "()I"); }
        @Override public void close() { call(marker, OWNER, "close", "()V"); }
        @Override public void mark(int limit) { call(marker, OWNER, "mark", "(I)V", limit); }
        @Override public void reset() { call(marker, OWNER, "reset", "()V"); }
        @Override public boolean markSupported() { return booleanCall(marker, OWNER, "markSupported", "()Z"); }
        @Override public long transferTo(OutputStream out) {
            return countedLong(OWNER, "transferTo", "(Ljava/io/OutputStream;)J");
        }
        @Override public FileChannel getChannel() {
            return (FileChannel) call(marker, OWNER, "getChannel", "()Ljava/nio/channels/FileChannel;");
        }
        @Override public String toString() { return identity("java.io.FileInputStream", this); }
    }

    /** {@code new FileWriter(...)}. */
    public static final class TextOutput extends FileWriter {
        private static final String OWNER = "java/io/FileWriter";
        private final String marker;

        public TextOutput(String name) throws IOException { this("(Ljava/lang/String;)V", name); }
        public TextOutput(String name, boolean append) throws IOException {
            this("(Ljava/lang/String;Z)V", name, append);
        }
        public TextOutput(File file) throws IOException { this("(Ljava/io/File;)V", file); }
        public TextOutput(File file, boolean append) throws IOException { this("(Ljava/io/File;Z)V", file, append); }
        public TextOutput(String name, Charset charset) throws IOException {
            this("(Ljava/lang/String;Ljava/nio/charset/Charset;)V", name, charset);
        }
        public TextOutput(String name, Charset charset, boolean append) throws IOException {
            this("(Ljava/lang/String;Ljava/nio/charset/Charset;Z)V", name, charset, append);
        }
        public TextOutput(File file, Charset charset) throws IOException {
            this("(Ljava/io/File;Ljava/nio/charset/Charset;)V", file, charset);
        }
        public TextOutput(File file, Charset charset, boolean append) throws IOException {
            this("(Ljava/io/File;Ljava/nio/charset/Charset;Z)V", file, charset, append);
        }

        private TextOutput(String desc, Object... args) {
            super(new FileDescriptor());
            marker = open(this, OWNER, desc, args);
        }

        @Override public void write(int c) { call(marker, OWNER, "write", "(I)V", c); }
        @Override public void write(char[] cbuf) { call(marker, OWNER, "write", "([C)V", (Object) cbuf); }
        @Override public void write(char[] cbuf, int off, int len) {
            call(marker, OWNER, "write", "([CII)V", cbuf, off, len);
        }
        @Override public void write(String str) { call(marker, OWNER, "write", "(Ljava/lang/String;)V", str); }
        @Override public void write(String str, int off, int len) {
            call(marker, OWNER, "write", "(Ljava/lang/String;II)V", str, off, len);
        }
        /** {@code Writer.append(csq)} is {@code write(String.valueOf(csq))}. */
        @Override public java.io.Writer append(CharSequence csq) {
            write(String.valueOf(csq));
            return this;
        }
        /**
         * {@code Writer.append(csq, start, end)}: the subsequence of {@code csq}, or of "null".
         * Review round 3: nothing runs before the session decides. A {@code String}'s range
         * goes to the model as {@code write(str, start, end - start)}, which answers only an
         * open stream and a range inside the text (so {@code subSequence} would not have
         * thrown); any other {@code CharSequence} is the mod's own code: counted, and the
         * stream poisoned.
         */
        @Override public java.io.Writer append(CharSequence csq, int start, int end) {
            if (csq == null) csq = "null";
            if (!(csq instanceof String text)) {
                Boundary.counted(OWNER, "append", "(Ljava/lang/CharSequence;II)Ljava/io/Writer;", java.io.Writer.class);
                poison(this);
                return this;
            }
            call(marker, OWNER, "write", "(Ljava/lang/String;II)V", text, start, end - start);
            return this;
        }
        /** {@code Writer.append(c)} is {@code write(c)}. */
        @Override public java.io.Writer append(char c) {
            write(c);
            return this;
        }
        @Override public void flush() { call(marker, OWNER, "flush", "()V"); }
        @Override public void close() { call(marker, OWNER, "close", "()V"); }
        @Override public String getEncoding() {
            return (String) call(marker, OWNER, "getEncoding", "()Ljava/lang/String;");
        }
        @Override public String toString() { return identity("java.io.FileWriter", this); }
    }

    /** {@code new FileReader(...)}. */
    public static final class TextInput extends FileReader {
        private static final String OWNER = "java/io/FileReader";
        private final String marker;

        public TextInput(String name) throws FileNotFoundException { this("(Ljava/lang/String;)V", name); }
        public TextInput(File file) throws FileNotFoundException { this("(Ljava/io/File;)V", file); }
        public TextInput(String name, Charset charset) throws IOException {
            this("(Ljava/lang/String;Ljava/nio/charset/Charset;)V", name, charset);
        }
        public TextInput(File file, Charset charset) throws IOException {
            this("(Ljava/io/File;Ljava/nio/charset/Charset;)V", file, charset);
        }

        private TextInput(String desc, Object... args) {
            super(new FileDescriptor());
            marker = open(this, OWNER, desc, args);
        }

        @Override public int read() { return intCall(marker, OWNER, "read", "()I"); }
        /**
         * The interpreter's reader model answers {@code read()} one character at a time and has
         * no bulk read. A reader's bulk read is defined as the characters {@code read()} would
         * return, so this fills {@code cbuf} from it: what a JDK {@code BufferedReader}, Gson or
         * {@code readLine} reads through this reader is the interpreter's text. Review round 3:
         * the session decides first ({@link #verdict}): it answers only an open, known reader
         * and a valid range, so the JDK's own checks (closed, range, null) never run here; a
         * zero length then answers 0.
         */
        @Override public int read(char[] cbuf, int off, int len) throws IOException {
            Object decided = verdict(marker, OWNER, "read", "([CII)I", cbuf, off, len);
            if (decided != Boolean.TRUE) {
                Object counted = decided == COUNTED
                        ? Placeholders.forCall(int.class, OWNER, "read", "([CII)I") : decided;
                return counted == null ? 0 : ((Number) counted).intValue();
            }
            if (len == 0) return 0;
            int n = 0;
            while (n < len) {
                int c = read();
                if (c < 0) break;
                cbuf[off + n++] = (char) c;
            }
            return n == 0 ? -1 : n;
        }
        /** {@code Reader.read(cbuf)} is {@code read(cbuf, 0, cbuf.length)}; a null array is counted there. */
        @Override public int read(char[] cbuf) throws IOException {
            return read(cbuf, 0, cbuf == null ? 0 : cbuf.length);
        }
        /**
         * {@code Reader.read(CharBuffer)}: counted. The JDK checks a read-only buffer before it
         * reads, and its order against the closed check and end of file is the decoder's own.
         */
        @Override public int read(CharBuffer target) {
            return ((Number) Boundary.counted(OWNER, "read", "(Ljava/nio/CharBuffer;)I", int.class)).intValue();
        }
        @Override public boolean ready() { return booleanCall(marker, OWNER, "ready", "()Z"); }
        @Override public long skip(long n) { return longCall(marker, OWNER, "skip", "(J)J", n); }
        @Override public void close() { call(marker, OWNER, "close", "()V"); }
        @Override public boolean markSupported() { return booleanCall(marker, OWNER, "markSupported", "()Z"); }
        @Override public void mark(int limit) { call(marker, OWNER, "mark", "(I)V", limit); }
        @Override public void reset() { call(marker, OWNER, "reset", "()V"); }
        @Override public long transferTo(java.io.Writer out) {
            return countedLong(OWNER, "transferTo", "(Ljava/io/Writer;)J");
        }
        @Override public String getEncoding() {
            return (String) call(marker, OWNER, "getEncoding", "()Ljava/lang/String;");
        }
        @SuppressWarnings("unchecked")
        public List<String> readAllLines() {
            return (List<String>) call(marker, OWNER, "readAllLines", "()Ljava/util/List;");
        }
        public String readAllAsString() {
            return (String) call(marker, OWNER, "readAllAsString", "()Ljava/lang/String;");
        }
        @Override public String toString() { return identity("java.io.FileReader", this); }
    }

    /**
     * {@code Files.newOutputStream}'s stream. The JDK's is a {@code sun.nio.ch.ChannelOutputStream},
     * not a {@code FileOutputStream}; the interpreter's object is its {@code FileOutputStream}.
     * Byte writes go to the interpreter's {@code OutputStream} members, except {@code write(int)},
     * which is its {@code FileOutputStream} byte write: its {@code OutputStream#write(I)V} writes
     * a character into the text sink, which this stream never commits. A write after
     * {@code close} is counted: the JDK throws {@code ClosedChannelException} and the
     * interpreter an {@code IOException}.
     */
    static final class ChannelOutput extends OutputStream {
        private static final String OWNER = "java/io/OutputStream";
        private final String marker;

        ChannelOutput(String marker) { this.marker = track(this, marker); }

        /**
         * Review round 3: every member goes to the session as it is; the session answers an
         * open, known stream and a valid range only, and counts the rest (a closed stream, a
         * null array, a bad range), so no JDK check runs in Java first.
         */
        @Override public void write(int b) { call(marker, "java/io/FileOutputStream", "write", "(I)V", b); }
        /** {@code OutputStream.write(b)} is {@code write(b, 0, b.length)}; a null array is counted. */
        @Override public void write(byte[] b) {
            if (b == null) {
                call(marker, OWNER, "write", "([B)V", (Object) null);
                return;
            }
            write(b, 0, b.length);
        }
        @Override public void write(byte[] b, int off, int len) { call(marker, OWNER, "write", "([BII)V", b, off, len); }
        @Override public void flush() { call(marker, OWNER, "flush", "()V"); }
        @Override public void close() { call(marker, OWNER, "close", "()V"); }
        @Override public String toString() { return identity("sun.nio.ch.ChannelOutputStream", this); }
    }

    /** {@code Files.newInputStream}'s stream: the JDK's is a {@code sun.nio.ch.ChannelInputStream}. */
    static final class ChannelInput extends InputStream {
        private static final String OWNER = "java/io/InputStream";
        private final String marker;

        ChannelInput(String marker) { this.marker = track(this, marker); }

        @Override public int read() { return intCall(marker, OWNER, "read", "()I"); }
        @Override public int read(byte[] b) { return intCall(marker, OWNER, "read", "([B)I", (Object) b); }
        @Override public int read(byte[] b, int off, int len) {
            return intCall(marker, OWNER, "read", "([BII)I", b, off, len);
        }
        @Override public byte[] readAllBytes() { return (byte[]) call(marker, OWNER, "readAllBytes", "()[B"); }
        @Override public byte[] readNBytes(int len) { return (byte[]) call(marker, OWNER, "readNBytes", "(I)[B", len); }
        @Override public int readNBytes(byte[] b, int off, int len) {
            return intCall(marker, OWNER, "readNBytes", "([BII)I", b, off, len);
        }
        @Override public long skip(long n) { return longCall(marker, OWNER, "skip", "(J)J", n); }
        @Override public void skipNBytes(long n) { call(marker, OWNER, "skipNBytes", "(J)V", n); }
        @Override public int available() { return intCall(marker, OWNER, "available", "()I"); }
        @Override public void close() { call(marker, OWNER, "close", "()V"); }
        @Override public void mark(int limit) { call(marker, OWNER, "mark", "(I)V", limit); }
        @Override public void reset() { call(marker, OWNER, "reset", "()V"); }
        @Override public boolean markSupported() { return booleanCall(marker, OWNER, "markSupported", "()Z"); }
        @Override public long transferTo(OutputStream out) {
            return countedLong(OWNER, "transferTo", "(Ljava/io/OutputStream;)J");
        }
        @Override public String toString() { return identity("sun.nio.ch.ChannelInputStream", this); }
    }
}

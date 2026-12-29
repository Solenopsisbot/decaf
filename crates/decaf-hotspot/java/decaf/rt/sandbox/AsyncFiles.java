package decaf.rt.sandbox;

import decaf.rt.Bridge;
import decaf.rt.ModClassLoader;
import java.lang.management.ManagementFactory;
import java.lang.management.ThreadInfo;
import java.lang.management.ThreadMXBean;
import java.lang.reflect.Field;
import java.nio.ByteBuffer;
import java.nio.channels.AsynchronousFileChannel;
import java.nio.channels.ClosedChannelException;
import java.nio.channels.CompletionHandler;
import java.nio.channels.FileLock;
import java.nio.file.OpenOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayDeque;
import java.util.Base64;
import java.util.EnumSet;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.Future;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * realpack-r16 (docs/hotspot/sandbox.md, "Asynchronous file writes"): nightconfig 3.6's
 * {@code WriteAsyncFileConfig.save}, over the file model.
 *
 * <p>nightconfig uses exactly four {@link AsynchronousFileChannel} members: {@code open(Path,
 * OpenOption[])}, {@code size()}, {@code write(ByteBuffer, long, Object, CompletionHandler)} and
 * {@code close()}. {@code open} is modelled and answers a {@link Channel}; the other three (and
 * {@code isOpen}) run on it through {@code Boundary}'s guard. Every other member, a
 * {@code Future}-returning {@code write} and the four-argument {@code open} stay counted.
 *
 * <p><b>The write and its handler.</b> The JDK's channel (on Linux,
 * {@code SimpleAsynchronousFileChannelImpl}) submits the write to its default thread pool, which
 * does the I/O and then calls the handler on that pool thread, never on the caller's. Here the
 * bytes reach the model when {@code write} is called (the pool did the I/O at once), and the
 * handler is <em>deferred</em>: it runs on the calling thread, from {@link #drain}, at the first
 * of these points:
 * <ul>
 * <li>a mod call site that reaches {@code Boundary.Site.invoke} while the thread holds no
 * monitor, no ownable synchronizer (a {@code ReentrantLock} and the like) and runs no
 * {@code <clinit>} ({@link #drainIfFree});</li>
 * <li>{@code Object.wait()} on the handler's own guard (its {@code channelGuard}): the wait
 * releases it, and the handler takes no other lock, so other monitors and locks the thread
 * holds do not matter; handlers whose guard the thread still holds stay queued, and a class
 * initialiser of a class the handler uses refuses the wait ({@link #waitOn});</li>
 * <li>the end of the step: Mixin's config selection, a Fabric entrypoint, a NeoForge stage
 * ({@link #drainAtStepEnd}).</li>
 * </ul>
 * Each is a point at which a pool thread could have run the whole handler, start to end,
 * while the calling thread was preempted: nothing the handler locks is held, so it never
 * blocks, and no class it might initialise is half-initialised by the caller. So each is a
 * schedule real Java can produce. In particular the handler never runs inside the caller's
 * {@code synchronized (channelGuard)} block around {@code write}: its own
 * {@code synchronized (channelGuard)} could not enter until the caller left. Running it a
 * little later than the pool would is also legal: the pool may be slow.
 *
 * <p><b>The exact handler.</b> Only nightconfig 3.6's own {@code WriteCompletedHandler} is
 * deferred ({@link #allowed}): both it and its outer {@code WriteAsyncFileConfig} must be
 * defined by a mod loader from bytes whose SHA-256 is one of the pairs below, unwoven. Their
 * bytecode was read for this (sandbox.md): the handler reads no thread identity, no thread
 * local, no thread name, no interrupt status and no context loader. It sets
 * {@code currentlyWriting} false, then either saves again ({@code mustWriteAgain}) or, under
 * {@code synchronized (channelGuard)}, closes and clears the channel and calls
 * {@code channelGuard.notify()}. Any other handler, an attachment, a position other than the
 * file's size, or anything else this does not model is counted and nothing runs.
 */
public final class AsyncFiles {
    // The JDK-only runtime must load without Brigadier or its callback helper.
    public static final String KIWI_COMMAND = "snownee.kiwi.command.KiwiCommand";
    private AsyncFiles() {}

    static final String OWNER = "java/nio/channels/AsynchronousFileChannel";
    static final String OPEN = "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/AsynchronousFileChannel;";
    static final String WRITE = "(Ljava/nio/ByteBuffer;JLjava/lang/Object;Ljava/nio/channels/CompletionHandler;)V";
    private static final String FILES = "java/nio/file/Files";
    private static final String FILES_WRITE =
            "(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;";
    private static final String FILES_READ = "(Ljava/nio/file/Path;)[B";

    static final String OUTER = "com.electronwill.nightconfig.core.file.WriteAsyncFileConfig";
    static final String HANDLER = OUTER + "$WriteCompletedHandler";

    /**
     * The SHA-256 of {@code WriteCompletedHandler.class} to that of its {@code
     * WriteAsyncFileConfig.class}, as nightconfig 3.6 ships them. 3.6.5 (Iceberg, C2ME) and 3.6.7
     * (GlitchCore, Biomes O' Plenty, Serene Seasons, TerraBlender) are the same code: their
     * {@code javap -c -p} listings are equal once constant-pool indices are dropped.
     */
    private static final Map<String, String> PAIRS = Map.of(
            // nightconfig core 3.6.5
            "57223fffce48b686a0cb3635f899248ddfbab571a079311ed8b9a535fa8dd5f0",
            "8d2b339ffce0f981a115341190cd2d46ce5799739fc30ea335d493da6c3ba040",
            // nightconfig core 3.6.7
            "7e528da0bf7698e45e2fd166b9011d3ba003ee51871262ec47159671156f36b5",
            "629873173e45c74fd51d8f821b76db11d5b0aa87a66bad356b7a68ff9406b217");

    /** The classes whose exact source {@link ModClassLoader} records, for {@link #allowed}, {@link JnaPlatform},
     * {@link decaf.rt.MiningSpeeds}, {@link decaf.rt.StackCallbacks}, {@link decaf.rt.ShapeTurns}, {@link decaf.rt.GlitchEvents},
     * {@link decaf.rt.fabric.KsyxisLookups}, {@link decaf.rt.fabric.FoesLookup} and the full runtime’s {@code decaf.rt.KiwiEval}. */
    public static boolean watched(String binaryName) {
        return binaryName.equals(OUTER) || binaryName.equals(HANDLER) || JnaPlatform.watched(binaryName)
                || decaf.rt.MiningSpeeds.watched(binaryName)
                || decaf.rt.StackCallbacks.watched(binaryName) || binaryName.equals(KIWI_COMMAND)
                || decaf.rt.GlitchEvents.watched(binaryName)
                || KiwiMetadata.watched(binaryName) || decaf.rt.ShapeTurns.watched(binaryName)
                || decaf.rt.fabric.KsyxisLookups.watched(binaryName)
                || decaf.rt.fabric.FoesLookup.watched(binaryName);
    }

    /** The SHA-256 of a watched class's bytes as read from its jar, before any weave. */
    public static String digest(byte[] bytes) {
        return Sha256.hex(bytes);
    }

    // ---- open ----------------------------------------------------------------------------

    /** The two option sets nightconfig 3.6 opens with: its APPEND and its REPLACE writing mode. */
    private static final Set<StandardOpenOption> APPEND_MODE = EnumSet.of(StandardOpenOption.WRITE,
            StandardOpenOption.CREATE);
    private static final Set<StandardOpenOption> REPLACE_MODE = EnumSet.of(StandardOpenOption.WRITE,
            StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING);

    /**
     * {@code AsynchronousFileChannel.open(path, options)}. Only the default file system's paths
     * and exactly {@code {WRITE, CREATE}} or {@code {WRITE, CREATE, TRUNCATE_EXISTING}} (each
     * once, in any order, as the JDK takes them as a set) are answered; anything else is
     * counted. The open itself is the model's {@code Files.writeString(path, "", options)}
     * (the file model's whole-file {@code write} answers only create-or-truncate; its
     * {@code writeString} applies {@code WRITE}, {@code CREATE}, {@code APPEND} and
     * {@code TRUNCATE_EXISTING} itself): the JDK opens both through {@code UnixChannelFactory}
     * with the same flags (create if missing, truncate if asked, write nothing), so the file
     * afterwards and the exception for a missing parent or a directory are the same.
     */
    static Object open(Object[] args) throws java.io.IOException {
        if (!(args[0] instanceof Path path) || path.getClass() != Models.DEFAULT_PATH
                || !(args[1] instanceof OpenOption[] options)) {
            return counted("open", OPEN, AsynchronousFileChannel.class, args);
        }
        var set = EnumSet.noneOf(StandardOpenOption.class);
        for (OpenOption option : options) {
            if (!(option instanceof StandardOpenOption standard)) {
                return counted("open", OPEN, AsynchronousFileChannel.class, args);
            }
            set.add(standard);
        }
        if (!set.equals(APPEND_MODE) && !set.equals(REPLACE_MODE)) {
            return counted("open", OPEN, AsynchronousFileChannel.class, args);
        }
        String text = Models.pathText(path);
        // A model step the model counted answers a placeholder (a `Boolean false` for
        // `exists`), not the file: any such step makes the open counted, as before r16.
        long before = Boundary.countedCalls();
        if (before < 0) return counted("open", OPEN, AsynchronousFileChannel.class, args);
        int flags = 0;
        for (var option : set) flags |= 1 << option.ordinal();
        // `{WRITE, CREATE}` changes nothing in an existing file. The model's `writeString` counts
        // a write over an existing file without `TRUNCATE_EXISTING` or `APPEND` (Java overwrites
        // in place, keeping the old bytes past the new text), so the open asks for the same
        // no-op as an append of nothing: created if missing, unchanged if not.
        if (!set.contains(StandardOpenOption.TRUNCATE_EXISTING)) flags |= 1 << StandardOpenOption.APPEND.ordinal();
        // The model's `writeString` counts what open(2) refuses here; the JDK's exceptions for
        // them (`UnixException.translateToIOException`: ENOENT, EISDIR, ENOTDIR) come first.
        // The parent first: the model counts a stat below a file, and open(2) on `file/x` is
        // ENOTDIR, on `missing/x` ENOENT, before the path itself is looked at.
        Path parent = path.getParent();
        if (parent != null) {
            String parentText = Models.pathText(parent);
            Boolean exists = kind(parentText, "exists");
            if (exists == null || !clean(before)) return counted("open", OPEN, AsynchronousFileChannel.class, args);
            if (!exists) throw new java.nio.file.NoSuchFileException(text);
            Boolean parentDirectory = kind(parentText, "isDirectory");
            if (parentDirectory == null || !clean(before)) return counted("open", OPEN, AsynchronousFileChannel.class, args);
            if (!parentDirectory) throw new java.nio.file.FileSystemException(text, null, "Not a directory");
        }
        Boolean directory = kind(text, "isDirectory");
        if (directory == null || !clean(before)) return counted("open", OPEN, AsynchronousFileChannel.class, args);
        if (directory) throw new java.nio.file.FileSystemException(text, null, "Is a directory");
        // Throws the model's exception, as the JDK's open throws it.
        Object done = Boundary.model(FILES, "writeString", FILES_WRITE, new String[] {text, "", Integer.toString(flags)});
        if (done == null || !clean(before)) {
            return decaf.rt.Placeholders.forCall(AsynchronousFileChannel.class, OWNER, "open", OPEN);
        }
        return new Channel(text);
    }

    /**
     * The model's {@code Files.exists} or {@code Files.isDirectory} of {@code text}. A counted
     * check is in the launch's counts already (its answer may be a placeholder value); null
     * when the model answered no boolean at all.
     */
    private static Boolean kind(String text, String member) {
        Object answer = Boundary.model(FILES, member, "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                new String[] {text, null, "0"});
        return answer instanceof Boolean known ? known : null;
    }

    /**
     * {@code bytes} as text the model's {@code writeString} writes back byte for byte: strict
     * UTF-8 that re-encodes to the same bytes (nightconfig's default charset). Null otherwise,
     * and the write is counted.
     */
    private static String utf8(byte[] bytes) {
        try {
            String text = java.nio.charset.StandardCharsets.UTF_8.newDecoder()
                    .onMalformedInput(java.nio.charset.CodingErrorAction.REPORT)
                    .onUnmappableCharacter(java.nio.charset.CodingErrorAction.REPORT)
                    .decode(ByteBuffer.wrap(bytes)).toString();
            return java.util.Arrays.equals(text.getBytes(java.nio.charset.StandardCharsets.UTF_8), bytes) ? text : null;
        } catch (java.nio.charset.CharacterCodingException e) {
            return null;
        }
    }

    /**
     * Whether no host call was counted since {@code before} ({@link Boundary#countedCalls}).
     * A counted model call returns a placeholder answer, which is no answer about the file.
     */
    private static boolean clean(long before) {
        return before >= 0 && Boundary.countedCalls() == before;
    }

    /** The file's bytes in the model, or null when the model counted the read (or raised). */
    private static byte[] contents(String text) {
        long before = Boundary.countedCalls();
        if (before < 0) return null;
        Object data;
        try {
            data = Boundary.model(FILES, "readAllBytes", FILES_READ, new String[] {text, null, "0"});
        } catch (RuntimeException | Error e) {
            if (e instanceof decaf.rt.Refused) throw e;
            return null;
        } catch (Throwable checked) {
            // The model raises the JDK's own `IOException` (the file is gone or a directory):
            // the real channel's open descriptor would still answer, so this is not modelled.
            return null;
        }
        if (!clean(before)) return null;
        return data instanceof String base64 ? Base64.getDecoder().decode(base64) : null;
    }

    /**
     * The stand-in an answered {@code open} returns. Its own methods are reached only through
     * {@code Boundary}'s guard ({@link #size}, {@link #write}, {@link #close}, {@link #isOpen});
     * every other member of the class is counted at its call site, so the overrides below that
     * refuse are a backstop. Reflection on it is counted ({@code FileStreams.standIn}).
     */
    static final class Channel extends AsynchronousFileChannel {
        final String path;
        private volatile boolean open = true;
        /**
         * Review B2: {@link Boundary#fileCalls} after this channel's own last step. The JDK's
         * channel holds a descriptor: after the path is deleted and recreated, or replaced, its
         * {@code size} and {@code write} still act on the file it opened. The model knows files
         * by path only, so the channel answers from the path only while no file call at all has
         * been made since its own last step (nightconfig's open, size and write follow one
         * another with none between). After one, the channel is {@link #stale} for good.
         */
        private long seen;
        private boolean stale;

        Channel(String path) {
            this.path = path;
            this.seen = Boundary.fileCalls();
        }

        /** Whether a file call since this channel's last step may have changed what it holds. */
        private boolean moved() {
            if (Boundary.fileCalls() != seen) stale = true;
            return stale;
        }

        /** After an answered step: the calls it made itself are this channel's own. */
        private void settle() {
            seen = Boundary.fileCalls();
        }

        /** {@code size()}: the model file's length. A file the model does not know is counted. */
        Object guardedSize(Object[] args) throws ClosedChannelException {
            if (!open) throw new ClosedChannelException();
            if (moved()) return counted("size", "()J", long.class, args);
            byte[] bytes = contents(path);
            if (bytes == null) return counted("size", "()J", long.class, args);
            settle();
            return (long) bytes.length;
        }

        /**
         * {@code write(src, position, attachment, handler)}. Answered only for nightconfig's
         * handler ({@link #allowed}), a null attachment and a position equal to the model file's
         * current size, on an open channel: the bytes {@code src} has left are appended in the
         * model now, {@code src}'s position moves to its limit (the JDK's after a full write to a
         * regular file), and the handler's {@code completed(Integer.valueOf(n), null)} is queued.
         * Anything else is counted and nothing is written or queued.
         */
        Object guardedWrite(Object[] args) {
            Object handler = args[4];
            Pending pending = args[1] instanceof ByteBuffer src && args[3] == null && open
                    ? pending(handler) : null;
            if (pending == null) return counted("write", WRITE, void.class, args);
            // From here on the handler is nightconfig's: a write that is counted never calls
            // it, so its config stays `currentlyWriting` for good ({@link #wedge}).
            ByteBuffer src = (ByteBuffer) args[1];
            long position = (Long) args[2];
            if (moved()) return wedged(pending, args);
            byte[] now = contents(path);
            if (now == null || position != now.length) return wedged(pending, args);
            byte[] bytes = new byte[src.remaining()];
            src.duplicate().get(bytes);
            String chars = utf8(bytes);
            if (chars == null) return wedged(pending, args);
            int flags = 1 << StandardOpenOption.WRITE.ordinal() | 1 << StandardOpenOption.APPEND.ordinal();
            long before = Boundary.countedCalls();
            if (before < 0) return wedged(pending, args);
            Object done;
            try {
                done = Boundary.model(FILES, "writeString", FILES_WRITE,
                        new String[] {path, chars, Integer.toString(flags)});
            } catch (RuntimeException | Error e) {
                if (e instanceof decaf.rt.Refused) {
                    wedge(pending.guard);
                    throw e;
                }
                return wedged(pending, args);
            } catch (Throwable checked) {
                return wedged(pending, args);
            }
            // The model counted its own write (a placeholder answer): already counted.
            if (done == null || !clean(before)) {
                wedge(pending.guard);
                return null;
            }
            settle();
            src.position(src.limit());
            enqueue(new Pending(pending.handler, pending.guard, Integer.valueOf(bytes.length)));
            return null;
        }

        @Override public boolean isOpen() { return open; }

        /** {@code close()}: idempotent, as the JDK's. */
        @Override public void close() { open = false; }

        /** {@code Object.toString} names the JDK's own channel class. */
        @Override public String toString() {
            return "sun.nio.ch.SimpleAsynchronousFileChannelImpl@" + Integer.toHexString(hashCode());
        }

        private static decaf.rt.Refused unmodelled(String member) {
            return Bridge.refuse(OWNER + "#" + member + " (on the modelled channel)");
        }

        @Override public long size() { throw unmodelled("size()J"); }
        @Override public AsynchronousFileChannel truncate(long size) { throw unmodelled("truncate(J)"); }
        @Override public void force(boolean metaData) { throw unmodelled("force(Z)V"); }
        @Override public <A> void lock(long position, long size, boolean shared, A attachment,
                CompletionHandler<FileLock, ? super A> handler) { throw unmodelled("lock"); }
        @Override public Future<FileLock> lock(long position, long size, boolean shared) { throw unmodelled("lock"); }
        @Override public FileLock tryLock(long position, long size, boolean shared) { throw unmodelled("tryLock"); }
        @Override public <A> void read(ByteBuffer dst, long position, A attachment,
                CompletionHandler<Integer, ? super A> handler) { throw unmodelled("read"); }
        @Override public Future<Integer> read(ByteBuffer dst, long position) { throw unmodelled("read"); }
        @Override public <A> void write(ByteBuffer src, long position, A attachment,
                CompletionHandler<Integer, ? super A> handler) { throw unmodelled("write"); }
        @Override public Future<Integer> write(ByteBuffer src, long position) { throw unmodelled("write"); }
    }

    /** {@code Boundary}'s guard for an {@link AsynchronousFileChannel} member on {@code receiver}. */
    static Object guarded(Object receiver, String name, String desc, Object[] args, Class<?> result) throws Throwable {
        if (!(receiver instanceof Channel channel)) return counted(name, desc, result, args);
        return switch (name + desc) {
            case "size()J" -> channel.guardedSize(args);
            case "write" + WRITE -> channel.guardedWrite(args);
            case "close()V" -> { channel.close(); yield null; }
            case "isOpen()Z" -> channel.isOpen();
            default -> counted(name, desc, result, args);
        };
    }

    /** The allow-listed handler's write, counted: its guard is {@link #wedge}d. */
    private static Object wedged(Pending pending, Object[] args) {
        wedge(pending.guard);
        return counted("write", WRITE, void.class, args);
    }

    /** Counted, with the operand tier the COUNT plan these members had before gave it. */
    private static Object counted(String name, String desc, Class<?> result, Object[] args) {
        return Boundary.counted(OWNER, name, desc, result, Boundary.operandTier(OWNER, name, desc, args));
    }

    // ---- the handler allow-list ------------------------------------------------------------

    private record Pending(CompletionHandler<Integer, Object> handler, Object guard, Integer result) {}

    /**
     * The queued call for {@code handler}, without its result, when it is nightconfig 3.6's own
     * {@code WriteCompletedHandler} (see the class comment), or null.
     */
    @SuppressWarnings("unchecked")
    private static Pending pending(Object handler) {
        if (handler == null) return null;
        Class<?> type = handler.getClass();
        if (!type.getName().equals(HANDLER) || !(type.getClassLoader() instanceof ModClassLoader loader)) return null;
        Object outer;
        Object guard;
        try {
            Field self = type.getDeclaredField("this$0");
            self.setAccessible(true);
            outer = self.get(handler);
            if (outer == null || !outer.getClass().getName().equals(OUTER)
                    || outer.getClass().getClassLoader() != loader) return null;
            Field field = outer.getClass().getDeclaredField("channelGuard");
            field.setAccessible(true);
            guard = field.get(outer);
        } catch (ReflectiveOperationException | RuntimeException e) {
            return null;
        }
        if (!allowed(loader)) return null;
        return new Pending((CompletionHandler<Integer, Object>) handler, guard, null);
    }

    /** Whether {@code loader} defined both classes from one of {@link #PAIRS}' byte pairs, unwoven. */
    static boolean allowed(ModClassLoader loader) {
        String handler = loader.sourceDigest(HANDLER);
        String outer = loader.sourceDigest(OUTER);
        return handler != null && outer != null && outer.equals(PAIRS.get(handler));
    }

    // ---- deferral ------------------------------------------------------------------------

    /** Handlers queued on each thread, in the order their writes were called. */
    private static final ThreadLocal<ArrayDeque<Pending>> QUEUE = ThreadLocal.withInitial(ArrayDeque::new);
    /** All threads' queued handlers: the fast check {@code Site.invoke} makes. */
    private static final AtomicInteger QUEUED = new AtomicInteger();
    /** The guard of the handler running now on this thread, while {@link #drain} runs one. */
    private static final ThreadLocal<Object> RUNNING = new ThreadLocal<>();
    /**
     * Failed {@link #drainIfFree} checks since the last drain on this thread. Each check is a
     * VM operation, so past a few the queue waits for the step's end, which is always legal.
     */
    private static final ThreadLocal<int[]> MISSES = ThreadLocal.withInitial(() -> new int[1]);
    private static final int MAX_MISSES = 64;
    private static final ThreadMXBean THREADS = ManagementFactory.getThreadMXBean();
    /**
     * Guards whose config will never see its handler's {@code completed}: its write was
     * counted, its save-again was counted, or the handler ended with the config still
     * {@code currentlyWriting} and nothing queued. nightconfig's {@code close()} waits on the
     * guard while {@code currentlyWriting}, which a counted {@code wait} (returning at once)
     * turns into a spin that never ends: {@link #waitOn} refuses it instead.
     */
    private static final Set<Object> WEDGED =
            java.util.Collections.newSetFromMap(java.util.Collections.synchronizedMap(new java.util.WeakHashMap<>()));

    /** Marks {@code guard} {@link #WEDGED}. */
    private static void wedge(Object guard) {
        if (guard != null) WEDGED.add(guard);
    }

    /**
     * Review F1: how many handlers are queued for each guard, on any thread. A guard absent here
     * has no handler coming, so nightconfig's {@code close()} waiting on it would never end.
     */
    private static final Map<Object, int[]> PENDING = java.util.Collections.synchronizedMap(new java.util.WeakHashMap<>());

    private static void enqueue(Pending pending) {
        QUEUE.get().add(pending);
        QUEUED.incrementAndGet();
        // Review r19 L1: the increment under the same monitor as `dequeued`'s decrement and
        // removal, so neither is lost to the other.
        synchronized (PENDING) {
            PENDING.computeIfAbsent(pending.guard, guard -> new int[1])[0]++;
        }
    }

    /** {@code pending} left the queue (it is about to run, or was dropped). */
    private static void dequeued(Pending pending) {
        QUEUED.decrementAndGet();
        synchronized (PENDING) {
            int[] count = PENDING.get(pending.guard);
            if (count != null && --count[0] <= 0) PENDING.remove(pending.guard);
        }
    }

    /** Whether any thread has a handler queued. One volatile read: {@code Site.invoke}'s cost. */
    static boolean any() {
        return QUEUED.get() != 0;
    }

    /** Whether this thread has a handler queued: a write it made that has not finished for the mod. */
    static boolean queuedHere() {
        return !QUEUE.get().isEmpty();
    }

    /**
     * At a mod call site: run this thread's queued handlers if it holds nothing a handler could
     * need (see the class comment), else leave them queued.
     */
    static void drainIfFree() {
        if (RUNNING.get() != null || QUEUE.get().isEmpty()) return;
        int[] misses = MISSES.get();
        if (misses[0] >= MAX_MISSES) return;
        if (!holdsNothing()) {
            misses[0]++;
            return;
        }
        drain(null);
    }

    /**
     * Trusted: the end of a step (Mixin's config selection, a Fabric entrypoint, a NeoForge
     * stage). No mod frame is left on this thread's stack, so no mod monitor is held; a
     * {@code <clinit>} still on the stack (a step that runs inside a class initialiser) keeps
     * the queue.
     */
    public static void drainAtStepEnd() {
        if (RUNNING.get() != null || QUEUE.get().isEmpty()) return;
        if (insideClinit()) return;
        // Review F3: the callers are host-driven, with no mod frame below, but the argument is
        // made here: a handler whose guard this thread still holds stays queued ({@link #drain}).
        drain(null);
    }

    /**
     * {@code Object.wait()} on {@code target}, held by this thread. True when the wait is
     * answered (it returns, as notified); false when it stays counted (a counted {@code wait}
     * returns at once); a {@code Refused} when neither is right.
     *
     * <p>When {@code target} is the guard of a handler queued on this thread, the real wait
     * releases it, and the pool thread's handler takes it, closes the channel and
     * {@code notify}s. The handler takes no other lock (review B3): other monitors and
     * {@code ReentrantLock}s this thread holds do not delay it on the JDK, so they do not stop
     * it here. Handlers whose own guard this thread holds stay queued, as on the JDK they would
     * block ({@link #drain}). What does stop it is a class initialiser on this thread's stack of
     * a class the handler could touch ({@link #initialisingHandlerClass}): run here it would see
     * that class half-initialised. That wait is refused: it could not end the JDK's way either.
     *
     * <p>A wait that only a handler can end, with none coming, is refused (review F1), not
     * counted: nightconfig's {@code close()} loops on {@code while (currentlyWriting) wait()},
     * and a counted wait would spin it for ever.
     */
    static boolean waitOn(Object target) {
        if (target == null || !Thread.holdsLock(target)) return false;
        if (WEDGED.contains(target)) {
            throw Bridge.refuse("Object#wait()V on a nightconfig channelGuard whose deferred write was counted"
                    + " and will never complete");
        }
        if (RUNNING.get() != null) return false;
        boolean ours = false;
        for (var pending : QUEUE.get()) ours |= pending.guard == target;
        if (!ours) {
            // nightconfig's guard is a plain `new Object()`: the class check keeps the stack
            // walk off every other mod's waits.
            if (target.getClass() == Object.class && !PENDING.containsKey(target) && nightconfigClose()) {
                throw Bridge.refuse("Object#wait()V in nightconfig's WriteAsyncFileConfig#close: no write of the"
                        + " config is pending, so the wait would never end");
            }
            return false;
        }
        if (initialisingHandlerClass()) {
            throw Bridge.refuse("Object#wait()V on a nightconfig channelGuard inside the static initialiser of a"
                    + " class its deferred write handler uses");
        }
        drain(target);
        return true;
    }

    /**
     * Whether the mod frame making this call is nightconfig 3.6's own allow-listed
     * {@code WriteAsyncFileConfig#close} (the only {@code wait} in nightconfig 3.6).
     */
    private static boolean nightconfigClose() {
        return StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE).walk(frames -> frames
                .filter(f -> !f.getClassName().startsWith("decaf.rt.") && !f.getClassName().startsWith("java.lang.invoke."))
                .findFirst()
                .filter(f -> f.getClassName().equals(OUTER) && f.getMethodName().equals("close")
                        && f.getDeclaringClass().getClassLoader() instanceof ModClassLoader loader && allowed(loader))
                .isPresent());
    }

    /**
     * Whether a class initialiser on this thread's stack belongs to a class the handler could
     * touch: nightconfig's, the JDK's ({@code AtomicBoolean}, {@code AsynchronousFileChannel})
     * or Decaf's (the channel). A mod's own holder class is none of these.
     */
    private static boolean initialisingHandlerClass() {
        return StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE).walk(frames -> frames
                .filter(f -> f.getMethodName().equals("<clinit>"))
                .anyMatch(f -> {
                    Class<?> type = f.getDeclaringClass();
                    return type.getName().startsWith("com.electronwill.nightconfig.")
                            || type.getName().startsWith("decaf.")
                            || !(type.getClassLoader() instanceof ModClassLoader);
                }));
    }

    /**
     * {@code Object.notify()} or {@code notifyAll()} on {@code target} from the handler
     * {@link #drain} runs, on that handler's own guard: no other thread waits on it, and this
     * thread is either not waiting or is the {@link #waitOn} waiter it wakes, so the call has no
     * effect. False otherwise (counted, as before).
     */
    static boolean notifyFromHandler(Object target) {
        if (target == null || RUNNING.get() != target || !Thread.holdsLock(target)) return false;
        long self = Thread.currentThread().threadId();
        int identity = System.identityHashCode(target);
        String type = target.getClass().getName();
        for (ThreadInfo info : THREADS.dumpAllThreads(false, false)) {
            if (info == null || info.getThreadId() == self || info.getLockInfo() == null) continue;
            if (info.getLockInfo().getIdentityHashCode() == identity
                    && info.getLockInfo().getClassName().equals(type)) return false;
        }
        return true;
    }

    /**
     * Whether this thread holds no monitor and no ownable synchronizer, and is inside no
     * {@code <clinit>}: a mod call site where any handler can run ({@link #drainIfFree}).
     */
    private static boolean holdsNothing() {
        if (!THREADS.isObjectMonitorUsageSupported() || !THREADS.isSynchronizerUsageSupported()) return false;
        ThreadInfo[] infos = THREADS.getThreadInfo(new long[] {Thread.currentThread().threadId()}, true, true);
        if (infos.length != 1 || infos[0] == null) return false;
        if (infos[0].getLockedSynchronizers().length != 0 || infos[0].getLockedMonitors().length != 0) return false;
        return !insideClinit();
    }

    private static boolean insideClinit() {
        return StackWalker.getInstance().walk(frames -> frames.anyMatch(f -> f.getMethodName().equals("<clinit>")));
    }

    /**
     * Run this thread's queued handlers in order, including any a handler queues (its
     * {@code save(false)}), as the pool would run them. A handler that throws would end on the
     * pool thread's uncaught-exception handler, which Decaf does not run: counted. So is a
     * handler about to save again: that runs the config's own writer on the pool thread, code
     * outside the bytecode allow-listed here.
     */
    private static void drain(Object held) {
        var queue = QUEUE.get();
        MISSES.get()[0] = 0;
        // Handlers whose guard this thread holds (but {@code held}, the guard a wait releases):
        // on the JDK their `synchronized (channelGuard)` would block until it is released.
        var blocked = new ArrayDeque<Pending>();
        Pending pending;
        while ((pending = queue.poll()) != null) {
            if (pending.guard != held && Thread.holdsLock(pending.guard)) {
                blocked.add(pending);
                continue;
            }
            dequeued(pending);
            if (savesAgain(pending)) {
                // Counted and not run: the save it starts is the config's writer on a pool
                // thread, outside what is allow-listed; once counted, the epoch is set and
                // its own file steps would be counted too. The config stays writing.
                Boundary.count(HANDLER.replace('.', '/'), "completed", "(Ljava/lang/Integer;Ljava/lang/Object;)V");
                wedge(pending.guard);
                continue;
            }
            RUNNING.set(pending.guard);
            try {
                pending.handler.completed(pending.result, null);
            } catch (decaf.rt.Refused refused) {
                // Logged as the step's refusal where it was raised.
            } catch (Throwable thrown) {
                Boundary.count(HANDLER.replace('.', '/'), "completed", "(Ljava/lang/Integer;Ljava/lang/Object;)V");
            } finally {
                RUNNING.remove();
            }
            if (stillWriting(pending) && !PENDING.containsKey(pending.guard)) wedge(pending.guard);
        }
        queue.addAll(blocked);
    }

    /** Whether the handler will take its {@code mustWriteAgain} branch. */
    private static boolean savesAgain(Pending pending) {
        return flag(pending, "mustWriteAgain");
    }

    /** Whether the handler's config is still {@code currentlyWriting} after it ran. */
    private static boolean stillWriting(Pending pending) {
        return flag(pending, "currentlyWriting");
    }

    /** The outer config's {@code AtomicBoolean} field {@code name}; true when unreadable. */
    private static boolean flag(Pending pending, String name) {
        try {
            Field self = pending.handler.getClass().getDeclaredField("this$0");
            self.setAccessible(true);
            Object outer = self.get(pending.handler);
            Field field = outer.getClass().getDeclaredField(name);
            field.setAccessible(true);
            return ((AtomicBoolean) field.get(outer)).get();
        } catch (ReflectiveOperationException | RuntimeException e) {
            return true;
        }
    }
}

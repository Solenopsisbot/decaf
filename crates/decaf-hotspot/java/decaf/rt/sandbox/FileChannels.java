package decaf.rt.sandbox;

import decaf.rt.Placeholders;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.MappedByteBuffer;
import java.nio.channels.ClosedChannelException;
import java.nio.channels.FileChannel;
import java.nio.channels.FileLock;
import java.nio.channels.NonReadableChannelException;
import java.nio.channels.NonWritableChannelException;
import java.nio.channels.ReadableByteChannel;
import java.nio.channels.WritableByteChannel;
import java.nio.charset.Charset;
import java.nio.charset.CharsetDecoder;
import java.nio.charset.CharsetEncoder;
import java.nio.file.OpenOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.Set;

/**
 * Realpack-r19 (docs/hotspot/sandbox.md, "File channels"): {@code FileChannel.open(Path,
 * OpenOption...)} over the file model, for a channel used only to read a whole file or only to
 * write one, front to back. servercore's config library (dazzleconf) opens its config this way
 * three times in Mixin selection: {@code (CREATE_NEW, WRITE)} to write the defaults,
 * {@code (READ)} to load, {@code (WRITE, TRUNCATE_EXISTING)} to write it back, each handed to
 * {@code Channels.newReader}/{@code newWriter}.
 *
 * <p>On JDK 25's default file system, {@code FileChannel.open(path, options)},
 * {@code Files.newInputStream(path)} and {@code Files.newOutputStream(path, options)} all open
 * through {@code newByteChannel} with the same option set (the input stream's is
 * {@code {READ}}, the output stream's is {@code options} plus {@code WRITE}), so they open,
 * create, truncate and throw alike. The modelled stream factories answer two of those opens
 * ({@link FileStreams#openChannel}): reading an existing file, and the default
 * create-or-truncate write. The others differ from those two only by whether the file exists,
 * so {@link #open} asks the model's {@code Files.exists} first: it throws
 * {@code FileAlreadyExistsException} for {@code CREATE_NEW} of an existing file,
 * {@code NoSuchFileException} (or "Not a directory" below a regular file) for a read or a
 * non-creating write of a missing one, and otherwise opens the default way. A write-only open
 * of an existing file without {@code TRUNCATE_EXISTING} overwrites in place, which the model
 * does not answer, and is counted. A channel here wraps the stand-in stream the factory
 * answered:
 * <ul>
 * <li>{@code read(ByteBuffer)} is one {@code read(byte[], 0, n)} of the stand-in, which, like the
 *     JDK's {@code read(2)} on a regular file, returns what is there up to {@code n}, or
 *     {@code -1} at the end;</li>
 * <li>{@code write(ByteBuffer)} writes all its bytes through the stand-in, as a blocking file
 *     channel does, and returns their count;</li>
 * <li>{@code position()} is the bytes read or written so far, which is the channel's position
 *     while nothing else moved it. A skipped call that would have moved it leaves it unknown for
 *     good ({@link #skipped}), and what depends on it is counted from then on;</li>
 * <li>{@code close} closes the stand-in; a read or write after it throws
 *     {@code ClosedChannelException}, a read on a write channel
 *     {@code NonReadableChannelException} and the reverse {@code NonWritableChannelException},
 *     and a read into a read-only buffer {@code IllegalArgumentException("Read-only buffer")}
 *     without reading, in the JDK's order;</li>
 * <li>a null buffer, or a call on an interrupted thread (where the JDK closes the channel), is
 *     counted.</li>
 * </ul>
 *
 * <p>Any other option set ({@code APPEND}, read and write at once, {@code DELETE_ON_CLOSE},
 * {@code SYNC}, a mod's option), a path of another file system, and every other member
 * (positioned reads and writes, {@code size}, {@code truncate}, {@code force}, {@code map},
 * locks, transfers, scattering and gathering) are counted, as all of {@code FileChannel} was
 * before. An open the model itself counts answers the placeholder, under the factory's own
 * member ({@code Files#newInputStream}/{@code newOutputStream}), which is the step that
 * was counted.
 */
final class FileChannels {
    private FileChannels() {}

    static final String OWNER = "java/nio/channels/FileChannel";
    static final String OPEN = "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;";
    private static final String NEW_INPUT = "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;";
    private static final String NEW_OUTPUT = "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/OutputStream;";
    /** The options a write-only channel may add to {@code WRITE}. */
    private static final Set<StandardOpenOption> WRITE_EXTRAS = EnumSet.of(StandardOpenOption.CREATE,
            StandardOpenOption.CREATE_NEW, StandardOpenOption.TRUNCATE_EXISTING);

    /** {@code FileChannel.open(Path, OpenOption...)} (Policy's MODEL row). */
    static Object open(Object[] args) throws IOException {
        if (!(args[0] instanceof Path path) || path.getClass() != Models.DEFAULT_PATH
                || !(args[1] instanceof OpenOption[] options)) {
            return counted("open", OPEN, FileChannel.class, args);
        }
        var set = EnumSet.noneOf(StandardOpenOption.class);
        for (OpenOption option : options) {
            if (!(option instanceof StandardOpenOption standard)) return counted("open", OPEN, FileChannel.class, args);
            set.add(standard);
        }
        // From here on every operand is the JDK's own, and `args[1]` was read once: the open
        // reaches `path` and nothing else, whatever the options do to it (`countedAt`).
        // JDK 25 (`FileChannelImpl` via `UnixChannelFactory`): neither READ nor WRITE nor APPEND
        // means READ. Read-only: READ alone (CREATE and the like are ignored when only reading,
        // but are not modelled here). Write-only: WRITE with any of CREATE, CREATE_NEW,
        // TRUNCATE_EXISTING.
        boolean readOnly = set.isEmpty() || set.equals(EnumSet.of(StandardOpenOption.READ));
        boolean writeOnly = set.contains(StandardOpenOption.WRITE) && WRITE_EXTRAS.containsAll(without(set));
        if (!readOnly && !writeOnly) return countedAt(args);
        boolean create = set.contains(StandardOpenOption.CREATE);
        boolean createNew = set.contains(StandardOpenOption.CREATE_NEW);
        boolean truncate = set.contains(StandardOpenOption.TRUNCATE_EXISTING);
        // The model's factories answer two opens: `newInputStream` of an existing file and
        // `newOutputStream`'s create-or-truncate. JDK 25 opens the rest as open(2) does, and
        // these differ from those two only in what exists, which the model answers. The path's
        // ancestors come first (the model counts a stat below a regular file, so the file's own
        // `exists` is asked only once its parent is a directory):
        // - an ancestor that is a regular file: ENOTDIR (`FileSystemException`, "Not a
        //   directory"), whatever the options;
        // - a missing parent: ENOENT (`NoSuchFileException`), whatever the options;
        // then the file:
        // - CREATE_NEW of an existing file: EEXIST (`FileAlreadyExistsException`);
        // - a read, or a write without CREATE/CREATE_NEW, of a missing file: ENOENT;
        // - CREATE_NEW of a missing file, or TRUNCATE_EXISTING of an existing one: the
        //   create-or-truncate open, the same file afterwards.
        // Write-only without TRUNCATE_EXISTING (an in-place overwrite of an existing file) is
        // counted, as the model counts it.
        long before = Boundary.countedCalls();
        if (before < 0) return countedAt(args);
        int parent = parent(path, before);
        if (parent == PARENT_UNKNOWN) return countedAt(args);
        if (parent == PARENT_FILE) throw new java.nio.file.FileSystemException(path.toString(), null, "Not a directory");
        if (parent == PARENT_MISSING) throw new java.nio.file.NoSuchFileException(path.toString());
        String text = Models.pathText(path);
        Boolean exists = kind(text, "exists");
        if (exists == null || !clean(before)) return countedAt(args);
        if (writeOnly && createNew && exists) throw new java.nio.file.FileAlreadyExistsException(path.toString());
        if (!exists && (readOnly || !create && !createNew)) throw new java.nio.file.NoSuchFileException(path.toString());
        if (writeOnly && exists && !truncate && !createNew) return countedAt(args);
        Object stream = readOnly
                ? FileStreams.openChannel("newInputStream", NEW_INPUT, path, new OpenOption[0])
                : FileStreams.openChannel("newOutputStream", NEW_OUTPUT, path, new OpenOption[0]);
        if (stream instanceof InputStream in && FileStreams.standIn(in)) return new Channel(in, null);
        if (stream instanceof OutputStream out && FileStreams.standIn(out)) return new Channel(null, out);
        // The model counted the open: the factory's placeholder stood for the stream.
        return Placeholders.forCall(FileChannel.class, OWNER, "open", OPEN);
    }

    private static final int PARENT_DIRECTORY = 0, PARENT_MISSING = 1, PARENT_FILE = 2, PARENT_UNKNOWN = 3;

    /**
     * What open(2) finds above {@code path}: its parent a directory ({@code PARENT_DIRECTORY}, also
     * for a bare name, whose parent is the working directory), missing below a directory
     * ({@code PARENT_MISSING}: ENOENT), or a regular file at the nearest ancestor that exists
     * ({@code PARENT_FILE}: ENOTDIR). {@code PARENT_UNKNOWN} when the model counted a step. The
     * walk goes up from the parent, so no stat is asked below a file.
     */
    private static int parent(Path path, long before) {
        boolean first = true;
        for (Path up = path.getParent(); up != null; up = up.getParent(), first = false) {
            String text = Models.pathText(up);
            Boolean exists = kind(text, "exists");
            if (exists == null || !clean(before)) return PARENT_UNKNOWN;
            if (!exists) continue;
            Boolean directory = kind(text, "isDirectory");
            if (directory == null || !clean(before)) return PARENT_UNKNOWN;
            if (!directory) return PARENT_FILE;
            return first ? PARENT_DIRECTORY : PARENT_MISSING;
        }
        // No ancestor exists: a relative path below the working directory, or a bare name.
        return first ? PARENT_DIRECTORY : PARENT_MISSING;
    }

    /** The model's answer for {@code Files.exists}/{@code isDirectory} of {@code text}, or null. */
    private static Boolean kind(String text, String member) {
        Object answer = Boundary.model("java/nio/file/Files", member, "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                new String[] {text, null, "0"});
        return answer instanceof Boolean known ? known : null;
    }

    private static boolean clean(long before) {
        return before >= 0 && Boundary.countedCalls() == before;
    }

    private static Set<StandardOpenOption> without(Set<StandardOpenOption> set) {
        var rest = EnumSet.copyOf(set);
        rest.remove(StandardOpenOption.WRITE);
        return rest;
    }

    /**
     * A mod's call on a {@code FileChannel} member Policy guards ({@code read(ByteBuffer)},
     * {@code write(ByteBuffer)}, {@code close}, {@code isOpen}, {@code position()}): run on a
     * channel {@link #open} answered, counted on any other.
     */
    static Object guarded(Object receiver, String name, String desc, Object[] args, Class<?> result) throws Throwable {
        if (!(receiver instanceof Channel channel)) return counted(name, desc, result, args);
        return switch (name + desc) {
            case "read(Ljava/nio/ByteBuffer;)I" -> channel.read((ByteBuffer) args[1]);
            case "write(Ljava/nio/ByteBuffer;)I" -> channel.write((ByteBuffer) args[1]);
            case "close()V" -> { channel.close(); yield null; }
            case "isOpen()Z" -> channel.isOpen();
            case "position()J" -> channel.position();
            default -> counted(name, desc, result, args);
        };
    }

    /**
     * {@code Channels.newReader}/{@code newWriter} over a channel {@link #open} answered, with a
     * coder or charset the JDK defines (the boot loader's class): the JDK's own
     * {@code StreamDecoder}/{@code StreamEncoder}, which read and write only through the
     * channel's {@code read}/{@code write} and close it. Anything else is counted, as all of
     * {@code Channels} was before.
     */
    static Object channels(String name, String desc, Object[] args, Class<?> result) {
        if (args.length >= 2 && (args[0] instanceof Channel) && args[1] != null
                && args[1].getClass().getClassLoader() == null) {
            switch (name + desc) {
                case "newReader(Ljava/nio/channels/ReadableByteChannel;Ljava/nio/charset/CharsetDecoder;I)Ljava/io/Reader;":
                    return java.nio.channels.Channels.newReader((ReadableByteChannel) args[0], (CharsetDecoder) args[1], (int) args[2]);
                case "newWriter(Ljava/nio/channels/WritableByteChannel;Ljava/nio/charset/CharsetEncoder;I)Ljava/io/Writer;":
                    return java.nio.channels.Channels.newWriter((WritableByteChannel) args[0], (CharsetEncoder) args[1], (int) args[2]);
                case "newReader(Ljava/nio/channels/ReadableByteChannel;Ljava/nio/charset/Charset;)Ljava/io/Reader;":
                    return java.nio.channels.Channels.newReader((ReadableByteChannel) args[0], (Charset) args[1]);
                case "newWriter(Ljava/nio/channels/WritableByteChannel;Ljava/nio/charset/Charset;)Ljava/io/Writer;":
                    return java.nio.channels.Channels.newWriter((WritableByteChannel) args[0], (Charset) args[1]);
                default:
                    break;
            }
        }
        skipped(true, name, desc, args);
        return Boundary.counted("java/nio/channels/Channels", name, desc, result,
                Boundary.operandTier("java/nio/channels/Channels", name, desc, args));
    }

    /**
     * The counted {@link #open} of a default path whose options are all {@code StandardOpenOption}s.
     * It creates, truncates, overwrites or deletes the file at that path at most, so it names the
     * path to the session's declared files, and the other ones stay known. It is still counted and
     * still sets the epoch. The answer is refused at its return ({@code FileChannel} has no
     * placeholder), so the mod writes nothing through it here. The JDK's channel would write that
     * same file later, even once renamed or linked: the epoch leaves such a call counted, and it
     * taints its target, or every declared file.
     */
    private static Object countedAt(Object[] args) {
        return Boundary.countedAt(OWNER, "open", OPEN, FileChannel.class, args, Models.plainPaths(args, 0, 1));
    }

    /** Counted, with the operand tier the COUNT plan these members had before gave it. */
    private static Object counted(String name, String desc, Class<?> result, Object[] args) {
        return Boundary.counted(OWNER, name, desc, result, Boundary.operandTier(OWNER, name, desc, args));
    }

    private static Object countedHere(String name, String desc, Class<?> result) {
        return Boundary.counted(OWNER, name, desc, result);
    }

    /** Whether {@link #open} ever answered a channel, so that no other launch looks for one. */
    private static volatile boolean opened;

    /**
     * A counted or refused call was not run. On JDK 25 it could have moved the position of a
     * channel {@link #open} answered: its receiver, or an operand (a transfer's other end, or the
     * channel under a {@code Channels} stream, whose placeholder refuses every later read).
     */
    static void skipped(boolean isStatic, String name, String desc, Object[] args) {
        if (!opened) return;
        for (int i = 0; i < args.length; i++) {
            if (i == 0 && !isStatic && args[0] instanceof Channel channel) {
                if (channel.movedBy(name, desc)) channel.moved = true;
            } else {
                lose(args[i]);
            }
        }
    }

    /** The position of a channel that is {@code value}, or in it when it is an array, is unknown. */
    static void lose(Object value) {
        for (Channel channel : within(value, 0)) channel.moved = true;
    }

    /** Whether {@code value} is or holds a channel, as {@link #lose} looks for one. */
    static boolean holds(Object value) {
        return opened && !within(value, 0).isEmpty();
    }

    /** Only arrays are entered, so no mod code runs. {@code Method.invoke}'s operands are two deep. */
    private static List<Channel> within(Object value, int depth) {
        if (value instanceof Channel channel) return List.of(channel);
        if (depth > 2 || !(value instanceof Object[] elements)) return List.of();
        List<Channel> found = List.of();
        for (Object element : elements) {
            List<Channel> more = within(element, depth + 1);
            if (more.isEmpty()) continue;
            if (found.isEmpty()) found = new ArrayList<>();
            found.addAll(more);
        }
        return found;
    }

    /** The channel: one stand-in stream, read or written front to back. */
    static final class Channel extends FileChannel {
        private final InputStream in;
        private final OutputStream out;
        private long position;
        /** A skipped call may have moved the position. Nothing the model answers sets it again. */
        private volatile boolean moved;

        Channel(InputStream in, OutputStream out) {
            this.in = in;
            this.out = out;
            opened = true;
        }

        /** The stand-in this channel wraps, for {@link FileStreams#poison}. */
        Object stream() { return in != null ? in : out; }

        /**
         * Whether JDK 25's {@code name desc} on this channel can change its position, or close it.
         * Positioned I/O, transfers (they move the other channel) and the queries do not, and a
         * read or a write in the wrong mode throws first. A member not named here can.
         */
        private boolean movedBy(String name, String desc) {
            return switch (name) {
                case "size", "force", "lock", "tryLock", "map", "isOpen", "transferTo", "transferFrom" -> false;
                case "position" -> desc.startsWith("(J)");
                case "read" -> in != null && !desc.equals("(Ljava/nio/ByteBuffer;J)I");
                case "write" -> out != null && !desc.equals("(Ljava/nio/ByteBuffer;J)I");
                case "truncate" -> out != null;
                default -> true;
            };
        }

        /** An override below that JDK or library code reached itself, not through a mod's call site. */
        private Object skip(String name, String desc, Class<?> result, Object... operands) {
            if (movedBy(name, desc)) moved = true;
            lose(operands);
            return countedHere(name, desc, result);
        }

        // JDK 25's order (`FileChannelImpl.implRead`/`implWrite`/`position`, then
        // `IOUtil.read`/`write`): `ensureOpen` (ClosedChannelException), the mode
        // (NonReadable/NonWritableChannelException), `beginBlocking` (an interrupted thread closes
        // the channel and gets ClosedByInterruptException), then the buffer: `IOUtil.read`
        // refuses a read-only destination with IllegalArgumentException("Read-only buffer")
        // before reading anything, whatever it has room for and wherever the file is; `write`
        // reads a read-only source as any other. A null buffer throws the JDK's
        // NullPointerException at that step, whose message names the JDK's own frame; it is
        // counted rather than imitated.

        @Override public int read(ByteBuffer dst) throws IOException {
            if (!isOpen()) throw new ClosedChannelException();
            if (in == null) throw new NonReadableChannelException();
            if (interrupted()) return (int) countedHere("read", "(Ljava/nio/ByteBuffer;)I", int.class);
            if (dst == null) return (int) countedHere("read", "(Ljava/nio/ByteBuffer;)I", int.class);
            if (dst.isReadOnly()) throw new IllegalArgumentException("Read-only buffer");
            int len = dst.remaining();
            if (len == 0) return 0;
            if (moved) {
                // Which bytes come next is unknown. Refused, for the loop named below.
                countedHere("read", "(Ljava/nio/ByteBuffer;)I", int.class);
                throw decaf.rt.Bridge.refuse(OWNER
                        + "#read(Ljava/nio/ByteBuffer;)I: a skipped call may have moved the position");
            }
            byte[] bytes = new byte[len];
            // A read the model counts answers 0 bytes, which the JDK's `StreamDecoder` would
            // ask for again for ever: refused instead (the realpack-r16 B3 rule, never count and
            // return inside a loop only the answer could end).
            long before = Boundary.countedCalls();
            boolean answered = false;
            int n;
            try {
                n = in.read(bytes, 0, len);
                answered = before >= 0 && Boundary.countedCalls() == before;
            } finally {
                if (!answered) moved = true;
            }
            if (!answered) {
                throw decaf.rt.Bridge.refuse(OWNER + "#read(Ljava/nio/ByteBuffer;)I: the file model counted the read");
            }
            if (n > 0) {
                dst.put(bytes, 0, n);
                position += n;
            }
            return n;
        }

        @Override public int write(ByteBuffer src) throws IOException {
            if (!isOpen()) throw new ClosedChannelException();
            if (out == null) throw new NonWritableChannelException();
            if (interrupted()) return (int) countedHere("write", "(Ljava/nio/ByteBuffer;)I", int.class);
            if (src == null) return (int) countedHere("write", "(Ljava/nio/ByteBuffer;)I", int.class);
            int len = src.remaining();
            byte[] bytes = new byte[len];
            src.get(bytes);
            if (moved && len > 0) {
                // The bytes land at an unknown offset: counted, which leaves the files unknown. A
                // blocking file channel still takes them all, wherever it is, and
                // `StreamEncoder` would ask for ever on a 0.
                countedHere("write", "(Ljava/nio/ByteBuffer;)I", int.class);
                return len;
            }
            boolean written = false;
            try {
                out.write(bytes, 0, len);
                written = true;
            } finally {
                if (!written) moved = true;
            }
            position += len;
            return len;
        }

        @Override public long position() throws IOException {
            if (!isOpen()) throw new ClosedChannelException();
            if (interrupted() || moved) return (long) countedHere("position", "()J", long.class);
            return position;
        }

        /**
         * Review r19 L2: JDK 25 brackets {@code read}, {@code write} and {@code position()} in
         * {@code beginBlocking}/{@code endBlocking}, so on a thread whose interrupt status is set
         * it closes the channel and throws {@code ClosedByInterruptException} (even for an empty
         * buffer). This channel does not: a mod cannot set the status in a clean run today,
         * because {@code Thread#interrupt} is counted (Policy) and the status is never set. If a
         * thread here is interrupted anyway, the call is counted rather than answered without
         * the close.
         */
        private static boolean interrupted() {
            return Thread.currentThread().isInterrupted();
        }

        @Override protected void implCloseChannel() throws IOException {
            if (in != null) in.close();
            else out.close();
        }

        // ---- counted: what the model does not follow ----------------------------------------

        @Override public long read(ByteBuffer[] dsts, int offset, int length) {
            return (long) skip("read", "([Ljava/nio/ByteBuffer;II)J", long.class);
        }
        @Override public long write(ByteBuffer[] srcs, int offset, int length) {
            return (long) skip("write", "([Ljava/nio/ByteBuffer;II)J", long.class);
        }
        @Override public FileChannel position(long newPosition) {
            return (FileChannel) skip("position", "(J)Ljava/nio/channels/FileChannel;", FileChannel.class);
        }
        @Override public long size() { return (long) countedHere("size", "()J", long.class); }
        @Override public FileChannel truncate(long size) {
            return (FileChannel) skip("truncate", "(J)Ljava/nio/channels/FileChannel;", FileChannel.class);
        }
        @Override public void force(boolean metaData) { countedHere("force", "(Z)V", void.class); }
        @Override public long transferTo(long position, long count, WritableByteChannel target) {
            return (long) skip("transferTo", "(JJLjava/nio/channels/WritableByteChannel;)J", long.class, target);
        }
        @Override public long transferFrom(ReadableByteChannel src, long position, long count) {
            return (long) skip("transferFrom", "(Ljava/nio/channels/ReadableByteChannel;JJ)J", long.class, src);
        }
        @Override public int read(ByteBuffer dst, long position) {
            return (int) countedHere("read", "(Ljava/nio/ByteBuffer;J)I", int.class);
        }
        @Override public int write(ByteBuffer src, long position) {
            return (int) countedHere("write", "(Ljava/nio/ByteBuffer;J)I", int.class);
        }
        @Override public MappedByteBuffer map(MapMode mode, long position, long size) {
            return (MappedByteBuffer) countedHere("map",
                    "(Ljava/nio/channels/FileChannel$MapMode;JJ)Ljava/nio/MappedByteBuffer;", MappedByteBuffer.class);
        }
        @Override public FileLock lock(long position, long size, boolean shared) {
            return (FileLock) countedHere("lock", "(JJZ)Ljava/nio/channels/FileLock;", FileLock.class);
        }
        @Override public FileLock tryLock(long position, long size, boolean shared) {
            return (FileLock) countedHere("tryLock", "(JJZ)Ljava/nio/channels/FileLock;", FileLock.class);
        }
        @Override public String toString() { return FileStreams.identity("sun.nio.ch.FileChannelImpl", this); }
    }
}

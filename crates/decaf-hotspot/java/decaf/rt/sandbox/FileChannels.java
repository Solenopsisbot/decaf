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
import java.util.EnumSet;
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
 * create, truncate and throw alike. The modelled stream factories already answer exactly that
 * open ({@link FileStreams#openChannel}). A channel here wraps the stand-in stream the factory
 * answered:
 * <ul>
 * <li>{@code read(ByteBuffer)} is one {@code read(byte[], 0, n)} of the stand-in, which, like the
 *     JDK's {@code read(2)} on a regular file, returns what is there up to {@code n}, or
 *     {@code -1} at the end;</li>
 * <li>{@code write(ByteBuffer)} writes all its bytes through the stand-in, as a blocking file
 *     channel does, and returns their count;</li>
 * <li>{@code position()} is the bytes read or written so far, which is the channel's position
 *     when nothing else moved it (nothing else can: every other member is counted);</li>
 * <li>{@code close} closes the stand-in; a read or write after it throws
 *     {@code ClosedChannelException}, a read on a write channel
 *     {@code NonReadableChannelException} and the reverse {@code NonWritableChannelException},
 *     as the JDK's do.</li>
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
        // JDK 25 (`FileChannelImpl` via `UnixChannelFactory`): neither READ nor WRITE nor APPEND
        // means READ. Read-only: READ alone (CREATE and the like are ignored when only reading,
        // but are not modelled here). Write-only: WRITE with any of CREATE, CREATE_NEW,
        // TRUNCATE_EXISTING.
        boolean readOnly = set.isEmpty() || set.equals(EnumSet.of(StandardOpenOption.READ));
        boolean writeOnly = set.contains(StandardOpenOption.WRITE) && WRITE_EXTRAS.containsAll(without(set));
        if (!readOnly && !writeOnly) return counted("open", OPEN, FileChannel.class, args);
        Object stream = readOnly
                ? FileStreams.openChannel("newInputStream", NEW_INPUT, path, new OpenOption[0])
                : FileStreams.openChannel("newOutputStream", NEW_OUTPUT, path, options.clone());
        if (stream instanceof InputStream in && FileStreams.standIn(in)) return new Channel(in, null);
        if (stream instanceof OutputStream out && FileStreams.standIn(out)) return new Channel(null, out);
        // The model counted the open: the factory's placeholder stood for the stream.
        return Placeholders.forCall(FileChannel.class, OWNER, "open", OPEN);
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
        return Boundary.counted("java/nio/channels/Channels", name, desc, result,
                Boundary.operandTier("java/nio/channels/Channels", name, desc, args));
    }

    /** Counted, with the operand tier the COUNT plan these members had before gave it. */
    private static Object counted(String name, String desc, Class<?> result, Object[] args) {
        return Boundary.counted(OWNER, name, desc, result, Boundary.operandTier(OWNER, name, desc, args));
    }

    private static Object countedHere(String name, String desc, Class<?> result) {
        return Boundary.counted(OWNER, name, desc, result);
    }

    /** The channel: one stand-in stream, read or written front to back. */
    static final class Channel extends FileChannel {
        private final InputStream in;
        private final OutputStream out;
        private long position;

        Channel(InputStream in, OutputStream out) {
            this.in = in;
            this.out = out;
        }

        /** The stand-in this channel wraps, for {@link FileStreams#poison}. */
        Object stream() { return in != null ? in : out; }

        @Override public int read(ByteBuffer dst) throws IOException {
            if (!isOpen()) throw new ClosedChannelException();
            if (in == null) throw new NonReadableChannelException();
            int len = dst.remaining();
            if (len == 0) return 0;
            byte[] bytes = new byte[len];
            // A read the model counts answers 0 bytes, which the JDK's `StreamDecoder` would
            // ask for again for ever: refused instead (the realpack-r16 B3 rule, never count and
            // return inside a loop only the answer could end).
            long before = Boundary.countedCalls();
            int n = in.read(bytes, 0, len);
            if (before < 0 || Boundary.countedCalls() != before) {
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
            int len = src.remaining();
            byte[] bytes = new byte[len];
            src.get(bytes);
            out.write(bytes, 0, len);
            position += len;
            return len;
        }

        @Override public long position() throws IOException {
            if (!isOpen()) throw new ClosedChannelException();
            return position;
        }

        @Override protected void implCloseChannel() throws IOException {
            if (in != null) in.close();
            else out.close();
        }

        // ---- counted: what the model does not follow ----------------------------------------

        @Override public long read(ByteBuffer[] dsts, int offset, int length) {
            return (long) countedHere("read", "([Ljava/nio/ByteBuffer;II)J", long.class);
        }
        @Override public long write(ByteBuffer[] srcs, int offset, int length) {
            return (long) countedHere("write", "([Ljava/nio/ByteBuffer;II)J", long.class);
        }
        @Override public FileChannel position(long newPosition) {
            return (FileChannel) countedHere("position", "(J)Ljava/nio/channels/FileChannel;", FileChannel.class);
        }
        @Override public long size() { return (long) countedHere("size", "()J", long.class); }
        @Override public FileChannel truncate(long size) {
            return (FileChannel) countedHere("truncate", "(J)Ljava/nio/channels/FileChannel;", FileChannel.class);
        }
        @Override public void force(boolean metaData) { countedHere("force", "(Z)V", void.class); }
        @Override public long transferTo(long position, long count, WritableByteChannel target) {
            return (long) countedHere("transferTo", "(JJLjava/nio/channels/WritableByteChannel;)J", long.class);
        }
        @Override public long transferFrom(ReadableByteChannel src, long position, long count) {
            return (long) countedHere("transferFrom", "(Ljava/nio/channels/ReadableByteChannel;JJ)J", long.class);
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

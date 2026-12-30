package decaf.rt.sandbox;

import java.io.ByteArrayOutputStream;
import java.nio.ByteBuffer;
import java.nio.channels.SeekableByteChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.DirectoryStream;
import java.nio.file.FileVisitOption;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.OpenOption;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.stream.Stream;

/**
 * {@code JarRoots}' {@code game-jar} root over the hand-made zip {@code args[0]} (the Rust test
 * {@code a_game_jar_root_reads_data_and_no_class} writes it), by the gate {@code Models} applies:
 * the member is on its allow-list, every path operand is a jar root's and {@code permits}. A call
 * the gate refuses prints as {@code counted}.
 */
public final class GameJarRootsCheck {
    static final OpenOption[] NONE = new OpenOption[0];
    static final LinkOption[] LINKS = new LinkOption[0];
    static final String PATH = "Ljava/nio/file/Path;";
    static final String OPEN = "[Ljava/nio/file/OpenOption;";
    static final String LINK = "[Ljava/nio/file/LinkOption;";

    static String run(String name, String desc, Object... args) throws Throwable {
        return run("java/nio/file/Files", name, desc, args);
    }

    static String run(String owner, String name, String desc, Object[] args) throws Throwable {
        var allowed = owner.equals("java/nio/file/Files") ? Models.JAR_FILES : Models.JAR_PATH;
        if (!allowed.contains(name) || !JarRoots.onlyOurs(args) || !JarRoots.permits(owner, name, args)) {
            return "counted";
        }
        try {
            return show(JarRoots.call(owner, name, desc, args));
        } catch (Exception e) {
            return "throws " + e.getClass().getSimpleName();
        }
    }

    static String show(Object value) throws Exception {
        if (value instanceof byte[] bytes) return new String(bytes, StandardCharsets.UTF_8);
        if (value instanceof java.io.InputStream in) {
            try (in) { return show(in.readAllBytes()); }
        }
        if (value instanceof java.io.BufferedReader in) {
            try (in) { return String.valueOf(in.readLine()); }
        }
        if (value instanceof SeekableByteChannel channel) {
            try (channel) {
                if (!JarRoots.ownsChannel(channel)) return "not ours";
                var buffer = ByteBuffer.allocate((int) channel.size());
                while (buffer.hasRemaining() && channel.read(buffer) >= 0) {}
                return show(buffer.array()) + " at " + channel.position();
            }
        }
        if (value instanceof Stream<?> stream) {
            try (stream) { return String.join(" ", stream.map(String::valueOf).toList()); }
        }
        if (value instanceof DirectoryStream<?> stream) {
            try (stream) {
                var all = new ArrayList<String>();
                for (var path : stream) all.add(path.toString());
                return String.join(" ", all);
            }
        }
        return String.valueOf(value);
    }

    static void expect(String what, String expected, String actual) {
        if (!expected.equals(actual)) throw new AssertionError(what + ": expected <" + expected + "> got <" + actual + ">");
    }

    public static void main(String[] args) throws Throwable {
        @SuppressWarnings("unchecked")
        var roots = (List<Path>) JarRoots.answer("getRootPaths", "minecraft", args[0],
                "/horizon/unplaced/server-26.3.jar", null, "game-jar");
        Path root = roots.get(0);
        Path data = root.resolve("data/a");
        Path b = root.resolve("data/a/b.json");

        // Data files: every read the JDK's own, over the jar's bytes.
        expect("readString", "{\"b\":1}", run("readString", "(" + PATH + ")Ljava/lang/String;", b));
        expect("readAllBytes", "{\"b\":1}", run("readAllBytes", "(" + PATH + ")[B", b));
        expect("readAllLines", "[{\"b\":1}]", run("readAllLines", "(" + PATH + ")Ljava/util/List;", b));
        expect("lines", "{\"b\":1}", run("lines", "(" + PATH + ")Ljava/util/stream/Stream;", b));
        expect("newInputStream", "{\"b\":1}",
                run("newInputStream", "(" + PATH + OPEN + ")Ljava/io/InputStream;", b, NONE));
        expect("newBufferedReader", "{\"b\":1}",
                run("newBufferedReader", "(" + PATH + ")Ljava/io/BufferedReader;", b));
        expect("newByteChannel", "{\"b\":1} at 7", run("newByteChannel",
                "(" + PATH + OPEN + ")Ljava/nio/channels/SeekableByteChannel;", b, NONE));
        for (String file : new String[] {"version.json", "pack.mcmeta", "META-INF/MANIFEST.MF", "assets/x.txt"}) {
            expect(file, "text of " + file,
                    run("readString", "(" + PATH + ")Ljava/lang/String;", root.resolve(file)));
        }
        // Names, kinds and sizes: the jar's own, for every entry.
        expect("exists", "true", run("exists", "(" + PATH + LINK + ")Z", b, LINKS));
        expect("isDirectory", "true", run("isDirectory", "(" + PATH + LINK + ")Z", data, LINKS));
        expect("isRegularFile", "true", run("isRegularFile", "(" + PATH + LINK + ")Z", b, LINKS));
        expect("size", "7", run("size", "(" + PATH + ")J", b));
        expect("class size", "5", run("size", "(" + PATH + ")J", root.resolve("net/M.class")));
        // The zip file system's order: the central directory's, reversed in each folder.
        var none = new FileVisitOption[0];
        expect("list", "/data/a/d.class /data/a/c.json /data/a/b.json",
                run("list", "(" + PATH + ")Ljava/util/stream/Stream;", data));
        expect("walk", "/data/a /data/a/d.class /data/a/c.json /data/a/b.json", run("walk",
                "(" + PATH + "[Ljava/nio/file/FileVisitOption;)Ljava/util/stream/Stream;", data, none));
        expect("newDirectoryStream", "/data/a/d.class /data/a/c.json /data/a/b.json",
                run("newDirectoryStream", "(" + PATH + ")Ljava/nio/file/DirectoryStream;", data));
        // Path members: inside the archive.
        expect("toString", "/data/a/b.json", b.toString());
        expect("getFileName", "b.json", b.getFileName().toString());
        expect("relativize", "b.json", data.relativize(b).toString());
        expect("toRealPath", "/data/a/b.json", run("java/nio/file/Path", "toRealPath",
                "(" + LINK + ")" + PATH, new Object[] {root.resolve("data/a/../a/b.json"), LINKS}));
        // The archive's place is the launcher's layout.
        expect("toUri", "counted",
                run("java/nio/file/Path", "toUri", "()Ljava/net/URI;", new Object[] {b}));
        expect("getFileSystem", "counted", run("java/nio/file/Path", "getFileSystem",
                "()Ljava/nio/file/FileSystem;", new Object[] {b}));
        // Class bytes and everything else outside the data files stay counted, however spelled.
        for (String entry : new String[] {"net/M.class", "data/a/d.class", "data/../net/M.class",
                "../net/M.class", "data//a/../../net/M.class", "META-INF/X.SF", "other.txt"}) {
            Path path = root.resolve(entry);
            expect("readAllBytes " + entry, "counted", run("readAllBytes", "(" + PATH + ")[B", path));
            expect("newInputStream " + entry, "counted",
                    run("newInputStream", "(" + PATH + OPEN + ")Ljava/io/InputStream;", path, NONE));
            expect("newByteChannel " + entry, "counted", run("newByteChannel",
                    "(" + PATH + OPEN + ")Ljava/nio/channels/SeekableByteChannel;", path, NONE));
            expect("copy out " + entry, "true", String.valueOf(JarRoots.copySource(path) == null));
        }
        // copy(Path, OutputStream) names one path only, and is gated the same.
        expect("copy class to a stream", "counted", run("copy",
                "(" + PATH + "Ljava/io/OutputStream;)J", root.resolve("net/M.class"), new ByteArrayOutputStream()));
        // A missing entry hands out nothing: the JDK's own exception.
        expect("missing", "throws NoSuchFileException",
                run("readString", "(" + PATH + ")Ljava/lang/String;", root.resolve("data/none.json")));
        expect("missing class", "throws NoSuchFileException",
                run("readString", "(" + PATH + ")Ljava/lang/String;", root.resolve("net/None.class")));
        // Writes: the read-only zip file system's own refusal.
        expect("write", "throws ReadOnlyFileSystemException", run("writeString",
                "(" + PATH + "Ljava/lang/CharSequence;" + OPEN + ")" + PATH, b, "x", NONE));
        expect("create", "throws ReadOnlyFileSystemException", run("createFile",
                "(" + PATH + "[Ljava/nio/file/attribute/FileAttribute;)" + PATH, root.resolve("data/new"),
                new java.nio.file.attribute.FileAttribute<?>[0]));
        expect("delete", "throws ReadOnlyFileSystemException", run("delete", "(" + PATH + ")V", b));
        // Times and attributes are counted: the zone is the launch's.
        expect("getLastModifiedTime", "counted",
                run("getLastModifiedTime", "(" + PATH + LINK + ")Ljava/nio/file/attribute/FileTime;", b, LINKS));
        // A copy out of the jar takes a data file's bytes, up to the limit.
        expect("copy out", "{\"b\":1}", new String(JarRoots.copySource(b), StandardCharsets.UTF_8));
        for (Path path : new Path[] {data, root.resolve("data/none.json"), root.resolve("data/big.bin")}) {
            expect("copy out " + path, "true", String.valueOf(JarRoots.copySource(path) == null));
        }
        expect("copy out of no jar root", "true", String.valueOf(JarRoots.copySource(Path.of("x")) == null));
        JarRoots.reset();
        System.out.println("ok");
    }
}

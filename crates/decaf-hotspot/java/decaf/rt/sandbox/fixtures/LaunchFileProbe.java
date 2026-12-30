package sandboxprobe;

import java.io.File;
import java.io.FileInputStream;
import java.io.RandomAccessFile;
import java.nio.channels.FileChannel;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.stream.Stream;

/**
 * Every call shape that can observe that a file is not there, one per method
 * (docs/hotspot/sandbox.md, "What the launch makes itself"). `sandbox::tests` runs each on
 * paths the launch makes and on paths that are truly absent. A method returns what the call
 * said, or the class of what it threw.
 */
public final class LaunchFileProbe {
    private LaunchFileProbe() {}

    private interface Call {
        Object call() throws Exception;
    }

    private static String said(Call call) {
        try {
            return String.valueOf(call.call());
        } catch (Throwable e) {
            return e.getClass().getName();
        }
    }

    public static String exists(String p) {
        return said(() -> Files.exists(Path.of(p)));
    }

    public static String existsNoFollow(String p) {
        return said(() -> Files.exists(Path.of(p), LinkOption.NOFOLLOW_LINKS));
    }

    public static String notExists(String p) {
        return said(() -> Files.notExists(Path.of(p)));
    }

    public static String notExistsNoFollow(String p) {
        return said(() -> Files.notExists(Path.of(p), LinkOption.NOFOLLOW_LINKS));
    }

    public static String isRegularFile(String p) {
        return said(() -> Files.isRegularFile(Path.of(p)));
    }

    public static String isRegularFileNoFollow(String p) {
        return said(() -> Files.isRegularFile(Path.of(p), LinkOption.NOFOLLOW_LINKS));
    }

    public static String isDirectory(String p) {
        return said(() -> Files.isDirectory(Path.of(p)));
    }

    public static String isDirectoryNoFollow(String p) {
        return said(() -> Files.isDirectory(Path.of(p), LinkOption.NOFOLLOW_LINKS));
    }

    public static String readAttributes(String p) {
        return said(() -> Files.readAttributes(Path.of(p), BasicFileAttributes.class) == null);
    }

    public static String readAttributesNoFollow(String p) {
        return said(() -> Files.readAttributes(
                Path.of(p), BasicFileAttributes.class, LinkOption.NOFOLLOW_LINKS) == null);
    }

    public static String getLastModifiedTime(String p) {
        return said(() -> Files.getLastModifiedTime(Path.of(p)) == null);
    }

    public static String size(String p) {
        return said(() -> Files.size(Path.of(p)));
    }

    public static String newInputStream(String p) {
        return said(() -> Files.newInputStream(Path.of(p)) == null);
    }

    public static String newBufferedReader(String p) {
        return said(() -> Files.newBufferedReader(Path.of(p)) == null);
    }

    public static String readString(String p) {
        return said(() -> Files.readString(Path.of(p)));
    }

    public static String readAllBytes(String p) {
        return said(() -> Files.readAllBytes(Path.of(p)).length);
    }

    public static String newDirectoryStream(String p) {
        return said(() -> {
            try (DirectoryStream<Path> entries = Files.newDirectoryStream(Path.of(p))) {
                return entries.iterator().hasNext();
            }
        });
    }

    public static String list(String p) {
        return said(() -> {
            try (Stream<Path> entries = Files.list(Path.of(p))) {
                return entries.count();
            }
        });
    }

    public static String walk(String p) {
        return said(() -> {
            try (Stream<Path> entries = Files.walk(Path.of(p))) {
                return entries.count();
            }
        });
    }

    public static String fileExists(String p) {
        return said(() -> new File(p).exists());
    }

    public static String fileLength(String p) {
        return said(() -> new File(p).length());
    }

    public static String fileLastModified(String p) {
        return said(() -> new File(p).lastModified());
    }

    public static String fileList(String p) {
        return said(() -> new File(p).list() == null);
    }

    public static String fileListFiles(String p) {
        return said(() -> new File(p).listFiles() == null);
    }

    public static String fileIsFile(String p) {
        return said(() -> new File(p).isFile());
    }

    public static String fileIsDirectory(String p) {
        return said(() -> new File(p).isDirectory());
    }

    public static String fileInputStream(String p) {
        return said(() -> {
            try (var in = new FileInputStream(p)) {
                return "opened";
            }
        });
    }

    public static String randomAccessFile(String p) {
        return said(() -> {
            try (var in = new RandomAccessFile(p, "r")) {
                return "opened";
            }
        });
    }

    public static String fileChannel(String p) {
        return said(() -> {
            try (var in = FileChannel.open(Path.of(p), StandardOpenOption.READ)) {
                return "opened";
            }
        });
    }
}

package demo;

import java.io.File;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.attribute.BasicFileAttributes;

public final class Probe {
    interface Step {
        Object run() throws Exception;
    }

    static String attempt(Step step) {
        try {
            return String.valueOf(step.run());
        } catch (Exception error) {
            return error.getClass().getSimpleName() + ":" + error.getMessage();
        }
    }

    static String kind(Path path) throws Exception {
        BasicFileAttributes attributes = Files.readAttributes(path, BasicFileAttributes.class);
        return attributes.isDirectory() + "," + attributes.isRegularFile() + ","
            + attributes.isSymbolicLink() + "," + attributes.isOther();
    }

    static String is(Path path) {
        return Files.isDirectory(path) + "/" + Files.isRegularFile(path);
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public static String run() throws Exception {
        Path a = Path.of("a.toml");
        Path empty = Path.of("empty.toml");
        Path nested = Path.of("d/e");
        Path missing = Path.of("missing.toml");
        StringBuilder out = new StringBuilder();
        Files.writeString(a, "x");
        Files.createFile(empty);
        Files.createDirectories(nested);
        out.append(kind(a)).append('|').append(kind(empty)).append('|')
            .append(kind(nested)).append('|').append(kind(Path.of("d"))).append('|');
        out.append(is(a)).append(',').append(is(empty)).append(',').append(is(nested)).append(',')
            .append(is(Path.of("d"))).append(',').append(is(missing)).append('|');
        new File("f").mkdirs();
        out.append(new File("f").isDirectory()).append(',').append(new File("f").isFile()).append(',')
            .append(new File("a.toml").isDirectory()).append(',').append(new File("a.toml").isFile())
            .append('|');
        out.append(attempt(() -> kind(missing))).append('|');
        out.append(attempt(() -> kind(Path.of("d/missing/x")))).append('|');
        out.append(attempt(() -> Files.readAttributes(a, (Class) null))).append('|');
        out.append(attempt(() -> Files.readAttributes(a, (Class) String.class))).append('|');
        out.append(attempt(() -> Files.readAttributes(null, BasicFileAttributes.class))).append('|');
        out.append(attempt(() -> Files.isDirectory(null))).append('|');
        out.append(Files.readAttributes(a, BasicFileAttributes.class)
            == Files.readAttributes(a, BasicFileAttributes.class)).append('|');
        Files.delete(Path.of("f"));
        out.append(is(Path.of("f"))).append(',').append(attempt(() -> kind(Path.of("f")))).append('|');
        Files.createDirectory(Path.of("g"));
        Files.move(Path.of("g"), Path.of("h"));
        out.append(is(Path.of("g"))).append(',').append(is(Path.of("h"))).append('|');
        // Round 4, rule 2: `.` and the empty path are never answered (`dotPaths`).
        out.append(java.util.stream.Stream.of(a, nested, missing)
            .filter(Files::isDirectory).toList().size());
        return out.toString();
    }

    /// Round 4, rule 2: the working directory as `.` and as the empty path (JDK 25: a
    /// directory, `true,false,false,false` and `true/false`) are counted, not answered.
    public static String dotPaths() throws Exception {
        Files.readAttributes(Path.of("."), BasicFileAttributes.class);
        Files.isDirectory(Path.of(""));
        Files.isRegularFile(Path.of(""));
        return "counted";
    }

    /// Where `realPaths` works: an absolute directory. The oracle's driver
    /// sets it to the JVM's working directory. In the runtime it is a directory under the
    /// game directory (review round 3: an absolute path outside the modelled roots is
    /// counted, so `/w` would answer nothing).
    public static String base = "/horizon/game/w";

    public static String realPaths() throws Exception {
        Path root = Path.of(base);
        Path dir = Files.createDirectories(root.resolve("d"));
        Path file = Files.writeString(dir.resolve("x.toml"), "x");
        StringBuilder out = new StringBuilder();
        out.append(file.toRealPath().equals(file)).append(',')
            .append(dir.toRealPath().equals(dir)).append('|');
        out.append(attempt(() -> dir.resolve("missing").toRealPath())).append('|');
        out.append(Path.of("a//b/").equals(Path.of("a/b"))).append(',')
            .append(Path.of("a/b").equals(Path.of("a/c"))).append(',')
            .append(Path.of("a").equals("a")).append(',')
            .append(Path.of("a//b/").hashCode()).append(',').append(Path.of("/a").hashCode());
        return out.toString().replace(base, "<base>");
    }

    /// `realPaths`' path under a regular file (JDK 25:
    /// `FileSystemException:<base>/d/x.toml/y: Not a directory`). Review round 3: a path
    /// with an ancestor that is not a directory is counted, so it was split out of `realPaths`.
    public static String realPathUnderFile() throws Exception {
        Path dir = Files.createDirectories(Path.of(base).resolve("d"));
        Path file = Files.writeString(dir.resolve("x.toml"), "x");
        return attempt(() -> file.resolve("y").toRealPath()).replace(base, "<base>");
    }

    /// The attributes the model cannot know: counted.
    public static String counted() throws Exception {
        Path a = Path.of("a.toml");
        Files.writeString(a, "x");
        BasicFileAttributes attributes = Files.readAttributes(a, BasicFileAttributes.class);
        attributes.size();
        attributes.lastModifiedTime();
        attributes.fileKey();
        return String.valueOf(attributes.isRegularFile());
    }
}

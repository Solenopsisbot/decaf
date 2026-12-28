package decaf.rt.sandbox;

import java.io.IOException;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.attribute.BasicFileAttributes;
import java.nio.file.attribute.FileTime;

/**
 * {@code Files.readAttributes(path, BasicFileAttributes.class)} over the file model
 * (docs/hotspot/sandbox.md, "File attributes"). The model knows whether a path is a folder or a
 * file and that neither is a link; sizes, times and the inode stay counted, as they are for a
 * mod's direct questions about them.
 */
final class FileKinds {
    private FileKinds() {}

    static final String ATTRIBUTES = "java/nio/file/attribute/BasicFileAttributes";
    private static final String READ = "(Ljava/nio/file/Path;Ljava/lang/Class;[Ljava/nio/file/LinkOption;)"
            + "Ljava/nio/file/attribute/BasicFileAttributes;";

    /**
     * Whether the model answers: a default path, exactly {@code BasicFileAttributes}, and no option
     * but {@code NOFOLLOW_LINKS}, which changes nothing where there are no links.
     */
    static boolean answers(String name, String desc, Object[] args) {
        if (!name.equals("readAttributes") || !desc.equals(READ)) return false;
        if (args[0] == null || args[0].getClass() != Models.DEFAULT_PATH
                || args[1] != BasicFileAttributes.class || !(args[2] instanceof LinkOption[] options)) return false;
        for (LinkOption option : options) if (option != LinkOption.NOFOLLOW_LINKS) return false;
        return true;
    }

    /** A missing path throws from the model, as the JDK's own call does. Null is a counted call. */
    static Object read(String owner, String name, String desc, Object[] args) throws IOException {
        String kind = (String) Boundary.model(owner, name, desc,
                new String[] {Models.pathText((Path) args[0]), null, null});
        if (kind == null) return decaf.rt.Placeholders.forCall(BasicFileAttributes.class, owner, name, desc);
        return new Kind(kind.equals("folder"));
    }

    /** A question about the kind. Only the stand-in below answers. */
    static Object guarded(Object receiver, String owner, String name, String desc, Object[] args, Class<?> result) {
        if (receiver instanceof Kind kind) {
            switch (name + desc) {
                case "isDirectory()Z": return kind.folder;
                case "isRegularFile()Z": return !kind.folder;
                case "isSymbolicLink()Z", "isOther()Z": return false;
                default: break;
            }
        }
        return Boundary.counted(owner, name, desc, result, Boundary.operandTier(owner, name, desc, args));
    }

    /** Whether {@code type} is the stand-in: its {@code getClass} is counted (FileStreams.jdkClass). */
    static boolean standIn(Class<?> type) { return type == Kind.class; }

    /** What the path was when it was asked about. Two calls make two, as in the JDK. */
    static final class Kind implements BasicFileAttributes {
        private final boolean folder;

        Kind(boolean folder) { this.folder = folder; }

        @Override public boolean isDirectory() { return folder; }
        @Override public boolean isRegularFile() { return !folder; }
        @Override public boolean isSymbolicLink() { return false; }
        @Override public boolean isOther() { return false; }
        @Override public long size() { throw new AssertionError("counted"); }
        @Override public FileTime lastModifiedTime() { throw new AssertionError("counted"); }
        @Override public FileTime lastAccessTime() { throw new AssertionError("counted"); }
        @Override public FileTime creationTime() { throw new AssertionError("counted"); }
        @Override public Object fileKey() { throw new AssertionError("counted"); }

        @Override public String toString() {
            return "sun.nio.fs.UnixFileAttributes$UnixAsBasicFileAttributes@" + Integer.toHexString(hashCode());
        }
    }
}

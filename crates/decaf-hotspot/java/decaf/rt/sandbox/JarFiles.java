package decaf.rt.sandbox;

import java.io.IOException;
import java.net.URI;
import java.nio.channels.SeekableByteChannel;
import java.nio.file.AccessDeniedException;
import java.nio.file.AccessMode;
import java.nio.file.CopyOption;
import java.nio.file.DirectoryStream;
import java.nio.file.FileStore;
import java.nio.file.FileSystem;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.OpenOption;
import java.nio.file.Path;
import java.nio.file.PathMatcher;
import java.nio.file.ReadOnlyFileSystemException;
import java.nio.file.StandardOpenOption;
import java.nio.file.WatchEvent;
import java.nio.file.WatchKey;
import java.nio.file.WatchService;
import java.nio.file.attribute.BasicFileAttributes;
import java.nio.file.attribute.FileAttribute;
import java.nio.file.attribute.FileAttributeView;
import java.nio.file.attribute.UserPrincipalLookupService;
import java.nio.file.spi.FileSystemProvider;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;

/**
 * realpack-r8: the mod jars of the install Decaf presents, as files the JDK's zip file system can
 * sit on (docs/hotspot/fabric.md, "Mod roots").
 *
 * <p>Fabric Loader 0.20.1 opens a mod's root as a JDK zip file system over the jar's path in the
 * game's install, and that path shows through: the file system's {@code toString()} is the jar
 * path's, and every {@code ZipPath#toUri()} is {@code jar:} + the jar path's {@code toUri()} +
 * {@code !} + the entry. Decaf presents an install at {@code /horizon} ({@code getGameDir()} is
 * {@code /horizon/game}, {@code getModsDir()} {@code /horizon/mods}), but holds the jar
 * somewhere else on the host. A {@link #path} here is the jar at its presented path: it prints
 * and converts to a URI as a default-file-system path of that name does on Linux, and the only
 * thing it can do is let the zip file system read the bytes of the host file Decaf holds.
 *
 * <p>The JDK's {@code ZipFileSystem} uses its archive path for exactly these (JDK 25, {@code
 * jdk.zipfs}): {@code Files.notExists}, the provider's {@code checkAccess(READ)}, {@code
 * Files.isWritable}, {@code Files.readAttributes(BasicFileAttributes)} (the provider's
 * {@code ensureFile}), {@code Files.newByteChannel(READ)}, {@code toString()} and {@code toUri()};
 * writing an archive back ({@code sync}, temporary files) never happens on a read-only one. So
 * this provider answers those, refuses every change ({@code ReadOnlyFileSystemException}), and
 * throws {@code UnsupportedOperationException} for anything else. Nothing here is reachable
 * from mod code: a mod gets {@code ZipPath}s, and the zip file system's {@code provider()},
 * {@code getFileStores()} and {@code Files.getFileStore} are counted by the sandbox policy.
 */
final class JarFiles {
    private JarFiles() {}

    private static final Provider PROVIDER = new Provider();
    private static final Jars FILE_SYSTEM = new Jars();

    /** The jar presented at {@code shown}, whose bytes are those of the host file {@code file}. */
    static Path path(String shown, Path file) {
        return new JarPath(shown, file);
    }

    /** The one file system of the presented jars. */
    private static final class Jars extends FileSystem {
        @Override public FileSystemProvider provider() { return PROVIDER; }
        @Override public void close() { throw new UnsupportedOperationException(); }
        @Override public boolean isOpen() { return true; }
        @Override public boolean isReadOnly() { return true; }
        @Override public String getSeparator() { return "/"; }
        @Override public Iterable<Path> getRootDirectories() { return List.of(); }
        @Override public Iterable<FileStore> getFileStores() { return List.of(); }
        @Override public Set<String> supportedFileAttributeViews() { return Set.of("basic"); }
        @Override public Path getPath(String first, String... more) { throw new UnsupportedOperationException(); }
        @Override public PathMatcher getPathMatcher(String syntax) { throw new UnsupportedOperationException(); }
        @Override public UserPrincipalLookupService getUserPrincipalLookupService() {
            throw new UnsupportedOperationException();
        }
        @Override public WatchService newWatchService() { throw new UnsupportedOperationException(); }
    }

    /** One presented jar. Absolute, with no root, parent or name of its own to walk. */
    private static final class JarPath implements Path {
        private final String shown;
        private final Path file;
        private URI uri;

        JarPath(String shown, Path file) {
            if (!shown.startsWith("/")) throw new IllegalArgumentException(shown);
            this.shown = shown;
            this.file = file;
        }

        Path file() { return file; }

        @Override public FileSystem getFileSystem() { return FILE_SYSTEM; }
        @Override public boolean isAbsolute() { return true; }
        @Override public Path getRoot() { return null; }
        @Override public Path getFileName() { return null; }
        @Override public Path getParent() { return null; }
        @Override public int getNameCount() { throw new UnsupportedOperationException(); }
        @Override public Path getName(int index) { throw new UnsupportedOperationException(); }
        @Override public Path subpath(int begin, int end) { throw new UnsupportedOperationException(); }
        @Override public boolean startsWith(Path other) { throw new UnsupportedOperationException(); }
        @Override public boolean endsWith(Path other) { throw new UnsupportedOperationException(); }
        @Override public Path normalize() { return this; }
        @Override public Path resolve(Path other) { throw new UnsupportedOperationException(); }
        @Override public Path relativize(Path other) { throw new UnsupportedOperationException(); }
        @Override public Path toAbsolutePath() { return this; }
        @Override public Path toRealPath(LinkOption... options) { return this; }
        @Override public WatchKey register(WatchService watcher, WatchEvent.Kind<?>[] events,
                WatchEvent.Modifier... modifiers) {
            throw new UnsupportedOperationException();
        }
        @Override public int compareTo(Path other) { return shown.compareTo(((JarPath) other).shown); }

        /**
         * The URI a default-file-system path of this name has on Linux ({@code UnixUriUtils}):
         * {@code file://} and the percent-encoded path, with no trailing slash, since the jar is a
         * file. The JDK builds it for a path that does not exist on this host the same way it
         * does for the game's jar, so it asks the JDK.
         */
        @Override public synchronized URI toUri() {
            if (uri == null) uri = Path.of(shown).toUri();
            return uri;
        }

        @Override public String toString() { return shown; }
        @Override public boolean equals(Object other) {
            return other instanceof JarPath that && shown.equals(that.shown) && file.equals(that.file);
        }
        @Override public int hashCode() { return Objects.hash(shown, file); }
    }

    private static Path file(Path path) {
        if (path instanceof JarPath jar) return jar.file();
        throw new java.nio.file.ProviderMismatchException();
    }

    private static final class Provider extends FileSystemProvider {
        @Override public String getScheme() { return "decaf-jar"; }
        @Override public FileSystem newFileSystem(URI uri, Map<String, ?> env) { throw new UnsupportedOperationException(); }
        @Override public FileSystem getFileSystem(URI uri) { throw new UnsupportedOperationException(); }
        @Override public Path getPath(URI uri) { throw new UnsupportedOperationException(); }

        /** The jar's bytes, read only. */
        @Override public SeekableByteChannel newByteChannel(Path path, Set<? extends OpenOption> options,
                FileAttribute<?>... attrs) throws IOException {
            for (OpenOption option : options) {
                if (option != StandardOpenOption.READ) throw new ReadOnlyFileSystemException();
            }
            if (attrs.length != 0) throw new ReadOnlyFileSystemException();
            return Files.newByteChannel(file(path), StandardOpenOption.READ);
        }

        @Override public DirectoryStream<Path> newDirectoryStream(Path dir, DirectoryStream.Filter<? super Path> filter) {
            throw new UnsupportedOperationException();
        }
        @Override public void createDirectory(Path dir, FileAttribute<?>... attrs) { throw new ReadOnlyFileSystemException(); }
        @Override public void delete(Path path) { throw new ReadOnlyFileSystemException(); }
        @Override public void copy(Path source, Path target, CopyOption... options) { throw new ReadOnlyFileSystemException(); }
        @Override public void move(Path source, Path target, CopyOption... options) { throw new ReadOnlyFileSystemException(); }
        @Override public boolean isSameFile(Path path, Path path2) { return path.equals(path2); }
        @Override public boolean isHidden(Path path) { return false; }
        @Override public FileStore getFileStore(Path path) { throw new UnsupportedOperationException(); }

        /** Readable when the host file is; never writable or executable. */
        @Override public void checkAccess(Path path, AccessMode... modes) throws IOException {
            for (AccessMode mode : modes) {
                if (mode != AccessMode.READ) throw new AccessDeniedException(path.toString());
            }
            Path file = file(path);
            file.getFileSystem().provider().checkAccess(file, AccessMode.READ);
        }

        @Override public <V extends FileAttributeView> V getFileAttributeView(Path path, Class<V> type,
                LinkOption... options) {
            return null;
        }

        /** The host file's basic attributes: a regular file, which the zip provider checks. */
        @Override public <A extends BasicFileAttributes> A readAttributes(Path path, Class<A> type,
                LinkOption... options) throws IOException {
            if (type != BasicFileAttributes.class) throw new UnsupportedOperationException();
            return Files.readAttributes(file(path), type);
        }

        @Override public Map<String, Object> readAttributes(Path path, String attributes, LinkOption... options) {
            throw new UnsupportedOperationException();
        }
        @Override public void setAttribute(Path path, String attribute, Object value, LinkOption... options) {
            throw new ReadOnlyFileSystemException();
        }
    }
}

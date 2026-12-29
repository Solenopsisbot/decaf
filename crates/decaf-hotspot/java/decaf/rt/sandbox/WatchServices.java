package decaf.rt.sandbox;

import decaf.rt.Bridge;
import decaf.rt.ModClassLoader;
import java.nio.file.ClosedWatchServiceException;
import java.nio.file.FileStore;
import java.nio.file.FileSystem;
import java.nio.file.Path;
import java.nio.file.PathMatcher;
import java.nio.file.WatchKey;
import java.nio.file.WatchService;
import java.nio.file.attribute.UserPrincipalLookupService;
import java.nio.file.spi.FileSystemProvider;
import java.util.Set;
import java.util.concurrent.LinkedBlockingDeque;
import java.util.concurrent.TimeUnit;

/**
 * A {@link WatchService} nothing is registered with (docs/hotspot/sandbox.md, "Watch services
 * without a key"), for MezzConfig 0.7.1's {@code FileWatcherThread}, which JEI's initializer starts.
 *
 * <p>A JDK watch service only ever hands out keys that were registered with it. One with no key
 * answers every timed poll with null after the timeout, whatever happens to any file, so nothing
 * here needs the file model or the host. The first {@code Path.register} naming the service is
 * counted as before, and from then on so is every poll: this class never claims that a watched
 * directory was quiet.
 *
 * <p>{@code FileSystems.getDefault} is answered only for the released class with unchanged bytes.
 * Its one use of the file system is the {@code newWatchService} call that follows, so the stand-in
 * reaches no other code. {@code newWatchService} is answered but still counted: that the host has an
 * inotify instance to spare is an assumption about the reference launch.
 */
final class WatchServices {
    private WatchServices() {}

    static final String CALLER = "net.mezzdev.config.modshade.net.mezzdev.filewatcher.FileWatcherThread";
    private static final String CALLER_SHA256 =
            "432e957632605fa9f6f04d61c9af689584d9697f3e62e4de16d6fac0040440f7";
    /** {@link #answer}: the call is counted as before. */
    static final Object MISS = new Object();
    private static final FileSystem DEFAULT = new Files();

    /** {@link AsyncFiles#watched}, so the loader records which bytes it defined. */
    static boolean watched(String binaryName) {
        return binaryName.equals(CALLER);
    }

    /** The answer to a call the policy counts, or {@link #MISS}. */
    static Object answer(Class<?> caller, boolean isStatic, String owner, String name, String desc, Object[] args)
            throws InterruptedException {
        if (!owner.startsWith("java/nio/file/")) return MISS;
        if (isStatic) {
            return owner.equals("java/nio/file/FileSystems") && name.equals("getDefault")
                    && desc.equals("()Ljava/nio/file/FileSystem;") && allowed(caller)
                    ? DEFAULT : MISS;
        }
        if (name.equals("register")) {
            for (Object arg : args) if (arg instanceof Service service) service.registered = true;
            return MISS;
        }
        if (args[0] == DEFAULT && owner.equals("java/nio/file/FileSystem") && name.equals("newWatchService")
                && desc.equals("()Ljava/nio/file/WatchService;") && allowed(caller)) {
            Boundary.countInert(owner, name, desc);
            return new Service();
        }
        if (!(args[0] instanceof Service service) || !owner.equals("java/nio/file/WatchService")) return MISS;
        switch (name + desc) {
            case "poll(JLjava/util/concurrent/TimeUnit;)Ljava/nio/file/WatchKey;" -> {
                if (service.registered) return MISS;
                WatchKey key = service.poll((long) args[1], (TimeUnit) args[2]);
                // Another thread may have registered a directory during the wait.
                return service.registered ? MISS : key;
            }
            case "close()V" -> {
                service.close();
                return null;
            }
            default -> {
                return MISS;
            }
        }
    }

    private static boolean allowed(Class<?> caller) {
        return caller.getName().equals(CALLER) && caller.getClassLoader() instanceof ModClassLoader loader
                && !PluginCalls.inWindow() && CALLER_SHA256.equals(loader.sourceDigest(CALLER));
    }

    /** JDK 25's {@code sun.nio.fs.AbstractWatchService}, less the keys. */
    static final class Service implements WatchService {
        private static final Object CLOSED = new Object();
        private final LinkedBlockingDeque<Object> pending = new LinkedBlockingDeque<>();
        private volatile boolean closed;
        /** A counted {@code register} named this service, so what it would report is unknown. */
        volatile boolean registered;

        @Override public WatchKey poll(long timeout, TimeUnit unit) throws InterruptedException {
            checkOpen();
            // Leave the marker for the next waiter, as the JDK's CLOSE_KEY.
            if (pending.poll(timeout, unit) == CLOSED) pending.offer(CLOSED);
            checkOpen();
            return null;
        }

        private void checkOpen() {
            if (closed) throw new ClosedWatchServiceException();
        }

        @Override public synchronized void close() {
            if (closed) return;
            closed = true;
            pending.offer(CLOSED);
        }

        // Counted at their call sites; these are a backstop.
        @Override public WatchKey poll() { throw Bridge.refuse("java/nio/file/WatchService#poll()Ljava/nio/file/WatchKey;"); }
        @Override public WatchKey take() { throw Bridge.refuse("java/nio/file/WatchService#take()Ljava/nio/file/WatchKey;"); }
    }

    /** What {@code FileSystems.getDefault} answers the allowed class. No member runs. */
    private static final class Files extends FileSystem {
        private static decaf.rt.Refused refused(String name) {
            return Bridge.refuse("java/nio/file/FileSystem#" + name);
        }
        @Override public FileSystemProvider provider() { throw refused("provider"); }
        @Override public void close() { throw refused("close"); }
        @Override public boolean isOpen() { throw refused("isOpen"); }
        @Override public boolean isReadOnly() { throw refused("isReadOnly"); }
        @Override public String getSeparator() { throw refused("getSeparator"); }
        @Override public Iterable<Path> getRootDirectories() { throw refused("getRootDirectories"); }
        @Override public Iterable<FileStore> getFileStores() { throw refused("getFileStores"); }
        @Override public Set<String> supportedFileAttributeViews() { throw refused("supportedFileAttributeViews"); }
        @Override public Path getPath(String first, String... more) { throw refused("getPath"); }
        @Override public PathMatcher getPathMatcher(String pattern) { throw refused("getPathMatcher"); }
        @Override public UserPrincipalLookupService getUserPrincipalLookupService() {
            throw refused("getUserPrincipalLookupService");
        }
        @Override public WatchService newWatchService() { throw refused("newWatchService"); }
    }
}

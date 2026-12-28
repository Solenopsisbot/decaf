package decaf.rt.sandbox;

import java.io.IOException;
import java.nio.file.ClosedWatchServiceException;
import java.nio.file.FileSystem;
import java.nio.file.FileSystems;
import java.nio.file.NoSuchFileException;
import java.nio.file.NotDirectoryException;
import java.nio.file.Path;
import java.nio.file.StandardWatchEventKinds;
import java.nio.file.WatchEvent;
import java.nio.file.WatchKey;
import java.nio.file.WatchService;
import java.nio.file.Watchable;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.locks.Condition;
import java.util.concurrent.locks.ReentrantLock;

/**
 * Watch services over the presented game directory (docs/hotspot/sandbox.md, "Watch services").
 *
 * <p>JDK 25's Linux service reads inotify events on a thread of its own and queues the keys from
 * there, so nothing orders a delivery before any point of the program: a watcher thread that has
 * not been handed an event yet is a schedule the JDK can produce. That schedule is the one answered
 * here. {@code newWatchService} is counted once, on the thread that asks, because changes to a
 * watched folder are never reported; everything after it follows without a further count, so the
 * number does not depend on how far a watcher thread got.
 *
 * <p>Only a wait answers that way ({@code poll(timeout, unit)} and {@code take}, off the dispatch
 * thread). A caller that asks without waiting, or waits on the dispatch thread, is about to act on
 * the answer in program order: counted, with a placeholder that refuses on use.
 */
final class Watches {
    private Watches() {}

    static final String SERVICE = "java/nio/file/WatchService";
    static final String KEY = "java/nio/file/WatchKey";
    static final String NEW = "()Ljava/nio/file/WatchService;";
    private static final String POLL = "(JLjava/util/concurrent/TimeUnit;)Ljava/nio/file/WatchKey;";
    private static final Set<WatchEvent.Kind<?>> KINDS = Set.of(StandardWatchEventKinds.ENTRY_CREATE,
            StandardWatchEventKinds.ENTRY_DELETE, StandardWatchEventKinds.ENTRY_MODIFY);

    /** Whether {@code receiver} is the JDK's default file system, the one the game directory is on. */
    static boolean defaultFileSystem(Object receiver) {
        return receiver == FileSystems.getDefault();
    }

    /** {@code newWatchService()} on the default file system. */
    static Object open() {
        Thread dispatch = ModThreads.dispatchThread();
        Object placeholder = Boundary.countedFileInert("java/nio/file/FileSystem", "newWatchService", NEW,
                WatchService.class);
        return dispatch == null ? placeholder : new Service(dispatch);
    }

    /**
     * {@code Path.register(service, kinds[, modifiers])}, in JDK 25's order ({@code
     * UnixPath.register}, {@code AbstractPoller.register}, {@code LinuxWatchService.implRegister}).
     */
    static Object register(String owner, String name, String desc, Object[] args) throws IOException {
        if (!(args[0] instanceof Path path) || path.getClass() != Models.DEFAULT_PATH || args.length < 3
                || !(args[1] instanceof Service service) || !(args[2] instanceof WatchEvent.Kind<?>[] given)
                || args.length > 3 && !(args[3] instanceof WatchEvent.Modifier[] m && m.length == 0)) {
            return Boundary.counted(owner, name, desc, WatchKey.class,
                    Boundary.operandTier(owner, name, desc, args));
        }
        WatchEvent.Kind<?>[] kinds = given.clone();
        boolean any = false;
        for (WatchEvent.Kind<?> kind : kinds) {
            if (kind == null) throw new NullPointerException("An element in event set is 'null'");
            if (kind == StandardWatchEventKinds.OVERFLOW) continue;
            // A kind of the mod's own: the JDK rejects it with that kind's own name().
            if (!KINDS.contains(kind)) return Boundary.countedFileInert(owner, name, desc, WatchKey.class);
            any = true;
        }
        if (!any) throw new IllegalArgumentException("No events to register");
        service.requireOpen();
        String text = Models.pathText(path);
        // What is there as the call runs, which is what inotify would find. The session does not
        // order this look against other threads: `open` was counted for all that follows.
        String there = (String) Boundary.model("java/nio/file/Path", "watched",
                "(Ljava/lang/String;)Ljava/lang/String;", new String[] {text});
        if (there == null) return Boundary.countedFileInert(owner, name, desc, WatchKey.class);
        return switch (there) {
            case "folder" -> service.key(path);
            case "file" -> throw new NotDirectoryException(text);
            default -> throw new NoSuchFileException(text);
        };
    }

    /** A member of {@code WatchService} or {@code WatchKey}: only the stand-ins below answer. */
    static Object guarded(Object receiver, String owner, String name, String desc, Object[] args,
            Class<?> result) throws InterruptedException {
        if (receiver instanceof Service service) {
            switch (name + desc) {
                case "close()V": service.close(); return null;
                case "poll" + POLL:
                    if (args[2] == null || !service.mayWait()) break;
                    return service.poll((long) args[1], (TimeUnit) args[2]);
                case "take()Ljava/nio/file/WatchKey;":
                    if (!service.mayWait()) break;
                    return service.take();
                default: break;
            }
            service.requireOpen();
            return Boundary.countedFileInert(owner, name, desc, result);
        }
        if (receiver instanceof Key key) {
            switch (name + desc) {
                case "isValid()Z": return key.isValid();
                case "cancel()V": key.cancel(); return null;
                case "watchable()Ljava/nio/file/Watchable;": return key.watchable();
                // A key that was never signalled: `reset` changes nothing.
                case "reset()Z": return key.reset();
                default: return Boundary.countedFileInert(owner, name, desc, result);
            }
        }
        return Boundary.counted(owner, name, desc, result, Boundary.operandTier(owner, name, desc, args));
    }

    static final class Service implements WatchService {
        private final Thread dispatch;
        private final ReentrantLock lock = new ReentrantLock();
        private final Condition closing = lock.newCondition();
        private final Map<Path, Key> keys = new HashMap<>();
        private volatile boolean closed;

        Service(Thread dispatch) { this.dispatch = dispatch; }

        boolean mayWait() {
            return Thread.currentThread() != dispatch && !InlineExecutor.inTask();
        }

        void requireOpen() {
            if (closed) throw new ClosedWatchServiceException();
        }

        /** One key a folder, as the JDK keeps one a watch descriptor. */
        Key key(Path path) {
            Path folder = path.toAbsolutePath().normalize();
            lock.lock();
            try {
                requireOpen();
                return keys.computeIfAbsent(folder, ignored -> new Key(this, folder, path));
            } finally { lock.unlock(); }
        }

        @Override public WatchKey poll() { throw new AssertionError("guarded"); }

        @Override public WatchKey poll(long timeout, TimeUnit unit) throws InterruptedException {
            requireOpen();
            long left = unit.toNanos(timeout);
            lock.lockInterruptibly();
            try {
                while (!closed && left > 0) left = closing.awaitNanos(left);
                requireOpen();
                return null;
            } finally { lock.unlock(); }
        }

        @Override public WatchKey take() throws InterruptedException {
            requireOpen();
            lock.lockInterruptibly();
            try {
                while (!closed) closing.await();
                throw new ClosedWatchServiceException();
            } finally { lock.unlock(); }
        }

        @Override public void close() {
            lock.lock();
            try {
                closed = true;
                keys.clear();
                closing.signalAll();
            } finally { lock.unlock(); }
        }

        /** The JDK class's name: {@code getClass} on a stand-in is counted (FileStreams.jdkClass). */
        @Override public String toString() {
            return "sun.nio.fs.LinuxWatchService@" + Integer.toHexString(hashCode());
        }
    }

    static final class Key implements WatchKey {
        private final Service service;
        private final Path folder;
        private final Path watchable;

        Key(Service service, Path folder, Path watchable) {
            this.service = service;
            this.folder = folder;
            this.watchable = watchable;
        }

        @Override public boolean isValid() {
            service.lock.lock();
            try { return service.keys.get(folder) == this; } finally { service.lock.unlock(); }
        }

        @Override public java.util.List<WatchEvent<?>> pollEvents() { throw new AssertionError("guarded"); }

        @Override public boolean reset() { return isValid(); }

        @Override public void cancel() {
            service.lock.lock();
            try { service.keys.remove(folder, this); } finally { service.lock.unlock(); }
        }

        @Override public Watchable watchable() { return watchable; }

        @Override public String toString() {
            return "sun.nio.fs.LinuxWatchService$LinuxWatchKey@" + Integer.toHexString(hashCode());
        }
    }

    /** Whether {@code type} is one of the stand-ins. */
    static boolean standIn(Class<?> type) { return type == Service.class || type == Key.class; }
}

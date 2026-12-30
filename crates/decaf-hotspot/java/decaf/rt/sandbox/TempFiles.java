package decaf.rt.sandbox;

import java.io.File;
import java.nio.file.CopyOption;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashSet;
import java.util.Set;

/**
 * {@code File.createTempFile(prefix, suffix)} in the launch's temporary directory, and what follows
 * from the new files being there (docs/hotspot/sandbox.md, "Temporary files").
 *
 * <p>JDK 25 names the file {@code prefix}, an unsigned random {@code long}, {@code suffix}, and makes
 * it with {@code O_EXCL}. The name is random on the real launch too, so the call stays counted and
 * answers a name drawn the same way. The mod can read that name, so a number computed after it is
 * treated as one computed after a counted number ({@link Boundary#countValue}). No file is made on the
 * host. The game folder and the declared files are elsewhere, so the count leaves the file model alone.
 *
 * <p>That the files exist, are empty, and are two different entries of one directory does not depend
 * on their names. While nothing else was counted or refused since, renaming one onto the other is
 * known to succeed. Every other use of such a path stays with the file model, which counts every
 * path outside the game folder.
 */
final class TempFiles {
    private TempFiles() {}

    private static final String CREATE = "(Ljava/lang/String;Ljava/lang/String;)Ljava/io/File;";
    private static final int LIMIT = 64;

    /** The paths known to be there. */
    private static final Set<String> FRESH = new HashSet<>();
    /** The paths forgotten only because of a mod thread's call, whose time is chance. */
    private static final Set<String> LOST = new HashSet<>();
    /** {@link Boundary#sessionSkips} when {@link #FRESH} was last known to hold. */
    private static long skips;
    /** The part of {@link #skips} that mod threads made. */
    private static long threadSkips;

    /** Whether {@link #answer} replaces the ordinary count of this {@code java.io.File} call. */
    static synchronized boolean answers(ClassLoader loader, String owner, String name, String desc, Object[] args) {
        if (!owner.equals("java/io/File") || !ModThreads.onDispatch()) return false;
        if (name.equals("deleteOnExit")) {
            // It only adds the path to the list the JVM's exit reads.
            return args[0] != null && args[0].getClass() == File.class && fresh(((File) args[0]).getPath());
        }
        return name.equals("createTempFile") && desc.equals(CREATE)
                && args[0] instanceof String prefix && prefix.length() >= 3 && plain(prefix)
                && (args[1] == null || args[1] instanceof String suffix && plain(suffix))
                && NettyTemp.temporaryDirectory(loader);
    }

    static synchronized Object answer(String name, String desc, Object[] args) {
        if (name.equals("deleteOnExit")) return null;
        look();
        long before = Boundary.countValue("java/io/File", name, desc);
        noteCreation(before);
        String random = Long.toUnsignedString(java.util.concurrent.ThreadLocalRandom.current().nextLong());
        File made = new File("/tmp", args[0] + random + (args[1] == null ? ".tmp" : args[1]));
        if (FRESH.size() < LIMIT) FRESH.add(made.getPath());
        return made;
    }

    /**
     * Advance state after the atomic creation count {@code before}. Package-private so tests can
     * exercise the {@code before > skips} worker-interleaving path deterministically.
     */
    static synchronized void noteCreation(long before) {
        // Another thread's call since `look` may have removed the earlier files.
        if (before < 0 || before != skips) {
            // Only a worker can count while the dispatch thread is here. Reading threadSkips
            // again would include workers that ran after the atomic creation count.
            if (before >= 0 && skips >= 0 && before > skips) {
                LOST.addAll(FRESH);
                threadSkips += before - skips;
            } else {
                LOST.clear();
            }
            FRESH.clear();
        }
        // The count above is the creation itself.
        skips = before + 1;
    }

    /**
     * {@code Files.move} with {@code ATOMIC_MOVE}, alone or with {@code REPLACE_EXISTING}: one
     * {@code rename(2)}, which replaces the target.
     */
    static synchronized boolean moved(String source, String target, CopyOption[] options) {
        if (!ModThreads.onDispatch() || Models.atomicMoveOptions(options) == null || source.equals(target)
                || !fresh(source) || !fresh(target)) return false;
        FRESH.remove(source);
        return true;
    }

    private static boolean fresh(String path) {
        look();
        if (FRESH.contains(path)) return true;
        if (LOST.contains(path)) Boundary.lostToThread("that a file of java/io/File#createTempFile" + CREATE + " is there");
        return false;
    }

    /** A call Decaf did not run, on any thread, may have removed the files, so forget them after one. */
    private static void look() {
        long now = Boundary.sessionSkips(), threads = Boundary.threadSkips();
        if (now < 0 || now != skips) {
            if (now >= 0 && now - skips == threads - threadSkips) LOST.addAll(FRESH);
            else LOST.clear();
            FRESH.clear();
        }
        skips = now;
        threadSkips = threads;
    }

    /** Text the JDK puts in the name as it is, well below the longest name. */
    private static boolean plain(String text) {
        return text.length() <= 32 && text.chars().allMatch(c -> c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z'
                || c >= '0' && c <= '9' || c == '-' || c == '_' || c == '.');
    }
}

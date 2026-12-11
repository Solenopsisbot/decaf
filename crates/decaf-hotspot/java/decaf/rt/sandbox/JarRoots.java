package decaf.rt.sandbox;

import decaf.rt.Bridge;
import java.io.IOException;
import java.io.InputStream;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.nio.file.DirectoryStream;
import java.nio.file.FileSystem;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Collections;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.WeakHashMap;
import java.util.concurrent.ConcurrentHashMap;

/**
 * realpack-r7: a jar mod's root, as Fabric Loader 0.20.1 makes it, and the JDK calls a mod may
 * make on it (docs/hotspot/fabric.md, "Mod roots").
 *
 * <p>{@code ModContainerImpl.getRootPaths} keeps, per container, {@code
 * Collections.singletonList(root)} where {@code root} is the first root directory of a JDK zip
 * file system over the container's one code source path, opened by {@code
 * FileSystemUtil.getJarFileSystem(path, READ_ONLY)}: {@code jar:} + the path's URI, env {@code
 * accessMode=readOnly}, or the file system already open for that URI. {@code getRootPath} is the
 * list's element; {@code findPath} is {@code ModContainer}'s default (resolve the name, separator
 * swapped, under each root, and answer the first that {@code Files.exists}); {@code getPath} is
 * {@code findPath}, else the name resolved under the first root. This class does exactly that,
 * inside the sandbox JVM, over the bytes of the file the launcher names (the real jar, or Decaf's
 * private copy of Fabric's extracted copy of a nested jar), presented at the path the game's own
 * install would use ({@link JarFiles}, realpack-r8). So a mod's root and the paths
 * under it are {@code jdk.nio.zipfs.ZipPath}s of a read-only {@code ZipFileSystem}, and a
 * {@code Files} call over them only (the sandbox's {@code Models} asks {@link #onlyOurs}) whose
 * answer depends on the archive's bytes alone (realpack-r9: {@code Models}' allow-list) runs
 * the JDK's own code over those bytes: reads answer the jar's contents, changes throw {@code
 * ReadOnlyFileSystemException}, as in the real game. Every other call naming one of them is
 * counted, times and attributes included (the zip file system's are this host's clock and time
 * zone). Nothing here reaches another file: a zip
 * path names an entry of its archive, never a host file ({@code toFile} throws). What names the
 * archive itself ({@code Path#toUri}, the file system's {@code toString}) prints the presented
 * path, as the game's would; {@code provider}, {@code close} and the file stores stay counted by
 * the sandbox policy.
 *
 * <p>The bridge reaches {@link #answer} for a {@code FabricExactRoot} handle (horizon-native-java's
 * {@code fabric_exact.rs}), which the host answers only for an exact mod whose jar it holds and a
 * name that is not {@code null}.
 */
public final class JarRoots {
    private JarRoots() {}

    /** A mod, the host file Decaf reads for it, and where the presented install shows it. */
    private record Key(String id, String jar, String shown) {}

    /**
     * One list per mod and jar: {@code ModContainerImpl.roots}. Per launch: {@link #reset} closes
     * and drops them when the next launch in this JVM starts.
     */
    private static final Map<Key, List<Path>> ROOTS = new HashMap<>();
    /** The file systems this class opened: the only ones {@link #ours} answers for. */
    private static final Set<FileSystem> FILE_SYSTEMS = Collections.newSetFromMap(new IdentityHashMap<>());
    /**
     * Directory streams the JDK opened over {@link #FILE_SYSTEMS} for a mod. Weak, so a stream the
     * mod dropped goes. Every key is a JDK zip directory stream, whose {@code equals} and {@code
     * hashCode} are {@code Object}'s, and {@link #ownsStream} looks a value up only once its class
     * is exactly that one: the map is an identity map, and no mod code runs to ask.
     */
    private static final Map<DirectoryStream<?>, Boolean> STREAMS = Collections.synchronizedMap(new WeakHashMap<>());
    /** InputStreams the JDK opened via {@code Files.newInputStream} over {@link #FILE_SYSTEMS}. */
    private static final Map<InputStream, Boolean> INPUT_STREAMS = Collections.synchronizedMap(new WeakHashMap<>());
    /** Exact JDK zipfs InputStream runtime classes seen from {@link #call}. */
    private static final Set<Class<?>> INPUT_STREAM_CLASSES = ConcurrentHashMap.newKeySet();
    /** {@code jdk.nio.zipfs.ZipPath}, once a file system is open. */
    private static volatile Class<?> zipPath;
    /** {@code jdk.nio.zipfs.ZipDirectoryStream}, once one is open. */
    private static volatile Class<?> zipStream;

    /**
     * realpack-r9: a new launch in this JVM starts (`Entrypoints.resetLaunchState`). The last
     * launch's roots belong to it: each file system is closed (its host file handle with it) and
     * forgotten, so this launch opens its jars afresh and never reads the last one's bytes. Not
     * earlier: a launch's mods keep their paths past their entrypoints (a tick handler may read a
     * resource), and Fabric never closes them.
     */
    public static synchronized void reset() {
        for (FileSystem fs : FILE_SYSTEMS) {
            try {
                fs.close();
            } catch (IOException | RuntimeException ignored) {
                // A read-only zip file system has nothing to write back; closing only frees it.
            }
        }
        FILE_SYSTEMS.clear();
        ROOTS.clear();
        STREAMS.clear();
        INPUT_STREAMS.clear();
    }

    /**
     * The answer to {@code member} of mod {@code id} over the host file {@code jar}, which the
     * presented install keeps at {@code shown} ({@link JarFiles}).
     */
    public static Object answer(String member, String id, String jar, String shown, String name) {
        List<Path> roots = roots(id, jar, shown);
        return switch (member) {
            case "getRootPaths" -> roots;
            case "getRootPath" -> roots.get(0);
            case "findPath" -> findPath(roots, name);
            case "getPath" -> getPath(roots, name);
            default -> throw Bridge.refuse("JarRoots: " + member);
        };
    }

    /** {@code net.fabricmc.loader.api.ModContainer#findPath}, 0.20.1. */
    private static Optional<Path> findPath(List<Path> roots, String file) {
        for (Path root : roots) {
            Path path = root.resolve(file.replace("/", root.getFileSystem().getSeparator()));
            if (Files.exists(path)) return Optional.of(path);
        }
        return Optional.empty();
    }

    /**
     * {@code ModContainerImpl#getPath}, 0.20.1: {@code findPath}, else the name under the first of
     * {@code roots} (never empty here: a jar mod has one root).
     */
    private static Path getPath(List<Path> roots, String file) {
        Optional<Path> found = findPath(roots, file);
        if (found.isPresent()) return found.get();
        Path root = roots.get(0);
        return root.resolve(file.replace("/", root.getFileSystem().getSeparator()));
    }

    private static synchronized List<Path> roots(String id, String jar, String shown) {
        Key key = new Key(id, jar, shown);
        List<Path> roots = ROOTS.get(key);
        // `ModContainerImpl.getRootPaths` opens the roots again once a file system was closed
        // (`checkFsOpen`); the sandbox counts `close`, so this only keeps the same rule.
        if (roots != null && roots.get(0).getFileSystem().isOpen()) return roots;
        FileSystem fs = open(JarFiles.path(shown, Path.of(jar)));
        FILE_SYSTEMS.add(fs);
        Path root = fs.getRootDirectories().iterator().next();
        zipPath = root.getClass();
        roots = Collections.singletonList(root);
        ROOTS.put(key, roots);
        return roots;
    }

    /**
     * {@code FileSystemUtil.getJarFileSystem(path, READ_ONLY)}, 0.20.1: a zip file system with
     * env {@code accessMode=readOnly} over the jar's path. Fabric goes through the {@code jar:}
     * URI of a default-file-system path, which registers the file system with the zip provider;
     * here the path is a {@link JarFiles} one, so the provider opens it directly
     * ({@code ZipFileSystemProvider.newFileSystem(Path, Map)}) and nothing registers it. A mod
     * cannot see the difference: {@code FileSystems.getFileSystem(URI)} and {@code
     * newFileSystem} are refused or counted by the sandbox.
     */
    private static FileSystem open(Path path) {
        try {
            Map<String, String> env = new HashMap<>(2);
            env.put("accessMode", "readOnly");
            return FileSystems.newFileSystem(path, env);
        } catch (IOException | RuntimeException e) {
            // Fabric throws `RuntimeException("Failed to obtain root directory for mod '<id>'")`
            // here; the launcher only names a jar it read, so this is Decaf's own failure.
            throw Bridge.refuse("JarRoots: cannot open " + path + " as a zip file system: " + e);
        }
    }

    /**
     * Whether {@code value} is a path of a file system this class opened: a {@code ZipPath} (a
     * final JDK class, so no mod code runs to ask) whose file system is one of
     * {@link #FILE_SYSTEMS}.
     */
    public static boolean ours(Object value) {
        Class<?> zip = zipPath;
        if (zip == null || value == null || value.getClass() != zip) return false;
        FileSystem fs = ((Path) value).getFileSystem();
        synchronized (JarRoots.class) {
            return FILE_SYSTEMS.contains(fs);
        }
    }

    /** Whether {@code value} is one of the file systems this class opened. */
    public static boolean ownsFileSystem(Object value) {
        if (value == null) return false;
        synchronized (JarRoots.class) {
            return FILE_SYSTEMS.contains(value);
        }
    }

    /** Whether {@code value} is a directory stream {@link #call} opened over one of them. */
    public static boolean ownsStream(Object value) {
        Class<?> type = zipStream;
        return type != null && value != null && value.getClass() == type && STREAMS.containsKey(value);
    }

    /** Whether {@code value} is an input stream {@link #call} opened over one of our read-only jar roots. */
    public static boolean ownsInputStream(Object value) {
        return value instanceof InputStream
                && INPUT_STREAM_CLASSES.contains(value.getClass())
                && INPUT_STREAMS.containsKey(value);
    }

    /**
     * Whether a gated {@code Files} or {@code Path} call over {@code args} may run as the JDK's
     * own: at least one operand is a path and every path operand is {@link #ours}. A call that
     * also names a default-file-system path ({@code copy} out of the jar, {@code isSameFile}) is
     * not, and keeps the sandbox's own rule.
     */
    public static boolean onlyOurs(Object[] args) {
        boolean any = false;
        for (Object arg : args) {
            if (arg instanceof Path) {
                if (!ours(arg)) return false;
                any = true;
            }
        }
        return any;
    }

    /** Whether any operand in {@code args} is a path {@link #ours}. */
    public static boolean anyOurs(Object[] args) {
        for (Object arg : args) {
            if (ours(arg)) return true;
        }
        return false;
    }

    /**
     * The JDK's own {@code owner#name desc} over {@code args} ({@code Files}' static members,
     * {@code Path}'s instance members with the receiver first). Whatever the JDK throws reaches
     * the mod unchanged. A {@code DirectoryStream} it opens is remembered, so the sandbox lets
     * its own members run ({@link #ownsStream}).
     */
    public static Object call(String owner, String name, String desc, Object[] args) throws Throwable {
        MethodType type = MethodType.fromMethodDescriptorString(desc, null);
        MethodHandles.Lookup lookup = MethodHandles.publicLookup();
        MethodHandle handle = owner.equals("java/nio/file/Files")
                ? lookup.findStatic(Files.class, name, type)
                : lookup.findVirtual(Path.class, name, type);
        Object result = handle.asFixedArity().invokeWithArguments(args);
        if (result instanceof DirectoryStream<?> stream) {
            zipStream = stream.getClass();
            STREAMS.put(stream, Boolean.TRUE);
        } else if (result instanceof InputStream in) {
            INPUT_STREAM_CLASSES.add(in.getClass());
            INPUT_STREAMS.put(in, Boolean.TRUE);
        }
        return result;
    }
}

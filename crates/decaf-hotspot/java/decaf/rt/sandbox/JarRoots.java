package decaf.rt.sandbox;

import decaf.rt.Bridge;
import java.io.IOException;
import java.io.InputStream;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.nio.channels.SeekableByteChannel;
import java.nio.file.DirectoryStream;
import java.nio.file.FileSystem;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.nio.file.Paths;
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
 *
 * <p>wave-1220 P2: the loader's built-in containers too, each with a {@code kind} the host names
 * ({@code FabricJarKind}). Real 0.20.1 gives every one a {@code Collections.singletonList} of roots
 * (checked by a probe mod on the real server, {@code hj-scratch/w1220-p2/builtin-roots-oracle.out}):
 * <ul>
 * <li>{@code placed}: a jar mod, or the loader's nested {@code mixinextras} at the {@code processedMods}
 *     name Fabric's own {@code copyToDir} gives it. Everything above holds.
 * <li>{@code unplaced}: {@code fabricloader}, a zip file system over the pinned loader jar's own
 *     bytes. Where the install keeps that jar is the launcher's layout ({@code libraries/...} for the
 *     installer's {@code fabric-server-launch.jar}, elsewhere for others), so what prints the
 *     archive's path ({@code Path#toUri}, and {@code Path#getFileSystem}, whose {@code toString} the
 *     sandbox cannot intercept) is counted ({@link #permits}); every name, kind and byte is the
 *     real jar's.
 * <li>{@code names-only}: {@code minecraft} (a client's only from its verified jar), a zip file system over a zip that
 *     holds exactly the real game jar's entry names, in its central directory's order, every entry
 *     empty (built by the launcher from a committed index, or that jar's names). The JDK's own zipfs then answers every
 *     name question as it would over the game jar (existence, {@code ..} and {@code //}
 *     normalisation, implicit folders, listing order; compared entry by entry against the real jar
 *     on JDK 25.0.5). Content and size are not the game's: those members are counted too. The one
 *     exception is {@code Files.readString} and {@code Files.newInputStream} of an entry the
 *     launcher filled with the verified client jar's own bytes ({@link #filled}).
 * <li>{@code game-jar}: {@code minecraft} on a server launch given the pinned game jar's own bytes
 *     ({@code --fabric-server-game-jar}), a zip file system over a private copy of exactly that
 *     jar. As {@code unplaced}: the launcher's layout decides where the jar lies. Every name,
 *     kind, size and byte is the real jar's, but the contents handed out are only those of data
 *     files ({@link #gameData}): {@code data/}, {@code assets/}, {@code version.json}, {@code
 *     pack.mcmeta} and the manifest. A class file's bytes, and every other entry's, are counted:
 *     Decaf runs shims in the game's place, so what a mod reads of the game's own code would not
 *     describe what it runs against. Times and attributes are counted as over every jar root.
 * <li>{@code java-home}: {@code java}, whose one root is {@code Paths.get(System.getProperty("java.home"))}
 *     ({@code ModDiscoverer.createJavaMod}), a default-file-system directory. Only {@code findPath}
 *     comes here: an absent name answers {@code Optional.empty()}, as Fabric's does; a name the
 *     JDK install holds is refused, because the path would be one the file model cannot answer.
 * </ul>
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
     * wave-1220 P2: those of them whose archive the presented install does not place
     * ({@code unplaced} and {@code names-only} roots): {@code toUri} and {@code getFileSystem} on
     * their paths are counted ({@link #permits}).
     */
    private static final Set<FileSystem> UNPLACED = Collections.newSetFromMap(new IdentityHashMap<>());
    /**
     * wave-1220 P2: those whose archive holds only the real jar's entry names ({@code names-only}):
     * every member that reads an entry's bytes or size is counted too ({@link #permits}), but
     * for a {@link #WHOLE} read of a {@link #filled} entry.
     */
    private static final Set<FileSystem> NAMES_ONLY = Collections.newSetFromMap(new IdentityHashMap<>());
    /** Those whose archive is the pinned server game jar's own bytes ({@code game-jar}). */
    private static final Set<FileSystem> GAME = Collections.newSetFromMap(new IdentityHashMap<>());
    /** The {@code Path} members that print or hand out the archive's own path. */
    private static final Set<String> PLACING = Set.of("toUri", "getFileSystem");
    /**
     * The {@code Files} members of {@code Models.JAR_FILES} whose answer reads an entry's bytes or
     * size (a copy or move reads the source's bytes before the read-only file system refuses).
     */
    private static final Set<String> CONTENT = Set.of(
            "readAllBytes", "readString", "readAllLines", "lines", "newInputStream", "newBufferedReader",
            "newByteChannel", "size", "copy", "move");
    /**
     * Those of {@link #CONTENT} that a {@link #filled} entry answers: Moog's Structure Lib reads the
     * game's structure sets with the first, Cristel Lib with the second. Both hand out the entry's
     * bytes from its start and nothing else.
     */
    private static final Set<String> WHOLE = Set.of("readString", "newInputStream");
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
    /** Channels the JDK opened via {@code Files.newByteChannel} over {@link #FILE_SYSTEMS}. */
    private static final Map<SeekableByteChannel, Boolean> CHANNELS = Collections.synchronizedMap(new WeakHashMap<>());
    /** Exact JDK zipfs channel runtime classes seen from {@link #call}. */
    private static final Set<Class<?>> CHANNEL_CLASSES = ConcurrentHashMap.newKeySet();
    /** The largest game data file {@link #copySource} hands to a copy out of the jar. */
    private static final int COPY_LIMIT = 65536;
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
        UNPLACED.clear();
        NAMES_ONLY.clear();
        GAME.clear();
        ROOTS.clear();
        OriginPaths.reset();
        STREAMS.clear();
        INPUT_STREAMS.clear();
        CHANNELS.clear();
    }

    /**
     * The answer to {@code member} of mod {@code id} over the host file {@code jar}, which the
     * presented install keeps at {@code shown} ({@link JarFiles}): a {@code placed} root.
     */
    public static Object answer(String member, String id, String jar, String shown, String name) {
        return answer(member, id, jar, shown, name, "placed");
    }

    /**
     * As {@link #answer(String, String, String, String, String)} for a root of the given
     * {@code kind}, the host's {@code FabricJarKind}: {@code placed}, {@code unplaced},
     * {@code names-only}, {@code game-jar} or {@code java-home} (class comment). The bridge calls
     * this one.
     */
    public static Object answer(String member, String id, String jar, String shown, String name, String kind) {
        if (kind.equals("java-home")) return javaHome(member, name);
        if (!kind.equals("placed") && !kind.equals("unplaced") && !kind.equals("names-only")
                && !kind.equals("game-jar")) {
            throw Bridge.refuse("JarRoots: root kind " + kind);
        }
        List<Path> roots = roots(id, jar, shown, kind);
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

    /**
     * wave-1220 P2: {@code findPath} of the built-in {@code java} container, 0.20.1: {@code
     * ModContainer}'s default over its one root, {@code Paths.get(System.getProperty("java.home"))}
     * ({@code ModDiscoverer.createJavaMod}, read before any mod runs). Mods cannot change this JVM's
     * {@code java.home} ({@code SystemProperties} keeps intrinsic keys' writes in its overlay), so
     * this reads the value Fabric read. The host sends only a relative name without {@code .} or
     * {@code ..} segments, so the path stays inside the JDK install.
     */
    private static Object javaHome(String member, String name) {
        if (!member.equals("findPath") || name == null) throw Bridge.refuse("JarRoots: java " + member);
        Path root = Paths.get(System.getProperty("java.home"));
        Path path = root.resolve(name.replace("/", root.getFileSystem().getSeparator()));
        if (!Files.exists(path)) return Optional.empty();
        // Fabric answers this default-file-system path; the file model holds no JDK install.
        throw Bridge.refuse("JarRoots: the JDK install holds " + name + ", which the java container's findPath would hand out");
    }

    private static synchronized List<Path> roots(String id, String jar, String shown, String kind) {
        Key key = new Key(id, jar, shown);
        List<Path> roots = ROOTS.get(key);
        // `ModContainerImpl.getRootPaths` opens the roots again once a file system was closed
        // (`checkFsOpen`); the sandbox counts `close`, so this only keeps the same rule.
        if (roots != null && roots.get(0).getFileSystem().isOpen()) return roots;
        // Fabric opens the roots from the same list object `ModOrigin.getPaths` hands out.
        OriginPaths.requireIntact(id);
        FileSystem fs = open(JarFiles.path(shown, Path.of(jar)));
        FILE_SYSTEMS.add(fs);
        if (!kind.equals("placed")) UNPLACED.add(fs);
        if (kind.equals("names-only")) NAMES_ONLY.add(fs);
        if (kind.equals("game-jar")) GAME.add(fs);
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

    /** Whether {@code value} is a channel {@link #call} opened over one of our read-only jar roots. */
    public static boolean ownsChannel(Object value) {
        return value instanceof SeekableByteChannel channel
                && CHANNEL_CLASSES.contains(value.getClass())
                && CHANNELS.containsKey(channel);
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

    /**
     * wave-1220 P2: whether {@code owner#name}, already allowed over paths that are all
     * {@link #ours} ({@link #onlyOurs}), may run as the JDK's own here: not when it prints or hands
     * out the archive's path and an operand lies on an {@code unplaced} or {@code names-only} file
     * system, nor when it reads bytes or a size and an operand lies on a {@code names-only} one
     * (except a {@link #WHOLE} read of a {@link #filled} entry, whose bytes are the game jar's),
     * nor when it reads bytes of anything but a data file over the game jar ({@link #gameData}).
     * {@code Models} counts the call then.
     */
    public static boolean permits(String owner, String name, Object[] args) {
        boolean placing = owner.equals("java/nio/file/Path") && PLACING.contains(name);
        boolean content = owner.equals("java/nio/file/Files") && CONTENT.contains(name);
        if (!placing && !content) return true;
        synchronized (JarRoots.class) {
            for (Object arg : args) {
                if (!ours(arg)) continue;
                FileSystem fs = ((Path) arg).getFileSystem();
                if (placing && UNPLACED.contains(fs)) return false;
                if (content && NAMES_ONLY.contains(fs)
                        && !(WHOLE.contains(name) && filled((Path) arg))) return false;
                if (content && GAME.contains(fs) && !name.equals("size") && !gameData((Path) arg)) return false;
            }
        }
        return true;
    }

    /**
     * Whether a {@code names-only} file system holds bytes for {@code path}. The launcher writes
     * every entry empty except those it copied from the verified game jar ({@code
     * builtin_roots.rs}), so an empty entry's bytes are unknown, also where the real one is empty.
     * A folder has size 0, and a missing name has none: both stay counted.
     */
    private static boolean filled(Path path) {
        try {
            return Files.size(path) > 0;
        } catch (IOException | RuntimeException absent) {
            return false;
        }
    }

    /**
     * Whether a read of {@code path}, over the game jar, hands out nothing but a data file: the
     * entry the JDK would open ({@code toRealPath}, the resolution its own reads use, so {@code
     * ..} and {@code //} cannot name one entry to this check and another to the read) lies under
     * {@code data/} or {@code assets/}, or is {@code version.json}, {@code pack.mcmeta} or the
     * manifest, and is no class file. A missing entry passes: the JDK throws its own exception and
     * hands out no byte. Anything else stays counted.
     */
    private static boolean gameData(Path path) {
        String entry;
        try {
            entry = path.toRealPath().toString();
        } catch (NoSuchFileException absent) {
            return true;
        } catch (IOException | RuntimeException unknown) {
            return false;
        }
        if (entry.endsWith(".class")) return false;
        return entry.startsWith("/data/") || entry.startsWith("/assets/") || entry.equals("/version.json")
                || entry.equals("/pack.mcmeta") || entry.equals("/META-INF/MANIFEST.MF");
    }

    /**
     * The bytes {@code Files.copy(source, target)} writes to a default file-system target, or null
     * to leave the copy counted: {@code source} must be a regular file of a jar root whose
     * contents {@link #permits} hands out, no larger than {@link #COPY_LIMIT}. JDK 25's copy
     * between providers ({@code CopyMoveHelper.copyToForeignTarget}) refuses an existing target
     * and then streams those bytes into it, so the caller's write of them to a missing target is
     * the same effect.
     */
    public static byte[] copySource(Object source) {
        if (!ours(source)) return null;
        Path path = (Path) source;
        if (!permits("java/nio/file/Files", "copy", new Object[] {path})) return null;
        try {
            if (!Files.isRegularFile(path) || Files.size(path) > COPY_LIMIT) return null;
            return Files.readAllBytes(path);
        } catch (IOException | RuntimeException unreadable) {
            return null;
        }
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
        } else if (result instanceof SeekableByteChannel channel) {
            CHANNEL_CLASSES.add(channel.getClass());
            CHANNELS.put(channel, Boolean.TRUE);
        }
        return result;
    }
}

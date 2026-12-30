package decaf.rt.sandbox;

import decaf.rt.Bridge;
import decaf.rt.ModClassLoader;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.net.URI;
import java.net.URL;
import java.net.URLConnection;
import java.net.URLStreamHandler;
import java.nio.charset.StandardCharsets;
import java.nio.file.CopyOption;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.util.Base64;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Translate the JDK carriers of model values. */
final class Models {
    static final Class<?> DEFAULT_PATH = Path.of("").getClass();
    private static final Map<ClassLoader, SystemValues> SYSTEM = new java.util.WeakHashMap<>();
    private static final java.lang.ref.ReferenceQueue<java.util.Random> DEAD_RANDOMS = new java.lang.ref.ReferenceQueue<>();
    private static final java.util.Set<RandomIdentity> UNSEEDED = new java.util.HashSet<>();

    /**
     * realpack-r9: the {@code java.nio.file.Files} members that run as the JDK's own over jar-root
     * paths ({@code JarRoots}): each answers from the archive's entries and bytes alone, never
     * from a time, an attribute view or the host. Content reads, existence and kind, size, the
     * names a listing or walk gives (a walk's attributes stay inside the JDK), and the changes a
     * read-only zip file system refuses ({@code ReadOnlyFileSystemException}). Anything else
     * over such a path is counted.
     */
    static final Set<String> JAR_FILES = Set.of(
            "readAllBytes", "readString", "readAllLines", "lines", "newInputStream", "newBufferedReader",
            "exists", "notExists", "isDirectory", "isRegularFile", "isSymbolicLink", "isReadable", "size",
            "list", "walk", "newDirectoryStream",
            "write", "writeString", "newOutputStream", "newBufferedWriter", "createFile", "createDirectory",
            "createDirectories", "delete", "deleteIfExists", "copy", "move");
    /**
     * realpack-r9: the {@code java.nio.file.Path} members the policy sends here that run as the
     * JDK's own on such a path: paths inside the archive, its file system, and its URI (the
     * presented install's, {@code JarFiles}).
     */
    static final Set<String> JAR_PATH = Set.of("toAbsolutePath", "toRealPath", "toUri", "getFileSystem");

    private static final class RandomIdentity extends java.lang.ref.WeakReference<java.util.Random> {
        private final int hash;

        RandomIdentity(java.util.Random random, java.lang.ref.ReferenceQueue<java.util.Random> queue) {
            super(random, queue);
            hash = System.identityHashCode(random);
        }

        @Override public int hashCode() { return hash; }
        @Override public boolean equals(Object other) {
            if (this == other) return true;
            var random = get();
            return random != null && other instanceof RandomIdentity key && key.get() == random;
        }
    }

    static synchronized void unseeded(java.util.Random random) {
        for (var dead = DEAD_RANDOMS.poll(); dead != null; dead = DEAD_RANDOMS.poll()) UNSEEDED.remove(dead);
        UNSEEDED.add(new RandomIdentity(random, DEAD_RANDOMS));
    }

    private static synchronized boolean isUnseeded(java.util.Random random) {
        return UNSEEDED.contains(new RandomIdentity(random, null));
    }

    private static final class SystemValues {
        Map<String, String> environment;
    }

    private Models() {}

    static String identityString(Object value) {
        if (value instanceof SystemProperties.OverlayProperties) {
            return "java.util.Properties@" + Integer.toHexString(System.identityHashCode(value));
        }
        if (value instanceof SystemProperties.OverlayProperties.View<?> || value instanceof InlineExecutor) {
            return (String) Boundary.counted("java/util/Objects", "toIdentityString",
                    "(Ljava/lang/Object;)Ljava/lang/String;", String.class);
        }
        // Log is final. Its toString is exactly Fabric's binary name + '@' + identity hash.
        return Boundary.isMixinLogger(value) ? value.toString() : java.util.Objects.toIdentityString(value);
    }

    static Object invoke(ClassLoader loader, String owner, String name, String desc, Object[] args) throws Throwable {
        if (owner.equals("java/util/Objects") && name.equals("toIdentityString")) return identityString(args[0]);
        if (name.equals("printStackTrace")) {
            ((Throwable) args[0]).printStackTrace(Boundary.console(true));
            return null;
        }
        if (owner.equals("java/lang/Class") && name.equals("forName")) {
            if (!(args[0] instanceof String binaryName)) return Boundary.counted(owner, name, desc, Class.class);
            // Re-review 2 B3: Decaf's runtime is parent-first in every loader a mod reaches, so a
            // `decaf.` name, an array of one included, would answer a class Knot does not have.
            if (DecafNames.unsupportedLookup(binaryName)) throw Bridge.refuse(owner + "#" + name + desc + " " + binaryName);
            // P2-3: count a plugin looking up a game class answered from a shim or absent.
            if (PluginCalls.inWindow() && Boundary.gameClassLookup(loader, binaryName)) {
                Boundary.countInert(owner, name, desc);
            }
            ClassLoader requested = args.length == 1 ? loader : (ClassLoader) args[2];
            Class<?> type = Class.forName(binaryName, false, requested);
            // calls-r4 ruling 1: never Guava's StandardSystemProperty (or an array class of it,
            // "[Lcom.google.common.base.StandardSystemProperty;"), resolved by name.
            if (Boundary.exposesStandardSystemProperty(type)) return Boundary.counted(owner, name, desc, Class.class);
            if (RealLoads.auditClassLookup(loader, requested, type)) {
                return Boundary.counted(owner, name, desc, Class.class);
            }
            if (args.length == 1 || (boolean) args[1]) {
                if (type.getClassLoader() == loader) return Class.forName(binaryName, true, loader);
                // An array type has no initializer, and a lookup leaves its element's alone.
                if (!type.isArray()) Boundary.initializedByName(type.getName().replace('.', '/'));
                // Plugin lookups of game shims already count above. Only an
                // initializing lookup can establish ownership of static keys.
                if (!PluginCalls.inWindow() && !Bridge.observeKeyInitialization(loader, type)) {
                    Boundary.countInert(owner, name, desc);
                }
            }
            return type;
        }
        if (owner.equals("java/nio/charset/Charset")) return StandardCharsets.UTF_8;
        if (owner.equals("java/util/ServiceLoader")) {
            Class<?> service = (Class<?>) args[0];
            ClassLoader effective = args.length == 1
                    ? ModThreads.getContextClassLoader(InlineExecutor.currentThread())
                    : (ClassLoader) args[1];
            if (loader instanceof ModClassLoader modLoader &&
                    service != null && service.getClassLoader() == loader &&
                    effective == loader) {
                if (modLoader.fabricSources() != null
                        && !ClassResources.serviceComplete(modLoader, service.getName())) {
                    return Boundary.counted(owner, name, desc, java.util.ServiceLoader.class);
                }
                return modLoader.localServices(service);
            }
            return Boundary.counted(owner, name, desc, java.util.ServiceLoader.class);
        }
        if (owner.equals("java/text/NumberFormat")) {
            if (args.length != 0 && !java.util.Locale.US.equals(args[0])) {
                throw Bridge.refuse(owner + "#" + name + desc + " (only Locale.US is modeled)");
            }
            return java.text.NumberFormat.getIntegerInstance(java.util.Locale.US);
        }
        if (owner.equals("java/util/UUID")) {
            return java.util.UUID.fromString((String) Boundary.model(owner, name, desc, new String[0]));
        }
        if (owner.equals("java/lang/Thread")) {
            return switch (name) {
                case "currentThread" -> InlineExecutor.currentThread();
                case "getName" -> ModThreads.getName((Thread) args[0]);
                case "setName" -> {
                    ModThreads.setName((Thread) args[0], (String) args[1]);
                    yield null;
                }
                case "isDaemon" -> ModThreads.isDaemon((Thread) args[0]);
                case "setDaemon" -> {
                    ModThreads.setDaemon((Thread) args[0], (boolean) args[1]);
                    yield null;
                }
                case "getContextClassLoader" -> ModThreads.getContextClassLoader((Thread) args[0]);
                case "getUncaughtExceptionHandler" -> ModThreads.getUncaughtExceptionHandler((Thread) args[0]);
                case "setUncaughtExceptionHandler" -> {
                    ModThreads.setUncaughtExceptionHandler(
                            (Thread) args[0], (Thread.UncaughtExceptionHandler) args[1]);
                    yield null;
                }
                case "setDefaultUncaughtExceptionHandler" -> {
                    ModThreads.setDefaultUncaughtExceptionHandler((Thread.UncaughtExceptionHandler) args[0]);
                    yield null;
                }
                case "getDefaultUncaughtExceptionHandler" -> ModThreads.getDefaultUncaughtExceptionHandler();
                default -> {
                    Boundary.count(owner, name, desc);
                    yield null;
                }
            };
        }
        if (owner.equals("java/util/concurrent/ForkJoinWorkerThread")) {
            return switch (name) {
                case "getPool" -> ModThreads.getForkJoinPool((java.util.concurrent.ForkJoinWorkerThread) args[0]);
                case "getPoolIndex" -> ModThreads.getForkJoinPoolIndex(
                        (java.util.concurrent.ForkJoinWorkerThread) args[0]);
                default -> Boundary.counted(owner, name, desc, Object.class);
            };
        }
        if (owner.equals("java/util/Random")) return random(name, desc, args);
        if (name.equals("parallelStream")) return ParallelStreams.parallel(((java.util.Collection<?>) args[0]).stream());
        if (owner.equals("java/util/stream/StreamSupport")) return ParallelStreams.source(name, args);
        if (owner.startsWith("java/util/stream/")) {
            if (name.equals("parallel")) return ParallelStreams.parallel((java.util.stream.BaseStream<?, ?>) args[0]);
            var type = java.lang.invoke.MethodType.fromMethodDescriptorString(desc, null).returnType();
            return ParallelStreams.concat(type, (java.util.stream.BaseStream<?, ?>) args[0],
                    (java.util.stream.BaseStream<?, ?>) args[1]);
        }
        if (owner.equals("java/lang/Boolean") || owner.equals("java/lang/Integer")
                || owner.equals("java/lang/Long")) {
            return SystemProperties.invoke(loader, owner, name, desc, args);
        }
        if (owner.equals("java/lang/System")) {
            if (name.equals("getProperty") || name.equals("getProperties")
                    || name.equals("setProperty") || name.equals("clearProperty")
                    || name.equals("setProperties") || name.equals("lineSeparator")) {
                return SystemProperties.invoke(loader, owner, name, desc, args);
            }
            return system(loader, owner, name, desc, args);
        }
        if (owner.equals("java/lang/Runtime") && name.equals("maxMemory")) {
            long heap = DeclaredLaunch.heap();
            if (heap >= 0) return heap;
        }
        if (owner.equals("java/lang/Runtime")) return Boundary.model(owner, name, desc, new String[0]);
        if (owner.equals("java/util/concurrent/Executors")) return ModThreads.executor(name, desc, args);
        if (owner.equals("java/net/http/HttpClient")) return OfflineHttpClient.builder();
        if (owner.equals("java/net/URL") && name.equals("openStream")) {
            if (loader instanceof ModClassLoader mod && mod.fabricSources() != null) {
                var stream = mod.fabricSources().openManifest((URL) args[0]);
                if (stream != null) return stream;
            }
            return Boundary.counted(owner, name, desc, java.io.InputStream.class);
        }
        if (owner.equals("java/net/URL") && name.equals("openConnection")) {
            if (loader instanceof ModClassLoader mod && mod.fabricSources() != null) {
                var connection = mod.fabricSources().openJar((URL) args[0]);
                if (connection != null) return connection;
            }
            var offline = Offline.open((URL) args[0]);
            if (offline != null) return offline;
            return Boundary.countedWithOperands(owner, name, desc, URLConnection.class, args);
        }
        if (owner.equals("java/net/InetAddress")) {
            var literal = Offline.address((String) args[0]);
            return literal != null ? literal
                    : Boundary.countedWithOperands(owner, name, desc, java.net.InetAddress.class, args);
        }
        if (owner.equals("java/net/URI")) {
            String url = (String) Boundary.model(owner, name, desc, new String[] {args[0].toString()});
            return url == null ? null : url(URI.create(url), url);
        }
        if (name.equals("findClass") && (owner.equals("org/spongepowered/asm/service/IClassProvider")
                || owner.equals(Policy.MIXIN_SERVICE))) {
            return mixinFindClass(loader, owner, desc, args);
        }
        if (owner.equals("java/lang/Class") && name.equals("getProtectionDomain")) {
            Class<?> type = (Class<?>) args[0];
            if (type.getClassLoader() instanceof ModClassLoader mod && mod.fabricSources() != null)
                return mod.fabricSources().domain(type);
            // Preserve the existing count on foreign classes and other loaders.
            return Boundary.counted(owner, name, desc, java.security.ProtectionDomain.class);
        }
        // Realpack-r20 (Policy.serviceClassExact): a resource read through the Mixin service's
        // class would be Decaf's runtime's; Knot's class reads the loader jar's. Counted.
        if (owner.equals("java/lang/Class") && Boundary.isMixinServiceClass(args[0])) {
            return Boundary.counted(owner, name, desc, name.equals("getResource") ? URL.class : java.io.InputStream.class);
        }
        if (owner.endsWith("ClassLoader") || owner.equals("java/lang/Class") || args.length > 0 &&
                args[0] instanceof ClassLoader) return resource(loader, owner, name, desc, args);
        if (args[0] instanceof File file) {
            // Review round 6 (R5-H6): only an exact `java.io.File` is answered. JDK 25's `File`
            // members read its private `path` field, but a mod's subclass may override
            // `getPath`, which this model would have read: every call on one is counted, and
            // (its tier being OTHER) sets the epoch.
            if (file.getClass() != File.class) return counted("java/io/File", name, desc, Boundary.OTHER);
            String path = file.getPath();
            // Review round 3: a NUL makes the JDK's `File` invalid (`exists` false, `length` 0,
            // `mkdir` false, …). Round 4 (review round 3, H5): a lone surrogate is a name the
            // JDK cannot encode, and `Path.of` threw `InvalidPathException` here, uncounted.
            // Both are counted; the text goes to the model as the `File` holds it, where the
            // strict path rule reads it (`Runtime::io_path_answerable`).
            if (!plainText(path)) return counted("java/io/File", name, desc, Boundary.operandTier("java/io/File", name, desc, args));
            if (name.equals("list") || name.equals("listFiles")) return listing(file, path, name, desc, args);
            return Boundary.model("java/io/File", name, desc, new String[] { path });
        }
        // realpack-r7 (docs/hotspot/fabric.md, "Mod roots"): a call whose every path is a jar
        // mod's root or a path under it (a read-only JDK zip file system over the mod's jar,
        // `JarRoots`) is the JDK's own when its answer depends on the archive's bytes alone
        // (realpack-r9: `JAR_FILES`, `JAR_PATH`, by exact owner and name). It reads the jar's
        // bytes and reaches nothing else, changes throw `ReadOnlyFileSystemException`, and the
        // file model and its epoch never see it. Any other call naming such a path is counted
        // here, whatever its other operands: its times and attributes are this host's clock and
        // time zone (the zip file system stamps `/` and every directory without an entry with
        // its opening time, and converts DOS times in the host's zone), a walk or `find` hands
        // the mod those attributes, `probeContentType` asks the host's type detectors and
        // `getFileStore` the host's volume. Nor may the file model see one: a zip path's text
        // (`/assets/x`) is no path of the presented install.
        if (owner.equals("java/nio/file/Files") || owner.equals("java/nio/file/Path")) {
            Set<String> allowed = owner.equals("java/nio/file/Files") ? JAR_FILES : JAR_PATH;
            // wave-1220 P2: a built-in root's archive path, and the bytes a name-only root does
            // not hold, stay counted (`JarRoots.permits`).
            if (allowed.contains(name) && JarRoots.onlyOurs(args) && JarRoots.permits(owner, name, args)) {
                return JarRoots.call(owner, name, desc, args);
            }
            if (JarRoots.anyOurs(args)) {
                return counted(owner, name, desc, Boundary.operandTier(owner, name, desc, args));
            }
        }
        // A default path's `toUri` needs no clause here: the model counts it itself (file-inert,
        // `io_epoch.rs`) and answers the same counted placeholder; `fabric_roots` pins both
        // (realpack-r9 measured the clause it replaced as having no effect).
        if (owner.equals("java/nio/file/Path") && name.equals("getFileSystem")) {
            return counted(owner, name, desc, Boundary.operandTier(owner, name, desc, args));
        }
        // realpack-r16: nightconfig's `AsynchronousFileChannel.open` (AsyncFiles).
        if (owner.equals(AsyncFiles.OWNER)) return AsyncFiles.open(args);
        // realpack-r19: servercore's `FileChannel.open` (FileChannels).
        if (owner.equals(FileChannels.OWNER)) return FileChannels.open(args);
        if (owner.equals("java/nio/file/Files") && name.equals("copy")
                && desc.equals("(Ljava/io/InputStream;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)J")
                && ModThreads.onDispatchOutsideTask()
                && args[0] instanceof java.io.InputStream stream && isJarResourceStream(stream)
                && args[1] instanceof Path path && path.getClass() == DEFAULT_PATH
                && args[2] instanceof CopyOption[] options && options.length == 0) {
            String text = pathText(path);
            if (plainText(text)) {
                Long copied = stream instanceof ResourceStream resource ? resource.copyToMissing(owner, name, desc, text)
                        : copyModEntry(stream, owner, name, desc, text);
                if (copied != null) return copied;
            }
        }
        if (owner.equals("java/nio/file/Files") && name.equals("move")
                && args[0] != null && args[0].getClass() == DEFAULT_PATH
                && args[1] != null && args[1].getClass() == DEFAULT_PATH
                && args[2] instanceof CopyOption[] options
                && TempFiles.moved(pathText((Path) args[0]), pathText((Path) args[1]), options)) return args[1];
        if (owner.equals("java/nio/file/Files") && name.equals("move")
                && desc.equals("(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;")
                && ModThreads.onDispatchOutsideTask()
                && args[0] != null && args[0].getClass() == DEFAULT_PATH
                && args[1] != null && args[1].getClass() == DEFAULT_PATH
                && args[2] instanceof CopyOption[] options && options.length <= 2
                && Boundary.optionsAllowed(owner, name, desc, args)) {
            String code = atomicMoveOptions(options);
            if (code != null) {
                String source = pathText((Path) args[0]);
                String target = pathText((Path) args[1]);
                if (plainText(source) && plainText(target)) {
                    Object moved = Boundary.model(owner, name, desc, new String[] {source, target, code});
                    if (target.equals(moved)) return args[1];
                    if (moved != null) throw Bridge.refuse("unexpected atomic move result");
                }
            }
        }
        // A `BasicFileAttributes` read of a file the session knows is missing: JDK 25's
        // `NoSuchFileException` with the path as given, thrown from `Boundary.model`. Null means
        // that was not shown and nothing was counted, so the call takes its count path below
        // (`readAttributes` stays outside `nioModel`: no attributes object is ever answered).
        if (owner.equals("java/nio/file/Files") && name.equals("readAttributes")
                && desc.equals("(Ljava/nio/file/Path;Ljava/lang/Class;[Ljava/nio/file/LinkOption;)Ljava/nio/file/attribute/BasicFileAttributes;")
                // The native orders this existence check against worker creations under STATE.
                && ModThreads.onDispatch()
                && args[0] != null && args[0].getClass() == DEFAULT_PATH
                && args[1] == java.nio.file.attribute.BasicFileAttributes.class
                && args[2] instanceof java.nio.file.LinkOption[] options
                // The virtual game tree has no symbolic links. A missing directory entry
                // is missing for both stat and lstat. Never ask a host provider.
                && (options.length == 0 || (options.length == 1
                        && options[0] == java.nio.file.LinkOption.NOFOLLOW_LINKS))) {
            String text = pathText((Path) args[0]);
            if (plainText(text) && Boundary.model(owner, name, desc, new String[] {text}) != null) {
                throw Bridge.refuse("unexpected file attributes result");
            }
        }
        if (owner.equals("java/nio/file/Files") && !Policy.nioModel(name)) {
            // Counted, exactly as the COUNT plan this member had before realpack-r7.
            Class<?> result = java.lang.invoke.MethodType.fromMethodDescriptorString(desc, null).returnType();
            return Boundary.countedWithOperands(owner, name, desc, result, args);
        }
        if (owner.equals("java/nio/file/Files")) {
            // H6 ("File streams" in docs/hotspot/sandbox.md): the stream factories answer from
            // the model session, where the interpreter keeps the stream's state.
            if (name.equals("newOutputStream") || name.equals("newInputStream")) {
                return FileStreams.openChannel(name, desc, (Path) args[0], (java.nio.file.OpenOption[]) args[1]);
            }
            // Review round 5 (R4-H4): `Files.list` is lazy in JDK 25 (the directory is read as
            // the stream is consumed); the model keeps no lazy stream, so it is counted, as the
            // interpreter counts it, with the stream's placeholder.
            if (name.equals("list")) return counted(owner, name, desc, Boundary.operandTier(owner, name, desc, args));
            // Review round 6 (R5-H1): an option not on the member's list (`DELETE_ON_CLOSE`, a mod's
            // option) is counted, and sets the epoch.
            if (!Boundary.optionsAllowed(owner, name, desc, args)) return counted(owner, name, desc, Boundary.OTHER);
            Path path = (Path) args[0];
            // Round 4 (review round 3, M1): a null path is counted, never this code's own NPE
            // (`new File(null)` for `newBufferedWriter`) in place of the JDK's.
            if (path == null) return counted(owner, name, desc, Boundary.operandTier(owner, name, desc, args));
            String text = pathText(path);
            String payload = null;
            int options = 0;
            boolean writeLines = name.equals("write") && desc.startsWith("(Ljava/nio/file/Path;Ljava/lang/Iterable;");
            for (int i = 1; i < args.length; i++) {
                Object arg = args[i];
                if (i == 1 && writeLines) {
                    // Fileio round 11b (ferrite-core's config save), 11c: operand 1 of
                    // `write(Path, Iterable, ..)`, by descriptor before any `instanceof` (a mod's
                    // class may be both a `CharSequence` and an `Iterable`). JDK 25 opens and
                    // truncates the file first and iterates after, so the lines are read here
                    // only from a listed JDK list (`Boundary.lineSource`), whose iteration runs
                    // no other code and cannot throw; anything else is counted un-iterated.
                    payload = lines(arg);
                    if (payload == null) return counted(owner, name, desc, Boundary.operandTier(owner, name, desc, args));
                }
                else if (arg instanceof CharSequence s) payload = s.toString();
                else if (arg instanceof byte[] bytes) payload = Base64.getEncoder().encodeToString(bytes);
                else if (arg == StandardCharsets.UTF_8) continue;
                else if (arg instanceof java.nio.charset.Charset) {
                    // Another charset is not modelled: counted, answering the counted call's
                    // placeholder (review round 4, low), never an empty list or `null`. A
                    // write sets the epoch, so every later file call is counted; a read
                    // (`readAllLines(path, ISO_8859_1)`) is file-inert (review round 5).
                    return counted(owner, name, desc, Boundary.operandTier(owner, name, desc, args));
                }
                else if (arg instanceof Object[] arr) {
                    for (Object entry : arr) {
                        if (entry instanceof StandardOpenOption option) options |= 1 << option.ordinal();
                        else if (entry != java.nio.file.LinkOption.NOFOLLOW_LINKS)
                            throw Bridge.refuse(owner + "#" + name + desc + " (unsupported file option)");
                    }
                } else throw Bridge.refuse(owner + "#" + name + desc + " (unsupported file operand)");
            }
            if (name.equals("newBufferedWriter")) {
                if (!createOrTruncate(options)) {
                    // Counted (`APPEND` and the other options are not modelled here), which
                    // sets the epoch; the answer is the writer's placeholder, never `null`.
                    return counted(owner, name, desc, Boundary.operandTier(owner, name, desc, args));
                }
                // Review round 3 (finding 6): the JDK's writer is an encoder over
                // `newOutputStream(path)`. Here it is a `BufferedWriter` over the `FileWriter`
                // stand-in for the same file (UTF-8, truncating), so the session holds it open:
                // a second stream or a whole-file call on the file is counted until it closes,
                // and the stand-in's own allow-list decides each write (a lone surrogate, which
                // the JDK's encoder reports, is counted).
                return new java.io.BufferedWriter(FileStreams.textOutput(new File(text)));
            }
            if (name.equals("newBufferedReader")) {
                // Review round 3 (finding 6): a missing file answers the model's exact
                // `NoSuchFileException` (config bootstraps catch it to write defaults); an
                // existing one is read through the `FileReader` stand-in, which the session
                // holds open, so a change to the file under it is counted, and which answers
                // only a known file of valid UTF-8 (the JDK's decoder reports anything else).
                // A counted check (the file unknown) answers the reader's placeholder.
                Object exists = Boundary.model(owner, "exists",
                        "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z", new String[] {text, null, "0"});
                if (exists == null) {
                    return decaf.rt.Placeholders.forCall(java.io.BufferedReader.class, owner, name, desc);
                }
                if (!Boolean.TRUE.equals(exists)) {
                    Object data = Boundary.model(owner, "readString", "(Ljava/nio/file/Path;)Ljava/lang/String;",
                            new String[] {text, null, "0"});
                    if (data == null) {
                        return decaf.rt.Placeholders.forCall(java.io.BufferedReader.class, owner, name, desc);
                    }
                }
                return new java.io.BufferedReader(FileStreams.textInput(new File(text)));
            }
            Object result = Boundary.model(owner, name, desc, new String[] { text, payload, Integer.toString(options) });
            if (name.equals("readAllLines")) return result == null ? null
                    : new java.util.ArrayList<>(java.util.Arrays.asList((String[]) result));
            if (name.equals("readAllBytes")) {
                return result == null ? new byte[0] : Base64.getDecoder().decode((String) result);
            }
            return result instanceof String && desc.endsWith(")Ljava/nio/file/Path;") ? path : result;
        }
        if (args[0] instanceof Path path) {
            // Review round 7 (B6a): `toRealPath(null)` or a `null` option is the JDK's own NPE,
            // and an option off its list (`io_epoch::option_allowed`) is never answered: counted.
            if (!Boundary.optionsAllowed("java/nio/file/Path", name, desc, args)) {
                return counted("java/nio/file/Path", name, desc, Boundary.OTHER);
            }
            Object result = Boundary.model("java/nio/file/Path", name, desc, new String[] { pathText(path) });
            return result == null ? null : Path.of((String) result);
        }
        throw Bridge.refuse(owner + "#" + name + desc);
    }

    /**
     * Fileio round 11b: the text JDK 25's {@code Files.write(Path, Iterable, [Charset,] ..)}
     * writes for {@code lines}: each element's {@code String.valueOf} and
     * {@code System.lineSeparator()} ({@code \n}: the sandbox is Linux), or {@code null} (the
     * call is counted) where the model's answer could differ: an operand that is not exactly one
     * of the listed JDK lists ({@code Boundary.lineSource}, round 11c: a wrapper or a view may
     * run a mod's iterator, a {@code subList}'s may throw, a set's order is the JVM's hash or
     * identity order), never iterated then, an element that is neither a
     * {@code String} nor {@code null} (another {@code CharSequence}, or the JDK's
     * {@code checkcast} failing), or a lone surrogate (JDK 25's UTF-8 encoder reports it after
     * the open truncated the file). The interpreter answers the same lines on the same terms
     * ({@code Runtime::io_files_write_lines}, through {@code VfsCalls.writeLines}).
     */
    private static String lines(Object operand) {
        if (!Boundary.lineSource(operand)) return null;
        StringBuilder text = new StringBuilder();
        for (Object line : (Iterable<?>) operand) {
            if (line != null && !(line instanceof String)) return null;
            String s = String.valueOf(line);
            for (int i = 0; i < s.length(); i++) {
                char c = s.charAt(i);
                if (Character.isHighSurrogate(c) && i + 1 < s.length() && Character.isLowSurrogate(s.charAt(i + 1))) {
                    i++;
                } else if (Character.isSurrogate(c)) {
                    return null;
                }
            }
            text.append(s).append('\n');
        }
        return text.toString();
    }

    /**
     * Fileio round 11 (docs/hotspot/sandbox.md, "Directory listings"): {@code File.list} and
     * {@code listFiles}. The model answers {@code null} for a path that is no directory, and the
     * entries of a directory it holds whole while their order cannot matter (none, or one and no
     * filter); it counts every other listing ({@code Runtime}'s {@code File} model). The model
     * sends the names; this builds the JDK's array from them, each {@code File} as JDK 25's
     * {@code listFiles} makes it ({@code new File(name, this)}, the same path as
     * {@code new File(this, name)}). The filter goes to the model only as whether there is one:
     * it is never called, as JDK 25 calls it for no entry.
     */
    private static Object listing(File file, String path, String name, String desc, Object[] args) {
        boolean filtered = args.length > 1 && args[1] != null;
        Object answer = Boundary.model("java/io/File", name, desc,
                filtered ? new String[] { path, "filter" } : new String[] { path });
        if (!(answer instanceof String[] names) || name.equals("list")) return answer;
        File[] files = new File[names.length];
        for (int i = 0; i < names.length; i++) files[i] = new File(file, names[i]);
        return files;
    }

    /**
     * Fileio round 11: whether {@code options} (a {@code StandardOpenOption} bit set, by ordinal) is
     * an open JDK 25 makes exactly as the default one, create-or-truncate: no option, or
     * {@code CREATE} and {@code TRUNCATE_EXISTING} with any of {@code WRITE}, {@code SPARSE},
     * {@code SYNC} and {@code DSYNC}, which change nothing the model holds. The interpreter's rule,
     * {@code open_options::check}'s {@code CreateOrTruncate}: night-config saves with
     * {@code WRITE, CREATE, TRUNCATE_EXISTING}, which was counted here and answered there.
     */
    static boolean createOrTruncate(int options) {
        if (options == 0) return true;
        int required = 1 << StandardOpenOption.CREATE.ordinal() | 1 << StandardOpenOption.TRUNCATE_EXISTING.ordinal();
        int silent = 1 << StandardOpenOption.WRITE.ordinal() | 1 << StandardOpenOption.SPARSE.ordinal()
                | 1 << StandardOpenOption.SYNC.ordinal() | 1 << StandardOpenOption.DSYNC.ordinal();
        return (options & required) == required && (options & ~(required | silent)) == 0;
    }

    /** Preserve the supplied order. A different array keeps the normal count path. */
    static String atomicMoveOptions(CopyOption[] options) {
        if (options.length == 1 && options[0] == StandardCopyOption.ATOMIC_MOVE) return "A";
        if (options.length == 2) {
            if (options[0] == StandardCopyOption.ATOMIC_MOVE && options[1] == StandardCopyOption.REPLACE_EXISTING)
                return "AR";
            if (options[0] == StandardCopyOption.REPLACE_EXISTING && options[1] == StandardCopyOption.ATOMIC_MOVE)
                return "RA";
        }
        return null;
    }

    /** Whether {@code text} holds no NUL and no lone surrogate (round 4, the strict path rule). */
    private static boolean plainText(String text) {
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == '\0') return false;
            if (Character.isHighSurrogate(c)) {
                if (i + 1 >= text.length() || !Character.isLowSurrogate(text.charAt(i + 1))) return false;
                i++;
            } else if (Character.isLowSurrogate(c)) {
                return false;
            }
        }
        return true;
    }

    /** A counted file call, answered as {@link Boundary#counted} answers its declared type. */
    private static Object counted(String owner, String name, String desc) {
        return counted(owner, name, desc, Boundary.OTHER);
    }

    /** A counted file call whose operands {@link Boundary#operandTier} classified as {@code tier}. */
    private static Object counted(String owner, String name, String desc, int tier) {
        Class<?> result = java.lang.invoke.MethodType.fromMethodDescriptorString(desc, null).returnType();
        return Boundary.counted(owner, name, desc, result, tier);
    }

    static String[] plainPaths(Object[] args, int first, int length) {
        String[] paths = new String[length];
        for (int i = 0; i < length; ++i) {
            Object arg = args[first + i];
            if (arg == null) return null;
            String text;
            if (arg.getClass() == DEFAULT_PATH) text = pathText((Path) arg);
            else if (arg.getClass() == File.class) text = ((File) arg).getPath();
            else return null;
            if (!plainText(text) || text.indexOf('\uFFFD') >= 0) return null;
            paths[i] = text;
        }
        return paths;
    }

    static String pathText(Path path) {
        if (path == null) return null;
        if (path.getClass() != DEFAULT_PATH) throw Bridge.refuse("non-default filesystem Path");
        return path.toString();
    }

    /** The launch host, current overlay and loader history are independent vetoes. */
    static boolean propertyPresent(String key) {
        Object host = Boundary.model("java/lang/System", "getProperty", "(Ljava/lang/String;)Ljava/lang/String;",
                new String[] {key});
        return host != null || !SystemProperties.lookupActive(key).isUnset()
                || SystemProperties.dumpHistory() != SystemProperties.DumpHistory.CLEAN;
    }

    // Prepared-launch JNI probe. Internal allocation for a per-key read is not an escape.
    private static boolean propertiesEscaped() {
        return SystemProperties.dumpHistory() == SystemProperties.DumpHistory.ESCAPED;
    }

    private static Object system(ClassLoader loader, String owner, String name, String desc, Object[] args) {
        SystemValues system;
        synchronized (SYSTEM) {
            system = SYSTEM.computeIfAbsent(loader, unused -> new SystemValues());
        }
        synchronized (system) {
            return systemValue(system, owner, name, desc, args);
        }
    }

    private static Object systemValue(SystemValues system, String owner, String name, String desc, Object[] args) {
        if (name.equals("getenv") && args.length == 0) {
            if (system.environment == null) {
                Map<String, String> env = new HashMap<>();
                String[] entries = (String[]) Boundary.model(owner, name, desc, new String[0]);
                for (int i = 0; i < entries.length; i += 2) env.put(entries[i], entries[i + 1]);
                system.environment = Collections.unmodifiableMap(env);
            }
            return system.environment;
        }
        return Boundary.model(owner, name, desc, java.util.Arrays.copyOf(args, args.length, String[].class));
    }

    /**
     * Realpack-r20 (docs/hotspot/mixin.md, "The service's class"): a mod's
     * {@code IClassProvider#findClass} on Decaf's Mixin service, as Knot's
     * {@code MixinServiceKnot} answers it: {@code findClass(name)} is
     * {@code getTargetClassLoader().loadClass(name)} and {@code findClass(name, initialize)} is
     * {@code Class.forName(name, initialize, getTargetClassLoader())}, where Knot's target loader
     * is Decaf's mod class loader (the caller's). The two-argument form initializes as a mod's own
     * {@code Class.forName} does here (only a class that loader defines). Unlike Mixin's own calls
     * ({@code Service.findClass}, H7), the class is only handed to the mod: whatever the mod then
     * does with it (a constructor, a method) is its own call, gated as any other. A name in
     * Decaf's runtime is refused, as everywhere in the service (H7). Any other receiver (a mod's
     * own {@code IClassProvider}) is counted.
     */
    private static Object mixinFindClass(ClassLoader loader, String owner, String desc, Object[] args)
            throws ClassNotFoundException {
        if (args[0] == null || !Boundary.isMixinServiceClass(args[0].getClass())) {
            if (args[0] == null) throw new NullPointerException();
            return Boundary.counted(owner, "findClass", desc, Class.class);
        }
        String binaryName = (String) args[1];
        if (binaryName != null && DecafNames.unsupportedLookup(binaryName)) {
            throw Bridge.refuse("Mixin service findClass " + binaryName);
        }
        // P2-3: count a lookup of a game class answered from a shim or absent.
        if (binaryName != null && Boundary.gameClassLookup(loader, binaryName)) {
            Boundary.countInert(owner, "findClass", desc);
        }
        Class<?> type = args.length == 2 ? loader.loadClass(binaryName) : Class.forName(binaryName, false, loader);
        if (Boundary.exposesStandardSystemProperty(type)) return Boundary.counted(owner, "findClass", desc, Class.class);
        return args.length == 3 && (boolean) args[2] && type.getClassLoader() == loader
                ? Class.forName(binaryName, true, loader) : type;
    }

    private static Object resource(ClassLoader loader, String owner, String name, String desc, Object[] args) {
        String path = (String) args[args.length - 1];
        Class<?> type = args.length > 0 && args[0] instanceof Class<?> c ? c : null;
        boolean window = PluginCalls.inWindow(), windowCounted = false;
        if (window && path != null && !name.equals("resources")) {
            String resolved = path;
            if (type != null) {
                Class<?> base = DecafNames.element(type);
                if (resolved.startsWith("/")) resolved = resolved.substring(1);
                else if (!base.getPackageName().isEmpty())
                    resolved = base.getPackageName().replace('.', '/') + "/" + resolved;
            }
            if (resolved.endsWith(".class")) {
                String rel = resolved.startsWith("/") ? resolved.substring(1) : resolved;
                if (Boundary.gameOrShimBytes(loader, rel.substring(0, rel.length() - 6))) {
                    Boundary.countInert(owner, name, desc);
                    windowCounted = true;
                }
            }
        }
        ModClassLoader fabric = name.equals("resources") ? null : fabricLoader(loader, args);
        if (fabric != null) {
            Object answer = ClassResources.answer(fabric, owner, name, desc, args, window);
            if (answer != ClassResources.UNANSWERED) return answer;
            // A plugin window's count makes its decisions unknown and lets selection go on, so
            // here the plugin still gets the host's copy, or null.
            if (!windowCounted) Boundary.countInert(owner, name, desc);
            RealLoads.unexact(path);
        }
        Object answer = hostAnswer(loader, owner, name, desc, type, path);
        if (fabric == null && !name.equals("resources")) {
            int size = -1;
            if (answer instanceof java.util.Enumeration<?> found) {
                var copies = java.util.Collections.list(found);
                size = copies.size();
                answer = java.util.Collections.enumeration(copies);
            }
            RealLoads.unknownClassPath(loader, owner, name, desc, path, answer, size);
        }
        return answer;
    }

    /** The host's own copy of the resource, for a request {@link ClassResources} does not answer. */
    private static Object hostAnswer(ClassLoader loader, String owner, String name, String desc, Class<?> type,
            String path) {
        if (name.equals("getResourceAsStream") || name.equals("getSystemResourceAsStream")) {
            return hostStream(loader, type, path, path);
        }
        String marker = (String) Boundary.model("java/lang/ClassLoader", "getSystemResource",
                "(Ljava/lang/String;)Ljava/net/URL;", new String[] {path});
        URL url = marker == null ? null : url(URI.create("decaf-resource:/"), marker);
        List<URL> urls = url == null ? List.of() : List.of(url);
        return switch (name) {
            case "getResources", "getSystemResources" -> Collections.enumeration(urls);
            case "resources" -> Boundary.counted("java/lang/ClassLoader", name,
                    "(Ljava/lang/String;)Ljava/util/stream/Stream;", java.util.stream.Stream.class);
            default -> url;
        };
    }

    /** The Fabric launch's mod loader that {@code caller}, or the asked loader or class, belongs to. */
    private static ModClassLoader fabricLoader(ClassLoader caller, Object[] args) {
        if (caller instanceof ModClassLoader mod && mod.fabricSources() != null) return mod;
        Object asked = args.length == 0 ? null
                : args[0] instanceof Class<?> type ? type.getClassLoader() : args[0];
        return asked instanceof ModClassLoader mod && mod.fabricSources() != null ? mod : null;
    }

    /**
     * The host's copy of the resource {@code path}, or null when it has none. {@code asked} is the
     * name the caller gave a {@code type} of its loader, or a loader.
     */
    static java.io.InputStream hostStream(ClassLoader loader, Class<?> type, String asked, String path) {
        byte[] bytes = (byte[]) Boundary.model("java/lang/ClassLoader", "getSystemResourceAsStream",
                "(Ljava/lang/String;)Ljava/io/InputStream;", new String[] {path});
        if (bytes == null) return null;
        return new ResourceStream(bytes, flat(loader, type, asked));
    }

    /** An absolute flat {@code Class} resource, the one kind {@code Files.copy} is answered for. */
    private static boolean flat(ClassLoader loader, Class<?> type, String asked) {
        // An absolute flat Class resource uses the host key verbatim after
        // stripping '/'. Never infer a package-relative lookup for a copy.
        return loader instanceof ModClassLoader && type != null && type.getClassLoader() == loader
                && asked != null && asked.startsWith("/") && asked.length() > 1 && asked.indexOf('/', 1) < 0;
    }

    /** A jar stream Knot's way over a mod's own entry, as {@link ClassResources} opened it. */
    private record ModEntry(URL url, boolean flat) {}

    /**
     * Keyed by the JDK's own jar stream, which compares by identity: only that class reaches the
     * map ({@link #modEntryOf}), so no key runs a mod's {@code hashCode}.
     */
    private static final java.util.Map<java.io.InputStream, ModEntry> MOD_ENTRIES =
            java.util.Collections.synchronizedMap(new java.util.WeakHashMap<>());

    private static volatile Class<?> modStreamClass;

    static void modEntry(java.io.InputStream stream, URL url, ClassLoader loader, Class<?> type, String asked) {
        modStreamClass = stream.getClass();
        MOD_ENTRIES.put(stream, new ModEntry(url, flat(loader, type, asked)));
    }

    private static ModEntry modEntryOf(Object value) {
        return value != null && value.getClass() == modStreamClass ? MOD_ENTRIES.get(value) : null;
    }

    /**
     * {@link ResourceStream#copyToMissing} for a mod's jar stream: how much of the entry is left is
     * the stream's own {@code available()}, which reads nothing, and the stream has no mark to go
     * back to. A closed stream whose reads throw stays counted.
     */
    private static Long copyModEntry(java.io.InputStream stream, String owner, String name, String desc, String path) {
        ModEntry entry = modEntryOf(stream);
        if (entry == null || !entry.flat()) return null;
        synchronized (stream) {
            try {
                // Reads nothing, and throws where the copy's own reads would.
                stream.read(new byte[0]);
                int left = stream.available();
                if (left > 65536) return null;
                byte[] all;
                try (var fresh = entry.url().openStream()) {
                    all = fresh.readAllBytes();
                }
                if (left > all.length) return null;
                byte[] remaining = java.util.Arrays.copyOfRange(all, all.length - left, all.length);
                String payload = Base64.getEncoder().encodeToString(remaining);
                Long copied = (Long) Boundary.model(owner, name, desc, new String[] {path, payload});
                if (copied != null) stream.transferTo(java.io.OutputStream.nullOutputStream());
                return copied;
            } catch (java.io.IOException unreadable) {
                return null;
            }
        }
    }

    private static URL url(URI uri, String marker) {
        try {
            return URL.of(uri, new ResourceUrl(marker));
        } catch (java.net.MalformedURLException e) {
            throw Bridge.refuse("cannot carry modeled URL " + marker);
        }
    }

    private static Object random(String name, String desc, Object[] args) {
        var random = (java.util.Random) args[0];
        // A SecureRandom's draws are the JDK's own (Policy). Seeding one may write to the device.
        if (random instanceof java.security.SecureRandom ? name.equals("setSeed") : isUnseeded(random)) {
            Class<?> result = java.lang.invoke.MethodType.fromMethodDescriptorString(desc, null).returnType();
            return Boundary.counted("java/util/Random", name, desc, result);
        }
        if (name.equals("setSeed")) {
            random.setSeed((long) args[1]);
            return null;
        }
        return switch (name) {
            case "nextInt" -> args.length == 1 ? random.nextInt() : random.nextInt((int) args[1]);
            case "nextLong" -> random.nextLong();
            case "nextFloat" -> random.nextFloat();
            case "nextDouble" -> random.nextDouble();
            case "nextBoolean" -> random.nextBoolean();
            default -> throw new AssertionError(name);
        };
    }

    private static final class ResourceUrl extends Offline.Handler {
        private final String marker;

        ResourceUrl(String marker) { this.marker = marker; }

        @Override protected String toExternalForm(URL url) { return marker; }
        // The JDK's own handlers' ports. A URL without one compares equal to a URL that spells it.
        @Override protected int getDefaultPort() {
            int end = marker.indexOf(':');
            return switch (end < 0 ? "" : marker.substring(0, end).toLowerCase(java.util.Locale.ROOT)) {
                case "http" -> 80;
                case "https" -> 443;
                case "ftp" -> 21;
                default -> -1;
            };
        }
    }

    private static final class ResourceStream extends ByteArrayInputStream {
        // A jar stream can return a short bulk read where ByteArrayInputStream
        // fills the buffer. Trust only the initial cursor, single-byte reads
        // and copies below. Other advances make pos disagree with copyPosition.
        private int copyPosition;
        ResourceStream(byte[] bytes, boolean flat) {
            super(bytes);
            copyPosition = flat ? 0 : -1;
        }
        @Override public synchronized int read() {
            int b = super.read();
            if (b >= 0 && copyPosition >= 0) copyPosition++;
            return b;
        }
        @Override public synchronized void reset() { copyPosition = -1; super.reset(); }
        @Override public synchronized void close() { copyPosition = -1; pos = count; }
        @Override public synchronized long transferTo(java.io.OutputStream out) throws java.io.IOException {
            copyPosition = -1;
            return super.transferTo(out);
        }

        // Keep the cursor locked through preflight and commit. No read or
        // transferTo dispatch on caller objects, even on the declined path.
        synchronized Long copyToMissing(String owner, String name, String desc, String path) {
            if (pos != copyPosition || count - pos > 65536) return null;
            byte[] remaining = java.util.Arrays.copyOfRange(buf, pos, count);
            String payload = Base64.getEncoder().encodeToString(remaining);
            Long copied = (Long) Boundary.model(owner, name, desc, new String[] {path, payload});
            if (copied != null) copyPosition = pos = count;
            return copied;
        }
    }

    /**
     * Whether {@code value} is a read-only jar-resource stream opened by Decaf: either a
     * {@link ResourceStream} from {@code Class}/{@code ClassLoader#getResourceAsStream}, the JDK's jar
     * stream over a Fabric mod's own file ({@link #modEntry}), or a
     * {@code Files.newInputStream} stream opened over a {@link JarRoots} mod archive.
     */
    static boolean isJarResourceStream(Object value) {
        return value instanceof ResourceStream || modEntryOf(value) != null || JarRoots.ownsInputStream(value);
    }

    static boolean isLocalModel(Object receiver) {
        return receiver instanceof InlineExecutor || receiver instanceof InlineExecutor.Factory ||
                receiver instanceof OfflineHttpClient || receiver instanceof OfflineHttpClient.Builder;
    }
}

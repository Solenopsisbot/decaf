package decaf.rt.sandbox;

/** Classifies the symbolic member before HotSpot resolves or invokes it. */
final class Policy {
    /**
     * SELECT (H7 adversarial round, docs/hotspot/mixin.md) is never a {@link #direct} answer:
     * {@link Rewrite} plans it for a call through a mod-declared abstract or interface method
     * whose (name, descriptor) a JDK method gates ({@link GatedMembers}), and
     * {@link Boundary} applies the selected JDK method's own action per receiver class.
     * Appended, so the other ordinals in linked call sites keep their meaning.
     */
    enum Action { PASS, COUNT, REFUSE, MODEL, GUARD, INIT, SELECT }

    /** These JDK accesses run normally outside a simulated pool task. */
    static boolean inlineIdentity(String owner, String name) {
        return switch (owner) {
            case "java/lang/Thread" -> name.equals("currentThread") || name.equals("holdsLock");
            case "java/lang/ThreadLocal", "java/lang/InheritableThreadLocal" ->
                    name.equals("get") || name.equals("set") || name.equals("remove");
            default -> false;
        };
    }

    /** The tables a cold JVM must not build: javac turns each into a hash switch. */
    private static boolean fileModel(String name) {
        return switch (name) {
            // Fileio round 11: `list` and `listFiles` (docs/hotspot/sandbox.md, "Directory
            // listings"); the model answers a listing whose order cannot matter, and counts the rest.
            case "exists", "isFile", "isDirectory", "length", "mkdir", "mkdirs", "createNewFile",
                    "delete", "getAbsolutePath", "getCanonicalPath", "list", "listFiles" -> true;
            default -> false;
        };
    }

    /** The {@code Files} members the file model answers (any other is counted, but over a jar root). */
    static boolean nioModel(String name) {
        return switch (name) {
            case "exists", "notExists", "isReadable", "isDirectory", "isRegularFile", "isSymbolicLink",
                    "isExecutable", "readString", "readAllBytes", "readAllLines", "newBufferedReader",
                    "newBufferedWriter", "list", "writeString", "write", "createFile", "createDirectory",
                    "createDirectories", "delete", "deleteIfExists", "newOutputStream", "newInputStream" -> true;
            default -> false;
        };
    }

    private static boolean pathLexical(String name) {
        return switch (name) {
            case "of", "equals", "hashCode", "toString", "normalize", "getFileName", "getParent",
                    "getRoot", "getName", "getNameCount", "subpath", "resolve", "resolveSibling",
                    "relativize", "startsWith", "endsWith", "compareTo", "isAbsolute", "iterator",
                    "spliterator", "forEach", "toFile" -> true;
            default -> false;
        };
    }

    private static boolean urlLexical(String name) {
        return switch (name) {
            case "toString", "toExternalForm", "getProtocol", "getHost", "getPort", "getDefaultPort",
                    "getPath", "getFile", "getRef", "getQuery", "getAuthority", "getUserInfo", "toURI" -> true;
            default -> false;
        };
    }

    private static boolean named(String name) {
        return switch (name) {
            case "java/lang/Object", "java/lang/System", "java/lang/Runtime", "java/lang/IO",
                    "java/lang/StackWalker", "java/lang/StackWalker$StackFrame",
                    "java/lang/Boolean", "java/lang/Integer", "java/lang/Long", "java/lang/Math",
                    "java/lang/StrictMath", "java/util/Arrays", "java/util/Collections",
                    "java/util/Collection", "java/util/List", "java/util/Set", "java/util/Random",
                    "java/util/Timer", "java/util/TimerTask", "java/util/Date", "java/util/Locale",
                    "java/util/Calendar", "java/util/GregorianCalendar", "java/util/TimeZone",
                    "java/util/UUID", "java/util/Formatter", "java/util/Properties",
                    "java/util/SplittableRandom", "java/util/Scanner", "java/util/ServiceLoader",
                    "java/util/ResourceBundle", "java/text/NumberFormat" -> true;
            default -> false;
        };
    }

    private static boolean streamConcatOwner(String owner) {
        return switch (owner) {
            case "java/util/stream/Stream", "java/util/stream/IntStream",
                    "java/util/stream/LongStream", "java/util/stream/DoubleStream" -> true;
            default -> false;
        };
    }

    private Policy() {}

    /**
     * hotspot-compat: the charset, encoder and decoder members that answer from the JDK object
     * itself, as {@code owner#name descriptor}. A strict allow-list on name and descriptor: an
     * overload not here (or a member of the same name on another owner) still counts.
     */
    private static final java.util.Set<String> CHARSET_ANSWERS = java.util.Set.of(
            "java/nio/charset/Charset#displayName()Ljava/lang/String;",
            "java/nio/charset/Charset#displayName(Ljava/util/Locale;)Ljava/lang/String;",
            "java/nio/charset/Charset#newEncoder()Ljava/nio/charset/CharsetEncoder;",
            "java/nio/charset/Charset#newDecoder()Ljava/nio/charset/CharsetDecoder;",
            "java/nio/charset/Charset#canEncode()Z",
            "java/nio/charset/Charset#contains(Ljava/nio/charset/Charset;)Z",
            "java/nio/charset/CharsetEncoder#canEncode(C)Z",
            "java/nio/charset/CharsetEncoder#canEncode(Ljava/lang/CharSequence;)Z",
            "java/nio/charset/CharsetEncoder#isLegalReplacement([B)Z",
            "java/nio/charset/CharsetEncoder#malformedInputAction()Ljava/nio/charset/CodingErrorAction;",
            "java/nio/charset/CharsetEncoder#unmappableCharacterAction()Ljava/nio/charset/CodingErrorAction;",
            "java/nio/charset/CharsetDecoder#malformedInputAction()Ljava/nio/charset/CodingErrorAction;",
            "java/nio/charset/CharsetDecoder#unmappableCharacterAction()Ljava/nio/charset/CodingErrorAction;",
            "java/nio/charset/CharsetDecoder#isAutoDetecting()Z",
            "java/nio/charset/CharsetDecoder#isCharsetDetected()Z",
            "java/nio/charset/CharsetDecoder#detectedCharset()Ljava/nio/charset/Charset;");

    /**
     * Realpack-r20 (docs/hotspot/mixin.md, "The service's class"): Decaf's Mixin service, under
     * Fabric Loader 0.20.1's name. It is Decaf's runtime ({@link #internal}), and a mod's call
     * that names it as the owner gets the policy of the member it implements ({@link #mixinService}).
     */
    static final String MIXIN_SERVICE = "net/fabricmc/loader/impl/launch/knot/MixinServiceKnot";

    /** The mod class loader's class, under Fabric Loader 0.20.1's name. No mod can link to it: it is package-private. */
    static final String KNOT_LOADER = "net/fabricmc/loader/impl/launch/knot/KnotClassLoader";
    static final String KNOT_SUPERCLASS = "net/fabricmc/loader/impl/mrj/AbstractSecureClassLoader";

    /**
     * A call naming the service's class as its owner (a mod that casts to
     * {@code MixinServiceKnot}, as it could on Fabric): an interface member has that interface's
     * policy (LibraryPolicy), and {@code Object}'s members their own (the service overrides none
     * of them, as Knot's does not). Knot's own {@code getClassBytes} reads Knot's transformed
     * bytes, which Decaf does not have: counted. A new service, and the package-private
     * {@code getTransformer()}, are refused.
     */
    private static Action mixinService(String name, String type) {
        String api = "org/spongepowered/asm/service/";
        return switch (name) {
            case "toString", "hashCode", "equals", "getClass", "wait", "notify", "notifyAll" ->
                    direct("java/lang/Object", name, type);
            case "getClassBytes" -> Action.COUNT;
            case "<init>", "getTransformer" -> Action.REFUSE;
            case "getClassNode" -> LibraryPolicy.action(api + "IClassBytecodeProvider", name, type);
            case "getClassPath", "findClass", "findAgentClass" -> LibraryPolicy.action(api + "IClassProvider", name, type);
            case "registerInvalidClass", "isClassLoaded", "getClassRestrictions" ->
                    LibraryPolicy.action(api + "IClassTracker", name, type);
            case "getTransformers", "getDelegatedTransformers", "addTransformerExclusion" ->
                    LibraryPolicy.action(api + "ITransformerProvider", name, type);
            default -> LibraryPolicy.action(api + "IMixinService", name, type);
        };
    }

    /**
     * Realpack-r20: the {@code Class} members whose answer for the service's class is the real
     * {@code MixinServiceKnot}'s, because the class has its name, modifiers ({@code public},
     * not final), superclass, interfaces in their order, no type parameters, no class
     * annotations and no enclosing class. Every other {@code Class} member is a GUARD site
     * ({@link Boundary}): it runs as written on any other class, and is counted on the
     * service's, whose declared members, loader, protection domain, package, module, nest and
     * resources are Decaf's.
     */
    static boolean serviceClassExact(String name) {
        return switch (name) {
            case "getName", "getSimpleName", "getCanonicalName", "getTypeName", "getPackageName",
                    "getSuperclass", "getGenericSuperclass", "getInterfaces", "getGenericInterfaces",
                    "getModifiers", "getAccessFlags", "isInterface", "isArray", "isPrimitive", "isEnum",
                    "isRecord", "isAnnotation", "isSynthetic", "isHidden", "isAnonymousClass", "isLocalClass",
                    "isMemberClass", "isSealed", "getDeclaringClass", "getEnclosingClass", "getComponentType",
                    "componentType", "arrayType", "isInstance", "isAssignableFrom", "cast", "asSubclass",
                    "getTypeParameters", "getEnumConstants", "descriptorString", "toString", "toGenericString",
                    "hashCode", "equals", "getAnnotations", "getDeclaredAnnotations", "getAnnotation",
                    "getDeclaredAnnotation", "isAnnotationPresent", "getAnnotationsByType",
                    "getDeclaredAnnotationsByType", "getClass", "forName", "newInstance", "wait", "notify",
                    "notifyAll" -> true;
            default -> false;
        };
    }

    /**
     * Exact-descriptor allow-list for {@code CharsetDecoder}'s {@code public final}
     * configuration and transcoding methods. Each is {@link Action#GUARD}: {@link Boundary} runs
     * it only when the receiver's runtime class is defined by the boot loader (a JDK decoder over
     * JDK {@code ByteBuffer}/{@code CharBuffer}); mod subclasses are refused at {@code <init>}
     * and counted as a backstop. {@code CharsetEncoder} is intentionally unchanged.
     */
    private static final java.util.Set<String> CHARSET_DECODER_GUARDED = java.util.Set.of(
            "charset()Ljava/nio/charset/Charset;",
            "replacement()Ljava/lang/String;",
            "replaceWith(Ljava/lang/String;)Ljava/nio/charset/CharsetDecoder;",
            "onMalformedInput(Ljava/nio/charset/CodingErrorAction;)Ljava/nio/charset/CharsetDecoder;",
            "onUnmappableCharacter(Ljava/nio/charset/CodingErrorAction;)Ljava/nio/charset/CharsetDecoder;",
            "averageCharsPerByte()F",
            "maxCharsPerByte()F",
            "decode(Ljava/nio/ByteBuffer;Ljava/nio/CharBuffer;Z)Ljava/nio/charset/CoderResult;",
            "decode(Ljava/nio/ByteBuffer;)Ljava/nio/CharBuffer;",
            "flush(Ljava/nio/CharBuffer;)Ljava/nio/charset/CoderResult;",
            "reset()Ljava/nio/charset/CharsetDecoder;");

    // Shape inspection on unverified hidden lambdas is guarded independently
    // of the Mixin service model. Share this list with both reflection paths.
    static boolean hiddenClassShape(String name) {
        return switch (name) {
            case "getMethods", "getMethod", "getDeclaredMethods", "getDeclaredMethod",
                    "getFields", "getField", "getDeclaredFields", "getDeclaredField",
                    "getConstructor", "getConstructors", "getDeclaredConstructor", "getDeclaredConstructors",
                    "getClasses", "getDeclaredClasses",
                    "getRecordComponents", "getNestMembers", "getNestHost",
                    "getPermittedSubclasses", "getSigners",
                    "getDeclaredAnnotations", "getDeclaredAnnotation", "getDeclaredAnnotationsByType" -> true;
            default -> false;
        };
    }

    /**
     * P2-B: {@code Class} metadata/loader queries that expose shimmed game class shape inside
     * {@link PluginCalls#inWindow()} and must count file-inertly on shimmed game class literals.
     */
    static boolean pluginGameClassShape(String name) {
        if (hiddenClassShape(name)) return true;
        return switch (name) {
            case "getAnnotations", "getAnnotation", "isAnnotationPresent", "getAnnotationsByType",
                    "getGenericSuperclass", "getGenericInterfaces", "getTypeParameters",
                    "getEnumConstants", "getSuperclass", "getInterfaces",
                    "getClassLoader", "getModule", "getPackage",
                    "getAnnotatedSuperclass", "getAnnotatedInterfaces",
                    "getEnclosingMethod", "getEnclosingConstructor" -> true;
            default -> false;
        };
    }

    static Action direct(String owner, String name, String type) {
        if (owner.equals(MIXIN_SERVICE)) return mixinService(name, type);
        // A loader's members are `ClassLoader`'s through this class too, which Knot also extends.
        if ((owner.equals("java/security/SecureClassLoader") || owner.equals(KNOT_SUPERCLASS))
                && !name.equals("<init>") && !name.equals("getPermissions")) owner = "java/lang/ClassLoader";
        if (loaderState(owner, name)) return Action.GUARD;
        // Re-review 2 B1: a throwable of a refused package (`javax.management`'s
        // `BadBinaryOpValueExpException`, say) is refused as every member there is, not passed by
        // the JDK-throwable shortcut ahead of the refusal.
        if (name.equals("printStackTrace") && type.equals("()V") && jdk(owner) &&
                !internal(owner) && !refusedPackage(owner) && Audited.throwable(owner)) return Action.MODEL;
        if (name.equals("<init>") && jdk(owner) && !internal(owner) && !refusedPackage(owner)
                && Audited.throwable(owner)) return Action.PASS;
        if (stackTraceObservation(name, type) && jdk(owner) && !internal(owner)
                && !refusedPackage(owner) && Audited.throwable(owner)) return Action.GUARD;
        // Objects reads the runtime class directly, bypassing both Log.toString and jdkClass.
        if (owner.equals("java/util/Objects") && name.equals("toIdentityString")
                && type.equals("(Ljava/lang/Object;)Ljava/lang/String;")) return Action.MODEL;
        // Re-review 2 B3: a load by name answers a class Decaf's runtime declares (by any
        // spelling, arrays included) only through a check (Boundary, `guarded`).
        if (classLoaderLookup(owner, name)) return Action.GUARD;
        if (owner.equals("java/lang/invoke/MethodType") && name.equals("fromMethodDescriptorString")) return Action.GUARD;
        if (name.equals("resolveConstantDesc") && (owner.equals("java/lang/constant/ClassDesc")
                || owner.equals("java/lang/constant/MethodTypeDesc") || owner.equals("java/lang/constant/ConstantDesc"))) {
            return Action.GUARD;
        }
        return switch (owner) {
            case "java/lang/System" -> switch (name) {
                case "getenv", "getProperty", "getProperties", "setProperty", "clearProperty",
                        "setProperties", "lineSeparator" -> Action.MODEL;
                case "load", "loadLibrary", "setIn", "setOut", "setErr", "setSecurityManager",
                        "console", "in", "out", "err" -> Action.REFUSE;
                case "exit", "gc", "runFinalization" -> Action.COUNT;
                // Mod code shares this JVM's wall clock and monotonic origin.
                case "currentTimeMillis", "nanoTime", "arraycopy", "identityHashCode" -> Action.PASS;
                // realpack-r5: the JDK's own answer, run in the mod's frame (the caller's module
                // picks the logger). No `System.LoggerFinder` provider is on the game's class
                // path, so it is the default finder's `java.util.logging` logger, whose output
                // reaches the trusted root handler (docs/hotspot/sandbox.md, "Logging"). The
                // `ResourceBundle` overload loads a bundle: counted.
                case "getLogger" -> type.equals("(Ljava/lang/String;)Ljava/lang/System$Logger;")
                        ? Action.PASS : Action.COUNT;
                default -> Action.COUNT;
            };
            case "java/lang/Boolean", "java/lang/Integer", "java/lang/Long" -> switch (name) {
                case "getBoolean", "getInteger", "getLong" -> Action.MODEL;
                default -> Action.PASS;
            };
            case "java/lang/Runtime" -> switch (name) {
                case "exec", "halt", "exit", "load", "loadLibrary" -> Action.REFUSE;
                // -Xmx is a launch choice, so an undeclared launch's heap is not the reference's:
                // maxMemory, freeMemory and totalMemory are modelled and counted there. A
                // declared launch records maxMemory, and Models answers it (DeclaredLaunch).
                case "addShutdownHook", "removeShutdownHook", "availableProcessors", "freeMemory",
                        "totalMemory", "maxMemory", "gc", "runFinalization" -> Action.MODEL;
                default -> Action.PASS;
            };
            case "java/lang/ProcessBuilder" -> name.equals("<init>") ? Action.PASS : Action.COUNT;
            case "java/lang/Process", "java/lang/ProcessHandle", "java/lang/ProcessBuilder$Redirect" -> Action.COUNT;
            case "java/lang/IO" -> Action.REFUSE;
            case "java/lang/Thread" -> switch (name) {
                case "sleep", "yield", "onSpinWait", "interrupted" -> Action.PASS;
                case "start", "join", "interrupt", "getPriority", "setPriority", "setContextClassLoader" -> Action.GUARD;
                case "activeCount", "getId", "threadId", "getStackTrace" -> Action.COUNT;
                case "<init>" -> Action.INIT;
                case "setName", "getName", "isDaemon", "setDaemon", "getContextClassLoader",
                        "getUncaughtExceptionHandler", "setUncaughtExceptionHandler",
                        "setDefaultUncaughtExceptionHandler", "getDefaultUncaughtExceptionHandler" -> Action.MODEL;
                // Keep Stage 1 thread traces counted, including on simulated workers.
                case "currentThread" -> Action.MODEL;
                case "holdsLock" -> Action.GUARD;
                case "run", "isInterrupted" -> Action.PASS;
                case "isAlive", "getState" -> Action.GUARD;
                default -> Action.COUNT;
            };
            case "java/lang/ThreadLocal", "java/lang/InheritableThreadLocal" -> switch (name) {
                case "get", "set", "remove" -> Action.GUARD;
                default -> other(owner, name, type);
            };
            case "java/util/concurrent/ForkJoinWorkerThread" -> switch (name) {
                case "getPool", "getPoolIndex" -> Action.MODEL;
                case "<init>" -> Action.REFUSE;
                default -> Action.COUNT;
            };
            case "java/lang/StackWalker$StackFrame", "java/lang/StackFrameInfo", "java/lang/ClassFrameInfo" ->
                    name.equals("getByteCodeIndex") && type.equals("()I") ? Action.GUARD : Action.PASS;
            case "java/lang/StackWalker" -> switch (name) {
                case "walk", "forEach", "getCallerClass" -> Action.GUARD;
                default -> Action.PASS;
            };
            case "java/lang/ThreadGroup" -> Action.REFUSE;
            case "java/util/Timer" -> switch (name) {
                case "<init>" -> type.equals("(Ljava/lang/String;Z)V") ? Action.INIT : Action.REFUSE;
                case "schedule", "scheduleAtFixedRate" -> type.equals("(Ljava/util/TimerTask;JJ)V")
                        ? Action.GUARD : Action.REFUSE;
                case "cancel", "purge" -> Action.GUARD;
                default -> Action.REFUSE;
            };
            case "java/util/TimerTask" -> switch (name) {
                case "cancel", "scheduledExecutionTime" -> Action.PASS;
                default -> other(owner, name, type);
            };
            case "java/util/concurrent/RecursiveTask", "java/util/concurrent/RecursiveAction" ->
                    name.equals("<init>") ? Action.PASS : Action.COUNT;
            case "java/util/concurrent/TimeUnit" -> switch (name) {
                case "timedWait", "timedJoin" -> Action.GUARD;
                default -> Action.PASS;
            };
            case "java/util/concurrent/Executors" -> name.startsWith("new") || name.equals("defaultThreadFactory")
                    ? Action.MODEL : Action.PASS;
            case "java/util/concurrent/ForkJoinPool", "java/util/concurrent/ForkJoinTask",
                    "java/util/concurrent/SubmissionPublisher",
                    "java/util/concurrent/ExecutorCompletionService",
                    "java/util/concurrent/StructuredTaskScope" ->
                    name.equals("<init>") ? Action.REFUSE : Action.COUNT;
            case "java/util/concurrent/locks/LockSupport" ->
                    name.startsWith("park") ? Action.PASS : name.equals("unpark") ? Action.GUARD : Action.COUNT;
            case "java/util/concurrent/ScheduledThreadPoolExecutor" -> switch (name) {
                case "<init>" -> Action.INIT;
                case "execute", "submit", "getThreadFactory", "setThreadFactory", "shutdown",
                        "isShutdown", "isTerminated", "awaitTermination", "getCorePoolSize",
                        "schedule", "scheduleWithFixedDelay", "scheduleAtFixedRate" -> Action.GUARD;
                // Pure policy flag accessors: guarded in Boundary to the exact JDK class so mod
                // subclasses stay counted.
                case "setExecuteExistingDelayedTasksAfterShutdownPolicy",
                        "getExecuteExistingDelayedTasksAfterShutdownPolicy",
                        "setContinueExistingPeriodicTasksAfterShutdownPolicy",
                        "getContinueExistingPeriodicTasksAfterShutdownPolicy",
                        "setRemoveOnCancelPolicy", "getRemoveOnCancelPolicy" -> Action.GUARD;
                default -> Action.COUNT;
            };
            case "java/util/concurrent/ThreadPoolExecutor" -> switch (name) {
                case "<init>" -> Action.INIT;
                case "execute", "submit", "getThreadFactory", "setThreadFactory", "shutdown", "isShutdown", "isTerminated",
                        "awaitTermination", "getCorePoolSize" -> Action.GUARD;
                case "allowCoreThreadTimeOut", "allowsCoreThreadTimeOut" -> Action.GUARD;
                default -> Action.COUNT;
            };
            case "java/util/concurrent/CountDownLatch" -> name.equals("await") ? Action.GUARD : Action.PASS;
            case "java/util/concurrent/CompletableFuture", "java/util/concurrent/CompletionStage",
                    "java/util/concurrent/Future", "java/util/concurrent/FutureTask",
                    "java/util/concurrent/RunnableFuture", "java/util/concurrent/ScheduledFuture" -> switch (name) {
                case "runAsync", "supplyAsync", "join", "get", "getNow", "isDone", "state", "resultNow",
                        "exceptionNow", "isCompletedExceptionally", "isCancelled", "allOf", "anyOf",
                        "thenApply", "thenAccept", "thenRun", "whenComplete", "handle", "exceptionally",
                        "thenCompose", "exceptionallyCompose", "thenCombine", "thenAcceptBoth", "runAfterBoth",
                        "obtrudeValue", "obtrudeException", "getNumberOfDependents" -> Action.GUARD;
                case "orTimeout", "completeOnTimeout", "delayedExecutor", "defaultExecutor",
                        "copy", "minimalCompletionStage" -> Action.COUNT;
                default -> name.contains("Async") || name.contains("Either") ? Action.COUNT : Action.PASS;
            };
            case "java/util/concurrent/Executor", "java/util/concurrent/ExecutorService",
                    "java/util/concurrent/AbstractExecutorService",
                    "java/util/concurrent/ScheduledExecutorService", "java/util/concurrent/ThreadFactory" ->
                    name.equals("<init>") ? Action.PASS : Action.GUARD;
            // realpack-r19 (FileChannels, docs/hotspot/sandbox.md, "File channels"): a read-only
            // or write-only `FileChannel.open` over the file model, its sequential `read`/`write`,
            // `position()`, `close` and `isOpen`, and `Channels.newReader`/`newWriter` over such a
            // channel. Every other member counts, as all of `java/nio/channels/` did.
            case "java/nio/channels/FileChannel" -> switch (name + type) {
                case "open" + FileChannels.OPEN -> Action.MODEL;
                case "read(Ljava/nio/ByteBuffer;)I", "write(Ljava/nio/ByteBuffer;)I", "close()V", "isOpen()Z",
                        "position()J" -> Action.GUARD;
                default -> name.equals("<init>") ? Action.REFUSE : Action.COUNT;
            };
            case "java/nio/channels/Channels" -> switch (name + type) {
                case "newReader(Ljava/nio/channels/ReadableByteChannel;Ljava/nio/charset/CharsetDecoder;I)Ljava/io/Reader;",
                        "newWriter(Ljava/nio/channels/WritableByteChannel;Ljava/nio/charset/CharsetEncoder;I)Ljava/io/Writer;",
                        "newReader(Ljava/nio/channels/ReadableByteChannel;Ljava/nio/charset/Charset;)Ljava/io/Reader;",
                        "newWriter(Ljava/nio/channels/WritableByteChannel;Ljava/nio/charset/Charset;)Ljava/io/Writer;" -> Action.GUARD;
                default -> Action.COUNT;
            };
            // realpack-r16 (AsyncFiles, docs/hotspot/sandbox.md, "Asynchronous file writes"):
            // nightconfig 3.6's four members. `open` answers a stand-in over the file model; its
            // `size`, `write` (the handler form only), `close` and `isOpen` run on that stand-in
            // alone (Boundary's guard counts any other receiver). Every other member, the
            // `Future` form of `write` and the executor form of `open` stay counted.
            case "java/nio/channels/AsynchronousFileChannel" -> switch (name + type) {
                case "open" + AsyncFiles.OPEN -> Action.MODEL;
                case "size()J", "write" + AsyncFiles.WRITE, "close()V", "isOpen()Z" -> Action.GUARD;
                default -> name.equals("<init>") ? Action.REFUSE : Action.COUNT;
            };
            case "java/lang/Object" -> switch (name) {
                case "wait", "notify", "notifyAll" -> Action.GUARD;
                default -> Action.PASS;
            };
            case "java/io/File" -> fileModel(name) ? Action.MODEL : switch (name) {
                case "<init>" -> type.equals("(Ljava/net/URI;)V") ? Action.REFUSE : Action.PASS;
                case "getName", "getParent", "getParentFile", "getPath", "toString", "isAbsolute",
                        "equals", "hashCode", "compareTo", "toPath" -> Action.PASS;
                default -> Action.COUNT;
            };
            // realpack-r7 (docs/hotspot/fabric.md, "Mod roots"): every `Files` member is
            // modelled, so that one whose paths are all a jar mod's root (`JarRoots.onlyOurs`)
            // runs as the JDK's own over the jar; `Models` counts one outside `nioModel` over
            // any other path, as before.
            case "java/nio/file/Files" -> Action.MODEL;
            case "java/nio/file/Path", "sun/nio/fs/UnixPath" -> {
                if (name.equals("of") && type.startsWith("(Ljava/net/URI;")) yield Action.REFUSE;
                if (name.equals("toAbsolutePath") || name.equals("toRealPath")) yield Action.MODEL;
                // realpack-r7: a jar root's file system is answered (`Models`); any other counted.
                if (name.equals("getFileSystem") && owner.equals("java/nio/file/Path")) yield Action.MODEL;
                // realpack-r8: a jar root's path answers with the presented install's URI
                // (`Models`, `JarFiles`); any other path's is counted, as before.
                if (name.equals("toUri") && owner.equals("java/nio/file/Path")) yield Action.MODEL;
                yield pathLexical(name) ? Action.PASS : Action.COUNT;
            }
            // realpack-r7: on a jar root's file system (`JarRoots.ownsFileSystem`) its lexical
            // members run (Boundary's GUARD); on any other, and every other member (`provider`
            // opens archives and keys them by host paths, `close`, `getFileStores` the host's
            // volumes, `newWatchService`), counted as before. Its `toString` prints the presented
            // install's path (realpack-r8, `JarFiles`) and is reached through `Object#toString`,
            // which javac names for `fs.toString()`; an explicit `FileSystem#toString` owner, which
            // javac never emits, stays counted.
            case "java/nio/file/FileSystem" -> switch (name) {
                case "getSeparator", "getRootDirectories", "getPath", "isOpen", "isReadOnly" -> Action.GUARD;
                case "<init>" -> Action.REFUSE;
                default -> Action.COUNT;
            };
            // realpack-r7: a directory stream `Files.newDirectoryStream` opened over a jar root
            // (`JarRoots.ownsStream`) is the JDK's own; any other's members are counted.
            case "java/nio/file/DirectoryStream" -> switch (name) {
                case "iterator", "close", "forEach", "spliterator" -> Action.GUARD;
                default -> Action.COUNT;
            };
            // FileTime is a final, immutable value. Its operations need only the supplied
            // operands. Files and attribute views still control access to file timestamps.
            case "java/nio/file/attribute/FileTime" -> switch (name) {
                case "fromMillis", "from", "to", "toMillis", "toInstant", "compareTo", "equals",
                        "hashCode", "toString" -> Action.PASS;
                case "<init>" -> Action.REFUSE;
                default -> Action.COUNT;
            };
            case "java/nio/file/Paths" -> type.startsWith("(Ljava/net/URI;") ? Action.REFUSE : Action.PASS;
            case "java/util/Scanner" -> name.equals("<init>") &&
                    (type.startsWith("(Ljava/io/File;") || type.startsWith("(Ljava/nio/file/Path;"))
                    ? Action.REFUSE : Action.PASS;
            case "java/net/URL" -> switch (name) {
                case "<init>" -> type.equals("(Ljava/lang/String;)V") ? Action.INIT : Action.REFUSE;
                case "openStream" -> Action.MODEL;
                // The connection over a selected mod jar (FabricSources.openJar); any other URL
                // counts there. The Proxy overload is not modelled.
                case "openConnection" -> type.equals("()Ljava/net/URLConnection;") ? Action.MODEL : Action.COUNT;
                default -> urlLexical(name) ? Action.PASS : Action.COUNT;
            };
            // Only a connection FabricSources.openJar made answers (Boundary's GUARD).
            case "java/net/JarURLConnection" -> switch (name + type) {
                case "getManifest()Ljava/util/jar/Manifest;" -> Action.GUARD;
                default -> name.equals("<init>") ? Action.REFUSE : Action.COUNT;
            };
            // docs/hotspot/sandbox.md, "Ephemeral ports": `new ServerSocket(0)` binds a port the
            // kernel picks, in this process, as the game's JVM would. The rewrite refuses any
            // other port (Boundary.checkEphemeralPort). Nothing that accepts, connects or
            // configures a socket runs.
            case "java/net/ServerSocket" -> switch (name + type) {
                case "<init>(I)V" -> Action.INIT;
                case "getLocalPort()I", "isBound()Z", "isClosed()Z", "close()V" -> Action.GUARD;
                default -> name.equals("<init>") ? Action.REFUSE : Action.COUNT;
            };
            // docs/hotspot/sandbox.md, "Secure randomness": the JDK's default generator reads the
            // same kernel source it reads in the game, and no draw can be predicted there either.
            // Seeding (the seed can be written back to the device), named algorithms, providers
            // and getInstanceStrong stay counted or refused.
            case "java/security/SecureRandom" -> switch (name + type) {
                case "<init>()V" -> Action.INIT;
                case "nextBytes([B)V", "nextInt()I", "nextInt(I)I", "nextInt(II)I", "nextLong()J",
                        "nextBoolean()Z", "nextFloat()F", "nextDouble()D" -> Action.PASS;
                default -> name.equals("<init>") ? Action.REFUSE : Action.COUNT;
            };
            case "java/net/Socket" -> name.equals("<init>") ?
                    (type.equals("()V") ? Action.PASS : Action.REFUSE) : Action.COUNT;
            // docs/hotspot/sandbox.md, "A process without a network": Boundary's GUARD lets a member
            // run only on a connection or socket Offline admits, and counts every other.
            case "java/net/URLConnection", "java/net/HttpURLConnection" ->
                    name.equals("<init>") ? Action.PASS : Offline.connectionMember(name) ? Action.GUARD : Action.COUNT;
            case "java/net/DatagramSocket" -> switch (name + type) {
                case "<init>()V" -> Action.INIT;
                case "connect(Ljava/net/InetAddress;I)V", "getLocalAddress()Ljava/net/InetAddress;",
                        "isBound()Z", "isConnected()Z", "isClosed()Z", "close()V" -> Action.GUARD;
                default -> name.equals("<init>") ? Action.REFUSE : Action.COUNT;
            };
            case "java/net/InetAddress" -> name.equals("getByName") ? Action.MODEL
                    : name.equals("<init>") ? Action.REFUSE : Action.COUNT;
            case "java/net/URI" -> name.equals("toURL") ? Action.MODEL : Action.PASS;
            case "java/net/URLEncoder", "java/net/URLDecoder",
                    "java/net/URISyntaxException", "java/net/MalformedURLException",
                    "java/net/Proxy", "java/net/Proxy$Type", "java/net/HttpCookie",
                    "java/net/IDN", "java/net/UnixDomainSocketAddress" -> Action.PASS;
            case "java/net/http/HttpClient" -> switch (name) {
                case "<init>" -> Action.PASS;
                case "newBuilder" -> Action.MODEL;
                case "newHttpClient", "send", "sendAsync", "newWebSocketBuilder", "cookieHandler",
                        "shutdown", "shutdownNow", "awaitTermination", "isTerminated", "close" -> Action.COUNT;
                default -> Action.GUARD;
            };
            case "java/net/http/HttpClient$Builder" -> switch (name) {
                case "cookieHandler", "priority", "localAddress" -> Action.COUNT;
                default -> Action.GUARD;
            };
            case "java/net/http/HttpRequest", "java/net/http/HttpRequest$Builder" -> Action.PASS;
            case "java/net/http/HttpResponse$BodyHandlers", "java/net/http/HttpResponse$BodySubscribers",
                    "java/net/http/HttpRequest$BodyPublishers" -> Action.COUNT;
            case "java/lang/ClassLoader" -> switch (name) {
                case "getResource", "getResources", "getResourceAsStream", "getSystemResource",
                        "getSystemResources", "getSystemResourceAsStream", "resources" -> Action.MODEL;
                case "defineClass", "definePackage", "getParent", "getPlatformClassLoader",
                        "getSystemClassLoader", "setDefaultAssertionStatus" -> Action.REFUSE;
                // calls-r4 ruling 1: name-to-class routes run and their result is checked
                // (Boundary.exposesStandardSystemProperty); LibraryGen.harmless keeps library use.
                case "loadClass", "findClass", "findSystemClass", "findLoadedClass" -> Action.GUARD;
                default -> Action.PASS;
            };
            // calls-r4 ruling 1: descriptors and nominal descriptors resolve classes by name.
            case "java/lang/invoke/MethodType" -> name.equals("fromMethodDescriptorString")
                    ? Action.GUARD : other(owner, name, type);
            case "java/lang/constant/ClassDesc", "java/lang/constant/ConstantDesc",
                    "java/lang/constant/MethodTypeDesc", "java/lang/Enum$EnumDesc" ->
                    name.equals("resolveConstantDesc") ? Action.GUARD : other(owner, name, type);
            case "java/lang/Class" -> decaf.rt.GameMixins.query(name) ? Action.GUARD : switch (name) {
                case "getResource", "getResourceAsStream" -> Action.MODEL;
                case "getProtectionDomain" -> Action.MODEL;
                case "newInstance" -> Action.GUARD;
                case "forName" -> Action.MODEL;
                default -> serviceClassExact(name) && !pluginGameClassShape(name) ? Action.PASS : Action.GUARD;
            };
            case "java/nio/charset/Charset" -> switch (name) {
                case "defaultCharset" -> Action.MODEL;
                case "name", "toString", "aliases", "isRegistered" -> Action.PASS;
                // hotspot-calls-r3: JDK StandardCharsets singletons (canonical names & aliases)
                // cannot be overridden by any CharsetProvider in JDK 25 (`Charset.lookup2` checks
                // `standardProvider` before `ServiceLoader<CharsetProvider>`). Boundary's GUARD
                // returns the exact `StandardCharsets` singleton on an allow-list and counts every
                // other name (mod-provided `CharsetProvider`s, extended charsets, unknown names).
                case "forName" -> (type.equals("(Ljava/lang/String;)Ljava/nio/charset/Charset;")
                        || type.equals("(Ljava/lang/String;Ljava/nio/charset/Charset;)Ljava/nio/charset/Charset;"))
                        ? Action.GUARD : other(owner, name, type);
                // realpack-r14 (docs/hotspot/parity.md, "Charset transcoding"): nightconfig
                // 3.6's WriteAsyncFileConfig.save encodes its text with
                // `charset.encode(CharBuffer.wrap(chars))`. On a JDK charset that is the JDK's
                // own encoder over a buffer only the JDK can implement, answered as a fresh heap
                // ByteBuffer: no host state. Boundary's GUARD passes it when the receiver's class
                // is the JDK's and counts it on any other (a mod `Charset` subclass's coders).
                // The `String` overload and `decode` are not listed and stay counted.
                case "encode" -> type.equals("(Ljava/nio/CharBuffer;)Ljava/nio/ByteBuffer;")
                        ? Action.GUARD : other(owner, name, type);
                // hotspot-compat (docs/hotspot/parity.md, "Charset transcoding"): pure answers
                // of the charset itself, each keyed on its exact JDK 25 descriptor
                // (CHARSET_ANSWERS). The receiver is always a real JDK object: a counted call
                // declared to return Charset, CharsetEncoder or CharsetDecoder refuses at return,
                // since a type with instance fields has no placeholder (Placeholders.check,
                // "instance field"). JDK 25's charsets answer displayName with name() in every
                // locale (tests/fabric_entrypoints.rs, charset_transcoding_answers_*).
                // isSupported and availableCharsets read the installed providers and stay
                // counted, and so does every member or overload not listed.
                default -> CHARSET_ANSWERS.contains(owner + "#" + name + type) ? Action.PASS
                        : other(owner, name, type);
            };
            // hotspot-compat: an encoder's own answers (CHARSET_ANSWERS). Every other member counts.
            case "java/nio/charset/CharsetEncoder" ->
                    CHARSET_ANSWERS.contains(owner + "#" + name + type) ? Action.PASS
                            : other(owner, name, type);
            // A JDK decoder's own answers (CHARSET_ANSWERS) and boot-loader-guarded final config
            // and transcoding methods (CHARSET_DECODER_GUARDED). Constructor and protected hooks
            // stay refused/counted.
            case "java/nio/charset/CharsetDecoder" ->
                    CHARSET_ANSWERS.contains(owner + "#" + name + type) ? Action.PASS
                            : CHARSET_DECODER_GUARDED.contains(name + type) ? Action.GUARD
                            : other(owner, name, type);
            // Pure immutable JDK value types returned by / passed to CharsetDecoder.
            // CoderResult#throwException stays counted (PolicyProbe.charsets).
            case "java/nio/charset/CoderResult" -> switch (name) {
                case "isUnderflow", "isOverflow", "isError", "isMalformed", "isUnmappable",
                        "length", "toString" -> Action.PASS;
                default -> other(owner, name, type);
            };
            case "java/nio/charset/CodingErrorAction" -> Action.PASS;
            case "java/lang/reflect/Array" -> name.equals("set") || name.equals("newInstance")
                    ? Action.GUARD : Action.PASS;
            case "java/util/Arrays" -> (name.equals("copyOf") || name.equals("copyOfRange"))
                    && type.contains("Ljava/lang/Class;") ? Action.GUARD : other(owner, name, type);
            // hotspot-calls-r3: Proxy#getInvocationHandler is guarded in Boundary so mod/bundled
            // proxies return their exact InvocationHandler identity (dazzleconf in servercore),
            // Decaf stand-in/runtime proxies (e.g. ParallelStreams) are refused, and JDK/parent
            // internal proxies (e.g. AnnotationInvocationHandler) stay counted.
            case "java/lang/reflect/Proxy" ->
                    name.equals("getInvocationHandler")
                            && type.equals("(Ljava/lang/Object;)Ljava/lang/reflect/InvocationHandler;")
                            ? Action.GUARD : Action.PASS;
            case "java/lang/reflect/Method", "java/lang/reflect/Constructor", "java/lang/reflect/Field",
                    "java/lang/reflect/AccessibleObject", "java/lang/reflect/Executable" ->
                    reflectiveOperation(name) ? Action.GUARD : Action.PASS;
            case "java/lang/invoke/MethodHandles" -> switch (name) {
                case "privateLookupIn", "arrayConstructor", "explicitCastArguments", "spreadInvoker" -> Action.GUARD;
                default -> Action.PASS;
            };
            case "java/lang/invoke/MethodHandle" -> switch (name) {
                case "asSpreader", "asCollector", "asVarargsCollector", "withVarargs" -> Action.GUARD;
                default -> other(owner, name, type);
            };
            case "java/lang/invoke/MethodHandles$Lookup" -> {
                if (name.startsWith("define")) yield Action.COUNT;
                // Its class is a mod's own, or counted (Boundary.ownLookupClass).
                if (name.equals("lookupClass")) yield Action.GUARD;
                yield name.startsWith("find") || name.startsWith("unreflect") || name.equals("bind")
                        || name.equals("in") || name.equals("accessClass") ? Action.GUARD : Action.PASS;
            }
            case "java/lang/Module" ->
                    name.equals("addReads") && type.equals("(Ljava/lang/Module;)Ljava/lang/Module;")
                            ? Action.GUARD
                            : name.startsWith("add") || name.equals("getResourceAsStream")
                            ? Action.REFUSE : Action.PASS;
            case "java/lang/invoke/LambdaMetafactory" ->
                    name.equals("metafactory") && type.equals("(Ljava/lang/invoke/MethodHandles$Lookup;"
                            + "Ljava/lang/String;Ljava/lang/invoke/MethodType;Ljava/lang/invoke/MethodType;"
                            + "Ljava/lang/invoke/MethodHandle;Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/CallSite;")
                            ? Action.GUARD : Action.REFUSE;
            case "java/lang/ModuleLayer$Controller",
                    "java/lang/invoke/MethodHandleProxies", "java/lang/invoke/ConstantBootstraps",
                    "java/lang/constant/DynamicConstantDesc", "java/lang/constant/DirectMethodHandleDesc",
                    "java/lang/constant/MethodHandleDesc" -> Action.REFUSE;
            case "java/util/Random" -> switch (name) {
                case "<init>" -> type.equals("()V") ? Action.INIT : Action.PASS;
                case "setSeed", "nextBoolean", "nextInt", "nextLong", "nextDouble", "nextFloat" ->
                    name.equals("nextInt") && type.equals("(II)I") ? Action.COUNT : Action.MODEL;
                default -> Action.COUNT;
            };
            case "java/util/Date" -> switch (name) {
                case "<init>" -> (type.equals("()V") || type.equals("(J)V")) ? Action.PASS : Action.REFUSE;
                case "getTime", "getYear", "getMonth", "getDate", "getDay", "getHours", "getMinutes",
                        "getSeconds", "getTimezoneOffset" -> Action.PASS;
                default -> Action.COUNT;
            };
            case "java/text/NumberFormat" -> name.equals("getIntegerInstance") ?
                    Action.MODEL : other(owner, name, type);
            case "java/util/Calendar", "java/util/GregorianCalendar" ->
                    name.equals("<init>") ? Action.REFUSE : name.equals("getInstance") ? Action.COUNT : Action.PASS;
            case "java/util/Locale", "java/util/TimeZone" ->
                    name.equals("setDefault") ? Action.COUNT : Action.PASS;
            case "java/util/concurrent/ConcurrentHashMap" ->
                    type.startsWith("(J") && (name.startsWith("forEach") || name.startsWith("search")
                            || name.startsWith("reduce")) ? Action.GUARD : Action.PASS;
            case "java/util/Collections" ->
                    name.equals("shuffle") && type.equals("(Ljava/util/List;)V") ? Action.COUNT : Action.PASS;
            case "java/util/ServiceLoader" -> switch (name) {
                case "load" -> type.startsWith("(Ljava/lang/Class;") ? Action.MODEL : Action.COUNT;
                case "loadInstalled" -> Action.COUNT;
                default -> Action.PASS;
            };
            case "java/util/ResourceBundle" -> name.equals("getBundle") || name.equals("clearCache")
                    ? Action.COUNT : Action.PASS;
            // Fileio round 11b: `store` (and the deprecated `save`, which calls it) writes
            // `#` + `new Date().toString()`, the host's clock in the host's time zone, unless
            // `java.properties.date` is set. `Date#toString` and the interpreter's
            // `store` remain counted even though Date() now reads the JVM clock.
            // `storeToXML` writes no date and stays the JDK's own.
            case "java/util/Properties" -> switch (name) {
                case "loadFromXML", "store", "save" -> Action.COUNT;
                default -> Action.PASS;
            };
            case "java/util/stream/StreamSupport" -> Action.MODEL;
            case "java/util/stream/Gatherers" -> name.equals("mapConcurrent") ? Action.COUNT : Action.PASS;
            case "java/awt/image/BufferedImage" -> name.equals("getGraphics") || name.equals("createGraphics")
                    ? Action.COUNT : Action.PASS;
            case "java/util/SplittableRandom" -> name.equals("<init>") && !type.equals("(J)V")
                    ? Action.REFUSE : Action.PASS;
            case "java/security/ProtectionDomain" -> name.equals("getCodeSource") ? Action.PASS : other(owner, name, type);
            case "java/security/CodeSource" -> name.equals("getLocation") ? Action.PASS : other(owner, name, type);
            case "java/security/MessageDigest" -> Action.PASS;
            case "java/security/AccessController" -> name.startsWith("doPrivileged") ? Action.PASS : Action.COUNT;
            case "java/util/logging/FileHandler", "java/util/logging/SocketHandler" -> Action.REFUSE;
            case "java/util/logging/Logger" -> name.equals("setResourceBundle") ||
                    name.equals("getLogger") && type.startsWith("(Ljava/lang/String;Ljava/lang/String;")
                    || name.equals("getAnonymousLogger") && type.startsWith("(Ljava/lang/String;")
                    ? Action.COUNT : name.equals("addHandler") ? Action.GUARD : Action.PASS;
            // realpack-r6 NB1 (JulErrors): a mod's handler gets a contained ErrorManager as its
            // JDK constructor returns (INIT), and what can reach a handler's manager runs only on
            // a handler that has one (GUARD), never in a mod subclass's constructor window.
            case "java/util/logging/Handler", "java/util/logging/StreamHandler" -> switch (name) {
                case "<init>" -> Action.INIT;
                case "reportError", "getErrorManager", "setErrorManager", "publish", "flush", "close",
                        "setOutputStream", "setEncoding" -> Action.GUARD;
                default -> Action.PASS;
            };
            case "java/util/logging/Level", "java/util/logging/Filter" -> Action.PASS;
            case "java/util/logging/LogManager" -> switch (name) {
                case "<init>" -> Action.REFUSE;
                case "readConfiguration", "updateConfiguration", "reset" -> Action.COUNT;
                default -> Action.PASS;
            };
            case "java/util/logging/LogRecord" -> switch (name) {
                case "getMillis", "getInstant", "getSequenceNumber", "getThreadID", "getLongThreadID" -> Action.COUNT;
                // Inferred from the stack: Boundary counts a name of Decaf's.
                case "getSourceClassName", "getSourceMethodName" -> Action.GUARD;
                default -> Action.PASS;
            };
            case "java/util/logging/SimpleFormatter" -> name.equals("format") ? Action.COUNT : Action.PASS;
            // Its answer is every frame's class, the launcher's included, which here is Decaf's.
            case "java/lang/SecurityManager" -> name.equals("getClassContext") ? Action.COUNT : other(owner, name, type);
            case "java/util/UUID" -> name.equals("randomUUID") ? Action.MODEL : other(owner, name, type);
            case "java/lang/Math", "java/lang/StrictMath" -> name.equals("random") ? Action.COUNT : Action.PASS;
            default -> other(owner, name, type);
        };
    }

    private static boolean reflectiveOperation(String name) {
        return name.equals("invoke") || name.equals("newInstance") || name.equals("setAccessible")
                || name.equals("trySetAccessible") || name.startsWith("get") && primitiveField(name, "get")
                || name.startsWith("set") && primitiveField(name, "set");
    }

    private static boolean primitiveField(String name, String prefix) {
        return switch (name.substring(prefix.length())) {
            case "", "Boolean", "Byte", "Char", "Short", "Int", "Long", "Float", "Double" -> true;
            default -> false;
        };
    }

    // HotSpot runs in the game's JVM. Keep the original call, including
    // dynamic dispatch into a user-supplied Clock and Java's null checks.
    private static boolean liveClock(String owner, String name, String type) {
        return switch (owner) {
            case "java/time/ZoneId" -> name.equals("systemDefault") && type.equals("()Ljava/time/ZoneId;");
            case "java/time/Clock" -> (name.equals("systemUTC") || name.equals("systemDefaultZone"))
                    && type.equals("()Ljava/time/Clock;");
            case "java/time/Instant" -> name.equals("now") && type.equals("()Ljava/time/Instant;");
            case "java/time/LocalDateTime", "java/time/LocalDate", "java/time/LocalTime",
                    "java/time/ZonedDateTime", "java/time/OffsetDateTime" -> name.equals("now")
                    && (type.equals("()L" + owner + ";") || type.equals("(Ljava/time/ZoneId;)L" + owner + ";")
                            || type.equals("(Ljava/time/Clock;)L" + owner + ";"));
            default -> false;
        };
    }

    private static Action other(String owner, String name, String type) {
        if (name.startsWith("defineClass") && owner.endsWith("ClassLoader")) return Action.REFUSE;
        if (refusedPackage(owner)) return Action.REFUSE;
        if (owner.startsWith("java/lang/management/") || owner.startsWith("java/lang/ref/Cleaner")
                || owner.startsWith("java/util/logging/") || owner.startsWith("java/util/prefs/")
                || owner.startsWith("java/util/jar/JarFile") || owner.startsWith("java/util/zip/ZipFile")
                || (owner.equals("java/util/zip/ZipOutputStream") ||
                        owner.equals("java/util/jar/JarOutputStream")) && name.equals("putNextEntry")
                || owner.equals("java/util/Formatter") && name.equals("<init>") &&
                        (type.startsWith("(Ljava/lang/String;") || type.startsWith("(Ljava/io/File;")
                                || type.startsWith("(Ljava/io/OutputStream;"))
                || owner.equals("java/util/TimerTask") && !name.equals("<init>")
                || owner.startsWith("java/time/Clock$")) {
            return name.equals("<init>") ? Action.REFUSE : Action.COUNT;
        }
        if (owner.equals("java/awt/Color") || owner.startsWith("java/awt/geom/")
                || owner.startsWith("java/awt/image/DataBuffer") ||
                owner.equals("java/awt/image/Raster") || owner.equals("java/awt/image/WritableRaster")
                || owner.startsWith("java/io/") && Audited.throwable(owner)) return Action.PASS;
        if (owner.startsWith("java/net/http/HttpClient$") || owner.startsWith("java/net/http/HttpResponse")
                || owner.endsWith("Exception") && owner.startsWith("java/net/")) return Action.PASS;
        if (owner.startsWith("java/net/") || owner.startsWith("javax/net/") ||
                owner.startsWith("java/nio/channels/") || owner.startsWith("java/nio/file/") ||
                owner.startsWith("sun/nio/") || owner.startsWith("java/security/SecureRandom") ||
                owner.startsWith("java/util/random/") ||
                owner.equals("java/util/concurrent/ThreadLocalRandom") ||
                owner.startsWith("java/lang/Thread$Builder")) {
            return name.equals("<init>") ? Action.REFUSE : Action.COUNT;
        }
        if (owner.startsWith("java/time/") && liveClock(owner, name, type)) return Action.PASS;
        if (owner.startsWith("java/time/") && (name.equals("now") ||
                owner.equals("java/time/Clock") && (name.startsWith("system") ||
                        name.startsWith("tick") && !name.equals("tick")) ||
                owner.equals("java/time/ZoneId") && name.equals("systemDefault") ||
                owner.equals("java/time/InstantSource") && name.equals("system"))) return Action.COUNT;
        if (owner.equals("java/util/Arrays") && name.startsWith("parallel")) return Action.COUNT;
        if (owner.startsWith("java/util/stream/") && (name.equals("parallel") ||
                name.equals("concat") && streamConcatOwner(owner))) {
            return Action.MODEL;
        }
        // H6 ("File streams" in docs/hotspot/sandbox.md): these four constructors make
        // FileStreams' modelled streams (Rewrite swaps the class), except the one over a
        // FileDescriptor, which names a host file. A member on one runs only on a modelled
        // stream (Boundary's GUARD), whose overrides answer from the interpreter's model;
        // anything else counts, as before. getFD is final, so no stream can answer it. An output
        // stream over the process's own standard output or error is the exception: FileStreams
        // gives it the host console, and refuses any other descriptor.
        if (FileStreams.modelledClass(owner) != null) {
            if (name.equals("<init>")) {
                return type.startsWith("(Ljava/io/FileDescriptor;") && !owner.equals("java/io/FileOutputStream")
                        ? Action.REFUSE : Action.MODEL;
            }
            return switch (name) {
                case "getFD", "wait", "notify", "notifyAll" -> Action.COUNT;
                // Final on Object: a plain call, whose answer the rewrite maps to the JDK
                // class (`FileStreams.jdkClass`).
                case "getClass" -> Action.PASS;
                default -> Action.GUARD;
            };
        }
        if (owner.startsWith("java/util/zip/ZipFile") || owner.startsWith("java/util/jar/JarFile") ||
                owner.startsWith("java/io/RandomAccessFile") || owner.startsWith("java/io/ObjectInput") ||
                owner.startsWith("java/io/ObjectOutput") || owner.equals("java/io/FileDescriptor") ||
                name.equals("<init>") && (owner.equals("java/io/PrintWriter") ||
                        owner.equals("java/io/PrintStream")) && (type.startsWith("(Ljava/lang/String;") ||
                        type.startsWith("(Ljava/io/File;"))) {
            return name.equals("<init>") ? Action.REFUSE : Action.COUNT;
        }
        if (name.equals("parallelStream") && type.equals("()Ljava/util/stream/Stream;") &&
                owner.startsWith("java/util/")) return Action.MODEL;
        // H7 adversarial rounds: the parent's libraries (docs/hotspot/sandbox.md, "Game libraries").
        if (LibraryPolicy.library(owner)) return LibraryPolicy.action(owner, name, type);
        if (!jdk(owner) || Audited.passes(owner, name, type)) return Action.PASS;
        return name.equals("<init>") ? Action.REFUSE : Action.COUNT;
    }

    /**
     * Re-review 2 B3: a JDK loader's lookups by name. {@code loadClass}, and the protected
     * {@code findSystemClass} (the app loader, where Decaf's runtime is), {@code findLoadedClass}
     * and {@code findClass} a mod's own loader subclass can call on itself.
     */
    static boolean classLoaderLookup(String owner, String name) {
        return owner.endsWith("ClassLoader") && jdk(owner) && switch (name) {
            case "loadClass", "findSystemClass", "findLoadedClass", "findClass" -> true;
            default -> false;
        };
    }

    /**
     * What a loader has defined so far, and the settings later loads read. Decaf's loader and its
     * parent define other classes than Knot, and at other times ({@link RealLoads#loaderState}).
     */
    static boolean loaderState(String owner, String name) {
        return switch (owner) {
            case "java/lang/ClassLoader", "java/security/SecureClassLoader" -> switch (name) {
                case "getDefinedPackage", "getDefinedPackages", "getPackage", "getPackages",
                        "setPackageAssertionStatus", "setClassAssertionStatus", "clearAssertionStatus" -> true;
                default -> false;
            };
            case "java/lang/Package" -> name.equals("getPackage") || name.equals("getPackages");
            case "java/lang/Module" -> name.equals("getPackages");
            default -> false;
        };
    }

    /** The packages and classes every member of which is refused ({@link #other}). */
    static boolean refusedPackage(String owner) {
        return owner.startsWith("decaf/rt/") || owner.startsWith("jdk/internal/") ||
                owner.startsWith("sun/misc/") || owner.startsWith("java/lang/instrument/") ||
                owner.startsWith("java/lang/foreign/") || owner.startsWith("com/sun/tools/attach/") ||
                owner.startsWith("javax/management/") || owner.startsWith("javax/naming/") ||
                owner.startsWith("java/sql/DriverManager") || owner.startsWith("java/awt/Desktop") ||
                owner.startsWith("java/awt/Robot");
    }

    static boolean canGateMethods(String owner) {
        // H7 adversarial round: a mod class may inherit a counted library method.
        if (LibraryPolicy.library(owner)) return true;
        return jdk(owner) && (!Audited.purePackage(owner) || owner.equals("java/lang/SecurityManager") ||
                owner.startsWith("java/lang/invoke/") || owner.startsWith("java/lang/reflect/") ||
                owner.startsWith("java/lang/ref/Cleaner") || owner.startsWith("java/lang/management/") ||
                owner.startsWith("java/lang/instrument/") || owner.startsWith("java/lang/foreign/") ||
                owner.startsWith("java/lang/Thread") || owner.startsWith("java/lang/Process") ||
                owner.startsWith("java/lang/Class") || owner.startsWith("java/lang/Module") ||
                owner.startsWith("java/util/stream/") || owner.startsWith("java/util/concurrent/") ||
                owner.startsWith("java/util/logging/") || owner.startsWith("java/util/prefs/") ||
                owner.startsWith("java/util/zip/") || owner.startsWith("java/util/jar/") ||
                owner.startsWith("java/util/random/") || owner.startsWith("java/time/") ||
                named(owner) || Audited.throwable(owner));
    }

    // H7 adversarial round 2: JNA (com/sun/jna) is a game library, not the JDK (LibraryPolicy).
    static boolean jdk(String owner) {
        return owner.startsWith("java/") || owner.startsWith("javax/") || owner.startsWith("jdk/")
                || owner.startsWith("sun/") || owner.startsWith("com/sun/") && !owner.startsWith("com/sun/jna/")
                || owner.startsWith("org/xml/sax/") || owner.startsWith("org/w3c/dom/")
                || owner.startsWith("org/ietf/jgss/") || owner.startsWith("org/jcp/xml/dsig/")
                || owner.startsWith("netscape/javascript/");
    }

    /**
     * H7 adversarial round: an owner whose methods run as trusted code, never rewritten, so a
     * call {@link Boundary} selects there keeps the site's policy instead of running directly.
     */
    static boolean trusted(String owner) {
        return jdk(owner) || internal(owner) || LibraryPolicy.library(owner);
    }

    private static boolean stackTraceObservation(String name, String type) {
        return name.equals("getStackTrace") && type.equals("()[Ljava/lang/StackTraceElement;")
                || name.equals("printStackTrace")
                        && (type.equals("(Ljava/io/PrintStream;)V") || type.equals("(Ljava/io/PrintWriter;)V"));
    }

    static boolean internal(String owner) {
        return owner.startsWith("decaf/rt/") || owner.startsWith("jdk/internal/") || owner.startsWith("sun/misc/")
                || owner.equals(MIXIN_SERVICE) || owner.equals(KNOT_LOADER);
    }
}

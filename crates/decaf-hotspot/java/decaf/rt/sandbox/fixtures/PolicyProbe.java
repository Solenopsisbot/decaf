package decaf.rt.sandbox;

/** Check the member policy for cases whose public factory is itself blocked. */
public final class PolicyProbe {
    public static void check() {
        counted("java/beans/Expression", "getValue", "()Ljava/lang/Object;");
        counted("javax/xml/parsers/DocumentBuilder", "parse", "(Ljava/lang/String;)Lorg/w3c/dom/Document;");
        counted("java/util/prefs/Preferences", "flush", "()V");
        counted("jdk/jfr/Recording", "dump", "(Ljava/nio/file/Path;)V");
        counted("java/util/ServiceLoader", "loadInstalled", "(Ljava/lang/Class;)Ljava/util/ServiceLoader;");
        counted("java/util/ResourceBundle", "getBundle", "(Ljava/lang/String;)Ljava/util/ResourceBundle;");
        counted("java/util/stream/Gatherers", "mapConcurrent",
                "(ILjava/util/function/Function;)Ljava/util/stream/Gatherer;");
        counted("java/time/Year", "now", "()Ljava/time/Year;");
        counted("java/time/Clock", "tickMillis", "(Ljava/time/ZoneId;)Ljava/time/Clock;");
        counted("java/util/TimeZone", "setDefault", "(Ljava/util/TimeZone;)V");
        charsets();
        sha256();
        members();
        fabricLoadLate();
        clientGameCwd();
    }

    public static void discardedOperands(Class<?> probe) throws ReflectiveOperationException {
        for (String name : new String[] {"unknownTask", "unknownExecutor"}) {
            var field = probe.getField(name);
            Object value = decaf.rt.Placeholders.forCall(field.getType(), "sandboxprobe/Fixture", name,
                    "()" + field.getType().descriptorString());
            if (!decaf.rt.Placeholders.isPlaceholder(value)) throw new AssertionError(name);
            field.set(null, value);
        }
    }

    /**
     * {@code --fabric-client-game-cwd}: a direct read answers the virtual folder, loadLate or not.
     * Every other classification of the key stays the undeclared client's, and nothing survives
     * the next launch. Counted calls need the native host: {@code tests/mixin.rs} has those.
     */
    private static void clientGameCwd() {
        String key = "user.dir";
        String ambient = System.getProperty(key);
        ClassLoader loader = PolicyProbe.class.getClassLoader();
        try {
            for (String side : new String[] {"fabric-production-client", "fabric-play-client"}) {
                SystemProperties.reset();
                SystemProperties.useLaunchModel(side, true);
                for (String late : new String[] {null, "", "beta"}) {
                    SystemProperties.setFabricLoadLate(late);
                    Object one = SystemProperties.invoke(loader, "java/lang/System", "getProperty",
                            "(Ljava/lang/String;)Ljava/lang/String;", new Object[] {key});
                    Object two = SystemProperties.invoke(loader, "java/lang/System", "getProperty",
                            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                            new Object[] {key, "other"});
                    if (!"/horizon/game".equals(one) || !"/horizon/game".equals(two)
                            || !java.util.Objects.equals(ambient, System.getProperty(key))) {
                        throw new AssertionError(side + " user.dir " + one + " " + two);
                    }
                    if (!SystemProperties.isLaunchCounted(key) || !SystemProperties.isWriteProtected(key)
                            || SystemProperties.isStockFixed(key)
                            || !SystemProperties.isGameCwd()
                            || SystemProperties.canLibraryRead(loader, key)
                            || !SystemProperties.lookup(loader, key).isUnknown()
                            || SystemProperties.isClientGameCwd("file.encoding")
                            || !SystemProperties.isLaunchCounted("file.encoding")) {
                        throw new AssertionError(side + " user.dir classification");
                    }
                }
                // The next launch in this JVM did not declare it, with or without a reset.
                SystemProperties.useLaunchModel(side);
                if (SystemProperties.isClientGameCwd(key) || SystemProperties.isGameCwd()) {
                    throw new AssertionError(side + " kept user.dir");
                }
                SystemProperties.useLaunchModel(side, true);
                SystemProperties.reset();
                if (SystemProperties.isClientGameCwd(key) || !SystemProperties.isGameCwd()) {
                    throw new AssertionError("user.dir survived reset");
                }
            }
            for (String side : new String[] {"fabric-client", "fabric-server", "neoforge"}) {
                SystemProperties.reset();
                SystemProperties.useLaunchModel(side, true);
                if (SystemProperties.isClientGameCwd(key)) throw new AssertionError(side + " took user.dir");
                boolean expectCwd = "fabric-server".equals(side);
                if (SystemProperties.isGameCwd() != expectCwd) {
                    throw new AssertionError(side + " isGameCwd=" + SystemProperties.isGameCwd());
                }
            }
        } finally {
            SystemProperties.reset();
        }
    }

    private static void fabricLoadLate() {
        String key = "fabric.debug.loadLate";
        String ambient = System.getProperty(key);
        ClassLoader loader = PolicyProbe.class.getClassLoader();
        try {
            for (String side : new String[] {"fabric-server", "fabric-client"}) {
                SystemProperties.reset();
                SystemProperties.useLaunchModel(side);
                boolean server = side.equals("fabric-server");
                var before = SystemProperties.lookup(loader, key);
                if (!(server ? before.isUnset() : before.isUnknown())) {
                    throw new AssertionError(side + " default " + before);
                }
                String raw = server ? "beta, alpha,,beta," : "";
                SystemProperties.setFabricLoadLate(raw);
                if (!raw.equals(SystemProperties.lookup(loader, key).value())
                        || !SystemProperties.isWriteProtected(key)
                        || SystemProperties.canLibraryRead(loader, key)
                        || SystemProperties.isStockUnset(key)
                        || !SystemProperties.lookup(loader, "fabric.debug.other").equals(before)) {
                    throw new AssertionError(side + " loadLate classification");
                }
                Object direct = SystemProperties.invoke(loader, "java/lang/System", "getProperty",
                        "(Ljava/lang/String;)Ljava/lang/String;", new Object[] {key});
                // PolicyProbe runs before the native host is installed. Supply empty mod seeds.
                var state = new SystemProperties.State(loader);
                var table = new SystemProperties.OverlayProperties(state, state.intrinsicSnapshot, new String[0]);
                state.properties = table;
                if (!raw.equals(direct) || !raw.equals(table.getProperty(key))
                        || !raw.equals(SystemProperties.lookup(loader, key).value())
                        || !java.util.Objects.equals(ambient, System.getProperty(key))) {
                    throw new AssertionError(side + " loadLate property");
                }
            }
        } finally {
            SystemProperties.reset();
        }
        if (!SystemProperties.lookup(loader, key).isUnset()) {
            throw new AssertionError("loadLate survived reset");
        }
    }

    /** The cache file name is SHA-256; the implementation must match the JDK's for every length. */
    private static void sha256() {
        int[] lengths = {0, 1, 3, 55, 56, 57, 63, 64, 65, 119, 120, 127, 128, 1000, 100_000};
        var random = new java.util.Random(0x5eed);
        for (int length : lengths) {
            byte[] bytes = new byte[length];
            random.nextBytes(bytes);
            String expected;
            try {
                expected = java.util.HexFormat.of().formatHex(
                        java.security.MessageDigest.getInstance("SHA-256").digest(bytes));
            } catch (java.security.NoSuchAlgorithmException impossible) {
                throw new AssertionError(impossible);
            }
            String actual = Sha256.hex(bytes);
            if (!actual.equals(expected)) {
                throw new AssertionError("sha256(" + length + "): " + actual + " != " + expected);
            }
        }
        if (!Sha256.hex("decaf.rt.sandbox").equals(Sha256.hex(
                "decaf.rt.sandbox".getBytes(java.nio.charset.StandardCharsets.UTF_8)))) {
            throw new AssertionError("sha256(String) disagrees with sha256(UTF-8 bytes)");
        }
    }

    /** The tables a cold JVM used to build: every entry still classifies the same way. */
    private static void members() {
        for (String name : new String[] {"exists", "isFile", "isDirectory", "length", "mkdir", "mkdirs",
                "createNewFile", "delete", "getAbsolutePath", "getCanonicalPath"}) {
            if (Policy.direct("java/io/File", name, "()Z") != Policy.Action.MODEL) {
                throw new AssertionError("java/io/File#" + name);
            }
        }
        for (String name : new String[] {"exists", "notExists", "isReadable", "isDirectory",
                "isRegularFile", "isSymbolicLink", "isExecutable", "readString", "readAllBytes",
                "readAllLines", "newBufferedReader", "newBufferedWriter", "list", "writeString",
                "write", "createFile", "createDirectory", "createDirectories", "delete",
                "deleteIfExists"}) {
            if (Policy.direct("java/nio/file/Files", name, "()Z") != Policy.Action.MODEL) {
                throw new AssertionError("java/nio/file/Files#" + name);
            }
        }
        // `Models` answers `readAttributes` only for a known missing file. It must not join the
        // members whose every call goes to the file model, which has no times or file keys.
        if (Policy.direct("java/nio/file/Files", "readAttributes",
                "(Ljava/nio/file/Path;Ljava/lang/Class;[Ljava/nio/file/LinkOption;)Ljava/nio/file/attribute/BasicFileAttributes;")
                != Policy.Action.MODEL || Policy.nioModel("readAttributes")) {
            throw new AssertionError("java/nio/file/Files#readAttributes");
        }
        for (String name : new String[] {"of", "equals", "hashCode", "toString", "normalize",
                "getFileName", "getParent", "getRoot", "getName", "getNameCount", "subpath", "resolve",
                "resolveSibling", "relativize", "startsWith", "endsWith", "compareTo", "isAbsolute",
                "iterator", "spliterator", "forEach", "toFile"}) {
            if (Policy.direct("java/nio/file/Path", name, "()Z") != Policy.Action.PASS) {
                throw new AssertionError("java/nio/file/Path#" + name);
            }
        }
        String time = "java/nio/file/attribute/FileTime";
        for (String name : new String[] {"fromMillis", "from", "to", "toMillis", "toInstant",
                "compareTo", "equals", "hashCode", "toString"}) {
            if (Policy.direct(time, name, "()Z") != Policy.Action.PASS) {
                throw new AssertionError(time + "#" + name);
            }
        }
        // Reading or setting a file's times stays where it was.
        counted("java/nio/file/attribute/BasicFileAttributes", "lastModifiedTime",
                "()Ljava/nio/file/attribute/FileTime;");
        counted("java/nio/file/attribute/BasicFileAttributeView", "setTimes",
                "(Ljava/nio/file/attribute/FileTime;Ljava/nio/file/attribute/FileTime;"
                        + "Ljava/nio/file/attribute/FileTime;)V");
        for (String name : new String[] {"toString", "toExternalForm", "getProtocol", "getHost",
                "getPort", "getDefaultPort", "getPath", "getFile", "getRef", "getQuery", "getAuthority",
                "getUserInfo", "toURI"}) {
            if (Policy.direct("java/net/URL", name, "()Z") != Policy.Action.PASS) {
                throw new AssertionError("java/net/URL#" + name);
            }
        }
        for (String owner : new String[] {"java/lang/Object", "java/lang/System", "java/lang/Runtime",
                "java/lang/IO", "java/lang/Boolean", "java/lang/Integer", "java/lang/Long",
                "java/lang/Math", "java/lang/StrictMath", "java/util/Arrays", "java/util/Collections",
                "java/util/Collection", "java/util/List", "java/util/Set", "java/util/Random",
                "java/util/Timer", "java/util/TimerTask", "java/util/Date", "java/util/Locale",
                "java/util/Calendar", "java/util/GregorianCalendar", "java/util/TimeZone",
                "java/util/UUID", "java/util/Formatter", "java/util/Properties",
                "java/util/SplittableRandom", "java/util/Scanner", "java/util/ServiceLoader",
                "java/util/ResourceBundle", "java/text/NumberFormat", "java/util/stream/Stream"}) {
            if (!Policy.canGateMethods(owner)) throw new AssertionError("canGateMethods " + owner);
        }
        for (String control : new String[] {"java/io/InputStream", "java/io/OutputStream",
                "java/io/Reader", "java/io/Writer", "java/io/ByteArrayInputStream",
                "java/io/ByteArrayOutputStream", "java/io/StringReader", "java/io/StringWriter",
                "java/io/PushbackInputStream",
                "java/io/BufferedReader", "java/io/BufferedWriter", "java/io/PrintStream",
                "java/io/PrintWriter", "java/nio/Buffer", "java/nio/ByteBuffer", "java/nio/CharBuffer",
                "java/nio/ByteOrder"}) {
            if (!Audited.passes(control, "read", "()I")) throw new AssertionError("passes " + control);
        }
    }

    /**
     * hotspot-compat: the charset allow-list passes exactly the members it names; the provider
     * reads and every other member still count, and defaultCharset is still modelled.
     */
    private static void charsets() {
        String cs = "java/nio/charset/Charset", enc = "java/nio/charset/CharsetEncoder",
                dec = "java/nio/charset/CharsetDecoder";
        // Pre-existing name-only answers.
        for (String name : new String[] {"name", "toString", "aliases", "isRegistered"}) {
            if (Policy.direct(cs, name, "()Ljava/lang/String;") != Policy.Action.PASS) {
                throw new AssertionError(cs + "#" + name);
            }
        }
        // hotspot-compat: the allow-list is keyed on the real JDK 25 descriptors.
        String[][] passes = {
                {cs, "displayName", "()Ljava/lang/String;"},
                {cs, "displayName", "(Ljava/util/Locale;)Ljava/lang/String;"},
                {cs, "newEncoder", "()Ljava/nio/charset/CharsetEncoder;"},
                {cs, "newDecoder", "()Ljava/nio/charset/CharsetDecoder;"},
                {cs, "canEncode", "()Z"},
                {cs, "contains", "(Ljava/nio/charset/Charset;)Z"},
                {enc, "canEncode", "(C)Z"},
                {enc, "canEncode", "(Ljava/lang/CharSequence;)Z"},
                {enc, "isLegalReplacement", "([B)Z"},
                {enc, "malformedInputAction", "()Ljava/nio/charset/CodingErrorAction;"},
                {enc, "unmappableCharacterAction", "()Ljava/nio/charset/CodingErrorAction;"},
                {dec, "malformedInputAction", "()Ljava/nio/charset/CodingErrorAction;"},
                {dec, "unmappableCharacterAction", "()Ljava/nio/charset/CodingErrorAction;"},
                {dec, "isAutoDetecting", "()Z"},
                {dec, "isCharsetDetected", "()Z"},
                {dec, "detectedCharset", "()Ljava/nio/charset/Charset;"}};
        for (String[] member : passes) {
            if (Policy.direct(member[0], member[1], member[2]) != Policy.Action.PASS) {
                throw new AssertionError(member[0] + "#" + member[1] + member[2]);
            }
            // The same name with another descriptor, or on the other coder, is not listed.
            counted(member[0], member[1], "()V");
        }
        counted(enc, "isAutoDetecting", "()Z");
        counted(enc, "detectedCharset", "()Ljava/nio/charset/Charset;");
        counted(dec, "canEncode", "(C)Z");
        counted(cs, "canEncode", "(C)Z");
        if (Policy.direct(cs, "forName", "(Ljava/lang/String;)Ljava/nio/charset/Charset;") != Policy.Action.GUARD) {
            throw new AssertionError(cs + "#forName(String)");
        }
        if (Policy.direct(cs, "forName", "(Ljava/lang/String;Ljava/nio/charset/Charset;)Ljava/nio/charset/Charset;")
                != Policy.Action.GUARD) {
            throw new AssertionError(cs + "#forName(String, Charset)");
        }
        counted(cs, "isSupported", "(Ljava/lang/String;)Z");
        counted(cs, "availableCharsets", "()Ljava/util/SortedMap;");
        counted(cs, "encode", "(Ljava/lang/String;)Ljava/nio/ByteBuffer;");
        // realpack-r14: the CharBuffer overload is guarded on the receiver (Boundary).
        if (Policy.direct(cs, "encode", "(Ljava/nio/CharBuffer;)Ljava/nio/ByteBuffer;") != Policy.Action.GUARD) {
            throw new AssertionError(cs + "#encode(CharBuffer)");
        }
        counted(cs, "decode", "(Ljava/nio/ByteBuffer;)Ljava/nio/CharBuffer;");
        counted(cs, "compareTo", "(Ljava/nio/charset/Charset;)I");
        for (String name : new String[] {"charset", "replacement", "replaceWith", "onMalformedInput",
                "onUnmappableCharacter", "averageBytesPerChar", "maxBytesPerChar", "encode", "flush",
                "reset"}) {
            counted(enc, name, "()V");
        }
        for (String name : new String[] {"charset", "replacement", "replaceWith", "onMalformedInput",
                "onUnmappableCharacter", "averageCharsPerByte", "maxCharsPerByte", "decode", "flush",
                "reset"}) {
            counted(dec, name, "()V");
        }
        counted("java/nio/charset/CoderResult", "throwException", "()V");
        if (Policy.direct(cs, "defaultCharset", "()Ljava/nio/charset/Charset;") != Policy.Action.MODEL) {
            throw new AssertionError(cs + "#defaultCharset");
        }
        if (Policy.direct("java/lang/reflect/Proxy", "getInvocationHandler",
                "(Ljava/lang/Object;)Ljava/lang/reflect/InvocationHandler;") != Policy.Action.GUARD) {
            throw new AssertionError("Proxy#getInvocationHandler");
        }
        if (Policy.direct("java/lang/Runtime", "maxMemory", "()J") != Policy.Action.MODEL
                || Policy.direct("java/lang/Runtime", "freeMemory", "()J") != Policy.Action.MODEL
                || Policy.direct("java/lang/Runtime", "totalMemory", "()J") != Policy.Action.MODEL) {
            throw new AssertionError("Runtime#maxMemory/freeMemory/totalMemory");
        }
        counted("java/lang/management/ManagementFactory", "getMemoryMXBean", "()Ljava/lang/management/MemoryMXBean;");
        counted("java/lang/management/MemoryMXBean", "getHeapMemoryUsage", "()Ljava/lang/management/MemoryUsage;");
        counted("java/lang/management/OperatingSystemMXBean", "getAvailableProcessors", "()I");
        counted("com/sun/management/OperatingSystemMXBean", "getTotalMemorySize", "()J");
    }

    private static void counted(String owner, String name, String desc) {
        if (Policy.direct(owner, name, desc) != Policy.Action.COUNT) {
            throw new AssertionError(owner + "#" + name + desc);
        }
    }
}

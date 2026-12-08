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
        charsets();
        sha256();
        members();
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
        for (String name : new String[] {"of", "equals", "hashCode", "toString", "normalize",
                "getFileName", "getParent", "getRoot", "getName", "getNameCount", "subpath", "resolve",
                "resolveSibling", "relativize", "startsWith", "endsWith", "compareTo", "isAbsolute",
                "iterator", "spliterator", "forEach", "toFile"}) {
            if (Policy.direct("java/nio/file/Path", name, "()Z") != Policy.Action.PASS) {
                throw new AssertionError("java/nio/file/Path#" + name);
            }
        }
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
        String[][] passes = {{cs, "name"}, {cs, "toString"}, {cs, "aliases"}, {cs, "isRegistered"},
                {cs, "displayName"}, {cs, "newEncoder"}, {cs, "newDecoder"}, {cs, "canEncode"},
                {cs, "contains"}, {enc, "canEncode"}, {enc, "isLegalReplacement"},
                {enc, "malformedInputAction"}, {enc, "unmappableCharacterAction"},
                {dec, "malformedInputAction"}, {dec, "unmappableCharacterAction"},
                {dec, "isAutoDetecting"}, {dec, "isCharsetDetected"}, {dec, "detectedCharset"}};
        for (String[] member : passes) {
            if (Policy.direct(member[0], member[1], "()V") != Policy.Action.PASS) {
                throw new AssertionError(member[0] + "#" + member[1]);
            }
        }
        counted(cs, "forName", "(Ljava/lang/String;)Ljava/nio/charset/Charset;");
        counted(cs, "forName", "(Ljava/lang/String;Ljava/nio/charset/Charset;)Ljava/nio/charset/Charset;");
        counted(cs, "isSupported", "(Ljava/lang/String;)Z");
        counted(cs, "availableCharsets", "()Ljava/util/SortedMap;");
        counted(cs, "encode", "(Ljava/lang/String;)Ljava/nio/ByteBuffer;");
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
    }

    private static void counted(String owner, String name, String desc) {
        if (Policy.direct(owner, name, desc) != Policy.Action.COUNT) {
            throw new AssertionError(owner + "#" + name + desc);
        }
    }
}

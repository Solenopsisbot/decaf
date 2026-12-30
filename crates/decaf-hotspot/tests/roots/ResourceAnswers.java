package probe;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.util.ArrayList;
import java.util.List;

/**
 * What a mod's resource requests answer, as Knot answers them: seen in a run of Fabric Loader
 * 0.20.1 with the 26.3 server. {@link #run} holds the requests Decaf answers itself, which count
 * nothing; {@link #counted} the ones it cannot answer.
 */
public final class ResourceAnswers {
    private static void check(boolean value, String what) {
        if (!value) throw new AssertionError(what);
    }

    private static final String JAR_STREAM = "sun.net.www.protocol.jar.JarURLConnection$JarURLInputStream";

    private static byte[] read(InputStream in) throws IOException {
        try (in) {
            return in.readAllBytes();
        }
    }

    private static List<String> list(java.util.Enumeration<URL> urls) {
        var out = new ArrayList<String>();
        while (urls.hasMoreElements()) out.add(urls.nextElement().toString());
        return out;
    }

    private static String text(InputStream in) throws IOException {
        return new String(read(in), java.nio.charset.StandardCharsets.UTF_8);
    }

    private interface Read {
        void run() throws Exception;
    }

    private static String thrown(Class<? extends Exception> type, Read read) throws Exception {
        try {
            read.run();
        } catch (Exception e) {
            check(e.getClass() == type, "threw " + e);
            return String.valueOf(e.getMessage());
        }
        throw new AssertionError("no " + type.getSimpleName());
    }

    /**
     * A JDK resource outside every module's packages: the application class loader asks each
     * module for it.
     */
    private static void jdkOutsidePackages(String name, String url) throws Exception {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        check(url.equals(String.valueOf(loader.getResource(name))), name + " " + loader.getResource(name));
        check(list(loader.getResources(name)).equals(List.of(url)), name + " copies " + list(loader.getResources(name)));
        check(url.equals(String.valueOf(ClassLoader.getSystemResource(name))), "system " + name);
        check(list(ClassLoader.getSystemResources(name)).equals(List.of(url)), "system copies " + name);
        check(url.equals(String.valueOf(ResourceAnswers.class.getResource("/" + name))), "class " + name);
        check(read(loader.getResourceAsStream(name)).length > 0, "stream " + name);
        check(read(ClassLoader.getSystemResourceAsStream(name)).length > 0, "system stream " + name);
    }

    /**
     * A name a mod and the JDK both have: Knot's own class path comes first, ahead of the
     * application class loader, and its list holds only its own copies (a real Fabric Loader
     * 0.20.1 run with the pinned 26.3 server jar, Temurin 25.0.4.1+1).
     */
    private static void modAndJdk() throws Exception {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        String name = "java/awt/doc-files/Checkbox-1.gif";
        String url = loader.getResource(name).toString();
        check(url.startsWith("jar:file:/horizon/game/") && url.endsWith("!/" + name), url);
        check(text(loader.getResourceAsStream(name)).equals("mod copy"), "mod's bytes");
        check(list(loader.getResources(name)).equals(List.of(url)), "only Knot's copies");
        String jdk = "jrt:/java.desktop/" + name;
        check(jdk.equals(String.valueOf(ClassLoader.getSystemResource(name))), "system");
        check(list(ClassLoader.getSystemResources(name)).equals(List.of(jdk)), "system copies");
        // A module the platform loader does not have: Knot's parent is the application loader.
        String javac = "com/sun/tools/javac/Main.class";
        check(("jrt:/jdk.compiler/" + javac).equals(String.valueOf(loader.getResource(javac))), "javac");
    }

    /** A mod's file that is not a class: Knot's own jar stream, member for member. */
    private static void plainStream() throws Exception {
        InputStream in = ResourceAnswers.class.getClassLoader().getResourceAsStream("probe/data.txt");
        check(in.getClass().getName().equals(JAR_STREAM) && !in.markSupported(), "plain stream " + in.getClass());
        in.mark(16);
        check(in.available() == 6 && in.read() == 'p' && in.available() == 5, "available");
        check("mark/reset not supported".equals(thrown(IOException.class, in::reset)), "reset");
        check(text(in).equals("robed"), "rest");
        check("Stream closed".equals(thrown(IOException.class, in::read)), "read after close");
        check(in.available() == 0, "available at the end");
    }

    /** A root file's stream, part read, copied to a missing file: what is left is copied. */
    private static void copy() throws Exception {
        var path = java.nio.file.Path.of("config", "copied.json");
        InputStream in = ResourceAnswers.class.getResourceAsStream("/copy.json");
        check(in.getClass().getName().equals(JAR_STREAM), "copy stream " + in.getClass());
        check(in.read() == '{', "first byte");
        long copied = java.nio.file.Files.copy(in, path);
        check(copied == 7 && in.available() == 0 && in.read() == -1, "copied " + copied);
        check("\"a\": 1}".equals(java.nio.file.Files.readString(path)), "file " + java.nio.file.Files.readString(path));
    }

    /** {@code Class.resolveName}'s own exception, and the loader's check of its argument. */
    private static void nullNames() throws Exception {
        String message = "Cannot invoke \"String.startsWith(String)\" because \"name\" is null";
        for (Class<?> type : new Class<?>[] {ResourceAnswers.class, String.class, int[].class}) {
            check(message.equals(thrown(NullPointerException.class, () -> type.getResource(null))), "" + type);
            check(message.equals(thrown(NullPointerException.class, () -> type.getResourceAsStream(null))), "" + type);
        }
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        check("null".equals(thrown(NullPointerException.class, () -> loader.getResource(null))), "loader");
        check("null".equals(thrown(NullPointerException.class, () -> loader.getResourceAsStream(null))), "loader stream");
        check("null".equals(thrown(NullPointerException.class, () -> ClassLoader.getSystemResource(null))), "system");
    }

    /**
     * The mods, nested ones too, in the order of their ids, with Loader's nested MixinExtras at
     * the place of its own: seen in runs of Fabric Loader 0.20.1.
     */
    private static void order() throws Exception {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        // `a_nested` is nested in the last mod and sorts before every other.
        check(text(loader.getResourceAsStream("order.txt")).equals("a_nested"), "nested first");
        var copies = list(loader.getResources("order.txt"));
        check(copies.size() == 2 && copies.get(0).contains("processedMods/a_nested-")
                && copies.get(1).contains("aaa_other"), "" + copies);
        // `resources_nested` sorts before its parent `zzz_probe`, after `mixinextras`.
        check(text(loader.getResourceAsStream("sibling.txt")).equals("resources_nested"), "nested before parent");
        // Both sort before `mixinextras`, so theirs is the copy Knot opens.
        check(text(loader.getResourceAsStream("fabric.mod.json")).contains("\"a_nested\""), "first fabric.mod.json");
        check(loader.getResource("fabric.mod.json").toString().contains("processedMods/a_nested-"), "its URL");
    }

    /** A class file in a mod's jar, by every route: the JDK's own jar stream over that entry. */
    private static void mod(String name, String jar) throws Exception {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        var in = loader.getResourceAsStream(name);
        check(in.getClass().getName().equals(JAR_STREAM) && !in.markSupported(), name + " stream " + in.getClass());
        int length = in.available();
        byte[] bytes = read(in);
        check(bytes.length == length && bytes[0] == (byte) 0xCA && bytes[1] == (byte) 0xFE, name + " bytes " + length);
        try {
            in.read();
            throw new AssertionError(name + " read after close");
        } catch (IOException closed) {
            check("Stream closed".equals(closed.getMessage()), closed.toString());
        }
        String url = loader.getResource(name).toString();
        check(url.startsWith("jar:file:/horizon/game/") && url.contains(jar) && url.endsWith("!/" + name), url);
        check(list(loader.getResources(name)).get(0).equals(url), name + " first copy");
        check(read(ResourceAnswers.class.getResourceAsStream("/" + name)).length == length, name + " class stream");
        check(ResourceAnswers.class.getResource("/" + name).toString().equals(url), name + " class URL");
    }

    private static void absent(String name) throws Exception {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        check(loader.getResource(name) == null, "getResource " + name);
        check(loader.getResourceAsStream(name) == null, "getResourceAsStream " + name);
        check(!loader.getResources(name).hasMoreElements(), "getResources " + name);
    }

    public static void run() throws Throwable {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        mod("probe/ResourceAnswers.class", "zzz_probe");
        mod("other/Other.class", "aaa_other");
        mod("nested/Nested.class", "processedMods/resources_nested-");
        // Two jars: Knot lists both and opens the first.
        mod("dup/Dup.class", "aaa_other");
        var both = list(loader.getResources("dup/Dup.class"));
        check(both.size() == 2 && both.get(0).contains("aaa_other") && both.get(1).contains("zzz_probe"), "" + both);
        // The first copy is the other mod's: it says so in its bytes.
        check(new String(read(loader.getResourceAsStream("dup/Dup.class")), java.nio.charset.StandardCharsets.ISO_8859_1)
                .contains("first copy"), "dup bytes");

        // A directory entry: an empty stream and its URL.
        check(read(loader.getResourceAsStream("probe/")).length == 0, "directory stream");
        check(loader.getResource("probe/").toString().endsWith("!/probe/"), "" + loader.getResource("probe/"));
        check(list(loader.getResources("probe/")).size() == 1, "directory copies");

        // The JDK's classes, as the application class loader has them.
        String string = "java/lang/String.class";
        byte[] jdk = read(ClassLoader.getSystemResourceAsStream(string));
        check(jdk.length > 1000, "jdk");
        URL url = loader.getResource(string);
        check("jrt:/java.base/java/lang/String.class".equals(url.toString()), "" + url);
        // Two lookups are two URL objects. URL#equals itself is a counted call.
        check(url.toString().equals(loader.getResource(string).toString()) && url != loader.getResource(string), "jrt identity");
        check(list(loader.getResources(string)).equals(List.of(url.toString())), "jrt copies");
        for (InputStream in : new InputStream[] {loader.getResourceAsStream(string),
                ClassLoader.getSystemResourceAsStream(string), String.class.getResourceAsStream("String.class"),
                ResourceAnswers.class.getResourceAsStream("/" + string)}) {
            check(in.getClass() == java.io.ByteArrayInputStream.class, "jdk stream " + in.getClass());
            check(read(in).length == jdk.length, "jdk bytes");
        }
        check(url.toString().equals(String.class.getResource("String.class").toString()), "class of a named module");
        check(loader.getResource("jdk/internal/misc/Unsafe.class") != null, "internal package");

        // Nothing on the reference launch's class path has these.
        for (String name : new String[] {"no/such/Missing.class", "java/lang/Missing.class", "optifine/Installer.class",
                "net/minecraft/Missing.class", "java/lang", "java/lang/", "", "/probe/ResourceAnswers.class",
                "/java/lang/String.class", "probe/../probe/ResourceAnswers.class", "probe//ResourceAnswers.class",
                "./probe/ResourceAnswers.class", "probe/ResourceAnswers.class/", "probe/absent.json"}) {
            absent(name);
        }
        check(ResourceAnswers.class.getResource("Missing.class") == null, "relative");
        check(ResourceAnswers.class.getResourceAsStream("../java/lang/String.class") == null, "relative ..");
        // The application class loader sees no mod.
        check(ClassLoader.getSystemResource("probe/ResourceAnswers.class") == null, "system URL");
        check(ClassLoader.getSystemResourceAsStream("probe/ResourceAnswers.class") == null, "system stream");
        check(!ClassLoader.getSystemResources("probe/ResourceAnswers.class").hasMoreElements(), "system copies");

        // A relative name of a class is resolved against its package.
        check(read(ResourceAnswers.class.getResourceAsStream("data.txt")).length == 6, "relative resource");

        jdkOutsidePackages("META-INF/services/java.nio.file.spi.FileSystemProvider",
                "jrt:/java.base/META-INF/services/java.nio.file.spi.FileSystemProvider");
        jdkOutsidePackages("java/awt/doc-files/Button-1.gif", "jrt:/java.desktop/java/awt/doc-files/Button-1.gif");
        modAndJdk();
        // A class of a named module asks its own module only, and keeps its packages to itself.
        check(String.class.getResource("/java/awt/doc-files/Button-1.gif") == null, "another module");
        check(String.class.getResource("uniName.dat") == null, "encapsulated");
        plainStream();
        nullNames();
        order();
        copy();
    }

    /** A client's answers: the JDK's and its own, and null for a name no jar has. */
    public static void client() throws Throwable {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        check(text(loader.getResourceAsStream("fabric.mod.json")).contains("\"aaa_client\""), "own metadata");
        check("jrt:/java.desktop/java/awt/doc-files/Button-1.gif"
                .equals(String.valueOf(loader.getResource("java/awt/doc-files/Button-1.gif"))), "jdk");
        check(loader.getResource("no/such/Missing.class") == null, "absent");
    }

    /** A launch with no mod before {@code mixinextras}: its own copy of a name it shares is not first. */
    public static void late() throws Throwable {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        check(text(loader.getResourceAsStream("late.txt")).equals("late"), "own file");
        check(loader.getResource("com/llamalad7/mixinextras/Missing.class") == null, "absent from MixinExtras");
    }

    /**
     * With the server jar of the pinned launch: a library's file is that library's, and a name
     * no jar of the launch has is absent. Seen in a real Fabric Loader 0.20.1 run with that jar.
     */
    public static void serverJar() throws Exception {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        String name = "oshi/SystemInfo.class";
        String url = "jar:file:/horizon/game/libraries/com/github/oshi/oshi-core/6.9.0/"
                + "oshi-core-6.9.0.jar!/" + name;
        check(url.equals(String.valueOf(loader.getResource(name))), "library " + loader.getResource(name));
        check(read(loader.getResourceAsStream(name)).length == 3810, "library bytes");
        absent("no/such/Missing.class");
        check(ClassLoader.getSystemResource(name) == null, "the server's application loader");
    }

    /** A closed stream's copy throws in Java, so it is not made: counted. */
    public static void closedCopy() throws Exception {
        InputStream in = ResourceAnswers.class.getResourceAsStream("/copy.json");
        in.close();
        java.nio.file.Files.copy(in, java.nio.file.Path.of("config", "closed.json"));
    }

    /**
     * One request Decaf cannot answer, and a use of what it got. A refusal cannot be caught, so
     * each is an entrypoint of its own.
     */
    public static void counted(String route) throws Exception {
        ClassLoader loader = ResourceAnswers.class.getClassLoader();
        String main = "net/minecraft/server/Main.class";
        Object answered = switch (route) {
            // The game jar has it, and Decaf does not: never null, and a use of it refuses.
            case "gameStream" -> loader.getResourceAsStream(main).read();
            case "gameCopies" -> loader.getResources(main).hasMoreElements();
            case "gameUrl" -> loader.getResource(main);
            case "gameFile" -> ResourceAnswers.class.getResource("/version.json");
            // The stream of copies is not modeled, even over a mod's own file.
            case "allCopies" -> loader.resources("dup/Dup.class").count();
            // A library's names, which Decaf keeps by directory.
            case "lateStream" -> loader.getResourceAsStream("com/google/common/base/Strings.class");
            case "lateUrl" -> loader.getResource("com/google/common/base/Strings.class");
            // Gson is before the mods: a mod's own copy does not answer.
            case "shaded" -> loader.getResourceAsStream("com/google/gson/Shaded.class");
            case "manifest" -> loader.getResource("META-INF/MANIFEST.MF");
            // A mod and a logging jar have it: real Knot answers the logging jar's, and lists
            // the mod's between the libraries'.
            case "loggingUrl" -> loader.getResource("META-INF/LICENSE");
            case "loggingStream" -> loader.getResourceAsStream("META-INF/LICENSE").read();
            case "loggingCopies" -> loader.getResources("META-INF/LICENSE").hasMoreElements();
            // The launcher's jars and another loader.
            case "loaderClass" -> loader.getResource("net/fabricmc/loader/api/FabricLoader.class");
            case "asm" -> ClassLoader.getSystemResourceAsStream("org/objectweb/asm/ClassReader.class");
            case "loaderReceiver" ->
                    net.fabricmc.loader.api.FabricLoader.class.getResource("/probe/data.txt");
            // MixinExtras alone has it: a mod of the launch, never null.
            case "extrasOwn" -> loader.getResourceAsStream("LICENSE_MixinExtras").read();
            // With no mod before it, MixinExtras's copy is the one Knot opens, not the mod's own.
            case "lateJson" -> loader.getResourceAsStream("fabric.mod.json").read();
            case "lateClassJson" -> ResourceAnswers.class.getResourceAsStream("/fabric.mod.json").read();
            case "lateDir" -> loader.getResource("com/llamalad7/mixinextras/");
            case "lateCopies" -> loader.getResources("fabric.mod.json").hasMoreElements();
            // Another game's class path: what comes before the mods is not known.
            // The mod's own entry is served; what else the launch holds is not known.
            case "otherGame" -> {
                if (loader.getResource("probe/data.txt") == null) throw new AssertionError("own entry");
                yield loader.getResource("probe/absent.txt");
            }
            // A client's game jar may have it.
            // `zzz_a` links `zzz_b`: which copy `URLClassPath` reaches first is not kept.
            case "linkedCopy" -> loader.getResourceAsStream("shared.txt").read();
            case "linkedCopies" -> loader.getResources("shared.txt").hasMoreElements();
            // Another Mixin: nothing is proven absent.
            case "unprovenUrl" -> loader.getResource("no/such/Missing.class");
            case "unprovenCopies" -> loader.getResources("probe/data.txt").hasMoreElements();
            // `-Xbootclasspath/a:` makes the JDK/parent unproven, so names no mod holds count.
            case "bootCpUrl" -> loader.getResource("no/such/Missing.class");
            case "bootCpCopies" -> loader.getResources("no/such/Missing.class").hasMoreElements();
            case "bootCpSystemUrl" -> ClassLoader.getSystemResource("no/such/Missing.class");
            case "bootCpSystemCopies" ->
                    ClassLoader.getSystemResources("no/such/Missing.class").hasMoreElements();
            case "bootCpNamedModule" -> String.class.getResource("String.class");
            case "clientService" ->
                    loader.getResourceAsStream("META-INF/services/java.nio.file.spi.FileSystemProvider").read();
            case "clientCopies" -> loader.getResources("fabric.mod.json").hasMoreElements();
            // A client's application class loader has its libraries and its game jar (real
            // `KnotClient` with both on `-cp`): never null or empty there.
            case "clientSystemUrl" -> ClassLoader.getSystemResource("com/google/gson/Gson.class");
            case "clientSystemStream" -> ClassLoader.getSystemResourceAsStream("version.json").read();
            case "clientSystemCopies" ->
                    ClassLoader.getSystemResources("org/apache/commons/lang3/StringUtils.class").hasMoreElements();
            default -> route;
        };
        throw new AssertionError(route + " went on with " + answered);
    }
}

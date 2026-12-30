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
            // The launcher's jars and another loader.
            case "loaderClass" -> loader.getResource("net/fabricmc/loader/api/FabricLoader.class");
            case "asm" -> ClassLoader.getSystemResourceAsStream("org/objectweb/asm/ClassReader.class");
            case "loaderReceiver" ->
                    net.fabricmc.loader.api.FabricLoader.class.getResource("/probe/data.txt");
            default -> route;
        };
        throw new AssertionError(route + " went on with " + answered);
    }
}

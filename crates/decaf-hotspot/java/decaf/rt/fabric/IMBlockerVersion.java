package decaf.rt.fabric;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.sandbox.AsyncFiles;
import decaf.rt.sandbox.Boundary;
import decaf.rt.sandbox.ClassInputs;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.net.URL;
import java.util.Map;
import java.util.function.Consumer;
import java.util.function.Predicate;
import java.util.zip.ZipInputStream;

/** IMBlocker 7.3.4's private, counted client protocol read. No global resource or Gson permission. */
public final class IMBlockerVersion {
    static final String UTIL = "io/github/reserveword/imblocker/common/MinecraftClientUtil";
    static final String DIGEST = "f9c3ec852228ecfc967d000fe3d075519b2c5ea8cb41d0c2f82eaca12615440e";
    /** The config plugin whose static initializer reads the protocol. */
    public static final String PLUGIN = "io.github.reserveword.imblocker.common.IMBlockerMixinPlugin";
    /**
     * The game classes that read loads on Fabric before any config is prepared: the first is never
     * initialized, the second only makes its own Gson. A Mixin on either would find it loaded.
     */
    public static final java.util.Set<String> EARLY =
            java.util.Set.of("net.minecraft.DetectedVersion", "net.minecraft.util.GsonHelper");
    private static final String DETECTED = "net/minecraft/DetectedVersion";
    private static final String HELPER = "net/minecraft/util/GsonHelper";
    private static final String RESOURCE = "version.json";
    private static final ClassDesc MODEL = ClassDesc.of("decaf.rt.fabric.IMBlockerVersion");
    private static final ClassDesc GSON = ClassDesc.of("decaf.rt.mixin.impl.IMBlockerGson");
    private final byte[] game;
    // The verified utility has exactly one call site per operation, all in its initializer.
    private volatile boolean fromGame;

    public static boolean pinnedClientRead() {
        return Driver.loader instanceof FabricClassLoader loader && loader.imblocker != null
                && loader.imblocker.fromGame && decaf.rt.sandbox.PluginCalls.clientProtocolWindow();
    }

    /** Whether {@code loader} holds the pinned client's version file: Rust passes it only beside IMBlocker 7.3.4. */
    public static boolean pinnedClient(ClassLoader loader) {
        return loader instanceof FabricClassLoader fabric && fabric.imblocker != null;
    }

    /**
     * Whether {@code /version.json} from a mod class is the pinned client's own on Fabric, and the
     * Gson that would parse it is the pinned one. Needs what {@link #open} needs to serve that
     * file, a declared install included, and refuses nothing.
     */
    static boolean readsPinnedGame(FabricClassLoader loader) {
        var sources = loader.fabricSources();
        return loader.imblocker != null && sources != null && sources.declaredInstall()
                && loader.getParent().getResource(RESOURCE) == null && loader.findResource(RESOURCE) == null
                && sources.classPathGap(loader, loader.mixinRows) == null && pinnedGson(loader);
    }

    IMBlockerVersion(byte[] game) throws IOException {
        this.game = game.clone();
        if (!AsyncFiles.digest(this.game).equals("70444a856374443fbd57e4b23e9acfdd50309b25906ced3e3cf658abf25dd3ae")) {
            throw new IOException("unverified Fabric client version.json");
        }
    }

    // Pin the entire post-weave class, including handlers and non-escape of both streams.
    // Only change the three calls. Keep ldc DetectedVersion, reader construction, both
    // closes, suppression, recursive Core initialization, logging and publication in place.
    static Map<String, Map<Integer, Consumer<CodeBuilder>>> plan(
            ClassModel model, byte[] bytes, Predicate<CodeElement> tweaked) {
        if (!DIGEST.equals(AsyncFiles.digest(bytes))) return Map.of();
        var init = model.methods().stream().filter(m -> m.methodName().equalsString("<clinit>")).findFirst().orElseThrow();
        for (var e : init.code().orElseThrow()) if (tweaked.test(e)) return Map.of();
        var caller = model.thisClass().asSymbol();
        return Map.of("<clinit>()V", Map.of(
                4, code -> code.ldc(caller).invokestatic(MODEL, "open", MethodTypeDesc.ofDescriptor(
                        "(Ljava/lang/Class;Ljava/lang/String;Ljava/lang/Class;)Ljava/io/InputStream;")),
                18, code -> code.ldc(ClassDesc.ofInternalName(HELPER)).ldc(caller)
                        .invokestatic(MODEL, "initializeHelper", MethodTypeDesc.ofDescriptor("(Ljava/lang/Class;Ljava/lang/Class;)V"))
                        .invokestatic(GSON, "parse", MethodTypeDesc.ofDescriptor("(Ljava/io/Reader;)Lcom/google/gson/JsonObject;")),
                23, code -> code.invokestatic(GSON, "getAsInt", MethodTypeDesc.ofDescriptor(
                        "(Lcom/google/gson/JsonObject;Ljava/lang/String;)I"))));
    }

    private static FabricClassLoader verified(Class<?> caller, Class<?> type, String owner, String hash) {
        String path = owner + ".class";
        if (caller.getClassLoader() instanceof FabricClassLoader loader && loader == Driver.loader
                && loader.imblocker != null && type.getClassLoader() == loader.getParent()
                && loader.isShim(owner) && loader.findResource(path) == null
                && FabricClassLoader.pinnedShim(path, hash)) return loader;
        throw Bridge.countAndRefuse(owner, "<load>", "()V", "unverified client version class");
    }

    public static InputStream open(Class<?> detected, String name, Class<?> caller) {
        FabricClassLoader loader = verified(caller, detected, DETECTED,
                "8a2d70236a28bee6d32e8d2fdae2718473e9913a3d9ef3c4c5e160cbcea3afbb");
        var sources = loader.fabricSources();
        URL winner;
        boolean fromGame = false;
        try {
            if (!name.equals("/version.json") || loader.getParent().getResource(RESOURCE) != null) {
                throw Bridge.refuse("ambiguous parent provider of client version.json");
            }
            // A selected winner (or a miss) on the private class path alone does
            // not establish the answer after Fabric resolves relative manifest URLs.
            String gap = sources == null ? "unmapped jars" : sources.classPathGap(loader, loader.mixinRows);
            if (gap != null) throw Bridge.refuse("unverified class path for client version.json: " + gap);
            // The pinned client is unlocked after selected mod URLs. Ask the live loader
            // (including loadLate, nested jars, manifest expansion and the JDK's MR view)
            // at first use, even on a warm rewrite. Never open an unselected local file.
            winner = loader.findResource(RESOURCE);
            // Only the pinned in-memory client resource can take this path.
            fromGame = winner == null && sources.declaredInstall() && decaf.rt.sandbox.PluginCalls.inWindow()
                    && decaf.rt.sandbox.PluginCalls.clientProtocolWindow();
        } finally {
            loader.imblocker.fromGame = fromGame;
            Boundary.countVersion(UTIL, "<versionResourceEffects>", "()V");
        }
        if (winner == null) {
            decaf.rt.sandbox.PluginCalls.exact("version");
            return new ByteArrayInputStream(loader.imblocker.game);
        }
        if (!sources.selectedResource(winner)) {
            throw Bridge.refuse("unverified provider of client version.json");
        }
        try {
            return ClassInputs.open(winner);
        } catch (IOException unavailable) {
            // Knot skips the remaining dynamic URLs on an open failure. Its
            // original-loader fallback isn't established by this launch.
            throw Bridge.refuse("cannot open selected client version.json");
        }
    }

    public static void initializeHelper(Class<?> helper, Class<?> caller) {
        FabricClassLoader loader = verified(caller, helper, HELPER,
                "e91829d622e7a9235e0710ddbd09fb86895fe6607a48cc8ac5dee4b530f030fd");
        try {
            MethodHandles.lookup().ensureInitialized(helper);
        } catch (IllegalAccessException unavailable) {
            throw Bridge.refuse("cannot initialize client GsonHelper");
        }
        if (!pinnedGson(loader)) throw Bridge.refuse("unverified Gson for client version.json");
    }

    // GsonHelper.getType calls this even for JSON null. Preserve the class load
    // and possible Error before the (discarded) JsonSyntaxException. Commons Lang
    // isn't on the compile class path of the minimal Mixin runtime.
    public static String abbreviated(String text) throws Throwable {
        // Lang 3.20.0 calls isAnyEmpty -> ArrayUtils.isEmpty(Object[]) even
        // for short text. Knot can shadow either parent class independently.
        if (!pinnedLang("StringUtils", STRING_UTILS)) throw unverifiedLang("StringUtils");
        if (!pinnedLang("ArrayUtils", ARRAY_UTILS)) throw unverifiedLang("ArrayUtils");
        var strings = Class.forName("org.apache.commons.lang3.StringUtils", false, Driver.loader);
        return (String) MethodHandles.publicLookup().findStatic(strings, "abbreviateMiddle",
                MethodType.methodType(String.class, String.class, String.class, int.class)).invokeExact(text, "...", 10);
    }

    private static final String STRING_UTILS = "99f2f4972f042101abf23e74bec613e783a146bac66e6b4cf69cdaae384d7ace";
    private static final String ARRAY_UTILS = "360f18c7da0833ac7e06b3ae6f5690bd8b20ad62dc08163f0fd500319f26ca56";

    /** Whether {@link #abbreviated} runs the game's own Commons Lang, so does not refuse. */
    public static boolean pinnedLang() {
        return pinnedLang("StringUtils", STRING_UTILS) && pinnedLang("ArrayUtils", ARRAY_UTILS);
    }

    private static boolean pinnedLang(String name, String hash) {
        String path = "org/apache/commons/lang3/" + name + ".class";
        return Driver.loader.findResource(path) == null && FabricClassLoader.pinnedShim(path, hash);
    }

    private static decaf.rt.Refused unverifiedLang(String name) {
        return Bridge.refuse("unverified " + name + " for client version.json");
    }

    // A parent-first Gson is only a match if the mod path doesn't shadow a collaborator
    // on Knot and the actual parent serves every class from the same pinned 2.14.0 jar.
    private static boolean pinnedGson(FabricClassLoader loader) {
        var parent = loader.getParent();
        try {
            var gson = Class.forName("com.google.gson.Gson", false, parent);
            var source = gson.getProtectionDomain().getCodeSource();
            if (gson.getClassLoader() != parent || source == null || !source.getLocation().getProtocol().equals("file")) return false;
            URL url = source.getLocation();
            try (var in = ClassInputs.open(url)) {
                var bytes = in.readNBytes(313604 + 1);
                if (!AsyncFiles.digest(bytes).equals("2cbd119bf1961c28788310963dc80ba65f58cdeec1dd139c8bdb1240faa2c36f")) return false;
                try (var jar = new ZipInputStream(new ByteArrayInputStream(bytes))) {
                    for (var e = jar.getNextEntry(); e != null; e = jar.getNextEntry()) {
                        String path = e.getName();
                        if (path.startsWith("com/google/gson/") && path.endsWith(".class")
                                && (loader.findResource(path) != null
                                || !("jar:" + url + "!/" + path).equals(String.valueOf(parent.getResource(path))))) return false;
                    }
                }
                return true;
            }
        } catch (IOException | ClassNotFoundException unavailable) {
            return false;
        }
    }
}

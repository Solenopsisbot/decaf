package decaf.rt.sandbox;

import java.io.IOException;
import java.lang.reflect.Proxy;
import java.net.URI;
import java.net.URL;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.CodeSource;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HexFormat;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * What a mod asks of its loader that has other code run in the real launch than here
 * ({@code bridge/bootstrap_hold.rs}). Nothing in Decaf can run that code, so it is only noted: the
 * files it may change are unknown from then on, and {@code exact_returns} ends.
 */
public final class RealLoads {
    private RealLoads() {}

    /** Mixin applies the selected Mixins to the class, and runs the mods' code that belongs to it. */
    private static final int LOAD = 0;
    /** Any other code (absent real server class, loader shape, unread names). */
    private static final int DIFFERS = 1;
    /** A selected Mixin targets a parent library class, which Decaf cannot weave. */
    private static final int LIBRARY = 2;
    /** Real Fabric loads a shim after mods registered late application code with Mixin. */
    private static final int LATE_LOAD = 3;
    /** A mod called {@code Mixins.addConfiguration}/{@code addConfigurations} after selection. */
    private static final int LATE_CONFIG = 4;
    /**
     * A mod resolved a non-inert parent class (even one already initialized during {@code open} or
     * logging setup) or instantiated a class overriding {@code Object.finalize()}. Ends
     * {@code exact_returns} without changing the separate pre-launch file-hold semantics.
     */
    private static final int EXACT_OUTSIDE = 5;

    /** Pinned ASM 9.10.1 jar SHA-256 digests (`scripts/fetch_mixin.sh`, `data/fabric-api-preinit-26.3.txt`). */
    private static final Set<String> PINNED_ASM_SHAS = Set.of(
            "ed825d10ab1399c8c0cb669e688cf0c8c82629b4c8399b58352b68e92ca10fcb",
            "dede75a21306b65974ecd8f87114ff6970f09fb794157a4ca09ab25c888c2bfc",
            "6d0abefb7cbf972ea16edb37ec14835372505063a45f976ab7ea889ed9497895",
            "3dfb0d5b6a106cd40b5b250e39935fbf2f927f4477546a5369a3ac609cf0506b",
            "1bb99d091fba2597dc6d51193e9bbcf0d8447e7ed96bd8f0198b18152f09655c");

    private static final String PINNED_SPONGE_MIXIN_SHA =
            "03f0065023bfc3045d71bfb99872451d9ad5a0800a5a0dac34ab8c7d5c134f5d";
    private static final String PINNED_MIXINEXTRAS_SHA =
            "5da883dc4bfb16e4ceca3f16d8c4ad937bdfb1ce337ed5ba15472d4d81dd6242";
    private static final String PINNED_LOG4J_API_SHA =
            "820de7bbaf430eaf2e3e5ccb92f23e2085797c5ac4d4f7fc6c8b660fbefa1dbc";

    /** Pinned jars allowed only for Decaf/Mixin internal loads during `open` while no plugin runs (B3). */
    private static final Set<String> PINNED_OPEN_INTERNAL_SHAS = Set.of(
            "2cbd119bf1961c28788310963dc80ba65f58cdeec1dd139c8bdb1240faa2c36f", // gson-2.14.0.jar
            "dc573e1fca4fd5454f4a5fd3d7da2df03002876a4175bafc14a95980dd7713b3", // guava-33.6.0-jre.jar
            "cbfc3906b19b8f55dd7cfd6dfe0aa4532e834250d7f080bd8d211a3e246b59cb", // failureaccess-1.0.3.jar
            "7b751d952061954d5abfed7181c1f645d336091b679891591d63329c622eb832", // slf4j-api-2.0.17.jar
            "820de7bbaf430eaf2e3e5ccb92f23e2085797c5ac4d4f7fc6c8b660fbefa1dbc", // log4j-api-2.26.0.jar
            "406bb3132c47a5d322e5c571feb0787ca84496469f346eb51f1ef2ee45499902", // log4j-core-2.26.0.jar
            "cfc1bddbd39e684b698ae968291d8a3b3a55ee0ec2ef3d3ea5c2336a9e151598"); // log4j-slf4j2-impl-2.26.0.jar

    private static final ConcurrentHashMap<String, String> JAR_SHA_CACHE = new ConcurrentHashMap<>();
    private static final URL RUNTIME_LOCATION = codeSourceLocation(decaf.rt.Driver.class);

    private static URL codeSourceLocation(Class<?> cls) {
        if (cls == null) return null;
        var pd = cls.getProtectionDomain();
        if (pd == null) return null;
        CodeSource cs = pd.getCodeSource();
        return cs == null ? null : cs.getLocation();
    }

    private static String jarSha256(Class<?> cls) {
        URL loc = codeSourceLocation(cls);
        if (loc == null) return "";
        String key = loc.toExternalForm();
        return JAR_SHA_CACHE.computeIfAbsent(key, ignored -> {
            try {
                if (!"file".equalsIgnoreCase(loc.getProtocol())) return "";
                Path path = Path.of(URI.create(key));
                if (!Files.isRegularFile(path)) return "";
                byte[] bytes = Files.readAllBytes(path);
                return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(bytes));
            } catch (IOException | IllegalArgumentException | NoSuchAlgorithmException e) {
                return "";
            }
        });
    }

    /**
     * B2: live verification that {@code cls} was defined by the JDK's own dynamic proxy machinery
     * ({@code java.lang.reflect.Proxy} or {@code java.lang.invoke.MethodHandleProxies}) in a named
     * dynamic module, never loaded as a regular class from {@code --cp}.
     */
    public static boolean isVerifiedJdkProxy(Class<?> cls) {
        while (cls != null && cls.isArray()) cls = cls.getComponentType();
        if (cls == null) return false;
        Module mod = cls.getModule();
        if (mod == null || !mod.isNamed()) return false;
        String modName = mod.getName();
        if (modName == null) return false;
        if (modName.startsWith("jdk.proxy")) {
            return Proxy.isProxyClass(cls) && codeSourceLocation(cls) == null;
        }
        if (modName.startsWith("jdk.MHProxy")) {
            return cls.isHidden();
        }
        return false;
    }

    /**
     * Rule 2 / B2 / B4 / NB3: verify that a parent-loaded class on the proven-inert list actually
     * comes from the pinned framework jar, Decaf's own runtime, or the Fabric Loader public API
     * shims — never an arbitrary {@code --cp} jar choosing a matching class name.
     */
    public static boolean isVerifiedInertClass(Class<?> cls) {
        return isVerifiedInertClass(cls, decaf.rt.Driver.loader instanceof decaf.rt.ModClassLoader m ? m : null);
    }

    private static boolean isVerifiedInertClass(Class<?> cls, decaf.rt.ModClassLoader mods) {
        while (cls != null && cls.isArray()) cls = cls.getComponentType();
        if (cls == null || cls.getClassLoader() != ClassLoader.getSystemClassLoader()) return false;
        String internal = cls.getName().replace('.', '/');
        if (internal.startsWith("decaf/rt/")
                || internal.equals("net/fabricmc/loader/impl/launch/knot/MixinServiceKnot")
                || internal.startsWith("net/fabricmc/loader/impl/launch/knot/MixinServiceKnot$")) {
            URL loc = codeSourceLocation(cls);
            return loc != null && RUNTIME_LOCATION != null && loc.equals(RUNTIME_LOCATION);
        }
        if (internal.startsWith("org/objectweb/asm/")) {
            return PINNED_ASM_SHAS.contains(jarSha256(cls));
        }
        if (internal.startsWith("org/spongepowered/")) {
            return PINNED_SPONGE_MIXIN_SHA.equals(jarSha256(cls));
        }
        if (internal.startsWith("com/llamalad7/mixinextras/")) {
            return PINNED_MIXINEXTRAS_SHA.equals(jarSha256(cls));
        }
        if (internal.equals("org/apache/logging/log4j/Level")
                || internal.equals("org/apache/logging/log4j/spi/StandardLevel")
                || internal.equals("org/apache/logging/log4j/util/Strings")) {
            return PINNED_LOG4J_API_SHA.equals(jarSha256(cls));
        }
        if (internal.equals("net/fabricmc/api/ModInitializer")
                || internal.equals("net/fabricmc/api/ClientModInitializer")
                || internal.equals("net/fabricmc/api/DedicatedServerModInitializer")
                || internal.equals("net/fabricmc/loader/api/entrypoint/PreLaunchEntrypoint")) {
            return cls.isInterface()
                    && cls.getDeclaredFields().length == 0
                    && cls.getInterfaces().length == 0;
        }
        if (internal.equals("net/fabricmc/api/EnvType")) {
            if (!cls.isEnum()) return false;
            Object[] cs = cls.getEnumConstants();
            if (cs == null || cs.length != 2) return false;
            for (var f : cls.getDeclaredFields()) {
                if (!f.isSynthetic() && !f.isEnumConstant()) return false;
            }
            return true;
        }
        if (internal.startsWith("net/fabricmc/api/") || internal.startsWith("net/fabricmc/loader/api/")) {
            return mods != null && mods.isShim(internal);
        }
        return false;
    }

    /**
     * B3: verify that a class loaded internally by Decaf's logging setup or Sponge Mixin during
     * {@code open} (strictly while {@code PLUGIN_WINDOW_DEPTH == 0}) comes from one of the pinned
     * framework jars (never an unknown {@code --cp} jar, and never {@code com/google/common/io/}
     * or {@code com/google/common/util/concurrent/}).
     */
    public static boolean isVerifiedOpenInternalClass(Class<?> cls) {
        while (cls != null && cls.isArray()) cls = cls.getComponentType();
        if (cls == null || cls.getClassLoader() != ClassLoader.getSystemClassLoader()) return false;
        String internal = cls.getName().replace('.', '/');
        if (internal.startsWith("com/google/common/io/")
                || internal.startsWith("com/google/common/util/concurrent/")) {
            return false;
        }
        return PINNED_OPEN_INTERNAL_SHAS.contains(jarSha256(cls));
    }

    /**
     * B2 / B3 / B4: called whenever mod code (including a Mixin config plugin during {@code open})
     * resolves a class through {@code FabricClassLoader.lookUp}, {@code Class.forName},
     * {@code ClassLoader.loadClass}, or {@code Lookup.findClass}. Even if the class was already
     * loaded and initialized on the parent loader during {@code open} (e.g. {@code Gson},
     * {@code Guava}, {@code SLF4J}, {@code log4j/core/*}), mod access to any class outside
     * {@code {JDK, Mod, verified JDK dynamic proxy, verified proven-inert}} marks the run.
     */
    public static void checkParentClass(decaf.rt.ModClassLoader mods, Class<?> cls) {
        if (cls == null) return;
        while (cls.isArray()) cls = cls.getComponentType();
        if (cls.isPrimitive()) return;
        ClassLoader loader = cls.getClassLoader();
        if (loader == null || loader == ClassLoader.getPlatformClassLoader()) return;
        if (mods != null && loader == mods) return;
        if (loader == ClassLoader.getSystemClassLoader()) {
            if (isVerifiedJdkProxy(cls) || isVerifiedInertClass(cls, mods)) return;
        }
        sign(EXACT_OUTSIDE, "mod accessed non-inert class " + cls.getName().replace('.', '/'));
    }

    /** NB1: called when a mod class declaring {@code finalize()V} is instantiated or finalized. */
    public static void finalizeOverride(String internal) {
        sign(EXACT_OUTSIDE, "mod class " + internal + " overrides Object.finalize()");
    }

    /** B4: mark exact_returns when a mod reads a counted launch-dependent static field. */
    public static void countedStaticField(String owner, String name) {
        sign(EXACT_OUTSIDE, "counted static field " + owner + "#" + name);
    }

    /**
     * A mod asked for {@code internal}, which Decaf's own loader answered from a shim. Knot defines
     * the real class. The Loader's classes come from its parent, without Mixin. Whether mods have
     * code that runs then was asked when the selection ended, so later code is asked for here.
     */
    public static void shim(decaf.rt.ModClassLoader mods, String internal) {
        if (internal.startsWith("net/fabricmc/loader/") || internal.startsWith("net/fabricmc/api/")) return;
        sign(mods.lateApplicationCode() ? LATE_LOAD : LOAD, "a load of " + internal);
    }

    /** A mod asked for {@code internal}, which nothing here supplies (B5). */
    public static void absent(String internal, boolean client) {
        // The client's list of libraries is not known; on server, consult the digest-verified
        // index of declared 26.3 server jars absent from this launch's `--cp`.
        if (client || serverLibrary(internal)) sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
    }

    /** B5: derived from the launch's declared 26.3 server classpath jars and digests in Rust. */
    public static boolean serverLibrary(String internal) {
        try {
            return Boundary.isMissingServerClasspathClass(internal);
        } catch (UnsatisfiedLinkError | NoSuchMethodError alone) {
            return false;
        }
    }

    /** B5: whether {@code internal} is provided by any jar of the declared 26.3 server classpath. */
    public static boolean declaredServerClasspath(String internal) {
        try {
            return Boundary.isDeclaredServerClasspathClass(internal);
        } catch (UnsatisfiedLinkError | NoSuchMethodError alone) {
            return false;
        }
    }

    /**
     * {@code caller}'s call names a class: a binary or internal name, or an array's. It may ask
     * another loader than the mod loader, where Knot would have answered.
     */
    static void named(Class<?> caller, String name) {
        if (name == null || !(caller.getClassLoader() instanceof decaf.rt.ModClassLoader mods)) return;
        String internal = DecafNames.element(name).replace('.', '/');
        boolean client = mods.client();
        if (mods.isShim(internal)) shim(mods, internal);
        else if ((client || serverLibrary(internal)) && mods.getResource(internal + ".class") == null) {
            absent(internal, client);
        }
    }

    /** {@link #named} for each class a method or field descriptor names. */
    static void described(Class<?> caller, String descriptor) {
        if (descriptor == null) return;
        for (int i = descriptor.indexOf('L'); i >= 0; i = descriptor.indexOf('L', i + 1)) {
            int end = descriptor.indexOf(';', i);
            if (end < 0) return;
            named(caller, descriptor.substring(i + 1, end));
            i = end;
        }
    }

    /** A call names classes that cannot be read without running mod code. */
    static void unread() {
        sign(DIFFERS, "a lookup of classes whose names are not known");
    }

    /** A selected Mixin targets a library class, which Decaf cannot weave. */
    public static void library(String name) {
        sign(LIBRARY, "Mixins of the library class " + name.replace('.', '/'));
    }

    /** A mod added a Mixin configuration after selection (before or without {@code reselect()}). */
    public static void lateConfig(String what) {
        sign(LATE_CONFIG, what);
    }

    /**
     * Whether {@code Class#name} reads the members of Decaf's own class loader, which are not
     * Knot's. A mod that finds Knot's can put its own transformer in front of every later load.
     */
    static boolean loaderShape(String name, Class<?> target) {
        return Policy.hiddenClassShape(name) && ClassLoader.class.isAssignableFrom(target)
                && target.getClassLoader() == RealLoads.class.getClassLoader();
    }

    static void loaderRead(String name) {
        sign(DIFFERS, "Class#" + name + " on the mod loader");
    }

    private static void sign(int kind, String what) {
        try {
            Boundary.realLaunchSign(kind, what);
        } catch (UnsatisfiedLinkError | NoSuchMethodError alone) {
            // A probe of the loader without the bridge (or with a stub Boundary), which has no
            // files. A launch binds the sandbox's natives or fails.
        }
    }
}

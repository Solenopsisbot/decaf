package decaf.rt.sandbox;

import java.io.IOException;
import java.lang.annotation.Annotation;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.invoke.CallSite;
import java.lang.invoke.ConstantCallSite;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandleInfo;
import java.lang.invoke.MethodType;
import java.lang.invoke.MutableCallSite;
import java.lang.invoke.VarHandle;
import java.lang.invoke.VolatileCallSite;
import java.lang.reflect.AnnotatedType;
import java.lang.reflect.Constructor;
import java.lang.reflect.Executable;
import java.lang.reflect.Field;
import java.lang.reflect.GenericArrayType;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.lang.reflect.Parameter;
import java.lang.reflect.ParameterizedType;
import java.lang.reflect.Proxy;
import java.lang.reflect.RecordComponent;
import java.lang.reflect.Type;
import java.lang.reflect.TypeVariable;
import java.lang.reflect.WildcardType;
import java.net.URI;
import java.net.URL;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.CodeSource;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Collection;
import java.util.Enumeration;
import java.util.HexFormat;
import java.util.IdentityHashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.Spliterator;
import java.util.concurrent.ConcurrentHashMap;
import java.util.stream.Stream;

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
    /** Pinned {@code fabric-loader-0.20.1.jar} SHA-256 (`src/loader/real.rs`, `data/fabric-api-preinit-26.3.txt`). */
    private static final String PINNED_FABRIC_LOADER_SHA =
            "d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad";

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
    private static final ConcurrentHashMap<String, Optional<Path>> CANONICAL_PATH_CACHE = new ConcurrentHashMap<>();
    private static final URL RUNTIME_LOCATION = codeSourceLocation(decaf.rt.Driver.class);

    private static URL codeSourceLocation(Class<?> cls) {
        if (cls == null) return null;
        var pd = cls.getProtectionDomain();
        if (pd == null) return null;
        CodeSource cs = pd.getCodeSource();
        return cs == null ? null : cs.getLocation();
    }

    private static Optional<Path> canonicalLocation(URL loc) {
        if (loc == null || !"file".equalsIgnoreCase(loc.getProtocol())) return Optional.empty();
        String key = loc.toExternalForm();
        return CANONICAL_PATH_CACHE.computeIfAbsent(key, ignored -> {
            try {
                return Optional.of(Path.of(URI.create(key)).toRealPath());
            } catch (IOException | IllegalArgumentException e) {
                return Optional.empty();
            }
        });
    }

    private static boolean sameLocation(URL a, URL b) {
        if (a == null || b == null) return false;
        Optional<Path> pa = canonicalLocation(a);
        Optional<Path> pb = canonicalLocation(b);
        return pa.isPresent() && pb.isPresent() && pa.get().equals(pb.get());
    }

    /**
     * F2: a {@code net/fabricmc/api/*} or {@code net/fabricmc/loader/api/*} class is trusted only
     * when its code source is pinned {@code fabric-loader-0.20.1.jar} (by SHA-256), Decaf's own
     * registered shim source ({@code META-INF/decaf/shims/<digest>}), or Decaf's runtime source
     * ({@code RUNTIME_LOCATION}). An arbitrary {@code --cp} jar defining those names is rejected.
     */
    private static boolean isVerifiedFabricOrShimSource(Class<?> cls, decaf.rt.ModClassLoader mods) {
        URL loc = codeSourceLocation(cls);
        if (loc == null) return false;
        if (PINNED_FABRIC_LOADER_SHA.equals(jarSha256(cls))) return true;
        if (sameLocation(loc, RUNTIME_LOCATION)) return true;
        return mods != null && sameLocation(loc, mods.shimSourceLocation());
    }

    private static boolean isStrictMarkerInterface(Class<?> cls, String expectedMethod) {
        if (!cls.isInterface()
                || cls.getDeclaredFields().length != 0
                || cls.getInterfaces().length != 0) {
            return false;
        }
        Method[] methods = cls.getDeclaredMethods();
        if (methods.length != 1) return false;
        Method m = methods[0];
        int mods = m.getModifiers();
        return m.getName().equals(expectedMethod)
                && Modifier.isAbstract(mods)
                && !Modifier.isStatic(mods)
                && !m.isDefault()
                && m.getParameterCount() == 0
                && m.getReturnType() == void.class;
    }

    private static boolean isStrictEnvType(Class<?> cls) {
        if (!cls.isEnum() || !Modifier.isFinal(cls.getModifiers())) return false;
        Object[] cs = cls.getEnumConstants();
        if (cs == null || cs.length != 2) return false;
        if (!"CLIENT".equals(((Enum<?>) cs[0]).name()) || !"SERVER".equals(((Enum<?>) cs[1]).name())) {
            return false;
        }
        for (var f : cls.getDeclaredFields()) {
            if (!f.isSynthetic() && !f.isEnumConstant()) return false;
        }
        Class<?> arrayType = cls.arrayType();
        for (var m : cls.getDeclaredMethods()) {
            if (m.isSynthetic()) continue;
            int mods = m.getModifiers();
            if (!Modifier.isPublic(mods) || !Modifier.isStatic(mods)) return false;
            String name = m.getName();
            if (name.equals("values") && m.getParameterCount() == 0 && m.getReturnType() == arrayType) {
                continue;
            }
            if (name.equals("valueOf") && m.getParameterCount() == 1
                    && m.getParameterTypes()[0] == String.class && m.getReturnType() == cls) {
                continue;
            }
            return false;
        }
        return true;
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
            return sameLocation(codeSourceLocation(cls), RUNTIME_LOCATION);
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
        String markerMethod = switch (internal) {
            case "net/fabricmc/api/ModInitializer" -> "onInitialize";
            case "net/fabricmc/api/ClientModInitializer" -> "onInitializeClient";
            case "net/fabricmc/api/DedicatedServerModInitializer" -> "onInitializeServer";
            case "net/fabricmc/loader/api/entrypoint/PreLaunchEntrypoint" -> "onPreLaunch";
            default -> null;
        };
        if (markerMethod != null) {
            return isVerifiedFabricOrShimSource(cls, mods)
                    && isStrictMarkerInterface(cls, markerMethod);
        }
        if (internal.equals("net/fabricmc/api/EnvType")) {
            return isVerifiedFabricOrShimSource(cls, mods) && isStrictEnvType(cls);
        }
        if (internal.startsWith("net/fabricmc/api/") || internal.startsWith("net/fabricmc/loader/api/")) {
            return mods != null && mods.isShim(internal) && isVerifiedFabricOrShimSource(cls, mods);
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
        boolean allowedPackage = internal.startsWith("com/google/gson/")
                || internal.startsWith("com/google/common/")
                || internal.startsWith("com/google/thirdparty/")
                || internal.startsWith("com/google/errorprone/")
                || internal.startsWith("org/slf4j/")
                || internal.startsWith("org/apache/logging/slf4j/")
                || internal.startsWith("org/apache/logging/log4j/");
        return allowedPackage && PINNED_OPEN_INTERNAL_SHAS.contains(jarSha256(cls));
    }

    /**
     * B2 / B3 / B4: called whenever mod code (including a Mixin config plugin during {@code open})
     * resolves a class through {@code FabricClassLoader.lookUp}, {@code Class.forName},
     * {@code Boundary.Site}, or a passed JDK/library call returning a class-carrying type. Even if
     * the class was already loaded and initialized on the parent loader during {@code open} (e.g.
     * {@code Gson}, {@code Guava}, {@code SLF4J}, {@code log4j/core/*}), mod access to any class
     * outside {@code {JDK, Mod, verified JDK dynamic proxy, verified proven-inert}} marks the run.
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

    /** Active launch's mod class loader, or null outside a launch. */
    static decaf.rt.ModClassLoader activeModLoader() {
        return decaf.rt.Driver.loader instanceof decaf.rt.ModClassLoader m ? m : null;
    }

    /** Return-check modes emitted by {@link Rewrite} after {@code Action.PASS} JDK/library calls. */
    static final int PASS_NONE = 0;
    static final int PASS_OBJECT = 1;
    static final int PASS_VALUE = 2;
    static final int PASS_WATCHED_VALUE = 3;
    static final int PASS_STREAM = 4;

    private static final int MAX_INSPECT_DEPTH = 4;
    private static final int MAX_INSPECT_ELEMENTS = 4096;

    /** Exact boot-loaded JDK {@code AnnotatedType} classes whose {@code getType()} reads a final field. */
    private static final Set<String> JDK_ANNOTATED_TYPE_CLASSES = Set.of(
            "sun.reflect.annotation.AnnotatedTypeFactory$AnnotatedTypeBaseImpl",
            "sun.reflect.annotation.AnnotatedTypeFactory$AnnotatedArrayTypeImpl",
            "sun.reflect.annotation.AnnotatedTypeFactory$AnnotatedParameterizedTypeImpl",
            "sun.reflect.annotation.AnnotatedTypeFactory$AnnotatedTypeVariableImpl",
            "sun.reflect.annotation.AnnotatedTypeFactory$AnnotatedWildcardTypeImpl");

    /**
     * Exact boot-loaded JDK random-access {@code List} classes whose {@code size()} and indexed
     * {@code get(int)} read internal fields/arrays directly without wrapping a mod collection,
     * allocating an iterator, or calling foreign {@code equals}/{@code hashCode}.
     */
    private static final Set<String> JDK_INDEXABLE_LISTS = Set.of(
            "java.util.ImmutableCollections$List12",
            "java.util.ImmutableCollections$ListN",
            "java.util.Collections$EmptyList",
            "java.util.Collections$SingletonList",
            "java.util.Arrays$ArrayList",
            "java.util.ArrayList",
            "java.util.concurrent.CopyOnWriteArrayList");

    /** Exact boot-loaded immutable JDK {@code Set} classes whose {@code toArray()} copies internal storage directly. */
    private static final Set<String> JDK_IMMUTABLE_SETS = Set.of(
            "java.util.ImmutableCollections$Set12",
            "java.util.ImmutableCollections$SetN",
            "java.util.Collections$SingletonSet");

    /** Exact boot-loaded immutable JDK {@code Map} classes whose {@code entrySet()} walks internal storage directly. */
    private static final Set<String> JDK_IMMUTABLE_MAPS = Set.of(
            "java.util.ImmutableCollections$Map1",
            "java.util.ImmutableCollections$MapN");

    /** Exact boot-loaded JDK {@code Map.Entry} classes whose {@code getKey()}/{@code getValue()} read final/plain fields. */
    private static final Set<String> JDK_PURE_MAP_ENTRIES = Set.of(
            "java.util.KeyValueHolder",
            "java.util.AbstractMap$SimpleEntry",
            "java.util.AbstractMap$SimpleImmutableEntry",
            "java.util.HashMap$Node",
            "java.util.LinkedHashMap$Entry",
            "java.util.concurrent.ConcurrentHashMap$MapEntry");

    private static boolean isClassCarryingInterface(Object value) {
        return value instanceof Type
                || value instanceof AnnotatedType
                || value instanceof Annotation
                || value instanceof MethodHandleInfo
                || value instanceof CallSite
                || value instanceof Collection<?>
                || value instanceof Map<?, ?>
                || value instanceof Map.Entry<?, ?>
                || value instanceof Stream<?>
                || value instanceof Iterator<?>
                || value instanceof Spliterator<?>
                || value instanceof Enumeration<?>;
    }

    /**
     * F1: whether a {@code Boundary.Site} static return type can carry or embed a {@code Class} or
     * non-inert parent object. Every non-primitive, non-leaf-value return type is checked at the
     * single {@code Site.publicCallSite()} exit point.
     */
    static boolean canCarryClassReturnType(Class<?> returnType) {
        if (returnType == null || returnType == void.class || returnType.isPrimitive()) return false;
        if (returnType == String.class || returnType == String[].class
                || returnType == Integer.class || returnType == Long.class
                || returnType == Boolean.class || returnType == Double.class
                || returnType == Float.class || returnType == Byte.class
                || returnType == Short.class || returnType == Character.class
                || returnType == Void.class
                || returnType == StringBuilder.class || returnType == StringBuffer.class) {
            return false;
        }
        Class<?> elem = returnType;
        while (elem.isArray()) elem = elem.getComponentType();
        return !elem.isPrimitive();
    }

    /**
     * F1: return-check mode for an {@code Action.PASS} call on a trusted JDK or library owner
     * ({@code Policy.trusted(owner)}), decided purely from the owner and static return descriptor.
     */
    static int passReturnCheckKind(String owner, String descriptor) {
        int close = descriptor.lastIndexOf(')');
        if (close < 0 || close + 1 >= descriptor.length()) return PASS_NONE;
        String ret = descriptor.substring(close + 1);
        char c0 = ret.charAt(0);
        if (c0 != 'L' && c0 != '[') return PASS_NONE;
        if (ret.equals("Ljava/lang/Object;")) {
            return watchedContainerOwner(owner) ? PASS_WATCHED_VALUE : PASS_OBJECT;
        }
        if (ret.equals("Ljava/lang/String;") || ret.equals("[Ljava/lang/String;")) return PASS_NONE;
        int elemStart = 0;
        while (elemStart < ret.length() && ret.charAt(elemStart) == '[') elemStart++;
        if (elemStart >= ret.length() || ret.charAt(elemStart) != 'L') return PASS_NONE;
        String elem = ret.substring(elemStart);
        if (isClassCarryingDescriptor(elem)) return PASS_VALUE;
        if (watchedContainerOwner(owner)) {
            if (ret.equals("Ljava/util/stream/Stream;")) return PASS_STREAM;
            if (isContainerDescriptor(elem)) return PASS_WATCHED_VALUE;
        }
        return PASS_NONE;
    }

    private static boolean isClassCarryingDescriptor(String elemDesc) {
        return elemDesc.equals("Ljava/lang/Class;")
                || elemDesc.equals("Ljava/lang/Object;")
                || elemDesc.equals("Ljava/lang/Enum;")
                || elemDesc.equals("Ljava/io/Serializable;")
                || elemDesc.equals("Ljava/lang/annotation/Annotation;")
                || elemDesc.equals("Ljava/lang/invoke/MethodType;")
                || elemDesc.equals("Ljava/lang/invoke/MethodHandle;")
                || elemDesc.equals("Ljava/lang/invoke/VarHandle;")
                || elemDesc.equals("Ljava/lang/invoke/MethodHandleInfo;")
                || elemDesc.equals("Ljava/lang/invoke/CallSite;")
                || elemDesc.startsWith("Ljava/lang/invoke/TypeDescriptor")
                || elemDesc.startsWith("Ljava/lang/reflect/")
                || elemDesc.startsWith("Ljava/lang/constant/");
    }

    private static boolean isContainerDescriptor(String elemDesc) {
        return elemDesc.equals("Ljava/util/Optional;")
                || elemDesc.equals("Ljava/util/List;")
                || elemDesc.equals("Ljava/util/Collection;")
                || elemDesc.equals("Ljava/util/Set;")
                || elemDesc.equals("Ljava/util/Iterable;")
                || elemDesc.equals("Ljava/util/Map;")
                || elemDesc.equals("Ljava/util/Map$Entry;")
                || elemDesc.equals("Ljava/util/stream/Stream;")
                || elemDesc.equals("Ljava/util/Iterator;")
                || elemDesc.equals("Ljava/util/Spliterator;")
                || elemDesc.equals("Ljava/util/Enumeration;");
    }

    private static boolean watchedContainerOwner(String owner) {
        return !Policy.jdk(owner)
                || owner.equals("java/lang/Class")
                || owner.equals("java/lang/ClassLoader")
                || owner.equals("java/lang/Module")
                || owner.equals("java/lang/ModuleLayer")
                || owner.equals("java/lang/StackWalker")
                || owner.equals("java/lang/StackWalker$StackFrame")
                || owner.startsWith("java/lang/invoke/")
                || owner.startsWith("java/lang/reflect/")
                || owner.startsWith("java/lang/constant/")
                || owner.startsWith("java/lang/annotation/");
    }

    private static final byte BOOT_SAFE = 0;
    private static final byte BOOT_INSPECT = 1;
    private static final byte BOOT_CONTAINER = 2;
    private static final byte BOOT_STREAM = 3;

    /** Fast per-class classification for boot/platform JDK runtime classes returned to mod code. */
    private static final ClassValue<Byte> BOOT_KIND = new ClassValue<>() {
        @Override
        protected Byte computeValue(Class<?> cls) {
            if (cls == Class.class || cls == Class[].class
                    || cls == MethodType.class
                    || MethodHandle.class.isAssignableFrom(cls)
                    || VarHandle.class.isAssignableFrom(cls)
                    || MethodHandleInfo.class.isAssignableFrom(cls)
                    || CallSite.class.isAssignableFrom(cls)
                    || java.lang.reflect.Member.class.isAssignableFrom(cls)
                    || Parameter.class.isAssignableFrom(cls)
                    || RecordComponent.class.isAssignableFrom(cls)
                    || Type.class.isAssignableFrom(cls)
                    || AnnotatedType.class.isAssignableFrom(cls)
                    || Annotation.class.isAssignableFrom(cls)
                    || Optional.class.isAssignableFrom(cls)) {
                return BOOT_INSPECT;
            }
            if (Stream.class.isAssignableFrom(cls)
                    || Iterator.class.isAssignableFrom(cls)
                    || Spliterator.class.isAssignableFrom(cls)
                    || Enumeration.class.isAssignableFrom(cls)) {
                return BOOT_STREAM;
            }
            if (cls.isArray()) {
                Class<?> elem = cls;
                while (elem.isArray()) elem = elem.getComponentType();
                if (elem.isPrimitive() || elem == String.class || elem == StackTraceElement.class) {
                    return BOOT_SAFE;
                }
                return BOOT_INSPECT;
            }
            if (Collection.class.isAssignableFrom(cls) || Map.class.isAssignableFrom(cls)
                    || Map.Entry.class.isAssignableFrom(cls)) {
                return BOOT_CONTAINER;
            }
            return BOOT_SAFE;
        }
    };

    /**
     * F1 single exit-point filter for {@code Boundary.Site}: inspects any returned {@code Class},
     * {@code Class[]}, {@code MethodType}, {@code MethodHandle}, {@code VarHandle}, {@code Enum},
     * {@code java.lang.reflect.*} member/type, {@code Annotation}, {@code Optional}, pure JDK
     * {@code Collection}/{@code Map}, {@code Stream}, or non-inert parent object. Fails closed
     * ({@code EXACT_OUTSIDE}) if a returned container/array/stream/graph cannot be inspected cheaply.
     */
    public static Object checkParentResult(decaf.rt.ModClassLoader mods, Class<?> expectedType, Object answer) {
        if (answer == null || decaf.rt.Placeholders.isPlaceholder(answer)) return answer;
        Class<?> rt = answer.getClass();
        if (rt == String.class || rt == Integer.class || rt == Long.class
                || rt == Boolean.class || rt == Double.class || rt == Float.class
                || rt == Byte.class || rt == Short.class || rt == Character.class) {
            return answer;
        }
        inspectValue(mods, answer, true, null, 0);
        return answer;
    }

    /** Convenience overload used when the caller discards the return value. */
    public static void checkParentResult(decaf.rt.ModClassLoader mods, Object answer) {
        checkParentResult(mods, Object.class, answer);
    }

    /** F1 {@code Rewrite} hook for {@code Action.PASS} calls returning {@code Object}. */
    public static Object checkParentObject(Object answer) {
        if (answer == null) return null;
        Class<?> rt = answer.getClass();
        if (rt == String.class || rt == Integer.class || rt == Long.class
                || rt == Boolean.class || rt == Double.class || rt == Float.class
                || rt == Byte.class || rt == Short.class || rt == Character.class) {
            return answer;
        }
        if (decaf.rt.Placeholders.isPlaceholder(answer)) return answer;
        decaf.rt.ModClassLoader mods = activeModLoader();
        ClassLoader cl = rt.getClassLoader();
        if (mods != null && cl == mods && !rt.isArray()) return answer;
        if (cl == null || cl == ClassLoader.getPlatformClassLoader()) {
            byte kind = BOOT_KIND.get(rt);
            if (kind == BOOT_SAFE || kind == BOOT_CONTAINER || kind == BOOT_STREAM) return answer;
        }
        inspectValue(mods, answer, false, null, 0);
        return answer;
    }

    /** F1 {@code Rewrite} hook for {@code Action.PASS} calls returning typed Class-carrying values. */
    public static void checkParentValue(Object answer) {
        if (answer == null || decaf.rt.Placeholders.isPlaceholder(answer)) return;
        inspectValue(activeModLoader(), answer, false, null, 0);
    }

    /** F1 {@code Rewrite} hook for watched {@code Action.PASS} container/parent-library returns. */
    public static void checkParentWatchedValue(Object answer) {
        if (answer == null || decaf.rt.Placeholders.isPlaceholder(answer)) return;
        inspectValue(activeModLoader(), answer, true, null, 0);
    }

    /** F1 {@code Rewrite} hook for watched {@code Action.PASS} calls returning {@code Stream}. */
    public static Stream<?> checkParentStream(Stream<?> stream) {
        if (stream == null || decaf.rt.Placeholders.isPlaceholder(stream)) return stream;
        inspectStream(activeModLoader(), stream);
        return stream;
    }

    private static void inspectValue(decaf.rt.ModClassLoader mods,
            Object value, boolean inspectContainers, IdentityHashMap<Object, Boolean> seen, int depth) {
        if (value == null || decaf.rt.Placeholders.isPlaceholder(value)) return;
        Class<?> rt = value.getClass();
        if (rt == String.class || rt == Integer.class || rt == Long.class
                || rt == Boolean.class || rt == Double.class || rt == Float.class
                || rt == Byte.class || rt == Short.class || rt == Character.class) {
            return;
        }
        if (depth > MAX_INSPECT_DEPTH) {
            sign(EXACT_OUTSIDE, "deeply nested result " + rt.getName());
            return;
        }
        if (rt == Class.class) {
            checkParentClass(mods, (Class<?>) value);
            return;
        }
        if (rt == Class[].class) {
            Class<?>[] classes = (Class<?>[]) value;
            if (classes.length > MAX_INSPECT_ELEMENTS) {
                sign(EXACT_OUTSIDE, "large Class[] result length " + classes.length);
                return;
            }
            for (Class<?> cls : classes) checkParentClass(mods, cls);
            return;
        }
        if (rt.isArray()) {
            checkParentClass(mods, rt);
            if (value instanceof Object[] arr && rt != String[].class && rt != StackTraceElement[].class) {
                if (arr.length > MAX_INSPECT_ELEMENTS) {
                    sign(EXACT_OUTSIDE, "large array result " + rt.getName() + " length " + arr.length);
                    return;
                }
                if (seen == null) seen = new IdentityHashMap<>();
                if (seen.put(arr, Boolean.TRUE) != null) return;
                for (Object elem : arr) {
                    inspectValue(mods, elem, inspectContainers, seen, depth + 1);
                }
            }
            return;
        }
        // B2: check Proxy BEFORE any interface check. Never invoke any method on a Proxy or its
        // InvocationHandler; inspect implemented interfaces via java.lang.Class#getInterfaces()
        // only (which also covers JDK AnnotationInvocationHandler proxies with zero proxy calls).
        if (Proxy.isProxyClass(rt)) {
            checkParentClass(mods, rt);
            for (Class<?> iface : rt.getInterfaces()) checkParentClass(mods, iface);
            boolean jdkAnnHandler = false;
            try {
                Object handler = Proxy.getInvocationHandler(value);
                if (handler != null) {
                    Class<?> hc = handler.getClass();
                    jdkAnnHandler = hc.getClassLoader() == null
                            && hc.getName().equals("sun.reflect.annotation.AnnotationInvocationHandler");
                }
            } catch (RuntimeException ignored) {
                // Fall through to fail-closed check below.
            }
            if (!jdkAnnHandler && inspectContainers && isClassCarryingInterface(value)) {
                sign(EXACT_OUTSIDE, "proxy implementing class-carrying interface " + rt.getName());
            }
            return;
        }
        // B2: never call methods on lambdas or hidden classes.
        if (rt.isHidden()) {
            checkParentClass(mods, rt);
            if (inspectContainers && isClassCarryingInterface(value)) {
                sign(EXACT_OUTSIDE, "hidden/lambda class-carrying result " + rt.getName());
            }
            return;
        }
        // B2: decide strictly by exact runtime class and defining loader, never by interface.
        // Never invoke methods on mod-defined or parent-library objects.
        ClassLoader cl = rt.getClassLoader();
        if (cl != null && cl != ClassLoader.getPlatformClassLoader()) {
            checkParentClass(mods, rt);
            // Enum constant subclasses: read declaring enum class via Class#getSuperclass() only.
            Class<?> zuper = rt.getSuperclass();
            if (zuper != null && zuper != Enum.class && zuper.isEnum()) {
                checkParentClass(mods, zuper);
            }
            if (inspectContainers && isClassCarryingInterface(value)) {
                sign(EXACT_OUTSIDE, "non-JDK class-carrying result " + rt.getName());
            }
            return;
        }
        // From here on, rt is a non-array, non-Proxy, non-hidden boot/platform JDK class.
        // Wrap all JDK reflective accessors so no inserted helper can ever throw into mod code.
        try {
            inspectBootValue(mods, rt, cl, value, inspectContainers, seen, depth);
        } catch (RuntimeException | LinkageError e) {
            sign(EXACT_OUTSIDE, "uninspectable JDK result " + rt.getName() + ": " + e.getClass().getName());
        }
    }

    private static void inspectBootValue(decaf.rt.ModClassLoader mods, Class<?> rt, ClassLoader cl,
            Object value, boolean inspectContainers, IdentityHashMap<Object, Boolean> seen, int depth) {
        if (rt == MethodType.class) {
            checkMethodType(mods, (MethodType) value);
            return;
        }
        if (cl == null && value instanceof MethodHandle mh) {
            checkMethodType(mods, mh.type());
            Optional<MethodHandleDesc> opt = mh.describeConstable();
            if (opt.isPresent() && opt.get() instanceof DirectMethodHandleDesc dmh) {
                checkClassDesc(mods, dmh.owner());
            } else {
                sign(EXACT_OUTSIDE, "MethodHandle without DirectMethodHandleDesc " + rt.getName());
            }
            return;
        }
        if (cl == null && value instanceof VarHandle vh) {
            checkParentClass(mods, vh.varType());
            List<Class<?>> coords = vh.coordinateTypes();
            for (int i = 0, n = coords.size(); i < n; i++) checkParentClass(mods, coords.get(i));
            Optional<VarHandle.VarHandleDesc> opt = vh.describeConstable();
            if (opt.isPresent()) {
                VarHandle.VarHandleDesc vhd = opt.get();
                checkClassDesc(mods, vhd.varType());
                boolean checkedOwner = false;
                for (ConstantDesc arg : vhd.bootstrapArgs()) {
                    if (arg instanceof ClassDesc cd) {
                        checkClassDesc(mods, cd);
                        checkedOwner = true;
                    }
                }
                if (!checkedOwner) {
                    sign(EXACT_OUTSIDE, "VarHandleDesc without declaring ClassDesc " + rt.getName());
                }
            } else {
                sign(EXACT_OUTSIDE, "VarHandle without VarHandleDesc " + rt.getName());
            }
            return;
        }
        if (cl == null && rt.getName().equals("java.lang.invoke.InfoFromMemberName")) {
            MethodHandleInfo info = (MethodHandleInfo) value;
            checkParentClass(mods, info.getDeclaringClass());
            checkMethodType(mods, info.getMethodType());
            return;
        }
        if (rt == ConstantCallSite.class || rt == MutableCallSite.class || rt == VolatileCallSite.class) {
            CallSite cs = (CallSite) value;
            checkMethodType(mods, cs.type());
            MethodHandle target = cs.getTarget();
            if (target != null) {
                inspectValue(mods, target, inspectContainers, seen, depth + 1);
            }
            return;
        }
        if (rt == Method.class) {
            Method m = (Method) value;
            checkExecutable(mods, m);
            checkParentClass(mods, m.getReturnType());
            return;
        }
        if (rt == Constructor.class) {
            checkExecutable(mods, (Constructor<?>) value);
            return;
        }
        if (rt == Field.class) {
            Field f = (Field) value;
            checkParentClass(mods, f.getDeclaringClass());
            checkParentClass(mods, f.getType());
            return;
        }
        if (rt == Parameter.class) {
            Parameter p = (Parameter) value;
            checkParentClass(mods, p.getType());
            Executable ex = p.getDeclaringExecutable();
            if (ex != null) {
                checkExecutable(mods, ex);
                if (ex instanceof Method m) checkParentClass(mods, m.getReturnType());
            }
            return;
        }
        if (rt == RecordComponent.class) {
            RecordComponent rc = (RecordComponent) value;
            checkParentClass(mods, rc.getDeclaringRecord());
            checkParentClass(mods, rc.getType());
            return;
        }
        if (cl == null && JDK_ANNOTATED_TYPE_CLASSES.contains(rt.getName())) {
            if (seen == null) seen = new IdentityHashMap<>();
            if (seen.put(value, Boolean.TRUE) == null) {
                inspectValue(mods, ((AnnotatedType) value).getType(), inspectContainers, seen, depth + 1);
            }
            return;
        }
        if (cl == null && rt.getName().equals("sun.reflect.generics.reflectiveObjects.ParameterizedTypeImpl")) {
            if (seen == null) seen = new IdentityHashMap<>();
            if (seen.put(value, Boolean.TRUE) != null) return;
            ParameterizedType pt = (ParameterizedType) value;
            inspectValue(mods, pt.getRawType(), inspectContainers, seen, depth + 1);
            inspectValue(mods, pt.getOwnerType(), inspectContainers, seen, depth + 1);
            for (Type arg : pt.getActualTypeArguments()) {
                inspectValue(mods, arg, inspectContainers, seen, depth + 1);
            }
            return;
        }
        if (cl == null && rt.getName().equals("sun.reflect.generics.reflectiveObjects.GenericArrayTypeImpl")) {
            if (seen == null) seen = new IdentityHashMap<>();
            if (seen.put(value, Boolean.TRUE) != null) return;
            inspectValue(mods, ((GenericArrayType) value).getGenericComponentType(),
                    inspectContainers, seen, depth + 1);
            return;
        }
        if (cl == null && rt.getName().equals("sun.reflect.generics.reflectiveObjects.TypeVariableImpl")) {
            // B2: never call TypeVariable#getBounds() eagerly — bounds are parsed lazily and may
            // throw TypeNotPresentException for absent optional dependencies; the mod's own call
            // to getBounds() is already checked by Rewrite PASS_VALUE / Boundary.Site.
            if (seen == null) seen = new IdentityHashMap<>();
            if (seen.put(value, Boolean.TRUE) != null) return;
            var decl = ((TypeVariable<?>) value).getGenericDeclaration();
            if (decl instanceof Class<?> c) checkParentClass(mods, c);
            else if (decl instanceof Method m) {
                checkExecutable(mods, m);
                checkParentClass(mods, m.getReturnType());
            } else if (decl instanceof Constructor<?> c) {
                checkExecutable(mods, c);
            }
            return;
        }
        if (cl == null && rt.getName().equals("sun.reflect.generics.reflectiveObjects.WildcardTypeImpl")) {
            // B2: getUpperBounds()/getLowerBounds() are lazy on WildcardTypeImpl and may throw
            // TypeNotPresentException; do not trigger lazy parsing the mod did not ask for.
            return;
        }
        if (rt == Optional.class) {
            Optional<?> opt = (Optional<?>) value;
            if (opt.isPresent()) {
                inspectValue(mods, opt.get(), inspectContainers, seen, depth + 1);
            }
            return;
        }
        if (value instanceof Stream<?> || value instanceof Iterator<?>
                || value instanceof Spliterator<?> || value instanceof Enumeration<?>) {
            if (inspectContainers) inspectStream(mods, value);
            return;
        }
        if (value instanceof Type || value instanceof AnnotatedType || value instanceof Annotation
                || value instanceof MethodHandleInfo || value instanceof CallSite) {
            if (inspectContainers) {
                sign(EXACT_OUTSIDE, "uninspectable JDK reflective result " + rt.getName());
            }
            return;
        }
        if (!inspectContainers) return;
        String name = rt.getName();
        if (cl == null && JDK_INDEXABLE_LISTS.contains(name)) {
            List<?> list = (List<?>) value;
            int size = list.size();
            if (size > MAX_INSPECT_ELEMENTS) {
                sign(EXACT_OUTSIDE, "large list result " + name + " size " + size);
                return;
            }
            if (seen == null) seen = new IdentityHashMap<>();
            if (seen.put(list, Boolean.TRUE) != null) return;
            for (int i = 0; i < size; i++) {
                inspectValue(mods, list.get(i), true, seen, depth + 1);
            }
            return;
        }
        if (cl == null && (name.equals("java.util.Collections$EmptySet")
                || name.equals("java.util.Collections$EmptyMap"))) {
            return;
        }
        if (cl == null && JDK_IMMUTABLE_SETS.contains(name)) {
            Set<?> set = (Set<?>) value;
            int size = set.size();
            if (size > MAX_INSPECT_ELEMENTS) {
                sign(EXACT_OUTSIDE, "large set result " + name + " size " + size);
                return;
            }
            if (seen == null) seen = new IdentityHashMap<>();
            if (seen.put(set, Boolean.TRUE) != null) return;
            for (Object elem : set.toArray()) {
                inspectValue(mods, elem, true, seen, depth + 1);
            }
            return;
        }
        if (cl == null && JDK_IMMUTABLE_MAPS.contains(name)) {
            Map<?, ?> map = (Map<?, ?>) value;
            int size = map.size();
            if (size > MAX_INSPECT_ELEMENTS) {
                sign(EXACT_OUTSIDE, "large map result " + name + " size " + size);
                return;
            }
            if (seen == null) seen = new IdentityHashMap<>();
            if (seen.put(map, Boolean.TRUE) != null) return;
            for (Map.Entry<?, ?> entry : map.entrySet()) {
                inspectValue(mods, entry.getKey(), true, seen, depth + 1);
                inspectValue(mods, entry.getValue(), true, seen, depth + 1);
            }
            return;
        }
        if (cl == null && JDK_PURE_MAP_ENTRIES.contains(name)) {
            Map.Entry<?, ?> entry = (Map.Entry<?, ?>) value;
            if (seen == null) seen = new IdentityHashMap<>();
            if (seen.put(entry, Boolean.TRUE) != null) return;
            inspectValue(mods, entry.getKey(), true, seen, depth + 1);
            inspectValue(mods, entry.getValue(), true, seen, depth + 1);
            return;
        }
        if (value instanceof Collection<?> || value instanceof Map<?, ?> || value instanceof Map.Entry<?, ?>) {
            sign(EXACT_OUTSIDE, "uninspectable container result " + name);
        }
    }

    /**
     * B1: never consume, wrap, replace, advance, or link a {@code Stream}, {@code Iterator},
     * {@code Spliterator}, or {@code Enumeration}. Fail closed by marking {@code EXACT_OUTSIDE}
     * while leaving the original object completely untouched.
     */
    private static void inspectStream(decaf.rt.ModClassLoader mods, Object value) {
        Class<?> rt = value.getClass();
        checkParentClass(mods, rt);
        sign(EXACT_OUTSIDE, "uninspectable lazy/single-use result " + rt.getName());
    }

    private static void checkClassDesc(decaf.rt.ModClassLoader mods, ClassDesc cd) {
        if (cd == null) {
            sign(EXACT_OUTSIDE, "null handle declaring ClassDesc");
            return;
        }
        while (cd.isArray()) cd = cd.componentType();
        if (cd.isPrimitive()) return;
        String desc = cd.descriptorString();
        if (desc.length() < 3 || desc.charAt(0) != 'L' || desc.charAt(desc.length() - 1) != ';') {
            sign(EXACT_OUTSIDE, "non-class handle declaring ClassDesc " + desc);
            return;
        }
        String internal = desc.substring(1, desc.length() - 1);
        String binary = internal.replace('/', '.');
        try {
            Class<?> platform = Class.forName(binary, false, ClassLoader.getPlatformClassLoader());
            checkParentClass(mods, platform);
            return;
        } catch (ClassNotFoundException | LinkageError ignored) {}
        if (mods != null) {
            Class<?> modCls = mods.alreadyLoaded(binary);
            if (modCls != null) {
                checkParentClass(mods, modCls);
                return;
            }
        }
        try {
            Class<?> sys = Class.forName(binary, false, ClassLoader.getSystemClassLoader());
            checkParentClass(mods, sys);
            return;
        } catch (ClassNotFoundException | LinkageError ignored) {}
        sign(EXACT_OUTSIDE, "unresolved handle declaring class " + internal);
    }

    private static void checkMethodType(decaf.rt.ModClassLoader mods, MethodType mt) {
        checkParentClass(mods, mt.returnType());
        for (int i = 0, n = mt.parameterCount(); i < n; i++) {
            checkParentClass(mods, mt.parameterType(i));
        }
    }

    private static void checkExecutable(decaf.rt.ModClassLoader mods, Executable ex) {
        checkParentClass(mods, ex.getDeclaringClass());
        for (Class<?> p : ex.getParameterTypes()) checkParentClass(mods, p);
        for (Class<?> exType : ex.getExceptionTypes()) checkParentClass(mods, exType);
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

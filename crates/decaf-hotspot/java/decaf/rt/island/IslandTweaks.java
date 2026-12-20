package decaf.rt.island;

import java.io.BufferedReader;
import java.io.Closeable;
import java.io.IOException;
import java.io.StringReader;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Every class tweaker (access widener) of the pack, applied to island classes the way Knot applies
 * them (docs/hotspot/island.md, "Class tweakers").
 *
 * <p>The code that reads and applies them is <b>Fabric Loader 0.20.1's own</b> shaded classtweaker
 * library ({@code ClassTweakerReader}, runtime namespace {@code official}, then
 * {@code ClassTweaker.createClassVisitor}), as {@code FabricLoaderImpl.loadClassTweakers} and
 * {@code FabricTransformer} use it. It is opened from the pinned resolver class path
 * ({@code DECAF_FABRIC_RESOLVER_CP}: the loader jar, then ASM 9.10.1) in its own class loader whose
 * parent is the platform loader, exactly as {@code decaf.rt.fabric.RealResolver} opens it, so the
 * real {@code net.fabricmc.loader.impl.*} never meets Decaf's shims of the same names.
 *
 * <p><b>Every</b> tweaker is read, not a list chosen by which classes it names (S1, root cause 2:
 * a hand-picked pair missed RoughlyEnoughItems' {@code CompoundTag.tags} and puzzleslib's
 * {@code ARGB.from8BitChannel}, which only a structure fingerprint caught). {@link #complete}
 * tells the island whether the documents it was handed are the full declared set.
 */
public final class IslandTweaks implements Closeable {
    /** SHA-256 of {@code fabric-loader-0.20.1.jar}, as {@code loader::real::LOADER_SHA256}. */
    static final String LOADER_SHA256 = "d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad";
    /** {@code Opcodes.ASM9}. */
    private static final int ASM9 = 9 << 16;

    private final URLClassLoader isolated;
    private final Object tweaker;
    private final Object reader;
    private final Method read;
    private final Method targets;
    private final Method createClassVisitor;
    private final Constructor<?> classReader;
    private final Constructor<?> classWriter;
    private final Method accept;
    private final Method toByteArray;
    private final Class<?> classVisitor;
    /** Every declared tweaker (source → read or not), in the order {@link #declare} saw them. */
    private final Map<String, Boolean> declared = new LinkedHashMap<>();
    private final List<String> failures = new ArrayList<>();
    private final StringBuilder digestText = new StringBuilder();
    /** The class path jars' SHA-256s, in order (part of the launch key). */
    final List<String> classPathHashes = new ArrayList<>();
    /** Island classes a tweak changed, internal names. */
    final Set<String> tweaked = Collections.synchronizedSet(new LinkedHashSet<>());

    private IslandTweaks(String classPath) throws Exception {
        String[] entries = classPath.split(java.io.File.pathSeparator);
        URL[] urls = new URL[entries.length];
        for (int i = 0; i < entries.length; i++) {
            Path jar = Path.of(entries[i]).toAbsolutePath().normalize();
            String sha = Hashes.sha256(jar);
            if (i == 0 && !sha.equals(LOADER_SHA256)) {
                throw new IllegalStateException("resolver class path does not start with the pinned fabric-loader-0.20.1.jar: " + jar + " has " + sha);
            }
            classPathHashes.add(sha);
            urls[i] = jar.toUri().toURL();
        }
        isolated = new URLClassLoader("decaf-island-tweaks", urls, ClassLoader.getPlatformClassLoader());
        Class<?> api = isolated.loadClass("net.fabricmc.loader.impl.lib.classtweaker.api.ClassTweaker");
        Class<?> visitorApi = isolated.loadClass("net.fabricmc.loader.impl.lib.classtweaker.api.visitor.ClassTweakerVisitor");
        Class<?> readerApi = isolated.loadClass("net.fabricmc.loader.impl.lib.classtweaker.api.ClassTweakerReader");
        tweaker = api.getMethod("newInstance").invoke(null);
        reader = readerApi.getMethod("create", visitorApi).invoke(null, tweaker);
        read = readerApi.getMethod("read", BufferedReader.class, String.class);
        targets = api.getMethod("getTargets");
        classVisitor = isolated.loadClass("org.objectweb.asm.ClassVisitor");
        createClassVisitor = api.getMethod("createClassVisitor", int.class, classVisitor, java.util.function.BiConsumer.class);
        Class<?> cr = isolated.loadClass("org.objectweb.asm.ClassReader");
        Class<?> cw = isolated.loadClass("org.objectweb.asm.ClassWriter");
        classReader = cr.getConstructor(byte[].class);
        classWriter = cw.getConstructor(cr, int.class);
        accept = cr.getMethod("accept", classVisitor, int.class);
        toByteArray = cw.getMethod("toByteArray");
    }

    /**
     * Open Fabric's classtweaker from {@code classPath} (the pinned resolver class path), or
     * return null with the reason in {@code why[0]}.
     */
    public static IslandTweaks open(String classPath, String[] why) {
        if (classPath == null || classPath.isEmpty()) {
            why[0] = "no resolver class path (DECAF_FABRIC_RESOLVER_CP) for Fabric's classtweaker";
            return null;
        }
        try {
            return new IslandTweaks(classPath);
        } catch (Exception | LinkageError e) {
            why[0] = "Fabric's classtweaker unavailable: " + e;
            return null;
        }
    }

    /**
     * A selected mod declares a tweaker file ({@code fabric.mod.json}'s {@code accessWidener}).
     * {@code source} names it ({@code modid/path}); {@code text} is its content, or null when the
     * caller could not read it. Call in Fabric's mod order.
     */
    public void declare(String source, String text) {
        if (declared.containsKey(source)) {
            failures.add("tweaker declared twice: " + source);
            return;
        }
        if (text == null) {
            declared.put(source, false);
            return;
        }
        try {
            read.invoke(reader, new BufferedReader(new StringReader(text)), "official");
            declared.put(source, true);
            digestText.append(source).append('\n').append(text).append('\u0000');
        } catch (ReflectiveOperationException e) {
            declared.put(source, false);
            Throwable cause = e.getCause() == null ? e : e.getCause();
            failures.add("tweaker " + source + " unreadable by Fabric: " + cause);
        }
    }

    /** Null when every declared tweaker was read, else why not (health rule: full tweaker set). */
    public String complete() {
        List<String> missing = new ArrayList<>();
        declared.forEach((source, ok) -> {
            if (!ok) missing.add(source);
        });
        if (missing.isEmpty() && failures.isEmpty()) return null;
        return "class tweakers not the full declared set: " + (missing.isEmpty() ? "" : "unread " + missing + " ") + failures;
    }

    /** How many tweakers were declared and how many read. */
    public int[] counts() {
        int read = 0;
        for (boolean ok : declared.values()) if (ok) read++;
        return new int[] {declared.size(), read};
    }

    /** SHA-256 over every read document with its source, in order (part of the launch key). */
    public String digest() {
        return Hashes.sha256(digestText.toString().getBytes(StandardCharsets.UTF_8));
    }

    /** Whether any tweaker targets {@code internal}. */
    @SuppressWarnings("unchecked")
    public boolean targets(String internal) {
        try {
            Set<String> set = (Set<String>) targets.invoke(tweaker);
            return set.contains(internal) || set.contains(internal.replace('/', '.'));
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    /**
     * {@code raw} after Fabric's class tweaks for {@code internal} (FabricTransformer's
     * CLASS_TWEAKS step; a server jar has no {@code @Environment} to strip), or {@code raw}
     * itself when no tweaker targets it.
     */
    public byte[] apply(String internal, byte[] raw) {
        if (!targets(internal)) return raw;
        try {
            Object r = classReader.newInstance((Object) raw);
            Object w = classWriter.newInstance(r, 0);
            Object visitor = createClassVisitor.invoke(tweaker, ASM9, w, null);
            accept.invoke(r, visitor, 0);
            byte[] out = (byte[]) toByteArray.invoke(w);
            tweaked.add(internal);
            return out;
        } catch (ReflectiveOperationException e) {
            Throwable cause = e.getCause() == null ? e : e.getCause();
            throw new IllegalStateException("Fabric's class tweaks failed on " + internal + ": " + cause, cause);
        }
    }

    @Override
    public void close() throws IOException {
        isolated.close();
    }
}

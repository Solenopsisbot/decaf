package decaf.rt.island;

import decaf.rt.mixin.Weaving;

import java.io.IOException;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * The island's class loader (docs/hotspot/island.md, "Where the classes live").
 *
 * <p>It is <b>not</b> the mod loader. The shims sit on the JVM class path, and the host loads
 * {@code Direction}, {@code AABB}, {@code Vec3} and {@code VoxelShape} there before any mod; a
 * second class of one of those names in the mod loader breaks the JVM's loader constraints the
 * first time a mod links against a shim signature that names it (measured: a mod overriding a
 * shim method returning the type, or calling one taking it, fails with {@code LinkageError}). So
 * the island lives beside the mod loader, with the same parent, and defines one class per name
 * among the classes it owns:
 *
 * <table>
 *   <caption>Class sources</caption>
 *   <tr><th>Source</th><th>What</th></tr>
 *   <tr><td>JAR</td><td>a declared island class: the player's jar, then every class tweaker
 *       (Fabric's own code), then the launch's Mixin weaver (the same instance the mod loader
 *       uses)</td></tr>
 *   <tr><td>SLICE</td><td>a world-owning class reached through declared static helpers only
 *       ({@link ClassShapes#slice})</td></tr>
 *   <tr><td>EDGE-GAME</td><td>a declared game edge ({@link IslandSet#gameEdges}): the jar's
 *       signatures, every body aborts with {@link IslandEdge}</td></tr>
 *   <tr><td>LIBRARY</td><td>a class of a declared game library ({@link IslandSet#libraries})
 *       that the launch's class path lacks, from the player's bundler, as it is</td></tr>
 *   <tr><td>MOD</td><td>a mod class (from the mods' jars, woven) that is not the parent's: the
 *       island needs its own copy because the class extends or uses island types (lithium's
 *       {@code VoxelShapeSimpleCube} extends the island's {@code VoxelShape})</td></tr>
 *   <tr><td>EDGE</td><td>a mod class the static edge scan marked: real signatures, every body
 *       aborts with {@link IslandEdge}</td></tr>
 *   <tr><td>EDGE uncertain</td><td>an island, slice or mod class whose weave is uncertain
 *       ({@code Island.excluded}): the same stub, from its unwoven bytes</td></tr>
 *   <tr><td>GENERATED</td><td>a class Mixin generates (argument carriers)</td></tr>
 *   <tr><td>HOLLOW</td><td>harness only ({@code hollow}): a game class outside the island when
 *       the parent has no shim for it ({@link ClassShapes#hollow})</td></tr>
 * </table>
 *
 * <p>Everything else is parent-first, as the mod loader is: the JDK, Mixin, the game libraries,
 * Decaf's runtime, and (in a launch) the shims, which play the role S1's hollow classes played.
 * A class the island defines never references Decaf's runtime unless Decaf generated it
 * (slices, edges): woven bytes that do are refused, as {@code ModClassLoader} refuses them.
 *
 * <p>I1 builds this loader and its status; it answers no mod call yet. The I2 seam is
 * {@link Island#loader()}.
 */
public final class IslandLoader extends ClassLoader implements IslandClasses {
    static {
        registerAsParallelCapable();
    }

    /** Where mod classes' bytes come from: the mods' jars, as the mod loader finds them. */
    public interface ModBytes {
        /** The bytes of mod class {@code internal} (internal name), or null when no mod jar has it. */
        byte[] bytes(String internal) throws IOException;
    }

    private final IslandSet set;
    private final GameJar jar;
    private final IslandTweaks tweaks;
    private final Weaving weaving;
    private final ModBytes mods;
    private final boolean hollow;
    private volatile Set<String> edges = Set.of();
    /** Tweaked jar bytes of island and slice classes, before weaving (what Mixin's service reads). */
    private final Map<String, byte[]> tweaked = new ConcurrentHashMap<>();
    /** Woven bytes, by binary name: island classes (woven eagerly by {@link Island}) and mod classes. */
    private final Map<String, byte[]> woven = new ConcurrentHashMap<>();
    /** Every class defined here, in order, with its source tag. */
    private final Map<String, String> defined = Collections.synchronizedMap(new LinkedHashMap<>());

    IslandLoader(IslandSet set, GameJar jar, IslandTweaks tweaks, Weaving weaving, ModBytes mods,
            ClassLoader parent, boolean hollow) {
        super("decaf-island-" + set.name, parent);
        this.set = set;
        this.jar = jar;
        this.tweaks = tweaks;
        this.weaving = weaving;
        this.mods = mods;
        this.hollow = hollow;
    }

    /** Classes whose weave is uncertain ({@code Island.excluded}): defined as edges, whatever they are. */
    private volatile Set<String> excluded = Set.of();

    void excluded(Set<String> excluded) {
        this.excluded = Set.copyOf(excluded);
    }

    /** Whether {@code binary} is defined here as an aborting stub (EDGE-GAME, EDGE, NEIGHBOUR). */
    @Override
    public boolean isStub(String binary) {
        return isStubSource(defined.get(binary));
    }

    static boolean isStubSource(String source) {
        return source != null && (source.startsWith("EDGE") || source.equals("NEIGHBOUR"));
    }

    void edges(Set<String> edges) {
        this.edges = Set.copyOf(edges);
    }

    /**
     * The mod classes the edge scan reached and settled (I1 review P2-5). Once set, only these are
     * defined as MOD (woven, real initializer); any other mod class a name resolves to (a lazily
     * resolved name the scan missed, a {@code Class.forName}) is defined as an aborting edge, so
     * no initializer the scan never saw runs inside the island. Null until {@link Island#build}
     * has scanned: nothing runs in the island before that.
     */
    private volatile Set<String> reachedMods;

    void reachedMods(Set<String> reached) {
        this.reachedMods = Set.copyOf(reached);
    }

    /** Island class (binary name) to its handler edges: method name plus descriptor to label. */
    private volatile Map<String, Map<String, String>> handlerEdges = Map.of();

    void handlerEdges(java.util.List<EdgeScan.HandlerEdge> found) {
        Map<String, Map<String, String>> byClass = new java.util.HashMap<>();
        for (var h : found) byClass.computeIfAbsent(h.islandClass(), k -> new java.util.HashMap<>()).put(h.method(), h.label());
        this.handlerEdges = Map.copyOf(byClass);
    }

    /**
     * The tweaked, unwoven bytes of island or slice class {@code binary}, or null for another
     * name. Mixin's service reads these for island names, so its class metadata is the real
     * class's, as Knot's {@code getClassByteArray(name, true)} gives it.
     */
    byte[] tweakedBytes(String binary) {
        if (!set.definesFromJar(binary)) return null;
        return tweaked.computeIfAbsent(binary, name -> {
            String internal = name.replace('.', '/');
            try {
                byte[] raw = jar.classBytes(internal);
                if (raw == null) throw new IllegalStateException("island class " + name + " is not in the game jar");
                return tweaks == null ? raw : tweaks.apply(internal, raw);
            } catch (IOException e) {
                throw new IllegalStateException("reading island class " + name + ": " + e, e);
            }
        });
    }

    /** The woven bytes of island class {@code binary} (tweaked, then woven), computed once. */
    byte[] wovenIsland(String binary) {
        return woven.computeIfAbsent(binary, name -> weaving.weave(name, tweakedBytes(name)));
    }

    /** The woven bytes of mod class {@code binary}, computed once, or null when no mod jar has it. */
    byte[] wovenMod(String binary) throws IOException {
        byte[] done = woven.get(binary);
        if (done != null) return done;
        byte[] raw = mods.bytes(binary.replace('.', '/'));
        if (raw == null) return null;
        if (sealed) throw new IllegalStateException(binary + " was not woven when the island was built");
        byte[] out = weaving.weave(binary, raw);
        byte[] previous = woven.putIfAbsent(binary, out);
        return previous == null ? out : previous;
    }

    /**
     * The class file {@code internal} has for a hierarchy question ({@code IslandGate}), or null:
     * what the island defines it from when that is settled, else the jar's or the parent's. Never
     * weaves or defines anything.
     */
    byte[] view(String internal) {
        String binary = internal.replace('/', '.');
        byte[] done = woven.get(binary);
        if (done != null) return done;
        try {
            if (set.definesFromJar(binary)) return tweakedBytes(binary);
            if (jar.has(internal)) return jar.classBytes(internal);
            if (getParent().getResource(internal + ".class") == null) {
                byte[] library = jar.libraryClass(internal);
                return library != null ? library : mods.bytes(internal);
            }
            try (var in = getParent().getResourceAsStream(internal + ".class")) {
                return in == null ? null : in.readAllBytes();
            }
        } catch (IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }

    /** Whether this loader has defined {@code binary}. */
    public boolean isLoaded(String binary) {
        return findLoadedClass(binary) != null;
    }

    /** Every class defined here so far, in order, with its source (JAR, SLICE, EDGE-GAME, MOD, EDGE, GENERATED, HOLLOW). */
    public Map<String, String> defined() {
        synchronized (defined) {
            return new LinkedHashMap<>(defined);
        }
    }

    /**
     * Whether {@code binary} is a game class outside the declaration that this loader defines itself
     * as a NEIGHBOUR stub (I2, the I1 review's P2-10): in the launch layout every class of the
     * game jar is island-defined, never a parent shim, so island code never links against a shim
     * whose hierarchy names the shim copies of island types (a silent {@code instanceof} false, a
     * catchable {@code ClassCastException}, loader-constraint errors on descriptors naming island
     * types). In the harness's hollow layout the hollow stand-ins play that role.
     */
    boolean definesNeighbour(String binary) {
        return !hollow && !set.definesFromJar(binary) && jar.has(binary.replace('.', '/'));
    }

    @Override
    protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        synchronized (getClassLoadingLock(name)) {
            Class<?> c = findLoadedClass(name);
            if (c == null && (set.definesFromJar(name) || definesNeighbour(name))) c = defineHere(name);
            if (c == null) {
                try {
                    c = getParent().loadClass(name);
                } catch (ClassNotFoundException parentLacks) {
                    c = defineHere(name);
                    if (c == null) throw parentLacks;
                }
            }
            if (resolve) resolveClass(c);
            return c;
        }
    }

    /** A class this loader defines itself, or null (see the class docs for the order). */
    private Class<?> defineHere(String name) throws ClassNotFoundException {
        Defined d;
        try {
            d = bytesFor(name);
            return d == null ? null : define(name, d.bytes(), d.source(), d.checkRuntime());
        } catch (ClassNotFoundException | LinkageError | VirtualMachineError e) {
            throw e;
        } catch (Throwable e) {
            // I1 review P3-3: a failure here (slice validation, the runtime check, a tweak, the
            // weaver's Refused) would reach the resolution site in island bytecode unwrapped,
            // where a catch (Exception) could swallow it uncounted. As a LinkageError whose cause
            // is a counted IslandEdge, the call that resolved it counts (IslandHits moved).
            NoClassDefFoundError wrapped = new NoClassDefFoundError("island could not define " + name);
            wrapped.initCause(IslandEdge.reached(name + " (definition failed: " + e + ")"));
            throw wrapped;
        }
    }

    /** What {@link #bytesFor} decides for one name: the exact bytes, the source tag, and whether to check them. */
    record Defined(byte[] bytes, String source, boolean checkRuntime) {}

    /**
     * The exact bytes this loader defines for {@code name}, with their source, or null when it
     * leaves the name to the parent. {@link #defineHere} defines these, and I2's per-entry reach
     * ({@link EntryReach}) reads these, so the reach walks exactly the code that would run
     * (handler edges already aborting, edge classes already aborting, slices already sliced).
     */
    Defined bytesFor(String name) throws ClassNotFoundException {
        if (name.startsWith("decaf.rt.")) return null;
        try {
            if (excluded.contains(name)) {
                byte[] raw = set.definesFromJar(name) ? tweakedBytes(name) : mods.bytes(name.replace('.', '/'));
                if (raw != null) return new Defined(ClassShapes.edge(raw, this::resolvable), "EDGE uncertain", false);
            }
            if (set.isJarClass(name)) {
                // The runtime check is on Mixin's output; the handler-edge rewrite is Decaf's own.
                byte[] wovenBytes = wovenIsland(name);
                refuseRuntime(name, wovenBytes);
                Map<String, String> aborts = handlerEdges.getOrDefault(name, Map.of());
                return new Defined(ClassShapes.abortMethods(wovenBytes, aborts), aborts.isEmpty() ? "JAR" : "JAR handler-edges", false);
            }
            if (set.isGameEdge(name)) {
                // Real signatures (tweaked, so access is what mods link against), never woven:
                // nothing of it runs, so no Mixin on it can change an answer.
                return new Defined(ClassShapes.edge(tweakedBytes(name), this::resolvable), "EDGE-GAME", false);
            }
            if (set.isSlice(name)) {
                byte[] slice = ClassShapes.slice(tweakedBytes(name), set.slices.get(name),
                        set.identities.getOrDefault(name, Set.of()), this::sliceMayCall);
                return new Defined(slice, "SLICE", false);
            }
            String internal = name.replace('.', '/');
            if (definesNeighbour(name)) {
                // Like a game edge: real (tweaked) signatures, aborting initializer and bodies. No
                // body of it runs, so no Mixin on it can change an answer (the neighbour rule's
                // premise is gone), and reaching it counts.
                byte[] raw = jar.classBytes(internal);
                if (raw == null) return null;
                return new Defined(ClassShapes.edge(tweaks == null ? raw : tweaks.apply(internal, raw), this::resolvable), "NEIGHBOUR", false);
            }
            byte[] library = jar.libraryClass(internal);
            if (library != null) return new Defined(library, "LIBRARY", false);
            if (edges.contains(name)) {
                byte[] raw = mods.bytes(internal);
                if (raw != null) return new Defined(ClassShapes.edge(raw, this::resolvable), "EDGE", false);
            }
            Set<String> reached = reachedMods;
            if (reached != null && !reached.contains(name)) {
                byte[] raw = mods.bytes(internal);
                if (raw != null) return new Defined(ClassShapes.edge(raw, this::resolvable), "EDGE unscanned", false);
            }
            byte[] mod = wovenMod(name);
            if (mod != null) return new Defined(mod, "MOD", true);
            byte[] generated = generated(name);
            if (generated != null) return new Defined(generated, "GENERATED", true);
            if (hollow && jar.has(internal)) return new Defined(ClassShapes.hollow(jar.classBytes(internal)), "HOLLOW", false);
        } catch (IOException e) {
            throw new ClassNotFoundException(name, e);
        }
        return null;
    }

    /** Whether {@link #loadClass} takes {@code name} from the parent. */
    boolean fromParent(String name) {
        return !set.definesFromJar(name) && !definesNeighbour(name)
                && getParent().getResource(name.replace('.', '/') + ".class") != null;
    }

    /**
     * What this loader defines for {@code name} once the island is sealed, checked as {@link #define}
     * checks it, or null when loading the name would abort. For names that are not the parent's
     * ({@link #fromParent}); {@link StoredIsland} keeps exactly these.
     */
    Defined settled(String name) {
        try {
            Defined d = bytesFor(name);
            if (d != null && d.checkRuntime()) refuseRuntime(name, d.bytes());
            return d;
        } catch (ClassNotFoundException | RuntimeException | LinkageError e) {
            return null;
        }
    }

    /** Classes Mixin generated for the island ({@code @Local} holders and the like), by binary name. */
    private final Map<String, byte[]> generatedBytes = new ConcurrentHashMap<>();
    private volatile boolean sealed;

    /**
     * The build is over: nothing may weave or generate any more. A weave runs mod and Mixin code
     * that may need the host, and an island call runs inside a host call, where the host answers
     * nothing. Every class the entries reach is woven by now; another one aborts, and counts.
     */
    void seal() {
        sealed = true;
    }

    private byte[] generated(String name) {
        byte[] done = generatedBytes.get(name);
        if (done != null) return done;
        if (sealed) throw new IllegalStateException(name + " was not there when the island was built");
        byte[] out = weaving.generate(name);
        if (out != null) generatedBytes.put(name, out);
        return out;
    }

    /**
     * Whether this loader can load {@code internal} (without initializing it): which supertypes
     * an EDGE class keeps ({@link ClassShapes#edge}).
     */
    private boolean resolvable(String internal) {
        try {
            loadClass(internal.replace('/', '.'), false);
            return true;
        } catch (ClassNotFoundException | LinkageError e) {
            return false;
        }
    }

    /** What a slice's kept body may call: island classes and the JDK. */
    private boolean sliceMayCall(String internal) {
        String binary = internal.replace('/', '.');
        return set.isJarClass(binary) || internal.startsWith("java/");
    }

    /** Woven or mod bytes may never name Decaf's runtime (as {@code ModClassLoader} refuses them). */
    private static void refuseRuntime(String name, byte[] bytes) {
        String runtime = ClassShapes.runtimeReference(bytes);
        if (runtime != null) throw new IllegalStateException("island class " + name + " references Decaf's runtime class " + runtime);
    }

    private Class<?> define(String name, byte[] bytes, String source, boolean checkRuntime) {
        if (checkRuntime) refuseRuntime(name, bytes);
        Class<?> c = defineClass(name, bytes, 0, bytes.length);
        defined.put(name, source + (source.startsWith("JAR") && tweaks != null && tweaks.tweaked.contains(name.replace('.', '/')) ? " tweaked" : ""));
        return c;
    }
}

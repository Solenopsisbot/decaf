package decaf.rt.fabric;

import decaf.rt.Driver;
import decaf.rt.Bridge;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.WeakHashMap;
import java.util.function.Consumer;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;

/** Decaf's resolved Java/Kotlin entrypoint contract. Every declaration gets its own receiver. */
public final class Entrypoints {
    private Entrypoints() {}

    /** The Java built-in's display name from this launch, or no answer outside Fabric. */
    public static String fabricJavaName() {
        return Driver.loader instanceof FabricClassLoader loader ? loader.javaVmName : null;
    }

    /** One entrypoint declaration: its key, value parts, adapter, declaring mod's id and raw definition. */
    private record Declaration(String kind, String className, String method, String adapter, String provider,
            String definition) {}
    private static Declaration[] declarations;
    /**
     * The key of an entry a mod built and has not put in the storage. Compared by identity: a mod
     * may use any key, an empty one and null included.
     */
    @SuppressWarnings("StringOperationCanBeSimplified")
    private static final String NO_KEY = new String("no key");
    /** How many of {@link #declarations} the mods' metadata declares. {@link LoaderStorage} adds the rest. */
    private static int declared;
    private static boolean auditNeedsWeaver;
    private static Object[] instances;
    /**
     * realpack-r5: the instances a container's {@code getEntrypoint()} built for a type other
     * than the slot's stage interface, per slot ({@code EntrypointStorage$NewEntry.instanceMap}:
     * one per requested {@code Class}). The stage interface's instance is {@link #instances}.
     */
    private static Map<Class<?>, Object>[] typed;

    /**
     * A new launch in this JVM starts: what the last one left behind goes. realpack-r5b: a
     * launch's containers and the host lists they pair with belong to that launch; a second
     * launch would otherwise reuse the first one's host carriers (refused as stale) or pair a
     * container with the old declarations. realpack-r9: so do its mods' roots (their zip file
     * systems, {@code JarRoots}), which would otherwise serve the last launch's jar bytes for a
     * jar at the same path. Calls no native, so a test can drive it in a plain JVM.
     */
    /** (jar, presented path) pairs of the server libraries the mod loader holds after the mods. */
    private static String[] libraryJars = {};

    /**
     * {@code --fabric-server-jar}, before each {@code open}: {@code jars} are the declared launch's
     * libraries for the mod loader, with their presented paths. Null without the server jar.
     */
    public static void serverLibraries(String[] jars) {
        libraryJars = jars == null ? new String[0] : jars.clone();
    }

    private static boolean nextNamesProven;

    /**
     * For the next {@code open}: whether the launch's jars are the ones Decaf keeps the names of
     * ({@code loader/launch_classpath.rs}). Unsaid, no name is proven absent.
     */
    public static void launchNamesProven(boolean proven) {
        nextNamesProven = proven;
    }

    public static void resetLaunchState() {
        synchronized (hostContainers) {
            hostContainers.clear();
        }
        containers.clear();
        containerFactory = null;
        containerClass = null;
        realLoader = null;
        UNFINISHED.clear();
        LoaderStorage.reset();
        auditNeedsWeaver = false;
        decaf.rt.sandbox.JarRoots.reset();
        decaf.rt.sandbox.SystemProperties.reset();
        decaf.rt.sandbox.Boundary.reopenConsole();
    }

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted,
                side, mixinRows, rows, "");
    }

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted,
                side, mixinRows, rows, configKey, null);
    }

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey, String loadLate) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted,
                side, mixinRows, rows, configKey, loadLate, false, false, false);
    }

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey, String loadLate, boolean transfer) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted,
                side, mixinRows, rows, configKey, loadLate, false, false, transfer);
    }

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey, String loadLate, boolean pinnedServer,
            boolean emptyServerArguments) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted,
                side, mixinRows, rows, configKey, loadLate, pinnedServer, emptyServerArguments, false);
    }

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey, String loadLate, boolean pinnedServer,
            boolean emptyServerArguments, boolean transfer) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted,
                side, mixinRows, rows, configKey, loadLate, pinnedServer, emptyServerArguments, transfer, false, false, null);
    }

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey, String loadLate, boolean pinnedServer,
            boolean emptyServerArguments, boolean transfer, boolean blockEntities, boolean productionClient, String[] sources) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted, side, mixinRows,
                rows, configKey, loadLate, pinnedServer, emptyServerArguments, transfer, blockEntities,
                productionClient, false, sources, null);
    }

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey, String loadLate, boolean pinnedServer,
            boolean emptyServerArguments, boolean transfer, boolean blockEntities, boolean productionClient,
            String[] sources, byte[] clientVersion) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted,
                side, mixinRows, rows, configKey, loadLate, pinnedServer, emptyServerArguments,
                transfer, blockEntities, productionClient, false, sources, clientVersion, null, null);
    }

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey, String loadLate, boolean pinnedServer,
            boolean emptyServerArguments, boolean transfer, boolean blockEntities, boolean productionClient,
            boolean playClient, String[] sources, byte[] clientVersion) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted,
                side, mixinRows, rows, configKey, loadLate, pinnedServer, emptyServerArguments,
                transfer, blockEntities, productionClient, playClient, sources, clientVersion, null, null);
    }

    /** {@code install} is the declared game folder and {@code launch} the launch's own files in it. */
    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey, String loadLate, boolean pinnedServer,
            boolean emptyServerArguments, boolean transfer, boolean blockEntities, boolean productionClient,
            boolean playClient, String[] sources, byte[] clientVersion, String[] launch, byte[] install) throws Exception {
        open(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted, pluginCounted,
                side, mixinRows, rows, configKey, loadLate, pinnedServer, emptyServerArguments,
                transfer, blockEntities, productionClient, playClient, sources, clientVersion, launch, install,
                false);
    }

    private static int nextLoaderModAt = -1;

    /**
     * For the next {@code open}: how many of its {@code sources} come before Loader's own nested
     * mod ({@code FabricSources.loaderModAt}). Unsaid, any name that mod has stays unknown.
     */
    public static void loaderModAt(int jars) {
        nextLoaderModAt = jars;
    }

    /** {@code clientGameCwd}: {@code user.dir} is the virtual game folder ({@code --fabric-client-game-cwd}). */
    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows, String configKey, String loadLate, boolean pinnedServer,
            boolean emptyServerArguments, boolean transfer, boolean blockEntities, boolean productionClient,
            boolean playClient, String[] sources, byte[] clientVersion, String[] launch, byte[] install,
            boolean clientGameCwd) throws Exception {
        if (clientGameCwd && (!productionClient || !"CLIENT".equals(side))) {
            throw new IllegalArgumentException("client game cwd requires a production Fabric client");
        }
        if (playClient && (!productionClient || !"CLIENT".equals(side))) {
            throw new IllegalArgumentException("play profile requires a production Fabric client");
        }
        int loaderModAt = nextLoaderModAt;
        nextLoaderModAt = -1;
        boolean namesProven = nextNamesProven;
        nextNamesProven = false;
        declarations = new Declaration[rows.length / 6];
        declared = declarations.length;
        instances = new Object[declarations.length];
        @SuppressWarnings("unchecked")
        Map<Class<?>, Object>[] maps = new Map[declarations.length];
        typed = maps;
        for (int i = 0; i < declarations.length; i++) {
            int n = 6 * i;
            declarations[i] = new Declaration(rows[n], rows[n + 1], rows[n + 2], rows[n + 3], rows[n + 4], rows[n + 5]);
        }
        Driver.resetDispatchThread();
        // B1: say the side before Mixin selection runs any mod code (Bridge.dispatchNameExact).
        decaf.rt.Bridge.setDispatchSide(side);
        resetLaunchState();
        auditNeedsWeaver = mixinRows.length != 0;
        decaf.rt.sandbox.ModThreads.clearPluginMods();
        // Stock-launch condition 4: the (b1)/(b2) property tables model a dedicated server only.
        decaf.rt.sandbox.SystemProperties.useLaunchModel(
                "SERVER".equals(side) ? "fabric-server"
                        : playClient ? "fabric-play-client"
                        : productionClient ? "fabric-production-client" : "fabric-client", clientGameCwd);
        if (loadLate != null) decaf.rt.sandbox.SystemProperties.setFabricLoadLate(loadLate);
        // Knot holds the server's libraries after the mods.
        int modJars = jars.length;
        if (libraryJars.length != 0) {
            int mods = jars.length;
            jars = Arrays.copyOf(jars, mods + libraryJars.length / 2);
            for (int i = 0; i < libraryJars.length; i += 2) jars[mods + i / 2] = libraryJars[i];
            if (sources != null) {
                int presented = sources.length;
                sources = Arrays.copyOf(sources, presented + libraryJars.length);
                System.arraycopy(libraryJars, 0, sources, presented, libraryJars.length);
            }
        }
        var loader = knot(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted,
                pluginCounted, side, mixinRows, configKey, pinnedServer, emptyServerArguments, transfer, blockEntities,
                productionClient ? clientVersion : null);
        if (install != null) loader.installFabricSources(sources, launch, install);
        else if (sources != null) loader.installFabricSources(sources);
        if (loader.fabricSources() != null) {
            loader.fabricSources().loaderModAt(loaderModAt);
            loader.fabricSources().modJars(modJars);
        }
        loader.launchNamesProven(namesProven);
        decaf.rt.DfuCodecs.resetSession();
        Driver.loader = loader;
        Thread.currentThread().setContextClassLoader(loader);
        if (decaf.rt.mixin.Counted.isBound()) decaf.rt.WorkerAnswers.readyLoader();
        // H7: Mixin selects every config (and runs plugin onLoad) before the first mod class.
        // A plugin that fails (a refused host answer, an exception) stops the launch like a
        // failed bootstrap: mixinFailure() reports it and no entrypoint runs.
        if (loader.weaving != null) {
            decaf.rt.sandbox.ModThreads.openSelection();
            try {
                try {
                    loader.startWeaving();
                } catch (Throwable t) {
                    // Recorded by the weaver; nothing else to do here.
                }
                // M1: the host's Mixin index follows the launch's selection before anything asks it
                // (the deferred handlers below, and whatever checks the selection before slot 0).
                // Null when selection failed: the launch reports that, and nothing is installed.
                loader.weaving.publishDecisions();
            } finally {
                // Publish all decisions before waiting for delayed config saves.
                // The bootstrap file epoch is applied only after this open.
                decaf.rt.sandbox.ModThreads.closeSelection();
            }
            // realpack-r16: the deferred async-write handlers config selection queued
            // (zfastnoise's plugin saves through nightconfig), before the first entrypoint.
            if (DRAIN != null) {
                try {
                    DRAIN.invokeExact();
                } catch (Throwable t) {
                    // A handler's failure is counted inside; nothing escapes but a VM error.
                }
            }
        } else if (mixinRows.length == 0 && decaf.rt.mixin.Counted.isBound()) {
            // P3: a launch with zero declared Mixin configs has a known empty selection, not None.
            // Standalone Java test probes (LoaderProbe, fabric_entrypoints, TransferSessions) call
            // Entrypoints.open with no JNI bridge registered, so Counted.isBound() is false there.
            decaf.rt.mixin.Counted.decided(new String[0]);
        }
    }

    /** H7: why Mixin's config selection failed, or null (docs/hotspot/mixin.md, "Failure model"). */
    public static String mixinFailure() {
        var weaving = ((FabricClassLoader) Driver.loader).weaving;
        return weaving == null ? null : weaving.failure();
    }

    /** H7: classes whose load the Mixin weave counts, one entry per load (docs/hotspot/mixin.md). */
    public static String[] mixinCounts() {
        var weaving = ((FabricClassLoader) Driver.loader).weaving;
        return weaving == null ? new String[0] : weaving.counts();
    }

    /** {@link decaf.rt.mixin.Weaving#applicationCode}: none without a selected Mixin config. */
    public static String[] applicationCode() {
        var weaving = ((FabricClassLoader) Driver.loader).weaving;
        return weaving == null ? new String[0] : weaving.applicationCode();
    }

    /** H7: the weave's JSON summary, or null when the real Mixin does not run. */
    public static String mixinSummary() {
        var weaving = ((FabricClassLoader) Driver.loader).weaving;
        return weaving == null ? null : weaving.summary();
    }

    public static int[] refusedCounts() {
        return ((FabricClassLoader) Driver.loader).refusedCounts();
    }

    private static Object instance(int slot, MethodHandles.Lookup lookup, Class<?> cls) throws Throwable {
        synchronized (declarations[slot]) {
            if (instances[slot] == null) {
                Object made = kotlinObject(declarations[slot], cls);
                if (made == null) made = lookup.findConstructor(cls, MethodType.methodType(void.class)).invoke();
                if (instances[slot] == null) instances[slot] = made;
            }
            return instances[slot];
        }
    }

    /**
     * {@code FabricLoader.getEntrypoints(kind, type)} as a mod calls it ({@code FabricClassLoader}
     * rewrites the call here). Fabric Loader 0.20.1's {@code EntrypointStorage.getEntrypoints}:
     * {@code Collections.emptyList()} for a key without entries (its {@code entryMap} is a
     * {@code HashMap}, so a null key has some only if a mod put them there), otherwise a new list of each entry's
     * {@code getOrCreate(type)}, which is {@link #entrypoint}'s answer. Every failure refuses
     * (Fabric collects them into an {@code EntrypointException}, which Decaf does not build).
     */
    public static List<?> getEntrypoints(Object loader, String kind, Class<?> type) throws Throwable {
        if (!real(loader, "getEntrypoints")) {
            return (List<?>) call(Class.forName(FABRIC_LOADER, false, Driver.loader)
                    .getMethod("getEntrypoints", String.class, Class.class), loader, kind, type);
        }
        var slots = slotsOf(kind);
        if (slots.isEmpty()) return Collections.emptyList();
        var result = new ArrayList<>(slots.size());
        for (int slot : slots) result.add(entrypoint(slot, type));
        return result;
    }

    /**
     * {@code FabricLoader.invokeEntrypoints(name, type, invoker)} as a mod calls it
     * ({@code FabricClassLoader} rewrites both API and legacy spellings here). Matches Fabric
     * Loader 0.20.1 {@code FabricLoaderImpl.invokeEntrypoints} bytecode: returns immediately when
     * {@code name} has no entries ({@code null} included), otherwise iterates
     * {@link #getEntrypointContainers}, passes each {@code getEntrypoint()} to {@code invoker},
     * and collects non-refusal {@code Throwable}s into a single {@code RuntimeException}
     * ({@code ExceptionUtil.gatherExceptions}). Sandbox {@link decaf.rt.Refused} exceptions are
     * never swallowed or wrapped.
     */
    @SuppressWarnings("unchecked")
    public static <T> void invokeEntrypoints(Object loader, String name, Class<T> type,
            Consumer<? super T> invoker) throws Throwable {
        if (!real(loader, "invokeEntrypoints",
                "(Ljava/lang/String;Ljava/lang/Class;Ljava/util/function/Consumer;)V")) {
            call(Class.forName(FABRIC_LOADER, false, Driver.loader)
                    .getMethod("invokeEntrypoints", String.class, Class.class, Consumer.class),
                    loader, name, type, invoker);
            return;
        }
        if (slotsOf(name).isEmpty()) return;
        List<?> cs = getEntrypointContainers(loader, name, type);
        RuntimeException gathered = null;
        for (Object c : cs) {
            try {
                invoker.accept((T) containerGetEntrypoint(c));
            } catch (decaf.rt.Refused refused) {
                throw refused;
            } catch (Throwable t) {
                // Matches Fabric Loader 0.20.1 `ExceptionUtil.gatherExceptions`: unwrap
                // `WrappedException`, `UncheckedIOException`, `ExecutionException` and
                // `CompletionException` recursively, and skip suppressed duplicates by `equals`.
                // (`fabric.debug.throwDirectly` is never set in Decaf launches.)
                Throwable unwrapped = unwrapException(t);
                if (unwrapped instanceof decaf.rt.Refused refused) {
                    throw refused;
                }
                if (gathered == null) {
                    String providerId = (String) call(
                            Class.forName("net.fabricmc.loader.api.metadata.ModMetadata", false, Driver.loader)
                                    .getMethod("getId"),
                            call(Class.forName("net.fabricmc.loader.api.ModContainer", false, Driver.loader)
                                    .getMethod("getMetadata"), containerGetProvider(c)));
                    String def = containerGetDefinition(c);
                    gathered = new RuntimeException(
                            String.format("Could not execute entrypoint stage '%s' due to errors, provided by '%s' at '%s'!",
                                    name, providerId, def),
                            unwrapped);
                } else if (unwrapped != gathered) {
                    boolean duplicate = false;
                    for (Throwable existing : gathered.getSuppressed()) {
                        if (unwrapped.equals(existing)) {
                            duplicate = true;
                            break;
                        }
                    }
                    if (!duplicate) gathered.addSuppressed(unwrapped);
                }
            }
        }
        if (gathered != null) throw gathered;
    }

    /** Fabric Loader 0.20.1 {@code ExceptionUtil.unwrap}: recursively unwraps wrapper throwables. */
    private static Throwable unwrapException(Throwable t) {
        if (t.getClass().getName().equals("net.fabricmc.loader.impl.util.ExceptionUtil$WrappedException")
                || t instanceof java.io.UncheckedIOException
                || t instanceof java.util.concurrent.ExecutionException
                || t instanceof java.util.concurrent.CompletionException) {
            Throwable cause = t.getCause();
            if (cause != null) return unwrapException(cause);
        }
        return t;
    }

    /**
     * The entries of {@code kind}, in storage order. A null kind has none until a mod holds the
     * loader's map and puts some under its null key.
     */
    private static List<Integer> slotsOf(String kind) {
        var live = LoaderStorage.slots(kind);
        return live != null ? live : declaredSlots(kind);
    }

    /** The mods' own declarations of {@code kind}, in storage order. */
    static List<Integer> declaredSlots(String kind) {
        var slots = new ArrayList<Integer>();
        for (int i = 0; i < declared; i++) {
            if (declarations[i].kind.equals(kind)) slots.add(i);
        }
        return slots;
    }

    static int declaredCount() {
        return declared;
    }

    static String kind(int slot) {
        return declarations[slot].kind;
    }

    static String providerId(int slot) {
        return declarations[slot].provider;
    }

    /** Whether {@code loader} is this launch's {@code FabricLoaderImpl.INSTANCE}. */
    static boolean launchLoader(Object loader) throws Throwable {
        return loader != null && real(loader, "getEntrypoints");
    }

    /**
     * {@link LoaderStorage}: an entry a mod built for Fabric's own adapter. It has no key until it
     * is in the storage ({@link #adopt}).
     */
    static int declare(String className, String method, String provider, String definition) {
        int slot = declarations.length;
        var rows = java.util.Arrays.copyOf(declarations, slot + 1);
        rows[slot] = new Declaration(NO_KEY, className, method, "default", provider, definition);
        instances = java.util.Arrays.copyOf(instances, slot + 1);
        typed = java.util.Arrays.copyOf(typed, slot + 1);
        declarations = rows;
        return slot;
    }

    /** The entry of {@code slot} is under {@code kind}. False if it is under another key too. */
    static boolean adopt(int slot, String kind) {
        var row = declarations[slot];
        if (row.kind == NO_KEY) {
            declarations[slot] = new Declaration(kind, row.className, row.method, row.adapter, row.provider, row.definition);
            return true;
        }
        return Objects.equals(row.kind, kind);
    }

    /**
     * What a mod added to {@code kind} through the loader's storage, for the driver to run after
     * the declared entries: slot, class, method (empty for a class) and provider of each. Asked at
     * the start of the stage, when {@code FabricLoaderImpl.invokeEntrypoints} copies the list.
     */
    public static String[] added(String kind) {
        var rows = new ArrayList<String>();
        for (int slot : slotsOf(kind)) {
            if (slot < declared) continue;
            var row = declarations[slot];
            Collections.addAll(rows, Integer.toString(slot), row.className, row.method, row.provider);
        }
        return rows.toArray(new String[0]);
    }

    /** {@code container.getMetadata().getId()}. */
    static String modId(Object container) throws Throwable {
        Method getMetadata = Class.forName("net.fabricmc.loader.api.ModContainer", false, Driver.loader)
                .getMethod("getMetadata");
        Method getId = Class.forName("net.fabricmc.loader.api.metadata.ModMetadata", false, Driver.loader)
                .getMethod("getId");
        return (String) call(getId, call(getMetadata, container));
    }

    /**
     * Fabric's own adapter. The row carries the name 0.20.1's metadata answers: {@code "default"}
     * for a declaration without {@code adapter} (realpack-r6 NB2: an explicit {@code ""} is not
     * Fabric's adapter, and setup has already refused it, {@code loader/fabric.rs}).
     */
    private static boolean defaultAdapter(String adapter) {
        return adapter.equals("default");
    }

    /**
     * fabric-language-kotlin's own adapter. A row names any adapter but {@code default} as
     * {@code name=class}, the class its mod's {@code languageAdapters} maps the name to
     * ({@code loader/fabric.rs}), so a mod's own adapter called {@code kotlin} is not this one.
     */
    private static boolean kotlinAdapter(String adapter) {
        return adapter.equals("kotlin=" + KotlinEntrypoints.ADAPTER)
                && Driver.loader instanceof FabricClassLoader fabric && fabric.pinnedKotlinAdapter();
    }

    /** The name the metadata spells for a row's adapter. */
    private static String adapterName(String adapter) {
        int end = adapter.lastIndexOf('=');
        return end < 0 ? adapter : adapter.substring(0, end);
    }

    /**
     * The Kotlin {@code object} a lifecycle entry of fabric-language-kotlin's adapter names, which
     * its stage method runs on (constructing the class would run it on a second instance). Null for
     * any other entry, whose class is constructed.
     */
    private static Object kotlinObject(Declaration row, Class<?> cls) throws ReflectiveOperationException {
        if (!kotlinAdapter(row.adapter)) return null;
        Field field = KotlinEntrypoints.objectField(cls);
        return field == null ? null : field.get(null);
    }

    /**
     * The key of {@link #hostContainers}: a query's key and requested type, either of which may
     * be null (Fabric's {@code entryMap} is a {@code HashMap}, and the type is only used by
     * {@code getEntrypoint()}). A record compares both with {@code Objects.equals}.
     */
    private record Query(String kind, Class<?> type) {}

    /** The host's container lists per query: see {@link #getEntrypointContainers}. */
    private static final Map<Query, List<?>> hostContainers = new HashMap<>();

    /**
     * The containers this JVM built, each with what it answers. Keyed by the container object
     * itself: its class is the shim {@code EntrypointContainerImpl}, which {@link #containerFactory}
     * checked inherits {@code Object}'s identity {@code equals} and {@code hashCode}, so a
     * {@code WeakHashMap} is an identity map here and runs no mod code.
     */
    private static final Map<Object, Container> containers = Collections.synchronizedMap(new WeakHashMap<>());

    /**
     * One container's answers: the host container it pairs with or, without one, its provider; its
     * declaration and its type.
     */
    private record Container(Object host, Object provider, int slot, Class<?> type) {}

    /** Builds a bare {@code EntrypointContainerImpl} shim object, or null: see {@link #containerFactory}. */
    private static volatile MethodHandle containerFactory;
    /** The shim class {@link #containerFactory} builds. */
    private static volatile Class<?> containerClass;

    private static final String CONTAINER_IMPL = "net.fabricmc.loader.impl.entrypoint.EntrypointContainerImpl";
    private static final String CONTAINER_API = "net.fabricmc.loader.api.entrypoint.EntrypointContainer";

    /**
     * realpack-r5b: the factory of the objects {@link #getEntrypointContainers} hands out, or null
     * when this run's shims cannot make them exact. Every container Fabric Loader 0.20.1 hands out
     * is a {@code new EntrypointContainerImpl(...)} ({@code EntrypointStorage.getEntrypointContainers}).
     * That class is {@code public final}, extends {@code Object}, implements only
     * {@code EntrypointContainer}, and declares none of {@code equals}, {@code hashCode} and
     * {@code toString} (0.20.1 bytecode). A bare object of the production shim of that class
     * (its {@code (Marker)} constructor runs only {@code Object.<init>}) is then exactly such an
     * object to everything the JVM answers itself: {@code getClass()}, {@code instanceof} and a
     * cast, {@code equals}, {@code hashCode} and {@code toString} ({@code Class@hash}). Its three
     * methods are dispatched by {@link #containerGetEntrypoint} and its siblings, to which
     * {@code FabricClassLoader} rewrites a mod's calls.
     *
     * <p>Allow-list: the class must be that shim (defined by the runtime's parent, with the
     * private-chain constructor only {@code ShimGen} emits) and have exactly that shape. Otherwise
     * the query stays the host's, whose {@code getEntrypoint()} is counted.
     */
    private static MethodHandle containerFactory() {
        MethodHandle factory = containerFactory;
        if (factory != null) return factory;
        try {
            Class<?> impl = Class.forName(CONTAINER_IMPL, false, Driver.loader);
            Class<?> api = Class.forName(CONTAINER_API, false, Driver.loader);
            int modifiers = impl.getModifiers();
            boolean shape = impl.getClassLoader() == Driver.loader.getParent()
                    && Modifier.isPublic(modifiers) && Modifier.isFinal(modifiers)
                    && impl.getSuperclass() == Object.class
                    && java.util.Arrays.equals(impl.getInterfaces(), new Class<?>[] {api});
            for (String name : new String[] {"equals", "hashCode", "toString"}) {
                for (Method m : impl.getDeclaredMethods()) {
                    if (m.getName().equals(name)) shape = false;
                }
            }
            if (!shape) return null;
            impl.getDeclaredConstructor(decaf.rt.Marker.class);
            factory = MethodHandles.privateLookupIn(impl, MethodHandles.lookup())
                    .findConstructor(impl, MethodType.methodType(void.class, decaf.rt.Marker.class))
                    .asType(MethodType.methodType(Object.class, decaf.rt.Marker.class));
            containerClass = impl;
            containerFactory = factory;
            return factory;
        } catch (ReflectiveOperationException | LinkageError e) {
            return null;
        }
    }

    /**
     * realpack-r5: {@code FabricLoader.getEntrypointContainers(kind, type)} as a mod calls it
     * ({@code FabricClassLoader} rewrites the call here). Fabric Loader 0.20.1's
     * {@code EntrypointStorage}: {@code Collections.emptyList()} for a key without entries (a
     * null key has none before a mod adds one), otherwise a new {@code ArrayList} of new containers, the key's entries
     * in mod-id order, then declaration order. The host answers the entries; each is paired with
     * its declaration, and crosses as a new bare {@code EntrypointContainerImpl} (see
     * {@link #containerFactory}). Its {@code getEntrypoint()} builds the instance in this JVM as
     * Fabric's does ({@link #entrypoint}); {@code getProvider()} and {@code getDefinition()} are
     * the host container's answers. A pairing Decaf cannot show (another count, another
     * provider) refuses. A null type is kept for {@code getEntrypoint()}, where Fabric fails.
     */
    public static List<?> getEntrypointContainers(Object loader, String kind, Class<?> type) throws Throwable {
        boolean real = real(loader, "getEntrypointContainers");
        Class<?> api = Class.forName(FABRIC_LOADER, false, Driver.loader);
        Method query = api.getMethod("getEntrypointContainers", String.class, Class.class);
        // realpack-r6 NB7: another loader (a mod's own `FabricLoader`) answers its own method; the
        // host lists cached below are this launch's loader's.
        if (!real) return (List<?>) call(query, loader, kind, type);
        MethodHandle factory = containerFactory();
        // Without an exact container class the query is the host's (`getEntrypoint()` counted).
        if (factory == null) return (List<?>) call(query, loader, kind, type);
        if (LoaderStorage.slots(kind) != null) return storedContainers(loader, kind, type, factory);
        // `entryMap.get(null)` is null: no JSON key is, and no mod holds the map.
        if (kind == null) return Collections.emptyList();
        // The host's containers cross once per key and type: they are never canonical, so a
        // second crossing of an equal handle would alias one host object onto two (the bridge
        // refuses that). Their facts are fixed; this call's list and containers stay new.
        List<?> host;
        var key = new Query(kind, type);
        synchronized (hostContainers) {
            host = hostContainers.get(key);
            if (host == null) {
                host = (List<?>) call(query, loader, kind, type);
                // Copied by iteration: `List.copyOf` would ask the host list for `toArray()`.
                var copy = new ArrayList<Object>();
                for (Object container : host) copy.add(container);
                host = copy;
                if (!host.isEmpty()) hostContainers.put(key, host);
            }
        }
        var slots = slotsOf(kind);
        if (slots.size() != host.size()) {
            throw Bridge.refuse("getEntrypointContainers(" + kind + "): " + host.size() + " containers, "
                    + slots.size() + " declarations");
        }
        if (slots.isEmpty()) return Collections.emptyList();
        Class<?> containerType = Class.forName(CONTAINER_API, false, Driver.loader);
        Method getProvider = containerType.getMethod("getProvider");
        Method getMetadata = Class.forName("net.fabricmc.loader.api.ModContainer", false, Driver.loader)
                .getMethod("getMetadata");
        Method getId = Class.forName("net.fabricmc.loader.api.metadata.ModMetadata", false, Driver.loader)
                .getMethod("getId");
        var result = new ArrayList<Object>(host.size());
        int i = 0;
        for (Object container : host) {
            int slot = slots.get(i++);
            Object id = call(getId, call(getMetadata, call(getProvider, container)));
            if (!declarations[slot].provider.equals(id)) {
                throw Bridge.refuse("getEntrypointContainers(" + kind + "): container of " + id + " at the declaration of "
                        + declarations[slot].provider);
            }
            Object made = (Object) factory.invokeExact((decaf.rt.Marker) null);
            containers.put(made, new Container(container, null, slot, type));
            result.add(made);
        }
        return result;
    }

    /**
     * {@link #getEntrypointContainers} once a mod holds the loader's map ({@link LoaderStorage}).
     * The host does not know what was added, so the providers come from the entries themselves:
     * an added one keeps the container it was built with, and a declared one has its mod's.
     */
    private static List<?> storedContainers(Object loader, String kind, Class<?> type, MethodHandle factory)
            throws Throwable {
        var slots = slotsOf(kind);
        if (slots.isEmpty()) return Collections.emptyList();
        Method getModContainer = Class.forName(FABRIC_LOADER, false, Driver.loader)
                .getMethod("getModContainer", String.class);
        var result = new ArrayList<Object>(slots.size());
        for (int slot : slots) {
            Object provider = LoaderStorage.provider(slot);
            if (provider == null) {
                provider = ((java.util.Optional<?>) call(getModContainer, loader, declarations[slot].provider))
                        .orElseThrow(() -> Bridge.refuse("getEntrypointContainers(" + kind + "): no container of "
                                + declarations[slot].provider));
            }
            Object made = (Object) factory.invokeExact((decaf.rt.Marker) null);
            containers.put(made, new Container(null, provider, slot, type));
            result.add(made);
        }
        return result;
    }

    /**
     * Only the full standalone server command has a verified pair of argument arrays.
     * The pinned provider returns a fresh String[] for either flag. Another receiver
     * still dispatches to its own override with the original boolean.
     */
    public static String[] getLaunchArguments(Object loader, boolean sanitize) throws Throwable {
        Objects.requireNonNull(loader);
        if (decaf.rt.Placeholders.isPlaceholder(loader)) {
            throw decaf.rt.Placeholders.used(loader,
                    "net/fabricmc/loader/api/FabricLoader#getLaunchArguments(Z)[Ljava/lang/String;");
        }
        // The loader is a carrier or, on the exact surface, a bare shim. A mod's own loader is neither.
        if ((loader instanceof decaf.rt.HostCarrier || loader.getClass().getName().equals(LOADER_IMPL))
                && decaf.rt.Bridge.queryFabricLaunchArguments(loader)) {
            return new String[0];
        }
        return (String[]) call(Class.forName(FABRIC_LOADER, false, Driver.loader)
                .getMethod("getLaunchArguments", boolean.class), loader, sanitize);
    }

    private static final String FABRIC_LOADER = "net.fabricmc.loader.api.FabricLoader";
    private static final String LOADER_IMPL = "net.fabricmc.loader.impl.FabricLoaderImpl";

    /** This launch's {@code FabricLoader.getInstance()} (a pinned host object), once asked. */
    private static volatile Object realLoader;

    /**
     * realpack-r6 (NB4, NB7): whether a rewritten query's receiver is this launch's loader. A
     * counted call's placeholder is refused as the boundary refuses any use of one; a null
     * receiver throws the original call's {@code NullPointerException}.
     */
    private static boolean real(Object loader, String name) throws Throwable {
        return real(loader, name, "(Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;");
    }

    private static boolean real(Object loader, String name, String desc) throws Throwable {
        Objects.requireNonNull(loader);
        if (decaf.rt.Placeholders.isPlaceholder(loader)) {
            throw decaf.rt.Placeholders.used(loader, "net/fabricmc/loader/api/FabricLoader#" + name + desc);
        }
        Object real = realLoader;
        if (real == null) {
            real = call(Class.forName(FABRIC_LOADER, false, Driver.loader).getMethod("getInstance"), null);
            realLoader = real;
        }
        return loader == real;
    }

    /** A container {@link #getEntrypointContainers} built, or null for any other receiver. */
    private static Container own(Object receiver) {
        Class<?> impl = containerClass;
        // `getClass()` first: a receiver of another class (a mod's own `EntrypointContainer`)
        // never reaches the map, whose lookup would run its `hashCode`.
        return receiver != null && impl != null && receiver.getClass() == impl ? containers.get(receiver) : null;
    }

    /** {@code name()} of {@code EntrypointContainer} on {@code receiver}, dispatched as the JVM would. */
    private static Object virtual(String name, Object receiver) throws Throwable {
        Objects.requireNonNull(receiver);
        return call(Class.forName(CONTAINER_API, false, Driver.loader).getMethod(name), receiver);
    }

    /**
     * realpack-r5b: a mod's {@code EntrypointContainer.getEntrypoint()} (or
     * {@code EntrypointContainerImpl.getEntrypoint()}), rewritten here by {@code FabricClassLoader}.
     * One of {@link #getEntrypointContainers}' containers answers {@link #entrypoint}, holding the
     * container's monitor as the {@code synchronized} original does; any other receiver is
     * dispatched to its own method. A container reached another way (reflection, a method
     * reference) runs the shim's method, which the host counts.
     */
    public static Object containerGetEntrypoint(Object receiver) throws Throwable {
        Container own = own(receiver);
        if (own == null) return virtual("getEntrypoint", receiver);
        synchronized (receiver) {
            return entrypoint(own.slot, own.type);
        }
    }

    /** {@link #containerGetEntrypoint}'s sibling for {@code getProvider()}: the host container's. */
    public static Object containerGetProvider(Object receiver) throws Throwable {
        Container own = own(receiver);
        if (own == null) return virtual("getProvider", receiver);
        return own.host == null ? own.provider : virtual("getProvider", own.host);
    }

    /** {@link #containerGetEntrypoint}'s sibling for {@code getDefinition()}: exact JSON value for own containers. */
    public static String containerGetDefinition(Object receiver) throws Throwable {
        Container own = own(receiver);
        if (own != null) return declarations[own.slot].definition;
        return (String) virtual("getDefinition", receiver);
    }

    /** {@code method} on {@code receiver}, with what it throws rethrown as itself. */
    private static Object call(Method method, Object receiver, Object... args) throws Throwable {
        try {
            return method.invoke(receiver, args);
        } catch (InvocationTargetException e) {
            throw e.getCause();
        }
    }

    /**
     * {@code EntrypointContainerImpl.getEntrypoint()}: {@code EntrypointStorage$NewEntry.getOrCreate(type)},
     * one instance per entry and requested type, built by {@code DefaultLanguageAdapter.create}
     * (Fabric Loader 0.20.1 bytecode): {@code Class.forName(name, true, target loader)}, then for
     * a class-only value {@code type.isAssignableFrom(c)} and {@code c.getDeclaredConstructor().newInstance()}.
     * That last call is made here the same way: reflectively, from a class of another package and
     * loader, so the JVM applies the same access checks (a public class, a public constructor).
     * The stage interface of a lifecycle key shares the lifecycle's instance; one the lifecycle
     * built that {@code create} could not have built refuses.
     *
     * <p>A class-only value of fabric-language-kotlin's adapter is {@link #kotlinEntrypoint}'s.
     *
     * <p>Allow-list: another adapter (a mod's own named {@code "kotlin"} included), a
     * method value outside preLaunch, a null type, a class outside the mod set (except
     * the bundled MixinExtras bootstrap below), and every failure
     * (Fabric's {@code LanguageAdapterException} in an {@code EntrypointException}, which Decaf
     * does not build) refuse.
     */
    private static Object entrypoint(int slot, Class<?> type) throws Throwable {
        // NewEntry.getOrCreate locks one declaration, including across requested
        // types. A constructor can query another entry on a different thread.
        synchronized (declarations[slot]) {
            return getOrCreate(slot, type);
        }
    }

    private static Object getOrCreate(int slot, Class<?> type) throws Throwable {
        var row = declarations[slot];
        String where = "getEntrypoint() of " + row.kind + " " + row.className
                + (row.method.isEmpty() ? "" : "::" + row.method);
        boolean kotlin = row.method.isEmpty() && kotlinAdapter(row.adapter);
        if (!kotlin && !defaultAdapter(row.adapter)) {
            throw Bridge.refuse(where + ": language adapter " + adapterName(row.adapter));
        }
        if (type == null) throw Bridge.refuse(where + ": no requested type");
        boolean stage = type.getName().equals(stageInterface(row.kind));
        if (kotlin) return kotlinEntrypoint(slot, row, type, stage, where);
        Object made = stage ? instances[slot] : typed[slot] == null ? null : typed[slot].get(type);
        if (stage && "preLaunch".equals(row.kind)) {
            try {
                if (type != Class.forName(stageInterface(row.kind), false, Entrypoints.class.getClassLoader())) {
                    throw Bridge.refuse(where + ": not the loader's PreLaunchEntrypoint");
                }
                if (made != null) return made;
                made = preLaunchReceiver(row, type, where);
                // NewEntry.getOrCreate uses putIfAbsent. Construction may have
                // reentered getEntrypoints and completed this slot first.
                if (instances[slot] == null) instances[slot] = made;
                return instances[slot];
            } catch (decaf.rt.Refused refused) {
                throw refused;
            } catch (Throwable t) {
                throw Bridge.refuse(where + ": " + Driver.describe(t));
            }
        }
        Class<?> cls;
        try {
            cls = Class.forName(row.className, true, Driver.loader);
        } catch (Throwable t) {
            throw Bridge.refuse(where + ": " + Driver.describe(t));
        }
        if (cls.getClassLoader() != Driver.loader) {
            throw Bridge.refuse(where + ": entrypoint class outside the selected mod set");
        }
        if (!row.method.isEmpty()) {
            Field field = findDeclaredField(cls, row.method);
            if (field == null) {
                throw Bridge.refuse(where + ": a member value");
            }
            String problem = fieldEntrypointProblem(cls, row.className + "::" + row.method, field, type);
            if (problem != null) {
                throw Bridge.refuse(where + ": " + problem);
            }
            if (made != null) return made;
            try {
                made = field.get(null);
            } catch (Throwable t) {
                throw Bridge.refuse(where + ": " + Driver.describe(t));
            }
            if (stage) {
                instances[slot] = made;
            } else {
                if (typed[slot] == null) typed[slot] = new HashMap<>();
                typed[slot].put(type, made);
            }
            return made;
        }
        if (!type.isAssignableFrom(cls)) {
            throw Bridge.refuse(where + ": Class " + cls.getName() + " cannot be cast to " + type.getName() + "!");
        }
        Constructor<?> constructor;
        try {
            constructor = cls.getDeclaredConstructor();
        } catch (NoSuchMethodException e) {
            throw Bridge.refuse(where + ": " + Driver.describe(e));
        }
        // `canAccess` is caller-sensitive: the caller is this class, as for `newInstance` below.
        if (!constructor.canAccess(null)) {
            throw Bridge.refuse(where + ": IllegalAccessException: the class or its no-argument constructor is not public");
        }
        if (made != null) return made;
        try {
            made = constructor.newInstance();
        } catch (Throwable t) {
            throw Bridge.refuse(where + ": " + Driver.describe(t));
        }
        if (stage) {
            instances[slot] = made;
        } else {
            if (typed[slot] == null) typed[slot] = new HashMap<>();
            typed[slot].put(type, made);
        }
        return made;
    }

    /**
     * {@code KotlinAdapter.create} for a class-only value ({@link KotlinEntrypoints}), kept per
     * entry and requested type as {@link #getOrCreate} does. The object's field and the
     * constructor are used from another package without {@code setAccessible}, as kotlin-reflect
     * uses them, so the JVM applies the same access checks.
     */
    private static Object kotlinEntrypoint(int slot, Declaration row, Class<?> type, boolean stage, String where) {
        try {
            Class<?> cls = Class.forName(row.className, false, Driver.loader);
            if (cls.getClassLoader() != Driver.loader) {
                throw Bridge.refuse(where + ": entrypoint class outside the selected mod set");
            }
            Class.forName(row.className, true, Driver.loader);
            if (!type.isAssignableFrom(cls)) {
                throw Bridge.refuse(where + ": Class " + cls.getName() + " cannot be cast to " + type.getName() + "!");
            }
            Field field = KotlinEntrypoints.objectField(cls);
            Constructor<?> constructor = field == null ? KotlinEntrypoints.constructor(cls) : null;
            if (!(field == null ? constructor.canAccess(null) : field.canAccess(null))) {
                throw Bridge.refuse(where + ": IllegalAccessException: the class or its "
                        + (field == null ? "no-argument constructor" : "object instance") + " is not public");
            }
            // NewEntry.getOrCreate uses putIfAbsent: initialization or construction may have
            // reentered this entry and completed it.
            Object made = stage ? instances[slot] : typed[slot] == null ? null : typed[slot].get(type);
            if (made != null) return made;
            made = field == null ? constructor.newInstance() : field.get(null);
            if (made == null) throw Bridge.refuse(where + ": the object instance is null");
            if (stage) {
                if (instances[slot] == null) instances[slot] = made;
                return instances[slot];
            }
            if (typed[slot] == null) typed[slot] = new HashMap<>();
            Object first = typed[slot].putIfAbsent(type, made);
            return first == null ? made : first;
        } catch (decaf.rt.Refused refused) {
            throw refused;
        } catch (Throwable t) {
            throw Bridge.refuse(where + ": " + Driver.describe(t));
        }
    }

    // Bind the optional H6 hook in the trusted runtime loader. Only its absence
    // disables it. A present but broken hook is an initialization failure.
    private static final MethodHandle BEFORE, AFTER, COUNT, COUNT_AUDITED, DRAIN;
    static {
        MethodHandle before = null, after = null, count = null, countAudited = null, drain = null;
        try {
            var boundary = Class.forName("decaf.rt.sandbox.Boundary", false, Entrypoints.class.getClassLoader());
            before = MethodHandles.publicLookup().findStatic(boundary, "refusalCount", MethodType.methodType(int.class));
            after = MethodHandles.publicLookup().findStatic(boundary, "refusalAt", MethodType.methodType(String.class,int.class));
            count = MethodHandles.publicLookup().findStatic(boundary, "countTrusted",
                    MethodType.methodType(void.class, String.class, String.class, String.class));
            countAudited = MethodHandles.publicLookup().findStatic(boundary, "countAuditedTrusted",
                    MethodType.methodType(String.class, String.class, String.class, String.class, int.class, String[].class));
            var asyncFiles = Class.forName("decaf.rt.sandbox.AsyncFiles", false, Entrypoints.class.getClassLoader());
            drain = MethodHandles.publicLookup().findStatic(asyncFiles, "drainAtStepEnd", MethodType.methodType(void.class));
        } catch (ClassNotFoundException absent) {
            // Standalone runtime without H6.
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
        BEFORE = before;
        AFTER = after;
        COUNT = count;
        COUNT_AUDITED = countAudited;
        DRAIN = drain;
    }

    /** The package every Fabric API module's classes live in; see {@link #hostShim}. */
    private static final String FABRIC_API_PACKAGE = "net.fabricmc.fabric.";

    /**
     * Real pack: whether {@code cls}, the class an entrypoint names, is one of the host's
     * generated Fabric API shims, so its entrypoint is counted rather than refused. All three
     * conditions are an allow-list:
     * <ul>
     * <li>the name is in Fabric API's package ({@code net.fabricmc.fabric.}), which
     * {@code FabricClassLoader} delegates parent-first, so a nested Fabric API module's own copy
     * of the class never loads and the host's stands in for it;</li>
     * <li>the class was defined by the runtime's parent (the host shims jar), not by the mod
     * loader or the JDK;</li>
     * <li>it declares the private-chain constructor {@code (decaf.rt.Marker)} that only
     * {@code ShimGen} emits, so it is a generated shim whose every method routes to the host.</li>
     * </ul>
     * Anything else that resolves outside the mod set still refuses.
     */
    private static boolean hostShim(Class<?> cls) {
        if (!cls.getName().startsWith(FABRIC_API_PACKAGE) || cls.getClassLoader() != Driver.loader.getParent()) {
            return false;
        }
        try {
            cls.getDeclaredConstructor(decaf.rt.Marker.class);
            return true;
        } catch (NoSuchMethodException e) {
            return false;
        }
    }

    /**
     * Realpack-r20 measurement hook ({@code DECAF_FABRIC_API_AUDIT_LOG}): say why an audited
     * entrypoint set the epoch, on stderr when the value is {@code 1}, else appended to the file
     * it names (the bench keeps only a stderr tail). A failed write is ignored.
     */
    private static final String AUDIT_LOG = System.getenv("DECAF_FABRIC_API_AUDIT_LOG");

    private static void auditLog(String line) {
        if (AUDIT_LOG.equals("1")) {
            System.err.println(line);
            return;
        }
        try (var out = new java.io.FileWriter(AUDIT_LOG, true)) {
            out.write(line + "\n");
        } catch (java.io.IOException ignored) {
            // measurement only
        }
    }

    /**
     * Realpack-r20: the launch's mixin rows for the audit ({@code Weaving.auditRows}): none when
     * the launch has no Mixin config, null when they are not known.
     */
    private static String[] auditRows() {
        if (!(Driver.loader instanceof FabricClassLoader fabric)) return null;
        if (fabric.weaving == null) return auditNeedsWeaver ? null : new String[0];
        return fabric.weaving.auditRows();
    }

    private static boolean entityOwnerKnown(String owner) {
        return Driver.loader == null || (Driver.loader instanceof FabricClassLoader fabric
                && (!auditNeedsWeaver || fabric.weaving != null) && fabric.entityOwnerKnown(owner));
    }

    private static boolean beaconAccessorRouted(String mixin) {
        return Driver.loader instanceof FabricClassLoader fabric && fabric.beaconAccessorRouted(mixin);
    }

    private static boolean giftAccessorRouted(String mixin) {
        return Driver.loader instanceof FabricClassLoader fabric && fabric.giftAccessorRouted(mixin);
    }

    private static boolean entityOwnerBounded(String owner) {
        return Driver.loader instanceof FabricClassLoader fabric && fabric.entityOwnerBounded(owner);
    }

    private static boolean entityOwnerInjected(String edit) {
        return Driver.loader instanceof FabricClassLoader fabric && fabric.entityOwnerInjected(edit);
    }

    private static boolean entityFieldOpened(String field) {
        return Driver.loader instanceof FabricClassLoader fabric && fabric.fieldOpened(field);
    }

    private static boolean entityEnumExtension(String mixin) {
        return Driver.loader instanceof FabricClassLoader fabric && fabric.weaving != null
                && fabric.weaving.appliesEnumExtension(mixin);
    }

    // JNI reads the same snapshot as the rewrite cache. A late selection revokes it.
    private static String[] gameFileChanges() {
        if (!(Driver.loader instanceof FabricClassLoader fabric)
                || (auditNeedsWeaver && fabric.weaving == null)) return new String[]{"?"};
        return fabric.gameFileChanges();
    }

    public static String invoke(String binaryName, String method, int slot) throws Throwable {
        return invoke(binaryName, method, slot, false);
    }

    private static String invoke(String binaryName, String method, int slot, boolean render) throws Throwable {
        Declaration decl = declarations != null && slot >= 0 && slot < declarations.length
                ? declarations[slot] : null;
        if (decl != null) decaf.rt.sandbox.ModThreads.enterFabricPhase(decl.kind());
        if (decl != null && "server".equals(decl.kind()) && decl.className().equals(binaryName)
                && decl.method().isEmpty() && defaultAdapter(decl.adapter())
                && method.equals(stageMethod(decl.kind())) && !decl.provider().isEmpty()) {
            decaf.rt.sandbox.ModThreads.pushServerClassOrigin(decl.provider(), Driver.loader);
        } else {
            decaf.rt.sandbox.ModThreads.pushDispatchOrigin(
                    decl != null ? decl.provider() : null,
                    decl != null ? decl.kind() : "entrypoint");
        }
        try {
            decaf.rt.sandbox.ModThreads.clientEntrypoint(render && decl != null
                    && ("main".equals(decl.kind()) || "client".equals(decl.kind())));
            int before = BEFORE == null ? 0 : (int) BEFORE.invokeExact();
            String outcome = run(binaryName, method, slot);
            // Drain within the entrypoint's origin and refusal window.
            if (DRAIN != null) DRAIN.invokeExact();
            String refusal = AFTER == null ? null : (String) AFTER.invokeExact(before);
            return refusal == null ? outcome : refusal;
        } finally {
            decaf.rt.sandbox.ModThreads.clientEntrypoint(false);
            decaf.rt.sandbox.ModThreads.popDispatchOrigin();
        }
    }

    /** The hooks {@link #launchMainHooks} last answered. */
    private static java.util.List<decaf.rt.mixin.Weaving.LaunchHook> launchHooks = java.util.List.of();

    /**
     * The {@code HEAD} hooks selected Mixins put into this side's {@code main(String[])}, which
     * runs between the last {@code preLaunch} entrypoint and the first {@code main} one
     * (docs/hotspot/mixin.md, "The launch class's main"): four strings a hook, its mod, Mixin,
     * handler, and why Decaf leaves it, empty for one {@link #launchMain} runs.
     */
    private static String[] launchMainHooks() {
        launchHooks = Driver.loader instanceof FabricClassLoader fabric ? fabric.launchMain() : java.util.List.of();
        return hookRows(launchHooks);
    }

    /** The hooks {@link #bootstrapTailHooks} last answered. */
    private static java.util.List<decaf.rt.mixin.Weaving.LaunchHook> tailHooks = java.util.List.of();

    /**
     * The hooks selected Mixins put at the end of the game's {@code Bootstrap.bootStrap()}, which
     * runs after {@code main}'s {@code HEAD} and before the first {@code main} entrypoint
     * (docs/hotspot/mixin.md, "The end of the game's bootstrap"), as {@link #launchMainHooks}
     * answers them. {@link #bootstrapTail} runs one.
     */
    private static String[] bootstrapTailHooks() {
        tailHooks = Driver.loader instanceof FabricClassLoader fabric ? fabric.bootstrapTail() : java.util.List.of();
        return hookRows(tailHooks);
    }

    private static String[] hookRows(java.util.List<decaf.rt.mixin.Weaving.LaunchHook> hooks) {
        var out = new ArrayList<String>();
        for (var hook : hooks) {
            Collections.addAll(out, hook.mod(), hook.mixin(), hook.handler(), hook.left() == null ? "" : hook.left());
        }
        return out.toArray(String[]::new);
    }

    /** Whether no Mixin or class tweaker may change any of {@code names} (comma-separated binary names). */
    private static boolean launchMainUntouched(String names) {
        var classes = java.util.List.of(names.split(","));
        return Driver.loader instanceof FabricClassLoader fabric && fabric.weaving != null
                && fabric.weaving.untargeted(classes)
                && classes.stream().allMatch(name -> fabric.entityOwnerKnown(name.replace('.', '/')));
    }

    /** Run hook {@code index} as {@link #invoke} runs an entrypoint; null, or why it failed. */
    private static String launchMain(int index) throws Throwable {
        return runHook(launchHooks.get(index), "launch main");
    }

    /** {@link #launchMain} for {@link #bootstrapTailHooks}. */
    private static String bootstrapTail(int index) throws Throwable {
        return runHook(tailHooks.get(index), "bootstrap");
    }

    private static String runHook(decaf.rt.mixin.Weaving.LaunchHook hook, String stage) throws Throwable {
        decaf.rt.sandbox.ModThreads.pushDispatchOrigin(hook.mod(), stage);
        try {
            int before = BEFORE == null ? 0 : (int) BEFORE.invokeExact();
            String outcome = null;
            try {
                Method handler = ((FabricClassLoader) Driver.loader).launchHandler(hook);
                // The handler reads neither main's arguments nor the callback (LaunchMain, BootstrapTail).
                handler.invoke(null, new Object[handler.getParameterCount()]);
            } catch (Throwable t) {
                outcome = Driver.describe(t);
            }
            if (DRAIN != null) DRAIN.invokeExact();
            String refusal = AFTER == null ? null : (String) AFTER.invokeExact(before);
            return refusal == null ? outcome : refusal;
        } finally {
            decaf.rt.sandbox.ModThreads.popDispatchOrigin();
        }
    }

    /** The interface Fabric gives {@code DefaultLanguageAdapter.create} for a stage, or null. */
    private static String stageInterface(String kind) {
        return switch (kind) {
            case null -> null;
            case "preLaunch" -> "net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint";
            case "main" -> "net.fabricmc.api.ModInitializer";
            case "server" -> "net.fabricmc.api.DedicatedServerModInitializer";
            case "client" -> "net.fabricmc.api.ClientModInitializer";
            default -> null;
        };
    }

    /** The initializer method name on {@link #stageInterface(String)}, or null. */
    private static String stageMethod(String kind) {
        return switch (kind) {
            case "preLaunch" -> "onPreLaunch";
            case "main" -> "onInitialize";
            case "server" -> "onInitializeServer";
            case "client" -> "onInitializeClient";
            default -> null;
        };
    }

    private static Field findDeclaredField(Class<?> cls, String name) {
        try {
            return cls.getDeclaredField(name);
        } catch (NoSuchFieldException e) {
            return null;
        }
    }

    /**
     * Exact {@code DefaultLanguageAdapter.create} validation for a {@code Class::FIELD} entry
     * (Fabric Loader 0.20.1 bytecode): must be {@code static}, no declared method of the same
     * name (ambiguous), {@code type.isAssignableFrom(field.getType())}, and accessible from an
     * external package without {@code setAccessible}.
     */
    private static String fieldEntrypointProblem(Class<?> cls, String value, Field field, Class<?> type) {
        if (!Modifier.isStatic(field.getModifiers())) {
            return "Field " + value + " must be static!";
        }
        for (Method m : cls.getDeclaredMethods()) {
            if (m.getName().equals(field.getName())) {
                return "Ambiguous " + value + " - refers to both field and method!";
            }
        }
        if (!type.isAssignableFrom(field.getType())) {
            return "Field " + value + " cannot be cast to " + type.getName() + "!";
        }
        if (!field.canAccess(null)) {
            return "Field " + value + " cannot be accessed!";
        }
        return null;
    }

    /**
     * Real pack: null when Fabric Loader 0.20.1's {@code DefaultLanguageAdapter.create} would
     * build the entrypoint the declaration at {@code slot} names in the host shim {@code cls}, or
     * why it would fail. Strict allow-list: every shape this does not accept refuses, though
     * Fabric may build some of them (a static field, a method returning a value).
     * <ul>
     * <li>The declaration uses the default adapter, for a stage whose interface is known.</li>
     * <li>The class is public: {@code create} instantiates it reflectively and unreflects its
     * method with its own lookup, from another package.</li>
     * <li>Class only ({@code "a.B"}): the stage interface is assignable from it ({@code
     * type.isAssignableFrom(c)}, else "cannot be cast"), and it is a concrete class with a public
     * no-argument constructor ({@code getDeclaredConstructor().newInstance()}).</li>
     * <li>{@code "a.B::m"}: no field named {@code m} (Fabric would take the field, or call it
     * ambiguous), exactly one declared method named {@code m} (none is "Could not find", more
     * is "Found multiple"), public, taking no arguments and returning void. An instance method
     * also needs the concrete class and public no-argument constructor above.</li>
     * </ul>
     */
    private static String shimEntrypointProblem(Class<?> cls, int slot) {
        var row = declarations[slot];
        if (!defaultAdapter(row.adapter)) {
            return "language adapter " + adapterName(row.adapter);
        }
        String stage = stageInterface(row.kind);
        if (stage == null) {
            return "entrypoint key " + row.kind;
        }
        if (!Modifier.isPublic(cls.getModifiers())) {
            return "the class is not public";
        }
        if (row.method.isEmpty()) {
            Class<?> type;
            try {
                type = Class.forName(stage, false, cls.getClassLoader());
            } catch (ClassNotFoundException e) {
                return stage + " is not on the host";
            }
            if (!type.isAssignableFrom(cls)) {
                return "it cannot be cast to " + stage;
            }
            return constructible(cls);
        }
        for (var field : cls.getDeclaredFields()) {
            if (field.getName().equals(row.method)) {
                return "it names a field " + row.method + ", which Decaf does not model";
            }
        }
        Method found = null;
        for (var candidate : cls.getDeclaredMethods()) {
            if (!candidate.getName().equals(row.method)) continue;
            if (found != null) {
                return "Fabric finds multiple methods named " + row.method;
            }
            found = candidate;
        }
        if (found == null) {
            return "Fabric cannot find a method named " + row.method;
        }
        if (!Modifier.isPublic(found.getModifiers())) {
            return "the method is not public";
        }
        if (found.getParameterCount() != 0 || found.getReturnType() != void.class) {
            return "the method is not ()V";
        }
        return Modifier.isStatic(found.getModifiers()) ? null : constructible(cls);
    }

    /** Null when {@code create} can instantiate {@code cls}: concrete, public no-arg constructor. */
    private static String constructible(Class<?> cls) {
        if (cls.isInterface() || Modifier.isAbstract(cls.getModifiers())) {
            return "the class is abstract";
        }
        try {
            if (!Modifier.isPublic(cls.getDeclaredConstructor().getModifiers())) {
                return "its no-argument constructor is not public";
            }
        } catch (NoSuchMethodException e) {
            return "it has no no-argument constructor";
        }
        return null;
    }

    // The Loader supplies MixinExtras itself. Friends&Foes declares its static init
    // method. Require the actual parent bootstrap from 0.5.5 and a live weave.
    private static boolean builtinInit(Declaration row, Class<?> cls) {
        return row.className.equals("com.llamalad7.mixinextras.MixinExtrasBootstrap")
                && row.method.equals("init") && cls.getClassLoader() == Entrypoints.class.getClassLoader()
                && ((FabricClassLoader) Driver.loader).weaving != null
                && FabricClassLoader.pinnedMixinExtrasBootstrap();
    }

    // DefaultLanguageAdapter.create (0.20.1, BCI 42-763). Check ownership
    // before initialization. The adapter accesses public members from another
    // loader, without setAccessible or a private lookup into the mod.
    private static Object preLaunchReceiver(Declaration row, Class<?> type, String where) throws Throwable {
        Class<?> cls = Class.forName(row.className, false, Driver.loader);
        if (cls.getClassLoader() != Driver.loader && !builtinInit(row, cls)) {
            throw Bridge.refuse(where + ": entrypoint class outside the selected mod set");
        }
        Class.forName(row.className, true, Driver.loader);
        if (row.method.isEmpty()) {
            if (!type.isAssignableFrom(cls)) {
                throw Bridge.refuse(where + ": Class " + cls.getName() + " cannot be cast to " + type.getName() + "!");
            }
            return cls.getDeclaredConstructor().newInstance();
        }
        Field field = findDeclaredField(cls, row.method);
        if (field != null) {
            String problem = fieldEntrypointProblem(cls, row.definition, field, type);
            if (problem != null) throw Bridge.refuse(where + ": " + problem);
            return field.get(null);
        }
        var candidates = new ArrayList<java.lang.reflect.Executable>();
        for (Method method : cls.getDeclaredMethods()) {
            if (method.getName().equals(row.method)) candidates.add(method);
        }
        if ("<init>".equals(row.method)) Collections.addAll(candidates, cls.getDeclaredConstructors());
        if (candidates.isEmpty()) throw Bridge.refuse(where + ": Could not find " + row.definition + "!");
        if (candidates.size() > 1) {
            throw Bridge.refuse(where + ": Found multiple method entries of name " + row.definition + "!");
        }
        MethodHandle handle;
        if (candidates.getFirst() instanceof Method method) {
            Object receiver = Modifier.isStatic(method.getModifiers()) ? null : cls.getDeclaredConstructor().newInstance();
            handle = MethodHandles.lookup().unreflect(method);
            if (receiver != null) handle = handle.bindTo(receiver);
        } else {
            handle = MethodHandles.lookup().unreflectConstructor((Constructor<?>) candidates.getFirst());
        }
        return java.lang.invoke.MethodHandleProxies.asInterfaceInstance(type, handle);
    }

    private static String run(String binaryName, String method, int slot) {
        try {
            // Knot invokes preLaunch through the stage interface. A class-only Kotlin
            // declaration must also go through its adapter before dispatch, even if
            // the adapter is unpinned. A private constructor is never a fallback.
            if (slot >= 0 && slot < declarations.length) {
                var declaration = declarations[slot];
                String stage = declaration.kind;
                String iface = stageInterface(stage);
                if ("preLaunch".equals(stage) || slot >= declared || (iface != null && declaration.method.isEmpty()
                        && "kotlin".equals(adapterName(declaration.adapter)))) {
                    Class<?> type = Class.forName(iface, false, Entrypoints.class.getClassLoader());
                    Object receiver = entrypoint(slot, type);
                    MethodHandles.publicLookup().findVirtual(type, stageMethod(stage),
                            MethodType.methodType(void.class)).invoke(receiver);
                    return null;
                }
            }
            Class<?> cls = Class.forName(binaryName, false, Driver.loader);
            if (cls.getClassLoader() != Driver.loader) {
                // Real pack: a Fabric API module nested in fabric-api.jar declares entrypoints
                // (NetworkingImpl::init, CommonPacketsImpl::init and so on) whose classes the
                // host serves. Real Fabric runs that code against the real game. Decaf runs
                // neither the real code nor the shim (the shim would call the host for an answer
                // to a call the mod never made). It counts the entrypoint as a host effect it
                // skipped, so the run still says it is incomplete.
                // Only an entrypoint Fabric's DefaultLanguageAdapter would build is counted; one
                // it fails on fails here too, with Fabric's reason.
                if (COUNT != null && hostShim(cls)) {
                    String problem = shimEntrypointProblem(cls, slot);
                    if (problem != null) {
                        return "Fabric API entrypoint " + binaryName
                                + (declarations[slot].method.isEmpty() ? "" : "::" + declarations[slot].method)
                                + " fails in Fabric's DefaultLanguageAdapter: " + problem;
                    }
                    // Rust binds this slot to the same declaration rows passed to open.
                    // A different provider, stage, definition or repeat still counts normally.
                    String why = (String) COUNT_AUDITED.invokeExact(binaryName.replace('.', '/'), method, "()V",
                            slot, auditRows());
                    if (why != null && AUDIT_LOG != null) {
                        auditLog("[decaf] Fabric API entrypoint " + binaryName + "#" + method
                                + " counted with the file epoch: " + why);
                    }
                    return null;
                }
                return "entrypoint class outside the selected mod set: " + binaryName;
            }
            var row = declarations[slot];
            if (!row.method.isEmpty() && defaultAdapter(row.adapter)) {
                Field field = findDeclaredField(cls, method);
                if (field != null) {
                    String iface = stageInterface(row.kind);
                    String stageCall = stageMethod(row.kind);
                    if (iface == null || stageCall == null) {
                        return "entrypoint stage has no interface for field " + binaryName + "::" + method;
                    }
                    Class<?> stageType = Class.forName(iface, false, Driver.loader);
                    String problem = fieldEntrypointProblem(cls, binaryName + "::" + method, field, stageType);
                    if (problem != null) {
                        return problem;
                    }
                    Object receiver;
                    synchronized (row) {
                        receiver = instances[slot];
                        if (receiver == null) {
                            Object value = field.get(null);
                            if (instances[slot] == null) instances[slot] = value;
                            receiver = instances[slot];
                        }
                    }
                    MethodHandles.publicLookup()
                            .findVirtual(stageType, stageCall, MethodType.methodType(void.class))
                            .invoke(receiver);
                    return null;
                }
            }
            var lookup = MethodHandles.privateLookupIn(cls, MethodHandles.lookup());
            var type = MethodType.methodType(void.class);
            MethodHandle target;
            boolean isStatic;
            try {
                target = lookup.findStatic(cls, method, type);
                isStatic = true;
            } catch (IllegalAccessException | NoSuchMethodException e) {
                target = lookup.findVirtual(cls, method, type);
                isStatic = false;
            }
            if (lookup.revealDirect(target).getDeclaringClass().getClassLoader() != Driver.loader) {
                return "entrypoint method outside the selected mod set: " + binaryName + "::" + method;
            }
            if (isStatic) {
                target.invoke();
            } else {
                Object receiver = instance(slot, lookup, cls);
                target.invoke(receiver);
            }
            return null;
        } catch (Throwable t) {
            leftUnfinished(slot, t);
            return Driver.describe(t);
        }
    }

    /**
     * The jars whose code each failed entrypoint was running when it threw, by slot, in the order
     * they failed: the jar of each class with a frame in the throwable or one of its causes.
     *
     * <p>That code did not run to its end, and may have left what it keeps half done: a flag set
     * before the work, a class whose initializer failed. An entrypoint of the same jar that runs
     * later can return for that reason alone (WorldWeaver's block entrypoint does, after Better End
     * failed inside WorldWeaver's block loader). Nothing here says that it did.
     */
    private static final Map<Integer, java.util.Set<String>> UNFINISHED = new java.util.LinkedHashMap<>();

    private static void leftUnfinished(int slot, Throwable t) {
        var classes = new java.util.LinkedHashSet<String>();
        var seen = Collections.newSetFromMap(new java.util.IdentityHashMap<Throwable, Boolean>());
        for (Throwable at = t; at != null && seen.add(at); at = at.getCause()) {
            for (var frame : at.getStackTrace()) {
                if (frame.getModuleName() == null) classes.add(frame.getClassName());
            }
        }
        var jars = new java.util.TreeSet<String>();
        for (String name : classes) {
            String jar = jarOf(name);
            if (jar != null) jars.add(jar);
        }
        UNFINISHED.put(slot, jars);
    }

    /** The mod loader under Knot's name. Its class is package-private, as Knot's is. */
    private static FabricClassLoader knot(Object... arguments) throws Exception {
        Class<?> type = Class.forName("net.fabricmc.loader.impl.launch.knot.KnotClassLoader", true,
                Entrypoints.class.getClassLoader());
        if (!FabricClassLoader.class.isAssignableFrom(type)) {
            throw new IllegalStateException(type.getName() + " on the class path comes before Decaf's own");
        }
        Constructor<?> made = type.getDeclaredConstructors()[0];
        made.setAccessible(true);
        try {
            return (FabricClassLoader) made.newInstance(arguments);
        } catch (InvocationTargetException failed) {
            if (failed.getCause() instanceof Exception e) throw e;
            if (failed.getCause() instanceof Error e) throw e;
            throw failed;
        }
    }

    /** The jar of the selected mods that has class {@code name}, or null. */
    private static String jarOf(String name) {
        if (Driver.loader == null) return null;
        var url = Driver.loader.findResource(name.replace('.', '/') + ".class");
        if (url == null) return null;
        int end = url.toString().lastIndexOf("!/");
        return end < 0 ? null : url.toString().substring(0, end);
    }

    /** The slots that failed while they ran code of the jar of {@code slot}'s class. */
    private static int[] unfinishedBy(int slot) {
        String jar = slot < 0 || slot >= declarations.length ? null : jarOf(declarations[slot].className);
        var slots = new ArrayList<Integer>();
        for (var failed : UNFINISHED.entrySet()) {
            if (jar != null && failed.getValue().contains(jar)) slots.add(failed.getKey());
        }
        return slots.stream().mapToInt(Integer::intValue).toArray();
    }
}

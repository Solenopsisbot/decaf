package decaf.rt;

import java.util.IdentityHashMap;
import java.util.Map;
import java.util.Optional;

/**
 * The few answers mod code gets off the dispatch thread, on a supervised mod thread or in a
 * {@code TaskWindow} ({@code docs/hotspot/threads.md}, "Answers off the dispatch thread").
 *
 * <p>Each is fixed before the thread can ask: the launch's one {@code FabricLoader}, its mod
 * list, each mod's container, metadata and version, and the name of the game version. So the
 * order of the threads cannot change one, and no native here runs Java while it holds the bridge
 * state. Everything else keeps its refusal.
 */
public final class WorkerAnswers {
    private WorkerAnswers() {}

    private static final String LOADER = "net/fabricmc/loader/api/FabricLoader";

    /**
     * Make this launch's {@code FabricLoader} object on the dispatch thread, before any mod code
     * runs. A launch that does not have the real loader's selection gets none.
     */
    public static native void readyLoader();

    /** Each mod's objects by row, and the row of each object. An object dispatch could not make is null. */
    private record Mods(Object[] containers, Object[] metadata, Object[] versions, String[] texts,
            Map<Object, Integer> rows) {}

    private static volatile Mods mods;

    /** Clear cached session mod objects so a subsequent session in the same JVM cannot see them. */
    public static void reset() {
        mods = null;
    }

    // From readyLoader, on the dispatch thread, once per launch.
    private static void mods(Object[] containers, Object[] metadata, Object[] versions, String[] texts) {
        var rows = new IdentityHashMap<Object, Integer>();
        for (int row = 0; row < containers.length; row++) {
            for (Object object : new Object[] {containers[row], metadata[row], versions[row]}) {
                if (object != null) rows.put(object, row);
            }
        }
        mods = new Mods(containers, metadata, versions, texts, rows);
    }

    /** {@code getMetadata} (0), {@code getVersion} (1) or {@code getFriendlyString} (2), from the bridge's call. */
    static Object member(int operation, Object receiver) {
        Mods known = mods;
        Integer row = known == null ? null : known.rows.get(receiver);
        if (row == null) return null;
        return switch (operation) {
            case 0 -> receiver == known.containers[row] ? known.metadata[row] : null;
            case 1 -> receiver == known.metadata[row] ? known.versions[row] : null;
            case 2 -> receiver == known.versions[row] ? known.texts[row] : null;
            default -> null;
        };
    }

    /** The row of the mod's container, -1 when it is not loaded, -2 when {@code loader} is not this launch's. */
    private static native int modContainer(Object loader, String id);

    /** Whether the mod is loaded (0 or 1), or -1 when {@code loader} is not this launch's. */
    private static native int modLoaded(Object loader, String id);

    /** Whether {@code DetectedVersion.tryDetectVersion()} reads the pinned game's own version. */
    private static native boolean pinnedVersion();

    /** The boxed answer to an interface call on a host carrier, or null to refuse it as before. */
    static Object named(String owner, String name, String desc, Object receiver, Object[] args) {
        if (!owner.equals(LOADER) || receiver == null || args.length != 1) return null;
        boolean container = name.equals("getModContainer") && desc.equals("(Ljava/lang/String;)Ljava/util/Optional;");
        if (!container && !(name.equals("isModLoaded") && desc.equals("(Ljava/lang/String;)Z"))) return null;
        return ofLoader(container, receiver, args);
    }

    /** {@code getModContainer} or {@code isModLoaded}, also from the bridge's call by the loader's own class. */
    private static Object ofLoader(boolean container, Object receiver, Object[] args) {
        Object id = args[0];
        if (id != null && Placeholders.isPlaceholder(id)) return null;
        if (!container) {
            int loaded = modLoaded(receiver, (String) id);
            return loaded < 0 ? null : (Object) (loaded != 0);
        }
        int row = modContainer(receiver, (String) id);
        if (row == -1) return Optional.empty();
        Mods known = mods;
        if (row < 0 || known == null || known.containers[row] == null) return null;
        return Optional.of(known.containers[row]);
    }

    /**
     * {@code DetectedVersion.tryDetectVersion().name()}: the {@code name} in the first
     * {@code /version.json} of the class path. Fabric's class path puts the mods first, so one in
     * a mod keeps the two calls. The object itself never crosses this path.
     */
    static String detectedVersionName() {
        ModClassLoader loader = Driver.loader;
        if (loader == null || loader.findResource("version.json") != null
                || loader.getParent().getResource("version.json") != null) return null;
        // The parser makes a new string: never the class file's literal.
        return pinnedVersion() ? new String("26.3") : null;
    }
}

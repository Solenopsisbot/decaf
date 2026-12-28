package decaf.rt;

/**
 * The few answers mod code gets off the dispatch thread, on a supervised mod thread or in a
 * {@code TaskWindow} ({@code docs/hotspot/threads.md}, "Answers off the dispatch thread").
 *
 * <p>Each is fixed before the thread can ask: the launch's one {@code FabricLoader}, its mod
 * list, and the name of the game version. So the order of the threads cannot change one, and no
 * native here runs Java while it holds the bridge state. Everything else keeps its refusal.
 */
public final class WorkerAnswers {
    private WorkerAnswers() {}

    private static final String LOADER = "net/fabricmc/loader/api/FabricLoader";

    /**
     * Make this launch's {@code FabricLoader} object on the dispatch thread, before any mod code
     * runs. A launch that does not have the real loader's selection gets none.
     */
    public static native void readyLoader();

    /** Whether the mod is loaded (0 or 1), or -1 when {@code loader} is not this launch's. */
    private static native int modLoaded(Object loader, String id);

    /** Whether {@code DetectedVersion.tryDetectVersion()} reads the pinned game's own version. */
    private static native boolean pinnedVersion();

    /** The boxed answer to an interface call on a host carrier, or null to refuse it as before. */
    static Object named(String owner, String name, String desc, Object receiver, Object[] args) {
        if (!owner.equals(LOADER) || !name.equals("isModLoaded") || !desc.equals("(Ljava/lang/String;)Z")
                || receiver == null || args.length != 1) return null;
        Object id = args[0];
        if (id != null && Placeholders.isPlaceholder(id)) return null;
        int loaded = modLoaded(receiver, (String) id);
        return loaded < 0 ? null : (Object) (loaded != 0);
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

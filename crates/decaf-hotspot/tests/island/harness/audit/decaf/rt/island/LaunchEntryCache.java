package decaf.rt.island;

import java.nio.file.Path;

/** Test-only doors to package-private parts: the launch's entry cache ({@code LaunchIsland.EntryFiles}), the island's woven mod classes. */
public final class LaunchEntryCache {
    private LaunchEntryCache() {}

    public static Island.EntryCache in(Path dir) {
        return new LaunchIsland.EntryFiles(dir);
    }

    /**
     * The built island through the launch's own file ({@link StoredIsland}): stored under
     * {@code key}, read back and installed for the door over {@code parent}. Its loader, or null
     * when the file does not read back.
     */
    public static ClassLoader stored(Island island, java.util.Map<String, java.util.Set<String>> selection, Path dir, String key,
            ClassLoader parent) throws ReflectiveOperationException {
        StoredIsland made = StoredIsland.of(island, selection);
        if (made == null) return null;
        made.store(dir, key);
        StoredIsland read = StoredIsland.load(dir, key);
        if (read == null || !IslandCalls.install(read, parent)) return null;
        var loader = IslandCalls.class.getDeclaredField("loader");
        loader.setAccessible(true);
        return (ClassLoader) loader.get(null);
    }

    /** The island's woven bytes of mod class {@code binary}. */
    public static byte[] woven(Island island, String binary) throws java.io.IOException {
        return island.loader().wovenMod(binary);
    }
}

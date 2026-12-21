package decaf.rt.island;

import java.nio.file.Path;

/** Test-only doors to package-private parts: the launch's entry cache ({@code LaunchIsland.EntryFiles}), the island's woven mod classes. */
public final class LaunchEntryCache {
    private LaunchEntryCache() {}

    public static Island.EntryCache in(Path dir) {
        return new LaunchIsland.EntryFiles(dir);
    }

    /** The island's woven bytes of mod class {@code binary}. */
    public static byte[] woven(Island island, String binary) throws java.io.IOException {
        return island.loader().wovenMod(binary);
    }
}

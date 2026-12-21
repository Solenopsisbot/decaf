package decaf.rt.island;

import java.nio.file.Path;

/** Test-only door to the launch's entry cache ({@code LaunchIsland.EntryFiles}, package-private). */
public final class LaunchEntryCache {
    private LaunchEntryCache() {}

    public static Island.EntryCache in(Path dir) {
        return new LaunchIsland.EntryFiles(dir);
    }
}

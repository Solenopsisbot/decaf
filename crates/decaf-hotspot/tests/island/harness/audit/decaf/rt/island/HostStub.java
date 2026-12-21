package decaf.rt.island;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;

/**
 * Test-only: what {@code islandharness.LaunchHarness} answers in place of the Rust host. {@code Denative}
 * points the three natives {@link LaunchIsland} calls, and {@code Counted.changed}, at the methods of the same name here.
 */
public final class HostStub {
    private HostStub() {}

    /** The host's selected Mixins by class; a class not listed has none. */
    public static Map<String, Set<String>> selection = Map.of();
    /** {@code islandSelection} throws this when asked for anything but the island's own classes (storing), when set. */
    public static Error storing;
    /** The status {@code islandReport} was given. */
    public static String reported;

    public static String[] islandSelection(String[] classes) {
        List<String> names = List.of(classes);
        if (storing != null && names.contains("net.minecraft.SharedConstants")) throw storing;
        return names.stream().map(c -> c + "\t" + String.join(",", new TreeSet<>(selection.getOrDefault(c, Set.of())))).toArray(String[]::new);
    }

    /** No host, no counted call. */
    public static String[] changed() {
        return new String[0];
    }

    public static String[] fileSha256s(String[] paths) throws IOException {
        String[] out = new String[paths.length];
        for (int i = 0; i < out.length; i++) out[i] = Hashes.sha256(Files.readAllBytes(Path.of(paths[i])));
        return out;
    }

    public static boolean islandReport(String status, String key, String[] classes, String[] openEntries) {
        reported = status;
        return true;
    }
}

package decaf.rt.island;

import decaf.rt.mixin.Weaving;
import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;

/**
 * The game-class island in a launch (I2; docs/hotspot/island.md, "Launch integration").
 *
 * <p>Three steps, each called once per launch by the launch itself:
 * <ol>
 *   <li>{@link #declare} (Rust, {@code loader::island::declare}, before {@code Entrypoints.open}):
 *       the declaration text, the player's game jar as the launch declares it
 *       ({@code --fabric-game-jar}), the player's cache directory, the pinned resolver class path,
 *       the declared config files and the launch's config key. {@link #reset} instead when the
 *       launch has no island (no declared jar, or a client launch).</li>
 *   <li>{@link #prepare} ({@code FabricClassLoader}, before {@code Weaving.open}):
 *       {@link Island#prepare} with every class tweaker the launch's mods declare, in the launch's
 *       jar order (the order {@code decaf.rt.sandbox.Tweaks} merges them in, which is Fabric's),
 *       and the island bound to the launch's loader: mod classes come from the launch's own jars,
 *       and the parent is the loader's parent (the JDK, the runtime and the libraries). Every
 *       other game class is an island-defined aborting stub (the launch layout).</li>
 *   <li>{@link #build} ({@code Entrypoints.open}, after the weaver's config selection and before
 *       entrypoint slot 0): {@link Island#build} with the weaver's audit rows and what the launch
 *       declares ({@link Island.Declared}): Decaf's own selected-Mixin computation for each island
 *       class ({@code Bridge.islandSelection}), each selected Mixin's config plugin, the declared
 *       config files, the launch key (below) and the launch's mod files. Then
 *       {@link IslandCalls#publish}: status, key, classes and open entries go to the host once.</li>
 * </ol>
 *
 * <p><b>The launch key</b> the island key extends: the launch's config key (which holds the game
 * jar's hash, {@code FabricConfig::cache_key}), the side, and every class-path jar of the launch
 * by content (SHA-256), in order. A changed mod jar is another key.
 *
 * <p><b>The mod files</b> the island scans (writes to island state, read-only array statics,
 * confinement) are every class and text resource of every jar on the launch's class path. Fabric
 * puts every selected nested jar there itself, so nested jars are not opened again: a nested jar
 * Fabric did not select never runs in this launch.
 *
 * <p>Nothing here refuses the launch. Any missing input or failure closes the island, with the
 * reason, and every shape call then counts as it does without an island.
 */
public final class LaunchIsland {
    private LaunchIsland() {}

    private record Inputs(String declaration, Path gameJar, Path cacheDir, String resolverCp,
            Map<String, String> configInputs, String configKey) {}

    private static Inputs inputs;
    private static Island island;
    private static String[] jars = new String[0];
    private static String closedBefore;
    private static String summary;
    private static long prepareMs;

    /** No island for this launch (and none left from an earlier launch in this JVM). */
    public static synchronized void reset() {
        inputs = null;
        island = null;
        jars = new String[0];
        closedBefore = null;
        summary = null;
        prepareMs = 0;
        IslandCalls.reset();
    }

    /**
     * This launch's island inputs. {@code configInputs} holds pairs: a declared config file's
     * path ({@code config/NAME}) then its SHA-256. {@code cacheDir} and {@code resolverCp} may be
     * null (the island then closes with the reason).
     */
    public static synchronized void declare(String declaration, String gameJar, String cacheDir,
            String resolverCp, String[] configInputs, String configKey) {
        reset();
        Map<String, String> configs = new TreeMap<>();
        for (int i = 0; i + 1 < configInputs.length; i += 2) configs.put(configInputs[i], configInputs[i + 1]);
        inputs = new Inputs(declaration, Path.of(gameJar), cacheDir == null ? null : Path.of(cacheDir),
                resolverCp, configs, configKey);
    }

    /**
     * Step 2: the launch's island, prepared and bound to {@code loader}, or null when this launch
     * has none (then {@code Weaving.open} runs without one, exactly as before I2).
     */
    public static synchronized Island prepare(ClassLoader loader, String[] modJars, String side) {
        if (inputs == null || !"SERVER".equals(side)) return null;
        long t0 = System.nanoTime();
        jars = modJars.clone();
        IslandSet set;
        try {
            set = IslandSet.parse(inputs.declaration());
        } catch (RuntimeException e) {
            closedBefore = "the island declaration does not parse: " + e;
            return null;
        }
        if (inputs.cacheDir() == null) {
            closedBefore = "no cache directory for the island (DECAF_CACHE_DIR or HOME)";
            return null;
        }
        List<Map.Entry<String, String>> tweakers = new ArrayList<>();
        for (String[] t : decaf.rt.sandbox.Tweaks.declared(modJars)) {
            tweakers.add(new java.util.AbstractMap.SimpleEntry<>(t[0] + "/" + t[1], t[2]));
        }
        island = Island.prepare(set, inputs.gameJar(), inputs.cacheDir(), inputs.resolverCp(), tweakers);
        island.bind(internal -> modBytes(loader, internal), loader.getParent(), false);
        prepareMs = (System.nanoTime() - t0) / 1_000_000;
        return island;
    }

    /**
     * Step 3, after {@code weaving.start()} and before entrypoint slot 0. {@code weaving} is the
     * launch's weaver, or null when the launch has no Mixin config (which closes the island).
     */
    public static synchronized void build(Weaving weaving) {
        if (inputs == null) return;
        if (island == null) {
            summary = closed(closedBefore != null ? closedBefore : "the island was not prepared");
            return;
        }
        long t0 = System.nanoTime();
        String failure = null;
        try {
            Map<String, Set<String>> selection = selection(island.set());
            Island.Declared declared = new Island.Declared(selection,
                    weaving == null ? null : weaving.plugins(), inputs.configInputs(), launchKey(),
                    LaunchIsland::modFiles);
            island.build(weaving, weaving == null ? null : weaving.auditRows(), declared);
        } catch (Throwable t) {
            // Island.build closes on every failure it knows; anything else must not open it.
            failure = "the island build failed: " + t;
        }
        long buildMs = (System.nanoTime() - t0) / 1_000_000;
        if (failure != null) {
            summary = closed(failure);
            return;
        }
        boolean recorded = IslandCalls.publish(island);
        StringBuilder b = new StringBuilder("{");
        field(b, "status", island.status().name()).append(',');
        field(b, "key", island.key()).append(',');
        b.append("\"classes\":").append(island.set().classes.size()).append(',');
        b.append("\"open_entries\":").append(island.openEntries().size()).append(',');
        b.append("\"recorded\":").append(recorded).append(',');
        b.append("\"prepare_ms\":").append(prepareMs).append(',');
        b.append("\"build_ms\":").append(buildMs).append(',');
        b.append("\"reasons\":");
        array(b, island.reasons());
        b.append(',');
        b.append("\"report\":");
        array(b, island.report().lines().toList());
        summary = b.append('}').toString();
    }

    /** The outcome as JSON for the launch's report, or null when no island was built. */
    public static synchronized String summary() {
        return summary;
    }

    /** {@code Bridge.islandSelection} for the island's classes, as {@code Declared.selection} takes it. */
    private static Map<String, Set<String>> selection(IslandSet set) {
        String[] classes = new TreeSet<>(set.classes).toArray(String[]::new);
        String[] rows = decaf.rt.Bridge.islandSelection(classes);
        if (rows == null) throw new IllegalStateException("the host gave no Mixin selection for the island");
        Map<String, Set<String>> out = new TreeMap<>();
        for (String row : rows) {
            int tab = row.indexOf('\t');
            Set<String> mixins = new TreeSet<>();
            for (String m : row.substring(tab + 1).split(",")) if (!m.isEmpty()) mixins.add(m);
            out.put(row.substring(0, tab), mixins);
        }
        return out;
    }

    /** The launch key (class doc): config key, side and every class-path jar by content, in order. */
    private static String launchKey() throws IOException {
        StringBuilder text = new StringBuilder("decaf launch key 1\nside SERVER\nconfig ")
                .append(inputs.configKey()).append('\n');
        for (String jar : jars) text.append("jar ").append(Hashes.sha256(Path.of(jar))).append('\n');
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256")
                    .digest(text.toString().getBytes(StandardCharsets.UTF_8)));
        } catch (java.security.NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }

    /** Every class and text resource of every class-path jar (class doc), streamed. */
    private static void modFiles(java.util.function.Consumer<Island.PackFile> each) {
        for (String jar : jars) {
            try (InputStream in = Files.newInputStream(Path.of(jar))) {
                PackFiles.read(Path.of(jar).getFileName().toString(), in, false, each);
            } catch (IOException e) {
                throw new java.io.UncheckedIOException(e);
            }
        }
    }

    /** A mod class's bytes from the launch's own jars (never the parent's), or null. */
    private static byte[] modBytes(ClassLoader loader, String internal) {
        if (!(loader instanceof URLClassLoader urls)) return null;
        URL url = urls.findResource(internal + ".class");
        if (url == null) return null;
        try (InputStream in = url.openStream()) {
            return in.readAllBytes();
        } catch (IOException e) {
            return null;
        }
    }

    private static String closed(String reason) {
        StringBuilder b = new StringBuilder("{");
        field(b, "status", "CLOSED").append(",\"reasons\":");
        array(b, List.of(reason));
        return b.append('}').toString();
    }

    private static StringBuilder field(StringBuilder b, String name, String value) {
        return quote(b.append('"').append(name).append("\":"), value);
    }

    private static void array(StringBuilder b, List<String> values) {
        b.append('[');
        for (int i = 0; i < values.size(); i++) {
            if (i > 0) b.append(',');
            quote(b, values.get(i));
        }
        b.append(']');
    }

    private static StringBuilder quote(StringBuilder b, String s) {
        b.append('"');
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '"' -> b.append("\\\"");
                case '\\' -> b.append("\\\\");
                case '\n' -> b.append("\\n");
                case '\r' -> b.append("\\r");
                case '\t' -> b.append("\\t");
                default -> {
                    if (c < 0x20) b.append(String.format("\\u%04x", (int) c));
                    else b.append(c);
                }
            }
        }
        return b.append('"');
    }
}

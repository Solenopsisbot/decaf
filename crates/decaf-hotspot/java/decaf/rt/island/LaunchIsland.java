package decaf.rt.island;

import decaf.rt.mixin.Weaving;
import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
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
 * <p><b>The mod files</b> the island scans (writes to island state and
 * confinement) are every class and text resource of every jar on the launch's class path. Fabric
 * puts every selected nested jar there itself, so nested jars are not opened again: a nested jar
 * Fabric did not select never runs in this launch.
 *
 * <p><b>Caches</b> (I2 rounds 3 and 5), in the player's island cache only, never copied off that
 * machine: the outcome cache, the stored island and the entry cache. All are keyed by the launch
 * key, which then also names Decaf's runtime jar, its host binary and the JVM by content, so a
 * Decaf update misses them all.
 * <ul>
 *   <li><b>The outcome cache</b> ({@code outcomes/<key>.json}) holds the last build's summary by
 *       a key {@link #prepare} knows before Mixin opens: the launch key, the declaration and the
 *       resolver class path. When it says CLOSED, the launch opens Mixin without the island, as a
 *       launch with no island does, and builds nothing. A closed island then costs only reading
 *       one small file. A CLOSED that went stale only keeps the island shut, never wrong: any
 *       changed input is another key. An OPEN or PARTIAL outcome is never taken from here.</li>
 *   <li><b>The stored island</b> ({@code classes/<key>.bin}, {@link StoredIsland}) holds what an
 *       OPEN or PARTIAL build made, class bytes included, by the same key and with its own hash.
 *       The launch then opens Mixin without the island, as for a closed one, checks after
 *       selection that Mixin selected what the stored island was built with, and defines the
 *       stored bytes. The weave's checks already passed for exactly these inputs.</li>
 *   <li><b>The entry cache</b> ({@code entries/<key>.txt}, {@link Island#entryCache}) holds what
 *       the pack pass and the per-entry rule decided, by a key over everything they read
 *       ({@code Island.entryKey}). It helps a build only the stored island could not serve.</li>
 * </ul>
 * Without a runtime identity (Decaf's classes not in a jar), or with a class path directory that
 * is not the launch's own, nothing is cached. Nor is anything made while a hashed file changed.
 *
 * <p>Nothing here refuses the launch. Any missing input or failure closes the island, with the
 * reason, and every shape call then counts as it does without an island.
 */
public final class LaunchIsland {
    private LaunchIsland() {}

    private record Inputs(String declaration, Path gameJar, Path cacheDir, String resolverCp,
            Map<String, String> configInputs, String configKey, Path hostBinary) {}

    private static Inputs inputs;
    private static Island island;
    private static String[] jars = new String[0];
    private static String closedBefore;
    private static String summary;
    private static long prepareMs;
    /** The part of {@link #prepareMs} spent on the launch key's file hashes. */
    private static long keysMs;
    /** The launch key (class doc), computed in {@link #prepare}; null when unknown. */
    private static String launchKey;
    /** {@link Island#parentKey} of the JVM's class path, computed with the launch key; null when unknown. */
    private static String parentKey;
    /** An earlier launch's island this launch may use ({@link StoredIsland}), and the parent it goes over; null when none. */
    private static StoredIsland stored;
    private static ClassLoader storedParent;
    /** The key of the outcome cache and the stored island, or null when nothing may be cached. */
    private static String outcomeKey;
    /** Whether the launch key names everything the launch runs by content (caches allowed). */
    private static boolean cacheable;
    /** The launch key's files, each as {@link #stamp} saw it just before it was hashed. */
    private static Map<String, String> hashed = Map.of();

    /** No island for this launch (and none left from an earlier launch in this JVM). */
    public static synchronized void reset() {
        inputs = null;
        island = null;
        jars = new String[0];
        closedBefore = null;
        summary = null;
        prepareMs = 0;
        keysMs = 0;
        launchKey = null;
        parentKey = null;
        outcomeKey = null;
        stored = null;
        storedParent = null;
        cacheable = false;
        hashed = Map.of();
        IslandCalls.reset();
    }

    /**
     * This launch's island inputs. {@code configInputs} holds pairs: a declared config file's
     * path ({@code config/NAME}) then its SHA-256. {@code cacheDir} and {@code resolverCp} may be
     * null (the island then closes with the reason). {@code hostBinary} is the running host's
     * executable, or null: it joins the launch key by content (an unknown host caches nothing).
     */
    public static synchronized void declare(String declaration, String gameJar, String cacheDir,
            String resolverCp, String[] configInputs, String configKey, String hostBinary) {
        reset();
        Map<String, String> configs = new TreeMap<>();
        for (int i = 0; i + 1 < configInputs.length; i += 2) configs.put(configInputs[i], configInputs[i + 1]);
        inputs = new Inputs(declaration, Path.of(gameJar), cacheDir == null ? null : Path.of(cacheDir),
                resolverCp, configs, configKey, hostBinary == null ? null : Path.of(hostBinary));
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
        keys(set);
        keysMs = (System.nanoTime() - t0) / 1_000_000;
        String cached = outcomeKey == null ? null : cachedClosed(inputs.cacheDir(), outcomeKey);
        if (cached != null) {
            // The last build with these exact inputs closed: open Mixin without the island
            // (exactly a launch without one) and report that outcome again.
            prepareMs = (System.nanoTime() - t0) / 1_000_000;
            summary = "{\"status\":\"CLOSED\",\"cached\":true,\"outcome_key\":\"" + outcomeKey + "\",\"lookup_ms\":"
                    + prepareMs + "," + cached.substring("{\"status\":\"CLOSED\",".length());
            closedBefore = CACHED_CLOSED;
            return null;
        }
        stored = outcomeKey == null ? null : StoredIsland.load(inputs.cacheDir(), outcomeKey);
        if (stored != null) {
            // An earlier launch built the island from these exact inputs: Mixin opens without the
            // island (its classes are woven already), and build() installs the stored one.
            storedParent = loader.getParent();
            prepareMs = (System.nanoTime() - t0) / 1_000_000;
            return null;
        }
        List<Map.Entry<String, String>> tweakers = new ArrayList<>();
        for (String[] t : decaf.rt.sandbox.Tweaks.declared(modJars)) {
            tweakers.add(new java.util.AbstractMap.SimpleEntry<>(t[0] + "/" + t[1], t[2]));
        }
        island = Island.prepare(set, inputs.gameJar(), inputs.cacheDir(), inputs.resolverCp(), tweakers);
        island.bind(internal -> modBytes(loader, internal), loader.getParent(), false);
        if (cacheable) {
            var entries = new EntryFiles(inputs.cacheDir().resolve("entries"));
            island.entryCache(new Island.EntryCache() {
                @Override
                public Island.Cached get(String key) {
                    return entries.get(key);
                }

                @Override
                public void put(String key, Island.Cached value) {
                    if (unchanged()) entries.put(key, value);
                }
            });
        }
        prepareMs = (System.nanoTime() - t0) / 1_000_000;
        return island;
    }

    /**
     * Step 3, after {@code weaving.start()} and before entrypoint slot 0. {@code weaving} is the
     * launch's weaver, or null when the launch has no Mixin config (which closes the island).
     */
    public static synchronized void build(Weaving weaving) {
        if (inputs == null) return;
        if (closedBefore == CACHED_CLOSED) return; // summary set by prepare
        if (stored != null) {
            useStored(weaving);
            return;
        }
        if (island == null) {
            summary = closed(closedBefore != null ? closedBefore : "the island was not prepared");
            return;
        }
        long t0 = System.nanoTime();
        String failure = null;
        Map<String, Set<String>> selection = null;
        Selections before = null;
        try {
            // Before the build weaves anything (Selections.read); without it nothing is stored.
            if (outcomeKey != null && weaving != null && weaving.failure() == null) before = Selections.read(weaving);
        } catch (RuntimeException e) {
            // The build says what is wrong with the weaver.
        }
        try {
            selection = selection(island.set().classes);
            Island.Declared declared = new Island.Declared(selection,
                    weaving == null ? null : weaving.plugins(), inputs.configInputs(), launchKey,
                    LaunchIsland::modFiles, parentKey);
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
        // From here on the island is installed and reported, whole. Storing it only reads it, so a
        // failure to store, an OutOfMemoryError too, costs the next launch a build and nothing else.
        long t1 = System.nanoTime();
        StoredIsland keep = null;
        String notStored = null;
        try {
            if (before != null && island.status() != Island.Status.CLOSED) {
                String plugged = before.decidedByPlugin(island.set().classes);
                if (plugged != null) notStored = "a config plugin decides whether " + plugged + " applies";
                else if (!unchanged()) notStored = "a file of the launch changed after it was hashed";
                else {
                    keep = stored(island, before, selection);
                    keep.store(inputs.cacheDir(), outcomeKey);
                }
            }
        } catch (Throwable e) {
            keep = null;
            notStored = "storing it failed: " + e.getClass().getName();
        }
        long storeMs = (System.nanoTime() - t1) / 1_000_000;
        StringBuilder b = new StringBuilder("{");
        field(b, "status", island.status().name()).append(',');
        field(b, "key", island.key()).append(',');
        field(b, "parent_key", parentKey == null ? "-" : parentKey).append(',');
        b.append("\"classes\":").append(island.set().classes.size()).append(',');
        b.append("\"open_entries\":").append(island.openEntries().size()).append(',');
        b.append("\"recorded\":").append(recorded).append(',');
        b.append("\"prepare_ms\":").append(prepareMs).append(',');
        b.append("\"keys_ms\":").append(keysMs).append(',');
        b.append("\"build_ms\":").append(buildMs).append(',');
        b.append("\"stored_classes\":").append(keep == null ? 0 : keep.classCount()).append(',');
        b.append("\"store_ms\":").append(storeMs).append(',');
        if (notStored != null) field(b, "not_stored", notStored).append(',');
        b.append("\"entries_cached\":").append(island.entriesCached()).append(',');
        b.append("\"reasons\":");
        array(b, island.reasons());
        b.append(',');
        b.append("\"report\":");
        array(b, island.report().lines().toList());
        summary = b.append('}').toString();
        // The outcome cache (class doc): a decided outcome, not a failure of the build itself.
        if (outcomeKey != null && unchanged()) storeOutcome(inputs.cacheDir(), outcomeKey, summary);
        island.release();
        island = null;
    }

    /** {@code built} with the selection it was built with: the host's rows for its own classes as the build checked them. */
    private static StoredIsland stored(Island built, Selections before, Map<String, Set<String>> checked) {
        Set<String> watched = Selections.watched(built);
        Map<String, Set<String>> host = selection(watched);
        host.putAll(checked);
        return StoredIsland.of(built, watched, before.rows(built.set().classes, watched, host));
    }

    /**
     * Step 3 with a stored island: when Mixin selected what it was built with, its classes answer;
     * otherwise the island is closed for this launch, and the file is dropped, so the next launch
     * builds again.
     */
    private static void useStored(Weaving weaving) {
        long t0 = System.nanoTime();
        if (!unchanged()) {
            // The file is right for its key; this launch may not be running that key's files.
            stored = null;
            summary = closed("a file of the launch changed after it was hashed");
            return;
        }
        String refused;
        try {
            refused = stored.refusal(weaving, LaunchIsland::selection);
        } catch (RuntimeException e) {
            refused = "Mixin's selection is unknown: " + e.getMessage();
        }
        if (refused != null) {
            StoredIsland.drop(inputs.cacheDir(), outcomeKey);
            stored = null;
            summary = closed(refused);
            return;
        }
        boolean recorded = IslandCalls.publish(stored, storedParent);
        StringBuilder b = new StringBuilder("{");
        field(b, "status", stored.status).append(",\"cached\":true,");
        field(b, "outcome_key", outcomeKey).append(',');
        field(b, "key", stored.islandKey).append(',');
        field(b, "parent_key", parentKey).append(',');
        b.append("\"classes\":").append(stored.islandClasses.size()).append(',');
        b.append("\"open_entries\":").append(stored.open.size()).append(',');
        b.append("\"stored_classes\":").append(stored.classCount()).append(',');
        b.append("\"recorded\":").append(recorded).append(',');
        b.append("\"prepare_ms\":").append(prepareMs).append(',');
        b.append("\"keys_ms\":").append(keysMs).append(',');
        b.append("\"build_ms\":").append((System.nanoTime() - t0) / 1_000_000).append(',');
        b.append("\"reasons\":");
        array(b, stored.reasons);
        summary = b.append('}').toString();
        stored = null; // its loader keeps the classes
    }

    /**
     * The outcome cache's entry for {@code key} when it says CLOSED, else null: an OPEN or
     * PARTIAL outcome is never trusted (class doc).
     */
    static String cachedClosed(Path cacheDir, String key) {
        String cached = CacheFiles.read(cacheDir.resolve("outcomes").resolve(key + ".json"));
        return cached != null && cached.startsWith("{\"status\":\"CLOSED\",") ? cached : null;
    }

    /** Store a build's summary under {@code key}; a failed write only loses the cache entry. */
    static void storeOutcome(Path cacheDir, String key, String summary) {
        try {
            CacheFiles.write(cacheDir.resolve("outcomes").resolve(key + ".json"), summary);
        } catch (IOException e) {
            // The next launch builds again.
        }
    }

    /** {@link #closedBefore}'s marker for an outcome read from the cache (compared by identity). */
    private static final String CACHED_CLOSED = new String("the outcome cache says CLOSED");

    /** The outcome as JSON for the launch's report, or null when no island was built. */
    public static synchronized String summary() {
        return summary;
    }

    /** {@code Bridge.islandSelection} for the island's classes, as {@code Declared.selection} takes it. */
    private static Map<String, Set<String>> selection(java.util.Collection<String> islandClasses) {
        String[] classes = new TreeSet<>(islandClasses).toArray(String[]::new);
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

    /**
     * The launch key and the outcome key (class doc). The host hashes the files
     * ({@code Bridge.fileSha256s}: in parallel, large files through its digest memo). The launch
     * key: config key, side, Decaf's runtime jar and host binary, the JVM, and every class-path
     * jar by content, in order, then the class path the island's parent serves
     * ({@link Island#parentKey}). The config key the host hands over names the JVM's flags. The outcome key extends it with the declaration and the resolver
     * class path (Fabric's class-tweaker reader). An unreadable class-path jar leaves both null
     * (the island then closes); an unknown runtime or host leaves the launch key set but caches
     * nothing.
     */
    private static void keys(IslandSet set) {
        launchKey = null;
        parentKey = null;
        outcomeKey = null;
        cacheable = false;
        List<String> resolver = new ArrayList<>();
        String cp = inputs.resolverCp() == null ? "" : inputs.resolverCp();
        for (String entry : cp.split(java.io.File.pathSeparator)) if (!entry.isEmpty()) resolver.add(entry);
        Path runtimeJar = runtimeJar();
        List<String> files = new ArrayList<>(List.of(jars));
        files.addAll(resolver);
        int runtimeAt = runtimeJar == null ? -1 : files.size();
        if (runtimeJar != null) files.add(runtimeJar.toString());
        int hostAt = inputs.hostBinary() == null ? -1 : files.size();
        if (inputs.hostBinary() != null) files.add(inputs.hostBinary().toString());
        List<Path> parent = parentJars(runtimeJar);
        int parentAt = files.size();
        for (Path p : parent) files.add(p.toString());
        Map<String, String> stamps = new java.util.HashMap<>();
        for (String f : files) stamps.put(f, stamp(f));
        hashed = stamps;
        String[] shas;
        try {
            shas = decaf.rt.Bridge.fileSha256s(files.toArray(String[]::new));
        } catch (RuntimeException e) {
            return;
        }
        if (shas == null || shas.length != files.size()) return;
        String runtime = runtimeAt < 0 ? null : shas[runtimeAt];
        String host = hostAt < 0 ? null : shas[hostAt];
        StringBuilder text = new StringBuilder("decaf launch key 3\nside SERVER\nconfig ")
                .append(inputs.configKey()).append('\n');
        text.append("runtime ").append(runtime == null ? "-" : runtime).append('\n');
        text.append("host ").append(host == null ? "-" : host).append('\n');
        text.append("jvm ").append(System.getProperty("java.vm.vendor")).append(' ')
                .append(System.getProperty("java.runtime.version")).append('\n');
        for (int i = 0; i < jars.length; i++) {
            if (shas[i] == null) return;
            text.append("jar ").append(shas[i]).append('\n');
        }
        List<Map.Entry<String, String>> parentRows = new ArrayList<>();
        for (int i = 0; i < parent.size(); i++) {
            String sha = shas[parentAt + i];
            if (sha == null) return;
            parentRows.add(Map.entry(parent.get(i).getFileName().toString(), sha));
        }
        parentKey = Island.parentKey(parentRows);
        text.append("parent ").append(parentKey).append('\n');
        launchKey = Hashes.sha256(text.toString().getBytes(StandardCharsets.UTF_8));
        cacheable = runtime != null && host != null && !foreignDirectory();
        if (!cacheable) return;
        StringBuilder o = new StringBuilder("decaf island outcome 1\nlaunch ").append(launchKey).append('\n');
        o.append("declaration ").append(set.name).append(' ').append(set.digest).append(' ')
                .append(Hashes.sha256(inputs.declaration().getBytes(StandardCharsets.UTF_8))).append('\n');
        for (int i = 0; i < resolver.size(); i++) {
            String sha = shas[jars.length + i];
            o.append("resolver ").append(sha == null ? "missing:" + resolver.get(i) : sha).append('\n');
        }
        outcomeKey = Hashes.sha256(o.toString().getBytes(StandardCharsets.UTF_8));
    }

    /**
     * The jars of the JVM's class path that the island's parent serves, in order: every regular
     * file on it but Decaf's runtime. A directory should be the launch's own shim overlay
     * ({@link Island#parentKey}); with any other, nothing is cached ({@link #foreignDirectory}).
     */
    private static List<Path> parentJars(Path runtimeJar) {
        List<Path> out = new ArrayList<>();
        for (String entry : System.getProperty("java.class.path", "").split(java.io.File.pathSeparator)) {
            if (entry.isEmpty()) continue;
            Path p = Path.of(entry);
            if (Files.isRegularFile(p) && !p.equals(runtimeJar)) out.add(p);
        }
        return out;
    }

    /**
     * Whether the JVM's class path holds a directory other than the launch's own shim overlay (a
     * developer's classes, say). No key covers what is in it, so nothing is cached.
     */
    private static boolean foreignDirectory() {
        for (String entry : System.getProperty("java.class.path", "").split(java.io.File.pathSeparator)) {
            if (entry.isEmpty()) continue;
            Path p = Path.of(entry);
            if (Files.isDirectory(p) && !decaf.rt.sandbox.Tweaks.isLaunchDirectory(p)) return true;
        }
        return false;
    }

    /** What tells a replaced or edited file from the one hashed: its size, time and file id. */
    private static String stamp(String file) {
        try {
            var a = Files.readAttributes(Path.of(file), java.nio.file.attribute.BasicFileAttributes.class);
            return a.size() + " " + a.lastModifiedTime().to(java.util.concurrent.TimeUnit.NANOSECONDS) + " " + a.fileKey();
        } catch (IOException e) {
            return "unreadable";
        }
    }

    /**
     * Whether every file of the launch key is still the one that was hashed. The build reads the
     * jars seconds after {@link #keys} hashed them, so what it made of a jar replaced in between
     * must not be filed under the old jar's key.
     */
    private static boolean unchanged() {
        for (var f : hashed.entrySet()) if (!f.getValue().equals(stamp(f.getKey()))) return false;
        return true;
    }

    /** The jar Decaf's runtime classes come from, or null (a classes directory, say). */
    private static Path runtimeJar() {
        try {
            var source = LaunchIsland.class.getProtectionDomain().getCodeSource();
            if (source == null) return null;
            Path p = Path.of(source.getLocation().toURI());
            return Files.isRegularFile(p) ? p : null;
        } catch (java.net.URISyntaxException | RuntimeException e) {
            return null;
        }
    }

    /**
     * The entry cache's files (class doc): one small text file per key, lines {@code entries N},
     * {@code reason R} and {@code open E} (backslash and newline escaped).
     */
    record EntryFiles(Path dir) implements Island.EntryCache {
        @Override
        public Island.Cached get(String key) {
            String text = CacheFiles.read(dir.resolve(key + ".txt"));
            if (text == null || !text.startsWith("decaf island entries 2\n")) return null;
            int entries = -1;
            List<String> reasons = new ArrayList<>(), open = new ArrayList<>();
            for (String line : text.lines().skip(1).toList()) {
                if (line.startsWith("entries ")) {
                    try {
                        entries = Integer.parseInt(line.substring(8));
                    } catch (NumberFormatException e) {
                        return null; // a damaged entry is a miss
                    }
                }
                else if (line.startsWith("reason ")) reasons.add(unescape(line.substring(7)));
                else if (line.startsWith("open ")) open.add(unescape(line.substring(5)));
                else return null;
            }
            return entries < 0 ? null : new Island.Cached(reasons, entries, open);
        }

        @Override
        public void put(String key, Island.Cached value) {
            StringBuilder t = new StringBuilder("decaf island entries 2\nentries ").append(value.entries()).append('\n');
            for (String r : value.reasons()) t.append("reason ").append(escape(r)).append('\n');
            for (String e : value.open()) t.append("open ").append(escape(e)).append('\n');
            try {
                CacheFiles.write(dir.resolve(key + ".txt"), t.toString());
            } catch (IOException e) {
                // Only a lost cache entry.
            }
        }

        private static String escape(String s) {
            return s.replace("\\", "\\\\").replace("\n", "\\n");
        }

        private static String unescape(String s) {
            StringBuilder b = new StringBuilder();
            for (int i = 0; i < s.length(); i++) {
                char c = s.charAt(i);
                if (c == '\\' && i + 1 < s.length()) {
                    char n = s.charAt(++i);
                    b.append(n == 'n' ? '\n' : n);
                } else {
                    b.append(c);
                }
            }
            return b.toString();
        }
    }

    /** Every class and text resource of every class-path jar (class doc), streamed. */
    private static void modFiles(java.util.function.Consumer<Island.PackFile> each) {
        try {
            PackFiles.read(java.util.Arrays.stream(jars).map(Path::of).toList(), each);
        } catch (IOException e) {
            throw new java.io.UncheckedIOException(e);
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

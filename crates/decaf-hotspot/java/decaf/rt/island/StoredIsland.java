package decaf.rt.island;

import decaf.rt.mixin.Weaving;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Comparator;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.function.Function;

/**
 * I2 round 5: a finished island as an earlier launch built it, so that a warm start weaves
 * nothing (docs/hotspot/island.md, "The stored island").
 *
 * <p><b>What is stored</b>, in one file {@code classes/<key>.bin} of the player's island cache
 * (woven game classes never leave that machine): the build's status, island key and reasons, its
 * open and array entries, the Mixin selection it was checked against, and the exact bytes of every
 * class {@link IslandLoader} would define for the names its code can resolve. The names it takes
 * from its parent are listed too.
 *
 * <p><b>When it is used.</b> The key ({@code LaunchIsland}'s outcome key) holds everything the
 * build reads: every class-path jar by content, the game jar, the config files, the JVM and its
 * options, Decaf's runtime and host, the declaration and Fabric's class-tweaker reader. Equal keys
 * mean the weave, its checks and the analysis would come out the same, so they are not repeated.
 * The file ends with the SHA-256 of all of it. A damaged file, another format or another key is a
 * miss. After Mixin's selection the launch still compares the selection with the stored one
 * ({@link #refusal}); a difference closes the island for this launch and drops the file.
 *
 * <p><b>Nothing is guessed.</b> A name that is neither stored, nor listed as the parent's, nor the
 * JDK's own aborts the call and counts, exactly as {@link IslandLoader} treats a class that was
 * not there when the island was sealed.
 */
public final class StoredIsland {
    private static final String FORMAT = "decaf island classes 2";
    /** How many launches' islands a player's cache keeps (a few MB each): the newest ones. */
    private static final int KEEP = 3;
    private static final ClassFile CF = ClassFile.of();

    /** One class: the bytes the island's loader defines and its source tag ({@link IslandLoader#defined}). */
    record Stored(String source, byte[] bytes) {}

    final String status;
    final String islandKey;
    final List<String> reasons;
    /** The island's declared classes (binary names), for the host's report. */
    final List<String> islandClasses;
    /** The classes outside the island whose Mixins the build decided by too ({@link Selections#watched}). */
    final List<String> watched;
    final List<String> open;
    final List<String> arrays;
    /** The selection the build was checked against ({@link Selections#rows}, over {@link #islandClasses} and {@link #watched}). */
    final List<String> selection;
    private final Map<String, Stored> classes;
    private final Set<String> parents;

    StoredIsland(String status, String islandKey, List<String> reasons, List<String> islandClasses, List<String> watched,
            List<String> open, List<String> arrays, List<String> selection, Map<String, Stored> classes, Set<String> parents) {
        this.status = status;
        this.islandKey = islandKey;
        this.reasons = reasons;
        this.islandClasses = islandClasses;
        this.watched = watched;
        this.open = open;
        this.arrays = arrays;
        this.selection = selection;
        this.classes = classes;
        this.parents = parents;
    }

    /**
     * The built island {@code from} as it would be stored, or null when it is CLOSED. Its loader is
     * sealed ({@code Island.build} is over), so what {@link IslandLoader#settled} answers for a
     * name now is what the JVM would get for it. {@code selection}: {@link Selections#rows} over
     * its classes and {@code watched}.
     */
    static StoredIsland of(Island from, Set<String> watched, List<String> selection) {
        if (from.status() == Island.Status.CLOSED) return null;
        Set<String> seeds = new TreeSet<>(from.set().classes);
        seeds.addAll(from.set().slices.keySet());
        seeds.addAll(from.edges().reached());
        Map<String, Stored> classes = new TreeMap<>();
        Set<String> parents = new TreeSet<>();
        collect(from.loader(), seeds, classes, parents);
        return new StoredIsland(from.status().name(), from.key(), from.reasons(), List.copyOf(new TreeSet<>(from.set().classes)),
                List.copyOf(watched), List.copyOf(from.openEntries()), List.copyOf(from.arrayEntries()), selection, classes, parents);
    }

    /**
     * Every class the sealed {@code loader} would define for a name the code of {@code seeds} can
     * resolve, followed to the end, and the names it would take from its parent.
     */
    static void collect(IslandLoader loader, Collection<String> seeds, Map<String, Stored> classes, Set<String> parents) {
        Set<String> absent = new TreeSet<>();
        ArrayDeque<String> work = new ArrayDeque<>(seeds);
        while (!work.isEmpty()) {
            String name = work.poll();
            if (Loader.always(name) || classes.containsKey(name) || parents.contains(name) || absent.contains(name)) continue;
            if (loader.fromParent(name)) {
                parents.add(name);
                continue;
            }
            IslandLoader.Defined d = loader.settled(name);
            if (d == null) {
                absent.add(name); // aborts there, so it is left out and aborts here
                continue;
            }
            classes.put(name, new Stored(d.source(), d.bytes()));
            if (!IslandLoader.isStubSource(d.source())) {
                for (String n : ClassShapes.named(d.bytes())) work.add(n.replace('/', '.'));
            } else {
                // A stub runs nothing but its abort: linking it needs its supertypes only.
                ClassModel m = CF.parse(d.bytes());
                m.superclass().ifPresent(s -> work.add(s.asInternalName().replace('/', '.')));
                for (var i : m.interfaces()) work.add(i.asInternalName().replace('/', '.'));
            }
        }
    }

    /**
     * Why this launch may not use the stored island, or null when it may: Mixin's selection is over
     * and must be the one the island was built with, with no counted call in it. {@code host}
     * answers {@code Bridge.islandSelection} for the names given.
     */
    String refusal(Weaving weaving, Function<Collection<String>, Map<String, Set<String>>> host) {
        if (weaving == null) return "no Mixin weaver in this launch";
        if (weaving.failure() != null) return "Mixin weaver failed: " + weaving.failure();
        if (weaving.selectionCounted()) return "Mixin selection ran a counted call: every target is uncertain";
        Set<String> names = new TreeSet<>(islandClasses);
        names.addAll(watched);
        String differs = Selections.difference(selection, Selections.read(weaving).rows(islandClasses, watched, host.apply(names)));
        return differs == null ? null : "Mixin selected otherwise than when the stored island was built: " + differs;
    }

    int classCount() {
        return classes.size();
    }

    /** A loader of the stored classes over {@code parent}, the parent the island was built over. */
    ClassLoader loader(ClassLoader parent) {
        return new Loader("decaf-island-stored", parent, classes, parents);
    }

    // ---- the file ----

    private static Path file(Path cacheDir, String key) {
        return cacheDir.resolve("classes").resolve(key + ".bin");
    }

    /** The island stored under {@code key}, or null when there is none to trust (class doc). */
    static StoredIsland load(Path cacheDir, String key) {
        try {
            return decode(key, Files.readAllBytes(file(cacheDir, key)));
        } catch (IOException e) {
            return null;
        }
    }

    /** Stores this island under {@code key} and drops all but the newest {@link #KEEP} files. A failed write only loses the entry. */
    void store(Path cacheDir, String key) {
        try {
            Path target = file(cacheDir, key);
            CacheFiles.write(target, encode(key));
            try (var files = Files.list(target.getParent())) {
                files.filter(f -> f.getFileName().toString().endsWith(".bin") && !f.equals(target))
                        .sorted(Comparator.comparing(StoredIsland::age).reversed()).skip(KEEP - 1)
                        .forEach(f -> f.toFile().delete());
            }
        } catch (IOException | java.io.UncheckedIOException e) {
            // The next launch builds again.
        }
    }

    private static long age(Path f) {
        return f.toFile().lastModified();
    }

    static void drop(Path cacheDir, String key) {
        file(cacheDir, key).toFile().delete();
    }

    byte[] encode(String key) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream(1 << 20);
        DataOutputStream out = new DataOutputStream(bytes);
        for (String s : List.of(FORMAT, key, status, islandKey)) text(out, s);
        for (Collection<String> list : List.of(reasons, islandClasses, watched, open, arrays, selection, parents)) {
            out.writeInt(list.size());
            for (String s : list) text(out, s);
        }
        out.writeInt(classes.size());
        for (var c : classes.entrySet()) {
            text(out, c.getKey());
            text(out, c.getValue().source());
            block(out, c.getValue().bytes());
        }
        byte[] body = bytes.toByteArray();
        out.write(HexFormat.of().parseHex(Hashes.sha256(body)));
        return bytes.toByteArray();
    }

    static StoredIsland decode(String key, byte[] file) {
        if (file.length < 32) return null;
        int body = file.length - 32;
        if (!Hashes.sha256(file, 0, body).equals(HexFormat.of().formatHex(file, body, file.length))) return null;
        try (DataInputStream in = new DataInputStream(new ByteArrayInputStream(file, 0, body))) {
            if (!text(in).equals(FORMAT) || !text(in).equals(key)) return null;
            String status = text(in), islandKey = text(in);
            if (!status.equals("OPEN") && !status.equals("PARTIAL")) return null;
            List<List<String>> lists = new ArrayList<>();
            for (int i = 0; i < 7; i++) {
                int n = in.readInt();
                List<String> list = new ArrayList<>();
                for (int j = 0; j < n; j++) list.add(text(in));
                lists.add(list);
            }
            Map<String, Stored> classes = new java.util.HashMap<>();
            for (int n = in.readInt(); n > 0; n--) classes.put(text(in), new Stored(text(in), block(in)));
            if (in.available() != 0) return null;
            return new StoredIsland(status, islandKey, lists.get(0), lists.get(1), lists.get(2), lists.get(3), lists.get(4),
                    lists.get(5), classes, Set.copyOf(lists.get(6)));
        } catch (IOException | RuntimeException e) {
            return null; // the hash matched, so only another version's layout gets here
        }
    }

    private static void block(DataOutputStream out, byte[] bytes) throws IOException {
        out.writeInt(bytes.length);
        out.write(bytes);
    }

    private static byte[] block(DataInputStream in) throws IOException {
        int n = in.readInt();
        if (n < 0 || n > in.available()) throw new IOException("a block of " + n);
        return in.readNBytes(n);
    }

    private static void text(DataOutputStream out, String s) throws IOException {
        block(out, s.getBytes(StandardCharsets.UTF_8));
    }

    private static String text(DataInputStream in) throws IOException {
        return new String(block(in), StandardCharsets.UTF_8);
    }

    /** Defines the stored classes, and nothing else (class doc, "Nothing is guessed"). */
    private static final class Loader extends ClassLoader implements IslandClasses {
        static {
            registerAsParallelCapable();
        }

        private static final ClassLoader PLATFORM = ClassLoader.getPlatformClassLoader();
        private final Map<String, Stored> classes;
        private final Set<String> parents;

        private Loader(String name, ClassLoader parent, Map<String, Stored> classes, Set<String> parents) {
            super(name, parent);
            this.classes = classes;
            this.parents = parents;
        }

        /** Names every island loader leaves to its parent: Decaf's runtime (the aborting stubs call it). */
        static boolean always(String name) {
            return name.startsWith("decaf.rt.");
        }

        @Override
        public boolean isStub(String binary) {
            Stored s = classes.get(binary);
            return s != null && IslandLoader.isStubSource(s.source());
        }

        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            synchronized (getClassLoadingLock(name)) {
                Class<?> c = findLoadedClass(name);
                if (c == null) {
                    Stored s = classes.get(name);
                    if (s != null) c = defineClass(name, s.bytes(), 0, s.bytes().length);
                    else if (always(name) || parents.contains(name)) c = getParent().loadClass(name);
                    else c = platform(name);
                }
                if (resolve) resolveClass(c);
                return c;
            }
        }

        /** A JDK class a name outside the stored code's constant pools asks for (a proxy's, a lambda's), or a counted abort. */
        private static Class<?> platform(String name) {
            try {
                return PLATFORM.loadClass(name);
            } catch (ClassNotFoundException absent) {
                NoClassDefFoundError e = new NoClassDefFoundError("the stored island has no " + name);
                e.initCause(IslandEdge.reached(name + " (not in the stored island)"));
                throw e;
            }
        }
    }
}

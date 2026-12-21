package decaf.rt.island;

import java.nio.charset.StandardCharsets;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * An island's declaration (docs/hotspot/island.md): which game classes it defines from the
 * player's jar, which jar that must be, the modelled kinds of neighbour (slices, identity members
 * and game edges), and which classes must be the JVM's one copy. Parsed from a {@code # decaf island 1} text such as
 * {@code data/island/shapes-26.3.txt}; the file's own header documents the line kinds.
 *
 * <p>Data, not constants: the class set is exact names (no prefixes), so a class the island
 * code reaches that the declaration does not name resolves to the parent (the shim) and can
 * never be defined from the jar by accident.
 */
public final class IslandSet {
    static final String HEADER = "# decaf island 1";

    /** The island's name ({@code island} line). */
    public final String name;
    /** The game version the bundler lists the jar under ({@code version} line). */
    public final String version;
    /** The SHA-256 the inner server jar must have, lowercase hex. */
    public final String jarSha256;
    /** The inner jar's entry in the vanilla bundler. */
    public final String bundlerEntry;
    /** Binary names of the game classes defined from the jar, in declaration order. */
    public final Set<String> classes;
    /** Slice classes (binary name) to the static method names copied from the jar. */
    public final Map<String, Set<String>> slices;
    /** Slice classes (binary name) to the {@code name+descriptor} members that return argument 0. */
    public final Map<String, Set<String>> identities;
    /**
     * Game edges ({@code edge} lines, S2's EDGE-GAME): game classes the island reaches whose state
     * is the launch's (bootstrap state, the loader, the hardware), defined with their real
     * signatures but an initializer and bodies that abort and count.
     */
    public final Set<String> gameEdges;
    /**
     * Island classes that must be the JVM's one copy ({@code singleton} lines, S2's registry
     * rule 1): a value of theirs must be {@code ==} to the world's for the same id (interned
     * keys). A private island loader cannot give that.
     */
    public final Set<String> singletons;
    /**
     * The classes a host call may name when P9's shape gate routes it to the island ({@code entry}
     * lines, I2): island classes (every member is an entry) or slices (their kept methods are).
     * {@code EntryReach} decides per member whether it may answer.
     */
    public final Set<String> entries;
    /**
     * Guard fields ({@code guard <class> <field>} lines, I1 review P2-7), as {@code class.field}
     * (binary class name): mutable statics of the launch's state that a modelled member assumes
     * (the {@code Util.pauseInIde} identity is exact only while {@code SharedConstants.IS_RUNNING_IN_IDE}
     * is false). Any writer outside the island closes it.
     */
    public final Set<String> guards;
    /**
     * Libraries of the game ({@code library} lines): the entry of each jar in the vanilla bundler,
     * to its SHA-256. The island takes a class of one from the player's bundler when the launch's
     * class path has no such class ({@link GameJar#libraryClass}).
     */
    public final Map<String, String> libraries;
    /** SHA-256 of the declaration text, part of the launch key. */
    public final String digest;

    private IslandSet(String name, String version, String jarSha256, String bundlerEntry, Set<String> classes,
            Map<String, Set<String>> slices, Map<String, Set<String>> identities, Set<String> gameEdges,
            Set<String> singletons, Set<String> entries, Set<String> guards,
            Map<String, String> libraries, String digest) {
        this.name = name;
        this.version = version;
        this.jarSha256 = jarSha256;
        this.bundlerEntry = bundlerEntry;
        this.classes = Collections.unmodifiableSet(classes);
        this.slices = Collections.unmodifiableMap(slices);
        this.identities = Collections.unmodifiableMap(identities);
        this.gameEdges = Collections.unmodifiableSet(gameEdges);
        this.singletons = Collections.unmodifiableSet(singletons);
        this.entries = Collections.unmodifiableSet(entries);
        this.guards = Collections.unmodifiableSet(guards);
        this.libraries = Collections.unmodifiableMap(libraries);
        this.digest = digest;
    }

    /** Whether {@code binary} is a game class this island defines from the jar. */
    public boolean isJarClass(String binary) {
        return classes.contains(binary);
    }

    /** Whether {@code binary} is a slice class. */
    public boolean isSlice(String binary) {
        return slices.containsKey(binary);
    }

    /** Whether {@code binary} is a game edge. */
    public boolean isGameEdge(String binary) {
        return gameEdges.contains(binary);
    }

    /** Every name the island loader defines itself from the jar: classes, slices and game edges. */
    public boolean definesFromJar(String binary) {
        return classes.contains(binary) || slices.containsKey(binary) || gameEdges.contains(binary);
    }

    /**
     * Parse a declaration. Any line it does not understand is an error: a declaration that
     * means something other than what Decaf reads must never open an island.
     */
    public static IslandSet parse(String text) {
        List<String> lines = text.lines().toList();
        if (lines.isEmpty() || !lines.get(0).equals(HEADER)) {
            throw new IllegalArgumentException("not an island declaration (first line must be '" + HEADER + "')");
        }
        String name = null, version = null, sha = null, entry = null;
        Set<String> classes = new LinkedHashSet<>();
        Map<String, Set<String>> slices = new LinkedHashMap<>();
        Map<String, Set<String>> identities = new LinkedHashMap<>();
        Set<String> gameEdges = new LinkedHashSet<>();
        Set<String> singletons = new LinkedHashSet<>();
        Set<String> entries = new LinkedHashSet<>();
        Set<String> guards = new LinkedHashSet<>();
        Map<String, String> libraries = new LinkedHashMap<>();
        for (int i = 1; i < lines.size(); i++) {
            String line = lines.get(i);
            if (line.isBlank() || line.startsWith("#")) continue;
            String[] t = line.split(" ");
            String where = "line " + (i + 1) + ": " + line;
            switch (t[0]) {
                case "island" -> name = single(t, where, name);
                case "version" -> version = single(t, where, version);
                case "game-jar-sha256" -> {
                    sha = single(t, where, sha);
                    if (!sha.matches("[0-9a-f]{64}")) throw new IllegalArgumentException("bad SHA-256, " + where);
                }
                case "bundler-entry" -> entry = single(t, where, entry);
                case "library" -> {
                    if (t.length != 3 || !t[1].startsWith("META-INF/libraries/") || !t[2].matches("[0-9a-f]{64}")
                            || libraries.put(t[1], t[2]) != null) {
                        throw new IllegalArgumentException("bad or repeated library, " + where);
                    }
                }
                case "class" -> {
                    if (t.length != 2 || !classes.add(t[1])) throw new IllegalArgumentException("bad or repeated class, " + where);
                }
                case "slice" -> {
                    if (t.length < 3 || slices.containsKey(t[1])) throw new IllegalArgumentException("bad or repeated slice, " + where);
                    slices.put(t[1], new LinkedHashSet<>(List.of(t).subList(2, t.length)));
                }
                case "identity" -> {
                    if (t.length != 3 || t[2].indexOf('(') <= 0) throw new IllegalArgumentException("bad identity, " + where);
                    identities.computeIfAbsent(t[1], k -> new LinkedHashSet<>()).add(t[2]);
                }
                case "edge" -> {
                    if (t.length != 2 || !gameEdges.add(t[1])) throw new IllegalArgumentException("bad or repeated edge, " + where);
                }
                case "singleton" -> {
                    if (t.length != 2 || !singletons.add(t[1])) throw new IllegalArgumentException("bad or repeated singleton, " + where);
                }
                case "entry" -> {
                    if (t.length != 2 || !entries.add(t[1])) throw new IllegalArgumentException("bad or repeated entry, " + where);
                }
                case "guard" -> {
                    if (t.length != 3 || !guards.add(t[1] + "." + t[2])) throw new IllegalArgumentException("bad or repeated guard, " + where);
                }
                default -> throw new IllegalArgumentException("unknown line kind, " + where);
            }
        }
        if (name == null || version == null || sha == null || entry == null || classes.isEmpty()) {
            throw new IllegalArgumentException("island declaration needs island, version, game-jar-sha256, bundler-entry and classes");
        }
        for (String owner : identities.keySet()) {
            if (!slices.containsKey(owner)) throw new IllegalArgumentException("identity member of a class that is not a slice: " + owner);
        }
        for (String slice : slices.keySet()) {
            if (classes.contains(slice)) throw new IllegalArgumentException("a class cannot be both island and slice: " + slice);
        }
        for (String edge : gameEdges) {
            if (classes.contains(edge) || slices.containsKey(edge)) {
                throw new IllegalArgumentException("a game edge cannot also be an island class or slice: " + edge);
            }
        }
        for (String one : singletons) {
            if (!classes.contains(one)) throw new IllegalArgumentException("a singleton must be an island class: " + one);
        }
        for (String e : entries) {
            if (!classes.contains(e) && !slices.containsKey(e)) throw new IllegalArgumentException("an entry must be an island class or a slice: " + e);
        }
        if (!identities.isEmpty() && guards.isEmpty()) {
            throw new IllegalArgumentException("an identity member needs the guard field its model assumes (a guard line)");
        }
        return new IslandSet(name, version, sha, entry, classes, slices, identities, gameEdges, singletons, entries, guards, libraries,
                Hashes.sha256(text.getBytes(StandardCharsets.UTF_8)));
    }

    private static String single(String[] t, String where, String previous) {
        if (t.length != 2 || previous != null) throw new IllegalArgumentException("bad or repeated key, " + where);
        return t[1];
    }
}

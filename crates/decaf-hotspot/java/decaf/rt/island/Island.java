package decaf.rt.island;

import decaf.rt.mixin.Weaving;

import java.io.Closeable;
import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.constantpool.MemberRefEntry;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.function.Function;
import java.util.function.Predicate;

/**
 * One launch's game-class island (docs/hotspot/island.md): the declared value-type classes
 * defined from the player's own game jar, tweaked by every class tweaker of the pack and woven by
 * the launch's Mixin weaver, with one health status and a launch key.
 *
 * <p>Two steps, because Mixin must know the island before it selects:
 * <ol>
 *   <li>{@link #prepare}: locate and pin the jar, read every tweaker with Fabric's own code. Its
 *       {@link #names()} and {@link #tweakedBytes()} go to {@code Weaving.open}, which makes the
 *       weaver keep the selected Mixins whose targets are island classes and lets Mixin read the
 *       real (tweaked) class bytes for them.</li>
 *   <li>{@link #build}: after selection, weave every island class now (so the status covers all
 *       of them), check what was woven, scan for edges, and decide the status.</li>
 * </ol>
 *
 * <p><b>Status.</b> {@link Status#OPEN} only when every rule holds: the jar hash is the pinned
 * one; every declared tweaker was read; the weaver is open in island mode; every island class
 * wove; every selected Mixin on an island class was applied, none of them was left out of the
 * weave, and no island class is in the weaver's uncertain set (nor was selection itself
 * uncertain); the weaver applied exactly Decaf's declared selection on every island class
 * ({@link Declared}); every plugin behind an island Mixin has its config inputs declared; no
 * island class must be the JVM's one copy (a private loader cannot give that); and no selected
 * Mixin may change a slice member, an identity member or a neighbour member that island code
 * references. Anything else is {@link Status#CLOSED}, with the reasons. Edges (mod classes,
 * game edges, handlers) do not close the island: reaching one aborts the call and counts it.
 *
 * <p><b>I1 answers nothing.</b> No mod call reaches the island yet; I2 switches P9's shape gate
 * to it while it is OPEN (the seam: {@link #status()}, {@link #key()}, {@link #loader()}).
 */
public final class Island implements Closeable {
    /**
     * The island's health for this launch. {@code PARTIAL} (I2): every rule holds but the
     * neighbour rule, and the per-entry rule ({@link EntryReach}) found entries whose reach misses
     * every member the neighbour rule forbids; only those may answer.
     */
    public enum Status { OPEN, PARTIAL, CLOSED }

    private static final ClassFile CF = ClassFile.of();

    private final IslandSet set;
    private final GameJar jar;
    private final IslandTweaks tweaks;
    /** Why the island is closed, each once, in the order found. */
    private final java.util.Set<String> reasons = new java.util.LinkedHashSet<>();
    private IslandLoader loader;
    private EdgeScan.Result edges;
    private final Map<String, Set<String>> selected = new TreeMap<>();
    private Status status = Status.CLOSED;
    private String keyText = "";
    private String key = "";
    private final Map<String, byte[]> wovenIsland = new TreeMap<>();
    /** The neighbour rule's reasons, kept apart: they alone may leave the island PARTIAL. */
    private final java.util.Set<String> neighbourReasons = new java.util.LinkedHashSet<>();
    /**
     * Classes the island defines whose weave is uncertain (binary names, {@link Weaving#uncertain}):
     * island classes, slices and reached mod classes. Which Mixins real Fabric weaves into them is
     * not known, so their bytes are not either. They do not close the island: the loader defines
     * each as an edge, so a call that runs any of its code aborts and counts, their own entries are
     * closed, and the island is at most PARTIAL. A subtype of one is excluded with it (what an
     * unknown Mixin adds to a supertype can change how the subtype resolves a call).
     * {@link #uncertainReasons} says so per class.
     */
    private final Set<String> excluded = new TreeSet<>();
    private final Set<String> uncertainReasons = new java.util.LinkedHashSet<>();
    /** Internal owner to the member names a selected Mixin may change there (the neighbour rule's input). */
    private final Map<String, Set<String>> flagged = new TreeMap<>();
    /** Every entry's verdict ({@link EntryReach}), by entry key; empty until the rules all ran. */
    private final Map<String, EntryReach.Verdict> verdicts = new TreeMap<>();
    /** Which reached mod classes are confined to the island, filled by {@link #checkOutsideWrites}; null until then. */
    private Confinement confinement;
    /** How long the I2 passes took, for the report. */
    private String timing = "";
    /** The per-entry rule's instantiable classes, with where each was first instantiated (report only). */
    private final Map<String, String> instantiable = new TreeMap<>();
    /**
     * Island classes whose instances the host makes by converting a plain value in (I2's routing:
     * {@code AABB} and {@code Vec3} by their doubles; {@code Direction}'s constants already exist).
     */
    static final Set<String> CONVERTED = Set.of("net/minecraft/world/phys/AABB", "net/minecraft/world/phys/Vec3");
    /** Whether the per-entry rule is off (revert proofs only: {@code decaf.island.entryRule=off}). */
    private static final boolean ENTRY_RULE_OFF = "off".equals(System.getProperty("decaf.island.entryRule"));

    private Island(IslandSet set, GameJar jar, IslandTweaks tweaks) {
        this.set = set;
        this.jar = jar;
        this.tweaks = tweaks;
    }

    /**
     * Step 1. {@code tweakers} is every tweaker the selected mods declare, in Fabric's mod order:
     * source ({@code modid/path}) to its text, or to null when it could not be read.
     * {@code resolverClassPath} is the pinned {@code DECAF_FABRIC_RESOLVER_CP}. Never throws for
     * a missing or wrong input: the island is then CLOSED with the reason, and {@link #names()}
     * matches nothing, so the weave is the one a launch without an island makes.
     */
    public static Island prepare(IslandSet set, Path gameJar, Path cacheDir, String resolverClassPath,
            List<Map.Entry<String, String>> tweakers) {
        GameJar.Located located = GameJar.open(set, gameJar, cacheDir);
        String[] why = new String[1];
        IslandTweaks tweaks = located.jar() == null ? null : IslandTweaks.open(resolverClassPath, why);
        Island island = new Island(set, located.jar(), tweaks);
        if (located.jar() == null) island.reasons.add(located.failure());
        if (located.jar() != null && tweaks == null) island.reasons.add(why[0]);
        if (tweaks != null) {
            for (var t : tweakers) tweaks.declare(t.getKey(), t.getValue());
            String incomplete = tweaks.complete();
            if (incomplete != null) island.reasons.add(incomplete);
        }
        return island;
    }

    /** The island names Mixin should treat as woven targets (matches nothing without a jar). */
    public Predicate<String> names() {
        return jar == null ? name -> false : set::isJarClass;
    }

    /**
     * The tweaked jar bytes for an island name, which Mixin's service reads in place of the
     * shim's, or null for any other name. Built lazily from the same loader {@link #build} uses.
     */
    public Function<String, byte[]> tweakedBytes() {
        return name -> jar == null || !set.isJarClass(name) ? null : pending().tweakedBytes(name);
    }

    private IslandLoader pendingLoader;
    private Weaving pendingWeaving;
    private IslandLoader.ModBytes pendingMods;
    private ClassLoader pendingParent;
    private boolean pendingHollow;

    /**
     * Where the island will take mod classes from and which loader is its parent. Call before
     * {@code Weaving.open} so Mixin's reads of island bytes and the island's own definitions come
     * from one loader.
     */
    public void bind(IslandLoader.ModBytes mods, ClassLoader parent, boolean hollow) {
        this.pendingMods = mods;
        this.pendingParent = parent;
        this.pendingHollow = hollow;
    }

    private synchronized IslandLoader pending() {
        if (pendingLoader == null) {
            if (pendingParent == null) throw new IllegalStateException("Island.bind was not called");
            pendingLoader = new IslandLoader(set, jar, tweaks, new LateWeaving(), pendingMods, pendingParent, pendingHollow);
        }
        return pendingLoader;
    }

    /**
     * What the launch declares for the island (in I2, the host), each part checked or keyed.
     *
     * @param selection island class (binary name) to the Mixins Decaf's own selected-Mixin
     *     computation weaves into it ({@code HostContext::mixin_selection}, linked Mixins and the
     *     plugins' decisions included; {@code ?} after one whose plugin's decision is not known).
     *     The weaver's applied set must equal it, class by class: S2 found a hand-made set that
     *     missed a Mixin while every value still matched.
     * @param plugins Mixin class to its config's plugin class, for every selected Mixin whose
     *     config has one. A plugin's {@code onLoad} may read config files that change what the
     *     Mixins do (S2: packetfixer's quota).
     * @param configInputs the declared config files a plugin may read (path to SHA-256), or null
     *     when they are not declared: then an island Mixin with a plugin closes the island.
     * @param launchKey the launch's own key (mod jars, flags, environment), which the island key
     *     extends; null when unknown.
     * @param parentKey {@link #parentKey} of the class path the island's parent serves (Decaf's
     *     shims, then the libraries); null when unknown, which closes the island.
     */
    public record Declared(Map<String, Set<String>> selection, Map<String, String> plugins,
            Map<String, String> configInputs, String launchKey, ModFiles modFiles, String parentKey) {
        /** I1's four parts, with the mod files undeclared (which closes an island that has guards or classes). */
        public Declared(Map<String, Set<String>> selection, Map<String, String> plugins,
                Map<String, String> configInputs, String launchKey) {
            this(selection, plugins, configInputs, launchKey, null, null);
        }
    }

    /**
     * The key of a parent class path: its jars' names and SHA-256s, in class path order, without
     * Decaf's runtime (whose content the launch key names) and without directories (the launch's
     * own overlay of access-widened shims, written from jars the launch key names). The harness
     * and the launch compute it here alike, so equal keys mean the same parent.
     */
    public static String parentKey(List<Map.Entry<String, String>> jars) {
        StringBuilder t = new StringBuilder("decaf island parent 1\n");
        for (var j : jars) t.append(j.getValue()).append("  ").append(j.getKey()).append('\n');
        return Hashes.sha256(t.toString().getBytes(StandardCharsets.UTF_8));
    }

    /**
     * One file of a mod jar of the launch (nested jars included, at any depth): every class file
     * ({@code path} ends {@code .class}) and every text resource ({@code fabric.mod.json}, Mixin
     * configs, {@code META-INF/services}, other configuration). I2 reads them once per build for
     * writes to island state and confinement.
     */
    public record PackFile(String path, byte[] bytes) {}

    /**
     * The launch's mod files, streamed: {@code each} is called once per file, possibly on
     * several threads at once and in any order, and must not keep it (the pack does not fit in a
     * launch's heap at once). It returns once every file was handled.
     */
    @FunctionalInterface
    public interface ModFiles {
        void forEach(java.util.function.Consumer<PackFile> each);
    }

    private Declared declared;

    /**
     * Step 2, after {@code weaving.start()}. {@code auditRows} are the weaver's
     * {@code Weaving#auditRows} (every Mixin that applies on this side, with the names it may
     * touch), or a superset of them; null means unknown, which closes the island. {@code declared}
     * is what the launch declares ({@link Declared}); null closes the island.
     */
    public void build(Weaving weaving, String[] auditRows, Declared declared) {
        this.declared = declared;
        pendingWeaving = weaving;
        if (jar == null) {
            decide(weaving);
            return;
        }
        loader = pending();
        if (weaving == null) {
            reasons.add("no Mixin weaver in this launch");
        } else if (weaving.failure() != null) {
            reasons.add("Mixin weaver failed: " + weaving.failure());
        } else if (!weaving.islandMode()) {
            reasons.add("the Mixin weaver was not opened with this island");
        } else {
            if (!set.singletons.isEmpty()) {
                reasons.add("island classes " + set.singletons + " must be the JVM's one copy, and this island's loader is private");
            }
            if (!pendingHollow) {
                checkParent();
                checkLibraries();
            }
            weaveAll(weaving);
            checkSelection(weaving);
            checkDeclared(weaving);
            // I1 review P2-8: the island key extends the launch's own key (mod jar bytes, flags,
            // environment); without it, a cache keyed by the island key could serve across a mod update.
            if (declared == null || declared.launchKey() == null) reasons.add("the launch key is unknown");
            if (declared == null || declared.parentKey() == null) reasons.add("the island's parent class path is unknown");
            if (auditRows == null) reasons.add("the weaver's Mixin audit rows are unknown");
            else checkNeighbours(auditRows);
            // I2 round 3: a reason found so far closes the island whatever follows (only the
            // neighbour rule's reasons, kept apart, may leave it PARTIAL), so the edge scan, the
            // pack pass and the per-entry rule are skipped then: they would only add reasons to
            // an island that is CLOSED already, at about 15 s per server start on the 198.
            long t0 = System.nanoTime();
            if (reasons.isEmpty()) scanEdges();
            // After the scan: it weaves the mod classes the island reaches, and a counted call
            // during a weave makes that class uncertain too.
            if (reasons.isEmpty() && edges != null) exclude(weaving);
            long t1 = System.nanoTime();
            if (reasons.isEmpty() && auditRows != null && edges != null) passAndEntries(weaving, auditRows);
            long t2 = System.nanoTime();
            timing = "edge-scan " + (t1 - t0) / 1_000_000 + " ms, pack+entries " + (t2 - t1) / 1_000_000 + " ms"
                    + (restored != null ? " (from the entry cache)" : "");
        }
        reasons.addAll(neighbourReasons);
        reasons.addAll(uncertainReasons);
        decide(weaving);
        loader.seal();
    }

    /**
     * Fills {@link #excluded}: every class of the island whose weave may not be real Fabric's. For
     * an island class that is an uncertain weave ({@link #checkSelection} already closed the
     * island for a Mixin left out of it or not applied to it); for a reached mod class, all
     * three. An uncertain class the host converts values into closes the island.
     */
    private void exclude(Weaving weaving) {
        Set<String> defined = new TreeSet<>(set.classes);
        defined.addAll(set.slices.keySet());
        Set<String> mods = new TreeSet<>(edges.reached());
        defined.addAll(mods);
        Map<String, String> why = new TreeMap<>();
        for (String name : defined) if (weaving.uncertain(name)) why.put(name, "is uncertain");
        // Not for a slice: only its declared members run, and the audit rows name every Mixin a
        // plugin might have applied there (checkNeighbours).
        for (String name : defined) {
            if (!set.isSlice(name) && weaving.selectionUncertain(name)) why.put(name, "is uncertain (a config plugin's decision is not known)");
        }
        Map<String, Set<String>> kept = weaving.selectedOn(mods::contains);
        Map<String, List<String>> leftOut = weaving.leftOutOn(mods::contains);
        if (kept == null || leftOut == null) {
            reasons.add("the weaver cannot report its selection on the mod classes the island reaches");
            return;
        }
        leftOut.forEach((mixin, targets) -> targets.forEach(t -> why.putIfAbsent(t, "leaves out Mixin " + mixin)));
        kept.forEach((name, mixins) -> {
            Set<String> applied = mixins.isEmpty() ? Set.of() : weaving.appliedMixins(name);
            for (String mixin : mixins) {
                if (applied == null || !applied.contains(mixin)) why.putIfAbsent(name, "may lack selected Mixin " + mixin);
            }
        });
        excluded.addAll(why.keySet());
        if (excluded.isEmpty()) return;
        try {
            for (int before = -1; before != excluded.size(); ) {
                before = excluded.size();
                for (String name : defined) {
                    if (excluded.contains(name)) continue;
                    // The woven bytes, never bytesFor: that may define classes, before the loader
                    // knows which are excluded. A slice has no supertypes.
                    byte[] bytes = set.isJarClass(name) ? wovenIsland.get(name) : set.isSlice(name) ? null : loader.wovenMod(name);
                    if (bytes == null) continue;
                    ClassModel m = CF.parse(bytes);
                    java.util.stream.Stream.concat(m.superclass().stream(), m.interfaces().stream())
                            .filter(t -> excluded.contains(t.asInternalName().replace('/', '.'))).findFirst()
                            .ifPresent(t -> excluded.add(name));
                }
            }
        } catch (IOException | RuntimeException | LinkageError e) {
            reasons.add("the subtypes of the classes with an uncertain weave are unknown: " + Weaving.describe(e));
        }
        for (String name : excluded) {
            // An edge aborts already, whatever wove it.
            if (!edges.edges().contains(name)) {
                uncertainReasons.add("the weave of " + name + " " + why.getOrDefault(name, "is uncertain (a supertype's is)")
                        + ": a call that runs it counts");
            }
            // The host would make instances of it, whose overrides nothing here can know.
            if (CONVERTED.contains(name.replace('.', '/'))) {
                reasons.add("the host converts values into " + name + ", whose weave is uncertain");
            }
        }
        loader.excluded(excluded);
    }

    /** Whether every one of {@code targets} (internal names) is an island class with a known weave. */
    private boolean insideIsland(List<String> targets) {
        return targets != null && !targets.isEmpty() && targets.stream().map(t -> t.replace('/', '.'))
                .allMatch(t -> set.isJarClass(t) && !excluded.contains(t));
    }

    /**
     * I2 round 3: what the pack pass and the per-entry rule decided, cached on the player's
     * machine by {@link #entryKey}: the reasons the pack pass added (it closes the island on
     * them), how many entries the rule judged and which it opened. Names only, no class bytes.
     */
    public record Cached(List<String> reasons, int entries, List<String> open) {}

    /** I2 round 3: where {@link Cached} results live (LaunchIsland's directory in a launch); none in the harness. */
    public interface EntryCache {
        Cached get(String key);
        void put(String key, Cached value);
    }

    private EntryCache entryCache;
    /** The cached result this build used in place of the pack pass and the per-entry rule, or null. */
    private Cached restored;

    /** Use {@code cache} for the pack pass and the per-entry rule (call before {@link #build}). */
    public void entryCache(EntryCache cache) {
        this.entryCache = cache;
    }

    /**
     * The pack pass (writes to island state, confinement) and then the per-entry rule, or their
     * cached result when {@link #entryKey} matches one. The pack pass runs after the edge scan:
     * it also decides which reached mod classes are confined.
     */
    private void passAndEntries(Weaving weaving, String[] auditRows) {
        String k = entryCache == null ? null : entryKey(weaving, auditRows);
        Cached hit = k == null ? null : entryCache.get(k);
        if (hit != null) {
            restored = hit;
            reasons.addAll(hit.reasons());
            return;
        }
        // build() calls this only while no reason is recorded, so every reason now is the pack pass's.
        checkOutsideWrites(weaving, auditRows);
        List<String> added = List.copyOf(reasons);
        if (reasons.isEmpty()) evaluateEntries();
        if (k != null) {
            List<String> open = new java.util.ArrayList<>();
            for (var v : verdicts.values()) if (v.open()) open.add(v.entry().key());
            entryCache.put(k, new Cached(added, verdicts.size(), open));
        }
    }

    /**
     * The key of {@link Cached}: everything the pack pass and the per-entry rule read. The launch
     * key (every class-path jar by content, so every mod file the pack pass scans; the config key
     * with the game jar and config files; Decaf's own runtime and host; the JVM), the declaration,
     * the game jar, the tweaks, the layout, the selection, every woven island class by content,
     * the audit rows (the neighbour rule's flagged members), the edge scan's answer, and the
     * plugins and config inputs. Null (no caching) without a launch key.
     */
    private String entryKey(Weaving weaving, String[] auditRows) {
        if (declared == null || declared.launchKey() == null) return null;
        StringBuilder t = new StringBuilder("decaf island entries 2\n");
        t.append("launch ").append(declared.launchKey()).append('\n');
        t.append("parent ").append(declared.parentKey()).append('\n');
        t.append("island ").append(set.name).append(' ').append(set.digest).append('\n');
        t.append("jar ").append(jar.sha256).append('\n');
        if (tweaks != null) t.append("tweaks ").append(tweaks.digest()).append('\n');
        t.append("layout ").append(layoutName()).append(" rule ").append(ENTRY_RULE_OFF ? "off" : "on").append('\n');
        t.append("weaver ").append(weaving.libraries()).append('\n');
        selected.forEach((target, mixins) -> t.append("selected ").append(target).append(' ').append(String.join(",", mixins)).append('\n'));
        new TreeMap<>(wovenIsland).forEach((name, bytes) -> t.append("woven ").append(name).append(' ').append(Hashes.sha256(bytes)).append('\n'));
        for (String name : excluded) t.append("uncertain ").append(name).append('\n');
        for (String row : auditRows) t.append("audit ").append(row).append('\n');
        t.append("edges ").append(String.join(",", new TreeSet<>(edges.edges()))).append('\n');
        for (String name : new TreeSet<>(edges.reached())) {
            byte[] bytes;
            try {
                bytes = loader.wovenMod(name);
            } catch (IOException | RuntimeException | LinkageError e) {
                return null;
            }
            t.append("reached ").append(name).append(' ').append(bytes == null ? "-" : Hashes.sha256(bytes)).append('\n');
        }
        for (var h : edges.handlerEdges()) t.append("handler-edge ").append(h.label()).append(' ').append(h.method()).append('\n');
        if (declared.plugins() != null) new TreeMap<>(declared.plugins()).forEach((m, plugin) -> t.append("plugin ").append(m).append(' ').append(plugin).append('\n'));
        if (declared.configInputs() != null) new TreeMap<>(declared.configInputs()).forEach((path, sha) -> t.append("config-input ").append(path).append(' ').append(sha).append('\n'));
        return Hashes.sha256(t.toString().getBytes(StandardCharsets.UTF_8));
    }

    /**
     * The launch layout's premise: the parent serves Decaf's shim of every island class, as the
     * host's class path does. The rules decide by it (a parent class is a library unless its
     * class path root holds shims), so an island under any other parent proves nothing about a
     * launch and closes. This is what keeps the harness's class path a launch's.
     */
    private void checkParent() {
        Set<String> missing = new TreeSet<>();
        for (String c : set.classes) if (!servedByParent(c)) missing.add(c);
        if (!missing.isEmpty()) reasons.add("the island's parent is no launch's class path: it has no shim of " + missing);
    }

    /**
     * Every class the game's own island code names must be there, as it is in the game: the
     * launch's class path may leave out a library ({@link IslandSet#libraries} pins the ones the
     * island takes from the player's bundler then). A missing one would make calls fail that
     * succeed in the game. A mod jar's copy of such a class is neither the game's nor surely what
     * Fabric would load.
     */
    private void checkLibraries() {
        Set<String> names = new TreeSet<>(), missing = new TreeSet<>(), copied = new TreeSet<>();
        for (String c : set.classes) names.addAll(ClassShapes.named(loader.tweakedBytes(c)));
        try {
            for (String n : names) {
                if (n.startsWith("java/") || jar.has(n) || servedByParent(n.replace('/', '.'))) continue;
                if (jar.libraryClass(n) == null) missing.add(n);
                else if (pendingMods.bytes(n) != null) copied.add(n);
            }
        } catch (IOException | RuntimeException e) {
            reasons.add("the game's libraries are unreadable: " + Weaving.describe(e));
        }
        if (!missing.isEmpty()) reasons.add("neither the launch's class path nor the declared game jar has library classes the game names: " + missing);
        if (!copied.isEmpty()) reasons.add("a mod jar has its own copy of game library classes the class path lacks: " + copied);
    }

    /** Whether the island takes class {@code binary} from the player's bundler. */
    private boolean bundledLibrary(String binary) {
        try {
            return !servedByParent(binary) && jar.libraryClass(binary.replace('.', '/')) != null;
        } catch (IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }

    private void weaveAll(Weaving weaving) {
        for (String name : set.classes) {
            try {
                wovenIsland.put(name, loader.wovenIsland(name));
            } catch (VirtualMachineError e) {
                throw e;
            } catch (Throwable e) {
                // Any failure closes the island, never the launch: the weaver reports a failed
                // transformation as decaf.rt.Refused (an Error), Mixin's own as an Error too.
                reasons.add("island class " + name + " did not weave: " + Weaving.describe(e));
            }
        }
    }

    private void checkSelection(Weaving weaving) {
        // Some classes' uncertain selection only excludes them (exclude). All of them: a count no
        // plugin answers for, and nothing is left to open.
        if (set.classes.stream().allMatch(weaving::selectionUncertain)) {
            reasons.add("Mixin's selection is uncertain for every island class");
        }
        Map<String, Set<String>> kept = weaving.selectedOn(set::isJarClass);
        Map<String, List<String>> leftOut = weaving.leftOutOn(set::isJarClass);
        if (kept == null || leftOut == null) {
            reasons.add("the weaver cannot report its island selection");
            return;
        }
        selected.putAll(kept);
        leftOut.forEach((mixin, targets) -> {
            List<String> sure = targets.stream().filter(t -> !weaving.selectionUncertain(t)).toList();
            if (!sure.isEmpty()) reasons.add("Mixin " + mixin + " targets island " + sure + " but was left out of the weave");
        });
        for (String name : set.classes) {
            Set<String> want = kept.getOrDefault(name, Set.of());
            if (want.isEmpty() || weaving.selectionUncertain(name)) continue;
            Set<String> applied = weaving.appliedMixins(name);
            if (applied == null) {
                reasons.add("the weaver cannot say which Mixins it applied to " + name);
                continue;
            }
            for (String mixin : want) {
                if (!applied.contains(mixin)) reasons.add("selected Mixin " + mixin + " was not applied to island class " + name);
            }
        }
    }

    /**
     * S2 rules 1 and 2: the weaver applied exactly Decaf's declared selection on every island
     * class, and every plugin behind an island Mixin has its config inputs declared.
     */
    private void checkDeclared(Weaving weaving) {
        if (declared == null || declared.selection() == null) {
            reasons.add("Decaf's selected-Mixin set for the island classes is not declared");
            return;
        }
        Set<String> appliedAll = new TreeSet<>();
        for (String name : set.classes) {
            Set<String> applied = weaving.appliedMixins(name);
            if (applied == null) {
                // I1 review P2-6: checkSelection asks only for classes Decaf selected Mixins on, so
                // an unknown applied set on any other island class must close the island here.
                reasons.add("the weaver cannot say which Mixins it applied to " + name);
                continue;
            }
            appliedAll.addAll(applied);
            // Which Mixins it has is not known, to either side: the class is excluded instead.
            if (weaving.selectionUncertain(name)) continue;
            Set<String> want = declared.selection().getOrDefault(name, Set.of());
            for (String mixin : want) {
                if (mixin.endsWith("?")) reasons.add("Decaf is not certain of Mixin " + mixin + " on " + name + ", though the weaver is");
                else if (!applied.contains(mixin)) reasons.add("Decaf selects Mixin " + mixin + " on " + name + ", which the weaver did not apply");
            }
            for (String mixin : applied) {
                if (!want.contains(mixin)) reasons.add("the weaver applied Mixin " + mixin + " on " + name + ", which Decaf's selection does not list");
            }
        }
        Map<String, String> plugins = declared.plugins() == null ? Map.of() : declared.plugins();
        for (String mixin : appliedAll) {
            String plugin = plugins.get(mixin);
            if (plugin != null && declared.configInputs() == null) {
                reasons.add("Mixin " + mixin + " has plugin " + plugin + ", whose config inputs are not declared");
            }
        }
        if (declared.plugins() == null) reasons.add("the plugins of the island's Mixin configs are not declared");
    }

    /**
     * No selected Mixin may change what a slice or identity member does, or a member of a
     * neighbour class (outside the island) that island code references: the island runs the
     * slice's copied body, the identity model, or the neighbour's unwoven answer for them.
     * An audit row is {@code modId \t mixin \t targets \t names} (Configs.auditRow); {@code *}
     * in names means it may touch anything.
     */
    /** Jar classes outside the declaration that island code names (NEIGHBOUR stubs in a launch), for the key. */
    private final Set<String> neighbourRefs = new TreeSet<>();

    private void checkNeighbours(String[] auditRows) {
        Map<String, Set<String>> touchable = new TreeMap<>();
        set.slices.forEach((slice, kept) -> {
            Set<String> names = touchable.computeIfAbsent(slice.replace('.', '/'), k -> new TreeSet<>());
            names.addAll(kept);
            for (String member : set.identities.getOrDefault(slice, Set.of())) names.add(member.substring(0, member.indexOf('(')));
        });
        // Which island classes reference each neighbour member, for the reasons.
        Map<String, Set<String>> from = new TreeMap<>();
        for (var woven : wovenIsland.entrySet()) {
            ClassModel model = CF.parse(woven.getValue());
            for (var entry : model.constantPool()) {
                if (!(entry instanceof MemberRefEntry ref)) continue;
                String owner = ref.owner().asInternalName();
                if (owner.startsWith("[") || owner.startsWith("java/")) continue;
                String binary = owner.replace('/', '.');
                // A game edge never runs a body in the island (every use aborts and counts). I2: nor
                // does any other jar class outside the declaration: the launch layout defines it
                // as an aborting NEIGHBOUR stub (IslandLoader#definesNeighbour; the harness's
                // hollow layout has no members at all), so no Mixin on it can change an answer.
                // Only slices and identities run modelled game code for a world-owning class.
                if (set.isJarClass(binary) || set.isGameEdge(binary) || !jar.has(owner)) continue;
                neighbourRefs.add(owner);
                if (!set.isSlice(binary)) continue;
                touchable.computeIfAbsent(owner, k -> new TreeSet<>()).add(ref.name().stringValue());
                from.computeIfAbsent(owner + "." + ref.name().stringValue(), k -> new TreeSet<>()).add(woven.getKey());
            }
        }
        for (String row : auditRows) {
            String[] f = row.split("\t", -1);
            if (f.length < 4) {
                reasons.add("malformed Mixin audit row: " + row);
                continue;
            }
            Set<String> names = new TreeSet<>(List.of(f[3].split(",")));
            for (String target : f[2].split(",")) {
                if (target.equals("?")) {
                    // I1 review P2-2: an unreadable Mixin's targets are unknown; it may target a
                    // slice, so it closes the island (this check used to sit after a lookup that
                    // could never match "?").
                    reasons.add("Mixin " + f[1] + " (" + f[0] + ") has unknown targets");
                    continue;
                }
                Set<String> members = touchable.get(target);
                if (members == null) continue;
                // I1 review P2-3, applied to what is left of the rule. Neighbours are now aborting
                // stubs (no body runs), so dispatch, inheritance and <clinit> on them change no
                // answer. A slice keeps only static methods whose bodies read no field of the class
                // and call only kept members, the island and the JDK (ClassShapes.slice refuses
                // anything else), so a Mixin can change a slice answer only by naming the member,
                // by a pattern ("*", from the audit row's selectors) or by an @Overwrite alias
                // (Configs.selectors widens those to "*"); an added interface or a merged
                // initializer cannot.
                boolean all = names.contains("*") || names.contains("?");
                Set<String> hit = new TreeSet<>(members);
                if (!all) hit.retainAll(names);
                if (!hit.isEmpty()) {
                    flagged.computeIfAbsent(target, k -> new TreeSet<>()).addAll(all ? Set.of("*") : hit);
                    String kind = set.isSlice(target.replace('/', '.')) ? "slice" : "neighbour";
                    Set<String> users = new TreeSet<>();
                    for (String member : hit) users.addAll(from.getOrDefault(target + "." + member, Set.of(kind + " body")));
                    neighbourReasons.add("Mixin " + f[1] + " (" + f[0] + ") may change " + kind + " " + target + " members "
                            + (all ? "(any)" : hit) + " that the island uses (from " + String.join(", ", users) + ")");
                }
            }
        }
    }

    /**
     * I1 review P2-7 and design risk 6: state the island reads that code outside it may write.
     * <ul>
     *   <li>A guard field ({@code guard} lines): a selected Mixin on its class, or any mod class
     *       that names the field (a {@code putstatic}, or its name as a constant, which reflection
     *       needs), closes the island.</li>
     *   <li>A static of an island class: in the real game a mod could write it, and the island's
     *       copy would never see that. Any mod class (outside the island's own weave) with a
     *       {@code putstatic} to an island class closes the island.</li>
     * </ul>
     * Mixin classes that do not apply on this side are skipped (their config is not selected);
     * a selected Mixin whose targets are all island classes runs inside the island, where its
     * writes are the real ones. Every other class of every mod jar is scanned.
     */
    private void checkOutsideWrites(Weaving weaving, String[] auditRows) {
        if (set.guards.isEmpty() && set.classes.isEmpty()) return;
        Map<String, List<String>> targetsOf = new java.util.HashMap<>();
        for (String row : auditRows) {
            String[] f = row.split("\t", -1);
            if (f.length < 4) continue;
            targetsOf.put(f[1], List.of(f[2].split(",")));
            for (String guard : set.guards) {
                String owner = guard.substring(0, guard.lastIndexOf('.')).replace('.', '/');
                if (targetsOf.get(f[1]).contains(owner)) {
                    reasons.add("selected Mixin " + f[1] + " (" + f[0] + ") targets " + owner + ", whose guard field " + guard + " the island assumes");
                }
            }
        }
        if (declared == null || declared.modFiles() == null) {
            reasons.add("the launch's mod classes are not declared, so writes to island state from outside it are unknown");
            return;
        }
        Set<String> candidates = new TreeSet<>();
        if (edges != null) for (String c : edges.reached()) if (!edges.edges().contains(c)) candidates.add(c.replace('.', '/'));
        confinement = new Confinement(candidates);
        Set<String> guardNames = new TreeSet<>();
        for (String guard : set.guards) guardNames.add(guard.substring(guard.lastIndexOf('.') + 1));
        Set<String> owners = new TreeSet<>();
        for (String c : set.classes) owners.add(c.replace('.', '/'));
        for (String guard : set.guards) owners.add(guard.substring(0, guard.lastIndexOf('.')).replace('.', '/'));
        PackFilter filter = new PackFilter(confinement.roots(), guardNames, owners);
        Set<String> found = java.util.Collections.synchronizedSet(new TreeSet<>());
        // A check of the filter: read what it skips as well, and close if that would have told anything.
        Confinement skipped = CHECK_FILTER ? new Confinement(candidates) : null;
        Set<String> missed = java.util.Collections.synchronizedSet(new TreeSet<>());
        var counts = new java.util.concurrent.atomic.AtomicIntegerArray(2);
        declared.modFiles().forEach(file -> {
            boolean keeps = filter.keeps(file.path(), file.bytes());
            if (keeps) scanPackFile(file, weaving, targetsOf, guardNames, confinement, found);
            else if (CHECK_FILTER) scanPackFile(file, weaving, targetsOf, guardNames, skipped, missed);
            counts.incrementAndGet(keeps ? 0 : 1);
        });
        reasons.addAll(found);
        if (CHECK_FILTER) {
            if (skipped.toldAnything()) missed.add("a class the island reaches is named");
            for (String m : missed) reasons.add("the pack filter skipped a file that matters: " + m);
            filterCheck = "pack filter read " + counts.get(0) + " files, skipped " + counts.get(1) + ", " + missed.size() + " missed";
        }
    }

    /** {@code -Ddecaf.island.checkFilter=true}: {@link PackFilter} against the whole pack (tests/island/controls.sh). */
    private static final boolean CHECK_FILTER = Boolean.getBoolean("decaf.island.checkFilter");
    private String filterCheck;

    private static final String MIXIN = "Lorg/spongepowered/asm/mixin/Mixin;";

    /** Whether {@code model} carries {@code @Mixin} (class retention; a runtime one would do as well). */
    static boolean isMixin(ClassModel model) {
        return java.util.stream.Stream.concat(
                model.findAttribute(java.lang.classfile.Attributes.runtimeInvisibleAnnotations()).stream().flatMap(a -> a.annotations().stream()),
                model.findAttribute(java.lang.classfile.Attributes.runtimeVisibleAnnotations()).stream().flatMap(a -> a.annotations().stream()))
                .anyMatch(a -> a.className().equalsString(MIXIN));
    }

    /** One file of {@link #checkOutsideWrites}'s pack pass, on any thread: what it names goes to {@code confinement}, reasons to {@code found}. */
    private void scanPackFile(PackFile file, Weaving weaving, Map<String, List<String>> targetsOf, Set<String> guardNames,
            Confinement confinement, Set<String> found) {
        if (!file.path().endsWith(".class")) {
            confinement.resource(file.path(), file.bytes());
            return;
        }
        ClassModel model;
        try {
            model = CF.parse(file.bytes());
        } catch (RuntimeException unreadable) {
            found.add("a mod class cannot be read for writes to island state: " + unreadable);
            return;
        }
        String name = model.thisClass().asInternalName().replace('/', '.');
        List<String> mixinTargets = targetsOf.get(name);
        // Only a class that is itself a Mixin runs nowhere when no selected config applies it. Any
        // other class of a Mixin package (a config plugin, its helpers) is live: Mixin or the
        // plugin loads it in the launch.
        boolean unapplied = mixinTargets == null && weaving.mixinPackage(name) && isMixin(model);
        // A Mixin on an excluded class runs in the real game but not here, so what it names or
        // writes is live outside the island.
        boolean islandOnly = unapplied || insideIsland(mixinTargets);
        confinement.classFile(model, islandOnly);
        if (unapplied) return; // not applied on this side
        boolean insideIsland = insideIsland(mixinTargets);
        // Reads are harmless (they see the launch's value, the island's model assumes it); only
        // writes and reflective access by name (a String constant equal to the field's name) count.
        boolean islandField = false, guardRef = false;
        for (var entry : model.constantPool()) {
            if (entry instanceof java.lang.classfile.constantpool.FieldRefEntry ref) {
                String owner = ref.owner().asInternalName().replace('/', '.');
                if (set.guards.contains(owner + "." + ref.name().stringValue())) guardRef = true;
                if (set.isJarClass(owner)) islandField = true;
            } else if (entry instanceof java.lang.classfile.constantpool.StringEntry str && guardNames.contains(str.stringValue())
                    && !insideIsland) {
                found.add("mod class " + name + " names guard field " + str.stringValue() + " as a string (reflection)");
            }
        }
        if (!guardRef && (!islandField || insideIsland)) return;
        for (var method : model.methods()) {
            if (method.code().isEmpty()) continue;
            for (var e : method.code().get()) {
                if (!(e instanceof java.lang.classfile.instruction.FieldInstruction fi) || fi.opcode() != java.lang.classfile.Opcode.PUTSTATIC) continue;
                String owner = fi.owner().asInternalName().replace('/', '.');
                if (set.guards.contains(owner + "." + fi.name().stringValue())) {
                    found.add("mod class " + name + " writes guard field " + owner + "." + fi.name().stringValue());
                } else if (!insideIsland && set.isJarClass(owner) && !excluded.contains(owner)) {
                    found.add("mod class " + name + " writes island static " + owner + "." + fi.name().stringValue());
                }
            }
        }
    }

    /**
     * Whether {@code binary} is a game or loader class outside the island. In a launch the parent
     * also serves shims of game classes the server jar does not have (the client's): they are the
     * host's, never a library, so the class path root an island class's own shim comes from
     * decides.
     */
    private boolean outsideGame(String binary) {
        if (binary.startsWith("net.fabricmc.") || jar.has(binary.replace('.', '/'))) return true;
        return outsideGame.computeIfAbsent(binary, name -> {
            String root = parentRoot(name);
            return root != null && shimRoots().contains(root);
        });
    }

    private final Map<String, Boolean> outsideGame = new java.util.HashMap<>();
    private Set<String> shimRoots;

    /** Every class path root of the parent that holds a shim of an island class. */
    private Set<String> shimRoots() {
        if (shimRoots != null) return shimRoots;
        Set<String> out = new TreeSet<>();
        for (String c : set.classes) {
            String root = parentRoot(c);
            if (root != null) out.add(root);
        }
        return shimRoots = out;
    }

    /** The class path root the parent finds class {@code binary} in, or null. */
    private String parentRoot(String binary) {
        String path = binary.replace('.', '/') + ".class";
        java.net.URL url = loader.getParent().getResource(path);
        if (url == null) return null;
        String text = url.toString();
        return text.endsWith(path) ? text.substring(0, text.length() - path.length()) : text;
    }

    private final Map<String, Boolean> served = new java.util.HashMap<>();

    /** Whether the island's parent has class {@code binary}. */
    private boolean servedByParent(String binary) {
        return served.computeIfAbsent(binary, n -> parentRoot(n) != null);
    }

    private decaf.rt.sandbox.IslandGate gate;

    /**
     * Why instruction {@code e} of mod code may not run in the island: an effect
     * ({@link EdgeScan#effect}), or JVM state that H6 models, guards, counts or refuses for the
     * launch's copy of the same code (the island's copy is not rewritten).
     */
    private String modEffect(java.lang.classfile.CodeElement e) {
        return effect(e, false);
    }

    private String effect(java.lang.classfile.CodeElement e, boolean game) {
        if (!(e instanceof java.lang.classfile.instruction.InvokeInstruction i)) return effectOf(e, game);
        // A call's answer depends on nothing but these, and the same few members are asked thousands of times.
        String key = (game ? "g" : "m") + i.opcode().ordinal() + i.owner().asInternalName() + "." + i.name().stringValue() + i.type().stringValue();
        return callEffects.computeIfAbsent(key, k -> java.util.Optional.ofNullable(effectOf(e, game))).orElse(null);
    }

    /** {@link #effect}'s answers for calls. */
    private final Map<String, java.util.Optional<String>> callEffects = new java.util.HashMap<>();

    private String effectOf(java.lang.classfile.CodeElement e, boolean game) {
        // The aborts Decaf itself put into an edge's or a slice's body.
        if (e instanceof java.lang.classfile.instruction.InvokeInstruction i
                && i.owner().asInternalName().startsWith("decaf/rt/island/")) return null;
        String effect = EdgeScan.effect(e);
        if (effect != null) return effect;
        if (gate == null) gate = new decaf.rt.sandbox.IslandGate(loader::view);
        return game ? gate.game(e, receivers()) : gate.mod(e, receivers());
    }

    /**
     * {@link EntryReach.Effects}: {@link #modEffect} for a mod class and for what Mixin put into an
     * island class. An instruction the class had before weaving, in the same method, is the
     * game's: there only what H6 models, guards or refuses is barred ({@code IslandGate.game}).
     */
    private String effect(String method, java.lang.classfile.CodeElement e) {
        String why = modEffect(e);
        if (why == null) return null;
        int dot = method.indexOf('.');
        String owner = method.substring(0, dot).replace('/', '.');
        if (!set.definesFromJar(owner)) return why;
        Set<String> own = gameEffects.computeIfAbsent(method, k ->
                EdgeScan.methodEffects(CF.parse(loader.tweakedBytes(owner)), k.substring(dot + 1), this::modEffect));
        return own.contains(why) ? effect(e, true) : why;
    }

    /** What each island method did before weaving ({@link #modEffect}'s texts), by {@code owner.name desc}. */
    private final Map<String, Set<String>> gameEffects = new java.util.HashMap<>();

    private Set<String> receivers;

    /**
     * Every class (internal names) mod code in the island could make an instance of, for a call
     * H6 decides by its receiver's class: the island classes, every mod class any of them names,
     * through any mod class (edges included: a superset of what the scan reaches), and every
     * outside class one of those constructs. An object a library call returns is not listed: H6
     * passed that call, and docs/hotspot/island.md names it as the residual.
     */
    private Set<String> receivers() {
        if (receivers != null) return receivers;
        Set<String> out = new TreeSet<>();
        java.util.ArrayDeque<String> work = new java.util.ArrayDeque<>();
        for (String c : wovenIsland.keySet()) work.add(c.replace('.', '/'));
        while (!work.isEmpty()) {
            String c = work.poll();
            if (!out.add(c)) continue;
            byte[] bytes = loader.view(c);
            if (bytes == null) continue;
            ClassModel m = CF.parse(bytes);
            boolean island = set.isJarClass(c.replace('/', '.'));
            for (var entry : m.constantPool()) {
                if (entry instanceof java.lang.classfile.constantpool.ClassEntry ref) {
                    String n = ref.asInternalName();
                    while (n.startsWith("[")) n = n.substring(1);
                    if (n.startsWith("L") && n.endsWith(";")) n = n.substring(1, n.length() - 1);
                    if (!out.contains(n) && modClass(n)) work.add(n);
                } else if (entry instanceof java.lang.classfile.constantpool.MethodRefEntry ref && !island
                        && ref.name().equalsString("<init>")) {
                    String n = ref.owner().asInternalName();
                    if (!modClass(n)) out.add(n);
                }
            }
        }
        return receivers = out;
    }

    /** Whether the island takes class {@code internal} from the mods' jars. */
    private boolean modClass(String internal) {
        String binary = internal.replace('/', '.');
        if (internal.startsWith("java/") || set.definesFromJar(binary) || outsideGame(binary)) return false;
        try {
            return !servedByParent(binary) && !bundledLibrary(binary) && pendingMods.bytes(internal) != null;
        } catch (IOException e) {
            return false;
        }
    }

    private void scanEdges() {
        try {
            edges = EdgeScan.scan(wovenIsland, new EdgeScan.Names() {
                @Override public boolean island(String binary) { return set.definesFromJar(binary); }
                @Override public boolean outsideGame(String binary) { return Island.this.outsideGame(binary); }
                @Override public String effect(java.lang.classfile.CodeElement e) { return modEffect(e); }
                @Override public byte[] unwoven(String binary) { return loader.tweakedBytes(binary); }
                @Override public byte[] mod(String binary) throws IOException {
                    // Parent first, as IslandLoader.loadClass: a mod jar's own copy of a library
                    // the parent serves is never the island's.
                    return servedByParent(binary) || bundledLibrary(binary) ? null : loader.wovenMod(binary);
                }
                @Override public boolean library(String binary) { return servedByParent(binary) || bundledLibrary(binary); }
            });
            loader.edges(edges.edges());
            loader.reachedMods(edges.reached());
            loader.handlerEdges(edges.handlerEdges());
            edges.splicedInitializers().forEach((method, why) ->
                    reasons.add("woven initializer " + method + " runs spliced Mixin code that leaves the island: " + why));
            // An island class whose own initializer reaches an edge could never initialize.
            Set<String> edgeClasses = new TreeSet<>(edges.edges());
            edgeClasses.addAll(set.gameEdges);
            for (var woven : wovenIsland.entrySet()) {
                Set<String> aborted = new TreeSet<>();
                for (var h : edges.handlerEdges()) if (h.islandClass().equals(woven.getKey())) aborted.add(h.method());
                Set<String> blockers = EdgeScan.initializerBlockers(CF.parse(woven.getValue()), edgeClasses, aborted);
                if (!blockers.isEmpty()) reasons.add("island class " + woven.getKey() + " cannot initialize: its initializer reaches " + blockers);
            }
        } catch (IOException | RuntimeException | LinkageError e) {
            reasons.add("edge scan failed: " + Weaving.describe(e));
        }
    }

    /**
     * I2's per-entry rule ({@link EntryReach}): for every member a routed host call may name (the
     * declaration's {@code entry} classes), whether its reach can execute a member the neighbour
     * rule forbids, or any shim member. Runs only when every other rule holds.
     */
    private void evaluateEntries() {
        if (set.entries.isEmpty()) return;
        ClassLoader parent = loader.getParent();
        Set<String> stubs = new java.util.HashSet<>();
        java.util.function.Function<String, ClassModel> classes = internal -> {
            String binary = internal.replace('/', '.');
            try {
                // As IslandLoader.loadClass: the island's own names and every other game class (an
                // aborting neighbour) are defined here even when the parent serves a shim of the
                // name, as a launch's does; any other name is the parent's first.
                if (!set.definesFromJar(binary) && !loader.definesNeighbour(binary)
                        && parent.getResource(internal + ".class") != null) return null;
                IslandLoader.Defined d = loader.bytesFor(binary);
                if (d != null && IslandLoader.isStubSource(d.source())) stubs.add(internal);
                // A bundled library class is a library like the parent's: game code may call it.
                return d == null || d.source().equals("HOLLOW") || d.source().equals("LIBRARY") ? null : EntryReach.parse(d.bytes());
            } catch (ClassNotFoundException | RuntimeException | LinkageError e) {
                return null;
            }
        };
        Set<String> seeds = new TreeSet<>();
        for (String c : set.classes) seeds.add(c.replace('.', '/'));
        for (String c : set.slices.keySet()) seeds.add(c.replace('.', '/'));
        for (String c : edges.reached()) seeds.add(c.replace('.', '/'));
        Set<String> mods = new TreeSet<>();
        for (String c : edges.reached()) if (!edges.edges().contains(c)) mods.add(c.replace('.', '/'));
        Confinement confined = confinement;
        EntryReach reach = new EntryReach(classes, internal -> outsideGame(internal.replace('/', '.')), ENTRY_RULE_OFF ? Map.of() : flagged, seeds,
                mods::contains, c -> confined != null && confined.confined(c), CONVERTED, stubs::contains, this::effect, ENTRY_RULE_OFF);
        List<String> owners = new java.util.ArrayList<>();
        List<EntryReach.Entry> entries = new java.util.ArrayList<>();
        for (String e : set.entries) {
            if (set.isSlice(e)) {
                for (String m : set.slices.get(e)) entries.addAll(reach.entriesOf(List.of(e.replace('.', '/'))).stream()
                        .filter(x -> x.name().equals(m) && x.kind() == EntryReach.Kind.STATIC).toList());
            } else {
                owners.add(e.replace('.', '/'));
            }
        }
        entries.addAll(reach.entriesOf(owners));
        for (EntryReach.Verdict v : reach.evaluateAll(entries)) verdicts.put(v.entry().key(), v);
        instantiable.putAll(reach.instantiated());
    }

    private void decide(Weaving weaving) {
        boolean anyOpen = restored != null ? !restored.open().isEmpty()
                : verdicts.values().stream().anyMatch(EntryReach.Verdict::open);
        boolean judged = restored != null ? restored.entries() > 0 : !verdicts.isEmpty();
        if (reasons.isEmpty()) status = Status.OPEN;
        else if (reasons.size() == neighbourReasons.size() + uncertainReasons.size() && judged && anyOpen) status = Status.PARTIAL;
        else status = Status.CLOSED;
        StringBuilder text = new StringBuilder("decaf island key 1\n");
        text.append("island ").append(set.name).append(' ').append(set.digest).append('\n');
        text.append("jar ").append(jar == null ? "-" : jar.sha256).append('\n');
        if (tweaks != null) {
            int[] counts = tweaks.counts();
            text.append("tweaks ").append(counts[0]).append('/').append(counts[1]).append(' ').append(tweaks.digest())
                    .append(" loader ").append(String.join(",", tweaks.classPathHashes)).append('\n');
        }
        if (weaving != null && weaving.islandMode()) {
            text.append("weaver ").append(weaving.libraries()).append('\n');
            Set<String> mods = new TreeSet<>();
            selected.forEach((target, mixins) -> {
                text.append("selected ").append(target).append(' ').append(String.join(",", mixins)).append('\n');
                mods.addAll(mixins);
            });
            Map<String, Integer> compat = weaving.compatOf(mods);
            if (compat != null) compat.forEach((config, level) -> text.append("compat ").append(config).append(' ').append(level).append('\n'));
        }
        if (edges != null) {
            text.append("edges ").append(String.join(",", edges.edges())).append('\n');
            for (var h : edges.handlerEdges()) text.append("handler-edge ").append(h.label()).append(' ').append(h.method()).append('\n');
        }
        text.append("layout ").append(layoutName()).append('\n');
        text.append("neighbours ").append(neighbourRefs.size()).append(' ')
                .append(Hashes.sha256(String.join("\n", neighbourRefs).getBytes(StandardCharsets.UTF_8))).append('\n');
        text.append("parent ").append(declared == null ? "-" : declared.parentKey()).append('\n');
        text.append("launch ").append(declared == null || declared.launchKey() == null ? "-" : declared.launchKey()).append('\n');
        if (declared != null && declared.plugins() != null) {
            new TreeSet<>(declared.plugins().values()).forEach(plugin -> text.append("plugin ").append(plugin).append(' ')
                    .append(modDigest(plugin)).append('\n'));
        }
        if (declared != null && declared.configInputs() != null) {
            new TreeMap<>(declared.configInputs()).forEach((path, sha) -> text.append("config-input ").append(path).append(' ').append(sha).append('\n'));
        }
        for (String name : excluded) text.append("uncertain ").append(name).append('\n');
        if (judged) {
            StringBuilder open = new StringBuilder();
            for (String e : judgedOpen()) open.append(e).append('\n');
            text.append("entries ").append(restored != null ? restored.entries() : verdicts.size()).append(" open ")
                    .append(judgedOpen().size()).append(' ')
                    .append(Hashes.sha256(open.toString().getBytes(StandardCharsets.UTF_8))).append('\n');
        }
        text.append("status ").append(status).append('\n');
        keyText = text.toString();
        key = Hashes.sha256(keyText.getBytes(StandardCharsets.UTF_8));
    }

    /** "launch" (neighbours are island-defined aborting stubs) or "hollow" (the harness's stand-ins). */
    private String layoutName() {
        return pendingHollow ? "hollow" : "launch";
    }

    /** SHA-256 of mod class {@code binary}'s bytes as the mods' jars give them, or "absent". */
    private String modDigest(String binary) {
        try {
            byte[] bytes = pendingMods == null ? null : pendingMods.bytes(binary.replace('.', '/'));
            return bytes == null ? "absent" : Hashes.sha256(bytes);
        } catch (IOException e) {
            return "unreadable";
        }
    }

    /** OPEN, PARTIAL or CLOSED. */
    public Status status() { return status; }

    /**
     * The entry keys ({@code owner.name desc}, internal owner) that may answer from the island:
     * empty unless the status is OPEN or PARTIAL; then the entries {@link EntryReach} found open.
     */
    public Set<String> openEntries() {
        if (status == Status.CLOSED) return new TreeSet<>();
        return new TreeSet<>(judgedOpen());
    }

    /**
     * The open entries the host may hand an array to, a copy of the mod's own: static ones whose
     * woven body only streams its elements into a reduction ({@link EntryReach#onlyReducesArray}).
     * On the pinned pack that is the varargs {@code Shapes.or}. A call to any other entry with an
     * array operand counts.
     */
    public Set<String> arrayEntries() {
        Set<String> out = new TreeSet<>();
        for (String key : openEntries()) {
            int paren = key.indexOf('(');
            if (paren < 0 || !key.substring(paren, key.indexOf(')')).contains("[")) continue;
            int dot = key.lastIndexOf('.', paren);
            byte[] bytes = wovenIsland.get(key.substring(0, dot).replace('/', '.'));
            if (bytes != null && EntryReach.onlyReducesArray(CF.parse(bytes), key.substring(dot + 1))) out.add(key);
        }
        return out;
    }

    /** The entries the per-entry rule opened (or the cached result says it did), in key order. */
    private List<String> judgedOpen() {
        if (restored != null) return restored.open();
        List<String> out = new java.util.ArrayList<>();
        for (var v : verdicts.values()) if (v.open()) out.add(v.entry().key());
        return out;
    }

    /** Whether the pack pass and the per-entry rule came from the entry cache. */
    public boolean entriesCached() {
        return restored != null;
    }

    /**
     * I2 round 5: drops what only the analysis and its report used (verdicts with their paths, the
     * pack pass's facts, hierarchy memos), once the launch has reported and stored the island:
     * Mixin and the loader hold this object for the rest of the server's life. The loader and the
     * status, key and reasons stay.
     */
    void release() {
        verdicts.clear();
        instantiable.clear();
        callEffects.clear();
        outsideGame.clear();
        served.clear();
        wovenIsland.clear();
        confinement = null;
        receivers = null;
        shimRoots = null;
        gate = null;
        edges = null;
    }

    /** Every entry's verdict, by key (empty when the rules other than the neighbour rule did not all hold). */
    public Map<String, EntryReach.Verdict> entryVerdicts() { return Collections.unmodifiableMap(verdicts); }

    /** Why the island is CLOSED (empty when OPEN). */
    public List<String> reasons() { return List.copyOf(reasons); }

    /**
     * The island's launch key (SHA-256 of {@link #keyText()}): declaration, jar hash, tweaker set,
     * Mixin build, the selected Mixins on island classes with their compatibility levels, the
     * edges and the status. The declared-launch principle makes it part of the launch's cache key:
     * a change to any part gives another key, and woven bytes cached under one key are never
     * served under another.
     */
    public String key() { return key; }

    /** What {@link #key()} hashes, one fact per line. */
    public String keyText() { return keyText; }

    /** The island loader, or null when the jar was not found. I2's seam. */
    public IslandLoader loader() { return loader; }

    /** The edge scan's answer, or null when it did not run. */
    public EdgeScan.Result edges() { return edges; }

    /**
     * The woven bytes of every island class that wove (binary name to bytes), as Mixin made them:
     * before handler edges replace any body. For checks that compare the weave with a real
     * launch's export.
     */
    public Map<String, byte[]> woven() { return Collections.unmodifiableMap(wovenIsland); }

    /** The selected Mixins per island class (binary names), as the weaver kept them. */
    public Map<String, Set<String>> selected() { return Collections.unmodifiableMap(selected); }

    /** The island declaration. */
    public IslandSet set() { return set; }

    @Override
    public void close() throws IOException {
        if (tweaks != null) tweaks.close();
        if (jar != null) jar.close();
    }

    /**
     * The weaver as the loader sees it before {@link #build} hands it over: Mixin reads an
     * island's tweaked bytes through {@link #tweakedBytes()} while it selects, which needs the
     * loader but no weave yet.
     */
    private final class LateWeaving implements Weaving {
        private Weaving w() {
            if (pendingWeaving == null) throw new IllegalStateException("the island weaves only after Island.build");
            return pendingWeaving;
        }
        @Override public byte[] weave(String name, byte[] bytes) { return w().weave(name, bytes); }
        @Override public byte[] generate(String name) { return w().generate(name); }
        @Override public void loaded(String name) { w().loaded(name); }
        @Override public String[] counts() { return w().counts(); }
        @Override public Map<String, String> keptTargets() { return w().keptTargets(); }
        @Override public String summary() { return w().summary(); }
        @Override public boolean mixinPackage(String name) { return w().mixinPackage(name); }
        @Override public boolean pluginExact(String name) { return w().pluginExact(name); }
        @Override public void start() { w().start(); }
        @Override public String failure() { return w().failure(); }
    }

    /** A readable summary for reports. */
    public String report() {
        StringBuilder b = new StringBuilder();
        b.append("island ").append(set.name).append(" status ").append(status).append(" key ").append(key).append('\n');
        for (String r : reasons) b.append("reason ").append(r).append('\n');
        if (edges != null) {
            edges.edgeReasons().forEach((e, why) -> b.append("edge ").append(e).append(' ').append(why)
                    .append(" via ").append(String.join(" > ", edges.path(e))).append('\n'));
            b.append("reached-mod-classes ").append(edges.reached().size()).append('\n');
            for (var h : edges.handlerEdges()) b.append("handler-edge ").append(h.label()).append(' ').append(h.method())
                    .append(' ').append(h.reasons()).append('\n');
        }
        // The game classes outside the island that woven island code names: in a launch, the
        // shims it links against (I2); in the harness, hollow stand-ins.
        if (jar != null) {
            Set<String> neighbours = new TreeSet<>();
            for (byte[] bytes : wovenIsland.values()) {
                for (String ref : EdgeScan.references(CF.parse(bytes))) {
                    if (!set.definesFromJar(ref) && jar.has(ref.replace('.', '/'))) neighbours.add(ref);
                }
            }
            b.append("neighbours ").append(neighbours.size()).append(' ').append(neighbours).append('\n');
        }
        if (tweaks != null) {
            int[] c = tweaks.counts();
            b.append("tweakers declared ").append(c[0]).append(" read ").append(c[1]).append(" tweaked-island-classes ").append(new TreeSet<>(tweaks.tweaked)).append('\n');
        }
        selected.forEach((t, m) -> b.append("selected ").append(t).append(' ').append(m).append('\n'));
        if (!timing.isEmpty()) b.append("timing ").append(timing).append('\n');
        if (filterCheck != null) b.append(filterCheck).append('\n');
        instantiable.forEach((c, where) -> b.append("instantiable ").append(c).append(" by ").append(where).append('\n'));
        if (confinement != null && edges != null) {
            for (String c : new TreeSet<>(edges.reached())) {
                if (edges.edges().contains(c)) continue;
                String why = confinement.why(c.replace('.', '/'));
                b.append("mod ").append(why == null ? "confined " : "live ").append(c);
                if (why != null) b.append(" why ").append(why);
                b.append('\n');
            }
        }
        if (restored != null) {
            b.append("entries-from-cache ").append(restored.entries()).append(" open ").append(restored.open().size()).append('\n');
        }
        for (var v : verdicts.values()) {
            b.append("entry ").append(v.open() ? "open " : "closed ").append(v.entry().key()).append(" methods ").append(v.methods());
            if (!v.open()) b.append(" why ").append(v.why()).append(" via ").append(String.join(" > ", v.path()));
            b.append('\n');
            if (!v.open()) {
                for (String why : v.all()) {
                    b.append("  blocker ").append(why).append('\n');
                    List<String> path = v.paths().get(why);
                    if (path != null) b.append("    via ").append(String.join(" > ", path)).append('\n');
                }
            }
        }
        b.append(keyText);
        return b.toString();
    }
}

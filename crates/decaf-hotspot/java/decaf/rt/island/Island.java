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
    /** The island's health for this launch. */
    public enum Status { OPEN, CLOSED }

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
     *     computation weaves into it ({@code selected_mixins_targeting}, linked Mixins included).
     *     The weaver's applied set must equal it, class by class: S2 found a hand-made set that
     *     missed a Mixin while every value still matched.
     * @param plugins Mixin class to its config's plugin class, for every selected Mixin whose
     *     config has one. A plugin's {@code onLoad} may read config files that change what the
     *     Mixins do (S2: packetfixer's quota).
     * @param configInputs the declared config files a plugin may read (path to SHA-256), or null
     *     when they are not declared: then an island Mixin with a plugin closes the island.
     * @param launchKey the launch's own key (mod jars, flags, environment), which the island key
     *     extends; null when unknown.
     */
    public record Declared(Map<String, Set<String>> selection, Map<String, String> plugins,
            Map<String, String> configInputs, String launchKey) {}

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
            weaveAll(weaving);
            checkSelection(weaving);
            checkDeclared(weaving);
            if (auditRows == null) reasons.add("the weaver's Mixin audit rows are unknown");
            else checkNeighbours(auditRows);
            scanEdges();
        }
        decide(weaving);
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
        if (weaving.selectionCounted()) reasons.add("Mixin selection ran a counted call: every target is uncertain");
        Map<String, Set<String>> kept = weaving.selectedOn(set::isJarClass);
        Map<String, List<String>> leftOut = weaving.leftOutOn(set::isJarClass);
        if (kept == null || leftOut == null) {
            reasons.add("the weaver cannot report its island selection");
            return;
        }
        selected.putAll(kept);
        leftOut.forEach((mixin, targets) -> reasons.add("Mixin " + mixin + " targets island " + targets + " but was left out of the weave"));
        for (String name : set.classes) {
            if (weaving.uncertain(name)) reasons.add("island class " + name + " is in the weaver's uncertain set");
            Set<String> want = kept.getOrDefault(name, Set.of());
            if (want.isEmpty()) continue;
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
            if (applied == null) continue; // checkSelection already closed the island for it
            appliedAll.addAll(applied);
            Set<String> want = declared.selection().getOrDefault(name, Set.of());
            for (String mixin : want) {
                if (!applied.contains(mixin)) reasons.add("Decaf selects Mixin " + mixin + " on " + name + ", which the weaver did not apply");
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
                // A game edge never runs a body in the island (every use aborts and counts).
                if (set.isJarClass(binary) || set.isGameEdge(binary) || !jar.has(owner)) continue;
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
                Set<String> members = touchable.get(target);
                if (members == null) continue;
                boolean all = names.contains("*") || names.contains("?") || target.equals("?");
                Set<String> hit = new TreeSet<>(members);
                if (!all) hit.retainAll(names);
                if (!hit.isEmpty()) {
                    String kind = set.isSlice(target.replace('/', '.')) ? "slice" : "neighbour";
                    Set<String> users = new TreeSet<>();
                    for (String member : hit) users.addAll(from.getOrDefault(target + "." + member, Set.of(kind + " body")));
                    reasons.add("Mixin " + f[1] + " (" + f[0] + ") may change " + kind + " " + target + " members "
                            + (all ? "(any)" : hit) + " that the island uses (from " + String.join(", ", users) + ")");
                }
            }
        }
    }

    private void scanEdges() {
        try {
            edges = EdgeScan.scan(wovenIsland, new EdgeScan.Names() {
                @Override public boolean island(String binary) { return set.definesFromJar(binary); }
                @Override public boolean outsideGame(String binary) {
                    return binary.startsWith("net.fabricmc.") || jar.has(binary.replace('.', '/'));
                }
                @Override public byte[] mod(String binary) throws IOException { return loader.wovenMod(binary); }
                @Override public boolean library(String binary) {
                    return loader.getParent().getResource(binary.replace('.', '/') + ".class") != null;
                }
            });
            loader.edges(edges.edges());
            loader.handlerEdges(edges.handlerEdges());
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

    private void decide(Weaving weaving) {
        status = reasons.isEmpty() ? Status.OPEN : Status.CLOSED;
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
        text.append("launch ").append(declared == null || declared.launchKey() == null ? "-" : declared.launchKey()).append('\n');
        if (declared != null && declared.plugins() != null) {
            new TreeSet<>(declared.plugins().values()).forEach(plugin -> text.append("plugin ").append(plugin).append(' ')
                    .append(modDigest(plugin)).append('\n'));
        }
        if (declared != null && declared.configInputs() != null) {
            new TreeMap<>(declared.configInputs()).forEach((path, sha) -> text.append("config-input ").append(path).append(' ').append(sha).append('\n'));
        }
        text.append("status ").append(status).append('\n');
        keyText = text.toString();
        key = Hashes.sha256(keyText.getBytes(StandardCharsets.UTF_8));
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

    /** OPEN or CLOSED. */
    public Status status() { return status; }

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
        b.append(keyText);
        return b.toString();
    }
}

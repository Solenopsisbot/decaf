package decaf.rt.island;

import java.lang.classfile.ClassModel;
import java.lang.classfile.constantpool.ClassEntry;
import java.lang.classfile.constantpool.StringEntry;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;

/**
 * Which mod classes the island reaches have no live copy outside it (I2, the confinement arm of
 * {@link EntryReach}'s mod-static rule).
 *
 * <p>The island defines its own copy of every mod class it reaches. When nothing outside the
 * island can ever name a class, the launch's copy never loads, so the island's copy is the only
 * one that runs, as in the real game, where only island code touches it too. Its statics are then
 * island state exactly like an island class's own statics (lithium's
 * {@code VoxelShapeEmpty.EMPTY_LIST}, which only lithium's {@code Shapes} Mixin names), and the
 * per-entry rule reads them as it reads those.
 *
 * <p>A class can only come to run from outside the island when something outside names it, so a
 * reached mod class is <b>confined</b> when, over every class and text resource of every mod jar:
 * <ul>
 *   <li>every class whose constant pool names it (a {@code new}, a call, a field, a superclass, a
 *       class literal, a cast) is itself confined, a selected Mixin whose targets are all island
 *       classes (it only runs woven into the island), or a Mixin class that applies nowhere on
 *       this side. A Mixin targeting a game class outside the island is <em>not</em> island-only:
 *       in the real game it runs;</li>
 *   <li>no class names it, or its package, in a string constant ({@code Class.forName}, a
 *       service lookup, a name built from a package prefix);</li>
 *   <li>no text resource names it ({@code fabric.mod.json} entrypoints, Mixin config plugins,
 *       {@code META-INF/services}).</li>
 * </ul>
 * The fixed point is the largest such set: a referrer that is itself only reachable from the
 * island does not make what it names live. What this cannot see is a class name computed at run
 * time from parts that are not its package (docs/hotspot/island.md, "Confinement").
 */
final class Confinement {
    /** The candidates (internal names): the reached mod classes. */
    private final Set<String> candidates;
    /** Candidate to the first reason something outside the island names it. */
    private final Map<String, String> named = new TreeMap<>();
    /** Candidate to the classes (not island-only) whose constant pools name it. */
    private final Map<String, Set<String>> referrers = new HashMap<>();
    private Set<String> confined;
    /** Whether {@link #name} or {@link #refer} was ever called. */
    private boolean told;

    /**
     * Each candidate's package root (its first two package segments, in both spellings) to the
     * candidates under it: a string or resource that holds no root cannot name any of them, which
     * keeps the pass over every resource of the pack fast.
     */
    private final Map<String, Set<String>> byRoot = new TreeMap<>();

    Confinement(Set<String> candidates) {
        this.candidates = candidates;
        for (String c : candidates) {
            // Resources and class files spell such a name in several ways: never confined.
            if (c.chars().anyMatch(x -> x == 0 || x > 127)) named.put(c, "its name is not ASCII");
            String[] parts = c.split("/");
            String root = parts.length <= 2 ? c.substring(0, Math.max(0, c.lastIndexOf('/'))) : parts[0] + "/" + parts[1];
            if (root.isEmpty()) root = c; // a class in the unnamed package: its own name is the root
            byRoot.computeIfAbsent(root, k -> new TreeSet<>()).add(c);
            byRoot.computeIfAbsent(root.replace('/', '.'), k -> new TreeSet<>()).add(c);
        }
    }

    /** Every package root, in both spellings: a file that contains none names no candidate. */
    Set<String> roots() {
        return byRoot.keySet();
    }

    /** The candidates a text may name: those whose package root it contains. */
    private Set<String> mayName(String text) {
        Set<String> out = null;
        for (var e : byRoot.entrySet()) {
            if (text.contains(e.getKey())) {
                if (out == null) out = new TreeSet<>();
                out.addAll(e.getValue());
            }
        }
        return out == null ? Set.of() : out;
    }

    /** Files arrive on several threads, in any order: the reason kept is the first in text order. */
    private synchronized void name(String candidate, String why) {
        told = true;
        confined = null;
        named.merge(candidate, why, (a, b) -> a.compareTo(b) <= 0 ? a : b);
    }

    private synchronized void refer(String candidate, String from) {
        told = true;
        confined = null;
        referrers.computeIfAbsent(candidate, k -> new TreeSet<>()).add(from);
    }

    /** One class of the pack; {@code islandOnly} when it runs only inside the island (or nowhere). */
    void classFile(ClassModel model, boolean islandOnly) {
        String self = model.thisClass().asInternalName();
        for (var entry : model.constantPool()) {
            if (entry instanceof ClassEntry c) {
                String n = c.asInternalName();
                while (n.startsWith("[")) n = n.substring(1);
                if (n.startsWith("L") && n.endsWith(";")) n = n.substring(1, n.length() - 1);
                if (!islandOnly && !n.equals(self) && candidates.contains(n)) {
                    refer(n, self);
                }
            } else if (entry instanceof StringEntry s && !islandOnly) {
                String v = s.stringValue();
                if (v.length() < 3 || (v.indexOf('.') < 0 && v.indexOf('/') < 0)) continue;
                for (String c : mayName(v)) {
                    if (names(v, c)) name(c, self + " names it in the string \"" + v + "\"");
                }
            }
        }
    }

    /** One text resource of the pack. */
    void resource(String path, byte[] bytes) {
        String text = new String(bytes, StandardCharsets.ISO_8859_1);
        for (String c : mayName(text)) {
            if (text.contains(c) || text.contains(c.replace('/', '.'))) name(c, "resource " + path + " names it");
        }
    }

    /**
     * Whether string {@code v} may name class {@code c}: it contains the class's binary or internal
     * name, or it is the class's package (with or without a trailing separator), from which a
     * name may be built.
     */
    private static boolean names(String v, String c) {
        String dotted = c.replace('/', '.');
        if (v.contains(c) || v.contains(dotted)) return true;
        int slash = c.lastIndexOf('/');
        if (slash < 0) return false;
        String pkg = c.substring(0, slash), pkgDotted = pkg.replace('/', '.');
        return v.equals(pkg) || v.equals(pkg + "/") || v.equals(pkgDotted) || v.equals(pkgDotted + ".");
    }

    /** Whether any file handed over named a candidate. */
    synchronized boolean toldAnything() {
        return told;
    }

    /** Whether {@code internal} is confined. */
    boolean confined(String internal) {
        if (confined == null) solve();
        return confined.contains(internal);
    }

    /** Why {@code internal} is not confined, for the report, or null. */
    String why(String internal) {
        if (!candidates.contains(internal)) return "not a mod class the island reaches";
        if (named.containsKey(internal)) return named.get(internal);
        if (confined == null) solve();
        if (confined.contains(internal)) return null;
        for (String r : referrers.getOrDefault(internal, Set.of())) {
            if (!confined.contains(r)) return "named by " + r + ", which runs outside the island";
        }
        return "named from outside the island";
    }

    private void solve() {
        Set<String> out = new TreeSet<>(candidates);
        out.removeAll(named.keySet());
        boolean changed = true;
        while (changed) {
            changed = false;
            for (var it = out.iterator(); it.hasNext(); ) {
                String c = it.next();
                for (String r : referrers.getOrDefault(c, Set.of())) {
                    if (!out.contains(r)) {
                        it.remove();
                        changed = true;
                        break;
                    }
                }
            }
        }
        confined = out;
    }
}

package decaf.rt.island;

import decaf.rt.mixin.Weaving;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;

/**
 * What Mixin's selection decided about everything an island build reads, as text rows, so that a
 * launch with a stored island ({@link StoredIsland}) can tell whether its selection is the one the
 * island was built with. The launch key covers every file, but a config plugin may decide by
 * something no file holds (the date), so equal keys do not prove an equal selection.
 *
 * <p>The build decides by more than its own classes' Mixins: a slice's or a guard field's class,
 * the mod classes the island reaches, and (the pack pass) which Mixins exist at all. So
 * {@link #watched} names those classes too, and the rows hold, per class, the host's selection
 * with its certainty, the weaver's, the Mixins left out of the weave and whether the class's
 * selection is uncertain ({@link Weaving#selectionUncertain}), and one digest of every Mixin that
 * applies on this side with its targets. All of it follows the config plugins' real decisions (M1).
 *
 * <p><b>One view for two weavers.</b> The build's weaver runs in island mode and a warm start's does
 * not, so a Mixin that targets island classes and others is woven in the first and left out in
 * the second. The rows call such a Mixin left out in both. The weaver's own uncertain mark also
 * follows what it wove, so the rows leave it out: before anything is woven it only repeats them (a
 * Mixin left out, one a plugin added to several kinds of class, an uncertain selection).
 */
final class Selections {
    private final Map<String, Set<String>> kept;
    private final Map<String, List<String>> leftOut;
    /** Every Mixin that applies on this side, with its targets (binary names, or {@code ?}). */
    private final Map<String, Set<String>> audited = new TreeMap<>();
    private final java.util.function.Predicate<String> uncertain;

    private Selections(Weaving weaving) {
        kept = weaving.selectedOn(name -> true);
        leftOut = weaving.leftOutOn(name -> true);
        uncertain = weaving::selectionUncertain;
        Map<String, List<String>> all = weaving.audited();
        if (kept == null || leftOut == null || all == null) {
            throw new IllegalStateException("the weaver cannot report its selection");
        }
        all.forEach((mixin, targets) -> audited.put(mixin, binary(targets)));
    }

    /**
     * What {@code weaving} decided so far. Read it once selection is over and before anything is
     * woven: a counted call while a class is woven makes that class uncertain too, and a warm start
     * compares before it weaves anything.
     */
    static Selections read(Weaving weaving) {
        return new Selections(weaving);
    }

    /** The classes outside {@code set.classes} whose Mixins decided something in {@code built} (class doc). */
    static Set<String> watched(Island built) {
        Set<String> out = new TreeSet<>(built.set().slices.keySet());
        for (String guard : built.set().guards) out.add(guard.substring(0, guard.lastIndexOf('.')));
        out.addAll(built.edges().reached());
        out.removeAll(built.set().classes);
        return out;
    }

    /** The rows (class doc) for the island's own classes and the {@code watched} ones; {@code host} is {@code Bridge.islandSelection}'s answer for both. */
    List<String> rows(Collection<String> island, Collection<String> watched, Map<String, Set<String>> host) {
        Set<String> own = Set.copyOf(island), others = new TreeSet<>(watched), names = new TreeSet<>(own);
        names.addAll(others);
        Set<String> mixed = new TreeSet<>();
        audited.forEach((mixin, targets) -> {
            if (targets.stream().anyMatch(own::contains) && !own.containsAll(targets)) mixed.add(mixin);
        });
        List<String> rows = new ArrayList<>();
        for (String name : names) {
            Set<String> mixins = host.get(name);
            rows.add("host " + name + ' ' + (mixins == null ? "?" : String.join(",", new TreeSet<>(mixins))));
            if (uncertain.test(name)) rows.add("uncertain " + name);
        }
        for (String name : others) {
            Set<String> mixins = new TreeSet<>(kept.getOrDefault(name, Set.of()));
            mixins.removeAll(mixed);
            if (!mixins.isEmpty()) rows.add("woven " + name + ' ' + String.join(",", mixins));
        }
        Map<String, Set<String>> left = new TreeMap<>();
        leftOut.forEach((mixin, targets) -> left.put(mixin, binary(targets)));
        for (String mixin : mixed) left.put(mixin, audited.get(mixin));
        left.forEach((mixin, targets) -> {
            Set<String> hit = new TreeSet<>(targets);
            hit.retainAll(others);
            if (!hit.isEmpty()) rows.add("left out " + mixin + ' ' + String.join(",", hit));
        });
        StringBuilder all = new StringBuilder();
        audited.forEach((mixin, targets) -> all.append(mixin).append(' ').append(String.join(",", targets)).append('\n'));
        rows.add("audited " + audited.size() + ' ' + Hashes.sha256(all.toString().getBytes(StandardCharsets.UTF_8)));
        return rows;
    }

    /** The first way {@code now} differs from {@code then}, or null when they are equal. */
    static String difference(List<String> then, List<String> now) {
        if (now.equals(then)) return null;
        for (String row : now) if (!then.contains(row)) return "now [" + row + "]";
        for (String row : then) if (!now.contains(row)) return "then [" + row + "]";
        return "another order";
    }

    private static Set<String> binary(Collection<String> names) {
        Set<String> out = new TreeSet<>();
        for (String n : names) out.add(n.replace('/', '.'));
        return out;
    }
}

package decaf.rt.mixin.impl;

import com.google.gson.Gson;
import decaf.rt.mixin.Counted;
import java.util.ArrayDeque;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** A selection count must have exactly one owner, or it stays global. */
final class Selection {
    static final ThreadLocal<Selection> active = new ThreadLocal<>();

    private record Snapshot(long calls, long loads, long weaves) {
        Snapshot minus(Snapshot old) {
            return new Snapshot(calls - old.calls, loads - old.loads, weaves - old.weaves);
        }

        boolean changed() { return calls != 0 || loads != 0 || weaves != 0; }
    }

    private static final class Row {
        final String mod;
        String plugin;
        final Set<String> mixins = new LinkedHashSet<>();
        final Set<String> targets = new LinkedHashSet<>();
        final Map<String, Snapshot> counts = new LinkedHashMap<>();
        // Methods which could have observed an earlier count, including nested calls.
        final transient Set<String> exposed = new LinkedHashSet<>();
        String reason;
        Row(String mod, String plugin) { this.mod = mod; this.plugin = plugin; }
    }

    private record Frame(String path, String phase) {}
    private final Decisions decisions = new Decisions();

    void decision(boolean accepted, String target, String mixin) {
        Frame frame = stack.peek();
        if (frame == null || !frame.phase.equals("shouldApplyMixin")) incomplete = true;
        else decisions.vote(frame.path, mixin, target, accepted);
    }

    void beginRead() { decisions.beginRead(); }

    decaf.rt.mixin.Weaving.Artifact artifact(Configs configs, boolean late) {
        for (var entry : rows.entrySet()) {
            var row = entry.getValue();
            decisions.include(configs, entry.getKey(), row.mod, row.plugin, row.mixins, row.reason);
        }
        return decisions.freeze(!late && finished && !incomplete);
    }
    private final Map<String, Row> rows = new LinkedHashMap<>();
    private final ArrayDeque<Frame> stack = new ArrayDeque<>();
    private final Set<String> uncertain = new LinkedHashSet<>();
    private Snapshot start, last;
    private boolean sawCount;
    private Snapshot global = new Snapshot(0, 0, 0);
    private boolean incomplete;
    private boolean finished;

    Selection(Configs configs) {
        for (var c : configs.selected) {
            var row = new Row(c.modId(), MixinWeaver.plugin(c.document()));
            row.mixins.addAll(configs.declarations.getOrDefault(c.path(), Set.of()));
            row.targets.addAll(configs.offered.getOrDefault(c.path(), Set.of()));
            // Filtered vetoes have no observed call time. Never use their absence as
            // evidence that a plugin could not have read another plugin's state.
            if (c.excluded() != 0) row.exposed.add("shouldApplyMixin");
            rows.put(c.path(), row);
        }
    }

    void selected(org.spongepowered.asm.mixin.extensibility.IMixinConfig config, String mixin,
                  List<String> targets, List<String> prepared) {
        decisions.prepared(config.getName(), mixin, prepared);
        var row = rows.computeIfAbsent(config.getName(), k -> {
            var dynamic = new Row("?", null);
            dynamic.reason = finished ? "late config" : "dynamic config";
            return dynamic;
        });
        if (config.getPlugin() != null) {
            String plugin = config.getPlugin().getClass().getName();
            if (!plugin.equals(row.plugin)) incomplete = true;
            row.plugin = plugin;
        }
        row.mixins.add(mixin);
        row.targets.addAll(targets);
    }

    private static Snapshot snapshot() {
        return new Snapshot(Counted.total(), Service.owners.countedLoads(), MixinWeaver.ownCounts());
    }

    void start() {
        start = last = snapshot();
        active.set(this);
    }

    void enter(String path, String phase) {
        charge();
        stack.push(new Frame(path, phase));
        if (sawCount) expose(stack.peek());
    }

    void leave() {
        charge();
        if (stack.isEmpty()) incomplete = true;
        else stack.pop();
    }

    private void expose(Frame frame) {
        var row = rows.get(frame.path);
        if (row != null) row.exposed.add(frame.phase);
    }

    private void charge() {
        var now = snapshot();
        var delta = now.minus(last);
        last = now;
        if (!delta.changed()) return;
        if (!sawCount) {
            sawCount = true;
            stack.forEach(this::expose);
        }
        Frame frame = stack.peek();
        Row row = frame == null ? null : rows.get(frame.path);
        if (row == null || row.plugin == null) {
            global = add(global, delta);
        } else {
            row.counts.merge(frame.phase, delta, Selection::add);
        }
    }

    private static Snapshot add(Snapshot a, Snapshot b) {
        return new Snapshot(a.calls + b.calls, a.loads + b.loads, a.weaves + b.weaves);
    }

    void finish(boolean counted, Set<String> candidates) {
        charge();
        incomplete |= !stack.isEmpty() || counted != last.minus(start).changed();
        if (incomplete) {
            global = last.minus(start);
            rows.values().forEach(row -> row.counts.clear());
        }
        finished = true;
        if (!counted && !global.changed()) return;
        if (incomplete || global.changed()) {
            uncertain.addAll(candidates);
            for (var r : rows.values()) r.reason = "global";
            return;
        }
        var dirty = new LinkedHashSet<String>();
        for (var row : rows.values()) {
            if (!row.counts.isEmpty()) {
                dirty.add(row.plugin);
                row.reason = "counted";
            }
        }
        // A counted plugin can publish through statics, properties, files, Fabric
        // or the target set itself. Treat every later opaque callback as a possible
        // reader, even across jars. A reader may in turn publish to any other reader.
        var shared = new LinkedHashSet<String>();
        for (var row : rows.values()) {
            if (row.plugin == null) continue;
            // A later apply hook can read the writer's state without making a
            // second counted call. The ordinary per-weave delta misses that case.
            if (!row.mixins.isEmpty()) {
                row.exposed.add("preApply");
                row.exposed.add("postApply");
            }
            if (row.exposed.isEmpty()) continue;
            if (candidates.contains(row.plugin) || !PluginIsolation.independent(row.plugin, row.exposed))
                shared.add(row.plugin);
        }
        for (var row : rows.values()) {
            if (row.reason == null && dirty.contains(row.plugin)) row.reason = "same plugin";
            if (row.reason == null && shared.contains(row.plugin)) row.reason = "shared state";
            if (row.reason != null) uncertain.addAll(row.targets);
        }
    }

    boolean uncertain(String name) { return global.changed() || uncertain.contains(name); }

    String report() {
        var mixins = new LinkedHashSet<String>();
        var providers = new LinkedHashSet<String>();
        var suspectMixins = new LinkedHashSet<String>();
        var suspectProviders = new LinkedHashSet<String>();
        int exact = 0;
        for (var row : rows.values()) {
            mixins.addAll(row.mixins);
            providers.add(row.mod);
            if (finished && row.reason == null) exact++;
            else {
                suspectMixins.addAll(row.mixins);
                suspectProviders.add(row.mod);
            }
        }
        return new Gson().toJson(Map.of("configs", rows, "global", global,
                "incomplete", incomplete || !finished, "exact_configs", exact,
                "exact_mixins", mixins.size() - suspectMixins.size(), "total_mixins", mixins.size(),
                "exact_providers", providers.size() - suspectProviders.size(), "total_providers", providers.size()));
    }
}

package decaf.rt.mixin.impl;

import com.google.gson.Gson;
import decaf.rt.mixin.Weaving;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Keep config, mixin and target together. The two sets in Selection.Row are not a relation. */
final class Decisions {
    private record Key(String config, String mixin, String target) {
        static Key of(String config, String mixin, String target) {
            return new Key(config, mixin.replace('.', '/'), target.replace('.', '/'));
        }
    }
    private record Entry(String config, String provider, String mixin, String target,
                         String state, boolean exact, String reason) {}
    private record Payload(int version, boolean current, Map<String, String> configs, List<Entry> entries) {}

    private final Set<String> unprovenVeto = new LinkedHashSet<>();
    private final Set<Key> accepted = new LinkedHashSet<>();
    private final Set<Key> vetoed = new LinkedHashSet<>();
    private final Set<Key> prepared = new LinkedHashSet<>();
    private final Map<Key, String> declarations = new LinkedHashMap<>();
    private final Map<String, String> reasons = new LinkedHashMap<>();
    private final Map<String, String> providers = new LinkedHashMap<>();

    void vote(String config, String mixin, String target, boolean apply) {
        (apply ? accepted : vetoed).add(Key.of(config, mixin, target));
    }

    void beginRead() {
        prepared.clear();
        declarations.clear();
        reasons.clear();
        providers.clear();
    }

    void prepared(String config, String mixin, List<String> targets) {
        for (String target : targets) prepared.add(Key.of(config, mixin, target));
    }

    void include(Configs configs, String config, String provider, String plugin, Set<String> mixins, String reason) {
        // The count audit alone cannot justify suppressing a hook. A skipped
        // callback could have changed a later veto without making a counted call.
        if (reason == null && plugin != null && configs.excluded > 0
                && vetoed.stream().anyMatch(k -> k.config.equals(config))
                && !PluginIsolation.independent(plugin, Set.of("<init>", "onLoad", "getRefMapperConfig",
                        "getMixins", "acceptTargets", "shouldApplyMixin")))
            unprovenVeto.add(config);
        reasons.put(config, reason == null ? "" : reason);
        providers.put(config, provider);
        var filtered = configs.filtered.getOrDefault(config, Set.of());
        for (String mixin : mixins) {
            var audit = configs.auditMixins.get(mixin);
            var targets = audit == null || audit.getValue().isEmpty() ? List.of("?") : audit.getValue();
            for (String target : targets)
                declarations.put(Key.of(config, mixin, target), filtered.contains(mixin) ? "filtered" : "unresolved");
        }
    }

    Weaving.Artifact freeze(boolean current) {
        // A declaration may disappear for many reasons. Only the actual negative
        // callback can prove a veto. Include dynamic additions and remapped names.
        var keys = new LinkedHashSet<>(declarations.keySet());
        keys.addAll(prepared);
        keys.addAll(vetoed);
        keys.addAll(accepted);
        var entries = new ArrayList<Entry>(keys.size());
        for (Key k : keys) {
            String reason = current ? reasons.getOrDefault(k.config, "unknown config") : "stale or incomplete";
            String state = declarations.getOrDefault(k, "unresolved");
            if (prepared.contains(k)) state = "prepared";
            else if (vetoed.contains(k) && !accepted.contains(k) && "unresolved".equals(declarations.get(k))) state = "vetoed";
            if (reason.isEmpty()) {
                if (k.target.equals("?")) reason = "unknown target";
                else if (vetoed.contains(k) && (prepared.contains(k) || accepted.contains(k))) reason = "conflicting votes";
                else if (state.equals("vetoed") && unprovenVeto.contains(k.config)) reason = "skipped callbacks";
                else if (!state.equals("prepared") && !state.equals("vetoed")) reason = state;
            }
            entries.add(new Entry(k.config, providers.getOrDefault(k.config, "?"), k.mixin, k.target,
                    state, reason.isEmpty(), reason));
        }
        String payload = new Gson().toJson(new Payload(1, current, reasons, entries));
        String digest;
        try {
            digest = HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256")
                    .digest(payload.getBytes(StandardCharsets.UTF_8)));
        } catch (NoSuchAlgorithmException missing) {
            throw new AssertionError(missing);
        }
        return new Weaving.Artifact(digest, "{\"digest\":\"" + digest + "\",\"data\":" + payload + "}");
    }
}

package bench;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.Map;

/** Registry/config-style map and list churn, including a real Java record key. */
public final class BenchHash {
    public static volatile long SINK;

    private record ConfigKey(String namespace, int id) {
        @Override
        public int hashCode() {
            return namespace.hashCode() * 31 + id;
        }

        @Override
        public boolean equals(Object other) {
            if (!(other instanceof ConfigKey)) {
                return false;
            }
            ConfigKey key = (ConfigKey) other;
            return id == key.id && namespace.equals(key.namespace);
        }
    }

    public void onInitialize() {
        long total = 0;
        for (int round = 0; round < 20; round++) {
            Map<ConfigKey, Integer> registry = new HashMap<>(512);
            ArrayList<String> configRows = new ArrayList<>(1_000);
            for (int i = 0; i < 1_000; i++) {
                ConfigKey key = new ConfigKey("mod" + (i & 31), i & 511);
                registry.put(key, i ^ round);
                configRows.add(key.namespace() + ":" + key.id());
                if ((i & 7) == 0) {
                    Integer value = registry.get(new ConfigKey(key.namespace(), key.id()));
                    if (value != null) {
                        total += value;
                    }
                }
                if (i % 13 == 0) {
                    Integer removed = registry.remove(key);
                    if (removed != null) {
                        total -= removed;
                    }
                }
            }
            total += configRows.get(round & 7).length();
            total += registry.size();
        }
        SINK = total;
    }

    public static void main(String[] args) {
        new BenchHash().onInitialize();
    }
}

package decaf.rt.fabric;

import decaf.rt.Refused;
import decaf.rt.ModClassLoader;
import java.io.IOException;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicIntegerArray;

/** One context loader for the entire selected set, including declared libraries and services. */
final class FabricClassLoader extends ModClassLoader {
    private final Map<String, Integer> refused = new HashMap<>();
    private final AtomicIntegerArray counts;

    FabricClassLoader(String[] jars, String facts, String[] refused) throws IOException {
        super(jars, facts, FabricClassLoader.class.getClassLoader());
        counts = new AtomicIntegerArray(refused.length);
        for (int i = 0; i < refused.length; i++) this.refused.put(refused[i], i);
    }

    int[] refusedCounts() {
        int[] result = new int[counts.length()];
        for (int i = 0; i < result.length; i++) result[i] = counts.get(i);
        return result;
    }

    @Override
    protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        Integer index = refused.get(name);
        if (index != null) {
            counts.incrementAndGet(index);
            throw new Refused("Mixin transformation of " + name + " failed");
        }
        return super.loadClass(name, resolve);
    }
}

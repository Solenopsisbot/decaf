package decaf.rt.fabric;

import decaf.rt.ModClassLoader;
import decaf.rt.Refused;
import java.io.IOException;
import java.net.URL;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicIntegerArray;
import java.util.stream.Collectors;

/** One context loader for the entire selected set, including declared libraries and services. */
final class FabricClassLoader extends ModClassLoader {
    private static final Set<String> PLATFORM_PACKAGES = ModuleLayer.boot().modules().stream()
            .flatMap(module -> module.getPackages().stream()).collect(Collectors.toUnmodifiableSet());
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

    // Keep the JDK and the bridge's API types in their defining loader. Fabric API
    // *implementation* classes are mods too, and a selected nested jar can supply them.
    private static boolean parentFirst(String name) {
        int dot = name.lastIndexOf('.');
        return (dot >= 0 && PLATFORM_PACKAGES.contains(name.substring(0, dot)))
                || name.startsWith("java.") || name.startsWith("decaf.")
                || name.startsWith("net.minecraft.") || name.startsWith("com.mojang.")
                || name.startsWith("net.fabricmc.api.") || name.startsWith("net.fabricmc.loader.")
                || name.startsWith("net.fabricmc.fabric.api.");
    }

    // Classfile hierarchy queries must see the same bytes that loadClass defines.
    @Override
    public URL getResource(String name) {
        if (name.endsWith(".class") && !parentFirst(name.substring(0, name.length() - 6).replace('/', '.'))) {
            URL selected = findResource(name);
            if (selected != null) return selected;
        }
        return super.getResource(name);
    }

    @Override
    protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        Integer index = refused.get(name);
        if (index != null) {
            counts.incrementAndGet(index);
            throw new Refused("Mixin transformation of " + name + " failed");
        }
        if (parentFirst(name)) return super.loadClass(name, resolve);
        synchronized (getClassLoadingLock(name)) {
            Class<?> type = findLoadedClass(name);
            if (type == null) {
                if (findResource(name.replace('.', '/') + ".class") == null) return super.loadClass(name, resolve);
                type = findClass(name);
            }
            if (resolve) resolveClass(type);
            return type;
        }
    }
}

package decaf.rt.island;

import java.lang.classfile.ClassModel;
import java.lang.classfile.MethodModel;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Parsed classes' methods by name and descriptor, looked up once per class. One per analysis
 * ({@link EdgeScan}, {@link EntryReach}), so it goes with it: a method keeps its whole class
 * reachable, and in a static map (even a weak one) every parsed class would stay for the
 * server's life.
 */
final class Methods {
    private final Map<ClassModel, Map<String, MethodModel>> byClass = new ConcurrentHashMap<>();

    /** {@code model}'s methods; the first of two with one name and descriptor. */
    Map<String, MethodModel> of(ClassModel model) {
        return byClass.computeIfAbsent(model, k -> {
            Map<String, MethodModel> out = new HashMap<>();
            for (MethodModel m : k.methods()) out.putIfAbsent(key(m), m);
            return out;
        });
    }

    /** Method {@code nameAndDesc} of {@code model}, or null. */
    MethodModel get(ClassModel model, String nameAndDesc) {
        return of(model).get(nameAndDesc);
    }

    /** {@link #get} for one lookup, with nothing kept. */
    static MethodModel find(ClassModel model, String nameAndDesc) {
        for (MethodModel m : model.methods()) if (key(m).equals(nameAndDesc)) return m;
        return null;
    }

    private static String key(MethodModel m) {
        return m.methodName().stringValue() + m.methodType().stringValue();
    }
}

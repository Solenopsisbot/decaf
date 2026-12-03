package lib;

import java.lang.reflect.Field;
import java.util.*;

/** Executed by the JDK oracle, deliberately omitted from the Decaf probe jar. */
public final class Mutator {
    @SuppressWarnings({"rawtypes", "unchecked"})
    public static void touch(Object root) {
        ArrayDeque<Object> pending = new ArrayDeque<>();
        Set<Object> seen = Collections.newSetFromMap(new IdentityHashMap<>());
        pending.add(root);
        while (!pending.isEmpty()) {
            Object value = pending.removeLast();
            if (!seen.add(value)) continue;
            if (value instanceof List list && !list.isEmpty() && list.get(0) instanceof String) {
                list.add("changed");
                continue;
            }
            Collection<?> children = List.of();
            if (value instanceof Object[] array) children = Arrays.asList(array);
            else if (value instanceof Map<?, ?> map) {
                children = map.values();
                for (Object key : map.keySet()) if (key != null) pending.add(key);
            } else if (value instanceof Collection<?> collection) children = collection;
            else if (value instanceof Optional<?> optional) children = optional.stream().toList();
            else if (value.getClass().getName().startsWith("demo.")) {
                try {
                    for (Field field : value.getClass().getFields()) {
                        Object child = field.get(value);
                        if (child != null) pending.add(child);
                    }
                } catch (ReflectiveOperationException e) { throw new AssertionError(e); }
            }
            for (Object child : children) if (child != null) pending.add(child);
        }
    }
    public static class Box {
        public void touch() { Mutator.touch(this); }
    }
    public static byte[] bytes() { return new byte[1]; }
    public static void run(Runnable callback) { callback.run(); }
}

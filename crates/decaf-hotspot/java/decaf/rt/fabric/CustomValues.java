package decaf.rt.fabric;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Exact JDK containers built by Fabric Loader 0.20.1 for {@code V1ModMetadata.getCustomValues()},
 * {@code CustomValueImpl$ArrayImpl.iterator()} and {@code CustomValueImpl$ObjectImpl.iterator()}
 * (0.20.1 bytecode).
 *
 * <ul>
 * <li>{@code V1ModMetadataParser} reads {@code custom} into a {@code new HashMap<>()} in document
 *     order, and {@code V1ModMetadata}'s constructor wraps it once in
 *     {@code Collections.unmodifiableMap}. The bridge calls {@link #map} once per metadata (the
 *     handle is session-pinned), holding the exact session-pinned {@code CustomValueImpl$*} shim
 *     objects.
 * <li>{@code ArrayImpl} wraps its {@code ArrayList} in {@code Collections.unmodifiableList}, and
 *     {@code iterator()} returns that unmodifiable list's iterator.
 * <li>{@code ObjectImpl} wraps its {@code LinkedHashMap} (document order) in
 *     {@code Collections.unmodifiableMap}, and {@code iterator()} returns its {@code entrySet()}
 *     iterator.
 * </ul>
 */
public final class CustomValues {
    private CustomValues() {}

    public static Map<String, Object> map(String[] keys, Object[] values) {
        var map = new HashMap<String, Object>();
        for (int i = 0; i < keys.length; i++) {
            map.put(keys[i], values[i]);
        }
        return Collections.unmodifiableMap(map);
    }

    public static Iterator<Object> arrayIterator(Object[] items) {
        var list = new ArrayList<Object>(items.length);
        Collections.addAll(list, items);
        return Collections.unmodifiableList(list).iterator();
    }

    public static Iterator<Map.Entry<String, Object>> objectIterator(String[] keys, Object[] values) {
        var map = new LinkedHashMap<String, Object>();
        for (int i = 0; i < keys.length; i++) {
            map.put(keys[i], values[i]);
        }
        return Collections.unmodifiableMap(map).entrySet().iterator();
    }
}

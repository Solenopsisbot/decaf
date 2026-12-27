package decaf.rt.fabric;

import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;

/** Fabric Loader 0.20.1's list of resolved mod containers. */
public final class ModLists {
    private ModLists() {}

    /** The bridge supplies only the exact, session-pinned container objects in loader order. */
    public static Collection<?> all(Object[] entries) {
        var list = new ArrayList<>(entries.length);
        for (Object entry : entries) list.add(entry);
        return Collections.unmodifiableList(list);
    }

    /** ModContainerImpl.getContainedMods (0.20.1, offsets 16-96) uses the number
     * of child IDs as initial capacity even when some IDs do not resolve. */
    public static Collection<?> contained(Object[] entries, int capacity) {
        var list = new ArrayList<>(capacity);
        for (Object entry : entries) list.add(entry);
        return list;
    }
}

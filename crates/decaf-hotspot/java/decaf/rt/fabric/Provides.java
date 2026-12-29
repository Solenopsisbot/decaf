package decaf.rt.fabric;

import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;

/**
 * realpack-r6: the object Fabric Loader 0.20.1's {@code V1ModMetadata.getProvides()} answers.
 * {@code V1ModMetadataParser} adds each {@code provides} string to a new {@code ArrayList}, and
 * the {@code V1ModMetadata} constructor stores {@code Collections.unmodifiableCollection} of it in
 * a final field (0.20.1 bytecode). The bridge builds it once per metadata (the handle is pinned
 * for the session, {@code bridge::session_pinned_kind}), so every call answers the same object.
 */
public final class Provides {
    private Provides() {}

    public static Collection<String> of(String[] items) {
        var list = new ArrayList<String>();
        for (String item : items) list.add(item);
        return Collections.unmodifiableCollection(list);
    }

    /**
     * {@code V1ModMetadata.getAuthors()}: the same two JDK objects, over the people
     * {@code V1ModMetadataParser.readPeople} added. Built once per metadata as well.
     */
    public static Collection<Object> people(Object[] items) {
        var list = new ArrayList<Object>();
        for (Object item : items) list.add(item);
        return Collections.unmodifiableCollection(list);
    }
}

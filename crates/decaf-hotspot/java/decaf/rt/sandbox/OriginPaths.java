package decaf.rt.sandbox;

import decaf.rt.Bridge;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Fabric Loader 0.20.1's {@code ModOriginImpl.getPaths()} for a root jar of the presented install.
 *
 * <p>{@code ModDiscoverer}'s candidate callback adds each found path to a new {@code ArrayList}.
 * That one object becomes {@code ModScanTask.paths}, then {@code ModCandidateImpl.originPaths} and
 * {@code paths}, then {@code ModOriginImpl.paths} and {@code ModContainerImpl.codeSourcePaths}.
 * {@code getPaths()} returns the field: the same mutable list on every call, holding one
 * default-file-system path (the jar, not its zip root).
 *
 * <p>The path names the presented jar. Making it opens nothing, and a file call on it stays under
 * the file model's rule for the install's jars.
 *
 * <p>The origin's {@code toString()} and the first opening of the mod's roots read that same list
 * in Fabric. Both refuse here once a mod has left it changed.
 */
public final class OriginPaths {
    private record Held(Path path, ArrayList<Path> list) {
        boolean intact() {
            return list.size() == 1 && path.equals(((List<?>) list).get(0));
        }
    }

    /** By mod id: an origin is one per container. */
    private static final Map<String, Held> LISTS = new HashMap<>();

    private OriginPaths() {}

    /** A launch's lists belong to it ({@link JarRoots#reset}). */
    static synchronized void reset() {
        LISTS.clear();
    }

    /** The bridge's answer to {@code getPaths()} of mod {@code id}, whose jar is {@code shown}. */
    public static synchronized List<Path> of(String id, String shown) {
        Held held = LISTS.get(id);
        if (held == null) {
            Path path = Path.of(shown);
            ArrayList<Path> list = new ArrayList<>(1);
            list.add(path);
            held = new Held(path, list);
            LISTS.put(id, held);
        } else if (!held.path().toString().equals(shown)) {
            throw Bridge.refuse("OriginPaths: two jar paths for mod " + id);
        }
        return held.list();
    }

    /** {@code shown}, unless a mod changed the list the origin's {@code toString()} reads. */
    public static String intact(String id, String shown) {
        requireIntact(id);
        return shown;
    }

    /** Refuses once a mod has left {@code id}'s list changed. A list never handed out is intact. */
    static synchronized void requireIntact(String id) {
        Held held = LISTS.get(id);
        if (held != null && !held.intact()) {
            throw Bridge.refuse("OriginPaths: a mod changed the origin path list of " + id);
        }
    }
}

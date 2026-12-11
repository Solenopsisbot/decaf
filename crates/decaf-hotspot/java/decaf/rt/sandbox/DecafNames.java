package decaf.rt.sandbox;

/**
 * H7 adversarial round (docs/hotspot/mixin.md, "The parent class path"): whether a class or
 * resource name a mod hands Mixin's service names Decaf's runtime. The service
 * ({@code decaf.rt.mixin.impl.Service}) refuses such names; so does the boundary's model of a
 * mod's own {@code IClassProvider#findClass} on it ({@link Models}, realpack-r20), which is why
 * the check lives here, where the sandbox compiles without Mixin.
 */
public final class DecafNames {
    private DecafNames() {}

    /**
     * Round 2: the check reads the name the way a class path does, so
     * {@code getClassNode("java/../decaf/rt/Bridge")}, {@code "./decaf/..."}, {@code "/decaf/..."}
     * and backslashes no longer slip past it. A directory entry on the class path resolves
     * {@code ..} through the file system.
     */
    public static boolean isDecafName(String name) {
        // Fast path for normal class/resource names without path traversal or backslashes.
        if (!name.isEmpty() && name.charAt(0) != '/' && name.charAt(0) != '.'
                && name.indexOf('\\') < 0 && !name.contains("..") && !name.contains("/./")
                && !name.contains("//")) {
            return name.equals("decaf") || name.startsWith("decaf/") || name.startsWith("decaf.");
        }
        String path = normalized(name).replace('.', '/');
        return path.equals("decaf") || path.startsWith("decaf/");
    }

    /** {@code name} with backslashes as slashes and its empty, {@code .} and {@code ..} segments resolved. */
    public static String normalized(String name) {
        java.util.ArrayDeque<String> segments = new java.util.ArrayDeque<>();
        for (String segment : name.replace('\\', '/').split("/")) {
            if (segment.isEmpty() || segment.equals(".")) continue;
            if (segment.equals("..")) segments.pollLast();
            else segments.addLast(segment);
        }
        return String.join("/", segments) + (name.endsWith("/") ? "/" : "");
    }
}

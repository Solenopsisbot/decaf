package decaf.rt.sandbox;

/**
 * Report only: what a resource URL request asked the model for, as one {@link GameTouch#resource} row.
 * {@code Models.resource} calls it after the model answered or threw, and only while the trace records.
 *
 * <p>A requested name is a mod's text, so it is compared and never copied. {@link #name} answers one of
 * this class's own words. The one name kept from outside is the calling class's, if the mod loader
 * defined it and it is plain ASCII. No resource, URL, marker, receiver or stack is read or kept.
 */
final class ResourceQueries {
    private ResourceQueries() {}

    static final String PREFIX = "resource query ";
    /** Characters of the longest calling class name kept. */
    static final int CALLER = 160;

    /**
     * The class files that the pinned pack's plugins and early code are known to look for. From a
     * static scan of public mods: possible requests, not observed ones.
     */
    static final String[] KNOWN = {
        "org/watermedia/api/player/PlayerAPI.class",
        "qouteall/imm_ptl/core/render/context_management/RenderStates.class",
        "net/irisshaders/iris/gl/framebuffer/GlFramebuffer.class",
        "me/earth/mc_runtime_test/McRuntimeTest.class",
        "net/minecraft/world/level/Level.class",
    };
    /** The scan's report shortens this name, so the packages between the two are not compared. */
    private static final String PORTALS = "com/qouteall/immersive_portals/";
    private static final String PORTALS_END = "/RenderStates.class";
    static final String PORTALS_LABEL = "com/qouteall/immersive_portals/(unread)/RenderStates.class";

    /** Which of this class's words {@code path}, as the model was given it, is. */
    static String name(String path) {
        if (path == null) return "null";
        for (String known : KNOWN) {
            if (path.equals(known)) return known;
            if (path.length() == known.length() + 1 && path.charAt(0) == '/' && path.endsWith(known)) {
                return "/".concat(known);
            }
        }
        if (path.startsWith(PORTALS) && path.endsWith(PORTALS_END)) return PORTALS_LABEL;
        if (path.endsWith(".class")) return "other_class_file";
        return path.startsWith("META-INF/services/") ? "other_service" : "other";
    }

    /** The member asked. Its declared owner can be a mod's loader, so only the sort is given. */
    static String member(boolean onClass, String name) {
        String known = switch (name) {
            case "getResource" -> "getResource";
            case "getResources" -> "getResources";
            case "getSystemResource" -> "getSystemResource";
            case "getSystemResources" -> "getSystemResources";
            case "resources" -> "resources";
            default -> "other";
        };
        return (onClass ? "Class#" : "ClassLoader#").concat(known);
    }

    /** A loader that is not Decaf's mod loader, by identity. It calls nothing on {@code loader}. */
    static String loader(ClassLoader loader) {
        if (loader == null) return "bootstrap";
        if (loader == ClassLoader.getSystemClassLoader()) return "system";
        return loader == ClassLoader.getPlatformClassLoader() ? "platform" : "other";
    }

    /** Whether {@code name}, a class's, can be kept. */
    static boolean plain(String name) {
        // GameTouch drops a hidden class's address as well.
        int end = name.indexOf('/');
        if (end < 0) end = name.length();
        if (end == 0 || end > CALLER) return false;
        for (int i = 0; i < end; i++) {
            char c = name.charAt(i);
            if ((c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && (c < '0' || c > '9')
                    && c != '_' && c != '$' && c != '.') return false;
        }
        return true;
    }

    /**
     * One request that reached the model. {@code caller} is null unless the mod loader defined it.
     * {@code receiver} and {@code outcome} are Decaf's own words.
     */
    static void record(Class<?> caller, boolean onClass, String member, String receiver, String path,
            boolean dispatch, String outcome) {
        if (!GameTouch.recording()) return;
        String what = PREFIX.concat(member(onClass, member))
                .concat(" name=").concat(name(path))
                .concat(" receiver=").concat(receiver)
                .concat(dispatch ? " thread=dispatch" : " thread=other")
                .concat(PluginCalls.inWindow() ? " window=plugin" : " window=none");
        GameTouch.resource(what, caller != null && plain(caller.getName()) ? caller : null, outcome);
    }
}

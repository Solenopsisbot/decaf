package decaf.rt.sandbox;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.Set;

/**
 * A mod's marker lookup by name (docs/hotspot/sandbox.md, "Game logging", "Markers the game
 * links"). slf4j's {@code MarkerFactory} and Log4j's {@code MarkerManager} keep one global
 * registry of named markers, and the game adds parents to three of them:
 * {@code net.minecraft.network.Connection}'s static initializer makes {@code NETWORK_PACKETS} a
 * child of {@code NETWORK}, and {@code PACKET_RECEIVED} and {@code PACKET_SENT} children of
 * {@code NETWORK_PACKETS}. Whether that has happened when a mod asks depends on whether anything
 * has loaded {@code Connection} yet (another mod's code may), and it changes what the marker
 * answers ({@code contains}, {@code hasReferences}, {@code toString}) and what Log4j's
 * {@code NETWORK_PACKETS} filter decides for it. Decaf runs no game class initializers, so a
 * lookup by one of those names counts; every other lookup is the library's own, run as is.
 *
 * <p>The members are the public ways to reach the registry by name ({@link LibraryPolicy}
 * plans them MODEL): slf4j's {@code MarkerFactory.getMarker(String)} and
 * {@code IMarkerFactory.getMarker(String)}, the binding's {@code Log4jMarkerFactory.getMarker} and
 * {@code getLog4jMarker}, Log4j's {@code MarkerManager.getMarker} overloads, and
 * {@code getDetachedMarker} on the three slf4j owners: Log4j has no detached markers, so the
 * binding's {@code getDetachedMarker} returns the global marker {@code getMarker} would. An slf4j
 * {@code Marker} argument that is not the binding's own {@code Log4jMarker} is converted through
 * the registry by its name and references' names, which this does not follow, so it counts.
 */
final class GameMarkers {
    private GameMarkers() {}

    /** The markers {@code Connection.<clinit>} gives parents. */
    static final Set<String> LINKED = Set.of("NETWORK_PACKETS", "PACKET_RECEIVED", "PACKET_SENT");

    /** Whether {@code owner#name} is one of the lookups the class comment lists. */
    static boolean lookup(String owner, String name) {
        return switch (owner) {
            case "org/apache/logging/log4j/MarkerManager" -> name.equals("getMarker");
            case "org/slf4j/MarkerFactory", "org/slf4j/IMarkerFactory" ->
                    name.equals("getMarker") || name.equals("getDetachedMarker");
            case "org/apache/logging/slf4j/Log4jMarkerFactory" ->
                    name.equals("getMarker") || name.equals("getDetachedMarker") || name.equals("getLog4jMarker");
            default -> false;
        };
    }

    static Object invoke(ClassLoader loader, String owner, String name, String desc, Object[] args) throws Throwable {
        MethodType type = MethodType.fromMethodDescriptorString(desc, loader);
        int first = args.length - type.parameterCount();
        for (int i = first; i < args.length; i++) {
            Object arg = args[i];
            boolean linked = arg instanceof String text && LINKED.contains(text);
            boolean converted = arg != null && type.parameterType(i - first).getName().equals("org.slf4j.Marker")
                    && !arg.getClass().getName().equals("org.apache.logging.slf4j.Log4jMarker");
            if (linked || converted) return Boundary.counted(owner, name, desc, type.returnType());
        }
        Class<?> declaring = Class.forName(owner.replace('/', '.'), false, loader);
        MethodHandles.Lookup lookup = MethodHandles.publicLookup();
        MethodHandle target = first == 0 ? lookup.findStatic(declaring, name, type) : lookup.findVirtual(declaring, name, type);
        return target.invokeWithArguments(args);
    }
}

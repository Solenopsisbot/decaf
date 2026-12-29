package decaf.rt;

import java.io.ByteArrayInputStream;
import java.io.InputStream;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;

/**
 * The Java objects of Better Combat 3.2.2's one read of the server's data packs:
 * {@code manager.listResources("weapon_attributes", selector)} in {@code WeaponRegistry.loadContainers},
 * and {@code Resource.open()} on what it listed.
 *
 * <p>In 26.3 {@code MultiPackResourceManager.listResources} fills a new {@code TreeMap} with a new
 * {@code Resource} for each file its selector takes, and each {@code open()} is a new stream of the
 * file's bytes. The ids and bytes come from Rust, which has checked them against the running game's
 * packs. Nothing here reads a file or supplies a default.
 *
 * <p>Only that one call is answered. Its class, by the SHA-256 of its file and unwoven, uses the map
 * for its entries, each key for its text and each {@code Resource} for one {@code open()}, and keeps none
 * of them. Its selector is {@code id.getPath().endsWith(".json")}. So the order in which the game's packs
 * would have asked the selector, the packs' names and the stream's class cannot be seen. Any other
 * caller could see them, and gets no answer.
 */
public final class WeaponFiles {
    private WeaponFiles() {}

    static final String REGISTRY = "net.bettercombat.logic.WeaponRegistry";
    /** Of its file in bettercombat-fabric-3.2.2+26.3.jar. */
    static final String REGISTRY_SHA256 = "992c3fe90362d2b81024add0d9bb25281638882a5fa4e5a8a9dc792b000eefe4";
    private static final String PACKS = "net.minecraft.server.packs.resources.";
    private static final String MANAGER = PACKS + "MultiPackResourceManager";
    private static final String SELECTOR = PACKS + "ResourceManager$Selector";
    private static final String RESOURCE = PACKS + "Resource";
    /** The shim of the pinned surface. Its marker constructor calls nothing. */
    private static final String RESOURCE_SHA256 = "1182736d75626345b4c44d129dcb304bde4d256c54ca8bccf4e77962f189823a";
    private static final String IDENTIFIER = "net.minecraft.resources.Identifier";

    private static final StackWalker WALKER =
            StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);

    /** What the last answered call listed. {@code files[i]} is what {@code resources[i]} opens. */
    private record Listing(long firing, Object[] resources, byte[][] files) {}

    private static volatile Listing current;

    /** Whether {@link ModClassLoader} keeps the source digest of {@code binaryName} for {@link #list}. */
    public static boolean watched(String binaryName) {
        return binaryName.equals(REGISTRY);
    }

    /**
     * Called by Rust, with no bridge state borrowed, inside the native of {@code listResources}: the
     * map, or null, with nothing counted, when this is not the call of the class comment. {@code ids}
     * are the {@code Identifier}s of the reviewed files in their own order, and {@code files} their
     * bytes, which nothing may write afterwards. {@code firing} is not 0 and names the event firing.
     */
    static Object list(long firing, Object[] ids, byte[][] files, Object selector) throws Throwable {
        return asked(selector) ? build(firing, ids, files, selector) : null;
    }

    private static boolean asked(Object selector) {
        ModClassLoader loader = Driver.loader;
        if (loader == null || selector == null) return false;
        List<StackWalker.StackFrame> frames = WALKER.walk(all -> all
                .dropWhile(frame -> frame.getDeclaringClass() == WeaponFiles.class
                        || frame.getDeclaringClass() == Bridge.class)
                .limit(2).toList());
        if (frames.size() != 2) return false;
        var manager = frames.get(0);
        var caller = frames.get(1);
        Class<?> registry = caller.getDeclaringClass();
        return manager.getClassName().equals(MANAGER) && manager.getMethodName().equals("listResources")
                && manager.getDeclaringClass().getClassLoader() == WeaponFiles.class.getClassLoader()
                && registry.getName().equals(REGISTRY) && registry.getClassLoader() == loader
                && caller.getMethodName().equals("loadContainers")
                && caller.getDescriptor().equals("(Lnet/minecraft/server/packs/resources/ResourceManager;)V")
                // The method makes one selector, and a lambda's class is a nestmate of its maker.
                && selector.getClass().isHidden() && selector.getClass().getNestHost() == registry
                // Null for a class a Mixin changed.
                && REGISTRY_SHA256.equals(loader.sourceDigest(REGISTRY));
    }

    /**
     * {@link #list} for a call already known to be the one. Anything that could not happen with the
     * reviewed ids and a right model of {@code Identifier} is refused, and then nothing opens.
     */
    static Map<Object, Object> build(long firing, Object[] ids, byte[][] files, Object selector)
            throws Throwable {
        current = null;
        MethodHandle included;
        java.lang.reflect.Constructor<?> blank;
        try {
            Class<?> identifier = shim(IDENTIFIER);
            Class<?> selects = shim(SELECTOR);
            Class<?> resource = shim(RESOURCE);
            if (!Carriers.pinnedClass(resource, RESOURCE_SHA256)) throw Bridge.refuse("weapon files: another Resource shim");
            if (firing == 0 || ids.length == 0 || ids.length != files.length || !selects.isInstance(selector)) {
                throw Bridge.refuse("weapon files: malformed snapshot");
            }
            for (int i = 0; i < ids.length; i++) {
                if (ids[i] == null || ids[i].getClass() != identifier || files[i] == null) {
                    throw Bridge.refuse("weapon files: malformed row " + i);
                }
            }
            included = MethodHandles.publicLookup().findVirtual(selects, "isIncluded",
                    MethodType.methodType(boolean.class, identifier));
            blank = resource.getDeclaredConstructor(Marker.class);
            blank.setAccessible(true);
        } catch (ReflectiveOperationException | SecurityException | LinkageError
                | java.lang.reflect.InaccessibleObjectException failure) {
            throw Bridge.refuse("weapon files: incompatible runtime");
        }
        var resources = new Object[ids.length];
        var listed = new TreeMap<Object, Object>();
        for (int i = 0; i < ids.length; i++) {
            // The selector's own exception or refusal passes through, as in the game.
            if (!(boolean) included.invoke(selector, ids[i])) {
                throw Bridge.refuse("weapon files: the selector left out row " + i);
            }
            try {
                resources[i] = blank.newInstance((Object) null);
            } catch (ReflectiveOperationException | LinkageError failure) {
                throw Bridge.refuse("weapon files: Resource construction failed");
            }
            listed.put(ids[i], resources[i]);
        }
        int at = 0;
        for (Object id : listed.keySet()) {
            if (id != ids[at++]) throw Bridge.refuse("weapon files: out of order at row " + (at - 1));
        }
        if (at != ids.length) throw Bridge.refuse("weapon files: an id listed twice");
        current = new Listing(firing, resources, files);
        return listed;
    }

    /**
     * Called by Rust inside the native of {@code Resource.open()}: a new stream over the file's
     * bytes, or null, with nothing counted, for a {@code Resource} the last listing of this firing
     * did not make.
     */
    static InputStream open(long firing, Object resource) {
        Listing listing = current;
        if (listing == null || listing.firing != firing) return null;
        for (int i = 0; i < listing.resources.length; i++) {
            if (listing.resources[i] == resource) return new ByteArrayInputStream(listing.files[i]);
        }
        return null;
    }

    /** Called by Rust when the firing ends, however it ends. */
    static void end() {
        current = null;
    }

    private static Class<?> shim(String name) throws ClassNotFoundException {
        return Class.forName(name, false, WeaponFiles.class.getClassLoader());
    }
}

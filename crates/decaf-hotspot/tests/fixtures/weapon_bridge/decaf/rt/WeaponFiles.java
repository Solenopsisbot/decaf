package decaf.rt;

import java.io.ByteArrayInputStream;
import java.io.InputStream;
import java.util.TreeMap;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.Resource;
import net.minecraft.server.packs.resources.ResourceManager;

/**
 * Stands before the runtime's own class, to say what the bridge asks of it. It answers any caller, so
 * that every refusal a test sees is the bridge's. {@code WeaponFilesCheck} is the real class's test.
 */
public final class WeaponFiles {
    private WeaponFiles() {}

    private static final StringBuilder LOG = new StringBuilder();
    private static String mode = "answer";
    private static Object manager;
    private static long number;
    private static Object[] resources = {};
    private static byte[][] held = {};

    public static boolean watched(String binaryName) {
        return false;
    }

    /** What the next lists do. {@code manager} is what a counted call is made on. */
    public static void next(String mode, Object manager) {
        WeaponFiles.mode = mode;
        WeaponFiles.manager = manager;
    }

    /** What the bridge asked for since the last call of this. */
    public static String log() {
        String log = LOG.toString();
        LOG.setLength(0);
        return log;
    }

    /** The number the last list was given. */
    public static long number() {
        return number;
    }

    public static Object unlinked() throws ReflectiveOperationException {
        var constructor = Resource.class.getDeclaredConstructor(Marker.class);
        constructor.setAccessible(true);
        return constructor.newInstance((Object) null);
    }

    static Object list(long firing, Object[] ids, byte[][] files, Object selector) throws Throwable {
        LOG.append("list");
        for (Object id : ids) LOG.append(' ').append(id);
        LOG.append('\n');
        number = firing;
        switch (mode) {
            case "null" -> {
                return null;
            }
            case "throw" -> throw new IllegalStateException("thrown by the selector");
            case "count" -> {
                try {
                    ((ResourceManager) manager).getNamespaces();
                } catch (Refused caught) {
                    // The bridge must see it all the same.
                }
            }
            default -> {}
        }
        // Both come back into the bridge, so it must hold nothing here.
        var listed = new TreeMap<Object, Object>();
        resources = new Object[ids.length];
        for (int i = 0; i < ids.length; i++) {
            if (!((ResourceManager.Selector) selector).isIncluded((Identifier) ids[i])) throw new AssertionError(ids[i]);
            resources[i] = unlinked();
            listed.put(ids[i], resources[i]);
        }
        held = files;
        return listed;
    }

    static InputStream open(long firing, Object resource) {
        if (firing != number) return null;
        for (int i = 0; i < resources.length; i++) {
            if (resources[i] == resource) return new ByteArrayInputStream(held[i]);
        }
        return null;
    }

    static void end() {
        LOG.append("end\n");
        resources = new Object[0];
        held = new byte[0][];
    }
}

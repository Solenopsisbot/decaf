package demo;

import java.util.HexFormat;
import java.util.Map;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.server.packs.resources.Resource;
import net.minecraft.server.packs.resources.ResourceManager;

/** What a listener does with the server's resource manager. */
public final class WeaponBridgeProbe {
    private WeaponBridgeProbe() {}

    public static Object list(Object manager, String folder) {
        return ((MultiPackResourceManager) manager)
                .listResources(folder, id -> id.getPath().endsWith(".json"));
    }

    /** Each id and its file's bytes, read twice. */
    public static String read(Object map) throws Exception {
        var text = new StringBuilder();
        for (Map.Entry<?, ?> entry : ((Map<?, ?>) map).entrySet()) {
            var resource = (Resource) entry.getValue();
            text.append(entry.getKey());
            for (int i = 0; i < 2; i++) {
                text.append(' ').append(HexFormat.of().formatHex(resource.open().readAllBytes()));
            }
            text.append('\n');
        }
        return text.toString();
    }

    public static Object first(Object map) {
        return ((Map<?, ?>) map).values().iterator().next();
    }

    public static Object open(Object resource) throws Exception {
        return ((Resource) resource).open();
    }

    public static Object pack(Object resource) {
        return ((Resource) resource).sourcePackId();
    }

    /** Whether another thread is refused both calls. */
    public static boolean refusedOnAnotherThread(Object manager, Object resource) throws Exception {
        var refused = new boolean[2];
        var thread = new Thread(() -> {
            try {
                list(manager, "weapon_attributes");
            } catch (Throwable thrown) {
                refused[0] = true;
            }
            try {
                open(resource);
            } catch (Throwable thrown) {
                refused[1] = true;
            }
        });
        thread.start();
        thread.join();
        return refused[0] && refused[1];
    }
}

package decaf.rt;

import java.lang.reflect.InvocationTargetException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.zip.ZipFile;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.server.packs.resources.Resource;
import net.minecraft.server.packs.resources.ResourceManager;

/**
 * {@code WeaponFiles} on the pinned shims, called through them by a fixture class with Better
 * Combat's names. Arguments: the shims' facts file, the fixture mod's class folder and optionally Better
 * Combat's jar, whose class must be the pinned one. File contents are made up.
 */
public class WeaponFilesCheck {
    private static final int COUNT = 42;
    private static final ResourceManager.Selector JSON = id -> id.getPath().endsWith(".json");

    interface Body { Object run() throws Throwable; }

    static void check(boolean holds, String what) {
        if (!holds) throw new AssertionError(what);
    }

    static void refused(String why, Body body) throws Throwable {
        Object answer;
        try {
            answer = body.run();
        } catch (IllegalStateException e) {
            if (!String.valueOf(e.getMessage()).contains(why)) throw new AssertionError("refused for another reason", e);
            return;
        }
        throw new AssertionError("answered " + answer + " instead of refusing: " + why);
    }

    /** {@link #refused}, by the member's own route, where the bridge counts it. */
    static void counted(String member, Body body) throws Throwable {
        Bridge.counted.clear();
        refused("counted ", body);
        check(Bridge.counted.size() == 1 && Bridge.counted.get(0).contains(member), member + ": " + Bridge.counted);
        Bridge.counted.clear();
    }

    static Object blank(Class<?> type) throws ReflectiveOperationException {
        var constructor = type.getDeclaredConstructor(Marker.class);
        constructor.setAccessible(true);
        return constructor.newInstance((Object) null);
    }

    static Object id(String namespace, String path) throws ReflectiveOperationException {
        Object id = blank(Identifier.class);
        Bridge.texts.put(id, new String[] {namespace, path});
        return id;
    }

    /** Rows in identifier order. Each pair of rows has one path in two namespaces. */
    static void snapshot(long firing) throws ReflectiveOperationException {
        Bridge.firing = firing;
        Bridge.ids = new Object[COUNT];
        Bridge.files = new byte[COUNT][];
        for (int i = 0; i < COUNT; i++) {
            Bridge.ids[i] = id(i % 2 == 0 ? "bettercombat" : "minecraft",
                    "weapon_attributes/w%02d.json".formatted(i / 2));
            Bridge.files[i] = bytes(i);
        }
    }

    static byte[] bytes(int row) {
        return ("{\"row\":" + row + ",\"text\":\"é\"}").getBytes(StandardCharsets.UTF_8);
    }

    /** What the fixture's static {@code method} lists. */
    static Map<?, ?> load(Class<?> registry, String method, Object manager) throws Throwable {
        try {
            registry.getMethod(method, ResourceManager.class).invoke(null, manager);
        } catch (InvocationTargetException thrown) {
            throw thrown.getCause();
        }
        return (Map<?, ?>) registry.getField("listed").get(null);
    }

    public static void main(String[] args) throws Throwable {
        Bridge.rows = Files.readAllLines(Path.of(args[0])).stream()
                .filter(row -> row.startsWith("M ") || row.startsWith("F "))
                .map(row -> row.substring(0, row.lastIndexOf(' '))).toList();
        var classes = Path.of(args[1]).toUri().toURL();
        var loader = new ModClassLoader(classes);
        Driver.loader = loader;
        Class<?> registry = loader.loadClass(WeaponFiles.REGISTRY);
        check(registry.getClassLoader() == loader, "the fixture is on the class path");
        Object manager = blank(MultiPackResourceManager.class);

        listing(registry, manager);
        lifetime(registry, manager);
        callers(loader, registry, manager, new ModClassLoader(classes));
        rows();
        if (args.length > 2) jar(Path.of(args[2]));
        System.out.println("ok" + (args.length > 2 ? " with the mod's jar" : ""));
    }

    private static void listing(Class<?> registry, Object manager) throws Throwable {
        snapshot(1);
        Bridge.paths = 0;
        Map<?, ?> first = load(registry, "loadAttributes", manager);
        check(first.getClass() == TreeMap.class && ((TreeMap<?, ?>) first).comparator() == null, "the map");
        check(first.size() == COUNT && Bridge.paths == COUNT, "the selector's calls: " + Bridge.paths);
        int row = 0;
        List<Object> resources = new ArrayList<>();
        for (Map.Entry<?, ?> entry : first.entrySet()) {
            check(entry.getKey() == Bridge.ids[row], "key " + row);
            check(entry.getValue().getClass() == Resource.class, "value " + row);
            check(!resources.contains(entry.getValue()), "one Resource twice");
            resources.add(entry.getValue());
            Resource resource = (Resource) entry.getValue();
            var stream = resource.open();
            var again = resource.open();
            check(stream != again, "one stream twice");
            check(java.util.Arrays.equals(stream.readAllBytes(), bytes(row)) && stream.read() == -1, "bytes " + row);
            check(java.util.Arrays.equals(again.readAllBytes(), bytes(row)), "the second stream starts at 0");
            row++;
        }
        check(Bridge.counted.isEmpty(), Bridge.counted.toString());

        // The caller's own map: a change stays in it.
        first.clear();
        Map<?, ?> second = load(registry, "loadAttributes", manager);
        check(second != first && first.isEmpty() && second.size() == COUNT, "the second map");
        for (Object resource : second.values()) check(!resources.contains(resource), "a Resource of the first map");
        // Nothing keeps the first listing's Resources, so none of them is known any more.
        counted(" open ", () -> ((Resource) resources.get(0)).open());
        // The rest of a Resource is the route's to refuse.
        Resource listed = (Resource) second.values().iterator().next();
        counted(" sourcePackId ", listed::sourcePackId);
        counted(" metadata ", listed::metadata);
        counted(" openAsReader ", listed::openAsReader);
        counted(" getNamespaces ", ((ResourceManager) manager)::getNamespaces);
    }

    private static void lifetime(Class<?> registry, Object manager) throws Throwable {
        snapshot(2);
        Resource kept = (Resource) load(registry, "loadAttributes", manager).values().iterator().next();
        kept.open();
        Bridge.firing = 3;
        counted(" open ", kept::open);
        Bridge.firing = 2;
        kept.open();
        WeaponFiles.end();
        counted(" open ", kept::open);
        counted(" open ", () -> ((Resource) blank(Resource.class)).open());
    }

    private static void callers(ModClassLoader loader, Class<?> registry, Object manager, ModClassLoader other)
            throws Throwable {
        snapshot(4);
        String list = " listResources ";
        Resource kept = (Resource) load(registry, "loadAttributes", manager).values().iterator().next();
        counted(list, () -> ((ResourceManager) manager).listResources("weapon_attributes", JSON));
        counted(list, () -> load(registry, "loadElsewhere", manager));
        counted(list, () -> load(registry, "loadOverload", manager));
        counted(list, () -> load(other.loadClass(WeaponFiles.REGISTRY), "loadAttributes", manager));
        registry.getField("foreign").set(null, JSON);
        counted(list, () -> load(registry, "loadAttributes", manager));
        registry.getField("foreign").set(null, null);
        // Null as for a woven class, then another build's.
        for (String digest : new String[] {null, "0".repeat(64)}) {
            loader.digest = digest;
            counted(list, () -> load(registry, "loadAttributes", manager));
        }
        loader.digest = WeaponFiles.REGISTRY_SHA256;
        Driver.loader = null;
        counted(list, () -> load(registry, "loadAttributes", manager));
        Driver.loader = loader;
        // A call that was not answered leaves the answered one as it was.
        kept.open();
        check(load(registry, "loadAttributes", manager).size() == COUNT, "the call itself");
    }

    private static Object build(ResourceManager.Selector selector) throws Throwable {
        return WeaponFiles.build(Bridge.firing, Bridge.ids, Bridge.files, selector);
    }

    interface Change { void run() throws Throwable; }

    private static void bad(String why, Change change) throws Throwable {
        snapshot(5);
        Resource before = (Resource) ((Map<?, ?>) build(JSON)).values().iterator().next();
        change.run();
        refused(why, () -> build(JSON));
        counted(" open ", before::open);
    }

    private static void rows() throws Throwable {
        bad("malformed snapshot", () -> Bridge.firing = 0);
        bad("malformed snapshot", () -> {
            Bridge.ids = new Object[0];
            Bridge.files = new byte[0][];
        });
        bad("malformed snapshot", () -> Bridge.files = java.util.Arrays.copyOf(Bridge.files, COUNT - 1));
        bad("malformed row 7", () -> Bridge.files[7] = null);
        bad("malformed row 0", () -> Bridge.ids[0] = null);
        bad("malformed row 41", () -> Bridge.ids[41] = "minecraft:weapon_attributes/w20.json");
        bad("out of order at row 0", () -> {
            Object first = Bridge.ids[0];
            Bridge.ids[0] = Bridge.ids[1];
            Bridge.ids[1] = first;
        });
        // Equal to its neighbour, so the map keeps the neighbour's key alone.
        bad("an id listed twice", () -> Bridge.ids[41] = id("bettercombat", "weapon_attributes/w20.json"));
        bad("the selector left out row 41", () -> Bridge.ids[41] = id("minecraft", "weapon_attributes/w20.txt"));

        snapshot(6);
        refused("malformed snapshot", () -> build(null));
        var thrown = new IllegalStateException("thrown by the selector");
        try {
            build(id -> { throw thrown; });
            throw new AssertionError("listed");
        } catch (IllegalStateException e) {
            check(e == thrown, "another exception");
        }
        check(((Map<?, ?>) build(JSON)).size() == COUNT, "the snapshot itself");
    }

    private static void jar(Path jar) throws Exception {
        try (var zip = new ZipFile(jar.toFile());
                var file = zip.getInputStream(zip.getEntry(WeaponFiles.REGISTRY.replace('.', '/') + ".class"))) {
            String digest = HexFormat.of().formatHex(
                    java.security.MessageDigest.getInstance("SHA-256").digest(file.readAllBytes()));
            check(digest.equals(WeaponFiles.REGISTRY_SHA256), "the jar's class is " + digest);
        }
    }
}

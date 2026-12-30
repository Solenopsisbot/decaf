package decaf.rt;

import decaf.rt.fabric.Entrypoints;
import decaf.rt.sandbox.ClassInputs;
import decaf.rt.sandbox.RewriteCache;
import decaf.rt.sandbox.Tweaks;
import java.lang.classfile.ClassFile;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

/** Drive successive launches in one VM. Inspect the actual rewrite without running a native host call. */
public final class LoaderProbe {
    private static final String[] NONE = {};
    private static final String FACTS = "shims/facts.txt";
    private static final String OWNER = "decaf/rt/sandbox/Tweaks";
    private static final List<String> errors = new ArrayList<>();

    private static ModClassLoader fabric(String jar) throws Exception {
        Entrypoints.open(new String[] {jar}, FACTS, NONE, NONE, NONE, NONE, NONE, "SERVER", NONE, NONE);
        // This VM can open another pack. The real parent classes must keep
        // their original access even when the first pack requested an overlay.
        var loader = Driver.loader;
        var locked = Class.forName("net.minecraft.fixture.Locked", false, loader);
        var steps = Class.forName("net.minecraft.fixture.Steps", false, loader);
        var callback = Class.forName("net.minecraft.fixture.Callbacks$Callback", false, loader);
        check(java.lang.reflect.Modifier.isFinal(locked.getModifiers()), "shared class opened");
        check(java.lang.reflect.Modifier.isFinal(steps.getMethod("step").getModifiers()), "shared method opened");
        check(!java.lang.reflect.Modifier.isPublic(callback.getModifiers()), "shared callback opened");
        return loader;
    }

    private static void check(boolean ok, String message) {
        if (!ok) errors.add(message);
    }

    private static void site(ModClassLoader loader, String label, String name, boolean tweaked, boolean warm)
            throws Exception {
        var url = loader.findResource("fixture/" + name + ".class");
        byte[] raw;
        try (var in = loader.openResource(url)) { raw = in.readAllBytes(); }
        int before = loader.cacheHits;
        byte[] out = loader.transform(raw, url);
        int counted = 0, guarded = 0;
        for (var method : ClassFile.of().parse(out).methods()) {
            if (method.code().isEmpty()) continue;
            for (var e : method.code().get()) {
                if (e instanceof InvokeDynamicInstruction i
                        && i.bootstrapMethod().owner().descriptorString().equals("L" + OWNER + ";")
                        && i.bootstrapMethod().methodName().equals("counted")) counted++;
                if (e instanceof InvokeInstruction i && i.owner().asInternalName().equals(OWNER)
                        && i.name().equalsString("injected")) guarded++;
            }
        }
        int hits = loader.cacheHits - before;
        String result = label + " " + name + " counted=" + counted + " guarded=" + guarded + " hits=" + hits;
        System.out.println(result);
        check(counted == (tweaked ? 1 : 0), result + " expected tweaked=" + tweaked);
        check(guarded == (tweaked && name.equals("Mod") ? 1 : 0), result + " wrong interface guard");
        check(hits == (warm ? 1 : 0), result + " expected warm=" + warm);
    }

    // Hold jar bytes, loader class, facts and entry constant. A jar change alone would also
    // separate two launches, even if the loader had forgotten to include its table digest.
    private static void cacheKey(ModClassLoader loader, String context, boolean expected) throws Exception {
        var inputs = new ClassInputs(loader::getResource);
        var cache = new RewriteCache(inputs, Path.of(FACTS), loader.getURLs(), loader.getClass(), context);
        var url = loader.findResource("fixture/Mod.class");
        String key = RewriteCache.key(url, null);
        try (var in = loader.openResource(url)) {
            boolean hit = cache.forClass(key).lookup(key, in.readAllBytes()) != null;
            check(hit == expected, loader.getClass() + " context=" + context + " expected hit=" + expected);
        }
    }

    // Simulate the one private JNI call from an otherwise trusted probe. No
    // class or mod rows are needed to exercise the surface lifetime gate.
    private static void reserve() throws Exception {
        var method = Class.forName("decaf.rt.sandbox.LaunchAccess")
                .getDeclaredMethod("reserve", String.class, String[].class);
        method.setAccessible(true);
        method.invoke(null, Path.of(".").toRealPath().toString(), NONE);
    }

    public static void main(String[] args) throws Exception {
        if (args.length == 1 && args[0].equals("reserved")) {
            reserve();
            Tweaks.read(NONE, FACTS);
            try {
                Tweaks.read(new String[]{"nonexistent.jar"}, FACTS);
                throw new AssertionError("opened a second pack on a reserved game surface");
            } catch (java.io.IOException expected) {
                if (!expected.getMessage().contains("single-use")) throw expected;
            }
            return;
        }
        String text = Files.readString(Path.of(args[2]));
        String digest = ClassInputs.digest(text.getBytes(StandardCharsets.UTF_8));
        String context = ClassInputs.digest(("tweaks\n\n" + digest).getBytes(StandardCharsets.UTF_8));
        for (boolean warm : new boolean[] {false, true}) {
            try (var first = fabric(args[0])) {
                site(first, "first", "OtherSub", true, warm);
                first.releaseStartupCaches();
                Driver.open(new String[] {args[0]}, FACTS);
                try (var plain = Driver.loader) {
                    site(plain, "plain after tweaked", "Mod", false, warm);
                    try (var last = fabric(args[1])) {
                        site(last, "untweaked Fabric", "Mod", false, warm);
                        site(first, "retained tweaked", "Mod", true, warm);
                        site(plain, "retained plain", "OtherSub", false, warm);
                        for (var loader : List.of(first, plain, last)) {
                            loader.releaseStartupCaches();
                            check(loader.verifyRewriteCache() == null, "cache integrity " + loader);
                            // Fabric partitions even an unpinned launch with no Mixin
                            // configs by side. Driver.open has no Fabric launch context.
                            cacheKey(loader, "", loader == plain);
                            cacheKey(loader, context, false);
                            for (String side : List.of("SERVER", "CLIENT")) {
                                // Mirror FabricClassLoader's per-side key lines (w1220 P8 added
                                // the server one), so a hit means exactly that side's key.
                                String suffix = "\nside\n" + side
                                        + (side.equals("SERVER")
                                                ? "\nserver-map-accessor-writes-v1"
                                                : "\nclient-mod-list-v1\nclient-map-accessors-v3\nvoice-packs-v1");
                                // v2 changed the static invoker's rewrite and beacon-accessor-v3
                                // generalized static BeaconBlockEntity @Accessor rewrites. Earlier
                                // keys must miss, even with a matching class tweaker.
                                cacheKey(loader, suffix, false);
                                cacheKey(loader, context + suffix, false);
                                suffix += "\nstatic-invokers-v2";
                                cacheKey(loader, suffix, false);
                                cacheKey(loader, context + suffix, false);
                                cacheKey(loader, suffix + "\nbeacon-accessor-v2", false);
                                cacheKey(loader, context + suffix + "\nbeacon-accessor-v2", false);
                                cacheKey(loader, suffix + "\nbeacon-accessor-v3", false);
                                cacheKey(loader, context + suffix + "\nbeacon-accessor-v3", false);
                                suffix += "\nbeacon-accessor-v4";
                                cacheKey(loader, suffix, loader == last && side.equals("SERVER"));
                                cacheKey(loader, context + suffix, loader == first && side.equals("SERVER"));
                            }
                        }
                    }
                }
            }
        }
        try {
            reserve();
            throw new AssertionError("reserved a shared surface after a pack already opened");
        } catch (java.lang.reflect.InvocationTargetException expected) {
            if (!(expected.getCause() instanceof java.io.IOException e)
                    || !e.getMessage().contains("already in use")) throw expected;
        }
        if (!errors.isEmpty()) throw new AssertionError(String.join("\n", errors));
    }
}

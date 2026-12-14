package decaf.rt;

import decaf.rt.fabric.Entrypoints;
import decaf.rt.sandbox.ClassInputs;
import decaf.rt.sandbox.RewriteCache;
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
        return Driver.loader;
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

    public static void main(String[] args) throws Exception {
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
                            cacheKey(loader, context, loader == first);
                            cacheKey(loader, "", loader != first);
                        }
                    }
                }
            }
        }
        if (!errors.isEmpty()) throw new AssertionError(String.join("\n", errors));
    }
}

package decaf.rt.fabric;

/**
 * {@link FoesLookup}'s own rules: which request is the plugin's. What needs a launch (the caller's
 * bytes, the search path, the answer) is in {@code tests/foes_lookup.rs}.
 */
public final class FoesLookupProbe {
    private static final String OWNER = "java/lang/ClassLoader";
    private static final String DESC = "(Ljava/lang/String;)Ljava/net/URL;";
    private static int checks;

    private static void check(boolean got, boolean want, String what) {
        if (got != want) throw new AssertionError(what + ": got " + got);
        checks++;
    }

    private static boolean asked(Object... args) {
        return FoesLookup.question(OWNER, "getResource", DESC, args);
    }

    public static void main(String[] args) {
        ClassLoader loader = FoesLookupProbe.class.getClassLoader();
        String path = "me/earth/mc_runtime_test/McRuntimeTest.class";
        check(asked(loader, path), true, "the plugin's request");
        for (Object other : new Object[] {"/" + path, path + " ", path.toLowerCase(),
                "me//earth/mc_runtime_test/McRuntimeTest.class",
                "./" + path, "me.earth.mc_runtime_test.McRuntimeTest", "me/earth/mc_runtime_test/McRuntimeTest",
                "com/faboslav/friendsandfoes/common/mixin/GameTestRegistryMixin.class",
                "com/faboslav/friendsandfoes/common/mixin/CommandsMixin.class",
                "org/watermedia/api/player/PlayerAPI.class", "", null, 7}) {
            check(asked(loader, other), false, "path " + other);
        }
        check(asked(FoesLookupProbe.class, path), false, "a request through a class");
        check(asked(null, path), false, "no receiver");
        check(asked(path), false, "a static request");
        check(asked(loader, path, path), false, "another operand");
        Object[] exact = {loader, path};
        for (String owner : new String[] {"java/lang/Class", "java/net/URLClassLoader", "demo/ClassLoader"}) {
            check(FoesLookup.question(owner, "getResource", DESC, exact), false, owner);
        }
        for (String name : new String[] {"getResources", "getSystemResource", "getResourceAsStream", "findResource"}) {
            check(FoesLookup.question(OWNER, name, DESC, exact), false, name);
        }
        check(FoesLookup.question(OWNER, "getResource", "(Ljava/lang/String;)Ljava/lang/Object;", exact),
                false, "descriptor");
        check(FoesLookup.asks(FoesLookupProbe.class, OWNER, "getResource", DESC, exact), false, "another caller");
        check(FoesLookup.absent(), false, "no launch");
        check(FoesLookup.watched(FoesLookup.PLUGIN) && !FoesLookup.watched("demo.Plug"), true, "the digest recorded");
        System.out.println(checks + " checks passed");
    }
}

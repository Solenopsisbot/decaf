package decaf.rt.fabric;

import decaf.rt.Driver;

/**
 * The one class file Friends&amp;Foes 5.0.6's config plugin looks for on a server, for
 * {@code --fabric-hold-bootstrap-effects} (docs/hotspot/fabric.md, "Holding bootstrap effects").
 *
 * <p>{@code getMixins} asks its own loader twice for {@link #PATH} and compares each answer with null.
 * Decaf answers from its index of the running jars, which runs no mod or game code and changes no file.
 * So the request stands for no game use, provided that the real launch finds nothing either: a hit
 * would add a mixin. {@link #absent} checks what Decaf can see, and the document lists what is assumed.
 *
 * <p>This changes no count, answer or plugin decision. Another caller, request, class file, search path
 * or answer is unproven, as every resource URL request was before.
 */
public final class FoesLookup {
    private FoesLookup() {}

    static final String PLUGIN = "com.faboslav.friendsandfoes.common.mixin.plugin.FriendsAndFoesMixinPlugin";
    private static final String PLUGIN_SHA256 =
            "bfd936270413c7e96031d65c15170dc35be1fa0f1f103ca02f3425a77424fbc3";
    /** From the test mod of the same name. {@code prelaunch_hold.rs} has the same path. */
    static final String PATH = "me/earth/mc_runtime_test/McRuntimeTest.class";

    /** The class whose defined bytes the loader records for {@link #asks}. */
    public static boolean watched(String binaryName) {
        return binaryName.equals(PLUGIN);
    }

    /** Whether this is the released, unwoven plugin asking Decaf's own mod loader for {@link #PATH}. */
    public static boolean asks(Class<?> caller, String owner, String name, String desc, Object[] args) {
        return question(owner, name, desc, args) && caller.getName().equals(PLUGIN)
                && args[0] == Driver.loader && caller.getClassLoader() == Driver.loader
                && PLUGIN_SHA256.equals(Driver.loader.sourceDigest(PLUGIN));
    }

    /** {@code args} starts with the receiver. The path is compared as given: another spelling may be another file. */
    static boolean question(String owner, String name, String desc, Object[] args) {
        return owner.equals("java/lang/ClassLoader") && name.equals("getResource")
                && desc.equals("(Ljava/lang/String;)Ljava/net/URL;") && args.length == 2
                && args[0] instanceof ClassLoader && PATH.equals(args[1]);
    }

    /**
     * Whether this launch is the pinned 26.3 dedicated server and nothing in it has {@link #PATH}: no
     * selected jar, no shim, nothing on Decaf's own class path, and no jar that a manifest could add.
     */
    public static boolean absent() {
        // The client's class is absent only on the pinned server (FabricClassLoader.absentOnSide).
        if (!(Driver.loader instanceof FabricClassLoader loader)
                || !loader.isAbsentOnSide("net/minecraft/client/Minecraft")) return false;
        return loader.findResource(PATH) == null
                && !loader.isShim(PATH.substring(0, PATH.length() - ".class".length()))
                && loader.getParent().getResource(PATH) == null && KsyxisLookups.searchKnown(loader);
    }
}

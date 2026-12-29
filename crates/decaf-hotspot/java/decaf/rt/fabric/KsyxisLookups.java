package decaf.rt.fabric;

import decaf.rt.Driver;
import java.lang.ref.WeakReference;
import java.util.Set;

/**
 * The class-file lookups of Ksyxis 1.4.6's config plugin ({@code KPlugin.shouldApplyMixin}), for
 * {@code --fabric-hold-bootstrap-effects} (docs/hotspot/fabric.md, "Holding bootstrap effects").
 *
 * <p>The plugin asks {@code getClassNode(target, false, 7)}, drops the node, and answers whether
 * there was one. So only that much of the lookup reaches it, and a shim's bytes stand in for the
 * game's exactly when both sides agree on which names exist. The lists below are that agreement:
 * every {@code @Mixin} target of its six common mixins, against the 26.3 server jar ({@code
 * a362163e...}), its bundled libraries and the {@code fdcd7c055} facts. Real Loader 0.20.1 answers
 * with {@code getRawClassBytes} for the flag {@code false}: a resource lookup and a parse, no
 * transformer and no class load.
 *
 * <p>This changes no count, answer or plugin decision. It only says that a count need not stand for
 * a game use. A name, flag, class file, search path or outcome that is not the reviewed one is
 * unproven, like every other caller's lookup.
 */
public final class KsyxisLookups {
    private KsyxisLookups() {}

    static final String PLUGIN = "ru.vidtu.ksyxis.platform.KPlugin";
    private static final String PLUGIN_SHA256 =
            "79d3df03e109dd20f85d340cdcf93351ee40799b88d9b0f07ad93f6170972a1e";
    private static final String OWNER = "org/spongepowered/asm/service/IClassBytecodeProvider";
    private static final String DESC = "(Ljava/lang/String;ZI)Lorg/objectweb/asm/tree/ClassNode;";
    /** {@code ClassReader.SKIP_CODE | SKIP_DEBUG | SKIP_FRAMES}. */
    private static final int READER_FLAGS = 7;

    /** In the server jar, and shims here. */
    static final Set<String> PRESENT = Set.of(
            "net.minecraft.server.MinecraftServer",
            "net.minecraft.server.level.ServerLevel",
            "net.minecraft.server.network.config.PrepareSpawnTask$Preparing",
            "net.minecraft.server.network.config.PrepareSpawnTask$Ready");
    /** Other versions' and mappings' names, which nothing in 26.3 has. */
    static final Set<String> ABSENT = Set.of(
            "net.minecraft.class_1150",
            "net.minecraft.class_11549$class_11550",
            "net.minecraft.class_11549$class_11551",
            "net.minecraft.class_3218",
            "net.minecraft.class_864",
            "net.minecraft.entity.Entity",
            "net.minecraft.server.network.PrepareSpawnTask$LoadPlayerChunks",
            "net.minecraft.server.network.PrepareSpawnTask$PlayerSpawn",
            "net.minecraft.server.world.ServerWorld",
            "net.minecraft.src.C_12_",
            "net.minecraft.src.C_4977_",
            "net.minecraft.unmapped.C_0539808",
            "net.minecraft.unmapped.C_3865296",
            "net.minecraft.unmapped.C_5553933",
            "net.minecraft.unmapped.C_bdwnwhiu",
            "net.minecraft.world.World",
            "net.minecraft.world.server.ServerWorld");

    /** The loader {@link #searchKnown} answered for. */
    private static WeakReference<FabricClassLoader> checked = new WeakReference<>(null);
    private static boolean known;

    /** The class whose defined bytes the loader records for {@link #asks}. */
    public static boolean watched(String binaryName) {
        return binaryName.equals(PLUGIN);
    }

    /**
     * Whether this is the released, unwoven plugin asking one of its own questions. {@code args}
     * starts with the receiver, which the caller has checked is Decaf's own service.
     */
    public static boolean asks(Class<?> caller, String owner, String name, String desc, Object[] args) {
        return caller.getName().equals(PLUGIN) && caller.getClassLoader() == Driver.loader
                && PLUGIN_SHA256.equals(Driver.loader.sourceDigest(PLUGIN)) && question(owner, name, desc, args);
    }

    /** The names are compared as given: another spelling may be another file. */
    static boolean question(String owner, String name, String desc, Object[] args) {
        return owner.equals(OWNER) && name.equals("getClassNode") && desc.equals(DESC) && args.length == 4
                && args[1] instanceof String target && (PRESENT.contains(target) || ABSENT.contains(target))
                && Boolean.FALSE.equals(args[2]) && Integer.valueOf(READER_FLAGS).equals(args[3]);
    }

    /**
     * Whether this launch is the pinned 26.3 dedicated server and has {@code target}, one of the
     * names above, exactly where the reviewed game has it: in the shims alone, or nowhere.
     */
    public static boolean supplied(String target) {
        // The client's class is absent only on the pinned server (FabricClassLoader.absentOnSide).
        if (!(Driver.loader instanceof FabricClassLoader loader)
                || !loader.isAbsentOnSide("net/minecraft/client/Minecraft")) return false;
        try {
            String internal = target.replace('.', '/');
            String path = internal + ".class";
            boolean present = PRESENT.contains(target);
            if (!present && !ABSENT.contains(target)) return false;
            return loader.findResource(path) == null && loader.isShim(internal) == present
                    && (loader.getParent().getResource(path) != null) == present && searchKnown(loader);
        } catch (RuntimeException unproven) {
            // The lookup itself must still run, and answer the plugin.
            return false;
        }
    }

    /**
     * Check the selected mod jars and their manifest links. Rust restricts the proof to a
     * declared server. Its bundle, log libraries, Loader (including nested MixinExtras) and
     * reference agents are fixed inputs of the reviewed launch (docs/hotspot/fabric.md).
     */
    private static synchronized boolean searchKnown(FabricClassLoader loader) {
        if (checked.get() != loader) {
            var sources = loader.fabricSources();
            known = sources != null && sources.classPathGap(loader, loader.mixinRows, true) == null;
            checked = new WeakReference<>(loader);
        }
        return known;
    }

    /**
     * Whether the lookup of {@code target} ended as real Fabric's does: with a node, or with exactly
     * the exception the plugin takes for a missing class.
     */
    public static boolean answered(String target, Object answer, Throwable thrown) {
        if (PRESENT.contains(target)) {
            return thrown == null && answer != null
                    && answer.getClass().getName().equals("org.objectweb.asm.tree.ClassNode");
        }
        return ABSENT.contains(target) && answer == null && thrown != null
                && thrown.getClass() == ClassNotFoundException.class;
    }
}

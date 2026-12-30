package decaf.rt.mixin.impl;

import decaf.rt.mixin.Weaving;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLClassLoader;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

import org.objectweb.asm.ClassReader;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.launch.platform.container.ContainerHandleVirtual;
import org.spongepowered.asm.launch.platform.container.IContainerHandle;
import org.spongepowered.asm.logging.ILogger;
import org.spongepowered.asm.mixin.transformer.IMixinTransformer;
import org.spongepowered.asm.service.IAdviceProvider;

/**
 * The state and the work of Decaf's Mixin host service. The service Mixin instantiates
 * ({@code mixin.service}) and mods reach through {@code MixinService.getService()} is
 * {@link net.fabricmc.loader.impl.launch.knot.MixinServiceKnot}, under the name and shape of
 * Fabric Loader 0.20.1's (realpack-r20); it delegates here, so that class declares exactly the
 * real one's members. Modelled on Knot's service so Mixin sees the environment it sees on real
 * Fabric: initial phase PREINIT, Java 8 to Java 25 compatibility, the default platform agent,
 * one re-entrance level, no other class transformers and no audit trail.
 *
 * <p>Differences, all deliberate:
 * <ul>
 *   <li>Class bytes come from the mod loader's resources ({@link Weaving.Owners} decides
 *       which loader defines a class), so Mixin reads exactly the bytes the JVM would load.
 *       There is no pre-Mixin transformer chain on HotSpot (no access widener on mod classes).</li>
 *   <li>Config resources are the filtered documents {@link Configs} prepared: Mixin only
 *       sees mixins whose targets the mod loader defines. A config's other resources (its
 *       refmap) are read from the loader, as Knot reads them.</li>
 *   <li>The primary container is virtual: Decaf has no loader jar on disk to scan.</li>
 * </ul>
 *
 * <p>All state is static and set by {@link MixinWeaver#open} before {@code MixinBootstrap.init()} runs.
 */
public final class Service {
    static volatile URLClassLoader loader;
    static volatile Weaving.Owners owners;
    /** The {@code EnvType}'s name, which Knot's {@code getSideName} answers. */
    public static volatile String side;
    /** Filtered config documents by resource path. */
    static final Map<String, byte[]> configs = new ConcurrentHashMap<>();
    /** The transformer Mixin offered the service ({@code MixinServiceKnot#offer}). */
    public static volatile IMixinTransformer transformer;

    private Service() {}

    /** Knot names the loader version a mod needs; Decaf names the compatibility level. */
    public static IAdviceProvider adviceProvider() {
        return (level, feature) -> "The mod's fabricloader dependency selects Mixin compatibility "
                + level + " or lower (docs/hotspot/mixin.md)";
    }

    public static IContainerHandle primaryContainer() {
        return new ContainerHandleVirtual("decaf");
    }

    /** Review r19 B2: Decaf's model of Fabric's {@code MixinLogger}. */
    public static ILogger logger(String name) {
        return Log.get(name);
    }

    public static boolean isClassLoaded(String name) {
        return owners.isLoaded(name);
    }

    /**
     * H7 adversarial round (docs/hotspot/mixin.md, "The parent class path"): a config document,
     * else a resource of the mods' own jars (a refmap), else what Decaf's host answers for the
     * name, which is what a mod's own {@code getResourceAsStream} gets (H6's model): game
     * assets and data. Never the parent class path, which holds Decaf's runtime; a class file
     * is read as {@link #classBytes} reads it, and Decaf's own names are refused.
     */
    public static InputStream getResourceAsStream(String name) {
        String path = name.startsWith("/") ? name.substring(1) : name;
        refuseDecaf(path, "getResourceAsStream");
        byte[] filtered = configs.get(path);
        if (filtered != null) return new ByteArrayInputStream(filtered);
        try {
            if (path.endsWith(".class")) return new ByteArrayInputStream(classBytes(path.substring(0, path.length() - 6)));
            URL url = loader.findResource(path);
            if (url != null) return open(url);
        } catch (ClassNotFoundException | IOException e) {
            return null;
        }
        byte[] host = decaf.rt.sandbox.Boundary.hostResource(path);
        return host == null ? null : new ByteArrayInputStream(host);
    }

    /**
     * H7 adversarial round: Decaf's runtime shares the parent class path with Mixin, but a mod
     * reaching it through Mixin's service (a resource read, a class load) is refused, as H6
     * refuses a mod's direct use of {@code decaf.rt}.
     *
     * <p>The check is {@link decaf.rt.sandbox.DecafNames#isDecafName} (round 2: read as a class
     * path reads it).
     */
    static boolean isDecafName(String name) {
        return decaf.rt.sandbox.DecafNames.isDecafName(name);
    }

    public static void refuseDecaf(String name, String what) {
        if (isDecafName(name)) {
            throw decaf.rt.Bridge.refuse("Mixin service " + what + " " + name);
        }
    }

    /** {@link decaf.rt.sandbox.DecafNames#normalized}. */
    static String normalized(String name) {
        return decaf.rt.sandbox.DecafNames.normalized(name);
    }

    /**
     * H7 adversarial round (docs/hotspot/mixin.md, "The parent class path"): every name Mixin
     * loads here comes from a mod (a config's plugin, injection points and dynamic selectors,
     * an {@code @At} class name, an error handler, a token provider), and Mixin's trusted code
     * then instantiates it. Only a class the mod loader defines itself, or one of the weaver's
     * own (Mixin's, MixinExtras'), is loaded: Knot would also find a JDK or library class, but
     * constructing one from trusted code would run it outside the sandbox (a
     * {@code java.util.logging.FileHandler} plugin opens a log file in the host's home
     * directory). Every other name is refused.
     */
    public static Class<?> findClass(String name, boolean initialize) throws ClassNotFoundException {
        refuseDecaf(name, "findClass");
        String binary = name.replace('/', '.');
        // The weaver's own classes are trusted to construct: Fabric's builtin MixinExtras config
        // names its plugin, com.llamalad7.mixinextras.platform.fabric.MixinExtrasConfigPlugin.
        boolean weaver = binary.startsWith("org.spongepowered.") || binary.startsWith("com.llamalad7.mixinextras.");
        if (!weaver && owners.owner(binary) != Weaving.MOD) {
            if (owners.owner(binary) == Weaving.ABSENT) throw new ClassNotFoundException(binary);
            throw decaf.rt.Bridge.refuse("Mixin service findClass " + binary
                    + ": a class outside the mods, which Mixin would construct as trusted code");
        }
        // Stage 1 (M12'): the plugin mod origin is pushed BEFORE Class.forName so a superclass
        // <clinit> (e.g. AbstractDhMixinPlugin.<clinit>) inherits the declaring mod's attribution.
        return decaf.rt.sandbox.ModThreads.loadPluginClass(binary, initialize, loader);
    }

    /** Mixin's own platform agents and profiler; Decaf's classes are refused (H7 adversarial round). */
    public static Class<?> findAgentClass(String name, boolean initialize) throws ClassNotFoundException {
        refuseDecaf(name, "findAgentClass");
        return Class.forName(name, initialize, Service.class.getClassLoader());
    }

    /** The class node of {@link #classBytes}, read with {@code readerFlags}. */
    public static ClassNode classNode(String name, int readerFlags) throws ClassNotFoundException, IOException {
        var node = new ClassNode();
        new ClassReader(classBytes(name)).accept(node, readerFlags);
        return node;
    }

    /** The bytes the mod loader would define for {@code name} (dotted or internal), before weaving. */
    public static byte[] classBytes(String name) throws ClassNotFoundException, IOException {
        // H7 adversarial round: Mixin never reads Decaf's runtime classes for a mod.
        refuseDecaf(name, "class bytes");
        if (decaf.rt.sandbox.DecafNames.unsupportedMixinBytes(name)) {
            throw decaf.rt.Bridge.refuse("Mixin service class bytes " + name);
        }
        URL url = loader.getResource(name.replace('.', '/') + ".class");
        if (url == null) throw new ClassNotFoundException(name.replace('/', '.'));
        try (InputStream in = open(url)) {
            return in.readAllBytes();
        }
    }

    /**
     * E1 (docs/hotspot/mixin.md, "State graph Mixins that change no answer"): the class file real
     * Fabric and this launch both load for {@code name} (internal), for a proof that pins it.
     * Null when nothing supplies it. Otherwise the first byte says what follows: {@code 'M'} the
     * bytes of the mods' first copy, {@code 'P'} the parent class path's, {@code 'S'} the original
     * behind an exact, pinned Fabric API block shim (only for the block model), {@code '?'} why the
     * class is not known (UTF-8). An unreadable copy is {@code '?'}, never null: absence is
     * itself a fact some proofs use.
     *
     * <p>Knot asks the mods before the game's libraries, while this loader takes the
     * {@code parentFirst} packages from the parent. A class both supply with different contents is
     * therefore not known, except the logging libraries, which Knot puts before every mod.
     */
    static byte[] supplied(String name) {
        try {
            if (isDecafName(name)) return unknown("Decaf's own name");
            String path = name + ".class";
            URL mod = loader.findResource(path);
            int owner = owners.owner(name.replace('/', '.'));
            if (owner == Weaving.MOD && mod != null) return tagged('M', bytes(mod));
            ClassLoader above = loader.getParent();
            URL parent = above == null ? null : above.getResource(path);
            if (mod == null && parent == null) return null;
            if (owner != Weaving.PARENT || parent == null) return unknown("this side does not load it");
            byte[] ours = bytes(parent);
            if (mod != null && !name.startsWith("org/slf4j/") && !name.startsWith("org/apache/logging/log4j/")) {
                byte[] original = bytes(mod);
                if (!java.util.Arrays.equals(ours, original)) {
                    if (blockShim(name, ours, original)) return tagged('S', original);
                    return unknown("a mod supplies its own copy of a library class");
                }
            }
            return tagged('P', ours);
        } catch (IOException | RuntimeException e) {
            return unknown(e.toString());
        }
    }

    // Fabric API 0.168.0+26.3. The block and entity builder models judge the original code
    // behind shimgen's bridge stubs. Require both the actual parent
    // resource and the first mod resource. Each original has one known shim.
    private static boolean blockShim(String name, byte[] parent, byte[] original) {
        String pair = switch (name) {
            case "net/fabricmc/fabric/api/block/v1/FabricBlock$FabricProperties" ->
                    "5f6a2308d1ece876944a56faa5d958982f0203013f303e0b3b99f57cc2e641dc"
                    + "9b171b24c935e13aac7daa97b6df531074eb3bea0e347ad4e26e8bacb2bead5c";
            case "net/fabricmc/fabric/api/block/v1/FabricBlock" ->
                    "35e3ec97f26b8f3037028893b48b46e9b2ec46a181cfde155f7d50717259821a"
                    + "968a6b3bf59a26ce570b8362286379c5f012bc59b4fa331616e03a5554af6bd0";
            case "net/fabricmc/fabric/api/block/v1/FabricBlockState" ->
                    "e4b872f4282b9cacfd24e704a797120cd56335fa5b61de43856e9eaedf7161d3"
                    + "5b3e75c7adc3b0ccbbacdd5f6c536f36234fc574220dc3fc649dcac83cc1f19e";
            case "net/fabricmc/fabric/impl/content/registry/FireBlockHooks" ->
                    "870d6469f1394b953e1b544135a679fc323f57eb0de155635668cf7f5518e023"
                    + "5e3b5868c1e077e8de686b65fb9503201d5a1971da1dd99804476aa7b1baec8a";
            case "net/fabricmc/fabric/impl/content/registry/OxidizableBlocksRegistryImpl$RandomTickCacheRefresher" ->
                    "f3619c2ab828337c1a8451dc698ec2f5130fb74c5da218e0ba9ad396da91c471"
                    + "64e688aa93b6759de35314530c0345e0034668eb6999fb58475e018e9bc91355";
            case "net/fabricmc/fabric/mixin/block/BlockBehaviourPropertiesMixin" ->
                    "6956634a89c021c9979fa985e168cdce25e036b06e132cd55f80205b64ddeeec"
                    + "885cade3c077d0da7bc523a6ca68cbf9b67e17bd342bd7cc7ee1d62e144b7a40";
            case "net/fabricmc/fabric/mixin/block/BlockMixin" ->
                    "3783621554ed50775c64b234b6e9e7b14f75d533a23f6981789c2a28faf9fc4b"
                    + "435e76a89b114a58589f49f1795c697349d024ecd61558b7d98c0fc0bcfa1c46";
            case "net/fabricmc/fabric/mixin/block/BlockStateMixin" ->
                    "bf6d32cd63b43afacd169ba08c3e9376e44426bd2d724dcb8f2fdb8104ba5117"
                    + "bcc453d2156491ceba6f762a3ea42d8241af63e861d87a9530919f8bcae35c1f";
            case "net/fabricmc/fabric/mixin/block/LiquidBlockMixin" ->
                    "85ddc849cd2eddc87af8c7ca2c4eceb5f68007ef411f9b368b71c1f05a34e149"
                    + "6734d4ea349bf49b66db2b668c3b591c339d76d1a4da2c4a3e0584fd43ce1f18";
            case "net/fabricmc/fabric/mixin/content/registry/BlockBehaviourAccessor" ->
                    "389743fdf61d4d3a36ab7167e873c1f6f88f4a28b3347d93938ce0ff6358bf7e"
                    + "7b2afd9d193999f31d19a2c6304bf006d4c38f567612abbd29f3e70e01f40922";
            case "net/fabricmc/fabric/mixin/content/registry/BlockBehaviourBlockStateBaseMixin" ->
                    "3a40b27ae4d55292945b7c6fe6e1f0ecadc889ae2b28574ae4d763ecde5e1c3c"
                    + "79d862b4174e175e43c01c2ffd209db2248c193f696bbcd81475063df7f31fd7";
            case "net/fabricmc/fabric/mixin/content/registry/FireBlockMixin" ->
                    "df8c00273dab0e5157b86c4c551ae864dd48a891e7f5d951a626792218c239d2"
                    + "7931570ad23ad1cc7a9fe384a11282cc3250d8bee74b01270515e8155be39644";
            case "net/fabricmc/fabric/mixin/event/interaction/BlockBehaviourBlockStateBaseMixin" ->
                    "64fda5d5c0abff1c4d958f8862bb83588ca8dfbfa086c1f04878b428dce010f5"
                    + "c35a9d60b12e32f2b1540b0116f6459bf515e8d1901dc18be5ebff9fd5bf72e7";
            case "net/fabricmc/fabric/mixin/object/builder/DetectorRailBlockMixin" ->
                    "59a630ab04db2da0d0c115c98f1e7130784369bc6d7352fc831b9d8374029cc4"
                    + "ae7302b56c4cdd6d3e5704a24b4db9fdcd8b14a7855e67d28e750b6075c73fe2";
            case "net/fabricmc/fabric/mixin/registry/sync/BlocksMixin" ->
                    "df155ff056589db877184ae9ee95513ef1d65d36ae4473f06a83fd41e30aaded"
                    + "acd41f68ad1fef8656e00b328ca8e37b33dddbb67959cf01fba664cffd4e7249";
            // Entity type construction. Keep these original declarations out of
            // general type queries even when the exact stub and original agree.
            case "net/fabricmc/fabric/api/event/registry/FabricRegistry" ->
                    "175b398208ab430578e755e5c7ac54c432e6ddd1f91d1126cdddbd987f872ca4"
                    + "9ee47187d4d0a2966017aa842218e27280be216dcc842b224b50de77dcc0fd96";
            case "net/fabricmc/fabric/impl/object/builder/FabricEntityTypeImpl" ->
                    "ad4f4611b1d7f543a60293e0176ae1ed2503859e0b836b4ae9c1087340bd61f8"
                    + "99605502e653e102c5767f421fae729ccc8c8ca446d0f41a8988486c689cde41";
            case "net/fabricmc/fabric/impl/registry/sync/ListenableRegistry" ->
                    "060b870e17b6519d3fe6c8961d8690c8b9ba0454c51938e650947bd39f8002ec"
                    + "e565c91830a12de56806efd7c0ec91ffddb818297d09848197e4a1772e989693";
            case "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry" ->
                    "c919b78bc26d8dc5ae70969d2c23e901f15b6b5bb36b30a3efbbb22b04cb8829"
                    + "88242c8f6f237ee3ba9fdd0c42692d7c9c7551321d6cfd0da679667366c7bdbc";
            case "net/fabricmc/fabric/impl/tag/MappedRegistryExtension" ->
                    "27e92ff6ce09d1520d4126d0e603928f28b35290ccb4ea08676ddfef0100d11a"
                    + "cec7c0b7b35e6e0a0a10dd54d9d69672d295ce3fe7857d5c090c0f7a58f729a4";
            case "net/fabricmc/fabric/impl/tag/TagAliasEnabledRegistryLookup" ->
                    "d1c25904d9c355b6c70be095c0428956804ebcc955f418d4d9c60d27d7852ba1"
                    + "79c4472ab626ceb36515b3de75108f88a8e13cf84ac237d76b57680e5c583411";
            case "net/fabricmc/fabric/mixin/dimension/MappedRegistryAccessor" ->
                    "a1aad89c220e0751110615398e00b63e6a3fe6b0646d8bd214d02bfd4f0c4b7a"
                    + "e066102ecc36225a2fef398d22afda303267e5bbf970e99ad40905991816f7bd";
            case "net/fabricmc/fabric/mixin/event/lifecycle/EntityTypeMixin" ->
                    "946d958ebc5fae223e2633474c6e5a6d4abcb5e19b2765268263276088863196"
                    + "41b67431e8636dd3d480292a12236f5aea3aa662df2c06c9c2376e929e1b6b10";
            case "net/fabricmc/fabric/mixin/item/BuiltInRegistriesMixin" ->
                    "6ca2442fa76c620245405ebf9508f02000ff1b32e0501002f17e53e832e1154e"
                    + "e082c373b9b6963f4237714831c3b18b5b05eea40813b85aaed5f1d3d660eca4";
            case "net/fabricmc/fabric/mixin/object/builder/BuiltInRegistriesMixin" ->
                    "9b6721a40cd7b35f7460ff59fac48cce956ac8007f954e5f5dea459dfe3c4909"
                    + "323d97d962c294080d8eb2e07e2e55a780ebd0e19b4fe7d262944d8bffe41654";
            case "net/fabricmc/fabric/mixin/object/builder/EntityTypeMixin" ->
                    "e722483809a4f1c12670b42a4c8f2861b17546d02a8eee9a12f365ed1c056b4b"
                    + "1c6ceea22c4f2ddb81e21b659ada8497ddb2ddf51b655e8f8f65e618c863310b";
            case "net/fabricmc/fabric/mixin/registry/sync/BuiltInRegistriesAccessor" ->
                    "06cb853ba26b72fd7737fd8f5ad2601cb21cbf9ddf5c580ec4128b777a54bc8a"
                    + "a19333d632376eee3f34d810f217ce1b3715cb5b633a2e0bc439d545fcc44272";
            case "net/fabricmc/fabric/mixin/registry/sync/BuiltInRegistriesMixin" ->
                    "8bd0d3c0e8aea85598c10216569a34c8ecb4e4eb92fa953940353f38f36737d0"
                    + "f98e03496d82edaf017981ed6e55be29702b38a4a4562ec788a34fdc50de3868";
            case "net/fabricmc/fabric/mixin/registry/sync/MappedRegistryAccessor" ->
                    "4b2a451f3e0a2ea97a641289fa61caf1ccc64b0bbcd0f5ee837a62ff031e842d"
                    + "61f9d4fc200cc0d4207d8ee589e51cb547d5b293bdd929db8bb92f0d199c9b64";
            case "net/fabricmc/fabric/mixin/registry/sync/MappedRegistryMixin" ->
                    "e1eac2749b1726f3e2a78e98b2c4957958b51545e8a0a0a3140c63821d1ea365"
                    + "8a22cbc96056e52836f7c433cce3442f55e21ece25afa659d37faa8ae7260de1";
            case "net/fabricmc/fabric/mixin/registry/sync/RegistriesMixin" ->
                    "e948bf73f6d095dc9d6e13358d2f8a80ad11ffc800f002d612fb1127b2a471f9"
                    + "d9af2057f8fb3cd3fd0f58372a35724e15ee7df1724558aeca53dfc0dd2b7e24";
            case "net/fabricmc/fabric/mixin/registry/sync/RegistryMixin" ->
                    "a1d1be9371a50935cd00b797d0d5ec5d34f81f84430470e18e5f49a45de79018"
                    + "444d5364adc29a3987016b233c330582a3614ed357b6b9e2f4e0f2ca5a2cdcf0";
            case "net/fabricmc/fabric/mixin/tag/MappedRegistryMixin" ->
                    "35760f1a896c2e419ebc700539d9924d21d153dbdaf911d2d07b579090a65ab4"
                    + "e47b8f8272523a671ece82bb480e1e8e21d88b592859957ddedb9f6522858f43";
            default -> null;
        };
        return pair != null && pair.equals(decaf.rt.sandbox.AsyncFiles.digest(parent)
                + decaf.rt.sandbox.AsyncFiles.digest(original));
    }

    /** The class file in the mod that has {@code name} (internal), where a mod does: real Fabric's, never a shim's. */
    static byte[] ofMod(String name) throws IOException {
        URL mod = loader.findResource(name + ".class");
        return mod == null ? null : bytes(mod);
    }

    private static byte[] bytes(URL url) throws IOException {
        try (InputStream in = open(url)) {
            return in.readAllBytes();
        }
    }

    private static byte[] unknown(String why) {
        return tagged('?', why.getBytes(java.nio.charset.StandardCharsets.UTF_8));
    }

    private static byte[] tagged(char tag, byte[] bytes) {
        byte[] out = new byte[bytes.length + 1];
        out[0] = (byte) tag;
        System.arraycopy(bytes, 0, out, 1, bytes.length);
        return out;
    }

    /** Whether the mods or the parent class path hold resource {@code name}, readable or not. */
    static boolean holds(String name) {
        String path = name.startsWith("/") ? name.substring(1) : name;
        return loader.findResource(path) != null
                || (loader.getParent() != null && loader.getParent().getResource(path) != null);
    }

    /**
     * The SHA-256 of the mods' first copy of resource {@code name}, which {@link #getResourceAsStream}
     * and Knot answer, or null when they have none, it cannot be read or a config document hides it.
     */
    static String modDigest(String name) {
        String path = name.startsWith("/") ? name.substring(1) : name;
        if (configs.containsKey(path)) return null;
        try {
            URL url = loader.findResource(path);
            return url == null ? null : decaf.rt.sandbox.AsyncFiles.digest(bytes(url));
        } catch (IOException e) {
            return null;
        }
    }

    static InputStream open(URL url) throws IOException {
        if (loader instanceof decaf.rt.ModClassLoader mod) return mod.openResource(url);
        var connection = url.openConnection();
        connection.setUseCaches(false);
        return connection.getInputStream();
    }
}

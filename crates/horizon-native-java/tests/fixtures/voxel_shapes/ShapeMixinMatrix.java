import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.PrintStream;
import java.io.UncheckedIOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.ConcurrentHashMap;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.launch.MixinBootstrap;
import org.spongepowered.asm.launch.platform.container.ContainerHandleVirtual;
import org.spongepowered.asm.launch.platform.container.IContainerHandle;
import org.spongepowered.asm.logging.ILogger;
import org.spongepowered.asm.logging.LoggerAdapterConsole;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.Mixins;
import org.spongepowered.asm.mixin.transformer.IMixinTransformer;
import org.spongepowered.asm.mixin.transformer.IMixinTransformerFactory;
import org.spongepowered.asm.service.IAdviceProvider;
import org.spongepowered.asm.service.IClassBytecodeProvider;
import org.spongepowered.asm.service.IClassProvider;
import org.spongepowered.asm.service.IClassTracker;
import org.spongepowered.asm.service.IFeatureValidator;
import org.spongepowered.asm.service.IGlobalPropertyService;
import org.spongepowered.asm.service.IMixinAuditTrail;
import org.spongepowered.asm.service.IMixinInternal;
import org.spongepowered.asm.service.IMixinService;
import org.spongepowered.asm.service.IMixinServiceBootstrap;
import org.spongepowered.asm.service.IPropertyKey;
import org.spongepowered.asm.service.ITransformerProvider;
import org.spongepowered.asm.service.MixinServiceAbstract;

/**
 * Compares every subset of the shape Mixins pinned in `tools/graph_mixin_pins.py` with vanilla 26.3:
 * real sponge-mixin weaves them into the real classes, `ShapeMixinOracle` runs over each result, and
 * the text must be vanilla's. Each subset runs alone, then with the pinned accessor Mixins as well
 * and FerriteCore's deduplication, which uses their setters. Mixin and the oracle's shape calls are
 * all that runs; the game is never started. It contains none of the game's or the mods' code.
 *
 * `ShapeMixinMatrix DIR SEED COUNT`, with DIR an empty directory for the woven classes, on JDK 25.
 * The class path needs this directory's classes, the 26.3 server jar and its libraries, the three mod
 * jars `GROUPS` names for them, and Fabric's sponge-mixin 0.8.7 with ASM. The exit code is 0 only when every
 * subset gives vanilla's text.
 */
public final class ShapeMixinMatrix {
    static final String SHAPES = "net.minecraft.world.phys.shapes.";
    static final String LITHIUM = "net.caffeinemc.mods.lithium.mixin.";
    /** Each target with its pinned Mixins. */
    static final String[][] PINNED = {
        {SHAPES + "Shapes", LITHIUM + "shapes.specialized_shapes.ShapesMixin", LITHIUM + "shapes.shape_merging.ShapesMixin",
                LITHIUM + "shapes.optimized_matching.ShapesMixin", "team.creative.creativecore.mixin.ShapesMixin"},
        {SHAPES + "VoxelShape", LITHIUM + "shapes.specialized_shapes.VoxelShapeMixin",
                LITHIUM + "block.moving_block_shapes.VoxelShapeMixin"},
        {SHAPES + "CubePointRange", LITHIUM + "shapes.precompute_shape_arrays.CubePointRangeMixin"},
        {SHAPES + "CubeVoxelShape", LITHIUM + "shapes.precompute_shape_arrays.CubeVoxelShapeMixin"},
        {"net.minecraft.world.phys.AABB", LITHIUM + "math.fast_util.AABBMixin"},
    };

    static final String FERRITE = "malte0811.ferritecore.mixin.accessors.";
    /** The pinned accessors. `VoxelShape`'s are woven together with its Mixins above. */
    static final String[][] ACCESSORS = {
        {SHAPES + "VoxelShape", FERRITE + "VoxelShapeAccess", "team.creative.creativecore.mixin.VoxelShapeAccessor"},
        {SHAPES + "ArrayVoxelShape", FERRITE + "ArrayVSAccess"},
        {SHAPES + "BitSetDiscreteVoxelShape", FERRITE + "BitSetDVSAccess"},
        {SHAPES + "DiscreteVoxelShape", FERRITE + "DiscreteVSAccess"},
        {SHAPES + "SliceShape", FERRITE + "SliceShapeAccess"},
        {SHAPES + "SubShape", FERRITE + "SubShapeAccess"},
    };

    static Path woven(Path dir, int target, int bits) {
        return dir.resolve(target + "_" + bits);
    }

    public static void main(String[] a) throws Exception {
        if (a[0].equals("--weave")) {
            weave(Path.of(a[1]), a[2], Arrays.copyOfRange(a, 3, a.length));
            return;
        }
        Path dir = Path.of(a[0]);
        Path services = Files.createDirectories(dir.resolve("services/META-INF/services"));
        Files.writeString(services.resolve(IMixinService.class.getName()), Service.class.getName());
        Files.writeString(services.resolve(IMixinServiceBootstrap.class.getName()), Boot.class.getName());
        Files.writeString(services.resolve(IGlobalPropertyService.class.getName()), Props.class.getName());
        int subsets = 1;
        for (int t = 0; t < PINNED.length; t++) {
            int count = 1 << (PINNED[t].length - 1);
            subsets *= count;
            for (int bits = 1; bits < count; bits++) weaveApart(woven(dir, t, bits), PINNED[t][0], chosen(t, bits));
        }
        List<Path> accessors = new ArrayList<>();
        for (int t = 0; t < ACCESSORS.length; t++) {
            List<String> own = List.of(ACCESSORS[t]).subList(1, ACCESSORS[t].length);
            for (int bits = 0; bits < (t == 0 ? 4 : 1); bits++) {
                List<String> mixins = new ArrayList<>(own);
                if (t == 0) mixins.addAll(chosen(1, bits));
                weaveApart(dir.resolve("accessors_" + t + "_" + bits), ACCESSORS[t][0], mixins);
            }
            if (t != 0) accessors.add(dir.resolve("accessors_" + t + "_0"));
        }

        String[] run = {"box", a[1], a[2]};
        String[] cached = {"box", a[1], a[2], "cache"};
        byte[] vanilla = Woven.run(List.of(), run);
        int differ = 0;
        for (int i = 0; i < subsets; i++) {
            List<Path> dirs = new ArrayList<>();
            int rest = i;
            for (int t = 0; t < PINNED.length; t++) {
                int count = 1 << (PINNED[t].length - 1);
                if (rest % count != 0) dirs.add(woven(dir, t, rest % count));
                rest /= count;
            }
            if (!Arrays.equals(Woven.run(dirs, run), vanilla)) {
                differ++;
                System.out.println("differs: " + dirs);
            }
            // The last directory that has a class supplies it: `VoxelShape` with the accessors too.
            dirs.addAll(accessors);
            dirs.add(dir.resolve("accessors_0_" + i / 16 % 4));
            if (!Arrays.equals(Woven.run(dirs, cached), vanilla)) {
                differ++;
                System.out.println("differs, deduplicated: " + dirs);
            }
        }
        long lines = new String(vanilla).lines().count();
        System.out.println(String.join(" ", run) + ": " + lines + " lines, " + subsets + " subsets, each also deduplicated, " + differ + " runs differ from vanilla");
        System.exit(differ == 0 ? 0 : 1);
    }

    static List<String> chosen(int target, int bits) {
        List<String> mixins = new ArrayList<>();
        for (int m = 1; m < PINNED[target].length; m++) if ((bits >> (m - 1) & 1) != 0) mixins.add(PINNED[target][m]);
        return mixins;
    }

    /** Mixin keeps its configs in statics, so each combination gets a process of its own. */
    static void weaveApart(Path out, String target, List<String> mixins) throws Exception {
        List<String> command = new ArrayList<>(List.of(ProcessHandle.current().info().command().orElseThrow(), "-cp",
                out.resolveSibling("services") + File.pathSeparator + System.getProperty("java.class.path"),
                ShapeMixinMatrix.class.getName(), "--weave", out.toString(), target));
        command.addAll(mixins);
        Path log = out.resolveSibling(out.getFileName() + ".log");
        int code = new ProcessBuilder(command).redirectErrorStream(true).redirectOutput(log.toFile()).start().waitFor();
        if (code != 0) throw new IllegalStateException("weaving failed, see " + log);
    }

    // Weaving, in the child process.

    static final Map<String, byte[]> CONFIGS = new ConcurrentHashMap<>();
    static IMixinTransformer transformer;

    static void weave(Path out, String target, String[] mixins) throws Exception {
        Map<String, List<String>> byPackage = new TreeMap<>();
        for (String mixin : mixins) {
            int end = mixin.indexOf(".mixin.") + ".mixin".length();
            byPackage.computeIfAbsent(mixin.substring(0, end), k -> new ArrayList<>()).add('"' + mixin.substring(end + 1) + '"');
        }
        MixinBootstrap.init();
        for (var e : byPackage.entrySet()) {
            // The settings of lithium's own config. CreativeCore's injectors carry their `require`.
            String config = "{\"package\":\"" + e.getKey() + "\",\"required\":true,\"compatibilityLevel\":\"JAVA_25\","
                    + "\"injectors\":{\"defaultRequire\":1},\"overwrites\":{\"conformVisibility\":true},\"mixins\":" + e.getValue() + "}";
            CONFIGS.put(e.getKey() + ".json", config.getBytes());
            Mixins.addConfiguration(e.getKey() + ".json");
        }
        MixinEnvironment.getDefaultEnvironment().setSide(MixinEnvironment.Side.SERVER);
        var phase = MixinEnvironment.class.getDeclaredMethod("gotoPhase", MixinEnvironment.Phase.class);
        phase.setAccessible(true);
        phase.invoke(null, MixinEnvironment.Phase.INIT);
        phase.invoke(null, MixinEnvironment.Phase.DEFAULT);
        byte[] raw = resource(target.replace('.', '/') + ".class");
        byte[] woven = transformer.transformClassBytes(target, target, raw);
        // Mixin writes the Mixin's name on each member it merges, and an accessor becomes an
        // interface of the class: every one has to be there.
        String merged = new String(woven, StandardCharsets.ISO_8859_1).replace('/', '.');
        for (String mixin : mixins) if (!merged.contains(mixin)) throw new IllegalStateException(mixin + " was not applied");
        Path file = out.resolve(target.replace('.', '/') + ".class");
        Files.createDirectories(file.getParent());
        Files.write(file, woven);
    }

    static byte[] resource(String name) {
        byte[] made = CONFIGS.get(name);
        if (made != null) return made;
        try (InputStream in = ShapeMixinMatrix.class.getClassLoader().getResourceAsStream(name)) {
            return in == null ? null : in.readAllBytes();
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    public static final class Boot implements IMixinServiceBootstrap {
        public String getName() { return "shapes"; }
        public String getServiceClassName() { return Service.class.getName(); }
        public void bootstrap() {}
    }

    @SuppressWarnings("unchecked")
    public static final class Props implements IGlobalPropertyService {
        record Key(String name) implements IPropertyKey {}

        final Map<IPropertyKey, Object> values = new ConcurrentHashMap<>();

        public IPropertyKey resolveKey(String name) { return new Key(name); }
        public <T> T getProperty(IPropertyKey k) { return (T) values.get(k); }
        public <T> T getProperty(IPropertyKey k, T d) { return (T) values.getOrDefault(k, d); }
        public String getPropertyString(IPropertyKey k, String d) { return values.getOrDefault(k, d) + ""; }
        public void setProperty(IPropertyKey k, Object v) {
            if (v == null) values.remove(k);
            else values.put(k, v);
        }
    }

    public static final class Service extends MixinServiceAbstract implements IClassProvider, IClassBytecodeProvider {
        public String getName() { return "shapes"; }
        public boolean isValid() { return true; }
        public void offer(IMixinInternal internal) {
            if (internal instanceof IMixinTransformerFactory f) transformer = f.createTransformer();
            super.offer(internal);
        }
        public IClassProvider getClassProvider() { return this; }
        public IClassBytecodeProvider getBytecodeProvider() { return this; }
        public ITransformerProvider getTransformerProvider() { return null; }
        public IClassTracker getClassTracker() { return null; }
        public IMixinAuditTrail getAuditTrail() { return null; }
        public IAdviceProvider getAdviceProvider() { return (level, feature) -> ""; }
        public IFeatureValidator getFeatureValidator() { return IFeatureValidator.ALLOW_ALL; }
        public Collection<String> getPlatformAgents() { return List.of("org.spongepowered.asm.launch.platform.MixinPlatformAgentDefault"); }
        public IContainerHandle getPrimaryContainer() { return new ContainerHandleVirtual("shapes"); }
        protected ILogger createLogger(String name) { return new LoggerAdapterConsole(name); }
        public InputStream getResourceAsStream(String name) {
            byte[] bytes = resource(name);
            return bytes == null ? null : new ByteArrayInputStream(bytes);
        }
        @SuppressWarnings("deprecation") public java.net.URL[] getClassPath() { return new java.net.URL[0]; }
        public Class<?> findClass(String n) throws ClassNotFoundException { return findClass(n, true); }
        public Class<?> findAgentClass(String n, boolean init) throws ClassNotFoundException { return findClass(n, init); }
        public Class<?> findClass(String n, boolean init) throws ClassNotFoundException {
            return Class.forName(n, init, ShapeMixinMatrix.class.getClassLoader());
        }
        public ClassNode getClassNode(String n) throws ClassNotFoundException { return getClassNode(n, true, 0); }
        public ClassNode getClassNode(String n, boolean t) throws ClassNotFoundException { return getClassNode(n, t, 0); }
        public ClassNode getClassNode(String n, boolean t, int flags) throws ClassNotFoundException {
            byte[] bytes = resource(n.replace('.', '/') + ".class");
            if (bytes == null) throw new ClassNotFoundException(n);
            ClassNode node = new ClassNode();
            new ClassReader(bytes).accept(node, flags);
            return node;
        }
    }

    /**
     * The game as one subset wove it: the woven classes come first. The game's, the mods' and the
     * oracle's classes are defined here, unsigned, so a woven one can share the signed jar's package.
     */
    static final class Woven extends ClassLoader {
        static final List<String> OWN = List.of("net.minecraft.", "net.caffeinemc.", "team.creative.", "malte0811.", "ShapeMixinOracle");
        final List<Path> dirs;

        Woven(List<Path> dirs) {
            super(Woven.class.getClassLoader());
            this.dirs = dirs;
        }

        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            if (OWN.stream().noneMatch(name::startsWith)) return super.loadClass(name, resolve);
            synchronized (getClassLoadingLock(name)) {
                Class<?> loaded = findLoadedClass(name);
                if (loaded != null) return loaded;
                String file = name.replace('.', '/') + ".class";
                try {
                    byte[] bytes = null;
                    for (Path dir : dirs) if (Files.exists(dir.resolve(file))) bytes = Files.readAllBytes(dir.resolve(file));
                    if (bytes == null) bytes = resource(file);
                    if (bytes == null) throw new ClassNotFoundException(name);
                    return defineClass(name, bytes, 0, bytes.length);
                } catch (IOException e) {
                    throw new ClassNotFoundException(name, e);
                }
            }
        }

        static byte[] run(List<Path> dirs, String[] args) throws Exception {
            PrintStream before = System.out;
            ByteArrayOutputStream text = new ByteArrayOutputStream();
            System.setOut(new PrintStream(text, true));
            try {
                Class.forName("ShapeMixinOracle", true, new Woven(dirs)).getMethod("main", String[].class).invoke(null, (Object) args);
            } finally {
                System.setOut(before);
            }
            return text.toByteArray();
        }
    }
}

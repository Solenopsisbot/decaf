package decaf.rt.mixin.impl;

import decaf.rt.Refused;
import decaf.rt.sandbox.Boundary;
import decaf.rt.mixin.Weaving;

import java.lang.classfile.ClassFile;
import java.lang.constant.ClassDesc;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.net.URLClassLoader;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicBoolean;

import org.spongepowered.asm.launch.MixinBootstrap;
import org.spongepowered.asm.mixin.FabricUtil;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.Mixins;
import org.spongepowered.asm.mixin.transformer.Config;
import org.spongepowered.asm.service.MixinService;

/**
 * The real SpongePowered Mixin, booted the way Fabric Loader 0.19.3 boots it
 * ({@code FabricMixinBootstrap.init}, then {@code FabricLauncherBase.finishMixinBootstrapping}):
 *
 * <ol>
 *   <li>{@code mixin.service} and {@code mixin.bootstrapService} name Decaf's {@link Service};</li>
 *   <li>{@code MixinBootstrap.init()};</li>
 *   <li>{@code Mixins.addConfiguration} for every selected config, in dependency order, then the
 *       host's MixinExtras config last ({@link Configs});</li>
 *   <li>each config decorated with {@code fabric-modId} and {@code fabric-compat}
 *       ({@link FabricUtil}), as Fabric's {@code MixinConfigDecorator} does;</li>
 *   <li>the environment moved to INIT, then DEFAULT;</li>
 *   <li>{@link #start}: one transformation of a class no config names, which makes Mixin select
 *       and prepare every config now, running plugin {@code onLoad}s before the first mod class
 *       loads, as on Fabric.</li>
 * </ol>
 *
 * <p>Mixin is a JVM-wide singleton, so one {@code MixinWeaver} serves one mod set per JVM.
 */
public final class MixinWeaver implements Weaving {
    private static final AtomicBoolean OPENED = new AtomicBoolean();
    /** The class {@link #start} transforms to trigger selection; no config can name it. */
    private static final String PROBE = "decaf.rt.mixin.impl.SelectProbe";

    private final Configs configs;
    private volatile boolean started;
    /**
     * Why selection failed, or null. A plugin's {@code onLoad} can stop it, for example on a
     * refused host answer. Mixin's state is then unknown, so no class is woven or served
     * unwoven after it.
     */
    private volatile String failure;
    private final List<String> counts = new ArrayList<>();
    private int woven, generated, failed;

    private MixinWeaver(Configs configs) {
        this.configs = configs;
    }

    /** See {@link Weaving#open}. */
    public static Weaving open(ClassLoader loader, Owners owners, String side, String[] rows) throws Exception {
        if (!OPENED.compareAndSet(false, true))
            throw new IllegalStateException("Mixin is already running for another mod set in this JVM");
        var urls = ((URLClassLoader) loader).getURLs();
        Service.loader = (URLClassLoader) loader;
        Service.owners = owners;
        Service.side = side;
        var configs = new Configs(loader, urls, owners, side);
        configs.read(rows);

        System.setProperty("mixin.service", Service.class.getName());
        System.setProperty("mixin.bootstrapService", ServiceBootstrap.class.getName());
        installPropertyService();
        MixinBootstrap.init();

        Map<String, Configs.Selected> byName = new HashMap<>();
        for (var config : configs.selected) {
            Service.configs.put(config.path(), config.document());
            byName.put(config.path(), config);
            Mixins.addConfiguration(config.path());
        }
        for (Config config : Mixins.getConfigs()) {
            var selected = byName.get(config.getName());
            if (selected == null) continue;
            config.getConfig().decorate(FabricUtil.KEY_MOD_ID, selected.modId());
            config.getConfig().decorate(FabricUtil.KEY_COMPATIBILITY, selected.compat());
        }
        Method gotoPhase = MixinEnvironment.class.getDeclaredMethod("gotoPhase", MixinEnvironment.Phase.class);
        gotoPhase.setAccessible(true);
        gotoPhase.invoke(null, MixinEnvironment.Phase.INIT);
        gotoPhase.invoke(null, MixinEnvironment.Phase.DEFAULT);
        if (Service.transformer == null) throw new IllegalStateException("Mixin offered no transformer");
        return new MixinWeaver(configs);
    }

    /**
     * Mixin looks its property service up with {@code ServiceLoader}, and the only
     * registrations on the parent class path are sponge-mixin's own LaunchWrapper and
     * ModLauncher blackboards. Set the field the lookup fills.
     */
    private static void installPropertyService() throws ReflectiveOperationException {
        Method instance = MixinService.class.getDeclaredMethod("getInstance");
        instance.setAccessible(true);
        Field field = MixinService.class.getDeclaredField("propertyService");
        field.setAccessible(true);
        field.set(instance.invoke(null), new Properties());
    }

    @Override
    public void start() {
        byte[] probe = ClassFile.of().build(ClassDesc.of(PROBE), builder -> {});
        int before = Boundary.refusalCount();
        try {
            Service.transformer.transformClassBytes(PROBE, PROBE, probe);
        } catch (Throwable t) {
            failure = describe(t);
            throw t;
        }
        // Mixin catches some failures itself: PluginHandle catches any Throwable while it
        // instantiates a plugin, logs it and runs the config without the plugin. A Decaf
        // refusal there would become a silent guess, so any refusal fails selection.
        String refusal = Boundary.refusalAt(before);
        if (refusal != null) {
            failure = "refused while selecting: " + refusal;
            throw new Refused("Mixin selection: " + refusal);
        }
        started = true;
    }

    @Override
    public String failure() {
        return failure;
    }

    @Override
    public byte[] weave(String name, byte[] bytes) {
        // Classes a plugin's onLoad loads while start() selects: Mixin has prepared no
        // config yet, so real Mixin applies nothing to them either. Its re-entrant call
        // below would answer the same bytes.
        if (failure != null) {
            synchronized (this) {
                counts.add(name);
            }
            throw new Refused("Mixin selection failed before " + name + " loaded: " + failure);
        }
        if (!started) return bytes;
        byte[] out;
        int before = Boundary.refusalCount();
        try {
            out = Service.transformer.transformClassBytes(name, name, bytes);
            // A refusal Mixin swallowed while weaving this class (see start()).
            String refusal = Boundary.refusalAt(before);
            if (refusal != null) throw new IllegalStateException("refused while weaving: " + refusal);
        } catch (Throwable t) {
            synchronized (this) {
                failed++;
                counts.add(name);
            }
            // fabric-loader's Knot: "Mixin transformation of <class> failed".
            throw new Refused("Mixin transformation of " + name + " failed: " + describe(t));
        }
        synchronized (this) {
            if (out != bytes) woven++;
            if (configs.unwoven.contains(name)) counts.add(name);
        }
        return out;
    }

    @Override
    public byte[] generate(String name) {
        if (!started) return null;
        byte[] bytes = Service.transformer.generateClass(MixinEnvironment.getCurrentEnvironment(), name);
        if (bytes != null) {
            synchronized (this) {
                generated++;
            }
        }
        return bytes;
    }

    @Override
    public boolean mixinPackage(String name) {
        for (String prefix : configs.packages) {
            if (name.startsWith(prefix)) return true;
        }
        return false;
    }

    @Override
    public synchronized String[] counts() {
        return counts.toArray(String[]::new);
    }

    @Override
    public synchronized String summary() {
        var out = new StringBuilder();
        out.append("{\"weaver\":\"sponge-mixin ").append(json(MixinBootstrap.VERSION)).append('"');
        out.append(",\"configs\":").append(configs.selected.size());
        out.append(",\"mixins\":").append(configs.woven);
        out.append(",\"left_to_h5a\":").append(configs.excluded);
        out.append(",\"unwoven_targets\":").append(list(configs.unwoven));
        out.append(",\"woven_classes\":").append(woven);
        out.append(",\"generated_classes\":").append(generated);
        out.append(",\"failed_transformations\":").append(failed);
        out.append(",\"log\":").append(list(Log.recent()));
        return out.append('}').toString();
    }

    private static String list(java.util.Collection<String> values) {
        var out = new StringBuilder("[");
        for (String value : values) {
            if (out.length() > 1) out.append(',');
            out.append('"').append(json(value)).append('"');
        }
        return out.append(']').toString();
    }

    private static String json(String text) {
        var out = new StringBuilder();
        for (char c : text.toCharArray()) {
            if (c == '"' || c == '\\') out.append('\\').append(c);
            else if (c < 0x20) out.append(String.format("\\u%04x", (int) c));
            else out.append(c);
        }
        return out.toString();
    }

    /** The exception chain in one line: Mixin wraps the reason in one or two errors. */
    private static String describe(Throwable t) {
        var out = new StringBuilder();
        Set<Throwable> seen = java.util.Collections.newSetFromMap(new java.util.IdentityHashMap<>());
        for (Throwable at = t; at != null && seen.add(at); at = at.getCause()) {
            if (out.length() > 0) out.append(" <- ");
            out.append(at.getClass().getName());
            if (at.getMessage() != null) out.append(": ").append(at.getMessage());
        }
        return out.length() > 2000 ? out.substring(0, 2000) : out.toString();
    }
}

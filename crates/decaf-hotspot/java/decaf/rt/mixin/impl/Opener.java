package decaf.rt.mixin.impl;

import decaf.rt.mixin.Counted;
import decaf.rt.mixin.Weaving;

import java.net.URLClassLoader;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * The entry {@link Weaving#open} calls. It reads and classifies every Mixin config, then
 * either boots the real Mixin now ({@link MixinWeaver}) or, when the mod set gives Mixin
 * nothing to do, answers a {@link DeferredWeaver} that boots it only if something needs it
 * (docs/hotspot/mixin.md, "Skipping the bootstrap").
 *
 * <p>This class holds no Mixin type, so loading it loads no Mixin class. Whether Mixin boots
 * eagerly can be forced with {@code DECAF_MIXIN_BOOTSTRAP=eager}, which the measurements use
 * to compare the two paths in one build; {@code lazy} (the default) skips when it is provably
 * safe.
 */
public final class Opener {
    private static final AtomicBoolean OPENED = new AtomicBoolean();

    private Opener() {}

    /** See {@link Weaving#open}. */
    public static Weaving open(ClassLoader loader, Weaving.Owners owners, String side, String[] rows) throws Exception {
        if (!OPENED.compareAndSet(false, true))
            throw new IllegalStateException("Mixin is already running for another mod set in this JVM");
        // Fail closed: without the counted-call native, a weave that followed a counted
        // placeholder could not be told apart from an exact one.
        Counted.total();
        var urls = ((URLClassLoader) loader).getURLs();
        Reads.loader = (URLClassLoader) loader;
        Reads.owners = owners;
        Reads.side = side;
        var configs = new Configs(loader, urls, owners, side);
        configs.read(rows);

        // Set on both paths: they are what a mod reading these properties sees after Fabric's boot.
        System.setProperty("mixin.service", "decaf.rt.mixin.impl.Service");
        System.setProperty("mixin.bootstrapService", "decaf.rt.mixin.impl.ServiceBootstrap");
        if (configs.deferrable() && !"eager".equals(System.getenv("DECAF_MIXIN_BOOTSTRAP"))) {
            return new DeferredWeaver(configs, side, rows);
        }
        return MixinWeaver.boot(configs, side, rows);
    }
}

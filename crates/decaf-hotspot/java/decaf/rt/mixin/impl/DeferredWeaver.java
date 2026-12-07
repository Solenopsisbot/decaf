package decaf.rt.mixin.impl;

import decaf.rt.Refused;
import decaf.rt.mixin.Weaving;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * The weaver for a mod set that gives Mixin nothing to do: every mixin any config lists targets
 * the game (left to H5a, never offered to Mixin) and no config but the host's MixinExtras one
 * names a plugin or asks Mixin to decide anything ({@link Configs#deferrable}). Booting Mixin
 * for it costs 460-520 classes, about 6 MiB and 165-250 ms, and changes no answer.
 *
 * <p><b>Why skipping is exact.</b> With no mixin to apply, a booted Mixin's transformer hands
 * every class back unchanged (its {@code transformedCount} only moves when a mixin applies, so
 * its late-config rule is unaffected), generates nothing, runs no plugin and keeps no kept
 * targets. This class answers each {@link Weaving} method as that Mixin would: the loads it
 * counts ({@link Configs#unwoven}, {@link Configs#unwovenParents}, a required config's
 * early-load refusal) are Decaf's own bookkeeping, computed here from the same {@link Configs}.
 *
 * <p><b>What boots Mixin.</b> Everything that could tell the difference, as it happens, so the
 * mod sees a Mixin booted exactly as Fabric boots it, before the mod's own call runs:
 * <ul>
 *   <li>the mod loader is asked for a {@code org.spongepowered.} or
 *       {@code com.llamalad7.mixinextras.} class ({@link #loading}): a mod using the Mixin API
 *       (for example {@code Mixins.addConfiguration}, {@code MixinEnvironment}) has to name one
 *       first, and the thread context loader and every other reflection route to the parent
 *       loader are the mod loader or refused;</li>
 *   <li>a class in a selected config's mixin package loads directly: real Mixin refuses it
 *       ({@link #weave});</li>
 *   <li>the loader asks for a class Mixin might generate ({@link #generate}).</li>
 * </ul>
 * Booting runs {@link MixinWeaver#boot} and {@link MixinWeaver#start} on the thread that needed
 * it, with every other thread waiting for it, then every call goes to the {@link MixinWeaver}.
 * Loads counted before are handed over. If the boot fails, the failure is recorded as a
 * failed selection is, and every later weave refuses: Mixin's state is then unknown.
 *
 * <p>Nothing in this class names a Mixin type, so it loads none.
 */
final class DeferredWeaver implements Weaving {
    private final Configs configs;
    private final String side;
    private final String[] rows;
    /** Classes whose every load counts: what a booted weaver with no mixin counts too. */
    private final Set<String> uncertain = ConcurrentHashMap.newKeySet();
    private final List<String> counts = new ArrayList<>();
    private volatile boolean started;

    /** Held for the whole boot: another thread's weave waits for it. */
    private final Object boot = new Object();
    private volatile MixinWeaver real;
    private volatile boolean ready;
    private volatile Thread booting;
    private volatile String failure;

    DeferredWeaver(Configs configs, String side, String[] rows) {
        this.configs = configs;
        this.side = side;
        this.rows = rows;
        uncertain.addAll(configs.unwoven);
        uncertain.addAll(configs.unwovenParents);
    }

    /**
     * The booted weaver once there is one this thread may use. While another thread boots, this
     * one waits for it (the monitor is held for the whole boot), so no thread runs against a
     * half-booted Mixin or sees "not booted" for a boot that is in flight.
     */
    private MixinWeaver real() {
        Thread other = booting;
        if (other != null && other != Thread.currentThread()) {
            synchronized (boot) {
                // The boot finished (or failed) while this thread waited for the monitor.
            }
        }
        return real;
    }

    /**
     * Boot Mixin now, for {@code why}. Idempotent; a failure refuses this and every later
     * weave, as a failed selection does.
     */
    private MixinWeaver bootNow(String why) {
        synchronized (boot) {
            if (real == null && failure == null) {
                booting = Thread.currentThread();
                try {
                    MixinWeaver weaver = MixinWeaver.boot(configs, side, rows);
                    // Hand over what was counted so far; later counts go straight to the weaver.
                    synchronized (this) {
                        weaver.seed(counts, why);
                        real = weaver;
                    }
                    weaver.start();
                    if (weaver.failure() != null) failure = weaver.failure();
                    // Kept targets are empty (nothing was woven) and stay so unless a late
                    // config adds some, which MixinWeaver.reselect tells the loader about.
                } catch (Throwable t) {
                    failure = "booting Mixin late (" + why + "): " + Weaving.describe(t);
                } finally {
                    ready = true;
                    booting = null;
                }
            }
        }
        if (failure != null) throw new Refused("Mixin: " + failure);
        return real;
    }

    @Override
    public void loading(String name) {
        if (!name.startsWith("org.spongepowered.") && !name.startsWith("com.llamalad7.mixinextras.")) return;
        // The boot's own loads (Mixin's service reading a plugin through the mod loader).
        if (booting == Thread.currentThread()) return;
        if (failure != null) {
            // A failed boot leaves Mixin in an unknown state: every later Mixin load is
            // counted and refused, as every weave is, never answered from half a boot.
            count(name);
            throw new Refused("Mixin: " + failure);
        }
        if (!ready) bootNow("a mod class asked for " + name);
    }

    @Override
    public void reachedParent(String how) {
        // The mod holds a loader that is not the mod loader: it can name Mixin classes without
        // asking the mod loader, which is where loading() boots. Boot first, as for a Mixin class.
        if (booting == Thread.currentThread()) return;
        if (failure != null) throw new Refused("Mixin: " + failure);
        if (!ready) bootNow("a mod took a class loader handle: " + how);
    }

    @Override
    public void start() {
        // What MixinWeaver.start counts after selecting: a game library class a left-out mixin
        // targets, which Knot would weave but the parent loader defines here.
        if (real() != null) return; // booted before the loader asked: bootNow started it
        for (String target : configs.unwovenParents) count(target);
        started = true;
    }

    @Override
    public String failure() {
        MixinWeaver r = real();
        return r != null ? r.failure() : failure;
    }

    @Override
    public byte[] weave(String name, byte[] bytes) {
        MixinWeaver r = real();
        if (r != null) return r.weave(name, bytes);
        if (failure != null) {
            count(name);
            throw new Refused("Mixin selection failed before " + name + " loaded: " + failure);
        }
        if (!started) {
            // As MixinWeaver.weave before its selection: a required config's left-out target
            // loaded early is a launch failure on Fabric.
            if (configs.unwovenRequired.contains(name)) {
                count(name);
                throw new Refused(name + " loaded before Mixin selection finished, and a required"
                        + " config targets it: Fabric fails with MixinTargetAlreadyLoadedException");
            }
            return bytes;
        }
        if (mixinPackage(name)) {
            // Real Mixin refuses a direct load of a class in a mixin package (and lets the
            // loads its own plugins make through). Let it.
            return bootNow("a class in a mixin package loaded: " + name).weave(name, bytes);
        }
        return bytes;
    }

    @Override
    public byte[] generate(String name) {
        MixinWeaver r = real();
        if (r != null) return r.generate(name);
        if (!started) return null;
        // Mixin generates only its own synthetic classes (org.spongepowered.asm.synthetic.*),
        // and only for mixins that applied. Nothing applied here; ask real Mixin if the name is its own.
        if (name.startsWith("org.spongepowered.")) return bootNow("generate " + name).generate(name);
        return null;
    }

    @Override
    public boolean mixinPackage(String name) {
        if (configs.packagePrefixes.isEmpty()) return false;
        for (int dot = name.indexOf('.'); dot >= 0; dot = name.indexOf('.', dot + 1)) {
            if (configs.packagePrefixes.contains(name.substring(0, dot))) return true;
        }
        return false;
    }

    @Override
    public void loaded(String name) {
        MixinWeaver r = real();
        if (r != null) r.loaded(name);
        else if (uncertain.contains(name)) count(name);
    }

    private void count(String name) {
        MixinWeaver r;
        synchronized (this) {
            r = real;
            if (r == null) {
                counts.add(name);
                return;
            }
        }
        r.adopt(List.of(name));
    }

    @Override
    public String[] counts() {
        MixinWeaver r = real();
        if (r != null) return r.counts();
        synchronized (this) {
            return counts.toArray(String[]::new);
        }
    }

    @Override
    public Map<String, String> keptTargets() {
        MixinWeaver r = real();
        return r != null ? r.keptTargets() : new HashMap<>();
    }

    /**
     * Without Mixin there is no plugin but MixinExtras' own, which sees every target
     * ({@code excluded == 0} for its config), so a plugin-state class is exact, as
     * {@link MixinWeaver#pluginExact} answers with that one plugin.
     */
    @Override
    public boolean pluginExact(String name) {
        MixinWeaver r = real();
        return r == null || r.pluginExact(name);
    }

    @Override
    public String summary() {
        MixinWeaver r = real();
        if (r != null) return r.summary();
        var out = new StringBuilder();
        out.append("{\"weaver\":\"sponge-mixin ").append(Jsons.json("0.8.7")).append('"');
        out.append(",\"bootstrap\":\"skipped\"");
        out.append(",\"configs\":").append(configs.selected.size());
        List<String> order = new ArrayList<>();
        for (var config : configs.selected) order.add(config.modId());
        out.append(",\"config_order\":").append(Jsons.list(order));
        out.append(",\"mixins\":").append(configs.woven);
        out.append(",\"left_to_h5a\":").append(configs.excluded);
        out.append(",\"unwoven_targets\":").append(Jsons.list(configs.unwoven));
        out.append(",\"unwoven_library_targets\":").append(Jsons.list(configs.unwovenParents));
        out.append(",\"selection_counted\":false");
        out.append(",\"woven_classes\":0,\"generated_classes\":0,\"failed_transformations\":0");
        out.append(",\"log\":[]");
        return out.append('}').toString();
    }
}

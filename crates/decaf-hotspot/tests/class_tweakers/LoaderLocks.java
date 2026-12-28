package decaf.rt;

import decaf.rt.fabric.Entrypoints;
import java.util.concurrent.atomic.AtomicReference;

/**
 * A thread that defines a mod class holds the loader's monitor and asks the bridge for its state.
 * The thread that holds the state looks shims up, so that lookup may not need the monitor.
 */
public final class LoaderLocks {
    private static final String[] NONE = {};

    private static Thread load(String name, ClassLoader loader, AtomicReference<Object> out) {
        Thread thread = new Thread(() -> {
            try {
                out.set(Class.forName(name, false, loader));
            } catch (Throwable e) {
                out.set(e);
            }
        });
        thread.setDaemon(true);
        thread.start();
        return thread;
    }

    private static void blocked(Thread thread) throws Exception {
        for (int i = 0; i < 2000 && thread.getState() != Thread.State.BLOCKED; i++) Thread.sleep(5);
        if (thread.getState() != Thread.State.BLOCKED) throw new AssertionError("ran without the monitor");
    }

    public static void main(String[] args) throws Exception {
        Entrypoints.open(new String[] {args[0]}, "shims/facts.txt", NONE, NONE, NONE, NONE, NONE, "SERVER", NONE, NONE);
        ClassLoader loader = Driver.loader;
        var shim = new AtomicReference<Object>();
        var absent = new AtomicReference<Object>();
        var mod = new AtomicReference<Object>();
        Thread absentLoad, modLoad;
        synchronized (loader) {
            Thread shimLoad = load("net.minecraft.fixture.Steps", loader, shim);
            shimLoad.join(20_000);
            if (!(shim.get() instanceof Class<?> type) || type.getClassLoader() == loader)
                throw new AssertionError("a shim waited for the loader's monitor: " + shim.get());
            // Mixin may have made a class under a parent-first name, and a mod's own class is woven.
            absentLoad = load("net.minecraft.fixture.Absent", loader, absent);
            modLoad = load("fixture.Mod", loader, mod);
            blocked(absentLoad);
            blocked(modLoad);
        }
        absentLoad.join(20_000);
        modLoad.join(20_000);
        if (!(absent.get() instanceof ClassNotFoundException)) throw new AssertionError("absent: " + absent.get());
        if (!(mod.get() instanceof Class<?> type) || type.getClassLoader() != loader)
            throw new AssertionError("mod: " + mod.get());
        System.out.println("loader locks ok");
    }
}

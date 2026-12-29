package decaf.rt.sandbox;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * {@link GameTouch#possible} on its own. The signal never clears, so each case gets a fresh copy of
 * the runtime from a loader of its own. The trace stays off unless a case is about it.
 *
 * <p>No native is registered here. A hook must set the signal before its native is reached, so the
 * link error that follows is part of the check.
 */
public final class GamePossibleProbe {
    private static final Class<?> TEXT = String.class;
    private static int checks;

    private static void same(Object got, Object want, String what) {
        if (!java.util.Objects.equals(got, want)) throw new AssertionError(what + ": got " + got + ", want " + want);
        checks++;
    }

    /** One JVM's worth of runtime: a copy whose signal nothing has set. */
    private static final class Copy implements AutoCloseable {
        final URLClassLoader loader = new URLClassLoader(
                new URL[] {GameTouch.class.getProtectionDomain().getCodeSource().getLocation()},
                ClassLoader.getPlatformClassLoader());

        Object call(String type, String name, Class<?>[] types, Object... args) throws Exception {
            Class<?> owner = Class.forName(type, true, loader);
            if (owner.getClassLoader() != loader) throw new AssertionError("not a copy: " + type);
            Method method = owner.getDeclaredMethod(name, types);
            method.setAccessible(true);
            return method.invoke(null, args);
        }

        Object touch(String name, Class<?>[] types, Object... args) throws Exception {
            return call("decaf.rt.sandbox.GameTouch", name, types, args);
        }

        void loading(String name) throws Exception {
            touch("loading", new Class<?>[] {TEXT}, name);
        }

        void counted(String owner, String name, String desc, int tier) throws Exception {
            touch("counted", new Class<?>[] {TEXT, TEXT, TEXT, int.class}, owner, name, desc, tier);
        }

        void inert(String owner, String name) throws Exception {
            touch("countedInert", new Class<?>[] {TEXT, TEXT}, owner, name);
        }

        boolean possible() throws Exception {
            boolean possible = (boolean) touch("possible", new Class<?>[0]);
            same(touch("cause", new Class<?>[0]) != null, possible, "the cause and the signal agree");
            return possible;
        }

        @Override public void close() throws java.io.IOException {
            loader.close();
        }
    }

    private interface Step {
        void run(Copy copy) throws Exception;
    }

    private static void check(boolean want, String what, Step step) throws Exception {
        try (var copy = new Copy()) {
            same(copy.possible(), false, what + ", before");
            step.run(copy);
            same(copy.possible(), want, what);
        }
    }

    /** The hook's own native is not there. Anything else is a failure of the hook. */
    private static void unlinked(Step step, Copy copy) throws Exception {
        try {
            step.run(copy);
        } catch (InvocationTargetException e) {
            if (e.getCause() instanceof UnsatisfiedLinkError) return;
            throw e;
        }
        throw new AssertionError("a native answered");
    }

    private static void names() throws Exception {
        for (String name : new String[] {"net.minecraft.world.Difficulty", "net/minecraft/Absent",
                "[[Lnet.minecraft.A;", "com.mojang.blaze3d.platform.Window", "net.fabricmc.fabric.api.event.Event",
                "net.fabricmc.loader.impl.game.minecraft.Hooks", "/net/minecraft/A", "net\\minecraft\\A"}) {
            check(true, "load of " + name, copy -> copy.loading(name));
        }
        // What a clean launch asks for, and what no Fabric game supplies.
        for (String name : new String[] {"net.fabricmc.api.ModInitializer", "net.fabricmc.loader.api.FabricLoader",
                "net.fabricmc.loader.impl.FabricLoaderImpl", "com.llamalad7.mixinextras.MixinExtrasBootstrap",
                "net.neoforged.fml.loading.FMLLoader", "net.minecraftx.A", "demo.net.minecraft.A", "demo.Main",
                "java.lang.String", "net.minecraft", "", "[", "[I"}) {
            check(false, "load of '" + name + "'", copy -> copy.loading(name));
        }
        check(false, "a null name", copy -> copy.loading(null));
        Class<?>[] three = {TEXT, Class.class, TEXT};
        check(true, "a by-name call", copy -> copy.touch("named", three, "d", null, "net.minecraft.A"));
        check(true, "a descriptor", copy -> copy.touch("described", three, "d", null, "(I[Lnet/minecraft/A;)V"));
        check(false, "a JDK descriptor", copy -> copy.touch("described", three, "d", null, "(I)Ljava/lang/String;"));
        check(true, "names nobody could read", copy -> copy.touch("unread", new Class<?>[0]));
        Class<?>[] two = {TEXT, TEXT};
        check(true, "text for a library", copy -> copy.touch("mentioned", two, "d", "net.minecraft.A"));
        check(false, "other text", copy -> copy.touch("mentioned", two, "d", "hello"));
    }

    private static void counts() throws Exception {
        String files = "java/nio/file/Files", desc = "(Ljava/nio/file/Path;)Z";
        check(false, "a stat of JDK data", copy -> copy.counted(files, "isHidden", desc, 1));
        check(true, "the same with a mod's operand", copy -> copy.counted(files, "isHidden", desc, 2));
        check(true, "a member that finds providers", copy -> copy.counted(files, "probeContentType", desc, 1));
        check(false, "Math.random", copy -> copy.counted("java/lang/Math", "random", "()D", 0));
        check(false, "a thread's name", copy -> copy.counted("java/lang/Thread", "getName", "()Ljava/lang/String;", 2));
        check(true, "a thread's start", copy -> copy.counted("java/lang/Thread", "start", "()V", 2));
        check(true, "a bundle named by text", copy -> copy.counted("java/util/ResourceBundle", "getBundle",
                "(Ljava/lang/String;)Ljava/util/ResourceBundle;", 0));
        check(true, "a reflective call", copy -> copy.counted("java/lang/reflect/Method", "invoke", "()V", 2));
        String service = "org/spongepowered/asm/service/MixinService";
        check(false, "Mixin's service", copy -> copy.counted(service, "getService",
                "()Lorg/spongepowered/asm/service/IMixinService;", 0));
        check(true, "another Mixin member", copy -> copy.counted(service, "boot", "()V", 0));
        check(true, "a game member without operands", copy -> copy.counted("net/minecraft/A", "a", "()V", 0));

        check(false, "a query of class bytes", copy -> copy.inert("org/spongepowered/asm/service/IClassBytecodeProvider",
                "getClassNode"));
        check(false, "an inert JDK count", copy -> copy.inert("java/lang/Class", "getName"));
        check(false, "an absent loader class", copy -> copy.inert("net/fabricmc/loader/impl/Absent", "<load>"));
        check(true, "an inert game count", copy -> copy.inert("com/mojang/brigadier/tree/CommandNode", "getChild"));
        check(true, "an inert count nobody reviewed", copy -> copy.inert("demo/Folded", "read"));
        check(true, "a member named by text", copy -> copy.touch("member", new Class<?>[] {TEXT}, "net/minecraft/A#b"));
    }

    /** The hooks around the natives, each of which must come first. */
    private static void wiring() throws Exception {
        String boundary = "decaf.rt.sandbox.Boundary";
        Class<?>[] member = {TEXT, TEXT, TEXT};
        check(true, "Boundary.count", copy -> unlinked(at -> at.call(boundary, "count", member, "demo/Lib", "a", "()V"), copy));
        check(false, "Boundary.count of a reviewed member", copy -> unlinked(at -> at.call(boundary, "count",
                new Class<?>[] {TEXT, TEXT, TEXT, int.class}, "java/io/File", "exists", "()Z", 1), copy));
        for (String name : new String[] {"countInert", "countValue"}) {
            check(true, "Boundary." + name, copy -> unlinked(at -> at.call(boundary, name, member, "demo/Lib", "a", "()V"), copy));
        }
        check(true, "Boundary.countedFileInert", copy -> unlinked(at -> at.call(boundary, "countedFileInert",
                new Class<?>[] {TEXT, TEXT, TEXT, Class.class}, "com/mojang/brigadier/A", "a", "()V", void.class), copy));
        check(true, "a refusal", copy -> unlinked(at -> at.call("decaf.rt.Refused", "of", new Class<?>[] {TEXT}, "why"), copy));
        check(true, "a refusal already counted", copy -> unlinked(at -> at.call("decaf.rt.Refused", "alreadyCounted",
                new Class<?>[] {TEXT}, "why"), copy));
        // Linking a class tweaker's counted site is enough. It never runs here.
        check(true, "a tweaked site", copy -> copy.call("decaf.rt.sandbox.Tweaks", "counted",
                new Class<?>[] {MethodHandles.Lookup.class, TEXT, MethodType.class, TEXT, TEXT, TEXT, int.class},
                MethodHandles.lookup(), "a", MethodType.methodType(int.class), "net/minecraft/A", "a", ":I", 0));
    }

    private static void sticky() throws Exception {
        try (var copy = new Copy()) {
            copy.loading("net.minecraft.First");
            Object cause = copy.touch("cause", new Class<?>[0]);
            same(cause, "loader net.minecraft.First", "the cause names its door");
            same(((String[]) copy.touch("rows", new Class<?>[0])).length, 0, "the signal does not turn the trace on");
            copy.touch("start", new Class<?>[] {TEXT}, "a second launch");
            same(copy.possible(), true, "a new trace keeps the signal");
            copy.loading("net.minecraft.Second");
            copy.touch("stop", new Class<?>[0]);
            same(copy.possible(), true, "so does its end");
            same(copy.touch("cause", new Class<?>[0]), cause, "the first cause stays");
        }
        check(true, "a request while the trace is on", copy -> {
            copy.touch("start", new Class<?>[] {TEXT}, "s");
            copy.loading("net.neoforged.bus.api.Event");
            same(copy.possible(), false, "a traced name that is not the game's");
            copy.loading("net.minecraft.A");
        });
    }

    /** No thread may return from a request, or see another's, while the signal is still false. */
    private static void threads() throws Exception {
        for (int round = 0; round < 50; round++) {
            try (var copy = new Copy()) {
                same(copy.possible(), false, "a fresh copy");
                var go = new CountDownLatch(1);
                var late = new AtomicBoolean();
                var workers = new Thread[4];
                for (int i = 0; i < workers.length; i++) {
                    String name = "net.minecraft.T" + i;
                    workers[i] = new Thread(() -> {
                        try {
                            go.await();
                            copy.loading(name);
                            if (!(boolean) copy.touch("possible", new Class<?>[0])) late.set(true);
                        } catch (Exception e) {
                            late.set(true);
                        }
                    });
                    workers[i].start();
                }
                go.countDown();
                for (Thread worker : workers) worker.join();
                same(late.get(), false, "a request returned before the signal was set");
                same(copy.possible(), true, "after the workers");
            }
        }
    }

    private static String[] reasons(Copy copy) throws Exception {
        return (String[]) copy.touch("reasons", new Class<?>[0]);
    }

    /** The door and subject of each reason row. */
    private static java.util.List<String> kept(Copy copy) throws Exception {
        var out = new java.util.ArrayList<String>();
        for (String row : reasons(copy)) {
            String[] columns = row.split("\t", -1);
            if (!columns[0].equals("reason")) continue;
            same(columns.length, 6, "columns of " + row);
            out.add(columns[4] + " " + columns[5]);
        }
        return out;
    }

    private static void refusal(Copy copy, String why) throws Exception {
        unlinked(at -> at.call("decaf.rt.Refused", "of", new Class<?>[] {TEXT}, why), copy);
    }

    private static void distinct() throws Exception {
        Class<?>[] two = {TEXT, TEXT};
        try (var copy = new Copy()) {
            copy.loading("net.minecraft.First");
            copy.loading("net.minecraft.Unrecorded");
            same(reasons(copy).length, 0, "no reasons without the trace");
            copy.touch("start", new Class<?>[] {TEXT}, "s");
            copy.loading("net.minecraft.Second");
            copy.loading("net.minecraft.Second");
            copy.counted("demo/Lib", "a", "()V", 2);
            copy.counted("java/lang/Math", "random", "()D", 0);
            copy.inert("demo/Folded", "read");
            refusal(copy, "net/minecraft/A#b()V: hunter2 /home/u/secret");
            refusal(copy, "cannot read /home/u/hunter2");
            refusal(copy, "/home/u/hunter2#x");
            copy.touch("mentioned", two, "d", "net.minecraft.A password=hunter2");
            copy.touch("unread", new Class<?>[0]);
            same(kept(copy), java.util.List.of("loader net.minecraft.First", "loader net.minecraft.Second",
                    "counted demo/Lib#a()V", "counted demo/Folded#read", "refused net/minecraft/A#b()V",
                    "refused (withheld)", "d (withheld)", "names -"), "each reason once");
            same(String.join("|", reasons(copy)).contains("hunter2"), false, "no message text");
            same(copy.touch("cause", new Class<?>[0]), "loader net.minecraft.First", "the first cause stays");
            copy.touch("stop", new Class<?>[0]);
            copy.loading("net.minecraft.Third");
            same(kept(copy).size(), 8, "nothing after stop");
            same(copy.possible(), true, "still set");
            copy.touch("start", new Class<?>[] {TEXT}, "again");
            same(kept(copy), java.util.List.of("loader net.minecraft.First"), "a new trace keeps the first cause only");
            for (int i = 0; i < 1100; i++) copy.loading("net.minecraft.N" + i);
            same(kept(copy).size(), 1024, "bounded");
            same(reasons(copy)[0], "gap\treasons_dropped\t77", "and says so");
        }
        try (var copy = new Copy()) {
            copy.touch("start", new Class<?>[] {TEXT}, "s");
            var workers = new Thread[4];
            var failed = new AtomicBoolean();
            for (int i = 0; i < workers.length; i++) {
                workers[i] = new Thread(() -> {
                    try {
                        for (int n = 0; n < 100; n++) copy.loading("net.minecraft.R" + n);
                    } catch (Exception e) {
                        failed.set(true);
                    }
                });
                workers[i].start();
            }
            for (Thread worker : workers) worker.join();
            same(failed.get(), false, "workers");
            same(kept(copy).size(), 100, "one row a reason across threads");
        }
    }

    public static void main(String[] args) throws Exception {
        names();
        counts();
        wiring();
        sticky();
        distinct();
        threads();
        System.out.println("game possible probe: " + checks + " checks, passed");
    }
}

package decaf.rt.real.swap;

import java.io.PrintWriter;
import java.io.StringWriter;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;

/**
 * Real game and mod code on host-backed objects, with a Java stand-in for the host.
 *
 * <p>Two stand-ins. The <b>strict</b> one answers only what {@link #answers} lists and counts the
 * rest, as the bridge must. The <b>probe</b> makes values up, so that code runs on and shows
 * everything it touches. A probe's results mean nothing. Its list is the evidence.
 */
final class Trials {
    /** What the code under trial asked, in order of first use. */
    static final Map<String, Integer> asked = new LinkedHashMap<>();
    static final Map<String, Object> answers = new HashMap<>();
    static boolean probe;
    /** Count every method without an answer, instead of running its real body. */
    static boolean boundary;
    static ClassLoader knot;
    static int next = 2;
    private static final Map<String, Object> states = new HashMap<>();
    private static final Map<String, Object> made = new HashMap<>();

    private Trials() {}

    static final class StandIn implements Host {
        private void ask(String what) {
            asked.merge(what, 1, Integer::sum);
        }

        @Override public Object read(Object self, int handle, String field) {
            Object v = answers.getOrDefault(field, COUNT);
            if (v == COUNT && probe) v = invent(field);
            ask("get " + field + (v == COUNT ? " COUNT" : ""));
            return v;
        }

        @Override public boolean write(Object self, int handle, String field, Object value) {
            ask("put " + field + (probe ? "" : " COUNT"));
            return probe;
        }

        @Override public Object call(Object self, int handle, String method, boolean woven, Object[] args) {
            Object v = answers.getOrDefault(method, COUNT);
            ask((woven ? "call (woven) " : "call ") + method + (v == COUNT ? boundary ? " COUNT" : " body" : ""));
            return v != COUNT ? v : boundary ? COUNT : RUN;
        }

        @Override public boolean current(Object self, String field) {
            ask((self == null ? "static " : "left ") + field + (probe ? "" : " COUNT"));
            return probe;
        }
    }

    /** A value of the field's type. Nonsense, for the probe only. */
    static Object invent(String field) {
        String d = field.substring(field.lastIndexOf(':') + 1);
        switch (d) {
            case "Z" -> {
                return false;
            }
            case "B" -> {
                return (byte) 0;
            }
            case "C" -> {
                return ' ';
            }
            case "S" -> {
                return (short) 0;
            }
            case "I" -> {
                return 0;
            }
            case "J" -> {
                return 0L;
            }
            case "F" -> {
                return 0f;
            }
            case "D" -> {
                return 0d;
            }
            case "Ljava/lang/String;" -> {
                return "";
            }
            case "Ljava/util/List;", "Ljava/util/Collection;" -> {
                return List.of();
            }
            case "Ljava/util/Map;" -> {
                return Map.of();
            }
            case "Ljava/util/Set;" -> {
                return java.util.Set.of();
            }
            default -> { }
        }
        if (d.startsWith("[")) return Host.COUNT;
        try {
            Class<?> c = Class.forName(d.substring(1, d.length() - 1).replace('/', '.'), true, knot);
            if (c.getName().equals("net.minecraft.world.level.Level")) c = Class.forName("net.minecraft.server.level.ServerLevel", true, knot);
            if (c.isInterface() || java.lang.reflect.Modifier.isAbstract(c.getModifiers()) || c.isEnum()) return Host.COUNT;
            Class<?> k = c;
            return made.computeIfAbsent(c.getName(), n -> {
                try {
                    return Guard.allocate(k, next++);
                } catch (Throwable e) {
                    return Host.COUNT;
                }
            });
        } catch (ClassNotFoundException | LinkageError e) {
            return Host.COUNT;
        }
    }

    interface Body {
        Object run() throws Throwable;
    }

    static void out(String s) {
        Rig.line("trials.txt", s);
    }

    /** Runs one body and writes down the outcome and all it asked. */
    static String trial(String name, boolean list, Body b) {
        asked.clear();
        Guard.clearReport();
        String end;
        Throwable failure = null;
        try {
            end = "returned " + shown(b.run());
        } catch (Throwable t) {
            failure = t;
            while ((failure instanceof InvocationTargetException || failure instanceof ExceptionInInitializerError
                || failure instanceof java.lang.reflect.UndeclaredThrowableException) && failure.getCause() != null) {
                failure = failure.getCause();
            }
            end = failure instanceof Counted ? "COUNTED " + failure.getMessage() : "threw " + failure;
        }
        out("## " + name + ": " + end + " | asks " + asked.size() + ", counts " + Guard.counts().values().stream().mapToLong(x -> x).sum());
        if (list) asked.forEach((k, v) -> out("   " + v + " " + k));
        if (failure != null) {
            int n = 0;
            for (StackTraceElement e : failure.getStackTrace()) {
                if (e.getClassName().startsWith("decaf.")) continue;
                if (n++ == 6) break;
                out("      at " + e.getClassName() + "." + e.getMethodName() + ":" + e.getLineNumber());
            }
        }
        return end;
    }

    private static String shown(Object o) {
        try {
            String s = String.valueOf(o);
            return s.length() > 160 ? s.substring(0, 160) : s;
        } catch (Throwable t) {
            return "an object whose toString is counted";
        }
    }

    static Class<?> type(String name) throws ClassNotFoundException {
        return Class.forName(name, true, knot);
    }

    static Object field(Object o, Class<?> c, String name) throws ReflectiveOperationException {
        Field f = c.getDeclaredField(name);
        f.setAccessible(true);
        return f.get(o);
    }

    static void run() {
        try {
            for (Class<?> c : Rig.inst.getAllLoadedClasses()) {
                if (c.getName().equals("net.minecraft.server.MinecraftServer")) knot = c.getClassLoader();
            }
            living();
            remember("ENTITY_TYPE");
            remember("BLOCK_ENTITY_TYPE");
            for (String b : new String[] {"AIR", "STONE"}) {
                Object block = type("net.minecraft.world.level.block.Blocks").getField(b).get(null);
                states.put(b, type("net.minecraft.world.level.block.Block").getMethod("defaultBlockState").invoke(block));
            }
            out("uncovered at the stop: " + Guard.stop(new StandIn()));
            Rig.point("stopped");
        } catch (Throwable t) {
            broke(t);
            return;
        }
        part(Trials::block);
        for (String s : new String[] {"END_SERVER_TICK", "START_SERVER_TICK", "END_LEVEL_TICK", "START_LEVEL_TICK"}) {
            part(() -> listeners("ServerTickEvents", s));
        }
        part(() -> listeners("ServerLifecycleEvents", "SERVER_STARTED"));
        part(Trials::entities);
        part(Trials::blockEntities);
    }

    interface Part {
        void run() throws Exception;
    }

    private static void part(Part p) {
        try {
            p.run();
        } catch (Throwable t) {
            broke(t);
        }
        probe = false;
        boundary = false;
        answers.clear();
    }

    private static void broke(Throwable t) {
        StringWriter w = new StringWriter();
        t.printStackTrace(new PrintWriter(w));
        out("the trials broke: " + w);
    }

    /** Which world and state objects exist at the stop, from the JVM's own histogram. */
    static void living() throws Exception {
        Path jcmd = Path.of(System.getProperty("java.home"), "bin", "jcmd");
        // To a file: the JVM writes the histogram while all its threads stand still, this one included.
        Path text = Rig.run.resolve("histogram");
        int rc = new ProcessBuilder(jcmd.toString(), Long.toString(ProcessHandle.current().pid()), "GC.class_histogram")
            .redirectErrorStream(true).redirectOutput(text.toFile()).start().waitFor();
        if (rc != 0) out("no histogram: jcmd ended with " + rc);
        long world = 0;
        long state = 0;
        long stateBytes = 0;
        int kinds = 0;
        List<String> worlds = new ArrayList<>();
        for (String l : java.nio.file.Files.readAllLines(text)) {
            String[] f = l.strip().split("\\s+");
            if (f.length < 4 || !f[0].endsWith(":") || f[0].length() < 2) continue;
            Class<?> c;
            try {
                c = Class.forName(f[3], false, knot);
            } catch (ClassNotFoundException | LinkageError e) {
                continue;
            }
            WorldTable.Type t = null;
            for (Class<?> k = c; k != null && t == null; k = k.getSuperclass()) t = Rig.table.type(k.getName().replace('.', '/'));
            if (t == null || t.markRoot() == null) continue;
            if (t.world()) {
                world += Long.parseLong(f[1]);
                worlds.add(f[3] + " " + f[1]);
            } else {
                kinds++;
                state += Long.parseLong(f[1]);
                stateBytes += Long.parseLong(f[2]);
            }
        }
        java.nio.file.Files.delete(text);
        out("live at the stop: world objects " + world + " " + worlds + ", other marked objects " + state + " of " + kinds
            + " classes, " + stateBytes / (1 << 20) + " MiB");
    }

    /** Registry entries and their names, read before the stop: reading a registry after it is itself a trial. */
    private static final Map<Object, String> names = new java.util.IdentityHashMap<>();
    private static final Map<Object, List<Object>> entries = new java.util.IdentityHashMap<>();

    static List<Object> named(Object registry) {
        return entries.get(registry);
    }

    static void remember(String registry) throws Exception {
        Object r = type("net.minecraft.core.registries.BuiltInRegistries").getField(registry).get(null);
        List<Object> all = new ArrayList<>();
        for (Object t : (Iterable<?>) r) {
            all.add(t);
            names.put(t, r.getClass().getMethod("getKey", Object.class).invoke(r, t).toString());
        }
        entries.put(r, all);
    }

    static Object level() throws Exception {
        return Guard.allocate(type("net.minecraft.server.level.ServerLevel"), next++);
    }

    static void block() throws Exception {
        Object level = level();
        Class<?> pos = type("net.minecraft.core.BlockPos");
        Object zero = pos.getField("ZERO").get(null);
        Method empty = type("net.minecraft.world.level.LevelReader").getMethod("isEmptyBlock", pos);
        String route = "net/minecraft/world/level/Level#getBlockState(Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/level/block/state/BlockState;";
        for (String b : new String[] {null, "AIR", "STONE"}) {
            if (b != null) answers.put(route, states.get(b));
            trial("LevelReader.isEmptyBlock, host has " + b, true, () -> empty.invoke(level, zero));
        }
        answers.clear();
    }

    static List<Object> handlers(String holder, String event) throws Exception {
        Object e = type("net.fabricmc.fabric.api.event.lifecycle.v1." + holder).getField(event).get(null);
        Object[] all = (Object[]) field(e, e.getClass(), "handlers");
        return List.of(all);
    }

    static void listeners(String holder, String event) throws Exception {
        List<Object> all = handlers(holder, event);
        out("");
        out("# " + holder + "." + event + ": " + all.size() + " listeners");
        Object server = event.contains("LEVEL") ? level()
            : Guard.allocate(type("net.minecraft.server.dedicated.DedicatedServer"), next++);
        for (Object h : all) {
            Method m = null;
            for (Class<?> i : h.getClass().getInterfaces()) {
                if (i.getName().startsWith("net.fabricmc.fabric.api.event.lifecycle")) m = i.getMethods()[0];
            }
            if (m == null) continue;
            Method fire = m;
            String who = h.getClass().getName().replaceAll("/0x.*", "");
            for (int way = 0; way < 3; way++) {
                boundary = way == 0;
                probe = way == 2;
                trial(event + " " + who + (way == 0 ? ", strict, methods counted" : way == 1 ? ", strict, bodies run" : ", PROBE"),
                    true, () -> fire.invoke(h, server));
            }
            probe = false;
            boundary = false;
        }
    }

    /** Every entity type of a mod: its real constructor, given a host-backed level. */
    static void entities() throws Exception {
        out("");
        Object registry = type("net.minecraft.core.registries.BuiltInRegistries").getField("ENTITY_TYPE").get(null);
        Class<?> level = type("net.minecraft.world.level.Level");
        Object host = level();
        Map<String, Integer> ends = new TreeMap<>();
        int n = 0;
        for (Object t : named(registry)) {
            Object factory = field(t, type("net.minecraft.world.entity.EntityType"), "factory");
            Object id = names.get(t);
            if (id.toString().startsWith("minecraft:")) continue;
            Method create = null;
            for (Method m : type("net.minecraft.world.entity.EntityType$EntityFactory").getMethods()) if (m.getName().equals("create")) create = m;
            create.setAccessible(true);
            Method make = create;
            boolean list = n++ < 3;
            String end = trial("new " + id + ", strict", list, () -> make.invoke(factory, t, host));
            ends.merge(end.replaceAll(" on a .*", ""), 1, Integer::sum);
            probe = true;
            String after = trial("new " + id + ", PROBE", list, () -> make.invoke(factory, t, host));
            ends.merge("probe: " + after.replaceAll("\\[.*|'.*", ""), 1, Integer::sum);
            probe = false;
        }
        out("# mod entity types " + n + ": " + ends);
    }

    /** Block entities of mods: made without a level, given a host-backed one, then ticked by their own ticker. */
    static void blockEntities() throws Exception {
        out("");
        Class<?> registries = type("net.minecraft.core.registries.BuiltInRegistries");
        Object registry = registries.getField("BLOCK_ENTITY_TYPE").get(null);
        Class<?> beType = type("net.minecraft.world.level.block.entity.BlockEntityType");
        Class<?> state = type("net.minecraft.world.level.block.state.BlockState");
        Class<?> pos = type("net.minecraft.core.BlockPos");
        Object zero = pos.getField("ZERO").get(null);
        Object host = level();
        Map<String, Integer> ends = new TreeMap<>();
        int n = 0;
        for (Object t : named(registry)) {
            Object id = names.get(t);
            if (id.toString().startsWith("minecraft:")) continue;
            n++;
            java.util.Collection<?> blocks = null;
            for (Field f : beType.getDeclaredFields()) {
                if (java.util.Set.class.isAssignableFrom(f.getType())) blocks = (java.util.Collection<?>) field(t, beType, f.getName());
            }
            if (blocks == null || blocks.isEmpty()) continue;
            Object block = blocks.iterator().next();
            Object[] held = new Object[2];
            boolean list = n <= 3;
            String end = trial("new " + id, list, () -> {
                held[0] = type("net.minecraft.world.level.block.Block").getMethod("defaultBlockState").invoke(block);
                return held[1] = beType.getMethod("create", pos, state).invoke(t, zero, held[0]);
            });
            ends.merge("new: " + end.replaceAll(" on a .*|@.*|\\{.*", "").replaceAll("returned .*", "returned"), 1, Integer::sum);
            if (held[1] == null || !type("net.minecraft.world.level.block.EntityBlock").isInstance(block)) continue;
            Method getTicker = type("net.minecraft.world.level.block.EntityBlock").getMethod("getTicker",
                type("net.minecraft.world.level.Level"), state, beType);
            Method tick = type("net.minecraft.world.level.block.entity.BlockEntityTicker").getMethods()[0];
            for (int way = 0; way < 2; way++) {
                probe = way == 1;
                String did = trial("tick " + id + (probe ? ", PROBE" : ", strict"), true, () -> {
                    type("net.minecraft.world.level.block.entity.BlockEntity").getMethod("setLevel", type("net.minecraft.world.level.Level"))
                        .invoke(held[1], host);
                    Object ticker = getTicker.invoke(block, host, held[0], t);
                    if (ticker == null) return "no ticker";
                    tick.invoke(ticker, host, zero, held[0], held[1]);
                    return "ticked";
                });
                ends.merge((probe ? "probe tick: " : "tick: ") + did.replaceAll(" on a .*|\\[.*|'.*", ""), 1, Integer::sum);
            }
            probe = false;
        }
        out("# mod block entity types " + n);
        ends.forEach((k, v) -> out("   " + v + " " + k));
    }
}

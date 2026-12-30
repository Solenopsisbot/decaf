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
 * <p>Two stand-ins. The <b>strict</b> one answers what the Rust bridge has an answer for today
 * ({@link #routed}), lets other methods run their real body and counts every field, as the bridge
 * must. The <b>probe</b> makes values up, so that code runs on and shows everything it touches. A
 * probe's results mean nothing. Its list is the evidence. All strict trials of the listeners come
 * before the first probe, because a listener that was cut short leaves its mod in a state no real
 * server has.
 */
final class Trials {
    /** What the code under trial asked, in order of first use. */
    static final Map<String, Integer> asked = new LinkedHashMap<>();
    static final Map<String, Object> answers = new HashMap<>();
    static boolean probe;
    static ClassLoader knot;
    static int next = 2;
    private static final Map<String, Object> states = new HashMap<>();
    private static final Map<String, Object> made = new HashMap<>();
    /** Handles of objects mods built and the host took over: the JVM keeps every field of them. */
    private static final java.util.Set<Integer> adopted = new java.util.HashSet<>();
    /** The host answers a level's next entity id itself. The bridge has no such route today. */
    private static boolean givesIds;
    private static int ids = 1 << 30;
    private static final Map<String, Integer> vouched = new TreeMap<>();
    private static final java.util.Set<String> owed = new java.util.TreeSet<>();

    /** What a host does when a mod hands it an object to keep. */
    private static void adopt(Object o) {
        Guard.adopt(o, next);
        adopted.add(next++);
    }

    private Trials() {}

    static final class StandIn implements Host {
        private void ask(String what) {
            asked.merge(what, 1, Integer::sum);
        }

        @Override public Object read(Object self, int handle, String field) {
            Object v = answers.getOrDefault(field, COUNT);
            if (v == COUNT && adopted.contains(handle)) v = KEEP;
            if (v == COUNT) v = fact(self, field);
            if (v == COUNT && probe) v = invent(field);
            ask("get " + field + (v == COUNT ? " COUNT" : ""));
            return v;
        }

        @Override public boolean write(Object self, int handle, String field, Object value) {
            boolean mine = adopted.contains(handle);
            ask("put " + field + (mine ? " KEPT" : probe ? "" : " COUNT"));
            return mine || probe;
        }

        @Override public Object call(Object self, int handle, String method, boolean woven, Object[] args) {
            Object v = answers.getOrDefault(method, RUN);
            if (v == RUN) v = routed(self, method.substring(method.indexOf('#') + 1, method.indexOf(')') + 1));
            ask((woven ? "call (woven) " : "call ") + method + (v == RUN ? " body" : " ROUTED"));
            return v;
        }

        /** Not true of any host yet: it is written down, so that a trace shows what is owed. */
        @Override public boolean weaves(String method) {
            if (!method.endsWith("#<init>") && !(givesIds && method.contains("#getNextEntityId()"))) return false;
            if (owed.add(method)) out("owed: what Mixins do in " + method);
            return true;
        }

        @Override public boolean borrows(Object self, String member, Object given) {
            return member.contains("#getBlockState(");
        }

        /** The real store is the only one there is, so a change to it is no copy's change. */
        @Override public boolean fixed(Object answer) {
            return answer == savedData;
        }

        @Override public boolean current(Object self, String field) {
            boolean leased = field.startsWith("net/minecraft/server/level/ServerLevel#ENTITY_COUNTER:");
            // With ids: what was left from before the stop is taken as true and written down, to see what comes after it.
            if (givesIds) vouched.merge((self == null ? "static " : self.getClass().getName() + " ") + field, 1, Integer::sum);
            ask((self == null ? "static " : "left ") + field + (leased ? " LEASED" : givesIds ? " VOUCHED" : probe ? "" : " COUNT"));
            return probe || leased || givesIds;
        }
    }

    private static Object server;
    private static Object players;
    private static final List<Object> levels = new ArrayList<>();
    private static final List<Object> dimensions = new ArrayList<>();
    private static Object player;
    /** Real saved data on a folder of its own, for the trials that ask what it would give. */
    static Object savedData;
    static final java.util.UUID WHO = new java.util.UUID(7, 7);

    /** The world the strict stand-in has: one server, three levels and one player. Made after the stop. */
    static void world() throws Exception {
        server = Guard.allocate(type("net.minecraft.server.dedicated.DedicatedServer"), next++);
        players = Guard.allocate(type("net.minecraft.server.dedicated.DedicatedPlayerList"), next++);
        player = Guard.allocate(type("net.minecraft.server.level.ServerPlayer"), next++);
        for (int i = 0; i < dimensions.size(); i++) levels.add(level());
    }

    /**
     * The members {@code facade_answer} in the bridge has an answer for (events.rs), by name and
     * parameters. Its answers are Decaf's own objects. Here the same facts come as host-backed
     * objects of the real classes, which is what the bridge has to hand out instead.
     */
    private static Object routed(Object self, String member) {
        if (self == server) {
            return switch (member) {
                case "getTickCount()", "getPlayerCount()" -> 1;
                case "getMaxPlayers()" -> 20;
                case "isDedicatedServer()", "isRunning()", "isSameThread()" -> true;
                case "isSingleplayer()" -> false;
                case "getServerVersion()" -> Rig.table.version;
                case "getPlayerList()" -> players;
                case "overworld()" -> levels.get(0);
                case "getAllLevels()" -> List.copyOf(levels);
                case "getDataStorage()" -> savedData == null ? Host.RUN : savedData;
                default -> Host.RUN;
            };
        }
        if (self == players) {
            return switch (member) {
                case "getPlayers()" -> List.of(player);
                case "getPlayerCount()" -> 1;
                case "getMaxPlayers()" -> 20;
                case "getServer()" -> server;
                default -> Host.RUN;
            };
        }
        int at = levelAt(self);
        if (at >= 0) {
            return switch (member) {
                case "getServer()" -> server;
                case "getGameTime()", "getDayTime()" -> 1L;
                case "isClientSide()" -> false;
                case "getNextEntityId()" -> givesIds ? ids++ : Host.RUN;
                case "dimension()" -> dimensions.get(at);
                case "players()" -> at == 0 ? List.of(player) : List.of();
                case "getDataStorage()" -> savedData == null ? Host.RUN : savedData;
                default -> Host.RUN;
            };
        }
        if (self == player) {
            return switch (member) {
                case "getUUID()" -> WHO;
                case "getStringUUID()" -> WHO.toString();
                case "getScoreboardName()", "getPlainTextName()" -> "Trial";
                case "isAlive()" -> true;
                case "level()" -> levels.get(0);
                case "getServer()" -> server;
                case "getX()", "getY()", "getZ()" -> 0d;
                default -> Host.RUN;
            };
        }
        return Host.RUN;
    }

    /** Which level it is, by identity: a host must never call a method of an object it answers for. */
    private static int levelAt(Object o) {
        for (int i = 0; i < levels.size(); i++) if (levels.get(i) == o) return i;
        return -1;
    }

    /** Fields whose getter {@link #routed} answers: the same fact under another name. */
    private static Object fact(Object self, String field) {
        String name = field.substring(field.indexOf('#') + 1, field.indexOf(':'));
        int at = levelAt(self);
        if (self == server && name.equals("tickCount")) return 1;
        if (self == server && name.equals("playerList")) return players;
        if (self == players && name.equals("server")) return server;
        if (at >= 0) {
            switch (name) {
                case "server" -> {
                    return server;
                }
                case "isClientSide" -> {
                    return false;
                }
                case "dimension" -> {
                    return dimensions.get(at);
                }
                case "players" -> {
                    return at == 0 ? List.of(player) : List.of();
                }
                default -> { }
            }
        }
        return self == player && name.equals("uuid") ? WHO : Host.COUNT;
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
            for (String d : new String[] {"OVERWORLD", "NETHER", "END"}) {
                dimensions.add(type("net.minecraft.world.level.Level").getField(d).get(null));
            }
            for (String b : new String[] {"AIR", "STONE"}) {
                Object block = type("net.minecraft.world.level.block.Blocks").getField(b).get(null);
                states.put(b, type("net.minecraft.world.level.block.Block").getMethod("defaultBlockState").invoke(block));
            }
            homes();
            // The real start loads the data packs before its stop, and that initializes this class.
            type("net.minecraft.world.item.crafting.RecipeManager");
            // The host lends this JVM a block of entity ids that it will not use itself.
            ((java.util.concurrent.atomic.AtomicInteger) field(null, type("net.minecraft.server.level.ServerLevel"), "ENTITY_COUNTER"))
                .set(1 << 30);
            for (String s : new String[] {"END_SERVER_TICK", "START_SERVER_TICK", "END_LEVEL_TICK", "START_LEVEL_TICK"}) {
                find("ServerTickEvents", s);
            }
            find("ServerLifecycleEvents", "SERVER_STARTED");
            // Trials of one listener go first, so that no other mod's half-run listener comes before them.
            String first = System.getProperty("realswap.first", "-");
            listeners.sort(java.util.Comparator.comparing(l -> !l.name.contains(first)));
            out("uncovered at the stop: " + Guard.stop(new StandIn()));
            Rig.point("stopped");
            world();
        } catch (Throwable t) {
            broke(t);
            return;
        }
        part(() -> listen("strict"));
        part(Trials::show);
        part(Trials::woven);
        part(() -> {
            savedData = storage();
            listen("strict, with real saved data");
        });
        savedData = null;
        part(Trials::block);
        part(Trials::entities);
        part(Trials::blockEntities);
        part(() -> {
            probe = true;
            listen("PROBE");
        });
    }

    /** A saved-data store of the real class with a folder of its own, made after the stop, so its fields are its own. */
    static Object storage() throws Exception {
        Object[] held = new Object[1];
        trial("new SavedDataStorage", true, () -> {
            Class<?> access = type("net.minecraft.core.RegistryAccess");
            Class<?> registry = type("net.minecraft.core.Registry");
            Object all = access.getMethod("fromRegistryOfRegistries", registry).invoke(null,
                type("net.minecraft.core.registries.BuiltInRegistries").getField("REGISTRY").get(null));
            Object fixer = type("net.minecraft.util.datafix.DataFixers").getMethod("getDataFixer").invoke(null);
            Path folder = java.nio.file.Files.createDirectories(Rig.run.resolve("tmp/data"));
            return held[0] = type("net.minecraft.world.level.storage.SavedDataStorage").getConstructor(Path.class,
                type("com.mojang.datafixers.DataFixer"), type("net.minecraft.core.HolderLookup$Provider"))
                .newInstance(folder, fixer, all);
        });
        return held[0];
    }

    /** World methods and constructors that are not the game's own code in this launch. */
    static void woven() {
        for (String m : new java.util.TreeSet<>(Rewriter.woven())) Rig.line("woven.txt", m);
        for (String c : new java.util.TreeSet<>(Rewriter.wovenConstructors())) Rig.line("woven.txt", c + "#<init>");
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

    record Listener(String event, String name, Object it, Method fire) {}

    private static final List<Listener> listeners = new ArrayList<>();

    /** The listeners of one event, each with the interface method of that event. */
    static void find(String holder, String event) throws Exception {
        Object e = type("net.fabricmc.fabric.api.event.lifecycle.v1." + holder).getField(event).get(null);
        Object[] all = (Object[]) field(e, e.getClass(), "handlers");
        Method fire = null;
        for (Method m : all.getClass().getComponentType().getMethods()) {
            if (java.lang.reflect.Modifier.isAbstract(m.getModifiers())) fire = m;
        }
        for (Object h : all) listeners.add(new Listener(event, h.getClass().getName().replaceAll("/0x.*", ""), h, fire));
        out("# " + holder + "." + event + ": " + all.length + " listeners");
    }

    /** What a listener left behind: {@code realswap.show=class#static field#field} of a mod. */
    static void show() throws Exception {
        String what = System.getProperty("realswap.show");
        if (what == null) return;
        String[] p = what.split("#");
        out("left behind: " + what + " = " + field(field(null, type(p[0]), p[1]), type(p[0]), p[2]) + ", the player is " + WHO);
    }

    static void listen(String way) {
        out("");
        Map<String, Integer> ends = new TreeMap<>();
        for (Listener l : listeners) {
            Object on = l.event.contains("LEVEL") ? levels.get(0) : server;
            String end = trial(l.event + " " + l.name + ", " + way, true, () -> l.fire.invoke(l.it, on));
            boolean back = end.startsWith("returned");
            boolean counted = !Guard.counts().isEmpty();
            ends.merge(l.event + ": " + (counted ? back ? "counted, and the mod caught it" : "counted"
                : !back ? "threw" : asked.isEmpty() ? "returned, asked nothing" : "returned, every ask answered"), 1, Integer::sum);
        }
        ends.forEach((k, v) -> out("# " + way + " " + k + ": " + v));
    }

    /** Every entity type of a mod: its real constructor, given a host-backed level. */
    static void entities() throws Exception {
        out("");
        Object registry = type("net.minecraft.core.registries.BuiltInRegistries").getField("ENTITY_TYPE").get(null);
        Class<?> level = type("net.minecraft.world.level.Level");
        Object host = levels.get(0);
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
            // One more route, the next id: the constructor runs, the host takes the object over, and
            // its own tick runs on the fields it has and a level that asks the host.
            givesIds = true;
            Object[] held = new Object[1];
            String built = trial("new " + id + ", with ids", list, () -> held[0] = make.invoke(factory, t, host));
            ends.merge("with ids: " + kind(built), 1, Integer::sum);
            if (built.startsWith("returned") && held[0] != null) {
                Method tick = type("net.minecraft.world.entity.Entity").getMethod("tick");
                String did = trial("tick " + id + ", adopted", true, () -> {
                    adopt(held[0]);
                    tick.invoke(held[0]);
                    return "ticked";
                });
                ends.merge("tick: " + kind(did), 1, Integer::sum);
            }
            givesIds = false;
        }
        out("# mod entity types " + n);
        vouched.forEach((k, v) -> out("owed: vouched for " + v + " times: " + k));
        ends.forEach((k, v) -> out("   " + v + " " + k));
    }

    private static String kind(String end) {
        return end.replaceAll(" on a .*|@.*|\\{.*|\\[.*|'.*", "").replaceAll("returned .*", "returned");
    }

    /** A block that can hold each block entity type of a mod, and its default state, found before the stop. */
    private static final Map<Object, Object> homes = new java.util.IdentityHashMap<>();
    private static final Map<Object, Object> blocks = new java.util.IdentityHashMap<>();

    static void homes() throws Exception {
        Class<?> registries = type("net.minecraft.core.registries.BuiltInRegistries");
        Class<?> state = type("net.minecraft.world.level.block.state.BlockState");
        Method valid = type("net.minecraft.world.level.block.entity.BlockEntityType").getMethod("isValid", state);
        Method first = type("net.minecraft.world.level.block.Block").getMethod("defaultBlockState");
        List<Object> types = named(registries.getField("BLOCK_ENTITY_TYPE").get(null));
        for (Object b : (Iterable<?>) registries.getField("BLOCK").get(null)) {
            if (!type("net.minecraft.world.level.block.EntityBlock").isInstance(b)) continue;
            Object s = first.invoke(b);
            for (Object t : types) {
                if (names.get(t).startsWith("minecraft:") || homes.containsKey(t) || !(boolean) valid.invoke(t, s)) continue;
                homes.put(t, s);
                blocks.put(t, b);
            }
        }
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
        Object host = levels.get(0);
        Map<String, Integer> ends = new TreeMap<>();
        int n = 0;
        for (Object t : named(registry)) {
            Object id = names.get(t);
            if (id.toString().startsWith("minecraft:")) continue;
            n++;
            Object home = homes.get(t);
            if (home == null) continue;
            Object[] held = new Object[2];
            boolean list = n <= 3;
            String end = trial("new " + id, list, () -> {
                held[0] = home;
                return held[1] = beType.getMethod("create", pos, state).invoke(t, zero, held[0]);
            });
            ends.merge("new: " + end.replaceAll(" on a .*|@.*|\\{.*", "").replaceAll("returned .*", "returned"), 1, Integer::sum);
            Object block = blocks.get(t);
            if (held[1] == null) continue;
            Method getTicker = type("net.minecraft.world.level.block.EntityBlock").getMethod("getTicker",
                type("net.minecraft.world.level.Level"), state, beType);
            Method tick = null;
            for (Method m : type("net.minecraft.world.level.block.entity.BlockEntityTicker").getMethods()) {
                if (java.lang.reflect.Modifier.isAbstract(m.getModifiers())) tick = m;
            }
            Method fire = tick;
            for (int way = 0; way < 2; way++) {
                boolean taken = way == 1;
                String did = trial("tick " + id + (taken ? ", adopted" : ", strict"), true, () -> {
                    if (taken) {
                        held[1] = beType.getMethod("create", pos, state).invoke(t, zero, held[0]);
                        adopt(held[1]);
                    }
                    type("net.minecraft.world.level.block.entity.BlockEntity").getMethod("setLevel", type("net.minecraft.world.level.Level"))
                        .invoke(held[1], host);
                    Object ticker = getTicker.invoke(block, host, held[0], t);
                    if (ticker == null) return "no ticker";
                    fire.invoke(ticker, host, zero, held[0], held[1]);
                    return "ticked";
                });
                ends.merge((taken ? "adopted tick: " : "tick: ") + did.replaceAll(" on a .*|\\[.*|'.*", ""), 1, Integer::sum);
            }
        }
        out("# mod block entity types " + n + ", with a block " + homes.size());
        ends.forEach((k, v) -> out("   " + v + " " + k));
    }
}

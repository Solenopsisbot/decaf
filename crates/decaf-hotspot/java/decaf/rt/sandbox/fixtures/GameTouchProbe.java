package decaf.rt.sandbox;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;

/**
 * {@link GameTouch} on its own: the switch, stickiness, stages, kinds, sources, bounds and threads.
 * No class it names exists, so a recorder or reader that loaded one would fail here.
 */
public final class GameTouchProbe {
    private static int checks;

    private static void same(Object got, Object want, String what) {
        if (!want.equals(got)) throw new AssertionError(what + ": got " + got + ", want " + want);
        checks++;
    }

    /** The columns of every row that starts with {@code type}. */
    private static List<String[]> rows(String type) {
        var out = new ArrayList<String[]>();
        for (String row : GameTouch.rows()) {
            String[] columns = row.split("\t", -1);
            if (columns[0].equals(type)) out.add(columns);
        }
        return out;
    }

    /** The one touch row of {@code name}. */
    private static String[] touch(String name) {
        String[] found = null;
        for (String[] row : rows("touch")) {
            same(row.length, 10, "columns of " + String.join("|", row));
            if (!row[3].equals(name)) continue;
            if (found != null) throw new AssertionError("two rows for " + name);
            found = row;
        }
        if (found == null) throw new AssertionError("no row for " + name);
        return found;
    }

    private static void offByDefault() {
        GameTouch.loading("net.minecraft.Off");
        GameTouch.stage("ignored");
        GameTouch.enter("define", "demo.Off");
        GameTouch.exit();
        GameTouch.stop();
        same(GameTouch.rows().length, 0, "rows before any start");
    }

    private static void stickyAcrossStages() {
        GameTouch.start("before open");
        GameTouch.loading("net.minecraft.world.Difficulty");
        GameTouch.stage("slot 0");
        GameTouch.stage("slot 0");
        GameTouch.loading("net.minecraft.world.Difficulty");
        GameTouch.named("java/lang/Class#forName", GameTouchProbe.class, "[Lnet.minecraft.world.Difficulty;");
        GameTouch.loading("net.minecraft.Late");
        same(rows("stage").size(), 2, "a repeated label is one stage");
        String[] first = touch("net/minecraft/world/Difficulty");
        same(first[1], "000001", "sequence");
        same(first[5], "before open", "the first stage stays");
        same(first[6], "loader", "the first door stays");
        same(touch("net/minecraft/Late")[5], "slot 0", "a later name has the later stage");
        same(rows("window").getFirst()[1], "open", "window");
        GameTouch.stop();
        GameTouch.loading("net.minecraft.AfterStop");
        GameTouch.stage("after stop");
        same(rows("touch").size(), 2, "nothing after stop");
        same(rows("stage").size(), 2, "no stage after stop");
        same(rows("window").getFirst()[1], "closed", "window");
        same(List.of(GameTouch.rows()), List.of(GameTouch.rows()), "reading changes nothing");
        GameTouch.start("again");
        same(rows("touch").size(), 0, "a new start forgets the last launch");
    }

    private static void kinds() {
        GameTouch.start("kinds");
        String[][] cases = {
            {"net.minecraft.server.Main", "minecraft"},
            {"com.mojang.blaze3d.platform.Window", "mojang"},
            {"net.fabricmc.fabric.api.event.Event", "fabric_api"},
            {"net.fabricmc.loader.api.FabricLoader", "fabric_loader"},
            {"net.fabricmc.api.ModInitializer", "fabric_loader"},
            {"net.neoforged.bus.api.Event", "other"},
            {"com.llamalad7.mixinextras.MixinExtrasBootstrap", "other"},
        };
        for (String[] each : cases) {
            GameTouch.loading(each[0]);
            same(touch(each[0].replace('.', '/'))[2], each[1], each[0]);
        }
        for (String name : List.of("net.minecraftx.A", "java.lang.String", "demo.net.minecraft.A", "", "[", "[L", "[I",
                "net.minecraft", "com.llamalad7.mixinextras.sugar.Local")) {
            GameTouch.loading(name);
        }
        GameTouch.loading(null);
        GameTouch.described("d", null, null);
        same(rows("touch").size(), cases.length, "other names are not candidates");
    }

    private static void sources() {
        GameTouch.start("sources");
        GameTouch.described("java/lang/invoke/MethodType#fromMethodDescriptorString", GameTouchProbe.class,
                "(ILnet/minecraft/A;[[Lcom/mojang/B;Ljava/lang/String;)Lnet/minecraft/C;");
        same(rows("touch").size(), 3, "every class of a descriptor");
        same(touch("net/minecraft/A")[8], "decaf.rt.sandbox.GameTouchProbe", "caller");
        same(touch("com/mojang/B")[9], "-", "within nothing");
        PluginCalls.enter("demo.Plugin");
        GameTouch.enter("define", "demo.Child");
        GameTouch.loading("net.minecraft.Super");
        GameTouch.exit();
        GameTouch.loading("net.minecraft.InPlugin");
        PluginCalls.exit();
        GameTouch.loading("net.minecraft.Outside");
        same(touch("net/minecraft/Super")[9], "define demo.Child < plugin demo.Plugin", "nested");
        same(touch("net/minecraft/Super")[8], "-", "the loader does not know a caller");
        same(touch("net/minecraft/InPlugin")[9], "plugin demo.Plugin", "plugin");
        same(touch("net/minecraft/Outside")[9], "-", "both ended");
        // Frames stay paired when the recording stops or starts inside one.
        GameTouch.enter("define", "demo.Open");
        GameTouch.stop();
        GameTouch.enter("define", "demo.Nested");
        GameTouch.exit();
        GameTouch.exit();
        GameTouch.exit();
        GameTouch.start("sources again");
        GameTouch.loading("net.minecraft.Clean");
        same(touch("net/minecraft/Clean")[9], "-", "no frame is left");
    }

    private static void bounds() {
        GameTouch.start("a\tb\n\ud800");
        same(rows("stage").getFirst()[2], "a?b??", "a label cannot end a column");
        for (int i = 0; i < GameTouch.NAMES + 3; i++) GameTouch.loading("net.minecraft.N" + i);
        GameTouch.loading("net.fabricmc.fabric.Kept");
        same(rows("touch").size(), GameTouch.NAMES + 1, "each kind has its own limit");
        same(String.join(" ", rows("gap").getFirst()), "gap names_dropped minecraft 3", "dropped names");
        same(touch("net/minecraft/N0")[1], "000001", "the first is never dropped");
        GameTouch.start("s");
        GameTouch.loading("net.minecraft." + "x".repeat(4 * GameTouch.TEXT));
        same(rows("touch").getFirst()[3].length(), GameTouch.TEXT, "a long name is cut");
        GameTouch.unread();
        same(String.join(" ", rows("gap").getFirst()), "gap arguments_unread 1", "unread arguments");
        for (int i = 1; i < GameTouch.STAGES + 2; i++) GameTouch.stage("s" + i);
        GameTouch.loading("net.minecraft.Overflow");
        same(rows("stage").size(), GameTouch.STAGES, "stages kept");
        same(touch("net/minecraft/Overflow")[5], "(more than " + GameTouch.STAGES + " stages)", "overflow stage");
    }

    private static void outcomes() {
        GameTouch.start("before open");
        // An earlier signal leaves its cause here.
        int reasons = GameTouch.reasons().length;
        GameTouch.outcome("asked", GameTouchProbe.class, "found");
        GameTouch.outcome("asked", GameTouchProbe.class, "found");
        GameTouch.outcome("asked", null, "missing");
        GameTouch.stage("slot 0");
        Runnable hidden = () -> {};
        GameTouch.outcome("asked", hidden.getClass(), "found");
        String[] rows = GameTouch.outcomes();
        same(rows.length, 3, "one row for each stage, class and outcome");
        same(rows[0], "outcome\tbefore open\tasked\t" + GameTouchProbe.class.getName() + "\tfound\t2", "counted");
        same(rows[1], "outcome\tbefore open\tasked\t-\tmissing\t1", "no class");
        same(rows[2].startsWith("outcome\tslot 0\tasked\t" + GameTouchProbe.class.getName() + "$$Lambda"), true,
                "a hidden class");
        same(rows[2].contains("/"), false, "no address in a hidden class's name");
        same(GameTouch.reasons().length, reasons, "an outcome is no reason");
        for (int i = 0; i < GameTouch.OUTCOMES; i++) GameTouch.outcome("n" + i, null, "x");
        same(GameTouch.outcomes()[0], "gap\toutcomes_dropped\t3", "outcomes are bounded");
        GameTouch.stop();
        GameTouch.outcome("late", null, "x");
        same(GameTouch.outcomes().length, GameTouch.OUTCOMES + 1, "nothing after stop");
    }

    private static void threads() throws InterruptedException {
        GameTouch.start("threads");
        var go = new CountDownLatch(1);
        var workers = new ArrayList<Thread>();
        for (int i = 0; i < 8; i++) {
            Thread worker = new Thread(() -> {
                try {
                    go.await();
                } catch (InterruptedException e) {
                    return;
                }
                for (int name = 0; name < 200; name++) GameTouch.loading("net.minecraft.T" + name);
            }, "worker " + i);
            worker.start();
            workers.add(worker);
        }
        go.countDown();
        for (Thread worker : workers) worker.join();
        var touches = rows("touch");
        same(touches.size(), 200, "one row for each name");
        for (int i = 0; i < touches.size(); i++) {
            same(Integer.parseInt(touches.get(i)[1]), i + 1, "rows are in sequence");
            same(touches.get(i)[7].startsWith("worker "), true, "thread");
        }
    }

    public static void main(String[] args) throws Exception {
        offByDefault();
        outcomes();
        stickyAcrossStages();
        kinds();
        sources();
        bounds();
        threads();
        GameTouch.stop();
        System.out.println("game touch probe: " + checks + " checks, passed");
    }
}

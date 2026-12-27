package decaf.rt;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.function.Supplier;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.block.state.BlockState;

/**
 * {@code MiningSpeeds} on the pinned shims: fixture overrides, then, given its jar, Advanced
 * Netherite's own classes. Arguments: the shims' facts file and optionally that jar.
 */
public class MiningSpeedsCheck {
    /** What a mod registers after its items. */
    static Supplier<Float> config;

    static class Pickaxe extends Item {
        Pickaxe() { super((Item.Properties) null); }

        @Override public float getDestroySpeed(ItemStack stack, BlockState state) {
            float base = super.getDestroySpeed(stack, state);
            return stack.getItem() == this && stack.getItem().isCorrectToolForDrops(stack, state)
                    ? base * config.get() : base;
        }
    }

    interface Body { float run(Item self, float base, ItemStack stack, BlockState state); }

    static class Other extends Item {
        final Body body;
        Other(Body body) { super((Item.Properties) null); this.body = body; }

        @Override public float getDestroySpeed(ItemStack stack, BlockState state) {
            return body.run(this, super.getDestroySpeed(stack, state), stack, state);
        }
    }

    interface Measurement { float run() throws Throwable; }

    static float measured(Measurement measurement) throws Throwable {
        Bridge.routed.clear();
        Bridge.asked.clear();
        Bridge.measuring = true;
        try {
            return measurement.run();
        } finally {
            Bridge.measuring = false;
        }
    }

    static void equal(float expected, float actual) {
        if (Float.floatToRawIntBits(expected) != Float.floatToRawIntBits(actual)) {
            throw new AssertionError("expected " + expected + ", measured " + actual);
        }
    }

    static void refused(String why, Measurement measurement) throws Throwable {
        float speed;
        try {
            speed = measured(measurement);
        } catch (IllegalStateException | NullPointerException | ArithmeticException e) {
            if (!String.valueOf(e).contains(why)) throw new AssertionError("refused for another reason", e);
            // The window is closed again: a call for the same operands is nobody's.
            Object[] args = {};
            if (MiningSpeeds.answer(MiningSpeeds.GET_ITEM, null, args) != args) throw new AssertionError("left open");
            return;
        }
        throw new AssertionError("measured " + speed + " instead of refusing: " + why);
    }

    static void refused(String why, Body body) throws Throwable {
        Item item = new Other(body);
        refused(why, () -> MiningSpeeds.probe(item, 1.0F));
    }

    static void routed(String member) {
        if (Bridge.routed.stream().noneMatch(row -> row.contains(member))) {
            throw new AssertionError(member + " did not take its route: " + Bridge.routed);
        }
    }

    public static void main(String[] args) throws Throwable {
        Bridge.rows = Files.readAllLines(Path.of(args[0])).stream()
                .filter(row -> row.startsWith("M ") || row.startsWith("F "))
                .map(row -> row.substring(0, row.lastIndexOf(' '))).toList();
        fixtures();
        if (args.length > 1) advancedNetherite(Path.of(args[1]));
        System.out.println("ok" + (args.length > 1 ? " with the mod's jar" : ""));
    }

    private static void fixtures() throws Throwable {
        Item pickaxe = new Pickaxe();
        refused("NullPointerException", () -> MiningSpeeds.probe(pickaxe, 1.0F));
        // The number is the config's at the time, whatever it is.
        for (float speed : new float[] {7.25F, 0.1F, 1.0F, 113.0F}) {
            config = () -> speed;
            equal(speed, measured(() -> MiningSpeeds.probe(pickaxe, 1.0F)));
            if (!Bridge.routed.isEmpty() || Bridge.asked.size() != 3) {
                throw new AssertionError(Bridge.routed + " / " + Bridge.asked);
            }
        }
        refused("its own speed is 2.0", () -> MiningSpeeds.probe(pickaxe, 2.0F));
        for (float speed : new float[] {0.0F, -3.0F, Float.NaN, Float.POSITIVE_INFINITY}) {
            config = () -> speed;
            refused("it answers " + speed, () -> MiningSpeeds.probe(pickaxe, 1.0F));
        }

        refused("not the correct tool for", (self, base, stack, state) -> {
            self.isCorrectToolForDrops(stack, state);
            return base * 5;
        });
        refused("asked for its own speed 1 times and for the correct tool 0 times",
                (self, base, stack, state) -> base);
        refused("correct tool 2 times", (self, base, stack, state) ->
                self.isCorrectToolForDrops(stack, state) && self.isCorrectToolForDrops(stack, state) ? 5 : base);
        refused("thrown by the mod", (self, base, stack, state) -> {
            throw new ArithmeticException("thrown by the mod");
        });
        // Anything read from the state or the stack takes its route, where it is counted.
        refused("asked the game something else", (self, base, stack, state) -> {
            state.getBlock();
            return self.isCorrectToolForDrops(stack, state) ? 5 : base;
        });
        routed(" getBlock ");
        refused("asked the game something else", (self, base, stack, state) -> {
            stack.getCount();
            return self.isCorrectToolForDrops(stack, state) ? 5 : base;
        });
        routed(" getCount ");
        // So does a named member with any other operand.
        refused("asked the game something else", (self, base, stack, state) ->
                self.isCorrectToolForDrops(stack, null) ? 5 : base);
        routed(" isCorrectToolForDrops ");
        refused("asked the game something else", (self, base, stack, state) ->
                pickaxe.isCorrectToolForDrops(stack, state) ? 5 : base);
        // Another thread's calls are never the measurement's.
        refused("correct tool 0 times", (self, base, stack, state) -> {
            Thread other = new Thread(() -> self.isCorrectToolForDrops(stack, state));
            other.start();
            try {
                other.join();
            } catch (InterruptedException e) {
                throw new IllegalStateException(e);
            }
            return base;
        });
        routed(" isCorrectToolForDrops ");
    }

    private static void advancedNetherite(Path jar) throws Throwable {
        String mod = "com.autovw.advancednetherite.";
        String[] tiers = {"Iron", "Gold", "Emerald", "Diamond"};
        ModClassLoader loader = open(jar);
        Item[] items = new Item[tiers.length];
        for (int i = 0; i < tiers.length; i++) items[i] = pickaxe(loader, mod, tiers[i]);
        // While the items register there is no config yet.
        refused("NullPointerException", () -> MiningSpeeds.measure(items[0], 1.0F));
        // The mod's own supplier, as its onInitialize registers it.
        var lambda = loader.loadClass(mod + "AdvancedNetheriteFabric").getDeclaredMethod("lambda$onInitialize$2");
        lambda.setAccessible(true);
        register(loader, mod, () -> {
            try {
                return lambda.invoke(null);
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
        });
        // Compared with the config's own answers, read without the item.
        Object server = loader.loadClass(mod + "config.TempConfig").getField("SERVER").get(null);
        Object properties = server.getClass().getMethod("getToolProperties").invoke(server);
        for (int i = 0; i < tiers.length; i++) {
            Item item = items[i];
            int expected = (int) properties.getClass().getMethod("get" + tiers[i] + "BreakingSpeedMultiplier")
                    .invoke(properties);
            float speed = measured(() -> MiningSpeeds.measure(item, 1.0F));
            equal(expected, speed);
            if (!Bridge.routed.isEmpty()) throw new AssertionError(Bridge.routed);
            System.out.println(tiers[i] + ": " + speed);
        }
        config = () -> 9.0F;
        refused("the item is not an", () -> MiningSpeeds.measure(new Pickaxe(), 1.0F));
        loader.woven = mod + "common.AdvancedUtil";
        refused("AdvancedUtil is not Advanced Netherite 2.4.4's, unchanged", () -> MiningSpeeds.measure(items[0], 1.0F));

        // A config that is not the jar's constants may change later.
        ModClassLoader live = open(jar);
        Item item = pickaxe(live, mod, "Iron");
        Object copy = live.loadClass(mod + "config.TempConfig$Server").getConstructor().newInstance();
        register(live, mod, () -> copy);
        refused("not the jar's constants", () -> MiningSpeeds.measure(item, 1.0F));
    }

    private static ModClassLoader open(Path jar) throws Exception {
        return Driver.loader = new ModClassLoader(jar.toUri().toURL());
    }

    private static Item pickaxe(ModClassLoader loader, String mod, String tier) throws Exception {
        Object material = loader.loadClass(mod + "core.util.ModToolMaterials")
                .getField("NETHERITE_" + tier.toUpperCase(java.util.Locale.ROOT)).get(null);
        return (Item) loader.loadClass(mod + "common.item.AdvancedPickaxeItem").getConstructors()[0]
                .newInstance(material, 1.0F, -2.8F, new Item.Properties());
    }

    private static void register(ModClassLoader loader, String mod, Supplier<Object> supplier) throws Exception {
        loader.loadClass(mod + "config.ConfigHelper").getMethod("registerServerConfig", Supplier.class)
                .invoke(null, supplier);
    }
}

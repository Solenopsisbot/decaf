package decaf.rt;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.Map;

/**
 * Reads the mining speed a mod's own {@code getDestroySpeed} override gives its pickaxe, by
 * running that override once the entrypoints have returned ({@code bridge/mining_speed.rs}).
 *
 * <p>Only Advanced Netherite 2.4.4's {@code AdvancedPickaxeItem} is read. Its override is
 * {@code AdvancedUtil.getDestroySpeed(super.getDestroySpeed(stack, state), stack, state)}, which
 * multiplies the item's own speed by its config's number for the item's material when
 * {@code stack.getItem().isCorrectToolForDrops(stack, state)}, and answers it unchanged otherwise.
 * No number of the mod's is written here: the answer is the mod's Java and config.
 *
 * <p>The override runs twice on a blank stack and state. For exactly those operands, on this
 * thread and until the run returns, the three game methods it asks are answered here: the
 * stack's item is the registered object, the item's own speed is the declared base, and the tool
 * is correct in the first run and not in the second. These are inputs of the measurement, not
 * answers about a game object. Any other shim call takes its usual route, with its usual count, and
 * the measurement is dropped.
 */
public final class MiningSpeeds {
    private MiningSpeeds() {}

    // The members, as bridge/mining_speed.rs's MEMBERS orders them.
    static final int GET_DESTROY_SPEED = 0;
    static final int GET_ITEM = 1;
    static final int IS_CORRECT_TOOL = 2;

    private static final String MOD = "com.autovw.advancednetherite.";
    private static final String PICKAXE = MOD + "common.item.AdvancedPickaxeItem";
    private static final String CONFIG_HELPER = MOD + "config.ConfigHelper";
    private static final String CONFIG = MOD + "config.TempConfig";

    /**
     * Every class whose code the two runs enter or whose constants they compare, by the SHA-256
     * of its file in advancednetherite-fabric-2.4.4-26.3.jar.
     */
    private static final Map<String, String> PINS = Map.of(
            PICKAXE, "49d64ff4107f232653e52f6fe3396b55a6f83ba7a0eff02fdde6de6fdf6137cc",
            MOD + "common.AdvancedUtil", "5fd7737ed407fd0aa61001ca2ca859415dae2069557449b39548d08f856d5287",
            MOD + "api.impl.IToolMaterial", "f078007ebc9424db3b52de8fbee4983a3c59d85c93f60b6538c5ecffb338186f",
            MOD + "core.util.ModToolMaterials", "2fc07dc423f5bc8c85f3835792a1018c6522e2b32800a8e9271ba9990f09b0db",
            CONFIG_HELPER, "1e30f2d6d4dc9bbd6f19a45b8ac73951b6e063dc4ec5a47afd6f03d5e695529d",
            CONFIG, "10658cd4074ef379a2e8239daed50dc33f51344e343181e57d681f2aa077f6bc",
            CONFIG + "$Server", "b4ca72b0f2bee9f826c47d587cfeee236d7c3ad457885a6be0b43829baac9b07",
            CONFIG + "$Server$ToolProperties", "5fa91eca8cce5562ba73c358392f84936042b75110ffe9bfe91a4ea791c0e5c3");

    private static final String ITEM = "net.minecraft.world.item.Item";
    private static final String STACK = "net.minecraft.world.item.ItemStack";
    private static final String STATE = "net.minecraft.world.level.block.state.BlockState";

    /** The run in progress. Only the dispatch thread starts one. */
    private static volatile Run open;

    /** Whether {@link ModClassLoader} keeps the source digest of {@code binaryName} for {@link #measure}. */
    public static boolean watched(String binaryName) {
        return binaryName.startsWith(MOD) && PINS.containsKey(binaryName);
    }

    /**
     * What {@code item}'s override makes of the speed {@code base} for a block it is the correct
     * tool for. Throws, naming why, unless the rest of the override's behaviour is known too.
     */
    public static float measure(Object item, float base) throws Throwable {
        ModClassLoader loader = Driver.loader;
        if (loader == null) throw unfit("there is no mod class loader");
        // The installed Fabric access edit removes ACC_FINAL from getDescriptionId() only.
        // Both complete files have the same speed and drop methods, including their route IDs.
        Class<?> itemType = shim(ITEM);
        if ((!Carriers.pinnedClass(itemType, "c92ba1c9508d8e7f130ee0fab146dfd5f88519cee1e6c19371d2ec1762041aa6")
                && !Carriers.pinnedClass(itemType, "2fc16e0c4bf99591038a84900191732c3ae176e18b77cc1df1c8be06034236ee"))
                || !Carriers.pinnedClass(shim(STACK), "27030696edff50dbf0e378040e2756b45ac3e3b9b09c79f3f3b2276840d9aa1e")
                || !Carriers.pinnedClass(shim(STATE), "2791c794824fbbbc2a0b788758a62c17c423c54b2ee5ba76d40252d78e5e71b7")) {
            throw unfit("the game's item classes are not the ones the override was read against");
        }
        for (Map.Entry<String, String> pin : PINS.entrySet()) {
            Class<?> type = Class.forName(pin.getKey(), false, loader);
            // Null for a class a Mixin changed.
            if (type.getClassLoader() != loader || !pin.getValue().equals(loader.sourceDigest(pin.getKey()))) {
                throw unfit(pin.getKey() + " is not Advanced Netherite 2.4.4's, unchanged");
            }
        }
        if (item == null || item.getClass() != Class.forName(PICKAXE, false, loader)) {
            throw unfit("the item is not an " + PICKAXE);
        }
        requireConstantConfig(loader);
        float speed = probe(item, base);
        requireConstantConfig(loader);
        return speed;
    }

    /** One reading stands for the whole session only while the config is the jar's own constants. */
    private static void requireConstantConfig(ModClassLoader loader) throws Throwable {
        Class<?> helper = Class.forName(CONFIG_HELPER, true, loader);
        Object server;
        try {
            server = helper.getMethod("getServer").invoke(helper.getMethod("get").invoke(null));
        } catch (java.lang.reflect.InvocationTargetException thrown) {
            // Its supplier was never registered, when the mod's entrypoint failed first.
            throw thrown.getCause();
        }
        Object constants = Class.forName(CONFIG, true, loader).getField("SERVER").get(null);
        if (server == null || server != constants) throw unfit("its server config is not the jar's constants");
    }

    /** The two runs, for an item of any class; {@link #measure} says which classes may be read. */
    static float probe(Object item, float base) throws Throwable {
        // The TOOL rule this becomes is exact only when the item's own speed is the default speed.
        if (Float.floatToRawIntBits(base) != Float.floatToRawIntBits(1.0F)) throw unfit("its own speed is " + base);
        float correct = run(item, base, true);
        float incorrect = run(item, base, false);
        if (Float.floatToRawIntBits(incorrect) != Float.floatToRawIntBits(base)) {
            throw unfit("it answers " + incorrect + " for a block it is not the correct tool for");
        }
        if (!Float.isFinite(correct) || correct <= 0.0F) throw unfit("it answers " + correct);
        return correct;
    }

    private static float run(Object item, float base, boolean correct) throws Throwable {
        if (open != null) throw unfit("another measurement is running");
        Class<?> stackType = shim(STACK);
        Class<?> stateType = shim(STATE);
        MethodHandle override = MethodHandles.publicLookup().findVirtual(shim(ITEM), "getDestroySpeed",
                MethodType.methodType(float.class, stackType, stateType));
        Run run = new Run(item, blank(stackType), blank(stateType), base, correct);
        float answer;
        open = run;
        try {
            answer = (float) override.invoke(item, run.stack, run.state);
        } finally {
            open = null;
        }
        if (run.foreign) throw unfit("it asked the game something else");
        if (run.speeds != 1 || run.corrects != 1) {
            throw unfit("it asked for its own speed " + run.speeds + " times and for the correct tool "
                    + run.corrects + " times");
        }
        return answer;
    }

    /** A shim with no host value behind it. Its marker constructor calls nothing. */
    private static Object blank(Class<?> type) throws ReflectiveOperationException {
        var constructor = type.getDeclaredConstructor(Marker.class);
        constructor.setAccessible(true);
        return constructor.newInstance((Object) null);
    }

    private static Class<?> shim(String name) throws ClassNotFoundException {
        return Class.forName(name, true, MiningSpeeds.class.getClassLoader());
    }

    private static IllegalStateException unfit(String why) {
        return new IllegalStateException(why);
    }

    /**
     * Called by Rust for every boxed shim call while a measurement runs, {@code member} being -1
     * for one it does not name. Answers {@code args} itself when the call must take its route.
     */
    public static Object answer(int member, Object receiver, Object[] args) {
        Run run = open;
        if (run == null || run.thread != Thread.currentThread()) return args;
        Object answer = run.answer(member, receiver, args);
        if (answer != null) return answer;
        run.foreign = true;
        return args;
    }

    private static final class Run {
        final Thread thread = Thread.currentThread();
        final Object item;
        final Object stack;
        final Object state;
        final float base;
        final boolean correct;
        int speeds;
        int corrects;
        boolean foreign;

        Run(Object item, Object stack, Object state, float base, boolean correct) {
            this.item = item;
            this.stack = stack;
            this.state = state;
            this.base = base;
            this.correct = correct;
        }

        Object answer(int member, Object receiver, Object[] args) {
            if (member == GET_ITEM) return receiver == stack ? item : null;
            if (receiver != item || args == null || args.length != 2 || args[0] != stack || args[1] != state) {
                return null;
            }
            if (member == GET_DESTROY_SPEED) {
                speeds++;
                return base;
            }
            if (member == IS_CORRECT_TOOL) {
                corrects++;
                return correct;
            }
            return null;
        }
    }
}

package decaf.rt;

import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.time.Duration;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.TimeUnit;

/** Entry points used by generated shim methods. Route IDs belong to the installed table. */
public final class Bridge {
    private Bridge() {}

    /** Compatibility entry point for boxed signatures. */
    public static native Object call(int route, Object receiver, Object[] args);

    /**
     * Boxed Optionull.mapOrDefault (see horizon-native-java's optionull.rs). Keep the
     * live receiver and callback together on HotSpot. The interpreter cannot invoke an
     * annotation method reference on a JVM proxy. Check all operands as the bridge does.
     */
    @SuppressWarnings("unchecked")
    private static Object mapOrDefault(Object value, Object mapper, Object fallback) {
        String site = "net/minecraft/Optionull#mapOrDefault"
                + "(Ljava/lang/Object;Ljava/util/function/Function;Ljava/lang/Object;)Ljava/lang/Object;";
        Placeholders.check(value, site);
        Placeholders.check(mapper, site);
        Placeholders.check(fallback, site);
        if (mapper != null && !(mapper instanceof java.util.function.Function<?, ?>)) throw new Refused(site);
        if (value == null) return fallback;
        if (mapper == null) {
            throw new NullPointerException("Cannot invoke \"java.util.function.Function.apply(Object)\" because \"map\" is null");
        }
        return Placeholders.checked(((java.util.function.Function<Object, Object>) mapper).apply(value), site);
    }

    /** Link an inherited library method once, and keep the resulting route ID. */
    public static native int linkVirtual(String owner, String name, String desc);

    private static final ConcurrentHashMap<String, ConcurrentHashMap<String,
            ConcurrentHashMap<String, Integer>>> NAMED = new ConcurrentHashMap<>();

    /** Compatibility for shims generated before library-method IDs were linked in the stub. */
    public static Object callNamed(String owner, String name, String desc, Object receiver,
            Object[] args) {
        if (offDispatch()) {
            Object answer = WorkerAnswers.named(owner, name, desc, receiver, args);
            if (answer != null) return answer;
            checkAdmitted();
        }
        var methods = NAMED.computeIfAbsent(owner, unused -> new ConcurrentHashMap<>());
        var signatures = methods.computeIfAbsent(name, unused -> new ConcurrentHashMap<>());
        Integer route = signatures.get(desc);
        if (route == null) {
            // Rust links idempotently. Do not hold a Java map lock while entering it.
            route = linkVirtual(owner, name, desc);
            signatures.putIfAbsent(desc, route);
        }
        return call(route, receiver, args);
    }

    private static final Object[] NO_ARGS = new Object[0];

    /** Route {@code Object#toString} on a host carrier to the host model. */
    public static String hostToString(Object self) {
        return (String) callNamed("java/lang/Object", "toString", "()Ljava/lang/String;", self, NO_ARGS);
    }

    /** Route {@code Object#equals} on a host carrier to the host model. */
    public static boolean hostEquals(Object self, Object other) {
        return unZ(callNamed("java/lang/Object", "equals", "(Ljava/lang/Object;)Z", self, new Object[] {other}));
    }

    /** Route {@code Object#hashCode} on a host carrier to the host model. */
    public static int hostHashCode(Object self) {
        return unI(callNamed("java/lang/Object", "hashCode", "()I", self, NO_ARGS));
    }

    /** Answer {@code operand instanceof targetInternal} for an {@link UnknownClassCarrier}. */
    public static boolean carrierInstanceOf(Object operand, String targetInternal) {
        // Read here: the loader may open class files, and the native holds the bridge's state.
        ModClassLoader loader = Driver.loader;
        return carrierInstanceOf(operand, targetInternal,
                loader == null ? null : loader.missingInjection(targetInternal));
    }

    /** {@code injected}: {@link ModClassLoader#missingInjection} of the target. */
    private static native boolean carrierInstanceOf(Object operand, String targetInternal, String injected);

    /** Check {@code (targetInternal) operand} for an {@link UnknownClassCarrier}. */
    public static native void carrierCheckCast(Object operand, String targetInternal);

    /** The admitted, verified standalone server session, or zero without its argument source. */
    public static native long serverOptionSession();
    public static native void gameFileReselected();

    /** Mod code is about to write a {@code Vec3} in a way the JVM refuses: {@code ModClassLoader}. */
    public static native void vec3Written();

    /** Mod code gets the loader's own entrypoint map: {@code LoaderStorage}. */
    public static native void exposeEntrypointStorage();

    /** A verified provider query on the active session's own pinned loader. */
    public static native boolean queryFabricLaunchArguments(Object receiver);

    /** Handle {@code receiver.getClass()} for an {@link UnknownClassCarrier} (counts and refuses). */
    public static native void carrierGetClass(Object receiver);

    // Lanes are described in docs/hotspot/bridge.md. The caller keeps every
    // object whose handle it passes strongly reachable across the native.
    public static native long invoke0(int route, long receiver);
    public static native long invoke1(int route, long receiver, long a);
    public static native long invoke2(int route, long receiver, long a, long b);
    public static native long invoke3(int route, long receiver, long a, long b, long c);
    public static native Object object0(int route, long receiver);
    public static native Object object1(int route, long receiver, long a);
    public static native Object object2(int route, long receiver, long a, long b);
    public static native Object object3(int route, long receiver, long a, long b, long c);

    /** Convenience entry point for a zero-argument scalar shim with no handle field. */
    public static long invoke0(int route, Object receiver) {
        try {
            return invoke0(route, linkHandle(receiver));
        } finally {
            Reference.reachabilityFence(receiver);
        }
    }

    /**
     * A field consumed immediately by a component builder never needs a Java Codec.
     * Initialize its declaring class before reading it, with the bridge lock released.
     * For a null, placeholder, mod subclass or unrelated loader keep the original pair.
     */
    public static boolean tryComponentCodec(Object builder, Class<?> owner, boolean network) {
        if (!(builder instanceof UnknownClassCarrier) || owner == null) return false;
        int source = Carriers.componentCodecSource(builder.getClass().getSuperclass(), owner);
        if (source < 0) return false;
        try {
            java.lang.invoke.MethodHandles.lookup().ensureInitialized(owner);
        } catch (IllegalAccessException unavailable) {
            return false;
        }
        return setComponentCodec(builder, source == 1 && !network ? 3 : source);
    }

    static native Object vanillaItemKey(Object registry, Object item);

    /** The vanilla item the item registry holds under {@code id}, or null. */
    static native Object vanillaItem(Object registry, Object id);

    /** The names {@code Ingredient.CODEC} writes for a list of vanilla items, or null. */
    static native Object[] ingredientKeys(Object ingredient);

    /** The ingredient {@code Ingredient.CODEC} reads from those names, or null. */
    static native Object ingredientOfKeys(Object[] ids);

    private static native boolean setComponentCodec(Object builder, int source);

    /**
     * Class.forName may initialize a key owner without reading any field.
     * These Fabric 26.3 parent shims extend Object (or are an interface) and
     * their initializers just return. Model that success without executing
     * parent code. A different definition or uncertain selection must count.
     */
    public static boolean observeKeyInitialization(ClassLoader loader, Class<?> type) {
        String digest = switch (type.getName()) {
            case "net.minecraft.world.damagesource.DamageTypes" ->
                    "8b68faacb4c017e1db2cae3008e7139c7e4a046ac8c1af7d33ba6fd3dbfa1842";
            case "net.minecraft.world.entity.EntityTypeIds" ->
                    "68367dffa3bd131ae0be216a383fd31c78ec19521debf650010f9c2456b42a27";
            case "net.minecraft.world.entity.EntityTypes" ->
                    "ab0368ea6ccb580ee06a9cb8830b31361fbbcbad09ec04ae5cdbdbc8076db763";
            case "net.minecraft.references.BlockItemIds" ->
                    "d4396695884de71f9b918d0591f57fafba4a0dd0af467b8b2bb06a5e31608dfa";
            case "net.minecraft.references.BlockIds" ->
                    "4ddc000d9a70cf7b00f7cc736ec742b3cc5295a9b9b6aaa9846e0f27f5563953";
            case "net.minecraft.references.ItemIds" ->
                    "cae4214d60ba77c59770f6764a9ddd742ae631f4b24cdafe145945565fdb4846";
            case "net.minecraft.world.level.levelgen.Noises" ->
                    "62e3486b06a99dc4714308e12787caad47050983f30739f5c2188b319f1d49a2";
            case "net.minecraft.world.level.levelgen.presets.WorldPresets" ->
                    "98c420efc5247887ffaaff5344e7374ae296f2543ff34f21a1d91195ed90a246";
            case "net.minecraft.world.item.enchantment.Enchantments" ->
                    "30883a48b86e51826c37a14394719fe5682fdb552739212a24a6b0117354b45d";
            case "net.minecraft.world.level.biome.Biomes" ->
                    "c237dd8c5ac4a84417e3826faa8d7fff3163ea318fe04fd885bfc0b0419781de";
            case "net.minecraft.world.item.equipment.EquipmentAssets" ->
                    "421bb7f7af5931477a0a6ef8a7f93d48348e205c33ecae07c81e7c8a68fc1c19";
            default -> additionalKeyOwnerDigest(type.getName());
        };
        if (digest == null) return true;
        String owner = type.getName().replace('.', '/');
        if (!(loader instanceof ModClassLoader mods) || !mods.hasSurface(ModClassLoader.FABRIC_26_3)
                || !mods.isShim(owner)) return false;
        try {
            if (!Carriers.pinnedClass(type, digest)) return false;
            // BlockTags and ItemTags also initialize the shared record owner.
            if (owner.equals("net/minecraft/tags/BlockTags") || owner.equals("net/minecraft/tags/ItemTags")) {
                String shared = "net.minecraft.tags.BlockItemTags";
                if (!mods.isShim(shared.replace('.', '/'))
                        || !Carriers.pinnedClass(Class.forName(shared, false, loader),
                                additionalKeyOwnerDigest(shared))) return false;
            }
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
        return initializeKeyOwner(owner);
    }

    // The registration classes are checked separately from their key declarations.
    // The tag owners include the record class behind BlockTags and ItemTags aliases.
    private static String additionalKeyOwnerDigest(String name) {
        return switch (name) {
            case "net.minecraft.world.level.block.Blocks" ->
                    "8c8aabf355b01b19304f1e79e08123dffe32b5abf20bc58f09e479f7169fdd01";
            case "net.minecraft.world.item.Items" ->
                    "c989ba652f1491a048ce8c04c57fcdbe4bb20ebffa5711b672297033857d3ce3";
            case "net.minecraft.tags.BannerPatternTags" ->
                    "63d0f9ddc988b5d93198a3a5f1456208524d1a595bfdd152c34b6da2752f3ff2";
            case "net.minecraft.tags.BiomeTags" ->
                    "590d017376e2a354ae906c30578cce6eae831a4a58d337d8f2881480c4127678";
            case "net.minecraft.tags.BlockItemTags" ->
                    "317a8b7c4a95c187939db3c4a650930415cd6355a645ec1331847f2f3fdb16d3";
            case "net.minecraft.tags.BlockTags" ->
                    "ead1aaed09c8e8a495ad5d2a95198735392c5bb5b550bcf920c7d6fd2d7057c5";
            case "net.minecraft.tags.DamageTypeTags" ->
                    "a4c8e2869f8e85a3fa57b97eb408180fb7d2cc57ee835bef138c54ad97a69f32";
            case "net.minecraft.tags.DialogTags" ->
                    "a3a0ae1d541a7a4e86a8e1bbc814ecb45c2e9427b46744eee3263fa407728a7c";
            case "net.minecraft.tags.EnchantmentTags" ->
                    "b04b58c2f6d39aa1c0a36f658ae214ed302d808b32f33ae9d3cda5a47baf1102";
            case "net.minecraft.tags.EntityTypeTags" ->
                    "ee6fb25810c3b8e6f89ee4c60a33e2fbfe84018a23035e2ceab9176f5f4db591";
            case "net.minecraft.tags.FeatureTags" ->
                    "9e69948bd9f167fc2df1d5004f6ec7246e0817e4aebadc75e85f5328a9bc327a";
            case "net.minecraft.tags.FlatLevelGeneratorPresetTags" ->
                    "7c9b6392d95e4ce2851319c0604194cfea8c97aecac282db44aa9e73a3e258d4";
            case "net.minecraft.tags.FluidTags" ->
                    "5ee1edcf8f27e96034272399b7fc4025915092fc54bb9a2e8954ccc826c6c2e4";
            case "net.minecraft.tags.GameEventTags" ->
                    "6d2163267bb3eead291f62b99ee2a92348bd3c3af1a15fcf2fb67ea99d4fec1d";
            case "net.minecraft.tags.InstrumentTags" ->
                    "e1cc1b7a6dbaa0fd8709bcad82c4ebbfe8d3c92769ecae1b53a1e0c15b7c7904";
            case "net.minecraft.tags.ItemTags" ->
                    "b78dfebd8a549607cbb7608639426a63d2ff2b0478c72b89d81e2a1486592570";
            case "net.minecraft.tags.PaintingVariantTags" ->
                    "2701d26c324c33159dbd9f4f865112edf39a6193dd27c71fa8ea255ea72aa18c";
            case "net.minecraft.tags.PoiTypeTags" ->
                    "f8a4e3d1f14b63c1242752aee744bed3cfa7cc3b1168ff57e94e84385cab98d8";
            case "net.minecraft.tags.PotionTags" ->
                    "880a253b89a4ca97fb86c966cbdd504f6121faa9f71e04115b9891d0417ec31c";
            case "net.minecraft.tags.StructureTags" ->
                    "6c188d46c6df370abc0602b242efce530504608bd0f4e079e6e8a161ddf2b1a7";
            case "net.minecraft.tags.TimelineTags" ->
                    "212fb5f930c6b678624462dce4b0a4642be61c8992c8afacb375260d48c802d2";
            case "net.minecraft.tags.VillagerTradeTags" ->
                    "2f6b7fd246159ab4f37ff92f1ae6c77bfcca5471103e4d8ec1a43769af72921b";
            case "net.minecraft.tags.WorldPresetTags" ->
                    "214f3b5588df6c80ac9c795b7dd04537c32fc00adbad942779971f97cbc5474b";
            default -> null;
        };
    }

    private static native boolean initializeKeyOwner(String owner);

    /**
     * Whether the launch's Mixin selection is settled and leaves {@code KeyMapping.Category} with
     * vanilla's behaviour, plus Fabric's pinned sort when {@code fabricSort}. False while the
     * selection is pending or uncertain.
     */
    public static native boolean keyCategoriesExact(boolean fabricSort);

    /**
     * Whether the launch's Mixin selection on {@code owner}, a key input class (internal name), is
     * settled and holds only mixins whose files were read. For {@code KeyMapping} it must include
     * Kuma's own. False while the selection is pending or uncertain, and for any other class.
     */
    public static native boolean keyMixinsReviewed(String owner);

    /** A shim static field read ({@code getstatic} rewritten to an accessor). */
    public static native Object getStatic(int member);

    /** A shim instance field read. */
    public static native Object getField(int member, Object receiver);

    /** Count an exact-translation refusal in Rust and return the exception to throw. */
    public static native Refused refuse(String what);

    /**
     * Record a counted host call for {@code owner#name desc} and return a {@link Refused}
     * carrying the #705 unknown-value text for {@code site}.
     */
    public static native Refused countAndRefuse(String owner, String name, String desc, String site);

    /**
     * The body of 26.3 {@code PoiTypes.registerBlockStates} for {@code site}, a static invoker's
     * proxy: keep the writes, and throw the game's exception on a duplicate state. Operands
     * the bridge does not model are counted and refused, like any other static invoker's.
     */
    public static void registerPoiStates(Object holder, Object states, String site) {
        if (!recordPoiStates(holder, states)) {
            throw countAndRefuse("net/minecraft/world/entity/ai/village/poi/PoiTypes", "registerBlockStates",
                    "(Lnet/minecraft/core/Holder;Ljava/util/Set;)V", site);
        }
    }

    /**
     * The loot function a {@code BlockBehaviour.Properties} holds, when it is known to be the one its
     * constructor stores. Null, with nothing counted, when it is not.
     */
    public static native Object blockDrops(Object builder);

    /**
     * The set {@code BlockEntityTypes.BEEHIVE} holds in {@code validBlocks}, the same object on each
     * read, when {@code type} is that type and nothing may have changed the field unseen. Null when
     * the read is to be counted.
     */
    public static native Object validBlocks(Object type);

    /**
     * Keep {@code set} as what {@link #validBlocks} answers. False when the write is to be counted:
     * another type, a set that is no {@code HashSet}, or a field that may have changed unseen.
     */
    public static native boolean putValidBlocks(Object type, Object set);

    /**
     * What {@code BeaconBlockEntity.VALID_EFFECTS} holds, for the pinned accessor of
     * {@code fabric.BeaconAccessor}: the same object on each read, or a counted read's placeholder
     * when the field may have changed unseen.
     */
    public static Object validBeaconEffects() {
        Object set = readValidBeaconEffects();
        return set != null ? set : decaf.rt.sandbox.Boundary.countedField(
                "net/minecraft/world/level/block/entity/BeaconBlockEntity", "VALID_EFFECTS", "Ljava/util/Set;");
    }

    /**
     * The write of the same accessor's proxy {@code site}: {@code VALID_EFFECTS} when {@code valid},
     * else {@code BEACON_EFFECTS}. One that is not kept is counted and refused, because the
     * game would have stored it.
     */
    public static void putBeaconEffects(Object effects, boolean valid, String site) {
        if (Placeholders.isPlaceholder(effects) || !keepBeaconEffects(effects, valid)) {
            throw countAndRefuse("net/minecraft/world/level/block/entity/BeaconBlockEntity",
                    valid ? "VALID_EFFECTS" : "BEACON_EFFECTS",
                    valid ? ":Ljava/util/Set;" : ":Ljava/util/List;", site);
        }
    }

    /** Null, with nothing counted, when the set is not known. */
    private static native Object readValidBeaconEffects();

    /** False when the write is not kept. No later access is answered then. */
    private static native boolean keepBeaconEffects(Object effects, boolean valid);

    /**
     * What {@code GiveGiftToHero.GIFTS} holds, for the pinned accessor of
     * {@code fabric.GiftAccessor}: the same object on each read, or a counted read's placeholder
     * when the field may have changed unseen.
     */
    public static Object villagerGifts() {
        Object map = readVillagerGifts();
        return map != null ? map : decaf.rt.sandbox.Boundary.countedField(
                "net/minecraft/world/entity/ai/behavior/GiveGiftToHero", "GIFTS", "Ljava/util/Map;");
    }

    /**
     * The write of the same accessor's proxy {@code site}. One that is not kept is counted and
     * refused, because the game would have stored it.
     */
    public static void putVillagerGifts(Object gifts, String site) {
        if (Placeholders.isPlaceholder(gifts) || !keepVillagerGifts(gifts)) {
            throw countAndRefuse("net/minecraft/world/entity/ai/behavior/GiveGiftToHero", "GIFTS",
                    ":Ljava/util/Map;", site);
        }
    }

    /** Null, with nothing counted, when the map is not known. */
    private static native Object readVillagerGifts();

    /** False when the write is not kept. No later access is answered then. */
    private static native boolean keepVillagerGifts(Object gifts);

    /**
     * {@link decaf.rt.placeholder.BlockItemRows}: keep {@code item} as the item of the mod's own
     * {@code block}. Whether that block is known to have had no row; an operand the bridge does
     * not model is refused.
     */
    public static native boolean putBlockItemRow(Object block, Object item);

    /** False when the call is not modelled for these operands; then nothing was written. */
    private static native boolean recordPoiStates(Object holder, Object states);

    /** The running session, for {@link decaf.rt.placeholder.PoiMapWrites}. Zero when there is none. */
    public static native long poiMapSession();

    /**
     * The running session when a read of {@code TYPE_BY_STATE} that only a put receives needs no count
     * of its own ({@link decaf.rt.placeholder.PoiMapWrites#receiver}). Zero otherwise.
     */
    public static native long poiMapReceiver();

    /** {@link #recordPoiPut}: not modelled, and nothing was written. */
    public static final int POI_PUT_REFUSED = 0;
    /** {@link #recordPoiPut}: written, and {@code previous[0]} is the holder it replaced, or null. */
    public static final int POI_PUT_KNOWN = 1;
    /** {@link #recordPoiPut}: written, but the map may have held a state's holder unseen. */
    public static final int POI_PUT_UNKNOWN = 2;

    /** One {@code PoiTypes.TYPE_BY_STATE.put(state, holder)} on the map {@code session} read. */
    public static native int recordPoiPut(long session, Object state, Object holder, Object[] previous);

    /**
     * The game goes on to use {@code TYPE_BY_STATE} in a way the bridge does not follow, so it may
     * hold unseen states. {@code replaced}: the field itself was stored. Never throws.
     */
    public static native void exposePoiMap(boolean replaced);

    /** For {@link GameMixins#poiExtended}: {@code type} is a mod's own or the game's, and the launch's files are the pinned ones. */
    static native boolean poiExtended(Object type);

    /** For {@link GameMixins#poiSetTag}: count one undelivered tag. False when it is not modelled. */
    static native boolean recordPoiTag(Object type, Object tag);

    /**
     * For {@link decaf.rt.fabric.ItemRemainders}: read {@code Item.craftingRemainingItem} of a vanilla
     * {@code item} into {@code value[0]}, null when the item has none. False when it is not known;
     * then {@code value} is untouched and nothing is counted.
     */
    public static native boolean craftingRemainder(Object item, Object[] value);

    /**
     * Keep {@code template} as that field's value, by reference, for every later read of it in this
     * session. The caller counts the write as not delivered. False when it is not modelled for these
     * operands, with nothing counted. The potion's value is then unknown from here on, unless
     * {@code item} is another of the game's items.
     */
    public static native boolean recordCraftingRemainder(Object item, Object template);

    /** For {@link Placeholders#checked}: a {@code Consumable} build this session captured, so not null. */
    static native boolean consumableBuilt(Object product);

    /** For {@link GameMixins#categoryExtended}: a constant whose launch's Mixins are the pinned files. */
    static native boolean categoryExtended(Object category);

    /** {@code servercore$getOriginalCapacity}, or {@code Long.MIN_VALUE} when it is not modelled. */
    static native long categoryCapacity(Object category);

    /** Count one undelivered store of ServerCore's setters. False when it is not modelled. */
    static native boolean recordCategoryWrite(Object category, int field, double value);

    /**
     * One {@code contains(key)} on the {@code keySet()} that {@code session} read from {@code registry}
     * ({@link decaf.rt.placeholder.RegistryKeys}). True when the bridge saw the id registered and
     * nothing can have taken it out. False says only that it does not know, never that it is absent.
     */
    public static native boolean registryKeyPresent(long session, Object registry, Object key);

    /** A number that changes whenever a mod may have written a registry ({@link RegistryViews}). */
    static native long registryWrites();

    /** Whether the block registry still has the {@code rows} entries of mods {@code session} saw. */
    static native boolean registryViewCurrent(long session, int rows);

    /**
     * A mod begins to walk the entries of the block registry, whose order is that of identity hashes.
     * Another launch has another one, and the report says so. False when {@code session} is over.
     */
    static native boolean registryWalkUnordered(long session);

    /** The game goes on to use a Mixin that can take ids out of a registry unseen. Never throws. */
    static native void exposeRegistryKeys();

    /**
     * {@code DispenserBlock.DISPENSER_REGISTRY.get(key)} ({@link decaf.rt.placeholder.DispenserBehaviors})
     * for the vanilla brush, while its entry must be the game's own. Null says only that it is not
     * known, never that there is none.
     */
    public static native Object dispenserBrushBehavior(Object key);

    /** The game goes on from a refused use of that map, and may replace the brush's entry. Never throws. */
    static native void exposeDispenserBrush();

    /**
     * Allocate a bare instance of an audited DFU codec shim class listed in Rust's
     * {@code EXACT_SHIM_DFU_CODEC} gate (never bypassing the bridge's single allow-list).
     */
    public static native Object allocateExactDfuShim(String internal);

    /** Bind the same member kind and descriptor under a mod instruction's symbolic owner. */
    public static native int alias(int declaration, String owner);

    /**
     * The route of a shim's declared method, by its declaring class, name and
     * descriptor. An inherited call's site resolves its alias from it once, when linked.
     */
    public static native int declaredRoute(String declaringClass, String name, String descriptor);

    /**
     * Check whether {@code internalName} is a shim class of surface {@code digest} using Rust's
     * mmap'd facts table: {@code 1} (shim), {@code 0} (not a shim), or {@code -1} if no bridge
     * session with matching {@code digest} is installed.
     */
    public static native int isShim(String digest, String internalName);

    private static volatile boolean isShimLinked;

    /** Called by Rust from {@code register_on} once {@link #isShim} is bound via JNI. */
    private static void nativesRegistered() {
        // Registration opens the Java side once per scope. Rust still gates admission
        // on an active installation, and may replace it without leaving the scope.
        synchronized (HANDLE_LOCK) {
            if (reaper == null) {
                Thread thread = Thread.ofPlatform().daemon().inheritInheritableThreadLocals(false)
                        .name("decaf-handle-reaper").unstarted(Bridge::reap);
                thread.setContextClassLoader(Bridge.class.getClassLoader());
                reaper = thread;
                try {
                    thread.start();
                } catch (RuntimeException | Error failure) {
                    // Standalone registration can retry without an intervening shutdown.
                    reaper = null;
                    throw failure;
                }
            }
        }
        isShimLinked = true;
    }

    static int tryIsShim(String digest, String internalName) {
        if (!isShimLinked || digest == null) return -1;
        try {
            return isShim(digest, internalName);
        } catch (UnsatisfiedLinkError e) {
            isShimLinked = false;
            return -1;
        }
    }

    public static native Refused refuseConstructor(int member, String externalSuperclass);

    /** Crossing benchmarks: an empty native, and one that reads a long and returns one. */
    public static native void nop();

    public static native long hot(long x);

    // ---- identity table ---------------------------------------------------------------------

    private static final Object HANDLE_LOCK = new Object();
    private static final ReferenceQueue<Object> COLLECTED = new ReferenceQueue<>();
    private static final HashMap<Identity, Entry> IDS = new HashMap<>();
    private static final ArrayList<Slot> OBJECTS = new ArrayList<>();
    private static final ArrayDeque<Integer> FREE = new ArrayDeque<>();
    private static final ThreadLocal<Lookup> LOOKUP = ThreadLocal.withInitial(Lookup::new);
    /** Null outside a registered scope. Only this thread may release native handles. */
    private static volatile Thread reaper;
    /** Active session's dispatch thread (Stage 0); null between sessions. */
    private static volatile Thread dispatchThread;
    /** Startup dispatch thread (the thread that ran entrypoints and owns the session). */
    private static volatile Thread startupDispatchThread;
    /** Saved Java name of {@link #startupDispatchThread} before session open (M23), restored at close. */
    private static volatile String savedDispatchName;
    /**
     * Whether {@code "main"}, the name {@link #bindDispatchThread} gives the dispatch thread, is
     * what real Java answers for every phase of this launch (B1, M1 of the Stage 0 follow-up
     * review). Only a Fabric server-role launch earns it ({@link #setDispatchSide}): Fabric
     * Loader 0.20.1 keeps the primordial {@code "main"} thread through Mixin selection,
     * preLaunch, and the {@code main} and {@code server} entrypoints. Everything else answers a
     * different, phase-dependent name, so the dispatch thread's {@code getName()} counts there:
     * <ul>
     *   <li>a client-role launch: MC 26.3's {@code net.minecraft.client.main.Main.main} calls
     *       {@code setName("Render thread")} just before {@code new Minecraft(...)}, inside which
     *       Fabric runs the {@code main} and {@code client} entrypoints (Mixin selection and
     *       preLaunch still see {@code "main"});</li>
     *   <li>NeoForge: FML runs mod construction and the parallel lifecycle events on
     *       {@code modloading-worker-N} threads of a {@code ForkJoinPool}, so which name a mod
     *       sees depends on timing;</li>
     *   <li>anything that opens a session without saying its side (fail closed).</li>
     * </ul>
     * Reset to false at every bind and clear.
     */
    private static volatile boolean dispatchNameExact;
    /** Saved exactness flag for {@link #startupDispatchThread} across play-thread rebinds. */
    private static volatile boolean startupDispatchNameExact;
    /** Monotonic table epoch bumped by {@link #resetHandles} and {@link #shutdown}. */
    private static volatile long tableEpoch;

    /** A class defined in a prior installation must never answer a new launch. */
    public static long apiEpoch() { return tableEpoch; }

    /** Only the loader's checked API method-entry guard uses this. */
    public static native void checkApiOperand(Object operand);

    /**
     * Called by Rust on session open / register so the hot path avoids a JNI check, and
     * sets the dispatch thread's Java name to {@code "main"} (matching stock Fabric Loader 0.20.1
     * across Mixin selection, preLaunch, and pre-server entrypoints, M23) while saving its actual
     * previous Java name for restoration at session close.
     */
    static void bindDispatchThread() {
        Thread cur = Thread.currentThread();
        if (dispatchThread != cur) {
            savedDispatchName = cur.getName();
            dispatchThread = cur;
            startupDispatchThread = cur;
        }
        if (!"main".equals(cur.getName())) {
            cur.setName("main");
        }
        dispatchNameExact = false;
        startupDispatchNameExact = false;
    }

    /**
     * Fabric launches say their side before any mod code runs ({@code Entrypoints.open}, ahead
     * of Mixin selection): {@code "SERVER"} makes the dispatch thread's {@code "main"} exact,
     * anything else leaves it counted. See {@link #dispatchNameExact}.
     */
    public static void setDispatchSide(String side) {
        decaf.rt.sandbox.ModThreads.setClientBeforeGame("CLIENT".equals(side));
        boolean exact = "SERVER".equals(side) && Thread.currentThread() == dispatchThread;
        dispatchNameExact = exact;
        startupDispatchNameExact = exact;
    }

    /**
     * Whether {@code thread} is the active session's dispatch thread (or its startup {@code "main"}
     * thread during direct-attached play) and its Java name is exact for this launch. Stage 1's
     * {@code ModThreads.getName} answers the thread's name only when this holds.
     */
    public static boolean dispatchNameIsExact(Thread thread) {
        if (thread == null) return false;
        if (thread == dispatchThread) return dispatchNameExact;
        return thread == startupDispatchThread && startupDispatchNameExact;
    }

    /**
     * Called on the startup thread right after startup finishes, before handing play windows over
     * to a direct-attached server thread. Snapshots startup {@code InheritableThreadLocal} state.
     */
    static void captureStartupState() {
        decaf.rt.sandbox.ModThreads.captureStartupInheritables();
    }

    /**
     * Bind the calling directly-attached native server thread as the active play dispatch thread
     * ({@code DECAF_HOTSPOT_DIRECT_ATTACH=1}). Sets its context class loader to the mod loader
     * (raw JNI attach leaves TCCL {@code null}), preserves {@code "Server thread"}, updates
     * {@link ModThreads} logical daemon and {@code InheritableThreadLocal} state, and moves
     * {@link #dispatchThread} to this thread.
     */
    static void bindPlayDispatchThread() {
        Thread cur = Thread.currentThread();
        if (cur.getContextClassLoader() == null && Driver.loader != null) {
            cur.setContextClassLoader(Driver.loader);
        }
        if (!"Server thread".equals(cur.getName())) {
            cur.setName("Server thread");
        }
        dispatchThread = cur;
        dispatchNameExact = startupDispatchNameExact;
        decaf.rt.sandbox.ModThreads.bindPlayDispatch(cur);
    }

    /**
     * Unbind the calling directly-attached server thread before detaching it from the JVM.
     * Clears its per-thread {@link #LOOKUP} cache and restores {@link #dispatchThread} to the
     * startup thread so shutdown and any fallback window run cleanly.
     */
    static void unbindPlayDispatchThread() {
        Thread cur = Thread.currentThread();
        LOOKUP.remove();
        Thread startup = startupDispatchThread;
        decaf.rt.sandbox.ModThreads.unbindPlayDispatch(cur, startup);
        if (dispatchThread == cur) {
            dispatchThread = startup;
            dispatchNameExact = startupDispatchNameExact;
        }
    }

    /**
     * Restore {@link #dispatchThread} to the startup thread (called on the startup thread before
     * running a fallback window or closing the session).
     */
    static void restoreStartupDispatchThread() {
        Thread startup = startupDispatchThread;
        if (startup != null && dispatchThread != startup) {
            decaf.rt.sandbox.ModThreads.restoreStartupDispatch(startup);
            dispatchThread = startup;
            dispatchNameExact = startupDispatchNameExact;
        }
    }

    /** Called by Rust on session close / drop; restores the dispatch thread's actual previous name. */
    static void clearDispatchThread() {
        Thread prev = startupDispatchThread != null ? startupDispatchThread : dispatchThread;
        if (dispatchThread != null && dispatchThread != prev) {
            decaf.rt.sandbox.ModThreads.clearDispatch(dispatchThread);
        }
        if (prev != null) decaf.rt.sandbox.ModThreads.clearDispatch(prev);
        String saved = savedDispatchName;
        dispatchThread = null;
        startupDispatchThread = null;
        savedDispatchName = null;
        dispatchNameExact = false;
        startupDispatchNameExact = false;
        if (prev != null) {
            try {
                if (saved != null && Thread.currentThread() == prev && !saved.equals(prev.getName())) {
                    decaf.rt.sandbox.ModThreads.restoreDispatchName(prev, saved);
                }
            } finally {
                decaf.rt.sandbox.ModThreads.releaseRetiredWindow();
            }
        }
    }

    static boolean isDispatchThread() {
        return Thread.currentThread() == dispatchThread;
    }

    private static native void checkAdmitted();

    /**
     * Stage 0 + Stage 1 B8(c) (`docs/hotspot/threads.md`): gate Bridge entry points before touching
     * {@link #LOOKUP}, {@link #HANDLE_LOCK} ({@link #IDS}/{@link #OBJECTS}/{@link #FREE}), or
     * {@link #NAMED} so an un-admitted thread or an inline {@code TaskWindow} running on the
     * dispatch thread refuses without mutating handle tables.
     */
    private static void requireAdmitted() {
        if (offDispatch()) checkAdmitted();
    }

    /** Any thread but the dispatch thread, and the dispatch thread inside a {@code TaskWindow}. */
    static boolean offDispatch() {
        return Thread.currentThread() != dispatchThread || decaf.rt.sandbox.ModThreads.inTaskWindow();
    }

    static {
        OBJECTS.add(null); // Slot zero is reserved for null.
    }

    /**
     * Retire all entries on install, drop and scope exit. Keep slot zero and the generation
     * of each slot so an ID from an earlier scope can never name a new object.
     */
    static void resetHandles() {
        synchronized (HANDLE_LOCK) {
            tableEpoch++;
            IDS.clear();
            FREE.clear();
            boolean reuse = reaper != null;
            for (int i = 1; i < OBJECTS.size(); i++) {
                Slot slot = OBJECTS.get(i);
                slot.live = null;
                if (reuse && slot.generation != Integer.MAX_VALUE) {
                    slot.generation++;
                    if (slot.generation != Integer.MAX_VALUE) FREE.addLast(i);
                }
            }
            while (COLLECTED.poll() != null) {
                // Drain collected references from the retired session.
            }
        }
        NAMED.clear();
        decaf.rt.sandbox.SystemProperties.reset();
    }

    /** Called by Rust after closing native admission, while the owner is still attached. */
    private static void shutdown() {
        Thread retiring = reaper;
        reaper = null;
        clearDispatchThread();
        isShimLinked = false;
        if (retiring == null) return; // Registration failed before starting the reaper.
        retiring.interrupt();
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
        boolean interrupted = false;
        try {
            while (retiring.isAlive()) {
                long remaining = deadline - System.nanoTime();
                if (remaining <= 0) throw new IllegalStateException("bridge reaper did not stop");
                try {
                    retiring.join(Duration.ofNanos(remaining));
                } catch (InterruptedException ignored) {
                    interrupted = true;
                }
            }
            resetHandles();
            LOOKUP.remove();
            decaf.rt.sandbox.SystemProperties.reset();
        } finally {
            if (interrupted) Thread.currentThread().interrupt();
        }
    }

    private interface Identity {
        Object get();

        default boolean refersToSameObject(Object other) {
            Object object = get();
            return object != null && other instanceof Identity key && object == key.get();
        }
    }

    /**
     * A thread's probe key, and the last few entries it linked. A call usually
     * crosses the same receiver and argument objects over and over; remembering
     * one entry made every second crossing take the table's lock.
     */
    private static final class Lookup implements Identity {
        Object object;
        Entry[] recent = new Entry[RECENT];
        int used;
        long epoch;

        public Object get() { return object; }
        public int hashCode() { return System.identityHashCode(object); }
        public boolean equals(Object other) { return refersToSameObject(other); }

        Entry remember(Entry entry) {
            int at = 0;
            while (at < used && recent[at] != entry) at++;
            System.arraycopy(recent, 0, recent, 1, Math.min(at, RECENT - 1));
            recent[0] = entry;
            used = Math.min(used + 1, RECENT);
            return entry;
        }
    }

    /** How many recently linked entries each thread keeps. */
    private static final int RECENT = 4;

    private static final class Entry extends WeakReference<Object> implements Identity {
        final int hash;
        final long id;
        final long epoch;
        private volatile H handle;
        volatile boolean linked;

        Entry(Object object, long id, long epoch) {
            super(object, COLLECTED);
            this.hash = System.identityHashCode(object);
            this.id = id;
            this.epoch = epoch;
        }

        /** Built lazily: {@link #adopt} never reads handle metadata, so host returns skip it. */
        H handle(Object object) {
            H h = handle;
            if (h != null) return h;
            synchronized (this) {
                if (handle == null) {
                    String enumName = object instanceof Enum<?> e ? e.name() : null;
                    String classLit = object instanceof Class<?> c ? c.getName().replace('.', '/') : null;
                    handle = new H(id, object.getClass().getName().replace('.', '/'), enumName,
                            Lambdas.keyOf(object), classLit);
                }
                return handle;
            }
        }

        public int hashCode() { return hash; }
        public boolean equals(Object other) { return this == other || refersToSameObject(other); }
    }

    private static final class Slot {
        int generation;
        Entry live;
    }

    private static Entry entry(Object object) {
        Lookup key = LOOKUP.get();
        long currentEpoch = tableEpoch;
        if (key.epoch != currentEpoch) {
            for (int i = 0; i < key.used; i++) key.recent[i] = null;
            key.used = 0;
            key.epoch = currentEpoch;
        }
        if (reaper != null) {
            for (int at = 0; at < key.used; at++) {
                Entry cached = key.recent[at];
                if (cached.get() == object) {
                    // A hit that is not the most recent entry moves to the front.
                    System.arraycopy(key.recent, 0, key.recent, 1, at);
                    key.recent[0] = cached;
                    return cached;
                }
            }
        }
        synchronized (HANDLE_LOCK) {
            if (reaper == null) throw new Refused("no active bridge context");
            long lockedEpoch = tableEpoch;
            if (key.epoch != lockedEpoch) {
                for (int i = 0; i < key.used; i++) key.recent[i] = null;
                key.used = 0;
                key.epoch = lockedEpoch;
            }
            key.object = object;
            Entry e;
            try {
                e = IDS.get(key);
            } finally {
                key.object = null;
            }
            if (e != null) {
                return key.remember(e);
            }

            int index = FREE.isEmpty() ? OBJECTS.size() : FREE.removeFirst();
            Slot slot;
            if (index == OBJECTS.size()) {
                slot = new Slot();
                OBJECTS.add(slot);
            } else {
                slot = OBJECTS.get(index);
                slot.generation++;
            }
            long id = ((long) slot.generation << 32) | index;
            e = new Entry(object, id, lockedEpoch);
            slot.live = e;
            IDS.put(e, e);
            return key.remember(e);
        }
    }

    private static void reap() {
        while (isReaper()) {
            Entry e;
            try {
                e = (Entry) COLLECTED.remove();
            } catch (InterruptedException ignored) {
                continue;
            }
            boolean stale;
            synchronized (HANDLE_LOCK) {
                stale = e.epoch != tableEpoch;
                if (!stale) IDS.remove(e);
            }
            if (stale) continue;
            // Native calls may themselves consult the identity table.
            try {
                release(e.id);
            } catch (Refused shutdown) {
                // Admission also closes between installations. Only scope exit retires us.
                continue;
            }
            synchronized (HANDLE_LOCK) {
                if (e.epoch != tableEpoch) continue;
                int index = (int) e.id;
                if (index > 0 && index < OBJECTS.size()) {
                    Slot slot = OBJECTS.get(index);
                    if (slot.live == e) {
                        slot.live = null;
                        // A slot whose generation reached Integer.MAX_VALUE is retired permanently
                        // so packed handle IDs ((long) generation << 32) | index never go negative.
                        if (slot.generation != Integer.MAX_VALUE) FREE.addLast(index);
                    }
                }
            }
        }
    }

    private static boolean isReaper() {
        return Thread.currentThread() == reaper;
    }

    /** How many objects the identity table still tracks, for a test that it stays bounded. */
    static int identityEntries() {
        synchronized (HANDLE_LOCK) {
            return IDS.size();
        }
    }

    private static native long bindHandle(H handle);
    private static native long bindReceiver(H handle);
    private static native void release(long id);

    /** Link a reference lane. Callers must fence the original object after using the ID. */
    public static long linkHandle(Object object) {
        if (object == null) return 0;
        requireAdmitted();
        Entry e = entry(object);
        try {
            if (!e.linked) {
                bindHandle(e.handle(object));
                e.linked = true;
            }
            return e.id;
        } finally {
            Reference.reachabilityFence(object);
        }
    }

    /**
     * Link a constructor's {@code this} receiver on the lane ABI. Mirrors the boxed path's
     * {@code decode_constructor_receiver}: admits a freshly allocated exact-shim instance while
     * keeping {@link #linkHandle} closed against stale cross-session exact shims.
     */
    public static long linkReceiver(Object object) {
        if (object == null) return 0;
        requireAdmitted();
        Entry e = entry(object);
        try {
            if (!e.linked) {
                bindReceiver(e.handle(object));
                e.linked = true;
            }
            return e.id;
        } finally {
            Reference.reachabilityFence(object);
        }
    }

    /**
     * Install the Java side of a handle whose Decaf value Rust is binding right now. The
     * identity entry is created linked, so nothing calls a native for it.
     *
     * <p>Public for loaders that run inside a Rust-initiated JNI call, such as a
     * lifecycle helper. The caller must be that call: Rust owns the bridge until its native
     * returns, and the returned ID is not usable until Rust has bound the value to it.
     */
    public static long adopt(Object object) {
        Entry e = entry(object);
        e.linked = true;
        return e.id;
    }

    /** Called by Rust after {@link #metadata} + mint succeeds on the boxed path. */
    static long markLinked(long id) {
        synchronized (HANDLE_LOCK) {
            int slot = (int) id;
            if (slot > 0 && slot < OBJECTS.size()) {
                Entry e = OBJECTS.get(slot).live;
                if (e != null && e.id == id) e.linked = true;
            }
        }
        return id;
    }

    /** Called by Rust. A collected or superseded handle has no Java referent. */
    static Object object(long id) {
        synchronized (HANDLE_LOCK) {
            int slot = (int) id;
            if (slot <= 0 || slot >= OBJECTS.size()) return null;
            Entry e = OBJECTS.get(slot).live;
            return e != null && e.id == id ? e.get() : null;
        }
    }

    /** Boxed shim compatibility path. Keep the original reference live in the JNI frame. */
    public static Object arg(Object object) {
        return object;
    }

    /** Get metadata while the JNI caller still holds the original object. */
    static H metadata(Object object) {
        return entry(object).handle(object);
    }

    /** The box classes, in the order a native decodes them. */
    private static final Map<Class<?>, Integer> BOXES = Map.of(
            Integer.class, 1, Long.class, 2, Double.class, 3, Float.class, 4,
            Boolean.class, 5, Short.class, 6, Byte.class, 7, Character.class, 8);
    /** {@link #describe} asks for a value to be minted. */
    static final int MINT = -16;

    /**
     * For a native that decodes an object, in one call: a linked handle's ID,
     * {@code -1} to {@code -8} for a box of the class at that position in
     * {@link #BOXES}, or {@link #MINT} when the object still needs a value.
     */
    static long describe(Object object) {
        Integer box = BOXES.get(object.getClass());
        if (box != null) return -box;
        Entry e = entry(object);
        return e.linked ? e.id : MINT;
    }

    // ---- answers back to primitives ----------------------------------------------------------

    public static int unI(Object o) {
        if (o instanceof Integer i) return i;
        if (o instanceof Boolean b) return b ? 1 : 0;
        if (o instanceof Character c) return c;
        if (o instanceof Short s) return s;
        if (o instanceof Byte b) return b;
        throw refuse("int answer " + o);
    }

    public static boolean unZ(Object o) {
        return unI(o) != 0;
    }

    public static long unJ(Object o) {
        if (o instanceof Long l) return l;
        if (o instanceof Integer i) return i;
        throw refuse("long answer " + o);
    }

    public static double unD(Object o) {
        if (o instanceof Double d) return d;
        if (o instanceof Float f) return f;
        throw refuse("double answer " + o);
    }

    public static float unF(Object o) {
        if (o instanceof Double d) return (float) (double) d;
        if (o instanceof Float f) return f;
        throw refuse("float answer " + o);
    }

    /**
     * Put/static-put of a shim field: Decaf's host owns no writable model for these, except for
     * a mod initializer that clears {@code SharedConstants.CHECK_DATA_FIXER_SCHEMA} and puts it
     * back ({@code bridge/schema_flag.rs}).
     */
    public static void putStatic(int member, Object value) {
        if (value instanceof Boolean on && storeSchemaFlag(member, on, SchemaFlag.initializer())) return;
        throw refuse("putstatic member " + member);
    }

    /**
     * Whether the session takes this store. False for every other member, and uncounted: the
     * caller refuses. {@code initializer} is the storing mod class, "" when it is other code.
     */
    private static native boolean storeSchemaFlag(int member, boolean value, String initializer);

    public static void putField(int member, Object receiver, Object value) {
        throw refuse("putfield member " + member);
    }
}

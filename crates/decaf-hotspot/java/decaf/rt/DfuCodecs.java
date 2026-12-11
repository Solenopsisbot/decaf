package decaf.rt;

import java.lang.classfile.ClassFile;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Constructor;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.Optional;
import java.util.function.BiFunction;
import java.util.function.Function;
import java.util.function.IntFunction;
import java.util.function.Supplier;
import java.util.function.ToIntFunction;
import java.util.stream.IntStream;

/**
 * Builds exact parent-loader DataFixerUpper {@code Codec}/{@code MapCodec} instances and
 * verified MC 26.3 codec-shim instances whose runtime behaviour (exact class, {@code toString},
 * {@code equals}/{@code hashCode}, {@code Lifecycle}, combinators, and {@code encode}/{@code decode}
 * or lazy-counted refusal on unmodelled inner leaves) matches Minecraft 26.3 without approximation.
 *
 * <p>Uses reflection over {@code com.mojang.serialization.*} so minimal test harnesses that
 * compile {@code decaf.rt} without {@code datafixerupper} on the {@code javac} classpath continue
 * to compile; when DFU or the target game shim is absent at runtime, {@link #isAvailable} /
 * {@link #isFactoryAvailable} returns {@code false} and the bridge falls back to the counted #705
 * placeholder.
 * <p>Identity rule: anything MC 26.3 creates once per JVM run (a static {@code final} base codec,
 * a non-capturing method reference / lambda such as {@code Weighted::new} or
 * {@code ByteBufCodecs.list()}, or the hidden class backing a capturing {@code invokedynamic} call
 * site such as {@code Registry.referenceHolderWithLifecycle} or {@code ByteBufCodecs.list(int)}) is
 * created at most once per {@link ModClassLoader} session inside {@link SessionState} and never
 * cached across sessions. Every owner-named hidden lambda is defined via
 * {@code MethodHandles.privateLookupIn(ownerCls, MethodHandles.lookup())
 * .defineHiddenClass(bytes, false, ClassOption.NESTMATE)} with no synthetic named host class.
 *
 * <p>Per-codec session-identity audit (MC 26.3 oracle vs {@code DfuCodecs}):
 * <ul>
 *   <li>{@code IntProviders.CODEC}: static once; prints {@code Registry$$Lambda} (shared class via
 *       {@code registryLifecycleFnCtor}, 1 instance x2) + DFU {@code Function$$Lambda} x2.</li>
 *   <li>{@code IntProviders.NON_NEGATIVE_CODEC}, {@code POSITIVE_CODEC}: static once, wrap cached
 *       {@code IntProviders.CODEC} (pinned in Rust {@code dfu_static_codecs}).</li>
 *   <li>{@code IntProviders.codec(a,b)}: fresh per call over cached {@code IntProviders.CODEC}.</li>
 *   <li>{@code IntProviders.validateCodec(a,b,c)}: fresh per call; no printed lambda identity.</li>
 *   <li>{@code ItemStackTemplate.CODEC}: static once (Rust pin); prints {@code ItemStackTemplate$$Lambda}
 *       ({@code itemStackTemplateFn3Ctor}), {@code Registry$$Lambda} (shared class via
 *       {@code registryLifecycleFnCtor}, 1 instance x4), {@code DataComponentPatch$$Lambda}
 *       ({@code dataComponentPatchFnCtor}).</li>
 *   <li>{@code BlockPredicate.CODEC}: static once ({@code blockPredicateCodec} + Rust pin); prints
 *       {@code Registry$$Lambda} (shared class via {@code registryLifecycleFnCtor}, 1 instance x2)
 *       + DFU {@code Function$$Lambda} x2.</li>
 *   <li>{@code Recipe$CommonInfo.MAP_CODEC}: static once (Rust pin); prints {@code CommonInfo$$Lambda}
 *       ({@code commonInfoCtorFnCtor}).</li>
 *   <li>{@code EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL}: static once (Rust pin); prints
 *       {@code EnvironmentAttributeMap$$Lambda} ({@code envAttrMapSupplierCtor}).</li>
 *   <li>{@code Weighted.codec(Codec|MapCodec)}: fresh codec per call; non-capturing
 *       {@code Weighted::new} singleton cached once per session ({@code weightedMaker}).</li>
 *   <li>{@code Identifier.CODEC}, {@code Vec3i.CODEC}, {@code ExtraCodecs.NON_NEGATIVE_INT}: static
 *       once (Java-cached + Rust pin); no printed lambda identity.</li>
 *   <li>{@code Vec3i.offsetCodec}, {@code ResourceKey.codec}: fresh per call over cached base.</li>
 *   <li>{@code ExtraCodecs.intRange}, {@code nonEmptyList}, {@code idResolverCodec} x2: fresh per
 *       call; no printed lambda identity.</li>
 *   <li>{@code RegistryCodecs.holderSet}, {@code HolderSetCodec.create}: fresh bare shim per call
 *       (object identity {@code toString}).</li>
 *   <li>{@code Ingredient.CODEC}, {@code SpawnerData.CODEC}, {@code ComponentSerialization.CODEC},
 *       {@code Decoration.CODEC}, {@code BlockPos.CODEC}, {@code ExtraCodecs.POSITIVE_INT}: static
 *       once via Rust pin; never nested inside another modelled codec.</li>
 *   <li>{@code StreamCodec#apply(CodecOperation)}: stateless virtual dispatch.</li>
 *   <li>{@code ByteBufCodecs.list()}: non-capturing lambda; single {@code ByteBufCodecs$$Lambda}
 *       instance per session ({@code byteBufListOp}).</li>
 *   <li>{@code ByteBufCodecs.list(int)}, {@code collection(IntFunction[,int])},
 *       {@code fixedSizeList(int)}, {@code fixedSizeCollection(IntFunction,int)}: capturing
 *       lambdas; 1 hidden {@code ByteBufCodecs$$Lambda} class per callsite per session
 *       ({@code byteBuf*Ctor}), fresh instance per call.</li>
 *   <li>{@code SinglePoolElement.TEMPLATE_CODEC} / {@code templateCodec()}: static
 *       {@code TEMPLATE_CODEC} cached once per session ({@code singlePoolElementTemplateCodec},
 *       {@code singlePoolElementEncoderCtor}); fresh {@code RecordCodecBuilder} per call.</li>
 *   <li>{@code StructureTemplatePool$Projection.CODEC} / {@code StructurePoolElement.projectionCodec()}:
 *       static {@code EnumCodec} cached once per session ({@code projectionCodec}); fresh
 *       {@code RecordCodecBuilder} per call.</li>
 *   <li>{@code LiquidSettings.CODEC} / {@code SinglePoolElement.overrideLiquidSettingsCodec()}:
 *       static {@code StringRepresentableCodec} cached once per session ({@code liquidSettingsCodec});
 *       fresh {@code RecordCodecBuilder} per call.</li>
 *   <li>{@code SinglePoolElement.processorsCodec()}: fresh {@code RecordCodecBuilder} per call over
 *       lazy-refusing leaf (never invents {@code toString()}).</li>
 * </ul>
 */
public final class DfuCodecs {
    private static final String REGISTRY = "net/minecraft/core/Registry";
    private static final String DATA_COMPONENT_PATCH = "net/minecraft/core/component/DataComponentPatch";
    private static final String COMMON_INFO = "net/minecraft/world/item/crafting/Recipe$CommonInfo";
    private static final String INGREDIENT = "net/minecraft/world/item/crafting/Ingredient";
    private static final String ITEM_STACK_TEMPLATE = "net/minecraft/world/item/ItemStackTemplate";
    private static final String COMPONENT_SERIALIZATION = "net/minecraft/network/chat/ComponentSerialization";
    private static final String DECORATION = "net/minecraft/world/level/levelgen/GenerationStep$Decoration";
    private static final String SPAWNER_DATA = "net/minecraft/world/level/biome/MobSpawnSettings$SpawnerData";
    private static final String ENV_ATTR_MAP = "net/minecraft/world/attribute/EnvironmentAttributeMap";
    private static final String HOLDER_SET_CODEC = "net/minecraft/core/registries/codec/HolderSetCodec";
    private static final String ENUM_CODEC = "net/minecraft/util/StringRepresentable$EnumCodec";
    private static final String WEIGHTED = "net/minecraft/util/random/Weighted";
    private static final String INT_PROVIDERS = "net/minecraft/util/valueproviders/IntProviders";
    private static final String INT_PROVIDER = "net/minecraft/util/valueproviders/IntProvider";
    private static final String CONSTANT_INT = "net/minecraft/util/valueproviders/ConstantInt";
    private static final String VEC3I = "net/minecraft/core/Vec3i";
    private static final String RESOURCE_KEY = "net/minecraft/resources/ResourceKey";
    private static final String BLOCK_PREDICATE =
            "net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate";
    private static final String SINGLE_POOL_ELEMENT =
            "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement";
    private static final String STRUCTURE_POOL_ELEMENT =
            "net/minecraft/world/level/levelgen/structure/pools/StructurePoolElement";
    private static final String PROJECTION =
            "net/minecraft/world/level/levelgen/structure/pools/StructureTemplatePool$Projection";
    private static final String LIQUID_SETTINGS =
            "net/minecraft/world/level/levelgen/structure/templatesystem/LiquidSettings";
    private static final String STRING_REPRESENTABLE_CODEC =
            "net/minecraft/util/StringRepresentable$StringRepresentableCodec";
    private static final String STREAM_CODEC = "net/minecraft/network/codec/StreamCodec";
    private static final String CODEC_OPERATION =
            "net/minecraft/network/codec/StreamCodec$CodecOperation";
    private static final String BYTE_BUF_CODECS = "net/minecraft/network/codec/ByteBufCodecs";

    private static final class SessionState {
        Object identifierCodec;
        Object vec3iCodec;
        Object nonNegativeIntCodec;
        Object intProvidersCodec;
        Object blockPredicateCodec;
        Object singlePoolElementTemplateCodec;
        Object projectionCodec;
        Object liquidSettingsCodec;
        BiFunction<Object, Object, Object> weightedMaker;
        Object byteBufListOp;
        MethodHandle byteBufListBoundedCtor;
        MethodHandle byteBufCollectionOpCtor;
        MethodHandle byteBufCollectionBoundedOpCtor;
        MethodHandle byteBufFixedSizeListCtor;
        MethodHandle byteBufFixedSizeCollectionOpCtor;
        MethodHandle registryLifecycleFnCtor;
        MethodHandle dataComponentPatchFnCtor;
        MethodHandle commonInfoCtorFnCtor;
        MethodHandle envAttrMapSupplierCtor;
        MethodHandle itemStackTemplateFn3Ctor;
        MethodHandle singlePoolElementEncoderCtor;
    }

    private record SessionSlot(ClassLoader loader, SessionState state) {}

    /**
     * Single-session cache for the active {@link Driver#loader}, cleared by {@link #resetSession()}
     * at every {@code Driver.open} / {@code Entrypoints.open}. Today there is one JVM and one
     * active {@code Driver.loader} at a time; if a second concurrent loader (such as a future H10
     * client pass with its own loader alongside an integrated server) is introduced, key state per
     * calling session instead of a single slot.
     */
    private static volatile SessionSlot activeSession;
    private static final Object SESSION_LOCK = new Object();

    private DfuCodecs() {}

    /** Drop all per-session cached codecs and owner lambdas when a new launch opens. */
    public static void resetSession() {
        synchronized (SESSION_LOCK) {
            activeSession = null;
        }
    }

    private static SessionState session() {
        ClassLoader loader = Driver.loader;
        if (loader == null) {
            return new SessionState();
        }
        SessionSlot slot = activeSession;
        if (slot != null && slot.loader() == loader) {
            return slot.state();
        }
        synchronized (SESSION_LOCK) {
            slot = activeSession;
            if (slot != null && slot.loader() == loader) {
                return slot.state();
            }
            SessionState fresh = new SessionState();
            activeSession = new SessionSlot(loader, fresh);
            return fresh;
        }
    }

    /**
     * Returns whether {@link #build(String, String)} can materialize the exact parent-loader DFU
     * {@code Codec}/{@code MapCodec} for {@code (owner, name)} in this JVM/session (real DFU
     * present on parent loader and any required target shim methods present without initializing
     * the shim).
     */
    public static boolean isAvailable(String owner, String name) {
        if (owner == null || name == null) return false;
        try {
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
            if ("com/mojang/serialization/Codec".equals(owner)) {
                return switch (name) {
                    case "BOOL", "BYTE", "SHORT", "INT", "LONG", "FLOAT", "DOUBLE",
                         "STRING", "BYTE_BUFFER", "INT_STREAM", "LONG_STREAM",
                         "PASSTHROUGH", "EMPTY" -> codecCls.getField(name).get(null) != null;
                    default -> false;
                };
            }
            Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
            dataResultCls.getMethod("success", Object.class);
            dataResultCls.getMethod("error", Supplier.class);
            if ("net/minecraft/util/ExtraCodecs".equals(owner)) {
                if (!"NON_NEGATIVE_INT".equals(name) && !"POSITIVE_INT".equals(name)) {
                    return false;
                }
                codecCls.getField("INT");
                codecCls.getMethod("validate", Function.class);
                return true;
            }
            if ("net/minecraft/resources/Identifier".equals(owner) && "CODEC".equals(name)) {
                if (Driver.loader == null) return false;
                Class<?> idCls = Driver.classFor("net/minecraft/resources/Identifier");
                if (idCls == null) return false;
                idCls.getMethod("parse", String.class);
                codecCls.getField("STRING");
                codecCls.getMethod("comapFlatMap", Function.class, Function.class);
                codecCls.getMethod("stable");
                return true;
            }
            if ("net/minecraft/core/BlockPos".equals(owner) && "CODEC".equals(name)) {
                if (Driver.loader == null) return false;
                Class<?> posCls = Driver.classFor("net/minecraft/core/BlockPos");
                if (posCls == null) return false;
                posCls.getConstructor(int.class, int.class, int.class);
                posCls.getMethod("getX");
                posCls.getMethod("getY");
                posCls.getMethod("getZ");
                codecCls.getField("INT_STREAM");
                codecCls.getMethod("comapFlatMap", Function.class, Function.class);
                codecCls.getMethod("stable");
                dataResultCls.getMethod("error", Supplier.class, Object.class);
                return true;
            }
            if (COMMON_INFO.equals(owner) && "MAP_CODEC".equals(name)) {
                if (Driver.loader == null) return false;
                Class<?> ciCls = Driver.classFor(COMMON_INFO);
                if (ciCls == null) return false;
                ciCls.getConstructor(boolean.class);
                ciCls.getMethod("showNotification");
                codecCls.getField("BOOL");
                codecCls.getMethod("optionalFieldOf", String.class, Object.class);
                requireRecordCodecBuilderP1(parent);
                return true;
            }
            if (DECORATION.equals(owner) && "CODEC".equals(name)) {
                return isShimCodecAvailable(ENUM_CODEC, codecCls, parent);
            }
            if (INGREDIENT.equals(owner) && "CODEC".equals(name)) {
                if (!isShimCodecAvailable(HOLDER_SET_CODEC, codecCls, parent)) return false;
                codecCls.getMethod("validate", Function.class);
                codecCls.getMethod("xmap", Function.class, Function.class);
                return true;
            }
            if (SPAWNER_DATA.equals(owner) && "CODEC".equals(name)) {
                if (Driver.loader == null) return false;
                if (Driver.classFor(SPAWNER_DATA) == null) return false;
                codecCls.getMethod("fieldOf", String.class);
                requireRecordCodecBuilderP2(parent);
                return true;
            }
            if (ENV_ATTR_MAP.equals(owner) && "CODEC_ONLY_POSITIONAL".equals(name)) {
                if (Driver.loader == null) return false;
                if (Driver.classFor(ENV_ATTR_MAP) == null) return false;
                codecCls.getMethod("lazyInitialized", Supplier.class);
                codecCls.getMethod("validate", Function.class);
                return true;
            }
            if (ITEM_STACK_TEMPLATE.equals(owner) && "CODEC".equals(name)) {
                return isItemStackTemplateCodecAvailable(codecCls, parent);
            }
            if (COMPONENT_SERIALIZATION.equals(owner) && "CODEC".equals(name)) {
                codecCls.getMethod("recursive", String.class, Function.class);
                return true;
            }
            if (INT_PROVIDERS.equals(owner)
                    && ("CODEC".equals(name) || "NON_NEGATIVE_CODEC".equals(name) || "POSITIVE_CODEC".equals(name))) {
                return isIntProvidersCodecAvailable(codecCls, parent);
            }
            if (VEC3I.equals(owner) && "CODEC".equals(name)) {
                return isVec3iCodecAvailable(codecCls, dataResultCls);
            }
            if (BLOCK_PREDICATE.equals(owner) && "CODEC".equals(name)) {
                return isBlockPredicateCodecAvailable(codecCls, parent);
            }
            if (SINGLE_POOL_ELEMENT.equals(owner) && "TEMPLATE_CODEC".equals(name)) {
                return isSinglePoolElementTemplateCodecAvailable(codecCls, parent);
            }
            if (PROJECTION.equals(owner) && "CODEC".equals(name)) {
                return isShimCodecAvailable(ENUM_CODEC, codecCls, parent);
            }
            if (LIQUID_SETTINGS.equals(owner) && "CODEC".equals(name)) {
                return isShimCodecAvailable(STRING_REPRESENTABLE_CODEC, codecCls, parent);
            }
            return false;
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /**
     * Returns whether the named JVM-side DFU factory can execute in this JVM/session without
     * initializing any shim class.
     */
    public static boolean isFactoryAvailable(String kind) {
        if (kind == null) return false;
        try {
            if ("streamCodecApply".equals(kind)) {
                if (Driver.loader == null) return false;
                Class<?> scCls = Driver.classFor(STREAM_CODEC);
                Class<?> opCls = Driver.classFor(CODEC_OPERATION);
                if (scCls == null || opCls == null) return false;
                opCls.getMethod("apply", scCls);
                return true;
            }
            if ("byteBufList".equals(kind)
                    || "byteBufListBounded".equals(kind)
                    || "byteBufCollectionOp".equals(kind)
                    || "byteBufCollectionBoundedOp".equals(kind)) {
                return isByteBufCollectionOpAvailable(false);
            }
            if ("byteBufFixedSizeList".equals(kind) || "byteBufFixedSizeCollectionOp".equals(kind)) {
                return isByteBufCollectionOpAvailable(true);
            }
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
            if ("holderSetCodec".equals(kind)) {
                if (!isShimCodecAvailable(HOLDER_SET_CODEC, codecCls, parent)) return false;
                codecCls.getMethod("listOf");
                codecCls.getMethod("either", codecCls, codecCls);
                codecCls.getMethod("xmap", Function.class, Function.class);
                return true;
            }
            Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
            dataResultCls.getMethod("success", Object.class);
            dataResultCls.getMethod("error", Supplier.class);
            return switch (kind) {
                case "idResolverCodec" -> {
                    codecCls.getMethod("flatXmap", Function.class, Function.class);
                    yield true;
                }
                case "idResolverCodecInt" -> {
                    codecCls.getField("INT");
                    codecCls.getMethod("flatXmap", Function.class, Function.class);
                    yield true;
                }
                case "intRange" -> {
                    codecCls.getField("INT");
                    codecCls.getMethod("validate", Function.class);
                    yield true;
                }
                case "weightedCodecFromMapCodec", "weightedCodecFromCodec" -> {
                    if (Driver.loader == null) yield false;
                    Class<?> weightedCls = Driver.classFor(WEIGHTED);
                    if (weightedCls == null) yield false;
                    weightedCls.getConstructor(Object.class, int.class);
                    weightedCls.getMethod("value");
                    weightedCls.getMethod("weight");
                    codecCls.getField("INT");
                    codecCls.getMethod("validate", Function.class);
                    codecCls.getMethod("fieldOf", String.class);
                    requireRecordCodecBuilderP2(parent);
                    yield true;
                }
                case "intProvidersCodec" -> isIntProvidersCodecAvailable(codecCls, parent);
                case "intProvidersValidateCodec" -> {
                    if (Driver.loader == null) yield false;
                    Class<?> ipCls = Driver.classFor(INT_PROVIDER);
                    if (ipCls == null) yield false;
                    ipCls.getMethod("minInclusive");
                    ipCls.getMethod("maxInclusive");
                    codecCls.getMethod("validate", Function.class);
                    yield true;
                }
                case "vec3iOffsetCodec" -> {
                    if (!isVec3iCodecAvailable(codecCls, dataResultCls)) yield false;
                    codecCls.getMethod("validate", Function.class);
                    yield true;
                }
                case "nonEmptyList" -> {
                    codecCls.getMethod("validate", Function.class);
                    yield true;
                }
                case "resourceKeyCodec" -> {
                    if (Driver.loader == null) yield false;
                    Class<?> idCls = Driver.classFor("net/minecraft/resources/Identifier");
                    Class<?> rkCls = Driver.classFor(RESOURCE_KEY);
                    if (idCls == null || rkCls == null) yield false;
                    idCls.getMethod("parse", String.class);
                    rkCls.getMethod("create", rkCls, idCls);
                    rkCls.getMethod("identifier");
                    codecCls.getField("STRING");
                    codecCls.getMethod("comapFlatMap", Function.class, Function.class);
                    codecCls.getMethod("stable");
                    codecCls.getMethod("xmap", Function.class, Function.class);
                    yield true;
                }
                case "singlePoolElementTemplateCodec" -> {
                    if (!isSinglePoolElementTemplateCodecAvailable(codecCls, parent)) yield false;
                    codecCls.getMethod("fieldOf", String.class);
                    Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
                    mapCodecCls.getMethod("forGetter", Function.class);
                    yield true;
                }
                case "singlePoolElementProcessorsCodec" -> {
                    if (Driver.loader == null) yield false;
                    if (Driver.classFor(SINGLE_POOL_ELEMENT) == null) yield false;
                    codecCls.getMethod("fieldOf", String.class);
                    Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
                    mapCodecCls.getMethod("forGetter", Function.class);
                    yield true;
                }
                case "singlePoolElementOverrideLiquidSettingsCodec" -> {
                    if (!isShimCodecAvailable(STRING_REPRESENTABLE_CODEC, codecCls, parent)) yield false;
                    codecCls.getMethod("optionalFieldOf", String.class);
                    Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
                    mapCodecCls.getMethod("forGetter", Function.class);
                    yield true;
                }
                case "structurePoolElementProjectionCodec" -> {
                    if (!isShimCodecAvailable(ENUM_CODEC, codecCls, parent)) yield false;
                    Class<?> speCls = Driver.classFor(STRUCTURE_POOL_ELEMENT);
                    if (speCls == null) yield false;
                    speCls.getMethod("getProjection");
                    codecCls.getMethod("fieldOf", String.class);
                    Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
                    mapCodecCls.getMethod("forGetter", Function.class);
                    yield true;
                }
                default -> false;
            };
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /**
     * Returns the exact parent-loader DFU {@code Codec}/{@code MapCodec} (or verified codec shim)
     * for {@code (owner, name)}, or {@code null} when unavailable.
     */
    public static Object build(String owner, String name) {
        if (owner == null || name == null) return null;
        try {
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
            if ("com/mojang/serialization/Codec".equals(owner)) {
                return switch (name) {
                    case "BOOL", "BYTE", "SHORT", "INT", "LONG", "FLOAT", "DOUBLE",
                         "STRING", "BYTE_BUFFER", "INT_STREAM", "LONG_STREAM",
                         "PASSTHROUGH", "EMPTY" -> codecCls.getField(name).get(null);
                    default -> null;
                };
            }
            Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
            if ("net/minecraft/util/ExtraCodecs".equals(owner)) {
                return switch (name) {
                    case "NON_NEGATIVE_INT" -> getOrBuildNonNegativeIntCodec(codecCls, dataResultCls);
                    case "POSITIVE_INT" -> boundedIntCodec(
                            codecCls, dataResultCls, 1, Integer.MAX_VALUE, "Value must be positive: ");
                    default -> null;
                };
            }
            if ("net/minecraft/resources/Identifier".equals(owner) && "CODEC".equals(name)) {
                return getOrBuildIdentifierCodec(codecCls, dataResultCls);
            }
            if ("net/minecraft/core/BlockPos".equals(owner) && "CODEC".equals(name)) {
                return buildBlockPosCodec(codecCls, dataResultCls);
            }
            if (COMMON_INFO.equals(owner) && "MAP_CODEC".equals(name)) {
                return buildCommonInfoMapCodec(codecCls, parent);
            }
            if (DECORATION.equals(owner) && "CODEC".equals(name)) {
                return allocateShimCodec(ENUM_CODEC, codecCls, parent);
            }
            if (INGREDIENT.equals(owner) && "CODEC".equals(name)) {
                return buildIngredientCodec(codecCls, parent);
            }
            if (SPAWNER_DATA.equals(owner) && "CODEC".equals(name)) {
                return buildSpawnerDataMapCodec(codecCls, parent);
            }
            if (ENV_ATTR_MAP.equals(owner) && "CODEC_ONLY_POSITIONAL".equals(name)) {
                return buildLazyValidatedCodec(
                        codecCls, ENV_ATTR_MAP, "CODEC_ONLY_POSITIONAL", "Lcom/mojang/serialization/Codec;");
            }
            if (ITEM_STACK_TEMPLATE.equals(owner) && "CODEC".equals(name)) {
                return buildItemStackTemplateCodec(codecCls, dataResultCls, parent);
            }
            if (COMPONENT_SERIALIZATION.equals(owner) && "CODEC".equals(name)) {
                return buildLazyRecursiveCodec(
                        codecCls,
                        "Component",
                        COMPONENT_SERIALIZATION,
                        "CODEC",
                        "Lcom/mojang/serialization/Codec;");
            }
            if (INT_PROVIDERS.equals(owner)) {
                return switch (name) {
                    case "CODEC" -> getOrBuildIntProvidersCodec(codecCls, dataResultCls, parent);
                    case "NON_NEGATIVE_CODEC" -> intProvidersCodec(0, Integer.MAX_VALUE);
                    case "POSITIVE_CODEC" -> intProvidersCodec(1, Integer.MAX_VALUE);
                    default -> null;
                };
            }
            if (VEC3I.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildVec3iCodec(codecCls, dataResultCls);
            }
            if (BLOCK_PREDICATE.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildBlockPredicateCodec(codecCls, dataResultCls, parent);
            }
            if (SINGLE_POOL_ELEMENT.equals(owner) && "TEMPLATE_CODEC".equals(name)) {
                return getOrBuildSinglePoolElementTemplateCodec(codecCls, dataResultCls, parent);
            }
            if (PROJECTION.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildProjectionCodec(codecCls, parent);
            }
            if (LIQUID_SETTINGS.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildLiquidSettingsCodec(codecCls, parent);
            }
            return null;
        } catch (Throwable unavailable) {
            return null;
        }
    }

    // ---- JVM-side DFU factory implementations ---------------------------------------------

    /**
     * Exact MC 26.3 {@code ExtraCodecs.idResolverCodec(Codec<I>, Function<I, E>, Function<E, I>)}.
     */
    @SuppressWarnings("unchecked")
    public static Object idResolverCodec(Object codec, Object fromIdObj, Object toIdObj) throws Exception {
        if (codec == null) {
            throw new NullPointerException(
                    "Cannot invoke \"com.mojang.serialization.Codec.flatXmap(java.util.function.Function, java.util.function.Function)\" because \"value\" is null");
        }
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Method flatXmap = codecCls.getMethod("flatXmap", Function.class, Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Function<Object, Object> fromId = (Function<Object, Object>) fromIdObj;
        Function<Object, Object> toId = (Function<Object, Object>) toIdObj;

        Function<Object, Object> to = id -> {
            if (fromId == null) {
                throw new NullPointerException(
                        "Cannot invoke \"java.util.function.Function.apply(Object)\" because \"fromId\" is null");
            }
            Object element = fromId.apply(id);
            if (element == null) {
                Supplier<String> msg = () -> "Unknown element id: " + id;
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, element);
        };
        Function<Object, Object> from = element -> {
            if (toId == null) {
                throw new NullPointerException(
                        "Cannot invoke \"java.util.function.Function.apply(Object)\" because \"toId\" is null");
            }
            Object id = toId.apply(element);
            if (id == null) {
                Supplier<String> msg = () -> "Element with unknown id: " + element;
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, id);
        };
        return invokeUnwrapped(flatXmap, codec, to, from);
    }

    /**
     * Exact MC 26.3 {@code ExtraCodecs.idResolverCodec(ToIntFunction<E>, IntFunction<E>, int)}.
     */
    @SuppressWarnings("unchecked")
    public static Object idResolverCodecInt(Object toIntObj, Object fromIntObj, int unknownId) throws Exception {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Object intCodec = codecCls.getField("INT").get(null);
        Method flatXmap = codecCls.getMethod("flatXmap", Function.class, Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        ToIntFunction<Object> toInt = (ToIntFunction<Object>) toIntObj;
        IntFunction<Object> fromInt = (IntFunction<Object>) fromIntObj;

        Function<Object, Object> to = raw -> {
            if (fromInt == null) {
                throw new NullPointerException(
                        "Cannot invoke \"java.util.function.IntFunction.apply(int)\" because \"fromInt\" is null");
            }
            Integer id = (Integer) raw;
            Object element = fromInt.apply(id.intValue());
            if (element == null) {
                Supplier<String> msg = () -> "Unknown element id: " + id;
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, element);
        };
        Function<Object, Object> from = element -> {
            if (toInt == null) {
                throw new NullPointerException(
                        "Cannot invoke \"java.util.function.ToIntFunction.applyAsInt(Object)\" because \"toInt\" is null");
            }
            int id = toInt.applyAsInt(element);
            if (id == unknownId) {
                Supplier<String> msg = () -> "Element with unknown id: " + element;
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, Integer.valueOf(id));
        };
        return invokeUnwrapped(flatXmap, intCodec, to, from);
    }

    /**
     * Exact MC 26.3 {@code ExtraCodecs.intRange(int, int)}.
     */
    public static Object intRange(int minInclusive, int maxInclusive) throws Exception {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Object intCodec = codecCls.getField("INT").get(null);
        Method validate = codecCls.getMethod("validate", Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Function<Object, Object> checker = raw -> {
            Integer v = (Integer) raw;
            if (v.compareTo(minInclusive) >= 0 && v.compareTo(maxInclusive) <= 0) {
                return invokeUnwrapped(drSuccess, null, v);
            }
            Supplier<String> msg = () -> "Value must be within range [" + minInclusive + ";" + maxInclusive + "]: " + v;
            return invokeUnwrapped(drError, null, msg);
        };
        return invokeUnwrapped(validate, intCodec, checker);
    }

    /**
     * Exact MC 26.3 {@code Weighted.codec(Codec<E>)}: {@code codec(elementCodec.fieldOf("data"))}.
     */
    public static Object weightedCodecFromCodec(Object elementCodec) throws Throwable {
        if (elementCodec == null) {
            throw new NullPointerException(
                    "Cannot invoke \"com.mojang.serialization.Codec.fieldOf(String)\" because \"elementCodec\" is null");
        }
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);
        Object mapCodec = invokeUnwrapped(fieldOf, elementCodec, "data");
        return weightedCodecFromMapCodec(mapCodec);
    }

    /**
     * Exact MC 26.3 {@code Weighted.codec(MapCodec<E>)}:
     * {@code RecordCodecBuilder.create(i -> i.group(elementCodec.forGetter(Weighted::value), ExtraCodecs.NON_NEGATIVE_INT.fieldOf("weight").forGetter(Weighted::weight)).apply(i, Weighted::new))}.
     */
    public static Object weightedCodecFromMapCodec(Object elementCodec) throws Throwable {
        if (elementCodec == null) {
            throw new NullPointerException(
                    "Cannot invoke \"com.mojang.serialization.MapCodec.forGetter(java.util.function.Function)\" because \"elementCodec\" is null");
        }
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p2Cls = Class.forName("com.mojang.datafixers.Products$P2", true, parent);

        Class<?> weightedCls = Driver.classFor(WEIGHTED);
        if (weightedCls == null) return null;
        Constructor<?> ctor = weightedCls.getConstructor(Object.class, int.class);
        Method valueMethod = weightedCls.getMethod("value");
        Method weightMethod = weightedCls.getMethod("weight");

        Method rcbCreate = rcbCls.getMethod("create", Function.class);
        Method instGroup = instCls.getMethod("group", appCls, appCls);
        Method p2Apply = p2Cls.getMethod("apply", applicativeCls, BiFunction.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);

        Object nonNegInt = getOrBuildNonNegativeIntCodec(codecCls, dataResultCls);
        Object weightMapCodec = invokeUnwrapped(fieldOf, nonNegInt, "weight");

        Function<Object, Object> getValue = raw -> invokeUnwrapped(valueMethod, weightedCls.cast(raw));
        Function<Object, Object> getWeight = raw -> invokeUnwrapped(weightMethod, weightedCls.cast(raw));
        BiFunction<Object, Object, Object> makeWeighted = getOrBuildWeightedMaker(ctor);

        Function<Object, Object> builder = instance -> {
            Object f1 = invokeUnwrapped(forGetter, elementCodec, getValue);
            Object f2 = invokeUnwrapped(forGetter, weightMapCodec, getWeight);
            Object p2 = invokeUnwrapped(instGroup, instance, f1, f2);
            return invokeUnwrapped(p2Apply, p2, instance, makeWeighted);
        };
        return invokeUnwrapped(rcbCreate, null, builder);
    }

    /**
     * Allocates a fresh verified bare shim instance of {@code HolderSetCodec} via Rust's
     * {@code EXACT_SHIM_DFU_CODEC} gate, reproducing MC 26.3's eager calls into a mod-supplied
     * {@code elementCodec}:
     * <ul>
     *   <li>{@code mode == 2} ({@code HolderSetCodec.create}): runs {@code elementCodec.listOf()}
     *       (throwing the exact NPE on null) and, when {@code !disallowInline},
     *       {@code Codec.either(list, elementCodec).xmap(id, id)} (which eagerly evaluates
     *       {@code elementCodec.toString()}).</li>
     *   <li>{@code mode == 1} ({@code RegistryCodecs.holderSet(key, elementCodec[, disallowInline])}):
     *       when {@code !disallowInline && elementCodec != null}, evaluates
     *       {@code elementCodec.toString()} twice (matching {@code RegistryFileCodec#toString}
     *       inside {@code ListCodec} and {@code EitherCodec} in
     *       {@code ExtraCodecs.compactListCodec}).</li>
     *   <li>{@code mode == 0} ({@code RegistryCodecs.holderSet(key[, disallowInline])}): uses
     *       {@code RegistryFixedCodec} internally with no mod-supplied {@code elementCodec}.</li>
     * </ul>
     */
    public static Object holderSetCodec(int mode, Object elementCodec, boolean disallowInline) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        if (mode == 2) {
            if (elementCodec == null) {
                throw new NullPointerException(
                        "Cannot invoke \"com.mojang.serialization.Codec.listOf()\" because \"elementCodec\" is null");
            }
            Method listOf = codecCls.getMethod("listOf");
            Object listCodec = invokeUnwrapped(listOf, elementCodec);
            if (!disallowInline) {
                Method either = codecCls.getMethod("either", codecCls, codecCls);
                Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
                Object eitherCodec = invokeUnwrapped(either, null, listCodec, elementCodec);
                invokeUnwrapped(xmap, eitherCodec, Function.identity(), Function.identity());
            }
        } else if (mode == 1 && !disallowInline && elementCodec != null) {
            // Real RegistryCodecs.holderSet wraps elementCodec in RegistryFileCodec, then
            // HolderSetCodec.<init> runs ExtraCodecs.compactListCodec(fileCodec, fileCodec.listOf())
            // which formats EitherCodec[first=ListCodec[fileCodec], second=fileCodec] -> 2 toStrings.
            String.valueOf(elementCodec);
            String.valueOf(elementCodec);
        }
        return allocateShimCodec(HOLDER_SET_CODEC, codecCls, parent);
    }

    /**
     * Exact MC 26.3 {@code IntProviders.codec(int, int)}:
     * {@code validateCodec(minInclusive, maxInclusive, IntProviders.CODEC)}.
     */
    public static Object intProvidersCodec(int minInclusive, int maxInclusive) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Object base = getOrBuildIntProvidersCodec(codecCls, dataResultCls, parent);
        return intProvidersValidateCodec(minInclusive, maxInclusive, base);
    }

    /**
     * Exact MC 26.3 {@code IntProviders.validateCodec(int, int, Codec<T>)}.
     */
    public static Object intProvidersValidateCodec(
            int minInclusive, int maxInclusive, Object codec) throws Exception {
        if (codec == null) {
            throw new NullPointerException(
                    "Cannot invoke \"com.mojang.serialization.Codec.validate(java.util.function.Function)\" because \"codec\" is null");
        }
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Class<?> ipCls = Driver.classFor(INT_PROVIDER);
        if (ipCls == null) return null;
        Method minMethod = ipCls.getMethod("minInclusive");
        Method maxMethod = ipCls.getMethod("maxInclusive");
        Method validate = codecCls.getMethod("validate", Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);

        Function<Object, Object> checker = raw -> {
            Object provider = ipCls.cast(raw);
            int lo = (Integer) invokeUnwrapped(minMethod, provider);
            if (lo < minInclusive) {
                Supplier<String> msg = () -> {
                    int loNow = (Integer) invokeUnwrapped(minMethod, provider);
                    int hiNow = (Integer) invokeUnwrapped(maxMethod, provider);
                    return "Value provider too low: " + minInclusive + " [" + loNow + "-" + hiNow + "]";
                };
                return invokeUnwrapped(drError, null, msg);
            }
            int hi = (Integer) invokeUnwrapped(maxMethod, provider);
            if (hi > maxInclusive) {
                Supplier<String> msg = () -> {
                    int loNow = (Integer) invokeUnwrapped(minMethod, provider);
                    int hiNow = (Integer) invokeUnwrapped(maxMethod, provider);
                    return "Value provider too high: " + maxInclusive + " [" + loNow + "-" + hiNow + "]";
                };
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, provider);
        };
        return invokeUnwrapped(validate, codec, checker);
    }

    private static boolean isRegistryByNameLazyAvailable(Class<?> codecCls, ClassLoader parent) throws Exception {
        if (Driver.loader == null) return false;
        if (Driver.classFor(REGISTRY) == null) return false;
        Class<?> idCls = Driver.classFor("net/minecraft/resources/Identifier");
        if (idCls == null) return false;
        idCls.getMethod("parse", String.class);
        codecCls.getField("STRING");
        codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        codecCls.getMethod("stable");
        codecCls.getMethod("flatComapMap", Function.class, Function.class);
        Class<?> resultFnCls = Class.forName("com.mojang.serialization.Codec$ResultFunction", true, parent);
        codecCls.getMethod("mapResult", resultFnCls);
        return true;
    }

    private static boolean isIntProvidersCodecAvailable(Class<?> codecCls, ClassLoader parent) throws Exception {
        if (!isRegistryByNameLazyAvailable(codecCls, parent)) return false;
        Class<?> ipCls = Driver.classFor(INT_PROVIDER);
        Class<?> ciCls = Driver.classFor(CONSTANT_INT);
        if (ipCls == null || ciCls == null) return false;
        ipCls.getMethod("minInclusive");
        ipCls.getMethod("maxInclusive");
        ciCls.getMethod("of", int.class);
        ciCls.getMethod("value");
        codecCls.getField("INT");
        codecCls.getMethod("either", codecCls, codecCls);
        codecCls.getMethod("dispatch", Function.class, Function.class);
        codecCls.getMethod("xmap", Function.class, Function.class);
        codecCls.getMethod("validate", Function.class);
        Class<?> eitherCls = Class.forName("com.mojang.datafixers.util.Either", true, parent);
        eitherCls.getMethod("left", Object.class);
        eitherCls.getMethod("right", Object.class);
        eitherCls.getMethod("map", Function.class, Function.class);
        return true;
    }

    private static boolean isItemStackTemplateCodecAvailable(Class<?> codecCls, ClassLoader parent) throws Exception {
        if (!isRegistryByNameLazyAvailable(codecCls, parent)) return false;
        if (Driver.classFor(ITEM_STACK_TEMPLATE) == null) return false;
        if (Driver.classFor(DATA_COMPONENT_PATCH) == null) return false;
        codecCls.getField("INT");
        codecCls.getMethod("validate", Function.class);
        codecCls.getMethod("flatXmap", Function.class, Function.class);
        codecCls.getMethod("xmap", Function.class, Function.class);
        codecCls.getMethod("fieldOf", String.class);
        codecCls.getMethod("optionalFieldOf", String.class, Object.class);
        codecCls.getMethod("dispatchedMap", codecCls, Function.class);
        codecCls.getMethod("either", codecCls, codecCls);
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        mapCodecCls.getMethod("codec");
        requireRecordCodecBuilderP3(parent);
        return true;
    }

    /**
     * Builds the exact MC 26.3 {@code Registry.byNameCodec()} / {@code holderByNameCodec()} DFU
     * wrapper chain ({@code Identifier.CODEC.comapFlatMap(...).mapResult(WithLifecycle[Registry$$Lambda ...]).flatComapMap(...)})
     * whose decode/encode callbacks count and refuse {@code owner#name desc}.
     */
    private static Object buildRegistryByNameLazyCodec(
            Class<?> codecCls,
            Class<?> dataResultCls,
            ClassLoader parent,
            String owner,
            String name,
            String desc) throws Throwable {
        Object idCodec = getOrBuildIdentifierCodec(codecCls, dataResultCls);
        if (idCodec == null) return null;
        Method comapFlatMap = codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        Method flatComapMap = codecCls.getMethod("flatComapMap", Function.class, Function.class);
        Class<?> resultFnCls = Class.forName("com.mojang.serialization.Codec$ResultFunction", true, parent);
        Method mapResult = codecCls.getMethod("mapResult", resultFnCls);

        Function<Object, Object> refuseDecode = raw -> {
            throw Bridge.countAndRefuse(owner, name, desc, "com/mojang/serialization/Decoder#decode");
        };
        Function<Object, Object> refuseEncode = raw -> {
            throw Bridge.countAndRefuse(owner, name, desc, "com/mojang/serialization/Encoder#encode");
        };
        Function<Object, Object> regLc = newRegistryLifecycleFunction(refuseDecode);
        InvocationHandler withLcHandler = (proxy, method, args) -> {
            String mn = method.getName();
            if ("toString".equals(mn) && method.getParameterCount() == 0) {
                return "WithLifecycle[" + regLc + " " + regLc + "]";
            }
            if ("equals".equals(mn) && method.getParameterCount() == 1) {
                return proxy == args[0];
            }
            if ("hashCode".equals(mn) && method.getParameterCount() == 0) {
                return System.identityHashCode(proxy);
            }
            throw Bridge.countAndRefuse(owner, name, desc, "com/mojang/serialization/Codec$ResultFunction#" + mn);
        };
        Object withLifecycle = Proxy.newProxyInstance(
                resultFnCls.getClassLoader(), new Class<?>[] {resultFnCls}, withLcHandler);
        Object refCodec = invokeUnwrapped(comapFlatMap, idCodec, refuseDecode, refuseEncode);
        Object lcCodec = invokeUnwrapped(mapResult, refCodec, withLifecycle);
        return invokeUnwrapped(flatComapMap, lcCodec, refuseDecode, refuseEncode);
    }

    /**
     * Exact MC 26.3 {@code IntProviders.CODEC}:
     * {@code Codec.either(Codec.INT, BuiltInRegistries.INT_PROVIDER_TYPE.byNameCodec().dispatch(...)).xmap(...)}.
     * Produces the exact MC 26.3 {@code Codec$2} and {@code toString()} shape (including
     * {@code Registry$$Lambda} and {@code java.util.function.Function$$Lambda}); non-constant
     * registry lookup/encode counts and refuses {@code IntProviders#CODEC}.
     */
    private static Object buildIntProvidersCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        Class<?> ciCls = Driver.classFor(CONSTANT_INT);
        if (ciCls == null) return null;
        Method ciOf = ciCls.getMethod("of", int.class);
        Method ciValue = ciCls.getMethod("value");
        Class<?> eitherCls = Class.forName("com.mojang.datafixers.util.Either", true, parent);
        Method eitherLeft = eitherCls.getMethod("left", Object.class);
        Method eitherRight = eitherCls.getMethod("right", Object.class);
        Method eitherMap = eitherCls.getMethod("map", Function.class, Function.class);
        Object intCodec = codecCls.getField("INT").get(null);
        Method codecEither = codecCls.getMethod("either", codecCls, codecCls);
        Method dispatch = codecCls.getMethod("dispatch", Function.class, Function.class);
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);

        Object byName = buildRegistryByNameLazyCodec(
                codecCls, dataResultCls, parent, INT_PROVIDERS, "CODEC", "Lcom/mojang/serialization/Codec;");
        if (byName == null) return null;
        Function<Object, Object> refuseDispatch = raw -> {
            throw Bridge.countAndRefuse(
                    INT_PROVIDERS, "CODEC", "Lcom/mojang/serialization/Codec;", "com/mojang/serialization/Codec#dispatch");
        };
        Object dispatchCodec = invokeUnwrapped(dispatch, byName, refuseDispatch, refuseDispatch);
        Object eitherCodec = invokeUnwrapped(codecEither, null, intCodec, dispatchCodec);
        Function<Object, Object> makeConst = i -> invokeUnwrapped(ciOf, null, ((Integer) i).intValue());
        Function<Object, Object> toProvider = e -> invokeUnwrapped(eitherMap, e, makeConst, Function.identity());
        Function<Object, Object> fromProvider = p -> {
            if (ciCls.isInstance(p)) {
                Object v = invokeUnwrapped(ciValue, p);
                return invokeUnwrapped(eitherLeft, null, v);
            }
            return invokeUnwrapped(eitherRight, null, p);
        };
        return invokeUnwrapped(xmap, eitherCodec, toProvider, fromProvider);
    }

    /**
     * Exact MC 26.3 {@code ItemStackTemplate.CODEC}:
     * {@code Codec.withAlternative(MAP_CODEC.codec(), Item.CODEC, ItemStackTemplate::new)}.
     * Produces the exact MC 26.3 {@code Codec$2} and {@code toString()} shape
     * ({@code EitherCodec[first=RecordCodec[UnitDecoder[ItemStackTemplate$$Lambda/...] * Field[id: ...] * OptionalFieldCodec[count: ...] * OptionalFieldCodec[components: DispatchedMapCodec[... DataComponentPatch$$Lambda/...]]], second=...][xmapped]})
     * while counting and refusing {@code ItemStackTemplate#CODEC} on decode/encode.
     */
    private static Object buildItemStackTemplateCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p3Cls = Class.forName("com.mojang.datafixers.Products$P3", true, parent);
        Class<?> fn3Cls = Class.forName("com.mojang.datafixers.util.Function3", true, parent);

        Method validate = codecCls.getMethod("validate", Function.class);
        Method flatXmap = codecCls.getMethod("flatXmap", Function.class, Function.class);
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);
        Method optFieldOf = codecCls.getMethod("optionalFieldOf", String.class, Object.class);
        Method dispatchedMap = codecCls.getMethod("dispatchedMap", codecCls, Function.class);
        Method codecEither = codecCls.getMethod("either", codecCls, codecCls);
        Method mapToCodec = mapCodecCls.getMethod("codec");
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Method rcbMapCodec = rcbCls.getMethod("mapCodec", Function.class);
        Method instGroup = instCls.getMethod("group", appCls, appCls, appCls);
        Method p3Apply = p3Cls.getMethod("apply", applicativeCls, fn3Cls);

        Function<Object, Object> refuseDecode = raw -> {
            throw Bridge.countAndRefuse(
                    ITEM_STACK_TEMPLATE,
                    "CODEC",
                    "Lcom/mojang/serialization/Codec;",
                    "com/mojang/serialization/Decoder#decode");
        };
        Function<Object, Object> refuseEncode = raw -> {
            throw Bridge.countAndRefuse(
                    ITEM_STACK_TEMPLATE,
                    "CODEC",
                    "Lcom/mojang/serialization/Codec;",
                    "com/mojang/serialization/Encoder#encode");
        };

        Object holderByName = buildRegistryByNameLazyCodec(
                codecCls,
                dataResultCls,
                parent,
                ITEM_STACK_TEMPLATE,
                "CODEC",
                "Lcom/mojang/serialization/Codec;");
        if (holderByName == null) return null;
        Object itemCodec = invokeUnwrapped(validate, holderByName, refuseDecode);

        Object countCodec = boundedIntCodec(
                codecCls, dataResultCls, 1, 99, "Value must be within range [1;99]: ");
        Object idField = invokeUnwrapped(fieldOf, itemCodec, "id");
        Object countField = invokeUnwrapped(optFieldOf, countCodec, "count", Integer.valueOf(1));

        Object stringCodec = codecCls.getField("STRING").get(null);
        Object patchKeyCodec = invokeUnwrapped(flatXmap, stringCodec, refuseDecode, refuseEncode);
        Function<Object, Object> valueCodecFn = newDataComponentPatchFunction(refuseDecode);
        Object rawPatchCodec = invokeUnwrapped(dispatchedMap, null, patchKeyCodec, valueCodecFn);
        Object patchCodec = invokeUnwrapped(xmap, rawPatchCodec, refuseDecode, refuseEncode);
        Object componentsField = invokeUnwrapped(optFieldOf, patchCodec, "components", new Object());

        Object ctorFn3 = newItemStackTemplateFunction3(() -> {
            throw Bridge.countAndRefuse(
                    ITEM_STACK_TEMPLATE,
                    "CODEC",
                    "Lcom/mojang/serialization/Codec;",
                    "com/mojang/serialization/Decoder#decode");
        });
        Function<Object, Object> builder = instance -> {
            Object f1 = invokeUnwrapped(forGetter, idField, refuseEncode);
            Object f2 = invokeUnwrapped(forGetter, countField, refuseEncode);
            Object f3 = invokeUnwrapped(forGetter, componentsField, refuseEncode);
            Object p3 = invokeUnwrapped(instGroup, instance, f1, f2, f3);
            return invokeUnwrapped(p3Apply, p3, instance, ctorFn3);
        };
        Object mapCodec = invokeUnwrapped(rcbMapCodec, null, builder);
        Object primaryCodec = invokeUnwrapped(mapToCodec, mapCodec);
        Object eitherCodec = invokeUnwrapped(codecEither, null, primaryCodec, itemCodec);
        return invokeUnwrapped(xmap, eitherCodec, refuseDecode, refuseEncode);
    }

    /**
     * Exact MC 26.3 {@code Vec3i.offsetCodec(int)}:
     * {@code Vec3i.CODEC.validate(v -> |x|,|y|,|z| <= maxOffset ? success(v) : error("Position out of range, expected at most " + maxOffset + ": " + v))}.
     */
    public static Object vec3iOffsetCodec(int maxOffset) throws Exception {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Class<?> vecCls = Driver.classFor(VEC3I);
        if (vecCls == null) return null;
        Method getX = vecCls.getMethod("getX");
        Method getY = vecCls.getMethod("getY");
        Method getZ = vecCls.getMethod("getZ");
        Method validate = codecCls.getMethod("validate", Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Object base = getOrBuildVec3iCodec(codecCls, dataResultCls);

        Function<Object, Object> checker = raw -> {
            Object v = vecCls.cast(raw);
            int x = (Integer) invokeUnwrapped(getX, v);
            int y = (Integer) invokeUnwrapped(getY, v);
            int z = (Integer) invokeUnwrapped(getZ, v);
            if (Math.abs(x) <= maxOffset && Math.abs(y) <= maxOffset && Math.abs(z) <= maxOffset) {
                return invokeUnwrapped(drSuccess, null, v);
            }
            Supplier<String> msg = () -> "Position out of range, expected at most " + maxOffset + ": " + v;
            return invokeUnwrapped(drError, null, msg);
        };
        return invokeUnwrapped(validate, base, checker);
    }

    /**
     * Exact MC 26.3 {@code ExtraCodecs.nonEmptyList(Codec<List<T>>)}.
     */
    @SuppressWarnings("unchecked")
    public static Object nonEmptyList(Object listCodec) throws Exception {
        if (listCodec == null) {
            throw new NullPointerException(
                    "Cannot invoke \"com.mojang.serialization.Codec.validate(java.util.function.Function)\" because \"listCodec\" is null");
        }
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Method validate = codecCls.getMethod("validate", Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Function<Object, Object> checker = raw -> {
            java.util.List<?> list = (java.util.List<?>) raw;
            if (list.isEmpty()) {
                Supplier<String> msg = () -> "List must have contents";
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, list);
        };
        return invokeUnwrapped(validate, listCodec, checker);
    }

    /**
     * Exact MC 26.3 {@code ResourceKey.codec(ResourceKey<? extends Registry<T>>)}:
     * {@code Identifier.CODEC.xmap(id -> ResourceKey.create(registryKey, id), ResourceKey::identifier)}.
     */
    public static Object resourceKeyCodec(Object registryKey) throws Exception {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Class<?> idCls = Driver.classFor("net/minecraft/resources/Identifier");
        Class<?> rkCls = Driver.classFor(RESOURCE_KEY);
        if (idCls == null || rkCls == null) return null;
        Method create = rkCls.getMethod("create", rkCls, idCls);
        Method identifier = rkCls.getMethod("identifier");
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
        Object idCodec = getOrBuildIdentifierCodec(codecCls, dataResultCls);

        Function<Object, Object> toKey = id -> invokeUnwrapped(create, null, registryKey, id);
        Function<Object, Object> fromKey = rk -> invokeUnwrapped(identifier, rkCls.cast(rk));
        return invokeUnwrapped(xmap, idCodec, toKey, fromKey);
    }

    // ---- StreamCodec#apply & ByteBufCodecs CodecOperation factories -----------------------

    private static boolean isByteBufCollectionOpAvailable(boolean fixedSize) throws Exception {
        if (Driver.loader == null) return false;
        Class<?> bbCls = Driver.classFor(BYTE_BUF_CODECS);
        Class<?> scCls = Driver.classFor(STREAM_CODEC);
        Class<?> opCls = Driver.classFor(CODEC_OPERATION);
        if (bbCls == null || scCls == null || opCls == null) return false;
        opCls.getMethod("apply", scCls);
        if (fixedSize) {
            bbCls.getMethod("fixedSizeCollection", IntFunction.class, scCls, int.class);
        } else {
            bbCls.getMethod("collection", IntFunction.class, scCls);
            bbCls.getMethod("collection", IntFunction.class, scCls, int.class);
        }
        return true;
    }

    /**
     * Exact MC 26.3 {@code StreamCodec.apply(CodecOperation)}: {@code return operation.apply(this);}.
     */
    public static Object streamCodecApply(Object receiver, Object operation) throws Throwable {
        if (operation == null) {
            throw new NullPointerException(
                    "Cannot invoke \"net.minecraft.network.codec.StreamCodec$CodecOperation.apply(net.minecraft.network.codec.StreamCodec)\" because \"operation\" is null");
        }
        Class<?> scCls = Driver.classFor(STREAM_CODEC);
        Class<?> opCls = Driver.classFor(CODEC_OPERATION);
        if (scCls == null || opCls == null) {
            throw new IllegalStateException("StreamCodec or CodecOperation shim unavailable");
        }
        Method apply = opCls.getMethod("apply", scCls);
        return invokeUnwrapped(apply, opCls.cast(operation), scCls.cast(receiver));
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.list()}: non-capturing lambda returning a single
     * session-scoped {@code ByteBufCodecs$$Lambda} implementing {@code StreamCodec$CodecOperation}.
     */
    public static Object byteBufList() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufListOp == null) {
                Class<?> bbCls = Driver.classFor(BYTE_BUF_CODECS);
                Class<?> scCls = Driver.classFor(STREAM_CODEC);
                if (bbCls == null || scCls == null) return null;
                Method collection = bbCls.getMethod("collection", IntFunction.class, scCls);
                IntFunction<Object> arrayListCtor = ArrayList::new;
                MethodHandle ctor = ownerCodecOperationCtor(BYTE_BUF_CODECS);
                Function<Object, Object> fn = codec -> invokeUnwrapped(collection, null, arrayListCtor, codec);
                st.byteBufListOp = ctor.invoke(fn);
            }
            return st.byteBufListOp;
        }
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.list(int maxSize)}: capturing lambda creating a fresh
     * instance per call from a single session-scoped hidden {@code ByteBufCodecs$$Lambda} class.
     */
    public static Object byteBufListBounded(int maxSize) throws Throwable {
        Class<?> bbCls = Driver.classFor(BYTE_BUF_CODECS);
        Class<?> scCls = Driver.classFor(STREAM_CODEC);
        if (bbCls == null || scCls == null) return null;
        Method collection = bbCls.getMethod("collection", IntFunction.class, scCls, int.class);
        IntFunction<Object> arrayListCtor = ArrayList::new;
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufListBoundedCtor == null) {
                st.byteBufListBoundedCtor = ownerCodecOperationCtor(BYTE_BUF_CODECS);
            }
            ctor = st.byteBufListBoundedCtor;
        }
        Function<Object, Object> fn =
                codec -> invokeUnwrapped(collection, null, arrayListCtor, codec, Integer.valueOf(maxSize));
        return ctor.invoke(fn);
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.collection(IntFunction)}: capturing lambda creating a
     * fresh instance per call from a single session-scoped hidden {@code ByteBufCodecs$$Lambda} class.
     */
    public static Object byteBufCollectionOp(Object factory) throws Throwable {
        Class<?> bbCls = Driver.classFor(BYTE_BUF_CODECS);
        Class<?> scCls = Driver.classFor(STREAM_CODEC);
        if (bbCls == null || scCls == null) return null;
        Method collection = bbCls.getMethod("collection", IntFunction.class, scCls);
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufCollectionOpCtor == null) {
                st.byteBufCollectionOpCtor = ownerCodecOperationCtor(BYTE_BUF_CODECS);
            }
            ctor = st.byteBufCollectionOpCtor;
        }
        Function<Object, Object> fn = codec -> invokeUnwrapped(collection, null, factory, codec);
        return ctor.invoke(fn);
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.collection(IntFunction, int)}: capturing lambda creating
     * a fresh instance per call from a single session-scoped hidden {@code ByteBufCodecs$$Lambda} class.
     */
    public static Object byteBufCollectionBoundedOp(Object factory, int maxSize) throws Throwable {
        Class<?> bbCls = Driver.classFor(BYTE_BUF_CODECS);
        Class<?> scCls = Driver.classFor(STREAM_CODEC);
        if (bbCls == null || scCls == null) return null;
        Method collection = bbCls.getMethod("collection", IntFunction.class, scCls, int.class);
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufCollectionBoundedOpCtor == null) {
                st.byteBufCollectionBoundedOpCtor = ownerCodecOperationCtor(BYTE_BUF_CODECS);
            }
            ctor = st.byteBufCollectionBoundedOpCtor;
        }
        Function<Object, Object> fn =
                codec -> invokeUnwrapped(collection, null, factory, codec, Integer.valueOf(maxSize));
        return ctor.invoke(fn);
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.fixedSizeList(int size)}: capturing lambda creating a
     * fresh instance per call from a single session-scoped hidden {@code ByteBufCodecs$$Lambda} class.
     */
    public static Object byteBufFixedSizeList(int size) throws Throwable {
        Class<?> bbCls = Driver.classFor(BYTE_BUF_CODECS);
        Class<?> scCls = Driver.classFor(STREAM_CODEC);
        if (bbCls == null || scCls == null) return null;
        Method fixedSize = bbCls.getMethod("fixedSizeCollection", IntFunction.class, scCls, int.class);
        IntFunction<Object> arrayListCtor = ArrayList::new;
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufFixedSizeListCtor == null) {
                st.byteBufFixedSizeListCtor = ownerCodecOperationCtor(BYTE_BUF_CODECS);
            }
            ctor = st.byteBufFixedSizeListCtor;
        }
        Function<Object, Object> fn =
                codec -> invokeUnwrapped(fixedSize, null, arrayListCtor, codec, Integer.valueOf(size));
        return ctor.invoke(fn);
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.fixedSizeCollection(IntFunction, int)}: capturing lambda
     * creating a fresh instance per call from a single session-scoped hidden
     * {@code ByteBufCodecs$$Lambda} class.
     */
    public static Object byteBufFixedSizeCollectionOp(Object factory, int size) throws Throwable {
        Class<?> bbCls = Driver.classFor(BYTE_BUF_CODECS);
        Class<?> scCls = Driver.classFor(STREAM_CODEC);
        if (bbCls == null || scCls == null) return null;
        Method fixedSize = bbCls.getMethod("fixedSizeCollection", IntFunction.class, scCls, int.class);
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufFixedSizeCollectionOpCtor == null) {
                st.byteBufFixedSizeCollectionOpCtor = ownerCodecOperationCtor(BYTE_BUF_CODECS);
            }
            ctor = st.byteBufFixedSizeCollectionOpCtor;
        }
        Function<Object, Object> fn =
                codec -> invokeUnwrapped(fixedSize, null, factory, codec, Integer.valueOf(size));
        return ctor.invoke(fn);
    }

    // ---- BlockPredicate.CODEC & SinglePoolElement / StructurePoolElement codecs -----------

    private static boolean isBlockPredicateCodecAvailable(Class<?> codecCls, ClassLoader parent) throws Exception {
        if (!isRegistryByNameLazyAvailable(codecCls, parent)) return false;
        if (Driver.classFor(BLOCK_PREDICATE) == null) return false;
        codecCls.getMethod("dispatch", Function.class, Function.class);
        return true;
    }

    /**
     * Exact MC 26.3 {@code BlockPredicate.CODEC}:
     * {@code BuiltInRegistries.BLOCK_PREDICATE_TYPE.byNameCodec().dispatch(BlockPredicate::type, BlockPredicateType::codec)}.
     */
    private static Object buildBlockPredicateCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        Object byName = buildRegistryByNameLazyCodec(
                codecCls, dataResultCls, parent, BLOCK_PREDICATE, "CODEC", "Lcom/mojang/serialization/Codec;");
        if (byName == null) return null;
        Method dispatch = codecCls.getMethod("dispatch", Function.class, Function.class);
        Function<Object, Object> refuseDispatch = raw -> {
            throw Bridge.countAndRefuse(
                    BLOCK_PREDICATE, "CODEC", "Lcom/mojang/serialization/Codec;", "com/mojang/serialization/Codec#dispatch");
        };
        return invokeUnwrapped(dispatch, byName, refuseDispatch, refuseDispatch);
    }

    private static boolean isSinglePoolElementTemplateCodecAvailable(
            Class<?> codecCls, ClassLoader parent) throws Exception {
        if (Driver.loader == null) return false;
        if (Driver.classFor(SINGLE_POOL_ELEMENT) == null) return false;
        Class<?> idCls = Driver.classFor("net/minecraft/resources/Identifier");
        if (idCls == null) return false;
        idCls.getMethod("parse", String.class);
        codecCls.getField("STRING");
        codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        codecCls.getMethod("stable");
        codecCls.getMethod("map", Function.class);
        Class<?> encCls = Class.forName("com.mojang.serialization.Encoder", true, parent);
        Class<?> decCls = Class.forName("com.mojang.serialization.Decoder", true, parent);
        codecCls.getMethod("of", encCls, decCls);
        Class<?> eitherCls = Class.forName("com.mojang.datafixers.util.Either", true, parent);
        eitherCls.getMethod("left", Object.class);
        eitherCls.getMethod("left");
        Class<?> dynamicOpsCls = Class.forName("com.mojang.serialization.DynamicOps", true, parent);
        encCls.getMethod("encode", Object.class, dynamicOpsCls, Object.class);
        return true;
    }

    /**
     * Exact MC 26.3 {@code SinglePoolElement.TEMPLATE_CODEC}:
     * {@code Codec.of(SinglePoolElement::encodeTemplate, Identifier.CODEC.map(Either::left))}.
     */
    private static Object buildSinglePoolElementTemplateCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        Object idCodec = getOrBuildIdentifierCodec(codecCls, dataResultCls);
        if (idCodec == null) return null;
        Class<?> encCls = Class.forName("com.mojang.serialization.Encoder", true, parent);
        Class<?> decCls = Class.forName("com.mojang.serialization.Decoder", true, parent);
        Class<?> eitherCls = Class.forName("com.mojang.datafixers.util.Either", true, parent);
        Class<?> dynamicOpsCls = Class.forName("com.mojang.serialization.DynamicOps", true, parent);
        Method codecOf = codecCls.getMethod("of", encCls, decCls);
        Method codecMap = codecCls.getMethod("map", Function.class);
        Method eitherLeftStatic = eitherCls.getMethod("left", Object.class);
        Method eitherLeftInst = eitherCls.getMethod("left");
        Method encEncode = encCls.getMethod("encode", Object.class, dynamicOpsCls, Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);

        Object decoder = invokeUnwrapped(
                codecMap, idCodec, (Function<Object, Object>) id -> invokeUnwrapped(eitherLeftStatic, null, id));
        Object encoder = newSinglePoolElementEncoder(args -> {
            Optional<?> location = (Optional<?>) invokeUnwrapped(eitherLeftInst, eitherCls.cast(args[0]));
            if (location.isEmpty()) {
                Supplier<String> msg = () -> "Can not serialize a runtime pool element";
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(encEncode, idCodec, location.get(), args[1], args[2]);
        });
        return invokeUnwrapped(codecOf, null, encoder, decoder);
    }

    /**
     * Exact MC 26.3 {@code SinglePoolElement.templateCodec()}:
     * {@code TEMPLATE_CODEC.fieldOf("location").forGetter(e -> e.template)}.
     */
    public static Object singlePoolElementTemplateCodec() throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Object templateCodec = getOrBuildSinglePoolElementTemplateCodec(codecCls, dataResultCls, parent);
        if (templateCodec == null) return null;
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Object field = invokeUnwrapped(fieldOf, templateCodec, "location");
        Function<Object, Object> refuseGet = raw -> {
            throw Bridge.countAndRefuse(
                    SINGLE_POOL_ELEMENT,
                    "templateCodec",
                    "()Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
                    "com/mojang/serialization/MapEncoder#encode");
        };
        return invokeUnwrapped(forGetter, field, refuseGet);
    }

    /**
     * Exact MC 26.3 {@code SinglePoolElement.processorsCodec()} field-key wrapper:
     * fresh {@code RecordCodecBuilder} over field {@code "processors"} with a lazy-refusing leaf
     * that never invents {@code toString()} text and counts+refuses
     * {@code SinglePoolElement#processorsCodec()} on {@code toString}, {@code decode}, or {@code encode}.
     */
    public static Object singlePoolElementProcessorsCodec() throws Exception {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        boolean[] building = {true};
        try {
            Object leaf = lazyRefusingCodec(
                    codecCls,
                    SINGLE_POOL_ELEMENT,
                    "processorsCodec",
                    "()Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
                    building);
            Object field = invokeUnwrapped(fieldOf, leaf, "processors");
            Function<Object, Object> refuseGet = raw -> {
                throw Bridge.countAndRefuse(
                        SINGLE_POOL_ELEMENT,
                        "processorsCodec",
                        "()Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
                        "com/mojang/serialization/MapEncoder#encode");
            };
            return invokeUnwrapped(forGetter, field, refuseGet);
        } finally {
            building[0] = false;
        }
    }

    /**
     * Exact MC 26.3 {@code SinglePoolElement.overrideLiquidSettingsCodec()}:
     * {@code LiquidSettings.CODEC.optionalFieldOf("override_liquid_settings").forGetter(e -> e.overrideLiquidSettings)}.
     */
    public static Object singlePoolElementOverrideLiquidSettingsCodec() throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Object lsCodec = getOrBuildLiquidSettingsCodec(codecCls, parent);
        if (lsCodec == null) return null;
        Method optFieldOf = codecCls.getMethod("optionalFieldOf", String.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Object field = invokeUnwrapped(optFieldOf, lsCodec, "override_liquid_settings");
        Function<Object, Object> refuseGet = raw -> {
            throw Bridge.countAndRefuse(
                    SINGLE_POOL_ELEMENT,
                    "overrideLiquidSettingsCodec",
                    "()Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
                    "com/mojang/serialization/MapEncoder#encode");
        };
        return invokeUnwrapped(forGetter, field, refuseGet);
    }

    /**
     * Exact MC 26.3 {@code StructurePoolElement.projectionCodec()}:
     * {@code StructureTemplatePool.Projection.CODEC.fieldOf("projection").forGetter(StructurePoolElement::getProjection)}.
     */
    public static Object structurePoolElementProjectionCodec() throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> speCls = Driver.classFor(STRUCTURE_POOL_ELEMENT);
        if (speCls == null) return null;
        Method getProjection = speCls.getMethod("getProjection");
        Object projCodec = getOrBuildProjectionCodec(codecCls, parent);
        if (projCodec == null) return null;
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Object field = invokeUnwrapped(fieldOf, projCodec, "projection");
        Function<Object, Object> getter = raw -> invokeUnwrapped(getProjection, speCls.cast(raw));
        return invokeUnwrapped(forGetter, field, getter);
    }

    private static boolean isVec3iCodecAvailable(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        if (Driver.loader == null) return false;
        Class<?> vecCls = Driver.classFor(VEC3I);
        if (vecCls == null) return false;
        vecCls.getConstructor(int.class, int.class, int.class);
        vecCls.getMethod("getX");
        vecCls.getMethod("getY");
        vecCls.getMethod("getZ");
        codecCls.getField("INT_STREAM");
        codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        dataResultCls.getMethod("error", Supplier.class, Object.class);
        return true;
    }

    /**
     * Exact reproduction of MC 26.3 {@code Vec3i.<clinit>}:
     * {@code Codec.INT_STREAM.comapFlatMap(s -> Util.fixedSize(s, 3).map(a -> new Vec3i(a[0], a[1], a[2])), v -> IntStream.of(v.getX(), v.getY(), v.getZ()))}.
     */
    private static Object buildVec3iCodec(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        if (Driver.loader == null) return null;
        Class<?> vecCls = Driver.classFor(VEC3I);
        if (vecCls == null) return null;
        Constructor<?> ctor = vecCls.getConstructor(int.class, int.class, int.class);
        Method getX = vecCls.getMethod("getX");
        Method getY = vecCls.getMethod("getY");
        Method getZ = vecCls.getMethod("getZ");
        Object intStreamCodec = codecCls.getField("INT_STREAM").get(null);
        Method comapFlatMap = codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Method drErrorPartial = dataResultCls.getMethod("error", Supplier.class, Object.class);

        Function<Object, Object> to = raw -> {
            IntStream stream = (IntStream) raw;
            int[] arr = stream.limit(4L).toArray();
            if (arr.length != 3) {
                Supplier<String> msg = () -> "Input is not a list of 3 ints";
                if (arr.length >= 3) {
                    Object partial = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
                    return invokeUnwrapped(drErrorPartial, null, msg, partial);
                }
                return invokeUnwrapped(drError, null, msg);
            }
            Object v = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
            return invokeUnwrapped(drSuccess, null, v);
        };
        Function<Object, Object> from = raw -> {
            Object v = vecCls.cast(raw);
            int x = (Integer) invokeUnwrapped(getX, v);
            int y = (Integer) invokeUnwrapped(getY, v);
            int z = (Integer) invokeUnwrapped(getZ, v);
            return IntStream.of(x, y, z);
        };
        return invokeUnwrapped(comapFlatMap, intStreamCodec, to, from);
    }

    // ---- Static codec builders ------------------------------------------------------------

    /**
     * Exact MC 26.3 {@code Recipe$CommonInfo.MAP_CODEC}:
     * {@code RecordCodecBuilder.mapCodec(i -> i.group(Codec.BOOL.optionalFieldOf("show_notification", true).forGetter(CommonInfo::showNotification)).apply(i, CommonInfo::new))}.
     */
    private static Object buildCommonInfoMapCodec(Class<?> codecCls, ClassLoader parent) throws Throwable {
        if (Driver.loader == null) return null;
        Class<?> ciCls = Driver.classFor(COMMON_INFO);
        if (ciCls == null) return null;
        Constructor<?> ctor = ciCls.getConstructor(boolean.class);
        Method showNotification = ciCls.getMethod("showNotification");

        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p1Cls = Class.forName("com.mojang.datafixers.Products$P1", true, parent);

        Object boolCodec = codecCls.getField("BOOL").get(null);
        Method optFieldOf = codecCls.getMethod("optionalFieldOf", String.class, Object.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Method rcbMapCodec = rcbCls.getMethod("mapCodec", Function.class);
        Method instGroup = instCls.getMethod("group", appCls);
        Method p1Apply = p1Cls.getMethod("apply", applicativeCls, Function.class);

        Object showNotifField = invokeUnwrapped(optFieldOf, boolCodec, "show_notification", Boolean.TRUE);
        Function<Object, Object> getter = raw -> invokeUnwrapped(showNotification, ciCls.cast(raw));
        Function<Object, Object> maker = newCommonInfoCtorFunction(
                raw -> newInstanceUnwrapped(ctor, ((Boolean) raw).booleanValue()));

        Function<Object, Object> builder = instance -> {
            Object f1 = invokeUnwrapped(forGetter, showNotifField, getter);
            Object p1 = invokeUnwrapped(instGroup, instance, f1);
            return invokeUnwrapped(p1Apply, p1, instance, maker);
        };
        return invokeUnwrapped(rcbMapCodec, null, builder);
    }

    /**
     * Exact MC 26.3 {@code Ingredient.CODEC} shape:
     * {@code ExtraCodecs.nonEmptyHolderSet(HolderSetCodec).xmap(Ingredient::new, i -> i.values)}.
     *
     * <p>Produces exact runtime class {@code Codec$2}, exact {@code Object} {@code equals}/{@code hashCode},
     * and exact {@code toString()} ({@code net.minecraft.core.registries.codec.HolderSetCodec@<hex>[flatXmapped][xmapped]}).
     * {@code decode} hits {@code HolderSetCodec}'s shim stub (counted + #705 placeholder); {@code encode}
     * counts and refuses {@code Ingredient#CODEC} before reading private shim fields.
     */
    private static Object buildIngredientCodec(Class<?> codecCls, ClassLoader parent) throws Throwable {
        Object holderSet = allocateShimCodec(HOLDER_SET_CODEC, codecCls, parent);
        if (holderSet == null) return null;
        Method validate = codecCls.getMethod("validate", Function.class);
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
        Function<Object, Object> refuseDecode = raw -> {
            throw Bridge.countAndRefuse(
                    INGREDIENT, "CODEC", "Lcom/mojang/serialization/Codec;", "com/mojang/serialization/Decoder#decode");
        };
        Function<Object, Object> refuseEncode = raw -> {
            throw Bridge.countAndRefuse(
                    INGREDIENT, "CODEC", "Lcom/mojang/serialization/Codec;", "com/mojang/serialization/Encoder#encode");
        };
        Object validated = invokeUnwrapped(validate, holderSet, refuseDecode);
        return invokeUnwrapped(xmap, validated, refuseDecode, refuseEncode);
    }

    /**
     * Exact MC 26.3 {@code MobSpawnSettings$SpawnerData.CODEC} shape:
     * {@code RecordCodecBuilder$2} with fields {@code "type"} and {@code "count"} (exact {@code keys()},
     * exact runtime class, exact {@code Object} {@code equals}/{@code hashCode}); any {@code decode},
     * {@code encode}, or {@code toString} hits the lazy-refusing leaf and counts+refuses
     * {@code MobSpawnSettings$SpawnerData#CODEC}.
     */
    private static Object buildSpawnerDataMapCodec(Class<?> codecCls, ClassLoader parent) throws Exception {
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p2Cls = Class.forName("com.mojang.datafixers.Products$P2", true, parent);

        Method fieldOf = codecCls.getMethod("fieldOf", String.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Method rcbMapCodec = rcbCls.getMethod("mapCodec", Function.class);
        Method instGroup = instCls.getMethod("group", appCls, appCls);
        Method p2Apply = p2Cls.getMethod("apply", applicativeCls, BiFunction.class);

        boolean[] building = {true};
        try {
            Object typeLeaf = lazyRefusingCodec(
                    codecCls, SPAWNER_DATA, "CODEC", "Lcom/mojang/serialization/MapCodec;", building);
            Object countLeaf = lazyRefusingCodec(
                    codecCls, SPAWNER_DATA, "CODEC", "Lcom/mojang/serialization/MapCodec;", building);
            Object typeField = invokeUnwrapped(fieldOf, typeLeaf, "type");
            Object countField = invokeUnwrapped(fieldOf, countLeaf, "count");
            Function<Object, Object> refuseGet = raw -> {
                throw Bridge.countAndRefuse(
                        SPAWNER_DATA,
                        "CODEC",
                        "Lcom/mojang/serialization/MapCodec;",
                        "com/mojang/serialization/MapEncoder#encode");
            };
            BiFunction<Object, Object, Object> refuseMake = (a, b) -> {
                throw Bridge.countAndRefuse(
                        SPAWNER_DATA,
                        "CODEC",
                        "Lcom/mojang/serialization/MapCodec;",
                        "com/mojang/serialization/MapDecoder#decode");
            };
            Function<Object, Object> builder = instance -> {
                Object f1 = invokeUnwrapped(forGetter, typeField, refuseGet);
                Object f2 = invokeUnwrapped(forGetter, countField, refuseGet);
                Object p2 = invokeUnwrapped(instGroup, instance, f1, f2);
                return invokeUnwrapped(p2Apply, p2, instance, refuseMake);
            };
            return invokeUnwrapped(rcbMapCodec, null, builder);
        } finally {
            building[0] = false;
        }
    }

    /**
     * Exact {@code Codec$2} via {@code Codec.lazyInitialized(ownerSupplier).validate(...)}
     * matching MC 26.3's {@code EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL}; produces exact
     * {@code RecursiveCodec[net.minecraft.world.attribute.EnvironmentAttributeMap$$Lambda/0x...@...][flatXmapped]}
     * while counting and refusing {@code owner#name desc} on decode/encode.
     */
    private static Object buildLazyValidatedCodec(
            Class<?> codecCls, String owner, String name, String desc) throws Throwable {
        Method lazyInit = codecCls.getMethod("lazyInitialized", Supplier.class);
        Method validate = codecCls.getMethod("validate", Function.class);
        boolean[] closed = {false};
        Supplier<Object> supplier = newEnvAttrMapSupplier(
                () -> lazyRefusingCodec(codecCls, owner, name, desc, closed));
        Object lazy = invokeUnwrapped(lazyInit, null, supplier);
        Function<Object, Object> refuse = raw -> {
            throw Bridge.countAndRefuse(owner, name, desc, "com/mojang/serialization/Codec#validate");
        };
        return invokeUnwrapped(validate, lazy, refuse);
    }

    /**
     * Exact {@code Codec$RecursiveCodec} via {@code Codec.recursive(recursiveName, ...)} where
     * {@code toString()} is {@code "RecursiveCodec[" + recursiveName + "]"} and any {@code decode}
     * or {@code encode} hits the lazy-refusing leaf and counts+refuses {@code owner#name desc}.
     */
    private static Object buildLazyRecursiveCodec(
            Class<?> codecCls, String recursiveName, String owner, String name, String desc) throws Exception {
        Method recursive = codecCls.getMethod("recursive", String.class, Function.class);
        boolean[] closed = {false};
        Function<Object, Object> factory = self -> lazyRefusingCodec(codecCls, owner, name, desc, closed);
        return invokeUnwrapped(recursive, null, recursiveName, factory);
    }

    /**
     * Dynamic-proxy {@code Codec} leaf that only allows DFU combinator construction while
     * {@code building[0]} is {@code true}; every other call (including {@code decode}, {@code encode},
     * {@code toString}, {@code equals}, {@code hashCode}) records the counted host call for
     * {@code owner#name desc} and throws {@link Refused}. Never invents {@code toString()} text.
     */
    private static Object lazyRefusingCodec(
            Class<?> codecCls,
            String owner,
            String name,
            String desc,
            boolean[] building) {
        InvocationHandler handler = (proxy, method, args) -> {
            if (building[0]) {
                String mn = method.getName();
                if (method.isDefault()
                        && ("validate".equals(mn)
                                || "xmap".equals(mn)
                                || "flatXmap".equals(mn)
                                || "comapFlatMap".equals(mn)
                                || "flatComapMap".equals(mn)
                                || "map".equals(mn)
                                || "flatMap".equals(mn)
                                || "comap".equals(mn)
                                || "flatComap".equals(mn)
                                || "fieldOf".equals(mn))) {
                    return InvocationHandler.invokeDefault(proxy, method, args);
                }
            }
            String site = method.getDeclaringClass().getName().replace('.', '/') + "#" + method.getName();
            throw Bridge.countAndRefuse(owner, name, desc, site);
        };
        return Proxy.newProxyInstance(codecCls.getClassLoader(), new Class<?>[] {codecCls}, handler);
    }

    // ---- Owner-named hidden lambda generators (exact Owner$$Lambda/0x...@hash toString) ----

    private static Object getOrBuildNonNegativeIntCodec(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        SessionState st = session();
        synchronized (st) {
            if (st.nonNegativeIntCodec == null) {
                st.nonNegativeIntCodec = boundedIntCodec(
                        codecCls, dataResultCls, 0, Integer.MAX_VALUE, "Value must be non-negative: ");
            }
            return st.nonNegativeIntCodec;
        }
    }

    private static Object getOrBuildIdentifierCodec(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        SessionState st = session();
        synchronized (st) {
            if (st.identifierCodec == null) {
                st.identifierCodec = buildIdentifierCodec(codecCls, dataResultCls);
            }
            return st.identifierCodec;
        }
    }

    private static Object getOrBuildVec3iCodec(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        SessionState st = session();
        synchronized (st) {
            if (st.vec3iCodec == null) {
                st.vec3iCodec = buildVec3iCodec(codecCls, dataResultCls);
            }
            return st.vec3iCodec;
        }
    }

    private static Object getOrBuildIntProvidersCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.intProvidersCodec == null) {
                st.intProvidersCodec = buildIntProvidersCodec(codecCls, dataResultCls, parent);
            }
            return st.intProvidersCodec;
        }
    }

    private static Object getOrBuildBlockPredicateCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.blockPredicateCodec == null) {
                st.blockPredicateCodec = buildBlockPredicateCodec(codecCls, dataResultCls, parent);
            }
            return st.blockPredicateCodec;
        }
    }

    private static Object getOrBuildSinglePoolElementTemplateCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.singlePoolElementTemplateCodec == null) {
                st.singlePoolElementTemplateCodec =
                        buildSinglePoolElementTemplateCodec(codecCls, dataResultCls, parent);
            }
            return st.singlePoolElementTemplateCodec;
        }
    }

    private static Object getOrBuildProjectionCodec(
            Class<?> codecCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.projectionCodec == null) {
                st.projectionCodec = allocateShimCodec(ENUM_CODEC, codecCls, parent);
            }
            return st.projectionCodec;
        }
    }

    private static Object getOrBuildLiquidSettingsCodec(
            Class<?> codecCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.liquidSettingsCodec == null) {
                st.liquidSettingsCodec = allocateShimCodec(STRING_REPRESENTABLE_CODEC, codecCls, parent);
            }
            return st.liquidSettingsCodec;
        }
    }

    private static BiFunction<Object, Object, Object> getOrBuildWeightedMaker(Constructor<?> ctor) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.weightedMaker == null) {
                st.weightedMaker = ownerBiFunction(
                        WEIGHTED, (val, weight) -> newInstanceUnwrapped(ctor, val, ((Integer) weight).intValue()));
            }
            return st.weightedMaker;
        }
    }

    private static MethodHandles.Lookup ownerLookup(String ownerInternal) throws Throwable {
        if (Driver.loader == null) {
            throw new IllegalStateException("Driver.loader is null");
        }
        Class<?> ownerCls = Driver.classFor(ownerInternal);
        if (ownerCls == null) {
            throw new IllegalStateException("Owner shim class not found: " + ownerInternal);
        }
        return MethodHandles.privateLookupIn(ownerCls, MethodHandles.lookup());
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> newRegistryLifecycleFunction(
            Function<Object, Object> delegate) throws Throwable {
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.registryLifecycleFnCtor == null) {
                st.registryLifecycleFnCtor = ownerFunctionCtor(REGISTRY);
            }
            ctor = st.registryLifecycleFnCtor;
        }
        return (Function<Object, Object>) ctor.invoke(delegate);
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> newDataComponentPatchFunction(
            Function<Object, Object> delegate) throws Throwable {
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentPatchFnCtor == null) {
                st.dataComponentPatchFnCtor = ownerFunctionCtor(DATA_COMPONENT_PATCH);
            }
            ctor = st.dataComponentPatchFnCtor;
        }
        return (Function<Object, Object>) ctor.invoke(delegate);
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> newCommonInfoCtorFunction(
            Function<Object, Object> delegate) throws Throwable {
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.commonInfoCtorFnCtor == null) {
                st.commonInfoCtorFnCtor = ownerFunctionCtor(COMMON_INFO);
            }
            ctor = st.commonInfoCtorFnCtor;
        }
        return (Function<Object, Object>) ctor.invoke(delegate);
    }

    @SuppressWarnings("unchecked")
    private static Supplier<Object> newEnvAttrMapSupplier(Supplier<Object> delegate) throws Throwable {
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.envAttrMapSupplierCtor == null) {
                st.envAttrMapSupplierCtor = ownerSupplierCtor(ENV_ATTR_MAP);
            }
            ctor = st.envAttrMapSupplierCtor;
        }
        return (Supplier<Object>) ctor.invoke(delegate);
    }

    private static Object newItemStackTemplateFunction3(Supplier<Object> body) throws Throwable {
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.itemStackTemplateFn3Ctor == null) {
                st.itemStackTemplateFn3Ctor = ownerFunction3Ctor(ITEM_STACK_TEMPLATE);
            }
            ctor = st.itemStackTemplateFn3Ctor;
        }
        return ctor.invoke(body);
    }

    private static Object newSinglePoolElementEncoder(Function<Object[], Object> delegate) throws Throwable {
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.singlePoolElementEncoderCtor == null) {
                st.singlePoolElementEncoderCtor = ownerEncoderCtor(SINGLE_POOL_ELEMENT);
            }
            ctor = st.singlePoolElementEncoderCtor;
        }
        return ctor.invoke(delegate);
    }

    private static MethodHandle ownerFunctionCtor(String ownerInternal) throws Throwable {
        MethodHandles.Lookup lookup = ownerLookup(ownerInternal);
        ClassDesc selfDesc = ClassDesc.ofInternalName(ownerInternal + "$$Lambda");
        ClassDesc fnDesc = ClassDesc.of("java.util.function.Function");
        ClassDesc objDesc = ConstantDescs.CD_Object;
        byte[] bytes = ClassFile.of().build(selfDesc, cb -> {
            cb.withFlags(ClassFile.ACC_FINAL | ClassFile.ACC_SUPER | ClassFile.ACC_SYNTHETIC);
            cb.withInterfaceSymbols(fnDesc);
            cb.withField("delegate", fnDesc, ClassFile.ACC_PRIVATE | ClassFile.ACC_FINAL);
            cb.withMethodBody("<init>", MethodTypeDesc.of(ConstantDescs.CD_void, fnDesc), ClassFile.ACC_PRIVATE, mb -> {
                mb.aload(0);
                mb.invokespecial(objDesc, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void));
                mb.aload(0);
                mb.aload(1);
                mb.putfield(selfDesc, "delegate", fnDesc);
                mb.return_();
            });
            cb.withMethodBody("apply", MethodTypeDesc.of(objDesc, objDesc), ClassFile.ACC_PUBLIC, mb -> {
                mb.aload(0);
                mb.getfield(selfDesc, "delegate", fnDesc);
                mb.aload(1);
                mb.invokeinterface(fnDesc, "apply", MethodTypeDesc.of(objDesc, objDesc));
                mb.areturn();
            });
        });
        MethodHandles.Lookup hidden = lookup.defineHiddenClass(bytes, false, MethodHandles.Lookup.ClassOption.NESTMATE);
        return hidden.findConstructor(hidden.lookupClass(), MethodType.methodType(void.class, Function.class));
    }

    @SuppressWarnings("unchecked")
    private static BiFunction<Object, Object, Object> ownerBiFunction(
            String ownerInternal, BiFunction<Object, Object, Object> delegate) throws Throwable {
        MethodHandles.Lookup lookup = ownerLookup(ownerInternal);
        ClassDesc selfDesc = ClassDesc.ofInternalName(ownerInternal + "$$Lambda");
        ClassDesc fnDesc = ClassDesc.of("java.util.function.BiFunction");
        ClassDesc objDesc = ConstantDescs.CD_Object;
        byte[] bytes = ClassFile.of().build(selfDesc, cb -> {
            cb.withFlags(ClassFile.ACC_FINAL | ClassFile.ACC_SUPER | ClassFile.ACC_SYNTHETIC);
            cb.withInterfaceSymbols(fnDesc);
            cb.withField("delegate", fnDesc, ClassFile.ACC_PRIVATE | ClassFile.ACC_FINAL);
            cb.withMethodBody("<init>", MethodTypeDesc.of(ConstantDescs.CD_void, fnDesc), ClassFile.ACC_PRIVATE, mb -> {
                mb.aload(0);
                mb.invokespecial(objDesc, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void));
                mb.aload(0);
                mb.aload(1);
                mb.putfield(selfDesc, "delegate", fnDesc);
                mb.return_();
            });
            cb.withMethodBody("apply", MethodTypeDesc.of(objDesc, objDesc, objDesc), ClassFile.ACC_PUBLIC, mb -> {
                mb.aload(0);
                mb.getfield(selfDesc, "delegate", fnDesc);
                mb.aload(1);
                mb.aload(2);
                mb.invokeinterface(fnDesc, "apply", MethodTypeDesc.of(objDesc, objDesc, objDesc));
                mb.areturn();
            });
        });
        MethodHandles.Lookup hidden = lookup.defineHiddenClass(bytes, false, MethodHandles.Lookup.ClassOption.NESTMATE);
        MethodHandle ctor = hidden.findConstructor(
                hidden.lookupClass(), MethodType.methodType(void.class, BiFunction.class));
        return (BiFunction<Object, Object, Object>) ctor.invoke(delegate);
    }

    private static MethodHandle ownerSupplierCtor(String ownerInternal) throws Throwable {
        MethodHandles.Lookup lookup = ownerLookup(ownerInternal);
        ClassDesc selfDesc = ClassDesc.ofInternalName(ownerInternal + "$$Lambda");
        ClassDesc supDesc = ClassDesc.of("java.util.function.Supplier");
        ClassDesc objDesc = ConstantDescs.CD_Object;
        byte[] bytes = ClassFile.of().build(selfDesc, cb -> {
            cb.withFlags(ClassFile.ACC_FINAL | ClassFile.ACC_SUPER | ClassFile.ACC_SYNTHETIC);
            cb.withInterfaceSymbols(supDesc);
            cb.withField("delegate", supDesc, ClassFile.ACC_PRIVATE | ClassFile.ACC_FINAL);
            cb.withMethodBody("<init>", MethodTypeDesc.of(ConstantDescs.CD_void, supDesc), ClassFile.ACC_PRIVATE, mb -> {
                mb.aload(0);
                mb.invokespecial(objDesc, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void));
                mb.aload(0);
                mb.aload(1);
                mb.putfield(selfDesc, "delegate", supDesc);
                mb.return_();
            });
            cb.withMethodBody("get", MethodTypeDesc.of(objDesc), ClassFile.ACC_PUBLIC, mb -> {
                mb.aload(0);
                mb.getfield(selfDesc, "delegate", supDesc);
                mb.invokeinterface(supDesc, "get", MethodTypeDesc.of(objDesc));
                mb.areturn();
            });
        });
        MethodHandles.Lookup hidden = lookup.defineHiddenClass(bytes, false, MethodHandles.Lookup.ClassOption.NESTMATE);
        return hidden.findConstructor(hidden.lookupClass(), MethodType.methodType(void.class, Supplier.class));
    }

    private static MethodHandle ownerFunction3Ctor(String ownerInternal) throws Throwable {
        MethodHandles.Lookup lookup = ownerLookup(ownerInternal);
        ClassDesc selfDesc = ClassDesc.ofInternalName(ownerInternal + "$$Lambda");
        ClassDesc fn3Desc = ClassDesc.ofInternalName("com/mojang/datafixers/util/Function3");
        ClassDesc supDesc = ClassDesc.of("java.util.function.Supplier");
        ClassDesc objDesc = ConstantDescs.CD_Object;
        byte[] bytes = ClassFile.of().build(selfDesc, cb -> {
            cb.withFlags(ClassFile.ACC_FINAL | ClassFile.ACC_SUPER | ClassFile.ACC_SYNTHETIC);
            cb.withInterfaceSymbols(fn3Desc);
            cb.withField("body", supDesc, ClassFile.ACC_PRIVATE | ClassFile.ACC_FINAL);
            cb.withMethodBody("<init>", MethodTypeDesc.of(ConstantDescs.CD_void, supDesc), ClassFile.ACC_PRIVATE, mb -> {
                mb.aload(0);
                mb.invokespecial(objDesc, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void));
                mb.aload(0);
                mb.aload(1);
                mb.putfield(selfDesc, "body", supDesc);
                mb.return_();
            });
            cb.withMethodBody(
                    "apply",
                    MethodTypeDesc.of(objDesc, objDesc, objDesc, objDesc),
                    ClassFile.ACC_PUBLIC,
                    mb -> {
                        mb.aload(0);
                        mb.getfield(selfDesc, "body", supDesc);
                        mb.invokeinterface(supDesc, "get", MethodTypeDesc.of(objDesc));
                        mb.areturn();
                    });
        });
        MethodHandles.Lookup hidden = lookup.defineHiddenClass(bytes, false, MethodHandles.Lookup.ClassOption.NESTMATE);
        return hidden.findConstructor(hidden.lookupClass(), MethodType.methodType(void.class, Supplier.class));
    }

    private static MethodHandle ownerCodecOperationCtor(String ownerInternal) throws Throwable {
        MethodHandles.Lookup lookup = ownerLookup(ownerInternal);
        ClassDesc selfDesc = ClassDesc.ofInternalName(ownerInternal + "$$Lambda");
        ClassDesc opDesc = ClassDesc.ofInternalName(CODEC_OPERATION);
        ClassDesc scDesc = ClassDesc.ofInternalName(STREAM_CODEC);
        ClassDesc fnDesc = ClassDesc.of("java.util.function.Function");
        ClassDesc objDesc = ConstantDescs.CD_Object;
        byte[] bytes = ClassFile.of().build(selfDesc, cb -> {
            cb.withFlags(ClassFile.ACC_FINAL | ClassFile.ACC_SUPER | ClassFile.ACC_SYNTHETIC);
            cb.withInterfaceSymbols(opDesc);
            cb.withField("delegate", fnDesc, ClassFile.ACC_PRIVATE | ClassFile.ACC_FINAL);
            cb.withMethodBody("<init>", MethodTypeDesc.of(ConstantDescs.CD_void, fnDesc), ClassFile.ACC_PRIVATE, mb -> {
                mb.aload(0);
                mb.invokespecial(objDesc, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void));
                mb.aload(0);
                mb.aload(1);
                mb.putfield(selfDesc, "delegate", fnDesc);
                mb.return_();
            });
            cb.withMethodBody("apply", MethodTypeDesc.of(scDesc, scDesc), ClassFile.ACC_PUBLIC, mb -> {
                mb.aload(0);
                mb.getfield(selfDesc, "delegate", fnDesc);
                mb.aload(1);
                mb.invokeinterface(fnDesc, "apply", MethodTypeDesc.of(objDesc, objDesc));
                mb.checkcast(scDesc);
                mb.areturn();
            });
        });
        MethodHandles.Lookup hidden = lookup.defineHiddenClass(bytes, false, MethodHandles.Lookup.ClassOption.NESTMATE);
        return hidden.findConstructor(hidden.lookupClass(), MethodType.methodType(void.class, Function.class));
    }

    private static MethodHandle ownerEncoderCtor(String ownerInternal) throws Throwable {
        MethodHandles.Lookup lookup = ownerLookup(ownerInternal);
        ClassDesc selfDesc = ClassDesc.ofInternalName(ownerInternal + "$$Lambda");
        ClassDesc encDesc = ClassDesc.ofInternalName("com/mojang/serialization/Encoder");
        ClassDesc opsDesc = ClassDesc.ofInternalName("com/mojang/serialization/DynamicOps");
        ClassDesc drDesc = ClassDesc.ofInternalName("com/mojang/serialization/DataResult");
        ClassDesc fnDesc = ClassDesc.of("java.util.function.Function");
        ClassDesc objDesc = ConstantDescs.CD_Object;
        byte[] bytes = ClassFile.of().build(selfDesc, cb -> {
            cb.withFlags(ClassFile.ACC_FINAL | ClassFile.ACC_SUPER | ClassFile.ACC_SYNTHETIC);
            cb.withInterfaceSymbols(encDesc);
            cb.withField("delegate", fnDesc, ClassFile.ACC_PRIVATE | ClassFile.ACC_FINAL);
            cb.withMethodBody("<init>", MethodTypeDesc.of(ConstantDescs.CD_void, fnDesc), ClassFile.ACC_PRIVATE, mb -> {
                mb.aload(0);
                mb.invokespecial(objDesc, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void));
                mb.aload(0);
                mb.aload(1);
                mb.putfield(selfDesc, "delegate", fnDesc);
                mb.return_();
            });
            cb.withMethodBody(
                    "encode",
                    MethodTypeDesc.of(drDesc, objDesc, opsDesc, objDesc),
                    ClassFile.ACC_PUBLIC,
                    mb -> {
                        mb.aload(0);
                        mb.getfield(selfDesc, "delegate", fnDesc);
                        mb.iconst_3();
                        mb.anewarray(objDesc);
                        mb.dup();
                        mb.iconst_0();
                        mb.aload(1);
                        mb.aastore();
                        mb.dup();
                        mb.iconst_1();
                        mb.aload(2);
                        mb.aastore();
                        mb.dup();
                        mb.iconst_2();
                        mb.aload(3);
                        mb.aastore();
                        mb.invokeinterface(fnDesc, "apply", MethodTypeDesc.of(objDesc, objDesc));
                        mb.checkcast(drDesc);
                        mb.areturn();
                    });
        });
        MethodHandles.Lookup hidden = lookup.defineHiddenClass(bytes, false, MethodHandles.Lookup.ClassOption.NESTMATE);
        return hidden.findConstructor(hidden.lookupClass(), MethodType.methodType(void.class, Function.class));
    }

    // ---- Audited codec-shim verification and allocation -----------------------------------

    private static boolean isShimCodecAvailable(
            String internal, Class<?> codecCls, ClassLoader parent) throws Exception {
        if (Driver.loader == null) return false;
        Class<?> cls = Driver.classFor(internal);
        if (cls == null || cls.isInterface() || Modifier.isAbstract(cls.getModifiers())) {
            return false;
        }
        if (!codecCls.isAssignableFrom(cls)) return false;
        if (!hasMarkerConstructor(cls)) return false;
        if (cls.getMethod("equals", Object.class).getDeclaringClass() != Object.class) return false;
        if (cls.getMethod("hashCode").getDeclaringClass() != Object.class) return false;
        if (cls.getMethod("toString").getDeclaringClass() != Object.class) return false;

        Class<?> dynamicOpsCls = Class.forName("com.mojang.serialization.DynamicOps", true, parent);
        Method decode = cls.getMethod("decode", dynamicOpsCls, Object.class);
        Method encode = cls.getMethod("encode", Object.class, dynamicOpsCls, Object.class);
        if (!hasMarkerConstructor(decode.getDeclaringClass())
                || !hasMarkerConstructor(encode.getDeclaringClass())) {
            return false;
        }
        for (Method m : cls.getMethods()) {
            if (Modifier.isStatic(m.getModifiers()) || m.getDeclaringClass() == Object.class) {
                continue;
            }
            Class<?> decl = m.getDeclaringClass();
            if (decl.isInterface() && m.isDefault()) {
                String dn = decl.getName();
                if (!"com.mojang.serialization.Codec".equals(dn)
                        && !"com.mojang.serialization.Encoder".equals(dn)
                        && !"com.mojang.serialization.Decoder".equals(dn)) {
                    return false;
                }
            }
        }
        return true;
    }

    private static Object allocateShimCodec(
            String internal, Class<?> codecCls, ClassLoader parent) throws Throwable {
        if (!isShimCodecAvailable(internal, codecCls, parent)) return null;
        return Bridge.allocateExactDfuShim(internal);
    }

    private static boolean hasMarkerConstructor(Class<?> cls) {
        try {
            cls.getDeclaredConstructor(Marker.class);
            return true;
        } catch (NoSuchMethodException e) {
            return false;
        }
    }

    private static void requireRecordCodecBuilderP1(ClassLoader parent) throws Exception {
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p1Cls = Class.forName("com.mojang.datafixers.Products$P1", true, parent);
        mapCodecCls.getMethod("forGetter", Function.class);
        rcbCls.getMethod("mapCodec", Function.class);
        instCls.getMethod("group", appCls);
        p1Cls.getMethod("apply", applicativeCls, Function.class);
    }

    private static void requireRecordCodecBuilderP2(ClassLoader parent) throws Exception {
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p2Cls = Class.forName("com.mojang.datafixers.Products$P2", true, parent);
        mapCodecCls.getMethod("forGetter", Function.class);
        rcbCls.getMethod("mapCodec", Function.class);
        rcbCls.getMethod("create", Function.class);
        instCls.getMethod("group", appCls, appCls);
        p2Cls.getMethod("apply", applicativeCls, BiFunction.class);
    }

    private static void requireRecordCodecBuilderP3(ClassLoader parent) throws Exception {
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p3Cls = Class.forName("com.mojang.datafixers.Products$P3", true, parent);
        Class<?> fn3Cls = Class.forName("com.mojang.datafixers.util.Function3", true, parent);
        mapCodecCls.getMethod("forGetter", Function.class);
        rcbCls.getMethod("mapCodec", Function.class);
        instCls.getMethod("group", appCls, appCls, appCls);
        p3Cls.getMethod("apply", applicativeCls, fn3Cls);
    }

    // ---- Existing exact codec builders (R10) ----------------------------------------------

    /**
     * Bounded integer codec matching MC 26.3's {@code ExtraCodecs.NON_NEGATIVE_INT} and
     * {@code ExtraCodecs.POSITIVE_INT}: {@code Codec.INT.validate(...)}.
     */
    private static Object boundedIntCodec(
            Class<?> codecCls,
            Class<?> dataResultCls,
            int min,
            int max,
            String errorPrefix) throws Exception {
        Object intCodec = codecCls.getField("INT").get(null);
        Method validate = codecCls.getMethod("validate", Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Function<Object, Object> checker = raw -> {
            Integer v = (Integer) raw;
            if (v.compareTo(min) >= 0 && v.compareTo(max) <= 0) {
                return invokeUnwrapped(drSuccess, null, v);
            }
            Supplier<String> msg = () -> errorPrefix + v;
            return invokeUnwrapped(drError, null, msg);
        };
        return validate.invoke(intCodec, checker);
    }

    /**
     * Exact reproduction of MC 26.3 {@code Identifier.<clinit>}:
     * {@code Codec.STRING.comapFlatMap(Identifier::read, Identifier::toString).stable()}.
     */
    private static Object buildIdentifierCodec(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        if (Driver.loader == null) return null;
        Class<?> idCls = Driver.classFor("net/minecraft/resources/Identifier");
        if (idCls == null) return null;
        Method parse = idCls.getMethod("parse", String.class);
        Object stringCodec = codecCls.getField("STRING").get(null);
        Method comapFlatMap = codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        Method stable = codecCls.getMethod("stable");
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);

        Function<Object, Object> to = raw -> {
            String s = (String) raw;
            if (s == null) {
                throw new NullPointerException("Cannot invoke \"String.indexOf(int)\" because \"identifier\" is null");
            }
            String err = validateIdentifier(s);
            if (err != null) {
                Supplier<String> msg = () -> "Not a valid resource location: " + s + " " + err;
                return invokeUnwrapped(drError, null, msg);
            }
            Object id = invokeUnwrapped(parse, null, s);
            return invokeUnwrapped(drSuccess, null, id);
        };
        Function<Object, Object> from = raw -> {
            Object id = idCls.cast(raw);
            if (id == null) {
                throw new NullPointerException();
            }
            return id.toString();
        };
        Object mapped = comapFlatMap.invoke(stringCodec, to, from);
        return stable.invoke(mapped);
    }

    /**
     * Exact reproduction of MC 26.3 {@code BlockPos.<clinit>}:
     * {@code Codec.INT_STREAM.comapFlatMap(s -> Util.fixedSize(s, 3).map(a -> new BlockPos(a[0], a[1], a[2])), p -> IntStream.of(p.getX(), p.getY(), p.getZ())).stable()}.
     */
    private static Object buildBlockPosCodec(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        if (Driver.loader == null) return null;
        Class<?> posCls = Driver.classFor("net/minecraft/core/BlockPos");
        if (posCls == null) return null;
        Constructor<?> ctor = posCls.getConstructor(int.class, int.class, int.class);
        Method getX = posCls.getMethod("getX");
        Method getY = posCls.getMethod("getY");
        Method getZ = posCls.getMethod("getZ");
        Object intStreamCodec = codecCls.getField("INT_STREAM").get(null);
        Method comapFlatMap = codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        Method stable = codecCls.getMethod("stable");
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Method drErrorPartial = dataResultCls.getMethod("error", Supplier.class, Object.class);

        Function<Object, Object> to = raw -> {
            IntStream stream = (IntStream) raw;
            int[] arr = stream.limit(4L).toArray();
            if (arr.length != 3) {
                Supplier<String> msg = () -> "Input is not a list of 3 ints";
                if (arr.length >= 3) {
                    Object partial = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
                    return invokeUnwrapped(drErrorPartial, null, msg, partial);
                }
                return invokeUnwrapped(drError, null, msg);
            }
            Object pos = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
            return invokeUnwrapped(drSuccess, null, pos);
        };
        Function<Object, Object> from = raw -> {
            Object pos = posCls.cast(raw);
            if (pos == null) {
                throw new NullPointerException(
                        "Cannot invoke \"net.minecraft.core.BlockPos.getX()\" because \"pos\" is null");
            }
            int x = (Integer) invokeUnwrapped(getX, pos);
            int y = (Integer) invokeUnwrapped(getY, pos);
            int z = (Integer) invokeUnwrapped(getZ, pos);
            return IntStream.of(x, y, z);
        };
        Object mapped = comapFlatMap.invoke(intStreamCodec, to, from);
        return stable.invoke(mapped);
    }

    /**
     * Exact MC 26.3 {@code Identifier.bySeparator(input, ':')} + {@code assertValidNamespace} +
     * {@code assertValidPath} + {@code IdentifierException} {@code StringEscapeUtils.escapeJava}.
     * Returns {@code null} when valid, or the exact escaped exception message when invalid.
     */
    private static String validateIdentifier(String input) {
        int sep = input.indexOf(':');
        String ns;
        String path;
        if (sep >= 0) {
            path = input.substring(sep + 1);
            ns = sep == 0 ? "minecraft" : input.substring(0, sep);
        } else {
            ns = "minecraft";
            path = input;
        }
        if (!isValidNamespace(ns)) {
            return escapeJava("Non [a-z0-9_.-] character in namespace of identifier: " + ns + ":" + path);
        }
        if (!isValidPath(path)) {
            return escapeJava("Non [a-z0-9/._-] character in path of location: " + ns + ":" + path);
        }
        return null;
    }

    private static boolean isValidNamespaceChar(char c) {
        return c == '_' || c == '-' || c == '.' || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9');
    }

    private static boolean isValidPathChar(char c) {
        return isValidNamespaceChar(c) || c == '/';
    }

    private static boolean isValidNamespace(String ns) {
        if ("..".equals(ns)) return false;
        for (int i = 0; i < ns.length(); i++) {
            if (!isValidNamespaceChar(ns.charAt(i))) return false;
        }
        return true;
    }

    private static boolean isValidPath(String path) {
        for (int i = 0; i < path.length(); i++) {
            if (!isValidPathChar(path.charAt(i))) return false;
        }
        return true;
    }

    private static String escapeJava(String text) {
        StringBuilder out = new StringBuilder(text.length());
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            switch (c) {
                case '"' -> out.append("\\\"");
                case '\\' -> out.append("\\\\");
                case '\b' -> out.append("\\b");
                case '\t' -> out.append("\\t");
                case '\n' -> out.append("\\n");
                case '\f' -> out.append("\\f");
                case '\r' -> out.append("\\r");
                default -> {
                    if (c >= 0x20 && c <= 0x7f) {
                        out.append(c);
                    } else {
                        out.append(String.format("\\u%04X", (int) c));
                    }
                }
            }
        }
        return out.toString();
    }

    private static Object invokeUnwrapped(Method method, Object receiver, Object... args) {
        try {
            return method.invoke(receiver, args);
        } catch (InvocationTargetException e) {
            throw sneakyThrow(e.getCause());
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    private static Object newInstanceUnwrapped(Constructor<?> ctor, Object... args) {
        try {
            return ctor.newInstance(args);
        } catch (InvocationTargetException e) {
            throw sneakyThrow(e.getCause());
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    @SuppressWarnings("unchecked")
    private static <T extends Throwable> RuntimeException sneakyThrow(Throwable t) throws T {
        throw (T) t;
    }
}

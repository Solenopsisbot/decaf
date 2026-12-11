package decaf.rt;

import java.lang.reflect.Constructor;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.lang.reflect.Proxy;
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
 */
public final class DfuCodecs {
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

    private DfuCodecs() {}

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
                codecCls.getMethod("lazyInitialized", Supplier.class);
                codecCls.getMethod("validate", Function.class);
                return true;
            }
            if (ITEM_STACK_TEMPLATE.equals(owner) && "CODEC".equals(name)) {
                codecCls.getMethod("xmap", Function.class, Function.class);
                return true;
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
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
            if ("holderSetCodec".equals(kind)) {
                return isShimCodecAvailable(HOLDER_SET_CODEC, codecCls, parent);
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
                    case "NON_NEGATIVE_INT" -> boundedIntCodec(
                            codecCls, dataResultCls, 0, Integer.MAX_VALUE, "Value must be non-negative: ");
                    case "POSITIVE_INT" -> boundedIntCodec(
                            codecCls, dataResultCls, 1, Integer.MAX_VALUE, "Value must be positive: ");
                    default -> null;
                };
            }
            if ("net/minecraft/resources/Identifier".equals(owner) && "CODEC".equals(name)) {
                return buildIdentifierCodec(codecCls, dataResultCls);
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
                return buildLazyXmappedCodec(
                        codecCls, ITEM_STACK_TEMPLATE, "CODEC", "Lcom/mojang/serialization/Codec;");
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
                    case "CODEC" -> buildIntProvidersCodec(codecCls, parent);
                    case "NON_NEGATIVE_CODEC" -> intProvidersCodec(0, Integer.MAX_VALUE);
                    case "POSITIVE_CODEC" -> intProvidersCodec(1, Integer.MAX_VALUE);
                    default -> null;
                };
            }
            if (VEC3I.equals(owner) && "CODEC".equals(name)) {
                return buildVec3iCodec(codecCls, dataResultCls);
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
            Object element = fromId.apply(id);
            if (element == null) {
                Supplier<String> msg = () -> "Unknown element id: " + id;
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, element);
        };
        Function<Object, Object> from = element -> {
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
            Integer id = (Integer) raw;
            Object element = fromInt.apply(id.intValue());
            if (element == null) {
                Supplier<String> msg = () -> "Unknown element id: " + id;
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, element);
        };
        Function<Object, Object> from = element -> {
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
    public static Object weightedCodecFromCodec(Object elementCodec) throws Exception {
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
    public static Object weightedCodecFromMapCodec(Object elementCodec) throws Exception {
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

        Object nonNegInt = boundedIntCodec(
                codecCls, dataResultCls, 0, Integer.MAX_VALUE, "Value must be non-negative: ");
        Object weightMapCodec = invokeUnwrapped(fieldOf, nonNegInt, "weight");

        Function<Object, Object> getValue = raw -> invokeUnwrapped(valueMethod, weightedCls.cast(raw));
        Function<Object, Object> getWeight = raw -> invokeUnwrapped(weightMethod, weightedCls.cast(raw));
        BiFunction<Object, Object, Object> makeWeighted = (val, weight) ->
                newInstanceUnwrapped(ctor, val, ((Integer) weight).intValue());

        Function<Object, Object> builder = instance -> {
            Object f1 = invokeUnwrapped(forGetter, elementCodec, getValue);
            Object f2 = invokeUnwrapped(forGetter, weightMapCodec, getWeight);
            Object p2 = invokeUnwrapped(instGroup, instance, f1, f2);
            return invokeUnwrapped(p2Apply, p2, instance, makeWeighted);
        };
        return invokeUnwrapped(rcbCreate, null, builder);
    }

    /**
     * Allocates a fresh verified bare shim instance of {@code HolderSetCodec} for
     * {@code RegistryCodecs.holderSet(...)} and {@code HolderSetCodec.create(...)}.
     */
    public static Object holderSetCodec(boolean requireElementCodec, Object elementCodec) throws Throwable {
        if (requireElementCodec && elementCodec == null) {
            throw new NullPointerException(
                    "Cannot invoke \"com.mojang.serialization.Codec.listOf()\" because \"elementCodec\" is null");
        }
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        return allocateShimCodec(HOLDER_SET_CODEC, codecCls, parent);
    }

    /**
     * Exact MC 26.3 {@code IntProviders.codec(int, int)}:
     * {@code validateCodec(minInclusive, maxInclusive, IntProviders.CODEC)}.
     */
    public static Object intProvidersCodec(int minInclusive, int maxInclusive) throws Exception {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Object base = buildIntProvidersCodec(codecCls, parent);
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

    private static boolean isIntProvidersCodecAvailable(Class<?> codecCls, ClassLoader parent) throws Exception {
        if (Driver.loader == null) return false;
        Class<?> ipCls = Driver.classFor(INT_PROVIDER);
        Class<?> ciCls = Driver.classFor(CONSTANT_INT);
        if (ipCls == null || ciCls == null) return false;
        ipCls.getMethod("minInclusive");
        ipCls.getMethod("maxInclusive");
        ciCls.getMethod("of", int.class);
        ciCls.getMethod("value");
        codecCls.getField("INT");
        codecCls.getMethod("either", codecCls, codecCls);
        codecCls.getMethod("xmap", Function.class, Function.class);
        codecCls.getMethod("validate", Function.class);
        Class<?> eitherCls = Class.forName("com.mojang.datafixers.util.Either", true, parent);
        eitherCls.getMethod("left", Object.class);
        eitherCls.getMethod("right", Object.class);
        eitherCls.getMethod("map", Function.class, Function.class);
        return true;
    }

    /**
     * Exact MC 26.3 {@code IntProviders.CODEC}:
     * {@code Codec.either(Codec.INT, dispatch).xmap(e -> e.map(ConstantInt::of, id), p -> p instanceof ConstantInt c ? left(c.value()) : right(p))}.
     * Non-constant dispatch decode/encode hits the lazy-refusing leaf and counts+refuses
     * {@code IntProviders#CODEC}.
     */
    private static Object buildIntProvidersCodec(Class<?> codecCls, ClassLoader parent) throws Exception {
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
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);

        boolean[] building = {true};
        try {
            Object dispatchLeaf = lazyRefusingCodec(
                    codecCls,
                    INT_PROVIDERS,
                    "CODEC",
                    "Lcom/mojang/serialization/Codec;",
                    building,
                    "KeyDispatchCodec[IntProviderType]");
            Object eitherCodec = invokeUnwrapped(codecEither, null, intCodec, dispatchLeaf);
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
        } finally {
            building[0] = false;
        }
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
        Object base = buildVec3iCodec(codecCls, dataResultCls);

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
        Object idCodec = buildIdentifierCodec(codecCls, dataResultCls);

        Function<Object, Object> toKey = id -> invokeUnwrapped(create, null, registryKey, id);
        Function<Object, Object> fromKey = rk -> invokeUnwrapped(identifier, rkCls.cast(rk));
        return invokeUnwrapped(xmap, idCodec, toKey, fromKey);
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
    private static Object buildCommonInfoMapCodec(Class<?> codecCls, ClassLoader parent) throws Exception {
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
        Function<Object, Object> maker = raw -> newInstanceUnwrapped(ctor, ((Boolean) raw).booleanValue());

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
                    codecCls, SPAWNER_DATA, "CODEC", "Lcom/mojang/serialization/MapCodec;", building, null);
            Object countLeaf = lazyRefusingCodec(
                    codecCls, SPAWNER_DATA, "CODEC", "Lcom/mojang/serialization/MapCodec;", building, null);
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
     * Exact {@code Codec$2} via {@code Codec.lazyInitialized(...).validate(...)} matching MC 26.3's
     * {@code EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL}; every {@code decode} or {@code encode}
     * hits the lazy-refusing leaf and counts+refuses {@code owner#name desc}.
     */
    private static Object buildLazyValidatedCodec(
            Class<?> codecCls, String owner, String name, String desc) throws Exception {
        Method lazyInit = codecCls.getMethod("lazyInitialized", Supplier.class);
        Method validate = codecCls.getMethod("validate", Function.class);
        boolean[] closed = {false};
        Supplier<Object> supplier = () -> lazyRefusingCodec(codecCls, owner, name, desc, closed, null);
        Object lazy = invokeUnwrapped(lazyInit, null, supplier);
        Function<Object, Object> refuse = raw -> {
            throw Bridge.countAndRefuse(owner, name, desc, "com/mojang/serialization/Codec#validate");
        };
        return invokeUnwrapped(validate, lazy, refuse);
    }

    /**
     * Exact {@code Codec$2} via {@code leaf.xmap(...)} where every {@code decode} or {@code encode}
     * hits the lazy-refusing leaf and counts+refuses {@code owner#name desc}.
     */
    private static Object buildLazyXmappedCodec(
            Class<?> codecCls, String owner, String name, String desc) throws Exception {
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
        boolean[] building = {true};
        try {
            Object leaf = lazyRefusingCodec(codecCls, owner, name, desc, building, owner + "#" + name);
            return invokeUnwrapped(xmap, leaf, Function.identity(), Function.identity());
        } finally {
            building[0] = false;
        }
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
        Function<Object, Object> factory = self -> lazyRefusingCodec(codecCls, owner, name, desc, closed, null);
        return invokeUnwrapped(recursive, null, recursiveName, factory);
    }

    /**
     * Dynamic-proxy {@code Codec} leaf that only allows DFU combinator construction while
     * {@code building[0]} is {@code true}; every other call (including {@code decode}, {@code encode},
     * {@code toString}, {@code equals}, {@code hashCode}) records the counted host call for
     * {@code owner#name desc} and throws {@link Refused}.
     */
    private static Object lazyRefusingCodec(
            Class<?> codecCls,
            String owner,
            String name,
            String desc,
            boolean[] building,
            String buildingToString) {
        InvocationHandler handler = (proxy, method, args) -> {
            if (building[0]) {
                String mn = method.getName();
                if ("toString".equals(mn) && method.getParameterCount() == 0 && buildingToString != null) {
                    return buildingToString;
                }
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
        Class<?> cls = Driver.classFor(internal);
        return Placeholders.allocateBare(cls);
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

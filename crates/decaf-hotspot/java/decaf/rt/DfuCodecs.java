package decaf.rt;

import java.lang.classfile.ClassBuilder;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.Label;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.DynamicCallSiteDesc;
import java.lang.constant.MethodHandleDesc;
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
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.Map;
import java.util.Optional;
import java.util.WeakHashMap;
import java.util.function.BiFunction;
import java.util.function.Consumer;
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
 *       ({@code itemStackTemplateFn3}), {@code Registry$$Lambda} (shared class via
 *       {@code registryLifecycleFnCtor}, 1 instance x4), {@code DataComponentPatch$$Lambda}
 *       ({@code dataComponentPatchFn}).</li>
 *   <li>{@code BlockPredicate.CODEC}: static once ({@code blockPredicateCodec} + Rust pin); prints
 *       {@code Registry$$Lambda} (shared class via {@code registryLifecycleFnCtor}, 1 instance x2)
 *       + DFU {@code Function$$Lambda} x2.</li>
 *   <li>{@code Recipe$CommonInfo.MAP_CODEC}: static once (Rust pin); prints {@code CommonInfo$$Lambda}
 *       ({@code commonInfoCtorFn}).</li>
 *   <li>{@code EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL}: static once (Rust pin); prints
 *       {@code EnvironmentAttributeMap$$Lambda} ({@code envAttrMapSupplier}).</li>
 *   <li>{@code Weighted.codec(Codec|MapCodec)}: fresh codec per call; non-capturing
 *       {@code Weighted::new} singleton cached once per session ({@code weightedMaker}).</li>
 *   <li>{@code Identifier.CODEC}, {@code Vec3i.CODEC}, {@code ExtraCodecs.NON_NEGATIVE_INT}: static
 *       once (Java-cached + Rust pin); no printed lambda identity; error suppliers are exact-shape
 *       owner-named hidden lambdas (on {@code fdcd7c055} production shims
 *       {@code IdentifierException(String)} runs cleanly and takes the verified
 *       {@code [String, IdentifierException]} shape; only on stripped surfaces lacking
 *       {@code IdentifierException} does it fall back to the unverified shape guarded by
 *       {@code Boundary} for both direct and parent-library reflection).</li>
 *   <li>{@code Vec3i.offsetCodec}, {@code ResourceKey.codec}: fresh per call over cached base.</li>
 *   <li>{@code ExtraCodecs.intRange}, {@code nonEmptyList}, {@code idResolverCodec} x2: fresh per
 *       call; no printed lambda identity; error suppliers are exact-shape {@code ExtraCodecs$$Lambda}
 *       instances (singleton for {@code nonEmptyList}, shared classes for capturing sites).</li>
 *   <li>{@code RegistryCodecs.holderSet}, {@code HolderSetCodec.create}: fresh bare shim per call
 *       (object identity {@code toString}).</li>
 *   <li>{@code Ingredient.CODEC}, {@code SpawnerData.CODEC}, {@code ComponentSerialization.CODEC},
 *       {@code Decoration.CODEC}, {@code BlockPos.CODEC}, {@code ExtraCodecs.POSITIVE_INT}: static
 *       once via Rust pin; never nested inside another modelled codec.</li>
 *   <li>{@code StreamCodec#apply(CodecOperation)}: stateless virtual dispatch via LVT op helper.</li>
 *   <li>{@code ByteBufCodecs.list()}: non-capturing lambda; single exact-shape
 *       {@code ByteBufCodecs$$Lambda} instance per session ({@code byteBufListOp}).</li>
 *   <li>{@code ByteBufCodecs.list(int)}, {@code collection(IntFunction[,int])},
 *       {@code fixedSizeList(int)}, {@code fixedSizeCollection(IntFunction,int)}: capturing
 *       lambdas; 1 exact-shape hidden {@code ByteBufCodecs$$Lambda} class per callsite per session
 *       ({@code byteBuf*Ctor}), fresh instance per call.</li>
 *   <li>{@code SinglePoolElement.TEMPLATE_CODEC} / {@code templateCodec()}: static
 *       {@code TEMPLATE_CODEC} cached once per session ({@code singlePoolElementTemplateCodec},
 *       {@code singlePoolElementEncoder}, {@code singlePoolElementRuntimeErr}); fresh
 *       {@code RecordCodecBuilder} per call.</li>
 *   <li>{@code StructureTemplatePool$Projection.CODEC} / {@code StructurePoolElement.projectionCodec()}:
 *       static {@code EnumCodec} cached once per session ({@code projectionCodec}); fresh
 *       {@code RecordCodecBuilder} per call.</li>
 *   <li>{@code LiquidSettings.CODEC} / {@code SinglePoolElement.overrideLiquidSettingsCodec()}:
 *       static {@code StringRepresentableCodec} cached once per session ({@code liquidSettingsCodec});
 *       fresh {@code RecordCodecBuilder} per call.</li>
 *   <li>{@code SinglePoolElement.processorsCodec()}: fresh {@code RecordCodecBuilder} per call over
 *       lazy-refusing leaf (never invents {@code toString()}).</li>
 *   <li>{@code DataComponentType.{CODEC,PERSISTENT_CODEC,VALUE_MAP_CODEC}},
 *       {@code DataComponentExactPredicate.CODEC}: static once per session; share
 *       {@code DataComponentType$$Lambda} Supplier + Function singletons.</li>
 *   <li>{@code DataComponentPredicate$Type.CODEC}, {@code DataComponentPredicate.CODEC}: static
 *       once per session; share {@code Registry$$Lambda} class ({@code registryLifecycleFnCtor},
 *       2 distinct instances) and {@code DataComponentPredicate$$Lambda} Function singleton.</li>
 *   <li>{@code DataComponentMatchers.CODEC}: static once per session ({@code MapCodec}); wraps
 *       cached {@code DataComponentExactPredicate.CODEC} and {@code DataComponentPredicate.CODEC},
 *       prints {@code DataComponentMatchers$$Lambda} BiFunction singleton.</li>
 *   <li>{@code MinMaxBounds$Ints.CODEC}: static once per session; prints
 *       {@code MinMaxBounds$Bounds$$Lambda} BiFunction singleton (shared across
 *       {@code ItemPredicate.CODEC}, {@code CollectionCountsPredicate}, {@code CollectionPredicate}).</li>
 *   <li>{@code ItemPredicate.CODEC}: static once per session; wraps bare {@code HolderSetCodec},
 *       cached {@code MinMaxBounds$Ints.CODEC}, cached {@code DataComponentMatchers.CODEC}, and
 *       {@code ItemPredicate$$Lambda} Function3 singleton.</li>
 *   <li>{@code CollectionContentsPredicate.codec}, {@code CollectionCountsPredicate$Entry.codec},
 *       {@code CollectionCountsPredicate.codec}, {@code CollectionPredicate.codec}: fresh per call;
 *       share cached {@code MinMaxBounds$Ints.CODEC} and non-capturing {@code Entry$$Lambda} /
 *       {@code CollectionPredicate$$Lambda} singletons per session.</li>
 *   <li>{@code MobEffect.CODEC}, {@code MobEffectInstance.CODEC}: static once per session;
 *       {@code MobEffectInstance.CODEC} wraps cached {@code MobEffect.CODEC} (sharing the session
 *       {@code Registry$$Lambda} class), {@code MapCodec.recursive("MobEffectInstance.Details", ...)},
 *       and {@code MobEffectInstance$$Lambda} BiFunction singleton.</li>
 *   <li>{@code FluidVariant.CODEC} (Fabric Transfer API): static once per session; prints
 *       {@code VariantCodecs$$Lambda} (BiFunction singleton), its own {@code Registry$$Lambda}
 *       instance x2 and the session's {@code DataComponentPatch$$Lambda}.</li>
 *   <li>{@code Variant.MAP_CODEC}, {@code Variant$SimpleModelState.MAP_CODEC},
 *       {@code CuboidItemModelWrapper$Unbaked.MAP_CODEC}: static once via Rust pin; exact class and
 *       keys over lazy-refusing leaves (never invents
 *       {@code toString()}).</li>
 *   <li>{@code ItemTintSources.CODEC}, {@code ExtraCodecs.ARGB_COLOR_CODEC}: static once via Rust
 *       pin; DFU's own graph, whose game callbacks count and refuse. The first prints two DFU
 *       {@code Function$$Lambda}s, the second none.</li>
 * </ul>
 *
 * <p>Two additional models derive from pinned Fabric shim signatures. The bridge
 * pins one {@code Direction.CODEC} enum codec per session. Each {@code TagKey.codec}
 * call maps the cached {@code Identifier.CODEC} to a fresh codec for its registry.
 */
public final class DfuCodecs {
    private static final String REGISTRY = "net/minecraft/core/Registry";
    private static final String DATA_COMPONENT_PATCH = "net/minecraft/core/component/DataComponentPatch";
    private static final String COMMON_INFO = "net/minecraft/world/item/crafting/Recipe$CommonInfo";
    private static final String INGREDIENT = "net/minecraft/world/item/crafting/Ingredient";
    private static final String ITEM_STACK_TEMPLATE = "net/minecraft/world/item/ItemStackTemplate";
    private static final String COMPONENT_SERIALIZATION = "net/minecraft/network/chat/ComponentSerialization";
    private static final String DYE_COLOR = "net/minecraft/world/item/DyeColor";
    private static final String DIRECTION = "net/minecraft/core/Direction";
    private static final String DECORATION = "net/minecraft/world/level/levelgen/GenerationStep$Decoration";
    private static final String SPAWNER_DATA = "net/minecraft/world/level/biome/MobSpawnSettings$SpawnerData";
    private static final String VARIANT = "net/minecraft/client/renderer/block/dispatch/Variant";
    private static final String SIMPLE_MODEL_STATE =
            "net/minecraft/client/renderer/block/dispatch/Variant$SimpleModelState";
    private static final String CUBOID_UNBAKED =
            "net/minecraft/client/renderer/item/CuboidItemModelWrapper$Unbaked";
    private static final String ITEM_TINT_SOURCES = "net/minecraft/client/color/item/ItemTintSources";
    private static final String ENV_ATTR_MAP = "net/minecraft/world/attribute/EnvironmentAttributeMap";
    private static final String HOLDER_SET_CODEC = "net/minecraft/core/registries/codec/HolderSetCodec";
    private static final String ENUM_CODEC = "net/minecraft/util/StringRepresentable$EnumCodec";
    private static final String WEIGHTED = "net/minecraft/util/random/Weighted";
    private static final String INT_PROVIDERS = "net/minecraft/util/valueproviders/IntProviders";
    private static final String INT_PROVIDER = "net/minecraft/util/valueproviders/IntProvider";
    private static final String CONSTANT_INT = "net/minecraft/util/valueproviders/ConstantInt";
    private static final String VEC3I = "net/minecraft/core/Vec3i";
    private static final String TAG_KEY = "net/minecraft/tags/TagKey";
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
    private static final String EXTRA_CODECS = "net/minecraft/util/ExtraCodecs";
    private static final String UTIL = "net/minecraft/util/Util";
    private static final String IDENTIFIER = "net/minecraft/resources/Identifier";
    private static final String IDENTIFIER_EXCEPTION = "net/minecraft/IdentifierException";
    private static final String BLOCK_POS = "net/minecraft/core/BlockPos";
    private static final String STREAM_CODEC = "net/minecraft/network/codec/StreamCodec";
    private static final String CODEC_OPERATION =
            "net/minecraft/network/codec/StreamCodec$CodecOperation";
    private static final String BYTE_BUF_CODECS = "net/minecraft/network/codec/ByteBufCodecs";
    private static final String BY_ID_MAP = "net/minecraft/util/ByIdMap";
    private static final String BOUNDS_STRATEGY = BY_ID_MAP + "$OutOfBoundsStrategy";
    private static final String DATA_COMPONENT_TYPE = "net/minecraft/core/component/DataComponentType";
    private static final String DATA_COMPONENT_EXACT_PREDICATE =
            "net/minecraft/core/component/DataComponentExactPredicate";
    private static final String DATA_COMPONENT_PREDICATE =
            "net/minecraft/core/component/predicates/DataComponentPredicate";
    private static final String DATA_COMPONENT_PREDICATE_TYPE =
            "net/minecraft/core/component/predicates/DataComponentPredicate$Type";
    private static final String DATA_COMPONENT_MATCHERS =
            "net/minecraft/advancements/predicates/DataComponentMatchers";
    private static final String MIN_MAX_BOUNDS_BOUNDS =
            "net/minecraft/advancements/predicates/MinMaxBounds$Bounds";
    private static final String MIN_MAX_BOUNDS_INTS =
            "net/minecraft/advancements/predicates/MinMaxBounds$Ints";
    private static final String ITEM_PREDICATE = "net/minecraft/advancements/predicates/ItemPredicate";
    private static final String COLLECTION_CONTENTS_PREDICATE =
            "net/minecraft/advancements/predicates/CollectionContentsPredicate";
    private static final String COLLECTION_COUNTS_PREDICATE =
            "net/minecraft/advancements/predicates/CollectionCountsPredicate";
    private static final String COLLECTION_COUNTS_ENTRY =
            "net/minecraft/advancements/predicates/CollectionCountsPredicate$Entry";
    private static final String COLLECTION_PREDICATE =
            "net/minecraft/advancements/predicates/CollectionPredicate";
    private static final String MOB_EFFECT = "net/minecraft/world/effect/MobEffect";
    private static final String MOB_EFFECT_INSTANCE = "net/minecraft/world/effect/MobEffectInstance";
    private static final String CONSUME_EFFECT = "net/minecraft/world/item/consume_effects/ConsumeEffect";

    private static final ClassDesc DFU_CODECS_DESC = ClassDesc.ofInternalName("decaf/rt/DfuCodecs");
    private static final ClassDesc FN_DESC = ClassDesc.of("java.util.function.Function");
    private static final ClassDesc BIFN_DESC = ClassDesc.of("java.util.function.BiFunction");
    private static final ClassDesc INT_FN_DESC = ClassDesc.of("java.util.function.IntFunction");
    private static final ClassDesc TO_INT_FN_DESC = ClassDesc.of("java.util.function.ToIntFunction");
    private static final ClassDesc SUP_DESC = ClassDesc.of("java.util.function.Supplier");
    private static final ClassDesc OPT_DESC = ClassDesc.of("java.util.Optional");
    private static final ClassDesc THROWABLE_DESC = ClassDesc.of("java.lang.Throwable");
    private static final ClassDesc CODEC_DESC = ClassDesc.ofInternalName("com/mojang/serialization/Codec");
    private static final ClassDesc MAP_CODEC_DESC = ClassDesc.ofInternalName("com/mojang/serialization/MapCodec");
    private static final ClassDesc RCB_DESC =
            ClassDesc.ofInternalName("com/mojang/serialization/codecs/RecordCodecBuilder");
    private static final ClassDesc ENC_DESC = ClassDesc.ofInternalName("com/mojang/serialization/Encoder");
    private static final ClassDesc OPS_DESC = ClassDesc.ofInternalName("com/mojang/serialization/DynamicOps");
    private static final ClassDesc DR_DESC = ClassDesc.ofInternalName("com/mojang/serialization/DataResult");
    private static final ClassDesc EITHER_DESC = ClassDesc.ofInternalName("com/mojang/datafixers/util/Either");
    private static final ClassDesc FN3_DESC = ClassDesc.ofInternalName("com/mojang/datafixers/util/Function3");
    private static final ClassDesc SC_DESC = ClassDesc.ofInternalName(STREAM_CODEC);
    private static final ClassDesc OP_DESC = ClassDesc.ofInternalName(CODEC_OPERATION);
    private static final ClassDesc BB_DESC = ClassDesc.ofInternalName(BYTE_BUF_CODECS);

    private static final DirectMethodHandleDesc LAMBDA_METAFACTORY = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC,
            ClassDesc.of("java.lang.invoke.LambdaMetafactory"),
            "metafactory",
            MethodTypeDesc.of(
                    ClassDesc.of("java.lang.invoke.CallSite"),
                    ClassDesc.of("java.lang.invoke.MethodHandles$Lookup"),
                    ConstantDescs.CD_String,
                    ClassDesc.of("java.lang.invoke.MethodType"),
                    ClassDesc.of("java.lang.invoke.MethodType"),
                    ClassDesc.of("java.lang.invoke.MethodHandle"),
                    ClassDesc.of("java.lang.invoke.MethodType")));

    private static final DynamicCallSiteDesc ARRAY_LIST_FACTORY_INDY = DynamicCallSiteDesc.of(
            LAMBDA_METAFACTORY,
            "apply",
            MethodTypeDesc.of(INT_FN_DESC),
            MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_int),
            MethodHandleDesc.ofConstructor(ClassDesc.of("java.util.ArrayList"), ConstantDescs.CD_int),
            MethodTypeDesc.of(ClassDesc.of("java.util.ArrayList"), ConstantDescs.CD_int));

    private static final Object HIDDEN_TRACK_LOCK = new Object();
    private static final WeakHashMap<Class<?>, Boolean> UNVERIFIED_HIDDEN_CLASSES = new WeakHashMap<>();
    private static volatile boolean hasUnverifiedHidden;

    /**
     * B1 safety net: returns {@code true} iff {@code cls} is a Decaf-defined hidden class whose
     * declared member shape is NOT oracle-verified against MC 26.3, so {@code Boundary} counts
     * {@code Class#getDeclared*} / {@code getRecordComponents} / {@code getNestMembers} on it.
     */
    public static boolean isUnverifiedHiddenClass(Class<?> cls) {
        if (!hasUnverifiedHidden || cls == null || !cls.isHidden()) {
            return false;
        }
        synchronized (HIDDEN_TRACK_LOCK) {
            return UNVERIFIED_HIDDEN_CLASSES.containsKey(cls);
        }
    }

    /** Fast check for {@code Boundary}: whether any unverified hidden class exists in this session. */
    public static boolean hasUnverifiedHiddenClasses() {
        return hasUnverifiedHidden;
    }

    private static final class OpsClassLoader extends ClassLoader {
        OpsClassLoader(ClassLoader parent) {
            super(parent);
        }

        Class<?> define(String binaryName, byte[] bytes) {
            return defineClass(binaryName, bytes, 0, bytes.length);
        }
    }

    private static final class SessionState {
        OpsClassLoader opsLoader;
        // Generated non-hidden op helpers (exact LocalVariableTable for HotSpot helpful NPEs).
        MethodHandle opEitherLeft;
        MethodHandle opIdResolverFlatXmap;
        MethodHandle opFromIdApply;
        MethodHandle opToIdApply;
        MethodHandle opFromIntApply;
        MethodHandle opToIntApply;
        MethodHandle opWeightedFieldOf;
        MethodHandle opWeightedForGetter;
        MethodHandle opHolderSetListOf;
        MethodHandle opValidateCodec;
        MethodHandle opNonEmptyListValidate;
        MethodHandle opIdentifierIndexOf;
        MethodHandle opRegistryIdentifier;
        MethodHandle opRegistryTest;
        MethodHandle opStreamCodecApply;
        MethodHandle opVec3iToIntStream;
        MethodHandle opVec3iOffsetCheck;
        MethodHandle opBlockPosToIntStream;
        MethodHandle opIntProviderValidate;

        // Cached static codecs & non-capturing singletons.
        Function<Object, Object> weightedValueGetter;
        Function<Object, Object> weightedWeightGetter;
        Function<Object, Object> resourceKeyIdentifierGetter;
        Function<Object, Object> streamKeyIdentifierGetter;
        Function<Object, Object> tagKeyLocationGetter;
        Function<Object, Object> streamTagLocationGetter;
        Function<Object, Object> structurePoolElementProjectionGetter;
        Function<Object, Object> commonInfoShowNotificationGetter;
        Function<Object, Object> vec3iToIntStreamFn;
        Function<Object, Object> blockPosToIntStreamFn;
        MethodHandle vec3iOffsetCheckCtor;
        MethodHandle intProviderValidateCtor;
        // Actual #705 placeholder objects only. Never compare their keys, classes or equals.
        final IdentityHashMap<Object, CodecField> countedCodecFields = new IdentityHashMap<>();
        Object tagCodec;
        Object jsonCodec;
        long tagEpoch;
        Object unitCodec;
        long unitEpoch;
        Object identifierCodec;
        Object soundNameCodec;
        Object structureSetNameCodec;
        Object globalPosCodec;
        Object fluidVariantCodec;
        Object vectorCodec;
        Object uuidNameCodec;
        Object itemNameCodec;
        Object levelNameCodec;
        Object lootTableNameCodec;
        Object patchNameCodec;
        Supplier<String> notTag;
        Object blockStateNameCodec;
        /** By owner, the codec whose name a registry-dispatched {@code CODEC} field has. */
        final Map<String, Object> dispatchNameCodecs = new HashMap<>();
        Object conditionNameCodec;
        Object processorNameCodec;
        String rgbName;
        final IdentityHashMap<Object, String> rangeNames = new IdentityHashMap<>();
        Object intervalPair;
        MethodHandle valueSerializerCtor;
        Object compoundNameCodec;
        Object materialNameCodec;
        OptionalDefault emptyComponents;
        OptionalDefault targetX;
        OptionalDefault anyFuel;
        String optionalStackName;
        Object vec3iCodec;
        Object nonNegativeIntCodec;
        Object floatCodec;
        Object floatDefault;
        long floatEpoch;
        Object intProvidersCodec;
        Object blockPredicateCodec;
        Object singlePoolElementTemplateCodec;
        Object projectionCodec;
        Object liquidSettingsCodec;
        Object dataComponentTypeCodec;
        Object dataComponentTypePersistentCodec;
        Object dataComponentTypeValueMapCodec;
        Object dataComponentExactPredicateCodec;
        Object dataComponentPredicateTypeCodec;
        Object dataComponentPredicateCodec;
        Object dataComponentMatchersCodec;
        Object minMaxBoundsIntsCodec;
        Object itemPredicateCodec;
        Object mobEffectCodec;
        Object mobEffectDetailsMapCodec;
        Object mobEffectInstanceCodec;
        BiFunction<Object, Object, Object> weightedMaker;
        Object byteBufListOp;
        Function<Object, Object> dataComponentPatchFn;
        Function<Object, Object> commonInfoCtorFn;
        Supplier<Object> envAttrMapSupplier;
        Object itemStackTemplateFn3;
        Object singlePoolElementEncoder;
        Function<Object, Object> identifierToStringFn;
        Supplier<String> singlePoolElementRuntimeErr;
        Supplier<String> nonEmptyListErr;
        Function<Object, Object> positiveIntMsgFn;
        Function<Object, Object> nonNegativeIntMsgFn;
        Supplier<Object> dataComponentTypeLazySupplier;
        Function<Object, Object> dataComponentTypeValueCodecFn;
        Function<Object, Object> dataComponentPredicateValueCodecFn;
        BiFunction<Object, Object, Object> dataComponentMatchersCtorFn;
        BiFunction<Object, Object, Object> minMaxBoundsCtorFn;
        Object itemPredicateCtorFn;
        BiFunction<Object, Object, Object> collectionCountsEntryCtorFn;
        Object collectionPredicateCtorFn;
        BiFunction<Object, Object, Object> mobEffectInstanceCtorFn;

        // Cached hidden-lambda constructors (one class per owner/indy-site per session).
        MethodHandle streamKeyCtor;
        MethodHandle streamTagCtor;
        MethodHandle ordinalZeroCtor;
        MethodHandle ordinalWrapCtor;
        MethodHandle byteBufListBoundedCtor;
        MethodHandle byteBufCollectionOpCtor;
        MethodHandle byteBufCollectionBoundedOpCtor;
        MethodHandle byteBufFixedSizeListCtor;
        MethodHandle byteBufFixedSizeCollectionOpCtor;
        MethodHandle registryLifecycleFnCtor;
        // Registry.byNameCodec makes a fresh wrapper each time. Keep a tag only
        // as long as its hidden function is live. These functions inherit
        // Object.equals/hashCode and the values contain no reference to them.
        final WeakHashMap<Object, String[]> registryRefusalTags = new WeakHashMap<>();
        MethodHandle idResolverFromIdErrCtor;
        MethodHandle idResolverToIdErrCtor;
        MethodHandle idResolverIntFromErrCtor;
        MethodHandle idResolverIntToErrCtor;
        MethodHandle extraCodecsIntRangeErrCtor;
        MethodHandle extraCodecsIntRangeMsgFnCtor;
        MethodHandle intProvidersTooLowErrCtor;
        MethodHandle intProvidersTooHighErrCtor;
        MethodHandle vec3iOffsetErrCtor;
        MethodHandle utilFixedSizeErrCtor;
        MethodHandle identifierReadErrExactCtor;
        MethodHandle identifierReadErrFallbackCtor;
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
        synchronized (HIDDEN_TRACK_LOCK) {
            UNVERIFIED_HIDDEN_CLASSES.clear();
            hasUnverifiedHidden = false;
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

    // Keep this producer separate from all registration authorities. The
    // TagEntry value stays opaque, even after a counted mutable-field write.
    private static void admitTagCodec(Object receiver, long epoch) {
        if (Driver.loader == null || !(receiver instanceof Placeholder)) return;
        SessionState state = session();
        synchronized (state.countedCodecFields) {
            state.tagCodec = receiver;
            state.tagEpoch = epoch;
        }
    }

    // Unit.CODEC gets no registration default. Its one use is Codec.orElse(value).
    private static void admitUnitCodec(Object receiver, long epoch) {
        if (Driver.loader == null || !(receiver instanceof Placeholder)) return;
        SessionState state = session();
        synchronized (state.countedCodecFields) {
            state.unitCodec = receiver;
            state.unitEpoch = epoch;
        }
    }

    static boolean admittedUnitCodec(Object receiver) {
        SessionSlot slot = activeSession;
        if (receiver == null || slot == null || slot.loader() != Driver.loader) return false;
        var state = slot.state();
        long epoch;
        synchronized (state.countedCodecFields) {
            if (state.unitCodec != receiver) return false;
            epoch = state.unitEpoch;
        }
        return epoch == Carriers.factsEpoch();
    }

    // The two producers remain opaque. Their identities are useful only
    // together at a verified literal registration. No keys authorize use.
    private static void observeFloatFactory(Object value, long epoch, boolean codec) {
        if (Driver.loader == null || value == null) return;
        var s = session();
        synchronized (s.countedCodecFields) {
            if (codec) {
                s.floatCodec = value;
                s.floatEpoch = epoch;
                s.floatDefault = null;
            } else if (s.floatCodec != null && s.floatEpoch == epoch) {
                s.floatDefault = value;
            }
        }
    }

    static boolean consumeFloatPair(Object codec, Object fallback) {
        SessionSlot slot = activeSession;
        if (slot == null || slot.loader() != Driver.loader || codec == null || fallback == null) return false;
        var s = slot.state();
        long epoch;
        synchronized (s.countedCodecFields) {
            if (s.floatCodec != codec || s.floatDefault != fallback) return false;
            epoch = s.floatEpoch;
            s.floatCodec = null;
            s.floatDefault = null;
        }
        return epoch == Carriers.factsEpoch();
    }

    private record OptionalDefault(Object value, long epoch) {}

    // The value Rust passes for each counted static default (`admit_counted_static_field`).
    static final int DEFAULT_TARGET_X = 0;
    static final int DEFAULT_COMPONENTS = 1;
    /** SlotDisplay$AnyFuel.INSTANCE, read while no selected Mixin could change it, the codec it
     * stands beside or DFU's optional default. */
    static final int DEFAULT_ANY_FUEL = 2;

    private static void admitOptionalDefault(Object value, long epoch, int kind) {
        if (Driver.loader == null || value == null) return;
        var s = session();
        synchronized (s.countedCodecFields) {
            var field = new OptionalDefault(value, epoch);
            switch (kind) {
                case DEFAULT_TARGET_X -> s.targetX = field;
                case DEFAULT_COMPONENTS -> s.emptyComponents = field;
                case DEFAULT_ANY_FUEL -> s.anyFuel = field;
                default -> { }
            }
        }
    }

    static boolean optionalDefault(Object receiver, Object value, int kind) {
        var field = liveCodecField(receiver);
        if (field == null || value == null) return false;
        var s = session();
        synchronized (s.countedCodecFields) {
            var fallback = switch (kind) {
                case DEFAULT_TARGET_X -> s.targetX;
                case DEFAULT_COMPONENTS -> s.emptyComponents;
                case DEFAULT_ANY_FUEL -> s.anyFuel;
                default -> null;
            };
            return fallback != null && fallback.epoch() == field.epoch() && fallback.value() == value;
        }
    }

    static boolean admittedTagCodec(Object receiver) {
        SessionSlot slot = activeSession;
        if (receiver == null || slot == null || slot.loader() != Driver.loader) return false;
        var state = slot.state();
        long epoch;
        synchronized (state.countedCodecFields) {
            if (state.tagCodec != receiver) return false;
            epoch = state.tagEpoch;
        }
        return epoch == Carriers.factsEpoch();
    }

    private record CodecField(long epoch, boolean mappingSource, boolean authlib,
            boolean blockState, boolean placement, boolean exactName, boolean enumDefault,
            boolean storedExact) {}

    /**
     * A field with an unknown DFU name cannot be safely materialized as a Codec$2.
     * Its read still counts. Rust admits the identity of the resulting placeholder
     * only after checking the original static route, surface and handle provenance.
     * This JNI upcall holds the bridge state, so it must never call mod code.
     */
    private static void admitCodecField(Object receiver, long epoch, boolean mappingSource,
            boolean authlib, boolean blockState, boolean placement, boolean exactName,
            boolean enumDefault, boolean storedExact) {
        if (Driver.loader == null || !(receiver instanceof Placeholder)) return;
        var fields = session().countedCodecFields;
        synchronized (fields) {
            fields.put(receiver, new CodecField(epoch, mappingSource, authlib, blockState, placement,
                    exactName, enumDefault, storedExact));
        }
    }

    /**
     * The parent DFU 10.0.21 methods below construct wrappers without consulting
     * the receiver. fieldOf captures its name in a supplier, optionalFieldOf
     * constructs OptionalFieldCodec, and listOf constructs ListCodec. The exact
     * receiver stays inside each wrapper. All data operations and any attempt to
     * stringify that receiver still reach the ordinary counted refusal. In
     * particular xmap reads the receiver's name eagerly. The separate
     * CompoundTag, EntityType and Material mapping path counts that operation and returns
     * another #705.
     */
    static boolean pinnedRegistrationDefaults(Class<?> type) {
        // Once per placeholder class, with no class initialization or mod lookup.
        String pkg = "com.mojang.serialization.";
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        if (type.getClassLoader() != parent || !type.getName().equals(pkg + "Codec")) return false;
        try {
            return Carriers.pinnedClass(type,
                            "e484b1e2e712891e207a1f8f2f7a0d908544e9dfd30b19f7460045654727dc00")
                    && Carriers.pinnedClass(Class.forName(pkg + "Codec$2", false, parent),
                            "5a6e8337a93fa10d8dcd3151ef99bebc294cc41e0a06133733df28869c40103f")
                    && Carriers.pinnedClass(Class.forName(pkg + "Encoder", false, parent),
                            "5c60d11f6e76c3f96f70ac03be84ed37006e9cd17d9ffe8c6f0dbd246e7dcb82")
                    && Carriers.pinnedClass(Class.forName(pkg + "Decoder", false, parent),
                            "51e1a2e002a4a3ba6ddb388a86a81e1bbd406dae52eb08a299fea2928bec4ee0")
                    && Carriers.pinnedClass(Class.forName(pkg + "MapCodec$2", false, parent),
                            "d19476a21bebf12ac26ea0ea745ef2c72c79be072f372878ac5ddbb839c3d53b")
                    && Carriers.pinnedClass(Class.forName(pkg + "MapCodec", false, parent),
                            "13f446155fd0a5bbf2367c85a3997062ebb57dacf30a71a5c8e5d94077d21b05")
                    && Carriers.pinnedClass(Class.forName(pkg + "codecs.FieldEncoder", false, parent),
                            "3fd2b71d9b365c2956b0ecbefabc2e473ed883c6203bd5ac21cea1f510866b75")
                    && Carriers.pinnedClass(Class.forName(pkg + "codecs.FieldDecoder", false, parent),
                            "a4664a24275f7c87aed935b2c70346535108c57e97460a6abb2e9def5bfaa05d")
                    && Carriers.pinnedClass(Class.forName(pkg + "codecs.OptionalFieldCodec", false, parent),
                            "f144037c701c95df9c7ac755ba6d521700a8a867cfbc85a1945478e7b8c8a702")
                    && Carriers.pinnedClass(Class.forName(pkg + "codecs.ListCodec", false, parent),
                            "1477156b8a7e8cf5981c32d7a038303c6495fcd6854029c90553e5892aac4699");
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    static boolean registrationDefault(Class<?> type, Method method, String descriptor) {
        if (type != method.getDeclaringClass() || !method.isDefault() || method.isBridge()) {
            return false;
        }
        return switch (method.getName()) {
            case "fieldOf", "optionalFieldOf" ->
                    descriptor.equals("(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec;");
            case "listOf" -> descriptor.equals("()Lcom/mojang/serialization/Codec;");
            default -> false;
        };
    }

    /** Further pins for the real encoder and decoder captures. */
    static boolean pinnedMappingDefaults() {
        String pkg = "com.mojang.serialization.";
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        try {
            return Carriers.pinnedClass(Class.forName(pkg + "Encoder$1", false, parent),
                            "82af23a5705684c40832a3c7f67099b4e017e2a74758406459215bd90299920b")
                    && Carriers.pinnedClass(Class.forName(pkg + "Encoder$2", false, parent),
                            "e03100ed8b6d38f79e9ab1602b9be2262a22c31ca11620dd61e8619a583d4549")
                    && Carriers.pinnedClass(Class.forName(pkg + "Decoder$1", false, parent),
                            "f562f9949cca03af7ae1b2233ff4832c72262dac32408f2db37aa0d41c2ba9fd")
                    && Carriers.pinnedClass(Class.forName(pkg + "Decoder$2", false, parent),
                            "e435d6b725d0ef5b536e7b80cf342deae8798c2c479e08ecf044a29a323f33a4")
                    && Carriers.pinnedClass(Class.forName(pkg + "MapEncoder", false, parent),
                            "2054a55a26e3c83e3fdf3e64e199e52d11cf10843aca98c2a2c11e5024ada75c")
                    && Carriers.pinnedClass(Class.forName(pkg + "MapDecoder", false, parent),
                            "2f4f5da1623c7d2280cae804738354f1a5365f71a836a98cd3475b0c58e929c4");
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    private static CodecField liveCodecField(Object receiver) {
        SessionSlot slot = activeSession;
        if (slot == null || slot.loader() != Driver.loader) return null;
        var fields = slot.state().countedCodecFields;
        CodecField field;
        synchronized (fields) {
            field = fields.get(receiver);
        }
        return field != null && field.epoch() == Carriers.factsEpoch() ? field : null;
    }

    /**
     * Whether {@code checkcast target} of this counted field read succeeds in the game too. The
     * field was admitted while no selected Mixin could change the store in {@code <clinit>},
     * so it holds the codec the game built: not null, and a {@code Codec}. Only DFU's three
     * interfaces of that declared type qualify. A cast to anything else depends on the
     * codec's own class, which stays unknown.
     */
    static boolean admittedCodecCast(Object receiver, String target) {
        CodecField field = liveCodecField(receiver);
        if (field == null || !field.storedExact()) return false;
        String name = switch (target) {
            case "com/mojang/serialization/Codec" -> "com.mojang.serialization.Codec";
            case "com/mojang/serialization/Encoder" -> "com.mojang.serialization.Encoder";
            case "com/mojang/serialization/Decoder" -> "com.mojang.serialization.Decoder";
            default -> null;
        };
        if (name == null) return false;
        try {
            return Class.forName(name, false, DfuCodecs.class.getClassLoader()).isInstance(receiver);
        } catch (ClassNotFoundException absent) {
            return false;
        }
    }

    static boolean admittedCodecField(Object receiver, boolean mappingOnly) {
        CodecField field = liveCodecField(receiver);
        return field != null && (!mappingOnly || field.mappingSource());
    }

    /** CompoundTag.CODEC or Material.CODEC, read while no selected Mixin could have changed
     * the stored codec or anything its name holds. */
    static boolean admittedExactName(Object receiver) {
        CodecField field = liveCodecField(receiver);
        return field != null && field.exactName();
    }

    /** Heightmap.Types.CODEC, read while no selected Mixin could have replaced the EnumCodec
     * or its inherited Codec.optionalFieldOf(String, Object). Its names and data stay unknown. */
    static boolean admittedEnumDefault(Object receiver) {
        CodecField field = liveCodecField(receiver);
        return field != null && field.enumDefault();
    }

    static boolean admittedPlacement(Object receiver) {
        CodecField field = liveCodecField(receiver);
        return field != null && field.placement();
    }

    static boolean admittedBlockStateCodec(Object receiver) {
        CodecField field = liveCodecField(receiver);
        return field != null && field.blockState();
    }

    static boolean admittedBlockState(Object receiver) {
        return admittedBlockStateCodec(receiver);
    }

    static boolean admittedAuthlib(Object receiver) {
        CodecField field = liveCodecField(receiver);
        return field != null && field.authlib();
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
                if ("JSON".equals(name)) {
                    return Driver.loader != null && Driver.classFor(EXTRA_CODECS) != null
                            && pinnedRegistrationDefaults(codecCls) && pinnedMappingDefaults()
                            && Carriers.pinnedClass(Class.forName("com.mojang.serialization.JsonOps", false, parent),
                                    "ce4d7acda943591fad22e0e0617acca5e455a038d6e7447aef33c124fa779de7")
                            && Carriers.pinnedClass(Class.forName("com.mojang.serialization.Dynamic", false, parent),
                                    "6992b9e61346c376d0bbb65ba6dffb8b2ce2e18fb70e8ee40001178e75df1c7e");
                }
                if ("ARGB_COLOR_CODEC".equals(name)) {
                    return isTintCodecAvailable(EXTRA_CODECS, codecCls, parent);
                }
                if (!"NON_NEGATIVE_INT".equals(name) && !"POSITIVE_INT".equals(name)) {
                    return false;
                }
                if (Driver.loader == null || Driver.classFor(EXTRA_CODECS) == null) return false;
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
            if (GLOBAL_POS.equals(owner) && ("CODEC".equals(name) || "MAP_CODEC".equals(name))) {
                Class<?> type = Driver.classFor(owner);
                return Carriers.isShim(type)
                        && Carriers.pinnedClass(type, "3ce055c0ef6e673f223e2dd320e4c8cf722a306e1f129c3e8f801db0b1d62594")
                        && recordPairAvailable(parent) && isAvailable(BLOCK_POS, "CODEC")
                        && isAvailable(IDENTIFIER, "CODEC");
            }
            if (FLUID_VARIANT.equals(owner) && "CODEC".equals(name)) {
                return isFluidVariantCodecAvailable(codecCls, parent);
            }
            if ("net/minecraft/core/BlockPos".equals(owner) && "CODEC".equals(name)) {
                if (Driver.loader == null) return false;
                Class<?> posCls = Driver.classFor("net/minecraft/core/BlockPos");
                if (posCls == null || Driver.classFor(UTIL) == null) return false;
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
            if ((DECORATION.equals(owner) || DIRECTION.equals(owner) || DYE_COLOR.equals(owner)) && "CODEC".equals(name)) {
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
            if ((VARIANT.equals(owner) || SIMPLE_MODEL_STATE.equals(owner) || CUBOID_UNBAKED.equals(owner))
                    && "MAP_CODEC".equals(name)) {
                return isModelRecordCodecAvailable(owner, codecCls, parent);
            }
            if (ITEM_TINT_SOURCES.equals(owner) && "CODEC".equals(name)) {
                return isTintCodecAvailable(owner, codecCls, parent) && isAvailable(IDENTIFIER, "CODEC");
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
            if (DATA_COMPONENT_TYPE.equals(owner)
                    && ("CODEC".equals(name) || "PERSISTENT_CODEC".equals(name) || "VALUE_MAP_CODEC".equals(name))) {
                return isDataComponentTypeCodecAvailable(codecCls);
            }
            if (DATA_COMPONENT_EXACT_PREDICATE.equals(owner) && "CODEC".equals(name)) {
                return isDataComponentTypeCodecAvailable(codecCls)
                        && Driver.classFor(DATA_COMPONENT_EXACT_PREDICATE) != null;
            }
            if (DATA_COMPONENT_PREDICATE_TYPE.equals(owner) && "CODEC".equals(name)) {
                return isDataComponentPredicateTypeCodecAvailable(codecCls, parent);
            }
            if (DATA_COMPONENT_PREDICATE.equals(owner) && "CODEC".equals(name)) {
                return isDataComponentPredicateCodecAvailable(codecCls, parent);
            }
            if (DATA_COMPONENT_MATCHERS.equals(owner) && "CODEC".equals(name)) {
                return isDataComponentMatchersCodecAvailable(codecCls, parent);
            }
            if (MIN_MAX_BOUNDS_INTS.equals(owner) && "CODEC".equals(name)) {
                return isMinMaxBoundsIntsCodecAvailable(codecCls, parent);
            }
            if (ITEM_PREDICATE.equals(owner) && "CODEC".equals(name)) {
                return isItemPredicateCodecAvailable(codecCls, parent);
            }
            if (MOB_EFFECT.equals(owner) && "CODEC".equals(name)) {
                return isMobEffectCodecAvailable(codecCls, parent);
            }
            if (MOB_EFFECT_INSTANCE.equals(owner) && "CODEC".equals(name)) {
                return isMobEffectInstanceCodecAvailable(codecCls, parent);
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
            if ("resourceKeyStreamCodec".equals(kind) || "tagKeyStreamCodec".equals(kind)) {
                if (Driver.loader == null) return false;
                boolean tag = "tagKeyStreamCodec".equals(kind);
                Class<?> key = Driver.classFor(RESOURCE_KEY);
                Class<?> owner = tag ? Driver.classFor(TAG_KEY) : key;
                Class<?> id = Driver.classFor(IDENTIFIER);
                Class<?> stream = Driver.classFor(STREAM_CODEC);
                if (!Carriers.pinnedClass(key,
                                "c5a5405d0f5c74dd16a209f2ebb5d56c23fb0c9efd80539d93899d6e7adae19f")
                        || tag && !Carriers.pinnedClass(owner,
                                "0290d345b05624b8cf17d85c2410feb3ac14d672de0bb436247bf5d4c2bd1426")
                        || !Carriers.pinnedClass(id,
                                "4ba62c19459f0540be61499fdc10469424ca4de7e1ad9a3146828e362aa86eae")
                        || !Carriers.pinnedClass(stream,
                                "672b1755d78f5661b0b9a85ad8a9c1d047f93552e33823e2b2e9dbd115b00b95")
                        || !Carriers.pinnedClass(Driver.classFor(STREAM_CODEC + "$4"),
                                "04227fdff477b04f96713bb7e5973983f08e632a990252c999cb51adbbbac582")) return false;
                Method bind = owner.getDeclaredMethod("lambda$streamCodec$0", key, id);
                Method base = id.getMethod("$decaf$get$STREAM_CODEC");
                Method create = owner.getMethod("create", key, id);
                Method get = owner.getMethod(tag ? "location" : "identifier");
                Method map = stream.getMethod("map", Function.class, Function.class);
                return bind.isSynthetic() && Modifier.isStatic(bind.getModifiers()) && bind.getReturnType() == owner
                        && base.isSynthetic() && Modifier.isStatic(base.getModifiers()) && base.getReturnType() == stream
                        && Modifier.isStatic(create.getModifiers()) && create.getReturnType() == owner
                        && !Modifier.isStatic(get.getModifiers()) && get.getReturnType() == id
                        && !Modifier.isStatic(map.getModifiers()) && map.getReturnType() == stream;
            }
            if ("byIdMapContinuous".equals(kind)) {
                if (Driver.loader == null) return false;
                Class<?> owner = Driver.classFor(BY_ID_MAP);
                Class<?> bounds = Driver.classFor(BOUNDS_STRATEGY);
                if (!Carriers.pinnedClass(owner,
                                "c6ade54a04c42c2f75cbe0572747787e35957b3713e282e7665c8610a0debca7")
                        || !Carriers.pinnedClass(bounds,
                                "c0c416131f695fdb6b27411a148cffb28288b3d3bb67bc99271cbf6a414f3876")
                        || !bounds.isEnum() || bounds.getSuperclass() != Enum.class) return false;
                Method continuous = owner.getMethod("continuous", ToIntFunction.class, Object[].class, bounds);
                return Modifier.isStatic(continuous.getModifiers()) && continuous.getReturnType() == IntFunction.class;
            }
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
            if ("fromValues".equals(kind)) {
                return isFactoryAvailable("orCompressed") && isFactoryAvailable("idResolverCodecInt")
                        && isShimCodecAvailable(STRING_REPRESENTABLE_CODEC, codecCls, parent)
                        && Carriers.pinnedClass(Driver.classFor("net/minecraft/util/StringRepresentable"),
                                "c931e696889f6f6fe58900790c7a25b4359596160cfaed036617ed63e855541d")
                        && Carriers.pinnedClass(Driver.classFor(STRING_REPRESENTABLE_CODEC),
                                "3bd6efd5e024b616c53ed33944d3d701664583825d091787a9a6145004e6b0af");
            }
            if ("orCompressed".equals(kind)) {
                return Driver.loader != null && Carriers.isCompressedCodecShim(Driver.classFor(EXTRA_CODECS + "$2"));
            }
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
                    if (Driver.loader == null || Driver.classFor(EXTRA_CODECS) == null) yield false;
                    codecCls.getMethod("flatXmap", Function.class, Function.class);
                    yield true;
                }
                case "idResolverCodecInt" -> {
                    if (Driver.loader == null || Driver.classFor(EXTRA_CODECS) == null) yield false;
                    codecCls.getField("INT");
                    codecCls.getMethod("flatXmap", Function.class, Function.class);
                    yield true;
                }
                case "intRange" -> {
                    if (Driver.loader == null || Driver.classFor(EXTRA_CODECS) == null) yield false;
                    codecCls.getField("INT");
                    codecCls.getMethod("validate", Function.class);
                    yield true;
                }
                case "weightedCodecFromMapCodec", "weightedCodecFromCodec" -> {
                    if (Driver.loader == null || Driver.classFor(EXTRA_CODECS) == null) yield false;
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
                    if (Driver.loader == null || Driver.classFor(INT_PROVIDERS) == null) yield false;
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
                    if (Driver.loader == null || Driver.classFor(EXTRA_CODECS) == null) yield false;
                    codecCls.getMethod("validate", Function.class);
                    yield true;
                }
                case "compactListCodec" -> {
                    if (Driver.loader == null || Driver.classFor(EXTRA_CODECS) == null) yield false;
                    codecCls.getMethod("listOf");
                    codecCls.getMethod("either", codecCls, codecCls);
                    codecCls.getMethod("xmap", Function.class, Function.class);
                    Class<?> eitherCls = Class.forName("com.mojang.datafixers.util.Either", true, parent);
                    eitherCls.getMethod("map", Function.class, Function.class);
                    eitherCls.getMethod("left", Object.class);
                    eitherCls.getMethod("right", Object.class);
                    yield true;
                }
                case "registryByNameCodec" -> isRegistryByNameLazyAvailable(codecCls, parent)
                        && isAvailable(IDENTIFIER, "CODEC");
                case "tagKeyCodec", "hashedTagKeyCodec" -> {
                    if (Driver.loader == null || !isAvailable(IDENTIFIER, "CODEC")) yield false;
                    Class<?> tag = Driver.classFor(TAG_KEY);
                    Class<?> key = Driver.classFor(RESOURCE_KEY);
                    Class<?> id = Driver.classFor(IDENTIFIER);
                    if (tag == null || key == null || id == null) yield false;
                    Method create = tag.getMethod("create", key, id);
                    Method location = tag.getMethod("location");
                    codecCls.getMethod("xmap", Function.class, Function.class);
                    yield Modifier.isStatic(create.getModifiers()) && create.getReturnType() == tag
                            && !Modifier.isStatic(location.getModifiers()) && location.getReturnType() == id;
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
                case "collectionContentsPredicateCodec" -> {
                    if (Driver.loader == null || Driver.classFor(COLLECTION_CONTENTS_PREDICATE) == null) yield false;
                    codecCls.getMethod("listOf");
                    codecCls.getMethod("xmap", Function.class, Function.class);
                    yield true;
                }
                case "collectionCountsEntryCodec", "collectionCountsPredicateCodec" -> {
                    if (!isMinMaxBoundsIntsCodecAvailable(codecCls, parent)) yield false;
                    if (Driver.classFor(COLLECTION_COUNTS_PREDICATE) == null
                            || Driver.classFor(COLLECTION_COUNTS_ENTRY) == null) yield false;
                    codecCls.getMethod("fieldOf", String.class);
                    codecCls.getMethod("listOf");
                    codecCls.getMethod("xmap", Function.class, Function.class);
                    requireRecordCodecBuilderP2(parent);
                    yield true;
                }
                case "collectionPredicateCodec" -> {
                    if (!isMinMaxBoundsIntsCodecAvailable(codecCls, parent)) yield false;
                    if (Driver.classFor(COLLECTION_CONTENTS_PREDICATE) == null
                            || Driver.classFor(COLLECTION_COUNTS_PREDICATE) == null
                            || Driver.classFor(COLLECTION_COUNTS_ENTRY) == null
                            || Driver.classFor(COLLECTION_PREDICATE) == null) yield false;
                    codecCls.getMethod("fieldOf", String.class);
                    codecCls.getMethod("optionalFieldOf", String.class);
                    codecCls.getMethod("listOf");
                    codecCls.getMethod("xmap", Function.class, Function.class);
                    requireRecordCodecBuilderP3(parent);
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
                    case "JSON" -> jsonConverter(codecCls, parent);
                    case "ARGB_COLOR_CODEC" ->
                            isAvailable(owner, name) ? buildArgbColorCodec(codecCls) : null;
                    case "NON_NEGATIVE_INT" -> getOrBuildNonNegativeIntCodec(codecCls, dataResultCls);
                    case "POSITIVE_INT" -> intRangeWithMessage(
                            codecCls, dataResultCls, 1, Integer.MAX_VALUE, getOrBuildPositiveIntMsgFn());
                    default -> null;
                };
            }
            if ("net/minecraft/resources/Identifier".equals(owner) && "CODEC".equals(name)) {
                return getOrBuildIdentifierCodec(codecCls, dataResultCls);
            }
            if (GLOBAL_POS.equals(owner) && ("CODEC".equals(name) || "MAP_CODEC".equals(name))) {
                if (!isAvailable(owner, name)) return null;
                return globalPosCodec(codecCls, dataResultCls, "MAP_CODEC".equals(name));
            }
            if (FLUID_VARIANT.equals(owner) && "CODEC".equals(name)) {
                if (!isAvailable(owner, name)) return null;
                return fluidVariantCodec(codecCls, dataResultCls, parent);
            }
            if ("net/minecraft/core/BlockPos".equals(owner) && "CODEC".equals(name)) {
                return buildBlockPosCodec(codecCls, dataResultCls);
            }
            if (COMMON_INFO.equals(owner) && "MAP_CODEC".equals(name)) {
                return buildCommonInfoMapCodec(codecCls, parent);
            }
            if ((DECORATION.equals(owner) || DIRECTION.equals(owner) || DYE_COLOR.equals(owner)) && "CODEC".equals(name)) {
                return allocateShimCodec(ENUM_CODEC, codecCls, parent);
            }
            if (INGREDIENT.equals(owner) && "CODEC".equals(name)) {
                return buildIngredientCodec(codecCls, parent);
            }
            if (SPAWNER_DATA.equals(owner) && "CODEC".equals(name)) {
                return buildSpawnerDataMapCodec(codecCls, parent);
            }
            if ((VARIANT.equals(owner) || SIMPLE_MODEL_STATE.equals(owner) || CUBOID_UNBAKED.equals(owner))
                    && "MAP_CODEC".equals(name)) {
                if (!isAvailable(owner, name)) return null;
                return buildModelRecordMapCodec(owner, codecCls, parent);
            }
            if (ITEM_TINT_SOURCES.equals(owner) && "CODEC".equals(name)) {
                if (!isAvailable(owner, name)) return null;
                return buildItemTintCodec(codecCls, dataResultCls);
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
            if (DATA_COMPONENT_TYPE.equals(owner)) {
                return switch (name) {
                    case "CODEC" -> getOrBuildDataComponentTypeCodec(codecCls);
                    case "PERSISTENT_CODEC" -> getOrBuildDataComponentTypePersistentCodec(codecCls);
                    case "VALUE_MAP_CODEC" -> getOrBuildDataComponentTypeValueMapCodec(codecCls);
                    default -> null;
                };
            }
            if (DATA_COMPONENT_EXACT_PREDICATE.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildDataComponentExactPredicateCodec(codecCls);
            }
            if (DATA_COMPONENT_PREDICATE_TYPE.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildDataComponentPredicateTypeCodec(codecCls, dataResultCls, parent);
            }
            if (DATA_COMPONENT_PREDICATE.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildDataComponentPredicateCodec(codecCls, dataResultCls, parent);
            }
            if (DATA_COMPONENT_MATCHERS.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildDataComponentMatchersCodec(codecCls, dataResultCls, parent);
            }
            if (MIN_MAX_BOUNDS_INTS.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildMinMaxBoundsIntsCodec(codecCls, parent);
            }
            if (ITEM_PREDICATE.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildItemPredicateCodec(codecCls, dataResultCls, parent);
            }
            if (MOB_EFFECT.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildMobEffectCodec(codecCls, dataResultCls, parent);
            }
            if (MOB_EFFECT_INSTANCE.equals(owner) && "CODEC".equals(name)) {
                return getOrBuildMobEffectInstanceCodec(codecCls, dataResultCls, parent);
            }
            return null;
        } catch (Throwable unavailable) {
            return null;
        }
    }

    // ---- JVM-side DFU factory implementations ---------------------------------------------

    // StringRepresentable.fromValues, 26.3. Below eight entries both
    // lookup functions merely capture the original array. Larger arrays
    // can run arbitrary hashCode/equals code while building the index.
    public static Object fromValues(Object source) throws Throwable {
        String owner = "net/minecraft/util/StringRepresentable";
        String desc = "(Ljava/util/function/Supplier;)Lcom/mojang/serialization/Codec;";
        if (!(source instanceof Supplier<?> supplier))
            throw Bridge.countAndRefuse(owner, "fromValues", desc, "unverified values supplier");
        Object supplied = supplier.get();
        Class<?> type = Driver.classFor(owner);
        if (!(supplied instanceof Object[] values) || !type.arrayType().isInstance(values) || values.length >= 8)
            throw Bridge.countAndRefuse(owner, "fromValues", desc, "unsupported values index");
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codec = Class.forName("com.mojang.serialization.Codec", false, parent);
        Object[] codecs = representableCodecs(codec, type, values, java.util.Arrays.asList(values)::indexOf);
        Object combined = invokeUnwrapped(Driver.classFor(EXTRA_CODECS).getMethod("orCompressed", codec, codec),
                null, codecs[0], codecs[1]);
        Object result = allocateShimCodec(STRING_REPRESENTABLE_CODEC, codec, parent);
        var field = result.getClass().getDeclaredField("codec");
        field.setAccessible(true);
        field.set(result, combined);
        return result;
    }

    // The two codecs StringRepresentableCodec's constructor hands to orCompressed, 26.3: by
    // name, then by index. The lookup is createNameLookup's scan, up to its map threshold.
    private static Object[] representableCodecs(Class<?> codec, Class<?> type, Object[] values,
            ToIntFunction<Object> index) throws Throwable {
        Method serialized = type.getMethod("getSerializedName");
        Function<Object, String> name = value -> {
            try { return (String) invokeUnwrapped(serialized, value); }
            catch (RuntimeException | Error failure) { throw failure; }
            catch (Throwable failure) { throw new AssertionError(failure); }
        };
        Function<String, Object> find = text -> {
            for (Object value : values) if (name.apply(value).equals(text)) return value;
            return null;
        };
        Object normal = invokeUnwrapped(codec.getMethod("stringResolver", Function.class, Function.class),
                null, name, find);
        IntFunction<Object> byId = id -> id < 0 || id >= values.length ? null : values[id];
        return new Object[] {normal, idResolverCodecInt(index, byId, -1)};
    }

    // StringRepresentableCodec.decode for a fromEnum codec, 26.3. Its field is the
    // orCompressed codec, which asks the ops once and passes the read on.
    static Object decodeEnum(Enum<?>[] values, Object[] codecs, Object ops, Object input) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codec = Class.forName("com.mojang.serialization.Codec", false, parent);
        Class<?> dynamicOps = Class.forName("com.mojang.serialization.DynamicOps", false, parent);
        if (codecs[0] == null) {
            Object[] built = representableCodecs(codec, Driver.classFor("net/minecraft/util/StringRepresentable"),
                    values, value -> ((Enum<?>) value).ordinal());
            codecs[1] = built[1];
            codecs[0] = built[0];
        }
        boolean compressed = (Boolean) invokeUnwrapped(dynamicOps.getMethod("compressMaps"), ops);
        return invokeUnwrapped(codec.getMethod("decode", dynamicOps, Object.class),
                codecs[compressed ? 1 : 0], ops, input);
    }

    /**
     * Exact MC 26.3 {@code ExtraCodecs.idResolverCodec(Codec<I>, Function<I, E>, Function<E, I>)}.
     */
    @SuppressWarnings("unchecked")
    public static Object idResolverCodec(Object codec, Object fromIdObj, Object toIdObj) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Function<Object, Object> fromId = (Function<Object, Object>) fromIdObj;
        Function<Object, Object> toId = (Function<Object, Object>) toIdObj;

        Function<Object, Object> to = id -> {
            Object element = invokeOp(getOpFromIdApply(), fromId, id);
            if (element == null) {
                Supplier<String> msg = newIdResolverFromIdErr(id);
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, element);
        };
        Function<Object, Object> from = element -> {
            Object id = invokeOp(getOpToIdApply(), toId, element);
            if (id == null) {
                Supplier<String> msg = newIdResolverToIdErr(element);
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, id);
        };
        return invokeOp(getOpIdResolverFlatXmap(), codec, to, from);
    }

    /**
     * Exact MC 26.3 {@code ExtraCodecs.idResolverCodec(ToIntFunction<E>, IntFunction<E>, int)}.
     */
    @SuppressWarnings("unchecked")
    public static Object idResolverCodecInt(Object toIntObj, Object fromIntObj, int unknownId) throws Throwable {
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
            Object element = invokeOp(getOpFromIntApply(), fromInt, id.intValue());
            if (element == null) {
                Supplier<String> msg = newIdResolverIntFromErr(id);
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, element);
        };
        Function<Object, Object> from = element -> {
            int id = (Integer) invokeOp(getOpToIntApply(), toInt, element);
            if (id == unknownId) {
                Supplier<String> msg = newIdResolverIntToErr(element);
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, Integer.valueOf(id));
        };
        return invokeUnwrapped(flatXmap, intCodec, to, from);
    }

    /**
     * Exact MC 26.3 {@code ExtraCodecs.intRange(int, int)}.
     */
    public static Object intRange(int minInclusive, int maxInclusive) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        return intRangeWithMessage(
                codecCls, dataResultCls, minInclusive, maxInclusive, newIntRangeMsgFn(minInclusive, maxInclusive));
    }

    /**
     * Exact MC 26.3 {@code Weighted.codec(Codec<E>)}: {@code codec(elementCodec.fieldOf("data"))}.
     */
    public static Object weightedCodecFromCodec(Object elementCodec) throws Throwable {
        Object mapCodec = invokeOp(getOpWeightedFieldOf(), elementCodec, "data");
        return weightedCodecFromMapCodec(mapCodec);
    }

    /**
     * Exact MC 26.3 {@code Weighted.codec(MapCodec<E>)}:
     * {@code RecordCodecBuilder.create(i -> i.group(elementCodec.forGetter(Weighted::value), ExtraCodecs.NON_NEGATIVE_INT.fieldOf("weight").forGetter(Weighted::weight)).apply(i, Weighted::new))}.
     */
    public static Object weightedCodecFromMapCodec(Object elementCodec) throws Throwable {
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
        weightedCls.getConstructor(Object.class, int.class);
        Method valueMethod = weightedCls.getMethod("value");
        Method weightMethod = weightedCls.getMethod("weight");

        Method rcbCreate = rcbCls.getMethod("create", Function.class);
        Method instGroup = instCls.getMethod("group", appCls, appCls);
        Method p2Apply = p2Cls.getMethod("apply", applicativeCls, BiFunction.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);

        Object nonNegInt = getOrBuildNonNegativeIntCodec(codecCls, dataResultCls);
        Object weightMapCodec = invokeUnwrapped(fieldOf, nonNegInt, "weight");

        Function<Object, Object> getValue = getOrBuildWeightedValueGetter(valueMethod);
        Function<Object, Object> getWeight = getOrBuildWeightedWeightGetter(weightMethod);
        BiFunction<Object, Object, Object> makeWeighted = getOrBuildWeightedMaker();

        Function<Object, Object> builder = instance -> {
            Object f1 = invokeOp(getOpWeightedForGetter(), elementCodec, getValue);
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
            Object listCodec = invokeOp(getOpHolderSetListOf(), elementCodec);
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
            int minInclusive, int maxInclusive, Object codec) throws Throwable {
        Class<?> ipCls = Driver.classFor(INT_PROVIDER);
        if (ipCls == null) return null;
        ipCls.getMethod("minInclusive");
        ipCls.getMethod("maxInclusive");
        Function<Object, Object> checker = newIntProviderValidateFn(ipCls, minInclusive, maxInclusive);
        return invokeOp(getOpValidateCodec(), codec, checker);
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
        if (Driver.classFor(INT_PROVIDERS) == null) return false;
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
        if (Driver.classFor(EXTRA_CODECS) == null) return false;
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
     * whose unsupported data operations count and refuse {@code owner#name desc}.
     */
    private static Object buildRegistryByNameLazyCodec(
            Class<?> codecCls,
            Class<?> dataResultCls,
            ClassLoader parent,
            String owner,
            String name,
            String desc) throws Throwable {
        return buildRegistryByNameLazyCodec(codecCls, dataResultCls, parent, owner, name, desc, null);
    }

    static boolean exactMappedRegistry(Object registry, boolean defaulted) {
        if (registry == null) return false;
        try {
            Class<?> cls = registry.getClass();
            if (!Carriers.isShim(cls)) return false;
            if (cls == Driver.classFor("net/minecraft/core/MappedRegistry")) {
                return !defaulted && Carriers.pinnedClass(cls,
                        "7f7c180537153efa534dd1299c3d133c83c16b740bfdba2dcda841182058643a");
            }
            return cls == Driver.classFor("net/minecraft/core/DefaultedMappedRegistry")
                    && Carriers.pinnedClass(cls,
                        "e94fecc160da3109fa3b2425a2a6c9dcbad87b412523d6cecf983922a4531677");
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    /** Both 26.3 Registry defaults use referenceHolderWithLifecycle and
     * flatComapMap. Only their deferred lookup functions differ.
     * Fresh wrapper for the inherited Registry default method. Keep the actual
     * registry in the lifecycle function, just as its capturing lambda does.
     * Only verified vanilla Items can be encoded. Other data use remains counted. */
    public static Object registryByNameCodec(Object registry, boolean defaulted, boolean holder) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codec = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> result = Class.forName("com.mojang.serialization.DataResult", true, parent);
        String owner = defaulted ? "net/minecraft/core/DefaultedRegistry" : REGISTRY;
        return buildRegistryByNameLazyCodec(codec, result, parent, owner, holder ? "holderByNameCodec" : "byNameCodec",
                "()Lcom/mojang/serialization/Codec;", registry);
    }

    private static Object buildRegistryByNameLazyCodec(
            Class<?> codecCls,
            Class<?> dataResultCls,
            ClassLoader parent,
            String owner,
            String name,
            String desc,
            Object registry) throws Throwable {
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
        // For a proven vanilla Items reference the two encode functions
        // reduce to success(reference.key().identifier()) and identity.
        // The holder never escapes this graph. CoApply uses BUILT_IN's
        // stable lifecycle before the outer flatComapMap combines results.
        boolean byName = registry != null && name.equals("byNameCodec");
        Function<Object, Object> entryKey = raw -> {
            if (byName && Bridge.isDispatchThread() && !decaf.rt.sandbox.ModThreads.inTaskWindow()) {
                Object key = Bridge.vanillaItemKey(registry, raw);
                if (key != null) {
                    try { return invokeUnwrapped(dataResultCls.getMethod("success", Object.class), null, key); }
                    catch (ReflectiveOperationException failure) { throw new AssertionError(failure); }
                }
            }
            return refuseEncode.apply(raw);
        };
        Function<Object, Object> regLc = newRegistryLifecycleFunction(owner, name, desc, registry);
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
            // ExtraCodecs.overrideLifecycle sets the lifecycle of a result, and
            // leaves an error as it is.
            if (byName && "apply".equals(mn) && args.length == 3) {
                if (!(boolean) invokeUnwrapped(dataResultCls.getMethod("isSuccess"), args[2])) return args[2];
                Class<?> lifecycle = Class.forName("com.mojang.serialization.Lifecycle", false, parent);
                Object stable = invokeUnwrapped(lifecycle.getMethod("stable"), null);
                return invokeUnwrapped(dataResultCls.getMethod("setLifecycle", lifecycle), args[2], stable);
            }
            if (byName && "coApply".equals(mn) && args.length == 3) {
                Class<?> lifecycle = Class.forName("com.mojang.serialization.Lifecycle", false, parent);
                Object stable = invokeUnwrapped(lifecycle.getMethod("stable"), null);
                return invokeUnwrapped(dataResultCls.getMethod("setLifecycle", lifecycle), args[2], stable);
            }
            throw Bridge.countAndRefuse(owner, name, desc, "com/mojang/serialization/Codec$ResultFunction#" + mn);
        };
        Object withLifecycle = Proxy.newProxyInstance(
                resultFnCls.getClassLoader(), new Class<?>[] {resultFnCls}, withLcHandler);
        // The decode of a vanilla name is the reference's value. The reference stays
        // out of this graph too, so the first function answers the item itself.
        Function<Object, Object> entry = raw -> {
            if (byName && Bridge.isDispatchThread() && !decaf.rt.sandbox.ModThreads.inTaskWindow()) {
                Object item = Bridge.vanillaItem(registry, raw);
                if (item != null) {
                    try { return invokeUnwrapped(dataResultCls.getMethod("success", Object.class), null, item); }
                    catch (ReflectiveOperationException failure) { throw new AssertionError(failure); }
                }
            }
            return refuseDecode.apply(raw);
        };
        Object refCodec = invokeUnwrapped(comapFlatMap, idCodec, entry, Function.identity());
        Object lcCodec = invokeUnwrapped(mapResult, refCodec, withLifecycle);
        return invokeUnwrapped(flatComapMap, lcCodec, byName ? Function.identity() : refuseDecode, entryKey);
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

        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);
        Method optFieldOf = codecCls.getMethod("optionalFieldOf", String.class, Object.class);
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

        Object itemCodec = templateLeaf(codecCls, dataResultCls, parent, false);
        if (itemCodec == null) return null;
        Object countCodec = intRange(1, 99);
        Object idField = invokeUnwrapped(fieldOf, itemCodec, "id");
        Object countField = invokeUnwrapped(optFieldOf, countCodec, "count", Integer.valueOf(1));

        Object patchCodec = templateLeaf(codecCls, dataResultCls, parent, true);
        Object componentsField = invokeUnwrapped(optFieldOf, patchCodec, "components", new Object());

        Object ctorFn3 = getOrBuildItemStackTemplateFunction3();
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
    public static Object vec3iOffsetCodec(int maxOffset) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Class<?> vecCls = Driver.classFor(VEC3I);
        if (vecCls == null) return null;
        vecCls.getMethod("getX");
        vecCls.getMethod("getY");
        vecCls.getMethod("getZ");
        Method validate = codecCls.getMethod("validate", Function.class);
        Object base = getOrBuildVec3iCodec(codecCls, dataResultCls);

        Function<Object, Object> checker = newVec3iOffsetCheckFn(vecCls, maxOffset);
        return invokeUnwrapped(validate, base, checker);
    }

    /**
     * MC 26.3 {@code ExtraCodecs.nonEmptyList(Codec<List<T>>)}. A counted
     * placement list retains its unknown name and never runs the checker.
     */
    @SuppressWarnings("unchecked")
    public static Object nonEmptyList(Object listCodec) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Function<Object, Object> checker = raw -> {
            java.util.List<?> list = (java.util.List<?>) raw;
            if (list.isEmpty()) {
                Supplier<String> msg = getOrBuildNonEmptyListErr();
                return invokeUnwrapped(drError, null, msg);
            }
            return invokeUnwrapped(drSuccess, null, list);
        };
        Object counted = Placeholders.validatedPlacementList(listCodec, checker);
        if (counted != null) return counted;
        return invokeOp(getOpNonEmptyListValidate(), listCodec, checker);
    }

    /**
     * MC 26.3 {@code ExtraCodecs.compactListCodec(Codec)}, {@code either(e.listOf(), e).xmap(to, from)}:
     * a list of one is written as its element. In the game's order, {@code e} is asked for its
     * list codec once, then for its name twice, when {@code xmap} formats the pair. The bridge
     * passes no placeholder here. One inside {@code e} refuses its own name or data.
     */
    public static Object compactListCodec(Object elementCodec) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> eitherCls = Class.forName("com.mojang.datafixers.util.Either", true, parent);
        Method map = eitherCls.getMethod("map", Function.class, Function.class);
        Method left = eitherCls.getMethod("left", Object.class);
        Method right = eitherCls.getMethod("right", Object.class);
        // lambda$compactListCodec$0, with $1 and List::of.
        Function<Object, Object> whole = list -> list;
        Function<Object, Object> single = java.util.List::of;
        Function<Object, Object> to = either -> invokeUnwrapped(map, either, whole, single);
        // lambda$compactListCodec$2.
        Function<Object, Object> from = raw -> {
            java.util.List<?> list = (java.util.List<?>) raw;
            return list.size() == 1
                    ? invokeUnwrapped(right, null, list.getFirst())
                    : invokeUnwrapped(left, null, list);
        };
        Object listCodec = invokeOp(getOpHolderSetListOf(), elementCodec);
        Object either = invokeUnwrapped(codecCls.getMethod("either", codecCls, codecCls), null,
                listCodec, elementCodec);
        return invokeUnwrapped(codecCls.getMethod("xmap", Function.class, Function.class), either, to, from);
    }

    /**
     * Reproduce the implicit null read in ResourceKey.create for direct calls and xmap
     * decodes. Only the field and local names affect the JVM diagnostic. The helper
     * owns its field so it needs no access to the private fields of a game shim.
     */
    private static void throwNullRegistry() throws Throwable {
        SessionState st = session();
        MethodHandle read;
        synchronized (st) {
            if (st.opRegistryIdentifier == null) {
                Class<?> ops = defineOpClass(st, "RegistryOps", cb -> {
                    ClassDesc owner = ClassDesc.ofInternalName("decaf/rt/ops/RegistryOps");
                    cb.withField("identifier", ConstantDescs.CD_Object, ClassFile.ACC_PRIVATE);
                    emitLvtMethod(cb, "read", MethodTypeDesc.of(ConstantDescs.CD_Object, owner),
                            new String[] {"registryName"}, new ClassDesc[] {owner}, mb -> {
                                mb.aload(0);
                                mb.getfield(owner, "identifier", ConstantDescs.CD_Object);
                                mb.areturn();
                            });
                });
                st.opRegistryIdentifier = MethodHandles.publicLookup()
                        .findStatic(ops, "read", MethodType.methodType(Object.class, ops));
            }
            read = st.opRegistryIdentifier;
        }
        invokeOp(read, (Object) null);
    }

    /** Let the VM render the invokevirtual diagnostic for ResourceKey.isFor and cast.
     * The null receiver prevents the identifier shim from being entered. */
    private static void throwNullRegistryTest() throws Throwable {
        SessionState st = session();
        MethodHandle test;
        synchronized (st) {
            if (st.opRegistryTest == null) {
                ClassDesc key = ClassDesc.ofInternalName(RESOURCE_KEY);
                Class<?> ops = defineOpClass(st, "RegistryTestOps", cb -> emitLvtMethod(
                        cb, "test", MethodTypeDesc.of(ConstantDescs.CD_void, key),
                        new String[] {"registry"}, new ClassDesc[] {key}, mb -> {
                            mb.aload(0);
                            mb.invokevirtual(key, "identifier", MethodTypeDesc.of(ClassDesc.ofInternalName(IDENTIFIER)));
                            mb.pop().return_();
                        }));
                Class<?> type = Class.forName(RESOURCE_KEY.replace('/', '.'), false, ops.getClassLoader());
                st.opRegistryTest = MethodHandles.publicLookup()
                        .findStatic(ops, "test", MethodType.methodType(void.class, type));
            }
            test = st.opRegistryTest;
        }
        invokeOp(test, (Object) null);
    }

    /**
     * Exact MC 26.3 {@code ResourceKey.codec(ResourceKey<? extends Registry<T>>)}:
     * {@code Identifier.CODEC.xmap(id -> ResourceKey.create(registryKey, id), ResourceKey::identifier)}.
     */
    public static Object resourceKeyCodec(Object registryKey) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Class<?> idCls = Driver.classFor(IDENTIFIER);
        Class<?> rkCls = Driver.classFor(RESOURCE_KEY);
        if (idCls == null || rkCls == null) return null;
        Method create = rkCls.getMethod("create", rkCls, idCls);
        Method identifier = rkCls.getMethod("identifier");
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
        Object idCodec = getOrBuildIdentifierCodec(codecCls, dataResultCls);

        Function<Object, Object> toKey = id -> invokeUnwrapped(create, null, registryKey, id);
        Function<Object, Object> fromKey = getOrBuildResourceKeyIdentifierGetter(identifier);
        return invokeUnwrapped(xmap, idCodec, toKey, fromKey);
    }

    /**
     * Plain tag identifiers use Identifier.CODEC. The pinned lambda$codec$0 captures
     * ResourceKey and maps Identifier to TagKey. The hash-prefixed syntax belongs
     * to the separate hashedCodec factory.
     */
    public static Object tagKeyCodec(Object registryKey) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codec = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> result = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Class<?> tag = Driver.classFor(TAG_KEY);
        Class<?> key = Driver.classFor(RESOURCE_KEY);
        Class<?> id = Driver.classFor(IDENTIFIER);
        if (tag == null || key == null || id == null) return null;
        Method create = tag.getMethod("create", key, id);
        Function<Object, Object> toTag = value -> invokeUnwrapped(create, null, registryKey, value);
        Function<Object, Object> fromTag;
        SessionState st = session();
        synchronized (st) {
            if (st.tagKeyLocationGetter == null) {
                st.tagKeyLocationGetter = defineMethodRefGetter(TAG_KEY, TAG_KEY, tag.getMethod("location"));
            }
            fromTag = st.tagKeyLocationGetter;
        }
        return invokeUnwrapped(codec.getMethod("xmap", Function.class, Function.class),
                getOrBuildIdentifierCodec(codec, result), toTag, fromTag);
    }

    // 26.3 TagKey.hashedCodec uses STRING.comapFlatMap directly. In
    // particular Identifier.CODEC would add a stable lifecycle, whereas
    // Identifier.read(...).map(TagKey::create) preserves the default one.
    public static Object hashedTagKeyCodec(Object registryKey) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codec = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> tag = Driver.classFor(TAG_KEY);
        Class<?> id = Driver.classFor(IDENTIFIER);
        Method create = tag.getMethod("create", Driver.classFor(RESOURCE_KEY), id);
        Method location = tag.getMethod("location");
        Method parse = id.getMethod("parse", String.class);
        Supplier<String> notTag = notTagMessage();
        String desc = "(Lnet/minecraft/resources/ResourceKey;)Lcom/mojang/serialization/Codec;";
        Function<Object, Object> decode = raw -> {
            if (!(raw instanceof String input))
                throw Bridge.countAndRefuse(TAG_KEY, "hashedCodec", desc, "invalid tag input");
            if (!input.startsWith("#")) return dataResultError(notTag);
            String text = input.substring(1);
            String error = validateIdentifierRaw(text);
            if (error != null) return dataResultError(newIdentifierReadErr(text, error));
            return dataResultSuccess(invokeUnwrapped(create, null, registryKey, invokeUnwrapped(parse, null, text)));
        };
        Function<Object, Object> encode = raw -> {
            if (!tag.isInstance(raw))
                throw Bridge.countAndRefuse(TAG_KEY, "hashedCodec", desc, "invalid tag value");
            return "#" + invokeUnwrapped(location, raw);
        };
        return invokeUnwrapped(codec.getMethod("comapFlatMap", Function.class, Function.class),
                codec.getField("STRING").get(null), decode, encode);
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> notTagMessage() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.notTag == null) {
                // TagKey.lambda$hashedCodec$2 has no captures, hence one
                // supplier per session even across fresh codec instances.
                MethodHandle make = defineExactLambda(TAG_KEY, SUP_DESC, "get",
                        MethodTypeDesc.of(ConstantDescs.CD_Object), new ClassDesc[0], new Class<?>[0],
                        (self, mb) -> mb.ldc("Not a tag id").areturn(), true);
                st.notTag = (Supplier<String>) make.invoke();
            }
            return st.notTag;
        }
    }

    /** The registry is captured by the pinned (ResourceKey, Identifier) -> ResourceKey
     * stream mapper. Delegate to the existing model so it owns the exact fresh StreamCodec
     * and all wire operations still pass through the normal bridge. */
    private static Object resourceKeyStreamCodec(Object registryKey) throws Throwable {
        Class<?> key = Driver.classFor(RESOURCE_KEY);
        Class<?> id = Driver.classFor(IDENTIFIER);
        Class<?> stream = Driver.classFor(STREAM_CODEC);
        Object base = invokeUnwrapped(id.getMethod("$decaf$get$STREAM_CODEC"), null);
        Placeholders.check(base, RESOURCE_KEY + "#streamCodec");
        MethodHandle ctor;
        Function<Object, Object> fromKey;
        SessionState st = session();
        synchronized (st) {
            if (st.streamKeyCtor == null) {
                ClassDesc keyDesc = ClassDesc.ofInternalName(RESOURCE_KEY);
                ClassDesc idDesc = ClassDesc.ofInternalName(IDENTIFIER);
                st.streamKeyCtor = defineExactLambda(RESOURCE_KEY, FN_DESC, "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[]{ keyDesc }, new Class<?>[]{ key },
                        (self, mb) -> {
                            mb.aload(0).getfield(self, "arg$1", keyDesc);
                            mb.aload(1).checkcast(idDesc);
                            mb.invokestatic(keyDesc, "create", MethodTypeDesc.of(keyDesc, keyDesc, idDesc));
                            mb.areturn();
                        }, true);
            }
            ctor = st.streamKeyCtor;
            if (st.streamKeyIdentifierGetter == null) {
                st.streamKeyIdentifierGetter = defineMethodRefGetter(RESOURCE_KEY, RESOURCE_KEY, key.getMethod("identifier"));
            }
            fromKey = st.streamKeyIdentifierGetter;
        }
        Object toKey = ctor.invoke(registryKey);
        return invokeUnwrapped(stream.getMethod("map", Function.class, Function.class), base, toKey, fromKey);
    }

    /** 26.3 TagKey.streamCodec: Identifier.STREAM_CODEC.map(id -> create(registry, id), TagKey::location).
     * Both functions belong to this call site, so TagKey.codec's getter is a different object. */
    private static Object tagKeyStreamCodec(Object registryKey) throws Throwable {
        Class<?> tag = Driver.classFor(TAG_KEY);
        Class<?> key = Driver.classFor(RESOURCE_KEY);
        Class<?> id = Driver.classFor(IDENTIFIER);
        Class<?> stream = Driver.classFor(STREAM_CODEC);
        Object base = invokeUnwrapped(id.getMethod("$decaf$get$STREAM_CODEC"), null);
        Placeholders.check(base, TAG_KEY + "#streamCodec");
        MethodHandle ctor;
        Function<Object, Object> fromTag;
        SessionState st = session();
        synchronized (st) {
            if (st.streamTagCtor == null) {
                ClassDesc tagDesc = ClassDesc.ofInternalName(TAG_KEY);
                ClassDesc keyDesc = ClassDesc.ofInternalName(RESOURCE_KEY);
                ClassDesc idDesc = ClassDesc.ofInternalName(IDENTIFIER);
                st.streamTagCtor = defineExactLambda(TAG_KEY, FN_DESC, "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[]{ keyDesc }, new Class<?>[]{ key },
                        (self, mb) -> {
                            mb.aload(0).getfield(self, "arg$1", keyDesc);
                            mb.aload(1).checkcast(idDesc);
                            mb.invokestatic(tagDesc, "create", MethodTypeDesc.of(tagDesc, keyDesc, idDesc));
                            mb.areturn();
                        }, true);
            }
            ctor = st.streamTagCtor;
            if (st.streamTagLocationGetter == null) {
                st.streamTagLocationGetter = defineMethodRefGetter(TAG_KEY, TAG_KEY, tag.getMethod("location"));
            }
            fromTag = st.streamTagLocationGetter;
        }
        Object toTag = ctor.invoke(registryKey);
        return invokeUnwrapped(stream.getMethod("map", Function.class, Function.class), base, toTag, fromTag);
    }

    // ---- ByIdMap.continuous for enum ordinal tables --------------------------------------

    private record EnumIndex(Enum<?>[] values, int[] ids) {}

    // The pinned continuous shim passes its Java arguments directly to Bridge.call.
    // Prove only that factory's actual ZERO or WRAP singleton. Ordinary crossings
    // and unsupported calls keep the normal enum-field dispatch and its accounting.
    private static boolean supportedStrategy(Object strategy) throws ReflectiveOperationException {
        if (!(strategy instanceof Enum<?> mode) || Placeholders.isPlaceholder(mode)) return false;
        Class<?> bounds = Driver.classFor(BOUNDS_STRATEGY);
        if (mode.getClass() != bounds || mode.getDeclaringClass() != bounds) return false;
        String name = switch (mode.ordinal()) {
            case 0 -> "ZERO";
            case 1 -> "WRAP";
            default -> null;
        };
        if (name == null || !name.equals(mode.name())) return false;
        var field = bounds.getDeclaredField(name);
        return field.isEnumConstant() && field.getType() == bounds
                && Modifier.isPublic(field.getModifiers()) && Modifier.isStatic(field.getModifiers())
                && Modifier.isFinal(field.getModifiers()) && field.get(null) == mode;
    }

    /**
     * The bridge calls this under STATE. Use only final Enum methods and a
     * certified direct GETFIELD. Never call the getter here. Unknown callbacks
     * and IDs outside a dense permutation retain their counted path.
     */
    private static Object ordinalSnapshot(Object getter, Object input, Object strategy) throws Throwable {
        if (!(input instanceof Enum<?>[] values)
                || values.length == 0 || !values.getClass().componentType().isEnum()
                || !supportedStrategy(strategy)) return null;
        boolean ordinal = Lambdas.isEnumOrdinal(getter);
        MethodHandle read = ordinal ? null : Lambdas.enumField(getter, values.getClass().componentType());
        if (!ordinal && read == null) return null;
        Enum<?>[] snapshot = values.clone();
        boolean[] seen = new boolean[snapshot.length];
        int[] ids = new int[snapshot.length];
        for (int i = 0; i < snapshot.length; i++) {
            Enum<?> value = snapshot[i];
            if (value == null || Placeholders.isPlaceholder(value)) return null;
            int id = ordinal ? value.ordinal() : (int) read.invoke(value);
            if (id < 0 || id >= snapshot.length || seen[id]) return null;
            ids[i] = id;
            seen[id] = true;
        }
        return new EnumIndex(snapshot, ids);
    }

    /** Run the actual getter once per value with STATE released, retaining only the sorted copy. */
    @SuppressWarnings("unchecked")
    private static Object byIdMapContinuous(Object getter, Object snapshot, Object strategy) throws Throwable {
        ToIntFunction<Object> toId = (ToIntFunction<Object>) getter;
        EnumIndex index = (EnumIndex) snapshot;
        Enum<?>[] values = index.values();
        Enum<?>[] sorted = values.clone();
        for (int i = 0; i < values.length; i++) {
            Enum<?> value = values[i];
            int id = toId.applyAsInt(value);
            if (id != index.ids()[i]) {
                throw Bridge.countAndRefuse(BY_ID_MAP, "continuous",
                        "(Ljava/util/function/ToIntFunction;[Ljava/lang/Object;L" + BOUNDS_STRATEGY
                                + ";)Ljava/util/function/IntFunction;", "java/util/function/ToIntFunction#applyAsInt");
            }
            sorted[id] = value;
        }
        boolean wrap = "WRAP".equals(((Enum<?>) strategy).name());
        SessionState st = session();
        MethodHandle ctor;
        synchronized (st) {
            if (wrap) {
                if (st.ordinalWrapCtor == null) st.ordinalWrapCtor = ordinalLookupCtor(true);
                ctor = st.ordinalWrapCtor;
            } else {
                if (st.ordinalZeroCtor == null) st.ordinalZeroCtor = ordinalLookupCtor(false);
                ctor = st.ordinalZeroCtor;
            }
        }
        return wrap ? ctor.invoke(sorted, sorted.length) : ctor.invoke(sorted.length, sorted, sorted[0]);
    }

    /** The shim retains private synthetic lambda descriptors. If these do not prove the
     * capture layout, the normal unverified-hidden-class reflection guard remains active. */
    private static MethodHandle ordinalLookupCtor(boolean wrap) throws Throwable {
        ClassDesc array = ConstantDescs.CD_Object.arrayType();
        Class<?>[] captures = wrap ? new Class<?>[] {Object[].class, int.class}
                : new Class<?>[] {int.class, Object[].class, Object.class};
        ClassDesc[] descs = wrap ? new ClassDesc[] {array, ConstantDescs.CD_int}
                : new ClassDesc[] {ConstantDescs.CD_int, array, ConstantDescs.CD_Object};
        int matching = 0;
        Class<?>[] signature = java.util.Arrays.copyOf(captures, captures.length + 1);
        signature[captures.length] = int.class;
        for (Method method : Driver.classFor(BY_ID_MAP).getDeclaredMethods()) {
            if (method.isSynthetic() && Modifier.isStatic(method.getModifiers())
                    && method.getName().startsWith("lambda$continuous$")
                    && method.getReturnType() == Object.class
                    && java.util.Arrays.equals(method.getParameterTypes(), signature)) matching++;
        }
        return defineExactLambda(BY_ID_MAP, INT_FN_DESC, "apply",
                MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_int), descs, captures,
                (self, mb) -> {
                    if (wrap) {
                        mb.aload(0).getfield(self, "arg$1", array);
                        mb.iload(1).aload(0).getfield(self, "arg$2", ConstantDescs.CD_int);
                        mb.invokestatic(ClassDesc.of("java.lang.Math"), "floorMod",
                                MethodTypeDesc.of(ConstantDescs.CD_int, ConstantDescs.CD_int, ConstantDescs.CD_int));
                        mb.aaload().areturn();
                    } else {
                        Label outside = mb.newLabel();
                        mb.iload(1).iflt(outside);
                        mb.iload(1).aload(0).getfield(self, "arg$1", ConstantDescs.CD_int).if_icmpge(outside);
                        mb.aload(0).getfield(self, "arg$2", array).iload(1).aaload().areturn();
                        mb.labelBinding(outside);
                        mb.aload(0).getfield(self, "arg$3", ConstantDescs.CD_Object).areturn();
                    }
                }, matching == (wrap ? 2 : 1));
    }

    // ---- EntityDataSerializer#forValueType ------------------------------------------------

    /**
     * 26.3's {@code EntityDataSerializer.forValueType(codec)}, a capturing lambda: one hidden class
     * for the call site and a fresh instance per call. The bootstrap arguments are the game's own
     * (javap), with the pinned shim interface as the caller. {@code codec} is stored as it is, a
     * null too. The bridge checks the pins ({@link Carriers#isValueSerializerSurface}) and calls
     * this with its state released.
     */
    private static Object valueTypeSerializer(Object codec) throws Throwable {
        SessionState st = session();
        MethodHandle ctor;
        synchronized (st) {
            if (st.valueSerializerCtor == null) {
                ClassLoader parent = DfuCodecs.class.getClassLoader();
                String name = "net.minecraft.network.syncher.EntityDataSerializer";
                Class<?> owner = Class.forName(name, false, parent);
                Class<?> made = Class.forName(name + "$ForValueType", false, parent);
                Class<?> stream = Class.forName(STREAM_CODEC.replace('/', '.'), false, parent);
                MethodHandles.Lookup lookup = MethodHandles.privateLookupIn(owner, MethodHandles.lookup());
                MethodType read = MethodType.methodType(stream);
                st.valueSerializerCtor = java.lang.invoke.LambdaMetafactory.metafactory(lookup, "codec",
                        MethodType.methodType(made, stream), read,
                        lookup.findStatic(owner, "lambda$forValueType$0", MethodType.methodType(stream, stream)),
                        read).getTarget();
            }
            ctor = st.valueSerializerCtor;
        }
        return ctor.invoke(codec);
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
     * Executed via generated non-hidden bytecode with {@code LocalVariableTable} naming
     * {@code "operation"} so HotSpot produces the exact helpful NPE and honours
     * {@code -XX:-ShowCodeDetailsInExceptionMessages}.
     */
    public static Object streamCodecApply(Object receiver, Object operation) throws Throwable {
        Class<?> scCls = Driver.classFor(STREAM_CODEC);
        Class<?> opCls = Driver.classFor(CODEC_OPERATION);
        if (scCls == null || opCls == null) {
            throw new IllegalStateException("StreamCodec or CodecOperation shim unavailable");
        }
        return invokeOp(getOpStreamCodecApply(scCls, opCls), receiver, operation);
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.list()}: non-capturing lambda returning a single
     * session-scoped {@code ByteBufCodecs$$Lambda} implementing {@code StreamCodec$CodecOperation}
     * with exact {@code InnerClassLambdaMetafactory} shape ({@code fields=[]}, {@code private()}).
     */
    public static Object byteBufList() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufListOp == null) {
                if (Driver.classFor(BYTE_BUF_CODECS) == null || Driver.classFor(STREAM_CODEC) == null) {
                    return null;
                }
                MethodHandle ctor = defineExactLambda(
                        BYTE_BUF_CODECS,
                        OP_DESC,
                        "apply",
                        MethodTypeDesc.of(SC_DESC, SC_DESC),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.invokedynamic(ARRAY_LIST_FACTORY_INDY);
                            mb.aload(1);
                            mb.invokestatic(
                                    BB_DESC, "collection", MethodTypeDesc.of(SC_DESC, INT_FN_DESC, SC_DESC), true);
                            mb.areturn();
                        },
                        true);
                st.byteBufListOp = ctor.invoke();
            }
            return st.byteBufListOp;
        }
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.list(int maxSize)}: capturing lambda with exact
     * {@code fields=[private final int arg$1]} and {@code private(int)}.
     */
    public static Object byteBufListBounded(int maxSize) throws Throwable {
        if (Driver.classFor(BYTE_BUF_CODECS) == null || Driver.classFor(STREAM_CODEC) == null) {
            return null;
        }
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufListBoundedCtor == null) {
                st.byteBufListBoundedCtor = defineExactLambda(
                        BYTE_BUF_CODECS,
                        OP_DESC,
                        "apply",
                        MethodTypeDesc.of(SC_DESC, SC_DESC),
                        new ClassDesc[] {ConstantDescs.CD_int},
                        new Class<?>[] {int.class},
                        (selfDesc, mb) -> {
                            mb.invokedynamic(ARRAY_LIST_FACTORY_INDY);
                            mb.aload(1);
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_int);
                            mb.invokestatic(
                                    BB_DESC,
                                    "collection",
                                    MethodTypeDesc.of(SC_DESC, INT_FN_DESC, SC_DESC, ConstantDescs.CD_int),
                                    true);
                            mb.areturn();
                        },
                        true);
            }
            ctor = st.byteBufListBoundedCtor;
        }
        return ctor.invoke(maxSize);
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.collection(IntFunction)}: capturing lambda with exact
     * {@code fields=[private final IntFunction arg$1]} and {@code private(IntFunction)}.
     */
    public static Object byteBufCollectionOp(Object factory) throws Throwable {
        if (Driver.classFor(BYTE_BUF_CODECS) == null || Driver.classFor(STREAM_CODEC) == null) {
            return null;
        }
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufCollectionOpCtor == null) {
                st.byteBufCollectionOpCtor = defineExactLambda(
                        BYTE_BUF_CODECS,
                        OP_DESC,
                        "apply",
                        MethodTypeDesc.of(SC_DESC, SC_DESC),
                        new ClassDesc[] {INT_FN_DESC},
                        new Class<?>[] {IntFunction.class},
                        (selfDesc, mb) -> {
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$1", INT_FN_DESC);
                            mb.aload(1);
                            mb.invokestatic(
                                    BB_DESC, "collection", MethodTypeDesc.of(SC_DESC, INT_FN_DESC, SC_DESC), true);
                            mb.areturn();
                        },
                        true);
            }
            ctor = st.byteBufCollectionOpCtor;
        }
        return ctor.invoke((IntFunction<?>) factory);
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.collection(IntFunction, int)}: capturing lambda with exact
     * {@code fields=[private final IntFunction arg$1; private final int arg$2]} and
     * {@code private(IntFunction, int)}.
     */
    public static Object byteBufCollectionBoundedOp(Object factory, int maxSize) throws Throwable {
        if (Driver.classFor(BYTE_BUF_CODECS) == null || Driver.classFor(STREAM_CODEC) == null) {
            return null;
        }
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufCollectionBoundedOpCtor == null) {
                st.byteBufCollectionBoundedOpCtor = defineExactLambda(
                        BYTE_BUF_CODECS,
                        OP_DESC,
                        "apply",
                        MethodTypeDesc.of(SC_DESC, SC_DESC),
                        new ClassDesc[] {INT_FN_DESC, ConstantDescs.CD_int},
                        new Class<?>[] {IntFunction.class, int.class},
                        (selfDesc, mb) -> {
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$1", INT_FN_DESC);
                            mb.aload(1);
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$2", ConstantDescs.CD_int);
                            mb.invokestatic(
                                    BB_DESC,
                                    "collection",
                                    MethodTypeDesc.of(SC_DESC, INT_FN_DESC, SC_DESC, ConstantDescs.CD_int),
                                    true);
                            mb.areturn();
                        },
                        true);
            }
            ctor = st.byteBufCollectionBoundedOpCtor;
        }
        return ctor.invoke((IntFunction<?>) factory, maxSize);
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.fixedSizeList(int size)}: capturing lambda with exact
     * {@code fields=[private final int arg$1]} and {@code private(int)}.
     */
    public static Object byteBufFixedSizeList(int size) throws Throwable {
        if (Driver.classFor(BYTE_BUF_CODECS) == null || Driver.classFor(STREAM_CODEC) == null) {
            return null;
        }
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufFixedSizeListCtor == null) {
                st.byteBufFixedSizeListCtor = defineExactLambda(
                        BYTE_BUF_CODECS,
                        OP_DESC,
                        "apply",
                        MethodTypeDesc.of(SC_DESC, SC_DESC),
                        new ClassDesc[] {ConstantDescs.CD_int},
                        new Class<?>[] {int.class},
                        (selfDesc, mb) -> {
                            mb.invokedynamic(ARRAY_LIST_FACTORY_INDY);
                            mb.aload(1);
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_int);
                            mb.invokestatic(
                                    BB_DESC,
                                    "fixedSizeCollection",
                                    MethodTypeDesc.of(SC_DESC, INT_FN_DESC, SC_DESC, ConstantDescs.CD_int),
                                    true);
                            mb.areturn();
                        },
                        true);
            }
            ctor = st.byteBufFixedSizeListCtor;
        }
        return ctor.invoke(size);
    }

    /**
     * Exact MC 26.3 {@code ByteBufCodecs.fixedSizeCollection(IntFunction, int)}: capturing lambda
     * with exact {@code fields=[private final IntFunction arg$1; private final int arg$2]} and
     * {@code private(IntFunction, int)}.
     */
    public static Object byteBufFixedSizeCollectionOp(Object factory, int size) throws Throwable {
        if (Driver.classFor(BYTE_BUF_CODECS) == null || Driver.classFor(STREAM_CODEC) == null) {
            return null;
        }
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.byteBufFixedSizeCollectionOpCtor == null) {
                st.byteBufFixedSizeCollectionOpCtor = defineExactLambda(
                        BYTE_BUF_CODECS,
                        OP_DESC,
                        "apply",
                        MethodTypeDesc.of(SC_DESC, SC_DESC),
                        new ClassDesc[] {INT_FN_DESC, ConstantDescs.CD_int},
                        new Class<?>[] {IntFunction.class, int.class},
                        (selfDesc, mb) -> {
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$1", INT_FN_DESC);
                            mb.aload(1);
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$2", ConstantDescs.CD_int);
                            mb.invokestatic(
                                    BB_DESC,
                                    "fixedSizeCollection",
                                    MethodTypeDesc.of(SC_DESC, INT_FN_DESC, SC_DESC, ConstantDescs.CD_int),
                                    true);
                            mb.areturn();
                        },
                        true);
            }
            ctor = st.byteBufFixedSizeCollectionOpCtor;
        }
        return ctor.invoke((IntFunction<?>) factory, size);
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
        Method codecOf = codecCls.getMethod("of", encCls, decCls);
        Method codecMap = codecCls.getMethod("map", Function.class);
        Method eitherLeftStatic = eitherCls.getMethod("left", Object.class);

        Object decoder = invokeUnwrapped(
                codecMap, idCodec, (Function<Object, Object>) id -> invokeUnwrapped(eitherLeftStatic, null, id));
        Object encoder = getOrBuildSinglePoolElementEncoder();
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
        Function<Object, Object> getter = getOrBuildStructurePoolElementProjectionGetter(getProjection);
        return invokeUnwrapped(forGetter, field, getter);
    }

    // ---- R5: CollectionPredicate / ItemPredicate / DataComponent* / MinMaxBounds / MobEffectInstance ----

    private static boolean isDataComponentTypeCodecAvailable(Class<?> codecCls) throws Exception {
        if (Driver.loader == null || Driver.classFor(DATA_COMPONENT_TYPE) == null) return false;
        codecCls.getMethod("lazyInitialized", Supplier.class);
        codecCls.getMethod("validate", Function.class);
        codecCls.getMethod("dispatchedMap", codecCls, Function.class);
        codecCls.getMethod("xmap", Function.class, Function.class);
        return true;
    }

    private static boolean isDataComponentPredicateTypeCodecAvailable(
            Class<?> codecCls, ClassLoader parent) throws Exception {
        if (!isRegistryByNameLazyAvailable(codecCls, parent)) return false;
        if (Driver.classFor(DATA_COMPONENT_PREDICATE_TYPE) == null) return false;
        codecCls.getMethod("either", codecCls, codecCls);
        codecCls.getMethod("xmap", Function.class, Function.class);
        return true;
    }

    private static boolean isDataComponentPredicateCodecAvailable(
            Class<?> codecCls, ClassLoader parent) throws Exception {
        if (!isDataComponentPredicateTypeCodecAvailable(codecCls, parent)) return false;
        if (Driver.classFor(DATA_COMPONENT_PREDICATE) == null) return false;
        codecCls.getMethod("dispatchedMap", codecCls, Function.class);
        return true;
    }

    private static boolean isDataComponentMatchersCodecAvailable(
            Class<?> codecCls, ClassLoader parent) throws Exception {
        if (!isDataComponentTypeCodecAvailable(codecCls)) return false;
        if (!isDataComponentPredicateCodecAvailable(codecCls, parent)) return false;
        if (Driver.classFor(DATA_COMPONENT_EXACT_PREDICATE) == null
                || Driver.classFor(DATA_COMPONENT_MATCHERS) == null) return false;
        codecCls.getMethod("optionalFieldOf", String.class, Object.class);
        requireRecordCodecBuilderP2(parent);
        return true;
    }

    private static boolean isMinMaxBoundsIntsCodecAvailable(
            Class<?> codecCls, ClassLoader parent) throws Exception {
        if (Driver.loader == null) return false;
        if (Driver.classFor(MIN_MAX_BOUNDS_BOUNDS) == null || Driver.classFor(MIN_MAX_BOUNDS_INTS) == null) {
            return false;
        }
        codecCls.getField("INT");
        codecCls.getMethod("optionalFieldOf", String.class);
        codecCls.getMethod("either", codecCls, codecCls);
        codecCls.getMethod("xmap", Function.class, Function.class);
        codecCls.getMethod("validate", Function.class);
        requireRecordCodecBuilderP2(parent);
        return true;
    }

    private static boolean isItemPredicateCodecAvailable(
            Class<?> codecCls, ClassLoader parent) throws Exception {
        if (!isShimCodecAvailable(HOLDER_SET_CODEC, codecCls, parent)) return false;
        if (!isMinMaxBoundsIntsCodecAvailable(codecCls, parent)) return false;
        if (!isDataComponentMatchersCodecAvailable(codecCls, parent)) return false;
        if (Driver.classFor(ITEM_PREDICATE) == null) return false;
        codecCls.getMethod("optionalFieldOf", String.class);
        codecCls.getMethod("optionalFieldOf", String.class, Object.class);
        requireRecordCodecBuilderP3(parent);
        return true;
    }

    private static boolean isMobEffectCodecAvailable(Class<?> codecCls, ClassLoader parent) throws Exception {
        if (!isRegistryByNameLazyAvailable(codecCls, parent)) return false;
        return Driver.classFor(MOB_EFFECT) != null;
    }

    private static boolean isMobEffectInstanceCodecAvailable(Class<?> codecCls, ClassLoader parent) throws Exception {
        if (!isMobEffectCodecAvailable(codecCls, parent)) return false;
        if (Driver.classFor(MOB_EFFECT_INSTANCE) == null) return false;
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        mapCodecCls.getMethod("recursive", String.class, Function.class);
        codecCls.getMethod("fieldOf", String.class);
        requireRecordCodecBuilderP2(parent);
        return true;
    }

    private static Object getOrBuildDataComponentTypeCodec(Class<?> codecCls) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentTypeCodec == null) {
                Method lazyInit = codecCls.getMethod("lazyInitialized", Supplier.class);
                st.dataComponentTypeCodec = invokeUnwrapped(
                        lazyInit, null, getOrBuildDataComponentTypeLazySupplier());
            }
            return st.dataComponentTypeCodec;
        }
    }

    private static Object getOrBuildDataComponentTypePersistentCodec(Class<?> codecCls) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentTypePersistentCodec == null) {
                Object base = getOrBuildDataComponentTypeCodec(codecCls);
                Method validate = codecCls.getMethod("validate", Function.class);
                Function<Object, Object> refuse = raw -> {
                    throw Bridge.countAndRefuse(
                            DATA_COMPONENT_TYPE,
                            "PERSISTENT_CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Codec#validate");
                };
                st.dataComponentTypePersistentCodec = invokeUnwrapped(validate, base, refuse);
            }
            return st.dataComponentTypePersistentCodec;
        }
    }

    private static Object getOrBuildDataComponentTypeValueMapCodec(Class<?> codecCls) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentTypeValueMapCodec == null) {
                Object keyCodec = getOrBuildDataComponentTypePersistentCodec(codecCls);
                Method dispatchedMap = codecCls.getMethod("dispatchedMap", codecCls, Function.class);
                st.dataComponentTypeValueMapCodec = invokeUnwrapped(
                        dispatchedMap, null, keyCodec, getOrBuildDataComponentTypeValueCodecFn());
            }
            return st.dataComponentTypeValueMapCodec;
        }
    }

    private static Object getOrBuildDataComponentExactPredicateCodec(Class<?> codecCls) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentExactPredicateCodec == null) {
                Object mapCodec = getOrBuildDataComponentTypeValueMapCodec(codecCls);
                Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
                Function<Object, Object> refuseDec = raw -> {
                    throw Bridge.countAndRefuse(
                            DATA_COMPONENT_EXACT_PREDICATE,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Decoder#decode");
                };
                Function<Object, Object> refuseEnc = raw -> {
                    throw Bridge.countAndRefuse(
                            DATA_COMPONENT_EXACT_PREDICATE,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Encoder#encode");
                };
                st.dataComponentExactPredicateCodec = invokeUnwrapped(xmap, mapCodec, refuseDec, refuseEnc);
            }
            return st.dataComponentExactPredicateCodec;
        }
    }

    private static Object getOrBuildDataComponentPredicateTypeCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentPredicateTypeCodec == null) {
                Object first = buildRegistryByNameLazyCodec(
                        codecCls,
                        dataResultCls,
                        parent,
                        DATA_COMPONENT_PREDICATE_TYPE,
                        "CODEC",
                        "Lcom/mojang/serialization/Codec;");
                Object second = buildRegistryByNameLazyCodec(
                        codecCls,
                        dataResultCls,
                        parent,
                        DATA_COMPONENT_PREDICATE_TYPE,
                        "CODEC",
                        "Lcom/mojang/serialization/Codec;");
                Method either = codecCls.getMethod("either", codecCls, codecCls);
                Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
                Object eitherCodec = invokeUnwrapped(either, null, first, second);
                Function<Object, Object> refuseDec = raw -> {
                    throw Bridge.countAndRefuse(
                            DATA_COMPONENT_PREDICATE_TYPE,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Decoder#decode");
                };
                Function<Object, Object> refuseEnc = raw -> {
                    throw Bridge.countAndRefuse(
                            DATA_COMPONENT_PREDICATE_TYPE,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Encoder#encode");
                };
                st.dataComponentPredicateTypeCodec = invokeUnwrapped(xmap, eitherCodec, refuseDec, refuseEnc);
            }
            return st.dataComponentPredicateTypeCodec;
        }
    }

    private static Object getOrBuildDataComponentPredicateCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentPredicateCodec == null) {
                Object keyCodec = getOrBuildDataComponentPredicateTypeCodec(codecCls, dataResultCls, parent);
                Method dispatchedMap = codecCls.getMethod("dispatchedMap", codecCls, Function.class);
                st.dataComponentPredicateCodec = invokeUnwrapped(
                        dispatchedMap, null, keyCodec, getOrBuildDataComponentPredicateValueCodecFn());
            }
            return st.dataComponentPredicateCodec;
        }
    }

    private static Object getOrBuildDataComponentMatchersCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentMatchersCodec == null) {
                Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
                Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
                Class<?> instCls =
                        Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
                Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
                Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
                Class<?> p2Cls = Class.forName("com.mojang.datafixers.Products$P2", true, parent);

                Object exactPred = getOrBuildDataComponentExactPredicateCodec(codecCls);
                Object predMap = getOrBuildDataComponentPredicateCodec(codecCls, dataResultCls, parent);
                Method optFieldOfDef = codecCls.getMethod("optionalFieldOf", String.class, Object.class);
                Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
                Method rcbMapCodec = rcbCls.getMethod("mapCodec", Function.class);
                Method instGroup = instCls.getMethod("group", appCls, appCls);
                Method p2Apply = p2Cls.getMethod("apply", applicativeCls, BiFunction.class);

                Object compField = invokeUnwrapped(optFieldOfDef, exactPred, "components", new Object());
                Object predField = invokeUnwrapped(optFieldOfDef, predMap, "predicates", new Object());
                BiFunction<Object, Object, Object> ctorFn = getOrBuildDataComponentMatchersCtorFn();
                Function<Object, Object> refuseGet = raw -> {
                    throw Bridge.countAndRefuse(
                            DATA_COMPONENT_MATCHERS,
                            "CODEC",
                            "Lcom/mojang/serialization/MapCodec;",
                            "com/mojang/serialization/MapEncoder#encode");
                };
                Function<Object, Object> builder = instance -> {
                    Object f1 = invokeUnwrapped(forGetter, compField, refuseGet);
                    Object f2 = invokeUnwrapped(forGetter, predField, refuseGet);
                    Object p2 = invokeUnwrapped(instGroup, instance, f1, f2);
                    return invokeUnwrapped(p2Apply, p2, instance, ctorFn);
                };
                st.dataComponentMatchersCodec = invokeUnwrapped(rcbMapCodec, null, builder);
            }
            return st.dataComponentMatchersCodec;
        }
    }

    private static Object getOrBuildMinMaxBoundsIntsCodec(Class<?> codecCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.minMaxBoundsIntsCodec == null) {
                Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
                Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
                Class<?> instCls =
                        Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
                Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
                Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
                Class<?> p2Cls = Class.forName("com.mojang.datafixers.Products$P2", true, parent);

                Object intCodec = codecCls.getField("INT").get(null);
                Method optFieldOf = codecCls.getMethod("optionalFieldOf", String.class);
                Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
                Method rcbCreate = rcbCls.getMethod("create", Function.class);
                Method instGroup = instCls.getMethod("group", appCls, appCls);
                Method p2Apply = p2Cls.getMethod("apply", applicativeCls, BiFunction.class);
                Method either = codecCls.getMethod("either", codecCls, codecCls);
                Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
                Method validate = codecCls.getMethod("validate", Function.class);

                Object minField = invokeUnwrapped(optFieldOf, intCodec, "min");
                Object maxField = invokeUnwrapped(optFieldOf, intCodec, "max");
                BiFunction<Object, Object, Object> boundsCtor = getOrBuildMinMaxBoundsCtorFn();
                Function<Object, Object> refuseGet = raw -> {
                    throw Bridge.countAndRefuse(
                            MIN_MAX_BOUNDS_INTS,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Encoder#encode");
                };
                Function<Object, Object> builder = instance -> {
                    Object f1 = invokeUnwrapped(forGetter, minField, refuseGet);
                    Object f2 = invokeUnwrapped(forGetter, maxField, refuseGet);
                    Object p2 = invokeUnwrapped(instGroup, instance, f1, f2);
                    return invokeUnwrapped(p2Apply, p2, instance, boundsCtor);
                };
                Object boundsRecord = invokeUnwrapped(rcbCreate, null, builder);
                Object eitherCodec = invokeUnwrapped(either, null, boundsRecord, intCodec);
                Function<Object, Object> refuseDec = raw -> {
                    throw Bridge.countAndRefuse(
                            MIN_MAX_BOUNDS_INTS,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Decoder#decode");
                };
                Function<Object, Object> refuseEnc = raw -> {
                    throw Bridge.countAndRefuse(
                            MIN_MAX_BOUNDS_INTS,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Encoder#encode");
                };
                Object step1 = invokeUnwrapped(xmap, eitherCodec, refuseDec, refuseEnc);
                Object step2 = invokeUnwrapped(validate, step1, refuseDec);
                st.minMaxBoundsIntsCodec = invokeUnwrapped(xmap, step2, refuseDec, refuseEnc);
            }
            return st.minMaxBoundsIntsCodec;
        }
    }

    private static Object getOrBuildItemPredicateCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.itemPredicateCodec == null) {
                Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
                Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
                Class<?> instCls =
                        Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
                Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
                Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
                Class<?> p3Cls = Class.forName("com.mojang.datafixers.Products$P3", true, parent);
                Class<?> fn3Cls = Class.forName("com.mojang.datafixers.util.Function3", true, parent);

                Object holderSetShim = allocateShimCodec(HOLDER_SET_CODEC, codecCls, parent);
                Object intsCodec = getOrBuildMinMaxBoundsIntsCodec(codecCls, parent);
                Object matchersMapCodec = getOrBuildDataComponentMatchersCodec(codecCls, dataResultCls, parent);
                Method optFieldOf = codecCls.getMethod("optionalFieldOf", String.class);
                Method optFieldOfDef = codecCls.getMethod("optionalFieldOf", String.class, Object.class);
                Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
                Method rcbCreate = rcbCls.getMethod("create", Function.class);
                Method instGroup = instCls.getMethod("group", appCls, appCls, appCls);
                Method p3Apply = p3Cls.getMethod("apply", applicativeCls, fn3Cls);

                Object itemsField = invokeUnwrapped(optFieldOf, holderSetShim, "items");
                Object countField = invokeUnwrapped(optFieldOfDef, intsCodec, "count", new Object());
                Object ctorFn = getOrBuildItemPredicateCtorFn();
                Function<Object, Object> refuseGet = raw -> {
                    throw Bridge.countAndRefuse(
                            ITEM_PREDICATE,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Encoder#encode");
                };
                Function<Object, Object> builder = instance -> {
                    Object f1 = invokeUnwrapped(forGetter, itemsField, refuseGet);
                    Object f2 = invokeUnwrapped(forGetter, countField, refuseGet);
                    Object f3 = invokeUnwrapped(forGetter, matchersMapCodec, refuseGet);
                    Object p3 = invokeUnwrapped(instGroup, instance, f1, f2, f3);
                    return invokeUnwrapped(p3Apply, p3, instance, ctorFn);
                };
                st.itemPredicateCodec = invokeUnwrapped(rcbCreate, null, builder);
            }
            return st.itemPredicateCodec;
        }
    }

    /**
     * Exact MC 26.3 {@code CollectionContentsPredicate.codec(Codec<P>)}:
     * {@code elementCodec.listOf().xmap(CollectionContentsPredicate::of, CollectionContentsPredicate::unpack)}.
     */
    public static Object collectionContentsPredicateCodec(Object elementCodec) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Object listCodec = invokeOp(getOpHolderSetListOf(), elementCodec);
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
        Function<Object, Object> refuseDec = raw -> {
            throw Bridge.countAndRefuse(
                    COLLECTION_CONTENTS_PREDICATE,
                    "codec",
                    "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                    "com/mojang/serialization/Decoder#decode");
        };
        Function<Object, Object> refuseEnc = raw -> {
            throw Bridge.countAndRefuse(
                    COLLECTION_CONTENTS_PREDICATE,
                    "codec",
                    "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                    "com/mojang/serialization/Encoder#encode");
        };
        return invokeUnwrapped(xmap, listCodec, refuseDec, refuseEnc);
    }

    /**
     * Exact MC 26.3 {@code CollectionCountsPredicate.Entry.codec(Codec<P>)}:
     * {@code RecordCodecBuilder.create(i -> i.group(elementCodec.fieldOf("test").forGetter(...),
     * MinMaxBounds.Ints.CODEC.fieldOf("count").forGetter(...)).apply(i, Entry::new))}.
     */
    public static Object collectionCountsEntryCodec(Object elementCodec) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls =
                Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p2Cls = Class.forName("com.mojang.datafixers.Products$P2", true, parent);

        Object testField = invokeOp(getOpWeightedFieldOf(), elementCodec, "test");
        Object intsCodec = getOrBuildMinMaxBoundsIntsCodec(codecCls, parent);
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Method rcbCreate = rcbCls.getMethod("create", Function.class);
        Method instGroup = instCls.getMethod("group", appCls, appCls);
        Method p2Apply = p2Cls.getMethod("apply", applicativeCls, BiFunction.class);

        Object countField = invokeUnwrapped(fieldOf, intsCodec, "count");
        BiFunction<Object, Object, Object> entryCtor = getOrBuildCollectionCountsEntryCtorFn();
        Function<Object, Object> refuseGet = raw -> {
            throw Bridge.countAndRefuse(
                    COLLECTION_COUNTS_ENTRY,
                    "codec",
                    "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                    "com/mojang/serialization/Encoder#encode");
        };
        Function<Object, Object> builder = instance -> {
            Object f1 = invokeUnwrapped(forGetter, testField, refuseGet);
            Object f2 = invokeUnwrapped(forGetter, countField, refuseGet);
            Object p2 = invokeUnwrapped(instGroup, instance, f1, f2);
            return invokeUnwrapped(p2Apply, p2, instance, entryCtor);
        };
        return invokeUnwrapped(rcbCreate, null, builder);
    }

    /**
     * Exact MC 26.3 {@code CollectionCountsPredicate.codec(Codec<P>)}:
     * {@code Entry.codec(elementCodec).listOf().xmap(CollectionCountsPredicate::of, CollectionCountsPredicate::unpack)}.
     */
    public static Object collectionCountsPredicateCodec(Object elementCodec) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Object entryCodec = collectionCountsEntryCodec(elementCodec);
        Method listOf = codecCls.getMethod("listOf");
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
        Object listCodec = invokeUnwrapped(listOf, entryCodec);
        Function<Object, Object> refuseDec = raw -> {
            throw Bridge.countAndRefuse(
                    COLLECTION_COUNTS_PREDICATE,
                    "codec",
                    "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                    "com/mojang/serialization/Decoder#decode");
        };
        Function<Object, Object> refuseEnc = raw -> {
            throw Bridge.countAndRefuse(
                    COLLECTION_COUNTS_PREDICATE,
                    "codec",
                    "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                    "com/mojang/serialization/Encoder#encode");
        };
        return invokeUnwrapped(xmap, listCodec, refuseDec, refuseEnc);
    }

    /**
     * Exact MC 26.3 {@code CollectionPredicate.codec(Codec<P>)}:
     * {@code RecordCodecBuilder.create(i -> i.group(CollectionContentsPredicate.codec(elementCodec).optionalFieldOf("contains")...,
     * CollectionCountsPredicate.codec(elementCodec).optionalFieldOf("count")...,
     * MinMaxBounds.Ints.CODEC.optionalFieldOf("size")...).apply(i, CollectionPredicate::new))}.
     */
    public static Object collectionPredicateCodec(Object elementCodec) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls =
                Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p3Cls = Class.forName("com.mojang.datafixers.Products$P3", true, parent);
        Class<?> fn3Cls = Class.forName("com.mojang.datafixers.util.Function3", true, parent);

        Object contentsCodec = collectionContentsPredicateCodec(elementCodec);
        Object countsCodec = collectionCountsPredicateCodec(elementCodec);
        Object intsCodec = getOrBuildMinMaxBoundsIntsCodec(codecCls, parent);
        Method optFieldOf = codecCls.getMethod("optionalFieldOf", String.class);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Method rcbCreate = rcbCls.getMethod("create", Function.class);
        Method instGroup = instCls.getMethod("group", appCls, appCls, appCls);
        Method p3Apply = p3Cls.getMethod("apply", applicativeCls, fn3Cls);

        Object containsField = invokeUnwrapped(optFieldOf, contentsCodec, "contains");
        Object countField = invokeUnwrapped(optFieldOf, countsCodec, "count");
        Object sizeField = invokeUnwrapped(optFieldOf, intsCodec, "size");
        Object ctorFn = getOrBuildCollectionPredicateCtorFn();
        Function<Object, Object> refuseGet = raw -> {
            throw Bridge.countAndRefuse(
                    COLLECTION_PREDICATE,
                    "codec",
                    "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                    "com/mojang/serialization/Encoder#encode");
        };
        Function<Object, Object> builder = instance -> {
            Object f1 = invokeUnwrapped(forGetter, containsField, refuseGet);
            Object f2 = invokeUnwrapped(forGetter, countField, refuseGet);
            Object f3 = invokeUnwrapped(forGetter, sizeField, refuseGet);
            Object p3 = invokeUnwrapped(instGroup, instance, f1, f2, f3);
            return invokeUnwrapped(p3Apply, p3, instance, ctorFn);
        };
        return invokeUnwrapped(rcbCreate, null, builder);
    }

    private static Object getOrBuildMobEffectCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.mobEffectCodec == null) {
                st.mobEffectCodec = buildRegistryByNameLazyCodec(
                        codecCls, dataResultCls, parent, MOB_EFFECT, "CODEC", "Lcom/mojang/serialization/Codec;");
            }
            return st.mobEffectCodec;
        }
    }

    private static Object getOrBuildMobEffectDetailsMapCodec(ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.mobEffectDetailsMapCodec == null) {
                Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
                Method recursive = mapCodecCls.getMethod("recursive", String.class, Function.class);
                Function<Object, Object> factory = self -> {
                    throw Bridge.countAndRefuse(
                            MOB_EFFECT_INSTANCE,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/MapCodec#recursive");
                };
                st.mobEffectDetailsMapCodec = invokeUnwrapped(recursive, null, "MobEffectInstance.Details", factory);
            }
            return st.mobEffectDetailsMapCodec;
        }
    }

    private static Object getOrBuildMobEffectInstanceCodec(
            Class<?> codecCls, Class<?> dataResultCls, ClassLoader parent) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.mobEffectInstanceCodec == null) {
                Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
                Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
                Class<?> instCls =
                        Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
                Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
                Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
                Class<?> p2Cls = Class.forName("com.mojang.datafixers.Products$P2", true, parent);

                Object effectCodec = getOrBuildMobEffectCodec(codecCls, dataResultCls, parent);
                Object detailsMapCodec = getOrBuildMobEffectDetailsMapCodec(parent);
                Method fieldOf = codecCls.getMethod("fieldOf", String.class);
                Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
                Method rcbCreate = rcbCls.getMethod("create", Function.class);
                Method instGroup = instCls.getMethod("group", appCls, appCls);
                Method p2Apply = p2Cls.getMethod("apply", applicativeCls, BiFunction.class);

                Object idField = invokeUnwrapped(fieldOf, effectCodec, "id");
                BiFunction<Object, Object, Object> ctorFn = getOrBuildMobEffectInstanceCtorFn();
                Function<Object, Object> refuseGet = raw -> {
                    throw Bridge.countAndRefuse(
                            MOB_EFFECT_INSTANCE,
                            "CODEC",
                            "Lcom/mojang/serialization/Codec;",
                            "com/mojang/serialization/Encoder#encode");
                };
                Function<Object, Object> builder = instance -> {
                    Object f1 = invokeUnwrapped(forGetter, idField, refuseGet);
                    Object f2 = invokeUnwrapped(forGetter, detailsMapCodec, refuseGet);
                    Object p2 = invokeUnwrapped(instGroup, instance, f1, f2);
                    return invokeUnwrapped(p2Apply, p2, instance, ctorFn);
                };
                st.mobEffectInstanceCodec = invokeUnwrapped(rcbCreate, null, builder);
            }
            return st.mobEffectInstanceCodec;
        }
    }

    private static boolean isVec3iCodecAvailable(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        if (Driver.loader == null) return false;
        Class<?> vecCls = Driver.classFor(VEC3I);
        if (vecCls == null || Driver.classFor(UTIL) == null) return false;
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
    private static Object buildVec3iCodec(Class<?> codecCls, Class<?> dataResultCls) throws Throwable {
        if (Driver.loader == null) return null;
        Class<?> vecCls = Driver.classFor(VEC3I);
        if (vecCls == null) return null;
        Constructor<?> ctor = vecCls.getConstructor(int.class, int.class, int.class);
        vecCls.getMethod("getX");
        vecCls.getMethod("getY");
        vecCls.getMethod("getZ");
        Object intStreamCodec = codecCls.getField("INT_STREAM").get(null);
        Method comapFlatMap = codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Method drErrorPartial = dataResultCls.getMethod("error", Supplier.class, Object.class);

        Function<Object, Object> to = raw -> {
            IntStream stream = (IntStream) raw;
            int[] arr = stream.limit(4L).toArray();
            if (arr.length != 3) {
                Supplier<String> msg = newUtilFixedSizeErr(3);
                if (arr.length >= 3) {
                    Object partial = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
                    return invokeUnwrapped(drErrorPartial, null, msg, partial);
                }
                return invokeUnwrapped(drError, null, msg);
            }
            Object v = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
            return invokeUnwrapped(drSuccess, null, v);
        };
        Function<Object, Object> from = getOrBuildVec3iToIntStreamFn(vecCls);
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
        Function<Object, Object> getter = getOrBuildCommonInfoShowNotificationGetter(showNotification);
        Function<Object, Object> maker = getOrBuildCommonInfoCtorFunction();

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
     * An ingredient that lists vanilla items is written as their names, one alone as its own name,
     * and those names are read back ({@code HolderSetCodec} over {@code Item.CODEC}, compact
     * lists). For a tag, any other name and any bad input {@code decode} is {@code HolderSetCodec}'s
     * shim stub (counted, with a placeholder), and {@code encode} counts and refuses
     * {@code Ingredient#CODEC}.
     */
    private static Object buildIngredientCodec(Class<?> codecCls, ClassLoader parent) throws Throwable {
        Object holderSet = allocateShimCodec(HOLDER_SET_CODEC, codecCls, parent);
        Class<?> resultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
        Object idCodec = getOrBuildIdentifierCodec(codecCls, resultCls);
        if (holderSet == null || idCodec == null) return null;
        Class<?> opsCls = Class.forName("com.mojang.serialization.DynamicOps", true, parent);
        Class<?> pairCls = Class.forName("com.mojang.datafixers.util.Pair", true, parent);
        Method validate = codecCls.getMethod("validate", Function.class);
        Method xmap = codecCls.getMethod("xmap", Function.class, Function.class);
        Method encode = codecCls.getMethod("encode", Object.class, opsCls, Object.class);
        Method decode = codecCls.getMethod("decode", opsCls, Object.class);
        Method success = resultCls.getMethod("success", Object.class);
        Method map = resultCls.getMethod("map", Function.class);
        Method isSuccess = resultCls.getMethod("isSuccess");
        Method getOrThrow = resultCls.getMethod("getOrThrow");
        Method getFirst = pairCls.getMethod("getFirst");
        Method mapFirst = pairCls.getMethod("mapFirst", Function.class);
        String decoder = "com/mojang/serialization/Decoder#decode";
        String encoder = "com/mojang/serialization/Encoder#encode";
        // Names stand for the holders between the two ends. Neither they nor the ingredient made
        // from them can be empty, which is all nonEmptyHolderSet checks.
        Object names = compactListCodec(idCodec);
        InvocationHandler handler = (proxy, method, args) -> switch (method.isDefault() ? "" : method.getName()) {
            case "toString" -> holderSet.toString();
            case "equals" -> proxy == args[0];
            case "hashCode" -> System.identityHashCode(proxy);
            case "encode" -> invokeUnwrapped(encode, names, args);
            case "decode" -> {
                Object read = invokeUnwrapped(decode, names, args);
                Object made = null;
                if ((boolean) invokeUnwrapped(isSuccess, read) && onOwner()) {
                    Object pair = invokeUnwrapped(getOrThrow, read);
                    java.util.List<?> keys = (java.util.List<?>) invokeUnwrapped(getFirst, pair);
                    made = Bridge.ingredientOfKeys(keys.toArray());
                }
                // The set's own decode, which Decaf does not have: counted, with a placeholder.
                if (made == null) yield invokeUnwrapped(decode, holderSet, args);
                Object ingredient = made;
                Function<Object, Object> first = pair -> invokeUnwrapped(mapFirst, pair, (Function<Object, Object>) raw -> ingredient);
                yield invokeUnwrapped(map, read, first);
            }
            default -> {
                if (!method.isDefault()) throw ingredientRefusal(decoder);
                yield InvocationHandler.invokeDefault(proxy, method, args);
            }
        };
        Object set = Proxy.newProxyInstance(codecCls.getClassLoader(), new Class<?>[] {codecCls}, handler);
        Function<Object, Object> notEmpty = value -> invokeUnwrapped(success, null, value);
        Function<Object, Object> values = raw -> {
            Object[] keys = raw != null && onOwner() ? Bridge.ingredientKeys(raw) : null;
            if (keys == null) throw ingredientRefusal(encoder);
            return java.util.List.of(keys);
        };
        return invokeUnwrapped(xmap, invokeUnwrapped(validate, set, notEmpty), Function.identity(), values);
    }

    private static Refused ingredientRefusal(String site) {
        return Bridge.countAndRefuse(INGREDIENT, "CODEC", "Lcom/mojang/serialization/Codec;", site);
    }

    private static boolean onOwner() {
        return Bridge.isDispatchThread() && !decaf.rt.sandbox.ModThreads.inTaskWindow();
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

    /** The pinned shims and DFU classes behind the two codecs of an item tint source. */
    private static boolean isTintCodecAvailable(
            String owner, Class<?> codecCls, ClassLoader parent) throws Exception {
        if (Driver.loader == null) return false;
        Class<?> extra = Driver.classFor(EXTRA_CODECS);
        if (!Carriers.isShim(extra)
                || !Carriers.pinnedClass(extra, "0a539c7381fdf89200466117e5e908ae43b5b2272eed689e71f4f27e546c95fb")
                || !pinnedRegistrationDefaults(codecCls)
                || !pinnedMappingDefaults()) {
            return false;
        }
        if (EXTRA_CODECS.equals(owner)) {
            return Carriers.pinnedClass(
                    Class.forName("com.mojang.serialization.codecs.EitherCodec", false, parent),
                    "2f3827571901f4a2e5535e9090c8610890764c800ebc3147bfcba60299668db3");
        }
        Class<?> type = Driver.classFor(owner);
        return Carriers.isShim(type)
                && Carriers.pinnedClass(type, "c33c17ad3755474e366bc9281d2eec98eac2c5e54c2a3f06874350fddc727a66")
                && Carriers.pinnedClass(
                        Class.forName("com.mojang.serialization.codecs.KeyDispatchCodec", false, parent),
                        "779935a5d60bc1f8cbd8cb24fb57c214cc5a19f6594a88ae65fd9daefe7b198d");
    }

    /**
     * MC 26.3's {@code ItemTintSources.CODEC} ({@code <clinit>} bci 10..34, javap):
     * {@code ID_MAPPER.codec(Identifier.CODEC).dispatch(ItemTintSource::type, codec -> codec)}, where
     * {@code LateBoundIdMapper.codec} is {@code Identifier.CODEC.flatXmap(..)}
     * ({@code ExtraCodecs.idResolverCodec}). Neither runs a callback while it builds. The mapper's
     * contents are not modelled, so looking up an id, and a value's {@code type()}, count and
     * refuse. A missing or malformed {@code "type"} never gets that far: that error is DFU's and
     * {@code Identifier.CODEC}'s own.
     */
    private static Object buildItemTintCodec(Class<?> codecCls, Class<?> dataResultCls) throws Throwable {
        Function<Object, Object> decode = refusingTintCallback(
                ITEM_TINT_SOURCES, "CODEC", "com/mojang/serialization/Decoder#decode");
        Function<Object, Object> encode = refusingTintCallback(
                ITEM_TINT_SOURCES, "CODEC", "com/mojang/serialization/Encoder#encode");
        Object ids = invokeUnwrapped(codecCls.getMethod("flatXmap", Function.class, Function.class),
                getOrBuildIdentifierCodec(codecCls, dataResultCls), decode, encode);
        return invokeUnwrapped(codecCls.getMethod("dispatch", Function.class, Function.class),
                ids, encode, decode);
    }

    /**
     * MC 26.3's {@code ExtraCodecs.ARGB_COLOR_CODEC} ({@code <clinit>} bci 105..128 and 238..252,
     * javap): {@code Codec.withAlternative(Codec.INT, VECTOR4F, toArgb)}, where {@code VECTOR4F} is
     * {@code Codec.FLOAT.listOf().comapFlatMap(..)}. The integer form is all DFU's. A list of
     * floats needs the game's vector conversion, which counts and refuses.
     */
    private static Object buildArgbColorCodec(Class<?> codecCls) throws Exception {
        Function<Object, Object> decode = refusingTintCallback(
                EXTRA_CODECS, "ARGB_COLOR_CODEC", "com/mojang/serialization/Decoder#decode");
        Function<Object, Object> encode = refusingTintCallback(
                EXTRA_CODECS, "ARGB_COLOR_CODEC", "com/mojang/serialization/Encoder#encode");
        Object floats = invokeUnwrapped(codecCls.getMethod("listOf"), codecCls.getField("FLOAT").get(null));
        Object vector = invokeUnwrapped(codecCls.getMethod("comapFlatMap", Function.class, Function.class),
                floats, decode, encode);
        return invokeUnwrapped(codecCls.getMethod("withAlternative", codecCls, codecCls, Function.class),
                null, codecCls.getField("INT").get(null), vector, decode);
    }

    private static Function<Object, Object> refusingTintCallback(String owner, String name, String site) {
        return raw -> {
            throw Bridge.countAndRefuse(owner, name, "Lcom/mojang/serialization/Codec;", site);
        };
    }

    /** The pinned client records, and the DFU members {@link #buildModelRecordMapCodec} calls. */
    private static boolean isModelRecordCodecAvailable(
            String owner, Class<?> codecCls, ClassLoader parent) throws Exception {
        if (Driver.loader == null) return false;
        // Variant's record holds the state's, so it needs that one too.
        if (VARIANT.equals(owner) && !isModelRecordCodecAvailable(SIMPLE_MODEL_STATE, codecCls, parent)) {
            return false;
        }
        Class<?> type = Driver.classFor(owner);
        String digest = switch (owner) {
            case VARIANT -> "872e37a823ceab10d15b94d3c7623d469e0634efdb89caa34abdc8fdcb4a29fb";
            case SIMPLE_MODEL_STATE -> "3946a0377423f8448675d332154f7cc2c9dde94ddd79ab7ef905e366671e1ef6";
            default -> "d93c1d3d30edfdfef6d73cde69248195a38666586df34f5b64a39bd8fd97e8c8";
        };
        if (!Carriers.isShim(type) || !Carriers.pinnedClass(type, digest)) {
            return false;
        }
        codecCls.getMethod("fieldOf", String.class);
        codecCls.getMethod("optionalFieldOf", String.class);
        codecCls.getMethod("optionalFieldOf", String.class, Object.class);
        switch (owner) {
            case VARIANT -> requireRecordCodecBuilderP2(parent);
            case SIMPLE_MODEL_STATE -> requireRecordCodecBuilderP4(parent);
            default -> requireRecordCodecBuilderP3(parent);
        }
        return true;
    }

    /**
     * MC 26.3's {@code MAP_CODEC} of {@code Variant}, {@code Variant$SimpleModelState} and
     * {@code CuboidItemModelWrapper$Unbaked}, for a mod that puts it in a codec of its own. Each
     * is {@code RecordCodecBuilder.mapCodec(lambda$static$0)} (javap):
     * <ul>
     *   <li>{@code Variant}: {@code fieldOf("model")} and {@code SimpleModelState.MAP_CODEC} itself,
     *       whose keys are thus inline, applied to a {@code BiFunction};</li>
     *   <li>{@code SimpleModelState}: {@code optionalFieldOf(name, default)} for {@code "x"},
     *       {@code "y"}, {@code "z"} and {@code "uvlock"}, applied to a {@code Function4};</li>
     *   <li>{@code Unbaked}: {@code fieldOf("model")}, {@code optionalFieldOf("transformation")} and
     *       {@code optionalFieldOf("tints", default)}, applied to a {@code Function3}.</li>
     * </ul>
     * The runtime class, {@code keys()}, identity and DFU's combinators are exact. The codecs of the
     * fields, their defaults, the getters and the constructor are not modelled: a {@code decode} that
     * reaches one, an {@code encode} or a {@code toString} counts and refuses {@code owner#MAP_CODEC}.
     * {@code Variant} has a state record of its own here, so that a refusal names the field the mod
     * read. Only reflection on DFU's private fields could tell it from {@code SimpleModelState}'s.
     */
    private static Object buildModelRecordMapCodec(
            String owner, Class<?> codecCls, ClassLoader parent) throws Exception {
        String desc = "Lcom/mojang/serialization/MapCodec;";
        Method fieldOf = codecCls.getMethod("fieldOf", String.class);
        Method optional = codecCls.getMethod("optionalFieldOf", String.class);
        Method optionalOr = codecCls.getMethod("optionalFieldOf", String.class, Object.class);

        boolean[] building = {true};
        try {
            Supplier<Object> leaf = () -> lazyRefusingCodec(codecCls, owner, "MAP_CODEC", desc, building);
            // Nothing can read this default: a decode that uses it ends in refuseMake.
            Object unread = new Object();
            if (CUBOID_UNBAKED.equals(owner)) {
                return refusingRecordMapCodec(owner, desc, parent,
                        invokeUnwrapped(fieldOf, leaf.get(), "model"),
                        invokeUnwrapped(optional, leaf.get(), "transformation"),
                        invokeUnwrapped(optionalOr, leaf.get(), "tints", unread));
            }
            Object state = refusingRecordMapCodec(owner, desc, parent,
                    invokeUnwrapped(optionalOr, leaf.get(), "x", unread),
                    invokeUnwrapped(optionalOr, leaf.get(), "y", unread),
                    invokeUnwrapped(optionalOr, leaf.get(), "z", unread),
                    invokeUnwrapped(optionalOr, leaf.get(), "uvlock", unread));
            return VARIANT.equals(owner)
                    ? refusingRecordMapCodec(owner, desc, parent,
                            invokeUnwrapped(fieldOf, leaf.get(), "model"), state)
                    : state;
        } finally {
            building[0] = false;
        }
    }

    /**
     * {@code RecordCodecBuilder.mapCodec} over {@code fields} (two to four {@code MapCodec}s), whose
     * getters and constructor count and refuse {@code owner#MAP_CODEC}.
     */
    private static Object refusingRecordMapCodec(
            String owner, String desc, ClassLoader parent, Object... fields) throws Exception {
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Method forGetter = mapCodecCls.getMethod("forGetter", Function.class);
        Method rcbMapCodec = rcbCls.getMethod("mapCodec", Function.class);

        Function<Object, Object> refuseGet = raw -> {
            throw Bridge.countAndRefuse(owner, "MAP_CODEC", desc, "com/mojang/serialization/MapEncoder#encode");
        };
        // Two fields take the JDK's BiFunction; Function3 and Function4 are DFU's own. Every call
        // is refused, their default methods and toString() included.
        Class<?> makerCls = fields.length == 2
                ? BiFunction.class
                : Class.forName("com.mojang.datafixers.util.Function" + fields.length, true, parent);
        Object refuseMake = Proxy.newProxyInstance(parent, new Class<?>[] {makerCls}, (proxy, method, args) -> {
            throw Bridge.countAndRefuse(owner, "MAP_CODEC", desc, "com/mojang/serialization/MapDecoder#decode");
        });
        Class<?>[] groupTypes = new Class<?>[fields.length];
        java.util.Arrays.fill(groupTypes, appCls);
        Method group = instCls.getMethod("group", groupTypes);
        Method apply = Class.forName("com.mojang.datafixers.Products$P" + fields.length, true, parent)
                .getMethod("apply", applicativeCls, makerCls);
        Function<Object, Object> builder = instance -> {
            Object[] parts = new Object[fields.length];
            for (int i = 0; i < parts.length; i++) {
                parts[i] = invokeUnwrapped(forGetter, fields[i], refuseGet);
            }
            return invokeUnwrapped(apply, invokeUnwrapped(group, instance, parts), instance, refuseMake);
        };
        return invokeUnwrapped(rcbMapCodec, null, builder);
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
        Supplier<Object> supplier = getOrBuildEnvAttrMapSupplier();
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
                                || "fieldOf".equals(mn)
                                || "optionalFieldOf".equals(mn))) {
                    return InvocationHandler.invokeDefault(proxy, method, args);
                }
            }
            String site = method.getDeclaringClass().getName().replace('.', '/') + "#" + method.getName();
            throw Bridge.countAndRefuse(owner, name, desc, site);
        };
        return Proxy.newProxyInstance(codecCls.getClassLoader(), new Class<?>[] {codecCls}, handler);
    }

    // ---- Generic exact-shape hidden lambda generator & generated op helpers ---------------

    @FunctionalInterface
    private interface LambdaBodyEmitter {
        void emit(ClassDesc selfDesc, CodeBuilder mb);
    }

    /**
     * Generates an exact {@code InnerClassLambdaMetafactory}-shaped hidden nestmate class on
     * {@code ownerInternal}: {@code ACC_FINAL | ACC_SUPER | ACC_SYNTHETIC} ({@code 0x1010}),
     * implementing {@code ifaceDesc}, with {@code private final arg$1..arg$N} fields matching
     * {@code captureDescs} (none when empty), a {@code private} constructor with the exact
     * matching descriptor, and the single {@code public} interface method.
     *
     * <p>When {@code verifiedShape} is {@code false}, the hidden class is tracked in
     * {@link #UNVERIFIED_HIDDEN_CLASSES} so {@code Boundary}'s B1 safety net counts any
     * {@code Class#getDeclared*} / {@code getRecordComponents} / {@code getNestMembers} call on it.
     */
    private static MethodHandle defineExactLambda(
            String ownerInternal,
            ClassDesc ifaceDesc,
            String samName,
            MethodTypeDesc samType,
            ClassDesc[] captureDescs,
            Class<?>[] captureClasses,
            LambdaBodyEmitter bodyEmitter,
            boolean verifiedShape) throws Throwable {
        MethodHandles.Lookup lookup = ownerLookup(ownerInternal);
        ClassDesc selfDesc = ClassDesc.ofInternalName(ownerInternal + "$$Lambda");
        ClassDesc objDesc = ConstantDescs.CD_Object;
        MethodTypeDesc ctorDesc = MethodTypeDesc.of(ConstantDescs.CD_void, captureDescs);
        byte[] bytes = ClassFile.of().build(selfDesc, cb -> {
            cb.withFlags(ClassFile.ACC_FINAL | ClassFile.ACC_SUPER | ClassFile.ACC_SYNTHETIC);
            cb.withInterfaceSymbols(ifaceDesc);
            for (int i = 0; i < captureDescs.length; i++) {
                cb.withField("arg$" + (i + 1), captureDescs[i], ClassFile.ACC_PRIVATE | ClassFile.ACC_FINAL);
            }
            cb.withMethodBody("<init>", ctorDesc, ClassFile.ACC_PRIVATE, mb -> {
                mb.aload(0);
                mb.invokespecial(objDesc, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void));
                int slot = 1;
                for (int i = 0; i < captureDescs.length; i++) {
                    ClassDesc cd = captureDescs[i];
                    mb.aload(0);
                    slot += loadLocal(mb, cd, slot);
                    mb.putfield(selfDesc, "arg$" + (i + 1), cd);
                }
                mb.return_();
            });
            cb.withMethodBody(samName, samType, ClassFile.ACC_PUBLIC, mb -> bodyEmitter.emit(selfDesc, mb));
        });
        MethodHandles.Lookup hidden = lookup.defineHiddenClass(bytes, false, MethodHandles.Lookup.ClassOption.NESTMATE);
        Class<?> hiddenCls = hidden.lookupClass();
        if (!verifiedShape) {
            synchronized (HIDDEN_TRACK_LOCK) {
                UNVERIFIED_HIDDEN_CLASSES.put(hiddenCls, Boolean.TRUE);
                hasUnverifiedHidden = true;
            }
        }
        return hidden.findConstructor(hiddenCls, MethodType.methodType(void.class, captureClasses));
    }

    private static int loadLocal(CodeBuilder mb, ClassDesc desc, int slot) {
        if (!desc.isPrimitive()) {
            mb.aload(slot);
            return 1;
        }
        return switch (desc.descriptorString()) {
            case "J" -> {
                mb.lload(slot);
                yield 2;
            }
            case "D" -> {
                mb.dload(slot);
                yield 2;
            }
            case "F" -> {
                mb.fload(slot);
                yield 1;
            }
            default -> {
                mb.iload(slot);
                yield 1;
            }
        };
    }

    private static OpsClassLoader opsLoader(SessionState st) {
        synchronized (st) {
            if (st.opsLoader == null) {
                ClassLoader parent = Driver.loader != null ? Driver.loader : DfuCodecs.class.getClassLoader();
                st.opsLoader = new OpsClassLoader(parent);
            }
            return st.opsLoader;
        }
    }

    private static Class<?> defineOpClass(SessionState st, String simpleName, Consumer<ClassBuilder> body) {
        String internal = "decaf/rt/ops/" + simpleName;
        ClassDesc selfDesc = ClassDesc.ofInternalName(internal);
        byte[] bytes = ClassFile.of().build(selfDesc, cb -> {
            cb.withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_FINAL | ClassFile.ACC_SUPER);
            body.accept(cb);
        });
        return opsLoader(st).define("decaf.rt.ops." + simpleName, bytes);
    }

    private static void emitLvtMethod(
            ClassBuilder cb,
            String name,
            MethodTypeDesc mtd,
            String[] paramNames,
            ClassDesc[] paramDescs,
            Consumer<CodeBuilder> body) {
        cb.withMethodBody(name, mtd, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> {
            Label start = mb.newBoundLabel();
            body.accept(mb);
            Label end = mb.newBoundLabel();
            int slot = 0;
            for (int i = 0; i < paramNames.length; i++) {
                mb.localVariable(slot, paramNames[i], paramDescs[i], start, end);
                String d = paramDescs[i].descriptorString();
                slot += ("J".equals(d) || "D".equals(d)) ? 2 : 1;
            }
        });
    }

    private static void ensureDfuOps(SessionState st) throws Throwable {
        synchronized (st) {
            if (st.opEitherLeft != null) return;
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> eitherCls = Class.forName("com.mojang.datafixers.util.Either", true, parent);
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
            Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
            Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
            Class<?> opsCls = defineOpClass(st, "DfuOps", cb -> {
                emitLvtMethod(
                        cb,
                        "eitherLeft",
                        MethodTypeDesc.of(OPT_DESC, EITHER_DESC),
                        new String[] {"template"},
                        new ClassDesc[] {EITHER_DESC},
                        mb -> {
                            mb.aload(0);
                            mb.invokevirtual(EITHER_DESC, "left", MethodTypeDesc.of(OPT_DESC));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "idResolverFlatXmap",
                        MethodTypeDesc.of(CODEC_DESC, CODEC_DESC, FN_DESC, FN_DESC),
                        new String[] {"value", "to", "from"},
                        new ClassDesc[] {CODEC_DESC, FN_DESC, FN_DESC},
                        mb -> {
                            mb.aload(0);
                            mb.aload(1);
                            mb.aload(2);
                            mb.invokeinterface(
                                    CODEC_DESC, "flatXmap", MethodTypeDesc.of(CODEC_DESC, FN_DESC, FN_DESC));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "fromIdApply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, FN_DESC, ConstantDescs.CD_Object),
                        new String[] {"fromId", "id"},
                        new ClassDesc[] {FN_DESC, ConstantDescs.CD_Object},
                        mb -> {
                            mb.aload(0);
                            mb.aload(1);
                            mb.invokeinterface(
                                    FN_DESC, "apply", MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "toIdApply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, FN_DESC, ConstantDescs.CD_Object),
                        new String[] {"toId", "element"},
                        new ClassDesc[] {FN_DESC, ConstantDescs.CD_Object},
                        mb -> {
                            mb.aload(0);
                            mb.aload(1);
                            mb.invokeinterface(
                                    FN_DESC, "apply", MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "fromIntApply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, INT_FN_DESC, ConstantDescs.CD_int),
                        new String[] {"fromInt", "id"},
                        new ClassDesc[] {INT_FN_DESC, ConstantDescs.CD_int},
                        mb -> {
                            mb.aload(0);
                            mb.iload(1);
                            mb.invokeinterface(
                                    INT_FN_DESC, "apply", MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_int));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "toIntApply",
                        MethodTypeDesc.of(ConstantDescs.CD_int, TO_INT_FN_DESC, ConstantDescs.CD_Object),
                        new String[] {"toInt", "element"},
                        new ClassDesc[] {TO_INT_FN_DESC, ConstantDescs.CD_Object},
                        mb -> {
                            mb.aload(0);
                            mb.aload(1);
                            mb.invokeinterface(
                                    TO_INT_FN_DESC, "applyAsInt", MethodTypeDesc.of(ConstantDescs.CD_int, ConstantDescs.CD_Object));
                            mb.ireturn();
                        });
                emitLvtMethod(
                        cb,
                        "weightedFieldOf",
                        MethodTypeDesc.of(MAP_CODEC_DESC, CODEC_DESC, ConstantDescs.CD_String),
                        new String[] {"elementCodec", "name"},
                        new ClassDesc[] {CODEC_DESC, ConstantDescs.CD_String},
                        mb -> {
                            mb.aload(0);
                            mb.aload(1);
                            mb.invokeinterface(
                                    CODEC_DESC, "fieldOf", MethodTypeDesc.of(MAP_CODEC_DESC, ConstantDescs.CD_String));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "weightedForGetter",
                        MethodTypeDesc.of(RCB_DESC, MAP_CODEC_DESC, FN_DESC),
                        new String[] {"elementCodec", "getter"},
                        new ClassDesc[] {MAP_CODEC_DESC, FN_DESC},
                        mb -> {
                            mb.aload(0);
                            mb.aload(1);
                            mb.invokevirtual(MAP_CODEC_DESC, "forGetter", MethodTypeDesc.of(RCB_DESC, FN_DESC));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "holderSetListOf",
                        MethodTypeDesc.of(CODEC_DESC, CODEC_DESC),
                        new String[] {"elementCodec"},
                        new ClassDesc[] {CODEC_DESC},
                        mb -> {
                            mb.aload(0);
                            mb.invokeinterface(CODEC_DESC, "listOf", MethodTypeDesc.of(CODEC_DESC));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "validateCodec",
                        MethodTypeDesc.of(CODEC_DESC, CODEC_DESC, FN_DESC),
                        new String[] {"codec", "checker"},
                        new ClassDesc[] {CODEC_DESC, FN_DESC},
                        mb -> {
                            mb.aload(0);
                            mb.aload(1);
                            mb.invokeinterface(CODEC_DESC, "validate", MethodTypeDesc.of(CODEC_DESC, FN_DESC));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "nonEmptyListValidate",
                        MethodTypeDesc.of(CODEC_DESC, CODEC_DESC, FN_DESC),
                        new String[] {"listCodec", "checker"},
                        new ClassDesc[] {CODEC_DESC, FN_DESC},
                        mb -> {
                            mb.aload(0);
                            mb.aload(1);
                            mb.invokeinterface(CODEC_DESC, "validate", MethodTypeDesc.of(CODEC_DESC, FN_DESC));
                            mb.areturn();
                        });
                emitLvtMethod(
                        cb,
                        "identifierIndexOf",
                        MethodTypeDesc.of(ConstantDescs.CD_int, ConstantDescs.CD_String),
                        new String[] {"identifier"},
                        new ClassDesc[] {ConstantDescs.CD_String},
                        mb -> {
                            mb.aload(0);
                            mb.bipush(':');
                            mb.invokevirtual(
                                    ConstantDescs.CD_String,
                                    "indexOf",
                                    MethodTypeDesc.of(ConstantDescs.CD_int, ConstantDescs.CD_int));
                            mb.ireturn();
                        });
            });
            MethodHandles.Lookup pub = MethodHandles.publicLookup();
            st.opEitherLeft = pub.findStatic(opsCls, "eitherLeft", MethodType.methodType(Optional.class, eitherCls));
            st.opIdResolverFlatXmap = pub.findStatic(
                    opsCls, "idResolverFlatXmap", MethodType.methodType(codecCls, codecCls, Function.class, Function.class));
            st.opFromIdApply = pub.findStatic(
                    opsCls, "fromIdApply", MethodType.methodType(Object.class, Function.class, Object.class));
            st.opToIdApply = pub.findStatic(
                    opsCls, "toIdApply", MethodType.methodType(Object.class, Function.class, Object.class));
            st.opFromIntApply = pub.findStatic(
                    opsCls, "fromIntApply", MethodType.methodType(Object.class, IntFunction.class, int.class));
            st.opToIntApply = pub.findStatic(
                    opsCls, "toIntApply", MethodType.methodType(int.class, ToIntFunction.class, Object.class));
            st.opWeightedFieldOf = pub.findStatic(
                    opsCls, "weightedFieldOf", MethodType.methodType(mapCodecCls, codecCls, String.class));
            st.opWeightedForGetter = pub.findStatic(
                    opsCls, "weightedForGetter", MethodType.methodType(rcbCls, mapCodecCls, Function.class));
            st.opHolderSetListOf = pub.findStatic(
                    opsCls, "holderSetListOf", MethodType.methodType(codecCls, codecCls));
            st.opValidateCodec = pub.findStatic(
                    opsCls, "validateCodec", MethodType.methodType(codecCls, codecCls, Function.class));
            st.opNonEmptyListValidate = pub.findStatic(
                    opsCls, "nonEmptyListValidate", MethodType.methodType(codecCls, codecCls, Function.class));
            st.opIdentifierIndexOf = pub.findStatic(
                    opsCls, "identifierIndexOf", MethodType.methodType(int.class, String.class));
        }
    }

    private static MethodHandle getOpEitherLeft() throws Throwable {
        SessionState st = session();
        ensureDfuOps(st);
        return st.opEitherLeft;
    }

    private static MethodHandle getOpIdResolverFlatXmap() throws Throwable {
        SessionState st = session();
        ensureDfuOps(st);
        return st.opIdResolverFlatXmap;
    }

    private static MethodHandle getOpFromIdApply() {
        try {
            SessionState st = session();
            ensureDfuOps(st);
            return st.opFromIdApply;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    private static MethodHandle getOpToIdApply() {
        try {
            SessionState st = session();
            ensureDfuOps(st);
            return st.opToIdApply;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    private static MethodHandle getOpFromIntApply() {
        try {
            SessionState st = session();
            ensureDfuOps(st);
            return st.opFromIntApply;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    private static MethodHandle getOpToIntApply() {
        try {
            SessionState st = session();
            ensureDfuOps(st);
            return st.opToIntApply;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    private static MethodHandle getOpWeightedFieldOf() throws Throwable {
        SessionState st = session();
        ensureDfuOps(st);
        return st.opWeightedFieldOf;
    }

    private static MethodHandle getOpWeightedForGetter() {
        try {
            SessionState st = session();
            ensureDfuOps(st);
            return st.opWeightedForGetter;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    private static MethodHandle getOpHolderSetListOf() throws Throwable {
        SessionState st = session();
        ensureDfuOps(st);
        return st.opHolderSetListOf;
    }

    private static MethodHandle getOpValidateCodec() throws Throwable {
        SessionState st = session();
        ensureDfuOps(st);
        return st.opValidateCodec;
    }

    private static MethodHandle getOpNonEmptyListValidate() throws Throwable {
        SessionState st = session();
        ensureDfuOps(st);
        return st.opNonEmptyListValidate;
    }

    private static MethodHandle getOpIdentifierIndexOf() {
        try {
            SessionState st = session();
            ensureDfuOps(st);
            return st.opIdentifierIndexOf;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    private static MethodHandle getOpStreamCodecApply(Class<?> scCls, Class<?> opCls) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.opStreamCodecApply == null) {
                Class<?> helperCls = defineOpClass(st, "StreamOps", cb -> emitLvtMethod(
                        cb,
                        "apply",
                        MethodTypeDesc.of(SC_DESC, SC_DESC, OP_DESC),
                        new String[] {"self", "operation"},
                        new ClassDesc[] {SC_DESC, OP_DESC},
                        mb -> {
                            mb.aload(1);
                            mb.aload(0);
                            mb.invokeinterface(OP_DESC, "apply", MethodTypeDesc.of(SC_DESC, SC_DESC));
                            mb.areturn();
                        }));
                st.opStreamCodecApply = MethodHandles.publicLookup()
                        .findStatic(helperCls, "apply", MethodType.methodType(scCls, scCls, opCls));
            }
            return st.opStreamCodecApply;
        }
    }

    // ---- M-M1 / m1: exact bytecode getters, casts & LVT op helpers -------------------------

    private static final ClassDesc INT_STREAM_DESC = ClassDesc.of("java.util.stream.IntStream");
    private static final ClassDesc INTEGER_DESC = ClassDesc.of("java.lang.Integer");
    private static final ClassDesc BOOLEAN_DESC = ClassDesc.of("java.lang.Boolean");

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> defineMethodRefGetter(
            String ownerInternal, String targetInternal, Method targetMethod) throws Throwable {
        ClassDesc targetDesc = ClassDesc.ofInternalName(targetInternal);
        Class<?> retType = targetMethod.getReturnType();
        ClassDesc retDesc = classDescFor(retType);
        boolean isInterface = targetMethod.getDeclaringClass().isInterface();
        String methodName = targetMethod.getName();
        MethodHandle ctor = defineExactLambda(
                ownerInternal,
                FN_DESC,
                "apply",
                MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                new ClassDesc[0],
                new Class<?>[0],
                (selfDesc, mb) -> {
                    mb.aload(1);
                    mb.checkcast(targetDesc);
                    if (isInterface) {
                        mb.invokeinterface(targetDesc, methodName, MethodTypeDesc.of(retDesc));
                    } else {
                        mb.invokevirtual(targetDesc, methodName, MethodTypeDesc.of(retDesc));
                    }
                    if (retType == int.class) {
                        mb.invokestatic(
                                INTEGER_DESC, "valueOf", MethodTypeDesc.of(INTEGER_DESC, ConstantDescs.CD_int));
                    } else if (retType == boolean.class) {
                        mb.invokestatic(
                                BOOLEAN_DESC, "valueOf", MethodTypeDesc.of(BOOLEAN_DESC, ConstantDescs.CD_boolean));
                    }
                    mb.areturn();
                },
                true);
        return (Function<Object, Object>) ctor.invoke();
    }

    private static ClassDesc classDescFor(Class<?> cls) {
        if (cls.isPrimitive()) {
            if (cls == int.class) return ConstantDescs.CD_int;
            if (cls == boolean.class) return ConstantDescs.CD_boolean;
            if (cls == long.class) return ConstantDescs.CD_long;
            if (cls == float.class) return ConstantDescs.CD_float;
            if (cls == double.class) return ConstantDescs.CD_double;
            if (cls == byte.class) return ConstantDescs.CD_byte;
            if (cls == short.class) return ConstantDescs.CD_short;
            if (cls == char.class) return ConstantDescs.CD_char;
            return ConstantDescs.CD_void;
        }
        return ClassDesc.ofDescriptor(cls.descriptorString());
    }

    private static Function<Object, Object> getOrBuildWeightedValueGetter(Method valueMethod) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.weightedValueGetter == null) {
                st.weightedValueGetter = defineMethodRefGetter(WEIGHTED, WEIGHTED, valueMethod);
            }
            return st.weightedValueGetter;
        }
    }

    private static Function<Object, Object> getOrBuildWeightedWeightGetter(Method weightMethod) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.weightedWeightGetter == null) {
                st.weightedWeightGetter = defineMethodRefGetter(WEIGHTED, WEIGHTED, weightMethod);
            }
            return st.weightedWeightGetter;
        }
    }

    private static Function<Object, Object> getOrBuildResourceKeyIdentifierGetter(Method identifierMethod)
            throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.resourceKeyIdentifierGetter == null) {
                st.resourceKeyIdentifierGetter = defineMethodRefGetter(RESOURCE_KEY, RESOURCE_KEY, identifierMethod);
            }
            return st.resourceKeyIdentifierGetter;
        }
    }

    private static Function<Object, Object> getOrBuildStructurePoolElementProjectionGetter(Method getProjection)
            throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.structurePoolElementProjectionGetter == null) {
                st.structurePoolElementProjectionGetter =
                        defineMethodRefGetter(STRUCTURE_POOL_ELEMENT, STRUCTURE_POOL_ELEMENT, getProjection);
            }
            return st.structurePoolElementProjectionGetter;
        }
    }

    private static Function<Object, Object> getOrBuildCommonInfoShowNotificationGetter(Method showNotification)
            throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.commonInfoShowNotificationGetter == null) {
                st.commonInfoShowNotificationGetter =
                        defineMethodRefGetter(COMMON_INFO, COMMON_INFO, showNotification);
            }
            return st.commonInfoShowNotificationGetter;
        }
    }

    private static void emitVecToIntStreamBody(CodeBuilder mb, ClassDesc vecDesc) {
        mb.iconst_3();
        mb.newarray(java.lang.classfile.TypeKind.INT);
        mb.dup();
        mb.iconst_0();
        mb.aload(0);
        mb.invokevirtual(vecDesc, "getX", MethodTypeDesc.of(ConstantDescs.CD_int));
        mb.iastore();
        mb.dup();
        mb.iconst_1();
        mb.aload(0);
        mb.invokevirtual(vecDesc, "getY", MethodTypeDesc.of(ConstantDescs.CD_int));
        mb.iastore();
        mb.dup();
        mb.iconst_2();
        mb.aload(0);
        mb.invokevirtual(vecDesc, "getZ", MethodTypeDesc.of(ConstantDescs.CD_int));
        mb.iastore();
        // IntStream is an interface: its static `of` needs an InterfaceMethodref (isInterface),
        // or linking throws IncompatibleClassChangeError on the first non-null encode.
        mb.invokestatic(
                INT_STREAM_DESC, "of", MethodTypeDesc.of(INT_STREAM_DESC, ConstantDescs.CD_int.arrayType()), true);
        mb.areturn();
    }

    private static void ensureVec3iOps(SessionState st, Class<?> vecCls) throws Throwable {
        synchronized (st) {
            if (st.opVec3iToIntStream != null) return;
            ClassDesc vecDesc = ClassDesc.ofInternalName(VEC3I);
            Class<?> helperCls = defineOpClass(st, "Vec3iOps", cb -> {
                emitLvtMethod(
                        cb,
                        "toIntStream",
                        MethodTypeDesc.of(INT_STREAM_DESC, vecDesc),
                        new String[] {"pos"},
                        new ClassDesc[] {vecDesc},
                        mb -> emitVecToIntStreamBody(mb, vecDesc));
                emitLvtMethod(
                        cb,
                        "checkOffset",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_int, vecDesc),
                        new String[] {"maxOffset", "value"},
                        new ClassDesc[] {ConstantDescs.CD_int, vecDesc},
                        mb -> {
                            mb.aload(1);
                            mb.invokevirtual(vecDesc, "getX", MethodTypeDesc.of(ConstantDescs.CD_int));
                            mb.istore(2);
                            mb.aload(1);
                            mb.invokevirtual(vecDesc, "getY", MethodTypeDesc.of(ConstantDescs.CD_int));
                            mb.istore(3);
                            mb.aload(1);
                            mb.invokevirtual(vecDesc, "getZ", MethodTypeDesc.of(ConstantDescs.CD_int));
                            mb.istore(4);
                            mb.iload(0);
                            mb.aload(1);
                            mb.iload(2);
                            mb.iload(3);
                            mb.iload(4);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "finishVec3iOffsetCheck",
                                    MethodTypeDesc.of(
                                            ConstantDescs.CD_Object,
                                            ConstantDescs.CD_int,
                                            ConstantDescs.CD_Object,
                                            ConstantDescs.CD_int,
                                            ConstantDescs.CD_int,
                                            ConstantDescs.CD_int));
                            mb.areturn();
                        });
            });
            st.opVec3iToIntStream = MethodHandles.publicLookup()
                    .findStatic(helperCls, "toIntStream", MethodType.methodType(IntStream.class, vecCls));
            st.opVec3iOffsetCheck = MethodHandles.publicLookup()
                    .findStatic(helperCls, "checkOffset", MethodType.methodType(Object.class, int.class, vecCls));
        }
    }

    /** Called by generated {@code Vec3i$$Lambda} after {@code checkcast Vec3i}. */
    public static IntStream vec3iToIntStream(Object pos) {
        try {
            SessionState st = session();
            Class<?> vecCls = Driver.classFor(VEC3I);
            ensureVec3iOps(st, vecCls);
            return (IntStream) invokeOp(st.opVec3iToIntStream, pos);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    /** Called by generated {@code Vec3i$$Lambda} after {@code checkcast Vec3i}. */
    public static Object vec3iOffsetCheck(int maxOffset, Object value) {
        try {
            SessionState st = session();
            Class<?> vecCls = Driver.classFor(VEC3I);
            ensureVec3iOps(st, vecCls);
            return invokeOp(st.opVec3iOffsetCheck, maxOffset, value);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    /** Called by generated {@code Vec3iOps.checkOffset} after reading x, y, z. */
    public static Object finishVec3iOffsetCheck(int maxOffset, Object v, int x, int y, int z) {
        try {
            if (Math.abs(x) <= maxOffset && Math.abs(y) <= maxOffset && Math.abs(z) <= maxOffset) {
                return dataResultSuccess(v);
            }
            return dataResultError(newVec3iOffsetErr(maxOffset, v));
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> getOrBuildVec3iToIntStreamFn(Class<?> vecCls) throws Throwable {
        SessionState st = session();
        ensureVec3iOps(st, vecCls);
        synchronized (st) {
            if (st.vec3iToIntStreamFn == null) {
                ClassDesc vecDesc = ClassDesc.ofInternalName(VEC3I);
                MethodHandle ctor = defineExactLambda(
                        VEC3I,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.aload(1);
                            mb.checkcast(vecDesc);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "vec3iToIntStream",
                                    MethodTypeDesc.of(INT_STREAM_DESC, ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
                st.vec3iToIntStreamFn = (Function<Object, Object>) ctor.invoke();
            }
            return st.vec3iToIntStreamFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> newVec3iOffsetCheckFn(Class<?> vecCls, int maxOffset) throws Throwable {
        SessionState st = session();
        ensureVec3iOps(st, vecCls);
        MethodHandle ctor;
        synchronized (st) {
            if (st.vec3iOffsetCheckCtor == null) {
                ClassDesc vecDesc = ClassDesc.ofInternalName(VEC3I);
                st.vec3iOffsetCheckCtor = defineExactLambda(
                        VEC3I,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[] {ConstantDescs.CD_int},
                        new Class<?>[] {int.class},
                        (selfDesc, mb) -> {
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_int);
                            mb.aload(1);
                            mb.checkcast(vecDesc);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "vec3iOffsetCheck",
                                    MethodTypeDesc.of(
                                            ConstantDescs.CD_Object, ConstantDescs.CD_int, ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
            }
            ctor = st.vec3iOffsetCheckCtor;
        }
        return (Function<Object, Object>) ctor.invoke(maxOffset);
    }

    private static void ensureBlockPosOps(SessionState st, Class<?> posCls) throws Throwable {
        synchronized (st) {
            if (st.opBlockPosToIntStream != null) return;
            ClassDesc posDesc = ClassDesc.ofInternalName(BLOCK_POS);
            Class<?> helperCls = defineOpClass(st, "BlockPosOps", cb -> emitLvtMethod(
                    cb,
                    "toIntStream",
                    MethodTypeDesc.of(INT_STREAM_DESC, posDesc),
                    new String[] {"pos"},
                    new ClassDesc[] {posDesc},
                    mb -> emitVecToIntStreamBody(mb, posDesc)));
            st.opBlockPosToIntStream = MethodHandles.publicLookup()
                    .findStatic(helperCls, "toIntStream", MethodType.methodType(IntStream.class, posCls));
        }
    }

    /** Called by generated {@code BlockPos$$Lambda} after {@code checkcast BlockPos}. */
    public static IntStream blockPosToIntStream(Object pos) {
        try {
            SessionState st = session();
            Class<?> posCls = Driver.classFor(BLOCK_POS);
            ensureBlockPosOps(st, posCls);
            return (IntStream) invokeOp(st.opBlockPosToIntStream, pos);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> getOrBuildBlockPosToIntStreamFn(Class<?> posCls) throws Throwable {
        SessionState st = session();
        ensureBlockPosOps(st, posCls);
        synchronized (st) {
            if (st.blockPosToIntStreamFn == null) {
                ClassDesc posDesc = ClassDesc.ofInternalName(BLOCK_POS);
                MethodHandle ctor = defineExactLambda(
                        BLOCK_POS,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.aload(1);
                            mb.checkcast(posDesc);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "blockPosToIntStream",
                                    MethodTypeDesc.of(INT_STREAM_DESC, ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
                st.blockPosToIntStreamFn = (Function<Object, Object>) ctor.invoke();
            }
            return st.blockPosToIntStreamFn;
        }
    }

    private static void ensureIntProviderOps(SessionState st, Class<?> ipCls) throws Throwable {
        synchronized (st) {
            if (st.opIntProviderValidate != null) return;
            ClassDesc ipDesc = ClassDesc.ofInternalName(INT_PROVIDER);
            boolean isIface = ipCls.isInterface();
            Class<?> helperCls = defineOpClass(st, "IntProviderOps", cb -> emitLvtMethod(
                    cb,
                    "validate",
                    MethodTypeDesc.of(
                            ConstantDescs.CD_Object, ConstantDescs.CD_int, ConstantDescs.CD_int, ipDesc),
                    new String[] {"minInclusive", "maxInclusive", "value"},
                    new ClassDesc[] {ConstantDescs.CD_int, ConstantDescs.CD_int, ipDesc},
                    mb -> {
                        Label checkMax = mb.newLabel();
                        Label ok = mb.newLabel();
                        mb.aload(2);
                        if (isIface) {
                            mb.invokeinterface(ipDesc, "minInclusive", MethodTypeDesc.of(ConstantDescs.CD_int));
                        } else {
                            mb.invokevirtual(ipDesc, "minInclusive", MethodTypeDesc.of(ConstantDescs.CD_int));
                        }
                        mb.iload(0);
                        mb.if_icmpge(checkMax);
                        mb.iload(0);
                        mb.aload(2);
                        mb.invokestatic(
                                DFU_CODECS_DESC,
                                "intProviderTooLowResult",
                                MethodTypeDesc.of(
                                        ConstantDescs.CD_Object, ConstantDescs.CD_int, ConstantDescs.CD_Object));
                        mb.areturn();
                        mb.labelBinding(checkMax);
                        mb.aload(2);
                        if (isIface) {
                            mb.invokeinterface(ipDesc, "maxInclusive", MethodTypeDesc.of(ConstantDescs.CD_int));
                        } else {
                            mb.invokevirtual(ipDesc, "maxInclusive", MethodTypeDesc.of(ConstantDescs.CD_int));
                        }
                        mb.iload(1);
                        mb.if_icmple(ok);
                        mb.iload(1);
                        mb.aload(2);
                        mb.invokestatic(
                                DFU_CODECS_DESC,
                                "intProviderTooHighResult",
                                MethodTypeDesc.of(
                                        ConstantDescs.CD_Object, ConstantDescs.CD_int, ConstantDescs.CD_Object));
                        mb.areturn();
                        mb.labelBinding(ok);
                        mb.aload(2);
                        mb.invokestatic(
                                DFU_CODECS_DESC,
                                "dataResultSuccess",
                                MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object));
                        mb.areturn();
                    }));
            st.opIntProviderValidate = MethodHandles.publicLookup()
                    .findStatic(
                            helperCls,
                            "validate",
                            MethodType.methodType(Object.class, int.class, int.class, ipCls));
        }
    }

    /** Called by generated {@code IntProviders$$Lambda} after {@code checkcast IntProvider}. */
    public static Object intProviderValidate(int minInclusive, int maxInclusive, Object value) {
        try {
            SessionState st = session();
            Class<?> ipCls = Driver.classFor(INT_PROVIDER);
            ensureIntProviderOps(st, ipCls);
            return invokeOp(st.opIntProviderValidate, minInclusive, maxInclusive, value);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    /** Called by generated {@code IntProviderOps.validate} on range underflow. */
    public static Object intProviderTooLowResult(int minInclusive, Object provider) {
        return dataResultError(newIntProviderTooLowErr(minInclusive, provider));
    }

    /** Called by generated {@code IntProviderOps.validate} on range overflow. */
    public static Object intProviderTooHighResult(int maxInclusive, Object provider) {
        return dataResultError(newIntProviderTooHighErr(maxInclusive, provider));
    }

    /** Called by generated op helpers to return {@code DataResult.success(value)}. */
    public static Object dataResultSuccess(Object value) {
        try {
            Class<?> dataResultCls = Class.forName(
                    "com.mojang.serialization.DataResult", true, DfuCodecs.class.getClassLoader());
            return invokeUnwrapped(dataResultCls.getMethod("success", Object.class), null, value);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    private static Object dataResultError(Supplier<String> message) {
        try {
            Class<?> dataResultCls = Class.forName(
                    "com.mojang.serialization.DataResult", true, DfuCodecs.class.getClassLoader());
            return invokeUnwrapped(dataResultCls.getMethod("error", Supplier.class), null, message);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> newIntProviderValidateFn(
            Class<?> ipCls, int minInclusive, int maxInclusive) throws Throwable {
        SessionState st = session();
        ensureIntProviderOps(st, ipCls);
        MethodHandle ctor;
        synchronized (st) {
            if (st.intProviderValidateCtor == null) {
                ClassDesc ipDesc = ClassDesc.ofInternalName(INT_PROVIDER);
                st.intProviderValidateCtor = defineExactLambda(
                        INT_PROVIDERS,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[] {ConstantDescs.CD_int, ConstantDescs.CD_int},
                        new Class<?>[] {int.class, int.class},
                        (selfDesc, mb) -> {
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_int);
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$2", ConstantDescs.CD_int);
                            mb.aload(1);
                            mb.checkcast(ipDesc);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "intProviderValidate",
                                    MethodTypeDesc.of(
                                            ConstantDescs.CD_Object,
                                            ConstantDescs.CD_int,
                                            ConstantDescs.CD_int,
                                            ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
            }
            ctor = st.intProviderValidateCtor;
        }
        return (Function<Object, Object>) ctor.invoke(minInclusive, maxInclusive);
    }

    private static Object invokeOp(MethodHandle mh, Object... args) {
        try {
            return mh.invokeWithArguments(args);
        } catch (RuntimeException | Error e) {
            throw e;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static <E extends Throwable> RuntimeException sneakyThrow(Throwable t) throws E {
        throw (E) t;
    }

    // ---- Public static helpers invoked directly by generated exact-shape hidden lambdas ----

    public static String concatPrefix(String prefix, Object value) {
        return prefix + value;
    }

    public static String formatIntRangeErr(int min, int max, Object value) {
        return "Value must be within range [" + min + ";" + max + "]: " + value;
    }

    public static String formatIntProviderTooLow(int minInclusive, Object provider) {
        try {
            Class<?> ipCls = Driver.classFor(INT_PROVIDER);
            int loNow = (Integer) invokeUnwrapped(ipCls.getMethod("minInclusive"), provider);
            int hiNow = (Integer) invokeUnwrapped(ipCls.getMethod("maxInclusive"), provider);
            return "Value provider too low: " + minInclusive + " [" + loNow + "-" + hiNow + "]";
        } catch (RuntimeException | Error e) {
            throw e;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    public static String formatIntProviderTooHigh(int maxInclusive, Object provider) {
        try {
            Class<?> ipCls = Driver.classFor(INT_PROVIDER);
            int loNow = (Integer) invokeUnwrapped(ipCls.getMethod("minInclusive"), provider);
            int hiNow = (Integer) invokeUnwrapped(ipCls.getMethod("maxInclusive"), provider);
            return "Value provider too high: " + maxInclusive + " [" + loNow + "-" + hiNow + "]";
        } catch (RuntimeException | Error e) {
            throw e;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    public static String formatVec3iOutOfRange(int maxOffset, Object vec) {
        return "Position out of range, expected at most " + maxOffset + ": " + vec;
    }

    public static String formatFixedSizeErr(int size) {
        return "Input is not a list of " + size + " ints";
    }

    public static String formatIdentifierErr(String input, Throwable ex) {
        return "Not a valid resource location: " + input + " " + ex.getMessage();
    }

    public static String formatIdentifierErrText(String input, String err) {
        return "Not a valid resource location: " + input + " " + err;
    }

    public static Object refuseRegistryLifecycle(Object self) {
        SessionState st = session();
        String[] tag;
        synchronized (st) {
            // No foreign hashCode/equals while holding the session lock.
            tag = self != null && st.registryLifecycleFnCtor != null
                    && self.getClass() == st.registryLifecycleFnCtor.type().returnType()
                    ? st.registryRefusalTags.get(self) : null;
        }
        String owner = tag != null ? tag[0] : REGISTRY;
        String name = tag != null ? tag[1] : "CODEC";
        String desc = tag != null ? tag[2] : "Lcom/mojang/serialization/Codec;";
        throw Bridge.countAndRefuse(owner, name, desc, "com/mojang/serialization/Decoder#decode");
    }

    public static Object refuseDataComponentPatchValueCodec() {
        throw Bridge.countAndRefuse(
                ITEM_STACK_TEMPLATE,
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
                "com/mojang/serialization/Decoder#decode");
    }

    public static Object getEnvAttrMapPositionalLazyCodec() {
        try {
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, DfuCodecs.class.getClassLoader());
            return lazyRefusingCodec(
                    codecCls, ENV_ATTR_MAP, "CODEC_ONLY_POSITIONAL", "Lcom/mojang/serialization/Codec;", new boolean[] {false});
        } catch (RuntimeException | Error e) {
            throw e;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    public static Object refuseItemStackTemplateCtor() {
        throw Bridge.countAndRefuse(
                ITEM_STACK_TEMPLATE,
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
                "com/mojang/serialization/Decoder#decode");
    }

    public static Object refuseCodecSite(String owner, String name, String desc, String site) {
        throw Bridge.countAndRefuse(owner, name, desc, site);
    }

    public static Object getDataComponentTypeLazyCodec() {
        try {
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, DfuCodecs.class.getClassLoader());
            return lazyRefusingCodec(
                    codecCls, DATA_COMPONENT_TYPE, "CODEC", "Lcom/mojang/serialization/Codec;", new boolean[] {false});
        } catch (RuntimeException | Error e) {
            throw e;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    public static Object encodeSinglePoolElementTemplate(Object template, Object ops, Object prefix) {
        try {
            Optional<?> location = (Optional<?>) invokeOp(getOpEitherLeft(), template);
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
            Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
            if (location.isEmpty()) {
                Method drError = dataResultCls.getMethod("error", Supplier.class);
                return invokeUnwrapped(drError, null, getOrBuildSinglePoolElementRuntimeErr());
            }
            Class<?> encCls = Class.forName("com.mojang.serialization.Encoder", true, parent);
            Class<?> dynamicOpsCls = Class.forName("com.mojang.serialization.DynamicOps", true, parent);
            Method encEncode = encCls.getMethod("encode", Object.class, dynamicOpsCls, Object.class);
            Object idCodec = getOrBuildIdentifierCodec(codecCls, dataResultCls);
            return invokeUnwrapped(encEncode, idCodec, location.get(), ops, prefix);
        } catch (RuntimeException | Error e) {
            throw e;
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    private static MethodHandle defineRefusingUnitLambda(
            String ownerInternal,
            ClassDesc ifaceDesc,
            String samName,
            MethodTypeDesc samType,
            String refuseOwner,
            String refuseName,
            String refuseDesc,
            String refuseSite) throws Throwable {
        return defineExactLambda(
                ownerInternal,
                ifaceDesc,
                samName,
                samType,
                new ClassDesc[0],
                new Class<?>[0],
                (selfDesc, mb) -> {
                    mb.ldc(refuseOwner);
                    mb.ldc(refuseName);
                    mb.ldc(refuseDesc);
                    mb.ldc(refuseSite);
                    mb.invokestatic(
                            DFU_CODECS_DESC,
                            "refuseCodecSite",
                            MethodTypeDesc.of(
                                    ConstantDescs.CD_Object,
                                    ConstantDescs.CD_String,
                                    ConstantDescs.CD_String,
                                    ConstantDescs.CD_String,
                                    ConstantDescs.CD_String));
                    mb.areturn();
                },
                true);
    }

    @SuppressWarnings("unchecked")
    private static Supplier<Object> getOrBuildDataComponentTypeLazySupplier() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentTypeLazySupplier == null) {
                MethodHandle ctor = defineExactLambda(
                        DATA_COMPONENT_TYPE,
                        SUP_DESC,
                        "get",
                        MethodTypeDesc.of(ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "getDataComponentTypeLazyCodec",
                                    MethodTypeDesc.of(ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
                st.dataComponentTypeLazySupplier = (Supplier<Object>) ctor.invoke();
            }
            return st.dataComponentTypeLazySupplier;
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> getOrBuildDataComponentTypeValueCodecFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentTypeValueCodecFn == null) {
                MethodHandle ctor = defineRefusingUnitLambda(
                        DATA_COMPONENT_TYPE,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        DATA_COMPONENT_TYPE,
                        "VALUE_MAP_CODEC",
                        "Lcom/mojang/serialization/Codec;",
                        "com/mojang/serialization/Decoder#decode");
                st.dataComponentTypeValueCodecFn = (Function<Object, Object>) ctor.invoke();
            }
            return st.dataComponentTypeValueCodecFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> getOrBuildDataComponentPredicateValueCodecFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentPredicateValueCodecFn == null) {
                MethodHandle ctor = defineRefusingUnitLambda(
                        DATA_COMPONENT_PREDICATE,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        DATA_COMPONENT_PREDICATE,
                        "CODEC",
                        "Lcom/mojang/serialization/Codec;",
                        "com/mojang/serialization/Decoder#decode");
                st.dataComponentPredicateValueCodecFn = (Function<Object, Object>) ctor.invoke();
            }
            return st.dataComponentPredicateValueCodecFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static BiFunction<Object, Object, Object> getOrBuildDataComponentMatchersCtorFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentMatchersCtorFn == null) {
                MethodHandle ctor = defineRefusingUnitLambda(
                        DATA_COMPONENT_MATCHERS,
                        BIFN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        DATA_COMPONENT_MATCHERS,
                        "CODEC",
                        "Lcom/mojang/serialization/MapCodec;",
                        "com/mojang/serialization/MapDecoder#decode");
                st.dataComponentMatchersCtorFn = (BiFunction<Object, Object, Object>) ctor.invoke();
            }
            return st.dataComponentMatchersCtorFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static BiFunction<Object, Object, Object> getOrBuildMinMaxBoundsCtorFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.minMaxBoundsCtorFn == null) {
                MethodHandle ctor = defineRefusingUnitLambda(
                        MIN_MAX_BOUNDS_BOUNDS,
                        BIFN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        MIN_MAX_BOUNDS_INTS,
                        "CODEC",
                        "Lcom/mojang/serialization/Codec;",
                        "com/mojang/serialization/Decoder#decode");
                st.minMaxBoundsCtorFn = (BiFunction<Object, Object, Object>) ctor.invoke();
            }
            return st.minMaxBoundsCtorFn;
        }
    }

    private static Object getOrBuildItemPredicateCtorFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.itemPredicateCtorFn == null) {
                MethodHandle ctor = defineRefusingUnitLambda(
                        ITEM_PREDICATE,
                        FN3_DESC,
                        "apply",
                        MethodTypeDesc.of(
                                ConstantDescs.CD_Object,
                                ConstantDescs.CD_Object,
                                ConstantDescs.CD_Object,
                                ConstantDescs.CD_Object),
                        ITEM_PREDICATE,
                        "CODEC",
                        "Lcom/mojang/serialization/Codec;",
                        "com/mojang/serialization/Decoder#decode");
                st.itemPredicateCtorFn = ctor.invoke();
            }
            return st.itemPredicateCtorFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static BiFunction<Object, Object, Object> getOrBuildCollectionCountsEntryCtorFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.collectionCountsEntryCtorFn == null) {
                MethodHandle ctor = defineRefusingUnitLambda(
                        COLLECTION_COUNTS_ENTRY,
                        BIFN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        COLLECTION_COUNTS_ENTRY,
                        "codec",
                        "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                        "com/mojang/serialization/Decoder#decode");
                st.collectionCountsEntryCtorFn = (BiFunction<Object, Object, Object>) ctor.invoke();
            }
            return st.collectionCountsEntryCtorFn;
        }
    }

    private static Object getOrBuildCollectionPredicateCtorFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.collectionPredicateCtorFn == null) {
                MethodHandle ctor = defineRefusingUnitLambda(
                        COLLECTION_PREDICATE,
                        FN3_DESC,
                        "apply",
                        MethodTypeDesc.of(
                                ConstantDescs.CD_Object,
                                ConstantDescs.CD_Object,
                                ConstantDescs.CD_Object,
                                ConstantDescs.CD_Object),
                        COLLECTION_PREDICATE,
                        "codec",
                        "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                        "com/mojang/serialization/Decoder#decode");
                st.collectionPredicateCtorFn = ctor.invoke();
            }
            return st.collectionPredicateCtorFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static BiFunction<Object, Object, Object> getOrBuildMobEffectInstanceCtorFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.mobEffectInstanceCtorFn == null) {
                MethodHandle ctor = defineRefusingUnitLambda(
                        MOB_EFFECT_INSTANCE,
                        BIFN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        MOB_EFFECT_INSTANCE,
                        "CODEC",
                        "Lcom/mojang/serialization/Codec;",
                        "com/mojang/serialization/Decoder#decode");
                st.mobEffectInstanceCtorFn = (BiFunction<Object, Object, Object>) ctor.invoke();
            }
            return st.mobEffectInstanceCtorFn;
        }
    }

    // ---- Session-cached codecs & exact-shape hidden lambda factories ----------------------

    private static Object getOrBuildNonNegativeIntCodec(Class<?> codecCls, Class<?> dataResultCls) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.nonNegativeIntCodec == null) {
                st.nonNegativeIntCodec = intRangeWithMessage(
                        codecCls, dataResultCls, 0, Integer.MAX_VALUE, getOrBuildNonNegativeIntMsgFn());
            }
            return st.nonNegativeIntCodec;
        }
    }

    // 26.3 ExtraCodecs.<clinit> 0..6 calls converter(JsonOps.INSTANCE).
    // Both original lambdas capture exactly one DynamicOps. Delegate the
    // entire conversion to DFU, including validation and custom ops.
    private static Object jsonConverter(Class<?> codec, ClassLoader parent) throws Throwable {
        SessionState state = session();
        synchronized (state) {
            if (state.jsonCodec != null) return state.jsonCodec;
            Object json = Class.forName("com.mojang.serialization.JsonOps", true, parent)
                    .getField("INSTANCE").get(null);
            Class<?> ops = Class.forName("com.mojang.serialization.DynamicOps", true, parent);
            ClassDesc dynamic = ClassDesc.of("com.mojang.serialization.Dynamic");
            ClassDesc object = ConstantDescs.CD_Object;
            MethodTypeDesc fn = MethodTypeDesc.of(object, object);
            MethodHandle decode = defineExactLambda(EXTRA_CODECS, FN_DESC, "apply", fn,
                    new ClassDesc[] {OPS_DESC}, new Class<?>[] {ops}, (self, mb) -> {
                        mb.aload(1).checkcast(dynamic);
                        mb.aload(0).getfield(self, "arg$1", OPS_DESC);
                        mb.invokevirtual(dynamic, "convert", MethodTypeDesc.of(dynamic, OPS_DESC));
                        mb.invokevirtual(dynamic, "getValue", MethodTypeDesc.of(object)).areturn();
                    }, true);
            MethodHandle encode = defineExactLambda(EXTRA_CODECS, FN_DESC, "apply", fn,
                    new ClassDesc[] {OPS_DESC}, new Class<?>[] {ops}, (self, mb) -> {
                        mb.new_(dynamic).dup();
                        mb.aload(0).getfield(self, "arg$1", OPS_DESC).aload(1);
                        mb.invokespecial(dynamic, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void, OPS_DESC, object));
                        mb.areturn();
                    }, true);
            state.jsonCodec = invokeUnwrapped(codec.getMethod("xmap", Function.class, Function.class),
                    codec.getField("PASSTHROUGH").get(null), decode.invoke(json), encode.invoke(json));
            return state.jsonCodec;
        }
    }

    // Level.<clinit> 0..6 and LootTable.<clinit> 6..12 use ResourceKey.codec. Its xmap
    // snapshots only Identifier.CODEC's text. Keep both callbacks private.
    static String resourceKeyText(boolean loot) throws Throwable {
        SessionState state = session();
        Object name = loot ? state.lootTableNameCodec : state.levelNameCodec;
        if (name == null) {
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> codec = Class.forName("com.mojang.serialization.Codec", false, parent);
            Class<?> result = Class.forName("com.mojang.serialization.DataResult", false, parent);
            Object identifier = getOrBuildIdentifierCodec(codec, result);
            Function<Object, Object> unused = raw -> {
                throw Bridge.countAndRefuse(loot ? "net/minecraft/world/level/storage/loot/LootTable"
                        : "net/minecraft/world/level/Level", loot ? "KEY_CODEC" : "RESOURCE_KEY_CODEC",
                        "Lcom/mojang/serialization/Codec;", "codec name conversion");
            };
            name = invokeUnwrapped(codec.getMethod("xmap", Function.class, Function.class),
                    identifier, unused, unused);
            if (loot) state.lootTableNameCodec = name;
            else state.levelNameCodec = name;
        }
        return name.toString();
    }

    // ItemStackTemplate and direct field reads must print the very same
    // lambda identities. Both use Item.CODEC and DataComponentPatch.CODEC.
    private static Object templateLeaf(Class<?> codec, Class<?> result, ClassLoader parent, boolean patch)
            throws Throwable {
        SessionState state = session();
        synchronized (state) {
            Object cached = patch ? state.patchNameCodec : state.itemNameCodec;
            if (cached != null) return cached;
            String desc = "Lcom/mojang/serialization/Codec;";
            Function<Object, Object> decode = raw -> {
                throw Bridge.countAndRefuse(ITEM_STACK_TEMPLATE, "CODEC", desc, "com/mojang/serialization/Decoder#decode");
            };
            if (!patch) {
                Object holders = buildRegistryByNameLazyCodec(codec, result, parent, ITEM_STACK_TEMPLATE, "CODEC", desc);
                if (holders == null) return null;
                state.itemNameCodec = invokeUnwrapped(codec.getMethod("validate", Function.class), holders, decode);
                return state.itemNameCodec;
            }
            Function<Object, Object> encode = raw -> {
                throw Bridge.countAndRefuse(ITEM_STACK_TEMPLATE, "CODEC", desc, "com/mojang/serialization/Encoder#encode");
            };
            state.patchNameCodec = componentPatchCodec(codec, decode, encode);
            return state.patchNameCodec;
        }
    }

    // 26.3 DataComponentPatch.<clinit> bci 13..39. The only identity in its name is the
    // session's value function, so each owner can refuse conversions as its own member.
    private static Object componentPatchCodec(Class<?> codec, Function<Object, Object> decode,
            Function<Object, Object> encode) throws Throwable {
        Object key = invokeUnwrapped(codec.getMethod("flatXmap", Function.class, Function.class),
                codec.getField("STRING").get(null), decode, encode);
        Object raw = invokeUnwrapped(codec.getMethod("dispatchedMap", codec, Function.class),
                null, key, getOrBuildDataComponentPatchFunction());
        return invokeUnwrapped(codec.getMethod("xmap", Function.class, Function.class), raw, decode, encode);
    }

    // Only .toString is exposed. In 10.0.21 dispatchMap wraps both
    // callbacks via Function.andThen. KeyDispatchCodec names those actual
    // wrappers, not their captures. flatXmap and xmap snapshot their names.
    // Never call a game conversion or replace the counted leaf.
    static String registryFieldText(String owner) throws Throwable {
        SessionState state = session();
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codec = Class.forName("com.mojang.serialization.Codec", false, parent);
        Class<?> result = Class.forName("com.mojang.serialization.DataResult", false, parent);
        if (!isRegistryByNameLazyAvailable(codec, parent)) return null;
        String desc = "Lcom/mojang/serialization/Codec;";
        Function<Object, Object> unused = value -> {
            throw Bridge.countAndRefuse(owner, "CODEC", desc, "codec name conversion");
        };
        switch (owner) {
            case "net/minecraft/core/UUIDUtil" -> {
                // UUIDUtil.<clinit> 0..18. Codec$2 keeps the same name
                // string for all reads, even through ListCodec.xmap.
                if (state.uuidNameCodec == null) {
                    state.uuidNameCodec = invokeUnwrapped(codec.getMethod("comapFlatMap", Function.class, Function.class),
                            codec.getField("INT_STREAM").get(null), unused, unused);
                }
                return state.uuidNameCodec.toString();
            }
            case "net/minecraft/util/ExtraCodecs" -> {
                // STRING_RGB_COLOR, 26.3 <clinit> bci 53..76, 221..235,
                // 289..315 and hexColor. The Codec$2 name is computed
                // eagerly. Its toString always returns that same String.
                if (state.rgbName == null) {
                    if (!Carriers.pinnedClass(Class.forName("com.mojang.serialization.codecs.EitherCodec",
                            false, parent), "2f3827571901f4a2e5535e9090c8610890764c800ebc3147bfcba60299668db3"))
                        return null;
                    Method read = codec.getMethod("comapFlatMap", Function.class, Function.class);
                    Object vector = vectorCodec(codec, unused);
                    Object color = invokeUnwrapped(codec.getMethod("withAlternative", codec, codec, Function.class),
                            null, codec.getField("INT").get(null), vector, unused);
                    Object hex = invokeUnwrapped(read, codec.getField("STRING").get(null), unused, unused);
                    Object mapped = invokeUnwrapped(codec.getMethod("xmap", Function.class, Function.class),
                            hex, unused, unused);
                    state.rgbName = invokeUnwrapped(codec.getMethod("withAlternative", codec, codec),
                            null, mapped, color).toString();
                }
                return state.rgbName;
            }
            case "net/minecraft/world/item/Item", DATA_COMPONENT_PATCH -> {
                Object leaf = templateLeaf(codec, result, parent, owner.equals(DATA_COMPONENT_PATCH));
                return leaf == null ? null : leaf.toString();
            }
            case "net/minecraft/world/level/block/state/BlockState" -> {
                if (state.blockStateNameCodec == null) {
                    // 26.3 StateHolder.codec uses dispatch("id", ...).
                    // BlockState.<clinit> calls byNameCodec twice, producing
                    // distinct lifecycle identities even for the same registry.
                    Object fullKey = buildRegistryByNameLazyCodec(codec, result, parent, owner, "CODEC", desc);
                    Method dispatch = codec.getMethod("dispatch", String.class, Function.class, Function.class);
                    Object full = invokeUnwrapped(dispatch, fullKey, "id", unused, unused);
                    Object stable = invokeUnwrapped(codec.getMethod("stable"), full);
                    Object simple = buildRegistryByNameLazyCodec(codec, result, parent, owner, "CODEC", desc);
                    Object either = invokeUnwrapped(codec.getMethod("either", codec, codec), null, simple, stable);
                    state.blockStateNameCodec = invokeUnwrapped(codec.getMethod("xmap", Function.class, Function.class),
                            either, unused, unused);
                }
                return state.blockStateNameCodec.toString();
            }
            case "net/minecraft/world/level/levelgen/structure/templatesystem/StructureProcessorType" -> {
                // 26.3 <clinit> bci 0..85. Keep the same wrapper for both
                // alternatives and across reads, just as LIST_OBJECT_CODEC does.
                if (state.processorNameCodec == null) {
                    Object type = buildRegistryByNameLazyCodec(codec, result, parent, owner, "LIST_CODEC", desc);
                    Object single = invokeUnwrapped(codec.getMethod("dispatch", String.class,
                            Function.class, Function.class), type, "processor_type", unused, unused);
                    Object list = invokeUnwrapped(codec.getMethod("listOf"), single);
                    Object mapped = invokeUnwrapped(codec.getMethod("xmap", Function.class, Function.class),
                            list, unused, unused);
                    Object field = invokeUnwrapped(codec.getMethod("fieldOf", String.class), mapped, "processors");
                    Class<?> map = Class.forName("com.mojang.serialization.MapCodec", false, parent);
                    Object required = invokeUnwrapped(map.getMethod("codec"), field);
                    state.processorNameCodec = invokeUnwrapped(codec.getMethod("withAlternative", codec, codec),
                            null, required, mapped);
                }
                return "RegistryFileCodec[ResourceKey[minecraft:root / minecraft:worldgen/processor_list] "
                        + state.processorNameCodec + "]";
            }
            case "net/minecraft/world/level/storage/loot/predicates/LootItemCondition" -> {
                if (state.conditionNameCodec == null) {
                    // 26.3 LootItemCondition.<clinit> 0..23, DIRECT_CODEC.
                    Object type = buildRegistryByNameLazyCodec(codec, result, parent, owner, "DIRECT_CODEC", desc);
                    state.conditionNameCodec = invokeUnwrapped(codec.getMethod("dispatch", Function.class, Function.class),
                            type, unused, unused);
                }
                return state.conditionNameCodec.toString();
            }
            case "net/minecraft/core/particles/ParticleTypes", CONSUME_EFFECT -> {
                // 26.3 ParticleTypes.<clinit> 1466..1489 and ConsumeEffect.<clinit> 0..23.
                Object named = state.dispatchNameCodecs.get(owner);
                if (named == null) {
                    Object type = buildRegistryByNameLazyCodec(codec, result, parent, owner, "CODEC", desc);
                    named = invokeUnwrapped(codec.getMethod("dispatch", Function.class, Function.class),
                            type, unused, unused);
                    state.dispatchNameCodecs.put(owner, named);
                }
                return named.toString();
            }
            default -> { return null; }
        }
    }

    private static final String INCLUSIVE_RANGE = "net/minecraft/util/InclusiveRange";

    /** Whether {@code element} is the parent DFU's own Codec.INT, DOUBLE or FLOAT object. Their
     * names are constants, and no mod code runs in them. */
    static boolean rangeElement(Object element) {
        if (element == null) return false;
        try {
            Class<?> codec = Class.forName("com.mojang.serialization.Codec", true, DfuCodecs.class.getClassLoader());
            return element == codec.getField("INT").get(null) || element == codec.getField("DOUBLE").get(null)
                    || element == codec.getField("FLOAT").get(null);
        } catch (ReflectiveOperationException | LinkageError unavailable) {
            return false;
        }
    }

    // 26.3 InclusiveRange.codec 0..23 and ExtraCodecs.intervalCodec 0..94. DFU formats this
    // private graph once, into the outer Codec$2's name String. No getter or conversion is part
    // of it. The record function is: UnitDecoder prints Pair::of, which lambda$intervalCodec$3
    // bci 35 links once for every range, so link the same reference with ExtraCodecs as caller.
    // A null element is the Codec.INT that InclusiveRange.<clinit> 0..3 passes.
    static String rangeText(Object element) throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codec = Class.forName("com.mojang.serialization.Codec", true, parent);
        Object leaf = element == null ? codec.getField("INT").get(null) : element;
        if (!rangeElement(leaf)) return null;
        SessionState state = session();
        synchronized (state.rangeNames) {
            String known = state.rangeNames.get(leaf);
            if (known != null) return known;
            if (!Carriers.isShim(Driver.classFor(INCLUSIVE_RANGE)) || !Carriers.isShim(Driver.classFor(EXTRA_CODECS))
                    || !Carriers.pinnedClass(Driver.classFor(INCLUSIVE_RANGE),
                            "91f3f2a5a692f6098be0985806bf599eb3bc5f72e339929d66286bd766cf0a96")
                    || !Carriers.pinnedClass(Driver.classFor(EXTRA_CODECS),
                            "0a539c7381fdf89200466117e5e908ae43b5b2272eed689e71f4f27e546c95fb")
                    || !pinnedRegistrationDefaults(codec) || !recordPairAvailable(parent)
                    || !Carriers.pinnedClass(Class.forName("com.mojang.serialization.codecs.EitherCodec", false, parent),
                            "2f3827571901f4a2e5535e9090c8610890764c800ebc3147bfcba60299668db3")) return null;
            Function<Object, Object> unused = value -> {
                throw Bridge.countAndRefuse(INCLUSIVE_RANGE, "codec",
                        "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;", "codec name conversion");
            };
            if (state.intervalPair == null) {
                Class<?> pair = Class.forName("com.mojang.datafixers.util.Pair", false, parent);
                MethodHandles.Lookup lookup = ownerLookup(EXTRA_CODECS);
                MethodType of = MethodType.methodType(pair, Object.class, Object.class);
                state.intervalPair = java.lang.invoke.LambdaMetafactory.metafactory(lookup, "apply",
                        MethodType.methodType(BiFunction.class),
                        MethodType.methodType(Object.class, Object.class, Object.class),
                        lookup.findStatic(pair, "of", of), of).getTarget().invoke();
            }
            Method read = codec.getMethod("comapFlatMap", Function.class, Function.class);
            Method field = codec.getMethod("fieldOf", String.class);
            Object list = invokeUnwrapped(read, invokeUnwrapped(codec.getMethod("list", codec), null, leaf),
                    unused, unused);
            Object record = invokeUnwrapped(read, recordPair(invokeUnwrapped(field, leaf, "min_inclusive"), unused,
                    invokeUnwrapped(field, leaf, "max_inclusive"), unused, state.intervalPair), unused, unused);
            Object both = invokeUnwrapped(codec.getMethod("withAlternative", codec, codec), null, list, record);
            Object either = invokeUnwrapped(codec.getMethod("either", codec, codec), null, leaf, both);
            String name = invokeUnwrapped(read, either, unused, unused).toString();
            state.rangeNames.put(leaf, name);
            return name;
        }
    }

    private static Object vectorCodec(Class<?> codec, Function<Object,Object> unused) throws Throwable {
        SessionState state = session();
        if (state.vectorCodec == null) {
            Object floats = invokeUnwrapped(codec.getMethod("listOf"), codec.getField("FLOAT").get(null));
            state.vectorCodec = invokeUnwrapped(codec.getMethod("comapFlatMap", Function.class, Function.class),
                    floats, unused, unused);
        }
        return state.vectorCodec;
    }

    // 26.3 CompoundTag.<clinit> bci 6..24 stores PASSTHROUGH.comapFlatMap(..). The DFU
    // Codec$2 it makes keeps one eager name String, which holds neither callback.
    static String compoundText() throws Throwable {
        SessionState state = session();
        if (state.compoundNameCodec == null) {
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> codec = Class.forName("com.mojang.serialization.Codec", false, parent);
            Function<Object, Object> unused = value -> {
                throw Bridge.countAndRefuse("net/minecraft/nbt/CompoundTag", "CODEC",
                        "Lcom/mojang/serialization/Codec;", "codec name conversion");
            };
            state.compoundNameCodec = invokeUnwrapped(
                    codec.getMethod("comapFlatMap", Function.class, Function.class),
                    codec.getField("PASSTHROUGH").get(null), unused, unused);
        }
        return state.compoundNameCodec.toString();
    }

    private static final String SPRITE_MATERIAL = "net/minecraft/client/resources/model/sprite/Material";

    // 26.3 Material.<clinit> bci 0..56: either(Identifier.CODEC.xmap(..), create(record)).xmap(..).
    // Only DFU formats this graph, once, into the outer Codec$2's name String. The getters are
    // not part of a decoder's name. The record constructor is: UnitDecoder prints its identity,
    // so link the same reference with Material as the caller, as soundRecordText does.
    static String materialText() throws Throwable {
        SessionState state = session();
        if (state.materialNameCodec == null) {
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            String pkg = "com.mojang.serialization.";
            Class<?> codec = Class.forName(pkg + "Codec", false, parent);
            Class<?> material = Driver.classFor(SPRITE_MATERIAL);
            Class<?> id = Driver.classFor(IDENTIFIER);
            if (!Carriers.isShim(material) || !Carriers.isShim(id)
                    || !Carriers.pinnedClass(material, "2c26dfe6aa7940fd51a6ac4029e36f41f6f0ced7d6a535715bd2921dacf0c205")
                    || !Carriers.pinnedClass(Class.forName(pkg + "codecs.EitherCodec", false, parent),
                            "2f3827571901f4a2e5535e9090c8610890764c800ebc3147bfcba60299668db3")
                    || !recordPairAvailable(parent)
                    || !isAvailable(IDENTIFIER, "CODEC")) return null;
            Function<Object, Object> unused = value -> {
                throw Bridge.countAndRefuse(SPRITE_MATERIAL, "CODEC",
                        "Lcom/mojang/serialization/Codec;", "codec name conversion");
            };
            MethodHandles.Lookup lookup = ownerLookup(SPRITE_MATERIAL);
            Object create = java.lang.invoke.LambdaMetafactory.metafactory(lookup, "apply",
                    MethodType.methodType(BiFunction.class),
                    MethodType.methodType(Object.class, Object.class, Object.class),
                    lookup.findConstructor(material, MethodType.methodType(void.class, id, boolean.class)),
                    MethodType.methodType(material, id, Boolean.class)).getTarget().invoke();
            Object identifier = getOrBuildIdentifierCodec(codec,
                    Class.forName(pkg + "DataResult", true, parent));
            Method xmap = codec.getMethod("xmap", Function.class, Function.class);
            Object simple = invokeUnwrapped(xmap, identifier, unused, unused);
            Object sprite = invokeUnwrapped(codec.getMethod("fieldOf", String.class), identifier, "sprite");
            Object translucent = invokeUnwrapped(
                    codec.getMethod("optionalFieldOf", String.class, Object.class),
                    codec.getField("BOOL").get(null), "force_translucent", Boolean.FALSE);
            Object full = recordPair(sprite, unused, translucent, unused, create);
            Object either = invokeUnwrapped(codec.getMethod("either", codec, codec), null, simple, full);
            state.materialNameCodec = invokeUnwrapped(xmap, either, unused, unused);
        }
        return state.materialNameCodec.toString();
    }

    static String vectorText() throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        Class<?> codec = Class.forName("com.mojang.serialization.Codec", false, parent);
        if (!isRegistryByNameLazyAvailable(codec, parent)) return null;
        return vectorCodec(codec, value -> {
            throw Bridge.countAndRefuse("net/minecraft/util/ExtraCodecs", "VECTOR3F",
                    "Lcom/mojang/serialization/Codec;", "vector codec conversion");
        }).toString();
    }

    private static final String GLOBAL_POS = "net/minecraft/core/GlobalPos";

    // GlobalPos.<clinit> builds its map once and stores MAP_CODEC.codec().
    // The ResourceKey leaf still refuses conversions. Do not materialize
    // a game position or evaluate its getters during registration.
    private static Object globalPosCodec(Class<?> codec, Class<?> result, boolean map) throws Throwable {
        SessionState state = session();
        synchronized (state) {
            if (state.globalPosCodec == null) {
                resourceKeyText(false);
                Object pos = buildBlockPosCodec(codec, result);
                state.globalPosCodec = recordConstructor(codec, GLOBAL_POS,
                        "dimension", Driver.classFor("net/minecraft/resources/ResourceKey"), state.levelNameCodec,
                        "pos", Driver.classFor(BLOCK_POS), pos);
            }
            Object wrapper = state.globalPosCodec;
            return map ? invokeUnwrapped(wrapper.getClass().getMethod("codec"), wrapper) : wrapper;
        }
    }

    private static final String FLUID_VARIANT = "net/fabricmc/fabric/api/transfer/v1/fluid/FluidVariant";
    private static final String VARIANT_CODECS = "net/fabricmc/fabric/impl/transfer/VariantCodecs";

    private static boolean isFluidVariantCodecAvailable(Class<?> codec, ClassLoader parent) throws Throwable {
        if (!isRegistryByNameLazyAvailable(codec, parent) || !isAvailable(IDENTIFIER, "CODEC")) return false;
        Class<?> variant = Driver.classFor(FLUID_VARIANT);
        Class<?> codecs = Driver.classFor(VARIANT_CODECS);
        Class<?> patch = Driver.classFor(DATA_COMPONENT_PATCH);
        codec.getMethod("fieldOf", String.class);
        codec.getMethod("optionalFieldOf", String.class, Object.class);
        codec.getMethod("flatXmap", Function.class, Function.class);
        codec.getMethod("dispatchedMap", codec, Function.class);
        codec.getMethod("xmap", Function.class, Function.class);
        return Carriers.isShim(variant) && Carriers.isShim(codecs) && Carriers.isShim(patch)
                && Carriers.pinnedClass(variant, "78f035b74a863281f3e6803f7330ef01afdd8fb9fa177ce7622aac508e848ddb")
                && Carriers.pinnedClass(codecs, "3c6ab51804c6f387cf72608ef3b3af763c0700da3a41f807f6491fa965260a55")
                && Carriers.pinnedClass(patch, "2888b8f4473bf6de63d59d8381531568f86beb9a20df12c1f764497b479225ff")
                && recordPairAvailable(parent);
    }

    // Fabric Transfer API 8.0.29: FluidVariant.<clinit> bci 0..3 copies VariantCodecs.FLUID_CODEC,
    // which VariantCodecs.<clinit> 57..65 stores once. It is a record of
    // FLUID.holderByNameCodec() as "fluid" and DataComponentPatch.CODEC as "components",
    // which may be absent. DFU itself reports an absent fluid. Every registry lookup, patch
    // conversion and getter is counted. The fluid is required and its lookup refuses, so no
    // decode gets as far as the constructor or uses the default value.
    private static Object fluidVariantCodec(Class<?> codec, Class<?> result, ClassLoader parent) throws Throwable {
        SessionState state = session();
        synchronized (state) {
            if (state.fluidVariantCodec == null) {
                String desc = "Lcom/mojang/serialization/Codec;";
                Function<Object, Object> decode = raw -> {
                    throw Bridge.countAndRefuse(FLUID_VARIANT, "CODEC", desc, "com/mojang/serialization/Decoder#decode");
                };
                Function<Object, Object> encode = raw -> {
                    throw Bridge.countAndRefuse(FLUID_VARIANT, "CODEC", desc, "com/mojang/serialization/Encoder#encode");
                };
                Object holders = buildRegistryByNameLazyCodec(codec, result, parent, FLUID_VARIANT, "CODEC", desc);
                if (holders == null) return null;
                Object fluid = invokeUnwrapped(codec.getMethod("fieldOf", String.class), holders, "fluid");
                Object components = invokeUnwrapped(codec.getMethod("optionalFieldOf", String.class, Object.class),
                        componentPatchCodec(codec, decode, encode), "components", new Object());
                // UnitDecoder prints this function, so its hidden class belongs to VariantCodecs.
                Object create = defineRefusingUnitLambda(VARIANT_CODECS, BIFN_DESC, "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        FLUID_VARIANT, "CODEC", desc, "com/mojang/serialization/Decoder#decode").invoke();
                state.fluidVariantCodec = recordPair(fluid, encode, components, encode, create);
            }
            return state.fluidVariantCodec;
        }
    }

    private static final String STRUCTURES = "net/minecraft/world/level/levelgen/structure/";
    private static final String SET = STRUCTURES + "StructureSet";
    private static final String ENTRY = SET + "$StructureSelectionEntry";

    // 26.3 StructureSet and StructureSelectionEntry use two-field records.
    // Keep both constructor call sites in their actual owners. DFU's UnitDecoder
    // includes the BiFunction object in the printed name of each record.
    static String structureSetText() throws Throwable {
        SessionState state = session();
        if (state.structureSetNameCodec != null) return state.structureSetNameCodec.toString();
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        String pkg = "com.mojang.serialization.";
        Class<?> codec = Class.forName(pkg + "Codec", false, parent);
        Class<?> result = Class.forName(pkg + "DataResult", false, parent);
        Class<?> outer = Driver.classFor(SET);
        Class<?> inner = Driver.classFor(ENTRY);
        Class<?> structure = Driver.classFor(STRUCTURES + "Structure");
        Class<?> placement = Driver.classFor(STRUCTURES + "placement/StructurePlacement");
        Class<?> holder = Driver.classFor("net/minecraft/core/Holder");
        if (!Carriers.isShim(outer) || !Carriers.isShim(inner) || !Carriers.isShim(structure)
                || !Carriers.isShim(placement) || !Carriers.isShim(holder)
                || !Carriers.pinnedClass(outer, "2b0a07e0840bcd49dc2fd0323c29dd96883df4df4649c182704e30b3f1e8c0b1")
                || !Carriers.pinnedClass(inner, "8b0821f26199cd152ac6a49a34eaf9ca417495e0a1cccb398b349fb85baedbd8")
                || !Carriers.pinnedClass(structure, "02c1319e1a8c770cfc85ed69bcd0c631456598d330040d32fafa492e7afb4c71")
                || !Carriers.pinnedClass(placement, "0d316fa79f1dbc751a4aff4f6d36df8044b1fc7770599795c2175b2a397402e9")
                || !isRegistryByNameLazyAvailable(codec, parent) || !recordPairAvailable(parent)
                || !isAvailable("net/minecraft/util/ExtraCodecs", "POSITIVE_INT")) return null;
        String desc = "Lcom/mojang/serialization/Codec;";
        Function<Object,Object> unused = x -> {
            throw Bridge.countAndRefuse(SET, "DIRECT_CODEC", desc, "structure codec conversion");
        };
        Method dispatch = codec.getMethod("dispatch", Function.class, Function.class);
        Object type = buildRegistryByNameLazyCodec(codec, result, parent, STRUCTURES + "Structure", "DIRECT_CODEC", desc);
        Object direct = invokeUnwrapped(dispatch, type, unused, unused);
        // Only the formatting graph sees this name. No encode or decode
        // operation can reach these private codecs.
        String file = "RegistryFileCodec[ResourceKey[minecraft:root / minecraft:worldgen/structure] " + direct + "]";
        Object reference = invokeUnwrapped(codec.getMethod("of", Class.forName(pkg + "Encoder", false, parent),
                Class.forName(pkg + "Decoder", false, parent), String.class), null, direct, direct, file);
        Object weight = intRangeWithMessage(codec, result, 1, Integer.MAX_VALUE, getOrBuildPositiveIntMsgFn());
        Object entry = recordConstructor(codec, ENTRY, "structure", holder, reference, "weight", int.class, weight);
        Object list = invokeUnwrapped(codec.getMethod("listOf"), entry);
        Object placements = buildRegistryByNameLazyCodec(codec, result, parent,
                STRUCTURES + "placement/StructurePlacement", "CODEC", desc);
        Object placementCodec = invokeUnwrapped(dispatch, placements, unused, unused);
        state.structureSetNameCodec = recordConstructor(codec, SET, "structures", java.util.List.class,
                list, "placement", placement, placementCodec);
        return state.structureSetNameCodec.toString();
    }

    private static Object recordConstructor(Class<?> codec, String owner, String a, Class<?> left, Object first,
                                             String b, Class<?> right, Object second) throws Throwable {
        MethodHandles.Lookup lookup = ownerLookup(owner);
        Class<?> record = lookup.lookupClass();
        MethodType unary = MethodType.methodType(Object.class, Object.class);
        Class<?> boxed = right == int.class ? Integer.class : right;
        Object getA = java.lang.invoke.LambdaMetafactory.metafactory(lookup, "apply",
                MethodType.methodType(Function.class), unary,
                lookup.findVirtual(record, a, MethodType.methodType(left)),
                MethodType.methodType(left, record)).getTarget().invoke();
        Object getB = java.lang.invoke.LambdaMetafactory.metafactory(lookup, "apply",
                MethodType.methodType(Function.class), unary,
                lookup.findVirtual(record, b, MethodType.methodType(right)),
                MethodType.methodType(boxed, record)).getTarget().invoke();
        Object create = java.lang.invoke.LambdaMetafactory.metafactory(lookup, "apply",
                MethodType.methodType(BiFunction.class), MethodType.methodType(Object.class, Object.class, Object.class),
                lookup.findConstructor(record, MethodType.methodType(void.class, left, right)),
                MethodType.methodType(record, left, boxed)).getTarget().invoke();
        Method field = codec.getMethod("fieldOf", String.class);
        return recordPair(field.invoke(first, a), getA, field.invoke(second, b), getB, create);
    }

    private static boolean recordPairAvailable(ClassLoader parent) throws Throwable {
        String pkg = "com.mojang.serialization.";
        Class<?> record = Class.forName(pkg + "codecs.RecordCodecBuilder", false, parent);
        Class<?> inst = Class.forName(pkg + "codecs.RecordCodecBuilder$Instance", false, parent);
        Class<?> p2 = Class.forName("com.mojang.datafixers.Products$P2", false, parent);
        return Carriers.pinnedClass(record, "2e9444a76586d507872d354f6e00f6c4bde6d897ca4e8d5d2cd73928d9978ed8")
                && Carriers.pinnedClass(inst, "694823519364866636d3bc6f1a34fe900433eebb7f0e173a16588abdcdf390a0")
                && Carriers.pinnedClass(p2, "67b6e91c804227e0da48bad761f2ada8284d48a96d4ce59e15810019ab081b15")
                && Carriers.pinnedClass(Class.forName(pkg + "codecs.RecordCodecBuilder$2", false, parent),
                        "3be88fe2a606851a8dc6524755346dbee183be172d014c31fae07cce8397d565")
                && Carriers.pinnedClass(Class.forName(pkg + "MapCodec$MapCodecCodec", false, parent),
                        "3f318987c98601f968c275a694dcb642312a5ba36a412fa840ea022fc8b35bab");
    }

    private static Object recordPair(Object first, Object getA, Object second, Object getB, Object create)
        throws Throwable {
        ClassLoader parent = DfuCodecs.class.getClassLoader();
        String pkg = "com.mojang.serialization.";
        Class<?> record = Class.forName(pkg + "codecs.RecordCodecBuilder", false, parent);
        Class<?> inst = Class.forName(pkg + "codecs.RecordCodecBuilder$Instance", false, parent);
        Class<?> p2 = Class.forName("com.mojang.datafixers.Products$P2", false, parent);
        Class<?> app = Class.forName("com.mojang.datafixers.kinds.App", false, parent);
        Class<?> applicative = Class.forName("com.mojang.datafixers.kinds.Applicative", false, parent);
        Method getter = Class.forName(pkg + "MapCodec", false, parent).getMethod("forGetter", Function.class);
        Object instance = record.getMethod("instance").invoke(null);
        Object pair = inst.getMethod("group", app, app).invoke(instance,
                getter.invoke(first, getA), getter.invoke(second, getB));
        Object result = p2.getMethod("apply", applicative, BiFunction.class).invoke(pair, instance, create);
        Object map = record.getMethod("build", app).invoke(null, result);
        return Class.forName(pkg + "MapCodec", false, parent).getMethod("codec").invoke(map);
    }

    // SoundEvent.<clinit> constructs this record once. Only its name is
    // exposed. The original leaf still owns all counts and all conversions.
    static String soundRecordText() throws Throwable {
        SessionState state = session();
        if (state.soundNameCodec == null) {
            String owner = "net/minecraft/sounds/SoundEvent";
            Class<?> event = Driver.classFor(owner);
            Class<?> id = Driver.classFor(IDENTIFIER);
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            String pkg = "com.mojang.serialization.";
            Class<?> codec = Class.forName(pkg + "Codec", false, parent);
            if (!Carriers.isShim(event) || !Carriers.isShim(id)
                    || !Carriers.pinnedClass(event, "908d62f2e78a07c8b5bd47dea2ca6f94cf7c156950954f3c8e54d2895e1d4485")
                    || !recordPairAvailable(parent)
                    || !isAvailable(IDENTIFIER, "CODEC")) return null;
            // Re-link the three original direct references with the game owner as
            // caller. UnitDecoder prints the BiFunction's actual hidden identity.
            MethodHandles.Lookup lookup = ownerLookup(owner);
            MethodType unary = MethodType.methodType(Object.class, Object.class);
            MethodType binary = MethodType.methodType(Object.class, Object.class, Object.class);
            Class<?> opt = java.util.Optional.class;
            Object location = java.lang.invoke.LambdaMetafactory.metafactory(lookup, "apply",
                    MethodType.methodType(Function.class), unary,
                    lookup.findVirtual(event, "location", MethodType.methodType(id)),
                    MethodType.methodType(id, event)).getTarget().invoke();
            Object range = java.lang.invoke.LambdaMetafactory.metafactory(lookup, "apply",
                    MethodType.methodType(Function.class), unary,
                    lookup.findVirtual(event, "fixedRange", MethodType.methodType(opt)),
                    MethodType.methodType(opt, event)).getTarget().invoke();
            MethodType factory = MethodType.methodType(event, id, opt);
            Object create = java.lang.invoke.LambdaMetafactory.metafactory(lookup, "apply",
                    MethodType.methodType(BiFunction.class), binary,
                    lookup.findStatic(event, "create", factory), factory).getTarget().invoke();
            Object identifier = getOrBuildIdentifierCodec(codec, Class.forName(pkg + "DataResult", true, parent));
            Object soundId = codec.getMethod("fieldOf", String.class).invoke(identifier, "sound_id");
            Object optional = codec.getMethod("lenientOptionalFieldOf", String.class)
                    .invoke(codec.getField("FLOAT").get(null), "range");
            state.soundNameCodec = recordPair(soundId, location, optional, range, create);
        }
        return state.soundNameCodec.toString();
    }

    static String optionalStackText() throws Throwable {
        SessionState state = session();
        if (state.optionalStackName == null) {
            String name = Placeholders.optionalMapIdentity();
            if (name == null) return null;
            // Codec.xmap bci 14..23 stores the result of this exact concat
            // in Codec$2. Subsequent toString calls return that very String.
            state.optionalStackName = name + "[xmapped]";
        }
        return state.optionalStackName;
    }

    private static Object getOrBuildIdentifierCodec(Class<?> codecCls, Class<?> dataResultCls) throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.identifierCodec == null) {
                st.identifierCodec = buildIdentifierCodec(codecCls, dataResultCls);
            }
            return st.identifierCodec;
        }
    }

    private static Object getOrBuildVec3iCodec(Class<?> codecCls, Class<?> dataResultCls) throws Throwable {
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

    @SuppressWarnings("unchecked")
    private static BiFunction<Object, Object, Object> getOrBuildWeightedMaker() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.weightedMaker == null) {
                ClassDesc weightedDesc = ClassDesc.ofInternalName(WEIGHTED);
                MethodHandle ctor = defineExactLambda(
                        WEIGHTED,
                        BIFN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.new_(weightedDesc);
                            mb.dup();
                            mb.aload(1);
                            mb.aload(2);
                            mb.checkcast(ConstantDescs.CD_Integer);
                            mb.invokevirtual(
                                    ConstantDescs.CD_Integer, "intValue", MethodTypeDesc.of(ConstantDescs.CD_int));
                            mb.invokespecial(
                                    weightedDesc,
                                    "<init>",
                                    MethodTypeDesc.of(
                                            ConstantDescs.CD_void, ConstantDescs.CD_Object, ConstantDescs.CD_int));
                            mb.areturn();
                        },
                        true);
                st.weightedMaker = (BiFunction<Object, Object, Object>) ctor.invoke();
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
            String owner, String name, String desc, Object registry) throws Throwable {
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.registryLifecycleFnCtor == null) {
                Class<?> regCls = Driver.classFor(REGISTRY);
                ClassDesc regDesc = ClassDesc.ofInternalName(REGISTRY);
                st.registryLifecycleFnCtor = defineExactLambda(
                        REGISTRY,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[] {regDesc},
                        new Class<?>[] {regCls},
                        (selfDesc, mb) -> {
                            mb.aload(0);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "refuseRegistryLifecycle",
                                    MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
            }
            ctor = st.registryLifecycleFnCtor;
        }
        Function<Object, Object> fn = (Function<Object, Object>) ctor.invoke(registry);
        synchronized (st) {
            st.registryRefusalTags.put(fn, new String[] {owner, name, desc});
        }
        return fn;
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> getOrBuildDataComponentPatchFunction() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.dataComponentPatchFn == null) {
                MethodHandle ctor = defineExactLambda(
                        DATA_COMPONENT_PATCH,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "refuseDataComponentPatchValueCodec",
                                    MethodTypeDesc.of(ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
                st.dataComponentPatchFn = (Function<Object, Object>) ctor.invoke();
            }
            return st.dataComponentPatchFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> getOrBuildCommonInfoCtorFunction() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.commonInfoCtorFn == null) {
                ClassDesc ciDesc = ClassDesc.ofInternalName(COMMON_INFO);
                MethodHandle ctor = defineExactLambda(
                        COMMON_INFO,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.new_(ciDesc);
                            mb.dup();
                            mb.aload(1);
                            mb.checkcast(ConstantDescs.CD_Boolean);
                            mb.invokevirtual(
                                    ConstantDescs.CD_Boolean,
                                    "booleanValue",
                                    MethodTypeDesc.of(ConstantDescs.CD_boolean));
                            mb.invokespecial(
                                    ciDesc, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_boolean));
                            mb.areturn();
                        },
                        true);
                st.commonInfoCtorFn = (Function<Object, Object>) ctor.invoke();
            }
            return st.commonInfoCtorFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<Object> getOrBuildEnvAttrMapSupplier() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.envAttrMapSupplier == null) {
                MethodHandle ctor = defineExactLambda(
                        ENV_ATTR_MAP,
                        SUP_DESC,
                        "get",
                        MethodTypeDesc.of(ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "getEnvAttrMapPositionalLazyCodec",
                                    MethodTypeDesc.of(ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
                st.envAttrMapSupplier = (Supplier<Object>) ctor.invoke();
            }
            return st.envAttrMapSupplier;
        }
    }

    private static Object getOrBuildItemStackTemplateFunction3() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.itemStackTemplateFn3 == null) {
                MethodHandle ctor = defineExactLambda(
                        ITEM_STACK_TEMPLATE,
                        FN3_DESC,
                        "apply",
                        MethodTypeDesc.of(
                                ConstantDescs.CD_Object,
                                ConstantDescs.CD_Object,
                                ConstantDescs.CD_Object,
                                ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "refuseItemStackTemplateCtor",
                                    MethodTypeDesc.of(ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
                st.itemStackTemplateFn3 = ctor.invoke();
            }
            return st.itemStackTemplateFn3;
        }
    }

    private static Object getOrBuildSinglePoolElementEncoder() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.singlePoolElementEncoder == null) {
                MethodHandle ctor = defineExactLambda(
                        SINGLE_POOL_ELEMENT,
                        ENC_DESC,
                        "encode",
                        MethodTypeDesc.of(DR_DESC, ConstantDescs.CD_Object, OPS_DESC, ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.aload(1);
                            mb.checkcast(EITHER_DESC);
                            mb.aload(2);
                            mb.aload(3);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "encodeSinglePoolElementTemplate",
                                    MethodTypeDesc.of(
                                            ConstantDescs.CD_Object,
                                            ConstantDescs.CD_Object,
                                            ConstantDescs.CD_Object,
                                            ConstantDescs.CD_Object));
                            mb.checkcast(DR_DESC);
                            mb.areturn();
                        },
                        true);
                st.singlePoolElementEncoder = ctor.invoke();
            }
            return st.singlePoolElementEncoder;
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> getOrBuildIdentifierToStringFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.identifierToStringFn == null) {
                ClassDesc idDesc = ClassDesc.ofInternalName(IDENTIFIER);
                MethodHandle ctor = defineExactLambda(
                        IDENTIFIER,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.aload(1);
                            mb.checkcast(idDesc);
                            mb.invokevirtual(idDesc, "toString", MethodTypeDesc.of(ConstantDescs.CD_String));
                            mb.areturn();
                        },
                        true);
                st.identifierToStringFn = (Function<Object, Object>) ctor.invoke();
            }
            return st.identifierToStringFn;
        }
    }

    // ---- B2: Exact-shape owner-named DFU error Supplier<String> factories -----------------

    @SuppressWarnings("unchecked")
    private static Supplier<String> getOrBuildSinglePoolElementRuntimeErr() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.singlePoolElementRuntimeErr == null) {
                MethodHandle ctor = defineExactLambda(
                        SINGLE_POOL_ELEMENT,
                        SUP_DESC,
                        "get",
                        MethodTypeDesc.of(ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.ldc("Can not serialize a runtime pool element");
                            mb.areturn();
                        },
                        true);
                st.singlePoolElementRuntimeErr = (Supplier<String>) ctor.invoke();
            }
            return st.singlePoolElementRuntimeErr;
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> getOrBuildNonEmptyListErr() {
        try {
            SessionState st = session();
            synchronized (st) {
                if (st.nonEmptyListErr == null) {
                    MethodHandle ctor = defineExactLambda(
                            EXTRA_CODECS,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[0],
                            new Class<?>[0],
                            (selfDesc, mb) -> {
                                mb.ldc("List must have contents");
                                mb.areturn();
                            },
                            true);
                    st.nonEmptyListErr = (Supplier<String>) ctor.invoke();
                }
                return st.nonEmptyListErr;
            }
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newIdResolverFromIdErr(Object id) {
        try {
            MethodHandle ctor;
            SessionState st = session();
            synchronized (st) {
                if (st.idResolverFromIdErrCtor == null) {
                    st.idResolverFromIdErrCtor = defineExactLambda(
                            EXTRA_CODECS,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {ConstantDescs.CD_Object},
                            new Class<?>[] {Object.class},
                            (selfDesc, mb) -> {
                                mb.ldc("Unknown element id: ");
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_Object);
                                mb.invokestatic(
                                        DFU_CODECS_DESC,
                                        "concatPrefix",
                                        MethodTypeDesc.of(
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_Object));
                                mb.areturn();
                            },
                            true);
                }
                ctor = st.idResolverFromIdErrCtor;
            }
            return (Supplier<String>) ctor.invoke(id);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newIdResolverToIdErr(Object element) {
        try {
            MethodHandle ctor;
            SessionState st = session();
            synchronized (st) {
                if (st.idResolverToIdErrCtor == null) {
                    st.idResolverToIdErrCtor = defineExactLambda(
                            EXTRA_CODECS,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {ConstantDescs.CD_Object},
                            new Class<?>[] {Object.class},
                            (selfDesc, mb) -> {
                                mb.ldc("Element with unknown id: ");
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_Object);
                                mb.invokestatic(
                                        DFU_CODECS_DESC,
                                        "concatPrefix",
                                        MethodTypeDesc.of(
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_Object));
                                mb.areturn();
                            },
                            true);
                }
                ctor = st.idResolverToIdErrCtor;
            }
            return (Supplier<String>) ctor.invoke(element);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newIdResolverIntFromErr(Integer id) {
        try {
            MethodHandle ctor;
            SessionState st = session();
            synchronized (st) {
                if (st.idResolverIntFromErrCtor == null) {
                    st.idResolverIntFromErrCtor = defineExactLambda(
                            EXTRA_CODECS,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {ConstantDescs.CD_Integer},
                            new Class<?>[] {Integer.class},
                            (selfDesc, mb) -> {
                                mb.ldc("Unknown element id: ");
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_Integer);
                                mb.invokestatic(
                                        DFU_CODECS_DESC,
                                        "concatPrefix",
                                        MethodTypeDesc.of(
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_Object));
                                mb.areturn();
                            },
                            true);
                }
                ctor = st.idResolverIntFromErrCtor;
            }
            return (Supplier<String>) ctor.invoke(id);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newIdResolverIntToErr(Object element) {
        try {
            MethodHandle ctor;
            SessionState st = session();
            synchronized (st) {
                if (st.idResolverIntToErrCtor == null) {
                    st.idResolverIntToErrCtor = defineExactLambda(
                            EXTRA_CODECS,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {ConstantDescs.CD_Object},
                            new Class<?>[] {Object.class},
                            (selfDesc, mb) -> {
                                mb.ldc("Element with unknown id: ");
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_Object);
                                mb.invokestatic(
                                        DFU_CODECS_DESC,
                                        "concatPrefix",
                                        MethodTypeDesc.of(
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_Object));
                                mb.areturn();
                            },
                            true);
                }
                ctor = st.idResolverIntToErrCtor;
            }
            return (Supplier<String>) ctor.invoke(element);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> getOrBuildPositiveIntMsgFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.positiveIntMsgFn == null) {
                MethodHandle ctor = defineExactLambda(
                        EXTRA_CODECS,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.ldc("Value must be positive: ");
                            mb.aload(1);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "concatPrefix",
                                    MethodTypeDesc.of(
                                            ConstantDescs.CD_String, ConstantDescs.CD_String, ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
                st.positiveIntMsgFn = (Function<Object, Object>) ctor.invoke();
            }
            return st.positiveIntMsgFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> getOrBuildNonNegativeIntMsgFn() throws Throwable {
        SessionState st = session();
        synchronized (st) {
            if (st.nonNegativeIntMsgFn == null) {
                MethodHandle ctor = defineExactLambda(
                        EXTRA_CODECS,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[0],
                        new Class<?>[0],
                        (selfDesc, mb) -> {
                            mb.ldc("Value must be non-negative: ");
                            mb.aload(1);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "concatPrefix",
                                    MethodTypeDesc.of(
                                            ConstantDescs.CD_String, ConstantDescs.CD_String, ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
                st.nonNegativeIntMsgFn = (Function<Object, Object>) ctor.invoke();
            }
            return st.nonNegativeIntMsgFn;
        }
    }

    @SuppressWarnings("unchecked")
    private static Function<Object, Object> newIntRangeMsgFn(int minInclusive, int maxInclusive) throws Throwable {
        MethodHandle ctor;
        SessionState st = session();
        synchronized (st) {
            if (st.extraCodecsIntRangeMsgFnCtor == null) {
                st.extraCodecsIntRangeMsgFnCtor = defineExactLambda(
                        EXTRA_CODECS,
                        FN_DESC,
                        "apply",
                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object),
                        new ClassDesc[] {ConstantDescs.CD_int, ConstantDescs.CD_int},
                        new Class<?>[] {int.class, int.class},
                        (selfDesc, mb) -> {
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_int);
                            mb.aload(0);
                            mb.getfield(selfDesc, "arg$2", ConstantDescs.CD_int);
                            mb.aload(1);
                            mb.invokestatic(
                                    DFU_CODECS_DESC,
                                    "formatIntRangeErr",
                                    MethodTypeDesc.of(
                                            ConstantDescs.CD_String,
                                            ConstantDescs.CD_int,
                                            ConstantDescs.CD_int,
                                            ConstantDescs.CD_Object));
                            mb.areturn();
                        },
                        true);
            }
            ctor = st.extraCodecsIntRangeMsgFnCtor;
        }
        return (Function<Object, Object>) ctor.invoke(minInclusive, maxInclusive);
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newExtraCodecsIntRangeErr(Function<Object, Object> msgFn, Integer v) {
        try {
            MethodHandle ctor;
            SessionState st = session();
            synchronized (st) {
                if (st.extraCodecsIntRangeErrCtor == null) {
                    st.extraCodecsIntRangeErrCtor = defineExactLambda(
                            EXTRA_CODECS,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {FN_DESC, ConstantDescs.CD_Integer},
                            new Class<?>[] {Function.class, Integer.class},
                            (selfDesc, mb) -> {
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", FN_DESC);
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$2", ConstantDescs.CD_Integer);
                                mb.invokeinterface(
                                        FN_DESC,
                                        "apply",
                                        MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object));
                                mb.checkcast(ConstantDescs.CD_String);
                                mb.areturn();
                            },
                            true);
                }
                ctor = st.extraCodecsIntRangeErrCtor;
            }
            return (Supplier<String>) ctor.invoke(msgFn, v);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newIntProviderTooLowErr(int minInclusive, Object provider) {
        try {
            MethodHandle ctor;
            SessionState st = session();
            synchronized (st) {
                if (st.intProvidersTooLowErrCtor == null) {
                    Class<?> ipCls = Driver.classFor(INT_PROVIDER);
                    ClassDesc ipDesc = ClassDesc.ofInternalName(INT_PROVIDER);
                    st.intProvidersTooLowErrCtor = defineExactLambda(
                            INT_PROVIDERS,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {ConstantDescs.CD_int, ipDesc},
                            new Class<?>[] {int.class, ipCls},
                            (selfDesc, mb) -> {
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_int);
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$2", ipDesc);
                                mb.invokestatic(
                                        DFU_CODECS_DESC,
                                        "formatIntProviderTooLow",
                                        MethodTypeDesc.of(
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_int,
                                                ConstantDescs.CD_Object));
                                mb.areturn();
                            },
                            true);
                }
                ctor = st.intProvidersTooLowErrCtor;
            }
            return (Supplier<String>) ctor.invoke(minInclusive, provider);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newIntProviderTooHighErr(int maxInclusive, Object provider) {
        try {
            MethodHandle ctor;
            SessionState st = session();
            synchronized (st) {
                if (st.intProvidersTooHighErrCtor == null) {
                    Class<?> ipCls = Driver.classFor(INT_PROVIDER);
                    ClassDesc ipDesc = ClassDesc.ofInternalName(INT_PROVIDER);
                    st.intProvidersTooHighErrCtor = defineExactLambda(
                            INT_PROVIDERS,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {ConstantDescs.CD_int, ipDesc},
                            new Class<?>[] {int.class, ipCls},
                            (selfDesc, mb) -> {
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_int);
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$2", ipDesc);
                                mb.invokestatic(
                                        DFU_CODECS_DESC,
                                        "formatIntProviderTooHigh",
                                        MethodTypeDesc.of(
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_int,
                                                ConstantDescs.CD_Object));
                                mb.areturn();
                            },
                            true);
                }
                ctor = st.intProvidersTooHighErrCtor;
            }
            return (Supplier<String>) ctor.invoke(maxInclusive, provider);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newVec3iOffsetErr(int maxOffset, Object vec) {
        try {
            MethodHandle ctor;
            SessionState st = session();
            synchronized (st) {
                if (st.vec3iOffsetErrCtor == null) {
                    Class<?> vecCls = Driver.classFor(VEC3I);
                    ClassDesc vecDesc = ClassDesc.ofInternalName(VEC3I);
                    st.vec3iOffsetErrCtor = defineExactLambda(
                            VEC3I,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {ConstantDescs.CD_int, vecDesc},
                            new Class<?>[] {int.class, vecCls},
                            (selfDesc, mb) -> {
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_int);
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$2", vecDesc);
                                mb.invokestatic(
                                        DFU_CODECS_DESC,
                                        "formatVec3iOutOfRange",
                                        MethodTypeDesc.of(
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_int,
                                                ConstantDescs.CD_Object));
                                mb.areturn();
                            },
                            true);
                }
                ctor = st.vec3iOffsetErrCtor;
            }
            return (Supplier<String>) ctor.invoke(maxOffset, vec);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newUtilFixedSizeErr(int size) {
        try {
            MethodHandle ctor;
            SessionState st = session();
            synchronized (st) {
                if (st.utilFixedSizeErrCtor == null) {
                    st.utilFixedSizeErrCtor = defineExactLambda(
                            UTIL,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {ConstantDescs.CD_int},
                            new Class<?>[] {int.class},
                            (selfDesc, mb) -> {
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_int);
                                mb.invokestatic(
                                        DFU_CODECS_DESC,
                                        "formatFixedSizeErr",
                                        MethodTypeDesc.of(ConstantDescs.CD_String, ConstantDescs.CD_int));
                                mb.areturn();
                            },
                            true);
                }
                ctor = st.utilFixedSizeErrCtor;
            }
            return (Supplier<String>) ctor.invoke(size);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
    }

    @SuppressWarnings("unchecked")
    private static Supplier<String> newIdentifierReadErr(String input, String rawErr) {
        try {
            SessionState st = session();
            String expectedEscaped = escapeJava(rawErr);
            Class<?> idExCls = Driver.classFor(IDENTIFIER_EXCEPTION);
            Object ex = null;
            if (idExCls != null) {
                try {
                    Constructor<?> idExCtor = idExCls.getConstructor(String.class);
                    // Both real MC 26.3 and fdcd7c055 ShimGen-generated shims replay
                    // `super(StringEscapeUtils.escapeJava(msg))` and route `<init>` as an exact
                    // no-op, so constructing `IdentifierException(rawErr)` produces the exact
                    // MC 26.3 exception with zero counts and no double-escaping.
                    Object candidate = idExCtor.newInstance(rawErr);
                    if (candidate instanceof Throwable t && expectedEscaped.equals(t.getMessage())) {
                        ex = candidate;
                    }
                } catch (NoSuchMethodException | InvocationTargetException ignored) {
                    ex = null;
                }
            }
            if (ex != null) {
                MethodHandle ctor;
                synchronized (st) {
                    if (st.identifierReadErrExactCtor == null) {
                        ClassDesc idExDesc = ClassDesc.ofInternalName(IDENTIFIER_EXCEPTION);
                        st.identifierReadErrExactCtor = defineExactLambda(
                                IDENTIFIER,
                                SUP_DESC,
                                "get",
                                MethodTypeDesc.of(ConstantDescs.CD_Object),
                                new ClassDesc[] {ConstantDescs.CD_String, idExDesc},
                                new Class<?>[] {String.class, idExCls},
                                (selfDesc, mb) -> {
                                    mb.aload(0);
                                    mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_String);
                                    mb.aload(0);
                                    mb.getfield(selfDesc, "arg$2", idExDesc);
                                    mb.invokestatic(
                                            DFU_CODECS_DESC,
                                            "formatIdentifierErr",
                                            MethodTypeDesc.of(
                                                    ConstantDescs.CD_String, ConstantDescs.CD_String, THROWABLE_DESC));
                                    mb.areturn();
                                },
                                true);
                    }
                    ctor = st.identifierReadErrExactCtor;
                }
                return (Supplier<String>) ctor.invoke(input, ex);
            }
            // Review r5 (item 3): the fallback can't hold the exact IdentifierException real MC
            // captures, so making one counts, every time, at the constructor real MC would have
            // run. The shape is then unverified, and Boundary's walk over Class metadata and
            // library reflection readers on it stays only as defence in depth: it has routes it
            // can't see (a static field, a mod ParameterizedType, a registered serializer...).
            decaf.rt.sandbox.Boundary.countTrusted(IDENTIFIER_EXCEPTION, "<init>", "(Ljava/lang/String;)V");
            MethodHandle ctor;
            synchronized (st) {
                if (st.identifierReadErrFallbackCtor == null) {
                    // When IdentifierException is absent (e.g. stripped test surface), keep the
                    // exact Identifier$$Lambda owner name (no decaf. leak) and mark
                    // verifiedShape=false so Boundary's B1 walk also counts the Class metadata
                    // reads and parent-library reflection readers it can see on it.
                    st.identifierReadErrFallbackCtor = defineExactLambda(
                            IDENTIFIER,
                            SUP_DESC,
                            "get",
                            MethodTypeDesc.of(ConstantDescs.CD_Object),
                            new ClassDesc[] {ConstantDescs.CD_String, ConstantDescs.CD_String},
                            new Class<?>[] {String.class, String.class},
                            (selfDesc, mb) -> {
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$1", ConstantDescs.CD_String);
                                mb.aload(0);
                                mb.getfield(selfDesc, "arg$2", ConstantDescs.CD_String);
                                mb.invokestatic(
                                        DFU_CODECS_DESC,
                                        "formatIdentifierErrText",
                                        MethodTypeDesc.of(
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_String,
                                                ConstantDescs.CD_String));
                                mb.areturn();
                            },
                            false);
                }
                ctor = st.identifierReadErrFallbackCtor;
            }
            return (Supplier<String>) ctor.invoke(input, expectedEscaped);
        } catch (Throwable t) {
            throw sneakyThrow(t);
        }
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

    private static void requireRecordCodecBuilderP4(ClassLoader parent) throws Exception {
        Class<?> mapCodecCls = Class.forName("com.mojang.serialization.MapCodec", true, parent);
        Class<?> rcbCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder", true, parent);
        Class<?> instCls = Class.forName("com.mojang.serialization.codecs.RecordCodecBuilder$Instance", true, parent);
        Class<?> appCls = Class.forName("com.mojang.datafixers.kinds.App", true, parent);
        Class<?> applicativeCls = Class.forName("com.mojang.datafixers.kinds.Applicative", true, parent);
        Class<?> p4Cls = Class.forName("com.mojang.datafixers.Products$P4", true, parent);
        Class<?> fn4Cls = Class.forName("com.mojang.datafixers.util.Function4", true, parent);
        mapCodecCls.getMethod("forGetter", Function.class);
        rcbCls.getMethod("mapCodec", Function.class);
        instCls.getMethod("group", appCls, appCls, appCls, appCls);
        p4Cls.getMethod("apply", applicativeCls, fn4Cls);
    }

    // ---- Existing exact codec builders (R10) ----------------------------------------------

    /**
     * Exact MC 26.3 {@code ExtraCodecs.intRangeWithMessage(int, int, Function<Integer, String>)}
     * shared by {@code ExtraCodecs.intRange}, {@code POSITIVE_INT}, and {@code NON_NEGATIVE_INT}.
     */
    private static Object intRangeWithMessage(
            Class<?> codecCls,
            Class<?> dataResultCls,
            int min,
            int max,
            Function<Object, Object> errorMessage) throws Throwable {
        Object intCodec = codecCls.getField("INT").get(null);
        Method validate = codecCls.getMethod("validate", Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Function<Object, Object> checker = raw -> {
            Integer v = (Integer) raw;
            if (v.compareTo(min) >= 0 && v.compareTo(max) <= 0) {
                return invokeUnwrapped(drSuccess, null, v);
            }
            Supplier<String> msg = newExtraCodecsIntRangeErr(errorMessage, v);
            return invokeUnwrapped(drError, null, msg);
        };
        return validate.invoke(intCodec, checker);
    }

    /**
     * Exact reproduction of MC 26.3 {@code Identifier.<clinit>}:
     * {@code Codec.STRING.comapFlatMap(Identifier::read, Identifier::toString).stable()}.
     */
    private static Object buildIdentifierCodec(Class<?> codecCls, Class<?> dataResultCls) throws Throwable {
        if (Driver.loader == null) return null;
        Class<?> idCls = Driver.classFor(IDENTIFIER);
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
                invokeOp(getOpIdentifierIndexOf(), (Object) null);
            }
            String rawErr = validateIdentifierRaw(s);
            if (rawErr != null) {
                Supplier<String> msg = newIdentifierReadErr(s, rawErr);
                return invokeUnwrapped(drError, null, msg);
            }
            Object id = invokeUnwrapped(parse, null, s);
            return invokeUnwrapped(drSuccess, null, id);
        };
        Function<Object, Object> from = getOrBuildIdentifierToStringFn();
        Object mapped = comapFlatMap.invoke(stringCodec, to, from);
        return stable.invoke(mapped);
    }

    /**
     * Exact reproduction of MC 26.3 {@code BlockPos.<clinit>}:
     * {@code Codec.INT_STREAM.comapFlatMap(s -> Util.fixedSize(s, 3).map(a -> new BlockPos(a[0], a[1], a[2])), p -> IntStream.of(p.getX(), p.getY(), p.getZ())).stable()}.
     */
    private static Object buildBlockPosCodec(Class<?> codecCls, Class<?> dataResultCls) throws Throwable {
        if (Driver.loader == null) return null;
        Class<?> posCls = Driver.classFor(BLOCK_POS);
        if (posCls == null) return null;
        Constructor<?> ctor = posCls.getConstructor(int.class, int.class, int.class);
        posCls.getMethod("getX");
        posCls.getMethod("getY");
        posCls.getMethod("getZ");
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
                Supplier<String> msg = newUtilFixedSizeErr(3);
                if (arr.length >= 3) {
                    Object partial = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
                    return invokeUnwrapped(drErrorPartial, null, msg, partial);
                }
                return invokeUnwrapped(drError, null, msg);
            }
            Object pos = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
            return invokeUnwrapped(drSuccess, null, pos);
        };
        Function<Object, Object> from = getOrBuildBlockPosToIntStreamFn(posCls);
        Object mapped = comapFlatMap.invoke(intStreamCodec, to, from);
        return stable.invoke(mapped);
    }

    /**
     * Exact MC 26.3 {@code Identifier.bySeparator(input, ':')} + {@code assertValidNamespace} +
     * {@code assertValidPath}. Returns {@code null} when valid, or the raw (unescaped) message
     * passed to {@code IdentifierException(String)} (which applies {@code escapeJava}).
     */
    private static String validateIdentifierRaw(String input) {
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
            return "Non [a-z0-9_.-] character in namespace of identifier: " + ns + ":" + path;
        }
        if (!isValidPath(path)) {
            return "Non [a-z0-9/._-] character in path of location: " + ns + ":" + path;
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
}

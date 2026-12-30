package decaf.rt;

import static java.lang.classfile.ClassFile.ACC_FINAL;
import static java.lang.classfile.ClassFile.ACC_PROTECTED;
import static java.lang.classfile.ClassFile.ACC_PUBLIC;
import static java.lang.classfile.ClassFile.ACC_SUPER;
import static java.lang.classfile.ClassFile.ACC_SYNTHETIC;
import static java.lang.constant.ConstantDescs.CD_Boolean;
import static java.lang.constant.ConstantDescs.CD_Byte;
import static java.lang.constant.ConstantDescs.CD_Character;
import static java.lang.constant.ConstantDescs.CD_Double;
import static java.lang.constant.ConstantDescs.CD_Float;
import static java.lang.constant.ConstantDescs.CD_Integer;
import static java.lang.constant.ConstantDescs.CD_Long;
import static java.lang.constant.ConstantDescs.CD_Object;
import static java.lang.constant.ConstantDescs.CD_Short;
import static java.lang.constant.ConstantDescs.CD_String;
import static java.lang.constant.ConstantDescs.CD_boolean;
import static java.lang.constant.ConstantDescs.CD_double;
import static java.lang.constant.ConstantDescs.CD_float;
import static java.lang.constant.ConstantDescs.CD_int;
import static java.lang.constant.ConstantDescs.CD_long;

import java.lang.classfile.ClassBuilder;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.TypeKind;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.TreeMap;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Runtime carriers for pre-existing loader {@code ClassRule::Unknown} host values whose exact
 * runtime class is not yet materialized as a concrete shim. Game-model families (static codecs,
 * {@code StreamCodec}/{@code ByteBufCodecs}, {@code Registry}, {@code FabricVersion}) never use
 * {@code UnknownClassCarrier}: they either materialize as their exact concrete shim class or stay
 * counted placeholders ({@code bridge/mod.rs::requires_exact_shim}).
 *
 * <p>Every generated carrier:
 * <ul>
 *   <li>Lives in package {@code decaf.impl.carrier.} (outside {@code decaf.rt.}, so sandbox
 *       policies treat it like {@code decaf.impl.*$$Impl}), with a deterministic name derived
 *       from its sorted {@link Spec}.</li>
 *   <li>Overrides {@code toString}, {@code equals}, and {@code hashCode} to route to the host
 *       model ({@link Bridge#hostToString}, {@link Bridge#hostEquals}, {@link Bridge#hostHashCode}),
 *       never inheriting {@code Object}'s versions.</li>
 *   <li>Implements every unimplemented abstract method (including {@code Comparable#compareTo})
 *       and, for library/JDK interfaces, every non-static overridable method via
 *       {@link Bridge#callNamed}. A verified fromEnum factory result can use
 *       the pinned inherited Codec registration defaults and read values.</li>
 *   <li>Implements {@link UnknownClassCarrier} so rewritten mod bytecode routes direct
 *       {@code instanceof}, {@code checkcast}, {@code getClass}, {@code Class#isInstance},
 *       {@code Class#cast}, and pattern switches to Rust instead of answering from the synthetic
 *       carrier class.</li>
 * </ul>
 */
public final class Carriers {
    private Carriers() {}

    private static final String PACKAGE = "decaf.impl.carrier.";
    private static final ClassDesc BRIDGE = ClassDesc.of("decaf.rt.Bridge");
    private static final ClassDesc HOST_CARRIER = ClassDesc.of("decaf.rt.HostCarrier");
    private static final ClassDesc UNKNOWN_CLASS_CARRIER = ClassDesc.of("decaf.rt.UnknownClassCarrier");
    private static final MethodTypeDesc HOST_TO_STRING = MethodTypeDesc.of(CD_String, CD_Object);
    private static final MethodTypeDesc HOST_EQUALS = MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object);
    private static final MethodTypeDesc HOST_HASH_CODE = MethodTypeDesc.of(CD_int, CD_Object);
    private static final MethodTypeDesc ARG = MethodTypeDesc.of(CD_Object, CD_Object);
    private static final MethodTypeDesc CALL_NAMED = MethodTypeDesc.ofDescriptor(
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;");
    private static final Set<String> JDK_FINAL = Set.of(
            "getClass()Ljava/lang/Class;", "notify()V", "notifyAll()V",
            "wait()V", "wait(J)V", "wait(JI)V");
    private static final String TO_STRING = "toString()Ljava/lang/String;";
    private static final String EQUALS = "equals(Ljava/lang/Object;)Z";
    private static final String HASH_CODE = "hashCode()I";
    private static final MethodHandle ALLOCATE = allocator();

    private record Spec(long epoch, Class<?> superclass, List<Class<?>> interfaces,
            String transitiveShimKey, boolean unknownClass) {}

    private static final Object EPOCH_LOCK = new Object();
    private static volatile long lastEpoch = -1L;
    private static final ConcurrentHashMap<Spec, Class<?>> CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<String, Spec> NAME_OWNERS = new ConcurrentHashMap<>();
    private static final Class<?> NONE = Void.class;

    /** Called on bridge shutdown so a later session with a different shim surface starts clean. */
    static void reset() {
        synchronized (EPOCH_LOCK) {
            CACHE.clear();
            NAME_OWNERS.clear();
            lastEpoch = -1L;
        }
    }

    /**
     * Native check backed by Rust's active session {@code Facts} mirror (short-held
     * {@code ACTIVE_FACTS} mutex, separate from {@code STATE}), so carrier generation can
     * distinguish shim classes from external library/JDK ancestors and interfaces without
     * deadlocking.
     */
    static native boolean isShimClass(String internalName);

    /** Monotonic epoch bumped on every {@code bridge::install}, {@code Installation::drop}, and {@code scope} exit. */
    static native long factsEpoch();

    /** Whether active {@code Facts} declares instance method {@code (name, desc)} on shim {@code owner}. */
    static native boolean shimDeclaresMethod(String owner, String name, String desc);

    private static long syncEpoch() {
        long epoch;
        try {
            epoch = factsEpoch();
        } catch (UnsatisfiedLinkError unavailable) {
            epoch = 0L;
        }
        if (lastEpoch != epoch) {
            synchronized (EPOCH_LOCK) {
                if (lastEpoch != epoch) {
                    CACHE.clear();
                    NAME_OWNERS.clear();
                    lastEpoch = epoch;
                }
            }
        }
        return epoch;
    }

    static boolean isShim(Class<?> cls) {
        if (cls == null || cls.isPrimitive() || cls.isArray()) return false;
        try {
            return isShimClass(internal(cls));
        } catch (UnsatisfiedLinkError unavailable) {
            return false;
        }
    }

    private static boolean shimChainDeclares(Class<?> cls, String name, String desc) {
        for (Class<?> c = cls; c != null && c != Object.class; c = c.getSuperclass()) {
            if (!isShim(c)) continue;
            try {
                if (shimDeclaresMethod(internal(c), name, desc)) return true;
            } catch (UnsatisfiedLinkError unavailable) {
                return false;
            }
        }
        return false;
    }

    // Only the parent-loaded Fabric fdcd7c055 registration record. The byte
    // pins cover routed bodies (including the synthetic bridge), not just
    // declarations. Never use this as a fallback in isSafeFinalShim or make.
    static boolean isRegistrationShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/server/permissions/PermissionProviderCheck";
            Class<?> predicate = java.util.function.Predicate.class;
            if (cls != load(owner) || !isShim(cls) || !cls.isRecord()
                    || cls.getSuperclass() != Record.class
                    || cls.getModifiers() != (Modifier.PUBLIC | Modifier.FINAL)
                    || !Arrays.equals(cls.getInterfaces(), new Class<?>[]{predicate})
                    || predicate.getInterfaces().length != 0
                    || !pinnedClass(cls, "afc898f368656104a4fe57ad0880f78051eafdd7844a1081de948feafbe2fedb")
                    || !pinnedClass(load("net/minecraft/commands/Commands"),
                            "dcae311e78c3234d049c1e3819f1800ef2ea0ea6c565310219e6c90443ed6dcf")) {
                return false;
            }
            String check = "Lnet/minecraft/server/permissions/PermissionCheck;";
            var components = cls.getRecordComponents();
            if (components.length != 1 || !components[0].getName().equals("test")
                    || !components[0].getType().descriptorString().equals(check)
                    || cls.getDeclaredFields().length != 1
                    || cls.getDeclaredField("test").getModifiers() != (Modifier.PRIVATE | Modifier.FINAL)
                    || !shimDeclaresMethod(owner, "<init>", "(" + check + ")V")) return false;
            Set<String> routed = new HashSet<>(Set.of(TO_STRING, EQUALS, HASH_CODE,
                    "test()" + check, "test(Ljava/lang/Object;)Z",
                    "test(Lnet/minecraft/server/permissions/PermissionSetSupplier;)Z"));
            for (Method m : cls.getDeclaredMethods()) {
                if (Modifier.isStatic(m.getModifiers())) continue;
                String desc = descriptor(m);
                if (!Modifier.isPublic(m.getModifiers()) || !routed.remove(m.getName() + desc)
                        || !shimDeclaresMethod(owner, m.getName(), desc)) return false;
            }
            Set<String> defaults = new HashSet<>(Set.of(
                    "and(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
                    "or(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
                    "negate()Ljava/util/function/Predicate;"));
            for (Method m : cls.getMethods()) {
                if (m.isDefault() && (m.getDeclaringClass() != predicate
                        || !defaults.remove(m.getName() + descriptor(m)))) return false;
            }
            return defaults.isEmpty() && routed.isEmpty();
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Only the mutable builder made by the parent-loaded 26.3 factory.
    // The record returned by build stays a refusing placeholder.
    static boolean isConsumableBuilderShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/world/item/component/Consumable$Builder";
            Class<?> factory = load("net/minecraft/world/item/component/Consumables");
            if (cls == null || cls != load(owner) || !isShim(cls) || factory == null || !isShim(factory)
                    || cls.getSuperclass() != Object.class || cls.getInterfaces().length != 0
                    || cls.getMethod("toString").getDeclaringClass() != Object.class
                    || cls.getMethod("equals", Object.class).getDeclaringClass() != Object.class
                    || cls.getMethod("hashCode").getDeclaringClass() != Object.class
                    || !pinnedClass(cls, "f2070c838a3f01277840d2bace7f2b22385ec5a29c2d24d06695434e32294a00")
                    || !pinnedClass(factory, "10825354505f4b07306f3383d1e0287a28d88644ffe0a58221a5e02c90ec4ecf")) {
                return false;
            }
            String self = cls.descriptorString();
            Method create = factory.getDeclaredMethod("defaultFood");
            if (!Modifier.isStatic(create.getModifiers()) || create.getReturnType() != cls) return false;
            Set<String> routed = new HashSet<>(Set.of(
                    "consumeSeconds(F)" + self,
                    "animation(Lnet/minecraft/world/item/ItemUseAnimation;)" + self,
                    "sound(Lnet/minecraft/core/Holder;)" + self,
                    "soundAfterConsume(Lnet/minecraft/core/Holder;)" + self,
                    "hasConsumeParticles(Z)" + self,
                    "onConsume(Lnet/minecraft/world/item/consume_effects/ConsumeEffect;)" + self,
                    "build()Lnet/minecraft/world/item/component/Consumable;"));
            for (Method method : cls.getMethods()) {
                if (Modifier.isStatic(method.getModifiers()) || method.getDeclaringClass() == Object.class) continue;
                String desc = descriptor(method);
                if (method.getDeclaringClass() != cls || method.isDefault()
                        || !routed.remove(method.getName() + desc)
                        || !shimDeclaresMethod(owner, method.getName(), desc)) return false;
            }
            return routed.isEmpty();
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // FabricRegistryBuilder is final, so it has no carrier. Its registry and
    // attributes fields stay null: the routed methods answer from the host.
    static boolean isRegistryBuilderShim(Class<?> cls) {
        try {
            String owner = "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder";
            if (cls == null || cls != load(owner) || !isShim(cls)
                    || cls.getModifiers() != (Modifier.PUBLIC | Modifier.FINAL)
                    || cls.getSuperclass() != Object.class || cls.getInterfaces().length != 0
                    || !pinnedClass(cls, "56a788b96753503bb3a427a2b497716668ec8b3a5f2057ae85994d17c11a9a1a")) {
                return false;
            }
            Set<String> routed = new HashSet<>(Set.of(
                    "attribute(Lnet/fabricmc/fabric/api/event/registry/RegistryAttribute;)" + cls.descriptorString(),
                    "buildAndRegister()Lnet/minecraft/core/WritableRegistry;"));
            for (Method method : cls.getMethods()) {
                if (Modifier.isStatic(method.getModifiers()) || method.getDeclaringClass() == Object.class) continue;
                String desc = descriptor(method);
                if (method.getDeclaringClass() != cls || !routed.remove(method.getName() + desc)
                        || !shimDeclaresMethod(owner, method.getName(), desc)) return false;
            }
            return routed.isEmpty();
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /** What {@code FabricParticleTypes.simple} makes, and all it inherits. None has a field a mod can read. */
    static boolean isFabricSimpleParticleShim(Class<?> cls) {
        try {
            String particles = "net/minecraft/core/particles/";
            Class<?> simple = load(particles + "SimpleParticleType");
            Class<?> type = load(particles + "ParticleType");
            Class<?> options = load(particles + "ParticleOptions");
            return cls != null && cls == load("net/fabricmc/fabric/api/particle/v1/FabricParticleTypes$1")
                    && cls.getSuperclass() == simple && cls.getInterfaces().length == 0
                    && simple.getSuperclass() == type && Arrays.equals(simple.getInterfaces(), new Class<?>[] { options })
                    && type.getSuperclass() == Object.class && type.getInterfaces().length == 0
                    && options.getInterfaces().length == 0
                    && pinnedClass(cls, "29aa6ec00e642790c7c271e4b066f06a5327309077c2a78c2969250386f2e3b3")
                    // LaunchAccess may make the (Z)V constructor public: many mods ask for it. The
                    // second pin differs from the first in that one access flag only.
                    && (pinnedClass(simple, "b4715cafeeccdd00316d9a74474504238039e01445e5152a3e2e1097c8392a79")
                        || pinnedClass(simple, "b32215c3f70d079e1975912583fb637873f0ff76fdb05464c717852acc929a6e"))
                    && pinnedClass(type, "d4b5c102e2fe938e70e9980620008f6ebcc36962e3a49a888d7d80881ba208dc")
                    && pinnedClass(options, "31582534174b2e2b9d64c148a06892aebdf9a7b81bd560432f7223526bdbb3e3");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Only the audited Fabric surface has these exact inheritance and
    // storage edges. The two interfaces are shims whose defaults route
    // to Bridge.call. No library default can observe a bare instance.
    static boolean isBlockStateSurface() {
        try {
            String prefix = "net/minecraft/world/level/block/state/";
            Class<?> block = load("net/minecraft/world/level/block/Block");
            Class<?> definition = load(prefix + "StateDefinition");
            Class<?> state = load(prefix + "BlockState");
            Class<?> base = load(prefix + "BlockBehaviour$BlockStateBase");
            Class<?> holder = load(prefix + "StateHolder");
            Class<?> typed = load("net/minecraft/core/TypedInstance");
            Class<?> fabric = load("net/fabricmc/fabric/api/block/v1/FabricBlockState");
            if (!isShim(block) || !isShim(definition) || !isShim(state) || !isShim(base)
                    || !isShim(holder) || !isShim(typed) || !isShim(fabric)
                    || definition.getSuperclass() != Object.class || definition.getInterfaces().length != 0
                    || state.getSuperclass() != base || base.getSuperclass() != holder
                    || holder.getSuperclass() != Object.class || holder.getInterfaces().length != 0
                    || !Arrays.equals(state.getInterfaces(), new Class<?>[]{fabric})
                    || !Arrays.equals(base.getInterfaces(), new Class<?>[]{typed})
                    || typed.getInterfaces().length != 0 || fabric.getInterfaces().length != 0
                    || !shimChainDeclares(definition, "toString", "()Ljava/lang/String;")
                    || !shimChainDeclares(state, "equals", "(Ljava/lang/Object;)Z")
                    || !shimChainDeclares(state, "hashCode", "()I")
                    || !shimChainDeclares(state, "toString", "()Ljava/lang/String;")) return false;
            for (Class<?> iface : new Class<?>[]{typed, fabric}) {
                for (Method m : iface.getDeclaredMethods()) {
                    if (m.isDefault() && !shimDeclaresMethod(internal(iface), m.getName(), descriptor(m))) return false;
                }
            }
            return pinnedClass(block, "4f2faa33b2d62239e5615d6b7aee9afa2ca80dcb4722e99c7ad2978319e6beee")
                    && pinnedClass(definition, "afeeba012657f00ab727ed1b176a1ea1f7d2930ea09a6de668226871b6fedf76")
                    && pinnedClass(state, "2791c794824fbbbc2a0b788758a62c17c423c54b2ee5ba76d40252d78e5e71b7")
                    && pinnedClass(base, "520e951f8d73e2e96bff9465ecb1fec7fc3f7529c82500719af00ca6bc22ba9e")
                    && pinnedClass(holder, "673dad021ce7ce2985343e04b4428c2aba58b687a0bc1943f35b91dd35e1e274")
                    && pinnedClass(typed, "f5f0754eb6e916e9ac0c9aa8b5526d4bd3484eeec95c4450c1e87fd01c046df9")
                    && pinnedClass(fabric, "e4b872f4282b9cacfd24e704a797120cd56335fa5b61de43856e9eaedf7161d3");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    static boolean isEquipmentSurface() {
        try {
            var armor = load("net/minecraft/world/item/equipment/ArmorMaterial");
            var equip = load("net/minecraft/world/item/equipment/Equippable");
            var builder = load("net/minecraft/world/item/equipment/Equippable$Builder");
            return isShim(armor) && isShim(equip) && isShim(builder)
                    && armor.isRecord() && equip.isRecord() && builder.getSuperclass() == Object.class
                    && pinnedClass(armor, "700a208f80a47c49faa5fbc7abdac7910a93813413358bf0e59ab2e6d4987ac6")
                    && pinnedClass(equip, "433a5f99cb0fcdd81eec455e90a2a9a3d5202f6dee162fb7f519a192629ab581")
                    && pinnedClass(builder, "5c4d44e11983d24d353e985f0ca150875a09e434f56beae634e52dbb147ba4df");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Wave 1220 P4 (bridge/item_values.rs): the item value records keep the mod's references in
    // their real fields, so each class's shape is pinned exactly; ArmorMaterial because
    // createAttributes reads its fields.
    static boolean isItemValueSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/world/item/component/ItemAttributeModifiers", "0c4d27563a6ddb5825ba52e0c79466ec002e0bf2104af86f1acb04b521a618a7"},
                {"net/minecraft/world/item/component/ItemAttributeModifiers$Builder", "c1ca8d02556710078580c54244983ce3fb50a92ef1d5aec125fff8091a6701a3"},
                {"net/minecraft/world/item/component/ItemAttributeModifiers$Entry", "99d1200e2b8cdb2222f92129f4bf81b2c75de23805ccec2c251e27f1ee426344"},
                {"net/minecraft/world/item/component/ItemAttributeModifiers$Display", "5acf353b30702d49434a7dbb4ddf14fec7863e40e85ab77e963ca919159484f4"},
                {"net/minecraft/world/item/component/ItemAttributeModifiers$Display$Default", "7db0d7624a4b6030feaf22663cfdfe6d000c38e6d8b58b991fb56dd8222b4a97"},
                {"net/minecraft/world/entity/ai/attributes/AttributeModifier", "8851d1f8a8d42ca6026d28a68040421b11f322aaaf91f13f8c7b6bb5b498a36e"},
                {"net/minecraft/server/network/Filterable", "d45963d250cad8ba756a60602ca1d409aed8559f8d3eedec95e20e02e2070e42"},
                {"net/minecraft/world/item/component/WrittenBookContent", "55a0da7fabbf716135c3fe9800ee6b9495b60c9d15d2664ffe7f16b6686aa798"},
                {"net/minecraft/world/item/equipment/ArmorMaterial", "700a208f80a47c49faa5fbc7abdac7910a93813413358bf0e59ab2e6d4987ac6"},
                {"net/minecraft/world/item/ToolMaterial", "63336fba6d392e33d78c78d459313deffb1f2878957b32d3603bf313a2122f59"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/item_values.rs: a CookingFuel, its constant burn time and its named speed keep the
    // mod's values in their real fields. The two interfaces are the types those fields declare.
    static boolean isCookingFuelSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat", "ca2efbd8b8dc8a05428187cde91773692dfbc271fa5e7ed688c431f55b2bf955"},
                {"net/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat$Reference", "199feac845c4e1f75e6e80137049024b180911e458eb02ddcf42f77e1cd5ea12"},
                {"net/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt", "ba4e06fd55725cb0afec57ea2beda1031e7d632e2d3bc64b3fca652cce8248d9"},
                {"net/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt$Constant", "b6da6372ecc0eddcc37adc5936f032f8ce091c49338338a5cca21c88d492e5ce"},
                {"net/minecraft/world/item/component/CookingFuel", "18550b94a16fec0408903e3b6919578fc3461750e6d7e83d7d72694246ef6111"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Repeated implicit throws at a hot call site can lose their diagnostic even
    // when details are enabled. Sample the startup setting once on first use.
    static boolean hasImplicitNullDetails() {
        return NullDetails.ENABLED;
    }

    private static final class NullDetails {
        static final boolean ENABLED = detect();

        private static boolean detect() {
            try {
                ((Object) null).getClass();
                return false;
            } catch (NullPointerException expected) {
                return expected.getMessage() != null;
            }
        }
    }

    // Wave 1220 P4 (bridge/entity_data.rs): defineId, the serializer's createAccessor default and
    // the accessor record.
    static boolean isEntityDataSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/network/syncher/SynchedEntityData", "13b67825f818a1c77f078d0c55bc8403a45628113883920ebbc17f1779246c77"},
                {"net/minecraft/network/syncher/EntityDataAccessor", "f3c663d5485cbec45bcac30c6d68085335deb9d8f8d0779e7f23bf7da665b72a"},
                {"net/minecraft/network/syncher/EntityDataSerializer", "7b9d6f51496b2fba4c7532958aa11482fcae8ba3e4982a9a2ed50b3131a2ce92"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/entity_data.rs: EntityDataSerializer.forValueType, the private body of the lambda it
    // makes and the interface that lambda implements.
    static boolean isValueSerializerSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/network/syncher/EntityDataSerializer", "7b9d6f51496b2fba4c7532958aa11482fcae8ba3e4982a9a2ed50b3131a2ce92"},
                {"net/minecraft/network/syncher/EntityDataSerializer$ForValueType", "94dbb2382fa23a4eb3744fb8d5783bde625f46b9a4a0da0d35d91914f18cb137"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/player_identity.rs: the record keeps its id and name in its real fields.
    static boolean isNameAndIdSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/server/players/NameAndId", "be2b323c868941b3264f0d760d3736a3f980c57bc8e5b7c9d278b396a933a2d4"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/poi_types.rs: the record keeps its copied set and both numbers in its real fields.
    static boolean isPoiTypeSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/world/entity/ai/village/poi/PoiType", "0b192b0c44c7552c9d19278d9653f8baabdca26830466ed1ad3470b9b2063233"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/saved_data_flags.rs: a mod's SavedData keeps its flag in the class's real field.
    static boolean isSavedDataSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/world/level/saveddata/SavedData", "d3e2c1d0fbbf38f13b6b3b8b960b6018b2a4b32676589a0e9306bd4ddebd5cce"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/saved_data_types.rs: the record keeps its four operands in its real fields, one of them
    // a constant of the enum.
    static boolean isSavedDataTypeSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/world/level/saveddata/SavedDataType", "e4f5bf5d14373362356325346b492ba1dee090bb9a52190690ec8b8db901d62b"},
                {"net/minecraft/util/datafix/DataFixTypes", "ffae96aff6eff83859d0d72a7d2842b3f424fe74b3509246936eb232e67196df"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/registration_lookup.rs: the lookup keeps its registry in its real field, and every
    // member of it routes through the boxed bridge.
    static boolean isRegistrationLookupSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/core/MappedRegistry$1", "7f879b814bf634b02da77c94c51b4340dd8fe3f411ec70daedac66f13fb9ff11"},
                {"net/minecraft/core/HolderGetter", "51e6282db938569dc29752626c5576525a6542541a6a39ab27df2c1df6347014"},
                {"net/minecraft/core/MappedRegistry", "7f7c180537153efa534dd1299c3d133c83c16b740bfdba2dcda841182058643a"},
                {"net/minecraft/core/DefaultedMappedRegistry", "e94fecc160da3109fa3b2425a2a6c9dcbad87b412523d6cecf983922a4531677"},
            };
            if (!pinnedSurface(pins)) return false;
            // LaunchAccess may make registerSimple and the RegistryBootstrap
            // inner-class entry public. The second pin differs only in those
            // two access flags, with identical lookup method and route bytes.
            var owner = load("net/minecraft/core/registries/BuiltInRegistries");
            return isShim(owner) && (pinnedClass(owner,
                    "a5a9a25fe2666a0c75618570e119ca59f22ee408e8b705550ad81e377cd4da39")
                    || pinnedClass(owner,
                    "097f696eae4401c073d2d8829a03a8541c6119e62746bfb7628c43c4dc1d474d"));
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/attribute_builders.rs: a mod's Attribute keeps its constructor's operands in its real
    // fields. The builder and the factories only route. SkeletonHorse is here because a mod's
    // subclass calls the factory it inherits: the pin fixes its superclass and that it declares none.
    static boolean isAttributeBuilderSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/world/entity/ai/attributes/Attribute", "0d21cbd728a90ca1d4c6cf4191daa6ec4928da0a9667c519c73e160eac639c23"},
                {"net/minecraft/world/entity/ai/attributes/AttributeSupplier", "0f191e7645bb8ff37724bf2967b27d23041c0761b28854a087dd0db7808593cb"},
                {"net/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder", "63669fee3cd90f4cdc574ded00bd2edadcab6c9025ef4b486eeeb1914da7e8ab"},
                {"net/minecraft/world/entity/ai/attributes/Attributes", "f71b644dc47ed378cdb64b377fdf46f7597ff8d23f1007b3db8f6620c78dd19c"},
                {"net/minecraft/world/entity/LivingEntity", "a281087d01679d87b7c4ae3029706c9e829f76d89f1d92a3511eeb82accff18a"},
                {"net/minecraft/world/entity/Mob", "a3c71e89f6db564b84fce80fb1b11e557799f4ad76c765734e4929a42f20c9cb"},
                {"net/minecraft/world/entity/monster/Monster", "3e38fef3fe3d154ecdb1a47ee0343324c0ba3c55fb5c5e34e5f6a26b821f39e4"},
                {"net/minecraft/world/entity/animal/Animal", "b2634a412905ceb4d35d8dfd64f75284ba5e15eed2d3fe79371f2d0aa5a638c9"},
                {"net/minecraft/world/entity/animal/equine/AbstractHorse", "bbf3b3284e86763f032a8a76e0966791890c8137aba0e56660416e2da690a647"},
                {"net/minecraft/world/entity/animal/equine/SkeletonHorse", "46d00ff7520647220603503f7ee77d6107543aa7e86ed4bc3819f13a65fc625b"},
                {"net/minecraft/world/entity/PathfinderMob", "c1aeb9d4912c011240f0cc9a97dde0704b4e458d5b98a940a368a963f6f72678"},
                {"net/minecraft/world/entity/AgeableMob", "fddf7c85b3c58173c52ab3613a5f3758b52f5e41d2a16c1fe3da0e2780162497"},
                {"net/minecraft/world/entity/TamableAnimal", "fec9ee8b8faab895726909fe3a5dd0e07430571778e9b83c21503443090faf50"},
                {"net/minecraft/world/entity/animal/cow/AbstractCow", "5a3fedb743d61c2b218c17d1550f4742d55231401a4c2449f96c359958436e43"},
                {"net/minecraft/world/entity/animal/equine/AbstractChestedHorse", "b86b56e383ac507c741ead96a0d77336ec6cb6c93450032f4026ba774f42ccf8"},
                {"net/minecraft/world/entity/monster/skeleton/AbstractSkeleton", "5835c775475fa5de201235dccd1dcd2a6d5fc2aebb1cb65bef28e1d175ce5b58"},
                {"net/minecraft/world/entity/monster/skeleton/Skeleton", "cd937e8e1e4c99abf8d632fcc9da42926954ebd1eea5bb20b94faac811e70cca"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/state_predicates.rs: the record keeps its list in its real field. The builder only
    // routes, and its shim calls the boxed bridge for every member.
    static boolean isStatePredicateSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/advancements/predicates/StatePropertiesPredicate", "466a717d5039ba4a55e38f1f13d0a4241871c9de5413370812c0f752f2a5dbb6"},
                {"net/minecraft/advancements/predicates/StatePropertiesPredicate$Builder", "1355fe35d60f6c6145335f14a0fc7b323da42aebc8e1e6f33cf94cdfd8e54745"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // bridge/entity_type_matchers.rs: the product keeps its class in its real field.
    static boolean isEntityTypeTestSurface() {
        try {
            String[][] pins = {
                {"net/minecraft/world/level/entity/EntityTypeTest", "2cbaf8f0c42918931a041916cfa8375adb173766cd547b4724430ff3a766117b"},
                {"net/minecraft/world/level/entity/EntityTypeTest$1", "0df3b7754bcec2aec78596517b1f4136ee83e98507f0a09040fcfbbfc447254a"},
            };
            return pinnedSurface(pins);
        } catch (Throwable unavailable) {
            return false;
        }
    }

    private static boolean pinnedSurface(String[][] pins) throws Exception {
        for (String[] pin : pins) {
            var cls = load(pin[0]);
            if (cls == null || !isShim(cls) || !pinnedClass(cls, pin[1])) return false;
        }
        return true;
    }

    // Every superclass and transitive interface is a 26.3 Fabric shim.
    // Pin the complete inheritance closure without resolving unrelated
    // signatures whose dependencies are absent from the server classpath.
    private static boolean blockChain(Class<?> cls) throws Exception {
        if (cls == null || cls == Object.class) return true;
        String digest = switch (internal(cls)) {
            case "net/minecraft/world/level/block/WeatheringCopperChestBlock" -> "95c5c86441bc29509c2e2e7b50e1eed4fedaa04e70725bb9516df8fc22615482";
            case "net/minecraft/world/level/block/WeatheringCopper" -> "ca57bfa4e6e9b30ad1c183a33b62fa061d5f72b5cb55f886f826fa11deb5c7a9";
            case "net/minecraft/world/level/block/ChangeOverTimeBlock" -> "4214e7f80604d79d2af49651bdb7cfef6abddac14b8c2b46ea8a819b0a15aca1";
            case "net/minecraft/world/level/block/CopperChestBlock" -> "b3a77da642491bee249a9afa859467b005e56abf78afb8e8aa152df768a20d81";
            case "net/minecraft/world/level/block/BrushableBlock" -> "1305b278a0b9e87c95a0a2f25d3ea283f9f6f6bc0abb5ccd4d1c3952f941b441";
            case "net/minecraft/world/level/block/Fallable" -> "64affea5575c8b50592f09540dce9ce28abee8f1032a923e4f9556009ea2e806";
            case "net/minecraft/world/level/block/ChestBlock" -> "863cf5b61c674a70d73ee5e2c1596c40bfcf00f076137b40c4504c29fbd5d213";
            case "net/minecraft/world/level/block/SimpleWaterloggedBlock" -> "7d66f668fd624b61d5508c708b3006ae9675fa6fa46e84995e316510e145d830";
            case "net/minecraft/world/level/block/LiquidBlockContainer" -> "8ac4ae5a5fb4a132c06e7bf96ed2d81fb1ad59a6b015b183393f163a0f936e55";
            case "net/minecraft/world/level/block/BucketPickup" -> "374290669aee840546989d9641ada0c9de22dc341521d035ef82875d4c0dd0b4";
            case "net/minecraft/world/level/block/AbstractChestBlock" -> "30154a3f325e41a1abb365ddeb87fc9a9c0cb902d538c8ac20fd9236e32364d7";
            case "net/minecraft/world/level/block/BaseEntityBlock" -> "7b71dd69b513fb26a219d5530a8ad26a91f8e28a54a9dff629897b23da5b1692";
            case "net/minecraft/world/level/block/EntityBlock" -> "e97c49417ad79a765fd91d0a688a49d95e2c9d9f75f172802b7d20ab2cf5a146";
            case "net/minecraft/world/level/block/Block" -> "4f2faa33b2d62239e5615d6b7aee9afa2ca80dcb4722e99c7ad2978319e6beee";
            case "net/fabricmc/fabric/api/block/v1/FabricBlock" -> "35e3ec97f26b8f3037028893b48b46e9b2ec46a181cfde155f7d50717259821a";
            case "net/minecraft/world/level/ItemLike" -> "80c49023381e7d1f1f1a6f577495f563a5eef4ac51d4516d7c894f925223fa9e";
            case "net/minecraft/world/level/block/state/BlockBehaviour" -> "5ac752fe8d2ce01d67d37ed3d1ebac341597e422a5f7e7889557897504b21ef2";
            case "net/minecraft/world/flag/FeatureElement" -> "bc58105190856a2ee756cdb2b797a5793c16688b31b7b06509ea8ba94dbdae46";
            default -> null;
        };
        if (digest == null || !isShim(cls)) return false;
        // LaunchAccess removes only ACC_FINAL on getLootTable and
        // getDescriptionId for the selected Fabric access rows (offsets
        // 19677 and 19731 in fdcd7c055). Neither method is overridden by
        // these concrete classes. No change to code, fields or hierarchy.
        if (!pinnedClass(cls, digest)
                && !(internal(cls).equals("net/minecraft/world/level/block/state/BlockBehaviour")
                    && pinnedClass(cls, "55ed275a83e828c9d24878271b636bba015122d2f66f7e1a875bebd07ce49862"))) return false;
        if (!blockChain(cls.getSuperclass())) return false;
        for (var iface : cls.getInterfaces()) {
            if (!blockChain(iface)) return false;
        }
        return true;
    }

    static boolean isCopperChest(Class<?> cls) {
        try {
            return (cls == load("net/minecraft/world/level/block/WeatheringCopperChestBlock")
                    || cls == load("net/minecraft/world/level/block/CopperChestBlock"))
                    && blockChain(cls)
                    && shimChainDeclares(cls, "toString", "()Ljava/lang/String;")
                    && !shimChainDeclares(cls, "hashCode", "()I")
                    && !shimChainDeclares(cls, "equals", "(Ljava/lang/Object;)Z");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // The class of Blocks.SUSPICIOUS_SAND and SUSPICIOUS_GRAVEL (brushable_blocks.rs).
    static boolean isBrushableBlockSurface() {
        try {
            var cls = load("net/minecraft/world/level/block/BrushableBlock");
            return cls != null && blockChain(cls)
                    && shimChainDeclares(cls, "toString", "()Ljava/lang/String;")
                    && !shimChainDeclares(cls, "hashCode", "()I")
                    && !shimChainDeclares(cls, "equals", "(Ljava/lang/Object;)Z");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    static boolean isCopperSurface() {
        try {
            var blocks = load("net/minecraft/world/level/block/Blocks");
            var pair = load("net/minecraft/world/level/block/WeatheringCopperCollection");
            var group = load("net/minecraft/world/level/block/WeatheringCopperCollection$ByState");
            return isShim(blocks) && isShim(pair) && isShim(group) && pair.isRecord() && group.isRecord()
                    && pinnedClass(blocks, "8c8aabf355b01b19304f1e79e08123dffe32b5abf20bc58f09e479f7169fdd01")
                    && pinnedClass(pair, "b9fe7d7ecbde8c6dfb8e8e7bb5dc680f1118fd769be3ccd4417a3e8f9c2e7822")
                    && pinnedClass(group, "c184889b1ba26d75392ff5e3697504ba56e146a56d112d75ceebc88909a98465");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    static boolean isWoodSurface() {
        try {
            var set = load("net/minecraft/world/level/block/state/properties/BlockSetType");
            var wood = load("net/minecraft/world/level/block/state/properties/WoodType");
            var pressure = load("net/minecraft/world/level/block/state/properties/BlockSetType$PressurePlateSensitivity");
            return isShim(set) && isShim(wood) && isShim(pressure)
                    && set.isRecord() && wood.isRecord() && pressure.isEnum()
                    && pinnedClass(set, "6205e8b30b72252515aea66a429f8ec41bbe2ef96e4b9abc9ca2072ed84aec99")
                    && pinnedClass(wood, "4ecc8599c0faecbe550e91f5826b1b548975bec9dd1d10f3ee79de4a5c793060")
                    && pinnedClass(pressure, "68dadf9c1fdd1b45ac6d3bf884014247dab2fd0f4812fc38e6cca270e444ab98");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // The game's two records and Fabric API's builders of them, whose private fields
    // bridge/wood_builders.rs fills as their constructors and setters do.
    static boolean isWoodBuilderSurface() {
        try {
            String pkg = "net/fabricmc/fabric/api/object/builder/v1/block/type/";
            var set = load(pkg + "BlockSetTypeBuilder");
            var wood = load(pkg + "WoodTypeBuilder");
            return isWoodSurface() && isShim(set) && isShim(wood)
                    && pinnedClass(set, "8cfe8cee34739d4b9bd554dc7572144a615d5c7efb511f32830f517968a80c0b")
                    && pinnedClass(wood, "fb31488f17fb3d5c38202c9538a28a411407f80b2996107d86196f4c549f5fb2");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // w1220-p1: the 26.3 BlockItemTags statics and their BlockItemTagId record, from the
    // pinned fdcd7c055 shims. The record's canonical constructor is plain field stores
    // (javap of the 26.3 class), so block_records.rs may restore its two components.
    static boolean isBlockItemTagSurface() {
        try {
            var tags = load("net/minecraft/tags/BlockItemTags");
            var id = load("net/minecraft/tags/BlockItemTagId");
            return isShim(tags) && isShim(id) && id.isRecord()
                    && pinnedClass(tags, "317a8b7c4a95c187939db3c4a650930415cd6355a645ec1331847f2f3fdb16d3")
                    && pinnedClass(id, "6846591fd3fefbb1433833aa80d0dc9810ccd90081b0c2f044a6c38015dd7882");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Match the class the host inspected to the defining loader and
    // resource. A plain classpath launch has no mod loader.
    static boolean isPropertyEnum(Class<?> type, String digest) {
        try {
            // No linked class is involved for these pinned shim enums.
            if (digest == null) {
                return type != null && type.isEnum() && isShim(type)
                        && ((type == load("net/minecraft/core/Direction")
                                && pinnedClass(type, "8c5821794385bc43d82cb5408f8cb3377860dda72460d991871d9be12c17e5c2"))
                            || (type == load("net/minecraft/world/item/DyeColor")
                                && pinnedClass(type, "79b9e6caf9372054e1322874d84a58b535c262163fbf3e28e9ada52ed36f9f36"))
                            || (type == load("net/minecraft/world/level/block/state/properties/DoubleBlockHalf")
                                && pinnedClass(type, "ee308e92ce662daa89dafd67646cd1ba7ca51e7ffd2ae301859d22054e4c8568")));
            }
            ModClassLoader mods = Driver.loader;
            if (type == null || (mods == null
                    ? !pinnedClass(type, digest)
                    : type.getClassLoader() != mods || !mods.hasEnumSource(type, digest))) {
                return false;
            }
            Class<?> iface = load("net/minecraft/util/StringRepresentable");
            return type.isEnum() && Modifier.isFinal(type.getModifiers())
                    && type.getSuperclass() == Enum.class
                    && Arrays.equals(type.getInterfaces(), new Class<?>[]{iface})
                    && isShim(iface)
                    && pinnedClass(iface, "c931e696889f6f6fe58900790c7a25b4359596160cfaed036617ed63e855541d");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // A constructor may reference a captured BlockStateProperties field
    // before a getter ever needs its Java object. Apply the same digest
    // and inheritance checks here, without triggering class initialization.
    static boolean isCapturedBlockStateProperty(String type) {
        return switch (type) {
            case "net/minecraft/world/level/block/state/properties/BooleanProperty",
                 "net/minecraft/world/level/block/state/properties/IntegerProperty",
                 "net/minecraft/world/level/block/state/properties/EnumProperty" ->
                isBlockStatePropertyShim(load(type));
            default -> false;
        };
    }

    // The Fabric fdcd7c055 concrete class, its routed superclass and the
    // static field getters are all part of this identity contract.
    static boolean isBlockStatePropertyShim(Class<?> cls) {
        try {
            String pkg = "net/minecraft/world/level/block/state/properties/";
            Class<?> base = load(pkg + "Property");
            return cls.getSuperclass() == base && base.getSuperclass() == Object.class
                    && cls.getInterfaces().length == 0 && base.getInterfaces().length == 0
                    && cls.getModifiers() == (Modifier.PUBLIC | Modifier.FINAL)
                    && isShim(cls) && isShim(base)
                    && shimChainDeclares(cls, "toString", "()Ljava/lang/String;")
                    && shimChainDeclares(cls, "equals", "(Ljava/lang/Object;)Z")
                    && shimChainDeclares(cls, "hashCode", "()I")
                    && pinnedClass(base, "549dddf6f94ebf7e21ed3ecec6f9a41806775b9ae01825a8550580a4b34e8a6b")
                    && pinnedClass(load(pkg + "BlockStateProperties"),
                            "14741b62b4b463ad054cdb3581f0fdc37025419f816c88e0abdc79fe5514ee74")
                    && ((cls == load(pkg + "IntegerProperty")
                            && shimDeclaresMethod(pkg + "IntegerProperty", "getPossibleValues", "()Ljava/util/List;")
                            && pinnedClass(cls, "f53f37dc26e57abde80bc1bd38ee14226a15505744557de1dbd676af72a3681a")
                            && pinnedClass(load("net/minecraft/world/level/block/LayeredCauldronBlock"),
                                    "e986ad6ca67bcd05ca744855870dfc94599111c4fec47aad0903c65cb5f4d319"))
                        || (cls == load(pkg + "EnumProperty")
                            && pinnedClass(cls, "00867d97cdcbcd4ec71fc2f289da23def762d62712ecb65d11ae53cc56def478"))
                        || (cls == load(pkg + "BooleanProperty")
                            && pinnedClass(cls, "f4e38afce6151ed765cbe28d05d94f2d1ece92054a7a575696c8060b917e526c")));
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Fabric fdcd7c055. Only these constructor bodies and their final
    // fields are audited for capture of an already counted component.
    // ByteBufCodecs$19 is not among them: StreamCaptures::install checks its class
    // and sets its one codec field, as for a codec that is no placeholder.
    static boolean pinnedStreamConstructors() {
        try {
            return pinnedClass(load("net/minecraft/nbt/CompoundTag"),
                            "cb5a3d280f8949d99773755b5e2f551763e1bb4c78f20ee8698b3f73e951629a")
                    && pinnedClass(load("net/minecraft/world/phys/Vec3"),
                            "3b5d585deef551ab59283aded55eae44d1a6ac2a08f5f596088667a329d36624")
                    && pinnedClass(load("net/minecraft/world/item/component/SuspiciousStewEffects$Entry"),
                            "47515bc53ca021b948016900510e88d830ab897fffc0528159af775623f29bc4")
                    && pinnedClass(load("net/minecraft/core/component/DataComponentPatch"),
                            "2888b8f4473bf6de63d59d8381531568f86beb9a20df12c1f764497b479225ff")
                    && pinnedClass(load("net/minecraft/network/codec/StreamCodec$11"),
                            "292702475c42f7a0d7b68da1e84d83bded336c8699d60dcd2f6f850688f915fb")
                    && pinnedClass(load("net/minecraft/network/codec/StreamCodec"),
                            "672b1755d78f5661b0b9a85ad8a9c1d047f93552e33823e2b2e9dbd115b00b95")
                    && pinnedClass(load("net/minecraft/network/codec/StreamCodec$8"),
                            "272b32180e83c5681be756aba4b455d10b8f41fd9b831345ba59059220a9296a")
                    && pinnedClass(load("net/minecraft/network/codec/ByteBufCodecs"),
                            "ba0dd7e4512925b7d3857b0e55349598d95871973fe2c1f95da487e07cc73247")
                    && pinnedClass(load("net/minecraft/network/codec/ByteBufCodecs$26"),
                            "a1b0e11d629a4e3a34a5b1f6effe49fb40e3cb0fd876c104d290a80af9856b45");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Fabric fdcd7c055. Both record components have ResourceKey's inherited
    // Object identity semantics. The byte pins cover all factories, accessors
    // and Object stubs. An arbitrary final record still cannot cross.
    static boolean isBlockItemIdShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/references/BlockItemId";
            Class<?> key = load("net/minecraft/resources/ResourceKey");
            Class<?> identifier = load("net/minecraft/resources/Identifier");
            if (cls != load(owner) || !cls.isRecord() || cls.getSuperclass() != Record.class
                    || cls.getModifiers() != (Modifier.PUBLIC | Modifier.FINAL)
                    || cls.getInterfaces().length != 0 || !isSafeFinalShim(owner)
                    || !pinnedClass(cls, "58046eb7368d8fa30ea0a5a81f8e8b81829d119f822d88afd3dcf3f1ed0912f1")
                    || !isShim(key) || key.getSuperclass() != Object.class
                    || key.getInterfaces().length != 0
                    || key.getMethod("hashCode").getDeclaringClass() != Object.class
                    || key.getMethod("equals", Object.class).getDeclaringClass() != Object.class
                    || !pinnedClass(key, "c5a5405d0f5c74dd16a209f2ebb5d56c23fb0c9efd80539d93899d6e7adae19f")
                    || !isShim(identifier)
                    || !pinnedClass(identifier, "4ba62c19459f0540be61499fdc10469424ca4de7e1ad9a3146828e362aa86eae")
                    || !pinnedClass(load("net/minecraft/core/registries/Registries"),
                            "ff2d9c94d93e272c73872e88deaf191665d7cb14535936b84a76fad1f74af72e")) {
                return false;
            }
            var components = cls.getRecordComponents();
            if (components.length != 2 || cls.getDeclaredFields().length != 2) return false;
            for (int i = 0; i < components.length; i++) {
                String name = i == 0 ? "block" : "item";
                if (!components[i].getName().equals(name) || components[i].getType() != key
                        || cls.getDeclaredField(name).getModifiers() != (Modifier.PRIVATE | Modifier.FINAL)
                        || !shimDeclaresMethod(owner, name, "()" + key.descriptorString())) return false;
            }
            return true;
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Fabric fdcd7c055. The record Type.create makes. Its component stays null: every reader of
    // it is a routed stub.
    static boolean isSelectPropertyTypeShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/client/renderer/item/properties/select/SelectItemModelProperty$Type";
            Class<?> codec = load("com/mojang/serialization/MapCodec");
            if (cls == null || cls != load(owner) || !cls.isRecord() || cls.getSuperclass() != Record.class
                    || !Modifier.isFinal(cls.getModifiers()) || cls.getInterfaces().length != 0
                    || !isSafeFinalShim(owner)
                    || !pinnedClass(cls, "f062deced32ad7b318dfc8398cb3026a3decc9feb145858843f1ede2dcc58a74")) {
                return false;
            }
            var components = cls.getRecordComponents();
            return components.length == 1 && components[0].getName().equals("switchCodec")
                    && components[0].getType() == codec
                    && shimDeclaresMethod(owner, "switchCodec", "()" + codec.descriptorString());
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Fabric fdcd7c055. The exact bytes cover the routed getters,
    // factories and Object methods, and Style's private final color field.
    static boolean isChatValueShim(Class<?> cls) {
        try {
            String owner = internal(cls);
            String digest = switch (owner) {
                case "net/minecraft/network/chat/Style" ->
                        "21e1dbbcdf7cdc6fb876f5b146226c1d7b4cde64b0f54b8631318efcaaedc2d7";
                case "net/minecraft/network/chat/TextColor" ->
                        "845a58f59d7441706e0bb16f5490fb0a654f3a2a6e6e604eb8e011b272b3b330";
                default -> null;
            };
            return digest != null && cls == load(owner) && isSafeFinalShim(owner)
                    && cls.getModifiers() == (Modifier.PUBLIC | Modifier.FINAL)
                    && cls.getSuperclass() == Object.class && cls.getInterfaces().length == 0
                    && pinnedClass(cls, digest)
                    && pinnedClass(load("net/minecraft/ChatFormatting"),
                            "0cccac424d796eb2339c9f36edb807b078142b692a27ff110b606fd82df5d451");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // This is an additional check on the existing MutableComponent
    // carrier before mirroring a stored Style reference into the JVM.
    static boolean isStyledComponentShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/network/chat/MutableComponent";
            return cls == load(owner) && isSafeFinalShim(owner)
                    && pinnedClass(cls, "5ae72b13b7b9300e3bdb358d4538f220ac37f9e95d317f17adae2ad6563a603c")
                    && cls.getDeclaredField("siblings").getModifiers() == (Modifier.PRIVATE | Modifier.FINAL)
                    && cls.getDeclaredField("siblings").getType() == List.class
                    && cls.getDeclaredField("style").getModifiers() == Modifier.PRIVATE
                    && cls.getDeclaredField("style").getType() == load("net/minecraft/network/chat/Style");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // The pinned shim routes every public operation to the model. Its
    // private list holds the exposed sibling references. Keep translation
    // arguments reachable separately, never visible as extra siblings.
    private static final class ComponentLinks extends java.util.AbstractList<Object> {
        private final Object[] siblings;
        private final Object[] arguments;

        ComponentLinks(Object[] siblings, Object[] arguments) {
            this.siblings = siblings;
            this.arguments = arguments;
        }

        @Override public Object get(int index) { return siblings[index]; }
        @Override public int size() { return siblings.length; }
    }

    static List<?> componentLinks(Object[] siblings, Object[] arguments) {
        return new ComponentLinks(siblings, arguments);
    }

    // Fabric fdcd7c055. EntityType remains the superclass of a guarded
    // UnknownClassCarrier. Both interfaces are shims, with only the
    // FeatureElement.isEnabled default. Object equality and hashing are
    // inherited in the game and re-routed by generate() on the carrier.
    static boolean isVanillaEntityTypeSurface() {
        try {
            String owner = "net/minecraft/world/entity/EntityType";
            Class<?> type = load(owner);
            Class<?> fields = load("net/minecraft/world/entity/EntityTypes");
            Class<?> test = load("net/minecraft/world/level/entity/EntityTypeTest");
            Class<?> feature = load("net/minecraft/world/flag/FeatureElement");
            return isShim(type) && isShim(fields) && isShim(test) && isShim(feature)
                    && carrierable(type) && type.getSuperclass() == Object.class
                    && Arrays.equals(type.getInterfaces(), new Class<?>[]{test, feature})
                    && test.getInterfaces().length == 0 && feature.getInterfaces().length == 0
                    && type.getMethod("equals", Object.class).getDeclaringClass() == Object.class
                    && type.getMethod("hashCode").getDeclaringClass() == Object.class
                    && shimDeclaresMethod(owner, "toString", "()Ljava/lang/String;")
                    && shimDeclaresMethod(internal(feature), "isEnabled",
                            "(Lnet/minecraft/world/flag/FeatureFlagSet;)Z")
                    && pinnedClass(type, "1732c819fb7c835e87ea3f82e98eee65341f3a652ca4e55a988df989287ea543")
                    && pinnedClass(fields, "ab0368ea6ccb580ee06a9cb8830b31361fbbcbad09ec04ae5cdbdbc8076db763")
                    && pinnedClass(test, "2cbaf8f0c42918931a041916cfa8375adb173766cd547b4724430ff3a766117b")
                    && pinnedClass(feature, "bc58105190856a2ee756cdb2b797a5793c16688b31b7b06509ea8ba94dbdae46");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Fabric fdcd7c055. Object.toString calls this class's routed hashCode.
    // The two static sets are admitted separately from generic final shims.
    static boolean isFeatureFlagSetShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/world/flag/FeatureFlagSet";
            return cls == load(owner) && isShim(cls)
                    && cls.getModifiers() == (Modifier.PUBLIC | Modifier.FINAL)
                    && cls.getSuperclass() == Object.class && cls.getInterfaces().length == 0
                    && cls.getMethod("toString").getDeclaringClass() == Object.class
                    && shimDeclaresMethod(owner, "equals", "(Ljava/lang/Object;)Z")
                    && shimDeclaresMethod(owner, "hashCode", "()I")
                    && pinnedClass(cls, "fb9d301e2d017a0ceba1059ab66aaa197d515793017968b5c2d17cb9f831c50d")
                    && pinnedClass(load("net/minecraft/world/flag/FeatureFlags"),
                            "288034ac7311cf87055c295c9d63b159fe3561b41ea52491d7a7c806df8571ea");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    private static final String ATTACHMENT = "net/fabricmc/fabric/api/attachment/v1/";
    private static final String ATTACHMENT_BUILDER = ATTACHMENT + "AttachmentRegistry$Builder";
    private static final String ATTACHMENT_TYPE = ATTACHMENT + "AttachmentType";

    /**
     * Whether {@code value} is a live carrier of a host {@code DataComponentType} and of nothing
     * else. A mod's own implementation never is, even of the same interface.
     */
    static boolean componentType(Object value) {
        if (!(value instanceof HostCarrier)) return false;
        Class<?> cls = value.getClass();
        Spec spec = NAME_OWNERS.get(cls.getName());
        Class<?> iface = load("net/minecraft/core/component/DataComponentType");
        return iface != null && spec != null && CACHE.get(spec) == cls && spec.epoch == factsEpoch()
                && spec.superclass == Object.class && spec.interfaces.equals(List.of(iface));
    }

    // Fabric 0.168.0+26.3. The builder has six abstract members. The type
    // declares five abstract getters and one default, isPersistent, routed
    // through the pinned shim. Neither has parents or unguarded inherited
    // behavior. Never accept a mod implementation, even of the same interface.
    private static boolean attachmentCarrier(Object value, boolean builder) {
        try {
            Class<?> cls = value.getClass();
            Spec spec = NAME_OWNERS.get(cls.getName());
            String impl = "net/fabricmc/fabric/impl/attachment/";
            Class<?> iface = load(builder ? ATTACHMENT_BUILDER : ATTACHMENT_TYPE);
            return spec != null && spec.epoch == factsEpoch() && spec.unknownClass
                    && spec.superclass == Object.class && spec.interfaces.equals(List.of(iface))
                    && CACHE.get(spec) == cls && isShim(iface)
                    && iface.isInterface() && iface.getInterfaces().length == 0
                    && pinnedClass(load(ATTACHMENT + "AttachmentRegistry"),
                            "9e181c51ed2aabc7a73616a3726d51cbc4ba1a9cfa2b11847e72d1df18262952")
                    && pinnedClass(load(ATTACHMENT_BUILDER),
                            "5c8ba4b8aa96b2833b9447e48147f001db4ce9a65c00d42ec6df108ee7275341")
                    && pinnedClass(load(ATTACHMENT_TYPE),
                            "66b589b1af29e5b297eef76be0a4428f4d5ff71646e88908271fec8696956da6")
                    && pinnedClass(load(impl + "AttachmentRegistryImpl"),
                            "0d98c33f8aefade485a78ac1568e8aa55f95a4eec67857ebbf781311cbf79665")
                    && pinnedClass(load(impl + "AttachmentRegistryImpl$BuilderImpl"),
                            "1220b851c4c96601eae9032559b39fbfeb195fd737f871fcd700897c82a8ad6c")
                    && pinnedClass(load(impl + "AttachmentTypeImpl"),
                            "225a669cb5e76fcc5ded2dc11fea98313de7e81d00b3b47f713860c60a34bd72")
                    && pinnedClass(load("net/minecraft/resources/Identifier"),
                            "4ba62c19459f0540be61499fdc10469424ca4de7e1ad9a3146828e362aa86eae");
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    static final String RULE_BUILDER = "net/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder";
    static final String BOOLEAN_BUILDER = RULE_BUILDER + "$BooleanRuleBuilder";
    static final String RULE = "net/minecraft/world/level/gamerules/GameRule";
    static final String CATEGORY = RULE + "Category";
    static final String FOR_BOOLEAN = "(Z)L" + BOOLEAN_BUILDER + ";";
    static final String REGISTER_INTEGER = "(Ljava/lang/String;L" + CATEGORY + ";III)L" + RULE + ";";

    // Parent-loaded fdcd7c055 shims only. The pins cover every body, the
    // static field accessors, inherited builder methods and covariant bridges.
    // No unguarded default interface or inherited non-Object methods.
    static boolean isGameRuleShim(Class<?> cls) {
        try {
            if (cls == null || !isShim(cls) || cls.getInterfaces().length != 0
                    || (cls.getModifiers() & ~Modifier.STATIC) != (Modifier.PUBLIC | Modifier.FINAL)
                    || !pinnedClass(load(RULE), "0ad06b847d406b3b6a37498926f0a4b30b9d5cdbf2ad792eeacdef3c2fd270be")) {
                return false;
            }
            if (cls == load(CATEGORY)) {
                return cls.getSuperclass() == Record.class && cls.isRecord()
                        && shimDeclaresMethod(CATEGORY, "toString", "()Ljava/lang/String;")
                        && shimDeclaresMethod(CATEGORY, "equals", "(Ljava/lang/Object;)Z")
                        && shimDeclaresMethod(CATEGORY, "hashCode", "()I")
                        && pinnedClass(cls, "26855a7237d1ac6b1e1c48fa243ad3ae4347b152dac42efe2a9f4c119aa737d8");
            }
            Class<?> base = load(RULE_BUILDER);
            return cls == load(BOOLEAN_BUILDER) && cls.getSuperclass() == base
                    && isShim(base) && base.getSuperclass() == Object.class && base.getInterfaces().length == 0
                    && cls.getMethod("equals", Object.class).getDeclaringClass() == Object.class
                    && cls.getMethod("hashCode").getDeclaringClass() == Object.class
                    && cls.getMethod("toString").getDeclaringClass() == Object.class
                    && pinnedClass(base, "fbb7411f74c6c00ad42e0d80a2c051fc5f4440831981cc82b75b0bb2dac63f80")
                    && pinnedClass(cls, "5ecc9295297d9399c625b10a2b257542876d799d3b9e08186251b9ffffb2fbe0");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // A private array binds the proof to this exact crossing. A normal shim,
    // named call or scalar route can never reuse the proof while it is live.
    private static final ThreadLocal<Object[]> RULE_LITERALS = new ThreadLocal<>();

    static boolean literalRuleOperands(Object[] args) {
        return args != null && RULE_LITERALS.get() == args;
    }

    private static Object literalRuleCall(String owner, String name, String desc, Object[] args) {
        int route = Bridge.declaredRoute(owner, name, desc);
        if (RULE_LITERALS.get() != null) throw Bridge.refuse("nested literal game rule call");
        RULE_LITERALS.set(args);
        try {
            return Bridge.call(route, null, args);
        } finally {
            RULE_LITERALS.remove();
        }
    }

    // Only emitted by ModClassLoader for adjacent constants. Preserve the
    // original verifier descriptor, including the concrete category class.
    public static java.lang.invoke.CallSite literalRuleSite(MethodHandles.Lookup caller, String name, MethodType type)
            throws ReflectiveOperationException {
        String desc = type.descriptorString();
        String owner;
        if (!(caller.lookupClass().getClassLoader() instanceof ModClassLoader)
                || !caller.hasFullPrivilegeAccess() || !isGameRuleShim(load(CATEGORY))) {
            throw Bridge.refuse("unverified game rule site");
        }
        if (name.equals("forBoolean") && desc.equals(FOR_BOOLEAN)
                && type.returnType() == load(BOOLEAN_BUILDER) && isGameRuleShim(type.returnType())) {
            owner = RULE_BUILDER;
        } else if (name.equals("registerInteger") && desc.equals(REGISTER_INTEGER)
                && type.parameterType(1) == load(CATEGORY) && type.returnType() == load(RULE)
                && pinnedIntegerOwner()) {
            owner = RULE + "s";
        } else {
            throw Bridge.refuse("unverified game rule call");
        }
        var lookup = MethodHandles.lookup();
        lookup.ensureInitialized(load(owner));
        var target = lookup.findStatic(Carriers.class, "literalRuleCall",
                MethodType.methodType(Object.class, String.class, String.class, String.class, Object[].class));
        return new java.lang.invoke.ConstantCallSite(target.bindTo(owner).bindTo(name).bindTo(desc)
                .asCollector(Object[].class, type.parameterCount()).asType(type));
    }

    private static boolean pinnedIntegerOwner() {
        try {
            Class<?> rules = load(RULE + "s");
            return isShim(rules)
                    && pinnedClass(rules, "4fb6737afa1ff4c384bb9295978316f512fd7c4100a588aa4edc9a35539f5886");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Storage for a counted placeholder only. The two package-private methods
    // a generated subclass cannot override are routed receiver stubs. Every
    // public method (including the Holder defaults and Object methods) can be
    // overridden by Placeholders. No constructor or Direct instance is used.
    static boolean isHolderPlaceholderBase() {
        try {
            String owner = "net/minecraft/core/Holder";
            Class<?> holder = load(owner);
            Class<?> ref = load(owner + "$Reference");
            Class<?> direct = load(owner + "$Direct");
            return isShim(holder) && isShim(ref) && isShim(direct)
                    && holder.isInterface() && holder.isSealed() && holder.getInterfaces().length == 0
                    && Set.of(holder.getPermittedSubclasses()).equals(Set.of(ref, direct))
                    && carrierable(ref) && ref.getSuperclass() == Object.class
                    && Arrays.equals(ref.getInterfaces(), new Class<?>[]{holder})
                    && shimDeclaresMethod(owner + "$Reference", "bindKey",
                            "(Lnet/minecraft/resources/ResourceKey;)V")
                    && shimDeclaresMethod(owner + "$Reference", "bindTags", "(Ljava/util/Collection;)V")
                    && pinnedClass(holder, "2478d638eabd42b7e1d6abd2d2467ab4aa00580c061980390de3a4b9f3d75642")
                    && pinnedClass(ref, "a47cf208e0268c527c918a035598290520928ce69a9eb6777216240e2bdfde34")
                    && pinnedClass(direct, "3adfa037af997e97724871f278513d9d6db88158767d7643168c5435e5898e4b");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /** Only Bees.EMPTY crosses. The record component is read through the routed accessor. */
    static boolean isEmptyBeesShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/world/item/component/Bees";
            Class<?> tooltip = load("net/minecraft/world/item/component/TooltipProvider");
            return cls == load(owner) && isSafeFinalShim(owner) && cls.isRecord()
                    && cls.getSuperclass() == Record.class
                    && cls.getInterfaces().length == 1 && cls.getInterfaces()[0] == tooltip
                    && pinnedClass(cls, "113b4af664fb2674fbc7ae6c96a1fee42b54b941da964d55e76da7946ab09e83")
                    && pinnedClass(tooltip, "a45261d985b5c3ad8359a569aef89a2466b03921d2b8cee3ac73e565f502f746");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    static boolean isEmptyPatchShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/core/component/DataComponentPatch";
            return cls == load(owner) && cls.getSuperclass() == Object.class
                    && cls.getInterfaces().length == 0 && isSafeFinalShim(owner)
                    && pinnedClass(cls, "2888b8f4473bf6de63d59d8381531568f86beb9a20df12c1f764497b479225ff");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /**
     * Fabric fdcd7c055. The records behind InteractionResult's six constants, by the bytes of the
     * class and of the one interface it implements. Success's two components are read only
     * through its routed accessors, so its own fields stay null.
     */
    static boolean isInteractionResultShim(Class<?> cls) {
        try {
            String owner = internal(cls);
            String digest = switch (owner) {
                case "net/minecraft/world/InteractionResult$Success" ->
                        "a3ee96e996057ca5c31be34b4ff2e9380e76fbe3b54096819562dc417c9f3de4";
                case "net/minecraft/world/InteractionResult$Fail" ->
                        "d809dfb2c67361db3baf92e5216bedc09d9a1d283d2185cc3e350eadb56ef904";
                case "net/minecraft/world/InteractionResult$Pass" ->
                        "90f7e6e2af2b44ab3c0688c8b283d31b5bb2d49eecc790bfef4f4f0aa32b108e";
                case "net/minecraft/world/InteractionResult$TryEmptyHandInteraction" ->
                        "ce036a0ab7904309f1bf047ba9ebc60cea40a0fb25255a9dca69e60a6dd69c57";
                default -> null;
            };
            Class<?> result = load("net/minecraft/world/InteractionResult");
            return digest != null && cls == load(owner) && isSafeFinalShim(owner)
                    && cls.isRecord() && cls.getSuperclass() == Record.class
                    && cls.getInterfaces().length == 1 && cls.getInterfaces()[0] == result
                    && pinnedClass(cls, digest)
                    && pinnedClass(result,
                            "fb099537a5fc2df31d5ebc7f2ec9a4bb5c2b5614d1fab176476b5e68cfb1e47f");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /**
     * The class of the static finals of {@code ToolMaterial} ({@code WOOD} to {@code NETHERITE}).
     * No field of such an object is set: every accessor and Object method is a routed stub.
     */
    static boolean isToolMaterialShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/world/item/ToolMaterial";
            return cls == load(owner) && isSafeFinalShim(owner)
                    && cls.isRecord() && cls.getSuperclass() == Record.class
                    && cls.getInterfaces().length == 0
                    && pinnedClass(cls, "63336fba6d392e33d78c78d459313deffb1f2878957b32d3603bf313a2122f59");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /**
     * The class of {@code BlockItemStateProperties.EMPTY} and of what its {@code with} makes. The
     * {@code properties} field stays null: every reader of it is a routed stub.
     */
    static boolean isBlockItemStatePropertiesShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/world/item/component/BlockItemStateProperties";
            Class<?> tooltip = load("net/minecraft/world/item/component/TooltipProvider");
            return cls == load(owner) && isSafeFinalShim(owner)
                    && cls.isRecord() && cls.getSuperclass() == Record.class
                    && cls.getInterfaces().length == 1 && cls.getInterfaces()[0] == tooltip
                    && pinnedClass(cls, "f27d40313356ecd3814a12f438d2f3e68f00e604be27cd5c72320a3276e4599b")
                    && pinnedClass(tooltip, "a45261d985b5c3ad8359a569aef89a2466b03921d2b8cee3ac73e565f502f746");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /**
     * A final {@code CustomData} with no interface, whose {@code Object} methods are all bridge
     * stubs. Its {@code tag} field stays null: every reader of it is a stub too.
     */
    static boolean isCustomDataShim(Class<?> cls) {
        String owner = "net/minecraft/world/item/component/CustomData";
        return cls != null && cls == load(owner) && cls.getSuperclass() == Object.class
                && cls.getInterfaces().length == 0 && isSafeFinalShim(owner);
    }

    /** Only the pinned Fabric json(String) factory and constructor can set these final fields. */
    static boolean isJsonConverterShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/resources/FileToIdConverter";
            if (cls != load(owner) || !cls.isRecord() || cls.getSuperclass() != Record.class
                    || cls.getModifiers() != (Modifier.PUBLIC | Modifier.FINAL)
                    || cls.getInterfaces().length != 0 || !isSafeFinalShim(owner)
                    || !pinnedClass(cls, "58b1046ad9e413309fb0baf8b8e65d44d690281f52d0bcd682814106fcf4b132")
                    || !Modifier.isStatic(cls.getDeclaredMethod("json", String.class).getModifiers())
                    || !shimDeclaresMethod(owner, "<init>", "(Ljava/lang/String;Ljava/lang/String;)V")) return false;
            var components = cls.getRecordComponents();
            String[] names = { "prefix", "extension" };
            if (components.length != names.length) return false;
            for (int i = 0; i < names.length; i++) {
                var field = cls.getDeclaredField(names[i]);
                if (!components[i].getName().equals(names[i]) || components[i].getType() != String.class
                        || field.getType() != String.class || field.getModifiers() != (Modifier.PRIVATE | Modifier.FINAL)
                        || !shimDeclaresMethod(owner, names[i], "()Ljava/lang/String;")) return false;
            }
            return true;
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /** The two Items roots and records initialized by the canonical shim constructor. */
    static boolean isColorCollectionShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/world/level/block/ColorCollection";
            if (cls != load(owner) || cls.getSuperclass() != Record.class || !cls.isRecord()
                    || cls.getModifiers() != (Modifier.PUBLIC | Modifier.FINAL)
                    || cls.getInterfaces().length != 0 || !isSafeFinalShim(owner)
                    || !pinnedClass(cls, "28728b31307253f66432bae8f8f3b875e6ff74ff2e895dfd2e160d06679b4083")
                    || !shimDeclaresMethod(owner, "<init>", "(" + "Ljava/lang/Object;".repeat(16) + ")V")
                    || !shimDeclaresMethod(owner, "forEach", "(Ljava/util/function/Consumer;)V")) return false;
            var components = cls.getRecordComponents();
            String[] names = { "white", "orange", "magenta", "lightBlue", "yellow", "lime", "pink", "gray",
                    "lightGray", "cyan", "purple", "blue", "brown", "green", "red", "black" };
            if (components.length != names.length) return false;
            for (int i = 0; i < names.length; i++) {
                var field = cls.getDeclaredField(names[i]);
                if (!components[i].getName().equals(names[i]) || components[i].getType() != Object.class
                        || field.getType() != Object.class || field.getModifiers() != (Modifier.PRIVATE | Modifier.FINAL)
                        || !shimDeclaresMethod(owner, names[i], "()Ljava/lang/Object;")) return false;
            }
            Class<?> items = load("net/minecraft/world/item/Items");
            if (!isShim(items) || !pinnedClass(items,
                    "c989ba652f1491a048ce8c04c57fcdbe4bb20ebffa5711b672297033857d3ce3")) return false;
            for (String name : new String[] { "DYED_SHULKER_BOX", "DYED_BUNDLE" }) {
                var field = items.getDeclaredField(name);
                if (field.getType() != cls
                        || field.getModifiers() != (Modifier.PUBLIC | Modifier.STATIC | Modifier.FINAL)) return false;
            }
            return true;
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // The anonymous Codec overload is distinct from the adjacent MapCodec, whose
    // superclass has additional state. Pin the owner, concrete class and every source
    // of a non-shim default method before admitting this one class.
    static boolean isCompressedCodecShim(Class<?> cls) throws Exception {
        String owner = "net/minecraft/util/ExtraCodecs$2";
        Class<?> outer = load("net/minecraft/util/ExtraCodecs");
        Class<?> codec = load("com/mojang/serialization/Codec");
        Class<?> encoder = load("com/mojang/serialization/Encoder");
        Class<?> decoder = load("com/mojang/serialization/Decoder");
        if (cls == null || cls != load(owner) || !isShim(cls) || !isShim(outer)
                || cls.getClassLoader() != Carriers.class.getClassLoader()
                || cls.getSuperclass() != Object.class || cls.getNestHost() != outer
                || !Arrays.equals(cls.getInterfaces(), new Class<?>[]{codec})
                || !pinnedClass(outer, "0a539c7381fdf89200466117e5e908ae43b5b2272eed689e71f4f27e546c95fb")
                || !pinnedClass(codec, "e484b1e2e712891e207a1f8f2f7a0d908544e9dfd30b19f7460045654727dc00")
                || !pinnedClass(encoder, "5c60d11f6e76c3f96f70ac03be84ed37006e9cd17d9ffe8c6f0dbd246e7dcb82")
                || !pinnedClass(decoder, "51e1a2e002a4a3ba6ddb388a86a81e1bbd406dae52eb08a299fea2928bec4ee0"))
            return false;

        // Class.getEnclosingMethod would also link unrelated authlib descriptors on
        // ExtraCodecs. Read just the enclosing method of the verified shim instead.
        try (var stream = cls.getResourceAsStream("/" + owner + ".class")) {
            if (stream == null) return false;
            byte[] bytes = stream.readAllBytes();
            byte[] digest = java.security.MessageDigest.getInstance("SHA-256").digest(bytes);
            if (!java.util.HexFormat.of().formatHex(digest).equals(
                    "6d6463fddb2bbdaafcefff98ee602026e087dfa08c5e04cf504a774648daa355")) return false;
            var enclosing = ClassFile.of().parse(bytes)
                    .findAttribute(java.lang.classfile.Attributes.enclosingMethod()).orElseThrow();
            String c = codec.descriptorString();
            if (!enclosing.enclosingClass().asInternalName().equals(internal(outer))
                    || !enclosing.enclosingMethodName().orElseThrow().equalsString("orCompressed")
                    || !enclosing.enclosingMethodType().orElseThrow().equalsString("(" + c + c + ")" + c)) return false;
        }
        if (cls.getDeclaredFields().length != 2 || !cls.getDeclaredConstructor(Marker.class).isSynthetic()
                || cls.getMethod("equals", Object.class).getDeclaringClass() != Object.class
                || cls.getMethod("hashCode").getDeclaringClass() != Object.class) return false;
        for (String name : List.of("val$normal", "val$compressed")) {
            Field f = cls.getDeclaredField(name);
            if (f.getType() != codec || f.getModifiers() != (ACC_SYNTHETIC | ACC_FINAL)) return false;
        }
        String ops = "Lcom/mojang/serialization/DynamicOps;";
        String result = "Lcom/mojang/serialization/DataResult;";
        Set<String> routed = new HashSet<>(Set.of(TO_STRING,
                "encode(Ljava/lang/Object;" + ops + "Ljava/lang/Object;)" + result,
                "decode(" + ops + "Ljava/lang/Object;)" + result));
        for (Method method : cls.getMethods()) {
            Class<?> source = method.getDeclaringClass();
            if (Modifier.isStatic(method.getModifiers()) || source == Object.class) continue;
            if (source == cls) {
                String desc = descriptor(method);
                if (!routed.remove(method.getName() + desc)
                        || !shimDeclaresMethod(owner, method.getName(), desc)) return false;
            } else if (!method.isDefault() || (source != codec && source != encoder && source != decoder)) {
                return false;
            }
        }
        return routed.isEmpty();
    }

    // Admission for *capturing* an already-counted index lookup. No key is hashed,
    // resolved or compared, and no user-controlled List implementation is called.
    private static boolean deferEnumLookup(Object list) {
        if (list == null || list.getClass() != Arrays.asList().getClass()) return false;
        Object[] values = ((List<?>) list).toArray();
        if (values.length == 0 || !(values[0] instanceof Enum<?> first)) return false;
        Class<?> type = first.getDeclaringClass();
        for (int i = 0; i < values.length; i++) {
            if (!(values[i] instanceof Enum<?> value) || value.getDeclaringClass() != type
                    || value.ordinal() != i || Placeholders.isPlaceholder(value)) return false;
        }
        try {
            Class<?> util = load("net/minecraft/util/Util");
            Class<?> extra = load("net/minecraft/util/ExtraCodecs");
            return Driver.loader != null && isShim(util) && isShim(extra)
                    && Driver.classFor("net/minecraft/util/Util") == util
                    && Driver.classFor("net/minecraft/util/ExtraCodecs") == extra
                    && pinnedClass(util, "0ee68ee0e4f15f7d7d61166a5bdd0b7487dcce487b77eebe47876a634c64f715")
                    && pinnedClass(extra, "0a539c7381fdf89200466117e5e908ae43b5b2272eed689e71f4f27e546c95fb")
                    && pinnedClass(load("com/mojang/serialization/Codec"),
                            "e484b1e2e712891e207a1f8f2f7a0d908544e9dfd30b19f7460045654727dc00")
                    && pinnedClass(load("com/mojang/serialization/Encoder"),
                            "5c60d11f6e76c3f96f70ac03be84ed37006e9cd17d9ffe8c6f0dbd246e7dcb82")
                    && pinnedClass(load("com/mojang/serialization/Decoder"),
                            "51e1a2e002a4a3ba6ddb388a86a81e1bbd406dae52eb08a299fea2928bec4ee0");
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    /**
     * Only a live generated carrier of the exact WorldVersion interface can take the
     * immediate pack query path. Leave nulls and mod implementations on their own path
     * before the calling loader resolves the PackFormat consumer.
     */
    public static boolean isPackVersionReceiver(Object version, Object type, Class<?> world) {
        return type instanceof Enum<?> pack && isWorldVersionReceiver(version, world)
                && pack.getDeclaringClass() == load("net/minecraft/server/packs/PackType");
    }

    public static boolean isWorldVersionReceiver(Object version, Class<?> world) {
        if (!(version instanceof UnknownClassCarrier)) return false;
        Class<?> carrier = version.getClass();
        Spec spec = NAME_OWNERS.get(carrier.getName());
        return spec != null && CACHE.get(spec) == carrier && spec.unknownClass
                && spec.superclass == Object.class && spec.interfaces.size() == 1
                && spec.epoch == factsEpoch() && world == spec.interfaces.getFirst()
                && world == load("net/minecraft/WorldVersion");
    }

    /** Recheck after class loading. A negative result runs the original two instructions. */
    public static int packFormatComponent(Object version, Object type, Class<?> format, boolean minor) {
        Class<?> world = load("net/minecraft/WorldVersion");
        if (!isPackVersionReceiver(version, type, world)
                || format != load("net/minecraft/server/packs/metadata/pack/PackFormat")) return -1;
        Enum<?> pack = (Enum<?>) type;
        if (!packShims(world, pack.getDeclaringClass(), format, pack)) return -1;
        return packComponent(version, pack, minor);
    }

    private static boolean pinnedVersionClass(Class<?> type, String name, String digest) {
        try {
            return type != null && type == load(name) && isShim(type) && pinnedClass(type, digest);
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    private static boolean pinnedWorldVersion(Class<?> world) {
        return pinnedVersionClass(world, "net/minecraft/WorldVersion",
                "c070e2b7f9ae7ef8f533639e45d3af63dae248375752299c99e1f8f9e3281ae9");
    }

    private static final String DETECTED_VERSION_SHIM =
            "8a2d70236a28bee6d32e8d2fdae2718473e9913a3d9ef3c4c5e160cbcea3afbb";

    /** The fallback record carries this literal name even in a release installation.
     * Its random id, creation time and object identity never cross this path. */
    public static String builtInVersionName(Class<?> detected, Class<?> world) {
        if (!pinnedWorldVersion(world) || !pinnedVersionClass(detected, "net/minecraft/DetectedVersion",
                DETECTED_VERSION_SHIM)) return null;
        return exactVersionQuery(null) ? "Development Version" : null;
    }

    /**
     * The adjoining {@code DetectedVersion.tryDetectVersion().name()} off the dispatch thread. Null
     * leaves both calls, which the dispatch thread always makes.
     */
    public static String detectedVersionName(Class<?> detected, Class<?> world) {
        if (!Bridge.offDispatch() || !pinnedWorldVersion(world)
                || !pinnedVersionClass(detected, "net/minecraft/DetectedVersion", DETECTED_VERSION_SHIM)) return null;
        return WorkerAnswers.detectedVersionName();
    }

    public static int worldDataVersion(Object version, Class<?> data) {
        Class<?> world = load("net/minecraft/WorldVersion");
        if (!isWorldVersionReceiver(version, world) || !pinnedWorldVersion(world)
                || !pinnedVersionClass(data, "net/minecraft/world/level/storage/DataVersion",
                        "31f247b17607f204aae7f36cbc8827148803e82971306db16339cdd2e46f13ca")) return -1;
        return exactVersionQuery(version) ? 5023 : -1;
    }

    private static native boolean exactVersionQuery(Object current);

    private static native int packComponent(Object version, Object pack, boolean minor);

    private static boolean packShims(Class<?> world, Class<?> packs, Class<?> format, Enum<?> pack) {
        try {
            // Pinned Fabric fdcd7c055. The interface, enum initializer and record accessors
            // must all belong to the audited release. No PackFormat allocation is admitted.
            if (!isShim(world) || !isShim(packs) || !isShim(format)
                    || !pinnedClass(world, "c070e2b7f9ae7ef8f533639e45d3af63dae248375752299c99e1f8f9e3281ae9")
                    || !pinnedClass(packs, "8218e4a51a1d2482506170c7ec63ea424053b93a5f46b1d61b50d179bf9fed44")
                    || !pinnedClass(format, "38f035679c10ce99279a8147203658397b35fcbcf2d2355f734f11107e9b84d4")
                    || !world.isInterface() || !packs.isEnum() || !format.isRecord()
                    || !Modifier.isFinal(format.getModifiers())
                    || !shimDeclaresMethod(internal(world), "packVersion",
                            "(Lnet/minecraft/server/packs/PackType;)Lnet/minecraft/server/packs/metadata/pack/PackFormat;")
                    || !shimDeclaresMethod(internal(format), "major", "()I")
                    || !shimDeclaresMethod(internal(format), "minor", "()I")) return false;
            Method producer = world.getDeclaredMethod("packVersion", packs);
            if (!Modifier.isAbstract(producer.getModifiers()) || !Modifier.isPublic(producer.getModifiers())
                    || producer.getReturnType() != format) return false;
            return switch (pack.ordinal()) {
                case 0 -> pack.name().equals("CLIENT_RESOURCES")
                        && packs.getField("CLIENT_RESOURCES").get(null) == pack;
                case 1 -> pack.name().equals("SERVER_DATA")
                        && packs.getField("SERVER_DATA").get(null) == pack;
                default -> false;
            };
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    // A Java new Builder() uses the shim itself, including the private fields ShimGen
    // kept. Validate the writable shape before the bridge attaches the same two roots.
    static boolean isDataBuilderShim(Class<?> base) {
        try {
            if (base != load("net/minecraft/core/component/DataComponentType$Builder")
                    || !isShim(base)
                    || !pinnedClass(base, "e815e72aa566b8c842eabbbd0a80ddf6a52756f3eddf34f939b1ddcfbfca0ba6")) return false;
            var codec = base.getDeclaredField("codec");
            var stream = base.getDeclaredField("streamCodec");
            return codec.getModifiers() == Modifier.PRIVATE && stream.getModifiers() == Modifier.PRIVATE
                    && codec.getType() == load("com/mojang/serialization/Codec")
                    && stream.getType() == load("net/minecraft/network/codec/StreamCodec");
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    // fdcd7c055. Pin the entire shim hierarchy, including inherited
    // listener interfaces. Only Object and Record are outside the shims.
    static boolean isServerObjectShim(Class<?> cls) {
        try {
            if (cls != load(internal(cls))) return false;
            return switch (internal(cls)) {
                case "net/minecraft/world/level/storage/LevelResource" ->
                    isSafeFinalShim(internal(cls))
                    && pinnedClass(cls, "dbcc5e299f6aeeb861ea7b4fd5a4776a4b408c8003155767b4ba4f7f20107a13");
                case "net/minecraft/server/players/ServerOpList" ->
                    pinnedClass(load("net/minecraft/server/players/ServerOpList"), "f442e203fd5b23c8a2b874f87581a8493e0917230fc1565988411dbd8da34994")
                    && pinnedClass(load("net/minecraft/server/players/StoredUserList"), "cd71f48fb1a3ed4a3f7dace919d4c154ff5f92c42a76343b286ca1671d22cbd6");
                case "net/minecraft/server/packs/resources/MultiPackResourceManager" ->
                    pinnedClass(load("net/minecraft/server/packs/resources/MultiPackResourceManager"), "b65402d54ed4aa688742ce143a5d97f67b1c94ae3d3d52294b62d37fead1a9fc")
                    && pinnedClass(load("net/minecraft/server/packs/resources/CloseableResourceManager"), "5b2b1e10529a645574311c0849f76ee12211cbdfcabd9f0bc018811aa49270a6")
                    && pinnedClass(load("net/minecraft/server/packs/resources/ResourceManager"), "aff435254f306151998e0ca88fea548acd602aa3bb6ecc17331fe9f086c75f31")
                    && pinnedClass(load("net/minecraft/server/packs/resources/ResourceProvider"), "34a9a83abcca2b871468796e4eef9776d6aa8b4d2dd81d3a04968e448a7a78d1");
                case "net/minecraft/server/ServerScoreboard" ->
                    pinnedClass(load("net/minecraft/server/ServerScoreboard"), "912ed3bc85467a17a17c01c1d359a26fac67cd017f753669497b94b42c1b2331")
                    && pinnedClass(load("net/minecraft/world/scores/Scoreboard"), "96c1296e0b45f706e97534f8838d3d7d6460f4725ba87634b15be556ac5ee67e");
                case "net/minecraft/server/network/ServerGamePacketListenerImpl" ->
                    pinnedClass(load("net/minecraft/server/network/ServerGamePacketListenerImpl"), "72358fa4506a4c6d2229f8e32a8f03c91a427dc370d39ac1704a96df30163566")
                    && pinnedClass(load("net/minecraft/server/network/ServerCommonPacketListenerImpl"), "acbedc75d53a662e8f831974b2c18b7bf1a4695f73580117eb9afed446706607")
                    && pinnedClass(load("net/minecraft/network/protocol/common/ServerCommonPacketListener"), "8267886a1ccbf81bdde65aa3574d0e0baa32c892f37771a94a5091dfe21ef552")
                    && pinnedClass(load("net/minecraft/network/protocol/cookie/ServerCookiePacketListener"), "1d6120d58aa66f719588d1186dcefa7018162993ac5b4a094390d8c4fdace81b")
                    && pinnedClass(load("net/minecraft/network/protocol/game/ServerPacketListener"), "ac70042a1c907374560d1ca4567b9d8508f77018628b8705a1fd3a2c273aa8c7")
                    && pinnedClass(load("net/minecraft/network/ServerboundPacketListener"), "9ef128f79489cebf54e10ac0c09dcaa71601678827b89e8ac237792adcb80988")
                    && pinnedClass(load("net/minecraft/network/PacketListener"), "3d9b41e9250e031dba2ce9e009af2c6e8042a7807fb66e9d28deae8cab9a5872")
                    && pinnedClass(load("net/fabricmc/fabric/api/networking/v1/context/PacketContextProvider"), "0a2499f4c2de39c9f7f495f2fc11405741882c7310ce58a3bb1c3ec2dbc790d2")
                    && pinnedClass(load("net/minecraft/network/protocol/game/ServerGamePacketListener"), "31a93f036655ad1d17212b0b49e953fac068281032c798e94171d9820e759f40")
                    && pinnedClass(load("net/minecraft/network/protocol/ping/ServerPingPacketListener"), "30927891616d3b9cbec7e539fe011f24f6dae736ed64d5e3aed16aac723d8727")
                    && pinnedClass(load("net/minecraft/server/network/ServerPlayerConnection"), "8f1858ac0d3e0dc9dd195d68cfc4bffd0502c931fb93ef6ed44d619a6be4482e")
                    && pinnedClass(load("net/minecraft/network/TickablePacketListener"), "ab38214818d7b72e88fb571bfc2e8425a94f9ff1532812457e5139039c152501");
                // One running command's source (bridge/command_source.rs): Object and these four
                // interfaces are its whole hierarchy.
                case "net/minecraft/commands/CommandSourceStack" ->
                    pinnedClass(load("net/minecraft/commands/CommandSourceStack"), "8161302b9b64443a5ace9aad6c2edbbdca34d732c8d90bf966fb4d1583835f5f")
                    && pinnedClass(load("net/minecraft/commands/SharedSuggestionProvider"), "72580d123c1f6be67e848b74035690f567ba1974ec74eb91d716fa9a58216d6e")
                    && pinnedClass(load("net/minecraft/server/permissions/PermissionSetSupplier"), "b6c5b9ab1ecad34823017fc5a840f5123d080fef49feca6d9ffda233aff13de5")
                    && pinnedClass(load("net/minecraft/commands/ExecutionCommandSource"), "edaa1842d7883e72b0a3b20927d2351774e7a4bf8656084cb9326d913d41555b")
                    && pinnedClass(load("net/fabricmc/fabric/api/permission/v1/PermissionContextOwner"), "7899779423abe0e7daecb785f65834d6f182bd18977b93406cbf1b677be575ab");
                // One player life's Player.abilities (server_objects::ABILITIES): extends Object,
                // no interfaces, no Object overrides in 26.3, so its own bytes are the whole surface.
                case "net/minecraft/world/entity/player/Abilities" ->
                    pinnedClass(load("net/minecraft/world/entity/player/Abilities"), "b122b55c03c944ecd937dd384260ab1f17e07bcd8df0efec3673eefbb8db41ac");
                default -> false;
            };
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // The stack of an attacked item frame (Rust State::exact_game_class). 26.3's ItemStack is
    // final, extends Object and overrides toString alone, so equals and hashCode are identity.
    // A default of an interface that is no shim would run outside the bridge.
    static boolean isItemStackShim(Class<?> cls) {
        try {
            syncEpoch();
            String name = "net/minecraft/world/item/ItemStack";
            if (cls != load(name) || !isShim(cls) || !Modifier.isFinal(cls.getModifiers())
                    || cls.getSuperclass() != Object.class
                    || !shimDeclaresMethod(name, "isEmpty", "()Z")
                    || !shimDeclaresMethod(name, "toString", "()Ljava/lang/String;")) return false;
            for (Class<?> type : allInterfaces(cls)) {
                if (!isShim(type)) return false;
            }
            return true;
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Generated Fabric fdcd7c055. Pin the declaring classes of both stubs whose
    // intermediate JVM crossing the adjacent codec setter can omit.
    // Tags match set_component_codec. An unverified source takes the original instructions.
    static int componentCodecSource(Class<?> base, Class<?> owner) {
        try {
            if (!isDataBuilderShim(base) || !isShim(owner)) return -1;
            String name = internal(owner);
            return switch (name) {
                case "net/minecraft/core/UUIDUtil" -> owner == load(name)
                        && pinnedClass(owner, "795e2a3acad96a278f3377608739855860365435a85607ca66bbd06022a3d0de") ? 0 : -1;
                case "net/minecraft/world/item/component/CustomData" -> owner == load(name)
                        && pinnedClass(owner, "53ec21b33a8695fabf7f5efa4a56603fd3c63d54b697b83c333e3b18893d541b") ? 1 : -1;
                case "net/minecraft/nbt/CompoundTag" -> owner == load(name)
                        && pinnedClass(owner, "cb5a3d280f8949d99773755b5e2f551763e1bb4c78f20ee8698b3f73e951629a") ? 2 : -1;
                case "net/minecraft/world/level/block/state/BlockState" -> owner == load(name)
                        && pinnedClass(owner, "2791c794824fbbbc2a0b788758a62c17c423c54b2ee5ba76d40252d78e5e71b7") ? 4 : -1;
                case "net/minecraft/world/item/component/ItemContainerContents" -> owner == load(name)
                        && pinnedClass(owner, "ad0b59b0459ca04f175660d1e3bf827f26ca5aa925ebd0cf4ba4edce90ff18d8") ? 5 : -1;
                default -> -1;
            };
        } catch (Exception | LinkageError unavailable) {
            return -1;
        }
    }

    static boolean pinnedClass(Class<?> cls, String expected) throws Exception {
        if (cls == null || cls.getClassLoader() != Carriers.class.getClassLoader()) return false;
        try (var stream = cls.getResourceAsStream("/" + internal(cls) + ".class")) {
            if (stream == null) return false;
            var digest = java.security.MessageDigest.getInstance("SHA-256").digest(stream.readAllBytes());
            return java.util.HexFormat.of().formatHex(digest).equals(expected);
        }
    }

    /**
     * Strict structural audit for a {@code final} concrete shim class (used by verification tests
     * and full-surface scans, never as an un-allowlisted runtime fallback):
     * <ul>
     *   <li>{@code final}, non-interface, non-enum shim in {@code Facts};</li>
     *   <li>every superclass up to {@code Object} is a shim or {@code java.lang.Record};</li>
     *   <li>all three of {@code toString}, {@code equals}, and {@code hashCode} are declared in
     *       {@code Facts} on a shim in its superclass chain (proving {@code ShimGen} generated
     *       {@code Bridge.call} stubs rather than inheriting {@code Object} or javac
     *       {@code ObjectMethods});</li>
     *   <li>every non-shim interface {@code default} method is overridden by a {@code Facts}
     *       bridge stub on its shim superclass chain.</li>
     * </ul>
     */
    static boolean isSafeFinalShim(String internalName) {
        try {
            syncEpoch();
            Class<?> cls = load(internalName);
            if (cls == null || cls.isInterface() || cls.isEnum()
                    || !Modifier.isFinal(cls.getModifiers()) || !isShim(cls)) {
                return false;
            }
            for (Class<?> s = cls.getSuperclass(); s != null && s != Object.class; s = s.getSuperclass()) {
                if (s == Record.class) continue;
                if (!isShim(s)) return false;
            }
            if (!shimChainDeclares(cls, "toString", "()Ljava/lang/String;")
                    || !shimChainDeclares(cls, "equals", "(Ljava/lang/Object;)Z")
                    || !shimChainDeclares(cls, "hashCode", "()I")) {
                return false;
            }
            for (Class<?> iface : allInterfaces(cls)) {
                if (isShim(iface)) continue;
                for (Method m : iface.getDeclaredMethods()) {
                    int mod = m.getModifiers();
                    if (m.isDefault() && !Modifier.isStatic(mod) && !Modifier.isPrivate(mod)) {
                        if (!shimChainDeclares(cls, m.getName(), descriptor(m))) {
                            return false;
                        }
                    }
                }
            }
            return true;
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /**
     * Called by Rust ({@code bridge/mod.rs::encode_value}): allocate a carrier for a host value
     * whose declared return type is {@code declaredInternal} and whose guaranteed supertypes (from
     * {@code HostRef::declared_types}) are {@code extraTypesInternal}. Returns {@code null} when
     * no carrier may be generated (e.g. a final/sealed type or an arbitrary concrete non-shim
     * class), so the bridge falls back or refuses with {@code no shim class}.
     *
     * <p>Never throws and never calls a native: Rust holds the bridge lock across this call.
     */
    static Object make(String declaredInternal, boolean declaredIsShim,
            String[] extraTypesInternal, boolean[] extraIsShim, boolean unknownClass) {
        try {
            long epoch = syncEpoch();
            Class<?> declared = load(declaredInternal);
            if (declared == null || !carrierable(declared)) return null;

            Class<?> superclass;
            if (!declared.isInterface()) {
                // B3: never subclass arbitrary concrete non-shim/JDK classes (no $$Impl wildcard).
                if (declared != Object.class && !declaredIsShim) {
                    return null;
                }
                superclass = declared;
            } else {
                superclass = Object.class;
            }

            List<Class<?>> rawIfaces = new ArrayList<>();
            if (declared.isInterface()) {
                rawIfaces.add(declared);
            }

            if (extraTypesInternal != null && extraIsShim != null) {
                int n = Math.min(extraTypesInternal.length, extraIsShim.length);
                for (int i = 0; i < n; i++) {
                    String name = extraTypesInternal[i];
                    if (name == null || name.isEmpty()) continue;
                    Class<?> cand = load(name);
                    if (cand == null || !carrierable(cand)) continue;
                    if (!cand.isInterface()) {
                        if (extraIsShim[i] && declared.isAssignableFrom(cand)
                                && superclass.isAssignableFrom(cand)) {
                            superclass = cand;
                        }
                    } else if (declared == Object.class || declared.isInterface()
                            || declared.isAssignableFrom(cand)) {
                        rawIfaces.add(cand);
                    }
                }
            }

            // Prune interfaces already implemented by superclass or by a more specific interface.
            List<Class<?>> keptIfaces = new ArrayList<>();
            for (int i = 0; i < rawIfaces.size(); i++) {
                Class<?> iface = rawIfaces.get(i);
                if (iface.isAssignableFrom(superclass)) continue;
                boolean redundant = false;
                for (int j = 0; j < rawIfaces.size(); j++) {
                    if (i == j) continue;
                    Class<?> other = rawIfaces.get(j);
                    if (other == iface) {
                        if (j < i) {
                            redundant = true;
                            break;
                        }
                    } else if (iface.isAssignableFrom(other)) {
                        redundant = true;
                        break;
                    }
                }
                if (!redundant) {
                    keptIfaces.add(iface);
                }
            }

            // Never fabricate a bare Object carrier with no real supertype or interface.
            if (superclass == Object.class && keptIfaces.isEmpty()) return null;

            // Sort interfaces canonically so Spec equality and generated carrier names are
            // deterministic regardless of extraTypes order or encounter order.
            if (keptIfaces.size() > 1) {
                keptIfaces.sort(Comparator.comparing(Class::getName));
            }

            String transitiveKey = transitiveShimKey(superclass, keptIfaces);
            Spec spec = new Spec(epoch, superclass, List.copyOf(keptIfaces), transitiveKey, unknownClass);
            Class<?> carrier = CACHE.computeIfAbsent(spec, Carriers::generateOrNone);
            if (carrier == NONE) return null;
            return (Object) ALLOCATE.invokeExact(carrier);
        } catch (Throwable unavailable) {
            return null;
        }
    }

    private static String transitiveShimKey(Class<?> superclass, List<Class<?>> interfaces) {
        StringBuilder sb = new StringBuilder(128);
        sb.append("S:");
        for (Class<?> c = superclass; c != null && c != Object.class; c = c.getSuperclass()) {
            sb.append(c.getName()).append('=').append(isShim(c) ? '1' : '0').append(';');
        }
        TreeMap<String, Boolean> ifaceBits = new TreeMap<>();
        if (superclass != Object.class) {
            for (Class<?> iface : allInterfaces(superclass)) {
                ifaceBits.put(iface.getName(), isShim(iface));
            }
        }
        for (Class<?> iface : interfaces) {
            for (Class<?> superIface : allInterfaces(iface)) {
                ifaceBits.put(superIface.getName(), isShim(superIface));
            }
        }
        sb.append("I:");
        for (var entry : ifaceBits.entrySet()) {
            sb.append(entry.getKey()).append('=').append(entry.getValue() ? '1' : '0').append(';');
        }
        return sb.toString();
    }

    // ---- Mod-code type-check hooks (called by Rewrite.java) -------------------------------

    /** Called by rewritten {@code instanceof} when {@code operand instanceof UnknownClassCarrier}. */
    public static boolean unknownInstanceOf(Object operand, String targetInternal) {
        GameMixins.checkName(operand.getClass(), targetInternal);
        return Bridge.carrierInstanceOf(operand, targetInternal);
    }

    public static Object checkInstanceOf(Object operand, String targetInternal) {
        if (Placeholders.isPlaceholder(operand)) throw Placeholders.used(operand, "instanceof " + targetInternal);
        GameMixins.receiver(operand, targetInternal);
        return operand;
    }

    /** Called by rewritten {@code checkcast}: guards both placeholders and unknown-class carriers. */
    public static Object checkCast(Object operand, String targetInternal) {
        if (Placeholders.isPlaceholder(operand)) {
            // A lambda proxy casts each argument, so a mod's Map.of(.., Structure.CODEC)
            // .forEach(..) casts the field read. The cast reads nothing from the value.
            if (DfuCodecs.admittedCodecCast(operand, targetInternal)) return operand;
            throw Placeholders.used(operand, "checkcast " + targetInternal);
        }
        GameMixins.receiver(operand, targetInternal);
        if (operand instanceof UnknownClassCarrier) {
            Bridge.carrierCheckCast(operand, targetInternal);
        }
        return operand;
    }

    /** Called by rewritten {@code Object#getClass}: guards placeholders and unknown-class carriers. */
    public static void checkGetClass(Object receiver) {
        if (Placeholders.isPlaceholder(receiver)) {
            throw Placeholders.used(receiver, "java/lang/Object#getClass()Ljava/lang/Class;");
        }
        if (receiver instanceof UnknownClassCarrier) {
            Bridge.carrierGetClass(receiver);
        }
    }

    /** Called by rewritten {@code Class#isInstance(Object)}. */
    public static boolean classIsInstance(Class<?> target, Object operand) {
        if (target == null) throw new NullPointerException();
        if (Placeholders.isPlaceholder(operand)) {
            throw Placeholders.used(operand, "java/lang/Class#isInstance(Ljava/lang/Object;)Z");
        }
        if (operand == null || target.isPrimitive()) return false;
        GameMixins.check(target, operand);
        if (operand instanceof UnknownClassCarrier) {
            return Bridge.carrierInstanceOf(operand, internal(target));
        }
        return target.isInstance(operand);
    }

    /** Called by rewritten {@code Class#cast(Object)}. */
    public static Object classCast(Class<?> target, Object operand) {
        if (target == null) throw new NullPointerException();
        if (Placeholders.isPlaceholder(operand)) {
            throw Placeholders.used(operand, "java/lang/Class#cast(Ljava/lang/Object;)Ljava/lang/Object;");
        }
        // On JDK 25, casting null to a primitive Class returns null and casting any non-null
        // object to a primitive Class throws ClassCastException without querying the object.
        if (target.isPrimitive()) {
            return target.cast(operand);
        }
        GameMixins.check(target, operand);
        if (operand instanceof UnknownClassCarrier) {
            Bridge.carrierCheckCast(operand, internal(target));
        }
        return target.cast(operand);
    }

    /** Called by {@link Placeholders#typeSwitch} when the selector is an unknown-class carrier. */
    static int typeSwitch(Object selector, int restartIndex, MethodHandles.Lookup lookup, Object[] labels) {
        if (restartIndex < 0) {
            throw new IllegalArgumentException("restartIndex < 0: " + restartIndex);
        }
        for (int i = restartIndex; i < labels.length; i++) {
            Object label = labels[i];
            if (label instanceof Class<?> c) {
                if (classIsInstance(c, selector)) return i;
            } else if (label instanceof Enum.EnumDesc<?> ed) {
                // F5: match enum-constant labels against the real enum class and constant,
                // never against Enum$EnumDesc. Skip removed/unresolvable constants like JDK.
                String desc = ed.constantType().descriptorString();
                String enumInternal = desc.substring(1, desc.length() - 1);
                if (Bridge.carrierInstanceOf(selector, enumInternal)) {
                    Object constant;
                    try {
                        constant = ed.resolveConstantDesc(lookup);
                    } catch (ReflectiveOperationException | IllegalArgumentException unavailable) {
                        continue;
                    }
                    if (selector == constant || Bridge.hostEquals(selector, constant)) {
                        return i;
                    }
                }
            } else if (label != null) {
                // Includes String and Integer labels: ask the host model whether the carrier
                // can be that class (false when ruled out, counted if declared only as a
                // shared interface such as Comparable/CharSequence/Object).
                if (classIsInstance(label.getClass(), selector) && Bridge.hostEquals(selector, label)) {
                    return i;
                }
            }
        }
        return labels.length;
    }

    // ---- Carrier class generation ---------------------------------------------------------

    private static Class<?> load(String internal) {
        try {
            return Class.forName(internal.replace('/', '.'), false, Carriers.class.getClassLoader());
        } catch (Throwable missing) {
            return null;
        }
    }

    private static boolean carrierable(Class<?> type) {
        if (type.isPrimitive() || type.isArray() || type.isEnum() || type == Enum.class || type.isHidden()) {
            return false;
        }
        int flags = type.getModifiers();
        if (!Modifier.isPublic(flags) || Modifier.isFinal(flags) || type.isSealed()) {
            return false;
        }
        Module module = type.getModule();
        return !module.isNamed() || module.isExported(type.getPackageName());
    }

    private static Class<?> generateOrNone(Spec spec) {
        try {
            return generate(spec);
        } catch (Throwable unavailable) {
            return NONE;
        }
    }

    private static String carrierName(Spec spec) {
        Class<?> primary = spec.superclass != Object.class ? spec.superclass : spec.interfaces.get(0);
        StringBuilder key = new StringBuilder(160);
        key.append(spec.epoch)
                .append('|').append(spec.superclass.getName())
                .append('|').append(spec.unknownClass ? 'U' : 'K')
                .append('|').append(spec.transitiveShimKey);
        for (Class<?> iface : spec.interfaces) {
            key.append('|').append(iface.getName());
        }
        long hash = 0xcbf29ce484222325L;
        for (int i = 0; i < key.length(); i++) {
            hash ^= key.charAt(i);
            hash *= 0x100000001b3L;
        }
        return PACKAGE + primary.getName() + "$$Carrier$" + Long.toUnsignedString(hash, 16);
    }

    private static boolean hasInstanceFields(Class<?> c) {
        for (Field f : c.getDeclaredFields()) {
            if (!Modifier.isStatic(f.getModifiers())) return true;
        }
        return false;
    }

    /** {@code c}'s methods, or {@code null} when a signature names a class this launch lacks. */
    private static Method[] linkedMethods(Class<?> c) {
        try {
            return c.getDeclaredMethods();
        } catch (NoClassDefFoundError missingSignatureClass) {
            return null;
        }
    }

    /**
     * Reflection resolves every signature of a class at once, private ones included. 26.3's
     * {@code Minecraft} names authlib, which a launch's library path may not carry. A shim's own
     * class file gives the same names, flags and descriptors without resolving them. An abstract
     * method would need an override made from its resolved types, so it refuses the carrier.
     */
    private static void addUnlinkedMethods(Class<?> c, Set<String> finals, Set<String> concrete) {
        byte[] raw;
        ClassLoader loader = c.getClassLoader();
        if (loader == null) throw new IllegalStateException("no loader for " + c.getName());
        try (var in = loader.getResourceAsStream(internal(c) + ".class")) {
            if (in == null) throw new IllegalStateException("no class file for " + c.getName());
            raw = in.readAllBytes();
        } catch (java.io.IOException unreadable) {
            throw new IllegalStateException("unreadable class file for " + c.getName(), unreadable);
        }
        var model = ClassFile.of().parse(raw);
        if (!model.thisClass().asInternalName().equals(internal(c))) {
            throw new IllegalStateException("wrong class file for " + c.getName());
        }
        for (var m : model.methods()) {
            int mod = m.flags().flagsMask();
            String name = m.methodName().stringValue();
            if (name.startsWith("<") || Modifier.isStatic(mod) || Modifier.isPrivate(mod)) continue;
            String sig = name + m.methodType().stringValue();
            if (Modifier.isAbstract(mod)) {
                throw new IllegalStateException("unlinkable abstract " + c.getName() + "." + sig);
            }
            if (Modifier.isFinal(mod)) finals.add(sig);
            concrete.add(sig);
        }
    }

    private static Class<?> generate(Spec spec) {
        // B3 + B4: verify every non-shim superclass ancestor has no instance state and no
        // unoverridable concrete methods (final or package-private). No JDK/$$Impl wildcard.
        // Decide shim vs non-shim strictly from Facts.
        Set<String> finals = new HashSet<>(JDK_FINAL);
        Set<String> concreteInShimSuper = new HashSet<>();
        Set<Class<?>> unlinked = new HashSet<>();
        for (Class<?> c = spec.superclass; c != null && c != Object.class; c = c.getSuperclass()) {
            boolean cIsShim = isShim(c);
            if (!cIsShim) {
                if (hasInstanceFields(c)) {
                    throw new IllegalStateException("stateful non-shim ancestor " + c.getName());
                }
                for (Method m : ordered(c.getDeclaredMethods())) {
                    int mod = m.getModifiers();
                    if (Modifier.isStatic(mod) || Modifier.isPrivate(mod)) continue;
                    String sig = m.getName() + descriptor(m);
                    if (Modifier.isFinal(mod) && !JDK_FINAL.contains(sig)) {
                        throw new IllegalStateException("final method on non-shim ancestor " + c.getName() + "." + sig);
                    }
                    if (!Modifier.isAbstract(mod) && !Modifier.isPublic(mod) && !Modifier.isProtected(mod)) {
                        throw new IllegalStateException("package-private concrete method on non-shim ancestor " + c.getName() + "." + sig);
                    }
                }
            } else {
                Method[] declared = linkedMethods(c);
                if (declared == null) {
                    addUnlinkedMethods(c, finals, concreteInShimSuper);
                    unlinked.add(c);
                    continue;
                }
                for (Method m : ordered(declared)) {
                    int mod = m.getModifiers();
                    if (Modifier.isStatic(mod) || Modifier.isPrivate(mod)) continue;
                    String sig = m.getName() + descriptor(m);
                    if (Modifier.isFinal(mod)) finals.add(sig);
                    if (!Modifier.isAbstract(mod)) concreteInShimSuper.add(sig);
                }
            }
        }

        String name = carrierName(spec);
        Spec existing = NAME_OWNERS.putIfAbsent(name, spec);
        if (existing != null && !existing.equals(spec)) {
            throw new IllegalStateException("carrier name hash collision: " + name);
        }

        List<ClassDesc> ifaceDescs = new ArrayList<>(spec.interfaces.size() + 1);
        for (Class<?> iface : spec.interfaces) {
            ifaceDescs.add(ClassDesc.of(iface.getName()));
        }
        ifaceDescs.add(spec.unknownClass ? UNKNOWN_CLASS_CARRIER : HOST_CARRIER);

        byte[] bytes = ClassFile.of().build(ClassDesc.of(name), cb -> {
            cb.withFlags(ACC_PUBLIC | ACC_FINAL | ACC_SUPER | ACC_SYNTHETIC);
            cb.withSuperclass(ClassDesc.of(spec.superclass.getName()));
            cb.withInterfaceSymbols(ifaceDescs);
            // These two carriers retain actual Java references, including a
            // mapped codec's captures. Nothing else gets these private fields.
            if (spec.unknownClass && spec.superclass == Object.class && spec.interfaces.size() == 1) {
                String api = internal(spec.interfaces.getFirst());
                int privateField = java.lang.classfile.ClassFile.ACC_PRIVATE | ACC_SYNTHETIC;
                if (api.equals(ATTACHMENT_BUILDER) || api.equals(ATTACHMENT_TYPE)) {
                    cb.withField("decaf$attachmentCodec", CD_Object, privateField);
                    cb.withField("decaf$attachmentInitializer", CD_Object, privateField);
                    // BuilderImpl's copyOnDeath and syncWith (decaf.rt.Attachments' COPY_ON_DEATH
                    // and SYNCED bits), and syncWith's stream codec and predicate, which Fabric's
                    // builder and AttachmentTypeImpl keep reachable as fields.
                    cb.withField("decaf$attachmentFlags", CD_int, privateField);
                    cb.withField("decaf$attachmentSync", CD_Object, privateField);
                    if (api.equals(ATTACHMENT_BUILDER)) {
                        cb.withField("decaf$attachmentFactory", CD_boolean, privateField);
                        cb.withField("decaf$attachmentUncertain", CD_boolean, privateField);
                    } else {
                        cb.withField("decaf$attachmentId", CD_Object, privateField);
                    }
                }
            }
            // The event owns the function that builds its combined invoker.
            // No static reference can outlive that event, even for a user-created event.
            if (spec.superclass.getName().equals("net.fabricmc.fabric.api.event.Event")) {
                cb.withField("decaf$combinedState", CD_Object, java.lang.classfile.ClassFile.ACC_PRIVATE | ACC_SYNTHETIC);
                cb.withField("decaf$combinedFactory", CD_Object, java.lang.classfile.ClassFile.ACC_PRIVATE | ACC_SYNTHETIC);
            }
            // Only a verified server map view or its iterator gets this private root.
            // A weak JNI reference alone cannot keep either the view or the levels alive.
            if (spec.interfaces.contains(Iterable.class) || spec.interfaces.contains(java.util.Collection.class)
                    || spec.interfaces.contains(java.util.Iterator.class)) {
                cb.withField("decaf$serverLevels", CD_Object.arrayType(),
                        java.lang.classfile.ClassFile.ACC_PRIVATE | ACC_SYNTHETIC);
            }

            // Keep explicit codec arguments alive with the builder and each built type.
            // Fields rather than a global pin also allow cycles through a captured builder.
            if (spec.unknownClass && (spec.superclass.getName().equals(
                    "net.minecraft.core.component.DataComponentType$Builder")
                    || spec.interfaces.stream().anyMatch(i -> i.getName().equals(
                            "net.minecraft.core.component.DataComponentType")))) {
                cb.withField("decaf$persistentCodec", CD_Object, ClassFile.ACC_PRIVATE | ACC_SYNTHETIC);
                cb.withField("decaf$networkCodec", CD_Object, ClassFile.ACC_PRIVATE | ACC_SYNTHETIC);
            }

            Set<String> emitted = new HashSet<>();
            boolean fromEnum = verifiedEnumCodec(spec);
            if (fromEnum) {
                ClassDesc carrier = ClassDesc.of(name);
                ClassDesc parent = ClassDesc.of(spec.superclass.getName());
                cb.withField(ENUM_SOURCE, CD_Object, java.lang.classfile.ClassFile.ACC_PRIVATE | ACC_SYNTHETIC);
                emitEnumField(cb, carrier, parent, emitted, "fieldOf", ENUM_FIELD);
                emitEnumField(cb, carrier, parent, emitted, "optionalFieldOf", ENUM_FIELD);
                emitEnumField(cb, carrier, parent, emitted, "optionalFieldOf", ENUM_OPTIONAL);
                emitEnumField(cb, carrier, parent, emitted, "dispatch", ENUM_DISPATCH);
                emitEnumField(cb, carrier, parent, emitted, "listOf", ENUM_LIST);
                if (verifiedEnumAlternative(spec.superclass)) {
                    emitEnumField(cb, carrier, parent, emitted, "withAlternative", ENUM_ALTERNATIVE);
                }
                emitEnumRead(cb, carrier, parent, emitted, "parse");
                emitEnumRead(cb, carrier, parent, emitted, "decode");
            }
            // 1. Route Object methods to the host unless the exact inherited
            // method and a live factory origin have both been established.
            if (!finals.contains(TO_STRING)) {
                emitted.add(TO_STRING);
                cb.withMethodBody("toString", MethodTypeDesc.of(CD_String), ACC_PUBLIC, code -> {
                    code.aload(0);
                    if (fromEnum) {
                        code.aload(0).getfield(ClassDesc.of(name), ENUM_SOURCE, CD_Object)
                                .invokestatic(ClassDesc.of("decaf.rt.Carriers"), "enumText",
                                        MethodTypeDesc.of(CD_String, CD_Object, CD_Object));
                    } else {
                        code.invokestatic(BRIDGE, "hostToString", HOST_TO_STRING);
                    }
                    code.areturn();
                });
            }
            if (!finals.contains(EQUALS)) {
                emitted.add(EQUALS);
                cb.withMethodBody("equals", MethodTypeDesc.of(CD_boolean, CD_Object), ACC_PUBLIC, code -> code
                        .aload(0)
                        .aload(1)
                        .invokestatic(BRIDGE, "hostEquals", HOST_EQUALS)
                        .ireturn());
            }
            if (!finals.contains(HASH_CODE)) {
                emitted.add(HASH_CODE);
                cb.withMethodBody("hashCode", MethodTypeDesc.of(CD_int), ACC_PUBLIC, code -> {
                    code.aload(0);
                    if (fromEnum) {
                        code.aload(0).getfield(ClassDesc.of(name), ENUM_SOURCE, CD_Object)
                                .invokestatic(ClassDesc.of("decaf.rt.Carriers"), "enumHash",
                                        MethodTypeDesc.of(CD_int, CD_Object, CD_Object));
                    } else {
                        code.invokestatic(BRIDGE, "hostHashCode", HOST_HASH_CODE);
                    }
                    code.ireturn();
                });
            }

            // 2. Superclass methods: decide per-ancestor from Facts (isShim).
            if (spec.superclass != Object.class) {
                for (Class<?> c = spec.superclass; c != null && c != Object.class; c = c.getSuperclass()) {
                    // Every overridable method of this shim is already a bridge stub.
                    if (unlinked.contains(c)) continue;
                    boolean cIsShim = isShim(c);
                    for (Method m : ordered(c.getDeclaredMethods())) {
                        int mod = m.getModifiers();
                        if (Modifier.isStatic(mod) || Modifier.isFinal(mod) || Modifier.isPrivate(mod)) {
                            continue;
                        }
                        String sig = m.getName() + descriptor(m);
                        if (cIsShim) {
                            // Shim ancestor: concrete methods are already bridge stubs; implement abstract ones.
                            if (!Modifier.isAbstract(mod) || concreteInShimSuper.contains(sig)) continue;
                            if (!Modifier.isPublic(mod) && !Modifier.isProtected(mod)) {
                                throw new IllegalStateException("package-private abstract " + c.getName() + "." + sig);
                            }
                            emitNamed(cb, m, emitted, finals, Modifier.isPublic(mod) ? ACC_PUBLIC : ACC_PROTECTED);
                        } else {
                            // Non-shim ancestor (stateless): override every overridable method (concrete or abstract)
                            // unless a shim subclass already overrides it.
                            if (m.isSynthetic() || concreteInShimSuper.contains(sig)) continue;
                            if (!Modifier.isPublic(mod) && !Modifier.isProtected(mod)) continue;
                            emitNamed(cb, m, emitted, finals, Modifier.isPublic(mod) ? ACC_PUBLIC : ACC_PROTECTED);
                        }
                    }
                }
                for (Class<?> iface : allInterfaces(spec.superclass)) {
                    emitInterfaceMethods(cb, iface, !isShim(iface), emitted, finals, concreteInShimSuper);
                }
            }

            // 3. Implemented interfaces (and all transitive superinterfaces): decide per-interface from Facts.
            for (Class<?> iface : spec.interfaces) {
                for (Class<?> superIface : allInterfaces(iface)) {
                    emitInterfaceMethods(cb, superIface, !isShim(superIface), emitted, finals, concreteInShimSuper);
                }
            }
        });

        ClassLoader parent = loaderFor(spec);
        return new Definer(parent).define(name, bytes);
    }

    private static ClassLoader loaderFor(Spec spec) {
        ClassLoader base = Carriers.class.getClassLoader();
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        ClassLoader sup = spec.superclass.getClassLoader();
        if (sup != null && sup != base && sup != platform) return sup;
        for (Class<?> iface : spec.interfaces) {
            ClassLoader il = iface.getClassLoader();
            if (il != null && il != base && il != platform) return il;
        }
        return base;
    }

    private static final String ENUM_SOURCE = "decaf$fromEnum";
    private static final String ENUM_CODEC = "net/minecraft/util/StringRepresentable$EnumCodec";
    private static final String ENUM_LIST = "()Lcom/mojang/serialization/Codec;";
    private static final String ENUM_FIELD =
            "(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec;";
    private static final String ENUM_DISPATCH =
            "(Ljava/lang/String;Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;";
    private static final String ENUM_OPTIONAL =
            "(Ljava/lang/String;Ljava/lang/Object;)Lcom/mojang/serialization/MapCodec;";
    private static final String ENUM_ALTERNATIVE =
            "(Lcom/mojang/serialization/Codec;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;";
    private static final String ENUM_READ =
            "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;";

    /** {@code codecs}: the by-name and by-ordinal DFU codecs, built by the first read. */
    private record EnumSource(ClassLoader loader, Enum<?>[] values, Object[] codecs) {}

    // The pinned 26.3 fromEnumWithMapping calls get once before it builds
    // the resolver. Up to 16 entries the resolver captures the array and
    // does not call getSerializedName until a lookup. Keep that same array.
    private static void initializeEnum(Object receiver, Object supplier) throws ReflectiveOperationException {
        Class<?> carrier = receiver.getClass();
        Spec spec = NAME_OWNERS.get(carrier.getName());
        if (Driver.loader == null
                || spec == null || CACHE.get(spec) != carrier || spec.epoch != factsEpoch()
                || !verifiedEnumCodec(spec) || !(supplier instanceof java.util.function.Supplier<?> get)
                || Placeholders.isPlaceholder(supplier)) {
            throw new Refused("unverified enum codec factory");
        }
        Object result = get.get();
        Class<?> type = load("net/minecraft/util/StringRepresentable");
        if (!(result instanceof Enum<?>[] values) || !type.arrayType().isInstance(values)
                || values.length > 16) {
            throw new Refused("unsupported StringRepresentable enum lookup");
        }
        var source = carrier.getDeclaredField(ENUM_SOURCE);
        source.setAccessible(true);
        source.set(receiver, new EnumSource(Driver.loader, values, new Object[2]));
    }

    /** The generated field overrides run only on a live factory result.
     * Other receivers take the original callNamed path with its thread gate. */
    // Neither 26.3 EnumCodec nor its parent overrides Object.hashCode
    // or Object.toString. Use the identity of this actual, linked instance.
    public static String enumText(Object receiver, Object source) {
        if (!liveEnum(receiver, source)) return Bridge.hostToString(receiver);
        return receiver.getClass().getSuperclass().getName() + "@"
                + Integer.toHexString(System.identityHashCode(receiver));
    }

    public static int enumHash(Object receiver, Object source) {
        if (!liveEnum(receiver, source)) return Bridge.hostHashCode(receiver);
        return System.identityHashCode(receiver);
    }

    public static boolean enumField(Object receiver, Object source, String name) {
        return name != null && liveEnum(receiver, source);
    }

    public static boolean liveEnum(Object receiver, Object source) {
        if (!Bridge.isDispatchThread() || decaf.rt.sandbox.ModThreads.inTaskWindow()
                || !(source instanceof EnumSource origin)
                || Driver.loader == null || origin.loader() != Driver.loader
                || !(receiver instanceof UnknownClassCarrier)) return false;
        Class<?> carrier = receiver.getClass();
        Spec spec = NAME_OWNERS.get(carrier.getName());
        return spec != null && CACHE.get(spec) == carrier && spec.epoch == factsEpoch();
    }

    public static boolean enumOptional(Object receiver, Object source, String name, Object fallback) {
        return enumField(receiver, source, name) && fallback instanceof Enum<?> value
                && !Placeholders.isPlaceholder(value)
                && value.getDeclaringClass().getClassLoader() == Driver.loader
                && load("net/minecraft/util/StringRepresentable").isInstance(value);
    }

    /** Codec.withAlternative(Codec, Function) is Codec.either(this, other).xmap(..). DFU formats
     * both codecs for the name at once and only captures the function. A codec the host backs
     * has no such name here, so it keeps the original counted call. */
    public static boolean enumAlternative(Object receiver, Object source, Object other, Object converter) {
        return liveEnum(receiver, source)
                && other != null && !(other instanceof HostCarrier) && !Placeholders.isPlaceholder(other)
                && converter != null && !(converter instanceof HostCarrier)
                && !Placeholders.isPlaceholder(converter);
    }

    /** Whether a read runs no code but DFU's and the mod's: the mod's own enum constants, and
     * ops with no shim in their hierarchy. Anything else keeps its original counted call. */
    public static boolean enumRead(Object receiver, Object source, Object ops, Object input) {
        if (!liveEnum(receiver, source) || ops == null || ops instanceof HostCarrier
                || Placeholders.isPlaceholder(ops) || Placeholders.isPlaceholder(input)) return false;
        for (Class<?> c = ops.getClass(); c != null; c = c.getSuperclass()) {
            if (isShim(c)) return false;
        }
        // The resolver captured this array, so look at what it holds now.
        for (Enum<?> value : ((EnumSource) source).values()) {
            if (value == null || Placeholders.isPlaceholder(value)
                    || value.getDeclaringClass().getClassLoader() != Driver.loader) return false;
        }
        return true;
    }

    /** Only after {@link #enumRead}. The mod's exceptions propagate unchanged. */
    public static Object enumDecode(Object source, Object ops, Object input) throws Throwable {
        noteEnumRead();
        EnumSource origin = (EnumSource) source;
        return DfuCodecs.decodeEnum(origin.values(), origin.codecs(), ops, input);
    }

    /** The game members this read answers, for the bridge's hooked-Mixin accounting. */
    private static native void noteEnumRead();

    // Check the precise descriptor, excluding the two fieldOf bridges
    // returning MapEncoder or MapDecoder.
    private static boolean enumDefault(Class<?> type, Class<?> codec, String name, String sig) {
        for (Method method : type.getMethods()) {
            if (method.getName().equals(name) && descriptor(method).equals(sig)) {
                return method.isDefault() && !method.isBridge() && method.getDeclaringClass() == codec;
            }
        }
        return false;
    }

    // The direct superclass resolves these signatures to Codec's defaults.
    private static boolean verifiedEnumCodec(Spec spec) {
        Class<?> type = spec.superclass;
        if (!spec.unknownClass || !spec.interfaces.isEmpty() || !internal(type).equals(ENUM_CODEC)) {
            return false;
        }
        try {
            Class<?> codec = load("com/mojang/serialization/Codec");
            Class<?> parent = load("net/minecraft/util/StringRepresentable$StringRepresentableCodec");
            if (type != load(ENUM_CODEC) || codec == null || parent == null
                    || type.getSuperclass() != parent || parent.getSuperclass() != Object.class
                    || type.getInterfaces().length != 0 || !Arrays.equals(parent.getInterfaces(), new Class<?>[]{codec})
                    || !isShim(type) || !isShim(parent) || !isShim(load("net/minecraft/util/StringRepresentable"))
                    || !pinnedClass(load("net/minecraft/util/StringRepresentable"),
                            "c931e696889f6f6fe58900790c7a25b4359596160cfaed036617ed63e855541d")
                    || !pinnedClass(type, "82cea69cb89b41c18bb7655b58ce01828363283febaef41266b62bd00622d444")
                    || !pinnedClass(parent, "3bd6efd5e024b616c53ed33944d3d701664583825d091787a9a6145004e6b0af")
                    || !DfuCodecs.pinnedRegistrationDefaults(codec) || !DfuCodecs.pinnedMappingDefaults()) {
                return false;
            }
            return enumDefault(type, codec, "fieldOf", ENUM_FIELD)
                    && enumDefault(type, codec, "optionalFieldOf", ENUM_FIELD)
                    && enumDefault(type, codec, "optionalFieldOf", ENUM_OPTIONAL)
                    && enumDefault(type, codec, "dispatch", ENUM_DISPATCH)
                    && enumDefault(type, codec, "listOf", ENUM_LIST)
                    && enumDefault(type, load("com/mojang/serialization/Decoder"), "parse", ENUM_READ);
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    // Only after verifiedEnumCodec. The default's own body is in the pinned Codec, and the name
    // it computes also runs EitherCodec.toString.
    private static boolean verifiedEnumAlternative(Class<?> type) {
        try {
            return pinnedClass(load("com/mojang/serialization/codecs/EitherCodec"),
                            "2f3827571901f4a2e5535e9090c8610890764c800ebc3147bfcba60299668db3")
                    && enumDefault(type, load("com/mojang/serialization/Codec"),
                            "withAlternative", ENUM_ALTERNATIVE);
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    private static void emitEnumField(ClassBuilder cb, ClassDesc carrier, ClassDesc parent,
            Set<String> emitted, String method, String sig) {
        emitted.add(method + sig);
        MethodTypeDesc mt = MethodTypeDesc.ofDescriptor(sig);
        boolean alternative = sig.equals(ENUM_ALTERNATIVE);
        boolean hasDefault = mt.parameterCount() == 2;
        ClassDesc guard = ClassDesc.of("decaf.rt.Carriers");
        cb.withMethodBody(method, mt, ACC_PUBLIC, code -> {
            var ordinary = code.newLabel();
            code.aload(0).aload(0).getfield(carrier, ENUM_SOURCE, CD_Object);
            // Codec.listOf() invokes static Codec.list(this) without
            // traversing the values or formatting the codec name.
            if (mt.parameterCount() == 0) {
                code.invokestatic(guard, "liveEnum", MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object));
            } else if (alternative) {
                code.aload(1).aload(2).invokestatic(guard, "enumAlternative",
                        MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object, CD_Object, CD_Object));
            } else if (hasDefault) {
                code.aload(1);
                code.aload(2).invokestatic(guard, "enumOptional",
                        MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object, CD_String, CD_Object));
            } else {
                code.aload(1).invokestatic(guard, "enumField",
                        MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object, CD_String));
            }
            code.ifeq(ordinary);
            code.aload(0);
            if (mt.parameterCount() > 0) code.aload(1);
            // Named dispatch starts with fieldOf and passes both original
            // functions to MapCodec.dispatch. Let DFU call andThen itself.
            if (hasDefault) code.aload(2);
            if (sig.equals(ENUM_DISPATCH)) code.aload(2).aload(3);
            code.invokespecial(parent, method, mt).areturn();
            code.labelBinding(ordinary);
            code.ldc("com/mojang/serialization/Codec").ldc(method).ldc(sig)
                    .aload(0).invokestatic(BRIDGE, "arg", ARG);
            boxArgs(code, mt, 1);
            code.invokestatic(BRIDGE, "callNamed", CALL_NAMED);
            unbox(code, mt.returnType());
        });
    }

    // Decoder.parse is decode, then the pair's first half: let DFU run that default over the
    // decode override. An unsupported read makes the same bridge call as without either.
    private static void emitEnumRead(ClassBuilder cb, ClassDesc carrier, ClassDesc parent,
            Set<String> emitted, String method) {
        emitted.add(method + ENUM_READ);
        MethodTypeDesc mt = MethodTypeDesc.ofDescriptor(ENUM_READ);
        ClassDesc guard = ClassDesc.of("decaf.rt.Carriers");
        boolean parse = method.equals("parse");
        cb.withMethodBody(method, mt, ACC_PUBLIC, code -> {
            var ordinary = code.newLabel();
            code.aload(0).aload(0).getfield(carrier, ENUM_SOURCE, CD_Object).aload(1).aload(2)
                    .invokestatic(guard, "enumRead",
                            MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object, CD_Object, CD_Object))
                    .ifeq(ordinary);
            if (parse) {
                code.aload(0).aload(1).aload(2).invokespecial(parent, method, mt);
            } else {
                code.aload(0).getfield(carrier, ENUM_SOURCE, CD_Object).aload(1).aload(2)
                        .invokestatic(guard, "enumDecode",
                                MethodTypeDesc.of(CD_Object, CD_Object, CD_Object, CD_Object))
                        .checkcast(mt.returnType());
            }
            code.areturn();
            code.labelBinding(ordinary);
            if (parse) {
                code.ldc("com/mojang/serialization/Decoder").ldc(method).ldc(ENUM_READ)
                        .aload(0).invokestatic(BRIDGE, "arg", ARG);
                boxArgs(code, mt, 1);
                code.invokestatic(BRIDGE, "callNamed", CALL_NAMED);
                unbox(code, mt.returnType());
            } else {
                // StringRepresentableCodec's own shim stub.
                code.aload(0).aload(1).aload(2).invokespecial(parent, method, mt).areturn();
            }
        });
    }

    private static void emitInterfaceMethods(ClassBuilder cb, Class<?> iface, boolean includeDefaults,
            Set<String> emitted, Set<String> finals, Set<String> concreteInShimSuper) {
        for (Method m : ordered(iface.getDeclaredMethods())) {
            int mod = m.getModifiers();
            if (Modifier.isStatic(mod) || Modifier.isPrivate(mod) || Modifier.isFinal(mod)) continue;
            if (!Modifier.isAbstract(mod) && (!includeDefaults || !m.isDefault())) continue;
            String sig = m.getName() + descriptor(m);
            if (concreteInShimSuper.contains(sig)) continue;
            if (!Modifier.isPublic(mod) && !Modifier.isProtected(mod)) {
                throw new IllegalStateException("package-private abstract " + iface.getName() + "." + sig);
            }
            emitNamed(cb, m, emitted, finals, ACC_PUBLIC);
        }
    }

    private static void emitNamed(ClassBuilder cb, Method m, Set<String> emitted, Set<String> finals, int access) {
        String desc = descriptor(m);
        String sig = m.getName() + desc;
        if (finals.contains(sig) || !emitted.add(sig)) return;
        MethodTypeDesc mt = MethodTypeDesc.ofDescriptor(desc);
        String owner = internal(m.getDeclaringClass());
        cb.withMethodBody(m.getName(), mt, access, code -> {
            code.ldc(owner).ldc(m.getName()).ldc(desc).aload(0).invokestatic(BRIDGE, "arg", ARG);
            boxArgs(code, mt, 1);
            code.invokestatic(BRIDGE, "callNamed", CALL_NAMED);
            unbox(code, mt.returnType());
        });
    }

    private static void boxArgs(CodeBuilder code, MethodTypeDesc mt, int slot) {
        code.loadConstant(mt.parameterCount()).anewarray(CD_Object);
        for (int i = 0; i < mt.parameterCount(); i++) {
            ClassDesc p = mt.parameterType(i);
            code.dup().loadConstant(i);
            code.loadLocal(TypeKind.from(p), slot);
            box(code, p);
            code.invokestatic(BRIDGE, "arg", ARG).aastore();
            slot += TypeKind.from(p).slotSize();
        }
    }

    private static void box(CodeBuilder code, ClassDesc t) {
        if (!t.isPrimitive()) return;
        ClassDesc w = switch (t.descriptorString()) {
            case "Z" -> CD_Boolean;
            case "B" -> CD_Byte;
            case "C" -> CD_Character;
            case "S" -> CD_Short;
            case "I" -> CD_Integer;
            case "J" -> CD_Long;
            case "F" -> CD_Float;
            case "D" -> CD_Double;
            default -> throw new IllegalArgumentException(t.descriptorString());
        };
        code.invokestatic(w, "valueOf", MethodTypeDesc.of(w, t));
    }

    private static void unbox(CodeBuilder code, ClassDesc t) {
        switch (t.descriptorString()) {
            case "V" -> code.pop().return_();
            case "Z" -> code.invokestatic(BRIDGE, "unZ", MethodTypeDesc.of(CD_boolean, CD_Object)).ireturn();
            case "B", "C", "S", "I" -> code.invokestatic(BRIDGE, "unI", MethodTypeDesc.of(CD_int, CD_Object)).ireturn();
            case "J" -> code.invokestatic(BRIDGE, "unJ", MethodTypeDesc.of(CD_long, CD_Object)).lreturn();
            case "F" -> code.invokestatic(BRIDGE, "unF", MethodTypeDesc.of(CD_float, CD_Object)).freturn();
            case "D" -> code.invokestatic(BRIDGE, "unD", MethodTypeDesc.of(CD_double, CD_Object)).dreturn();
            default -> code.checkcast(t).areturn();
        }
    }

    private static Set<Class<?>> allInterfaces(Class<?> type) {
        var out = new LinkedHashSet<Class<?>>();
        var pending = new ArrayDeque<Class<?>>();
        for (Class<?> c = type; c != null; c = c.getSuperclass()) {
            if (c.isInterface()) pending.add(c);
            for (Class<?> i : c.getInterfaces()) pending.add(i);
        }
        while (!pending.isEmpty()) {
            Class<?> i = pending.removeFirst();
            if (out.add(i)) {
                for (Class<?> parent : i.getInterfaces()) pending.add(parent);
            }
        }
        return out;
    }

    private static Method[] ordered(Method[] methods) {
        Arrays.sort(methods, Comparator.comparing(Method::getName)
                .thenComparing(Carriers::descriptor)
                .thenComparing(m -> m.getDeclaringClass().getName()));
        return methods;
    }

    private static String descriptor(Method m) {
        return MethodType.methodType(m.getReturnType(), m.getParameterTypes()).descriptorString();
    }

    private static String internal(Class<?> type) {
        return type.getName().replace('.', '/');
    }

    private static final class Definer extends ClassLoader {
        Definer(ClassLoader parent) {
            super("decaf-carrier", parent);
        }

        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            return switch (name) {
                case "decaf.rt.Bridge" -> Bridge.class;
                case "decaf.rt.Carriers" -> Carriers.class;
                case "decaf.rt.HostCarrier" -> HostCarrier.class;
                case "decaf.rt.UnknownClassCarrier" -> UnknownClassCarrier.class;
                case "decaf.rt.Refused" -> Refused.class;
                default -> super.loadClass(name, resolve);
            };
        }

        Class<?> define(String name, byte[] bytes) {
            return defineClass(name, bytes, 0, bytes.length);
        }
    }

    private static MethodHandle allocator() {
        try {
            Class<?> type = Class.forName("sun.misc.Unsafe");
            Field field = type.getDeclaredField("theUnsafe");
            field.setAccessible(true);
            return MethodHandles.lookup()
                    .findVirtual(type, "allocateInstance", MethodType.methodType(Object.class, Class.class))
                    .bindTo(field.get(null));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }
}

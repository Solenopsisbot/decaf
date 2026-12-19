package decaf.rt.fabric;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.ModClassLoader;
import decaf.rt.Placeholders;
import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.TypeKind;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HexFormat;
import java.util.Map;
import java.util.Objects;

import static java.lang.constant.ConstantDescs.*;

/**
 * Fabric API 0.168.0+26.3. Keep the public lookup interfaces and callback
 * signatures shared with the parent. Their four small static factories
 * enter the real, launch-local implementations after bridge validation.
 * Static fields, nested initialization, the lookup maps, fallback lists and
 * lambda bodies then belong to HotSpot. No implementation bypasses the
 * ordinary class validation, Mixin pass, tweaker checks or sandbox rewrite.
 */
public final class TransferApi {
    private TransferApi() {}

    private static final String PREFIX = "net.fabricmc.fabric.";
    private static final Map<String, String> PINS = Map.ofEntries(
            Map.entry(PREFIX + "api.transfer.v1.fluid.CauldronFluidContent",
                    "e1da431a001ca3d0d0b493aae97dff5d5ade95852ff4e54b7f5771290200fc6e"),
            Map.entry(PREFIX + "api.transfer.v1.fluid.FluidStorage",
                    "a96f3ef903bd685e4f61c96b1f6f02df0884aae1febbc2c653791293b692d419"),
            Map.entry(PREFIX + "api.transfer.v1.fluid.FluidStorage$CombinedItemApiProvider",
                    "a85140b8b45758090dcad8065a093094db10b2590079bda2657bc2c723a1dcac"),
            Map.entry(PREFIX + "api.transfer.v1.item.ItemStorage",
                    "1cfa9e4530b0061cb186e0a5108458d0dd2492b070315f44cd07b4cea7dc2c58"),
            Map.entry(PREFIX + "impl.lookup.block.BlockApiCacheImpl",
                    "9a4b076ca3e2700df22c3f97588aaa1af6c05d9b480a839f35e921f08b2971d2"),
            Map.entry(PREFIX + "impl.lookup.block.BlockApiLookupImpl",
                    "84e2f7beac9e52cba7d9a79aa14f492ca2d683338a731fba3970f956f4cd8a41"),
            Map.entry(PREFIX + "impl.lookup.block.ServerLevelCache",
                    "ec50c4acea69e5f116ca0d714e4695a376d138ec3671a63fe846255ee82ac3a8"),
            Map.entry(PREFIX + "impl.lookup.custom.ApiLookupMapImpl",
                    "2dd08b8fd9aa656f609f5fce15d48a7bf7e5fa224293d75808d5a845ded76ae7"),
            Map.entry(PREFIX + "impl.lookup.custom.ApiLookupMapImpl$StoredLookup",
                    "403a037e06d0272012247954bd8c57e7203c5f7d33300eb98c1eb2346e3bd95a"),
            Map.entry(PREFIX + "impl.lookup.custom.ApiProviderHashMap",
                    "8abf0ab3203392e44e50f062637ebacd75ded90bb3f249bc65c9e4a39c08d7c2"),
            Map.entry(PREFIX + "impl.lookup.item.ItemApiLookupImpl",
                    "f1b2ed2239c6863dc20996b535474fea662c3fdcc7b1bebb7008a30c02f570a7"),
            Map.entry(PREFIX + "impl.transfer.fluid.CombinedProvidersImpl",
                    "793dd20120d809affe74f5d4e606a9c6393936d5180163184d05dce2deb20333"),
            Map.entry(PREFIX + "impl.transfer.fluid.CombinedProvidersImpl$Provider",
                    "5d5ee149dd997a4dd2c159feb8729883b27b7c59ea4f4bb590796bfae880acde"));

    private static final Map<String, String> SHIMS = Map.ofEntries(
            Map.entry("net/fabricmc/fabric/api/event/Event.class",
                    "f2e26ada19c9b2687767ecbb2083ec4e5a9049d63e835e7977fb1e68b58dd0ed"),
            Map.entry("net/fabricmc/fabric/api/event/EventFactory.class",
                    "68e643facf840356c9e792f66bf9132ca2842d6a856870a0dbf640d207c87046"),
            Map.entry("net/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup.class",
                    "e671b676c89941fd736ed801079b8a5f05c0f217a723661bace9a8d1718df477"),
            Map.entry("net/fabricmc/fabric/api/lookup/v1/item/ItemApiLookup.class",
                    "a17cb68c8819069549803928683b3340698a1c460b99227b1da1c63f86a1816a"),
            Map.entry("net/fabricmc/fabric/api/lookup/v1/custom/ApiLookupMap.class",
                    "c7a666e346169cdb142845e4801123b87290a6c16cdc4e54d03738184821c9ae"),
            Map.entry("net/fabricmc/fabric/api/lookup/v1/custom/ApiLookupMap$LookupConstructor.class",
                    "b9930a5d543815d25227c52b0538aa8301f0936f78f3e808083b8ce5d2f3a62f"),
            Map.entry("net/fabricmc/fabric/api/lookup/v1/custom/ApiProviderMap.class",
                    "faf8c1bc12f8e07316d65585fb3cfe02af1806f76cae613e290b03ea9535b01b"),
            Map.entry("net/fabricmc/fabric/api/transfer/v1/storage/Storage.class",
                    "72a296415b4f447d7b7bfacc4c5f17d886bcdcf259a1c39154af1657c3d93292"),
            Map.entry("net/minecraft/world/level/material/Fluids.class",
                    "895f9fbe5ceff0f076812f15e651bdec76fc4fa83e39440866d3f8c212205de6"),
            Map.entry("net/minecraft/world/level/material/Fluid.class",
                    "b02b1e8517ec994c23d938ff4bd84c610b4cc15dc120864d288d844f56b81752"),
            Map.entry("net/minecraft/world/level/material/FlowingFluid.class",
                    "6cbccbd9215ef80ff7e755d593d3a882d486abd78bdf7fcaeb2363a64c38f22f"),
            Map.entry("net/minecraft/resources/Identifier.class",
                    "4ba62c19459f0540be61499fdc10469424ca4de7e1ad9a3146828e362aa86eae"),
            Map.entry("net/minecraft/world/level/block/LayeredCauldronBlock.class",
                    "e986ad6ca67bcd05ca744855870dfc94599111c4fec47aad0903c65cb5f4d319"),
            Map.entry("net/minecraft/world/level/block/state/properties/IntegerProperty.class",
                    "f53f37dc26e57abde80bc1bd38ee14226a15505744557de1dbd676af72a3681a"),
            Map.entry("net/minecraft/world/item/Items.class",
                    "c989ba652f1491a048ce8c04c57fcdbe4bb20ebffa5711b672297033857d3ce3"),
            Map.entry("net/minecraft/world/level/block/ColorCollection.class",
                    "28728b31307253f66432bae8f8f3b875e6ff74ff2e895dfd2e160d06679b4083"));

    static boolean contains(String binaryName) { return PINS.containsKey(binaryName); }

    static boolean matches(String binaryName, byte[] bytes) {
        return digest(bytes).equals(PINS.get(binaryName));
    }

    static String digest(byte[] bytes) {
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(bytes));
        } catch (NoSuchAlgorithmException impossible) {
            throw new AssertionError(impossible);
        }
    }

    // A different selected jar can shadow one of the modules. Never split
    // this group across loaders or fall back to a parent partway through.
    static boolean verify(FabricClassLoader loader) throws IOException {
        return verify(loader, SHIMS, PINS);
    }

    static boolean verify(FabricClassLoader loader, Map<String, String> shims,
            Map<String, String> selected) throws IOException {
        for (var entry : shims.entrySet()) {
            try (var in = loader.getParent().getResourceAsStream(entry.getKey())) {
                if (in == null || !digest(in.readNBytes(2 * 1024 * 1024)).equals(entry.getValue())) return false;
            }
        }
        for (String name : selected.keySet()) {
            var resource = loader.findResource(name.replace('.', '/') + ".class");
            if (resource == null) return false;
            try (var in = loader.openResource(resource)) {
                if (!digest(in.readNBytes(64 * 1024)).equals(selected.get(name))) return false;
            }
        }
        return true;
    }

    // Rust queries this under the state borrow. No class resolution or callbacks.
    static int status() {
        if (!(Driver.loader instanceof FabricClassLoader loader) || loader.transferEpoch == 0) return 0;
        return loader.transferEpoch > 0 && loader.transferEpoch == Bridge.apiEpoch() ? 1 : -1;
    }

    static boolean active() { return status() == 1; }

    static boolean combinedType(Object type) {
        return active() && type instanceof Class<?> cls && cls.getClassLoader() == Driver.loader
                && cls.getName().equals(PREFIX + "api.transfer.v1.fluid.FluidStorage$CombinedItemApiProvider");
    }

    // EventFactoryImpl.createArrayBacked, ArrayBackedEvent.<init> and update
    // in fabric-api-base 2.1.0. Keep both fields alive with the event.
    static Object[] initialInvoker(Class<?> component, java.util.function.Function<Object, ?> factory) {
        if (!combinedType(component)) throw Bridge.refuse("retired Fabric event type");
        for (Class<?> cls = factory.getClass(); cls != null; cls = cls.getSuperclass()) {
            if (cls.getName().equals(PREFIX + "impl.base.event.CombinedInvokerFactory")) {
                throw Bridge.refuse("unsupported Fabric stable invoker");
            }
        }
        Object handlers = java.lang.reflect.Array.newInstance(component, 0);
        return new Object[] {handlers, factory.apply(handlers)};
    }

    // Called only after releasing the bridge state. No arbitrary name,
    // descriptor, constructor or lookup mode can cross this boundary.
    static Object factory(int operation, Object[] args) throws Throwable {
        if (!active()) throw Bridge.refuse("retired Fabric transfer API");
        var loader = Driver.loader;
        if (operation == 4) {
            return Class.forName(PREFIX + "api.transfer.v1.storage.Storage", false, loader);
        }
        String path = switch (operation) {
            case 0 -> "block.BlockApiLookup";
            case 1 -> "item.ItemApiLookup";
            case 2 -> "custom.ApiLookupMap";
            case 3 -> "custom.ApiProviderHashMap";
            default -> throw Bridge.refuse("unknown Fabric lookup factory");
        };
        Class<?> impl = Class.forName(PREFIX + "impl.lookup." + path
                + (operation == 3 ? "" : "Impl"), false, loader);
        if (impl.getClassLoader() != loader) throw Bridge.refuse("unexpected Fabric lookup owner");
        var lookup = MethodHandles.publicLookup();
        switch (operation) {
            case 0, 1 -> {
                Class<?> api = Class.forName(PREFIX + "api.lookup.v1." + path, false, loader);
                Class<?> id = Class.forName("net.minecraft.resources.Identifier", false, loader);
                var get = lookup.findStatic(impl, "get", MethodType.methodType(api, id, Class.class, Class.class));
                return get.invoke(args[0], args[1], args[2]);
            }
            case 2 -> {
                // ApiLookupMap.create(LookupConstructor) performs this check before new.
                Objects.requireNonNull(args[0], "Lookup factory may not be null.");
                Class<?> fn = Class.forName(PREFIX + "api.lookup.v1." + path + "$LookupConstructor", false, loader);
                return lookup.findConstructor(impl, MethodType.methodType(void.class, fn)).invoke(args[0]);
            }
            default -> {
                return lookup.findConstructor(impl, MethodType.methodType(void.class)).invoke();
            }
        }
    }

    private static final ClassDesc SELF = ClassDesc.of("decaf.rt.fabric.TransferApi");
    private static final MethodTypeDesc CHECK = MethodTypeDesc.of(CD_void, CD_Class, CD_Object);

    // Keep the carrier checks a call through a shim would have made. This
    // includes direct Impl calls, method references and reflective calls.
    static CodeTransform guard(ClassModel owner, MethodModel method, CodeTransform next) {
        return new CodeTransform() {
            @Override public void atStart(CodeBuilder code) {
                code.ldc(owner.thisClass().asSymbol())
                        .invokestatic(SELF, "checkOwner", MethodTypeDesc.of(CD_void, CD_Class));
                int slot = (method.flags().flagsMask() & ClassFile.ACC_STATIC) == 0 ? 1 : 0;
                for (var type : method.methodTypeSymbol().parameterArray()) {
                    if (!type.isPrimitive()) code.ldc(type).aload(slot).invokestatic(SELF, "check", CHECK);
                    slot += TypeKind.from(type).slotSize();
                }
                BlockEntityBuilders.guard(owner, method, code);
                next.atStart(code);
            }

            @Override public void accept(CodeBuilder code, CodeElement element) { next.accept(code, element); }
            @Override public void atEnd(CodeBuilder code) { next.atEnd(code); }
        };
    }

    public static void checkOwner(Class<?> owner) {
        if (!active() || owner.getClassLoader() != Driver.loader
                || !(contains(owner.getName()) || ((FabricClassLoader) Driver.loader).verifiedBlockEntities
                        && BlockEntityBuilders.contains(owner.getName()))) {
            throw Bridge.refuse("retired Fabric transfer implementation");
        }
        Bridge.checkApiOperand(null);
    }

    public static void check(Class<?> expected, Object value) {
        if (value == null) return; // Let the original bytecode decide null handling.
        Placeholders.check(value, "Fabric transfer API argument");
        if (!expected.isInstance(value)) throw Bridge.refuse("wrong Fabric transfer argument type");
        Class<?> type = value instanceof Class<?> c ? c : value.getClass();
        if (type.getClassLoader() instanceof ModClassLoader origin && origin != Driver.loader) {
            throw Bridge.refuse("retired Fabric transfer argument");
        }
        Bridge.checkApiOperand(value);
        if (expected.isArray() && value instanceof Object[] entries) {
            for (Object item : entries) check(expected.componentType(), item);
        }
    }
}

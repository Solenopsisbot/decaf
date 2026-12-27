package decaf.rt.fabric;

import decaf.rt.Bridge;
import java.io.IOException;
import java.lang.classfile.*;
import java.lang.constant.*;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.Set;

import static java.lang.classfile.ClassFile.*;
import static java.lang.constant.ConstantDescs.*;

/**
 * Fabric Object Builder 24.1.15+e2f63d3e5d with API Lookup 2.0.26+3434d6d95d.
 * The builder, its nest and the product are real loader-local classes. The
 * parent game constructor still dispatches normally, including its count.
 * Supply just the valid-block storage and accessors used by Fabric's two
 * constructor/lookup mixins on that parent. The constructor bridge also
 * keeps the intrusive reference for a verified HashSet product.
 */
public final class BlockEntityBuilders {
    private BlockEntityBuilders() {}

    private static final String PREFIX = "net.fabricmc.fabric.";
    private static final String BUILDER = PREFIX + "api.object.builder.v1.block.entity.FabricBlockEntityTypeBuilder";
    private static final String EXTENDED = PREFIX + "impl.object.builder.ExtendedBlockEntityType";
    private static final String LOOKUP = PREFIX + "api.lookup.v1.block.BlockApiLookup";
    private static final String IMPLEMENTATION = PREFIX + "impl.lookup.block.BlockApiLookupImpl";
    private static final String ACCESSOR = PREFIX + "mixin.lookup.BlockEntityTypeAccessor";

    private static final Map<String, String> LOCAL = Map.of(
            BUILDER, "23650a2be18b0ba02db083acbab6e5be5285b00f56e456e0b221784cb35fe28a",
            BUILDER + "$Factory", "e366353c1bcdb53af731929b5bc5326d8c79160ae538e7ceb542df08252b70bf",
            EXTENDED, "125139c22ddc6be01022c4b3f1fc89ba284467251883782f41b22b0f5a2c1817");

    private static final Map<String, String> API = Map.of(
            LOOKUP, "07e764096ecc23c07775479868d8c0661082e65a58f203c0a25a068b3a7adfbe",
            ACCESSOR, "6d0f1a5c757a33255a33101a2b0ff765d1eac30f4a7407ba1aa637a409cc8963",
            PREFIX + "mixin.object.builder.BlockEntityTypeMixin",
                    "23504de0aefdaadbba6fe749d811db6d1075717c2a561bbedf0e3b3d5380221f");

    private static final Map<String, String> SHIMS = Map.of(
            "net/minecraft/world/level/block/Block.class",
                    "4f2faa33b2d62239e5615d6b7aee9afa2ca80dcb4722e99c7ad2978319e6beee",
            "net/minecraft/world/level/block/entity/BlockEntity.class",
                    "c3603632fe1fc646ff169b531e52e64873f1c06a2aae8d79964f9be5a96b7c0d",
            "net/minecraft/world/level/block/entity/BlockEntityType.class",
                    "3738b99e0ab73102caf27ef050d34091b2a1550b9e761f6b382118566916dd43",
            "net/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier.class",
                    "97373184d95f6720d8c1257ba7190894f16b7d3e174e496c2b3050eedb834719",
            "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityType.class",
                    "b6b918d647e2d2cb442c829226078f2a5fe9a69eb9cd644f362eaa39a84a17f8",
            "net/fabricmc/fabric/mixin/lookup/BlockEntityTypeAccessor.class",
                    "ecb7cff436b798a1501ea6d8ba7be08e322a464ca577d71f0c63bbe7ad21f3f4",
            "net/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup$BlockEntityApiProvider.class",
                    "d06bb47eaa4181966d4148ff877548e12afff13b4f589ddda80c0c6ef759cd51",
            "net/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup$BlockApiProvider.class",
                    "d06f75cedbb54de01c916e976cbf33ef6a5823ca7c3b2f7df555e5e0ccdce3bf");

    static boolean verify(FabricClassLoader loader) throws IOException {
        return TransferApi.verify(loader, SHIMS, LOCAL) && TransferApi.verify(loader, Map.of(), API);
    }

    // Called inside the bridge, after the constructor operand guards.
    // Never iterate a mod collection again or call a mod override.
    private static boolean constructorProduct(Object product, Object blocks) {
        return product != null && product.getClass().getName().equals(EXTENDED)
                && product.getClass().getClassLoader() == decaf.rt.Driver.loader
                && decaf.rt.Driver.loader instanceof FabricClassLoader loader && loader.verifiedBlockEntities
                && blocks != null && blocks.getClass() == java.util.HashSet.class;
    }

    static boolean contains(String name) { return LOCAL.containsKey(name); }

    static boolean matches(String name, byte[] bytes) {
        return contains(name) && TransferApi.digest(bytes).equals(LOCAL.get(name));
    }

    private static final ClassDesc BLOCK = ClassDesc.of("net.minecraft.world.level.block.Block");
    private static final ClassDesc ENTITY = ClassDesc.of("net.minecraft.world.level.block.entity.BlockEntity");
    private static final ClassDesc TYPE = ClassDesc.of("net.minecraft.world.level.block.entity.BlockEntityType");
    private static final ClassDesc SUPPLIER = TYPE.nested("BlockEntitySupplier");
    private static final ClassDesc RESULT = ClassDesc.of(EXTENDED);
    private static final ClassDesc SET = ClassDesc.of("java.util.Set");
    private static final ClassDesc HASH_SET = ClassDesc.of("java.util.HashSet");
    private static final ClassDesc COLLECTION = ClassDesc.of("java.util.Collection");
    private static final ClassDesc SELF = ClassDesc.of("decaf.rt.fabric.BlockEntityBuilders");

    // Array arguments are checked recursively by TransferApi. The two erased
    // collection signatures also need validation. Never make an extra call
    // to an arbitrary mod iterator or accept a different order of effects.
    static void guard(ClassModel owner, MethodModel method, CodeBuilder code) {
        int slot = -1;
        if (owner.thisClass().asSymbol().equals(RESULT) && method.methodName().equalsString(INIT_NAME)) {
            slot = 2;
        } else if (owner.thisClass().asSymbol().equals(ClassDesc.of(BUILDER))
                && method.methodName().equalsString("addBlocks")
                && method.methodTypeSymbol().parameterType(0).equals(COLLECTION)) {
            slot = 1;
        }
        if (slot >= 0) {
            code.aload(slot).ldc(BLOCK).invokestatic(SELF, "checkBlocks",
                    MethodTypeDesc.of(CD_void, COLLECTION, CD_Class));
        }
    }

    public static void checkBlocks(Collection<?> values, Class<?> block) {
        if (values == null) return; // Preserve the JDK's original null check.
        Class<?> type = values.getClass();
        if (type != java.util.HashSet.class && type != java.util.LinkedHashSet.class
                && type != java.util.ArrayList.class && type != java.util.Arrays.asList().getClass()
                && type != List.of().getClass() && type != List.of(1).getClass()
                && type != Set.of().getClass() && type != Set.of(1).getClass()) {
            throw Bridge.refuse("unverified Fabric block collection");
        }
        for (Object value : values) TransferApi.check(block, value);
    }

    // Run after ordinary Mixin processing and before the sandbox and operand
    // guards. The adapted bytes are part of the loader's woven cache key.
    static byte[] adapt(String name, byte[] bytes) {
        if (contains(name)) {
            if (!matches(name, bytes)) throw Bridge.refuse("modified Fabric object builder " + name);
            return name.equals(EXTENDED) ? product(bytes) : bytes;
        }
        if (!name.equals(IMPLEMENTATION)) return bytes;
        if (!TransferApi.matches(name, bytes)) throw Bridge.refuse("modified Fabric block lookup " + name);
        return lookup(bytes);
    }

    private static final String VALID = "decaf$validBlocks";
    private static final String FACTORY = "decaf$factory";

    // The private final references live exactly as long as this product.
    // The builder itself has already made a distinct HashSet. The mixin
    // preserves a direct HashSet argument, otherwise copying at constructor end.
    private static byte[] product(byte[] bytes) {
        ClassFile cf = ClassFile.of();
        ClassTransform retain = ClassTransform.transformingMethodBodies(
                method -> method.methodName().equalsString(INIT_NAME), (code, element) -> {
                    if (element instanceof Instruction i && i.opcode() == Opcode.RETURN) {
                        var mutable = code.newLabel();
                        code.aload(0).aload(1).putfield(RESULT, FACTORY, SUPPLIER)
                                .aload(2).instanceOf(HASH_SET).ifne(mutable)
                                .new_(HASH_SET).dup().aload(2)
                                .invokespecial(HASH_SET, INIT_NAME, MethodTypeDesc.of(CD_void, COLLECTION))
                                .astore(2).labelBinding(mutable)
                                .aload(0).aload(2).putfield(RESULT, VALID, SET);
                    }
                    code.with(element);
                });
        return cf.transformClass(cf.parse(bytes), retain.andThen(new ClassTransform() {
            @Override public void accept(ClassBuilder cb, ClassElement e) { cb.with(e); }
            @Override public void atEnd(ClassBuilder cb) {
                cb.withInterfaceSymbols(ClassDesc.of(ACCESSOR));
                cb.withField(FACTORY, SUPPLIER, ACC_PRIVATE | ACC_FINAL | ACC_SYNTHETIC);
                cb.withField(VALID, SET, ACC_PRIVATE | ACC_FINAL | ACC_SYNTHETIC);
                cb.withMethodBody("getBlocks", MethodTypeDesc.of(SET), ACC_PUBLIC | ACC_SYNTHETIC,
                        code -> code.aload(0).getfield(RESULT, VALID, SET).areturn());
                cb.withMethodBody("addValidBlock", MethodTypeDesc.of(CD_void, BLOCK), ACC_PUBLIC | ACC_SYNTHETIC,
                        code -> code.aload(1).ldc("block")
                                .invokestatic(ClassDesc.of("java.util.Objects"), "requireNonNull",
                                        MethodTypeDesc.of(CD_Object, CD_Object, CD_String)).pop()
                                .aload(0).getfield(RESULT, VALID, SET).aload(1)
                                .invokeinterface(SET, "add", MethodTypeDesc.of(CD_boolean, CD_Object)).pop().return_());
            }
        }));
    }

    // The public lookup interface must stay parent-loaded. Reproduce its
    // registerForBlockEntity default (0..20) on the final implementation
    // only for this product. registerForBlockEntities, the type identity
    // check, putIfAbsent and duplicate warnings are the original API code.
    private static byte[] lookup(byte[] bytes) {
        ClassFile cf = ClassFile.of();
        ClassDesc api = ClassDesc.of(LOOKUP);
        ClassDesc provider = api.nested("BlockEntityApiProvider");
        ClassDesc function = ClassDesc.of("java.util.function.BiFunction");
        MethodTypeDesc signature = MethodTypeDesc.of(CD_void, function, TYPE);
        MethodTypeDesc find = MethodTypeDesc.of(CD_Object, ENTITY, CD_Object);
        MethodTypeDesc apply = MethodTypeDesc.of(CD_Object, function, ENTITY, CD_Object);
        var bootstrap = MethodHandleDesc.ofMethod(DirectMethodHandleDesc.Kind.STATIC,
                ClassDesc.of("java.lang.invoke.LambdaMetafactory"), "metafactory",
                MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String,
                        CD_MethodType, CD_MethodHandle, CD_MethodType));
        var lambda = DynamicCallSiteDesc.of(bootstrap, "find", MethodTypeDesc.of(provider, function), find,
                MethodHandleDesc.ofMethod(DirectMethodHandleDesc.Kind.STATIC, ClassDesc.of(IMPLEMENTATION),
                        "decaf$apply", apply), find);
        return cf.transformClass(cf.parse(bytes), new ClassTransform() {
            @Override public void accept(ClassBuilder cb, ClassElement e) { cb.with(e); }
            @Override public void atEnd(ClassBuilder cb) {
                cb.withMethodBody("decaf$apply", apply, ACC_PRIVATE | ACC_STATIC | ACC_SYNTHETIC,
                        code -> code.aload(0).aload(1).aload(2)
                                .invokeinterface(function, "apply", MethodTypeDesc.of(CD_Object, CD_Object, CD_Object))
                                .areturn());
                cb.withMethodBody("registerForBlockEntity", signature, ACC_PUBLIC | ACC_SYNTHETIC, code -> {
                    var supported = code.newLabel();
                    code.aload(2).ifnull(supported)
                            .aload(2).instanceOf(RESULT).ifne(supported)
                            .aload(0).aload(1).aload(2)
                            .invokespecial(api, "registerForBlockEntity", signature, true).return_()
                            .labelBinding(supported).aload(0).aload(1).invokedynamic(lambda)
                            .iconst_1().anewarray(TYPE).dup().iconst_0().aload(2).aastore()
                            .invokeinterface(api, "registerForBlockEntities",
                                    MethodTypeDesc.of(CD_void, provider, TYPE.arrayType())).return_();
                });
            }
        });
    }
}

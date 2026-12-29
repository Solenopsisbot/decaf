package decaf.rt.fabric;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.ModClassLoader;
import decaf.rt.Placeholders;
import decaf.rt.sandbox.Boundary;
import decaf.rt.sandbox.JarRoots;
import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.ClassBuilder;
import java.lang.classfile.ClassElement;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.ClassModel;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.Instruction;
import java.lang.classfile.Interfaces;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.DynamicCallSiteDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.nio.file.FileVisitor;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.regex.Pattern;

import static java.lang.constant.ConstantDescs.*;

/**
 * Fabric Resource Loader 3.1.2+5d24f3835d's {@code ModNioPackResources}: the files of a mod's
 * own pack folder. The selected module's class runs, in the mod loader and under the ordinary
 * sandbox rewrite, so each read is one the mod could make on the same root
 * ({@link JarRoots}, docs/hotspot/fabric.md "Mod roots").
 *
 * <p>The game and Fabric calls it makes on the way have no host answer. {@link #rewrite} folds
 * the ones whose 26.3 bodies are constants or plain JDK code. {@link #adapt} refuses the class
 * when a Mixin or a class tweaker may change one of them. Two pinned mixins on the pack class
 * itself are followed: what Mixin made of them stays in the class and runs ({@link #merge}).
 *
 * <p>Two things stay counted. No pack made here reaches the game's pack repository, so
 * {@code create} counts for each pack it answers. The pack's {@code PackLocationInfo} is not
 * built, so {@code location()} counts and refuses.
 */
public final class PackFiles {
    private PackFiles() {}

    private static final String PREFIX = "net/fabricmc/fabric/impl/resource/pack/";
    static final String PACK = PREFIX + "ModNioPackResources";
    private static final String VISITOR = PACK + "$1";
    private static final String DEFAULTS = PREFIX + "ModPackResourcesUtil";
    private static final String PACK_TYPE = "net/minecraft/server/packs/PackType";
    private static final String SUPPLIER = "net/minecraft/server/packs/resources/IoSupplier";
    private static final String FILE_UTIL = "net/minecraft/util/FileUtil";
    private static final String LOCATION = "()Lnet/minecraft/server/packs/PackLocationInfo;";
    private static final String CREATE = "(Ljava/lang/String;Lnet/fabricmc/loader/api/ModContainer;"
            + "Ljava/lang/String;Lnet/minecraft/server/packs/PackType;"
            + "Lnet/fabricmc/fabric/api/resource/v1/pack/PackActivationType;Z)L" + PACK + ";";
    private static final String WALK =
            "(Ljava/nio/file/Path;Ljava/nio/file/FileVisitor;)Ljava/nio/file/Path;";

    private static final Map<String, String> LOCAL = Map.of(
            PACK.replace('/', '.'), "f77a3cd7cce908d1bbfc72159807c81527c866fff7f26661023ff80f3a601624",
            VISITOR.replace('/', '.'), "1e04db2a7c27661f4b98df79297df741e340a308b6f6b83db97bf9e6c2105318");

    // Not loaded here. containsDefault is folded from these bytes.
    private static final Map<String, String> FOLDED = Map.of(
            DEFAULTS.replace('/', '.'), "4560593f3c2634a7903b079d84f1b84594ed6eebf85248d399c4e503f05e0466");

    // The parent types the local classes link against.
    private static final Map<String, String> SHIMS = Map.of(
            PACK_TYPE + ".class", "8218e4a51a1d2482506170c7ec63ea424053b93a5f46b1d61b50d179bf9fed44",
            SUPPLIER + ".class", "d9a4c37a2448c35ca5a3e451723f59ac91db8cce4373f76949326580d9aa753a",
            "net/minecraft/server/packs/PackResources.class",
                    "6938e9ce0b1a1a85391c6f4d3ddf4da02148e9e1c112baec2f7361fe827bb118",
            "net/minecraft/server/packs/PackMetadataResources.class",
                    "d17269496ed16653003d678cd4b57a53339f6171f930cda687e51cd35898216b",
            "net/minecraft/server/packs/PackResources$ResourceOutput.class",
                    "ea9611ddc85b8c068950997ed85c37686069e24273904068fc32b3091608fa52",
            "net/fabricmc/fabric/api/resource/v1/pack/ModPackResources.class",
                    "367c452a2dd0bbf60ba447f46edc2a863e12be362c6495bb774a5bbc7e77c780",
            "net/fabricmc/fabric/api/resource/v1/pack/PackActivationType.class",
                    "549ab2ae3325a0afb53e92b2d57a67a8e16e99acf2fa6f64f20df4ad0173c1cd");

    /**
     * Fusion 1.3.17: {@code @ModifyVariable(method = "create", at = @At("STORE"), ordinal = 0)}. Its
     * handler gets the mod's root paths and may add an overrides folder a root's {@code pack.mcmeta}
     * names. It answers its argument itself when no root has that file, or none names a folder.
     */
    private static final String FUSION = "com.supermartijn642.fusion.mixin.fabric.ModNioPackResourcesMixin";
    // The plugin's preApply and postApply do nothing.
    private static final Map<String, String> FUSION_PINS = Map.of(
            FUSION, "4a6e7360cc85bfabb465b092202718e3fe1bad605e5cd8a3f2bb8946da0d497c",
            "com.supermartijn642.fusion.mixin.FusionMixinPlugin",
                    "1b93a8da1bb4ab24cb14f6f453051714844324fd235f10eb39d9727157463bba");

    private static final String RESOURCE_METADATA = "net/minecraft/server/packs/resources/ResourceMetadata";
    private static final String FROM_JSON_STREAM = "(Ljava/io/InputStream;)L" + RESOURCE_METADATA + ";";
    private static final String SECTION_TYPE = "net/minecraft/server/packs/metadata/MetadataSectionType";
    /**
     * The surface with the game types whose 26.3 bodies {@code PackMetadataGson} follows. Each is
     * {@code owner.class}, and none may have a Mixin.
     */
    private static final Map<String, String> METADATA_SHIMS = Map.of(
            RESOURCE_METADATA + ".class", "883edad75d613d42b63e8320647c13f3f326584083f84acee66b1a0137671920",
            RESOURCE_METADATA + "$2.class", "bfa83e47d4a1e2e6c1a8228200af74a3c1494bd58a77843c26d64665775b416b",
            SECTION_TYPE + ".class", "25b6dcfe357684b68714b506b2fe6abd4ea939d00bcbe102ac1f074aa85e2bbf",
            "net/minecraft/util/GsonHelper.class",
                    "e91829d622e7a9235e0710ddbd09fb86895fe6607a48cc8ac5dee4b530f030fd");
    /** Its {@code TYPE}, the one the handler asks for, is made with {@link #FUSION_KEY}. */
    private static final String FUSION_SECTION = "com/supermartijn642/fusion/resources/FusionPackMetadataSection";
    public static final String FUSION_KEY = "fusion";
    private static final Map<String, String> SECTION_PINS = Map.of(FUSION_SECTION.replace('/', '.'),
            "55204ef1baef4d88630d7f940e9f1e48639155906fbe388cb09057a48b48c44d");
    private static final ClassDesc METADATA = ClassDesc.of("decaf.rt.mixin.impl.PackMetadataGson");

    /** CreativeCore 2.14.25: an interface with invokers for {@code getPath} and {@code getFilename}. */
    private static final String ACCESSOR = "team.creative.creativecore.mixin.ModNioResourcePackAccessor";
    private static final Map<String, String> ACCESSOR_PINS = Map.of(
            ACCESSOR, "1f8674c235f58eff18932fd3b80bf6c3b464f00e6efe55c38c3dc89d3f02c5fb");

    /** Whether the selected module and the shims are the ones this follows. */
    static boolean verify(FabricClassLoader loader) throws IOException {
        return TransferApi.verify(loader, SHIMS, LOCAL) && TransferApi.verify(loader, Map.of(), FOLDED);
    }

    static boolean contains(String binaryName) { return LOCAL.containsKey(binaryName); }

    /**
     * The class to define. {@code woven} is {@code original} itself when no Mixin changed it.
     * Mixin has settled by the time a mod class can ask for one of these.
     */
    static byte[] adapt(FabricClassLoader loader, String name, byte[] original, byte[] woven) {
        if (!TransferApi.digest(original).equals(LOCAL.get(name))) {
            throw Bridge.refuse(name + ": selected Fabric pack class changed");
        }
        String internal = name.replace('.', '/');
        List<String> mixins = loader.knownMixins(internal);
        if (mixins == null || !followed(loader, internal, mixins) || mixins.isEmpty() != (woven == original)) {
            throw changed(loader, internal, "<load>", "()V");
        }
        if (!loader.unchangedType(PACK_TYPE)) {
            throw changed(loader, PACK_TYPE, "getDirectory", "()Ljava/lang/String;");
        }
        if (!loader.unchangedType(SUPPLIER)) {
            throw changed(loader, SUPPLIER, "create", "(Ljava/nio/file/Path;)L" + SUPPLIER + ";");
        }
        if (!loader.unchangedType(DEFAULTS)) {
            throw changed(loader, DEFAULTS, "containsDefault", "(Ljava/lang/String;Z)Z");
        }
        return mixins.isEmpty() ? original
                : merge(loader, original, woven, mixins.contains(FUSION), mixins.contains(ACCESSOR));
    }

    /** Whether each of {@code mixins}, all there are on {@code owner}, is a pinned one. */
    private static boolean followed(FabricClassLoader loader, String owner, List<String> mixins) {
        if (mixins.isEmpty()) return true;
        if (!owner.equals(PACK)) return false;
        try {
            for (String mixin : mixins) {
                Map<String, String> pins = mixin.equals(FUSION) ? FUSION_PINS
                        : mixin.equals(ACCESSOR) ? ACCESSOR_PINS : null;
                if (pins == null || !TransferApi.verify(loader, Map.of(), pins)) return false;
            }
            return true;
        } catch (IOException unknown) {
            return false;
        }
    }

    private static decaf.rt.Refused changed(FabricClassLoader loader, String owner, String name, String desc) {
        return Bridge.countAndRefuse(owner, name, desc,
                "a Mixin or class tweaker may change " + owner + loader.mixinNames(owner));
    }

    private static final String HANDLER = "(Ljava/util/List;)Ljava/util/List;";
    private static final String GET_PATH = "(Ljava/lang/String;)Ljava/nio/file/Path;";
    private static final String GET_FILENAME =
            "(Lnet/minecraft/server/packs/PackType;Lnet/minecraft/resources/Identifier;)Ljava/lang/String;";

    /**
     * The pinned class plus the members Mixin added to {@code woven}. {@link #rewrite} goes by the
     * pinned offsets, so the original methods keep their bytes, and it puts Fusion's call back at
     * the one place it can be. Refuses a weave that differs from the pinned class in anything else.
     */
    private static byte[] merge(FabricClassLoader loader, byte[] original, byte[] woven, boolean fusion,
            boolean accessor) {
        // A type the parent cannot name is a mod's. Every frame here is made again by the rewrite.
        ClassFile files = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(
                ClassHierarchyResolver.defaultResolver()
                        .orElse(type -> ClassHierarchyResolver.ClassHierarchyInfo.ofClass(CD_Object))));
        ClassModel before = files.parse(original);
        ClassModel after = files.parse(woven);
        Map<String, MethodModel> pinned = methods(before);
        Map<String, MethodModel> result = methods(after);
        if (!result.keySet().containsAll(pinned.keySet()) || after.fields().size() != before.fields().size()) {
            throw unexpected("a pinned member is gone");
        }
        List<MethodModel> added = new ArrayList<>();
        String handler = null;
        boolean path = false;
        boolean filename = false;
        for (MethodModel method : after.methods()) {
            if (pinned.containsKey(key(method))) continue;
            String name = method.methodName().stringValue();
            String type = method.methodType().stringValue();
            boolean isStatic = (method.flags().flagsMask() & ClassFile.ACC_STATIC) != 0;
            // Mixin makes a handler's name, and a static invoker's, unique in the launch.
            if (fusion && handler == null && isStatic && type.equals(HANDLER) && name.endsWith("$create")) {
                handler = name;
            } else if (accessor && !path && !isStatic && type.equals(GET_PATH) && name.equals("callGetPath")) {
                path = true;
            } else if (accessor && !filename && isStatic && type.equals(GET_FILENAME)
                    && name.contains("callGetFilename")) {
                filename = true;
            } else {
                throw unexpected("added " + name + type);
            }
            added.add(method);
        }
        if ((handler != null) != fusion || path != accessor || filename != accessor) {
            throw unexpected("a mixin's member is missing");
        }
        Set<String> interfaces = new HashSet<>();
        for (var type : before.interfaces()) interfaces.add(type.asInternalName());
        if (accessor) interfaces.add(ACCESSOR.replace('.', '/'));
        if (after.interfaces().size() != interfaces.size()
                || !after.interfaces().stream().allMatch(type -> interfaces.contains(type.asInternalName()))) {
            throw unexpected("interfaces");
        }
        for (var entry : pinned.entrySet()) {
            String create = fusion && entry.getKey().equals("create" + CREATE) ? handler : null;
            if (!sameCode(instructions(entry.getValue()), instructions(result.get(entry.getKey())), create)) {
                throw unexpected("changed " + entry.getKey());
            }
        }
        byte[] merged = files.transformClass(before, new ClassTransform() {
            @Override public void accept(ClassBuilder builder, ClassElement element) {
                builder.with(element instanceof Interfaces ? Interfaces.of(after.interfaces()) : element);
            }

            @Override public void atEnd(ClassBuilder builder) { added.forEach(builder::with); }
        });
        Map<String, MethodModel> kept = methods(files.parse(merged));
        for (var entry : pinned.entrySet()) {
            if (!Arrays.equals(bytecode(entry.getValue()), bytecode(kept.get(entry.getKey())))) {
                throw unexpected("moved " + entry.getKey());
            }
        }
        loader.packRoots = handler;
        return merged;
    }

    private static decaf.rt.Refused unexpected(String what) {
        return Bridge.countAndRefuse(PACK, "<load>", "()V", "unexpected Mixin result for " + PACK + ": " + what);
    }

    private static String key(MethodModel method) {
        return method.methodName().stringValue() + method.methodType().stringValue();
    }

    private static Map<String, MethodModel> methods(ClassModel model) {
        Map<String, MethodModel> methods = new HashMap<>();
        for (MethodModel method : model.methods()) methods.put(key(method), method);
        return methods;
    }

    private static byte[] bytecode(MethodModel method) {
        return method.code().map(code -> ((CodeAttribute) code).codeArray()).orElse(null);
    }

    private static List<Instruction> instructions(MethodModel method) {
        List<Instruction> instructions = new ArrayList<>();
        method.code().ifPresent(code -> {
            for (CodeElement element : code) {
                if (element instanceof Instruction instruction) instructions.add(instruction);
            }
        });
        return instructions;
    }

    /**
     * Whether {@code woven} has {@code pinned}'s instructions, as far as their kinds and the members
     * they call. With a {@code handler}, it must also have {@code rootPaths = handler(rootPaths)}
     * right after {@code create}'s first statement, and nowhere else.
     */
    private static boolean sameCode(List<Instruction> pinned, List<Instruction> woven, String handler) {
        int at = handler == null ? pinned.size() : 3; // aload_1, getRootPaths, astore 6
        int extra = handler == null ? 0 : 3;
        if (woven.size() != pinned.size() + extra) return false;
        if (handler != null && !(woven.get(3) instanceof LoadInstruction load && load.slot() == 6
                && woven.get(4) instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKESTATIC
                && calls(call, PACK, handler) && call.type().equalsString(HANDLER)
                && woven.get(5) instanceof StoreInstruction store && store.slot() == 6)) return false;
        for (int i = 0; i < pinned.size(); i++) {
            Instruction expected = pinned.get(i);
            Instruction found = woven.get(i < at ? i : i + extra);
            if (expected.opcode().kind() != found.opcode().kind()) return false;
            if (expected instanceof InvokeInstruction call && !(found instanceof InvokeInstruction other
                    && calls(other, call.owner().asInternalName(), call.name().stringValue())
                    && other.type().equalsString(call.type().stringValue()))) return false;
        }
        return true;
    }

    private static final ClassDesc SELF = ClassDesc.of("decaf.rt.fabric.PackFiles");
    private static final ClassDesc CD_Path = ClassDesc.of("java.nio.file.Path");
    private static final ClassDesc CD_InputStream = ClassDesc.of("java.io.InputStream");

    /**
     * The element to rewrite in place of {@code element}, or null when nothing is left of it.
     * Offsets are those of the pinned bytes, so each case names one instruction of them.
     * {@code roots} is Fusion's handler in this class, or null.
     */
    static CodeElement rewrite(CodeBuilder code, String source, int offset, CodeElement element, String roots) {
        if (!(element instanceof Instruction) || !source.startsWith(PACK)) return element;
        // The answer only goes from the first of these calls to the second, through a local.
        if (roots != null && source.equals(PACK + "#" + roots)) {
            if (calls(element, RESOURCE_METADATA, "fromJsonStream")) {
                code.invokestatic(METADATA, "fromJsonStream", MethodTypeDesc.of(CD_Object, CD_InputStream));
                return null;
            }
            if (calls(element, RESOURCE_METADATA, "getSection")) {
                // Fusion's TYPE was read, so its class is initialized as on Fabric.
                code.pop().invokestatic(METADATA, "getSection",
                        MethodTypeDesc.of(ClassDesc.of("java.util.Optional"), CD_Object));
                return null;
            }
        }
        switch (source.substring(PREFIX.length())) {
            case "ModNioPackResources#<clinit>" -> {
                if (offset == 17 && calls(element, "java/nio/file/FileSystems", "getDefault")) {
                    // DEFAULT_FS only selects File.exists over Files.exists for the same path.
                    // Never keep the host's file system where a mod could reflect on it.
                    code.aconst_null();
                    return null;
                }
                if (directory(code, element)) return null;
            }
            case "ModNioPackResources#create" -> {
                // After `List rootPaths = mod.getRootPaths()`, where Mixin calls it (sameCode).
                if (offset == 8 && roots != null) {
                    code.aload(6).invokestatic(ClassDesc.ofInternalName(PACK), roots,
                            MethodTypeDesc.ofDescriptor(HANDLER)).astore(6);
                }
                // 180..288 builds the PackLocationInfo from values without side effects.
                if (offset >= 180 && offset < 291) return null;
                if (offset == 291) code.aconst_null();
                if (offset == 334) code.dup().invokestatic(SELF, "created", MethodTypeDesc.of(CD_void, CD_Object));
            }
            case "ModNioPackResources#createOverlay" -> {
                if (offset == 50 && element instanceof FieldInstruction read && read.name().equalsString("metadata")) {
                    code.pop().aconst_null();
                    return null;
                }
            }
            case "ModNioPackResources#location" -> {
                if (offset == 1) {
                    code.pop().invokestatic(SELF, "location", MethodTypeDesc.of(CD_Object))
                            .checkcast(ClassDesc.of("net.minecraft.server.packs.PackLocationInfo"));
                    return null;
                }
            }
            case "ModNioPackResources#readNamespaces", "ModNioPackResources#getFilename" -> {
                if (directory(code, element)) return null;
            }
            case "ModNioPackResources#listResources" -> {
                if (directory(code, element)) return null;
                if (calls(element, "java/nio/file/Files", "walkFileTree")) {
                    code.invokestatic(SELF, "walk", MethodTypeDesc.ofDescriptor(WALK));
                    return null;
                }
            }
            case "ModNioPackResources#openFile" -> {
                if (calls(element, DEFAULTS, "containsDefault")) {
                    code.invokestatic(SELF, "containsDefault", MethodTypeDesc.of(CD_boolean, CD_String, CD_boolean));
                    return null;
                }
            }
            case "ModNioPackResources#getRootResource" -> {
                if (calls(element, FILE_UTIL, "validatePath")) {
                    code.invokestatic(SELF, "validatePath", MethodTypeDesc.of(CD_void, CD_String.arrayType()));
                    return null;
                }
            }
            case "ModNioPackResources$1#<init>" -> {
                // The pinned visitor's own super(). The sandbox refuses this constructor for a mod
                // class, but its JDK body is only Object's. The visitor then runs through walk alone.
                if (offset == 33 && element instanceof InvokeInstruction call
                        && call.opcode() == Opcode.INVOKESPECIAL
                        && calls(call, "java/nio/file/SimpleFileVisitor", "<init>")
                        && call.type().equalsString("()V")) {
                    code.with(call);
                    return null;
                }
            }
            case "ModNioPackResources#getResource", "ModNioPackResources$1#visitFile" -> {
                if (calls(element, SUPPLIER, "create")) return supplier(code);
            }
            default -> {}
        }
        return element;
    }

    private static boolean calls(CodeElement element, String owner, String name) {
        return element instanceof InvokeInstruction call && call.owner().asInternalName().equals(owner)
                && call.name().equalsString(name);
    }

    private static boolean directory(CodeBuilder code, CodeElement element) {
        if (!calls(element, PACK_TYPE, "getDirectory")) return false;
        code.invokestatic(SELF, "directory", MethodTypeDesc.of(CD_String, CD_Object));
        return true;
    }

    /**
     * 26.3 {@code IoSupplier.create(path)} is {@code () -> Files.newInputStream(path)}, which is
     * also the lambda {@code openFile} makes. Use that body, whose read the sandbox rewrites.
     */
    private static InvokeDynamicInstruction supplier(CodeBuilder code) {
        ClassDesc type = ClassDesc.ofInternalName(SUPPLIER);
        var metafactory = MethodHandleDesc.ofMethod(DirectMethodHandleDesc.Kind.STATIC,
                ClassDesc.of("java.lang.invoke.LambdaMetafactory"), "metafactory",
                MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType, CD_MethodType,
                        CD_MethodHandle, CD_MethodType));
        var body = MethodHandleDesc.ofMethod(DirectMethodHandleDesc.Kind.STATIC, ClassDesc.ofInternalName(PACK),
                "lambda$openFile$0", MethodTypeDesc.of(CD_InputStream, CD_Path));
        return InvokeDynamicInstruction.of(code.constantPool().invokeDynamicEntry(DynamicCallSiteDesc.of(
                metafactory, "get", MethodTypeDesc.of(type, CD_Path),
                MethodTypeDesc.of(CD_Object), body, MethodTypeDesc.of(CD_InputStream))));
    }

    /** Refuse a retired class, and a placeholder or foreign operand, at every method entry. */
    static CodeTransform guard(ClassModel owner, MethodModel method, CodeTransform next) {
        return new CodeTransform() {
            @Override public void atStart(CodeBuilder code) {
                code.ldc(owner.thisClass().asSymbol())
                        .invokestatic(SELF, "checkOwner", MethodTypeDesc.of(CD_void, CD_Class));
                int slot = (method.flags().flagsMask() & ClassFile.ACC_STATIC) == 0 ? 1 : 0;
                for (var type : method.methodTypeSymbol().parameterArray()) {
                    if (!type.isPrimitive()) {
                        code.ldc(type).aload(slot)
                                .invokestatic(SELF, "check", MethodTypeDesc.of(CD_void, CD_Class, CD_Object));
                    }
                    slot += TypeKind.from(type).slotSize();
                }
                next.atStart(code);
            }

            @Override public void accept(CodeBuilder code, CodeElement element) { next.accept(code, element); }
            @Override public void atEnd(CodeBuilder code) { next.atEnd(code); }
        };
    }

    public static void checkOwner(Class<?> owner) {
        if (!TransferApi.active() || owner.getClassLoader() != Driver.loader || !contains(owner.getName())) {
            throw Bridge.refuse("retired Fabric pack class");
        }
    }

    public static void check(Class<?> expected, Object value) {
        if (value == null) return; // Let the original bytecode decide null handling.
        Placeholders.check(value, "Fabric pack argument");
        if (!expected.isInstance(value)) throw Bridge.refuse("wrong Fabric pack argument type");
        if (value.getClass().getClassLoader() instanceof ModClassLoader origin && origin != Driver.loader) {
            throw Bridge.refuse("retired Fabric pack argument");
        }
    }

    /**
     * Refuses, before anything is read, unless {@code stream} is a mod's own jar entry and
     * {@code PackMetadataGson} is what the game and Fusion would do with it.
     */
    public static void checkMetadata(InputStream stream) {
        if (!TransferApi.active() || !(Driver.loader instanceof FabricClassLoader loader)) {
            throw Bridge.refuse("retired Fabric pack metadata");
        }
        for (String shim : METADATA_SHIMS.keySet()) {
            String owner = shim.substring(0, shim.length() - ".class".length());
            if (!loader.unchangedType(owner)) throw changedMetadata(loader, owner);
            if (loader.findResource(shim) != null) throw unread("a mod's own " + owner);
        }
        if (!loader.unchangedType(FUSION_SECTION)) throw changedMetadata(loader, FUSION_SECTION);
        try {
            if (!TransferApi.verify(loader, METADATA_SHIMS, SECTION_PINS)) throw unread("another section or shim");
        } catch (IOException unknown) {
            throw unread("an unreadable section or shim");
        }
        if (!IMBlockerVersion.pinnedGson(loader)) throw unread("another Gson");
        if (!JarRoots.ownsInputStream(stream)) throw unread("a stream that is not a mod root's");
    }

    private static decaf.rt.Refused changedMetadata(FabricClassLoader loader, String owner) {
        return unread("a Mixin or class tweaker may change " + owner + loader.mixinNames(owner));
    }

    private static decaf.rt.Refused unread(String why) {
        return Bridge.countAndRefuse(RESOURCE_METADATA, "fromJsonStream", FROM_JSON_STREAM,
                RESOURCE_METADATA + "#fromJsonStream: " + why);
    }

    /** The pack has a section for Fusion. The game would run Fusion's codec on it. */
    public static decaf.rt.Refused fusionSection() {
        return Bridge.countAndRefuse(RESOURCE_METADATA, "getSection", "(L" + SECTION_TYPE + ";)Ljava/util/Optional;",
                RESOURCE_METADATA + "#getSection: a " + FUSION_KEY + " section");
    }

    /** A pack was made, and nothing hands it to the game. No pack, as on Fabric, leaves nothing undone. */
    public static void created(Object pack) {
        if (pack != null) Boundary.countTrusted(PACK, "create", CREATE);
    }

    public static Object location() {
        throw Bridge.countAndRefuse(PACK, "location", LOCATION, PACK + "#location");
    }

    /** 26.3 {@code PackType.getDirectory}: the constants' constructor argument. */
    public static String directory(Object type) {
        return switch (((Enum<?>) type).name()) {
            case "CLIENT_RESOURCES" -> "assets";
            case "SERVER_DATA" -> "data";
            default -> throw Bridge.refuse("unknown pack type " + type);
        };
    }

    /** {@code ModPackResourcesUtil.containsDefault}, 3.1.2. */
    public static boolean containsDefault(String filename, boolean modBundled) {
        return "pack.mcmeta".equals(filename) || modBundled && "pack.png".equals(filename);
    }

    private static final Pattern SEGMENT = Pattern.compile("[-._a-z0-9]+");

    /** 26.3 {@code FileUtil.validatePath}. */
    public static void validatePath(String[] path) {
        var loader = (FabricClassLoader) Driver.loader;
        if (!loader.unchangedType(FILE_UTIL)) {
            throw changed(loader, FILE_UTIL, "validatePath", "([Ljava/lang/String;)V");
        }
        checkSegments(path);
    }

    static void checkSegments(String[] path) {
        if (path.length == 0) throw new IllegalArgumentException("Path must have at least one element");
        for (String segment : path) {
            if (segment.equals("..") || segment.equals(".") || !SEGMENT.matcher(segment).matches()) {
                throw new IllegalArgumentException("Illegal segment " + segment + " in path " + Arrays.toString(path));
            }
        }
    }

    /**
     * {@code Files.walkFileTree} for the pack's own visitor over a mod's root. The sandbox counts
     * a mod's walk because the visitor receives this host's file times. The pinned visitor
     * ignores its attributes, and no other class or path is accepted.
     */
    public static Path walk(Path root, FileVisitor<? super Path> visitor) throws IOException {
        if (!JarRoots.ours(root) || visitor.getClass().getClassLoader() != Driver.loader
                || !visitor.getClass().getName().equals(VISITOR.replace('/', '.'))) {
            throw Bridge.countAndRefuse("java/nio/file/Files", "walkFileTree", WALK, PACK + "#listResources");
        }
        return Files.walkFileTree(root, visitor);
    }
}

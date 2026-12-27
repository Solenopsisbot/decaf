package decaf.rt.fabric;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.ModClassLoader;
import decaf.rt.Placeholders;
import decaf.rt.sandbox.Boundary;
import decaf.rt.sandbox.JarRoots;
import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.TypeKind;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.DynamicCallSiteDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.nio.file.FileVisitor;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Map;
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
 * when a Mixin or a class tweaker may change one of them.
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
        if (woven != original) throw changed(internal, "<load>", "()V");
        if (!loader.unchangedType(internal)) throw changed(internal, "<load>", "()V");
        if (!loader.unchangedType(PACK_TYPE)) throw changed(PACK_TYPE, "getDirectory", "()Ljava/lang/String;");
        if (!loader.unchangedType(SUPPLIER)) {
            throw changed(SUPPLIER, "create", "(Ljava/nio/file/Path;)L" + SUPPLIER + ";");
        }
        if (!loader.unchangedType(DEFAULTS)) throw changed(DEFAULTS, "containsDefault", "(Ljava/lang/String;Z)Z");
        return original;
    }

    private static decaf.rt.Refused changed(String owner, String name, String desc) {
        return Bridge.countAndRefuse(owner, name, desc, "a Mixin or class tweaker may change " + owner);
    }

    private static final ClassDesc SELF = ClassDesc.of("decaf.rt.fabric.PackFiles");
    private static final ClassDesc CD_Path = ClassDesc.of("java.nio.file.Path");
    private static final ClassDesc CD_InputStream = ClassDesc.of("java.io.InputStream");

    /**
     * The element to rewrite in place of {@code element}, or null when nothing is left of it.
     * Offsets are those of the pinned bytes, so each case names one instruction of them.
     */
    static CodeElement rewrite(CodeBuilder code, String source, int offset, CodeElement element) {
        if (!(element instanceof Instruction) || !source.startsWith(PACK)) return element;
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
        if (!((FabricClassLoader) Driver.loader).unchangedType(FILE_UTIL)) {
            throw changed(FILE_UTIL, "validatePath", "([Ljava/lang/String;)V");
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

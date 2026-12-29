package decaf.rt.fabric;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.ModClassLoader;
import decaf.rt.Placeholders;
import decaf.rt.Refused;
import decaf.rt.sandbox.Boundary;
import decaf.rt.sandbox.JarRoots;
import java.io.IOException;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Proxy;
import java.util.List;
import java.util.Map;

import static java.lang.constant.ConstantDescs.*;

/**
 * Fabric Resource Loader 3.1.2+5d24f3835d's {@code ResourceLoader.registerBuiltinPack} with a sub-path
 * and a name. The pinned shims are of 3.0.4, whose interface lacks it, so a direct call would not link
 * (docs/hotspot/fabric.md, "Built-in packs on a sub-path").
 *
 * <p>The answer is whether the selected module's own {@code ModNioPackResources.create} makes a
 * client or a server pack. {@link PackFiles} runs that method, the pinned mixins' code included. What
 * it throws or refuses is thrown here too, and is never turned into an answer.
 *
 * <p>Fabric then adds each pack to a private set that the game's repository reads later. Nothing here
 * does. Each pack counts as one undelivered registration, besides {@code create}'s own count.
 */
public final class BuiltinPacks {
    private BuiltinPacks() {}

    private static final String LOADER = "net/fabricmc/fabric/api/resource/v1/ResourceLoader";
    private static final String IMPL = "net/fabricmc/fabric/impl/resource/ResourceLoaderImpl";
    private static final String ENTRY = IMPL + "$BuiltinPackResourcesEntry";
    private static final String CONTAINER = "net/fabricmc/loader/api/ModContainer";
    private static final String ACTIVATION = "net/fabricmc/fabric/api/resource/v1/pack/PackActivationType";
    private static final String PACK_TYPE = "net/minecraft/server/packs/PackType";
    private static final String IDENTIFIER = "net/minecraft/resources/Identifier";
    private static final String CHAT = "net/minecraft/network/chat/";
    private static final String MUTABLE = CHAT + "MutableComponent";
    private static final String NAME = "registerBuiltinPack";
    private static final String DESC = "(L" + IDENTIFIER + ";Ljava/lang/String;L" + CONTAINER + ";L"
            + CHAT + "Component;L" + ACTIVATION + ";)Z";

    // The shim without the overload. Any other shim links the call, and the bridge counts it.
    private static final Map<String, String> SHIMS = Map.of(
            LOADER + ".class", "5c5132bd0e7c42f227d1910cc0f1f62971128944c6f0132f030f2c6b63a8e2f5");

    // Read for what they do. They are not loaded here.
    private static final Map<String, String> FOLLOWED = Map.of(
            LOADER.replace('/', '.'), "2e61133fb93b84d44aca71c8d44df214c8b23313d1a65294c18070dd7b523dc7",
            IMPL.replace('/', '.'), "f1c9550b7d6c812a04eb36c42c9c6e77fc423180f490a6dc951f938510c774be",
            ENTRY.replace('/', '.'), "056682bce4907f9325a9f87e355c27952ee7da999014b63b68c8b748f7000b2f");

    /** CristelLib 3.1.13: one hook, at the tail of {@code registerBuiltinResourcePacks}. */
    private static final String CRISTEL = "de.cristelknight.cristellib.mixin.ResourceLoaderImplMixin";
    private static final Map<String, String> CRISTEL_PINS = Map.of(
            CRISTEL, "0e39fad647a14a574bde185d90c97a95e2467cc81b5daed47367fb286b06e641");

    // The call itself, and the hash of a plain literal name that HashSet.add takes.
    private static final List<String> UNCHANGED = List.of(LOADER, ENTRY, MUTABLE, CHAT + "Style",
            CHAT + "contents/PlainTextContents", CHAT + "contents/PlainTextContents$LiteralContents");

    /** Whether the selected module and the shim are the ones this follows. */
    static boolean verify(FabricClassLoader loader) throws IOException {
        return TransferApi.verify(loader, SHIMS, FOLLOWED);
    }

    /** The one overload a mod of the pinned pack calls on the interface. */
    static boolean relevant(InvokeInstruction call) {
        return call.opcode() == Opcode.INVOKESTATIC && call.isInterface()
                && call.owner().asInternalName().equals(LOADER)
                && call.name().equalsString(NAME) && call.type().equalsString(DESC);
    }

    /** {@code source} is the calling method, {@code owner#name}. */
    static void emit(CodeBuilder code, String source) {
        code.ldc(ClassDesc.ofInternalName(source.substring(0, source.lastIndexOf('#'))))
                .invokestatic(ClassDesc.of(BuiltinPacks.class.getName()), "register",
                        MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object, CD_Object, CD_Object, CD_Object, CD_Class));
    }

    /** {@code ResourceLoaderImpl.registerBuiltinPack}, 3.1.2. */
    public static boolean register(Object id, Object subPath, Object container, Object name, Object activation,
            Class<?> caller) throws Throwable {
        if (!TransferApi.active() || caller.getClassLoader() != Driver.loader
                || !(Driver.loader instanceof FabricClassLoader loader) || !loader.followsBuiltinPacks()) {
            throw Bridge.refuse("retired Fabric built-in pack call");
        }
        for (String type : UNCHANGED) {
            if (!loader.unchangedType(type)) throw changed(loader, type);
        }
        if (!followed(loader, loader.hostTypeMixins(IMPL))) throw changed(loader, IMPL);

        MethodHandle getRoots;
        MethodHandle create;
        Object clientType;
        Object serverType;
        try {
            Class<?> containerType = type(loader, CONTAINER);
            Class<?> activationType = type(loader, ACTIVATION);
            operand(type(loader, IDENTIFIER), id);
            operand(String.class, subPath);
            operand(containerType, container);
            Class<?> literalType = type(loader, MUTABLE);
            operand(literalType, name);
            // Only the shim's own toString is backed by the host's bare-literal check.
            if (name.getClass() != literalType) throw refused("a name other than a plain literal");
            operand(activationType, activation);
            Class<?> pack = type(loader, PackFiles.PACK);
            if (pack.getClassLoader() != loader) throw refused("another ModNioPackResources");
            Class<?> packType = type(loader, PACK_TYPE);
            clientType = packType.getField("CLIENT_RESOURCES").get(null);
            serverType = packType.getField("SERVER_DATA").get(null);
            MethodHandles.Lookup lookup = MethodHandles.publicLookup();
            getRoots = lookup.findVirtual(containerType, "getRootPaths", MethodType.methodType(List.class));
            create = lookup.findStatic(pack, "create", MethodType.methodType(pack, String.class,
                    containerType, String.class, packType, activationType, boolean.class));
        } catch (ReflectiveOperationException impossible) {
            // Never an exception a mod could take for Fabric's own.
            throw refused("missing " + impossible.getMessage());
        }

        // A mod's own container would run its code here. So would the hash of a name with a mod's
        // contents or events. The host prints "literal{" only for unstyled text without siblings.
        // A Proxy's class can be the parent loader's while its handler is a mod's.
        if (container.getClass().getClassLoader() instanceof ModClassLoader
                || Proxy.isProxyClass(container.getClass())) {
            throw refused("a mod's own ModContainer");
        }
        String plain = name.toString();
        if (plain == null || !plain.startsWith("literal{")) throw refused("a name other than a plain literal");
        Object roots = getRoots.invoke(container);
        Placeholders.check(roots, "Fabric pack roots");
        // With these roots the file system's separator is '/', so the sub-path stays as it is.
        if (!(roots instanceof List<?> paths) || paths.isEmpty() || !paths.stream().allMatch(JarRoots::ours)) {
            throw refused("mod roots that are not a jar's");
        }

        String text = id.toString();
        Object client = create.invoke(text, container, (String) subPath, clientType, activation, false);
        Object server = create.invoke(text, container, (String) subPath, serverType, activation, false);
        if (client != null) Boundary.countTrusted(LOADER, NAME, DESC);
        if (server != null) Boundary.countTrusted(LOADER, NAME, DESC);
        return client != null || server != null;
    }

    /** Whether {@code mixins}, all there are on {@code ResourceLoaderImpl}, leave the method alone. */
    private static boolean followed(FabricClassLoader loader, List<String> mixins) {
        if (mixins == null || mixins.isEmpty()) return mixins != null;
        try {
            return mixins.equals(List.of(CRISTEL)) && TransferApi.verify(loader, Map.of(), CRISTEL_PINS);
        } catch (IOException unknown) {
            return false;
        }
    }

    private static Class<?> type(FabricClassLoader loader, String internal) throws ClassNotFoundException {
        return Class.forName(internal.replace('/', '.'), false, loader);
    }

    private static void operand(Class<?> expected, Object value) {
        if (value == null) throw refused("a null argument");
        Placeholders.check(value, "Fabric pack argument");
        if (!expected.isInstance(value)) throw refused("a " + value.getClass().getName() + " argument");
        PackFiles.check(expected, value);
    }

    private static Refused changed(FabricClassLoader loader, String owner) {
        return refused("a Mixin or class tweaker may change " + owner + loader.mixinNames(owner));
    }

    private static Refused refused(String why) {
        return Bridge.countAndRefuse(LOADER, NAME, DESC, LOADER + "#" + NAME + ": " + why);
    }
}

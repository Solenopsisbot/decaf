package decaf.rt.fabric;

import decaf.rt.Bridge;
import decaf.rt.Placeholders;
import decaf.rt.ModClassLoader;
import decaf.rt.sandbox.AsyncFiles;
import java.io.IOException;
import java.lang.classfile.*;
import java.lang.classfile.instruction.*;
import java.lang.constant.*;
import java.lang.reflect.Field;

/**
 * Kuma 26.3.0.4's instance accessor. The game shim lives in the parent
 * loader and cannot implement a child interface. Only lower the adjacent
 * cast/invoke pair in the verified InputBinding.of(KeyMapping). Never hand
 * a fabricated interface reference to a mod.
 */
public final class ClientKeyAccessor {
    static final String MAPPING = "net/minecraft/client/KeyMapping";
    private static final String KUMA = "net/blay09/mods/kuma/";
    static final String ACCESSOR = KUMA + "mixin/KeyMappingAccessor";
    private static final String DIGEST = "1aec1e53eb6a85e249655f9d298e577e296ead7aef13cf64c05555c5adfd2d1a";
    static final String BINDING = KUMA + "api/InputBinding";
    static final String BINDING_DIGEST = "641fbd9bde63917c6e0e548aa94f79323f670bd3908d310ff25ce769f0abc165";
    private static final String KEY = "Lcom/mojang/blaze3d/platform/InputConstants$Key;";
    private static final ClassDesc SELF = ClassDesc.of(ClientKeyAccessor.class.getName());

    // The verified plugin only conditions ControllingKeyEntryMixin. It
    // accepts both KeyMapping mixins unconditionally on the client.
    static boolean selected(ModClassLoader loader, String path) {
        return matches(loader, path, "e6fc324ee06ab280522deaeee520a6bf9f85b4230247d7ff92925a82368e5e78")
                && matches(loader, ACCESSOR + ".class", DIGEST)
                && matches(loader, KUMA + "KumaMixinPlugin.class",
                        "2abd5a84544cb00842b1bc62c216a85e9fd08621c8a8bfae22fcfa5d0bd79f1e")
                && matches(loader, KUMA + "mixin/KeyMappingMixin.class",
                        "7d1477c9534dd470ee8985578164673340080cc5aaada51ad949ea219028c953");
    }

    private static boolean matches(ModClassLoader loader, String name, String digest) {
        var url = loader.findResource(name);
        if (url == null) return false;
        try (var in = loader.openResource(url)) {
            return digest.equals(AsyncFiles.digest(in.readAllBytes()));
        } catch (IOException unreadable) {
            return false;
        }
    }

    static boolean relevant(CodeElement element) {
        if (element instanceof TypeCheckInstruction type) {
            String name = type.type().asInternalName();
            return name.equals(ACCESSOR) || name.equals(KUMA + "api/KumaKeyMapping");
        }
        return element instanceof InvokeInstruction call && call.owner().asInternalName().equals(ACCESSOR);
    }

    static boolean rewrite(CodeBuilder code, CodeElement element, String source, int offset) {
        if (!relevant(element)) return false;
        if (source.equals(BINDING + "#of")) {
            if (offset == 5 && element instanceof TypeCheckInstruction cast && cast.opcode() == Opcode.CHECKCAST
                    && cast.type().asInternalName().equals(ACCESSOR)) {
                // Resolve the actual interface under Mixin, retaining the operand.
                code.ldc(cast.type().asSymbol()).pop();
                return true;
            }
            if (offset == 8 && element instanceof InvokeInstruction call
                    && call.opcode() == Opcode.INVOKEINTERFACE && call.name().equalsString("getKey")
                    && call.type().equalsString("()" + KEY)) {
                code.invokestatic(SELF, "currentKey",
                        MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;)Ljava/lang/Object;"))
                        .checkcast(ClassDesc.ofDescriptor(KEY));
                return true;
            }
        }
        if (element instanceof TypeCheckInstruction type) {
            // Let the ordinary rewrite still handle the original instruction.
            code.dup().ldc(type.type().asSymbol()).invokestatic(SELF, "checkInterface",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/Class;)V"));
        }
        return false;
    }

    public static void checkInterface(Object value, Class<?> type) throws ClassNotFoundException {
        Placeholders.check(value, "Kuma key mapping interface");
        if (value != null && mapping().isInstance(value) && !type.isInstance(value)) {
            // A false instanceof would skip the managed-state check or use a
            // fresh KeyModifiers.none() in place of the stored reference.
            throw Bridge.countAndRefuse(MAPPING, "<injectedInterface>", "()V", type.getName());
        }
    }

    private static Class<?> mapping() throws ClassNotFoundException {
        return Class.forName(MAPPING.replace('/', '.'), false, ClientKeyAccessor.class.getClassLoader());
    }

    public static void requireInitialized(Object defaultKey) {
        if (defaultKey == null) {
            throw Bridge.countAndRefuse(MAPPING, "defaultKey", KEY, "uninitialized mapping");
        }
    }

    /**
     * Called by the local input overlay before it hands out or registers a category. The overlay
     * carries vanilla's registry and at most Fabric's sort. Under any other or unresolved Mixin
     * selection the real result is unknown, so count the member instead of answering.
     */
    public static void requireCategories(boolean fabricSort, String name, String desc) {
        if (!Bridge.keyCategoriesExact(fabricSort)) {
            throw Bridge.countAndRefuse(MAPPING + "$Category", name, desc, "unresolved category Mixins");
        }
    }

    public static Object currentKey(Object value) throws ReflectiveOperationException {
        Placeholders.check(value, "Kuma getKey");
        Class<?> owner = mapping();
        if (value != null && value.getClass() == owner) {
            Field initial = owner.getDeclaredField("defaultKey");
            Field current = owner.getDeclaredField("key");
            if (initial.trySetAccessible() && current.trySetAccessible()) {
                requireInitialized(initial.get(value));
                Object key = current.get(value);
                Placeholders.check(key, "Kuma current key");
                return key;
            }
        }
        throw Bridge.countAndRefuse(MAPPING, "key", KEY, "unverified Kuma mapping");
    }
}

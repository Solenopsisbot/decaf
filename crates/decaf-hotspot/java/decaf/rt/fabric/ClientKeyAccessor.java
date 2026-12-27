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
import java.lang.reflect.InvocationTargetException;
import java.util.IdentityHashMap;
import java.util.Map;

/**
 * Kuma 26.3.0.4's instance accessor. The game shim lives in the parent
 * loader and cannot implement a child interface. Only lower the adjacent
 * cast/invoke pair in the verified InputBinding.of(KeyMapping). Never hand
 * a fabricated interface reference to a mod.
 *
 * <p>Kuma's other KeyMapping mixin adds {@code KumaKeyMapping} and its four
 * private fields. Those fields are reached only through that interface, and no
 * other reviewed mixin on the class names them. {@link State} holds them beside
 * the shim, for the calls of {@link #STATE_USERS} alone. The mixin's injectors
 * (isDown, same, matches...) are not run here: those members still count.
 */
public final class ClientKeyAccessor {
    static final String MAPPING = "net/minecraft/client/KeyMapping";
    private static final String KUMA = "net/blay09/mods/kuma/";
    static final String ACCESSOR = KUMA + "mixin/KeyMappingAccessor";
    private static final String DIGEST = "1aec1e53eb6a85e249655f9d298e577e296ead7aef13cf64c05555c5adfd2d1a";
    static final String BINDING = KUMA + "api/InputBinding";
    static final String BINDING_DIGEST = "641fbd9bde63917c6e0e548aa94f79323f670bd3908d310ff25ce769f0abc165";
    private static final String KEY = "Lcom/mojang/blaze3d/platform/InputConstants$Key;";
    private static final String STATE = KUMA + "api/KumaKeyMapping";
    // Kuma 26.3.0.4's classes that cast a KeyMapping to KumaKeyMapping, outside its
    // screens. The cast's result never leaves the method, so only its calls need lowering.
    private static final Map<String, String> STATE_USERS = Map.of(
            KUMA + "ManagedVanillaKeyMapping",
            "1391431ecff3e412c13f3f3d91542756b8870cd7c6545bc36be0fded9207fc2a",
            KUMA + "ManagedWrappedKeyMapping",
            "8bfffb61f8861052bbb805d5e4a67be9bec57fc3122263f1b6bb202711263c86",
            KUMA + "WrappedManagedKeyMappingBuilder",
            "05b99f53a464e0a9334f43d5966426701f4ade1064bb3afdc0f2993783d36599",
            KUMA + "NativeKeyModifierReconciler",
            "98ac90de2e5e2f426e48f02fcf839cb2c339fbcc26885ff5c2f3edeb4899f0c9",
            KUMA + "api/Kuma",
            "7126481eba87c38604674ea2f79eab88f38e13b30dbce39681b52030dc8fdc55");
    private static final String INPUT = "com/mojang/blaze3d/platform/InputConstants";
    private static final String KEY_EVENT = "net/minecraft/client/input/KeyEvent";
    private static final String EVENT_KEY = "(L" + KEY_EVENT + ";)" + KEY;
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

    /** Whether {@code woven}, the final bytes of the class {@code internal}, is a state user as shipped. */
    static boolean stateUser(String internal, byte[] woven) {
        String digest = STATE_USERS.get(internal);
        return digest != null && digest.equals(AsyncFiles.digest(woven));
    }

    static boolean relevant(CodeElement element) {
        if (element instanceof TypeCheckInstruction type) {
            String name = type.type().asInternalName();
            return name.equals(ACCESSOR) || name.equals(STATE);
        }
        if (!(element instanceof InvokeInstruction call)) return false;
        String owner = call.owner().asInternalName();
        return owner.equals(ACCESSOR) || owner.equals(STATE) || eventKey(call);
    }

    private static boolean eventKey(InvokeInstruction call) {
        return call.opcode() == Opcode.INVOKESTATIC && call.owner().asInternalName().equals(INPUT)
                && call.name().equalsString("getKey") && call.type().equalsString(EVENT_KEY);
    }

    static boolean rewrite(CodeBuilder code, CodeElement element, String source, int offset, boolean stateUser) {
        if (source.equals(BINDING + "#key") && eventKey(code, element, offset)) return true;
        if (!relevant(element)) return false;
        if (stateUser && state(code, element)) return true;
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

    /**
     * The verified {@code InputBinding.key(int, KeyModifiers)} makes {@code new KeyEvent(code, 0, 0)}
     * only to pass it to {@code InputConstants.getKey(KeyEvent)}, which is
     * {@code KEYBOARD.getOrCreate(event.key())}. Keep the code, and drop the event nothing else sees.
     */
    private static boolean eventKey(CodeBuilder code, CodeElement element, int offset) {
        if (offset == 4 && element instanceof NewObjectInstruction made
                && made.className().asInternalName().equals(KEY_EVENT)) return true;
        if (offset == 7 && element instanceof StackInstruction stack && stack.opcode() == Opcode.DUP) return true;
        if (!(element instanceof InvokeInstruction call)) return false;
        if (offset == 11 && call.opcode() == Opcode.INVOKESPECIAL
                && call.owner().asInternalName().equals(KEY_EVENT) && call.type().equalsString("(III)V")) {
            code.pop2();
            return true;
        }
        if (offset != 14 || !eventKey(call)) return false;
        code.invokestatic(SELF, "keyboardKey", MethodTypeDesc.ofDescriptor("(I)Ljava/lang/Object;"))
                .checkcast(ClassDesc.ofDescriptor(KEY));
        return true;
    }

    /** Lower one use of {@code KumaKeyMapping} in a class {@link #stateUser} accepted. */
    private static boolean state(CodeBuilder code, CodeElement element) {
        if (element instanceof TypeCheckInstruction type && type.type().asInternalName().equals(STATE)) {
            boolean cast = type.opcode() == Opcode.CHECKCAST;
            // The verifier takes any reference where an interface is expected, and
            // every call on the result is lowered below.
            code.ldc(type.type().asSymbol()).invokestatic(SELF, cast ? "castState" : "hasState",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/Class;)"
                            + (cast ? "Ljava/lang/Object;" : "Z")));
            return true;
        }
        if (!(element instanceof InvokeInstruction call) || call.opcode() != Opcode.INVOKEINTERFACE
                || !call.owner().asInternalName().equals(STATE)) return false;
        String name = call.name().stringValue();
        var owner = call.owner().asSymbol();
        if (name.equals("kuma$isManaged")) {
            code.ldc(owner).invokestatic(SELF, "isManaged",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/Class;)Z"));
        } else if (name.startsWith("kuma$get")) {
            code.ldc(owner).ldc(name).invokestatic(SELF, "getState", MethodTypeDesc.ofDescriptor(
                    "(Ljava/lang/Object;Ljava/lang/Class;Ljava/lang/String;)Ljava/lang/Object;"))
                    .checkcast(call.typeSymbol().returnType());
        } else if (name.startsWith("kuma$set")) {
            code.ldc(owner).ldc(name).invokestatic(SELF, "setState", MethodTypeDesc.ofDescriptor(
                    "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Class;Ljava/lang/String;)V"));
        } else {
            return false;
        }
        return true;
    }

    /** The fields Kuma's {@code KeyMappingMixin} adds to one mapping, as its initializer leaves them. */
    private static final class State {
        Object managed;
        Object defaults;
        Object modifiers;
        Object context;

        State(ClassLoader mods) throws ReflectiveOperationException {
            // Two calls: the mixin gives each field its own mutable KeyModifiers.
            var none = Class.forName((KUMA + "api/KeyModifiers").replace('/', '.'), true, mods).getMethod("none");
            defaults = none.invoke(null);
            modifiers = none.invoke(null);
            context = Class.forName((KUMA + "api/KeyConflictContext").replace('/', '.'), true, mods)
                    .getField("UNIVERSAL").get(null);
        }
    }

    // Kept by the mod loader's own interface class, so the states end with that loader.
    // By identity: no equals or hashCode of the mapping runs.
    private static final ClassValue<Map<Object, State>> STATES = new ClassValue<>() {
        @Override protected Map<Object, State> computeValue(Class<?> type) {
            return new IdentityHashMap<>();
        }
    };

    private static State stateOf(Object value, Class<?> type) throws ReflectiveOperationException {
        requireState(value, type);
        var states = STATES.get(type);
        synchronized (states) {
            State state = states.get(value);
            if (state == null) {
                state = new State(type.getClassLoader());
                states.put(value, state);
            }
            return state;
        }
    }

    /**
     * Only a mapping the overlay's own constructor finished, of the class itself, has these
     * fields for certain, and only while every mixin on that class is a reviewed one.
     */
    private static void requireState(Object value, Class<?> type) throws ReflectiveOperationException {
        Class<?> owner = mapping();
        if (value.getClass() == owner && Bridge.keyMixinsReviewed(MAPPING)) {
            Field initial = owner.getDeclaredField("defaultKey");
            if (initial.trySetAccessible() && initial.get(value) != null) return;
        }
        throw Bridge.countAndRefuse(MAPPING, "<injectedInterface>", "()V", type.getName());
    }

    /** {@code value instanceof KumaKeyMapping}. */
    public static boolean hasState(Object value, Class<?> type) throws ReflectiveOperationException {
        Placeholders.check(value, "Kuma key mapping interface");
        if (value == null) return false;
        if (type.isInstance(value)) return true;
        if (!mapping().isInstance(value)) return false;
        requireState(value, type);
        return true;
    }

    /** {@code (KumaKeyMapping) value}, whose uses are all lowered. */
    public static Object castState(Object value, Class<?> type) throws ReflectiveOperationException {
        return value == null || hasState(value, type) ? value : type.cast(value);
    }

    public static boolean isManaged(Object value, Class<?> type) throws Throwable {
        if (type.isInstance(value)) return (boolean) dispatch(value, type, "kuma$isManaged");
        return stateOf(java.util.Objects.requireNonNull(value), type).managed != null;
    }

    public static Object getState(Object value, Class<?> type, String name) throws Throwable {
        if (type.isInstance(value)) return dispatch(value, type, name);
        State state = stateOf(java.util.Objects.requireNonNull(value), type);
        return switch (name) {
            case "kuma$getManagedKeyMapping" -> state.managed;
            case "kuma$getDefaultModifiers" -> state.defaults;
            case "kuma$getModifiers" -> state.modifiers;
            case "kuma$getConflictContext" -> state.context;
            default -> throw new NoSuchMethodError(name);
        };
    }

    public static void setState(Object value, Object field, Class<?> type, String name) throws Throwable {
        if (type.isInstance(value)) {
            dispatch(value, type, name, field);
            return;
        }
        State state = stateOf(java.util.Objects.requireNonNull(value), type);
        switch (name) {
            case "kuma$setManagedKeyMapping" -> state.managed = field;
            case "kuma$setDefaultModifiers" -> state.defaults = field;
            // The one setter of the mixin that replaces null.
            case "kuma$setModifiers" -> state.modifiers = field != null ? field
                    : new State(type.getClassLoader()).modifiers;
            case "kuma$setConflictContext" -> state.context = field;
            default -> throw new NoSuchMethodError(name);
        }
    }

    /** A mod's own implementation of the interface keeps its ordinary call. */
    private static Object dispatch(Object value, Class<?> type, String name, Object... args) throws Throwable {
        for (var method : type.getMethods()) {
            if (!method.getName().equals(name) || method.getParameterCount() != args.length) continue;
            try {
                return method.invoke(value, args);
            } catch (InvocationTargetException thrown) {
                throw thrown.getCause();
            }
        }
        throw new NoSuchMethodError(name);
    }

    /** {@code InputConstants.getKey(new KeyEvent(code, 0, 0))}. */
    public static Object keyboardKey(int code) throws ReflectiveOperationException {
        if (Bridge.keyMixinsReviewed(INPUT) && Bridge.keyMixinsReviewed(INPUT + "$Type")
                && Bridge.keyMixinsReviewed(INPUT + "$Key") && Bridge.keyMixinsReviewed(KEY_EVENT)) {
            Class<?> type = Class.forName((INPUT + "$Type").replace('/', '.'), true,
                    ClientKeyAccessor.class.getClassLoader());
            Object keyboard = type.getField("KEYBOARD").get(null);
            if (keyboard != null) return type.getMethod("getOrCreate", int.class).invoke(keyboard, code);
        }
        throw Bridge.countAndRefuse(INPUT, "getKey", EVENT_KEY, "unresolved input Mixins");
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

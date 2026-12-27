package decaf.rt;

import java.lang.classfile.CodeBuilder;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.Map;
import java.util.function.Consumer;

/**
 * The event class of a method reference given to GlitchCore 26.3.0.0.5's {@code EventManager.addListener}
 * (docs/hotspot/fabric.md, "GlitchCore listeners").
 *
 * <p>GlitchCore asks typetools 0.6.3, which reads the class's constant pool through JDK internals.
 * The sandbox refuses that, so typetools answers {@code Unknown} and GlitchCore throws. The call site
 * already names the type in its public {@code LambdaMetafactory} arguments, and {@link Lambdas}
 * records it. Typetools still runs first, with its refusal and its counts. Only its {@code Unknown}
 * is replaced, and only for a class the JDK made at a recorded site. A listener cannot choose the
 * answer: {@code Object.getClass} is final and nothing here calls a method the listener defines.
 */
public final class GlitchEvents {
    private GlitchEvents() {}

    /** The one class whose code this changes. */
    public static final String MANAGER = "glitchcore/event/EventManager";
    private static final String EVENT = "glitchcore.event.Event";
    private static final String RESOLVER = "net.jodah.typetools.TypeResolver";
    private static final String UNKNOWN = RESOLVER + "$Unknown";

    /** SHA-256 of each class file as its jar ships it. */
    private static final Map<String, String> PINS = Map.of(
            MANAGER.replace('/', '.'), "e7fdef73b3935532e931fc48c452c7e1b5406bc6c7673dbf204c837fd08e1dc9",
            EVENT, "7362a31a0a474bbcdb8e79e86f7cf662bd0ca8b2b08b468d31d4678c7c2d389a",
            RESOLVER, "d5114a278fa59fe01846ed242dd92b6cc36313e0915613c0159f791df92bce54",
            UNKNOWN, "a461d6e0226b3e40054415524d09af57c7e55a8409e46f75f8a6ee0f69924823");

    /** Whether {@link ModClassLoader} keeps the source digest of {@code binaryName} for {@link #listener}. */
    public static boolean watched(String binaryName) {
        return PINS.containsKey(binaryName);
    }

    /**
     * {@code getEventClass} is {@code ldc Consumer; aload_0; getClass; invokestatic resolveRawArgument;
     * astore_1}, the last at offset 11. {@code bytes} are the class after any Mixin, so a changed
     * class gets no plan. Every instruction keeps its ordinary rewrite but the store, before
     * which {@link #listener} sees the answer. The method is always rewritten: it calls {@code getClass}.
     */
    public static Map<String, Map<Integer, Consumer<CodeBuilder>>> plan(byte[] bytes) {
        if (!PINS.get(MANAGER.replace('/', '.')).equals(decaf.rt.sandbox.AsyncFiles.digest(bytes))) return Map.of();
        return Map.of("getEventClass(Ljava/util/function/Consumer;)Ljava/lang/Class;", Map.of(
                11, code -> code.aload(0).invokestatic(ClassDesc.of("decaf.rt.GlitchEvents"), "listener",
                        MethodTypeDesc.ofDescriptor("(Ljava/lang/Class;Ljava/lang/Object;)Ljava/lang/Class;"))
                        .astore(1)));
    }

    /** {@code answer}, or the recorded event class when typetools did not know {@code consumer}'s. */
    public static Class<?> listener(Class<?> answer, Object consumer) {
        ModClassLoader loader = Driver.loader;
        if (loader == null || answer == null || consumer == null || answer.getClassLoader() != loader
                || !answer.getName().equals(UNKNOWN)) return answer;
        Class<?> event = Lambdas.consumerEvent(consumer, loader);
        if (event == null) return answer;
        try {
            // Loading records the digest. Nothing is initialized.
            Class<?> base = Class.forName(EVENT, false, loader);
            if (base.getClassLoader() != loader || !base.isAssignableFrom(event)) return answer;
        } catch (ClassNotFoundException | LinkageError unavailable) {
            return answer;
        }
        // Asked at the call, so a cached rewrite proves nothing. Null for a class a Mixin changed.
        for (Map.Entry<String, String> pin : PINS.entrySet()) {
            if (!pin.getValue().equals(loader.sourceDigest(pin.getKey()))) return answer;
        }
        return event;
    }
}

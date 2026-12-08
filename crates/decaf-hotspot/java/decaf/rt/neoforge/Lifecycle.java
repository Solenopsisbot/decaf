package decaf.rt.neoforge;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.sandbox.Boundary;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.concurrent.CompletableFuture;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * Executes the mod's own bytecode. Decaf's host selects the constructors, posts and callbacks.
 *
 * <p>Every call into mod code runs inside H6's {@link Boundary#stageGuard}: a sandbox refusal
 * that a constructor, listener or deferred task catches still fails the lifecycle stage.
 */
public final class Lifecycle {
    private Lifecycle() {}

    /** Loads and initializes a class with the mod's loader. */
    public static Class<?> initialize(String name) {
        // A subscriber class's static initializer is mod code too: guard it like the rest.
        Class<?>[] loaded = new Class<?>[1];
        guarded(() -> loaded[0] = Class.forName(name.replace('/', '.'), true, Driver.loader));
        return loaded[0];
    }

    interface Action { void run() throws Throwable; }

    private static void guarded(Action action) {
        Boundary.stageGuard(() -> {
            try {
                action.run();
            } catch (RuntimeException | Error failure) {
                throw failure;
            } catch (Throwable checked) {
                // The caller reports the JVM's own exception; do not wrap it.
                throw Lifecycle.<RuntimeException>sneaky(checked);
            }
        });
    }

    @SuppressWarnings("unchecked")
    private static <E extends Throwable> E sneaky(Throwable failure) throws E {
        throw (E) failure;
    }

    /** The constructor {@code descriptor} with FML's three injectables; anything else is refused. */
    public static void construct(String name, String descriptor, Object bus, Object container,
            Object dist) {
        guarded(() -> constructMod(name, descriptor, bus, container, dist));
    }

    private static void constructMod(String name, String descriptor, Object bus, Object container,
            Object dist) throws Throwable {
        Class<?> cls = Class.forName(name.replace('/', '.'), true, Driver.loader);
        var type = MethodType.fromMethodDescriptorString(descriptor, Driver.loader);
        Object[] args = new Object[type.parameterCount()];
        for (int i = 0; i < args.length; i++) {
            Class<?> param = type.parameterType(i);
            args[i] = switch (param.getName()) {
                case "net.neoforged.bus.api.IEventBus" -> bus;
                case "net.neoforged.fml.ModContainer" -> container;
                case "net.neoforged.api.distmarker.Dist" -> dist;
                // A primitive or an unmodelled type has no value the real loader would pass.
                default -> throw Bridge.refuse("no NeoForge constructor injectable for " + param.getName());
            };
        }
        MethodHandles.privateLookupIn(cls, MethodHandles.lookup()).findConstructor(cls, type)
                .invokeWithArguments(args);
    }

    @SuppressWarnings("unchecked")
    public static void accept(Object consumer, Object event) {
        guarded(() -> ((Consumer<Object>) consumer).accept(event));
    }

    public static void invoke(String owner, String name, String descriptor, Object receiver,
            Object event) {
        guarded(() -> {
            Class<?> cls = Class.forName(owner.replace('/', '.'), false, Driver.loader);
            var type = MethodType.fromMethodDescriptorString(descriptor, Driver.loader);
            var lookup = MethodHandles.privateLookupIn(cls, MethodHandles.lookup());
            var method = receiver == null ? lookup.findStatic(cls, name, type)
                    : lookup.findVirtual(cls, name, type).bindTo(receiver);
            method.invoke(event);
        });
    }

    public static Object attachmentType(Object supplier) {
        Object[] result = new Object[1];
        guarded(() -> result[0] = ((Supplier<?>) supplier).get());
        return result[0];
    }

    public static void runWork(Object task, boolean supplier, CompletableFuture<Object> future) {
        guarded(() -> {
            try {
                Object result = null;
                if (supplier) result = ((Supplier<?>) task).get();
                else ((Runnable) task).run();
                if (future != null) future.complete(result);
            } catch (decaf.rt.Refused refused) {
                // Never swallow a sandbox or bridge refusal or complete the future with it.
                throw refused;
            } catch (Throwable failure) {
                if (future != null) future.completeExceptionally(failure);
                throw failure;
            }
        });
    }
}

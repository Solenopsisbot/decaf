package decaf.rt.neoforge;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.sandbox.Boundary;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;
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

    /**
     * Create a deferred-work {@link CompletableFuture} and its JDK {@code AsyncRun}/{@code AsyncSupply}
     * runner exactly as NeoForge 26.3.0.101 {@code DeferredWorkQueue} does, via
     * {@code CompletableFuture.runAsync(task, r -> runner[0] = r)} / {@code supplyAsync}.
     */
    @SuppressWarnings("unchecked")
    public static Object[] createDeferredWork(Object task, boolean supplier) {
        Runnable[] runner = new Runnable[1];
        CompletableFuture<?> future = supplier
                ? CompletableFuture.supplyAsync((Supplier<Object>) task, r -> runner[0] = r)
                : CompletableFuture.runAsync((Runnable) task, r -> runner[0] = r);
        return new Object[] { future, runner[0] };
    }

    /**
     * Execute the JDK {@code AsyncRun}/{@code AsyncSupply} captured by {@link #createDeferredWork}.
     * Early {@code complete}/{@code obtrudeValue}/{@code cancel} skips {@code task} via JDK's own
     * {@code dep.result == null} check, and throwing tasks complete {@code future} with JDK's
     * {@code CompletionException} wrapping while unwrapping on the Decaf side so stage failures
     * and {@link decaf.rt.Refused} are never hidden.
     */
    public static void runWork(Runnable runner, CompletableFuture<?> future) {
        Throwable[] failed = new Throwable[1];
        boolean alreadyDone = future != null && future.isDone();
        if (!alreadyDone && future != null) {
            future.exceptionally(ex -> {
                failed[0] = (ex instanceof CompletionException ce && ce.getCause() != null)
                        ? ce.getCause() : ex;
                return null;
            });
        }
        guarded(() -> {
            runner.run();
            if (!alreadyDone && failed[0] != null) {
                throw failed[0];
            }
        });
    }
}

package decaf.rt.fabric;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.instruction.ConstantInstruction.LoadConstantInstruction;
import java.lang.constant.ClassDesc;
import java.lang.reflect.Array;
import java.net.URL;
import java.util.Map;
import java.util.function.Function;

/**
 * The listeners and invoker of one event a mod makes with {@code EventFactory.createArrayBacked}
 * for a callback type of its own. The host still records the event and each registration. This
 * keeps what it cannot: the mod's factory, the typed listener array and the factory's result, as
 * {@code ArrayBackedEvent} of fabric-api-base 2.1.0 does. The event's carrier owns it.
 *
 * <p>Only the default phase is kept. Another phase orders listeners through Fabric's sort, so
 * its first use makes the event {@link #unsupported}, and {@code invoker()} refuses from then on.
 */
public final class ModEvents {
    private static final String PREFIX = "net.fabricmc.fabric.";
    private static final String IMPL = PREFIX + "impl.base.event.";
    private static final Map<String, String> PINS = Map.of(
            IMPL + "ArrayBackedEvent", "9d68125d3ea197943e10cb891e306eabede5420840a5e9133919c99178e658b4",
            IMPL + "EventFactoryImpl", "d08671f38b37067b9596a104bb8537371442262cf2690ef62c476675deb33e4e",
            IMPL + "EventPhaseData", "aa294bf1038dab9e173cff5e7c95288df2d5238dd156017608ad10820a9155a6",
            PREFIX + "api.event.Event", "068beb952f6e7ded62db1bac85f6617c13e8e6137b06077ff8e70951d8ce5609",
            PREFIX + "api.event.EventFactory", "9cf9d016c8e8310dbb92048a52a8703b41b43b27965024967bd1bb3f83bfb2ec");

    // C2ME 0.4.2-alpha.0.126: an interface with one @Accessor, which reads the listener array.
    // Its plugin's vote is uncertain, but the event behaves the same with and without it.
    private static final String READER = "com.ishland.c2me.base.mixin.access.fapi.IArrayBackedEvent";
    private static final String READER_SHA256 = "9c6f7252a371dcc7f05113c0dbd89c04b10bd35dfa0051af1bdef81486ae1b5a";

    private static final String PUZZLES = "fuzs.puzzleslib.fabric.api.event.v1.core.FabricEventFactory";
    private static final String PUZZLES_SHA256 = "ef2eaac07ca96940fc777f2f471d8540e647172d699c97b6a2f4439e56460c84";

    // Read by the bridge (bridge/transfer.rs) by name.
    final Class<?> type;
    volatile Object invoker;
    volatile boolean unsupported;
    private final Function<Object, ?> factory;
    private Object[] handlers;

    ModEvents(Class<?> type, Function<Object, ?> factory) {
        this.type = type;
        this.factory = factory;
        handlers = (Object[]) Array.newInstance(type, 0);
        update();
    }

    private void update() {
        invoker = factory.apply(handlers);
    }

    // The factory runs under the lock, as on Fabric. A factory that throws leaves the listener
    // registered and the previous invoker in place, also as on Fabric.
    private synchronized void add(Object listener) {
        Object[] next = (Object[]) Array.newInstance(type, handlers.length + 1);
        System.arraycopy(handlers, 0, next, 0, handlers.length);
        next[handlers.length] = listener;
        handlers = next;
        update();
    }

    /** Whether the selected Fabric classes are the ones this follows. */
    static boolean verify(FabricClassLoader loader) throws IOException {
        return TransferApi.verify(loader, Map.of(), PINS);
    }

    /** Asked with the bridge state held: no class loading and no callback. */
    static boolean component(Object type) {
        return TransferApi.active() && type instanceof Class<?> cls && !cls.isArray()
                && cls.getClassLoader() == Driver.loader && ((FabricClassLoader) Driver.loader).modEvents;
    }

    /** The new event's state after its first factory call, or null when it cannot be followed. */
    static Object create(Class<?> type, Function<Object, ?> factory) {
        if (!component(type)) throw Bridge.refuse("retired Fabric event type");
        if (!unchanged((FabricClassLoader) Driver.loader)) return null;
        // Fabric gives its own generated factories a stable invoker instead.
        for (Class<?> cls = factory.getClass(); cls != null; cls = cls.getSuperclass()) {
            if (cls.getName().equals(IMPL + "CombinedInvokerFactory")) return null;
        }
        return new ModEvents(type, factory);
    }

    /**
     * The overload with an empty invoker. {@code EventFactory} passes on a lambda of its own, so
     * the event never sees the mod's factory: a null one fails at the second listener, not here.
     */
    static Object create(Class<?> type, Object empty, Function<Object, ?> factory) {
        return create(type, listeners -> invoker(empty, factory, (Object[]) listeners));
    }

    // EventFactory.lambda$createArrayBacked$0
    private static Object invoker(Object empty, Function<Object, ?> factory, Object[] listeners) {
        if (listeners.length == 0) return empty;
        if (listeners.length == 1) return listeners[0];
        return factory.apply(listeners);
    }

    static void register(Object event, Object listener) {
        ((ModEvents) event).add(listener);
    }

    // No mixin changes the event classes: none targets them, or only the pinned reader does.
    private static boolean unchanged(FabricClassLoader loader) {
        if (loader.weaving == null) return loader.mixinRows.length == 0;
        if (!loader.weaving.selectionBounded()) return false;
        Boolean known = loader.modEventMixins;
        if (known == null) {
            String[] rows = loader.weaving.auditRows();
            known = rows != null && unchanged(loader, rows);
            loader.modEventMixins = known;
        }
        return known;
    }

    private static boolean unchanged(FabricClassLoader loader, String[] rows) {
        for (String row : rows) {
            String[] columns = row.split("\t", -1);
            if (columns.length != 4) return false;
            for (String target : columns[2].split(",")) {
                String name = target.replace('/', '.');
                // A mixin a config lists but no jar holds applies to nothing.
                if (name.equals("?") && loader.findResource(columns[1].replace('.', '/') + ".class") != null) return false;
                if (PINS.containsKey(name) && !(columns[1].replace('/', '.').equals(READER)
                        && selected(loader, READER, READER_SHA256))) return false;
            }
        }
        return true;
    }

    private static boolean selected(FabricClassLoader loader, String name, String sha256) {
        URL url = loader.findResource(name.replace('.', '/') + ".class");
        if (url == null) return false;
        try (var in = loader.openResource(url)) {
            return TransferApi.digest(in.readAllBytes()).equals(sha256);
        } catch (IOException unreadable) {
            return false;
        }
    }

    /**
     * Puzzles Lib's factories make a {@code Proxy} of the mod's callback in
     * {@code EventFactory.class.getClassLoader()}. On Fabric that is Knot, the loader of every
     * mod. Here {@code EventFactory} is a parent shim whose loader cannot see the callback, and
     * the proxy would throw. Name the class's own loader instead. Each {@code EventFactory}
     * constant in these exact bytes is only asked for its loader.
     */
    static byte[] adapt(String name, byte[] bytes) {
        if (!name.equals(PUZZLES) || !TransferApi.digest(bytes).equals(PUZZLES_SHA256)) return bytes;
        ClassDesc factory = ClassDesc.of(PREFIX + "api.event.EventFactory");
        ClassFile cf = ClassFile.of();
        return cf.transformClass(cf.parse(bytes), ClassTransform.transformingMethodBodies((code, element) -> {
            if (element instanceof LoadConstantInstruction load && factory.equals(load.constantValue())) {
                code.ldc(ClassDesc.of(PUZZLES));
            } else {
                code.with(element);
            }
        }));
    }
}

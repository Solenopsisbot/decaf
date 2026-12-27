package decaf.rt.fabric;

import decaf.rt.Driver;
import decaf.rt.Placeholders;
import decaf.rt.Refused;
import java.lang.ref.WeakReference;
import java.util.List;
import net.fabricmc.fabric.api.lookup.v1.block.BlockApiLookup;
import net.fabricmc.fabric.api.transfer.v1.storage.Storage;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.ColorCollection;

/** Trusted bridge fixture. Exercise two valid launches and a shadowed class in a single VM. */
@SuppressWarnings({"rawtypes", "unchecked"})
public final class TransferSessions {
    private static BlockApiLookup retiredLookup;
    private static ColorCollection<?> retiredColors;
    private static Identifier retiredIdentifier;
    private static Object retiredStorage;

    private static Identifier id() {
        return Identifier.fromNamespaceAndPath("test", "lifetime");
    }

    private static void check(boolean result, String why) {
        if (!result) throw new AssertionError(why);
    }

    private static WeakReference<?>[] establish() {
        Identifier first = id();
        BlockApiLookup lookup = BlockApiLookup.get(first, Storage.class, Direction.class);
        Object captured = new Object();
        BlockApiLookup.BlockApiProvider provider = (a, b, c, d, e) -> captured;
        lookup.registerFallback(provider);
        check(lookup.getId() == first, "initial id");
        return new WeakReference<?>[] { new WeakReference<>(first), new WeakReference<>(lookup),
                new WeakReference<>(provider), new WeakReference<>(captured) };
    }

    private static void refused(Runnable test) {
        try {
            test.run();
            throw new AssertionError("missing refusal");
        } catch (Refused expected) {}
    }

    public static void run(String[] jars, String facts, int iteration) throws Exception {
        decaf.rt.logging.GameLogging.install("SERVER");
        String[] none = new String[0];
        Entrypoints.open(jars, facts, none, none, none, none, none, "SERVER", none, none, "", null, true);
        try {
            if (iteration == 2) {
                check(TransferApi.status() == -1, "shadowed implementation");
                refused(() -> BlockApiLookup.get(id(), Storage.class, Direction.class));
                try {
                    Class.forName("net.fabricmc.fabric.api.transfer.v1.fluid.FluidStorage", false, Driver.loader);
                    throw new AssertionError("partial transfer class group");
                } catch (Refused expected) {}
                return;
            }
            check(TransferApi.active(), "selected module and shim bytes");
            var held = establish();
            System.gc();
            BlockApiLookup lookup = BlockApiLookup.get(id(), Storage.class, Direction.class);
            check(lookup.getId() == held[0].get() && lookup == held[1].get(), "binding retained across GC");
            List list = (List) lookup.getClass().getMethod("getFallbackProviders").invoke(lookup);
            check(list.size() == 1 && list.get(0) == held[2].get() && held[3].get() != null,
                    "registered provider and captures retained across GC");
            Object bad = Placeholders.forCall(BlockApiLookup.BlockApiProvider.class, "fixture/Producer",
                    "provider", "()Lnet/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup$BlockApiProvider;");
            refused(() -> lookup.registerFallback((BlockApiLookup.BlockApiProvider) bad));
            check(list.size() == 1, "placeholder registration changed the list");
            Object storage = Class.forName("net.fabricmc.fabric.api.transfer.v1.item.ItemStorage", true,
                    Driver.loader).getField("SIDED").get(null);
            check(storage != null && storage != retiredStorage, "fresh storage");
            Object event = Class.forName("net.fabricmc.fabric.api.transfer.v1.fluid.FluidStorage", true,
                    Driver.loader).getField("GENERAL_COMBINED_PROVIDER").get(null);
            var factory = event.getClass().getDeclaredField("decaf$combinedFactory");
            factory.setAccessible(true);
            WeakReference<?> combined = new WeakReference<>(factory.get(event));
            System.gc();
            check(combined.get() instanceof java.util.function.Function
                    && combined.get() == factory.get(event), "combined event factory retained");
            // This trusted helper is not rewritten by ModClassLoader. Use
            // the same shim getter that a transformed getstatic calls.
            var getter = Items.class.getMethod("$decaf$get$DYED_BUNDLE");
            var dyed = (ColorCollection<?>) getter.invoke(null);
            check(dyed == getter.invoke(null) && dyed.white() != null, "dyed root");
            var white = ColorCollection.class.getDeclaredField("white");
            white.setAccessible(true);
            check(white.get(dyed) == dyed.white() && dyed.map(x -> x).white() == dyed.white(),
                    "static item record retains its actual components");
            var colors = ColorCollection.create(id());
            check(white.get(colors) == colors.white(), "fresh record retains its actual components");
            WeakReference<?> component = new WeakReference<>(colors.white());
            System.gc();
            check(component.get() != null && colors.white() == component.get() && colors.black() == component.get(),
                    "component lifetime");
            if (iteration == 0) {
                retiredLookup = lookup;
                retiredIdentifier = lookup.getId();
                retiredColors = colors;
                retiredStorage = storage;
            } else {
                check(retiredLookup != lookup && retiredIdentifier != lookup.getId(), "fresh identities");
                refused(() -> retiredLookup.getId());
                refused(() -> BlockApiLookup.get(retiredIdentifier, Storage.class, Direction.class));
                refused(() -> retiredColors.white());
                check(list.size() == 1 && lookup.getId() == held[0].get(), "retired argument changed the binding");
                retiredLookup = null;
                retiredIdentifier = null;
                retiredColors = null;
                retiredStorage = null;
            }
        } finally {
            Driver.loader.close();
            Driver.loader = null;
            Thread.currentThread().setContextClassLoader(TransferSessions.class.getClassLoader());
        }
    }
}

import java.io.PrintStream;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import net.minecraft.SharedConstants;
import net.minecraft.core.Holder;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.server.Bootstrap;

/**
 * The oracle for `demo.Probe.rows()`, run on Temurin 25.0.5+8 against the real
 * 26.3 server jar. See README.md for the command.
 *
 * `demo.Probe.register()` names the mod's registration, but on a bootstrapped
 * game `BuiltInRegistries.ITEM` is frozen: the registration step here does
 * exactly what NeoForge does for it (unfreeze the registry, register the
 * entry, bind its holder to the value), then runs the same `Probe.rows()`.
 */
@SuppressWarnings({"rawtypes", "unchecked"})
public final class Capture {
    private static void registerDemoItem() throws Exception {
        Field frozen = MappedRegistry.class.getDeclaredField("frozen");
        frozen.setAccessible(true);
        frozen.set(BuiltInRegistries.ITEM, false);
        Object value = "value";
        Registry items = BuiltInRegistries.ITEM;
        Registry.register(
            items, Identifier.fromNamespaceAndPath("demo", "test_item"), value);
        Holder.Reference holder = (Holder.Reference) BuiltInRegistries.ITEM
            .get(Identifier.fromNamespaceAndPath("demo", "test_item"))
            .get();
        Method bindValue = Holder.Reference.class.getDeclaredMethod("bindValue", Object.class);
        bindValue.setAccessible(true);
        bindValue.invoke(holder, value);
    }

    public static void main(String[] args) throws Exception {
        // `Bootstrap.bootStrap()` redirects the game's logging streams; keep
        // the real stdout.
        PrintStream out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        registerDemoItem();
        out.println(demo.Probe.rows());
    }
}
import java.io.PrintStream;
import java.lang.reflect.Field;
import net.minecraft.SharedConstants;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;

/**
 * The oracle for `demo.Probe`'s membership rows, run on Temurin 25.0.5+8
 * against the real 26.3 server jar, its libraries and NeoForge
 * 26.3.0.101's universal jar. See README.md for the command.
 *
 * Each probe method registers through the game's own API (or, in
 * `makeCompat`, through NeoForge's `DeferredRegister` without a bus), so the
 * row is Java's answer for an entry the host may not have observed. The
 * registries are unfrozen for the registrations exactly as NeoForge does for
 * the registry step; `containsKey` needs no holder binding.
 */
@SuppressWarnings({"rawtypes", "unchecked"})
public final class Capture {
    private static void unfreeze(Registry<?> registry) throws Exception {
        Field frozen = MappedRegistry.class.getDeclaredField("frozen");
        frozen.setAccessible(true);
        frozen.set(registry, false);
    }

    private static void line(PrintStream out, String name, String answer) {
        out.println(name + "=" + answer);
    }

    public static void main(String[] args) throws Exception {
        // `Bootstrap.bootStrap()` redirects the game's logging streams; keep
        // the real stdout.
        PrintStream out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        unfreeze(BuiltInRegistries.ITEM);
        unfreeze(BuiltInRegistries.ENTITY_TYPE);

        line(out, "writable", demo.Probe.writable());
        line(out, "filtered", demo.Probe.filtered());
        line(out, "trimmed", demo.Probe.trimmed());
        demo.Probe.registerX();
        line(out, "queryItemX", demo.Probe.queryItemX());
        demo.Probe.registerEntity();
        line(out, "queryEntity", demo.Probe.queryEntity());
        demo.Probe.makeCompat();
        line(out, "queryCompat", demo.Probe.queryCompat());
        line(out, "stone", demo.Probe.stone());
    }
}
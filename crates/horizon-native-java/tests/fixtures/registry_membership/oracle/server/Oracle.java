package oracle723;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import net.neoforged.bus.api.IEventBus;
import net.neoforged.fml.common.Mod;
import net.neoforged.neoforge.common.NeoForge;
import net.neoforged.neoforge.event.server.ServerStartedEvent;

/**
 * The NeoForge oracle for the escape row: the mod creates the register and
 * hands it to an omitted helper (`compat.Escape`, compiled beside it but not
 * part of `demo.Probe`'s jar in the Decaf fixture), which calls
 * `register(IEventBus)`. The answers are written to the file named by
 * `decaf.oracle.out`: `construct` right after the hand-off (no `RegisterEvent`
 * has fired) and `server` from `ServerStartedEvent` (the registry step ran).
 */
@Mod("oracle723")
public final class Oracle {
    public Oracle(IEventBus modBus) {
        net.neoforged.fml.javafmlmod.FMLJavaModLoadingContext.BUS = modBus;
        demo.Probe.escapeCompat();
        write("construct=" + demo.Probe.queryEscape() + "\n");
        NeoForge.EVENT_BUS.addListener((ServerStartedEvent event) -> {
            write("server=" + demo.Probe.queryEscape() + "\nstone=" + demo.Probe.stone() + "\n");
            event.getServer().halt(false);
        });
    }

    private static void write(String text) {
        Path out = Path.of(System.getProperty("decaf.oracle.out", "oracle.txt"));
        try {
            Files.writeString(
                out, text, StandardOpenOption.CREATE, StandardOpenOption.APPEND);
        } catch (IOException error) {
            throw new java.io.UncheckedIOException(error);
        }
    }
}
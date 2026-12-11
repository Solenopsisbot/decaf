package unknown;

import java.util.List;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraftforge.eventbus.api.Event;
import net.minecraftforge.eventbus.api.IEventBus;

// Compiled so the probes link, omitted from the Decaf jar by Fixture::build:
// every call here is a counted host call whose reference answer is a placeholder.
public final class Source {
    public static Object object() { return new Object(); }
    public static List<Object> list() { return List.of("real"); }
    public static Registry registry() { return null; }
    public static Identifier key() { return null; }
    public static BlockPos pos() { return null; }
    public static IEventBus bus() { return null; }
    public static Event event() { return null; }
    public static String text() { return "real"; }
}

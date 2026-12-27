package compat;

import net.neoforged.bus.api.IEventBus;
import net.neoforged.neoforge.registries.DeferredRegister;

/**
 * The helper jar this probe's own jar does not ship: its body is what calls
 * `register(IEventBus)` on the register a mod hands it. The oracle compiles
 * this class beside `demo.Probe`; the Decaf fixture leaves it out, so the call
 * is opaque to the host.
 */
public final class Escape {
    public static void install(DeferredRegister<?> register, IEventBus bus) {
        register.register(bus);
    }
}
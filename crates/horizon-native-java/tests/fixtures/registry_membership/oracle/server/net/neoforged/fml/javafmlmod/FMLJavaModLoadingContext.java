package net.neoforged.fml.javafmlmod;

import net.neoforged.bus.api.IEventBus;

/**
 * Stands in for the pre-26.3 static context the probe asks for; NeoForge 26.3
 * hands a mod its bus as a constructor parameter, so the oracle's `@Mod`
 * class installs that bus here first.
 */
public final class FMLJavaModLoadingContext {
    public static IEventBus BUS;

    public static IEventBus getModEventBus() {
        return BUS;
    }
}
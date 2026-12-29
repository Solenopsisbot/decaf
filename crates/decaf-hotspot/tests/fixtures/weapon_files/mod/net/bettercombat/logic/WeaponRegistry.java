package net.bettercombat.logic;

import java.util.Map;
import net.minecraft.server.packs.resources.ResourceManager;

/** The one call of Better Combat's class of this name, and calls it does not make. */
public class WeaponRegistry {
    public static Map<?, ?> listed;
    /** Another class's selector, for {@link #loadContainers} to pass in place of its own. */
    public static ResourceManager.Selector foreign;

    public static void loadAttributes(ResourceManager manager) {
        loadContainers(manager);
    }

    private static void loadContainers(ResourceManager manager) {
        listed = null;
        ResourceManager.Selector own = id -> id.getPath().endsWith(".json");
        listed = manager.listResources("weapon_attributes", foreign == null ? own : foreign);
    }

    /** The right name, with other parameters. */
    private static void loadContainers(ResourceManager manager, String folder) {
        listed = manager.listResources(folder, id -> id.getPath().endsWith(".json"));
    }

    public static void loadOverload(ResourceManager manager) {
        loadContainers(manager, "weapon_attributes");
    }

    public static void loadElsewhere(ResourceManager manager) {
        listed = manager.listResources("weapon_attributes", id -> id.getPath().endsWith(".json"));
    }
}

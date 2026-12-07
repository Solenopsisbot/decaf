package demo;

import net.minecraft.core.Holder;
import net.minecraft.core.Registry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.WritableRegistry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.util.StringUtil;
import net.minecraft.world.item.Item;
import net.neoforged.fml.javafmlmod.FMLJavaModLoadingContext;
import net.neoforged.neoforge.registries.DeferredRegister;

/**
 * #721 review: the ways a registry entry can be present in the game without
 * this host having observed its id.
 *
 * The host is one jar's. Another mod's registration, a registration the host
 * counted (a `WritableRegistry` call, or an id that went through a game call),
 * and a `DeferredRegister` the mod never handed to its bus are three of them;
 * only `containsKey` on an id the host did observe is exact.
 */
@SuppressWarnings({"rawtypes", "unchecked"})
public final class Probe {
    private static Identifier id(String namespace, String path) {
        return Identifier.fromNamespaceAndPath(namespace, path);
    }

    private static String hasItem(String namespace, String path) {
        return Boolean.toString(BuiltInRegistries.ITEM.containsKey(id(namespace, path)));
    }

    /** A registration through `WritableRegistry.register(key, value, info)`. */
    public static String writable() {
        WritableRegistry items = (WritableRegistry) (Object) BuiltInRegistries.ITEM;
        items.register(
            ResourceKey.create(Registries.ITEM, id("othermod", "w")), "vw", RegistrationInfo.BUILT_IN);
        return hasItem("othermod", "w");
    }

    /** A registration whose id went through a game call (`StringUtil.filterText`). */
    public static String filtered() {
        Registry items = BuiltInRegistries.ITEM;
        Registry.register(items, Identifier.parse(StringUtil.filterText("othermod:f")), "vf");
        return hasItem("othermod", "f");
    }

    /** The same through `StringUtil.trimChatMessage`. */
    public static String trimmed() {
        Registry items = BuiltInRegistries.ITEM;
        Registry.register(items, Identifier.parse(StringUtil.trimChatMessage("othermod:t")), "vt");
        return hasItem("othermod", "t");
    }

    /** Jar B's registration of an item: jar A's host never sees it. */
    public static String registerX() {
        Registry items = BuiltInRegistries.ITEM;
        Registry.register(items, id("othermod", "x"), "vx");
        return "ok";
    }

    public static String queryItemX() {
        return hasItem("othermod", "x");
    }

    /** Jar B's registration of an entity type. */
    public static String registerEntity() {
        Registry entities = BuiltInRegistries.ENTITY_TYPE;
        Registry.register(entities, id("othermod", "wisp"), "ve");
        return "ok";
    }

    public static String queryEntity() {
        return Boolean.toString(
            BuiltInRegistries.ENTITY_TYPE.containsKey(id("othermod", "wisp")));
    }

    private static DeferredRegister COMPAT;

    /**
     * A compat register the mod creates and fills but never hands to its mod
     * bus: NeoForge only adds its entries through the listener
     * `register(IEventBus)` installs.
     */
    public static String makeCompat() {
        COMPAT = DeferredRegister.create(Registries.ITEM, "compatmod");
        COMPAT.register("gadget", () -> "vg");
        return "ok";
    }

    public static String queryCompat() {
        return hasItem("compatmod", "gadget");
    }

    private static DeferredRegister ESCAPED;

    /**
     * The mod hands its register to another jar's helper — this jar does not
     * ship `compat.Escape`. That helper's body is what calls
     * `register(IEventBus)`, so the host never sees it, and it may have
     * joined the register to a bus.
     */
    public static String escapeCompat() {
        ESCAPED = DeferredRegister.create(Registries.ITEM, "escapemod");
        ESCAPED.register("widget", () -> new Item(new Item.Properties()
            .setId(ResourceKey.create(Registries.ITEM, id("escapemod", "widget")))));
        compat.Escape.install(ESCAPED, FMLJavaModLoadingContext.getModEventBus());
        return "ok";
    }

    public static String queryEscape() {
        return hasItem("escapemod", "widget");
    }

    /** A vanilla id this host does hold: exact. */
    public static String stone() {
        return hasItem("minecraft", "stone");
    }
}
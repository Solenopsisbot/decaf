package fx;

import java.lang.reflect.Proxy;
import java.nio.file.Path;
import java.util.Collection;
import java.util.List;
import java.util.Optional;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.fabricmc.fabric.api.resource.v1.pack.PackActivationType;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.ModContainer;
import net.fabricmc.loader.api.metadata.ModMetadata;
import net.fabricmc.loader.api.metadata.ModOrigin;
import net.minecraft.ChatFormatting;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.ComponentContents;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.chat.Style;
import net.minecraft.resources.Identifier;
import net.minecraft.util.FormattedCharSequence;

/** Registers packs as PuzzlesLib does for Enchanting Infuser. Each entrypoint is one static method. */
public final class BuiltinPacksProbe {
    static final String DATA = "data/packfixture/datapacks/treasure";

    static void check(boolean result, String why) {
        if (!result) throw new AssertionError(why);
    }

    static ModContainer mod() {
        return FabricLoader.getInstance().getModContainer("packfixture").orElseThrow();
    }

    static Identifier id() {
        return Identifier.fromNamespaceAndPath("packfixture", "treasure");
    }

    static Component name() {
        return Component.literal("Treasure Enchantments");
    }

    static boolean register(String path) {
        return ResourceLoader.registerBuiltinPack(id(), path, mod(), name(), PackActivationType.NORMAL);
    }

    // One pack.
    public static void data() {
        check(register(DATA), "data only");
    }

    // Three packs.
    public static void more() {
        check(register("packs/assets"), "assets only");
        check(register("packs/both"), "assets and data");
    }

    // None: no folder, a folder without namespaces, and a file.
    public static void none() {
        check(!register("packs/absent"), "absent folder");
        check(!register("packs/empty"), "only a pack.mcmeta");
        check(!register("packs/empty/pack.mcmeta"), "a file");
    }

    public static void nullPath() {
        register(null);
    }

    public static void nullName() {
        ResourceLoader.registerBuiltinPack(id(), DATA, mod(), null, PackActivationType.NORMAL);
    }

    public static void styledName() {
        ResourceLoader.registerBuiltinPack(id(), DATA, mod(),
                Component.literal("styled").withStyle(ChatFormatting.RED), PackActivationType.NORMAL);
    }

    public static void ownName() {
        ResourceLoader.registerBuiltinPack(id(), DATA, mod(), new Name(), PackActivationType.NORMAL);
    }

    public static void ownContainer() {
        ResourceLoader.registerBuiltinPack(id(), DATA, new Container(), name(), PackActivationType.NORMAL);
    }

    /** The parent loader defines this class. Its handler is still the mod's code. */
    public static void proxyContainer() {
        var container = (ModContainer) Proxy.newProxyInstance(ModContainer.class.getClassLoader(),
                new Class<?>[] {ModContainer.class}, (self, method, args) -> {
                    throw new AssertionError("ran " + method.getName());
                });
        ResourceLoader.registerBuiltinPack(id(), DATA, container, name(), PackActivationType.NORMAL);
    }

    /** Prints as a literal does. Fabric's set asks for its hash, which throws. */
    public static void ownContents() {
        var contents = (ComponentContents) Proxy.newProxyInstance(BuiltinPacksProbe.class.getClassLoader(),
                new Class<?>[] {ComponentContents.class}, (self, method, args) -> {
                    if (method.getName().equals("toString")) return "literal{x}";
                    throw new IllegalStateException("ran " + method.getName());
                });
        ResourceLoader.registerBuiltinPack(id(), DATA, mod(), MutableComponent.create(contents),
                PackActivationType.NORMAL);
    }

    /** The JDK's exception leaves create, and Fabric registers nothing. */
    public static void badPath() {
        try {
            register("packs/\0");
        } catch (java.nio.file.InvalidPathException expected) {
            return;
        }
        throw new AssertionError("no InvalidPathException");
    }

    /** Fabric's set would call its hash. */
    static final class Name implements Component {
        @Override public Style getStyle() { throw new AssertionError("style"); }
        @Override public ComponentContents getContents() { throw new AssertionError("contents"); }
        @Override public List<Component> getSiblings() { throw new AssertionError("siblings"); }
        @Override public FormattedCharSequence getVisualOrderText() { throw new AssertionError("order"); }
        @Override public int hashCode() { throw new AssertionError("hash"); }
        @Override public String toString() { throw new AssertionError("text"); }
    }

    static final class Container implements ModContainer {
        @Override public ModMetadata getMetadata() { throw new AssertionError("metadata"); }
        @Override public List<Path> getRootPaths() { throw new AssertionError("roots"); }
        @Override public ModOrigin getOrigin() { throw new AssertionError("origin"); }
        @Override public Optional<ModContainer> getContainingMod() { throw new AssertionError("parent"); }
        @Override public Collection<ModContainer> getContainedMods() { throw new AssertionError("children"); }
        @Override public Path getRootPath() { throw new AssertionError("root"); }
        @Override public Path getPath(String file) { throw new AssertionError("path"); }
    }
}

package fx;

import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.nio.file.SimpleFileVisitor;
import java.util.Set;
import java.util.TreeMap;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.resource.v1.pack.PackActivationType;
import net.fabricmc.fabric.impl.resource.pack.ModNioPackResources;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackResources;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.IoSupplier;

/** Makes packs as CristelLib does and reads them through the game's interface. */
public final class PackFilesProbe implements ModInitializer {
    private static void check(boolean result, String why) {
        if (!result) throw new AssertionError(why);
    }

    static ModNioPackResources create(String path, PackType type) {
        return ModNioPackResources.create("packfixture:" + path,
                FabricLoader.getInstance().getModContainer("packfixture").orElseThrow(), path, type,
                PackActivationType.ALWAYS_ENABLED, false);
    }

    private static String text(IoSupplier<InputStream> supplier) {
        try (InputStream in = supplier.get()) {
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        } catch (IOException e) {
            throw new AssertionError(e);
        }
    }

    @Override
    public void onInitialize() {
        check(create("absent", PackType.SERVER_DATA) == null, "absent folder");
        check(create("packs/one", PackType.CLIENT_RESOURCES) == null, "no client namespace");
        PackResources pack = create("packs/one", PackType.SERVER_DATA);
        check(pack.packId().equals("packfixture:packs/one"), "id");
        check(pack.getNamespaces(PackType.SERVER_DATA).equals(Set.of("ns")), "server namespaces");
        check(pack.getNamespaces(PackType.CLIENT_RESOURCES).isEmpty(), "client namespaces");
        check(text(pack.getRootResource("pack.mcmeta")).equals("{\"pack\":1}"), "root file");
        check(text(pack.getResource(PackType.SERVER_DATA, Identifier.fromNamespaceAndPath("ns", "k/a.json")))
                .equals("pack a"), "the pack's bytes, not the mod's");
        check(pack.getResource(PackType.SERVER_DATA, Identifier.fromNamespaceAndPath("ns", "k/b.json")) == null,
                "a file only the mod has");
        var listed = new TreeMap<String, String>();
        pack.listResources(PackType.SERVER_DATA, "ns", "k", (id, supplier) ->
                listed.put(id.toString(), text(supplier)));
        check(listed.toString().equals("{ns:k/a.json=pack a, ns:k/sub/c.json=pack c}"), "listing " + listed);
        String thrown = "nothing";
        try {
            pack.getRootResource("..");
        } catch (IllegalArgumentException e) {
            thrown = e.getMessage();
        }
        check(thrown.equals("Illegal segment .. in path [..]"), thrown);
    }

    /** A mod's own visitor. Only the pack's pinned one may call this JDK constructor. */
    public static final class OwnVisitor implements ModInitializer {
        static final class Visitor extends SimpleFileVisitor<Path> {}

        @Override
        public void onInitialize() {
            new Visitor();
        }
    }

    /** Never answered: the pack's location is not modelled. */
    public static final class Location implements ModInitializer {
        @Override
        public void onInitialize() {
            create("packs/one", PackType.SERVER_DATA).location();
        }
    }
}

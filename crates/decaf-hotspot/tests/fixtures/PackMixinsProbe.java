package fx;

import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Set;
import java.util.TreeMap;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.resource.v1.pack.PackActivationType;
import net.fabricmc.fabric.impl.resource.pack.ModNioPackResources;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackResources;
import net.minecraft.server.packs.PackType;
import team.creative.creativecore.mixin.ModNioResourcePackAccessor;

/** Makes packs as CristelLib does, and reads one through CreativeCore's invokers. */
public final class PackMixinsProbe implements ModInitializer {
    private static void check(boolean result, String why) {
        if (!result) throw new AssertionError(why);
    }

    private static PackResources create(PackType type) {
        return ModNioPackResources.create("packfixture:packs/one",
                FabricLoader.getInstance().getModContainer("packfixture").orElseThrow(), "packs/one", type,
                PackActivationType.ALWAYS_ENABLED, false);
    }

    @Override
    public void onInitialize() {
        check(create(PackType.CLIENT_RESOURCES) == null, "no client namespace");
        PackResources pack = create(PackType.SERVER_DATA);
        check(pack.getNamespaces(PackType.SERVER_DATA).equals(Set.of("ns")), "server namespaces");
        check(pack instanceof ModNioResourcePackAccessor, "the accessor's interface");
        // PlatformResourceUtils.resolvePath
        String name = ModNioResourcePackAccessor.callGetFilename(PackType.SERVER_DATA,
                Identifier.fromNamespaceAndPath("ns", "k/a.json"));
        check(name.equals("data/ns/k/a.json"), name);
        Path file = ((ModNioResourcePackAccessor) pack).callGetPath(name);
        try {
            check(Files.readString(file).equals("pack a"), "the pack's file");
        } catch (IOException e) {
            throw new AssertionError(e);
        }
        var listed = new TreeMap<String, String>();
        pack.listResources(PackType.SERVER_DATA, "ns", "k", (id, supplier) -> {
            try (InputStream in = supplier.get()) {
                listed.put(id.toString(), new String(in.readAllBytes(), StandardCharsets.UTF_8));
            } catch (IOException e) {
                throw new AssertionError(e);
            }
        });
        check(listed.toString().equals("{ns:k/a.json=pack a, ns:k/sub/c.json=pack c}"), "listing " + listed);
    }
}

package decaf.rt.mixin.impl;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.file.Path;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.zip.ZipFile;
import org.objectweb.asm.ClassReader;

/** Selection only. Never add the local installation to a class path or cache its bytes. */
final class OriginalTags {
    private static final Set<String> TARGETS = switch (System.getProperty("decaf.probe.family", "tags")) {
        case "vectors" -> Set.of("net.minecraft.core.Vec3i", "net.minecraft.world.phys.Vec3",
                "net.minecraft.core.BlockPos");
        case "keys" -> Set.of("net.minecraft.tags.TagKey", "net.minecraft.resources.Identifier",
                "net.minecraft.resources.ResourceKey");
        case "tags" -> Set.of(
                "net.minecraft.world.level.storage.ValueInput",
                "net.minecraft.world.level.storage.ValueOutput",
                "net.minecraft.world.level.storage.TagValueInput",
                "net.minecraft.world.level.storage.TagValueOutput",
                "net.minecraft.nbt.CompoundTag",
                "net.minecraft.nbt.CompoundTag$1",
                "net.minecraft.nbt.ListTag",
                "net.minecraft.nbt.NbtAccounter");
        default -> throw new IllegalArgumentException("Unknown value family");
    };
    static final Map<String, byte[]> originals = read();

    private static Map<String, byte[]> read() {
        String file = System.getProperty("decaf.probe.jar");
        if (file == null) return Map.of();
        var result = new LinkedHashMap<String, byte[]>();
        try (var jar = new ZipFile(Path.of(file).toFile())) {
            for (String name : new java.util.TreeSet<>(TARGETS)) {
                String internal = name.replace('.', '/');
                var entry = jar.getEntry(internal + ".class");
                if (entry == null || entry.getSize() < 1 || entry.getSize() > 1_048_576)
                    throw new IOException("Missing or oversized value target " + name);
                try (var input = jar.getInputStream(entry)) {
                    byte[] bytes = input.readNBytes((int)entry.getSize() + 1);
                    if (bytes.length != entry.getSize() || !internal.equals(new ClassReader(bytes).getClassName()))
                        throw new IOException("Incorrect value target " + name);
                    System.err.println("PROBE source " + name + " " + bytes.length);
                    result.put(name, bytes);
                }
            }
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
        return Map.copyOf(result);
    }

    static boolean target(String name) {
        return originals.containsKey(name.replace('/', '.'));
    }

    static boolean stop() {
        return true;
    }
}

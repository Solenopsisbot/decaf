import java.io.PrintStream;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.server.Bootstrap;

/**
 * Captures the complete sorted `BuiltInRegistries.BLOCK.keySet()` from Minecraft 26.3 on Java 25
 * after `Bootstrap.bootStrap()` (the registry is frozen by then). Output is written verbatim to
 * `crates/horizon-native-java/src/vanilla_block_ids_java25.txt`. Run offline under `unshare -rn`.
 */
public final class CaptureVanillaBlockIds {
    public static void main(String[] args) {
        PrintStream rawOut = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        List<String> ids = new ArrayList<>();
        for (Identifier id : BuiltInRegistries.BLOCK.keySet()) {
            ids.add(id.toString());
        }
        if (ids.size() != BuiltInRegistries.BLOCK.size()) {
            throw new AssertionError("keySet " + ids.size() + " != size " + BuiltInRegistries.BLOCK.size());
        }
        Collections.sort(ids);
        StringBuilder sb = new StringBuilder(ids.size() * 32);
        for (String id : ids) {
            sb.append(id).append('\n');
        }
        rawOut.print(sb);
    }
}

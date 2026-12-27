package decaf.rt.fabric;

import decaf.rt.Driver;
import java.io.IOException;
import java.net.URL;
import java.util.List;
import java.util.Map;

/**
 * Whether {@code DebugScreenEntries.ENTRIES_BY_ID} is still vanilla's {@code HashMap}, and hashing
 * and comparing an {@code Identifier} still only reads its two strings, under every Mixin this
 * launch may apply. {@link decaf.rt.placeholder.ByClassWrites#wrapDebugEntries} rests on both.
 *
 * <p>Each Mixin below was read with javap. A plugin's vote on one may be unknown, because the
 * answer is the same with and without it. Any other Mixin on either class, other bytes for a listed
 * one, or a Mixin on a class a listed one calls makes the answer false.
 */
public final class DebugEntryMixins {
    private DebugEntryMixins() {}

    private static final String ENTRIES = "net.minecraft.client.gui.components.debug.DebugScreenEntries";
    private static final String IDENTIFIER = "net.minecraft.resources.Identifier";
    private static final String MODERNFIX = "org.embeddedt.modernfix.";

    /** A Mixin on {@code target}, and the mod classes its code there runs. */
    private record Known(String target, String digest, List<String> calls) {}

    private static final Map<String, Known> MIXINS = Map.of(
            // Reads the field.
            "net.caffeinemc.mods.sodium.mixin.features.gui.hooks.debug.DebugScreenEntriesAccessor",
            new Known(ENTRIES, "5beabbf14cdaa07d3ed44539495b39051429f6d11843f90ce89748bc5d22007d", List.of()),
            // JourneyMap 6.0.11: registers one entry at the end of <clinit>.
            "journeymap.common.mixin.client.DebugScreenEntriesMixin",
            new Known(ENTRIES, "8add3fc6ef86d437abdaa463f7ccb1f92f74f5489594f2f7d2c1ebad393eb31f",
                    List.of("journeymap.client.ui.debug.DebugEntry")),
            // ModernFix 5.27.21: calls register, and adds that entry to a PROFILES map in <clinit>.
            MODERNFIX + "common.mixin.feature.branding.DebugScreenEntriesInvoker",
            new Known(ENTRIES, "ba317ebd7011aade86d5cfdeece90d52d37418fcbe3c9e1cb5c47821716d422c", List.of()),
            MODERNFIX + "common.mixin.feature.branding.DebugScreenEntriesMixin",
            new Known(ENTRIES, "a85b3e56ae6d59cf106cb4fb0302e75b37fa380270cf39f5003ee6270a711266",
                    List.of(MODERNFIX + "screen.ModernFixDebugScreen",
                            MODERNFIX + "screen.ModernFixDebugScreen$ModernFixDebugEntry")),
            // ModernFix: the constructor swaps both strings for equal ones.
            MODERNFIX + "common.mixin.perf.deduplicate_location.MixinIdentifier",
            new Known(IDENTIFIER, "b79a32d85122b649230ca03a96653a2ce2831853ba58fee8583db4fb0a7a8244",
                    List.of(MODERNFIX + "dedup.IdentifierCaches", MODERNFIX + "dedup.DeduplicationCache",
                            MODERNFIX + "dedup.DeduplicationCache$1")),
            // C2ME 0.4.2-alpha.0.126: caches toString, and adds an interface with a byte[] cache.
            "com.ishland.c2me.opts.allocs.mixin.MixinIdentifier",
            new Known(IDENTIFIER, "48b610d5607cf0520753f405a25b2657c8267e202b699070c27b0ea1c24df84a", List.of()),
            "com.ishland.c2me.rewrites.chunk_serializer.mixin.IdentifierMixin",
            new Known(IDENTIFIER, "1254ff794642761fe3fd587250fffef80b8400d87d2574152b7066f61831dc0b", List.of()));

    private static final Map<String, String> CALLED = Map.of(
            "journeymap.client.ui.debug.DebugEntry",
            "221b81a3a20bab81489eae2e0ffc4701f3105ba050bd24cd4a03869b02fdb0f4",
            MODERNFIX + "screen.ModernFixDebugScreen",
            "f6cddfef85e28af1739d5ac4defb37053ba1b2a45b9e586564a5a561424326d5",
            MODERNFIX + "screen.ModernFixDebugScreen$ModernFixDebugEntry",
            "9b69e10071fc45955a21b3e78e594b93da98d21a378901fa56fee9ca202323d3",
            MODERNFIX + "dedup.IdentifierCaches",
            "c34e00f3517517dbf0ab73db1d4cd829c0ecd285449119d399db23d3d17cb226",
            MODERNFIX + "dedup.DeduplicationCache",
            "bf796dddeedc88cd7fd40468ed5902e5f8d1ea849e7eeab373034a9282952d0c",
            MODERNFIX + "dedup.DeduplicationCache$1",
            "bedf2047b92562925a24bf1c424690e6c2b53439b5c4baac072a59754c3d2c23");

    /**
     * Asked when the accessor runs. On Fabric that call initializes {@code DebugScreenEntries}, so
     * a Mixin added later cannot change the map.
     */
    public static boolean harmless() {
        if (!(Driver.loader instanceof FabricClassLoader loader)
                || !loader.entityOwnerBounded(ENTRIES.replace('.', '/'))
                || !loader.entityOwnerBounded(IDENTIFIER.replace('.', '/'))
                || loader.fieldMutable(ENTRIES.replace('.', '/') + "#ENTRIES_BY_ID:Ljava/util/Map;")) return false;
        String[] rows = loader.weaving.auditRows();
        if (rows == null) return false;
        for (String row : rows) {
            String[] columns = row.split("\t", -1);
            if (columns.length != 4) return false;
            String mixin = columns[1].replace('/', '.');
            for (String target : columns[2].split(",")) {
                String name = target.replace('/', '.');
                // A mixin a config lists but no jar holds applies to nothing.
                if (name.equals("?") && loader.findResource(mixin.replace('.', '/') + ".class") != null) return false;
                if (CALLED.containsKey(name)) return false;
                if ((name.equals(ENTRIES) || name.equals(IDENTIFIER)) && !known(loader, mixin, name)) return false;
            }
        }
        return true;
    }

    private static boolean known(FabricClassLoader loader, String mixin, String target) {
        Known known = MIXINS.get(mixin);
        if (known == null || !known.target.equals(target) || !matches(loader, mixin, known.digest)) return false;
        for (String called : known.calls) {
            if (!matches(loader, called, CALLED.get(called))) return false;
        }
        return true;
    }

    private static boolean matches(FabricClassLoader loader, String name, String digest) {
        URL url = loader.findResource(name.replace('.', '/') + ".class");
        if (url == null) return false;
        try (var in = loader.openResource(url)) {
            return TransferApi.digest(in.readAllBytes()).equals(digest);
        } catch (IOException unreadable) {
            return false;
        }
    }
}

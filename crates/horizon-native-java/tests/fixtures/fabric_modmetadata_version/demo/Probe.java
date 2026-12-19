package demo;

import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.SemanticVersion;
import net.fabricmc.loader.api.Version;

/**
 * What a mod reads off `ModMetadata.getVersion()` and does with it: the friendly string,
 * `toString`, `instanceof SemanticVersion`, the components, and `compareTo`, `equals` and
 * `hashCode` against a second version. The same `describe` runs on Java 25 against the real
 * Fabric Loader (`oracle/OracleMain.java` hands it `Version.parse(text)`) and in Decaf (a jar
 * whose `fabric.mod.json` carries the version, and the built-in `minecraft` mod's version, the
 * game version the host was seeded with, as the second one).
 */
public final class Probe {
    private Probe() {}

    /** Decaf: the running mod's own version against the game version, read the way a mod reads them. */
    public static String mod() {
        Version own = FabricLoader.getInstance().getModContainer("probe-fixture").orElseThrow()
                .getMetadata().getVersion();
        Version game = FabricLoader.getInstance().getModContainer("minecraft").orElseThrow()
                .getMetadata().getVersion();
        return describe(own, game);
    }

    /** Decaf: only the mod's own version (the game version stays unread). */
    public static String alone() {
        return single(FabricLoader.getInstance().getModContainer("probe-fixture").orElseThrow()
                .getMetadata().getVersion());
    }

    /** Decaf: `compareTo(null)`, whose `NullPointerException` text this runtime does not claim: counted. */
    public static String nullCompare() {
        return nullCompare(FabricLoader.getInstance().getModContainer("probe-fixture").orElseThrow()
                .getMetadata().getVersion());
    }

    /** Decaf: the version's class, which is the loader's own `SemanticVersionImpl`: counted. */
    public static String type() {
        return type(FabricLoader.getInstance().getModContainer("probe-fixture").orElseThrow()
                .getMetadata().getVersion());
    }

    public static String nullCompare(Version version) {
        try {
            return String.valueOf(version.compareTo(null));
        } catch (NullPointerException e) {
            return "NullPointerException: " + e.getMessage();
        }
    }

    public static String type(Version version) {
        return version.getClass().getName();
    }

    public static String describe(Version a, Version b) {
        StringBuilder out = new StringBuilder(single(a));
        out.append(" other=").append(b.getFriendlyString());
        out.append(" cmp-self=").append(a.compareTo(a));
        out.append(" cmp=").append(a.compareTo(b));
        out.append(" cmp-rev=").append(b.compareTo(a));
        out.append(" equals-self=").append(a.equals(a));
        out.append(" equals=").append(a.equals(b));
        out.append(" equals-null=").append(a.equals(null));
        out.append(" equals-string=").append(a.equals(a.getFriendlyString()));
        out.append(" hash-self=").append(a.hashCode() == a.hashCode());
        out.append(" hash=").append(a.hashCode());
        out.append(" hash-other=").append(b.hashCode());
        return out.toString();
    }

    public static String single(Version version) {
        StringBuilder out = new StringBuilder();
        boolean semantic = version instanceof SemanticVersion;
        out.append("instanceof=").append(semantic);
        out.append(" comparable=").append(version instanceof Comparable);
        out.append(" friendly=").append(version.getFriendlyString());
        out.append(" toString=").append(version.toString());
        if (!semantic) {
            return out.toString();
        }
        SemanticVersion sv = (SemanticVersion) version;
        int count = sv.getVersionComponentCount();
        out.append(" count=").append(count);
        out.append(" components=");
        for (int i = 0; i < count; i++) {
            out.append(i == 0 ? "" : ",").append(sv.getVersionComponent(i));
        }
        out.append(" at-count=").append(sv.getVersionComponent(count));
        out.append(" prerelease=").append(sv.getPrereleaseKey().orElse("<none>"));
        out.append(" build=").append(sv.getBuildKey().orElse("<none>"));
        out.append(" wildcard=").append(sv.hasWildcard());
        return out.toString();
    }
}

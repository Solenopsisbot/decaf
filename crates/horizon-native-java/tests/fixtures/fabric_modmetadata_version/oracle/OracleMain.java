package oracle;

import net.fabricmc.loader.api.SemanticVersion;
import net.fabricmc.loader.api.Version;
import net.fabricmc.loader.api.VersionParsingException;

/**
 * Java side only (never in the Decaf jar). For every mod version text, `Version.parse(text)` on
 * the real Fabric Loader (what `ModMetadata.getVersion()` returns for a `fabric.mod.json`
 * `version`), described against every game version text by `demo.Probe.describe`; a text that
 * `Version.parse` rejects is printed as a throw.
 */
public final class OracleMain {
    /** The `version` texts of the test mod. */
    static final String[] MODS = {
        "1.2.3", "0.4.0-beta.1+build.5", "26.3", "26.3-SNAPSHOT", "1.0.0-SNAPSHOT", "0.1", "1",
        "1.0.0-", "1.0.0+", "1.0.0-+", "01.2", "007", "1.2.3.4.5", "2147483647",
        "1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta.2", "1.0.0-beta.11",
        "1.0.0-rc.1", "1.0.0-1", "1.0.0-A", "1.0.0-a", "1.0.0-a-b", "1.0.0--", "1.0+a+b",
        "2.0.0+build.7", "1.0.0-rc.1+build.7", "0.5.9+mc26.3", "25", "1.20.1",
        "1.0.0-0.3.7", "1.0.0-x.7.z.92", "1.0.0-alpha.", "1.0.0-.alpha",
        // What McVersionLookup.normalizeVersion makes of the game version id `2.0` (the 2013 April
        // Fools snapshot): the runtime counts a seeded game version `2.0`, it does not answer `2.0`.
        "1.5.2-2.0",
        // The loader makes a StringVersion of these: Decaf counts them.
        "v1.0.0", "abc", "x", "1.x", "1..2", ".1", "1.", "2147483648", " 1", "1 .0", "1.0.0-a..b",
        "-1", "+1", "1.0.0-a_b", "1.+2", "1.-2",
        // A SemanticVersion that Decaf does not answer (non-ASCII text): counted.
        "1.0.0+é", "1.0.0-é", "26.3-local+é",
        "",
    };

    /** The game version texts: the second version of every comparison. */
    static final String[] GAMES = {
        "26.3", "1.2.3", "1.0.0-rc.1", "1.0", "0.4.0-beta.1+build.5", "25",
        // Next to the one release id the loader rewrites (`2.0`): this one it leaves alone.
        "2.0.0",
    };

    /**
     * Pairs of pre-release texts compared with each other (both parsed by `Version.parse`): the
     * pre-release rules the game version texts above cannot reach, since a seeded game version is
     * a release id. Numeric identifiers of different lengths compare by length (`2` before `11`),
     * not as strings, and an identifier with a leading zero is not numeric.
     */
    static final String[][] PAIRS = {
        {"1.0.0-beta.2", "1.0.0-beta.11"}, {"1.0.0-2", "1.0.0-11"}, {"1.0.0-alpha.9", "1.0.0-alpha.10"},
        {"1.0.0-alpha.2", "1.0.0-alpha.3"}, {"1.0.0-01", "1.0.0-1"}, {"1.0.0-1", "1.0.0-alpha"},
        {"1.0.0-1.2", "1.0.0-1.10.3"},
    };

    public static void main(String[] args) {
        for (String[] pair : PAIRS) {
            try {
                System.out.println("pair(\"" + pair[0] + "\", \"" + pair[1] + "\") -> "
                        + demo.Probe.describe(Version.parse(pair[0]), Version.parse(pair[1])));
            } catch (VersionParsingException e) {
                System.out.println("pair(\"" + pair[0] + "\", \"" + pair[1] + "\") -> throws "
                        + e.getClass().getName() + ": " + e.getMessage());
            }
        }
        for (String mod : MODS) {
            Version a;
            try {
                a = Version.parse(mod);
            } catch (VersionParsingException e) {
                System.out.println("Version.parse(\"" + mod + "\") -> throws "
                        + e.getClass().getName() + ": " + e.getMessage());
                continue;
            }
            System.out.println("single(\"" + mod + "\") -> " + demo.Probe.single(a));
            System.out.println("type(\"" + mod + "\") -> " + demo.Probe.type(a));
            System.out.println("nullCompare(\"" + mod + "\") -> " + demo.Probe.nullCompare(a));
            if (!(a instanceof SemanticVersion)) {
                continue;
            }
            for (String game : GAMES) {
                try {
                    System.out.println("describe(\"" + mod + "\", \"" + game + "\") -> "
                            + demo.Probe.describe(a, Version.parse(game)));
                } catch (VersionParsingException e) {
                    System.out.println("describe(\"" + mod + "\", \"" + game + "\") -> throws "
                            + e.getClass().getName() + ": " + e.getMessage());
                }
            }
        }
    }
}

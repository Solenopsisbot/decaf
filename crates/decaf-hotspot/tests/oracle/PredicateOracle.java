import net.fabricmc.loader.api.Version;
import net.fabricmc.loader.api.metadata.version.VersionPredicate;

/**
 * The real Fabric Loader's answer to "does version {@code args[0]} satisfy each range?", for
 * {@code mixin::compat::admits} (src/mixin/compat.rs, whose tests hold the table this checks).
 * Run with the source launcher and the real loader jar, which is never committed:
 *
 * <pre>java -cp fabric-loader-0.20.1.jar PredicateOracle.java 0.5.5 '>=0.5.5' '~0.4.0' ...</pre>
 *
 * Prints one line per range: the range, a tab, then {@code true}, {@code false} or
 * {@code error} (Fabric rejects the range when it reads the metadata). Pure loader code: no
 * game classes, no network.
 */
public class PredicateOracle {
    public static void main(String[] args) throws Exception {
        Version version = Version.parse(args[0]);
        for (int i = 1; i < args.length; i++) {
            String answer;
            try {
                answer = String.valueOf(VersionPredicate.parse(args[i]).test(version));
            } catch (Exception e) {
                answer = "error";
            }
            System.out.println(args[i] + "\t" + answer);
        }
    }
}

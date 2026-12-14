import java.util.List;
import java.util.function.Predicate;
import net.fabricmc.loader.api.Version;
import net.fabricmc.loader.api.VersionParsingException;
import net.fabricmc.loader.api.metadata.version.VersionPredicate;

/** Ordinary Fabric Loader 0.20.1 counterpart to fabric_unbounded_predicate_host_routes. */
public final class AnyPredicateOracle {
    private static void require(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    @SuppressWarnings({"rawtypes", "unchecked"})
    public static void main(String[] args) throws Exception {
        VersionPredicate p = VersionPredicate.parse("*");
        require(p.getClass().getName().equals(
                "net.fabricmc.loader.impl.util.version.VersionPredicateParser$AnyVersionPredicate"));
        require(p.toString() == "*" && p.getTerms().isEmpty());
        for (String input : List.of("", " * ", "* *", "\t*\n", "*  \r *")) {
            require(VersionPredicate.parse(input) == p);
        }
        for (String version : List.of("22.1.7", "0", "23.0", "1-alpha+test", "foo")) {
            require(p.test(Version.parse(version)));
        }
        require(p.test(null));
        var typed = p.getClass().getMethod("test", Version.class);
        require(typed.trySetAccessible());
        for (Version arg : new Version[]{Version.parse("22.1.7"), null}) {
            require((boolean) typed.invoke(p, arg) && p.test(arg));
            require(!p.negate().test(arg) && !p.and(x -> false).test(arg)
                    && p.or(x -> { throw new AssertionError(); }).test(arg));
        }
        require(p.hashCode() == System.identityHashCode(p) && p.equals(p));
        require(p != VersionPredicate.parse(">=22"));
        for (String input : List.of(">=22", "1.x", "*\t*", "\u00a0*", "* <23")) {
            require(VersionPredicate.parse(input) != p);
        }
        require(!VersionPredicate.parse(">=23").test(Version.parse("22.1.7")));
        try {
            VersionPredicate.parse(">");
            throw new AssertionError();
        } catch (VersionParsingException expected) {}
        try {
            VersionPredicate.parse((String) null);
            throw new AssertionError();
        } catch (NullPointerException expected) {}
        try {
            ((Predicate) p).test("22.1.7");
            throw new AssertionError();
        } catch (ClassCastException expected) {}
        System.out.println("Fabric Loader singleton, membership, identity and negative controls passed");
    }
}

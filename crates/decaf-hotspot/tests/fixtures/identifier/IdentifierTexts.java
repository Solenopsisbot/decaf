import java.util.function.Supplier;
import net.minecraft.resources.Identifier;

/**
 * F1 item 1: what a mod sees of {@code Identifier.toString()}'s String identity, with vanilla's
 * body ({@link #fresh}) and with c2me's per-instance cache ({@link #cached}). The codec's side is
 * {@code c2me_identifier_cache_is_proven_or_counted}'s, which has the launch's real codecs.
 */
public final class IdentifierTexts {
    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    /** Vanilla: every call builds a new String. */
    public static void fresh() {
        Identifier id = Identifier.fromNamespaceAndPath("decaf", "probe");
        String text = id.toString();
        check("decaf:probe".equals(text), text);
        check(id.toString() != text, "two vanilla toString calls were one String");
    }

    /** c2me: the first {@code toString} of an instance is the String every later one returns. */
    public static void cached() {
        Identifier id = Identifier.fromNamespaceAndPath("decaf", "probe");
        String text = id.toString();
        check("decaf:probe".equals(text), text);
        check(id.toString() == text, "a second toString was another String");
        check(((Object) id).toString() == text, "Object.toString was another String");
        check(String.valueOf(id) == text, "String.valueOf was another String");
        Supplier<String> reference = id::toString;
        check(reference.get() == text, "a method reference was another String");
        check("<decaf:probe>".equals("<" + id + ">"), "concatenation");

        // Equal Identifiers are other instances, each with its own String.
        for (Identifier other : new Identifier[] {
                Identifier.fromNamespaceAndPath("decaf", "probe"), Identifier.parse("decaf:probe"),
                Identifier.tryParse("decaf:probe"), id.withPath("probe"), id.withPrefix(""),
                Identifier.withDefaultNamespace("probe").withPath("probe")}) {
            String own = other.toString();
            check(own != text, "two instances shared a String");
            check(other.toString() == own, "an equal instance has no cache of its own");
        }
    }

    /** {@code toShortString} returns {@code toString()} itself outside the {@code minecraft} namespace. */
    public static void exposed() {
        Identifier.parse("decaf:probe").toShortString();
    }
}

import decaf.rt.Bridge;
import decaf.rt.Placeholders;
import decaf.rt.Refused;
import java.lang.invoke.MethodType;
import java.lang.ref.WeakReference;
import java.lang.reflect.Method;
import java.util.Arrays;
import java.util.List;
import java.util.function.Predicate;
import java.util.stream.Collectors;
import net.fabricmc.loader.api.Version;
import net.fabricmc.loader.api.metadata.version.VersionPredicate;

/** Trusted regression driver for the generated Loader shim, with no mod classes. */
public final class AnyPredicateBridge {
    private static final String IMPL =
            "net/fabricmc/loader/impl/util/version/VersionPredicateParser$AnyVersionPredicate";
    private static final String API = "net/fabricmc/loader/api/metadata/version/VersionPredicate";
    private static WeakReference<VersionPredicate> weak;
    private static WeakReference<Object> control;
    private static VersionPredicate old;

    private static void check(boolean ok, String why) {
        if (!ok) throw new AssertionError(why);
    }

    // Run on separate ordinary Loader and shim classpaths.
    public static void main(String[] args) throws Exception {
        Class<?> k = Class.forName(IMPL.replace('/', '.'), false, AnyPredicateBridge.class.getClassLoader());
        check(k.getSuperclass() == Object.class && Arrays.equals(k.getInterfaces(),
                new Class<?>[]{VersionPredicate.class}), "hierarchy");
        check(k.getMethod("equals", Object.class).getDeclaringClass() == Object.class
                && k.getMethod("hashCode").getDeclaringClass() == Object.class
                && k.getMethod("toString").getDeclaringClass() == k, "Object methods");
        String defaults = Arrays.stream(k.getMethods()).filter(Method::isDefault)
                .map(m -> m.getDeclaringClass().getName().replace('.', '/') + "#" + m.getName()
                        + MethodType.methodType(m.getReturnType(), m.getParameterTypes()).descriptorString())
                .sorted().collect(Collectors.joining("\n"));
        System.out.println(defaults);
    }

    private static int testRoute(String arg) {
        return Bridge.declaredRoute(IMPL, "test", "(L" + arg + ";)Z");
    }

    private static Object laneParse(String input) {
        int id = Bridge.declaredRoute(API, "parse", "(Ljava/lang/String;)L" + API + ";");
        return Bridge.object1(id, 0, Bridge.linkHandle(input));
    }

    public static void positive(Version v) throws Exception {
        check(!Bridge.class.getModule().isNativeAccessEnabled(), "native access enabled");
        VersionPredicate p = VersionPredicate.parse("*");
        check(!Placeholders.isPlaceholder(p), "singleton was a placeholder");
        check(p.getClass().getName().replace('.', '/').equals(IMPL), "class");
        check(v.getFriendlyString().equals("22.1.7"), "metadata Version");
        check(p.toString() == "*", "ldc identity");
        check(p.equals(p) && !p.equals(v) && p.hashCode() == System.identityHashCode(p), "identity");
        for (String text : List.of("", "*", " * ", "* *", "\t*\n", "*  \r *")) {
            check(p == VersionPredicate.parse(text) && p == laneParse(text), "parse identity");
        }
        Method typed = p.getClass().getMethod("test", Version.class);
        check(typed.trySetAccessible(), "typed method");
        for (Version arg : new Version[]{v, null}) {
            check((boolean) typed.invoke(p, arg) && p.test(arg), "typed and erased test");
            for (String type : List.of("java/lang/Object", "net/fabricmc/loader/api/Version")) {
                check(Bridge.invoke1(testRoute(type), Bridge.linkHandle(p), Bridge.linkHandle(arg)) == 1,
                        "lane test");
            }
            check(!p.negate().test(arg) && !p.and(x -> false).test(arg)
                    && p.or(x -> { throw new AssertionError(); }).test(arg), "JDK defaults");
        }
        System.out.println("native access disabled, singleton, literal, identity, typed/erased null and Version, defaults and lanes passed");
        weak = new WeakReference<>(p);
        control = new WeakReference<>(new Object());
    }

    private static void collect(WeakReference<?> ref) {
        for (int i = 0; i < 12 && !ref.refersTo(null); i++) System.gc();
        check(ref.refersTo(null), "weak control retained");
    }

    public static void retain() throws Exception {
        collect(control);
        check(!weak.refersTo(null), "lost singleton during GC");
        old = VersionPredicate.parse("*");
        check(weak.refersTo(old), "replaced singleton during GC");
        System.out.println("weak control cleared and singleton survived collection");
    }

    public static void separate() throws Exception {
        VersionPredicate now = VersionPredicate.parse("*");
        check(now != old && !now.equals(old) && now.test(null), "session identity");
        try {
            old.test(null);
            throw new AssertionError("stale test accepted");
        } catch (Refused expected) {
            check(expected.getMessage().contains("stale cross-session exact shim"), expected.getMessage());
        }
        old = null;
    }

    public static void release() {
        collect(weak);
        System.out.println("stale object refused, previous session pin released");
    }

    @SuppressWarnings({"rawtypes", "unchecked"})
    public static void mismatch(boolean lane) throws Exception {
        VersionPredicate p = VersionPredicate.parse("*");
        try {
            if (lane) Bridge.invoke1(testRoute("java/lang/Object"),
                    Bridge.linkHandle(p), Bridge.linkHandle("22.1.7"));
            else ((Predicate) p).test("22.1.7");
            throw new AssertionError("raw mismatch returned a boolean");
        } catch (Refused expected) {
            check(expected.getMessage().contains("counted opaque result"), expected.getMessage());
        }
    }

    public static void unsupported(String text, boolean lane) throws Exception {
        VersionPredicate p = lane ? (VersionPredicate) laneParse(text) : VersionPredicate.parse(text);
        check(Placeholders.isPlaceholder(p), "unproven predicate");
        try {
            p.test(null);
            throw new AssertionError("placeholder use");
        } catch (Refused expected) {
            check(expected.getMessage().contains("VersionPredicate#parse"), expected.getMessage());
        }
    }
}

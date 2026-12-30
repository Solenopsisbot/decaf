package probe;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.net.URL;
import java.security.CodeSource;
import java.security.ProtectionDomain;

/** Identical bytes run under Knot and, after rewriting, under Decaf. */
public final class SourceRoutes {
    private static void check(boolean value) {
        if (!value) throw new AssertionError("inconsistent source or resource identity");
    }

    private static String describe(Class<?> owner) throws Throwable {
        var domain = owner.getProtectionDomain();
        var source = domain.getCodeSource();
        URL location = source.getLocation();
        check(domain == owner.getProtectionDomain() && location == source.getLocation());
        var getDomain = Class.class.getMethod("getProtectionDomain");
        var getSource = ProtectionDomain.class.getMethod("getCodeSource");
        var getLocation = CodeSource.class.getMethod("getLocation");
        check(getDomain.invoke(owner) == domain);
        check(getLocation.invoke(getSource.invoke(getDomain.invoke(owner))) == location);
        var lookup = MethodHandles.lookup();
        check((ProtectionDomain) lookup.unreflect(getDomain).invokeExact(owner) == domain);
        check((ProtectionDomain) lookup.findVirtual(Class.class, "getProtectionDomain",
                MethodType.methodType(ProtectionDomain.class)).invokeExact(owner) == domain);
        check((ProtectionDomain) lookup.bind(owner, "getProtectionDomain",
                MethodType.methodType(ProtectionDomain.class)).invokeExact() == domain);
        String name = owner.getSimpleName() + ".class";
        URL relative = owner.getResource(name);
        String text = relative.toString();
        URL absolute = owner.getResource("/probe/" + name);
        check(relative != absolute && text.equals(absolute.toExternalForm()));
        check(text.equals(owner.getClassLoader().getResource("probe/" + name).toString()));
        var get = Class.class.getMethod("getResource", String.class);
        check(text.equals(get.invoke(owner, name).toString()));
        check(text.equals(ClassLoader.class.getMethod("getResource", String.class)
                .invoke(owner.getClassLoader(), "probe/" + name).toString()));
        URL byHandle = (URL) lookup.unreflect(get).invokeExact(owner, name);
        check(text.equals(byHandle.toString()) && byHandle != relative);
        URL bound = (URL) lookup.bind(owner, "getResource",
                MethodType.methodType(URL.class, String.class)).invokeExact(name);
        check(text.equals(bound.toString()));
        URL loaderVirtual = (URL) lookup.findVirtual(ClassLoader.class, "getResource",
                MethodType.methodType(URL.class, String.class)).invokeExact(owner.getClassLoader(), "probe/" + name);
        check(text.equals(loaderVirtual.toString()));
        // Knot opens a class file as the jar has it, and finds none that no jar has.
        for (var opened : new java.io.InputStream[] {owner.getResourceAsStream(name),
                owner.getResourceAsStream("/probe/" + name), owner.getClassLoader().getResourceAsStream("probe/" + name)}) {
            byte[] bytes = opened.readAllBytes();
            check(new java.io.DataInputStream(new java.io.ByteArrayInputStream(bytes)).readInt() == 0xCAFEBABE);
            check(new String(bytes, java.nio.charset.StandardCharsets.ISO_8859_1).contains(owner.getName().replace('.', '/')));
        }
        check(owner.getClassLoader().getResourceAsStream("probe/Absent.class") == null);
        java.util.function.Function<String, URL> ref = owner::getResource;
        check(text.equals(ref.apply(name).toString()));
        String prefix = text.substring(0, text.indexOf('!'));
        @SuppressWarnings("deprecation")
        URL manifest = new URL(prefix + "!/META-INF/MANIFEST.MF");
        try (var stream = manifest.openStream()) {
            String title = new java.util.jar.Manifest(stream).getMainAttributes().getValue("Implementation-Title");
            check(owner.getSimpleName().equals(title));
        }
        // The JDK's own connection, over the class entry and over the jar root.
        for (URL url : new URL[] {java.net.URI.create(text).toURL(), relative, java.net.URI.create(prefix + "!/").toURL()}) {
            var connection = (java.net.JarURLConnection) url.openConnection();
            var first = connection.getManifest();
            check(owner.getSimpleName().equals(first.getMainAttributes().getValue("Implementation-Title")));
            check(first.getMainAttributes().getValue("Absent") == null);
            // Each call answers a copy the caller may change.
            first.getMainAttributes().putValue("Implementation-Title", "changed");
            check(owner.getSimpleName().equals(connection.getManifest().getMainAttributes()
                    .getValue("Implementation-Title")));
        }
        return location.toString() + "|" + text;
    }

    public static String render() throws Throwable {
        check(Sibling.class.getProtectionDomain() == SourceRoutes.class.getProtectionDomain());
        check(Nested.class.getProtectionDomain() != SourceRoutes.class.getProtectionDomain());
        // The nested provider sorts before the root. Both archives contain this name, and no jar
        // of the loader's does: Knot serves MixinExtras' fabric.mod.json before either mod's.
        URL shared = SourceRoutes.class.getResource("/roots-order.txt");
        check(shared.toString().equals("jar:" + Nested.class.getProtectionDomain()
                .getCodeSource().getLocation() + "!/roots-order.txt"));
        return describe(SourceRoutes.class) + "|" + describe(Nested.class);
    }
}
final class Sibling {}
final class Nested {}

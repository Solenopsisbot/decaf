package decaf.rt.sandbox;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.CodeElement;
import java.net.URI;
import java.net.URL;
import java.net.URLConnection;
import java.net.URLStreamHandler;
import java.util.function.Function;

/**
 * What H6 would not let an instruction do as written, asked for the game-class island
 * (docs/hotspot/island.md, "JVM state the sandbox models").
 *
 * <p>The island defines its classes from woven bytes that no sandbox rewrite has touched, so a
 * mod member there reads the JVM's own state where the launch's copy of the same member gets
 * H6's model, guard, count or refusal. The island therefore may not run such an instruction, and
 * which ones they are is H6's own question: this class asks {@link Rewrite#gated}, the plan the
 * rewrite itself uses, so the two lists cannot drift apart.
 */
public final class IslandGate {
    private final Rewrite rewrite;

    /**
     * {@code bytes} gives the class file the island uses for an internal name, or null when it
     * has none; a call through an island class to a JDK member it inherits is found through them.
     */
    public IslandGate(Function<String, byte[]> bytes) {
        rewrite = new Rewrite(new ClassInputs(resource -> url(bytes, resource), URL::openStream));
    }

    /**
     * Why H6 would rewrite {@code e} ({@code "H6 MODEL java.lang.System.getProperty"}), or null
     * when it runs as written. {@code receivers} is every class (internal names) mod code in the
     * island can make an instance of, for a call H6 decides by the receiver's class.
     */
    public String mod(CodeElement e, java.util.Set<String> receivers) {
        return rewrite.gated(e, receivers, false);
    }

    /**
     * {@link #mod} for the game's own code, which H6 never rewrites: only a JDK member it models,
     * guards or refuses (a property, a stack, a thread), whose raw answer is this JVM's.
     */
    public String game(CodeElement e, java.util.Set<String> receivers) {
        return rewrite.gated(e, receivers, true);
    }

    /** A URL over the class bytes in memory: {@link ClassInputs} reads resources. */
    private static URL url(Function<String, byte[]> bytes, String resource) {
        byte[] found = bytes.apply(resource.substring(0, resource.length() - ".class".length()));
        if (found == null) return null;
        try {
            return URL.of(URI.create("decaf-island:/class"), new URLStreamHandler() {
                @Override protected URLConnection openConnection(URL u) {
                    return new URLConnection(u) {
                        @Override public void connect() {}
                        @Override public InputStream getInputStream() { return new ByteArrayInputStream(found); }
                    };
                }
            });
        } catch (IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }
}

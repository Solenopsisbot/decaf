package decaf.rt.sandbox;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.InetAddress;
import java.net.URI;
import java.net.URL;
import java.net.URLConnection;
import java.net.URLStreamHandler;
import java.net.UnknownHostException;
import java.net.spi.InetAddressResolver;
import java.net.spi.InetAddressResolverProvider;
import java.nio.charset.StandardCharsets;
import java.util.Collections;
import java.util.Enumeration;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.stream.Stream;

/**
 * The JVM's one way to a name service ({@code docs/hotspot/sandbox.md}, "Host names").
 *
 * <p>Every lookup the JDK makes, by name or by address, from any class and any thread, ends in the
 * system-wide {@link InetAddressResolver}. {@link #install} makes that this class before any mod
 * code runs. It hands a lookup to the JDK's own resolver only while {@link Offline#names} shows
 * that nothing can leave the process, and refuses it otherwise. The policy still counts or refuses
 * the calls that ask for a lookup. This is for the ones no call site shows: a {@code URL} hashed by
 * a {@code HashSet}, or a library that resolves a name for a mod.
 */
public final class NameLookups extends InetAddressResolverProvider {
    /** Where the JDK finds a resolver. A mod can ship one. */
    private static final String SERVICE = "META-INF/services/" + InetAddressResolverProvider.class.getName();
    /** Asked once to make the JDK pick its resolver, and answered here. RFC 6761 reserves the domain. */
    private static final String PROBE = "decaf.invalid";

    private static volatile boolean installed;
    /** The thread in {@link #asTheGame}. */
    private static volatile Thread game;

    /** For the JDK's {@code ServiceLoader} only. */
    public NameLookups() {}

    /**
     * Make this the JVM's resolver. The JDK chooses one at its first lookup, through the context
     * loader, and keeps it. If a lookup came before this one, nothing here is ever asked, and
     * {@link #installed} stays false.
     */
    public static synchronized void install() {
        if (installed || hostsFile()) return;
        Thread thread = Thread.currentThread();
        ClassLoader context = thread.getContextClassLoader();
        thread.setContextClassLoader(new Services());
        try {
            InetAddress.getByName(PROBE);
        } catch (UnknownHostException asked) {
            // Ours: `installed` is set. Anyone else's: it is not.
        } finally {
            thread.setContextClassLoader(context);
        }
    }

    static boolean installed() {
        return installed;
    }

    /**
     * Run what the game itself runs before any mod is loaded. Log4j looks this machine's own name up
     * when it starts, with a network or without. No mod code exists yet, so none can be in it.
     */
    public static <T> T asTheGame(Callable<T> start) throws Exception {
        game = Thread.currentThread();
        try {
            return start.call();
        } finally {
            game = null;
        }
    }

    /** Whether the launch gave the JDK a hosts file, which is then all it reads. No provider is asked. */
    static boolean hostsFile() {
        return System.getProperty("jdk.net.hosts.file") != null;
    }

    /**
     * Whether the JDK would have picked another resolver by now: one a mod's jar or a library
     * names, or a class loader the mod made. Its answers are not the JDK's.
     */
    static boolean replaced() {
        try {
            for (ClassLoader loader : new ClassLoader[] {Thread.currentThread().getContextClassLoader(), Driver.loader}) {
                if (loader != null && loader.getResources(SERVICE).hasMoreElements()) return true;
            }
            return false;
        } catch (IOException | RuntimeException unknown) {
            return true;
        }
    }

    /** Refuse a lookup that may leave the process. A {@code Refused} is an error, so the JDK passes it on. */
    static void check(String what) {
        if (!Offline.names()) throw Bridge.refuse("java/net/InetAddress: the lookup of " + what + " may leave the process");
    }

    @Override public String name() {
        return "decaf";
    }

    @Override public InetAddressResolver get(Configuration configuration) {
        return new Checked(configuration.builtinResolver());
    }

    private record Checked(InetAddressResolver jdk) implements InetAddressResolver {
        @Override public Stream<InetAddress> lookupByName(String host, LookupPolicy policy) throws UnknownHostException {
            if (!installed && host.equals(PROBE)) {
                installed = true;
                throw new UnknownHostException(host);
            }
            if (game != Thread.currentThread()) check(host);
            return jdk.lookupByName(host, policy);
        }

        @Override public String lookupByAddress(byte[] address) throws UnknownHostException {
            if (game != Thread.currentThread()) check(InetAddress.getByAddress(address).getHostAddress());
            return jdk.lookupByAddress(address);
        }
    }

    /** A context loader whose only service file names this class. */
    private static final class Services extends ClassLoader {
        Services() {
            super(NameLookups.class.getClassLoader());
        }

        @Override public Enumeration<URL> getResources(String name) throws IOException {
            if (!name.equals(SERVICE)) return Collections.emptyEnumeration();
            return Collections.enumeration(List.of(URL.of(URI.create("decaf-service:/"), new URLStreamHandler() {
                @Override protected URLConnection openConnection(URL url) {
                    return new URLConnection(url) {
                        @Override public void connect() {}

                        @Override public InputStream getInputStream() {
                            return new ByteArrayInputStream(NameLookups.class.getName().getBytes(StandardCharsets.UTF_8));
                        }
                    };
                }
            })));
        }
    }
}

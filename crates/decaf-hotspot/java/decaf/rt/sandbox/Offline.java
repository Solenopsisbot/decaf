package decaf.rt.sandbox;

import java.io.IOException;
import java.net.DatagramSocket;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.URL;
import java.net.URLConnection;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.WeakHashMap;
import java.util.regex.Pattern;

/**
 * Network members in a process that has no network ({@code docs/hotspot/sandbox.md}, "A process
 * without a network").
 *
 * <p>Whether a host answers is a fact about the machine, so with any network these members count
 * or refuse. In a network namespace whose only interface is a loopback that is down, no address
 * exists to send from or to. Then the JDK runs its own code, sends nothing, and fails as it fails
 * for real Fabric in the same namespace. Each use checks again, and every check that cannot be
 * made (another OS, a file that does not read) answers "there may be a network".
 */
final class Offline {
    private Offline() {}

    private static final Path NET = Path.of("/proc/net");
    private static final Pattern IPV4 = Pattern.compile("(?:(?:25[0-5]|2[0-4]\\d|1\\d\\d|[1-9]?\\d)(?:\\.(?!$)|$)){4}");

    /** The connections {@link #open} made. Identity keys: no JDK connection overrides equals. */
    private static final Map<URLConnection, Boolean> CONNECTIONS = Collections.synchronizedMap(new WeakHashMap<>());

    /** Whether this process has no network at all: no interface but {@code lo}, and no address. */
    static boolean process() {
        // GNOME's proxy settings come from another process.
        if (Boolean.getBoolean("java.net.useSystemProxies")) return false;
        try {
            return only(Files.readAllLines(NET.resolve("dev")), Files.readString(NET.resolve("fib_trie")),
                    Files.readString(NET.resolve("if_inet6")));
        } catch (IOException | RuntimeException unknown) {
            return false;
        }
    }

    /** {@link #process} on the files' text: two header lines and {@code lo}, then two empty files. */
    static boolean only(List<String> interfaces, String ipv4, String ipv6) {
        return interfaces.size() == 3 && interfaces.get(2).strip().startsWith("lo:")
                && ipv4.isBlank() && ipv6.isBlank();
    }

    /**
     * Whether looking a name up stays in this process too. The C library can hand a name to a
     * daemon over a Unix socket, which a network namespace does not stop.
     */
    private static boolean lookups() {
        try {
            return ownLookups(Files.readAllLines(Path.of("/etc/nsswitch.conf")),
                    Files.exists(Path.of("/run/systemd/resolve/io.systemd.Resolve")))
                    && !Files.exists(Path.of("/run/nscd/socket")) && !Files.exists(Path.of("/var/run/nscd/socket"));
        } catch (IOException | RuntimeException unknown) {
            return false;
        }
    }

    /** Whether every {@code hosts} source is the C library's own, or systemd's without its daemon. */
    static boolean ownLookups(List<String> nsswitch, boolean resolved) {
        List<String> hosts = nsswitch.stream().map(line -> line.replaceFirst("#.*", "").strip())
                .filter(line -> line.startsWith("hosts:")).toList();
        if (hosts.size() != 1) return false;
        for (String source : hosts.getFirst().substring(6).replaceAll("\\[[^\\]]*]", " ").strip().split("\\s+")) {
            switch (source) {
                // `mymachines` asks this host's container manager only.
                case "files", "dns", "myhostname", "mymachines" -> {}
                case "resolve" -> { if (resolved) return false; }
                default -> { return false; }
            }
        }
        return true;
    }

    /** A dotted IPv4 address, which the JDK parses and never looks up. */
    static boolean literal(String host) {
        return host != null && IPV4.matcher(host).matches();
    }

    static boolean web(String spec) {
        return spec != null && (spec.startsWith("http://") || spec.startsWith("https://"));
    }

    /** {@code url.openConnection()} by the JDK's own handler, which connects nothing; else null. */
    @SuppressWarnings("deprecation") // The parse of `new URL(String)`, which `URI.toURL` ends in too.
    static URLConnection open(URL url) {
        String spec = url.toExternalForm();
        if (!web(spec) || !process()) return null;
        try {
            URLConnection connection = new URL(spec).openConnection();
            if (!(connection instanceof HttpURLConnection) || connection.getClass().getClassLoader() != null) return null;
            CONNECTIONS.put(connection, Boolean.TRUE);
            return connection;
        } catch (IOException unavailable) {
            return null;
        }
    }

    /** The members {@link #answers} may let run on a connection of {@link #open}. */
    static boolean connectionMember(String name) {
        return switch (name) {
            case "setRequestMethod", "getRequestMethod", "setConnectTimeout", "getConnectTimeout", "setReadTimeout",
                    "getReadTimeout", "setInstanceFollowRedirects", "getInstanceFollowRedirects",
                    "setRequestProperty", "addRequestProperty", "getRequestProperty", "setDoOutput", "getDoOutput",
                    "setDoInput", "getDoInput", "setUseCaches", "getUseCaches", "disconnect" -> true;
            default -> connects(name);
        };
    }

    private static boolean connects(String name) {
        return switch (name) {
            case "connect", "getInputStream", "getOutputStream", "getErrorStream", "getResponseCode",
                    "getResponseMessage", "getContentLength", "getContentLengthLong", "getContentType",
                    "getContentEncoding", "getHeaderField" -> true;
            default -> false;
        };
    }

    /** Whether the JDK's own {@code name} on {@code receiver} is what the launch without a network gives. */
    static boolean answers(Object receiver, String name) {
        if (receiver instanceof DatagramSocket socket) {
            return socket.getClass() == DatagramSocket.class && process();
        }
        if (!(receiver instanceof URLConnection connection) || !CONNECTIONS.containsKey(connection)) return false;
        return !connects(name) || process() && (literal(connection.getURL().getHost()) || lookups());
    }

    /** {@code InetAddress.getByName} of a literal, which needs no network; null for any other name. */
    static InetAddress address(String host) {
        if (!literal(host)) return null;
        try {
            return InetAddress.getByName(host);
        } catch (IOException impossible) {
            return null;
        }
    }
}

package decaf.rt.sandbox;

import decaf.rt.Bridge;
import java.io.IOException;
import java.net.DatagramSocket;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.URL;
import java.net.URLConnection;
import java.net.URLStreamHandler;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import java.util.Set;
import java.util.WeakHashMap;
import java.util.concurrent.ConcurrentHashMap;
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

    /** GNOME's proxy settings come from another process. The JDK reads the setting once too. */
    private static final boolean SYSTEM_PROXIES = systemProxies(Path.of(System.getProperty("java.home"), "conf", "net.properties"));

    /** Whether this process has no network at all: no interface but {@code lo}, and no address. */
    static boolean process() {
        if (SYSTEM_PROXIES) return false;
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

    /** The JDK's rule (sun.net.NetProperties): the system property, else the JDK's own file. */
    static boolean systemProxies(Path defaults) {
        String key = "java.net.useSystemProxies", set = System.getProperty(key);
        if (set != null) return Boolean.parseBoolean(set);
        if (Files.notExists(defaults)) return false;
        var values = new Properties();
        try (var in = Files.newInputStream(defaults)) {
            values.load(in);
        } catch (IOException | IllegalArgumentException unknown) {
            return true;
        }
        return Boolean.parseBoolean(values.getProperty(key));
    }

    /**
     * Whether a name can be looked up now with nothing leaving this process, by the resolver the
     * JDK would have. {@link NameLookups} asks it at every lookup.
     */
    static boolean names() {
        if (NameLookups.hostsFile()) return true;
        return NameLookups.installed() && process() && lookups(Path.of("/"), System.getenv()) && !NameLookups.replaced();
    }

    /**
     * Whether the C library looks a name up in this process alone. A network namespace stops its
     * packets, but not a Unix socket, by which it can hand the name to a daemon outside. So each
     * {@code hosts} source of nsswitch.conf must be one that has no daemon here:
     *
     * <ul>
     * <li>{@code files} and {@code dns} are the C library's own: a file, and packets.
     * <li>{@code myhostname} (systemd) reads this machine's name and addresses.
     * <li>{@code mymachines} (systemd) asks machined over the system bus, but in every version from
     * 219 to 262 only for a name with a file in {@code /run/systemd/machines}.
     * <li>{@code resolve} (systemd) asks resolved: from version 247 by a socket in
     * {@code /run/systemd/resolve}, before that over the system bus.
     * <li>Any other source is unknown here, and so is a machine without a {@code hosts} line.
     * </ul>
     *
     * {@code nscd} is asked before any of them. A path that cannot be checked counts as present.
     */
    static boolean lookups(Path root, Map<String, String> environment) {
        try {
            if (!absent(root, "run/nscd/socket") || !absent(root, "var/run/nscd/socket")) return false;
            List<String> hosts = Files.readAllLines(root.resolve("etc/nsswitch.conf")).stream()
                    .map(line -> line.replaceFirst("#.*", "").strip()).filter(line -> line.startsWith("hosts:")).toList();
            if (hosts.size() != 1) return false;
            for (String source : hosts.getFirst().substring(6).replaceAll("\\[[^\\]]*]", " ").strip().split("\\s+")) {
                boolean own = switch (source) {
                    case "files", "dns", "myhostname" -> true;
                    case "mymachines" -> absent(root, "run/systemd/machines") || empty(root.resolve("run/systemd/machines"));
                    case "resolve" -> absent(root, "run/systemd/resolve")
                            && (busless(root, environment) || varlinkOnly(root, environment));
                    default -> false;
                };
                if (!own) return false;
            }
            return true;
        } catch (IOException | RuntimeException unknown) {
            return false;
        }
    }

    /** Whether the path is known not to exist. {@code !exists} also holds for one that cannot be read. */
    private static boolean absent(Path root, String path) {
        return Files.notExists(root.resolve(path), LinkOption.NOFOLLOW_LINKS);
    }

    private static boolean empty(Path directory) throws IOException {
        try (var entries = Files.newDirectoryStream(directory)) {
            return !entries.iterator().hasNext();
        }
    }

    private static boolean busless(Path root, Map<String, String> environment) {
        return !environment.containsKey("DBUS_SYSTEM_BUS_ADDRESS")
                && absent(root, "run/dbus/system_bus_socket") && absent(root, "var/run/dbus/system_bus_socket");
    }

    /** What {@link #varlinkOnly} read in a module file, by path, size and time. */
    private static final Map<String, Boolean> MODULES = new ConcurrentHashMap<>();

    /**
     * Whether systemd's {@code resolve} module here knows resolved's socket and not its bus name,
     * in every place the dynamic loader could take it from. None found proves nothing.
     */
    private static boolean varlinkOnly(Path root, Map<String, String> environment) throws IOException {
        String module = "libnss_resolve.so.2";
        Set<Path> found = new LinkedHashSet<>();
        for (String directory : environment.getOrDefault("LD_LIBRARY_PATH", "").split("[:;]")) {
            // An empty entry is the working directory.
            found.add(directory.startsWith("/") ? root.resolve(directory.substring(1)).resolve(module)
                    : Path.of(directory).resolve(module));
        }
        for (String base : List.of("lib64", "usr/lib64", "lib", "usr/lib")) {
            Path directory = root.resolve(base);
            found.add(directory.resolve(module));
            if (!Files.isDirectory(directory)) continue;
            try (var architectures = Files.newDirectoryStream(directory, "*-linux-*")) {
                for (Path one : architectures) found.add(one.resolve(module));
            }
        }
        // The loader's cache holds each library's path as a string that ends in a zero byte.
        if (!absent(root, "etc/ld.so.cache")) {
            for (String path : Files.readString(root.resolve("etc/ld.so.cache"), StandardCharsets.ISO_8859_1).split("\0")) {
                if (path.startsWith("/") && path.endsWith("/" + module)) found.add(root.resolve(path.substring(1)));
            }
        }
        boolean any = false;
        for (Path file : found) {
            if (Files.notExists(file)) continue;
            var attributes = Files.readAttributes(file, BasicFileAttributes.class);
            String key = file + "\0" + attributes.size() + "\0" + attributes.lastModifiedTime();
            Boolean varlink = MODULES.get(key);
            if (varlink == null) {
                String text = Files.readString(file, StandardCharsets.ISO_8859_1);
                varlink = text.contains("/run/systemd/resolve/io.systemd.Resolve") && !text.contains("org.freedesktop.resolve1");
                MODULES.put(key, varlink);
            }
            if (!varlink) return false;
            any = true;
        }
        return any;
    }

    /** A dotted IPv4 address, which the JDK parses and never looks up. */
    static boolean literal(String host) {
        return host != null && IPV4.matcher(host).matches();
    }

    static boolean web(String spec) {
        return spec != null && (spec.startsWith("http://") || spec.startsWith("https://"));
    }

    /**
     * The handler of a URL a mod holds. The JDK's own code parses, prints, compares and hashes the
     * URL. Its two ways out of the process are closed here: opening it, which only
     * {@code URL.openConnection} at a mod's own call site may ask for ({@link #open}), and looking
     * its host up, which equality and hashing do.
     */
    static class Handler extends URLStreamHandler {
        @Override protected URLConnection openConnection(URL url) {
            throw Bridge.refuse("java/net/URL#openConnection()Ljava/net/URLConnection;");
        }

        @Override protected URLConnection openConnection(URL url, java.net.Proxy proxy) {
            throw Bridge.refuse("java/net/URL#openConnection(Ljava/net/Proxy;)Ljava/net/URLConnection;");
        }

        /** The port of the JDK's own handler. */
        @Override protected int getDefaultPort() {
            return -1;
        }

        @Override protected synchronized InetAddress getHostAddress(URL url) {
            String host = url.getHost();
            if (host == null || host.isEmpty()) return null;
            // The resolver checks a name again. Without ours in place, only a literal is safe.
            if (!literal(host) && !NameLookups.installed()) NameLookups.check(host);
            return super.getHostAddress(url);
        }
    }

    private static final Handler HTTP = new Handler() {
        @Override protected int getDefaultPort() {
            return 80;
        }
    };
    private static final Handler HTTPS = new Handler() {
        @Override protected int getDefaultPort() {
            return 443;
        }
    };

    /** The handler for a {@link #web} text. */
    static URLStreamHandler handler(String spec) {
        return spec.startsWith("https:") ? HTTPS : HTTP;
    }

    /**
     * {@code url.openConnection()} by the JDK's own handler, which connects nothing; else null.
     *
     * <p>Note: constructing a second {@code new URL(spec)} breaks {@code connection.getURL() == url}
     * identity; do NOT add {@code getURL} to {@link #connectionMember} without preserving URL
     * identity and handler safety.
     */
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

    /**
     * Whether the JDK's own {@code name} on {@code receiver} is what the launch without a network
     * gives. A proxy named by a launch flag is looked up even for a literal host. The resolver
     * checks that one.
     */
    static boolean answers(Object receiver, String name) {
        if (receiver instanceof DatagramSocket socket) {
            return socket.getClass() == DatagramSocket.class && process();
        }
        if (!(receiver instanceof URLConnection connection) || !CONNECTIONS.containsKey(connection)) return false;
        return !connects(name) || process() && NameLookups.installed() && (literal(connection.getURL().getHost()) || names());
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

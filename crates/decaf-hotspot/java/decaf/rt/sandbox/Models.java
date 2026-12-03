package decaf.rt.sandbox;

import decaf.rt.Bridge;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.net.URI;
import java.net.URL;
import java.net.URLConnection;
import java.net.URLStreamHandler;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.Base64;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/** Translate the JDK carriers of model values. This code opens no paths, URLs or providers. */
final class Models {
    private static final Class<?> DEFAULT_PATH = Path.of("").getClass();
    private static final ThreadLocal<SystemValues> SYSTEM = ThreadLocal.withInitial(SystemValues::new);

    private static final class SystemValues {
        Properties properties;
        Map<String, String> environment;
    }

    private Models() {}

    static Object invoke(String owner, String name, String desc, Object[] args) throws java.net.MalformedURLException {
        if (owner.equals("java/lang/System") || owner.equals("java/lang/Boolean")) {
            return system(owner, name, desc, args);
        }
        if (owner.equals("java/lang/Runtime")) return Boundary.model(owner, name, desc, new String[0]);
        if (owner.equals("java/util/concurrent/Executors")) return InlineExecutor.factory(name, desc, args);
        if (owner.equals("java/util/concurrent/CountDownLatch")) {
            long count = ((CountDownLatch) args[0]).getCount();
            if (args.length == 1) {
                if (count != 0) Boundary.count(owner, name, desc);
                return null;
            }
            long nanos = ((TimeUnit) args[2]).toNanos((long) args[1]);
            if (count == 0) return true;
            if (nanos > 0) Boundary.count(owner, name, desc);
            return false;
        }
        if (owner.equals("java/net/http/HttpClient")) return OfflineHttpClient.builder();
        if (owner.equals("java/net/URI")) {
            String url = (String) Boundary.model(owner, name, desc, new String[] {args[0].toString()});
            return url == null ? null : URL.of(URI.create(url), new ResourceUrl(url));
        }
        if (owner.endsWith("ClassLoader") || owner.equals("java/lang/Class") || args.length > 0 &&
                args[0] instanceof ClassLoader) return resource(name, args);
        if (args[0] instanceof File file) {
            String path = file.getPath();
            Path parsed = Path.of(path);
            if (name.equals("getAbsoluteFile") || name.equals("getCanonicalFile")) {
                throw Bridge.refuse(owner + "#" + name + desc);
            }
            return Boundary.model("java/io/File", name, desc, new String[] { parsed.toString() });
        }
        if (owner.equals("java/nio/file/Files")) {
            Path path = (Path) args[0];
            String text = pathText(path);
            String payload = null;
            int options = 0;
            for (int i = 1; i < args.length; i++) {
                Object arg = args[i];
                if (arg instanceof CharSequence s) payload = s.toString();
                else if (arg instanceof byte[] bytes) payload = Base64.getEncoder().encodeToString(bytes);
                else if (arg == StandardCharsets.UTF_8) continue;
                else if (arg instanceof Object[] arr) {
                    for (Object entry : arr) {
                        if (entry instanceof StandardOpenOption option) options |= 1 << option.ordinal();
                        else throw Bridge.refuse(owner + "#" + name + desc + " (unsupported file option)");
                    }
                } else throw Bridge.refuse(owner + "#" + name + desc + " (unsupported file operand)");
            }
            Object result = Boundary.model(owner, name, desc, new String[] { text, payload, Integer.toString(options) });
            if (name.equals("readAllBytes")) {
                return result == null ? new byte[0] : Base64.getDecoder().decode((String) result);
            }
            return result instanceof String && desc.endsWith(")Ljava/nio/file/Path;") ? path : result;
        }
        if (args[0] instanceof Path path) {
            Object result = Boundary.model("java/nio/file/Path", name, desc, new String[] { pathText(path) });
            return result == null ? null : Path.of((String) result);
        }
        throw Bridge.refuse(owner + "#" + name + desc);
    }

    private static String pathText(Path path) {
        if (path == null) return null;
        if (path.getClass() != DEFAULT_PATH) throw Bridge.refuse("non-default filesystem Path");
        return path.toString();
    }

    private static Object system(String owner, String name, String desc, Object[] args) {
        SystemValues system = SYSTEM.get();
        if (name.equals("getProperties")) return properties(system, owner, name, desc);
        if (name.equals("getenv") && args.length == 0) {
            if (system.environment == null) {
                Map<String, String> env = new HashMap<>();
                String[] entries = (String[]) Boundary.model(owner, name, desc, new String[0]);
                for (int i = 0; i < entries.length; i += 2) env.put(entries[i], entries[i + 1]);
                system.environment = Collections.unmodifiableMap(env);
            }
            return system.environment;
        }
        if (system.properties != null && (name.equals("getProperty") || name.equals("getBoolean"))) {
            String key = (String) args[0];
            if (key == null) return name.equals("getBoolean") ? Boolean.FALSE : null;
            String value = system.properties.getProperty(key);
            if (name.equals("getBoolean")) return "true".equalsIgnoreCase(value);
            return value == null && args.length > 1 ? args[1] : value;
        }
        return Boundary.model(owner, name, desc, java.util.Arrays.copyOf(args, args.length, String[].class));
    }

    private static Properties properties(SystemValues system, String owner, String name, String desc) {
        if (system.properties == null) {
            String[] entries = (String[]) Boundary.model(owner, name, desc, new String[0]);
            Properties properties = new Properties();
            for (int i = 0; i < entries.length; i += 2) properties.setProperty(entries[i], entries[i + 1]);
            system.properties = properties;
        }
        return system.properties;
    }

    private static Object resource(String name, Object[] args) throws java.net.MalformedURLException {
        String path = (String) args[args.length - 1];
        if (name.equals("getResourceAsStream") || name.equals("getSystemResourceAsStream")) {
            byte[] bytes = (byte[]) Boundary.model("java/lang/ClassLoader", "getSystemResourceAsStream",
                    "(Ljava/lang/String;)Ljava/io/InputStream;", new String[] {path});
            return bytes == null ? null : new ResourceStream(bytes);
        }
        String marker = (String) Boundary.model("java/lang/ClassLoader", "getSystemResource",
                "(Ljava/lang/String;)Ljava/net/URL;", new String[] {path});
        URL url = marker == null ? null : URL.of(URI.create("decaf-resource:/"), new ResourceUrl(marker));
        List<URL> urls = url == null ? List.of() : List.of(url);
        return switch (name) {
            case "getResources", "getSystemResources" -> Collections.enumeration(urls);
            case "resources" -> {
                Boundary.count("java/lang/ClassLoader", name, "(Ljava/lang/String;)Ljava/util/stream/Stream;");
                yield null;
            }
            default -> url;
        };
    }

    private static final class ResourceUrl extends URLStreamHandler {
        private final String marker;

        ResourceUrl(String marker) { this.marker = marker; }

        @Override protected URLConnection openConnection(URL url) {
            throw Bridge.refuse("java/net/URL#openConnection()Ljava/net/URLConnection;");
        }
        @Override protected String toExternalForm(URL url) { return marker; }
        @Override protected synchronized java.net.InetAddress getHostAddress(URL url) { return null; }
    }

    private static final class ResourceStream extends ByteArrayInputStream {
        ResourceStream(byte[] bytes) { super(bytes); }
        @Override public void close() { pos = count; }
    }

    static boolean isLocalModel(Object receiver) {
        return receiver instanceof InlineExecutor || receiver instanceof InlineExecutor.Factory ||
                receiver instanceof OfflineHttpClient || receiver instanceof OfflineHttpClient.Builder;
    }
}

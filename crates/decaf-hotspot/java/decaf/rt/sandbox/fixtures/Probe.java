package sandboxprobe;

import java.io.File;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.net.InetAddress;
import java.net.URI;
import java.net.URL;
import java.net.URLConnection;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.SecureRandom;
import java.time.Instant;
import java.util.Random;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.function.IntConsumer;

public final class Probe {
    public static String nullConstant() {
        return echo(null) == null ? "null" : "value";
    }

    private static String echo(String text) { return text; }

    public static String url() throws Exception {
        return URI.create("http://127.0.0.1:9/").toURL().openConnection() == null ? "null" : "connected";
    }

    public static String http() throws Exception {
        HttpClient client = HttpClient.newBuilder().version(HttpClient.Version.HTTP_1_1).build();
        if (client.version() != HttpClient.Version.HTTP_1_1) return "version differs";
        var request = HttpRequest.newBuilder(URI.create("http://127.0.0.1:9/")).build();
        return client.send(request, HttpResponse.BodyHandlers.discarding()) == null ? "null" : "sent";
    }

    public static String dns() throws Exception {
        return InetAddress.getByName("localhost") == null ? "null" : "resolved";
    }

    public static String socket() throws Exception {
        return new java.net.Socket().isConnected() ? "connected" : "created";
    }

    public static String customConnection() throws Exception {
        // The class inherits a boundary method from a JDK owner. No endpoint is contacted.
        LocalConnection connection = new LocalConnection(URI.create("http://127.0.0.1:9/").toURL());
        return connection.getInputStream() == null ? "null" : "opened";
    }

    private static final class LocalConnection extends URLConnection {
        LocalConnection(URL url) { super(url); }
        @Override public void connect() { throw new AssertionError("unexpected connection"); }
    }

    public static String fileWrite() throws Exception {
        Path path = Path.of("config/decaf-hotspot-sandbox-probe.txt");
        Files.writeString(path, "value");
        return Files.readString(path);
    }

    public static String fileRead() throws Exception {
        File file = new File("config/decaf-hotspot-sandbox-probe.txt");
        Path path = file.toPath();
        if (!file.exists() || !Files.isRegularFile(path)) return "missing";
        return file.length() + "|" + path.toRealPath() + "|" + Files.readAllBytes(path).length;
    }

    public static String outsideRead() throws Exception {
        return Files.readString(Path.of("/decaf-hotspot-absent-probe")) == null ? "null" : "read";
    }

    public static String resource() throws Exception {
        var stream = Probe.class.getResourceAsStream("/sandbox-probe.txt");
        return stream.read() == 0x41 && Probe.class.getResourceAsStream("/java/lang/Object.class") == null
                ? "seeded" : "real classpath";
    }

    public static String exec() throws Exception {
        Runtime.getRuntime().exec(new String[] { "decaf-sandbox-no-such-program" });
        return "continued";
    }

    public static String process() throws Exception {
        new ProcessBuilder("decaf-sandbox-no-such-program").start();
        return "continued";
    }

    public static String exit() {
        System.exit(83);
        return "continued";
    }

    public static String halt() {
        Runtime.getRuntime().halt(84);
        return "continued";
    }

    public static String environment() {
        return System.getenv("DECAF_H6_TEST") + "|" + System.getenv().get("DECAF_H6_TEST")
                + "|" + System.getProperty("decaf.h6.test", "fallback") + "|"
                + System.getProperty("decaf.h6.absent", "fallback");
    }

    public static String properties() {
        System.getProperties().setProperty("decaf.h6.test", "changed");
        return System.getProperty("decaf.h6.test");
    }

    public static String threads() {
        Thread t = new Thread(() -> { throw new AssertionError("started"); }, "sandbox-probe");
        t.start();
        return "continued";
    }

    public static String executor() throws Exception {
        var pool = Executors.newSingleThreadScheduledExecutor();
        var later = pool.schedule(() -> "inline", 1, TimeUnit.DAYS);
        pool.shutdown();
        return later.get();
    }

    public static String poolAndLatch() throws Exception {
        var latch = new java.util.concurrent.CountDownLatch(1);
        boolean blocked = latch.await(1, TimeUnit.DAYS);
        var pool = new java.util.concurrent.ThreadPoolExecutor(
                1, 1, 1, TimeUnit.SECONDS, new java.util.concurrent.LinkedBlockingQueue<>());
        pool.allowCoreThreadTimeOut(true);
        java.util.concurrent.ExecutorService executor = pool;
        executor.execute(() -> latch.countDown());
        return blocked + "|" + latch.await(1, TimeUnit.DAYS) + "|" + pool.allowsCoreThreadTimeOut();
    }

    public static String async() {
        return CompletableFuture.runAsync(() -> { throw new AssertionError("ran asynchronously"); }) == null
                ? "null" : "scheduled";
    }

    public static String timer() {
        java.util.Timer timer = new java.util.Timer();
        return timer == null ? "null" : "continued";
    }

    public static String sleep() throws Exception {
        Thread.sleep(60_000L);
        return "continued";
    }

    public static String time() {
        long before = System.nanoTime();
        long millis = System.currentTimeMillis();
        long after = System.nanoTime();
        return millis + "|" + (after >= before) + "|" + (Instant.now() == null);
    }

    public static String random() throws Exception {
        return new Random(42L).nextInt() + "|" + (SecureRandom.getInstanceStrong() == null);
    }

    public static String reflectiveExec() throws Exception {
        Runtime.class.getMethod("exec", String[].class)
                .invoke(Runtime.getRuntime(), (Object) new String[] {"decaf-sandbox-no-such-program"});
        return "continued";
    }

    public static String handles() throws Exception {
        MethodHandles.lookup().findVirtual(Runtime.class, "exec",
                MethodType.methodType(Process.class, String[].class));
        return "continued";
    }

    public static String methodRef() {
        IntConsumer exit = System::exit;
        exit.accept(85);
        return "continued";
    }

    public static String lambda() {
        Runnable exit = () -> System.exit(86);
        exit.run();
        return "continued";
    }

    public static String localLookup() throws Exception {
        return MethodHandles.privateLookupIn(Probe.class, MethodHandles.lookup()).lookupClass() == Probe.class
                ? "local" : "unexpected";
    }

    public static String bridgeLookup() throws Exception {
        Class<?> bridge = Class.forName("decaf.rt.Bridge");
        MethodHandles.privateLookupIn(bridge, MethodHandles.lookup());
        return "continued";
    }

    public static String bridgeReflection() throws Exception {
        Class.forName("decaf.rt.Bridge").getDeclaredFields()[0].setAccessible(true);
        return "continued";
    }

    public static String shimReflection() throws Exception {
        Class.forName("sandboxprobe.TrustedShim").getMethod("access").invoke(null);
        return "continued";
    }

    public static String unsafe() throws Exception {
        Class<?> type = Class.forName("sun.misc.Unsafe");
        type.getDeclaredField("theUnsafe").setAccessible(true);
        return "continued";
    }

    public static String define() throws Exception {
        MethodHandles.lookup().defineClass(new byte[0]);
        return "continued";
    }

    public static String instrumentation() {
        var type = java.lang.instrument.Instrumentation.class;
        var instance = (java.lang.instrument.Instrumentation) java.lang.reflect.Proxy.newProxyInstance(
                Probe.class.getClassLoader(), new Class<?>[] {type},
                (proxy, method, args) -> { throw new AssertionError("instrumentation invoked"); });
        return instance.isModifiableClass(Probe.class) ? "modifiable" : "continued";
    }

    public static String console() {
        System.out.println("virtual console");
        return "continued";
    }

    public static String bytes() throws Exception {
        Path path = Path.of("config/decaf-hotspot-bytes-probe.txt");
        Files.write(path, new byte[] {0, -1, 1}, java.nio.file.StandardOpenOption.CREATE,
                java.nio.file.StandardOpenOption.TRUNCATE_EXISTING);
        byte[] bytes = Files.readAllBytes(path);
        return bytes.length + "|" + bytes[1];
    }

    public static String nativeLoad() {
        System.loadLibrary("decaf_hotspot_nonexistent_sandbox_probe");
        return "continued";
    }

    public static int hot(int seed) {
        if (seed == -1) System.exit(87);
        return Integer.rotateLeft(seed ^ 12345, 5) + 33;
    }
}

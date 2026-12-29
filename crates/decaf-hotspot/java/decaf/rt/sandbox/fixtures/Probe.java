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
import java.nio.file.attribute.FileTime;
import java.security.SecureRandom;
import java.time.Clock;
import java.time.Instant;
import java.time.LocalDate;
import java.time.LocalDateTime;
import java.time.LocalTime;
import java.time.OffsetDateTime;
import java.time.ZoneId;
import java.time.ZoneOffset;
import java.time.ZonedDateTime;
import java.util.Random;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.function.IntConsumer;

public final class Probe {
    public interface LocalService {
        String name();
    }

    public static final class LocalProvider implements LocalService {
        @Override public String name() { return "pack provider"; }
    }

    public static String localService() {
        for (LocalService service : java.util.ServiceLoader.load(LocalService.class)) {
            return service.name();
        }
        return "missing";
    }

    public static String nullConstant() {
        return echo(null) == null ? "null" : "value";
    }

    private static String echo(String text) { return text; }

    public static String url() throws Exception {
        // Not http, whose connection is the JDK's own in a process without a network (Offline).
        return URI.create("ftp://127.0.0.1:9/").toURL().openConnection() == null ? "null" : "connected";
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

    public static String readProperty() {
        return System.getProperty("decaf.h6.test");
    }

    public static String threads() {
        Thread t = new Thread(() -> { throw new AssertionError("started"); }, "sandbox-probe");
        t.start();
        return "continued";
    }

    public static String executor() throws Exception {
        var pool = Executors.newSingleThreadScheduledExecutor();
        var later = pool.schedule(() -> "inline", 0, TimeUnit.DAYS);
        pool.shutdown();
        return later.get();
    }

    public static String poolAndLatch() throws Exception {
        var latch = new java.util.concurrent.CountDownLatch(1);
        boolean blocked = latch.await(1, TimeUnit.MILLISECONDS);
        var pool = new java.util.concurrent.ThreadPoolExecutor(
                1, 1, 1, TimeUnit.SECONDS, new java.util.concurrent.LinkedBlockingQueue<>());
        pool.allowCoreThreadTimeOut(true);
        java.util.concurrent.ExecutorService executor = pool;
        executor.execute(() -> latch.countDown());
        return blocked + "|" + latch.await(1, TimeUnit.MILLISECONDS) + "|" + pool.allowsCoreThreadTimeOut();
    }

    public static String async() {
        return CompletableFuture.runAsync(() -> { throw new AssertionError("ran asynchronously"); }) == null
                ? "null" : "scheduled";
    }

    private static int runs;

    private static void discardRun(Runnable task, java.util.concurrent.Executor executor) {
        CompletableFuture.runAsync(task, executor);
    }

    // Counted continuation only. Real Java calls this thread factory
    // synchronously and its AssertionError escapes from runAsync.
    public static String discardedRun() {
        runs = 0;
        var pool = Executors.newSingleThreadExecutor(command -> {
            runs += 100;
            throw new AssertionError("factory called");
        });
        discardRun(() -> runs++, pool);
        CompletableFuture.runAsync(() -> runs++, Executors.newFixedThreadPool(1));
        Runnable after = () -> runs += 10;
        after.run();
        return runs == 10 ? "discarded" : "unexpected";
    }

    private static volatile boolean ran;
    private static int order;
    private static java.util.concurrent.ExecutorService marked;

    public static String awaitAfterDrop() throws InterruptedException {
        ran = false;
        var pool = Executors.newSingleThreadExecutor();
        marked = pool;
        discardRun(() -> ran = true, pool);
        pool.shutdown();
        return "await=" + pool.awaitTermination(1, TimeUnit.SECONDS) + " ran=" + ran;
    }

    public static String submitAfterDrop() throws Exception {
        order = 0;
        var pool = Executors.newSingleThreadExecutor();
        discardRun(() -> order++, pool);
        return "seen=" + pool.submit(() -> order).get();
    }

    public static String observeDrop() throws Exception {
        // Catch each refusal and reuse the same pool after a refused shutdown.
        int refused = 0;
        Runnable task = () -> { throw new AssertionError("executed"); };
        var tasks = java.util.List.<java.util.concurrent.Callable<Integer>>of(() -> 1);
        try { marked.awaitTermination(1, TimeUnit.SECONDS); } catch (Error e) { refused++; }
        try { marked.isShutdown(); } catch (Error e) { refused++; }
        try { marked.isTerminated(); } catch (Error e) { refused++; }
        try { marked.shutdownNow(); } catch (Error e) { refused++; }
        try { marked.execute(task); } catch (Error e) { refused++; }
        try { marked.submit(task); } catch (Error e) { refused++; }
        try { marked.submit(task, 1); } catch (Error e) { refused++; }
        try { marked.invokeAll(tasks); } catch (Error e) { refused++; }
        try { marked.invokeAll(tasks, 1, TimeUnit.SECONDS); } catch (Error e) { refused++; }
        try { marked.invokeAny(tasks); } catch (Error e) { refused++; }
        try { marked.invokeAny(tasks, 1, TimeUnit.SECONDS); } catch (Error e) { refused++; }
        try { marked.close(); } catch (Error e) { refused++; }
        try { marked.toString(); } catch (Error e) { refused++; }
        var other = Executors.newSingleThreadExecutor();
        int value = other.submit(() -> 7).get();
        other.shutdown();
        return refused + "|" + value + "|" + other.isTerminated();
    }

    public static String viewAfterDrop() {
        var pool = Executors.newFixedThreadPool(1);
        discardRun(() -> runs++, pool);
        return "terminated=" + ((java.util.concurrent.ThreadPoolExecutor) pool).isTerminated();
    }

    public static String cachedTimeout() {
        var pool = (java.util.concurrent.ThreadPoolExecutor) Executors.newCachedThreadPool();
        pool.allowCoreThreadTimeOut(true);
        return "" + pool.allowsCoreThreadTimeOut();
    }

    public static String poolString() { return Executors.newSingleThreadExecutor().toString(); }
    public static String poolValue() { return String.valueOf(Executors.newSingleThreadExecutor()); }
    public static String poolClass() { return Executors.newSingleThreadScheduledExecutor().getClass().getName(); }
    public static String poolIdentity() { return java.util.Objects.toIdentityString(Executors.newCachedThreadPool()); }
    public static String reflectedPoolClass() throws Exception {
        return ((Class<?>) Object.class.getMethod("getClass").invoke(Executors.newSingleThreadExecutor())).getName();
    }

    public static String delayedRun() {
        var pool = Executors.newSingleThreadScheduledExecutor();
        int before = runs;
        try {
            pool.schedule(() -> { runs++; }, 1, TimeUnit.DAYS);
            return "scheduled";
        } finally {
            if (runs != before) throw new AssertionError("ran early");
        }
    }

    public static String delayedCall() throws Exception {
        var pool = Executors.newScheduledThreadPool(1);
        return pool.schedule(() -> "early", 1, TimeUnit.DAYS).get();
    }

    public static String keptRun() {
        var future = CompletableFuture.runAsync(() -> runs++, Executors.newSingleThreadExecutor());
        return future == null ? "null" : "unexpected";
    }

    public static String customRun() {
        discardRun(() -> runs++, command -> { throw new AssertionError("executor called"); });
        return "unexpected";
    }

    public static String closedRun() {
        var pool = Executors.newSingleThreadExecutor();
        pool.shutdown();
        discardRun(() -> runs++, pool);
        return "unexpected";
    }

    public static String nullRun() {
        discardRun(null, Executors.newSingleThreadExecutor());
        return "unexpected";
    }

    public static String nullExecutorRun() {
        discardRun(() -> runs++, null);
        return "unexpected";
    }

    public static String scheduledRun() {
        discardRun(() -> runs++, Executors.newSingleThreadScheduledExecutor());
        return "unexpected";
    }

    public static String constructedRun() {
        var pool = new java.util.concurrent.ThreadPoolExecutor(
                1, 1, 1, TimeUnit.SECONDS, new java.util.concurrent.LinkedBlockingQueue<>());
        discardRun(() -> runs++, pool);
        return "unexpected";
    }

    // Set by the trusted PolicyProbe. A cast in mod code would refuse the
    // placeholder before it reached the site under test.
    public static Runnable unknownTask;
    public static java.util.concurrent.Executor unknownExecutor;

    public static String unknownTaskRun() {
        discardRun(unknownTask, Executors.newSingleThreadExecutor());
        return "unexpected";
    }

    public static String unknownExecutorRun() {
        discardRun(() -> runs++, unknownExecutor);
        return "unexpected";
    }

    public static String otherRun() {
        CompletableFuture.runAsync(() -> runs++);
        return "unexpected";
    }

    public static String timer() {
        java.util.Timer timer = new java.util.Timer();
        return timer == null ? "null" : "continued";
    }

    public static String sleep() throws Exception {
        Thread.sleep(1L);
        return "continued";
    }

    public static String directMillis() throws Throwable {
        return "" + System.currentTimeMillis();
    }

    public static String reflectMillis() throws Throwable {
        return "" + System.class.getMethod("currentTimeMillis").invoke(null);
    }

    public static String handleMillis() throws Throwable {
        return "" + (long) MethodHandles.lookup().findStatic(System.class, "currentTimeMillis", MethodType.methodType(long.class)).invokeExact();
    }

    public static String referenceMillis() throws Throwable {
        return "" + ((java.util.function.LongSupplier) System::currentTimeMillis).getAsLong();
    }

    public static String directNanos() throws Throwable {
        return "" + System.nanoTime();
    }

    public static String reflectNanos() throws Throwable {
        return "" + System.class.getMethod("nanoTime").invoke(null);
    }

    public static String handleNanos() throws Throwable {
        return "" + (long) MethodHandles.lookup().findStatic(System.class, "nanoTime", MethodType.methodType(long.class)).invokeExact();
    }

    public static String referenceNanos() throws Throwable {
        return "" + ((java.util.function.LongSupplier) System::nanoTime).getAsLong();
    }

    // Keep a real direct call and a typed method reference at every site.
    // Both dynamic routes reuse their lookup sites across changing members.
    private static void sample(Class<?> type, String name, Object direct,
            java.util.function.Supplier<?> reference, Object expected) throws Throwable {
        var reflected = type.getMethod(name).invoke(null);
        var handle = MethodHandles.lookup().findStatic(type, name, MethodType.methodType(type));
        for (Object value : new Object[] {direct, reference.get(), reflected, handle.invoke()}) {
            checkTime(value, expected);
        }
    }

    private static <A> void sample(Class<?> type, Class<A> argType, A arg, Object direct,
            java.util.function.Function<A, ?> reference) throws Throwable {
        var reflected = type.getMethod("now", argType).invoke(null, arg);
        var handle = MethodHandles.lookup().findStatic(type, "now", MethodType.methodType(type, argType));
        for (Object value : new Object[] {direct, reference.apply(arg), reflected, handle.invoke(arg)}) {
            checkTime(value, arg);
        }
    }

    private static long startMillis;

    private static void checkTime(Object value, Object expected) {
        if (value instanceof ZoneId || value instanceof java.util.TimeZone) {
            if (!value.equals(expected)) throw new AssertionError(value + " != " + expected);
            return;
        }
        if (value instanceof Clock clock) {
            if (!clock.getZone().equals(expected)) throw new AssertionError(clock);
            value = clock.instant();
        }
        boolean fixed = expected instanceof Clock;
        ZoneId zone = fixed ? ((Clock) expected).getZone() : (ZoneId) expected;
        Instant start = fixed ? ((Clock) expected).instant() : Instant.ofEpochMilli(startMillis);
        Instant end = fixed ? start : Instant.ofEpochMilli(System.currentTimeMillis()).plusNanos(999999);
        ZonedDateTime lo = start.atZone(zone);
        ZonedDateTime hi = end.atZone(zone);
        boolean ok = switch (value) {
            case Instant t -> !t.isBefore(start) && !t.isAfter(end);
            case ZonedDateTime t -> t.getZone().equals(zone) && !t.isBefore(lo) && !t.isAfter(hi);
            case OffsetDateTime t -> t.getOffset().equals(zone.getRules().getOffset(t.toInstant()))
                    && !t.toInstant().isBefore(start) && !t.toInstant().isAfter(end);
            case LocalDateTime t -> !t.isBefore(lo.toLocalDateTime()) && !t.isAfter(hi.toLocalDateTime());
            case LocalDate t -> t.equals(lo.toLocalDate()) || t.equals(hi.toLocalDate());
            case LocalTime t -> lo.toLocalDate().equals(hi.toLocalDate())
                    ? !t.isBefore(lo.toLocalTime()) && !t.isAfter(hi.toLocalTime())
                    : !t.isBefore(lo.toLocalTime()) || !t.isAfter(hi.toLocalTime());
            default -> false;
        };
        if (!ok) throw new AssertionError(value + " outside " + lo + " to " + hi);
    }

    public static String javaTime() throws Throwable {
        // A missing-file sentinel, including a timestamp just before the epoch.
        FileTime missing = FileTime.fromMillis(0L);
        FileTime beforeEpoch = FileTime.from(-1, TimeUnit.MICROSECONDS);
        if (!missing.equals(FileTime.from(Instant.EPOCH)) || beforeEpoch.compareTo(missing) >= 0
                || beforeEpoch.to(TimeUnit.NANOSECONDS) != -1000
                || beforeEpoch.toInstant().getNano() != 999999000
                || FileTime.fromMillis(Long.MAX_VALUE).toMillis() != Long.MAX_VALUE) {
            throw new AssertionError("FileTime conversion");
        }
        startMillis = System.currentTimeMillis();
        var tz = java.util.TimeZone.getDefault();
        ZoneId local = tz.toZoneId();
        sample(java.util.TimeZone.class, "getDefault", tz, java.util.TimeZone::getDefault, tz);
        sample(ZoneId.class, "systemDefault", ZoneId.systemDefault(), ZoneId::systemDefault, local);
        sample(Clock.class, "systemUTC", Clock.systemUTC(), Clock::systemUTC, ZoneOffset.UTC);
        sample(Clock.class, "systemDefaultZone", Clock.systemDefaultZone(), Clock::systemDefaultZone, local);
        sample(Instant.class, "now", Instant.now(), Instant::now, ZoneOffset.UTC);
        ZoneId zone = ZoneOffset.ofHoursMinutes(-3, -30);
        Clock fixed = Clock.fixed(Instant.ofEpochSecond(946684799, 123456789), ZoneOffset.ofHoursMinutes(5, 45));
        sample(LocalDateTime.class, "now", LocalDateTime.now(), LocalDateTime::now, local);
        sample(LocalDateTime.class, ZoneId.class, zone, LocalDateTime.now(zone), LocalDateTime::now);
        sample(LocalDateTime.class, Clock.class, fixed, LocalDateTime.now(fixed), LocalDateTime::now);
        sample(LocalDate.class, "now", LocalDate.now(), LocalDate::now, local);
        sample(LocalDate.class, ZoneId.class, zone, LocalDate.now(zone), LocalDate::now);
        sample(LocalDate.class, Clock.class, fixed, LocalDate.now(fixed), LocalDate::now);
        sample(LocalTime.class, "now", LocalTime.now(), LocalTime::now, local);
        sample(LocalTime.class, ZoneId.class, zone, LocalTime.now(zone), LocalTime::now);
        sample(LocalTime.class, Clock.class, fixed, LocalTime.now(fixed), LocalTime::now);
        sample(ZonedDateTime.class, "now", ZonedDateTime.now(), ZonedDateTime::now, local);
        sample(ZonedDateTime.class, ZoneId.class, zone, ZonedDateTime.now(zone), ZonedDateTime::now);
        sample(ZonedDateTime.class, Clock.class, fixed, ZonedDateTime.now(fixed), ZonedDateTime::now);
        sample(OffsetDateTime.class, "now", OffsetDateTime.now(), OffsetDateTime::now, local);
        sample(OffsetDateTime.class, ZoneId.class, zone, OffsetDateTime.now(zone), OffsetDateTime::now);
        sample(OffsetDateTime.class, Clock.class, fixed, OffsetDateTime.now(fixed), OffsetDateTime::now);
        return "ok";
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

    @SuppressWarnings("deprecation")
    public static String publicObjectMethods() throws Exception {
        var first = Object.class.getDeclaredMethod("equals", Object.class);
        var other = Object.class.getDeclaredMethod("equals", Object.class);
        if (first.isAccessible() || other.isAccessible()) throw new AssertionError();
        for (var method : Object.class.getMethods()) {
            method.setAccessible(true);
            if (!method.isAccessible()) throw new AssertionError();
        }
        first.setAccessible(true);
        if (!first.isAccessible() || other.isAccessible()) throw new AssertionError();
        first.setAccessible(false);
        return first.isAccessible() ? "unexpected" : "ok";
    }

    public static String protectedObjectMethod() throws Exception {
        Object.class.getDeclaredMethod("clone").setAccessible(true);
        return "unexpected";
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

    /**
     * realpack-r10 (F1): a capability probe that catches the lookup's failure. Real Java hands
     * back the handle, so a caught `NoSuchMethodException` would be a wrong answer.
     */
    public static String handlesCaught() {
        try {
            MethodHandles.lookup().findStatic(java.nio.file.Files.class, "getLastModifiedTime",
                    MethodType.methodType(java.nio.file.attribute.FileTime.class, java.nio.file.Path.class,
                            java.nio.file.LinkOption[].class));
            return "handle";
        } catch (ReflectiveOperationException e) {
            return "fallback " + e;
        }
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

    public interface Convert { String convert(String value); }

    private static int conversions;
    private static String convert(String value) { conversions++; return value + "!"; }

    private static java.lang.invoke.CallSite link(MethodType factory, java.lang.invoke.MethodHandle target)
            throws Throwable {
        var sam = MethodType.methodType(String.class, String.class);
        return java.lang.invoke.LambdaMetafactory.metafactory(MethodHandles.lookup(), "convert",
                factory, sam, target, sam);
    }

    public static String localConverter() throws Throwable {
        var sam = MethodType.methodType(String.class, String.class);
        var implementation = MethodHandles.lookup().findStatic(Probe.class, "convert", sam);
        var direct = link(MethodType.methodType(Convert.class), implementation);
        var factory = link(MethodType.methodType(Convert.class, java.lang.invoke.MethodHandle.class),
                MethodHandles.invoker(sam));
        Convert a = (Convert) direct.dynamicInvoker().invokeExact();
        Convert b = (Convert) factory.dynamicInvoker().invokeExact(implementation);
        if (conversions != 0) throw new AssertionError("eager converter");
        return a.convert("a") + b.convert("b") + conversions;
    }

    public static String nonLocalConverter() throws Throwable {
        link(MethodType.methodType(Convert.class),
                MethodHandles.lookup().findVirtual(String.class, "trim", MethodType.methodType(String.class)));
        return "unreachable";
    }

    public static String adaptedConverter() throws Throwable {
        link(MethodType.methodType(Convert.class), MethodHandles.identity(String.class));
        return "unreachable";
    }

    public static class Listener {
        final java.util.ArrayList<String> heard = new java.util.ArrayList<>();
        void hear(Object event) { heard.add("base " + event); }
        void tick() { heard.add("tick"); }
    }

    public static final class Louder extends Listener {
        @Override void hear(Object event) { heard.add("louder " + event); }
    }

    private static java.lang.invoke.CallSite jdkLink(String method, MethodType factory, MethodType sam,
            java.lang.invoke.MethodHandle target) throws Throwable {
        return java.lang.invoke.LambdaMetafactory.metafactory(MethodHandles.lookup(), method,
                factory, sam, target, sam);
    }

    /** An event bus's shape: a mod's own listener method behind the JDK's interface. */
    public static String jdkConverters() throws Throwable {
        var event = MethodType.methodType(void.class, Object.class);
        var none = MethodType.methodType(void.class);
        var lookup = MethodHandles.lookup();
        var hear = jdkLink("accept", MethodType.methodType(java.util.function.Consumer.class, Listener.class),
                event, lookup.findVirtual(Listener.class, "hear", event)).getTarget();
        var tick = jdkLink("run", MethodType.methodType(Runnable.class, Listener.class),
                none, lookup.findVirtual(Listener.class, "tick", none)).getTarget();
        var plain = new Listener();
        var louder = new Louder();
        for (Listener listener : new Listener[] {plain, louder}) {
            @SuppressWarnings("unchecked")
            var consumer = (java.util.function.Consumer<Object>) hear.invoke(listener);
            consumer.accept("event");
            ((Runnable) tick.invoke(listener)).run();
        }
        return plain.heard + " " + louder.heard;
    }

    public static String jdkConverterOfJdk() throws Throwable {
        var event = MethodType.methodType(void.class, Object.class);
        jdkLink("accept", MethodType.methodType(java.util.function.Consumer.class, java.io.PrintStream.class),
                event, MethodHandles.lookup().findVirtual(java.io.PrintStream.class, "println", event));
        return "unreachable";
    }

    public static String otherJdkConverter() throws Throwable {
        var none = MethodType.methodType(void.class);
        jdkLink("close", MethodType.methodType(AutoCloseable.class, Listener.class), none,
                MethodHandles.lookup().findVirtual(Listener.class, "tick", none));
        return "unreachable";
    }

    public static String ownLookups() throws Exception {
        return (MethodHandles.lookup().lookupClass() == Probe.class) + " "
                + (MethodHandles.lookup().in(Louder.class).lookupClass() == Louder.class) + " "
                + (MethodHandles.publicLookup().lookupClass() == Object.class);
    }

    public static String foreignLookup() throws Exception {
        return "" + MethodHandles.lookup().in(String.class).lookupClass();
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

    public static String recursiveTaskHelper() {
        return "" + new Task().helper();
    }

    private static final class Task extends java.util.concurrent.RecursiveTask<Integer> {
        int helper() { return 7; }
        @Override protected Integer compute() { return helper(); }
    }

    private static final class TaggedFile extends File {
        TaggedFile() { super("config/test.txt"); }
        String tag() { return "t"; }
    }

    public static String fileSubclassOwn() { return new TaggedFile().tag(); }

    private static final class MemoryConnection extends URLConnection {
        MemoryConnection(URL url) { super(url); }
        @Override public void connect() {}
        @Override public java.io.InputStream getInputStream() {
            return new java.io.ByteArrayInputStream(new byte[] {9});
        }
    }

    public static String connectionOverride() throws Exception {
        URLConnection c = new MemoryConnection(URI.create("http://localhost/").toURL());
        return "" + c.getInputStream().read();
    }

    private static class LocalExecutor implements java.util.concurrent.Executor {
        int runs;
        @Override public void execute(Runnable r) { runs++; r.run(); }
    }

    private static final class LocalChild extends LocalExecutor {
        @Override public void execute(Runnable r) { super.execute(r); }
    }

    public static String executorSuper() {
        var executor = new LocalChild();
        executor.execute(() -> {});
        return "" + executor.runs;
    }

    private static final class Factory implements java.util.concurrent.ThreadFactory {
        int n;
        @Override public Thread newThread(Runnable task) { return new Thread(task, label()); }
        String label() { return "worker" + n++; }
    }

    public static String factoryOwn() { return new Factory().newThread(() -> {}).getName(); }

    public static String virtualExecutorOverride() {
        var local = new LocalChild();
        java.util.concurrent.Executor executor = local;
        executor.execute(() -> {});
        return "" + local.runs;
    }

    private static final class DirectPool extends java.util.concurrent.ThreadPoolExecutor {
        DirectPool() { super(1, 1, 1, TimeUnit.SECONDS, new java.util.concurrent.LinkedBlockingQueue<>()); }
        int answer() { return 42; }
    }

    public static String poolSubclassOwn() { return "" + new DirectPool().answer(); }

    private static final class WeightedRandom extends Random {
        int weights() { return 3; }
    }

    public static String randomSubclassOwn() { return "" + new WeightedRandom().weights(); }

    public static String threadJoin() throws Exception {
        Thread t = new Thread(() -> {});
        t.start();
        t.join();
        return "joined";
    }

    public static String yieldSpin() {
        Thread.yield();
        Thread.onSpinWait();
        return "ok";
    }

    public static String notifyAllLocal() {
        Object o = new Object();
        synchronized (o) { o.notifyAll(); }
        return "ok";
    }

    public static String propertySetter() {
        System.setProperty("decaf.h6.absent", "changed");
        return "" + System.getProperty("decaf.h6.absent");
    }

    public static String getInteger() { return "" + Integer.getInteger("decaf.h6.int", 5); }
    public static String getBoolean() { return "" + Boolean.getBoolean("decaf.h6.boolean"); }
    public static String ambientProperties() {
        return System.getProperty("user.dir") + "|" + System.getProperty("os.name") + "|" + System.lineSeparator().length();
    }

    public static String mathRandom() { return "" + Math.random(); }
    /** The number only picks one of the method's own values. */
    public static String randomCompared() {
        double total = 2.0;
        double pick = Math.random() * total;
        double seen = 0.0;
        for (int i = 0; i < 3; i++) {
            seen += 1.0;
            if (seen >= pick) return "" + i;
        }
        return "none";
    }

    /** One use of the number is not a comparison. */
    public static String randomKept() {
        double total = 2.0;
        double pick = Math.random() * total;
        return total >= pick ? "" + pick : "none";
    }

    /** The comparison is of a number made from it. */
    public static String randomDerived() {
        double total = 2.0;
        double pick = Math.random();
        double half = total * pick;
        return total >= half ? "less" : "more";
    }
    public static String localDate() { return "" + (java.time.LocalDate.now() == null); }
    public static String commonPool() { return "" + (java.util.concurrent.ForkJoinPool.commonPool() == null); }

    public static String stackTraces() { return "" + Thread.getAllStackTraces().size(); }

    public static String fileSize() throws Exception {
        Path path = Path.of("config/h6-size.txt");
        Files.writeString(path, "abc");
        return "" + Files.size(path);
    }

    public static String threadName() {
        Thread t = new Thread(() -> {}, "a");
        t.setName("b");
        return t.getName();
    }

    public static String threadInterrupted() {
        Thread.currentThread().interrupt();
        return "" + Thread.interrupted();
    }

    public static String directDate() { return "" + new java.util.Date().getTime(); }
    public static String reflectDate() throws Exception {
        return "" + java.util.Date.class.getConstructor().newInstance().getTime();
    }
    public static String handleDate() throws Throwable {
        var ctor = MethodHandles.lookup().findConstructor(java.util.Date.class, MethodType.methodType(void.class));
        return "" + ((java.util.Date) ctor.invokeExact()).getTime();
    }
    public static String referenceDate() {
        return "" + ((java.util.function.Supplier<java.util.Date>) java.util.Date::new).get().getTime();
    }
    public static String locale() { return "" + (java.util.Locale.getDefault() == null); }
    public static String zone() { return "" + (java.util.TimeZone.getDefault() == null); }
    public static String calendar() { return "" + (java.util.Calendar.getInstance() == null); }

    public static String unseeded() {
        Random r = new Random();
        r.nextInt();
        r.setSeed(42L);
        return "" + r.nextInt();
    }

    public static String charset() { return java.nio.charset.Charset.defaultCharset().name(); }
    public static String uuid() { return "" + java.util.UUID.randomUUID().toString().length(); }

    public static String parallelStream() { return "" + (java.util.List.of(1, 2, 3).parallelStream() == null); }
    public static String parallelTerminal() {
        return "" + java.util.List.of(1, 2, 3).parallelStream().mapToInt(v -> v).sum();
    }

    public static String parallelFlag() { return "" + java.util.List.of(1).parallelStream().isParallel(); }

    public static String poolQueue() {
        var p = new java.util.concurrent.ThreadPoolExecutor(1, 1, 1, TimeUnit.SECONDS,
                new java.util.concurrent.LinkedBlockingQueue<>());
        return "" + (p.getQueue() == null);
    }

    public static String poolCast() {
        var p = (java.util.concurrent.ThreadPoolExecutor) Executors.newFixedThreadPool(2);
        return "" + p.getCorePoolSize();
    }

    public static String fileAbsolute() { return "" + (new File("config/x").getAbsoluteFile() == null); }

    public static String fileLines() throws Exception {
        var path = Path.of("config/h6-lines.txt");
        Files.writeString(path, "x\ny");
        return Files.readAllLines(path).toString();
    }

    public static String fileReader() throws Exception {
        var path = Path.of("config/h6-reader.txt");
        Files.writeString(path, "line");
        try (var reader = Files.newBufferedReader(path)) { return reader.readLine(); }
    }

    public static String fileWriter() throws Exception {
        var path = Path.of("config/h6-writer.txt");
        try (var writer = Files.newBufferedWriter(path)) { writer.write("z"); }
        return Files.readString(path);
    }

    public static String directoryList() throws Exception {
        var dir = Path.of("config/h6-list");
        Files.createDirectories(dir);
        Files.writeString(dir.resolve("a"), "entry");
        try (var paths = Files.list(dir)) { return "" + (paths == null); }
    }

    public static String reflectedProcess() throws Exception {
        return "" + (ProcessBuilder.class.getMethod("start").invoke(new ProcessBuilder()) == null);
    }

    public static String reflectionOnMod() throws Exception {
        var local = TaggedFile.class.getDeclaredMethod("tag");
        local.setAccessible(true);
        return (String) local.invoke(new TaggedFile());
    }

    public static String reflectFiles() throws Exception {
        var path = Path.of("config/h6-reflection.txt");
        Files.writeString(path, "reflected");
        return "" + Files.class.getMethod("readString", Path.class).invoke(null, path);
    }

    public static String reflectThread() throws Exception {
        Thread.class.getMethod("start").invoke(new Thread(() -> {
            throw new AssertionError("unexpected reflective thread start");
        }));
        return "continued";
    }

    public static String fileLatin() throws Exception {
        var path = Path.of("config/h6-latin.txt");
        Files.writeString(path, "q");
        return "" + Files.readString(path, java.nio.charset.StandardCharsets.ISO_8859_1);
    }

    public static String directFileReader() throws Exception {
        var path = Path.of("config/h6-direct-reader.txt");
        Files.writeString(path, "k");
        try (var reader = new java.io.FileReader(path.toString())) {
            return "" + (char) reader.read();
        }
    }

    public static String fileWriteLines() throws Exception {
        var path = Path.of("config/h6-write-lines.txt");
        Files.write(path, java.util.List.of("a", "b"));
        return Files.readString(path);
    }

    public static String fileExistsNoFollow() throws Exception {
        var path = Path.of("config/h6-nofollow.txt");
        Files.writeString(path, "q");
        return "" + Files.exists(path, java.nio.file.LinkOption.NOFOLLOW_LINKS);
    }

    public static String defaultBeansEvent() {
        return "" + (java.beans.EventHandler.create(Runnable.class, new Object(), "toString") == null);
    }

    public static String defaultXmlFactory() {
        return "" + (javax.xml.parsers.DocumentBuilderFactory.newInstance() == null);
    }

    public static String defaultImageWrite() throws Exception {
        var image = new java.awt.image.BufferedImage(1, 1, java.awt.image.BufferedImage.TYPE_INT_RGB);
        return "" + javax.imageio.ImageIO.write(image, "png", new File("scratch/h6-review-image.png"));
    }

    public static String defaultCleaner() {
        return "" + (java.lang.ref.Cleaner.create(task -> {
            throw new AssertionError("unexpected cleaner factory");
        }) == null);
    }

    public static String defaultParallelMap() {
        var m = new java.util.concurrent.ConcurrentHashMap<Integer, Integer>();
        m.put(1, 2);
        m.forEach(1, (key, value) -> { throw new AssertionError("unexpected parallel work"); });
        return "counted";
    }

    public static String defaultPreferences() {
        return "" + (java.util.prefs.Preferences.userRoot() == null);
    }

    public static String refuseBeansConstructor() throws Exception {
        new java.beans.Expression(new Object(), "toString", new Object[0]).getValue();
        return "continued";
    }

    public static String refuseFileHandler() throws Exception {
        new java.util.logging.FileHandler("scratch/h6-review-handler.log").close();
        return "continued";
    }

    public static String refuseFormatter() throws Exception {
        try (var f = new java.util.Formatter("scratch/h6-review-formatter.txt")) { f.format("x"); }
        return "continued";
    }

    public static String refuseRecording() throws Exception {
        try (var r = new jdk.jfr.Recording()) { r.dump(Path.of("scratch/h6-review-recording.jfr")); }
        return "continued";
    }

    public void caughtNativeStage() { try { nativeLoad(); } catch (Throwable ignored) {} }
    public void caughtHaltStage() { try { halt(); } catch (Throwable ignored) {} }
    public void caughtExecStage() throws Exception { try { exec(); } catch (Throwable ignored) {} }
    public void ordinaryStage() {}
    public void lineStage() {
        System.nanoTime();
        throw new IllegalStateException("line marker");
    }

    private enum Flag { FIRST, OTHER }

    private static int classify(Object value) {
        return switch (value) {
            case Flag.FIRST -> 1;
            case Flag ignored -> 2;
            default -> 0;
        };
    }

    @SuppressWarnings("removal")
    public static String pureRoundFour() throws Exception {
        var image = new java.awt.image.BufferedImage(2, 2, java.awt.image.BufferedImage.TYPE_INT_RGB);
        var raster = image.getRaster();
        var point = new java.awt.geom.Point2D.Double(3, 4);
        var buffer = java.nio.ByteBuffer.allocate(8).order(java.nio.ByteOrder.LITTLE_ENDIAN).asIntBuffer();
        buffer.put(42);
        var bytes = new java.io.ByteArrayOutputStream();
        java.io.DataOutput output = new java.io.DataOutputStream(bytes);
        output.writeInt(42);
        java.io.DataInput input = new java.io.DataInputStream(new java.io.ByteArrayInputStream(bytes.toByteArray()));
        int privileged = java.security.AccessController.doPrivileged((java.security.PrivilegedAction<Integer>) () -> 42);
        boolean parked = !new Thread().isAlive();
        boolean holds;
        synchronized (bytes) { holds = Thread.holdsLock(bytes); }
        var seeded = new java.util.SplittableRandom(42);
        new java.util.concurrent.ScheduledThreadPoolExecutor(1);
        return Boolean.toString(new java.awt.Color(1, 2, 3).getBlue() == 3 && raster.getDataBuffer().getSize() == 4
                && point.distance(0, 0) == 5 && buffer.get(0) == 42 && input.readInt() == 42 && privileged == 42
                && parked && holds && seeded.nextInt() == new java.util.SplittableRandom(42).nextInt()
                && new java.util.Date(42).getTime() == 42 && classify(Flag.FIRST) == 1 && classify(Flag.OTHER) == 2);
    }

    private static class ParkedScheduler extends java.util.concurrent.ScheduledThreadPoolExecutor {
        ParkedScheduler() { super(1); }
    }

    public static String parkedScheduler() {
        java.util.concurrent.ScheduledExecutorService pool = new ParkedScheduler();
        Runnable task = () -> { throw new AssertionError("must stay parked"); };
        return Boolean.toString(pool.schedule(task, 0, TimeUnit.SECONDS) == null);
    }

    public static String jul() {
        var logger = java.util.logging.Logger.getLogger("decaf.h6.logger");
        java.util.logging.LogManager.getLogManager().reset();
        logger.warning("h6-jul-capture");
        new IllegalStateException("h6-stack-capture").printStackTrace();
        var record = new java.util.logging.LogRecord(java.util.logging.Level.WARNING, "hidden time");
        return Boolean.toString(record.getInstant() == null);
    }

    /** The formatter reads the record's clock, so the sandbox counts it on its own. */
    public static String julFormat() {
        var record = new java.util.logging.LogRecord(java.util.logging.Level.WARNING, "hidden time");
        return Boolean.toString(new java.util.logging.SimpleFormatter().format(record) == null);
    }

    private static class HotExecutor implements java.util.concurrent.Executor {
        int value;
        HotExecutor(int value) { this.value = value; }
        @Override public void execute(Runnable ignored) { value = Integer.rotateLeft(value ^ 12345, 5) + 33; }
    }

    public static int hotExecutor(int seed) {
        var executor = new HotExecutor(seed);
        executor.execute(() -> {});
        return executor.value;
    }

    public static int hotExecutorInterface(int seed) {
        var local = new HotExecutor(seed);
        java.util.concurrent.Executor executor = local;
        executor.execute(() -> {});
        return local.value;
    }

    public static int hotExecutorMega(int seed) {
        HotExecutor local = switch (seed & 7) {
            case 0 -> new HotExecutor(seed) {};
            case 1 -> new HotExecutor(seed) {};
            case 2 -> new HotExecutor(seed) {};
            case 3 -> new HotExecutor(seed) {};
            case 4 -> new HotExecutor(seed) {};
            case 5 -> new HotExecutor(seed) {};
            case 6 -> new HotExecutor(seed) {};
            default -> new HotExecutor(seed) {};
        };
        java.util.concurrent.Executor executor = local;
        executor.execute(() -> {});
        return local.value;
    }

    public static final Integer REFLECT_VALUE = 12345;
    private static final java.lang.reflect.Field HOT_FIELD;
    private static final java.lang.reflect.Method HOT_METHOD;
    static {
        try {
            HOT_FIELD = Probe.class.getField("REFLECT_VALUE");
            HOT_METHOD = Probe.class.getMethod("hot", int.class);
        } catch (ReflectiveOperationException error) {
            throw new ExceptionInInitializerError(error);
        }
    }

    public static int hotField(int seed) throws Exception {
        return Integer.rotateLeft(seed ^ (Integer) HOT_FIELD.get(null), 5) + 33;
    }

    public static int hotMethod(int seed) throws Exception {
        return (Integer) HOT_METHOD.invoke(null, seed);
    }

    public static int hot(int seed) {
        if (seed == -1) System.exit(87);
        return Integer.rotateLeft(seed ^ 12345, 5) + 33;
    }
}

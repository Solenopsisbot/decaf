package decaf.rt;

import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.CallSite;
import java.lang.invoke.MethodType;
import java.lang.ref.Reference;
import java.lang.ref.WeakReference;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.function.LongSupplier;

public final class BridgeProbe {
    static final int POS = 0, REGISTRY = 1, BUS = 2, LIST = 3;
    static final int UNKNOWN_INT = 4, UNKNOWN_REF = 5, IDENTIFIER = 6;
    static final int GET_PATH = 16, TO_STRING = 17;

    private record BlockPos(long handle) {
        int getX() { return (int) Bridge.invoke0(POS, handle); }
    }

    private record Registry(long handle) {
        boolean containsKey(long id) { return Bridge.invoke1(REGISTRY, handle, id) != 0; }
    }

    private record EventBus(long handle) {
        boolean post(long event) { return Bridge.invoke1(BUS, handle, event) != 0; }
    }

    private record HostList(long handle) {
        int size() { return (int) Bridge.invoke0(LIST, handle); }
    }

    // Keep installed receivers and arguments alive for each process. Timed shim
    // methods use final handle fields, as a generator can do on its instances.
    private static final Object[] ROOTS = new Object[7];
    private static volatile long sink;

    /** A mod class that inherits {@code Vec3i.getX} without overriding it. */
    public static class Inherited extends net.minecraft.core.Vec3i {}

    /** Overrides {@code getX}: its {@code super} call must keep the declared route. */
    public static final class Overriding extends Inherited {
        static int supers;

        @Override
        public int getX() {
            supers++;
            return super.getX() * 10;
        }
    }

    static Object root(int index) {
        // The inherited-call checks use a receiver that inherits the lane stub and one
        // that overrides it.
        return ROOTS[index] = switch (index) {
            case 0 -> new Inherited();
            case 6 -> new Overriding();
            default -> new Object();
        };
    }

    /**
     * The inherited-call adapter's contract, through the real bridge. The stub records
     * the route it was given, so a declared route and its alias are told apart.
     */
    static void checkInherited() throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodType type = MethodType.methodType(int.class, Inherited.class);
        MethodHandle original = lookup.findVirtual(Inherited.class, "getX", MethodType.methodType(int.class));
        MethodHandle inherited = SymbolicCall.bootstrap(lookup, "getX", type, original, "net/minecraft/core/BlockPos")
                .dynamicInvoker().asType(type);
        check("linked".equals(SymbolicCall.lastLink), "adapter fell back: " + SymbolicCall.lastLink);
        Inherited plain = (Inherited) ROOTS[0];
        check((int) inherited.invokeExact(plain) == 7 && net.minecraft.core.Vec3i.lastRoute == 0,
                "inherited call did not take the alias route");
        // A receiver that overrides the method runs the override. Its super call reaches
        // the stub directly and keeps the declaring class's route.
        Overriding overriding = (Overriding) ROOTS[6];
        int before = Overriding.supers;
        check((int) inherited.invokeExact((Inherited) overriding) == 70 && Overriding.supers == before + 1
                && net.minecraft.core.Vec3i.lastRoute == 9, "overriding receiver lost its declared route");
        // A call that fails before the stub leaves no parked alias behind.
        try {
            int ignored = (int) inherited.invokeExact((Inherited) null);
            throw new AssertionError("null receiver accepted with " + ignored);
        } catch (NullPointerException expected) {
            check(!SymbolicCall.parked(), "slot still parked after an exception");
        }
        // A static call takes its alias route too. Aliases are linked after the table.
        MethodHandle originalStatic = lookup.findStatic(net.minecraft.core.Vec3i.class, "staticX",
                MethodType.methodType(int.class));
        MethodHandle inheritedStatic = SymbolicCall.bootstrap(lookup, "staticX",
                MethodType.methodType(int.class), originalStatic, "net/minecraft/core/BlockPos").dynamicInvoker();
        check((int) inheritedStatic.invokeExact() == 0
                && net.minecraft.core.Vec3i.lastRoute > net.minecraft.core.Vec3i.STATIC_ROUTE,
                "static inherited call did not take the alias route");
        // A direct call keeps the declared route.
        check(plain.getX() == 7 && net.minecraft.core.Vec3i.lastRoute == 9, "direct call changed route");
        check(!SymbolicCall.parked(), "slot parked after a direct call");
    }

    /**
     * A protected method inherited from a superclass, as a mod's
     * {@code Entity.setSharedFlag} call is. The adapter is linked by hand over the
     * declaration in {@link ProtectedStub} and the class the mod names, its inner
     * {@code Middle}. The call must take the alias route, so it is counted under the
     * owner the mod named; the stub records the route it was given.
     */
    static void checkProtectedInherited() throws Throwable {
        Class<ProtectedStub.Middle> named = ProtectedStub.Middle.class;
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodType type = MethodType.methodType(int.class, named);
        MethodHandle original = lookup.findVirtual(named, "getX", MethodType.methodType(int.class));
        MethodHandle linked = SymbolicCall.bootstrap(lookup, "getX", type, original, "decaf/rt/ProtectedStub$Middle")
                .dynamicInvoker().asType(type);
        check("linked".equals(SymbolicCall.lastLink), "protected adapter fell back: " + SymbolicCall.lastLink);
        ProtectedStub.Middle plain = new ProtectedStub.Middle();
        ProtectedStub.lastRoute = -1;
        check((int) linked.invokeExact(plain) == 0, "an unmodelled protected member answered");
        check(ProtectedStub.lastRoute != ProtectedStub.ROUTE,
                "protected inherited call kept its declared route: " + ProtectedStub.lastRoute);
        // An override runs the mod's own code, and no alias is parked for it.
        ProtectedStub.Middle overriding = new ProtectedStub.Overriding();
        ProtectedStub.lastRoute = -1;
        check((int) linked.invokeExact(overriding) == 99 && ProtectedStub.lastRoute == -1,
                "a protected override did not run");
        check(!SymbolicCall.parked(), "slot parked after a protected call");
        // A direct call to the declaration, as an override's own super call reaches it.
        ProtectedStub.lastRoute = -1;
        check(new ProtectedStub().getX() == 0 && ProtectedStub.lastRoute == ProtectedStub.ROUTE,
                "a protected direct call changed route");
        // The same inherited call from a mod class in another package, with that class's
        // lookup: it links, and takes the alias route named for the mod's own class.
        ProtectedStub.lastRoute = -1;
        check(probe.mod.CrossPackage.callInherited() == 0, "an unmodelled protected member answered across packages");
        check("linked".equals(SymbolicCall.lastLink),
                "cross-package protected adapter fell back: " + SymbolicCall.lastLink);
        check(ProtectedStub.lastRoute != -1 && ProtectedStub.lastRoute != ProtectedStub.ROUTE,
                "cross-package protected call kept its declared route: " + ProtectedStub.lastRoute);
        check(!SymbolicCall.parked(), "slot parked after a cross-package protected call");
    }

    /** How many identity entries and lambda keys the bridge's Java side still holds. */
    static int identityEntries() {
        return Bridge.identityEntries();
    }

    static int freshLambdaKeys() {
        return Lambdas.freshKeys();
    }

    /** Lambdas the fixture holds on to, as a host model would hold a listener. */
    private static Runnable[] held;

    /**
     * Cross {@code n} capturing lambdas from one call site, made the way the mod
     * loader's rewrite makes them: the factory takes the captured value. The first
     * {@code keep} are held until {@link #dropHeldLambdas()}; the rest are dropped
     * as soon as they have crossed.
     */
    static void crossLambdas(int n, int keep) throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle target = lookup.findStatic(BridgeProbe.class, "touch",
                MethodType.methodType(void.class, int[].class));
        MethodType factory = MethodType.methodType(Runnable.class, int[].class);
        CallSite site = (CallSite) Lambdas.metafactory(lookup, "run", factory,
                MethodType.methodType(void.class), target, MethodType.methodType(void.class),
                "", "decaf/rt/BridgeProbe#crossLambdas", 0, "meta");
        MethodHandle make = site.dynamicInvoker();
        held = new Runnable[keep];
        for (int i = 0; i < n; i++) {
            int[] box = {i};
            Runnable lambda = (Runnable) make.invokeExact(box);
            if (i < keep) held[i] = lambda;
            long id = Bridge.linkHandle(lambda);
            check(id != 0, "lambda did not cross");
            Reference.reachabilityFence(lambda);
        }
    }

    static void dropHeldLambdas() {
        held = null;
    }

    static void noop() {}

    /**
     * Plan #9: verify both the non-capturing ConstantCallSite fast path and the capturing
     * MutableCallSite slow path (including altMetafactory, originalTarget override, and
     * non-lambda objects).
     */
    static void checkLambdaFastAndSlowPaths() throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodType sam = MethodType.methodType(void.class);

        // 1) Non-capturing metafactory takes the ConstantCallSite allow-list path.
        MethodHandle noopTarget = lookup.findStatic(BridgeProbe.class, "noop", sam);
        CallSite nonCap = Lambdas.metafactory(lookup, "run", MethodType.methodType(Runnable.class),
                sam, noopTarget, sam, "", "decaf/rt/BridgeProbe#check", 7, "meta");
        check(nonCap instanceof java.lang.invoke.ConstantCallSite,
                "non-capturing lambda must return ConstantCallSite directly, got " + nonCap.getClass());
        Runnable r1 = (Runnable) nonCap.getTarget().invokeExact();
        Runnable r2 = (Runnable) nonCap.getTarget().invokeExact();
        check(r1 == r2, "non-capturing lambda must return singleton");
        String wantNonCap = "decaf/rt/BridgeProbe#check:7:java/lang/Runnable:decaf/rt/BridgeProbe#noop()V:";
        check(wantNonCap.equals(Lambdas.keyOf(r1)), "unexpected non-capturing key: " + Lambdas.keyOf(r1));
        check(wantNonCap.equals(Lambdas.keyOf(r2)), "repeated keyOf must match");

        // 2) Original target override on non-capturing fast path.
        CallSite overridden = Lambdas.metafactory(lookup, "run", MethodType.methodType(Runnable.class),
                sam, noopTarget, sam, "custom/Target#m()V", "decaf/rt/BridgeProbe#check", 9, "meta");
        check(overridden instanceof java.lang.invoke.ConstantCallSite,
                "overridden non-capturing lambda must return ConstantCallSite");
        Runnable ro = (Runnable) overridden.getTarget().invokeExact();
        String wantOver = "decaf/rt/BridgeProbe#check:9:java/lang/Runnable:custom/Target#m()V:";
        check(wantOver.equals(Lambdas.keyOf(ro)), "unexpected overridden key: " + Lambdas.keyOf(ro));

        // 3) Capturing metafactory takes the MutableCallSite slow path and relinks after first call.
        MethodHandle capTarget = lookup.findStatic(BridgeProbe.class, "touch",
                MethodType.methodType(void.class, int[].class));
        CallSite cap = Lambdas.metafactory(lookup, "run",
                MethodType.methodType(Runnable.class, int[].class),
                sam, capTarget, sam, "", "decaf/rt/BridgeProbe#cap", 11, "meta");
        check(cap instanceof java.lang.invoke.MutableCallSite,
                "capturing lambda must use MutableCallSite, got " + cap.getClass());
        MethodHandle beforeRelink = cap.getTarget();
        Runnable c1 = (Runnable) cap.dynamicInvoker().invokeExact(new int[] {1});
        MethodHandle afterRelink = cap.getTarget();
        check(beforeRelink != afterRelink, "capturing call site must relink after first invocation");
        Runnable c2 = (Runnable) cap.dynamicInvoker().invokeExact(new int[] {2});
        String k1 = Lambdas.keyOf(c1);
        String k2 = Lambdas.keyOf(c2);
        String capTail = ":java/lang/Runnable:decaf/rt/BridgeProbe#touch([I)V:";
        check(k1 != null && k1.startsWith("decaf/rt/BridgeProbe#cap:11~") && k1.endsWith(capTail),
                "unexpected capturing key 1: " + k1);
        check(k2 != null && k2.startsWith("decaf/rt/BridgeProbe#cap:11~") && k2.endsWith(capTail),
                "unexpected capturing key 2: " + k2);
        check(!k1.equals(k2), "distinct capturing evaluations must get distinct keys");
        check(k1.equals(Lambdas.keyOf(c1)), "same capturing instance must keep its key");

        // 4) altMetafactory (serializable): non-capturing and capturing both preserve exact keys.
        CallSite altNonCap = Lambdas.metafactory(lookup, "run", MethodType.methodType(Runnable.class),
                sam, noopTarget, sam, java.lang.invoke.LambdaMetafactory.FLAG_SERIALIZABLE,
                "", "decaf/rt/BridgeProbe#alt", 13, "alt");
        Runnable a1 = (Runnable) altNonCap.dynamicInvoker().invokeExact();
        check(a1 instanceof java.io.Serializable, "altMetafactory non-capturing must be Serializable");
        String wantAlt = "decaf/rt/BridgeProbe#alt:13:java/lang/Runnable:decaf/rt/BridgeProbe#noop()V:";
        check(wantAlt.equals(Lambdas.keyOf(a1)), "unexpected alt non-capturing key: " + Lambdas.keyOf(a1));

        CallSite altCap = Lambdas.metafactory(lookup, "run",
                MethodType.methodType(Runnable.class, int[].class),
                sam, capTarget, sam, java.lang.invoke.LambdaMetafactory.FLAG_SERIALIZABLE,
                "", "decaf/rt/BridgeProbe#altCap", 15, "alt");
        check(altCap instanceof java.lang.invoke.MutableCallSite, "capturing altMetafactory must use MutableCallSite");
        Runnable ac = (Runnable) altCap.dynamicInvoker().invokeExact(new int[] {3});
        check(ac instanceof java.io.Serializable, "altMetafactory capturing must be Serializable");
        String kac = Lambdas.keyOf(ac);
        check(kac != null && kac.startsWith("decaf/rt/BridgeProbe#altCap:15~") && kac.endsWith(capTail),
                "unexpected alt capturing key: " + kac);

        // 5) Non-lambda objects answer null without populating SITES.
        check(Lambdas.keyOf(new Object()) == null, "plain Object must have null lambda key");
        check(Lambdas.keyOf("text") == null, "String must have null lambda key");
        Runnable anon = new Runnable() { @Override public void run() {} };
        check(Lambdas.keyOf(anon) == null, "anonymous class must have null lambda key");
        checkConsumerEvents(lookup);
    }

    private static class Heard {}
    private static final class HeardMore extends Heard {}
    static void hears(Heard event) {}
    static void hearsMore(HeardMore event) {}
    static void hearsText(String event) {}
    static void hearsAny(Object event) {}
    static int answersHeard(Heard event) { return 0; }
    static void hearsWith(int[] captured, Heard event) {}

    /** The {@code Consumer} a site for {@code name(target)} makes, seen as {@code seen}. */
    private static Object consumer(MethodHandles.Lookup lookup, String name, MethodType target, Class<?> seen,
            String originalTarget) throws Throwable {
        return Lambdas.metafactory(lookup, "accept", MethodType.methodType(java.util.function.Consumer.class),
                MethodType.methodType(void.class, Object.class), lookup.findStatic(BridgeProbe.class, name, target),
                MethodType.methodType(void.class, seen), originalTarget, "decaf/rt/BridgeProbe#hears", 21, "meta")
                .getTarget().invoke();
    }

    /** Only an unchanged static method reference proves its {@code Consumer}'s type, and only to its loader. */
    private static void checkConsumerEvents(MethodHandles.Lookup lookup) throws Throwable {
        ClassLoader loader = BridgeProbe.class.getClassLoader();
        MethodType hears = MethodType.methodType(void.class, Heard.class);
        Object plain = consumer(lookup, "hears", hears, Heard.class, "");
        check(Lambdas.consumerEvent(plain, loader) == Heard.class, "static reference must prove its type");
        check(Lambdas.consumerEvent(plain, loader.getParent()) == null, "another loader must not be answered");
        check(Lambdas.consumerEvent(plain, null) == null, "the boot loader must not be answered");
        check(Lambdas.consumerEvent(consumer(lookup, "hearsMore",
                MethodType.methodType(void.class, HeardMore.class), HeardMore.class, ""), loader) == HeardMore.class,
                "each site must prove its own type");
        check(Lambdas.consumerEvent(consumer(lookup, "hears", hears, HeardMore.class, ""), loader) == null,
                "a target taking a supertype is ambiguous");
        check(Lambdas.consumerEvent(consumer(lookup, "hears", hears, Heard.class, "custom/Target#m()V"), loader)
                == null, "a replaced target proves nothing");
        check(Lambdas.consumerEvent(consumer(lookup, "hearsAny",
                MethodType.methodType(void.class, Object.class), Object.class, ""), loader) == null,
                "a widened type proves nothing");
        check(Lambdas.consumerEvent(consumer(lookup, "hearsText",
                MethodType.methodType(void.class, String.class), String.class, ""), loader) == null,
                "a type of another loader proves nothing");
        check(Lambdas.consumerEvent(consumer(lookup, "answersHeard",
                MethodType.methodType(int.class, Heard.class), Heard.class, ""), loader) == null,
                "a target that returns a value is not answered");
        java.util.function.Consumer<Heard> body = event -> hears(event);
        check(Lambdas.consumerEvent(body, loader) == null, "an unrecorded lambda proves nothing");
        MethodType captures = MethodType.methodType(void.class, int[].class, Heard.class);
        Object capturing = Lambdas.metafactory(lookup, "accept",
                MethodType.methodType(java.util.function.Consumer.class, int[].class),
                MethodType.methodType(void.class, Object.class),
                lookup.findStatic(BridgeProbe.class, "hearsWith", captures), hears,
                "", "decaf/rt/BridgeProbe#hears", 23, "meta").dynamicInvoker().invoke(new int[1]);
        check(Lambdas.keyOf(capturing) != null && Lambdas.consumerEvent(capturing, loader) == null,
                "a capturing lambda is not answered");
        java.util.function.Consumer<Heard> wrapper = new java.util.function.Consumer<>() {
            @Override public void accept(Heard event) {}
        };
        check(Lambdas.consumerEvent(wrapper, loader) == null, "a class of its own is not answered");
    }

    /**
     * Plan #9: verify (1) {@link Lambdas#SITES} shrinks once a {@link ModClassLoader} defining
     * both non-capturing and capturing lambdas is closed, unloaded, and GC'd, and (2) concurrent
     * {@link Lambdas#keyOf} and {@link Lambdas#metafactory} calls are thread-safe.
     */
    static void checkLambdaSiteGcAndConcurrency(String scratchDir) throws Throwable {
        // 1) SITES shrinks after ModClassLoader unload + GC.
        java.nio.file.Path dir = java.nio.file.Files.createDirectories(
                java.nio.file.Path.of(scratchDir).resolve("lambda-gc"));
        java.nio.file.Path jar = dir.resolve("mod.jar");
        java.nio.file.Path facts = java.nio.file.Files.writeString(dir.resolve("facts"), "");
        writeLambdaMakerJar(jar);
        try {
            // Establish clean baseline after prior GC.
            System.gc();
            int before = Lambdas.siteCount();
            WeakReference<ClassLoader> loaderRef = loadAndLinkModLambdas(jar, facts, before);
            for (int i = 0; i < 500 && (loaderRef.get() != null || Lambdas.siteCount() > before); i++) {
                System.gc();
                Thread.sleep(10);
            }
            check(loaderRef.get() == null, "ModClassLoader was retained after close");
            check(Lambdas.siteCount() <= before,
                    "Lambdas.SITES did not shrink after ModClassLoader GC: before="
                            + before + ", after=" + Lambdas.siteCount());
        } finally {
            java.nio.file.Files.deleteIfExists(jar);
            java.nio.file.Files.deleteIfExists(facts);
            java.nio.file.Files.deleteIfExists(dir);
        }

        // 2) Concurrent Lambdas.keyOf + Lambdas.metafactory stress test.
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodType sam = MethodType.methodType(void.class);
        MethodHandle noopTarget = lookup.findStatic(BridgeProbe.class, "noop", sam);
        MethodHandle capTarget = lookup.findStatic(BridgeProbe.class, "touch",
                MethodType.methodType(void.class, int[].class));
        CallSite ncSite = Lambdas.metafactory(lookup, "run", MethodType.methodType(Runnable.class),
                sam, noopTarget, sam, "", "decaf/rt/BridgeProbe#conc", 1, "meta");
        CallSite capSite = Lambdas.metafactory(lookup, "run",
                MethodType.methodType(Runnable.class, int[].class),
                sam, capTarget, sam, "", "decaf/rt/BridgeProbe#conc", 2, "meta");
        Runnable sharedNc = (Runnable) ncSite.dynamicInvoker().invokeExact();
        Runnable sharedCap = (Runnable) capSite.dynamicInvoker().invokeExact(new int[] {7});
        String wantNc = "decaf/rt/BridgeProbe#conc:1:java/lang/Runnable:decaf/rt/BridgeProbe#noop()V:";
        String capPrefix = "decaf/rt/BridgeProbe#conc:2~";
        String capSuffix = ":java/lang/Runnable:decaf/rt/BridgeProbe#touch([I)V:";

        int readers = 6;
        int linkers = 2;
        CountDownLatch start = new CountDownLatch(1);
        var firstError = new java.util.concurrent.atomic.AtomicReference<Throwable>();
        var sharedCapKey = new java.util.concurrent.atomic.AtomicReference<String>();
        Thread[] threads = new Thread[readers + linkers];
        for (int t = 0; t < readers; t++) {
            threads[t] = new Thread(() -> {
                try {
                    start.await();
                    for (int i = 0; i < 1_000; i++) {
                        String kNc = Lambdas.keyOf(sharedNc);
                        if (!wantNc.equals(kNc)) {
                            throw new AssertionError("concurrent non-cap key mismatch: " + kNc);
                        }
                        String kShared = Lambdas.keyOf(sharedCap);
                        if (kShared == null || !kShared.startsWith(capPrefix) || !kShared.endsWith(capSuffix)) {
                            throw new AssertionError("concurrent shared cap key mismatch: " + kShared);
                        }
                        String prev = sharedCapKey.compareAndExchange(null, kShared);
                        if (prev != null && !prev.equals(kShared)) {
                            throw new AssertionError("shared cap key diverged: " + prev + " vs " + kShared);
                        }
                        Runnable fresh = (Runnable) capSite.dynamicInvoker().invokeExact(new int[] {i});
                        String kFresh = Lambdas.keyOf(fresh);
                        if (kFresh == null || !kFresh.startsWith(capPrefix) || !kFresh.endsWith(capSuffix)
                                || !kFresh.equals(Lambdas.keyOf(fresh))) {
                            throw new AssertionError("concurrent fresh cap key mismatch: " + kFresh);
                        }
                        if (Lambdas.keyOf("not-a-lambda") != null) {
                            throw new AssertionError("non-lambda returned non-null key");
                        }
                    }
                } catch (Throwable err) {
                    firstError.compareAndSet(null, err);
                }
            }, "lambda-keyof-reader-" + t);
        }
        for (int t = 0; t < linkers; t++) {
            final int workerId = t;
            threads[readers + t] = new Thread(() -> {
                try {
                    start.await();
                    for (int i = 0; i < 100; i++) {
                        int idx = 100 + workerId * 100 + i;
                        CallSite cs = Lambdas.metafactory(lookup, "run", MethodType.methodType(Runnable.class),
                                sam, noopTarget, sam, "", "decaf/rt/BridgeProbe#concLink", idx, "meta");
                        Runnable r = (Runnable) cs.dynamicInvoker().invokeExact();
                        String want = "decaf/rt/BridgeProbe#concLink:" + idx
                                + ":java/lang/Runnable:decaf/rt/BridgeProbe#noop()V:";
                        String got = Lambdas.keyOf(r);
                        if (!want.equals(got)) {
                            throw new AssertionError("concurrent linked key mismatch: " + got);
                        }
                    }
                } catch (Throwable err) {
                    firstError.compareAndSet(null, err);
                }
            }, "lambda-keyof-linker-" + t);
        }
        for (Thread thread : threads) thread.start();
        start.countDown();
        for (Thread thread : threads) thread.join();
        if (firstError.get() != null) throw firstError.get();
    }

    /**
     * Separate frame so no local slot retains the {@link ModClassLoader}, its defined class,
     * or its generated lambda objects after returning the weak reference.
     */
    private static WeakReference<ClassLoader> loadAndLinkModLambdas(
            java.nio.file.Path jar, java.nio.file.Path facts, int before) throws Exception {
        String oldCache = System.setProperty("decaf.rewrite.cache", "off");
        try {
            var loader = new ModClassLoader(
                    new String[] {jar.toString()}, facts.toString(), BridgeProbe.class.getClassLoader());
            try {
                Class<?> maker = loader.loadClass("gcprobe.LambdaMaker");
                Object[] made = (Object[]) maker.getMethod("make").invoke(null);
                String k0 = Lambdas.keyOf(made[0]);
                String k1 = Lambdas.keyOf(made[1]);
                check(k0 != null && k0.startsWith("gcprobe/LambdaMaker#make:"), "unexpected mod non-cap key: " + k0);
                check(k1 != null && k1.startsWith("gcprobe/LambdaMaker#make:") && k1.contains("~"),
                        "unexpected mod cap key: " + k1);
                check(Lambdas.siteCount() >= before + 2,
                        "expected Lambdas.SITES to grow by >= 2: before=" + before + ", now=" + Lambdas.siteCount());
                return new WeakReference<>(loader);
            } finally {
                loader.close();
                decaf.rt.sandbox.Rewrite.localClasses(name -> false);
            }
        } finally {
            if (oldCache == null) System.clearProperty("decaf.rewrite.cache");
            else System.setProperty("decaf.rewrite.cache", oldCache);
        }
    }

    private static void writeLambdaMakerJar(java.nio.file.Path jar) throws Exception {
        var cf = java.lang.classfile.ClassFile.of();
        var owner = java.lang.constant.ClassDesc.of("gcprobe.LambdaMaker");
        var runnable = java.lang.constant.ClassDesc.of("java.lang.Runnable");
        var bsm = java.lang.constant.MethodHandleDesc.ofMethod(
                java.lang.constant.DirectMethodHandleDesc.Kind.STATIC,
                java.lang.constant.ClassDesc.of("java.lang.invoke.LambdaMetafactory"),
                "metafactory",
                java.lang.constant.MethodTypeDesc.of(
                        java.lang.constant.ConstantDescs.CD_CallSite,
                        java.lang.constant.ConstantDescs.CD_MethodHandles_Lookup,
                        java.lang.constant.ConstantDescs.CD_String,
                        java.lang.constant.ConstantDescs.CD_MethodType,
                        java.lang.constant.ConstantDescs.CD_MethodType,
                        java.lang.constant.ConstantDescs.CD_MethodHandle,
                        java.lang.constant.ConstantDescs.CD_MethodType));
        var samType = java.lang.constant.MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_void);
        var t0 = java.lang.constant.MethodHandleDesc.ofMethod(
                java.lang.constant.DirectMethodHandleDesc.Kind.STATIC, owner, "target0", samType);
        var t1 = java.lang.constant.MethodHandleDesc.ofMethod(
                java.lang.constant.DirectMethodHandleDesc.Kind.STATIC, owner, "target1",
                java.lang.constant.MethodTypeDesc.of(
                        java.lang.constant.ConstantDescs.CD_void,
                        java.lang.constant.ConstantDescs.CD_int));
        var d0 = java.lang.constant.DynamicCallSiteDesc.of(
                bsm, "run", java.lang.constant.MethodTypeDesc.of(runnable), samType, t0, samType);
        var d1 = java.lang.constant.DynamicCallSiteDesc.of(
                bsm, "run",
                java.lang.constant.MethodTypeDesc.of(runnable, java.lang.constant.ConstantDescs.CD_int),
                samType, t1, samType);
        byte[] bytes = cf.build(owner, cb -> cb
                .withFlags(java.lang.classfile.ClassFile.ACC_PUBLIC)
                .withMethodBody("target0", samType,
                        java.lang.classfile.ClassFile.ACC_PUBLIC | java.lang.classfile.ClassFile.ACC_STATIC,
                        code -> code.return_())
                .withMethodBody("target1",
                        java.lang.constant.MethodTypeDesc.of(
                                java.lang.constant.ConstantDescs.CD_void,
                                java.lang.constant.ConstantDescs.CD_int),
                        java.lang.classfile.ClassFile.ACC_PUBLIC | java.lang.classfile.ClassFile.ACC_STATIC,
                        code -> code.return_())
                .withMethodBody("make",
                        java.lang.constant.MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_Object.arrayType()),
                        java.lang.classfile.ClassFile.ACC_PUBLIC | java.lang.classfile.ClassFile.ACC_STATIC,
                        code -> code
                                .iconst_2()
                                .anewarray(java.lang.constant.ConstantDescs.CD_Object)
                                .dup()
                                .iconst_0()
                                .invokedynamic(d0)
                                .aastore()
                                .dup()
                                .iconst_1()
                                .bipush(42)
                                .invokedynamic(d1)
                                .aastore()
                                .areturn()));
        try (var out = java.nio.file.Files.newOutputStream(jar);
             var jos = new java.util.jar.JarOutputStream(out)) {
            jos.putNextEntry(new java.util.jar.JarEntry("gcprobe/LambdaMaker.class"));
            jos.write(bytes);
            jos.closeEntry();
        }
    }

    static void touch(int[] box) {
        box[0]++;
    }

    /** Wait for the reaper to bring the identity table back down to {@code entries}. */
    static boolean awaitEntries(int entries) throws InterruptedException {
        for (int i = 0; i < 500 && Bridge.identityEntries() > entries; i++) {
            System.gc();
            Thread.sleep(10);
        }
        return Bridge.identityEntries() <= entries;
    }

    /** A new object crossed into the bridge, as a mod's listener or handler is. */
    static long freshObject() {
        Object object = new Object();
        long id = Bridge.linkHandle(object);
        Reference.reachabilityFence(object);
        return id;
    }

    /**
     * The console's native, reached from a thread the bridge did not admit. The
     * write refuses as every native does on such a thread; the bridge counts it.
     */
    static boolean consoleOnForeignThread() throws Exception {
        try (var scope = java.util.concurrent.Executors.newSingleThreadExecutor()) {
            return scope.submit(() -> {
                java.io.PrintStream console = decaf.rt.sandbox.Boundary.console(false);
                try {
                    console.println("from a thread the bridge did not admit");
                    return false;
                } catch (decaf.rt.Refused expected) {
                    return expected.getMessage().contains("no active bridge context on this thread");
                }
            }).get();
        }
    }

    private static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    static void answers(long[] ids, int n) {
        BlockPos pos = new BlockPos(ids[0]);
        Registry registry = new Registry(ids[1]);
        EventBus bus = new EventBus(ids[3]);
        HostList list = new HostList(ids[5]);
        for (int i = 0; i < n; i++) {
            check(pos.getX() == 7, "getX");
            check(registry.containsKey(ids[2]), "containsKey");
            check(bus.post(ids[4]), "post");
            check(list.size() == 1, "size");
        }
    }

    /** The counted reference answer: a placeholder, stored by {@link #counted}. */
    static Object countedAnswer;

    static void counted() {
        check(Bridge.invoke0(UNKNOWN_INT, 0L) == 0, "primitive counted placeholder");
        // #705 on HotSpot (docs/hotspot/bridge.md, "Placeholders"): the counted reference
        // answer is a non-null placeholder of the declared `List` that names its call.
        // Receiving and storing it is not a use, so nothing is refused here.
        Object answer = Bridge.object0(UNKNOWN_REF, 0L);
        check(answer instanceof java.util.List<?> && answer instanceof Placeholder,
                "counted reference is not a List placeholder: "
                        + (answer == null ? "null" : answer.getClass().getName()));
        check("[\"net/minecraft/server/level/ServerLevel\",\"missingReference\",\"()Ljava/util/List;\"]"
                .equals(Placeholders.key(answer)), "counted reference provenance");
        countedAnswer = answer;
    }

    /**
     * Uses of the placeholder {@link #counted} stored, in order. Each must be refused, naming
     * the counted call: its own methods, the JDK calling them, a lambda that captured it, and
     * a bridge native given it as a receiver. Storing it in a list, capturing it and getting
     * it back are not uses and answer. Answers each use's refusal message, or "answered".
     */
    static String[] placeholderUses() {
        Object p = countedAnswer;
        java.util.List<Object> stored = new java.util.ArrayList<>();
        stored.add(p);
        check(stored.get(0) == p, "a list did not keep the placeholder");
        java.util.function.Supplier<Object> kept = () -> p;
        check(kept.get() == p, "a lambda did not keep the placeholder");
        Runnable capturedUse = () -> p.toString();
        Runnable[] uses = {
            () -> p.toString(),
            () -> p.hashCode(),
            () -> p.equals(p),
            () -> ((java.util.List<?>) p).size(),
            () -> String.valueOf(p),
            () -> new java.util.HashSet<>().add(p),
            () -> stored.indexOf(p),
            capturedUse,
            () -> Bridge.invoke0(LIST, Bridge.linkHandle(p)),
        };
        String[] out = new String[uses.length];
        for (int i = 0; i < uses.length; i++) {
            try {
                uses[i].run();
                out[i] = "answered";
            } catch (Refused refused) {
                out[i] = refused.getMessage();
            }
        }
        return out;
    }

    static void checkLinkedRoutes(long[] ids) {
        check(Bridge.alias(POS, "net/minecraft/core/BlockPos") == POS, "declaration id changed");
        int alias = Bridge.alias(POS, "net/minecraft/core/Vec3i");
        check(alias != POS && alias == Bridge.alias(POS, "net/minecraft/core/Vec3i"), "alias id changed");
        check(Bridge.invoke0(alias, ids[0]) == 7, "alias altered host dispatch");
        Refused refusal = Bridge.refuseConstructor(7, "java/util/ArrayList");
        check(refusal.getMessage().contains("probe/ExternalChild#<init>()V"),
                "constructor refusal lost its provenance");
    }

    /**
     * `EnvType`'s initializer called a native while Rust held the bridge for it.
     * The native was admitted: it read the static, which the host counts, and
     * answered the counted placeholder (#705) for that call. A native that was not
     * admitted refuses as `Reentrant` or `WrongThread` without reaching the host.
     */
    static void checkInitializerAdmitted() {
        Object answer = net.fabricmc.api.EnvType.initializerAnswer;
        // Since the placeholder redesign the read answers an `Object` placeholder for that
        // call, which refuses its first use.
        check(answer instanceof Placeholder, "initializer native was not admitted");
        try {
            answer.hashCode();
            throw new AssertionError("a placeholder answered hashCode");
        } catch (Refused refusal) {
            check(refusal.getMessage().contains(
                            "unknown value from counted host call probe/External#unknownStatic"),
                    "initializer placeholder provenance: " + refusal.getMessage());
        }
    }

    /** Routes 11 and 12 of the Rust fixture's table. */
    static final int REGISTER = 11, UNREGISTER = 12;
    private static Object registered;

    /** Register a fresh listener object. Its model keeps it, so the bridge pins it. */
    static void registerListener() {
        registered = new Object();
        Bridge.invoke1(REGISTER, 0, Bridge.linkHandle(registered));
        Reference.reachabilityFence(registered);
    }

    static long registeredListener() {
        return Bridge.linkHandle(registered);
    }

    static void listenerStillAnswers(long handle) {
        check(Bridge.object(handle) == registered, "released handle lost its object");
    }

    static void unregisterListener(long handle) {
        long bus = Bridge.linkHandle(new Object());
        Bridge.invoke1(UNREGISTER, bus, handle);
        Reference.reachabilityFence(registered);
    }

    /**
     * Route 13 is a game model, so the call has a side effect in the host. Its
     * answer is a shim object, and this is the first use of that shim as a
     * carrier: encoding the answer has to let the shim's initializer run.
     */
    static Object componentOnce() {
        return Bridge.object1(13, 0L, Bridge.linkHandle("probe"));
    }

    static void cachedStrings() {
        String a = "decaf", b = "🌍";
        long first = Bridge.linkHandle(a);
        check(first == Bridge.linkHandle(a), "interned string handle");
        long path = Bridge.linkHandle("probe");
        Object value = Bridge.object2(IDENTIFIER, 0, first, path);
        check(value != null, "string inputs");
        Object equal = Bridge.object2(IDENTIFIER, 0, first, path);
        check(equal != null && equal != value, "two identifier factory calls share a wrapper");
        try {
            Bridge.linkHandle("\ud800");
            throw new AssertionError("unpaired surrogate accepted");
        } catch (Refused expected) {
            check(expected.getMessage().contains("surrogate"), "unpaired-surrogate diagnostic");
        }
        check(Bridge.linkHandle(b) != 0, "supplementary character");
        Reference.reachabilityFence(a);
        Reference.reachabilityFence(b);
    }

    /** The handle of the receiver {@link #storedStrings} read, once it is collected. */
    private static long storedReceiver;

    /**
     * Read {@code Identifier.getPath} twice on one receiver, through a lane and the boxed
     * path, and {@code toString} twice. On the JVM {@code getPath} is {@code getfield; areturn},
     * so both reads are one object, and {@code toString} concatenates a new String on each
     * call. Then let the receiver go, and answer its handle ID once it has been collected.
     */
    static long storedStrings() throws InterruptedException {
        WeakReference<Object> receiver = storedStringReads();
        for (int i = 0; i < 100 && receiver.get() != null; i++) {
            System.gc();
            Thread.sleep(10);
        }
        check(receiver.get() == null, "a kept String held its receiver alive");
        return storedReceiver;
    }

    private static WeakReference<Object> storedStringReads() {
        String namespace = "decaf", path = "probe";
        Object id = Bridge.object2(IDENTIFIER, 0, Bridge.linkHandle(namespace), Bridge.linkHandle(path));
        long handle = Bridge.linkHandle(id);
        Object first = Bridge.object0(GET_PATH, handle);
        check("probe".equals(first), "Identifier.getPath answered " + first);
        check(Bridge.object0(GET_PATH, handle) == first, "two getPath reads on one receiver were two Strings");
        check(Bridge.call(GET_PATH, id, new Object[0]) == first,
                "the boxed getPath read was another String than the lane's");
        Object text = Bridge.object0(TO_STRING, handle);
        check("decaf:probe".equals(text), "Identifier.toString answered " + text);
        Object again = Bridge.object0(TO_STRING, handle);
        check(again != text && text.equals(again), "two toString calls were one String");
        storedReceiver = handle;
        Reference.reachabilityFence(namespace);
        Reference.reachabilityFence(path);
        return new WeakReference<>(id);
    }

    private record Collectable(WeakReference<Object> ref, long id) {}

    private static Collectable collectable() {
        Object o = new Object();
        long id = Bridge.linkHandle(o);
        check(Bridge.object(id) == o, "live identity");
        return new Collectable(new WeakReference<>(o), id);
    }

    static long awaitCollection() throws InterruptedException {
        Collectable c = collectable();
        for (int i = 0; i < 100 && c.ref().get() != null; i++) {
            System.gc();
            Thread.sleep(10);
        }
        check(c.ref().get() == null, "bridge pinned Java referent");
        check(Bridge.object(c.id()) == null, "collected handle exposed an object");
        return c.id();
    }

    static void reuse(long oldId) throws InterruptedException {
        Object o = new Object();
        long newId = Bridge.linkHandle(o);
        for (int i = 0; i < 100 && (int) newId != (int) oldId; i++) {
            Thread.sleep(10);
            o = new Object();
            newId = Bridge.linkHandle(o);
        }
        check((int) newId == (int) oldId && newId != oldId, "slot did not get a fresh generation");
        check(Bridge.object(oldId) == null && Bridge.object(newId) == o, "stale id aliased a live object");
        try {
            Bridge.invoke0(POS, oldId);
            throw new AssertionError("Rust accepted a stale id");
        } catch (Refused expected) {
            check(expected.getMessage().contains("stale"), "stale-id diagnostic");
        }
        Reference.reachabilityFence(o);
    }

    private static WeakReference<Object> shutdownReference;
    private static final CountDownLatch SHUTDOWN_CALLER = new CountDownLatch(1);

    static Object shutdownRoot() {
        Object object = new Object();
        shutdownReference = new WeakReference<>(object);
        return object;
    }

    static void checkShutdownRootAlive() {
        System.gc();
        check(shutdownReference.get() != null, "live JNI root was collected");
    }

    static void callUntilShutdown(long[] ids) {
        check(Bridge.invoke0(POS, ids[0]) == 7, "callback before shutdown");
        SHUTDOWN_CALLER.countDown();
        try {
            while (true) check(Bridge.invoke0(POS, ids[0]) == 7, "callback during shutdown");
        } catch (Refused expected) {
            check(expected.getMessage().contains("no active bridge context"), "closing native diagnostic");
        }
    }

    static void waitForShutdownCaller() throws InterruptedException {
        check(SHUTDOWN_CALLER.await(5, TimeUnit.SECONDS), "callback did not start");
    }

    static void checkUnadmitted(long[] ids) throws InterruptedException {
        try (var scope = java.util.concurrent.Executors.newSingleThreadExecutor()) {
            try {
                scope.submit(() -> {
                    expectRefusal(() -> Bridge.invoke0(POS, ids[0]));
                    expectRefusal(() -> Bridge.call(POS, ROOTS[0], new Object[0]));
                    expectRefusal(Bridge::nop);
                    expectRefusal(() -> down0(Ffm.DIRECT_POS, ids[0]));
                }).get();
            } catch (java.util.concurrent.ExecutionException e) {
                throw new AssertionError(e.getCause());
            }
        }
    }

    private static void expectRefusal(Runnable call) {
        try {
            call.run();
            throw new AssertionError("unadmitted callback returned");
        } catch (Refused expected) {
            check(expected.getMessage().contains("no active bridge context"), "unadmitted callback diagnostic");
        }
    }

    private static native void panicInJni();

    static void checkPanicBoundary(long panicAddress, long[] addresses) throws ReflectiveOperationException {
        ffiAddresses = addresses;
        expectInternalError(BridgeProbe::panicInJni);
        MethodHandle panicDowncall = Ffm.LINKER.downcallHandle(
                MemorySegment.ofAddress(panicAddress), Ffm.EMPTY_TYPE);
        expectInternalError(() -> empty(panicDowncall));
        try (Arena arena = Arena.ofConfined()) {
            MethodHandle target = MethodHandles.lookup().findStatic(BridgeProbe.class,
                    "throwingUpcall", MethodType.methodType(long.class));
            MethodHandle roundTrip = roundTrip(target, addresses[3], arena);
            expectInternalError(() -> empty(roundTrip));
        }
    }

    private static void expectInternalError(Runnable call) {
        try {
            call.run();
            throw new AssertionError("failed callback returned");
        } catch (InternalError expected) {
            check(expected.getMessage().contains("Decaf"), "failed callback diagnostic");
        }
    }

    private static final Object SCOPE_ROOT = new Object();
    private static long previousId;
    private static Thread scopeReaper;

    static long linkScopeRoot() {
        check(Bridge.identityEntries() == 0, "dirty identity table on install");
        long id = Bridge.linkHandle(SCOPE_ROOT);
        check(id > 0 && (int) id > 0 && Bridge.object(id) == SCOPE_ROOT, "invalid root handle");
        check(Bridge.describe(SCOPE_ROOT) == id, "boxed and lane paths disagree");
        check(Bridge.object(previousId) == null, "retired ID resolves again");
        previousId = id;
        var reapers = Thread.getAllStackTraces().keySet().stream()
                .filter(t -> t.getName().equals("decaf-handle-reaper")).toList();
        check(reapers.size() == 1 && reapers.getFirst().isDaemon(), "expected one daemon reaper");
        Thread current = reapers.getFirst();
        check(scopeReaper == null || scopeReaper == current, "reaper replaced during reinstall");
        scopeReaper = current;
        return id;
    }

    static void checkRetiredHandles(boolean scopeEnded) {
        expectRefusal(() -> Bridge.linkHandle(SCOPE_ROOT));
        check(Bridge.identityEntries() == 0 && Bridge.object(previousId) == null, "live retired handle");
        check(scopeReaper.isAlive() != scopeEnded, "wrong reaper lifetime");
        if (scopeEnded) scopeReaper = null;
    }

    static void checkShutdown() throws InterruptedException {
        check(Thread.getAllStackTraces().keySet().stream()
                .noneMatch(thread -> thread.getName().equals("decaf-handle-reaper")), "reaper still running");
        for (int i = 0; i < 100 && shutdownReference.get() != null; i++) {
            System.gc();
            Thread.sleep(10);
        }
        check(shutdownReference.get() == null, "bridge retained a JNI global reference");
        expectRefusal(() -> down0(Ffm.DIRECT_POS, 0));
        expectRefusal(() -> empty(Ffm.CRITICAL));
        try {
            Bridge.nop();
            throw new AssertionError("late native returned");
        } catch (Refused expected) {
            check(expected.getMessage().contains("no active bridge context"), "late native diagnostic");
        }
    }

    /** Registered by Rust: one native-to-Java upcall's cost, by name and with a cached ID. */
    static native double[] upcallLoop(Object object, int n);

    private static double time(int n, LongSupplier call, long answer) {
        long sum = 0;
        for (int i = 0; i < n; i++) sum += call.getAsLong();
        sink = sum;
        check(sum == answer * n, "warm-up result");
        sum = 0;
        long t = System.nanoTime();
        for (int i = 0; i < n; i++) sum += call.getAsLong();
        long elapsed = System.nanoTime() - t;
        sink = sum;
        check(sum == answer * n, "timed result");
        return (double) elapsed / n;
    }

    private static final long FFM_PANIC = Long.MIN_VALUE;
    private static final long FFM_REFUSED = Long.MIN_VALUE + 1;

    private static long answer(long bits) {
        if (bits == FFM_PANIC) throw new InternalError("failed Decaf foreign callback");
        if (bits == FFM_REFUSED) throw new Refused("no active bridge context or unsupported foreign call");
        return bits;
    }

    private static long down0(MethodHandle handle, long receiver) {
        long bits;
        try {
            bits = (long) handle.invokeExact(receiver);
        } catch (Throwable e) {
            throw new AssertionError(e);
        }
        return answer(bits);
    }

    private static long down1(MethodHandle handle, long receiver, long arg) {
        long bits;
        try {
            bits = (long) handle.invokeExact(receiver, arg);
        } catch (Throwable e) {
            throw new AssertionError(e);
        }
        return answer(bits);
    }

    private static void empty(MethodHandle handle) {
        long bits;
        try {
            bits = (long) handle.invokeExact();
        } catch (Throwable e) {
            throw new AssertionError(e);
        }
        answer(bits);
    }

    private static long upcall() { return 0; }

    private static long throwingUpcall() {
        throw new IllegalStateException("upcall fixture");
    }

    private static MethodHandle roundTrip(MethodHandle target, long address, Arena arena) {
        MethodHandle fallback = MethodHandles.dropArguments(
                MethodHandles.constant(long.class, FFM_PANIC), 0, Throwable.class);
        MethodHandle guarded = MethodHandles.catchException(target, Throwable.class, fallback);
        MemorySegment stub = Ffm.LINKER.upcallStub(guarded, Ffm.EMPTY_TYPE, arena);
        return MethodHandles.insertArguments(Ffm.LINKER.downcallHandle(
                MemorySegment.ofAddress(address), FunctionDescriptor.of(ValueLayout.JAVA_LONG, ValueLayout.ADDRESS)),
                0, stub);
    }

    private static long[] ffiAddresses;

    private static final class Ffm {
        static final Linker LINKER = Linker.nativeLinker();
        static final FunctionDescriptor EMPTY_TYPE = FunctionDescriptor.of(ValueLayout.JAVA_LONG);
        static final MemorySegment NOP = MemorySegment.ofAddress(ffiAddresses[0]);
        static final MethodHandle REGULAR = LINKER.downcallHandle(NOP, EMPTY_TYPE);
        static final MethodHandle CRITICAL = LINKER.downcallHandle(NOP, EMPTY_TYPE, Linker.Option.critical(false));
        static final FunctionDescriptor ZERO = FunctionDescriptor.of(ValueLayout.JAVA_LONG,
                ValueLayout.JAVA_INT, ValueLayout.JAVA_LONG);
        static final FunctionDescriptor ONE = FunctionDescriptor.of(ValueLayout.JAVA_LONG,
                ValueLayout.JAVA_INT, ValueLayout.JAVA_LONG, ValueLayout.JAVA_LONG);
        static final MethodHandle DISPATCH0 = LINKER.downcallHandle(MemorySegment.ofAddress(ffiAddresses[1]), ZERO);
        static final MethodHandle DISPATCH1 = LINKER.downcallHandle(MemorySegment.ofAddress(ffiAddresses[2]), ONE);
        static final MethodHandle DIRECT_POS = MethodHandles.insertArguments(DISPATCH0, 0, POS);
        static final MethodHandle DIRECT_REGISTRY = MethodHandles.insertArguments(DISPATCH1, 0, REGISTRY);
        static final MethodHandle DIRECT_BUS = MethodHandles.insertArguments(DISPATCH1, 0, BUS);
        static final MethodHandle DIRECT_LIST = MethodHandles.insertArguments(DISPATCH0, 0, LIST);
    }

    /** Each address and route is bound to one handle before warming the loop. */
    static double[] measure(long[] ids, long[] addresses, int n) throws ReflectiveOperationException {
        BlockPos pos = new BlockPos(ids[0]);
        Registry registry = new Registry(ids[1]);
        EventBus bus = new EventBus(ids[3]);
        HostList list = new HostList(ids[5]);
        long key = ids[2], event = ids[4];
        ffiAddresses = addresses;
        double[] times = new double[12];
        try (Arena arena = Arena.ofConfined()) {
            MethodHandle emptyJava = MethodHandles.lookup().findStatic(BridgeProbe.class,
                    "upcall", MethodType.methodType(long.class));
            MethodHandle roundTrip = roundTrip(emptyJava, addresses[3], arena);
            times[0] = time(n, () -> { Bridge.nop(); return 0; }, 0);
            times[1] = time(n, pos::getX, 7);
            times[2] = time(n, () -> registry.containsKey(key) ? 1 : 0, 1);
            times[3] = time(n, () -> bus.post(event) ? 1 : 0, 1);
            times[4] = time(n, list::size, 1);
            times[5] = time(n, () -> { empty(Ffm.REGULAR); return 0; }, 0);
            times[6] = time(n, () -> down0(Ffm.DIRECT_POS, pos.handle()), 7);
            times[7] = time(n, () -> down1(Ffm.DIRECT_REGISTRY, registry.handle(), key), 1);
            times[8] = time(n, () -> down1(Ffm.DIRECT_BUS, bus.handle(), event), 1);
            times[9] = time(n, () -> down0(Ffm.DIRECT_LIST, list.handle()), 1);
            times[10] = time(n, () -> { empty(Ffm.CRITICAL); return 0; }, 0);
            times[11] = time(n, () -> { empty(roundTrip); return 0; }, 0);
        }
        return times;
    }

    /**
     * One answered route three ways: a call with a cached handle, a lane stub called
     * directly (it links its receiver and asks for its route), and that stub through the
     * inherited-call adapter. The adapter is linked here by hand, as the mod loader's
     * rewrite links it, over the {@code Vec3i.getX} declaration and the answered
     * {@code BlockPos.getX} route. The legacy adapter is the comparison.
     */
    static double[] measureInherited(long[] ids, int n) throws Throwable {
        Inherited receiver = (Inherited) ROOTS[0];
        check(receiver.getX() == 7, "stub receiver");
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodType type = MethodType.methodType(int.class, Inherited.class);
        MethodHandle original = lookup.findVirtual(Inherited.class, "getX", MethodType.methodType(int.class));
        MethodHandle linked = SymbolicCall.bootstrap(lookup, "getX", type, original, "net/minecraft/core/BlockPos")
                .dynamicInvoker().asType(type);
        check("linked".equals(SymbolicCall.lastLink), "adapter fell back: " + SymbolicCall.lastLink);
        MethodHandle legacy = SymbolicCall.legacy("getX", type, original, "net/minecraft/core/BlockPos")
                .dynamicInvoker().asType(type);
        BlockPos pos = new BlockPos(ids[0]);
        return new double[] {
            time(n, pos::getX, 7),
            time(n, receiver::getX, 7),
            time(n, () -> call(linked, receiver), 7),
            time(n, () -> call(legacy, receiver), 7),
        };
    }

    private static int call(MethodHandle adapter, Inherited receiver) {
        try {
            return (int) adapter.invokeExact(receiver);
        } catch (Throwable e) {
            throw new AssertionError(e);
        }
    }

    private static final Object[] SHAPE_ROOTS = new Object[17];

    static Object shapeRoot(int index) {
        return SHAPE_ROOTS[index] = new Object();
    }

    private static double timeLoop(int n, LongSupplier call) {
        long sum = 0;
        for (int i = 0; i < n; i++) sum += call.getAsLong();
        sink = sum;
        sum = 0;
        long t = System.nanoTime();
        for (int i = 0; i < n; i++) sum += call.getAsLong();
        long elapsed = System.nanoTime() - t;
        sink = sum;
        return (double) elapsed / n;
    }

    /**
     * Micro-benchmark of one shim crossing for each shape (no argument, primitives, one object,
     * several objects, a returned object) across boxed and lane ABIs and 1-2 vs 7-8 object sets.
     */
    static double[] measureShapes(long[] ids, int n) {
        final int R_GET_X = 0;
        final int R_CHECK_INT = 1;
        final int R_CHECK_LONG = 2;
        final int R_CONTAINS_KEY = 3;
        final int R_OBJECTS_EQ = 4;
        final int R_MAP_GET = 5;
        final int R_GET_PATH = 6;
        final int R_FROM_NS_PATH = 7;

        Object[] pos8 = new Object[8];
        System.arraycopy(SHAPE_ROOTS, 0, pos8, 0, 8);
        Object reg = SHAPE_ROOTS[8];
        Object[] id7 = new Object[7];
        System.arraycopy(SHAPE_ROOTS, 9, id7, 0, 7);
        Object map = SHAPE_ROOTS[16];
        Object pos0 = pos8[0];
        Object id0 = id7[0];
        long pos0Handle = ids[0];
        int[] idx = new int[1];

        // Sanity checks on every shape before timing.
        check(Bridge.unI(Bridge.call(SymbolicCall.route(R_GET_X), Bridge.arg(pos0), new Object[0])) == 1, "boxed getX");
        check((int) Bridge.invoke0(SymbolicCall.route(R_GET_X), Bridge.linkHandle(pos0)) == 1, "lane getX");
        check(Bridge.unI(Bridge.call(SymbolicCall.route(R_CHECK_INT), null,
                new Object[] {Integer.valueOf(1000), Integer.valueOf(2000), Integer.valueOf(3000)})) == 1000, "boxed 3int");
        check((int) Bridge.invoke3(SymbolicCall.route(R_CHECK_INT), 0L, 1000L, 2000L, 3000L) == 1000, "lane 3int");
        check(Bridge.unJ(Bridge.call(SymbolicCall.route(R_CHECK_LONG), null,
                new Object[] {Long.valueOf(1000L), Long.valueOf(2000L), Long.valueOf(3000L)})) == 1000L, "boxed 3long");
        check(Bridge.invoke3(SymbolicCall.route(R_CHECK_LONG), 0L, 1000L, 2000L, 3000L) == 1000L, "lane 3long");
        check(Bridge.unZ(Bridge.call(SymbolicCall.route(R_CONTAINS_KEY), Bridge.arg(reg),
                new Object[] {Bridge.arg(id0)})), "boxed containsKey");
        check(Bridge.invoke1(SymbolicCall.route(R_CONTAINS_KEY), Bridge.linkHandle(reg),
                Bridge.linkHandle(id0)) != 0, "lane containsKey");
        check(Bridge.unZ(Bridge.call(SymbolicCall.route(R_OBJECTS_EQ), null,
                new Object[] {Bridge.arg(id0), Bridge.arg(id0)})), "boxed Objects.equals");
        check(Bridge.invoke2(SymbolicCall.route(R_OBJECTS_EQ), 0L, Bridge.linkHandle(id0),
                Bridge.linkHandle(id0)) != 0, "lane Objects.equals");
        check(Bridge.call(SymbolicCall.route(R_MAP_GET), Bridge.arg(map),
                new Object[] {Bridge.arg(id0), Bridge.arg(pos8[1])}) == pos0, "boxed Map.getOrDefault");
        check(Bridge.object2(SymbolicCall.route(R_MAP_GET), Bridge.linkHandle(map),
                Bridge.linkHandle(id0), Bridge.linkHandle(pos8[1])) == pos0, "lane Map.getOrDefault");
        check("pig".equals(Bridge.call(SymbolicCall.route(R_GET_PATH), Bridge.arg(id0), new Object[0])), "boxed getPath");
        check(Bridge.call(SymbolicCall.route(R_FROM_NS_PATH), null,
                new Object[] {Bridge.arg("probe"), Bridge.arg("y")}) != null, "boxed fromNamespaceAndPath");

        double[] t = new double[23];
        int refN = Math.max(10_000, n / 5);

        // 0: no_arg_boxed_1obj
        t[0] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_GET_X);
            return Bridge.unI(Bridge.call(r, Bridge.arg(pos0), new Object[0]));
        });
        // 1: no_arg_boxed_8obj
        idx[0] = 0;
        t[1] = timeLoop(n, () -> {
            Object recv = pos8[idx[0]++ & 7];
            int r = SymbolicCall.route(R_GET_X);
            return Bridge.unI(Bridge.call(r, Bridge.arg(recv), new Object[0]));
        });
        // 2: no_arg_lane_1obj
        t[2] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_GET_X);
            long h = Bridge.linkHandle(pos0);
            try {
                return (int) Bridge.invoke0(r, h);
            } finally {
                Reference.reachabilityFence(pos0);
            }
        });
        // 3: no_arg_lane_8obj
        idx[0] = 0;
        t[3] = timeLoop(n, () -> {
            Object recv = pos8[idx[0]++ & 7];
            int r = SymbolicCall.route(R_GET_X);
            long h = Bridge.linkHandle(recv);
            try {
                return (int) Bridge.invoke0(r, h);
            } finally {
                Reference.reachabilityFence(recv);
            }
        });
        // 4: no_arg_lane_cached (theoretical $decaf$handle ceiling)
        t[4] = timeLoop(n, () -> (int) Bridge.invoke0(R_GET_X, pos0Handle));

        // 5: prim_3int_boxed
        idx[0] = 0;
        t[5] = timeLoop(n, () -> {
            int v = 1000 + (idx[0]++ & 255);
            int r = SymbolicCall.route(R_CHECK_INT);
            return Bridge.unI(Bridge.call(r, null, new Object[] {
                    Integer.valueOf(v), Integer.valueOf(2000), Integer.valueOf(3000)
            }));
        });
        // 6: prim_3int_lane
        idx[0] = 0;
        t[6] = timeLoop(n, () -> {
            int v = 1000 + (idx[0]++ & 255);
            int r = SymbolicCall.route(R_CHECK_INT);
            return (int) Bridge.invoke3(r, 0L, (long) v, 2000L, 3000L);
        });
        // 7: prim_3long_boxed
        idx[0] = 0;
        t[7] = timeLoop(n, () -> {
            long v = 1000L + (idx[0]++ & 255);
            int r = SymbolicCall.route(R_CHECK_LONG);
            return Bridge.unJ(Bridge.call(r, null, new Object[] {
                    Long.valueOf(v), Long.valueOf(2000L), Long.valueOf(3000L)
            }));
        });
        // 8: prim_3long_lane
        idx[0] = 0;
        t[8] = timeLoop(n, () -> {
            long v = 1000L + (idx[0]++ & 255);
            int r = SymbolicCall.route(R_CHECK_LONG);
            return Bridge.invoke3(r, 0L, v, 2000L, 3000L);
        });

        // 9: one_obj_boxed_2obj
        t[9] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_CONTAINS_KEY);
            return Bridge.unZ(Bridge.call(r, Bridge.arg(reg), new Object[] {Bridge.arg(id0)})) ? 1L : 0L;
        });
        // 10: one_obj_boxed_8obj (1 registry + 7 ids = 8 distinct objects)
        idx[0] = 0;
        t[10] = timeLoop(n, () -> {
            Object key = id7[idx[0]++ % 7];
            int r = SymbolicCall.route(R_CONTAINS_KEY);
            return Bridge.unZ(Bridge.call(r, Bridge.arg(reg), new Object[] {Bridge.arg(key)})) ? 1L : 0L;
        });
        // 11: one_obj_lane_2obj
        t[11] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_CONTAINS_KEY);
            long h0 = Bridge.linkHandle(reg);
            long h1 = Bridge.linkHandle(id0);
            try {
                return Bridge.invoke1(r, h0, h1) != 0 ? 1L : 0L;
            } finally {
                Reference.reachabilityFence(reg);
                Reference.reachabilityFence(id0);
            }
        });
        // 12: one_obj_lane_8obj
        idx[0] = 0;
        t[12] = timeLoop(n, () -> {
            Object key = id7[idx[0]++ % 7];
            int r = SymbolicCall.route(R_CONTAINS_KEY);
            long h0 = Bridge.linkHandle(reg);
            long h1 = Bridge.linkHandle(key);
            try {
                return Bridge.invoke1(r, h0, h1) != 0 ? 1L : 0L;
            } finally {
                Reference.reachabilityFence(reg);
                Reference.reachabilityFence(key);
            }
        });

        // 13: two_obj_boxed_2obj
        t[13] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_OBJECTS_EQ);
            return Bridge.unZ(Bridge.call(r, null, new Object[] {Bridge.arg(id0), Bridge.arg(id0)})) ? 1L : 0L;
        });
        // 14: two_obj_boxed_7obj
        idx[0] = 0;
        t[14] = timeLoop(n, () -> {
            int k = idx[0]++;
            Object a = id7[k % 7];
            Object b = id7[(k + 1) % 7];
            int r = SymbolicCall.route(R_OBJECTS_EQ);
            return Bridge.unZ(Bridge.call(r, null, new Object[] {Bridge.arg(a), Bridge.arg(b)})) ? 1L : 0L;
        });
        // 15: two_obj_lane_2obj
        t[15] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_OBJECTS_EQ);
            long h0 = Bridge.linkHandle(id0);
            long h1 = Bridge.linkHandle(id0);
            try {
                return Bridge.invoke2(r, 0L, h0, h1) != 0 ? 1L : 0L;
            } finally {
                Reference.reachabilityFence(id0);
            }
        });
        // 16: two_obj_lane_7obj
        idx[0] = 0;
        t[16] = timeLoop(n, () -> {
            int k = idx[0]++;
            Object a = id7[k % 7];
            Object b = id7[(k + 1) % 7];
            int r = SymbolicCall.route(R_OBJECTS_EQ);
            long h0 = Bridge.linkHandle(a);
            long h1 = Bridge.linkHandle(b);
            try {
                return Bridge.invoke2(r, 0L, h0, h1) != 0 ? 1L : 0L;
            } finally {
                Reference.reachabilityFence(a);
                Reference.reachabilityFence(b);
            }
        });

        // 17: three_obj_ret_existing_boxed (Map.getOrDefault -> existing BlockPos)
        Object def = pos8[1];
        t[17] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_MAP_GET);
            return Bridge.call(r, Bridge.arg(map), new Object[] {Bridge.arg(id0), Bridge.arg(def)}) == pos0 ? 1L : 0L;
        });
        // 18: three_obj_ret_existing_lane
        t[18] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_MAP_GET);
            long h0 = Bridge.linkHandle(map);
            long h1 = Bridge.linkHandle(id0);
            long h2 = Bridge.linkHandle(def);
            try {
                return Bridge.object2(r, h0, h1, h2) == pos0 ? 1L : 0L;
            } finally {
                Reference.reachabilityFence(map);
                Reference.reachabilityFence(id0);
                Reference.reachabilityFence(def);
            }
        });

        // 19: ret_stored_str_boxed
        t[19] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_GET_PATH);
            return ((String) Bridge.call(r, Bridge.arg(id0), new Object[0])).length();
        });
        // 20: ret_stored_str_lane
        t[20] = timeLoop(n, () -> {
            int r = SymbolicCall.route(R_GET_PATH);
            long h0 = Bridge.linkHandle(id0);
            try {
                return ((String) Bridge.object0(r, h0)).length();
            } finally {
                Reference.reachabilityFence(id0);
            }
        });
        // 21: ret_new_obj_boxed
        t[21] = timeLoop(refN, () -> {
            int r = SymbolicCall.route(R_FROM_NS_PATH);
            return Bridge.call(r, null, new Object[] {Bridge.arg("probe"), Bridge.arg("y")}) != null ? 1L : 0L;
        });
        // 22: ret_new_obj_lane
        String ns = "probe", path = "y";
        t[22] = timeLoop(refN, () -> {
            int r = SymbolicCall.route(R_FROM_NS_PATH);
            long h0 = Bridge.linkHandle(ns);
            long h1 = Bridge.linkHandle(path);
            try {
                return Bridge.object2(r, 0L, h0, h1) != null ? 1L : 0L;
            } finally {
                Reference.reachabilityFence(ns);
                Reference.reachabilityFence(path);
            }
        });
        return t;
    }

    /** Regression checks for {@code Bridge.describe}, 8-slot {@code Lookup.recent}, and {@code SymbolicCall.route}. */
    static void checkFastPaths() throws Exception {
        check(Bridge.describe(Integer.valueOf(7)) == -1L, "describe Integer");
        check(Bridge.describe(Long.valueOf(7L)) == -2L, "describe Long");
        check(Bridge.describe(Double.valueOf(7.0)) == -3L, "describe Double");
        check(Bridge.describe(Float.valueOf(7.0f)) == -4L, "describe Float");
        check(Bridge.describe(Boolean.TRUE) == -5L, "describe Boolean");
        check(Bridge.describe(Short.valueOf((short) 7)) == -6L, "describe Short");
        check(Bridge.describe(Byte.valueOf((byte) 7)) == -7L, "describe Byte");
        check(Bridge.describe(Character.valueOf('a')) == -8L, "describe Character");

        // A non-box Number subclass must NOT be misclassified as a primitive box.
        java.math.BigInteger big = new java.math.BigInteger("12345678901234567890");
        check(Bridge.describe(big) == Bridge.MINT, "BigInteger must not be described as a primitive box");
        long bigId = Bridge.linkHandle(big);
        check(bigId > 0L && Bridge.describe(big) == bigId, "linked BigInteger describes as its handle");
        Reference.reachabilityFence(big);

        // 8 distinct objects cycle cleanly through Lookup.recent (slot 0 fast path + slots 1..7 move-to-front).
        Object[] eight = new Object[8];
        long[] ids = new long[8];
        for (int i = 0; i < 8; i++) {
            eight[i] = new Object();
            ids[i] = Bridge.linkHandle(eight[i]);
            check(ids[i] > 0L, "linkHandle positive");
        }
        // Repeat slot 0 hit and full 8-object cycle.
        check(Bridge.describe(eight[7]) == ids[7], "slot 0 repeat hit");
        for (int round = 0; round < 3; round++) {
            for (int i = 0; i < 8; i++) {
                check(Bridge.describe(eight[i]) == ids[i], "8-object recent cache round " + round + " slot " + i);
                check(Bridge.linkHandle(eight[i]) == ids[i], "8-object linkHandle round " + round + " slot " + i);
            }
        }
        Reference.reachabilityFence(eight);

        // SymbolicCall dispatch-thread fast path and worker-thread isolation.
        check(!SymbolicCall.parked(), "dispatch thread not parked");
        check(SymbolicCall.route(42) == 42, "dispatch route direct");
        try (var pool = java.util.concurrent.Executors.newSingleThreadExecutor()) {
            int workerRoute = pool.submit(() -> {
                if (SymbolicCall.parked()) return -1;
                return SymbolicCall.route(99);
            }).get();
            check(workerRoute == 99, "worker route direct");
        }
    }
}

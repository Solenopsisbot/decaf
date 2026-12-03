package decaf.rt;

import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.Reference;
import java.lang.ref.WeakReference;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.function.LongSupplier;

public final class BridgeProbe {
    static final int POS = 0, REGISTRY = 1, BUS = 2, LIST = 3;
    static final int UNKNOWN_INT = 4, UNKNOWN_REF = 5, IDENTIFIER = 6;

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
    private static final Object[] ROOTS = new Object[6];
    private static volatile long sink;

    static Object root(int index) {
        return ROOTS[index] = new Object();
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

    static void counted() {
        check(Bridge.invoke0(UNKNOWN_INT, 0L) == 0, "primitive counted placeholder");
        try {
            Bridge.object0(UNKNOWN_REF, 0L);
            throw new AssertionError("counted reference escaped");
        } catch (Refused expected) {
            check(expected.getMessage().contains("missingReference"), "counted reference provenance");
        }
    }

    static void checkLinkedRoutes(long[] ids) {
        check(Bridge.alias(POS, "net/minecraft/core/BlockPos") == POS, "declaration id changed");
        int alias = Bridge.alias(POS, "net/minecraft/core/Vec3i");
        check(alias != POS && alias == Bridge.alias(POS, "net/minecraft/core/Vec3i"), "alias id changed");
        check(Bridge.invoke0(alias, ids[0]) == 7, "alias altered host dispatch");
        RuntimeException refusal = Bridge.refuseConstructor(7, "java/util/ArrayList");
        check(refusal instanceof Refused && refusal.getMessage().contains("probe/ExternalChild#<init>()V"),
                "constructor refusal lost its provenance");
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
}

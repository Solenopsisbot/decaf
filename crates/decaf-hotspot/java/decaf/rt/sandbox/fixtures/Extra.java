package sandboxprobe;

import java.io.File;
import java.lang.ref.WeakReference;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;
import java.util.concurrent.locks.*;
import java.util.stream.*;

/** H6 re-check probes (cca8f8fe2): count-by-default breadth, declaration resolution, stage verdicts. */
public class Extra {
    // ---- count-by-default: pure / in-memory JDK types outside Audited ----
    public static String weakHashMap() { var m = new WeakHashMap<String, Integer>(); m.put("a", 1); return "" + m.get("a"); }
    public static String weakRef() { Object o = new Object(); return "" + (new WeakReference<>(o).get() == o); }
    public static String threadLocal() { ThreadLocal<String> t = ThreadLocal.withInitial(() -> "x"); return t.get(); }
    public static String threadLocalSub() { ThreadLocal<String> t = new ThreadLocal<>() { @Override protected String initialValue() { return "y"; } }; return t.get(); }
    public static String reentrantLock() { var l = new ReentrantLock(); l.lock(); try { return "" + l.isHeldByCurrentThread(); } finally { l.unlock(); } }
    public static String rwLock() { var l = new ReentrantReadWriteLock(); l.readLock().lock(); l.readLock().unlock(); return "ok"; }
    public static String bitSet() { var b = new BitSet(); b.set(3); b.set(5); return "" + b.cardinality(); }
    public static String iterableForEach() { Iterable<String> it = List.of("a", "b"); var sb = new StringBuilder(); it.forEach(sb::append); return sb.toString(); }
    public static String iterableLoop() { Iterable<String> it = List.of("a", "b"); var sb = new StringBuilder(); for (String s : it) sb.append(s); return sb.toString(); }
    public static String charSeq() { CharSequence cs = "abc"; return "" + cs.length() + cs.charAt(1); }
    public static String streamSupport() { return "" + StreamSupport.stream(List.of(1, 2, 3).spliterator(), false).count(); }
    public static String collectorsUnmod() { return "" + Stream.of(1, 2).collect(Collectors.toUnmodifiableList()).size(); }
    public static String collectorsAvg() { return "" + Stream.of(1, 2).collect(Collectors.averagingInt(i -> i)); }
    public static String atomicIntArray() { var a = new AtomicIntegerArray(3); a.incrementAndGet(1); return "" + a.get(1); }
    public static String atomicUpdate() { var a = new AtomicLong(1); return "" + a.updateAndGet(x -> x + 1); }
    public static String clq() { var d = new ConcurrentLinkedDeque<String>(); d.add("q"); return d.peekFirst(); }
    public static String skipList() { var m = new ConcurrentSkipListMap<String, Integer>(); m.put("b", 1); m.put("a", 2); return m.firstKey(); }
    public static String concurrentMapIface() { ConcurrentMap<String, Integer> m = new ConcurrentHashMap<>(); return "" + m.computeIfAbsent("k", k -> 7); }
    public static String longAdder() { var a = new LongAdder(); a.increment(); return "" + a.sum(); }
    public static String semaphore() { return "" + new Semaphore(1).tryAcquire(); }
    public static String julLogger() { return java.util.logging.Logger.getLogger("decaf.h6").getName(); }
    public static String decimalFormat() { return new java.text.DecimalFormat("0.00", java.text.DecimalFormatSymbols.getInstance(Locale.ROOT)).format(1.5); }
    public static String messageFormat() { return java.text.MessageFormat.format("{0}-{1}", "a", "b"); }
    public static String intSummary() { return "" + IntStream.of(1, 5, 2).summaryStatistics().getMax(); }
    public static String identityHash() { Object o = new Object(); return "" + (System.identityHashCode(o) == System.identityHashCode(o)); }
    public static String modifierStatic() throws Exception { return "" + java.lang.reflect.Modifier.isStatic(Extra.class.getDeclaredField("COUNTER").getModifiers()); }
    public static String classModifiers() { return "" + java.lang.reflect.Modifier.isPublic(Extra.class.getModifiers()); }
    public static String paramType() throws Exception { var t = (java.lang.reflect.ParameterizedType) Extra.class.getDeclaredField("NAMES").getGenericType(); return t.getActualTypeArguments()[0].getTypeName(); }
    public static String printStackTrace() { var w = new java.io.StringWriter(); new IllegalStateException("p").printStackTrace(new java.io.PrintWriter(w)); return "" + w.toString().startsWith("java.lang.IllegalStateException: p"); }
    public static String threadInterruptedFlag() { return "" + Thread.currentThread().isInterrupted(); }
    public static String threadStack() { return "" + (Thread.currentThread().getStackTrace().length > 0); }
    public static String uncheckedIo() { try { throw new java.io.UncheckedIOException(new java.io.IOException("u")); } catch (RuntimeException e) { return e.getMessage(); } }
    public static String indexOob() { try { throw new IndexOutOfBoundsException("i"); } catch (RuntimeException e) { return e.getMessage(); } }
    public static String numberFormatEx() { try { Integer.parseInt("x"); return "parsed"; } catch (NumberFormatException e) { return "nfe"; } }
    public static String arithmeticEx() { try { throw new ArithmeticException("a"); } catch (RuntimeException e) { return e.getMessage(); } }
    public static String propertiesLoad() throws Exception { var p = new Properties(); p.load(new java.io.StringReader("a=b")); return p.getProperty("a"); }
    public static String crc32() { var c = new java.util.zip.CRC32(); c.update(new byte[] {1, 2, 3}); return "" + c.getValue(); }
    public static String messageDigest() throws Exception { return "" + java.security.MessageDigest.getInstance("SHA-1").digest(new byte[] {1}).length; }
    public static String hexFormat() { return HexFormat.of().formatHex(new byte[] {10, 11}); }
    public static String stringFormat() { return String.format(Locale.ROOT, "%d-%s", 3, "x"); }
    public static String recordToString() { return new Pt(1, 2).toString(); }
    public static String enumValueOf() { return Hue.valueOf("RED").name() + Hue.values().length; }
    public static String spliteratorSub() {
        var sp = new Spliterators.AbstractSpliterator<Integer>(1, 0) { int n; @Override public boolean tryAdvance(java.util.function.Consumer<? super Integer> c) { if (n++ < 2) { c.accept(n); return true; } return false; } };
        return "" + StreamSupport.stream(sp, false).count();
    }
    public static String optionalChain() { return Optional.of(1).map(x -> x + 1).filter(x -> x > 1).map(String::valueOf).orElse("none"); }
    public static String timerTaskSub() { TimerTask t = new TimerTask() { @Override public void run() {} }; return "" + t.cancel(); }

    // ---- declaration resolution ----
    static final class MyIterable implements Iterable<String> {
        public Iterator<String> iterator() { return List.of("p", "q").iterator(); }
    }
    static final class MyIterableOverride implements Iterable<String> {
        public Iterator<String> iterator() { return List.of("p").iterator(); }
        @Override public void forEach(java.util.function.Consumer<? super String> c) { c.accept("override"); }
    }
    /** JDK default method, not overridden, called through the mod class (owner = mod). */
    public static String inheritedDefault() { var sb = new StringBuilder(); new MyIterable().forEach(sb::append); return sb.toString(); }
    /** Same, through the JDK interface (owner = java/lang/Iterable). */
    public static String inheritedDefaultViaIface() { Iterable<String> it = new MyIterable(); var sb = new StringBuilder(); it.forEach(sb::append); return sb.toString(); }
    /** Mod override of a JDK default method, through the JDK interface. */
    public static String overriddenDefaultViaIface() { Iterable<String> it = new MyIterableOverride(); var sb = new StringBuilder(); it.forEach(sb::append); return sb.toString(); }

    static class SafeFile extends File {
        SafeFile() { super("config/h6-safe.txt"); }
        @Override public boolean delete() { return false; }
    }
    /** Mod override of a MODEL'd JDK method (File.delete), via the JDK owner. */
    public static String overrideModelViaJdk() { File f = new SafeFile(); return "" + f.delete(); }
    /**
     * Inherited, not overridden: File.exists through a mod subclass. Counted on both runtimes
     * since review round 6 (R5-H6: only an exact-class File is answered).
     */
    static final class PlainFile extends File { PlainFile() { super("config/h6-missing.txt"); } }
    public static String inheritedModel() { return "" + new PlainFile().exists(); }

    static final class Worker extends Thread { Worker() { super("w"); } @Override public void run() {} }
    /** Inherited, not overridden: Thread.start through a mod subclass. */
    public static String inheritedStart() throws Exception { var w = new Worker(); w.start(); w.join(); return "joined"; }
    /** Static JDK method via a mod subclass owner (javac emits owner = Worker). */
    public static String inheritedStatic() throws Exception { Worker.sleep(0); return "slept"; }

    /** Generic bridge: mod narrows a JDK generic abstract method; called via the JDK supertype. */
    static final class Sub implements Flow.Subscriber<String> {
        String last = "none";
        public void onSubscribe(Flow.Subscription s) {}
        public void onNext(String item) { last = item; }
        public void onError(Throwable t) {}
        public void onComplete() {}
    }
    public static String bridgeViaJdk() { var s = new Sub(); Flow.Subscriber<String> f = s; f.onNext("bridged"); return s.last; }
    public static String bridgeViaMod() { var s = new Sub(); s.onNext("direct"); return s.last; }

    /** Covariant override of a COUNT'd JDK method, via the JDK owner (bridge in the mod class). */
    static final class Conn extends java.net.URLConnection {
        Conn() throws Exception { super(java.net.URI.create("http://localhost/").toURL()); }
        @Override public void connect() {}
        @Override public java.io.ByteArrayInputStream getInputStream() { return new java.io.ByteArrayInputStream(new byte[] {4}); }
    }
    public static String covariantViaJdk() throws Exception { java.net.URLConnection c = new Conn(); return "" + c.getInputStream().read(); }

    /** Abstract JDK method implemented by a mod, through a mod abstract intermediate. */
    static abstract class Base extends java.io.InputStream { }
    static final class Impl extends Base { @Override public int read() { return 6; } }
    public static String abstractViaMod() throws Exception { Base b = new Impl(); return "" + b.read(); }

    /** Mod intermediate overrides nothing; a JDK COUNT method is overridden further down. */
    static class MidConn extends java.net.URLConnection { MidConn() throws Exception { super(java.net.URI.create("http://localhost/").toURL()); } @Override public void connect() {} }
    static final class LeafConn extends MidConn { LeafConn() throws Exception { super(); } @Override public java.io.InputStream getInputStream() { return new java.io.ByteArrayInputStream(new byte[] {8}); } }
    public static String overrideBelowModOwner() throws Exception { MidConn c = new LeafConn(); return "" + c.getInputStream().read(); }

    /** Interface default resolution order: class C extends B(implements J) implements I(extends J, overrides m). */
    interface J extends Iterable<String> { }
    interface I extends J { @Override default void forEach(java.util.function.Consumer<? super String> c) { c.accept("I"); } }
    static class B implements J { public Iterator<String> iterator() { return List.of("J").iterator(); } }
    static final class C extends B implements I { }
    public static String maximallySpecific() { var sb = new StringBuilder(); new C().forEach(sb::append); return sb.toString(); }

    /** Mod executor through Executor (GUARD), mod receiver. */
    static class ModExec implements Executor { int runs; public void execute(Runnable r) { runs++; r.run(); } }
    public static String modExecViaIface() { var e = new ModExec(); Executor x = e; x.execute(() -> {}); return "" + e.runs; }
    /** Mod subclass of AbstractExecutorService (GUARD owner on its constructor). */
    static final class ModService extends AbstractExecutorService {
        public void shutdown() {} public List<Runnable> shutdownNow() { return List.of(); }
        public boolean isShutdown() { return false; } public boolean isTerminated() { return false; }
        public boolean awaitTermination(long t, TimeUnit u) { return true; }
        public void execute(Runnable r) { r.run(); }
    }
    public static String modServiceCtor() { var s = new ModService(); return "" + s.isShutdown(); }

    // ---- fields for reflection probes ----
    public static int COUNTER;
    public static List<String> NAMES = List.of();
    record Pt(int x, int y) {}
    enum Hue { RED, GREEN }

    // ---- stage verdicts (Driver.fabric: no-arg constructor, then the method) ----
    public void caughtTimerStage() { try { new java.util.Timer(); } catch (Throwable ignored) {} }
    public void caughtWeakMapStage() { try { new WeakHashMap<String, String>(); } catch (Throwable ignored) {} }
    public void uncheckedIoStage() { try { throw new java.io.UncheckedIOException(new java.io.IOException("x")); } catch (RuntimeException ignored) {} }
    public void threadLocalStage() { ThreadLocal.withInitial(() -> 1).get(); }
    public void okAfterRefusalStage() { COUNTER++; }
    public void caughtLoadLibraryStage() { try { System.loadLibrary("decaf_h6_none"); } catch (Throwable ignored) {} }
    public void caughtExecStage() { try { Runtime.getRuntime().exec(new String[] {"decaf-h6-no-such-program"}); } catch (Throwable ignored) {} }
    public void caughtHaltStage() { try { Runtime.getRuntime().halt(3); } catch (Throwable ignored) {} }

    // static twins: the interpreter's view of the same stage body
    public static String s_caughtTimerStage() { new Extra().caughtTimerStage(); return "completed"; }
    public static String s_caughtWeakMapStage() { new Extra().caughtWeakMapStage(); return "completed"; }
    public static String s_uncheckedIoStage() { new Extra().uncheckedIoStage(); return "completed"; }
    public static String s_threadLocalStage() { new Extra().threadLocalStage(); return "completed"; }
    public static String s_okAfterRefusalStage() { new Extra().okAfterRefusalStage(); return "completed"; }
    public static String s_caughtLoadLibraryStage() { new Extra().caughtLoadLibraryStage(); return "completed"; }
    public static String s_caughtExecStage() { new Extra().caughtExecStage(); return "completed"; }
    public static String s_caughtHaltStage() { new Extra().caughtHaltStage(); return "completed"; }
}

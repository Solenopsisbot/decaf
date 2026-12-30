//! Stage 1 unit & integration tests (`docs/hotspot/threads.md`):
//!
//! Runs in a dedicated child process (`DECAF_THREADS_STAGE1_CHILD=1`) with
//! `-Ddecaf.threads.test.hooks=1` so it owns a clean HotSpot JVM and verifies every Stage 1
//! invariant, including:
//! - Thread identity, `toString` + String fingerprint guards, and M19 file-epoch cleanliness
//! - M8 200-iteration join-before-epilogue probe
//! - B8(a), B8(b), B8(c), and M15 unified `ExecContext` isolation & inline-dependent Bridge refusal
//! - B1''' two-thread per-`ExecContext` `observed_by`, `allOf` vs `anyOf`, and M14/M18/M19
//!   non-merging timed waits
//! - B3, M12', M13', m17, and m20 attribution sets, shared JiJ, `@MixinMerged`, and superclass
//!   `<clinit>` + shared-base Mixin plugin hooks
//! - M21 deterministic cap, `commonPool` substitute observables (B2'b, B5, m9), UEH, and
//!   `getThreadFactory` identity.

use super::{Facts, State, active_session_id, ledger_for_session, try_install, with};
use horizon_native_java::StdHost;
use jni::objects::{JString, JValue};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn write_java(root: &Path, rel: &str, src: &str) -> PathBuf {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, src).unwrap();
    path
}

fn compile_jar(
    work: &Path,
    name: &str,
    sources: &[(&str, &str)],
    extra_cp: Option<&Path>,
) -> PathBuf {
    let src_dir = work.join(format!("{name}-src"));
    let cls_dir = work.join(format!("{name}-cls"));
    std::fs::create_dir_all(&cls_dir).unwrap();
    let mut paths = Vec::new();
    for (rel, content) in sources {
        paths.push(write_java(&src_dir, rel, content));
    }
    let mut cmd = Command::new("javac");
    cmd.args(["--release", "25", "-nowarn", "-d"]).arg(&cls_dir);
    if let Some(cp) = extra_cp {
        cmd.arg("-cp").arg(cp);
    }
    let out = cmd
        .args(&paths)
        .output()
        .expect("invoke javac for test jar");
    assert!(
        out.status.success(),
        "javac {name} failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let jar_path = work.join(format!("{name}.jar"));
    let file = std::fs::File::create(&jar_path).unwrap();
    let mut zip = ZipWriter::new(file);
    fn add_dir(base: &Path, dir: &Path, zip: &mut ZipWriter<std::fs::File>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                add_dir(base, &p, zip);
            } else if p.extension().and_then(|s| s.to_str()) == Some("class") {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                zip.start_file(&rel, SimpleFileOptions::default()).unwrap();
                zip.write_all(&std::fs::read(&p).unwrap()).unwrap();
            }
        }
    }
    add_dir(&cls_dir, &cls_dir, &mut zip);
    zip.finish().unwrap();
    jar_path
}

const MOD_IDENTITY_SRC: &str = r#"package testmod;

import java.io.*;
import java.text.MessageFormat;
import java.util.Formatter;
import java.util.Locale;
import java.util.StringJoiner;
import java.util.function.BiFunction;
import java.util.function.Consumer;
import java.util.function.Supplier;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.Function;
import java.util.logging.Level;
import java.util.logging.LogRecord;

public final class IdentityMod {
    public record Holder(Thread t) {}

    public static final class CustomThread extends Thread {
        public CustomThread() {
            super("custom-sub");
        }
        @Override
        public String toString() {
            return "my-custom-worker";
        }
    }

    static final class EqualThread extends Thread {
        static int callbacks;
        private final String initialized = new String("ready");
        @Override public int hashCode() { callbacks++; return initialized.length(); }
        @Override public boolean equals(Object other) { callbacks++; return other instanceof EqualThread; }
    }

    public static boolean independentMetadata() {
        Thread a = new EqualThread();
        Thread b = new EqualThread();
        if (EqualThread.callbacks != 0) throw new AssertionError("virtual call from Thread constructor");
        Thread.UncaughtExceptionHandler handler = (t, e) -> {};
        a.setDaemon(true);
        a.setName("named");
        a.setUncaughtExceptionHandler(handler);
        return a.isDaemon() && !b.isDaemon() && a.getName().equals("named")
                && a.getUncaughtExceptionHandler() == handler
                && b.getUncaughtExceptionHandler() != handler && EqualThread.callbacks == 0;
    }

    public static Thread retainedThread() {
        Thread thread = new Thread("prior-mod-name");
        thread.setUncaughtExceptionHandler((t, e) -> {});
        return thread;
    }
    public static boolean oldHandlerGone(Thread thread) {
        return thread.getUncaughtExceptionHandler() instanceof ThreadGroup;
    }
    public static String readRetained(Thread thread) { return thread.getName(); }

    public static boolean handler(boolean install) {
        Thread t = Thread.currentThread();
        if (!install) return t.getUncaughtExceptionHandler() instanceof ThreadGroup;
        Thread.UncaughtExceptionHandler handler = (thread, error) -> {};
        t.setUncaughtExceptionHandler(handler);
        return t.getUncaughtExceptionHandler() == handler;
    }

    public static void inlineRename() throws Exception {
        var executor = java.util.concurrent.Executors.newSingleThreadExecutor();
        try {
            executor.submit(() -> Thread.currentThread().setName("pool-job")).get();
        } catch (java.util.concurrent.ExecutionException expected) {
            // The placeholder for the missing worker can refuse.
        } finally {
            executor.shutdown();
        }
    }

    public static boolean inlineCaller(int mode) throws Exception {
        var executor = java.util.concurrent.Executors.newSingleThreadExecutor();
        Thread caller = Thread.currentThread();
        var priorHandler = caller.getUncaughtExceptionHandler();
        Supplier<Thread> current = Thread::currentThread;
        ThreadLocal<Thread> local = new ThreadLocal<>();
        local.set(caller);
        Object lock = new Object();
        try {
            synchronized (lock) {
                var task = executor.submit(() -> {
                    switch (mode) {
                        case 0 -> { return current.get() == caller; }
                        case 1 -> { return local.get() == caller; }
                        case 2 -> local.set(null);
                        case 3 -> local.remove();
                        case 4 -> { return Thread.holdsLock(lock); }
                        case 5 -> {
                            executor.execute(() -> {});
                            return java.util.concurrent.CompletableFuture.completedFuture(1)
                                    .thenApply(v -> current.get() == caller).join();
                        }
                        case 6 -> {
                            Supplier<Thread> read = local::get;
                            return read.get() == caller;
                        }
                        case 7 -> caller.setName("captured-caller");
                        case 8 -> caller.setUncaughtExceptionHandler((t, e) -> {});
                        case 9 -> { new Thread().isDaemon(); }
                        default -> throw new AssertionError(mode);
                    }
                    return false;
                });
                if (task.get()) return false;
            }
            return true;
        } finally {
            if (current.get() != caller || local.get() != caller || Thread.holdsLock(lock)
                    || !caller.getName().equals("main") || caller.getUncaughtExceptionHandler() != priorHandler) {
                throw new AssertionError("lost caller state in mode " + mode);
            }
            local.remove();
            executor.shutdown();
        }
    }

    public static void skippedCallback() throws Exception {
        var executor = java.util.concurrent.Executors.newSingleThreadExecutor();
        try { executor.invokeAny(List.of(() -> "callback")); }
        finally { executor.shutdown(); }
    }

    public static void stackInspection() { Thread.currentThread().getStackTrace(); }

    public static boolean dispatchIsDaemon() {
        return Thread.currentThread().isDaemon();
    }

    public static String dispatchName() {
        return Thread.currentThread().getName();
    }

    public static String dispatchSetAndGetName(String next) {
        Thread cur = Thread.currentThread();
        cur.setName(next);
        return cur.getName();
    }

    public static String namedThreadName() {
        Thread t = new Thread(() -> {}, "my-worker");
        return t.getName();
    }

    public static String customThreadToString() {
        return new CustomThread().toString();
    }

    public static long callGetId() { return Thread.currentThread().getId(); }
    public static long callThreadId() { return Thread.currentThread().threadId(); }
    public static long callJulLongThreadId() { return new LogRecord(Level.INFO, "hi").getLongThreadID(); }
    public static int callJulThreadId() { return new LogRecord(Level.INFO, "hi").getThreadID(); }
    public static String callUnnamedGetName() { return new Thread(() -> {}).getName(); }
    public static boolean callIsDaemonOn(Thread t) { return t.isDaemon(); }

    static class Parent extends Thread {}
    static final class LoaderThread extends Parent {
        int calls;
        @Override public ClassLoader getContextClassLoader() {
            if (++calls != 1) throw new AssertionError("virtual re-entry through super");
            return super.getContextClassLoader();
        }
    }
    static final class Direct extends Thread {
        @Override public ClassLoader getContextClassLoader() {
            Supplier<ClassLoader> getter = super::getContextClassLoader;
            return getter.get();
        }
    }

    static final class Sequence implements CharSequence {
        int conversions;
        public int length() { throw new AssertionError("speculative length"); }
        public char charAt(int i) { throw new AssertionError(); }
        public CharSequence subSequence(int i, int j) { throw new AssertionError(); }
        public String toString() { return "sequence" + ++conversions; }
    }
    static final class Ignoring extends PrintWriter {
        Object received;
        Ignoring() { super(new StringWriter()); }
        @Override public void print(Object value) { received = value; }
        @Override public PrintWriter format(String fmt, Object... args) { received = args; return this; }
        void viaSuper(Object value) { super.print(value); }
    }

    static final class LocalFormat extends MessageFormat {
        LocalFormat() { super("{0}"); }
    }

    static final class RecordingOutput implements Appendable {
        final StringBuilder events = new StringBuilder();
        final String source;
        RecordingOutput(String source) { this.source = source; }
        public Appendable append(char c) { events.append(c); return this; }
        public Appendable append(CharSequence cs) { events.append(cs); return this; }
        public Appendable append(CharSequence cs, int start, int end) {
            if (cs != source) throw new AssertionError("literal source identity changed");
            events.append("[").append(cs).append(",").append(start).append(",").append(end).append("]");
            return this;
        }
    }

    public static boolean formatControls() throws Exception {
        String pattern = new String("a%sb");
        RecordingOutput out = new RecordingOutput(pattern);
        new Formatter(out).format(pattern, "x");
        if (!"[a%sb,0,1]x[a%sb,3,4]".contentEquals(out.events)) throw new AssertionError(out.events);
        var method = String.class.getMethod("format", String.class, Object[].class);
        Object[] values = { "word" };
        Object[] args = { "%S", values };
        if (!"WORD".equals(method.invoke(null, args)) || args[1] != values || !"%S".equals(args[0])) return false;
        StringBuilder builder = new StringBuilder();
        Formatter fmt = new Formatter(builder);
        return Formatter.class.getMethod("format", String.class, Object[].class).invoke(fmt, args) == fmt
                && "WORD".contentEquals(builder);
    }

    public static String formattingParity() {
        Object[] words = new Object[2];
        words[0] = new Object() {
            public String toString() { words[1] = "two"; return "one"; }
        };
        words[1] = "old";
        String joined = String.format("%s-%s", words);
        StringBuffer text = new StringBuffer("prefix");
        new MessageFormat("={0}").format(new Object[] { text }, text, null);
        StringBuffer observed = new StringBuffer("start");
        Object watcher = new Object() {
            public String toString() { return observed.toString(); }
        };
        new MessageFormat(" {0}:{1}").format(new Object[] { "first", watcher }, observed, null);
        String type = "ok";
        try { String.format("%d", new StringBuilder("text")); }
        catch (java.util.IllegalFormatConversionException e) { type = e.getArgumentClass().getName(); }
        return joined + "|" + text + "|" + observed + "|" + type;
    }

    public static boolean liveArguments() {
        Object[] parts = { null, "old" };
        parts[0] = new Object() {
            public String toString() { parts[0] = "again"; parts[1] = 17; return "first"; }
        };
        // Explicit, relative, ordinary, numeric and escaped conversions share the same live vector.
        String got = String.format(Locale.ROOT, "%1$s:%<S:%2$04d:%%:%s:%d", parts);
        if (!got.equals("first:AGAIN:0017:%:again:17")) throw new AssertionError(got);

        parts[0] = (java.util.Formattable) (fmt, flags, width, precision) -> {
            parts[1] = "new";
            fmt.format("changed");
        };
        StringWriter output = new StringWriter();
        new PrintWriter(output).printf("%s/%s", parts);
        if (!"changed/new".equals(output.toString())) return false;

        Object[] numbers = { new Object() {
            public String toString() { throw new AssertionError("speculative conversion"); }
        } };
        try {
            String.format("%s %q", numbers);
            return false;
        } catch (java.util.UnknownFormatConversionException expected) {}
        try {
            "%2$s".formatted(numbers);
            return false;
        } catch (java.util.MissingFormatArgumentException expected) {
            if (!"%2$s".equals(expected.getFormatSpecifier())) return false;
        }
        try {
            new Formatter().format("%1$s%<d", new StringBuilder("x"));
            return false;
        } catch (java.util.IllegalFormatConversionException expected) {
            if (expected.getArgumentClass() != StringBuilder.class) return false;
        }

        StringBuffer text = new StringBuffer();
        Object[] live = { null, "old" };
        live[0] = new Object() {
            public String toString() { live[1] = text; return "new"; }
        };
        java.text.Format message = new MessageFormat("{0}/{1}");
        return message.format(live, text, null) == text && "new/new/".contentEquals(text);
    }

    public static boolean controls() {
        ClassLoader loader = Thread.currentThread().getContextClassLoader();
        Thread child = new LoaderThread();
        if (child.getContextClassLoader() != loader || new Direct().getContextClassLoader() != loader) {
            throw new AssertionError("wrong super context loader");
        }
        Sequence seq = new Sequence();
        StringJoiner joiner = new StringJoiner(",");
        Consumer<CharSequence> add = joiner::add;
        add.accept(seq);
        joiner.add(seq);
        if (!"sequence1,sequence2".equals(joiner.toString()) || seq.conversions != 2) return false;

        Object unused = new java.util.AbstractCollection<String>() {
            @Override public int size() { throw new AssertionError("speculative size"); }
            @Override public java.util.Iterator<String> iterator() { throw new AssertionError("speculative iteration"); }
        };
        Ignoring writer = new Ignoring();
        PrintWriter out = writer;
        out.print(unused);
        if (writer.received != unused) return false;
        Object[] args = { unused, Thread.currentThread() };
        out.printf("%s", args);
        if (writer.received != args) return false;
        Object[] sixtyFour = new Object[64];
        sixtyFour[63] = seq;
        if (!"sequence3".equals(String.format("%64$s", sixtyFour)) || sixtyFour[63] != seq) return false;
        String text = String.format(Locale.ROOT, "%3$s/%3$S/%4$04d/%5$b/%6$s",
                unused, Thread.currentThread(), seq, 17, false, new CustomThread());
        if (!text.equals("sequence4/SEQUENCE5/0017/false/my-custom-worker") || seq.conversions != 5) return false;
        java.text.FieldPosition field = new java.text.FieldPosition(MessageFormat.Field.ARGUMENT);
        StringBuffer existing = new StringBuffer("old");
        if (new MessageFormat("={0}").format(new Object[] { seq }, existing, field) != existing
                || !"old=sequence6".contentEquals(existing) || field.getBeginIndex() != 4
                || field.getEndIndex() != 13 || seq.conversions != 6) return false;
        java.util.Formattable custom = (fmt, flags, width, precision) -> fmt.format("custom");
        return "custom".equals("%s".formatted(custom));
    }

    public static final StringBuilder destination = new StringBuilder();
    public static final StringBuffer buffer = new StringBuffer();

    public static boolean observedProxy;
    public static String toStringCase(int which) throws Exception {
        Thread t = new Thread(() -> {}, "explicit-but-id-still-leaks");
        return switch (which) {
            case 0 -> t.toString();
            case 1 -> "x" + t;
            case 2 -> "" + List.of(t);
            case 3 -> String.valueOf(t);
            case 4 -> List.of(t).toString();
            case 5 -> Optional.of(t).toString();
            case 6 -> Arrays.toString(new Thread[] { t });
            case 7 -> String.format("%s", t);
            case 8 -> MessageFormat.format("{0}", t);
            case 9 -> Map.entry("k", t).toString();
            case 10 -> new AtomicReference<>(t).toString();
            case 11 -> ((Function<Object, String>) Object::toString).apply(t);
            case 12 -> ((Function<Object, String>) String::valueOf).apply(t);
            case 13 -> ((Function<Object, String>) Objects::toString).apply(t);
            case 14 -> new StringBuilder("a").insert(0, t).toString();
            case 15 -> new Holder(t).toString();
            case 16 -> String.format(Locale.ROOT, "%S", Thread.currentThread());
            case 17 -> "%.10S".formatted(List.of(t));
            case 18 -> {
                new Formatter(destination).format("%s", t);
                yield "" + destination.charAt(8);
            }
            case 19 -> {
                BiFunction<String, Object[], Formatter> format = new Formatter(destination)::format;
                format.apply("%1$S", new Thread[] { t });
                yield "" + destination.charAt(8);
            }
            case 20 -> ((BiFunction<String, Object[], String>) String::format).apply("%S", new Object[] { t });
            case 21 -> {
                Consumer<Object> append = destination::append;
                append.accept(t);
                yield "" + destination.charAt(8);
            }
            case 22 -> {
                new MessageFormat("{0}").format(new Object[] { t }, buffer, null);
                yield "" + buffer.charAt(8);
            }
            case 23 -> {
                new Ignoring().viaSuper(List.of(t));
                yield "unprotected super.print";
            }
            case 24 -> {
                StringWriter text = new StringWriter();
                new PrintWriter(text).printf(Locale.ROOT, "%S", List.of(t));
                yield "" + text.getBuffer().charAt(9);
            }
            case 25 -> {
                Consumer<Object> print = new PrintStream(new ByteArrayOutputStream())::println;
                print.accept(t);
                yield "unprotected println";
            }
            case 26 -> String.format("%s", new Object[65]);
            case 27 -> ((Function<Object[], String>) Arrays::deepToString).apply(new Object[] { t });
            case 28 -> {
                java.text.Format fmt = new MessageFormat("{0}");
                yield fmt.format(new Object[] { t });
            }
            case 29 -> {
                Object observer = new Object() {
                    @Override public String toString() {
                        if (!buffer.isEmpty()) throw new AssertionError("exposed an earlier argument");
                        return "ok";
                    }
                };
                new MessageFormat("{0}{1}").format(new Object[] { t, observer }, buffer, null);
                yield "unchecked mutable output";
            }
            case 30 -> new Thread() {
                @Override public String toString() { return super.toString(); }
            }.toString();
            case 31 -> {
                BiFunction<String, Object[], PrintWriter> format = new PrintWriter(new StringWriter())::format;
                format.apply("%s", new Object[] { new AtomicReference<>(t) });
                yield "unprotected PrintWriter::format";
            }
            case 32 -> {
                Object[] args = { null, "old" };
                args[0] = new Object() {
                    public String toString() { args[1] = t; return ""; }
                };
                new Formatter(destination).format("%s%S", args);
                yield "late Thread bypassed Formatter";
            }
            case 33 -> {
                Object[] args = { null, "old" };
                args[0] = new Object() {
                    public String toString() { args[1] = t; return ""; }
                };
                new MessageFormat("{0}{1}").format(args, buffer, null);
                yield "late Thread bypassed MessageFormat";
            }
            case 34 -> {
                MessageFormat message = new MessageFormat("{0}");
                message.setFormat(0, new java.text.Format() {
                    public StringBuffer format(Object arg, StringBuffer out, java.text.FieldPosition pos) {
                        throw new AssertionError("unsupported subformat executed");
                    }
                    public Object parseObject(String source, java.text.ParsePosition pos) { return null; }
                    public Object clone() { throw new AssertionError("speculative clone"); }
                });
                message.format(new Object[] { t }, buffer, null);
                yield "uncounted subformat";
            }
            case 35 -> {
                new LocalFormat().format(new Object[] { t }, buffer, null);
                yield "" + buffer.charAt(8);
            }
            case 36 -> {
                MessageFormat widened = new LocalFormat();
                widened.format(new Object[] { t }, buffer, null);
                yield "" + buffer.charAt(8);
            }
            case 37 -> new LocalFormat().format(new Object[] { t });
            case 38 -> ((Function<Object, String>) new LocalFormat()::format).apply(new Object[] { t });
            case 39, 40 -> {
                try {
                    if (which == 39) {
                        yield (String) String.class.getMethod("format", String.class, Object[].class)
                                .invoke(null, "%S", new Object[] { t });
                    }
                    Formatter.class.getMethod("format", String.class, Object[].class)
                            .invoke(new Formatter(destination), "%s", new Object[] { t });
                    yield "" + destination.charAt(8);
                } catch (java.lang.reflect.InvocationTargetException failure) {
                    if (failure.getCause() instanceof Error error) throw error;
                    throw failure;
                }
            }
            case 41, 42 -> {
                var fmt = new MessageFormat("{0}{1}");
                Object first = new Object() {
                    public String toString() {
                        fmt.setFormat(1, which == 41 ? new java.text.DecimalFormat("000",
                                java.text.DecimalFormatSymbols.getInstance(Locale.ROOT)) : new java.text.Format() {
                            public StringBuffer format(Object x, StringBuffer out, java.text.FieldPosition fp) {
                                observedProxy = true;
                                return out.append(x.getClass().getName());
                            }
                            public Object parseObject(String source, java.text.ParsePosition position) { return null; }
                        });
                        return "x";
                    }
                };
                yield fmt.format(new Object[] { first, 7 }, buffer, null).toString();
            }
            default -> throw new IllegalArgumentException("bad case " + which);
        };
    }

    public static Thread constructThreadViaNew() {
        return new Thread(() -> {});
    }
}
"#;

const MOD_LOGGING_SRC: &str = r#"package testmod;

import java.util.function.Function;
import java.util.function.Supplier;
import org.apache.logging.log4j.message.Message;
import org.apache.logging.log4j.message.ParameterizedMessage;
import org.apache.logging.log4j.util.StringBuilderFormattable;

public final class LoggingMod {
    public static final StringBuilder destination = new StringBuilder();

    private static String viaHandle(ParameterizedMessage message, boolean reflect) throws Throwable {
        var lookup = java.lang.invoke.MethodHandles.lookup();
        var type = java.lang.invoke.MethodType.methodType(String.class);
        var handle = reflect
                ? lookup.unreflect(ParameterizedMessage.class.getMethod("getFormattedMessage"))
                : lookup.findVirtual(ParameterizedMessage.class, "getFormattedMessage", type);
        return reflect ? (String) handle.bindTo(message).invokeExact() : (String) handle.invokeExact(message);
    }

    public static boolean controls() throws Throwable {
        for (boolean reflect : new boolean[] {false, true}) {
            if (!"hello 7".equals(viaHandle(new ParameterizedMessage("hello {}", 7), reflect))) return false;
        }
        StringBuilder output = new StringBuilder("old");
        StringBuilderFormattable custom = builder -> {
            if (builder != output) throw new AssertionError("substituted a custom output");
            builder.append("!");
        };
        custom.formatTo(output);
        new ParameterizedMessage("{}", "ok").formatTo(output);
        if (!"old!ok".contentEquals(output)) return false;
        StringBuilder live = new StringBuilder("old");
        Object watcher = new Object() {
            public String toString() { return live.toString(); }
        };
        new ParameterizedMessage("={}", watcher).formatTo(live);
        return "old=old=".contentEquals(live);
    }

    public static char seen = '?';
    public static String toStringCase(int which) throws Throwable {
        Message m = new ParameterizedMessage("{}", Thread.currentThread());
        return switch (which) {
            case 0 -> m.getFormattedMessage();
            case 1 -> ((Function<Message, String>) Message::getFormattedMessage).apply(m);
            case 2 -> ((Supplier<String>) m::getFormattedMessage).get();
            case 3 -> {
                ((StringBuilderFormattable) m).formatTo(destination);
                yield "" + destination.charAt(8);
            }
            case 4, 5, 6, 7, 8, 9, 10 -> {
                StringBuilderFormattable observer = builder -> {
                    seen = builder.charAt(8);
                    if (which < 6) builder.setLength(0);
                };
                ParameterizedMessage message = new ParameterizedMessage("{}{}", Thread.currentThread(), observer);
                if (which >= 9) yield viaHandle(message, which == 10);
                if (which == 8) yield ((Supplier<String>) message::getFormattedMessage).get();
                if ((which & 1) == 0) yield ((Message) message).getFormattedMessage();
                message.formatTo(destination);
                yield "" + seen;
            }
            default -> throw new AssertionError();
        };
    }
}
"#;

const MIXIN_STUBS_SRC: &str = r#"package org.spongepowered.asm.mixin.extensibility;

import java.util.List;
import java.util.Set;

public interface IMixinConfigPlugin {
    void onLoad(String mixinPackage);
    String getRefMapperConfig();
    boolean shouldApplyMixin(String targetClassName, String mixinClassName);
    void acceptTargets(Set<String> myTargets, Set<String> otherTargets);
    List<String> getMixins();
}
"#;

const MIXIN_MERGED_STUB_SRC: &str = r#"package org.spongepowered.asm.mixin.transformer.meta;

import java.lang.annotation.Retention;
import java.lang.annotation.RetentionPolicy;

@Retention(RetentionPolicy.RUNTIME)
public @interface MixinMerged {
    String mixin();
}
"#;

const SHARED_PLUGIN_BASE_SRC: &str = r#"package pluginlib;

import java.util.List;
import java.util.Set;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;

public abstract class AbstractSharedPlugin implements IMixinConfigPlugin {
    public static Thread clinitThread;
    public static Thread lastOnLoadThread;

    static {
        clinitThread = new Thread(() -> {}, "plugin-clinit-thread");
    }

    @Override
    public void onLoad(String mixinPackage) {
        lastOnLoadThread = new Thread(() -> {}, "plugin-onload-" + mixinPackage);
    }

    @Override public String getRefMapperConfig() { return null; }
    @Override public boolean shouldApplyMixin(String t, String m) { return true; }
    @Override public void acceptTargets(Set<String> a, Set<String> b) {}
    @Override public List<String> getMixins() { return null; }
}
"#;

const PLUGIN_MOD1_SRC: &str = r#"package pluginmod1;
public final class Mod1Plugin extends pluginlib.AbstractSharedPlugin {}
"#;

const PLUGIN_MOD2_SRC: &str = r#"package pluginmod2;
public final class Mod2Plugin extends pluginlib.AbstractSharedPlugin {}
"#;

const MIXIN_MERGED_TARGET_SRC: &str = r#"package targetmod;

import org.spongepowered.asm.mixin.transformer.meta.MixinMerged;

public final class WovenTarget {
    @MixinMerged(mixin = "com.example.mixinmod.InjectedMixin")
    public static Thread injectedConstruct() {
        return new Thread(() -> {}, "mixin-injected-thread");
    }

    @MixinMerged(mixin = "com.example.mixinmod.InjectedMixin")
    public static java.util.function.Supplier<Thread> deferred() { return Thread::new; }

    public static Thread ordinary() { return new Thread(); }
    public static void through(Runnable work) { work.run(); }
}
"#;

const STAGE1_PROBE: &str = r#"package decaf.rt.sandbox;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.Refused;
import decaf.rt.mixin.Counted;
import java.lang.reflect.Method;
import java.util.List;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.ForkJoinPool;
import java.util.concurrent.ForkJoinWorkerThread;
import java.util.concurrent.Future;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

public final class Stage1Probe {
    /** Stands in for a class defined from a nested JiJ jar that two root mods ship (M13'). */
    static final class JijHelper {}

    private static void check(boolean cond, String msg) {
        if (!cond) throw new AssertionError(msg);
    }

    static Thread retained;
    public static String checkHandler(String jar, String facts, boolean install) throws Exception {
        Driver.open(new String[] { jar }, facts);
        Class<?> mod = Class.forName("testmod.IdentityMod", true, Driver.loader);
        check((boolean) mod.getMethod("handler", boolean.class).invoke(null, install),
                "rewritten handler crossed a session boundary");
        check(Thread.currentThread().getUncaughtExceptionHandler() instanceof ThreadGroup,
                "mod handler escaped onto the host attachment");
        check(Counted.total() == 0, "handler probe must be exact");
        if (install) {
            retained = (Thread) mod.getMethod("retainedThread").invoke(null);
            mod.getMethod("skippedCallback").invoke(null);
        } else {
            check((boolean) mod.getMethod("oldHandlerGone", Thread.class).invoke(null, retained),
                    "retained thread handler leaked across reinstall");
            try {
                mod.getMethod("readRetained", Thread.class).invoke(null, retained);
                throw new AssertionError("stale thread name was exact after reinstall");
            } catch (java.lang.reflect.InvocationTargetException e) {
                if (!(e.getCause() instanceof Refused)) throw e;
            }
            check(Counted.total() == 1, "stale name must count once");
        }
        return "OK";
    }

    public static String testInlineCaller() throws Exception {
        Class<?> mod = Class.forName("testmod.IdentityMod", true, Driver.loader);
        for (int mode = 0; mode <= 9; mode++) {
            long prior = Counted.total();
            try {
                check((boolean) mod.getMethod("inlineCaller", int.class).invoke(null, mode),
                        "inline caller identity or state escaped in mode " + mode);
            } catch (java.lang.reflect.InvocationTargetException wrapped) {
                Throwable cause = wrapped.getCause();
                if (!(cause instanceof java.util.concurrent.ExecutionException)) throw new AssertionError("inline " + mode + ": " + cause);
                cause = cause.getCause();
                if (cause instanceof java.util.concurrent.CompletionException) cause = cause.getCause();
                if (!(cause instanceof Refused)) throw new AssertionError("inline task " + mode + ": " + cause);
            }
            check(Counted.total() == prior + 1, "inline observation must count once in mode " + mode);
        }

        return "OK";
    }

    /** 1. Identity & toString fingerprint tests via rewritten ModClassLoader classes. */
    public static String testIdentityAndToString(String identityJar, String factsPath) throws Exception {
        Driver.open(new String[] { identityJar }, factsPath);
        // A Fabric server launch says its side (Entrypoints.open): only then is the dispatch
        // thread's "main" exact (B1/M1, fail closed).
        decaf.rt.Bridge.setDispatchSide("SERVER");
        Class<?> mod = Class.forName("testmod.IdentityMod", true, Driver.loader);

        long beforeIdentity = Counted.total();
        check((boolean) mod.getMethod("independentMetadata").invoke(null),
                "distinct equal threads shared metadata or called virtual methods");
        check(Counted.total() == beforeIdentity, "identity probe must be exact");
        ModThreads.countThreadProtocol("java/util/concurrent/ExecutorService", "invokeAny",
                "(Ljava/util/Collection;)Ljava/lang/Object;");
        check(Counted.total() == beforeIdentity + 1, "protocol-only observation must count");
        // Exact dispatch identity (M23, m8, m18)
        check(!(boolean) mod.getMethod("dispatchIsDaemon").invoke(null), "dispatch isDaemon must be false");
        check("main".equals(mod.getMethod("dispatchName").invoke(null)), "dispatch getName must be main");

        long beforeInline = Counted.total();
        mod.getMethod("inlineRename").invoke(null);
        check("main".equals(Thread.currentThread().getName()) && Counted.total() == beforeInline + 1,
                "inline worker changed dispatch identity or escaped accounting");
        try {
            mod.getMethod("stackInspection").invoke(null);
        } catch (java.lang.reflect.InvocationTargetException e) {
            if (!(e.getCause() instanceof Refused)) throw e;
        }
        check(Counted.total() == beforeInline + 2, "stack inspection must count exactly once");
        // A preLaunch rename cannot survive the client game transition.
        decaf.rt.Bridge.setDispatchSide("CLIENT");
        check("plugin".equals(mod.getMethod("dispatchSetAndGetName", String.class).invoke(null, "plugin")),
                "active rename should be visible");
        ModThreads.enterFabricPhase("main");
        // B1/M1: on a client launch (MC 26.3 renames the thread "Render thread") and on a
        // session that never says its side (NeoForge: modloading-worker-N), the dispatch
        // thread's getName() must COUNT and refuse; back to SERVER it is exact again.
        for (String side : new String[] { "CLIENT", null }) {
            decaf.rt.Bridge.setDispatchSide(side);
            long cBeforeSide = Counted.total();
            boolean sideRefused = false;
            try {
                mod.getMethod("dispatchName").invoke(null);
            } catch (java.lang.reflect.InvocationTargetException ite) {
                sideRefused = ite.getCause() instanceof Refused;
            }
            check(sideRefused && Counted.total() == cBeforeSide + 1, "dispatch getName must count off a server launch: " + side);
        }
        check("main".equals(mod.getMethod("dispatchSetAndGetName", String.class).invoke(null, "main")),
                "restore dispatch name");
        decaf.rt.Bridge.setDispatchSide("SERVER");
        check("main".equals(mod.getMethod("dispatchName").invoke(null)), "dispatch getName exact again on SERVER");
        check("my-worker".equals(mod.getMethod("namedThreadName").invoke(null)), "explicit name must be exact");
        check("my-custom-worker".equals(mod.getMethod("customThreadToString").invoke(null)),
                "mod Thread subclass overriding toString must stay exact");

        // Exact setName on dispatch, then restore to main
        check("renamed-main".equals(mod.getMethod("dispatchSetAndGetName", String.class).invoke(null, "renamed-main")),
                "setName on dispatch must be exact");
        check("main".equals(mod.getMethod("dispatchSetAndGetName", String.class).invoke(null, "main")),
                "restore dispatch name to main");

        long beforeCounted = Counted.total();
        // getId, threadId, JUL getLongThreadID all COUNT (file-inert)
        mod.getMethod("callGetId").invoke(null);
        check(Counted.total() == beforeCounted + 1, "getId must count once");
        mod.getMethod("callThreadId").invoke(null);
        check(Counted.total() == beforeCounted + 2, "threadId must count once");
        mod.getMethod("callJulLongThreadId").invoke(null);
        check(Counted.total() == beforeCounted + 3, "JUL getLongThreadID must count once");
        mod.getMethod("callJulThreadId").invoke(null);
        check(Counted.total() == beforeCounted + 4, "JUL getThreadID must count once");

        // Unregistered thread isDaemon() must fail closed (COUNT, B2'a)
        Thread unregistered = new Thread(() -> {});
        long cBeforeUnreg = Counted.total();
        boolean unregResult = (boolean) mod.getMethod("callIsDaemonOn", Thread.class).invoke(null, unregistered);
        check(!unregResult && Counted.total() == cBeforeUnreg + 1, "unregistered isDaemon must count");

        // Unnamed Thread-N getName() must COUNT and throw String placeholder Refused
        long cBeforeUnnamed = Counted.total();
        boolean unnamedRefused = false;
        try {
            mod.getMethod("callUnnamedGetName").invoke(null);
        } catch (java.lang.reflect.InvocationTargetException ite) {
            unnamedRefused = ite.getCause() instanceof Refused;
        }
        check(unnamedRefused && Counted.total() == cBeforeUnnamed + 1, "unnamed getName must count and refuse");

        long beforeControls = Counted.total();
        String parity = (String) mod.getMethod("formattingParity").invoke(null);
        check("one-two|prefix=prefix=|start first:start first:|java.lang.StringBuilder".equals(parity),
                "formatting diverged from JDK 25: " + parity);
        check((boolean) mod.getMethod("liveArguments").invoke(null) && Counted.total() == beforeControls,
                "live formatter arguments, typed exceptions and buffer aliases must stay exact");
        check((boolean) mod.getMethod("controls").invoke(null) && Counted.total() == beforeControls,
                "special dispatch, ignored arguments, custom conversions and overrides must stay exact");
        check((boolean) mod.getMethod("formatControls").invoke(null) && Counted.total() == beforeControls,
                "literal slices and ordinary reflective formatting must stay exact");
        checkStringCases(mod, 43);
        check(!mod.getField("observedProxy").getBoolean(null), "late subformat received a proxy");
        check(((StringBuilder) mod.getField("destination").get(null)).isEmpty(), "builder leaked thread text");
        check(((StringBuffer) mod.getField("buffer").get(null)).isEmpty(), "buffer leaked thread text");
        if (Boolean.getBoolean("decaf.test.mixin.service")) {
            Class<?> logging = Class.forName("testmod.LoggingMod", true, Driver.loader);
            long c0 = Counted.total();
            check((boolean) logging.getMethod("controls").invoke(null) && Counted.total() == c0,
                    "ordinary Log4j and custom formatTo must stay exact");
            checkStringCases(logging, 11);
            check(logging.getField("seen").getChar(null) == '?', "Log4j callback received unchecked thread text");
            check(((StringBuilder) logging.getField("destination").get(null)).isEmpty(), "Log4j leaked thread text");
        }
        return "OK";
    }

    private static void checkStringCases(Class<?> mod, int cases) throws Exception {
        Method toStringCase = mod.getMethod("toStringCase", int.class);
        for (int i = 0; i < cases; i++) {
            long c0 = Counted.total();
            boolean refused = false;
            try {
                toStringCase.invoke(null, i);
            } catch (java.lang.reflect.InvocationTargetException ite) {
                refused = ite.getCause() instanceof Refused;
            }
            check(refused && Counted.total() == c0 + 1,
                    mod.getName() + ".toStringCase(" + i + ") must count once and refuse (refused=" + refused
                            + ", delta=" + (Counted.total() - c0) + ")");
        }
    }

    /** A synchronous dependent sees the outcome before join's epilogue wait can hide a late write. */
    private static void checkCompletionOrder() throws Exception {
        AtomicReference<Runnable> deferred = new AtomicReference<>();
        CompletableFuture<Integer> pending =
                ModThreads.supplyAsyncForTest(() -> 42, deferred::set, "mod/m8/Main");
        Method lookup = ModThreads.class.getDeclaredMethod("lookupFutureTask", Object.class);
        lookup.setAccessible(true);
        ModThreads.TrackedTask task = (ModThreads.TrackedTask) lookup.invoke(null, pending);
        check(task != null && !pending.isDone(), "expected a tracked, deferred task");
        CompletableFuture<Boolean> observed = pending.thenApply(v -> task.outcome.get() != null);
        deferred.get().run();
        check(observed.join(), "M8: dependent saw completed future before TaskOutcome");
        ModThreads.cfJoinForTest(pending);
    }

    /** 2. M8: 200-iteration tight join-before-epilogue probe. */
    public static String testJoinBeforeEpilogueM8() throws Exception {
        ModThreads.pushDispatchOrigin("m8-mod", "main");
        checkCompletionOrder();
        ThreadPoolExecutor pool = ModThreads.newSupervisedPoolForTest(
                2, 2, 60L, TimeUnit.SECONDS, new LinkedBlockingQueue<>(),
                Executors.defaultThreadFactory(), null, "mod/m8/Main");
        try {
            for (int iter = 0; iter < 200; iter++) {
                long cBefore = Counted.total();
                int rBefore = Boundary.refusalCount();
                final int idx = iter;
                CompletableFuture<Integer> cf = ModThreads.supplyAsyncForTest(() -> {
                    Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                    Boundary.logRaised("m8-refusal-" + idx);
                    return idx;
                }, pool, "mod/m8/Main");
                int out = ModThreads.cfJoinForTest(cf);
                check(out == idx, "m8 return mismatch");
                long cAfter = Counted.total();
                int rAfter = Boundary.refusalCount();
                check(cAfter == cBefore + 1,
                        "M8 iter " + idx + " missed counted snapshot: before=" + cBefore + " after=" + cAfter);
                check(rAfter == rBefore + 1 && ("m8-refusal-" + idx).equals(Boundary.refusalAt(rBefore)),
                        "M8 iter " + idx + " missed refusal snapshot");
            }
            return "OK";
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }

    private static ModThreads.TrackedTask tracked(Future<?> f) throws Exception {
        Method lookup = ModThreads.class.getDeclaredMethod("lookupFutureTask", Object.class);
        lookup.setAccessible(true);
        return (ModThreads.TrackedTask) lookup.invoke(null, f);
    }

    // A regression in an untimed observer must fail a bounded harness wait, not hang the suite.
    private static void bounded(ThreadPoolExecutor one, String label, java.util.concurrent.Callable<Void> test)
            throws Exception {
        Future<Void> probe = ModThreads.submitForTest(one, test, "mod/b8/Main");
        try {
            probe.get(5, TimeUnit.SECONDS);
        } catch (Exception failure) {
            throw new AssertionError(label + ": " + failure, failure);
        }
        ModThreads.getForTest(probe);
    }

    // Exercise the same wrapper without registering deliberately failed windows as session work.
    private static void checkFailedWindows() throws Exception {
        Method run = ModThreads.class.getDeclaredMethod("runInTaskWindow",
                ModThreads.TrackedTask.class, Runnable.class);
        Method context = ModThreads.class.getDeclaredMethod("currentExecContextIdNative");
        run.setAccessible(true);
        context.setAccessible(true);
        Object before = context.invoke(null);
        for (boolean enter : new boolean[] { true, false }) {
            // Force entry failure with a null origin. For exit failure deliberately consume
            // the real native frame early so the wrapper cannot obtain a second snapshot.
            var sid = ModThreads.class.getDeclaredField("currentSessionId");
            sid.setAccessible(true);
            var exit = ModThreads.class.getDeclaredMethod("exitTaskWindowNative", long.class, long.class);
            exit.setAccessible(true);
            ModThreads.TrackedTask task = new ModThreads.TrackedTask(sid.getLong(null), Long.MAX_VALUE,
                    enter ? null : ModThreads.resolveOrigin(null), List.of(), false);
            AtomicInteger calls = new AtomicInteger();
            try {
                run.invoke(null, task, (Runnable) () -> {
                    calls.incrementAndGet();
                    try { exit.invoke(null, task.sessionId, task.taskId); }
                    catch (ReflectiveOperationException e) { throw new AssertionError(e); }
                });
                throw new AssertionError("missing task window failure");
            } catch (java.lang.reflect.InvocationTargetException expected) {
                check(enter ? expected.getCause() instanceof NullPointerException
                        : expected.getCause() instanceof IllegalStateException, "unexpected window failure " + expected);
            }
            check(calls.get() == (enter ? 0 : 1) && task.epilogueDone.getCount() == 0
                    && task.outcome.get() == null && !task.completedObserved.get(), "failed window certified");
            check(!ModThreads.inTaskWindow() && before.equals(context.invoke(null)), "leaked task frame");
        }
    }

    private static void checkTerminalEdges(ThreadPoolExecutor one) throws Exception {
        checkFailedWindows();
        Future<?> failedTask = ModThreads.submitForTest(one, () -> {
            Boundary.logRaised("failed-callable");
            throw new IllegalArgumentException("callable");
        }, "mod/b8/Main");
        bounded(one, "exceptional get", () -> {
            int r = Boundary.refusalCount();
            try {
                ModThreads.getForTest(failedTask);
                throw new AssertionError("missing callable exception");
            } catch (java.util.concurrent.ExecutionException expected) {
                check(expected.getCause() instanceof IllegalArgumentException
                        && tracked(failedTask).completedObserved.get() && Boundary.refusalCount() == r + 1
                        && "failed-callable".equals(Boundary.refusalAt(r)), "exceptional get lost effects");
            }
            return null;
        });
        bounded(one, "skipped callbacks", () -> {
            IllegalStateException boom = new IllegalStateException("upstream");
            CompletableFuture<Integer> failed = ModThreads.supplyAsyncForTest(() -> {
                Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                Boundary.logRaised("failed-upstream");
                throw boom;
            }, Runnable::run, "mod/b8/Main");
            CompletableFuture<Integer> apply = ModThreads.thenApplyForTest(failed,
                    v -> { throw new AssertionError("thenApply ran"); }, "mod/b8/Main");
            CompletableFuture<Void> accept = ModThreads.thenAcceptForTest(apply,
                    v -> { throw new AssertionError("thenAccept ran"); }, "mod/b8/Main");
            long c = Counted.total();
            int r = Boundary.refusalCount();
            try {
                ModThreads.cfJoinForTest(accept);
                throw new AssertionError("missing exceptional join");
            } catch (java.util.concurrent.CompletionException expected) {
                check(expected.getCause() == boom, "join lost upstream cause");
            }
            check(tracked(apply).completedObserved.get() && tracked(accept).completedObserved.get()
                    && tracked(failed).completedObserved.get(), "exceptional chain not observed");
            check(Counted.total() == c + 1 && Boundary.refusalCount() == r + 1
                    && "failed-upstream".equals(Boundary.refusalAt(r)), "exceptional join lost effects");
            try {
                ModThreads.getForTest(failed);
                throw new AssertionError("missing exceptional get");
            } catch (java.util.concurrent.ExecutionException expected) {
                check(expected.getCause() == boom, "get lost upstream cause");
            }
            check(Counted.total() == c + 1 && Boundary.refusalCount() == r + 1, "exception double merge");
            return null;
        });
        bounded(one, "queued cancellation", () -> {
            // This probe occupies the only worker, so this FutureTask cannot have entered.
            Future<?> queued = ModThreads.submitForTest(one, () -> {
                throw new AssertionError("cancelled task ran");
            }, "mod/b8/Main");
            check(queued.cancel(false), "cancel queued task");
            try {
                ModThreads.getForTest(queued);
                throw new AssertionError("missing cancellation");
            } catch (java.util.concurrent.CancellationException expected) {
                check(tracked(queued).completedObserved.get(), "queued cancellation not observed");
            }
            AtomicReference<Runnable> held = new AtomicReference<>();
            CompletableFuture<Integer> f = ModThreads.supplyAsyncForTest(() -> 1, held::set, "mod/b8/Main");
            CompletableFuture<Void> cancelled = ModThreads.allOfForTest(f);
            check(cancelled.cancel(false), "cancel allOf");
            try {
                ModThreads.cfJoinForTest(cancelled);
                throw new AssertionError("missing allOf cancellation");
            } catch (java.util.concurrent.CancellationException expected) {
                check(!tracked(f).completedObserved.get(), "cancelled allOf observed pending input");
            }
            held.get().run();
            ModThreads.cfJoinForTest(f);
            CompletableFuture<Integer> skipped = ModThreads.supplyAsyncForTest(
                    () -> { throw new AssertionError("cancelled supplier ran"); }, held::set, "mod/b8/Main");
            check(skipped.cancel(false), "cancel supplier");
            try {
                ModThreads.cfJoinForTest(skipped);
                throw new AssertionError("missing supplier cancellation");
            } catch (java.util.concurrent.CancellationException expected) {
                check(tracked(skipped).completedObserved.get(), "skipped supplier not observed");
            }
            held.get().run();
            check(tracked(skipped).outcome.get() == null, "cancelled supplier published an outcome");
            return null;
        });
        bounded(one, "running cancellation", () -> {
            // An isolated record lets us verify the unjoined classification without poisoning
            // this fixture's clean session. Cancel while the actual function window is active.
            CompletableFuture<Void> cf = new CompletableFuture<>();
            ModThreads.TrackedTask task = new ModThreads.TrackedTask(
                    tracked(failedTask).sessionId, Long.MAX_VALUE - 1,
                    ModThreads.resolveOrigin(null), List.of(), false);
            Method register = ModThreads.class.getDeclaredMethod("registerFutureTask",
                    Object.class, ModThreads.TrackedTask.class);
            Method run = ModThreads.class.getDeclaredMethod("runInTaskWindow",
                    ModThreads.TrackedTask.class, Runnable.class);
            register.setAccessible(true);
            run.setAccessible(true);
            register.invoke(null, cf, task);
            int r = Boundary.refusalCount();
            run.invoke(null, task, (Runnable) () -> {
                check(cf.cancel(false), "running cancellation failed");
                try {
                    ModThreads.cfJoinForTest(cf);
                    throw new AssertionError("missing running cancellation");
                } catch (java.util.concurrent.CancellationException expected) {
                    check(!task.completedObserved.get(), "running body certified by cancellation");
                }
                Boundary.logRaised("after-cancel");
            });
            try {
                ModThreads.getForTest(cf);
                throw new AssertionError("missing subsequent cancellation");
            } catch (java.util.concurrent.CancellationException expected) {
                check(task.outcome.get() != null && !task.completedObserved.get()
                        && Boundary.refusalCount() == r, "cancelled get acquired late effects");
            }
            return null;
        });
        for (boolean aggregate : new boolean[] { false, true }) {
            bounded(one, "interrupted get allOf=" + aggregate, () -> {
                AtomicReference<Runnable> held = new AtomicReference<>();
                CompletableFuture<Integer> f = ModThreads.supplyAsyncForTest(() -> {
                    Boundary.logRaised("after-interrupt");
                    return 1;
                }, held::set, "mod/b8/Main");
                Future<?> wait = aggregate ? ModThreads.allOfForTest(f) : f;
                int r = Boundary.refusalCount();
                Thread.currentThread().interrupt();
                try {
                    ModThreads.getForTest(wait);
                    throw new AssertionError("interrupted get returned");
                } catch (InterruptedException expected) {
                    check(!Thread.interrupted(), "get did not consume interrupt per JDK");
                }
                check(!tracked(wait).completedObserved.get() && !tracked(f).completedObserved.get(),
                        "interrupted get certified completion");
                long c = Counted.total();
                check(!ModThreads.isDoneForTest(f) && Counted.total() == c + 1, "interrupted poll free");
                held.get().run();
                check(Boundary.refusalCount() == r, "interrupted edge merged refusal");
                ModThreads.getForTest(wait);
                check(Boundary.refusalCount() == r + 1, "completed get lost refusal");
                return null;
            });
        }
    }

    private static void checkObservationGraph(ThreadPoolExecutor one) throws Exception {
        bounded(one, "snapshot at submission", () -> {
            CompletableFuture<Integer> f = ModThreads.supplyAsyncForTest(() -> 7, Runnable::run, "mod/b8/Main");
            AtomicReference<Runnable> held = new AtomicReference<>();
            CompletableFuture<Long> early = ModThreads.supplyAsyncForTest(() -> {
                ModThreads.isDoneForTest(f);
                return Counted.total();
            }, held::set, "mod/b8/Main");
            ModThreads.cfJoinForTest(f);
            held.get().run();
            check(ModThreads.cfJoinForTest(early) == 1, "observation after submission leaked into task");
            return null;
        });
        bounded(one, "overlapping merges", () -> {
            CompletableFuture<Integer> leaf = ModThreads.supplyAsyncForTest(() -> {
                Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                Boundary.logRaised("shared");
                return 7;
            }, Runnable::run, "mod/b8/Main");
            CompletableFuture<Integer> left = ModThreads.supplyAsyncForTest(() -> {
                Boundary.logRaised("before");
                int v = ModThreads.cfJoinForTest(leaf);
                Boundary.logRaised("after");
                return v;
            }, Runnable::run, "mod/b8/Main");
            CompletableFuture<Integer> right = ModThreads.supplyAsyncForTest(() -> {
                int v = ModThreads.cfJoinForTest(leaf);
                Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                Boundary.logRaised("shared");
                return v;
            }, Runnable::run, "mod/b8/Main");
            int r = Boundary.refusalCount();
            long c = Counted.total();
            ModThreads.cfJoinForTest(left);
            check(ModThreads.stateForTest(leaf) == Future.State.SUCCESS && Counted.total() == c + 1,
                    "transitive poll must be free");
            ModThreads.cfJoinForTest(right);
            ModThreads.getForTest(leaf);
            check(Counted.total() == c + 2 && Boundary.refusalCount() == r + 4
                    && "before".equals(Boundary.refusalAt(r)) && "shared".equals(Boundary.refusalAt(r + 1))
                    && "after".equals(Boundary.refusalAt(r + 2)) && "shared".equals(Boundary.refusalAt(r + 3)),
                    "overlap must preserve order and distinct equal refusals exactly once");
            CompletableFuture<?> layer = leaf;
            for (int i = 0; i < 32; i++) layer = ModThreads.allOfForTest(layer, layer);
            ModThreads.cfJoinForTest(layer);
            check(Counted.total() == c + 2 && Boundary.refusalCount() == r + 4, "allOf duplicated leaf");
            return null;
        });
        CompletableFuture<Integer> f = ModThreads.supplyAsyncForTest(() -> {
            Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
            Boundary.logRaised("worker-leaf");
            return 42;
        }, one, "mod/b8/Main");
        Future<Integer> observer = ModThreads.submitForTest(one, () -> ModThreads.getForTest(f), "mod/b8/Main");
        observer.get(5, TimeUnit.SECONDS);
        long c = Counted.total();
        int r = Boundary.refusalCount();
        ModThreads.getForTest(observer);
        ModThreads.getForTest(f);
        check(Counted.total() == c + 1 && Boundary.refusalCount() == r + 1,
                "worker then direct get merged twice");
        bounded(one, "inherited poll", () -> {
            check(ModThreads.isDoneForTest(f) && Counted.total() == 0 && Boundary.refusalCount() == 0,
                    "submission must inherit observation without importing effects");
            ModThreads.getForTest(f);
            check(Counted.total() == 1 && Boundary.refusalCount() == 1,
                    "inherited poll permission suppressed explicit merge");
            return null;
        });
        check(Counted.total() == c + 1 && Boundary.refusalCount() == r + 1,
                "direct then indirect get merged twice");
    }

    /** 3. B8(a), B8(b), B8(c), M15 unified ExecContext tests. */
    public static String testUnifiedExecContextB8AndM15() throws Exception {
        ModThreads.pushDispatchOrigin("b8-mod", "main");
        ThreadPoolExecutor pool2 = ModThreads.newSupervisedPoolForTest(
                2, 2, 60L, TimeUnit.SECONDS, new LinkedBlockingQueue<>(),
                Executors.defaultThreadFactory(), null, "mod/b8/Main");
        try {
            // B8(a): weave/window reader inside TaskWindow sees its own task's refusals & counts.
            int dispatchRefBefore = Boundary.refusalCount();
            long dispatchCntBefore = Counted.total();
            Future<String> fa = ModThreads.submitForTest(pool2, () -> {
                int r0 = Boundary.refusalCount();
                long c0 = Counted.total();
                Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                Boundary.logRaised("b8a-task-refusal");
                int r1 = Boundary.refusalCount();
                long c1 = Counted.total();
                if (r0 != 0 || r1 != 1 || !"b8a-task-refusal".equals(Boundary.refusalAt(0))) {
                    return "B8a refusal window mismatch: r0=" + r0 + " r1=" + r1;
                }
                if (c0 != 0 || c1 != 1) {
                    return "B8a Counted.total mismatch: c0=" + c0 + " c1=" + c1;
                }
                return "OK";
            }, "mod/b8/Main");
            check("OK".equals(ModThreads.getForTest(fa)), "B8(a) failed");
            check(Boundary.refusalCount() == dispatchRefBefore + 1, "B8(a) merged refusal");
            check(Counted.total() == dispatchCntBefore + 1, "B8(a) merged count");

            // B8(b): 2-worker pool; Task 1 observes f via get(), Task 2 polls f.isDone() on BOTH
            // Task 1's worker AND on the second worker -> MUST COUNT in BOTH placements!
            for (int placement = 0; placement < 2; placement++) {
                final int p = placement;
                CompletableFuture<String> target = ModThreads.supplyAsyncForTest(
                        () -> "v", pool2, "mod/b8/Main");
                // Placement 0: single worker slot busy so Task 2 runs on the OTHER worker.
                // Placement 1: Task 1 finishes first on a 1-worker pool so Task 2 runs on the SAME worker.
                ThreadPoolExecutor exec = p == 0 ? pool2
                        : ModThreads.newSupervisedPoolForTest(1, 1, 60L, TimeUnit.SECONDS,
                                new LinkedBlockingQueue<>(), Executors.defaultThreadFactory(), null,
                                "mod/b8/Main");
                CountDownLatch t1Got = new CountDownLatch(1);
                CountDownLatch holdT1 = new CountDownLatch(1);
                Future<Thread> t1 = ModThreads.submitForTest(exec, () -> {
                    ModThreads.getForTest(target);
                    t1Got.countDown();
                    if (p == 0) check(holdT1.await(5, TimeUnit.SECONDS), "B8(b) release timeout");
                    return Thread.currentThread();
                }, "mod/b8/Main");
                check(t1Got.await(5, TimeUnit.SECONDS), "B8(b) t1 timeout");
                // Submit before observing Task 1, even on the single-worker path.
                AtomicReference<Thread> pollingThread = new AtomicReference<>();
                Future<Long> t2 = ModThreads.submitForTest(exec, () -> {
                    pollingThread.set(Thread.currentThread());
                    long c0 = Counted.total();
                    ModThreads.isDoneForTest(target);
                    return Counted.total() - c0;
                }, "mod/b8/Main");
                try {
                    t2.get(5, TimeUnit.SECONDS);
                } finally {
                    holdT1.countDown();
                }
                long pollDelta = ModThreads.getForTest(t2);
                check((ModThreads.getForTest(t1) == pollingThread.get()) == (p == 1),
                        "B8(b) wrong worker placement " + p);
                check(pollDelta == 1,
                        "B8(b) placement=" + placement + " must count isDone() in Task 2's own ExecContext (delta=" + pollDelta + ")");
            }

            // B8(c) + M15: non-async dependent (fast inline on dispatch vs slow on worker).
            for (int mode = 0; mode < 2; mode++) {
                final int m = mode;
                CountDownLatch releaseUpstream = new CountDownLatch(1);
                CompletableFuture<String> up = ModThreads.supplyAsyncForTest(() -> {
                    if (m == 1) {
                        try { releaseUpstream.await(5, TimeUnit.SECONDS); } catch (InterruptedException ignored) {}
                    }
                    return "ok";
                }, pool2, "mod/b8/Main");
                if (mode == 0) {
                    // Fast mode: let upstream finish without observing it on dispatch so thenApply runs inline!
                    long dl = System.nanoTime() + TimeUnit.SECONDS.toNanos(2);
                    while (!up.isDone() && System.nanoTime() < dl) Thread.sleep(1);
                }
                long regBefore = Counted.total();
                AtomicReference<String> bridgeOutcome = new AtomicReference<>();
                CompletableFuture<String> dep = ModThreads.thenApplyForTest(up, s -> {
                    // Calling Bridge.nop() inside TaskWindow MUST refuse with OffThreadBridge
                    // even when running inline on the dispatch thread (mode == 0)!
                    try {
                        Bridge.nop();
                        bridgeOutcome.set("ALLOWED");
                    } catch (Refused r) {
                        bridgeOutcome.set("REFUSED:" + r.getMessage());
                    }
                    return s;
                }, "mod/b8/Main");
                long regDelta = Counted.total() - regBefore;
                check(regDelta == 1, "B8(c) unobserved non-async registration mode=" + mode + " must count once (delta=" + regDelta + ")");
                if (mode == 1) releaseUpstream.countDown();
                ModThreads.cfJoinForTest(dep);
                check(bridgeOutcome.get() != null && bridgeOutcome.get().startsWith("REFUSED:bridge call from mod thread"),
                        "B8(c) mode=" + mode + " must refuse Bridge.nop() inside TaskWindow, got: " + bridgeOutcome.get());
            }

            // B8(c) observed registration: registering thenApply AFTER cfJoinForTest is exact and free!
            CompletableFuture<String> obsUp = ModThreads.supplyAsyncForTest(() -> "hi", pool2, "mod/b8/Main");
            ModThreads.cfJoinForTest(obsUp);
            long obsRegBefore = Counted.total();
            CompletableFuture<String> obsDep = ModThreads.thenApplyForTest(obsUp, s -> s + "!", "mod/b8/Main");
            check(Counted.total() == obsRegBefore, "observed non-async registration must be free");
            check("hi!".equals(ModThreads.cfJoinForTest(obsDep)), "observed dep return mismatch");

            // B8(a) inline: a dependent registered on an observed, completed future runs its
            // TaskWindow ON the dispatch thread. Window readers inside it must read the task's
            // own ExecContext, not the dispatch thread's (which already holds the M8 and B8(a)
            // refusals). Reverting to executing-thread keying makes r0/c0 the dispatch totals.
            check(Boundary.refusalCount() > 0, "B8(a) inline precondition: dispatch window holds refusals");
            Thread dispatch = Thread.currentThread();
            AtomicReference<String> inlineWindow = new AtomicReference<>();
            CompletableFuture<String> inlineDep = ModThreads.thenApplyForTest(obsUp, s -> {
                boolean onDispatch = Thread.currentThread() == dispatch;
                int r0 = Boundary.refusalCount();
                long c0 = Counted.total();
                Boundary.logRaised("b8a-inline-refusal");
                inlineWindow.set(onDispatch + ":" + r0 + ":" + c0 + ":" + Boundary.refusalCount());
                return s;
            }, "mod/b8/Main");
            ModThreads.cfJoinForTest(inlineDep);
            check("true:0:0:1".equals(inlineWindow.get()),
                    "B8(a) inline TaskWindow must read its own ExecContext window (onDispatch:r0:c0:r1), got: "
                            + inlineWindow.get());

            // M15: per-task window isolation (fast inline vs slow worker) does not mutate dispatch until join!
            for (int mode = 0; mode < 2; mode++) {
                final int m = mode;
                CountDownLatch gate = new CountDownLatch(m);
                AtomicReference<Thread> supplier = new AtomicReference<>();
                AtomicReference<Thread> callback = new AtomicReference<>();
                CompletableFuture<String> up = ModThreads.supplyAsyncForTest(() -> {
                    supplier.set(Thread.currentThread());
                    try {
                        check(gate.await(5, TimeUnit.SECONDS), "M15 gate timeout");
                    } catch (InterruptedException e) {
                        throw new AssertionError(e);
                    }
                    return "x";
                }, pool2, "mod/b8/Main");
                if (m == 0) up.get(5, TimeUnit.SECONDS); // harness only, no modelled observation
                check(up.isDone() == (m == 0), "M15 wrong upstream state at registration");
                int dRefBefore = Boundary.refusalCount();
                long dCntBefore = Counted.total();
                CompletableFuture<Void> dep = ModThreads.thenAcceptForTest(up, s -> {
                    callback.set(Thread.currentThread());
                    Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                    Boundary.logRaised("m15-dep-refusal");
                }, "mod/b8/Main");
                gate.countDown();
                dep.get(5, TimeUnit.SECONDS); // wait for the write before checking isolation
                check(supplier.get() != dispatch && callback.get() == (m == 0 ? dispatch : supplier.get()),
                        "M15 wrong callback thread mode=" + m);
                dCntBefore++; // unobserved thenAccept registration counts in both placements
                // Dispatch's own window must NOT have seen dep's count/refusal before cfJoinForTest(dep)!
                check(Boundary.refusalCount() == dRefBefore,
                        "M15 mode=" + mode + " leaked dep refusal into dispatch before join");
                check(Counted.total() == dCntBefore,
                        "M15 mode=" + mode + " leaked dep count into dispatch before join");
                ModThreads.cfJoinForTest(dep);
                check(Boundary.refusalCount() == dRefBefore + 1, "M15 mode=" + mode + " merged refusal on join");
                check(Counted.total() == dCntBefore + 1, "M15 mode=" + mode + " merged count on join");
            }
            return "OK";
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }

    /** 4. B1''' two-thread poll, allOf vs anyOf (m15), and M14/M18/M19 non-merging timed waits. */
    public static String testPollsAllOfAndTimedWaits() throws Exception {
        ModThreads.pushDispatchOrigin("b1-mod", "main");
        ThreadPoolExecutor pool = ModThreads.newSupervisedPoolForTest(
                2, 2, 60L, TimeUnit.SECONDS, new LinkedBlockingQueue<>(),
                Executors.defaultThreadFactory(), null, "mod/b1/Main");
        try {
            // Poll test 1 (B1''', M3, M19): Task 1 (clean) and Task 2 (counted + refused) run on
            // the SAME single worker. Pre-get polls on Task 2 count once per future and call key
            // and return the real value; observing Task 1 inherits nothing of Task 2; observing
            // Task 2 merges its count and refusal; a post-get poll is free.
            ThreadPoolExecutor one = ModThreads.newSupervisedPoolForTest(
                    1, 1, 60L, TimeUnit.SECONDS, new LinkedBlockingQueue<>(),
                    Executors.defaultThreadFactory(), null, "mod/b1/Main");
            Future<String> task1 = ModThreads.submitForTest(one, () -> "t1", "mod/b1/Main");
            Future<String> task2 = ModThreads.submitForTest(one, () -> {
                Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                Boundary.logRaised("poll1-task2-refusal");
                return "t2";
            }, "mod/b1/Main");
            // Raw Future#isDone here is test-harness code (not rewritten, never counted).
            long pollDeadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
            while (!task2.isDone() && System.nanoTime() < pollDeadline) Thread.sleep(1);
            check(task2.isDone(), "poll test 1: task2 did not complete");
            long cPre = Counted.total();
            int rPre = Boundary.refusalCount();
            check(ModThreads.stateForTest(task2) == Future.State.SUCCESS, "pre-get state() must return the real value");
            check(ModThreads.stateForTest(task2) == Future.State.SUCCESS, "pre-get state() again");
            check(Counted.total() == cPre + 1, "pre-get state() on Task 2 must count exactly once (delta="
                    + (Counted.total() - cPre) + ")");
            check(Boundary.refusalCount() == rPre, "a poll must not merge Task 2's refusal");
            long cMid = Counted.total();
            check("t1".equals(ModThreads.getForTest(task1)), "task1 value");
            check(Counted.total() == cMid && Boundary.refusalCount() == rPre,
                    "observing Task 1 must not inherit Task 2's count or refusal");
            check("t2".equals(ModThreads.getForTest(task2)), "task2 value");
            check(Counted.total() == cMid + 1 && Boundary.refusalCount() == rPre + 1
                            && "poll1-task2-refusal".equals(Boundary.refusalAt(rPre)),
                    "observing Task 2 via untimed get must merge its count and refusal");
            long cPost = Counted.total();
            check(ModThreads.stateForTest(task2) == Future.State.SUCCESS && Counted.total() == cPost,
                    "post-get state() must be exact and free");
            checkTerminalEdges(one);
            checkObservationGraph(one);
            one.shutdown();

            // B1''' two-thread test: worker t observes f via get(), dispatch polls f.isDone() BEFORE t.join().
            CompletableFuture<String> f = ModThreads.supplyAsyncForTest(() -> {
                Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                Boundary.logRaised("raw-leaf");
                return "v";
            }, pool, "mod/b1/Main");
            CountDownLatch workerObserved = new CountDownLatch(1);
            Thread t = ModThreads.startForTest(() -> {
                try {
                    ModThreads.getForTest(f);
                } catch (Exception e) {
                    throw new RuntimeException(e);
                } finally {
                    workerObserved.countDown();
                }
            }, "observer-worker", "mod/b1/Main");
            check(workerObserved.await(5, TimeUnit.SECONDS), "observer worker timed out");
            long beforePreJoinPoll = Counted.total();
            check(ModThreads.isDoneForTest(f), "f should be done");
            check(Counted.total() == beforePreJoinPoll + 1,
                    "B1''': dispatch poll BEFORE t.join() MUST count even though worker already called f.get()");
            // Now dispatch joins t (inheriting observed_futures = {f}), then polls again -> FREE!
            int rawBefore = Boundary.refusalCount();
            ModThreads.joinForTest(t);
            long beforePostJoinPoll = Counted.total();
            check(beforePostJoinPoll == beforePreJoinPoll + 2 && Boundary.refusalCount() == rawBefore + 1
                    && "raw-leaf".equals(Boundary.refusalAt(rawBefore)), "raw join lost leaf effects");
            // Fresh key: a second isDone would be free even if propagation were broken.
            check(ModThreads.stateForTest(f) == Future.State.SUCCESS, "f still done");
            check(Counted.total() == beforePostJoinPoll,
                    "B1''': dispatch poll AFTER t.join() must be exact and free");

            ModThreads.getForTest(f);
            check(Counted.total() == beforePostJoinPoll && Boundary.refusalCount() == rawBefore + 1,
                    "raw then direct get merged twice");

            // m15: allOf observes all upstreams; anyOf counts and does NOT observe upstreams.
            CompletableFuture<String> a = ModThreads.supplyAsyncForTest(() -> "A", pool, "mod/b1/Main");
            CompletableFuture<String> b = ModThreads.supplyAsyncForTest(() -> "B", pool, "mod/b1/Main");
            ModThreads.cfJoinForTest(ModThreads.allOfForTest(a, b));
            long beforeAllOfRead = Counted.total();
            check("A".equals(ModThreads.resultNowForTest(a)) && "B".equals(ModThreads.resultNowForTest(b)),
                    "allOf results");
            check(Counted.total() == beforeAllOfRead, "allOf upstream resultNow() must be free");

            CompletableFuture<String> c = ModThreads.supplyAsyncForTest(() -> "C", pool, "mod/b1/Main");
            CompletableFuture<String> d = ModThreads.supplyAsyncForTest(() -> "D", pool, "mod/b1/Main");
            long beforeAnyOf = Counted.total();
            ModThreads.cfJoinForTest(ModThreads.anyOfForTest(c, d));
            check(Counted.total() == beforeAnyOf + 1, "anyOf must count once");
            long beforeAnyOfPoll = Counted.total();
            ModThreads.isDoneForTest(c);
            check(Counted.total() == beforeAnyOfPoll + 1, "anyOf must NOT mark upstream c observed");
            // Join both c and d so Session stays clean!
            ModThreads.cfJoinForTest(c);
            ModThreads.cfJoinForTest(d);

            // M14 + M18 + M19: timed wait ALWAYS counts (file-inert), NEVER merges refusals, NEVER observes!
            CompletableFuture<String> timedFuture = ModThreads.supplyAsyncForTest(() -> {
                Boundary.logRaised("m18-timed-refusal");
                return "fast";
            }, pool, "mod/b1/Main");
            int rBeforeTimed = Boundary.refusalCount();
            long cBeforeTimed = Counted.total();
            check("fast".equals(ModThreads.getTimedForTest(timedFuture, 5, TimeUnit.SECONDS)), "timed get value");
            check(Counted.total() == cBeforeTimed + 1, "M14: timed get MUST count even when it succeeds immediately");
            check(Boundary.refusalCount() == rBeforeTimed, "M18: timed get MUST NOT merge TaskOutcome.refusals");
            // Subsequent isDone() must STILL count because timed get did NOT add caller to observed_by!
            long cBeforePollAfterTimed = Counted.total();
            check(ModThreads.isDoneForTest(timedFuture), "timedFuture is done");
            check(Counted.total() == cBeforePollAfterTimed + 1,
                    "M18: timed get MUST NOT add caller to observed_by");
            // Untimed get merges refusal cleanly and marks task finished.
            ModThreads.getForTest(timedFuture);
            check(Boundary.refusalCount() == rBeforeTimed + 1, "untimed get after timed get merges refusal");

            // M14/M18 on a raw thread: a timed join counts even when the thread already ended,
            // and neither merges its refusals nor observes it; the untimed join then does.
            Thread timedJoinee = ModThreads.startForTest(
                    () -> Boundary.logRaised("m18-join-refusal"), "m14-joinee", "mod/b1/Main");
            while (timedJoinee.isAlive()) Thread.onSpinWait();
            int rBeforeJoin = Boundary.refusalCount();
            long cBeforeJoin = Counted.total();
            ModThreads.joinTimedForTest(timedJoinee, 5000);
            check(Counted.total() == cBeforeJoin + 1, "M14: timed join MUST count even when the thread already ended");
            check(Boundary.refusalCount() == rBeforeJoin, "M18: timed join MUST NOT merge the thread's refusals");
            ModThreads.joinForTest(timedJoinee);
            check(Boundary.refusalCount() == rBeforeJoin + 1, "untimed join after timed join merges refusal");

            return "OK";
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }

    // The standalone fixture has no Mixin jars. In the full gate, require the actual
    // service so a missing delegation in findClass cannot pass the helper-only test.
    private static Class<?> initializePlugin(String name) throws Exception {
        if (!Boolean.getBoolean("decaf.test.mixin.service")) {
            return ModThreads.loadPluginClass(name, true, Driver.loader);
        }
        // Knot exposes findClass, while the delegated implementation holds the launch state.
        Class<?> service = Class.forName(Policy.MIXIN_SERVICE.replace('/', '.'));
        Class<?> state = Class.forName("decaf.rt.mixin.impl.Service");
        var loader = state.getDeclaredField("loader");
        var owners = state.getDeclaredField("owners");
        loader.setAccessible(true);
        owners.setAccessible(true);
        Object previousLoader = loader.get(null);
        Object previousOwners = owners.get(null);
        try {
            loader.set(null, Driver.loader);
            owners.set(null, new decaf.rt.mixin.Weaving.Owners() {
                public int owner(String binary) {
                    return name.equals(binary) ? decaf.rt.mixin.Weaving.MOD : decaf.rt.mixin.Weaving.ABSENT;
                }
                public boolean isLoaded(String binary) { return false; }
            });
            return (Class<?>) service.getMethod("findClass", String.class, boolean.class)
                    .invoke(service.getConstructor().newInstance(), name, true);
        } finally {
            owners.set(null, previousOwners);
            loader.set(null, previousLoader);
        }
    }

    /** 5. B3, M12', M13', m17, m20 attribution-set, shared-JiJ, @MixinMerged & Mixin plugin tests. */
    public static String testAttributionAndPlugins(String pluginJar, String targetJar, String factsPath) throws Exception {
        // 5a. Single-parent library L invoked by Mod A refuses while Mod B is in its own refusal window.
        ModThreads.registerClassOwners("lib/LHelper", new String[] { "libL" });
        ModThreads.pushDispatchOrigin("modA", "main");
        CountDownLatch modBEntered = new CountDownLatch(1);
        CountDownLatch workerRefused = new CountDownLatch(1);
        Thread w1 = ModThreads.startForTest(() -> {
            try {
                modBEntered.await(5, TimeUnit.SECONDS);
                throw new Refused("libL-worker-refusal");
            } catch (InterruptedException ie) {
                Thread.currentThread().interrupt();
            } finally {
                workerRefused.countDown();
            }
        }, "lib-worker", "lib/LHelper");
        ModThreads.popDispatchOrigin();

        // Mod B runs its own refusal window while w1 refuses -> Mod B's window MUST NOT see w1's refusal!
        ModThreads.pushDispatchOrigin("modB", "main");
        int modBRefBefore = Boundary.refusalCount();
        modBEntered.countDown();
        check(workerRefused.await(5, TimeUnit.SECONDS), "w1 did not finish refusing");
        check(Boundary.refusalCount() == modBRefBefore, "Mod B window must NOT see modA/libL worker refusal");
        ModThreads.popDispatchOrigin();
        ModThreads.joinForTest(w1);

        // 5b. Shared JiJ jar shipped by BOTH rootA and rootB -> BOTH fail deterministically (M13').
        ModThreads.registerJarOwners(
                new String[] { "/virtual/shared-jij.jar" },
                new String[] { "rootA,rootB" });
        // Define-time owner lookup as ModClassLoader does it: the class's jar URL (here in the
        // jar: form) normalizes to the registered plain path and takes BOTH root owners.
        ModThreads.recordClassOwner(JijHelper.class, "jar:file:/virtual/shared-jij.jar!/");
        check(ModThreads.ownerModsOf(JijHelper.class).equals(Set.of("rootA", "rootB")),
                "M13': shared JiJ class owners, got: " + ModThreads.ownerModsOf(JijHelper.class));
        ModThreads.registerClassOwners("lib/JijHelper",
                ModThreads.ownerModsOf(JijHelper.class).toArray(String[]::new));
        Thread w2 = ModThreads.startForTest(() -> {
            throw new Refused("shared-jij-refusal");
        }, "jij-worker", "lib/JijHelper");
        ModThreads.joinForTest(w2);

        // 5c. Superclass <clinit> (M12') & shared-base dynamic this.getClass() (m20) + @MixinMerged (m17).
        ModThreads.clearPluginMods();
        ModThreads.registerJarOwners(
                new String[] { pluginJar, targetJar },
                new String[] { "pluginlib", "targetmod" });
        ModThreads.registerClassOwners("com/example/mixinmod/InjectedMixin", new String[] { "mixinmod" });
        Driver.open(new String[] { pluginJar, targetJar }, factsPath);
        ModThreads.registerPluginMods(Driver.loader, "pluginmod1.Mod1Plugin", List.of("pluginmod1"));
        ModThreads.registerPluginMods(Driver.loader, "pluginmod2.Mod2Plugin", List.of("pluginmod2"));

        // The full gate calls Service.findClass, which delegates to loadPluginClass:
        // the plugin origin is pushed BEFORE Class.forName initializes AbstractSharedPlugin.<clinit>.
        // No dispatch or mod frame. Construction alone is fine, but work must never start.
        check(ModThreads.resolveOrigin(null).modIds().isEmpty(), "m10: unexpected owner");
        int reserved = ModThreads.modRequestedStartsForTest();
        AtomicInteger ran = new AtomicInteger();
        try {
            Thread t = ModThreads.startForTest(ran::incrementAndGet, null, "unregistered/Missing");
            ModThreads.joinForTest(t);
            throw new AssertionError("m10: unattributable start admitted");
        } catch (Refused r) {
            check(r.getMessage().contains("unattributable mod thread start"), "m10: wrong refusal " + r);
        }
        try {
            ModThreads.supplyAsyncForTest(ran::incrementAndGet, Runnable::run, null);
            throw new AssertionError("m10: unattributable submission admitted");
        } catch (Refused r) {
            check(r.getMessage().contains("unattributable mod thread start"), "m10: wrong refusal " + r);
        }
        check(ran.get() == 0 && reserved == ModThreads.modRequestedStartsForTest(),
                "m10: refused work ran or charged the cap");
        Class<?> p1Cls = initializePlugin("pluginmod1.Mod1Plugin");
        Class<?> baseCls = Class.forName("pluginlib.AbstractSharedPlugin", false, Driver.loader);
        Thread clinitThread = (Thread) baseCls.getField("clinitThread").get(null);
        ModThreads.ThreadTag clinitTag;
        synchronized (ModThreads.class) {
            clinitTag = tagOf(clinitThread);
        }
        check(clinitTag != null && clinitTag.origin.modIds().equals(Set.of("pluginmod1", "pluginlib")),
                "M12': superclass <clinit> thread must attribute to pluginmod1, got: " + (clinitTag == null ? null : clinitTag.origin));

        // Shared base onLoad resolves dynamically via this.getClass() (m20)!
        Object p1 = p1Cls.getDeclaredConstructor().newInstance();
        p1Cls.getMethod("onLoad", String.class).invoke(p1, "pkg1");
        ModThreads.ThreadTag onLoad1 = tagOf((Thread) baseCls.getField("lastOnLoadThread").get(null));
        check(onLoad1 != null && onLoad1.origin.modIds().equals(Set.of("pluginmod1", "pluginlib")),
                "m20: p1.onLoad must attribute to pluginmod1, got: " + (onLoad1 == null ? null : onLoad1.origin));

        Class<?> p2Cls = Class.forName("pluginmod2.Mod2Plugin", true, Driver.loader);
        Object p2 = p2Cls.getDeclaredConstructor().newInstance();
        p2Cls.getMethod("onLoad", String.class).invoke(p2, "pkg2");
        ModThreads.ThreadTag onLoad2 = tagOf((Thread) baseCls.getField("lastOnLoadThread").get(null));
        check(onLoad2 != null && onLoad2.origin.modIds().equals(Set.of("pluginmod2", "pluginlib")),
                "m20: p2.onLoad must attribute to pluginmod2, got: " + (onLoad2 == null ? null : onLoad2.origin));

        // @MixinMerged (m17): thread constructed inside injected method attributes to mixinmod, NOT targetmod!
        Class<?> targetCls = Class.forName("targetmod.WovenTarget", true, Driver.loader);
        // ModClassLoader recorded the define-time owner from the class's jar URL (M13').
        check(ModThreads.ownerModsOf(targetCls).equals(Set.of("targetmod")),
                "M13': define-time owner of targetmod.WovenTarget, got: " + ModThreads.ownerModsOf(targetCls));
        Thread mergedThread = (Thread) targetCls.getMethod("injectedConstruct").invoke(null);
        ModThreads.ThreadTag mergedTag = tagOf(mergedThread);
        check(mergedTag != null && mergedTag.origin.modIds().contains("mixinmod")
                        && !mergedTag.origin.modIds().contains("targetmod"),
                "m17: @MixinMerged thread must attribute to mixinmod (not targetmod), got: "
                        + (mergedTag == null ? null : mergedTag.origin));
        var make = (java.util.function.Supplier<?>) targetCls.getMethod("deferred").invoke(null);
        check(tagOf((Thread) make.get()).origin.modIds().equals(Set.of("mixinmod")),
                "m17: lost mixin owner in constructor forwarder");
        targetCls.getMethod("through", Runnable.class).invoke(null, (Runnable) () ->
                check(ModThreads.resolveOrigin(null).modIds().equals(Set.of("targetmod")),
                        "m10: missing innermost mod frame"));

        // Define the same binary name under a different loader with different root owners.
        // Neither a lazy ClassValue nor the INIT hook may pick up the later name binding.
        ModThreads.registerJarOwners(new String[] { targetJar }, new String[] { "other" });
        Driver.open(new String[] { targetJar }, factsPath);
        Class<?> other = Class.forName("targetmod.WovenTarget", true, Driver.loader);
        check(ModThreads.ownerModsOf(other).equals(Set.of("other"))
                        && tagOf((Thread) other.getMethod("ordinary").invoke(null)).origin.modIds().equals(Set.of("other"))
                        && tagOf((Thread) targetCls.getMethod("ordinary").invoke(null)).origin.modIds().equals(Set.of("targetmod")),
                "M13': class ownership crossed loaders");
        return "OK";
    }

    private static ModThreads.ThreadTag tagOf(Thread t) {
        try {
            var field = ModThreads.class.getDeclaredField("THREAD_TAGS");
            field.setAccessible(true);
            @SuppressWarnings("unchecked")
            var map = (ModThreads.WeakIdentityMap<Thread, ModThreads.ThreadTag>) field.get(null);
            return map.get(t);
        } catch (Exception e) {
            throw new RuntimeException(e);
        }
    }

    /** 6. UEH, getThreadFactory identity, commonPool substitute observables, and M21 cap. */
    public static String testUehCommonPoolAndCap() throws Exception {
        ModThreads.pushDispatchOrigin("cap-mod", "main");
        try {
            // UEH: alive unset returns ThreadGroup; terminated returns null; uncaught exception
            // goes to captured console buffer (not host stderr).
            CountDownLatch aliveCheck = new CountDownLatch(1);
            CountDownLatch releaseUeh = new CountDownLatch(1);
            Thread uehWorker = ModThreads.startForTest(() -> {
                aliveCheck.countDown();
                try { releaseUeh.await(5, TimeUnit.SECONDS); } catch (InterruptedException ignored) {}
                throw new RuntimeException("benign-uncaught-worker-boom");
            }, "ueh-worker", "mod/cap/Main");
            check(aliveCheck.await(5, TimeUnit.SECONDS), "ueh worker start");
            check(ModThreads.getUncaughtExceptionHandler(uehWorker) == uehWorker.getThreadGroup(),
                    "alive unset UEH must return ThreadGroup");
            releaseUeh.countDown();
            ModThreads.joinForTest(uehWorker);
            check(ModThreads.getUncaughtExceptionHandler(uehWorker) == null,
                    "terminated unset UEH must return null");

            ModThreads.setUncaughtExceptionHandler(uehWorker, (t, e) -> {});
            check(ModThreads.getUncaughtExceptionHandler(uehWorker) == null,
                    "terminated thread must not expose cached handler");

            // Constructor logging owns a refusal exactly once, including rethrows
            // and work in the UEH. The join must include the UEH's final effects.
            long beforeHandler = Counted.total();
            int beforeRefusals = Boundary.refusalCount();
            ModThreads.setDefaultUncaughtExceptionHandler((t, e) -> {
                Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                throw new Refused("s5-handler");
            });
            Thread handled = ModThreads.startForTest(() -> { throw new RuntimeException(); },
                    "in-handler", "mod/cap/Main");
            ModThreads.joinForTest(handled);
            ModThreads.setDefaultUncaughtExceptionHandler(null);
            check(Counted.total() == beforeHandler + 1 && Boundary.refusalCount() == beforeRefusals + 1,
                    "join missed or duplicated handler effects");

            Thread caught = ModThreads.startForTest(() -> {
                try { throw new Refused("s5-caught"); } catch (Refused ignored) {}
                try { throw new Refused("s5-rethrown"); } catch (Refused e) { throw e; }
            }, "catch-and-rethrow", "mod/cap/Main");
            ModThreads.joinForTest(caught);
            Thread already = ModThreads.startForTest(() -> {
                Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
                throw Refused.alreadyCounted("s5-already");
            }, "already-counted", "mod/cap/Main");
            ModThreads.joinForTest(already);
            check(Counted.total() == beforeHandler + 2 && Boundary.refusalCount() == beforeRefusals + 4,
                    "wrong joined diagnostic multiplicity");

            // getThreadFactory identity
            ThreadFactory origFactory = r -> new Thread(r, "orig-f");
            ThreadPoolExecutor tpe = ModThreads.newSupervisedPoolForTest(
                    1, 1, 60L, TimeUnit.SECONDS, new LinkedBlockingQueue<>(),
                    origFactory, null, "mod/cap/Main");
            check(ModThreads.unwrapFactory(tpe.getThreadFactory()) == origFactory,
                    "unwrapFactory(tpe.getThreadFactory()) must preserve identity");

            // commonPool substitute observables (B2'b, B5, m9): getName, getContextClassLoader,
            // getUncaughtExceptionHandler, getPool, getPoolIndex, and jdkClass(getClass()) ALL count!
            ForkJoinPool cp = ModThreads.launchCommonPool();
            CompletableFuture<String> cpCheck = ModThreads.supplyAsyncForTest(() -> {
                Thread cur = Thread.currentThread();
                if (!(cur instanceof ForkJoinWorkerThread fjwt)) return "not ForkJoinWorkerThread";
                int hits = 0;
                try { ModThreads.getName(cur); } catch (Refused r) { hits++; }
                long c0 = Counted.total();
                try { ModThreads.getContextClassLoader(cur); } catch (Refused r) { hits++; }
                if (Counted.total() > c0) hits++;
                try { ModThreads.getUncaughtExceptionHandler(cur); } catch (Refused r) { hits++; }
                try { ModThreads.getForkJoinPool(fjwt); } catch (Refused r) { hits++; }
                long cIdx = Counted.total();
                ModThreads.getForkJoinPoolIndex(fjwt);
                if (Counted.total() == cIdx + 1) hits++;
                try { FileStreams.jdkClass(cur.getClass()); } catch (Refused r) { hits++; }
                return hits >= 6 ? "OK" : "only " + hits + " commonPool observables counted";
            }, cp, "mod/cap/Main");
            check("OK".equals(ModThreads.cfJoinForTest(cpCheck)), "commonPool worker observables failed");

            // M21: a bounded pool reserves maximumPoolSize at construction; the workers its factory
            // makes later never charge the cap (their creation depends on timing).
            int reservedBefore = ModThreads.modRequestedStartsForTest();
            ThreadPoolExecutor four = ModThreads.newSupervisedPoolForTest(
                    4, 4, 60L, TimeUnit.SECONDS, new LinkedBlockingQueue<>(),
                    Executors.defaultThreadFactory(), null, "mod/cap/Main");
            check(ModThreads.modRequestedStartsForTest() == reservedBefore + 4,
                    "M21: a 4-thread fixed pool must reserve exactly 4 (reserved "
                            + (ModThreads.modRequestedStartsForTest() - reservedBefore) + ")");
            CountDownLatch allWorkers = new CountDownLatch(4);
            CountDownLatch releaseWorkers = new CountDownLatch(1);
            List<Future<String>> workerTasks = new java.util.ArrayList<>();
            for (int i = 0; i < 4; i++) {
                // Four tasks held on one latch force the factory to create all four workers.
                workerTasks.add(ModThreads.submitForTest(four, () -> {
                    allWorkers.countDown();
                    releaseWorkers.await(5, TimeUnit.SECONDS);
                    // Default factory names are pool-N-thread-M: getName() counts (file-inert).
                    long c0 = Counted.total();
                    try {
                        return "EXACT:" + ModThreads.getName(Thread.currentThread());
                    } catch (Refused r) {
                        return Counted.total() == c0 + 1 ? "OK" : "refused-without-count";
                    }
                }, "mod/cap/Main"));
            }
            check(allWorkers.await(5, TimeUnit.SECONDS), "M21: four pool workers did not start");
            releaseWorkers.countDown();
            for (Future<String> wt : workerTasks) {
                String got = ModThreads.getForTest(wt);
                check("OK".equals(got), "default pool-N-thread-M getName() must count and refuse, got: " + got);
            }
            check(ModThreads.modRequestedStartsForTest() == reservedBefore + 4,
                    "M21: factory-created pool workers must not charge the mod-requested cap");
            four.shutdown();

            int reservations = ModThreads.modRequestedStartsForTest();
            for (int tooLarge : new int[] {65, Integer.MAX_VALUE - 1}) {
                try {
                    ModThreads.newSupervisedPoolForTest(1, tooLarge, 1, TimeUnit.SECONDS,
                            null, null, null, "mod/cap/Main");
                    throw new AssertionError("oversize finite pool accepted");
                } catch (Refused expected) {}
            }
            check(ModThreads.modRequestedStartsForTest() == reservations, "failed reservation consumed cap");
            try {
                ModThreads.submitForTest(four, () -> 1, "mod/cap/Main");
                throw new AssertionError("shut down pool accepted submission");
            } catch (java.util.concurrent.RejectedExecutionException expected) {}
            try {
                ModThreads.supplyAsyncForTest(() -> 1, four, "mod/cap/Main");
                throw new AssertionError("shut down pool accepted supplier");
            } catch (java.util.concurrent.RejectedExecutionException expected) {}

            ThreadPoolExecutor callerRuns = ModThreads.newSupervisedPoolForTest(1, 1, 1,
                    TimeUnit.SECONDS, new java.util.concurrent.SynchronousQueue<>(), null,
                    new ThreadPoolExecutor.CallerRunsPolicy(), "mod/cap/Main");
            CountDownLatch entered = new CountDownLatch(1);
            CountDownLatch release = new CountDownLatch(1);
            long beforeSaturation = Counted.total();
            Future<Boolean> busy = ModThreads.submitForTest(callerRuns, () -> {
                entered.countDown();
                return release.await(3, TimeUnit.SECONDS);
            }, "mod/cap/Main");
            check(entered.await(3, TimeUnit.SECONDS), "caller-runs worker not ready");
            try {
                Thread caller = ModThreads.getForTest(ModThreads.submitForTest(callerRuns,
                        Thread::currentThread, "mod/cap/Main"));
                check(caller == Thread.currentThread() && Counted.total() == beforeSaturation + 1,
                        "caller-runs saturation was not charged once per pool and submission key");
            } finally {
                release.countDown();
            }
            check(ModThreads.getForTest(busy), "worker did not drain");

            // M21 deterministic cap: start & join mod-requested threads until the cap refuses;
            // exactly the remaining budget starts, and the next start refuses.
            int budget = 64 - ModThreads.modRequestedStartsForTest();
            check(budget > 0, "M21: budget exhausted before the cap test (" + budget + ")");
            int started = 0;
            boolean hitCap = false;
            for (int i = 0; i < 70; i++) {
                try {
                    Thread w = ModThreads.startForTest(() -> {}, "cap-" + i, "mod/cap/Main");
                    ModThreads.joinForTest(w);
                    started++;
                } catch (Refused r) {
                    if (r.getMessage() != null && r.getMessage().contains("mod thread start limit exceeded")) {
                        hitCap = true;
                        break;
                    }
                    throw r;
                }
            }
            check(hitCap && started == budget,
                    "M21 cap must refuse exactly at the 65th mod-requested reservation (hitCap=" + hitCap
                            + ", started=" + started + ", budget=" + budget + ")");
            return "OK";
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }
}
"#;

#[test]
fn threads_stage1_supervision_identity_attribution_and_exec_context() {
    if std::env::var_os("DECAF_THREADS_STAGE1_CHILD").is_none() {
        let name = "bridge::threads_stage1_tests::threads_stage1_supervision_identity_attribution_and_exec_context";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("DECAF_THREADS_STAGE1_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let classes = crate::threads_test_support::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/sandbox/Stage1Probe.java",
        STAGE1_PROBE,
    );

    let require_mixin = std::env::var_os("DECAF_REQUIRE_MIXIN").is_some()
        || std::env::var_os("DECAF_REQUIRE_INPUTS").is_some_and(|v| !v.is_empty() && v != "0");
    let mut identity_sources = vec![("testmod/IdentityMod.java", MOD_IDENTITY_SRC)];
    let libs = require_mixin.then(|| {
        identity_sources.push(("testmod/LoggingMod.java", MOD_LOGGING_SRC));
        std::env::var_os("DECAF_FABRIC_CP").expect("source scripts/build.sh first")
    });
    let identity_jar = compile_jar(
        tmp.path(),
        "identity-mod",
        &identity_sources,
        libs.as_deref().map(Path::new),
    );
    let plugin_jar = compile_jar(
        tmp.path(),
        "plugin-mod",
        &[
            (
                "org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin.java",
                MIXIN_STUBS_SRC,
            ),
            (
                "pluginlib/AbstractSharedPlugin.java",
                SHARED_PLUGIN_BASE_SRC,
            ),
            ("pluginmod1/Mod1Plugin.java", PLUGIN_MOD1_SRC),
            ("pluginmod2/Mod2Plugin.java", PLUGIN_MOD2_SRC),
        ],
        None,
    );
    let target_jar = compile_jar(
        tmp.path(),
        "target-mod",
        &[
            (
                "org/spongepowered/asm/mixin/transformer/meta/MixinMerged.java",
                MIXIN_MERGED_STUB_SRC,
            ),
            ("targetmod/WovenTarget.java", MIXIN_MERGED_TARGET_SRC),
        ],
        None,
    );
    let empty_facts = tmp.path().join("empty.facts");
    std::fs::write(&empty_facts, "").unwrap();

    use decaf_hotspot::vm::{Vm, VmConfig};
    let mut class_path = vec![classes];
    if let Some(cp) = libs {
        // build.sh supplies the compiled Mixin implementation and its libraries.
        // Keep the fixture's own classes first and the game shims off its class path.
        class_path.extend(
            std::env::split_paths(&cp)
                .filter(|p| !p.as_os_str().is_empty() && !p.ends_with("shims-fabric.jar")),
        );
    }
    let cp = std::env::join_paths(class_path).unwrap();
    let mut config = VmConfig::from_env(cp.to_str().unwrap()).unwrap();
    if require_mixin {
        config
            .options
            .push("-Ddecaf.test.mixin.service=true".into());
    }
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    config.options.push("-Ddecaf.spike.facts=1".into());
    config.options.push("-Ddecaf.threads.test.hooks=1".into());
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: all local JNI references are released before detaching.
    let mut env = unsafe { attachment.raw_env() };

    let result = super::scope(&mut env, |env| -> Result<(), String> {
        crate::sandbox::register(env)?;
        crate::mixin::register(env)?;
        let first = try_install(State::try_new(StdHost::new(), Facts::default())?)?;
        let first_sid = active_session_id();

        let call_probe = |env: &mut jni::JNIEnv<'_>,
                          method: &str,
                          sig: &str,
                          args: &[JValue]|
         -> Result<String, String> {
            let res = env
                .call_static_method("decaf/rt/sandbox/Stage1Probe", method, sig, args)
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let text: String = env
                .get_string(&JString::from(res))
                .map_err(|e| e.to_string())?
                .into();
            Ok(text)
        };

        let j_id_jar = env
            .new_string(identity_jar.to_string_lossy().as_ref())
            .unwrap();
        let j_facts = env
            .new_string(empty_facts.to_string_lossy().as_ref())
            .unwrap();
        let check_handler = |env: &mut jni::JNIEnv<'_>, install| {
            call_probe(
                env,
                "checkHandler",
                "(Ljava/lang/String;Ljava/lang/String;Z)Ljava/lang/String;",
                &[
                    JValue::Object(&j_id_jar),
                    JValue::Object(&j_facts),
                    JValue::Bool(install),
                ],
            )
        };
        assert_eq!(check_handler(env, 1)?, "OK");
        with(|s| {
            assert!(
                s.with_host_io(|host| host.io_file_unknown("/")).unwrap(),
                "skipped invokeAny callback must taint the file epoch"
            );
        });
        drop(first);
        // Two installs on one attachment within one scope. A full scope cycle
        // permanently stops the original handle reaper.
        let _inst = try_install(State::try_new(StdHost::new(), Facts::default())?)?;
        let sid = active_session_id();
        assert!(
            ledger_for_session(first_sid).is_none(),
            "clean ledger retained"
        );
        let worker = std::thread::spawn(move || {
            assert!(super::bind_worker(
                sid,
                101,
                vec![],
                "main".into(),
                "first".into()
            ));
            assert!(!super::bind_worker(
                sid,
                102,
                vec![],
                "main".into(),
                "other".into()
            ));
            assert!(!super::enter_task_window(
                first_sid,
                1,
                vec![],
                "main".into(),
                "stale".into()
            ));
        });
        worker.join().unwrap();
        assert_eq!(check_handler(env, 0)?, "OK");
        let r1 = call_probe(
            env,
            "testIdentityAndToString",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&j_id_jar), JValue::Object(&j_facts)],
        )?;
        assert_eq!(r1, "OK");

        // M19: verify ALL identity / getId / threadId / JUL / toString counts left the file epoch CLEAN!
        with(|s| {
            let tainted = s
                .with_host_io(|host| host.io_file_unknown("/"))
                .expect("query file epoch");
            assert!(
                !tainted,
                "M19: thread identity & toString counts must NOT taint the file epoch"
            );
        });

        assert_eq!(
            call_probe(env, "testJoinBeforeEpilogueM8", "()Ljava/lang/String;", &[])?,
            "OK"
        );
        assert_eq!(
            call_probe(
                env,
                "testUnifiedExecContextB8AndM15",
                "()Ljava/lang/String;",
                &[]
            )?,
            "OK"
        );
        assert_eq!(
            call_probe(
                env,
                "testPollsAllOfAndTimedWaits",
                "()Ljava/lang/String;",
                &[]
            )?,
            "OK"
        );

        // M19: verify polls, anyOf, and timed waits ALSO left the file epoch CLEAN!
        with(|s| {
            let tainted = s
                .with_host_io(|host| host.io_file_unknown("/"))
                .expect("query file epoch");
            assert!(
                !tainted,
                "M19: polls, anyOf, and timed waits must NOT taint the file epoch"
            );
        });

        // A ThreadLocal.get can skip a mod's initialValue callback, including file writes.
        assert_eq!(
            call_probe(env, "testInlineCaller", "()Ljava/lang/String;", &[])?,
            "OK"
        );
        with(|s| {
            assert!(s.with_host_io(|host| host.io_file_unknown("/")).unwrap());
        });

        let j_plugin_jar = env
            .new_string(plugin_jar.to_string_lossy().as_ref())
            .unwrap();
        let j_target_jar = env
            .new_string(target_jar.to_string_lossy().as_ref())
            .unwrap();
        assert_eq!(
            call_probe(
                env,
                "testAttributionAndPlugins",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[
                    JValue::Object(&j_plugin_jar),
                    JValue::Object(&j_target_jar),
                    JValue::Object(&j_facts),
                ],
            )?,
            "OK"
        );

        // Verify B3 + M13' attribution sets recorded in SessionLedger!
        let ledger = ledger_for_session(sid).expect("session ledger");
        let refusals = ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .off_thread_refusals
            .clone();
        assert!(
            refusals.iter().any(|ev| {
                ev.reason.contains("libL-worker-refusal")
                    && ev.mod_ids.contains(&"modA".to_owned())
                    && ev.mod_ids.contains(&"libL".to_owned())
            }),
            "M13': single-parent library worker refusal must attribute to BOTH modA and libL, got: {refusals:?}"
        );
        assert!(
            refusals.iter().any(|ev| {
                ev.reason.contains("shared-jij-refusal")
                    && ev.mod_ids.contains(&"rootA".to_owned())
                    && ev.mod_ids.contains(&"rootB".to_owned())
            }),
            "M13': shared-JiJ worker refusal must attribute to BOTH rootA and rootB, got: {refusals:?}"
        );

        assert_eq!(
            call_probe(env, "testUehCommonPoolAndCap", "()Ljava/lang/String;", &[])?,
            "OK"
        );

        {
            let l = ledger.lock().unwrap_or_else(|e| e.into_inner());
            for (reason, expected) in [
                ("libL-worker-refusal", 1),
                ("shared-jij-refusal", 1),
                ("s5-handler", 1),
                ("s5-caught", 1),
                ("s5-rethrown", 1),
                // The call is counted once. The worker refusal must still fail its owner.
                ("s5-already", 1),
            ] {
                assert_eq!(
                    l.off_thread_refusals
                        .iter()
                        .filter(|ev| ev.reason == reason)
                        .count(),
                    expected,
                    "{reason}"
                );
            }
            assert_eq!(
                l.off_thread_counts
                    .get(&(vec!["cap-mod".into()], "java/lang/Thread#getId()J".into())),
                Some(&2)
            );
        }
        // Verify UEH logged uncaught non-refusal exception to Decaf's captured console buffer!
        with(|s| {
            let console = s.backend.host().take_stdout();
            assert!(
                console.contains("benign-uncaught-worker-boom"),
                "UEH must route uncaught non-refusal worker exception to captured console buffer, got: {console:?}"
            );
        });

        let poison = super::finish_window(env)?;
        assert!(
            poison.is_none(),
            "all workers in Stage 1 unit test were untimed-joined; must not poison JVM: {poison:?}"
        );
        drop(_inst);
        assert!(super::jvm_poisoned().is_none());
        Ok(())
    });

    if let Err(err) = result {
        panic!("Stage 1 test suite failed: {err}");
    }
}

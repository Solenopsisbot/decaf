package probe;

import java.io.ByteArrayOutputStream;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.io.StringWriter;
import java.lang.StackWalker.StackFrame;
import java.lang.reflect.InvocationTargetException;
import java.nio.file.FileSystemException;
import java.util.Set;
import java.util.function.Consumer;
import java.util.function.Function;
import java.util.function.Supplier;
import java.util.stream.Stream;
import org.apache.commons.lang3.exception.ExceptionUtils;

// Each jar makes just one observation. The factory has returned when the override
// runs, so its class must never be the caller. Repeat the same linked site.
public class StackObservation {
    static final String CASE = "@CASE@";
    static final boolean BOUND = @BOUND@;
    static final boolean COUNT = @COUNT@;
    static final String EXPECTED = "@EXPECTED@";
    static final StackWalker WALK = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);
    static final StackWalker CLASSES = StackWalker.getInstance(Set.of(
            StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.DROP_METHOD_INFO));
    static String seen;
    static int callbacks;
    static final class Stop extends RuntimeException {}

    static final class Factory {
        static Supplier<StackTraceElement[]> bind(Throwable t) { return t::getStackTrace; }
        static Function<Throwable, StackTraceElement[]> unbound() { return Throwable::getStackTrace; }
    }

    static final class Reader {
        static void read(Throwable t) {
            if (CASE.equals("reflectCaller")) {
                try {
                    Throwable.class.getMethod("getStackTrace").invoke(t);
                } catch (ReflectiveOperationException e) { throw new AssertionError(e); }
            } else if (BOUND) Factory.bind(t).get();
            else Factory.unbound().apply(t);
        }
    }

    static final class ProbeEx extends RuntimeException {
        @Override public StackTraceElement[] getStackTrace() {
            switch (CASE) {
                case "caller", "reflectCaller" -> seen = WALK.getCallerClass().getName();
                case "walk" -> seen = WALK.walk(s -> s.skip(1).findFirst().orElseThrow().getMethodName());
                case "classes" -> seen = CLASSES.walk(s -> s.skip(1).findFirst().orElseThrow().getDeclaringClass().getName());
                case "each", "eachClasses" -> {
                    int[] n = {0};
                    StackWalker w = CASE.equals("each") ? WALK : CLASSES;
                    try {
                        w.forEach(f -> {
                            if (++n[0] == 2) {
                                seen = CASE.equals("each") ? f.getMethodName() : f.getClassName();
                                throw new Stop();
                            }
                        });
                    } catch (Stop done) {}
                }
                case "hidden" -> seen = StackWalker.getInstance(StackWalker.Option.SHOW_HIDDEN_FRAMES)
                        .walk(s -> s.skip(1).findFirst().orElseThrow().getClassName().contains("$$Lambda") ? "proxy" : "wrong");
            }
            return new StackTraceElement[0];
        }
    }

    static Object read(StackWalker walker, Function<Stream<StackFrame>, Object> fn) {
        return walker.walk(fn);
    }

    static final class Header extends RuntimeException {
        @Override public String toString() {
            callbacks++;
            addSuppressed(new RuntimeException("added"));
            return "outer";
        }
    }

    static final class Message extends RuntimeException {
        @Override public String getMessage() {
            callbacks++;
            addSuppressed(new RuntimeException("added"));
            return "outer";
        }
    }

    static final class Localized extends RuntimeException {
        @Override public String getLocalizedMessage() {
            callbacks++;
            addSuppressed(new RuntimeException("added"));
            return "outer";
        }
    }

    static final class Print extends RuntimeException {
        @Override public void printStackTrace(PrintWriter writer) {
            callbacks++;
            writer.print("override");
        }
    }

    static final class Sink extends StringWriter {
        final Throwable root;
        Sink(Throwable root) { this.root = root; }
        @Override public void write(String str, int off, int len) {
            if (callbacks++ == 0) root.addSuppressed(new RuntimeException("added"));
            super.write(str, off, len);
        }
    }

    // This method has no other reason to be rewritten.
    static PrintWriter writer(StringWriter sink) {
        return new PrintWriter(sink, true);
    }

    static final class Reason extends FileSystemException {
        Reason() { super((String) null); }
        @Override public String getReason() {
            callbacks++;
            addSuppressed(new RuntimeException("added"));
            return "outer";
        }
    }

    static final class Uri extends java.net.URISyntaxException {
        Uri() { super("input", "reason"); }
        @Override public String getReason() {
            callbacks++;
            addSuppressed(new RuntimeException("added"));
            return "outer";
        }
    }

    static final class Path extends java.nio.file.InvalidPathException {
        Path() { super("input", "reason"); }
        @Override public String getReason() {
            callbacks++;
            addSuppressed(new RuntimeException("added"));
            return "outer";
        }
    }

    // No user lambda or bridge between this action and its JDK caller.
    static final class HiddenAction implements Consumer<Object> {
        final boolean mod;
        HiddenAction(boolean mod) { this.mod = mod; }

        public void accept(Object unused) {
            StackWalker walker = CASE.startsWith("bulkClasses")
                    ? StackWalker.getInstance(Set.of(StackWalker.Option.SHOW_HIDDEN_FRAMES,
                            StackWalker.Option.DROP_METHOD_INFO))
                    : StackWalker.getInstance(StackWalker.Option.SHOW_HIDDEN_FRAMES);
            int skip = CASE.endsWith("First") ? 0 : CASE.equals("bulkFilteredSink") ? 2 : 1;
            Object result = walker.walk(t -> {
                Stream<StackFrame> frames = t.skip(skip);
                if (CASE.equals("bulkInnerFiltered")) {
                    frames = frames.filter(f -> f.getClassName().indexOf('/') < 0);
                }
                return frames.findFirst().orElseThrow().getClassName();
            });
            // Dropping the result lets a second visit reach the same site.
            // The ordinary Java run still records the actual frame.
            if (mod && CASE.equals("bulkDiscard")) seen = "discarded";
            else {
                String name = (String) result;
                seen = name.startsWith("java.util.stream.StreamSpliterators$WrappingSpliterator$$Lambda/")
                        ? "wrapping adapter" : name;
            }
            throw new Stop();
        }
    }

    static String bulk(boolean mod) {
        seen = "none";
        try {
            if (CASE.equals("bulkPlain")) {
                Stream.of(1).filter(f -> true).spliterator().forEachRemaining(new HiddenAction(mod));
            } else WALK.walk(s -> {
                // unordered() adds a stage on the ordered source, but its
                // sink is transparent. The mod's filter has its own sink.
                Stream<StackFrame> source = switch (CASE) {
                    case "bulkUnordered" -> s.unordered();
                    case "bulkFiltered", "bulkFilteredSink" -> s.filter(f -> true);
                    default -> s;
                };
                source.spliterator().forEachRemaining(new HiddenAction(mod));
                return null;
            });
        } catch (Stop done) {}
        return seen;
    }

    static String nested() {
        seen = "none";
        Consumer<StackFrame> action = unused -> {
            seen = switch (CASE) {
                case "nestedCaller", "nestedFiltered" -> WALK.getCallerClass().getName();
                case "nestedFilteredDeep" -> WALK.walk(t -> t.skip(4).findFirst().orElseThrow().getClassName());
                case "nestedDeep" -> WALK.walk(s -> s.skip(2).findFirst().orElseThrow().getClassName());
                case "nestedWalk" -> WALK.walk(s -> s.skip(1).findFirst().orElseThrow().getMethodName());
                case "nestedClasses" -> CLASSES.walk(s -> s.skip(1).findFirst().orElseThrow().getClassName());
                default -> WALK.walk(s -> s.findFirst().orElseThrow().getClassName());
            };
            throw new Stop();
        };
        try {
            // Use both outer forms. The extra filter in nestedFiltered belongs
            // to the mod, so the JDK stream sink must stay visible there.
            if (CASE.startsWith("nestedFiltered")) WALK.walk(s -> { s.filter(f -> true).forEach(action); return null; });
            else if (BOUND) WALK.forEach(action);
            else WALK.walk(s -> { s.forEach(action); return null; });
        } catch (Stop done) {}
        return seen;
    }

    static String split() {
        seen = "none";
        Consumer<StackFrame> action = unused -> {
            seen = switch (CASE) {
                case "splitCaller", "splitRemainingCaller" -> WALK.getCallerClass().getName();
                case "splitFull" -> WALK.walk(s -> s.skip(1).findFirst().orElseThrow().getClassName());
                case "splitClasses" -> CLASSES.walk(s -> s.skip(1).findFirst().orElseThrow().getClassName());
                case "splitDeep" -> WALK.walk(s -> s.skip(2).findFirst().orElseThrow().getClassName());
                default -> WALK.walk(s -> s.findFirst().orElseThrow().getClassName());
            };
            throw new Stop();
        };
        try {
            if (CASE.equals("splitDeep") || CASE.equals("splitRemainingCaller")) {
                WALK.walk(s -> { s.spliterator().forEachRemaining(action); return null; });
            } else {
                WALK.walk(s -> s.spliterator().tryAdvance(action));
            }
        } catch (Stop done) {}
        return seen;
    }

    static String reflectiveIndex() throws ReflectiveOperationException {
        StackWalker w = CASE.equals("reflectClassIndex") || CASE.equals("runtimeClassIndex") ? CLASSES : WALK;
        StackFrame frame = (StackFrame) read(w, s -> s.findFirst().orElseThrow());
        try {
            Class<?> owner = CASE.startsWith("runtime") ? frame.getClass() : StackFrame.class;
            Object result = owner.getMethod("getByteCodeIndex").invoke(frame);
            // The mod must get a placeholder that refuses this use. Merely
            // counting and returning the transformed Integer would leak it.
            return result.toString();
        } catch (IllegalAccessException e) {
            return e.getClass().getName();
        } catch (InvocationTargetException e) {
            return e.getCause().getClass().getName();
        }
    }

    static String reason(boolean mod) throws ReflectiveOperationException {
        Throwable t = switch (CASE) {
            case "plainFile" -> new FileSystemException(null, null, "fixed");
            case "reasonUri" -> new Uri();
            case "reasonPath" -> new Path();
            default -> new Reason();
        };
        t.setStackTrace(new StackTraceElement[0]);
        StringWriter sw = new StringWriter();
        PrintWriter pw = new PrintWriter(sw);
        try {
            String out;
            if (CASE.equals("reasonLibrary")) {
                out = ExceptionUtils.getStackTrace(t);
            } else {
                if (CASE.equals("reasonReflect")) Throwable.class.getMethod("printStackTrace", PrintWriter.class).invoke(t, pw);
                else t.printStackTrace(pw);
                out = sw.toString();
            }
            if (out.isEmpty()) return "empty";
            if (out.contains("decaf.")) return "leaked";
            if (out.contains("Suppressed: java.lang.RuntimeException: added")) return "added";
            return out.equals("java.nio.file.FileSystemException: fixed" + System.lineSeparator()) ? "fixed" : "wrong";
        } finally {
            if (mod && COUNT && !sw.toString().isEmpty()) throw new IllegalStateException("written " + sw);
        }
    }

    static final class Equality extends RuntimeException {
        @Override public boolean equals(Object other) {
            callbacks++;
            fillInStackTrace();
            return this == other;
        }
    }

    static String rootTrace(boolean mod) throws ReflectiveOperationException {
        Throwable cause = CASE.startsWith("plainRoot") ? new RuntimeException("inner") : new Equality();
        cause.setStackTrace(CASE.startsWith("equal") && !CASE.equals("equalJdk")
                ? new StackTraceElement[0]
                : new StackTraceElement[] { new StackTraceElement("x.Cause", "frame", "Cause.java", 2) });
        Throwable outer = new RuntimeException("outer", cause);
        outer.setStackTrace(new StackTraceElement[] { new StackTraceElement("x.Fixed", "frame", "Fixed.java", 1) });
        StringWriter sw = new StringWriter();
        PrintWriter pw = new PrintWriter(sw);
        String text;
        try {
            if (CASE.equals("equalJdk")) {
                outer.printStackTrace(pw);
                text = sw.toString();
            } else if (CASE.endsWith("Print")) {
                if (BOUND) ExceptionUtils.printRootCauseStackTrace(outer, pw);
                else ExceptionUtils.class.getMethod("printRootCauseStackTrace", Throwable.class, PrintWriter.class)
                        .invoke(null, outer, pw);
                text = sw.toString();
            } else if (CASE.endsWith("Array")) {
                String[] lines = BOUND ? ExceptionUtils.getRootCauseStackTrace(outer)
                        : (String[]) ExceptionUtils.class.getMethod("getRootCauseStackTrace", Throwable.class)
                                .invoke(null, outer);
                text = String.join("\n", lines);
            } else {
                Object lines = BOUND ? ExceptionUtils.getRootCauseStackTraceList(outer)
                        : ExceptionUtils.class.getMethod("getRootCauseStackTraceList", Throwable.class)
                                .invoke(null, outer);
                text = lines.toString();
            }
        } finally {
            if (mod && COUNT && !sw.toString().isEmpty()) throw new IllegalStateException("written " + sw);
        }
        if (text.contains("decaf.")) return "leaked";
        if (callbacks > 0 && text.contains("StackObservation$Equality.equals")) return "refilled";
        return text.contains("x.Cause.frame(Cause.java:2)") && text.contains("x.Fixed.frame(Fixed.java:1)")
                ? "fixed" : "other";
    }

    static String observe(boolean mod) throws ReflectiveOperationException {
        callbacks = 0;
        switch (CASE) {
            case "bulkHidden", "bulkClasses", "bulkFirst", "bulkClassesFirst", "bulkDiscard",
                    "bulkUnordered", "bulkFiltered", "bulkFilteredSink", "bulkInnerFiltered",
                    "bulkPlain" -> { return bulk(mod); }
            case "nestedCaller", "nestedWalk", "nestedClasses", "nestedFirst", "nestedFiltered",
                    "nestedFilteredDeep", "nestedDeep" -> {
                return nested();
            }
            case "ordinaryStream" -> {
                Stream.of(1).filter(i -> true).forEach(i -> seen = WALK.getCallerClass().getName());
                return seen;
            }
            case "reflectIndex", "reflectClassIndex", "runtimeClassIndex", "runtimeFullIndex" -> {
                return reflectiveIndex();
            }
            case "splitCaller", "splitFull", "splitClasses", "splitFirst", "splitDeep", "splitRemainingCaller" -> {
                return split();
            }
            case "plainSplit" -> {
                Stream.of(1).filter(i -> true).spliterator().tryAdvance(i -> seen = WALK.getCallerClass().getName());
                return seen;
            }
            case "equalArray", "equalList", "equalPrint", "plainRootArray", "plainRootList", "plainRootPrint", "equalJdk" -> {
                return rootTrace(mod);
            }
            case "reason", "reasonLibrary", "reasonReflect", "reasonUri", "reasonPath", "plainFile" -> { return reason(mod); }
            case "index" -> { return read(WALK, s -> s.findFirst().orElseThrow().getByteCodeIndex()).toString(); }
            case "savedIndex" -> {
                StackFrame frame = (StackFrame) read(WALK, s -> s.findFirst().orElseThrow());
                return Integer.toString(frame.getByteCodeIndex());
            }
            case "classIndex" -> {
                try {
                    read(CLASSES, s -> s.findFirst().orElseThrow().getByteCodeIndex());
                    return "returned";
                } catch (UnsupportedOperationException expected) { return "unsupported"; }
            }
            case "header", "library", "message", "localized", "print", "sink", "fixed", "fixedStream", "fixedReader", "factoryWriter", "utfStream", "benignMessage" -> {
                Throwable t = switch (CASE) {
                    case "header", "library" -> new Header();
                    case "benignMessage" -> new java.util.MissingFormatArgumentException("%s");
                    case "message" -> new Message();
                    case "localized" -> new Localized();
                    case "print" -> new Print();
                    default -> new RuntimeException("fixed");
                };
                t.setStackTrace(new StackTraceElement[0]);
                String out;
                if (CASE.equals("library") || CASE.equals("print") || CASE.equals("fixedReader")) {
                    out = ExceptionUtils.getStackTrace(t);
                } else if (CASE.equals("fixedStream") || CASE.equals("utfStream")) {
                    ByteArrayOutputStream buf = new ByteArrayOutputStream();
                    t.printStackTrace(CASE.equals("utfStream")
                            ? new PrintStream(buf, true, java.nio.charset.StandardCharsets.UTF_8) : new PrintStream(buf));
                    out = buf.toString();
                } else {
                    StringWriter sw = CASE.equals("sink") ? new Sink(t) : new StringWriter();
                    Function<java.io.Writer, PrintWriter> make = PrintWriter::new;
                    t.printStackTrace(CASE.equals("factoryWriter") ? make.apply(sw)
                            : CASE.equals("fixed") ? writer(sw) : new PrintWriter(sw));
                    out = sw.toString();
                }
                if (out.isEmpty()) return "empty";
                if (out.equals("override")) return "override";
                if (out.equals("java.util.MissingFormatArgumentException: Format specifier '%s'" + System.lineSeparator()))
                    return "benign";
                if (out.contains("decaf.")) return "leaked";
                if (out.contains("Suppressed: java.lang.RuntimeException: added")) return "added";
                return out.equals("java.lang.RuntimeException: fixed" + System.lineSeparator()) ? "fixed" : "wrong";
            }
            default -> {
                seen = "none";
                Reader.read(new ProbeEx());
                return seen;
            }
        }
    }

    public static void main(String[] args) throws ReflectiveOperationException {
        System.out.print(observe(false) + "|" + observe(false));
    }

    public void onInitialize() throws ReflectiveOperationException {
        for (int i = 0; i < @VISITS@; i++) {
            String answer = "no result";
            try {
                answer = observe(true);
            } finally {
                if (callbacks != 0) throw new IllegalStateException("formatter ran " + callbacks + " got " + answer);
            }
            if (answer.equals("leaked")
                    || (CASE.equals("bulkDiscard") && !answer.equals("discarded"))
                    || (CASE.startsWith("split") && COUNT)
                    || (!COUNT && !EXPECTED.equals(answer))
                    || ((CASE.equals("index") || CASE.equals("savedIndex")) && !answer.equals("0"))
                    || (COUNT && (CASE.equals("header") || CASE.equals("message") || CASE.equals("localized")
                            || CASE.equals("sink") || CASE.equals("benignMessage") || CASE.equals("factoryWriter") || CASE.equals("utfStream"))
                            && !answer.equals("empty"))) {
                throw new IllegalStateException("observation " + CASE + " run " + i + " got " + answer + " callbacks " + callbacks);
            }
        }
    }
} // end

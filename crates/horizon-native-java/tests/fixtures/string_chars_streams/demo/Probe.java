package demo;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Iterator;
import java.util.List;
import java.util.stream.Collectors;
import java.util.stream.IntStream;
import java.util.stream.Stream;

public final class Probe {
    interface Body { Object run() throws Throwable; }

    static final StringBuilder LOG = new StringBuilder();
    static final List<String> NAMES = new ArrayList<>();
    static final List<Body> BODIES = new ArrayList<>();

    static void add(String name, Body body) {
        NAMES.add(name);
        BODIES.add(body);
    }

    static void log(String event) { LOG.append(event).append(' '); }

    static String show(Object o) {
        if (o instanceof int[] a) return "int[]" + Arrays.toString(a);
        if (o instanceof Object[] a) return a.getClass().getSimpleName() + Arrays.toString(a);
        return String.valueOf(o);
    }

    static void row(StringBuilder s, String name, Body body) {
        s.append(name).append('=');
        try {
            s.append(show(body.run()));
        } catch (Throwable e) {
            s.append(e.getClass().getName()).append(':').append(e.getMessage());
        }
        if (LOG.length() > 0) {
            s.append(" | ").append(LOG.toString().trim());
            LOG.setLength(0);
        }
        s.append('\n');
    }

    /** Pull an iterator dry, logging every hasNext and next as it happens. */
    static <T> String drain(Iterator<T> it) {
        List<Object> got = new ArrayList<>();
        while (true) {
            boolean more = it.hasNext();
            log("h" + more);
            if (!more) break;
            T v = it.next();
            log("n" + v);
            got.add(v);
        }
        return got.toString();
    }

    /** String.chars() and String.codePoints() with the IntStream operations a mod calls. */
    static void chars() {
        add("chars-count", () -> "hello".chars().count());
        add("chars-count-pair", () -> "a😀b".chars().count());
        add("codepoints-count-pair", () -> "a😀b".codePoints().count());
        add("chars-toarray-pair", () -> "a😀".chars().toArray());
        add("codepoints-toarray-pair", () -> "a😀".codePoints().toArray());
        add("chars-sum", () -> "abc".chars().sum());
        add("codepoints-sum", () -> "abc".codePoints().sum());
        add("chars-filter-count", () -> "a1b22c".chars().filter(c -> c >= '0' && c <= '9').count());
        add("chars-filter-ref", () -> "a1b22c".chars().filter(Character::isDigit).toArray());
        add("chars-map", () -> "abc".chars().map(c -> c - 32).toArray());
        add("chars-map-upper", () -> "abc".chars().map(Character::toUpperCase).toArray());
        add("chars-mapToObj-join",
            () -> "abc".chars().mapToObj(c -> String.valueOf((char) c)).collect(Collectors.joining("-")));
        add("chars-mapToObj-char", () -> "abc".chars().mapToObj(c -> (char) c).toList());
        add("chars-allMatch", () -> "abc".chars().allMatch(Character::isLetter));
        add("chars-allMatch-false", () -> "ab1".chars().allMatch(Character::isLetter));
        add("chars-anyMatch", () -> "ab1".chars().anyMatch(Character::isDigit));
        add("chars-noneMatch", () -> "abc".chars().noneMatch(Character::isDigit));
        add("chars-allMatch-empty", () -> "".chars().allMatch(c -> false));
        add("chars-boxed", () -> "abc".chars().boxed().toList());
        add("chars-boxed-collect", () -> "abc".chars().boxed().collect(Collectors.toList()));
        add("chars-forEach", () -> { "ab".chars().forEach(c -> log("c" + c)); return "done"; });
        add("chars-forEach-after-map", () -> { "ab".chars().map(c -> c + 1).forEach(c -> log("c" + c)); return "done"; });
        add("chars-peek-count-sized", () -> "abc".chars().peek(c -> log("p" + c)).count());
        add("chars-filter-peek-count", () -> "abc".chars().filter(c -> c != 'b').peek(c -> log("p" + c)).count());
        add("codepoints-peek-count-latin1", () -> "abc".codePoints().peek(c -> log("p" + c)).count());
        add("codepoints-peek-count-utf16", () -> "a€c".codePoints().peek(c -> log("p" + c)).count());
        add("chars-peek-count-utf16", () -> "a€c".chars().peek(c -> log("p" + c)).count());
        add("chars-empty", () -> "" + "".chars().count() + "".chars().sum() + Arrays.toString("".chars().toArray()));
        add("chars-reuse", () -> { IntStream i = "ab".chars(); i.count(); return i.count(); });
        add("chars-reduce-identity", () -> "abc".chars().reduce(0, (a, b) -> a + b));
        add("chars-reduce", () -> "abc".chars().reduce((a, b) -> a * b));
        add("chars-collect-builder",
            () -> "abc".chars().collect(StringBuilder::new, StringBuilder::appendCodePoint, StringBuilder::append).toString());
        add("chars-skip-limit", () -> "abcdef".chars().skip(1).limit(3).toArray());
        add("chars-distinct-sorted", () -> "banana".chars().distinct().sorted().toArray());
        add("chars-max", () -> "abc".chars().max());
        add("chars-min-empty", () -> "".chars().min());
        add("chars-findFirst", () -> "abc".chars().filter(c -> c > 'a').findFirst());
        add("chars-limit-short-circuit",
            () -> "abc".chars().peek(c -> log("p" + c)).anyMatch(c -> c == 'b'));
        add("chars-asLongStream-sum", () -> "abc".chars().asLongStream().sum());
        add("chars-map-then-count", () -> "abc".chars().map(c -> { log("m" + c); return c; }).count());
        add("chars-average", () -> "abcd".chars().average());
        add("chars-average-empty", () -> "".chars().average());
        add("chars-max-long", () -> "abc".chars().asLongStream().max());
        add("chars-min-long-empty", () -> "".chars().asLongStream().min());
        add("chars-average-long", () -> "ab".chars().asLongStream().average());
        add("chars-reduce-empty", () -> "".chars().reduce((a, b) -> a + b));
        add("chars-reduce-log", () -> "abc".chars().reduce((a, b) -> { log("r" + a + "," + b); return a + b; }));
        add("chars-findFirst-empty", () -> "abc".chars().filter(c -> c > 'z').findFirst());
        add("chars-sorted", () -> "cba".chars().sorted().toArray());
        add("chars-mapToObj-sorted", () -> "cba".chars().mapToObj(c -> "" + (char) c).sorted().toList());
        add("chars-mapToInt-from-stream", () -> Stream.of("a", "bb").mapToInt(String::length).toArray());
        add("chars-mapToLong-sum", () -> "ab".chars().mapToLong(c -> c * 1000000000L).sum());
        add("chars-peek-sum", () -> "ab".chars().peek(c -> log("p" + c)).sum());
        add("chars-limit-peek-toArray", () -> "abc".chars().peek(c -> log("p" + c)).limit(2).toArray());
        add("chars-flatMap", () -> "ab".chars().flatMap(c -> IntStream.of(c, c)).toArray());
        add("codepoints-map-toArray", () -> "a\uD83D\uDE00".codePoints().map(c -> c + 1).toArray());
        add("codepoints-boxed-collect", () -> "ab".codePoints().boxed().collect(Collectors.toList()));
        add("codepoints-count-latin1", () -> "h\u00e9llo".codePoints().count());
        add("charsequence-chars", () -> { CharSequence cs = "xy"; return cs.chars().sum(); });
        add("chars-asDoubleStream-sum", () -> "abc".chars().asDoubleStream().sum());
        add("chars-empty-double-sum", () -> "".chars().asDoubleStream().sum());
        add("chars-negzero-double-sum", () -> "ab".chars().mapToDouble(c -> -0.0).sum());
        add("chars-negative-double-sum", () -> "abc".chars().mapToDouble(c -> c == 'a' ? -250.0 : 1.0).sum());
        add("chars-mapToDouble-sum", () -> "abc".chars().mapToDouble(c -> c * 2.0).sum());
        add("chars-throwing-lambda", () -> "abc".chars().map(c -> { throw new IllegalStateException("boom" + c); }).sum());
    }

    /** Stream.iterator(). */
    static void iterator() {
        add("iter-list", () -> drain(List.of(1, 2, 3).stream().iterator()));
        add("iter-of", () -> drain(Stream.of("a", "b").iterator()));
        add("iter-empty", () -> drain(Stream.empty().iterator()));
        add("iter-next-end", () -> { Iterator<Integer> it = Stream.of(1).iterator(); it.next(); return it.next(); });
        add("iter-remove", () -> { Iterator<Integer> it = Stream.of(1).iterator(); it.next(); it.remove(); return "no"; });
        add("iter-remove-before-next", () -> { Iterator<Integer> it = Stream.of(1).iterator(); it.remove(); return "no"; });
        add("iter-hasNext-idempotent", () -> {
            Iterator<Integer> it = Stream.of(1, 2).iterator();
            return it.hasNext() + "," + it.hasNext() + "," + it.next() + "," + it.next() + "," + it.hasNext();
        });
        add("iter-next-no-hasNext", () -> {
            Iterator<String> it = Stream.of("x", "y").iterator();
            return it.next() + it.next();
        });
        add("iter-map-filter-lazy", () -> drain(List.of(1, 2, 3, 4).stream()
            .map(x -> { log("m" + x); return x * 2; })
            .filter(x -> { log("f" + x); return x > 2; })
            .iterator()));
        add("iter-created-lazy", () -> {
            Iterator<Integer> it = Stream.of(1, 2).peek(x -> log("p" + x)).iterator();
            log("created");
            boolean h = it.hasNext();
            log("hasNext=" + h);
            return it.next();
        });
        add("iter-sorted", () -> drain(Stream.of(3, 1, 2).peek(x -> log("p" + x)).sorted().iterator()));
        add("iter-sorted-comparator",
            () -> drain(Stream.of("bb", "a", "ccc").sorted((a, b) -> b.length() - a.length()).iterator()));
        add("iter-limit", () -> drain(Stream.of(1, 2, 3, 4).peek(x -> log("p" + x)).limit(2).iterator()));
        add("iter-skip", () -> drain(Stream.of(1, 2, 3).skip(1).iterator()));
        add("iter-distinct", () -> drain(Stream.of(1, 2, 1, 3, 2).distinct().iterator()));
        add("iter-flatMap", () -> drain(Stream.of(1, 2).flatMap(x -> Stream.of(x, x * 10)).iterator()));
        add("iter-mapToObj", () -> drain(IntStream.range(0, 3).mapToObj(i -> "i" + i).iterator()));
        add("iter-boxed", () -> drain(IntStream.rangeClosed(1, 3).boxed().iterator()));
        add("iter-null-element", () -> drain(Stream.of("a", null, "b").iterator()));
        add("iter-forEachRemaining", () -> {
            Iterator<Integer> it = Stream.of(1, 2, 3).map(x -> x + 1).iterator();
            it.next();
            it.forEachRemaining(x -> log("r" + x));
            return it.hasNext();
        });
        add("iter-throwing-map", () -> {
            Iterator<Integer> it = Stream.of(1, 2).map(x -> { if (x == 2) throw new IllegalStateException("bad" + x); return x; }).iterator();
            return it.next() + "," + it.next();
        });
        add("iter-stream-reuse", () -> { Stream<Integer> st = Stream.of(1); st.iterator(); return st.iterator(); });
        add("iter-stream-then-count", () -> { Stream<Integer> st = Stream.of(1); st.iterator(); return st.count(); });
        add("iter-chars-boxed", () -> drain("hi".chars().boxed().iterator()));
        add("iter-array-list-source", () -> drain(new ArrayList<>(List.of(1, 2)).stream().iterator()));
        add("iter-array-list-late-binding", () -> {
            List<Integer> l = new ArrayList<>();
            Iterator<Integer> it = l.stream().iterator();
            l.add(1);
            l.add(2);
            return drain(it);
        });
        add("iter-array-list-set-between", () -> {
            List<Integer> l = new ArrayList<>(List.of(1, 2, 3));
            Iterator<Integer> it = l.stream().iterator();
            String first = "" + it.next();
            l.set(1, 20);
            return first + "," + it.next() + "," + it.next();
        });
        add("iter-array-list-modified-in-lambda", () -> {
            List<Integer> l = new ArrayList<>(List.of(1, 2));
            Iterator<Integer> it = l.stream().peek(x -> { if (x == 1) l.add(7); }).iterator();
            return it.hasNext();
        });
        add("iter-hashset-source", () -> drain(new java.util.HashSet<>(List.of(1, 2, 3)).stream().iterator()));
        add("iter-limit-forEachRemaining", () -> {
            Iterator<Integer> it = Stream.of(1, 2, 3).limit(2).peek(x -> log("q" + x)).iterator();
            it.next();
            it.forEachRemaining(x -> log("b" + x));
            return it.hasNext();
        });
        add("iter-forEachRemaining-null", () -> { Stream.of(1).iterator().forEachRemaining(null); return "no"; });
        add("iter-instanceof", () -> {
            Object it = Stream.of(1).map(x -> x).iterator();
            return (it instanceof Iterator) + "," + (it instanceof java.util.function.Consumer);
        });
        add("iter-sorted-limit", () -> drain(Stream.of(5, 3, 4, 1).sorted().limit(2).iterator()));
        add("iter-limit-zero", () -> drain(Stream.of(1, 2).peek(x -> log("p" + x)).limit(0).iterator()));
        add("iter-skip-filter", () -> drain(Stream.of(1, 2, 3, 4, 5).skip(1).filter(x -> x % 2 == 1).peek(x -> log("k" + x)).iterator()));
        add("iter-flatMap-limit", () -> drain(Stream.of(1, 2).flatMap(x -> Stream.of(x, x * 10, x * 100)).limit(4).iterator()));
        add("iter-forEachRemaining-null-staged", () -> { Stream.of(1, 2).map(x -> x).iterator().forEachRemaining(null); return "no"; });
        add("iter-peek-hasNext-fer", () -> {
            Iterator<Integer> it = Stream.of(1, 2, 3).peek(x -> log("p" + x)).iterator();
            log("h" + it.hasNext());
            it.forEachRemaining(x -> log("a" + x));
            return it.hasNext();
        });
        add("iter-peek-next-fer", () -> {
            Iterator<Integer> it = Stream.of(1, 2, 3).peek(x -> log("p" + x)).iterator();
            log("n" + it.next());
            it.forEachRemaining(x -> log("a" + x));
            return it.hasNext();
        });
        add("iter-peek-hasNext-fer-throws", () -> {
            Iterator<Integer> it = Stream.of(1, 2, 3).peek(x -> log("p" + x)).iterator();
            it.hasNext();
            try {
                it.forEachRemaining(x -> { log("a" + x); if (x == 2) throw new IllegalStateException("act" + x); });
            } catch (IllegalStateException e) {
                log("caught");
            }
            return it.hasNext() + "," + it.next();
        });
        add("iter-peek-next-fer-throws", () -> {
            Iterator<Integer> it = Stream.of(1, 2, 3).peek(x -> log("p" + x)).iterator();
            it.next();
            try {
                it.forEachRemaining(x -> { log("a" + x); if (x == 2) throw new IllegalStateException("act" + x); });
            } catch (IllegalStateException e) {
                log("caught");
            }
            return it.hasNext() + "," + it.next();
        });
        add("iter-flatMap-next-fer", () -> {
            Iterator<Integer> it = Stream.of(1, 2).flatMap(x -> Stream.of(x, x * 10).peek(y -> log("i" + y))).iterator();
            log("n" + it.next());
            it.forEachRemaining(x -> log("a" + x));
            return it.hasNext();
        });
        add("iter-sorted-hasNext-fer", () -> {
            Iterator<Integer> it = Stream.of(3, 1, 2).peek(x -> log("p" + x)).sorted().peek(x -> log("q" + x)).iterator();
            log("h" + it.hasNext());
            it.forEachRemaining(x -> log("a" + x));
            return it.hasNext();
        });
        add("iter-limit-hasNext-fer", () -> {
            Iterator<Integer> it = Stream.of(1, 2, 3).peek(x -> log("p" + x)).limit(2).iterator();
            it.hasNext();
            it.forEachRemaining(x -> log("a" + x));
            return it.hasNext();
        });
        add("iter-exhausted-fer", () -> {
            Iterator<Integer> it = Stream.of(1).map(x -> x).iterator();
            drain(it);
            it.forEachRemaining(x -> log("a" + x));
            return it.hasNext();
        });
        add("iter-sorted-comparator-throws-first", () -> {
            Iterator<Integer> it = Stream.of(2, 1).sorted((a, b) -> { throw new IllegalStateException("cmp"); }).iterator();
            return it.hasNext();
        });
        add("iter-sorted-not-comparable-first", () -> Stream.<Object>of(new Object(), new Object()).sorted().iterator().hasNext());
        add("iter-reentrant-order", () -> {
            Iterator<String> it = Stream.of("a", "b").map(x -> { log("m" + x); return x + x; }).iterator();
            String first = it.next();
            log("got" + first);
            return it.next();
        });
        // A stage that throws before the push put anything in the buffer: the next pull goes on.
        add("iter-peek-throws-first-element-then-continues", () -> {
            int[] n = {0};
            return pull(Stream.of(1, 2, 3).flatMap(x -> Stream.of(x, x * 10))
                .peek(y -> { if (y == 2 && n[0]++ == 0) throw new IllegalStateException("t" + y); }).iterator());
        });
        add("iter-map-throws-then-continues", () -> {
            int[] n = {0};
            return pull(Stream.of(1, 2, 3)
                .map(x -> { if (x == 2 && n[0]++ == 0) throw new IllegalStateException("m"); return x; }).iterator());
        });
        add("iter-flatMap-lambda-throws-then-continues", () -> {
            int[] n = {0};
            return pull(Stream.of(1, 2, 3)
                .flatMap(x -> { if (x == 2 && n[0]++ == 0) throw new IllegalStateException("f"); return Stream.of(x, x * 10); })
                .iterator());
        });
        add("iter-filter-throws-then-continues", () -> {
            int[] n = {0};
            return pull(Stream.of(1, 2, 3, 4).filter(x -> { if (x == 3 && n[0]++ == 0) throw new IllegalStateException("f"); return x != 2; }).iterator());
        });
        // A forEachRemaining action that leaves the iterator alone, after a throw in the loop.
        add("iter-fer-action-uses-other-iterator", () -> {
            Iterator<Integer> it = Stream.of(1, 2, 3, 4).map(x -> x).iterator();
            Iterator<Integer> other = Stream.of(7, 8, 9).map(x -> x).iterator();
            log("n" + it.next());
            it.forEachRemaining(x -> log("a" + x + "o" + other.next()));
            return it.hasNext();
        });
    }

    /** Pull an iterator to its end, one {@code hasNext}/{@code next} at a time; a throw is written and the pull goes on. */
    static String pull(Iterator<?> it) {
        StringBuilder b = new StringBuilder();
        for (int i = 0; i < 12; i++) {
            try {
                if (!it.hasNext()) {
                    b.append("end");
                    break;
                }
                b.append(it.next()).append(',');
            } catch (RuntimeException e) {
                b.append(e.getClass().getSimpleName()).append(':').append(e.getMessage()).append(',');
            }
        }
        return b.toString();
    }

    @SuppressWarnings("rawtypes")
    static final java.util.function.IntFunction RAW_GRID = n -> new int[n][];
    @SuppressWarnings("rawtypes")
    static final java.util.function.IntFunction RAW_STRINGS = n -> new String[n];

    /** Stream.toArray(IntFunction). */
    static void toArray() {
        add("array-sized", () -> List.of(1, 2, 3).stream().toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-sized-string", () -> Stream.of("a", "b").toArray(String[]::new));
        add("array-sized-object", () -> Stream.of("a", "b").toArray(Object[]::new));
        add("array-mapped-sized", () -> Stream.of(1, 2).map(x -> "v" + x).toArray(n -> { log("n" + n); return new String[n]; }));
        add("array-filtered", () -> Stream.of(1, 2, 3, 4).filter(x -> x % 2 == 0).toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-filtered-string", () -> Stream.of("a", "bb", "c").filter(x -> x.length() == 1).toArray(String[]::new));
        add("array-empty", () -> Stream.<String>empty().toArray(n -> { log("n" + n); return new String[n]; }));
        add("array-filtered-empty", () -> Stream.of(1).filter(x -> false).toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-class", () -> Stream.of("a").toArray(String[]::new).getClass().getName());
        add("array-class-2d", () -> Stream.of(1, 2).map(x -> new int[] {x}).toArray(int[][]::new).getClass().getName());
        add("array-sized-too-big", () -> Stream.of(1, 2).toArray(n -> new Integer[n + 1]));
        add("array-sized-too-small", () -> Stream.of(1, 2).toArray(n -> new Integer[n - 1]));
        add("array-filtered-too-big", () -> Stream.of(1, 2, 3).filter(x -> x > 1).toArray(n -> new Integer[n + 2]));
        add("array-filtered-too-small", () -> Stream.of(1, 2, 3).filter(x -> x > 1).toArray(n -> new Integer[n - 1]));
        add("array-sized-wrong-type", () -> Stream.of(1, 2).toArray(n -> new String[n]));
        add("array-filtered-wrong-type", () -> Stream.of(1, 2, 3).filter(x -> x > 1).toArray(n -> new String[n]));
        add("array-sized-wrong-type-numbers", () -> Stream.<Object>of(1, "a").toArray(n -> new Integer[n]));
        add("array-filtered-wrong-type-mixed", () -> Stream.<Object>of(1, "a", 2).filter(x -> true).toArray(n -> new Integer[n]));
        add("array-generator-null", () -> Stream.of(1).toArray(n -> null));
        add("array-filtered-generator-null", () -> Stream.of(1, 2).filter(x -> x > 1).toArray(n -> null));
        add("array-generator-null-arg", () -> Stream.of(1).toArray(null));
        add("array-generator-throws", () -> Stream.of(1).toArray(n -> { throw new IllegalStateException("gen" + n); }));
        add("array-generator-lazy", () -> {
            Stream<Integer> st = Stream.of(1).peek(x -> log("p" + x));
            return st.toArray(n -> { log("n" + n); return new Integer[n]; });
        });
        add("array-filtered-order", () -> Stream.of(1, 2, 3).peek(x -> log("p" + x)).filter(x -> x > 1).toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-sorted-sized", () -> Stream.of(3, 1, 2).sorted().toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-generator-null-arg-log", () -> Stream.of(1).peek(x -> log("p" + x)).toArray(null));
        add("array-filtered-generator-null-arg", () -> Stream.of(1).peek(x -> log("p" + x)).filter(x -> true).toArray(null));
        add("array-filtered-too-small-log", () -> Stream.of(1, 2, 3).peek(x -> log("p" + x)).filter(x -> x > 1).toArray(n -> { log("n" + n); return new Integer[1]; }));
        add("array-filtered-distinct", () -> Stream.of(1, 2, 1).distinct().toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-filtered-wrong-type-first-wins", () -> Stream.<Object>of("a", 1, "b").filter(x -> true).toArray(n -> new String[n]));
        add("array-filtered-wrong-type-partial", () -> {
            String[] kept = new String[3];
            try {
                Stream.<Object>of("a", 1, "b").filter(x -> true).toArray(n -> kept);
            } catch (ArrayStoreException e) {
                return Arrays.toString(kept) + "|" + e.getMessage().length();
            }
            return "no";
        });
        add("array-filtered-too-big-reused", () -> {
            Integer[] kept = {9, 9, 9, 9};
            Stream.of(1, 2, 3).filter(x -> x > 1).toArray(n -> kept);
            return Arrays.toString(kept);
        });
        add("array-filtered-2d-wrong", () -> Stream.of(1, 2).filter(x -> true).map(x -> new int[] {x}).toArray(n -> new int[n][][]));
        add("array-filtered-sorted-reverse", () -> Stream.of(3, 1, 2).filter(x -> true).sorted((a, b) -> b - a).toArray(n -> new Integer[n]));
        add("array-generator-array-of-wrong-supertype", () -> Stream.of("a", "b").toArray(n -> new CharSequence[n]));
        add("array-limit-order", () -> Stream.of(1, 2, 3).peek(x -> log("p" + x)).limit(2).toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-flatMap", () -> Stream.of(1, 2).flatMap(x -> Stream.of(x, x)).toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-sorted-peek-sized", () -> Stream.of(3, 1, 2).peek(x -> log("p" + x)).sorted().toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-sorted-peek-after-sized", () -> Stream.of(3, 1, 2).sorted().peek(x -> log("q" + x)).toArray(n -> { log("n" + n); return new Integer[n]; }));
        add("array-sorted-wrong-type", () -> Stream.of(3, 1, 2).peek(x -> log("p" + x)).sorted().toArray(n -> new String[n]));
        add("array-reuse", () -> { Stream<Integer> st = Stream.of(1); st.toArray(Integer[]::new); return st.toArray(Integer[]::new); });
        // A raw generator that returns an array of arrays: still an Object[], so the stores decide.
        add("array-raw-sized-2d", () -> Stream.of(1, 2).toArray(RAW_GRID));
        add("array-raw-filtered-2d", () -> Stream.of(1, 2).filter(x -> true).toArray(RAW_GRID));
        add("array-raw-filtered-2d-empty", () -> Stream.of(1, 2).filter(x -> false).toArray(RAW_GRID).length);
        add("array-raw-filtered-reference", () -> Stream.of("a", "b").filter(x -> true).toArray(RAW_STRINGS));
    }

    static {
        chars();
        iterator();
        toArray();
    }

    /** How many rows there are. */
    public static int count() { return NAMES.size(); }

    /** Row {@code i} alone. */
    public static String one(int i) {
        StringBuilder s = new StringBuilder();
        row(s, NAMES.get(i), BODIES.get(i));
        return s.toString();
    }

    /** Shapes whose answer is not modelled: each stays counted. */
    public static String countedConcatIterator() {
        return String.valueOf(Stream.concat(Stream.of(1), Stream.of(2)).iterator().next());
    }

    public static String countedPrimitiveIterator() {
        return String.valueOf(IntStream.of(1).iterator().nextInt());
    }

    public static String countedParallelIterator() {
        return String.valueOf(Stream.of(1, 2).parallel().map(x -> x).iterator().next());
    }

    public static String countedSummaryStatistics() {
        return String.valueOf("abc".chars().summaryStatistics().getMax());
    }

    public static String countedDoubleMax() {
        return String.valueOf("abc".chars().asDoubleStream().max());
    }

    public static String countedBuilderChars() {
        return String.valueOf(new StringBuilder("xy").chars().sum());
    }

    public static String countedListChangedBetweenPulls() {
        List<Integer> l = new ArrayList<>(List.of(1, 2, 3));
        Iterator<Integer> it = l.stream().iterator();
        it.next();
        l.add(4);
        return String.valueOf(it.next());
    }

    /** An iterator that has not pulled hands the whole pipeline to {@code forEachRemaining}. */
    public static String countedForEachRemainingFresh() {
        Iterator<Integer> it = Stream.of(1, 2).flatMap(x -> Stream.of(x, x * 10).peek(y -> log("i" + y))).iterator();
        it.forEachRemaining(x -> log("a" + x));
        return LOG.toString();
    }

    /** The action changes the list between two pulls: what the JDK reads then is not modelled. */
    public static String countedForEachRemainingListChangedByAction() {
        List<Integer> l = new ArrayList<>(List.of(1, 2, 3));
        Iterator<Integer> it = l.stream().peek(x -> log("p" + x)).iterator();
        it.hasNext();
        it.forEachRemaining(x -> { log("a" + x); if (x == 1) l.add(9); });
        return LOG.toString();
    }

    /** A stage-less collection runs the source's bulk loop. */
    public static String countedForEachRemainingStageless() {
        List<Integer> l = new ArrayList<>(List.of(1, 2, 3));
        Iterator<Integer> it = l.stream().iterator();
        it.next();
        it.forEachRemaining(x -> { log("a" + x); if (x == 2) l.add(9); });
        return LOG.toString();
    }

    /** After a comparator threw, the sink still holds its elements: the next pull is not modelled. */
    public static String countedSortedRetryAfterThrow() {
        Iterator<Object> it = Stream.<Object>of(new Object(), new Object()).sorted().iterator();
        try {
            it.hasNext();
        } catch (ClassCastException e) {
            log("cce");
        }
        return String.valueOf(it.hasNext());
    }

    /** {@code sorted} checks the generator's array when it ends, after the upstream lambdas ran. */
    public static String countedSortedToArrayWrongSize() {
        return String.valueOf(Stream.of(3, 1, 2).peek(x -> log("p" + x)).sorted().toArray(n -> new Integer[n + 1]).length);
    }

    public static String countedSortedToArrayNull() {
        return String.valueOf(Stream.of(3, 1, 2).peek(x -> log("p" + x)).sorted().toArray(n -> null).length);
    }

    /** {@code DoubleStream.sum()} adds with compensation: ten 0.1s are 1.0. */
    public static String countedDoubleSumCompensated() {
        return String.valueOf("aaaaaaaaaa".chars().mapToDouble(c -> 0.1).sum());
    }

    /** A stage threw after the push buffered an element: the JDK's next pull drops the buffer. */
    public static String countedIteratorStalePartialBuffer() {
        int[] n = {0};
        return pull(Stream.of(1, 2, 3).flatMap(x -> Stream.of(x, x * 10))
            .peek(y -> { if (y == 20 && n[0]++ == 0) throw new IllegalStateException("t" + y); }).iterator());
    }
    /** The same on the first pull, with two elements buffered: the JDK skips the first slot. */
    public static String countedIteratorStalePartialBufferFirstPull() {
        int[] n = {0};
        return pull(Stream.of(1, 2, 3).flatMap(x -> Stream.of(x, x * 10, x * 100))
            .peek(y -> { if (y == 100 && n[0]++ == 0) throw new IllegalStateException("t" + y); }).iterator());
    }
    /** A stage after a {@code flatMap} threw on the second of its elements. */
    public static String countedIteratorStalePartialBufferMap() {
        int[] n = {0};
        return pull(Stream.of(1, 2, 3).flatMap(x -> Stream.of(x, x * 10, x * 100))
            .map(y -> { if (y == 10 && n[0]++ == 0) throw new IllegalStateException("m"); return y; }).iterator());
    }
    /** The action's {@code hasNext()} pulls the element the loop would hand it next. */
    public static String countedForEachRemainingActionHasNext() {
        Iterator<Integer> it = Stream.of(1, 2, 3, 4).map(x -> x).iterator();
        log("n" + it.next());
        it.forEachRemaining(x -> { log("a" + x); if (x == 2) log("h" + it.hasNext()); });
        return it.hasNext() + "," + it.next() + "|" + LOG;
    }
    /** The action's {@code next()} takes an element out from under the loop. */
    public static String countedForEachRemainingActionNext() {
        Iterator<Integer> it = Stream.of(1, 2, 3, 4, 5).map(x -> x).iterator();
        it.hasNext();
        it.forEachRemaining(x -> { log("a" + x); if (x == 1) log("x" + it.next()); });
        return LOG.toString();
    }
    /** The action starts another {@code forEachRemaining} on the same iterator. */
    public static String countedForEachRemainingActionNested() {
        Iterator<Integer> it = Stream.of(1, 2, 3).map(x -> x).iterator();
        it.hasNext();
        it.forEachRemaining(x -> { log("a" + x); if (x == 1) it.forEachRemaining(y -> log("b" + y)); });
        return LOG.toString();
    }
    @SuppressWarnings({"rawtypes", "unchecked"})
    static String rawGenerator(boolean sized, java.util.function.IntFunction generator) {
        Stream<Integer> stream = sized ? Stream.of(1, 2) : Stream.of(1, 2).filter(x -> true);
        return String.valueOf(stream.toArray(generator).length);
    }
    /** A raw generator's {@code int[]} is cast to the erased {@code Object[]}: a ClassCastException. */
    public static String countedToArrayRawPrimitiveUnsized() {
        return rawGenerator(false, int[]::new);
    }
    public static String countedToArrayRawPrimitiveSized() {
        return rawGenerator(true, int[]::new);
    }
    /** An empty {@code int[]} is a shared array, still no {@code Object[]}. */
    public static String countedToArrayRawPrimitiveEmpty() {
        return String.valueOf(Stream.<Integer>empty().toArray(rawEmptyInts()).length);
    }
    @SuppressWarnings("rawtypes")
    static java.util.function.IntFunction rawEmptyInts() { return n -> new int[0]; }
    /** A raw generator that returns no array at all. */
    public static String countedToArrayRawNonArrayUnsized() {
        return rawGenerator(false, n -> "s");
    }
    public static String countedToArrayRawNonArraySized() {
        return rawGenerator(true, n -> "s");
    }
    static Iterator<Integer> kept;

    /** Leaves an iterator in a static field, as a mod's cache would. */
    public static String keepIterator() {
        kept = Stream.of(1, 2).map(x -> x).iterator();
        return "kept";
    }

    /** A later run's own iterator must not answer to the kept one's handle. */
    public static String useKeptIterator() {
        Iterator<Integer> own = Stream.of(7, 8).map(x -> x).iterator();
        return own.next() + "," + kept.next();
    }

    public static String rows() {
        StringBuilder s = new StringBuilder();
        for (int i = 0; i < NAMES.size(); i++) row(s, NAMES.get(i), BODIES.get(i));
        return s.toString();
    }

    public static void main(String[] args) { System.out.print(rows()); }
}

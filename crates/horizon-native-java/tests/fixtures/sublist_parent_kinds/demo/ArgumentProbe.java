package demo;

import java.util.*;
import java.util.concurrent.CopyOnWriteArrayList;

/**
 * Differential oracle for stale sub-lists passed as arguments to jar helpers,
 * non-reading JDK wrappers, reading JDK helpers/constructors, and wrapped in
 * Collections.unmodifiableList / Collections.synchronizedList.
 *
 * Results are read directly inline (no shared helper wrapping reads) so
 * counting cannot mask silent mismatches.
 */
public final class ArgumentProbe {
    static String untouched(List<String> l) { return "untouched"; }
    static String untouchedObject(Object o) { return "untouched"; }
    static String show(List<String> l) {
        try { return l.toString(); } catch (Exception e) { return "caught " + e.getClass().getSimpleName(); }
    }
    static String get0(List<String> l) {
        try { return l.get(0); } catch (Exception e) { return "caught " + e.getClass().getSimpleName(); }
    }
    static String oob(List<String> l) {
        try { return l.get(5); } catch (Exception e) { return "caught " + e.getClass().getSimpleName(); }
    }
    static String showViaObject(Object o) {
        try { return o.toString(); } catch (Exception e) { return "caught " + e.getClass().getSimpleName(); }
    }
    String inst(List<String> l) {
        try { return l.toString(); } catch (Exception e) { return "caught " + e.getClass().getSimpleName(); }
    }

    static List<String> staleView(boolean cow) {
        if (cow) {
            List<String> p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
            List<String> v = p.subList(0, 2);
            p.set(0, "z");
            return v;
        }
        List<String> p = new ArrayList<>(List.of("a", "b", "c"));
        List<String> v = p.subList(0, 2);
        p.add("q");
        return v;
    }

    // -------------------------------------------------------------------------
    // 1. Direct argument probes (18 exact cases; System.identityHashCode is in
    //    argumentCounted below because identity hashes are deliberately counted).
    // -------------------------------------------------------------------------
    public static String directExact(int id) {
        boolean cow = id >= 9;
        int op = id % 9;
        List<String> v = staleView(cow);
        try {
            return switch (op) {
                case 0 -> {
                    Object r = Objects.requireNonNull(v);
                    yield r == v ? "same view" : "other";
                }
                case 1 -> Collections.unmodifiableList(v).getClass().getName();
                case 2 -> Collections.synchronizedList(v).getClass().getName();
                case 3 -> String.valueOf(Optional.of(v).isPresent());
                case 4 -> {
                    List<Object> o = new ArrayList<>();
                    o.add(v);
                    yield String.valueOf(o.size());
                }
                case 5 -> String.valueOf(new ArrayList<>(v).size());
                case 6 -> String.valueOf(Objects.equals(v, v));
                case 7 -> untouched(v);
                case 8 -> untouchedObject(v);
                default -> "bad:" + id;
            };
        } catch (Exception e) {
            return e.getClass().getSimpleName();
        }
    }

    // -------------------------------------------------------------------------
    // 2. Jar helper & discrimination probes (10 exact cases).
    // -------------------------------------------------------------------------
    public static String helperAndDiscriminate(int id) {
        return switch (id) {
            case 0 -> {
                List<String> v = staleView(true);
                yield show(v);
            }
            case 1 -> {
                List<String> v = staleView(true);
                yield get0(v);
            }
            case 2 -> {
                List<String> v = staleView(false);
                yield show(v);
            }
            case 3 -> {
                List<String> v = staleView(true);
                try { yield v.toString(); } catch (Exception e) { yield "caught " + e.getClass().getSimpleName(); }
            }
            case 4 -> {
                List<String> p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
                List<String> v = p.subList(0, 2);
                v.forEach(x -> p.set(2, "z"));
                yield show(p) + "/" + show(v);
            }
            case 5 -> untouched(staleView(false));
            case 6 -> oob(new ArrayList<>(List.of("a")));
            case 7 -> new ArgumentProbe().inst(staleView(false));
            case 8 -> showViaObject(staleView(false));
            case 9 -> {
                Object[] box = { staleView(false) };
                yield showViaObject(box[0]);
            }
            default -> "bad:" + id;
        };
    }

    // -------------------------------------------------------------------------
    // 3. JDK reading/non-reading argument edge cases & wrapper delegation
    //    (64 exact cases: 30 paired ArrayList/COW + 4 standalone).
    // -------------------------------------------------------------------------
    public static String argumentExtra(int id) {
        if (id < 60) {
            boolean cow = id >= 30;
            int op = id % 30;
            List<String> v = staleView(cow);
            try {
                return switch (op) {
                    case 0 -> String.valueOf(Objects.equals(v, List.of("a", "b")));
                    case 1 -> String.valueOf(Objects.equals(List.of("a", "b"), v));
                    case 2 -> String.valueOf(Objects.equals(v, "not-a-list"));
                    case 3 -> String.valueOf(Objects.equals(null, v));
                    case 4 -> Objects.toString(v);
                    case 5 -> String.valueOf(Objects.hashCode(v));
                    case 6 -> String.valueOf(Objects.hash(v));
                    case 7 -> String.valueOf(v);
                    case 8 -> new StringBuilder().append(v).toString();
                    case 9 -> "" + v;
                    case 10 -> String.valueOf(List.copyOf(v).size());
                    case 11 -> String.valueOf(new LinkedList<>(v).size());
                    case 12 -> String.valueOf(new HashSet<>(v).size());
                    case 13 -> String.valueOf(new ArrayDeque<>(v).size());
                    case 14 -> String.valueOf(new ArrayList<String>().addAll(v));
                    case 15 -> String.valueOf(new ArrayList<String>().removeAll(v));
                    case 16 -> String.valueOf(new ArrayList<>(List.of("a")).removeAll(v));
                    case 17 -> String.valueOf(new HashSet<String>().equals(v));
                    case 18 -> String.valueOf(List.of("a", "b").equals(v));
                    case 19 -> String.valueOf(Collections.unmodifiableList(v).size());
                    case 20 -> Collections.unmodifiableList(v).get(0);
                    case 21 -> Collections.unmodifiableList(v).get(99);
                    case 22 -> String.valueOf(Collections.unmodifiableList(v).add("x"));
                    case 23 -> {
                        List<String> u = Collections.unmodifiableList(v);
                        yield String.valueOf(u.equals(u));
                    }
                    case 24 -> String.valueOf(Collections.unmodifiableList(v).equals(List.of("a", "b")));
                    case 25 -> Collections.unmodifiableList(v).subList(0, 1).getClass().getName();
                    case 26 -> "" + Collections.unmodifiableList(v);
                    case 27 -> String.valueOf(new ArrayList<>(Collections.unmodifiableList(v)).size());
                    case 28 -> String.valueOf(Collections.synchronizedList(v).size());
                    case 29 -> {
                        List<String> s = Collections.synchronizedList(v);
                        yield String.valueOf(s.equals(s)) + "/" + v.getClass().getName();
                    }
                    default -> "bad:" + id;
                };
            } catch (Exception e) {
                return e.getClass().getSimpleName();
            }
        }
        try {
            return switch (id) {
                case 60 -> {
                    List<String> p = new LinkedList<>(List.of("a", "b", "c"));
                    List<String> v = p.subList(0, 2);
                    p.add("q");
                    yield Collections.unmodifiableList(v).getClass().getName()
                        + "/" + Collections.synchronizedList(v).getClass().getName();
                }
                case 61 -> String.valueOf(Collections.unmodifiableList(Collections.synchronizedList(staleView(false))).size());
                case 62 -> String.valueOf(Collections.synchronizedList(Collections.unmodifiableList(staleView(true))).size());
                case 63 -> String.valueOf(Objects.equals(Collections.synchronizedList(staleView(true)), List.of("a", "b")));
                case 64 -> String.valueOf(Collections.addAll(staleView(true), "x"));
                default -> "bad:" + id;
            };
        } catch (Exception e) {
            return e.getClass().getSimpleName();
        }
    }

    // -------------------------------------------------------------------------
    // 4. Explicitly counted cases:
    //    - 0, 1: `System.identityHashCode(v)` on stale ArrayList / COW views
    //    - 2: `Collections.addAll(staleView(false))` (0 varargs: unmodelled
    //      `Collections.addAll`, must NOT throw CME before counting)
    // -------------------------------------------------------------------------
    public static String argumentCounted(int id) {
        try {
            return switch (id) {
                case 0 -> {
                    List<String> v = staleView(false);
                    yield String.valueOf(System.identityHashCode(v) == System.identityHashCode(v));
                }
                case 1 -> {
                    List<String> v = staleView(true);
                    yield String.valueOf(System.identityHashCode(v) == System.identityHashCode(v));
                }
                case 2 -> String.valueOf(Collections.addAll(staleView(false)));
                default -> "bad:" + id;
            };
        } catch (Exception e) {
            return e.getClass().getSimpleName();
        }
    }

    public static void main(String[] args) {
        String mode = args.length > 0 ? args[0] : "direct";
        switch (mode) {
            case "direct" -> {
                for (int i = 0; i < 18; i++) {
                    System.out.println(i + "=" + directExact(i));
                }
            }
            case "helpers" -> {
                for (int i = 0; i < 10; i++) {
                    System.out.println(i + "=" + helperAndDiscriminate(i));
                }
            }
            case "extra" -> {
                for (int i = 0; i < 65; i++) {
                    System.out.println(i + "=" + argumentExtra(i));
                }
            }
        }
    }
}

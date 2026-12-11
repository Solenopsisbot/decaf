package decaf.rt;

import java.util.*;

/** Test recording transport. Check exact route, arguments and counter without loading JNI. */
public class Bridge {
    static final List<String> rows = new ArrayList<>();
    static final List<Object> MODELLED = List.of("modelled");
    static int unknown;
    static final List<String> refused = new ArrayList<>();
    static int statics;
    /** Every constructor route the shims took, as its facts row. */
    static final List<String> constructors = new ArrayList<>();
    public static Object arg(Object o) { return o; }
    /** No native shim index in the recording transport: ShimFields reads the jar's own index. */
    static int tryIsShim(String digest, String internalName) { return -1; }
    public static int alias(int declaration, String owner) {
        String[] row = rows.get(declaration).split(" ");
        row[2] = owner;
        rows.add(String.join(" ", row));
        return rows.size() - 1;
    }
    public static Refused refuse(String what) {
        refused.add(what);
        throw new Refused(what);
    }
    public static Refused refuseConstructor(int member, String externalSuperclass) {
        refused.add("constructor " + externalSuperclass);
        throw new Refused(externalSuperclass);
    }
    public static void putStatic(int member, Object value) { throw new AssertionError(rows.get(member)); }
    public static void putField(int member, Object receiver, Object value) { throw new AssertionError(rows.get(member)); }
    public static int unI(Object o) { return (int)o; }
    public static Object call(int id, Object receiver, Object[] args) {
        String[] row = rows.get(id).split(" ");
        if (row[3].equals("<init>") && receiver != null) { constructors.add(rows.get(id)); return null; }
        if (row[2].equals("net/minecraft/shimtest/Surface") && row[3].equals("absent") && row[4].equals("(I)I")
                && receiver == null && Arrays.equals(args, new Object[]{826})) { unknown++; return 43; }
        if (row[3].equals("inheritedNumber") && receiver != null)
            return switch (row[2]) {
                case "net/minecraft/shimtest/Surface$Middle" -> 83;
                case "net/minecraft/shimtest/Surface" -> 84;
                default -> throw new AssertionError(row[2]);
            };
        throw new AssertionError(rows.get(id));
    }
    public static Object getField(int id, Object receiver) {
        if (rows.get(id).contains(" net/minecraft/shimtest/Surface field I ") && receiver != null) return 29;
        throw new AssertionError(rows.get(id));
    }
    public static Object getStatic(int id) {
        String row = rows.get(id);
        if (row.contains(" net/minecraft/shimtest/Surface dynamic I ")) return 31;
        // A static reference field the host does not model: counted, and answered with
        // the neutral null `StdHost::get_static` gives such a field.
        if (row.contains(" net/minecraft/shimtest/Surface MODELLED ")) return MODELLED;
        if (row.contains(" net/minecraft/shimtest/Surface UNMODELLED")) {
            statics++;
            return null;
        }
        throw new AssertionError(row);
    }

    /** A constructor lane: like `call`, it initializes the receiver and answers nothing. */
    private static boolean constructor(int id, long recv) {
        boolean init = recv == 61 && rows.get(id).contains(" <init> ");
        if (init) constructors.add(rows.get(id));
        return init;
    }

    public static long linkHandle(Object o) { return o == null ? 0 : 61; }
    public static long linkReceiver(Object o) { return linkHandle(o); }
    public static long invoke0(int id, long recv) {
        if (constructor(id, recv)) return 0;
        String[] row = rows.get(id).split(" ");
        // An inherited call's lane stub asks with its alias row: answer by the owner it names.
        if (row[3].equals("inheritedNumber") && recv == 61)
            return switch (row[2]) {
                case "net/minecraft/shimtest/Surface$Middle" -> 83;
                case "net/minecraft/shimtest/Surface" -> 84;
                default -> throw new AssertionError(row[2]);
            };
        throw new AssertionError(id);
    }
    public static long invoke1(int id, long recv, long a) {
        if (constructor(id, recv)) return 0;
        if (rows.get(id).contains(" net/minecraft/shimtest/Surface absent (I)I ") && recv == 0 && a == 826) {
            unknown++; return 43;
        }
        throw new AssertionError(id);
    }
    public static long invoke2(int id, long recv, long a, long b) {
        if (constructor(id, recv)) return 0;
        throw new AssertionError(id);
    }
    public static long invoke3(int id, long recv, long a, long b, long d) {
        if (constructor(id, recv)) return 0;
        if (id != 27 || recv != 0 || a != Float.floatToRawIntBits(-0.0f)
                || b != Double.doubleToRawLongBits(-7.25) || d != 61) throw new AssertionError(id);
        return Double.doubleToRawLongBits(-13.5);
    }
    public static Object object0(int id, long recv) {
        if (constructor(id, recv)) return null;
        throw new AssertionError(id);
    }
    public static Object object1(int id, long recv, long a) {
        if (constructor(id, recv)) return null;
        throw new AssertionError(id);
    }
    public static Object object2(int id, long recv, long a, long b) {
        if (constructor(id, recv)) return null;
        if (id != 29 || recv != 0 || a != -9 || b != 0) throw new AssertionError(id);
        return "real reference";
    }
    public static Object object3(int id, long recv, long a, long b, long d) {
        if (constructor(id, recv)) return null;
        throw new AssertionError(id);
    }
}

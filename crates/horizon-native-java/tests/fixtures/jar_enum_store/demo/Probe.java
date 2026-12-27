package demo;

import java.lang.reflect.Array;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.function.Supplier;

/** Jar enum constants stored and copied into arrays. */
public class Probe {
    public interface Marker {}

    interface Wide extends Marker, Supplier<String> {}

    public enum Plain { A }

    enum Task implements Runnable, Wide {
        A,
        BODY { @Override public String get() { return "body"; } };

        @Override public void run() {}
        @Override public String get() { return "task"; }
    }

    enum Op {
        ADD { @Override int of(int x) { return x + 1; } },
        NEG { @Override int of(int x) { return -x; } };

        abstract int of(int x);
    }

    /** Its interface's own interfaces are not in the jar. */
    public enum Far implements missing.Runs {
        A;

        @Override public void run() {}
    }

    /** A Mixin of the test adds `Marker` and `Runnable`. */
    public enum Woven { A }

    private static String thrown(RuntimeException e) {
        return e.getClass().getSimpleName() + ":" + e.getMessage();
    }

    private static String put(Object[] array, Object value) {
        try {
            array[0] = value;
            return "ok";
        } catch (RuntimeException e) {
            return thrown(e) + (array[0] == null);
        }
    }

    private static String copy(Object[] from, Object[] to, int at) {
        try {
            System.arraycopy(from, 0, to, at, from.length);
            return "ok";
        } catch (RuntimeException e) {
            return thrown(e);
        }
    }

    public static String plain() {
        Object v = Plain.A;
        return put(new Number[1], v) + "|" + put(new Thread[1], v) + "|" + put(new Runnable[1], v)
            + "|" + put(new CharSequence[1], v) + "|" + put(new List[1], v) + "|" + put(new Marker[1], v)
            + "|" + put(new Probe[1], v) + "|" + put(new Task[1], v)
            + "|" + put(new Plain[1], v) + "|" + put(new Enum[1], v) + "|" + put(new Comparable[1], v)
            + "|" + put(new java.io.Serializable[1], v)
            + "|" + put(new java.lang.constant.Constable[1], v) + "|" + put(new Object[1], v);
    }

    public static String interfaces() {
        Object v = Task.A;
        Object body = Task.BODY;
        return put(new Runnable[1], v) + "|" + put(new Marker[1], v) + "|" + put(new Wide[1], v)
            + "|" + put(new Supplier[1], v) + "|" + put(new CharSequence[1], v)
            + "|" + put(new Callable[1], v) + "|" + put(new Op[1], v)
            + "|" + put(new Task[1], body) + "|" + put(new Runnable[1], body)
            + "|" + put(new Marker[1], body) + "|" + put(new Supplier[1], body)
            + "|" + put(new CharSequence[1], body);
    }

    public static String bodies() {
        return put(new Op[1], Op.ADD) + "|" + put(new Enum[1], Op.ADD) + "|" + put(new Comparable[1], Op.NEG)
            + "|" + put(new Runnable[1], Op.ADD) + "|" + put(new Marker[1], Op.NEG)
            + "|" + put(new Number[1], Op.NEG);
    }

    /** The elements before the first misfit are copied, the rest of the target is kept. */
    public static String arraycopies() {
        CharSequence[] text = {"0", "1", "2", "3", "4"};
        String mixed = copy(new Object[] {null, "s", Plain.A, "z"}, text, 1);
        Runnable[] runs = new Runnable[3];
        String tasks = copy(new Object[] {Task.A, Plain.A, Task.BODY}, runs, 0);
        Marker[] markers = new Marker[2];
        String held = copy(new Object[] {Task.BODY, Op.ADD}, markers, 0);
        Runnable[] typed = new Runnable[2];
        return mixed + "|" + text[0] + text[1] + text[2] + text[3] + text[4]
            + "|" + tasks + "|" + (runs[0] == Task.A) + (runs[1] == null) + (runs[2] == null)
            + "|" + held + "|" + (markers[0] == Task.BODY) + (markers[1] == null)
            + "|" + copy(new Plain[] {Plain.A}, typed, 0) + "|" + (typed[0] == null)
            + "|" + copy(new Plain[] {null}, typed, 0)
            + "|" + copy(new Task[] {Task.A, Task.BODY}, typed, 0) + "|" + (typed[1] == Task.BODY);
    }

    public static String copies() {
        StringBuilder out = new StringBuilder();
        try {
            Arrays.copyOf(new Object[] {null, Plain.A}, 2, Runnable[].class);
            out.append("ok");
        } catch (RuntimeException e) {
            out.append(thrown(e));
        }
        Runnable[] copied = Arrays.copyOf(new Object[] {Task.A, Task.BODY}, 3, Runnable[].class);
        out.append('|').append(copied[1] == Task.BODY).append(copied[2] == null);
        ArrayList<Object> list = new ArrayList<>();
        list.add(Task.A);
        list.add(Plain.A);
        Runnable[] target = new Runnable[2];
        for (Runnable[] array : new Runnable[][] {new Runnable[0], target}) {
            try {
                list.toArray(array);
                out.append("|ok");
            } catch (RuntimeException e) {
                out.append('|').append(thrown(e));
            }
        }
        out.append('|').append(target[0] == Task.A).append(target[1] == null);
        Runnable[] kept = {Task.A};
        try {
            Array.set(kept, 0, Plain.A);
            out.append("|ok");
        } catch (RuntimeException e) {
            out.append('|').append(thrown(e));
        }
        try {
            Arrays.fill((Object[]) kept, Plain.A);
            out.append("|ok");
        } catch (RuntimeException e) {
            out.append('|').append(thrown(e));
        }
        return out.append('|').append(kept[0] == Task.A).toString();
    }

    /** A `String` spelled like Decaf's old constant markers, then the constant. */
    public static String spelled() {
        return put(new CharSequence[1], "enum/demo/Probe$Plain/A") + "|" + put(new CharSequence[1], Plain.A);
    }

    /** 1 when the array takes the value. */
    public static int runnable(Object v) { return put(new Runnable[1], v).equals("ok") ? 1 : 0; }

    public static int marker(Object v) { return put(new Marker[1], v).equals("ok") ? 1 : 0; }

    public static int number(Object v) { return put(new Number[1], v).equals("ok") ? 1 : 0; }

    public static void main(String[] args) {
        System.out.println("plain=" + plain());
        System.out.println("interfaces=" + interfaces());
        System.out.println("bodies=" + bodies());
        System.out.println("arraycopies=" + arraycopies());
        System.out.println("copies=" + copies());
        System.out.println("spelled=" + spelled());
        for (Object v : new Object[] {Plain.A, Far.A, Woven.A}) {
            System.out.println(v.getClass().getSimpleName() + "=" + runnable(v) + marker(v) + number(v));
        }
    }
}

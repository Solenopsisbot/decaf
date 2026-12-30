package g;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.AtomicInteger;

/** Stands for a world root. */
public class Thing implements Cloneable {
    public static final AtomicInteger IDS = new AtomicInteger();
    public static final List<String> NAMES = List.of("a", "b");
    public static int shared = 5;

    public int age;
    public long time;
    public double x;
    public float turn;
    public boolean gone;
    public byte small;
    public short medium;
    public char letter;
    public String label;
    public Object owner;
    public final int id;
    public final List<String> tags = new ArrayList<>();
    protected volatile int guarded;

    public Thing(int id) {
        this.id = id;
        age = 1;
        time = 2L;
        x = 3.5;
        turn = 4.5f;
        label = "real";
        guarded = 9;
        IDS.incrementAndGet();
    }

    public static void share(int v) {
        shared = v;
    }

    public void tick() {
        age++;
        moved();
    }

    protected void moved() {
        x += 1;
    }

    public int age() {
        return age;
    }

    public long later(long by, double unused, int more) {
        return time + by + more;
    }

    public String label() {
        return label;
    }

    /** Its code starts at a branch target. */
    public int spin() {
        while (true) {
            if (age++ > 3) return age;
        }
    }

    public Thing copy() {
        try {
            return (Thing) clone();
        } catch (CloneNotSupportedException e) {
            throw new AssertionError(e);
        }
    }

    public void change() {
        age = 100;
        time = 100;
        x = 100;
        turn = 100;
        gone = true;
        small = 100;
        medium = 100;
        letter = 'x';
        label = "changed";
        guarded = 100;
        tags.add("t");
    }

    public class Part {
        public int of() {
            return age;
        }
    }

    public int take(Object given) {
        return given == null ? 0 : 1;
    }
}

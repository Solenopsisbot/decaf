package m;

import java.io.ObjectStreamClass;
import java.lang.reflect.Field;
import java.util.Arrays;

import g.Bag;
import g.Living;
import g.Stone;
import g.Store;
import g.Thing;

/** Prints what a mod can see before the stop. The text must be the same with and without the transform. */
public class Before {
    public static class Saved extends Store implements java.io.Serializable {
        public Saved() {
            super(1);
        }
    }

    static void failing(String what, Runnable r) {
        try {
            r.run();
            System.out.println(what + ": no failure");
        } catch (RuntimeException e) {
            System.out.println(what + ": " + e + " " + Arrays.asList(e.getStackTrace()).subList(0, 2));
        }
    }

    static Thing none;

    public static void main(String[] a) throws Throwable {
        Pet p = new Pet(4, "me");
        for (var e : Reads.ALL.entrySet()) System.out.println(e.getKey() + " " + e.getValue().of(p));
        for (var e : Reads.RAW.entrySet()) System.out.println(e.getKey() + " " + e.getValue().of(p));
        int v = 40;
        for (var e : Writes.ALL.entrySet()) {
            e.getValue().to(p, ++v);
            System.out.println(e.getKey() + " " + p.age);
        }
        Writes.Counter c = new Writes.Counter(5);
        for (var e : Writes.RAW.entrySet()) {
            e.getValue().to(c, ++v);
            System.out.println(e.getKey() + " " + c.age + " " + c.n);
        }
        Writes.each(p);
        System.out.println(Writes.all(p));
        p.tick();
        System.out.println(p.agePlusFur() + " " + p.health + " " + p.guard() + " " + p.owner() + " " + p.new Inner().seen()
            + " " + p.new Part().of() + " " + p.later(1, 2, 3) + " " + p.spin() + " " + p.copy().age + " " + p.id);
        Store s = new Store(8);
        s.grow();
        System.out.println(s.count + " " + s.limit + " " + new Stone(2).looks + " " + new Bag(1, new java.util.ArrayList<>()));
        System.out.println(Thing.IDS + " " + Thing.NAMES + " " + Thing.shared);
        Thing[] array = {null};
        failing("read of a null field", () -> System.out.println(none.age));
        failing("read of a null element", () -> System.out.println(array[0].label));
        failing("read of a null result", () -> System.out.println(give().time));
        failing("write to null", () -> none.age = 1);
        failing("wide write to null", () -> none.time = 1);
        failing("wide write to a null local", () -> {
            Thing t = array[0];
            t.x = 2;
        });
        for (Class<?> k : new Class<?>[] {Thing.class, Living.class, Store.class, Stone.class, Bag.class, Pet.class}) {
            System.out.println(k.getName() + " " + Arrays.stream(k.getDeclaredFields()).map(Field::toString).toList()
                + " " + k.getDeclaredMethods().length + " " + Arrays.toString(k.getInterfaces()) + " " + k.isRecord()
                + " " + k.toGenericString());
        }
        System.out.println(Arrays.toString(Bag.class.getRecordComponents()) + " " + new Bag(1, null).equals(new Bag(1, null)));
        System.out.println(ObjectStreamClass.lookupAny(Saved.class).getSerialVersionUID() + " "
            + ObjectStreamClass.lookupAny(Store.class).getSerialVersionUID());
        try {
            Thing.class.getDeclaredField("decaf$mark");
            System.out.println("the mark shows");
        } catch (NoSuchFieldException e) {
            System.out.println(e);
        }
    }

    static Thing give() {
        return null;
    }
}

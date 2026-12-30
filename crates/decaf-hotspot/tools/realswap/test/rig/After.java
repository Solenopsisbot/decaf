package decaf.rt.real.swap;

import java.lang.classfile.ClassFile;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

import g.Bag;
import g.Living;
import g.Stone;
import g.Store;
import g.Thing;
import m.Pet;
import m.Reads;
import m.Writes;

/** The tests after the stop. Started on the class path, with {@link Guard} on the boot path. */
public final class After {
    static int checks;
    static int failed;

    static void check(boolean ok, String what) {
        checks++;
        if (!ok) {
            failed++;
            System.out.println("FAILED " + what);
        }
    }

    interface Run {
        Object go() throws Throwable;
    }

    static final Object THREW = "counted";

    /** What the run gives, or that it was counted. A count must also be in the record. */
    static Object of(Run r) {
        long before = Guard.counts().values().stream().mapToLong(Long::longValue).sum();
        try {
            return r.go();
        } catch (Counted c) {
            long after = Guard.counts().values().stream().mapToLong(Long::longValue).sum();
            check(after > before, "a count is recorded before it is thrown: " + c);
            return THREW;
        } catch (Throwable t) {
            return t.toString();
        }
    }

    static final Map<String, Object> ANSWERS = new HashMap<>();
    static final Map<String, Object> PUT = new HashMap<>();
    static final List<String> CURRENT = new ArrayList<>();
    static Object method = Host.RUN;
    static boolean weaves;

    public static void main(String[] a) throws Throwable {
        Pet early = new Pet(1, "early");
        Store store = new Store(8);
        Bag bag = new Bag(1, new ArrayList<>());
        Stone stone = new Stone(2);
        check(Guard.class.getClassLoader() == null, "Guard is on the boot path");

        // A handle constant is the one access with nothing to stand before: it must be reported.
        ClassDesc k = ClassDesc.of("m.Constant");
        byte[] b = ClassFile.of().build(k, cb -> cb.withMethodBody("h", MethodTypeDesc.of(ConstantDescs.CD_MethodHandle),
            ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, c -> c.ldc(MethodHandleDesc.ofField(
                DirectMethodHandleDesc.Kind.GETTER, ClassDesc.of("g.Thing"), "age", ConstantDescs.CD_int)).areturn()));
        new ClassLoader(After.class.getClassLoader()) {
            Class<?> define() {
                return defineClass("m.Constant", b, 0, b.length);
            }
        }.define();

        List<String> open = Guard.stop(new Host() {
            @Override public Object read(Object self, int handle, String field) {
                return ANSWERS.getOrDefault(field, COUNT);
            }

            @Override public boolean write(Object self, int handle, String field, Object value) {
                PUT.put(field, value);
                return ANSWERS.containsKey(field);
            }

            @Override public Object call(Object self, int handle, String m, boolean woven, Object[] args) {
                if (m.startsWith("g/Thing#later")) return method == RUN ? RUN : (Object) ((Long) args[0] + (Integer) args[2] + handle);
                return method;
            }

            @Override public boolean weaves(String m) {
                return weaves;
            }

            @Override public boolean current(Object self, String field) {
                return CURRENT.contains(field);
            }
        });
        check(open.size() == 1 && open.getFirst().contains("m/Constant"), "the handle constant is reported: " + open);

        hostBacked();
        real(early, store, bag, stone);
        methods();
        System.out.println(checks + " checks, " + failed + " failed");
        if (failed > 0) System.exit(1);
    }

    static void hostBacked() throws Throwable {
        Pet p = (Pet) Guard.allocate(Pet.class, 7);
        check(Guard.handle(p) == 7, "handle");
        for (var e : Reads.ALL.entrySet()) {
            check(of(() -> e.getValue().of(p)) == THREW, "no answer: " + e.getKey());
        }
        ANSWERS.put("g/Thing#age:I", 33);
        for (var e : Reads.ALL.entrySet()) {
            check(Integer.valueOf(33).equals(of(() -> e.getValue().of(p))), "answered: " + e.getKey());
        }
        ANSWERS.put("g/Thing#age:I", "a string");
        check(of(() -> p.age) == THREW, "an answer of another type");
        ANSWERS.remove("g/Thing#age:I");
        check(of(() -> p.age) == THREW, "an old answer left in the field is not used again");
        for (var e : Reads.RAW.entrySet()) check(of(() -> e.getValue().of(p)) == THREW, "raw read: " + e.getKey());
        for (var e : Writes.ALL.entrySet()) {
            PUT.clear();
            check(of(() -> {
                e.getValue().to(p, 5);
                return "done";
            }) == THREW, "write refused: " + e.getKey());
            check(Integer.valueOf(5).equals(PUT.get("g/Thing#age:I")), "the host saw it: " + e.getKey());
        }
        ANSWERS.put("g/Thing#age:I", 1);
        for (var e : Writes.ALL.entrySet()) {
            check("done".equals(of(() -> {
                e.getValue().to(p, 5);
                return "done";
            })), "write taken: " + e.getKey());
        }
        ANSWERS.clear();
        Thing c = (Thing) Guard.allocate(Writes.Counter.class, 8);
        for (var e : Writes.RAW.entrySet()) {
            check(of(() -> {
                e.getValue().to(c, 5);
                return "done";
            }) == THREW, "raw write: " + e.getKey());
        }
        // Fields of the mod's subclass, a final field, a protected one, an inner class.
        check(of(p::agePlusFur) == THREW, "inherited through the subclass");
        ANSWERS.put("g/Thing#age:I", 4);
        check(of(p::agePlusFur) == THREW, "the subclass's own field is unset");
        ANSWERS.put("m/Pet#fur:I", 6);
        check(Integer.valueOf(10).equals(of(p::agePlusFur)), "both answered");
        check(of(p::owner) == THREW, "a mod's private final field");
        check(of(p::guard) == THREW, "a protected field");
        check(of(() -> p.id) == THREW, "a final field");
        check(Integer.valueOf(4).equals(of(() -> p.new Inner().seen())), "an inner class of the mod");
        check(Integer.valueOf(4).equals(of(() -> p.new Part().of())), "an inner class of the game");
        check(of(p::copy) == THREW, "clone");
        // Values nobody could watch.
        ANSWERS.put("g/Thing#tags:Ljava/util/List;", new ArrayList<>());
        check(of(() -> p.tags) == THREW, "a list that can change");
        ANSWERS.put("g/Thing#tags:Ljava/util/List;", List.of("q"));
        check(List.of("q").equals(of(() -> p.tags)), "a constant list");
        // One write of each type arrives as itself.
        PUT.clear();
        for (String f : new String[] {"time:J", "x:D", "turn:F", "gone:Z", "small:B", "medium:S", "letter:C", "label:Ljava/lang/String;"}) {
            ANSWERS.put("g/Thing#" + f, f);
        }
        check(of(() -> {
            Writes.each(p);
            return "done";
        }).equals("done"), "a write of each type");
        check(PUT.equals(Map.of("g/Thing#time:J", 11L, "g/Thing#x:D", 12.5, "g/Thing#turn:F", 13.5f, "g/Thing#gone:Z", true,
            "g/Thing#small:B", (byte) 14, "g/Thing#medium:S", (short) 15, "g/Thing#letter:C", 'q',
            "g/Thing#label:Ljava/lang/String;", "mod")), "values and types " + PUT);
        ANSWERS.clear();
        ANSWERS.putAll(PUT);
        check("11 12.5 13.5 true 14 15 q mod".equals(of(() -> Writes.all(p))), "a read of each type");
        ANSWERS.clear();
        // A class whose fields nobody checks cannot stand for the host.
        check(of(() -> Guard.allocate(Stone.class, 9)) == THREW, "allocating an unchecked class");
        check(of(() -> ((Store) Guard.allocate(Store.class, 10)).limit) == THREW, "a state class, final field");
    }

    static void real(Pet early, Store store, Bag bag, Stone stone) throws Throwable {
        CURRENT.clear();
        check(of(() -> early.age) == THREW, "left behind by the stop, field changes in play");
        check(Integer.valueOf(1).equals(of(() -> early.id)), "left behind, field never changes");
        check("early".equals(of(early::owner)), "left behind, a mod's own field");
        check(of(() -> store.count) == THREW, "state class, changing field");
        check(Integer.valueOf(8).equals(of(() -> store.limit)), "state class, fixed field");
        check(of(() -> Store.class.getField("count").get(store)) == THREW, "state class by reflection");
        check(of(() -> {
            store.count = 3;
            return "done";
        }) == THREW, "a late write to an object Rust has read");
        CURRENT.add("g/Store#count:I");
        check(Integer.valueOf(0).equals(of(() -> store.count)), "declared current");
        check(of(bag::items) == THREW, "a record's container");
        check(of(bag::hashCode) == THREW && of(bag::toString) == THREW, "a record's own hashCode and toString");
        check(of(() -> new Bag(1, List.of()).equals(bag)) == THREW, "a record compared with a fresh one");
        check(Boolean.FALSE.equals(of(() -> new Bag(1, List.of()).equals("a"))), "a record compared with something else");
        check(Integer.valueOf(1).equals(of(bag::size)), "a record's number");
        check(Integer.valueOf(2).equals(of(() -> stone.hardness)) && Integer.valueOf(7).equals(of(() -> stone.looks)),
            "an unselected class is never asked about");
        check(of(() -> Thing.shared) == THREW, "a static that play changes");
        check(of(() -> Thing.class.getField("shared").get(null)) == THREW, "the same by reflection");
        check(List.of("a", "b").equals(of(() -> Thing.NAMES)), "a constant static");
        check(of(() -> new Pet(2, "late")) == THREW, "a constructor that takes from a shared counter");
        CURRENT.add("g/Thing#IDS:Ljava/util/concurrent/atomic/AtomicInteger;");

        // An object whose constructor ran after the stop is its own.
        long before = Guard.counts().values().stream().mapToLong(Long::longValue).sum();
        Pet late = new Pet(2, "late");
        for (var e : Reads.ALL.entrySet()) check(Integer.valueOf(1).equals(of(() -> e.getValue().of(late))), "real: " + e.getKey());
        for (var e : Reads.RAW.entrySet()) check(Integer.valueOf(1).equals(of(() -> e.getValue().of(late))), "real raw: " + e.getKey());
        int v = 50;
        for (var e : Writes.ALL.entrySet()) {
            int n = ++v;
            e.getValue().to(late, n);
            check(late.age == n, "real write: " + e.getKey());
        }
        method = Host.COUNT;
        late.tick();
        check(late.agePlusFur() == v + 1 + 4 && late.health == 19, "its methods run the game's own code");
        check(late.copy().age == v + 1, "its clone is real");
        Store s = new Store(3);
        s.grow();
        check(s.count == 1 && new Bag(2, new ArrayList<>()).items().isEmpty(), "state objects made after the stop");
        check(Guard.counts().values().stream().mapToLong(Long::longValue).sum() == before, "and none of it counts");
    }

    static void methods() throws Throwable {
        Living l = (Living) Guard.allocate(Living.class, 20);
        method = Host.COUNT;
        check(of(l::age) == THREW, "a method without an answer");
        method = 12;
        check(Integer.valueOf(12).equals(of(l::age)), "a method with one");
        method = "text";
        check("text".equals(of(l::label)), "a reference answer");
        check(of(l::age) == THREW, "a method answer of another type");
        method = new int[0];
        check(of(l::label) == THREW, "an array as a method answer");
        method = "x";
        check(Long.valueOf(24).equals(of(() -> l.later(1, 0.5, 3))), "arguments arrive in place");
        method = Host.RUN;
        ANSWERS.put("g/Thing#age:I", 9);
        check(Integer.valueOf(9).equals(of(l::age)), "the real body on the host's fields");
        check(of(() -> {
            l.tick();
            return "done";
        }) == THREW, "the real body stops at the first field the host lacks");
        method = 12;
        boolean isWoven = Rewriter.woven().contains("g/Thing#spin()I");
        check(isWoven, "a method whose code is not the jar's is woven " + Rewriter.woven());
        check(of(l::spin) == THREW, "a woven method's answer is refused");
        weaves = true;
        check(Integer.valueOf(12).equals(of(l::spin)), "unless the host does what the Mixins do");
        weaves = false;
        check(!Rewriter.woven().contains("g/Thing#age()I"), "an unchanged method is not woven");
        ANSWERS.clear();
    }
}

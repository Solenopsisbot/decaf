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
import g.Rules;
import g.Shelf;
import g.Stone;
import g.Store;
import g.Thing;
import m.Pet;
import m.Reads;
import m.Takes;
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
    static final List<Object> FIXED = new ArrayList<>();
    static final List<String> BORROWED = new ArrayList<>();
    static final List<String> LENT = new ArrayList<>();
    static Object method = Host.RUN;
    static boolean weaves;

    public static void main(String[] a) throws Throwable {
        Pet early = new Pet(1, "early");
        Store store = new Store(8);
        Bag bag = new Bag(1, new ArrayList<>());
        Stone stone = new Stone(2);
        Shelf[] shelves = {new Shelf("text", Map.of("a", List.of("b"))), new Shelf(new StringBuilder("x"), Map.of("a", new ArrayList<>())),
            new Shelf(List.of(List.of(new int[0])), new HashMap<>()), new Shelf(stone, null)};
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

        Rules rules = new Rules();
        check(Integer.valueOf(5).equals(Takes.read()), "before the stop nothing is checked");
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

            @Override public boolean lends(Object self, String field) {
                return LENT.contains(field);
            }

            @Override public boolean borrows(Object self, String member, Object given) {
                return BORROWED.contains(member);
            }

            @Override public boolean fixed(Object v) {
                return FIXED.contains(v);
            }

            @Override public boolean current(Object self, String field) {
                return CURRENT.contains(field);
            }
        });
        check(open.size() == 1 && open.getFirst().contains("m/Constant"), "the handle constant is reported: " + open);

        hostBacked();
        real(early, store, bag, stone);
        shelves(shelves);
        lent(rules);
        methods();
        added();
        answers();
        adopted();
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
        for (Class<?> w : new Class<?>[] {g.Loom.class, g.Loom.Big.class}) {
            check(of(() -> Guard.allocate(w, 11)) == THREW, "allocating past a constructor a Mixin changed: " + w);
            weaves = true;
            check(of(() -> Guard.allocate(w, 11)) instanceof g.Loom, "unless the host did that work");
            weaves = false;
        }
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

    /** Objects from before the stop whose fields are set once: the value decides. */
    static void shelves(Shelf[] s) {
        check(of(s[0]::count) == THREW, "a map whose lists grow");
        check("text".equals(of(s[0]::label)), "a string behind an Object field");
        check(of(s[1]::label) == THREW, "a builder behind an Object field");
        check(of(s[2]::label) == THREW, "an array deep inside a constant list");
        check(of(s[3]::label) instanceof Stone, "a game object behind an Object field");
        check("b".equals(of(() -> s[0].name(1))), "an array that is only read");
        check(Integer.valueOf(1).equals(of(() -> s[0].size("a"))), "a map that is only read");
        check(List.of("b").equals(of(() -> s[0].given("a"))), "constant all the way down");
        check(of(() -> s[1].given("a")) == THREW, "a constant map of a list that can grow");
        check(of(() -> s[2].given("a")) == THREW, "a map that can grow");
        check(!(of(() -> s[3].given("a")) == THREW), "null stays null");
        Shelf late = new Shelf(new StringBuilder(), new HashMap<>());
        check(Integer.valueOf(1).equals(of(late::count)), "an object made after the stop is its own");
    }

    /** A container the game only reads, in the hands of a mod. */
    static void lent(Rules rules) throws Throwable {
        check(Integer.valueOf(5).equals(of(Takes::read)), "a mod that only reads");
        check(Integer.valueOf(2).equals(of(() -> Takes.cell(rules))), "a mod that only reads an array");
        check(List.of("a").equals(of(Takes::name)), "a constant list may go anywhere");
        check(Integer.valueOf(1).equals(of(() -> Rules.of("a"))) && Integer.valueOf(1).equals(of(() -> rules.cell(0))), "the game's own reads");
        for (var e : Takes.bad(rules).entrySet()) check(of(() -> e.getValue().call()) == THREW, e.getKey());
        check(Integer.valueOf(5).equals(of(Takes::read)), "nothing was changed");
        LENT.add("g/Rules#TABLE:Ljava/util/Map;");
        check(of(() -> Takes.bad(rules).get("hands a static map on").call()) == Rules.TABLE, "unless the host lends it");
        LENT.clear();
    }

    /** An object of a class nobody has looked at is an answer only when the host speaks for it. */
    static void answers() throws Throwable {
        Living l = (Living) Guard.allocate(Living.class, 40);
        Object[] good = {null, new java.util.UUID(1, 2), "text", 4, new Stone(1), l, List.of(1), java.util.Optional.empty()};
        for (Object v : good) {
            ANSWERS.put("g/Thing#owner:Ljava/lang/Object;", v);
            check(of(() -> l.owner) == v, "a fixed answer: " + v);
        }
        for (Object v : new Object[] {new java.util.Date(0), new StringBuilder(), new java.util.HashMap<>(), new int[0]}) {
            ANSWERS.put("g/Thing#owner:Ljava/lang/Object;", v);
            check(of(() -> l.owner) == THREW, "an answer somebody can change: " + v.getClass());
        }
        java.util.Date d = new java.util.Date(0);
        ANSWERS.put("g/Thing#owner:Ljava/lang/Object;", d);
        FIXED.add(d);
        check(of(() -> l.owner) == d, "unless the host speaks for it");
        ANSWERS.clear();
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

    /** A field a Mixin added: the object's own from the first write, unknown before it. */
    static void added() throws Throwable {
        method = Host.RUN;
        var get = java.lang.invoke.MethodHandles.publicLookup().unreflect(Thing.class.getMethod("mod$extra"));
        var put = java.lang.invoke.MethodHandles.publicLookup().unreflect(Thing.class.getMethod("mod$extra", int.class));
        Living one = (Living) Guard.allocate(Living.class, 30);
        Living two = (Living) Guard.allocate(Living.class, 31);
        Object[] many = new Object[200];
        PUT.clear();
        check(of(() -> get.invoke(one)) == THREW, "an added field before a mod wrote it");
        check(of(() -> put.invoke(one, 5)) == null, "a mod writes it");
        check(Integer.valueOf(5).equals(of(() -> get.invoke(one))), "and reads it back");
        check(of(() -> get.invoke(two)) == THREW, "another object still has none");
        check(PUT.isEmpty(), "the host is not told");
        check(of(() -> one.health) == THREW, "the game's own field next to it is still asked for");
        for (int i = 0; i < many.length; i++) {
            many[i] = Guard.allocate(Living.class, 100 + i);
            put.invoke(many[i], i);
        }
        for (int i = 0; i < many.length; i++) {
            Object o = many[i];
            check(Integer.valueOf(i).equals(of(() -> get.invoke(o))), "own value " + i);
        }
    }

    /** An object built after the stop and handed over: two owners are never both believed. */
    static void adopted() throws Throwable {
        ANSWERS.clear();
        method = Host.RUN;
        Living host = (Living) Guard.allocate(Living.class, 400);
        Living mine = new Living(5);
        ANSWERS.put("g/Thing#owner:Ljava/lang/Object;", null);
        check(of(() -> {
            host.owner = mine;
            return "done";
        }) == THREW, "a field of the host's takes an object the JVM owns");
        BORROWED.add("g/Thing#owner:Ljava/lang/Object;");
        check("done".equals(of(() -> {
            host.owner = mine;
            return "done";
        })), "unless the host says it keeps nothing of it");
        BORROWED.clear();
        method = 1;
        for (Object given : new Object[] {mine, List.of(mine), new ArrayList<>(), new int[1], new Object()}) {
            check(of(() -> host.take(given)) == THREW, "an argument the JVM owns: " + given.getClass());
        }
        for (Object given : new Object[] {null, host, "text", List.of("text", host), 5}) {
            check(Integer.valueOf(1).equals(of(() -> host.take(given))), "an argument that is a value or the host's");
        }
        BORROWED.add("g/Thing#take(Ljava/lang/Object;)I");
        check(Integer.valueOf(1).equals(of(() -> host.take(mine))), "a call that keeps nothing of its argument");
        BORROWED.clear();
        method = Host.RUN;
        check(Integer.valueOf(1).equals(of(() -> host.take(mine))), "the real body gives nothing to the host");
        ANSWERS.put("g/Thing#owner:Ljava/lang/Object;", mine);
        check(of(() -> host.owner) == THREW, "an object the JVM owns as the answer");
        ANSWERS.put("g/Thing#owner:Ljava/lang/Object;", List.of(List.of(mine)));
        check(of(() -> host.owner) == THREW, "and inside a container");
        ANSWERS.put("g/Thing#owner:Ljava/lang/Object;", Host.KEEP);
        check(of(() -> host.owner) == THREW, "nothing to keep in an object no constructor ran for");
        ANSWERS.clear();

        check(Integer.valueOf(20).equals(of(() -> mine.health)), "a constructed object is its own");
        mine.health = 3;
        Guard.adopt(mine, 401);
        check(Guard.handle(mine) == 401, "the handle of an adopted object");
        check(of(() -> mine.health) == THREW, "after the hand-over its fields are asked for");
        ANSWERS.put("g/Living#health:I", Host.KEEP);
        check(Integer.valueOf(3).equals(of(() -> mine.health)), "the host leaves a field with the JVM");
        PUT.clear();
        mine.health = 4;
        check(Integer.valueOf(4).equals(PUT.get("g/Living#health:I")) && mine.health == 4, "and is told of a write");
        ANSWERS.put("g/Living#health:I", 9);
        check(Integer.valueOf(9).equals(of(() -> mine.health)), "or keeps it itself");
        method = 12;
        check(Integer.valueOf(12).equals(of(mine::age)), "its world methods are asked for");
        method = Host.RUN;
        var get = java.lang.invoke.MethodHandles.publicLookup().unreflect(Thing.class.getMethod("mod$extra"));
        check(Integer.valueOf(0).equals(of(() -> get.invoke(mine))), "a Mixin's field is its own: its constructor ran");
        Pet pet = new Pet(6, "tame");
        Guard.adopt(pet, 403);
        PUT.clear();
        check(Integer.valueOf(3).equals(of(() -> pet.fur)), "a field of the mod's own class stays the object's");
        check(of(() -> {
            pet.fur = 8;
            return pet.fur;
        }).equals(8) && PUT.isEmpty(), "and the host is not told of it");
        ANSWERS.put("g/Thing#owner:Ljava/lang/Object;", null);
        check("done".equals(of(() -> {
            host.owner = mine;
            return "done";
        })), "an adopted object can be given to the host");
        ANSWERS.put("g/Thing#owner:Ljava/lang/Object;", mine);
        check(of(() -> host.owner) == mine, "and comes back from it");
        try {
            Guard.adopt(mine, 402);
            check(false, "adopted twice");
        } catch (IllegalStateException e) {
            check(true, "adopted once");
        }
        ANSWERS.clear();
    }
}

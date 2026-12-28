package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.TreeMap;
import java.util.function.BiFunction;
import java.util.function.Consumer;

/** Inspect, but never run, these methods. {@code MAP} stands for the game's field. */
public final class PutReceiversProbe {
    static Map<Object, Object> MAP;
    static Map<Object, Object> other;
    static HashMap<Object, Object> hash;
    static Object kept;

    static Object made(long a, double b, Object c) { return c; }

    /** Every read here is only a put's receiver. */
    static class Proved {
        static void plain(Object k, Object v) { MAP.put(k, v); }
        static void constants() { MAP.put("k", null); }
        static void arguments(Object k) { MAP.put(made(1L, 2.0, k), new StringBuilder((String) kept)); }
        static void lambda(Object k) { MAP.put(k, (Runnable) () -> made(1L, 2.0, k)); }
        static void loop(List<Object> keys, Object v) { for (Object k : keys) MAP.put(k, v); }
        static void branches(Object k, boolean b) { if (b) MAP.put(k, k); else kept = k; MAP.put(k, "after"); }
        static void inTry(Object k, Object v) {
            try { MAP.put(k, v); } catch (RuntimeException e) { kept = e; } finally { kept = k; }
        }
        // The inner put's result is the outer one's argument, so only the outer read is proved.
        static void nested(Object k, Object v) { MAP.put(k, MAP.put(v, v)); }
    }

    /** No read here is. */
    static class Refused {
        static Object returned(Object k, Object v) { return MAP.put(k, v); }
        static void tested(Object k, Object v) { if (MAP.put(k, v) == null) kept = k; }
        static void result(Object k, Object v) { kept = MAP.put(k, v); }
        static void local(Object k, Object v) { var m = MAP; m.put(k, v); }
        static void both(Object k, Object v) { Map<Object, Object> m; (m = MAP).put(k, v); }
        static void field(Object k, Object v) { (other = MAP).put(k, v); }
        static void key(Object v) { other.put(MAP, v); }
        static void value(Object k) { other.put(k, MAP); }
        static void identity(Object v) { new IdentityHashMap<Object, Object>().put(MAP, v); }
        static void argument() { made(1L, 2.0, MAP); }
        static void get(Object k) { MAP.get(k); }
        static void absent(Object k, Object v) { MAP.putIfAbsent(k, v); }
        static void cast(Object k, Object v) { ((HashMap<Object, Object>) MAP).put(k, v); }
        static void through(Object k, Object v) { Objects.requireNonNull(MAP).put(k, v); }
        static boolean same() { return MAP == other; }
        static boolean type() { return MAP instanceof HashMap; }
        static void lock(Object k) { synchronized (MAP) { kept = k; } }
        static BiFunction<Object, Object, Object> reference() { return MAP::put; }
        static void chosen(boolean b, Object k, Object v) { (b ? MAP : other).put(k, v); }
        static void chosenArgument(boolean b, Object k, Object v) { MAP.put(b ? k : v, v); }
        static void replaced(Object k) { MAP.put(k, MAP = null); }
        static void otherField(Object k, Object v) { other.put(k, v); }
        static void otherType(Object k, Object v) { hash.put(k, v); }
    }

    private static final ClassDesc SELF = ClassDesc.of("fixture.Made");
    private static final ClassDesc MAP_TYPE = ConstantDescs.CD_Map;
    private static final MethodTypeDesc PUT = MethodTypeDesc.ofDescriptor(PutReceivers.PUT);

    private static CodeBuilder read(CodeBuilder code) {
        return code.getstatic(SELF, "MAP", MAP_TYPE);
    }

    private static CodeBuilder put(CodeBuilder code) {
        return code.invokeinterface(MAP_TYPE, "put", PUT);
    }

    /**
     * One method of (Object, Object) that javac would not write. These have no stack maps, so the
     * class file API shows jump targets only in the versions that do without.
     */
    private static ClassModel written(int version, Consumer<CodeBuilder> body) {
        return ClassFile.of().parse(ClassFile.of(ClassFile.StackMapsOption.DROP_STACK_MAPS).build(SELF,
                made -> made.withVersion(version, 0).withMethodBody("body", MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/Object;)V"),
                        ClassFile.ACC_STATIC, body)));
    }

    private static int count(Consumer<CodeBuilder> body) {
        return sites(written(ClassFile.JAVA_6_VERSION, body)).get("body");
    }

    private static Map<String, Integer> sites(ClassModel model) {
        var sites = new TreeMap<String, Integer>();
        for (var method : model.methods()) {
            String name = method.methodName().stringValue();
            if (name.startsWith("<") || name.startsWith("lambda$")) continue;
            sites.put(name, PutReceivers.reads(method, f -> f.name().equalsString("MAP"), put -> true).size());
        }
        return sites;
    }

    private static ClassModel model(String name) throws IOException {
        try (var stream = PutReceiversProbe.class.getResourceAsStream("PutReceiversProbe$" + name + ".class")) {
            return ClassFile.of().parse(stream.readAllBytes());
        }
    }

    private static void check(String what, int wanted, int found) {
        if (wanted != found) throw new AssertionError(what + ": " + found + ", not " + wanted);
    }

    public static void verify() throws IOException {
        var proved = sites(model("Proved"));
        check("proved methods", 8, proved.size());
        proved.forEach((name, found) -> check(name, name.equals("branches") ? 2 : 1, found));
        var refused = sites(model("Refused"));
        check("refused methods", 23, refused.size());
        refused.forEach((name, found) -> check(name, 0, found));
        // A put the loader changes.
        for (var method : model("Proved").methods()) {
            check("changed put", 0, PutReceivers.reads(method, f -> f.name().equalsString("MAP"), put -> false).size());
        }

        check("written here", 1, count(c -> put(read(c).aload(0).nop().aload(1)).pop().return_()));
        // The offset counts a switch before it: iconst_0, then 1 + 2 of padding + 12 + one entry.
        var far = written(ClassFile.JAVA_6_VERSION, c -> {
            var next = c.newLabel();
            c.iconst_0().tableswitch(0, 0, next, List.of()).labelBinding(next);
            put(read(c).aload(0).aload(1)).pop().return_();
        });
        var at = PutReceivers.reads(far.methods().getFirst(), f -> true, put -> true);
        if (!at.equals(java.util.Set.of(20))) throw new AssertionError("offset " + at);

        check("dup", 0, count(c -> put(read(c).dup().aload(0).aload(1)).pop().pop().return_()));
        check("dup2 of it and an argument", 0,
                count(c -> put(read(c).aload(0).dup2().pop().aload(1)).pop().pop2().return_()));
        check("dup_x1", 0, count(c -> read(c).aload(0).dup_x1().pop2().pop().return_()));
        check("swap", 0, count(c -> put(read(c).aload(0).swap().aload(1)).pop().return_()));
        check("the first argument", 0, count(c -> put(read(c.aload(0)).aload(1)).pop().return_()));
        check("the second argument", 0, count(c -> put(read(c.aload(0).aload(1))).pop().return_()));
        // Under these the value is the second argument of a put on another map.
        check("a swap under a put", 0, count(c -> put(read(c.getstatic(SELF, "other", MAP_TYPE)).aload(0).swap())
                .pop().return_()));
        check("a store under a put", 0, count(c -> put(read(c.getstatic(SELF, "other", MAP_TYPE).aload(0))
                .aconst_null().putstatic(SELF, "kept", ConstantDescs.CD_Object)).pop().return_()));
        check("not an interface call", 0, count(c -> read(c).aload(0).aload(1)
                .invokevirtual(MAP_TYPE, "put", PUT).pop().return_()));
        check("another type", 0, count(c -> read(c).aload(0).aload(1)
                .invokeinterface(MAP_TYPE, "put", PUT.changeReturnType(MAP_TYPE)).pop().return_()));
        check("another interface", 0, count(c -> read(c).aload(0).aload(1)
                .invokeinterface(ClassDesc.of("java.util.concurrent.ConcurrentMap"), "put", PUT).pop().return_()));
        check("a class", 0, count(c -> read(c).aload(0).aload(1)
                .invokevirtual(ClassDesc.of("java.util.HashMap"), "put", PUT).pop().return_()));
        check("thrown away", 0, count(c -> read(c).pop().return_()));
        check("no pop", 0, count(c -> put(read(c).aload(0).aload(1)).return_()));
        // A jump whose target the model does not show, anywhere in the method.
        Consumer<CodeBuilder> hidden = c -> {
            var over = c.newLabel();
            put(read(c).aload(0).aload(1)).pop().aload(0).ifnull(over).nop().labelBinding(over).return_();
        };
        check("a jump that is shown", 1, count(hidden));
        check("a jump that is not", 0, sites(written(ClassFile.JAVA_25_VERSION, hidden)).get("body"));
        // Another path brings another value here, or takes this one away.
        check("a jump into the arguments", 0, count(c -> {
            var join = c.newLabel();
            c.aload(1).aload(0).ifnull(join).pop();
            put(read(c).labelBinding(join).aload(0).aload(1)).pop().return_();
        }));
        check("a jump out", 0, count(c -> {
            var out = c.newLabel();
            put(read(c).aload(0).ifnull(out).aload(0).aload(1)).pop().return_().labelBinding(out).athrow();
        }));
        check("a jump to the pop", 0, count(c -> {
            var join = c.newLabel();
            c.aload(1).aload(0).ifnull(join).pop();
            put(read(c).aload(0).aload(1)).labelBinding(join).pop().return_();
        }));
        check("a handler in the arguments", 0, count(c -> {
            var from = c.newLabel();
            var to = c.newLabel();
            var handler = c.newLabel();
            c.exceptionCatchAll(from, to, handler).labelBinding(from).nop().labelBinding(to);
            put(read(c).labelBinding(handler).aload(0).aload(1)).pop().return_();
        }));
        // A switch into the arguments, by its default and by a case.
        check("a switch into the arguments", 0, count(c -> {
            var join = c.newLabel();
            var next = c.newLabel();
            c.aload(1).iconst_0().lookupswitch(join, List.of(java.lang.classfile.instruction.SwitchCase.of(1, next)));
            put(read(c.labelBinding(next).pop()).labelBinding(join).aload(0).aload(1)).pop().return_();
        }));
    }

    private PutReceiversProbe() {}
}

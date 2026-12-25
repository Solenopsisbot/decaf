package demo;

import java.util.ArrayList;
import java.util.List;

// #716: static initializers of omitted `lib.Init` classes. Each row runs in its
// own JVM (and on its own host), so every row is the first trigger it makes.
public class Probe {
    public static final List<String> global = new ArrayList<>();
    public static List<String> fresh;
    static int seen;

    static class Sub extends lib.Init.Base {
        static void poke() {}
    }

    static class PutSub extends lib.Init.PutBase {}
    static class RefSub extends lib.Init.RefBase {}
    static class NewImpl implements lib.Init.Defaulted {}
    static class PingImpl implements lib.Init.Defaulted {
        static void ping() {}
    }
    interface Mid extends lib.Init.Defaulted {}
    static class MidImpl implements Mid {}
    static class FieldImpl implements lib.Init.Fields {}
    static class LaterImpl implements lib.Init.Fields {}
    interface FieldsChild extends lib.Init.Fields {}
    static class HeldSub extends lib.Init.Holder {}
    static class PlainImpl implements lib.Init.Fields {}
    interface Local {
        default int local() { return 1; }
    }
    static class KnownImpl implements Local, Runnable, net.fabricmc.api.ModInitializer {
        public void run() {}
        public void onInitialize() {}
    }

    public static String getStatic() {
        global.add("a");
        int x = lib.Init.Get.X;
        return "" + global.size();
    }

    public static String putStatic() {
        global.add("a");
        lib.Init.Put.Y = 5;
        return "" + global.size();
    }

    public static String putThenGet() {
        lib.Init.Read.Y = 5;
        return "" + lib.Init.Read.Y;
    }

    // `new` initializes before the constructor's argument is evaluated.
    public static String newObject() {
        global.add("a");
        new lib.Init.Make(seen = global.size());
        return "" + seen;
    }

    public static String superClass() {
        global.add("a");
        Sub.poke();
        return "" + global.size();
    }

    public static String invokeStatic() {
        global.add("a");
        lib.Init.Call.touch();
        return "" + global.size();
    }

    // The second access does not initialize again: `fresh` stays exact.
    public static String secondGet() {
        int x = lib.Init.Once.X;
        fresh = new ArrayList<>();
        fresh.add("b");
        int y = lib.Init.Once.X;
        return "" + fresh.size();
    }

    // `P` is Parent's field: reading it through Child initializes Parent only,
    // so the later read of Child's own field still runs Child's initializer.
    public static String inheritedThenOwn() {
        int p = lib.Init.Child.P;
        fresh = new ArrayList<>();
        fresh.add("b");
        int c = lib.Init.Child.C;
        return "" + fresh.size();
    }

    public static String secondPut() {
        lib.Init.Twice.Y = 1;
        fresh = new ArrayList<>();
        fresh.add("b");
        lib.Init.Twice.Y = 2;
        return "" + fresh.size();
    }

    // javac inlines the constant: no access, no initialization.
    public static String constant() {
        global.add("a");
        int k = lib.Init.Constant.K;
        return "" + global.size();
    }

    public static String jdkStatic() {
        global.add("a");
        Object root = java.util.Locale.ROOT;
        return "" + global.size();
    }

    public static String libraryStatic() {
        global.add("a");
        Object empty = org.apache.commons.lang3.ArrayUtils.EMPTY_STRING_ARRAY;
        return "" + global.size();
    }

    public static String ctorRef() {
        global.add("a");
        java.util.function.Supplier<Object> make = lib.Init.Ref::new;
        make.get();
        return "" + global.size();
    }

    public static String ctorRefFunction() {
        global.add("a");
        java.util.function.Function<Integer, Object> make = lib.Init.RefArg::new;
        make.apply(1);
        return "" + global.size();
    }

    public static String ctorRefStream() {
        global.add("a");
        java.util.stream.Stream.of(1).map(lib.Init.RefMap::new).forEach(made -> {});
        return "" + global.size();
    }

    public static String subCtorRef() {
        global.add("a");
        java.util.function.Supplier<Object> make = RefSub::new;
        make.get();
        return "" + global.size();
    }

    public static String staticRef() {
        global.add("a");
        Runnable call = lib.Init.CallRef::touch;
        call.run();
        return "" + global.size();
    }

    // An interface with a default method is initialized with the class.
    public static String interfaceNew() {
        global.add("a");
        new NewImpl();
        return "" + global.size();
    }

    public static String interfaceStaticCall() {
        global.add("a");
        PingImpl.ping();
        return "" + global.size();
    }

    public static String interfaceThroughInterface() {
        global.add("a");
        new MidImpl();
        return "" + global.size();
    }

    // The field is the omitted interface's: reading it initializes that interface.
    public static String interfaceField() {
        global.add("a");
        Object o = FieldImpl.F;
        return "" + global.size();
    }

    public static String interfaceFieldLater() {
        new LaterImpl();
        fresh = new ArrayList<>();
        fresh.add("b");
        Object o = LaterImpl.F;
        return "" + fresh.size();
    }

    public static String interfaceFieldOfInterface() {
        fresh = new ArrayList<>();
        fresh.add("b");
        Object o = FieldsChild.F;
        return "" + fresh.size();
    }

    public static String superInterfaceField() {
        new HeldSub();
        fresh = new ArrayList<>();
        fresh.add("b");
        Object o = HeldSub.F;
        return "" + fresh.size();
    }

    // No default method, so Java does not initialize it; that is not known here.
    public static String interfaceWithoutDefault() {
        global.add("a");
        new PlainImpl();
        return "" + global.size();
    }

    public static String knownInterfaces() {
        global.add("a");
        new KnownImpl();
        return "" + global.size();
    }

    // The write goes to the omitted superclass's field.
    public static String inheritedPut() {
        PutSub.X = 5;
        return "" + PutSub.X;
    }

    public static String inheritedPutTaints() {
        global.add("a");
        PutSub.X = 5;
        return "" + global.size();
    }

    public static String loaderStatic() {
        global.add("a");
        Object event = net.fabricmc.api.Events.EVENT;
        return "" + global.size();
    }

    public static int mark;
    public static String log = "";

    static int note(String text) {
        log += text;
        return 0;
    }

    static class MarksImpl implements lib.Init.Marks {}
    static class FailsImpl implements lib.Init.Fails {}
    interface Sized extends lib.Init.Ordered {
        int SIZE = global.size();
        default int sized() { return 2; }
    }
    static class SizedImpl implements Sized {}
    interface First {
        int X = note("A");
        default void first() {}
    }
    interface Second extends First {
        int Y = note("B");
        default void second() {}
    }
    interface Between extends Second {}
    static class SecondImpl implements Between {}
    interface Lambda extends Second {
        int Z = note("C");
        int get();
    }
    interface Broken {
        int X = Integer.parseInt("x");
        default void broken() {}
    }
    interface BrokenLambda extends Broken {
        int get();
    }

    static class NullJar {
        static { note("J"); }
        NullJar(int size) {}
        static void take(int size) {}
    }
    static class NullSub extends lib.Init.NullBase {
        NullSub(int size) {}
    }

    static class JarParent {
        private static Object F = "private";
    }
    static class Hiding extends JarParent implements lib.Init.Hides {}
    static class Middle extends JarParent implements lib.Init.Hides {}
    static class Leaf extends Middle {}
    interface JarHides extends lib.Init.Hides {}
    static class Deep extends JarParent implements JarHides {}
    static class ForeignHiding extends demo.other.Base implements lib.Init.Hides {}
    static class PublicParent {
        public static Object G = "public";
        protected static Object H = "protected";
        static Object I = "package";
    }
    static class PublicChild extends PublicParent implements lib.Init.Hides {}

    static class AliasSub extends lib.Init.AliasBase {}

    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface Tag {
        lib.Init.Color value();
    }
    @Tag(lib.Init.Color.RED) static class Tagged {}

    static class FieldGet extends lib.Init.FieldBase {
        static int Z = note("Z");
    }
    static class FieldSet extends lib.Init.FieldBase {
        static int Z = note("Y");
    }
    interface Get { Object get(Object target) throws Exception; }
    interface Set { void set(Object target, Object value) throws Exception; }

    public static String interfaceScalar() {
        new MarksImpl();
        return "" + mark;
    }

    public static String interfaceThrows() {
        try {
            new FailsImpl();
            return "ok";
        } catch (ExceptionInInitializerError e) {
            return "error";
        }
    }

    public static String interfaceOrder() {
        global.add("a");
        new SizedImpl();
        return "" + Sized.SIZE;
    }

    public static String jarOrder() {
        new SecondImpl();
        return log;
    }

    public static String jarLambdaOrder() {
        Lambda make = () -> 1;
        return log;
    }

    public static String jarLambdaFails() {
        int captured = log.length();
        try {
            BrokenLambda make = () -> captured;
            return "ok";
        } catch (InternalError e) {
            return e.getMessage();
        }
    }

    public static String lambda() {
        global.add("a");
        lib.Init.Supplied make = () -> 1;
        return "" + global.size();
    }

    public static String methodRefLambda() {
        global.add("a");
        lib.Init.Supplied make = "ab"::length;
        return "" + global.size();
    }

    public static String proxy() {
        global.add("a");
        java.lang.reflect.Proxy.newProxyInstance(Probe.class.getClassLoader(),
                new Class<?>[] {lib.Init.Proxied.class}, (self, method, args) -> null);
        return "" + global.size();
    }

    public static String ctorRefNull() {
        global.add("a");
        java.util.function.Function<Integer, Object> make = lib.Init.NullRef::new;
        try {
            make.apply(null);
        } catch (NullPointerException ignored) {
        }
        return "" + global.size();
    }

    public static String subCtorRefNull() {
        global.add("a");
        java.util.function.Function<Integer, Object> make = NullSub::new;
        try {
            make.apply(null);
        } catch (NullPointerException ignored) {
        }
        return "" + global.size();
    }

    public static String jarCtorRefNull() {
        java.util.function.Function<Integer, Object> make = NullJar::new;
        try {
            make.apply(null);
        } catch (NullPointerException e) {
            log += "N";
        }
        return log;
    }

    public static String staticRefNull() {
        global.add("a");
        java.util.function.Consumer<Integer> take = lib.Init.NullCall::take;
        try {
            take.accept(null);
        } catch (NullPointerException ignored) {
        }
        return "" + global.size();
    }

    public static String hiddenField() {
        global.add("a");
        Object found = Hiding.F;
        return "" + global.size();
    }

    public static String hiddenThroughSuper() {
        global.add("a");
        Object found = Leaf.F;
        return "" + global.size();
    }

    public static String hiddenThroughInterface() {
        global.add("a");
        Object found = Deep.F;
        return "" + global.size();
    }

    public static String hiddenForeignPackage() {
        global.add("a");
        Object found = ForeignHiding.F;
        return "" + global.size();
    }

    // Inherited fields: no interface of these names could have compiled.
    public static String inheritedFields() {
        global.add("a");
        return "" + PublicChild.G + PublicChild.H + PublicChild.I + global.size();
    }

    public static String putAlias() {
        lib.Init.AliasBase.X = 5;
        AliasSub.X = 6;
        return "" + lib.Init.AliasBase.X;
    }

    public static String putAliasOmitted() {
        lib.Init.AliasBase.X = 5;
        lib.Init.AliasChild.X = 6;
        return "" + lib.Init.AliasBase.X;
    }

    public static String putMutated() {
        lib.Init.Mutated.Y = 5;
        lib.Init.Mutated.bump();
        return "" + lib.Init.Mutated.Y;
    }

    // A value stored in an omitted static stays within its code's reach.
    public static String putEscapes() {
        lib.Init.Keeper.kept = null;
        java.util.List<String> mine = new ArrayList<>();
        mine.add("a");
        lib.Init.Keeper.kept = mine;
        lib.Init.Keeper.empty();
        return "" + mine.size();
    }

    public static String annotationValue() {
        global.add("a");
        Object color = Tagged.class.getAnnotation(Tag.class).value();
        return "" + global.size();
    }

    public static String fieldRefGet() throws Exception {
        java.lang.reflect.Field field = FieldGet.class.getDeclaredField("Z");
        Get get = field::get;
        get.get(null);
        return log;
    }

    public static String fieldRefSet() throws Exception {
        java.lang.reflect.Field field = FieldSet.class.getDeclaredField("Z");
        Set set = field::set;
        set.set(null, 3);
        return log;
    }

    public static String accessorGet() {
        global.add("a");
        int x = lib.Init.AccGet.x;
        return "" + global.size();
    }

    public static String accessorSet() {
        global.add("a");
        lib.Init.AccSet.x = 3;
        return "" + global.size();
    }

    public static String invoker() {
        global.add("a");
        lib.Init.AccCall.poke();
        return "" + global.size();
    }

    public static String invokerTwice() {
        lib.Init.AccTwice.poke();
        fresh = new ArrayList<>();
        fresh.add("b");
        lib.Init.AccTwice.poke();
        return "" + fresh.size();
    }

    public static String invokerInstance() {
        lib.Init.AccInstance made = new lib.Init.AccInstance();
        fresh = new ArrayList<>();
        fresh.add("b");
        made.poke();
        return "" + fresh.size();
    }

    // Not oracle rows: the second run of `a_refused_static_access_records_no_initializer`.
    static String freshThenGet() {
        fresh = new ArrayList<>();
        fresh.add("b");
        int x = lib.Init.Get.X;
        return "" + fresh.size();
    }

    static String freshThenPut() {
        fresh = new ArrayList<>();
        fresh.add("b");
        lib.Init.Put.Y = 5;
        return "" + fresh.size();
    }

    // #760: a lambda's failed initialization keeps its cause.
    interface FailsLazily {
        Object Z = fail();
        int get();
        default void d() {}
    }
    static Object fail() { throw new IllegalStateException("boomF"); }
    static final AssertionError ASSERTED = new AssertionError("errH");
    static Object asserts() { throw ASSERTED; }
    interface FailsWithError {
        Object Z = asserts();
        int get();
        default void d() {}
    }
    static class Worded extends Error {
        @Override
        public String toString() { log += "T"; return "worded"; }
    }
    static final Worded WORDED = new Worded();
    static Object words() { throw WORDED; }
    interface FailsWithWords {
        Object Z = words();
        int get();
        default void d() {}
    }
    static class Unready {
        static int X = Integer.parseInt("x");
    }

    public static String lambdaCause() {
        try {
            FailsLazily make = () -> 1;
            return "made";
        } catch (InternalError e) {
            Throwable cause = e.getCause();
            return (cause instanceof ExceptionInInitializerError) + " " + cause.getClass().getName()
                    + " " + cause.getMessage() + " " + (cause == e.getCause()) + " " + e.getMessage();
        }
    }

    public static String lambdaRootCause() {
        try {
            FailsLazily make = () -> 1;
            return "made";
        } catch (Throwable thrown) {
            Throwable root = thrown;
            while (root.getCause() != null) root = root.getCause();
            return root.getClass().getName() + " " + root.getMessage();
        }
    }

    public static String methodRefCause() {
        try {
            FailsLazily make = "ab"::length;
            return "made";
        } catch (InternalError e) {
            return e.getCause().getClass().getName();
        }
    }

    public static String lambdaErrorCause() {
        try {
            FailsWithError make = () -> 1;
            return "made";
        } catch (InternalError e) {
            return (e.getCause() == ASSERTED) + " " + e.getMessage() + " " + e;
        }
    }

    public static String lambdaWordedCause() {
        try {
            FailsWithWords make = () -> 1;
            return "made";
        } catch (InternalError e) {
            return (e.getCause() == WORDED) + " " + e.getMessage() + " " + log;
        }
    }

    public static String lambdaAgain() {
        String seen = "";
        for (int i = 0; i < 2; i++) {
            try {
                FailsLazily make = () -> 1;
                return "made";
            } catch (InternalError e) {
                seen += e.getCause().getClass().getName() + " " + e.getMessage() + ";";
            }
        }
        return seen;
    }

    public static String lambdaAgainCause() {
        for (int i = 0; ; i++) {
            try {
                FailsLazily make = () -> 1;
                return "made";
            } catch (InternalError e) {
                if (i == 1) return "" + (e.getCause().getCause() != null);
            }
        }
    }

    public static String erroneousCause() {
        for (int i = 0; ; i++) {
            try {
                return "" + Unready.X;
            } catch (ExceptionInInitializerError e) {
                if (i != 0) return "again";
            } catch (NoClassDefFoundError e) {
                return "" + (e.getCause() != null);
            }
        }
    }

    // #760: the first reflective read of an element's annotations initializes
    // every enum they name, whichever annotation is asked for.
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface Leveled {
        lib.Init.Level value();
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface Defaulted {
        lib.Init.Fallback value() default lib.Init.Fallback.A;
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface Absent {}
    @Leveled(lib.Init.Level.A) static class LeveledHolder {}
    @Defaulted static class DefaultedHolder {}

    enum First1 { A; static { note("1"); } }
    enum First2 { A; static { note("2"); } }
    enum First3 { A; static { note("3"); } }
    enum First4 { A; static { note("4"); } }
    enum First5 { A; static { note("5"); } }
    static class Named { static { note("N"); } }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface Inner {
        First3 value();
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface Mixed {
        First1 fallback() default First1.A;
        First2 written();
        Inner[] nested() default {};
        Class<?> type() default Named.class;
        First4[] array() default {};
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface Later {
        First5 value();
    }
    @Mixed(written = First2.A, nested = {@Inner(First3.A)}, array = {First4.A})
    @Later(First5.A)
    static class MixedHolder {}

    enum Own { A; static { note("o"); } }
    enum Above { A; static { note("a"); } }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface OwnTag {
        Own value();
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface AboveTag {
        Above value();
    }
    @AboveTag(Above.A) static class TaggedParent {}
    @OwnTag(Own.A) static class TaggedChild extends TaggedParent {}

    enum OnField { A; static { note("f"); } }
    enum OnOther { A; static { note("g"); } }
    enum OnMethod { A; static { note("m"); } }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface FieldTag {
        OnField value();
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface OtherTag {
        OnOther value();
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface MethodTag {
        OnMethod value();
    }
    static class Members {
        @FieldTag(OnField.A) int f;
        @OtherTag(OnOther.A) int g;
        @MethodTag(OnMethod.A) void m() {}
    }

    enum Broke { A; static { if (note("b") == 0) throw new IllegalStateException("broke"); } }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface Breaks {
        Broke value() default Broke.A;
    }
    @Breaks static class BreaksHolder {}

    public static String annotationEager() {
        global.add("a");
        LeveledHolder.class.getAnnotation(Leveled.class);
        return "" + global.size();
    }

    public static String annotationEagerAbsent() {
        global.add("a");
        boolean present = LeveledHolder.class.isAnnotationPresent(Absent.class);
        return present + " " + global.size();
    }

    public static String annotationEagerDefault() {
        global.add("a");
        DefaultedHolder.class.getDeclaredAnnotations();
        return "" + global.size();
    }

    public static String annotationEagerOrder() {
        String before = log;
        Object later = MixedHolder.class.getAnnotation(Later.class);
        return before + "|" + log;
    }

    public static String annotationEagerSuper() {
        TaggedChild.class.getDeclaredAnnotation(Absent.class);
        return log;
    }

    public static String annotationEagerInherited() {
        TaggedChild.class.getAnnotations();
        return log;
    }

    public static String annotationEagerByType() {
        TaggedChild.class.getAnnotationsByType(Absent.class);
        return log;
    }

    public static String annotationEagerField() throws Exception {
        java.lang.reflect.Field field = Members.class.getDeclaredField("f");
        String before = log;
        field.getAnnotation(Absent.class);
        return before + "|" + log;
    }

    public static String annotationEagerMethod() throws Exception {
        java.lang.reflect.Method method = Members.class.getDeclaredMethod("m");
        String before = log;
        method.isAnnotationPresent(Absent.class);
        return before + "|" + log;
    }

    public static String annotationEagerThrows() {
        String seen = "";
        for (int i = 0; i < 2; i++) {
            try {
                BreaksHolder.class.getAnnotation(Breaks.class);
                return "read";
            } catch (Error e) {
                seen += e.getClass().getName() + " ";
            }
        }
        return seen + log;
    }

    public static String annotationNotRead() {
        MixedHolder.class.getSimpleName();
        return "<" + log + ">";
    }

    // #760: HotSpot's order between two defaults of one annotation interface
    // is not fixed by the class file.
    enum OrdLeft { A; static { note("l"); } }
    enum OrdRight { A; static { note("r"); } }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface OrdPair {
        OrdLeft x() default OrdLeft.A;
        OrdRight y() default OrdRight.A;
    }
    @OrdPair static class OrdPairHolder {}

    enum OrdDeep { A; static { note("d"); } }
    enum OrdListed { A; static { note("s"); } }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface OrdCarrier {
        OrdDeep value() default OrdDeep.A;
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface OrdNesting {
        OrdCarrier x() default @OrdCarrier;
        OrdListed[] y() default {OrdListed.A};
    }
    @OrdNesting static class OrdNestingHolder {}

    interface OrdNoisy1 { int N = note("i"); default void a() {} }
    interface OrdNoisy2 { int N = note("j"); default void b() {} }
    enum OrdThrough1 implements OrdNoisy1 { A }
    enum OrdThrough2 implements OrdNoisy2 { A }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface OrdInherited2 {
        OrdThrough1 x() default OrdThrough1.A;
        OrdThrough2 y() default OrdThrough2.A;
    }
    @OrdInherited2 static class OrdInheritedHolder {}

    // Initializers that only build their own constants: no order shows.
    enum OrdPlain1 {
        FIRST("a", 1L, new String[] {"q"}),
        SECOND("b", 2L, new String[0]) {
            int extra() { return 1; }
        };
        final String id;
        final String lower;
        final long weight;
        final String[] tags;
        OrdPlain1(String id, long weight, String[] tags) {
            this.id = "p:" + id;
            this.lower = name().toLowerCase(java.util.Locale.ROOT);
            this.weight = weight * 10 + ordinal();
            this.tags = tags;
        }
    }
    enum OrdPlain2 {
        ON(Boolean.TRUE, String.class, java.util.concurrent.TimeUnit.SECONDS),
        OFF(false, null, null);
        final Boolean flag;
        final Class<?> type;
        final java.util.concurrent.TimeUnit unit;
        OrdPlain2(Boolean flag, Class<?> type, java.util.concurrent.TimeUnit unit) {
            this.flag = flag;
            this.type = type;
            this.unit = unit;
        }
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface OrdPlain {
        OrdPlain1 x() default OrdPlain1.SECOND;
        OrdPlain2 y() default OrdPlain2.ON;
    }
    @OrdPlain static class OrdPlainHolder {}

    enum OrdLoud { A; static { note("u"); } }
    enum OrdQuiet { A, B }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface OrdOneLoud {
        OrdQuiet x() default OrdQuiet.B;
        OrdLoud y() default OrdLoud.A;
    }
    @OrdOneLoud static class OrdOneLoudHolder {}

    enum OrdBefore { A; static { note("v"); } }
    enum OrdAfter { A; static { note("w"); } }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @interface OrdSettled {
        OrdBefore x() default OrdBefore.A;
        OrdAfter y() default OrdAfter.A;
    }
    @OrdSettled static class OrdSettledHolder {}

    public static String annotationOrderPair() {
        OrdPairHolder.class.getAnnotations();
        return log;
    }

    public static String annotationOrderNested() {
        OrdNestingHolder.class.getAnnotations();
        return log;
    }

    public static String annotationOrderInterfaces() {
        OrdInheritedHolder.class.getAnnotations();
        return log;
    }

    public static String annotationOrderInert() {
        OrdPlain plain = OrdPlainHolder.class.getAnnotation(OrdPlain.class);
        OrdPlain1 x = plain.x();
        return x.id + x.lower + x.weight + plain.y().flag + plain.y().unit;
    }

    public static String annotationOrderOneLoud() {
        OrdOneLoudHolder.class.getAnnotations();
        return log;
    }

    public static String annotationOrderSettled() {
        Object first = OrdAfter.A;
        OrdSettledHolder.class.getAnnotations();
        return log;
    }

    // #760: a second proxy over the same interfaces fails on the proxy class
    // Java made the first time, `$ProxyN`, whose number cannot be known.
    static Object broken() { throw new IllegalStateException("broken"); }
    interface Broken1 { Object X = broken(); default void d() {} }
    interface Broken2 { Object X = broken(); default void d() {} }
    interface Broken3 { Object X = broken(); default void d() {} }
    interface Broken4 { Object X = broken(); default void d() {} }
    interface Broken5 { Object X = broken(); default void d() {} }
    interface Broken6 { Object X = broken(); default void d() {} }
    interface OrdSound {}

    static Error proxyFailure(Class<?>... interfaces) {
        try {
            java.lang.reflect.Proxy.newProxyInstance(Probe.class.getClassLoader(), interfaces, (proxy, method, args) -> null);
            return null;
        } catch (Error e) {
            return e;
        }
    }

    public static String proxyAgain() {
        String seen = proxyFailure(Broken1.class).getClass().getName();
        seen += " " + proxyFailure(Broken1.class).getClass().getName();
        seen += " " + proxyFailure(OrdSound.class, Broken1.class).getMessage();
        return seen + " " + proxyFailure(Broken1.class, OrdSound.class).getMessage();
    }

    public static String proxyAgainMessage() {
        proxyFailure(Broken2.class);
        return "" + proxyFailure(Broken2.class).getMessage();
    }

    public static String proxyAgainText() {
        proxyFailure(Broken3.class);
        return "" + proxyFailure(Broken3.class).toString();
    }

    public static String proxyAgainWrapped() {
        proxyFailure(Broken4.class);
        return "" + new RuntimeException(proxyFailure(Broken4.class)).getMessage();
    }

    public static String proxyAgainConcat() {
        proxyFailure(Broken5.class);
        return "" + proxyFailure(Broken5.class);
    }

    public static String proxyAgainValueOf() {
        proxyFailure(Broken6.class);
        return "" + String.valueOf((Object) proxyFailure(Broken6.class));
    }
}

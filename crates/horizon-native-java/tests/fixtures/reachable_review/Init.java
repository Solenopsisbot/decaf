package lib;

// Omitted from the fixture jar (#716): every initializer clears a collection
// the program holds in a static.
public class Init {
    static void clear() { demo.Probe.global.clear(); }

    public static class Get { public static int X; static { clear(); } }
    public static class Put { public static int Y; static { clear(); } }
    public static class Read { public static int Y; static { clear(); } }
    public static class Make { static { clear(); } public Make(int size) {} }
    public static class Base { static { clear(); } }
    public static class Call { static { clear(); } public static void touch() {} }
    public static class Once { public static int X; static { clear(); } }
    public static class Twice { public static int Y; static { clear(); } }
    public static class Parent { public static int P; static { clear(); } }
    public static class Child extends Parent { public static int C; static { demo.Probe.fresh.clear(); } }
    public static class Constant { public static final int K = 3; static { clear(); } }

    public static class PutBase { public static int X; static { clear(); } }

    // Constructor and method references initialize when the reference is invoked.
    public static class Ref { static { clear(); } }
    public static class RefArg { static { clear(); } public RefArg(int size) {} }
    public static class RefMap { static { clear(); } public RefMap(Integer size) {} }
    public static class RefBase { static { clear(); } }
    public static class CallRef { static { clear(); } public static void touch() {} }

    // Interface initializers: these also clear `fresh`, once the program made one.
    static Object cleared() {
        clear();
        if (demo.Probe.fresh != null) demo.Probe.fresh.clear();
        return "";
    }
    public interface Defaulted { Object F = cleared(); default int d() { return 1; } }
    public interface Fields { Object F = cleared(); }
    public interface Held { Object F = cleared(); }
    public static class Holder implements Held {}

    // Superinterfaces: Java runs their initializers, superinterfaces first, also
    // for the class of a lambda or a proxy.
    static Object marked() { demo.Probe.mark = 42; return ""; }
    static Object failed() { throw new IllegalStateException("omitted"); }
    public interface Marks { Object F = marked(); default int d() { return 1; } }
    public interface Fails { Object F = failed(); default int d() { return 1; } }
    public interface Ordered { Object F = cleared(); default int d() { return 1; } }
    public interface Supplied { Object F = cleared(); int get(); default int d() { return 1; } }
    public interface Proxied { Object F = cleared(); void run(); default int d() { return 1; } }

    // A reference initializes before its argument is unboxed; a static one does not.
    public static class NullRef { static { clear(); } public NullRef(int size) {} }
    public static class NullBase { static { clear(); } }
    public static class NullCall { static { clear(); } public static void take(int size) {} }

    // `F` hides a jar superclass's private field of the same name.
    public interface Hides { Object F = cleared(); }

    public static class AliasBase { public static int X; static { clear(); } }
    public static class AliasChild extends AliasBase {}
    public static class Mutated { public static int Y; static { clear(); } public static void bump() { Y = 99; } }
    public static class Keeper {
        public static java.util.List<String> kept;
        static { clear(); }
        public static void empty() { kept.clear(); }
    }

    public enum Color { RED; static { clear(); } }
    public static class FieldBase { static { clear(); } }
    public enum Level { A; static { clear(); } }
    public enum Fallback { A; static { clear(); } }

    // Targets of generated accessors and invokers.
    public static class AccGet { public static int x; static { clear(); } }
    public static class AccSet { public static int x; static { clear(); } }
    public static class AccCall { static { clear(); } public static void poke() {} }
    public static class AccTwice {
        static { clear(); }
        public static void poke() { if (demo.Probe.fresh != null) demo.Probe.fresh.clear(); }
    }
    public static class AccInstance {
        static { clear(); }
        public void poke() { if (demo.Probe.fresh != null) demo.Probe.fresh.clear(); }
    }
}

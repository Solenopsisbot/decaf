package demo;

import unknown.Source;

class Parent {
    static long counter = 0x1_0000_0003L;
    String label;

    String describe() {
        return "parent:" + label;
    }
}

public class Probe extends Parent {
    Probe(String label) {
        this.label = label;
    }

    @Override String describe() {
        return "child:" + label;
    }

    static String inspect(Parent value) {
        return value.describe() + "/" + counter;
    }

    // `unknown.Source` is oracle-only: Decaf counts `Source.value()` and holds
    // its placeholder. The array is Decaf's own, so its length is known.
    static Object[] stash() {
        return new Object[] {Source.value()};
    }

    static Object fetch() {
        return Source.value();
    }

    public static void main(String[] args) {
        Probe p = new Probe("before");
        System.out.println(Probe.counter);
        System.out.println(p.label);
        p.label = "after";
        Probe.counter = -0x1_0000_0007L;
        System.out.println(inspect(p));
        System.out.println(stash().length);
    }
}

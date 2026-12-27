package demo;

import java.util.*;

/**
 * #687 review 3: a jar object or enum whose field holds a tainted map, used
 * through an inherited java.lang.Object / java.lang.Enum member that reads only
 * identity, name or ordinal. Those answers must stay exact (the only counted
 * calls are the taint setup). Members a jar class overrides to read the map
 * must still count.
 *
 * No hashCode rows: Object.hashCode and Enum.hashCode are identity hashes,
 * which differ from JVM to JVM, so Decaf counts them whether or not anything
 * is tainted. That has nothing to do with this exemption.
 */
public final class Round6Probe {
    static int counted() {
        return Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0;
    }

    static Map<String, Integer> tainted() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        m.compute("a", (k, v) -> counted());
        return m;
    }

    static final class Holder {
        final Map<String, Integer> map = tainted();

        String superEqualsSelf() {
            return super.equals(this) ? "T" : "F";
        }
    }

    static final class HashReads {
        final Map<String, Integer> map = tainted();

        @Override
        public int hashCode() {
            return map.hashCode();
        }
    }

    enum E {
        A, B;

        final Map<String, Integer> map = tainted();
    }

    enum Reads {
        X;

        final Map<String, Integer> map = tainted();

        @Override
        public String toString() {
            return "" + map;
        }
    }

    // Exact: identity / name / ordinal only.
    public static String objectSuperEqualsSelf() {
        return new Holder().superEqualsSelf();
    }

    public static String objectEqualsOther() {
        Holder h = new Holder();
        return String.valueOf(h.equals(new Holder()));
    }


    public static String enumToString() {
        return E.A.toString();
    }

    public static String enumName() {
        return E.B.name();
    }

    public static String enumOrdinal() {
        return String.valueOf(E.B.ordinal());
    }

    public static String enumEquals() {
        return E.A.equals(E.A) + "," + E.A.equals(E.B);
    }

    public static String enumCompareTo() {
        return String.valueOf(E.A.compareTo(E.B));
    }


    // Guards: a jar override reads the tainted map, so the read must count.
    public static String overriddenHashCodeReadsMap() {
        return String.valueOf(new HashReads().hashCode());
    }

    public static String enumOverriddenToStringReadsMap() {
        return Reads.X.toString();
    }

    public static void main(String[] args) throws Exception {
        String[] methods = {
            "objectSuperEqualsSelf",
            "objectEqualsOther",
            "enumToString",
            "enumName",
            "enumOrdinal",
            "enumEquals",
            "enumCompareTo",
            "overriddenHashCodeReadsMap",
            "enumOverriddenToStringReadsMap",
        };
        for (String m : methods) {
            System.out.println(m + "=" + Round6Probe.class.getMethod(m).invoke(null));
        }
    }
}

package demo;

import java.util.*;

public final class Round5Probe {
    record Holder(Object x) {}

    record Outer(List<Holder> items) {}

    static final class Plain {
        final Map<String, Integer> map;

        Plain(Map<String, Integer> map) {
            this.map = map;
        }

        @Override
        public String toString() {
            return "" + this.map;
        }
    }

    static final class PlainConcat {
        final Map<String, Integer> map;

        PlainConcat(Map<String, Integer> map) {
            this.map = map;
        }

        @Override
        public String toString() {
            return "m=" + this.map;
        }
    }

    static int counted() {
        return Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0;
    }

    static Map<String, Integer> tainted() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        m.compute("a", (k, v) -> counted());
        return m;
    }

    static Map<String, Integer> untainted() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        return m;
    }

    // ==================== 1. Untainted records (exact vs JDK 25) ====================

    public static String recordUntaintedToString() {
        return new Holder(new HashMap<>(Map.of("a", 1))).toString();
    }

    public static String recordUntaintedHashCode() {
        return "" + new Holder(untainted()).hashCode();
    }

    public static String recordUntaintedEqualsList() {
        return "" + new Holder(List.of("a", "b")).equals(new Holder(new ArrayList<>(List.of("a", "b"))));
    }

    public static String recordUntaintedNestedToString() {
        return new Outer(List.of(new Holder(untainted()))).toString();
    }

    public static String recordUntaintedNestedHashCode() {
        return "" + new Outer(List.of(new Holder(untainted()))).hashCode();
    }

    public static String recordUntaintedNestedEqualsList() {
        return ""
                + new Outer(List.of(new Holder(List.of("a"))))
                        .equals(new Outer(List.of(new Holder(new ArrayList<>(List.of("a"))))));
    }

    // ==================== 2. Tainted records (direct & nested) ====================

    public static String recordTaintedToString() {
        return new Holder(tainted()).toString();
    }

    public static String recordTaintedMutatedAfterInit() {
        Map<String, Integer> m = untainted();
        Holder h = new Holder(m);
        m.compute("a", (k, v) -> counted());
        return h.toString();
    }

    public static String recordTaintedHashCode() {
        return "" + new Holder(tainted()).hashCode();
    }

    public static String recordTaintedEquals() {
        return "" + new Holder(tainted()).equals(new Holder(Map.of("a", 99)));
    }

    public static String recordTaintedEqualsReverse() {
        return "" + new Holder(Map.of("a", 99)).equals(new Holder(tainted()));
    }

    public static String recordNestedListRecordToString() {
        return new Outer(List.of(new Holder(tainted()))).toString();
    }

    public static String recordNestedListRecordHashCode() {
        return "" + new Outer(List.of(new Holder(tainted()))).hashCode();
    }

    public static String recordNestedListRecordEquals() {
        Outer o1 = new Outer(List.of(new Holder(tainted())));
        Outer o2 = new Outer(List.of(new Holder(Map.of("a", 99))));
        return "" + o1.equals(o2);
    }

    public static String recordInArrayListToString() {
        List<Object> l = new ArrayList<>();
        l.add(new Holder(tainted()));
        return l.toString();
    }

    // ==================== 3. Plain jar class with overridden toString ====================

    public static String plainToStringUntainted() {
        return new Plain(untainted()).toString();
    }

    public static String plainConcatToStringUntainted() {
        return new PlainConcat(untainted()).toString();
    }

    public static String plainToStringTainted() {
        return new Plain(tainted()).toString();
    }

    public static String plainConcatToStringTainted() {
        return new PlainConcat(tainted()).toString();
    }

    // ==================== 4. Host helpers reading jar object fields ====================

    public static String objectsHashRecordTainted() {
        return "" + Objects.hash(new Holder(tainted()));
    }

    public static String arraysHashCodeRecordTainted() {
        return "" + Arrays.hashCode(new Object[] {new Holder(tainted())});
    }

    public static String arraysDeepToStringRecordTainted() {
        return Arrays.deepToString(new Object[] {new Holder(tainted())});
    }

    public static String stringValueOfRecordTainted() {
        return String.valueOf(new Holder(tainted()));
    }

    public static String concatRecordTainted() {
        return "v=" + new Holder(tainted());
    }

    public static String formatRecordTainted() {
        return String.format("%s", new Holder(tainted()));
    }

    public static String optionalRecordToStringTainted() {
        return Optional.of(new Holder(tainted())).toString();
    }

    public static String hashSetAddRecordTainted() {
        Set<Object> s = new HashSet<>();
        s.add(new Holder(Map.of("a", 99)));
        return "" + s.add(new Holder(tainted()));
    }

    public static void main(String[] args) throws Exception {
        String[] methods = {
            "recordUntaintedToString",
            "recordUntaintedHashCode",
            "recordUntaintedEqualsList",
            "recordUntaintedNestedToString",
            "recordUntaintedNestedHashCode",
            "recordUntaintedNestedEqualsList",
            "recordTaintedToString",
            "recordTaintedMutatedAfterInit",
            "recordTaintedHashCode",
            "recordTaintedEquals",
            "recordTaintedEqualsReverse",
            "recordNestedListRecordToString",
            "recordNestedListRecordHashCode",
            "recordNestedListRecordEquals",
            "recordInArrayListToString",
            "plainToStringUntainted",
            "plainConcatToStringUntainted",
            "plainToStringTainted",
            "plainConcatToStringTainted",
            "objectsHashRecordTainted",
            "arraysHashCodeRecordTainted",
            "arraysDeepToStringRecordTainted",
            "stringValueOfRecordTainted",
            "concatRecordTainted",
            "formatRecordTainted",
            "optionalRecordToStringTainted",
            "hashSetAddRecordTainted",
        };
        for (String name : methods) {
            System.out.println(name + "=" + Round5Probe.class.getMethod(name).invoke(null));
        }
    }
}

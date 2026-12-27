package demo;

import java.util.*;
import java.util.concurrent.CopyOnWriteArrayList;

public final class Probe {
    static final class Mutating {
        final List<Object> target;
        final int code;
        Mutating(List<Object> target, int code) { this.target = target; this.code = code; }
        @Override public int hashCode() { target.add(99); return code; }
    }

    static String hash(String name, List<?> list) {
        try { return name + "=OK:" + list.hashCode(); }
        catch (Throwable e) { return name + "=" + e.getClass().getName(); }
    }

    static List<Object> plain(String kind) {
        List<Object> values = new ArrayList<>(Arrays.asList("a", 2, null));
        return switch (kind) {
            case "array" -> new ArrayList<>(values);
            case "linked" -> new LinkedList<>(values);
            case "vector" -> new Vector<>(values);
            case "cow" -> new CopyOnWriteArrayList<>(values);
            case "sync" -> Collections.synchronizedList(new ArrayList<>(values));
            case "unmod" -> Collections.unmodifiableList(new ArrayList<>(values));
            case "of" -> List.of("a", 2, 3);
            case "arrays" -> Arrays.asList("a", 2, null);
            case "copies" -> Collections.nCopies(3, "a");
            default -> throw new AssertionError(kind);
        };
    }

    static List<Object> mutating(String kind, boolean last, boolean sub) {
        List<Object> root = switch (kind) {
            case "array", "sync", "unmod" -> new ArrayList<>();
            case "linked" -> new LinkedList<>();
            case "vector" -> new Vector<>();
            case "cow" -> new CopyOnWriteArrayList<>();
            default -> throw new AssertionError(kind);
        };
        Mutating mutating = new Mutating(root, last ? 22 : 11);
        root.add(last ? Integer.valueOf(1) : mutating);
        root.add(last ? mutating : Integer.valueOf(2));
        List<Object> list = switch (kind) {
            case "sync" -> Collections.synchronizedList(root);
            case "unmod" -> Collections.unmodifiableList(root);
            default -> root;
        };
        return sub ? list.subList(0, 2) : list;
    }

    public static String plainArray() { return hash("array", plain("array")); }
    public static String plainLinked() { return hash("linked", plain("linked")); }
    public static String plainVector() { return hash("vector", plain("vector")); }
    public static String plainCow() { return hash("cow", plain("cow")); }
    public static String plainSync() { return hash("sync", plain("sync")); }
    public static String plainUnmod() { return hash("unmod", plain("unmod")); }
    public static String plainOf() { return hash("of", plain("of")); }
    public static String plainArrays() { return hash("arrays", plain("arrays")); }
    public static String plainCopies() { return hash("copies", plain("copies")); }

    public static String firstArray() { return hash("firstArray", mutating("array", false, false)); }
    public static String lastArray() { return hash("lastArray", mutating("array", true, false)); }
    public static String firstLinked() { return hash("firstLinked", mutating("linked", false, false)); }
    public static String lastLinked() { return hash("lastLinked", mutating("linked", true, false)); }
    public static String firstVector() { return hash("firstVector", mutating("vector", false, false)); }
    public static String lastVector() { return hash("lastVector", mutating("vector", true, false)); }
    public static String firstCow() { return hash("firstCow", mutating("cow", false, false)); }
    public static String lastCow() { return hash("lastCow", mutating("cow", true, false)); }
    public static String firstSync() { return hash("firstSync", mutating("sync", false, false)); }
    public static String lastSync() { return hash("lastSync", mutating("sync", true, false)); }
    public static String firstUnmod() { return hash("firstUnmod", mutating("unmod", false, false)); }
    public static String lastUnmod() { return hash("lastUnmod", mutating("unmod", true, false)); }

    public static String subArray() { return hash("subArray", mutating("array", false, true)); }
    public static String subLinked() { return hash("subLinked", mutating("linked", false, true)); }
    public static String subVector() { return hash("subVector", mutating("vector", false, true)); }
    public static String subCow() { return hash("subCow", mutating("cow", false, true)); }
    public static String subSync() { return hash("subSync", mutating("sync", false, true)); }
    public static String subUnmod() { return hash("subUnmod", mutating("unmod", false, true)); }

    public static String immutableSub() {
        List<Object> root = new ArrayList<>(List.of("a", 2, 3));
        return hash("immutableSub", List.of("a", 2, 3).subList(0, 2));
    }

    public static String arraysSub() {
        List<Object> root = Arrays.asList("a", 2, 3);
        return hash("arraysSub", root.subList(0, 2));
    }

    public static String[] all() {
        return new String[] {
            "plainArray", "plainLinked", "plainVector", "plainCow", "plainSync", "plainUnmod", "plainOf", "plainArrays", "plainCopies",
            "firstArray", "lastArray", "firstLinked", "lastLinked", "firstVector", "lastVector", "firstCow", "lastCow", "firstSync", "lastSync", "firstUnmod", "lastUnmod",
            "subArray", "subLinked", "subVector", "subCow", "subSync", "subUnmod", "immutableSub", "arraysSub"
        };
    }

    public static void main(String[] args) throws Exception {
        for (String name : all()) System.out.println(name + "=" + Probe.class.getMethod(name).invoke(null));
    }
}

package demo;
import java.util.*;
import unknown.Source;
public final class Probe {
    static Object[] saved;
    public static String prepare() { saved = new String[1]; System.arraycopy(new Object[]{Source.string()}, 0, saved, 0, 1); return "prepared"; }
    public static String prepareWide() { saved = new Object[1]; System.arraycopy(new Object[]{Source.string()}, 0, saved, 0, 1); return "prepared"; }
    public static String copyOf() { saved = Arrays.copyOf(new Object[]{Source.string()}, 1); return "prepared"; }
    public static String copyRange() { saved = Arrays.copyOfRange(new Object[]{Source.string()}, 0, 1); return "prepared"; }
    public static String copyTyped() { saved = Arrays.copyOf(new Object[]{Source.string()}, 1, String[].class); return "prepared"; }
    public static String rangeTyped() { saved = Arrays.copyOfRange(new Object[]{Source.string()}, 0, 1, String[].class); return "prepared"; }
    public static String toArray() { saved = new ArrayList<>(Arrays.asList(new Object[]{Source.string()})).toArray(); return "prepared"; }
    public static String toArrayWide() { saved = new Object[1]; new ArrayList<>(Arrays.asList(new Object[]{Source.string()})).toArray(saved); return "prepared"; }
    public static String toArrayTyped() { saved = new String[1]; new ArrayList<>(Arrays.asList(new Object[]{Source.string()})).toArray(saved); return "prepared"; }
    public static String copyList() { saved = List.copyOf(Arrays.asList(new Object[]{Source.string()})).toArray(); return "prepared"; }
    public static String read() { return String.valueOf(saved[0]); }
    public static String readPredicate() { return Boolean.toString(saved[0] == null); }
    static Object[] shared;
    static List<Object> leaf, parent;
    public static String prepareClean() { Source.string(); shared = new Object[]{"old"}; leaf = Arrays.asList(shared); parent = List.of(leaf); return "prepared"; }
    public static String cleanLookup() { return Boolean.toString(leaf.contains(null)); }
    public static String nestedLookup() { return Boolean.toString(parent.equals(List.of(Arrays.asList("old")))); }
    public static String mutate() { shared[0] = Source.string(); return "mutated"; }
    public static void main(String[] args) throws Exception {
        if (args.length != 0) { System.out.println(prepareClean()+","+cleanLookup()+","+nestedLookup()+","+mutate()+","+cleanLookup()+","+nestedLookup()); return; }
        for (String name : new String[]{"prepare", "prepareWide", "copyOf", "copyRange", "copyTyped", "rangeTyped", "toArray", "toArrayWide", "toArrayTyped", "copyList"}) {
            System.out.println(name + "=" + Probe.class.getMethod(name).invoke(null) + "," + read() + "," + readPredicate());
        }
    }
}

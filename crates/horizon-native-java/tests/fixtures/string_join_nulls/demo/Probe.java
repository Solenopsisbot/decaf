package demo;

import java.util.*;

public class Probe {
    static String ex(Throwable t) { return t.getClass().getName() + ":" + t.getMessage(); }
    public static String iterableNullDelimiter() {
        try { return String.join(null, List.of("a", "b")); } catch (Exception e) { return ex(e); }
    }
    public static String iterableNullDelimiterArrayList() {
        try { return String.join(null, new ArrayList<>(List.of("a", "b"))); } catch (Exception e) { return ex(e); }
    }
    public static String iterableNullElements() {
        try { return String.join(",", (Iterable<String>) null); } catch (Exception e) { return ex(e); }
    }
    public static String varargsNullDelimiter() {
        try { return String.join(null, "a", "b"); } catch (Exception e) { return ex(e); }
    }
    public static String varargsNullArray() {
        try { return String.join(",", (CharSequence[]) null); } catch (Exception e) { return ex(e); }
    }
    public static String varargsNullElement() {
        try { return String.join(",", "a", null); } catch (Exception e) { return ex(e); }
    }
    public static String iterableNullElement() {
        try { return String.join(",", Arrays.asList("a", null)); } catch (Exception e) { return ex(e); }
    }
    public static String staleViewNullDelimiter() {
        List<String> parent = new ArrayList<>(List.of("a", "b", "c"));
        List<String> view = parent.subList(0, 2);
        parent.add("q");
        try { return String.join(null, view); } catch (Exception e) { return ex(e); }
    }
    public static void main(String[] a) throws Exception {
        for (String m : new String[] { "iterableNullDelimiter", "iterableNullDelimiterArrayList", "iterableNullElements", "varargsNullDelimiter", "varargsNullArray", "varargsNullElement", "iterableNullElement", "staleViewNullDelimiter" })
            System.out.println(m + "=" + Probe.class.getMethod(m).invoke(null));
    }
}

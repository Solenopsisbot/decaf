package lib;
public class Mutator {
 public static void lazy(kotlin.Lazy<java.util.ArrayList<String>> holder){holder.getValue().add("b");}
 public static void lazyStatic(){demo.Probe.lazyRoot.getValue().add("b");}
 public static void nothing() {}
 @SuppressWarnings("unchecked") public static void touch() { if(demo.Probe.roots[0]!=null){var x=(java.util.List<String>)demo.Probe.roots[0]; x.add("b");x.add("c");} }
}

package demo;
import java.util.*;
import unknown.Source;
@SuppressWarnings({"unchecked","rawtypes"})
public final class CacheProbe {
  static List<Object> l, l2, view, src; static Map<Object,Object> m; static Collection<Object> c; static Object[] a, bb, inner, outer; static Object keep;
  static Object u() { return Source.obj(); }
  static String b(boolean v) { return v ? "true" : "false"; }
  static List<Object> fresh() { List<Object> r = new ArrayList<>(); r.add("a"); r.add("b"); return r; }
  static Map<Object,Object> freshMap() { Map<Object,Object> r = new HashMap<>(); r.put("k", "v"); return r; }
  public static String subListSet_X_p() { Source.unrelated(); l=fresh(); l.contains("z"); l.subList(0,1).set(0,u()); return "prepared"; }
  public static String subListSet_X_o() { return b(l.contains("x")); }
  public static String subListSet_X_s() { subListSet_X_p(); return subListSet_X_o(); }
  public static String subListSet_G_p() { Source.unrelated(); l=fresh(); l.contains("z"); l.subList(0,1).set(0,u()); return "prepared"; }
  public static String subListSet_G_o() { return String.valueOf(l.get(0)); }
  public static String subListSet_G_s() { subListSet_G_p(); return subListSet_G_o(); }
  public static String subListAdd_X_p() { Source.unrelated(); l=fresh(); l.contains("z"); l.subList(0,1).add(u()); return "prepared"; }
  public static String subListAdd_X_o() { return Integer.toString(l.indexOf("x")); }
  public static String subListAdd_X_s() { subListAdd_X_p(); return subListAdd_X_o(); }
  public static String subListAdd_G_p() { Source.unrelated(); l=fresh(); l.contains("z"); l.subList(0,1).add(u()); return "prepared"; }
  public static String subListAdd_G_o() { return l.size()+":"+String.valueOf(l.get(1)); }
  public static String subListAdd_G_s() { subListAdd_G_p(); return subListAdd_G_o(); }
  public static String listIterSet_X_p() { Source.unrelated(); l=fresh(); l.contains("z"); ListIterator<Object> it=l.listIterator(); it.next(); it.set(u()); return "prepared"; }
  public static String listIterSet_X_o() { return b(l.contains("x")); }
  public static String listIterSet_X_s() { listIterSet_X_p(); return listIterSet_X_o(); }
  public static String listIterSet_G_p() { Source.unrelated(); l=fresh(); l.contains("z"); ListIterator<Object> it=l.listIterator(); it.next(); it.set(u()); return "prepared"; }
  public static String listIterSet_G_o() { return String.valueOf(l.get(0)); }
  public static String listIterSet_G_s() { listIterSet_G_p(); return listIterSet_G_o(); }
  public static String mapEntrySetValue_X_p() { Source.unrelated(); m=freshMap(); m.containsValue("z"); for (Map.Entry<Object,Object> e : m.entrySet()) e.setValue(u()); return "prepared"; }
  public static String mapEntrySetValue_X_o() { return b(m.containsValue("x")); }
  public static String mapEntrySetValue_X_s() { mapEntrySetValue_X_p(); return mapEntrySetValue_X_o(); }
  public static String mapEntrySetValue_G_p() { Source.unrelated(); m=freshMap(); m.containsValue("z"); for (Map.Entry<Object,Object> e : m.entrySet()) e.setValue(u()); return "prepared"; }
  public static String mapEntrySetValue_G_o() { return String.valueOf(m.get("k")); }
  public static String mapEntrySetValue_G_s() { mapEntrySetValue_G_p(); return mapEntrySetValue_G_o(); }
  public static String syncWriteThrough_X_p() { Source.unrelated(); l=fresh(); l.contains("z"); view=Collections.synchronizedList(l); view.contains("z"); view.add(u()); return "prepared"; }
  public static String syncWriteThrough_X_o() { return b(l.contains("x")); }
  public static String syncWriteThrough_X_s() { syncWriteThrough_X_p(); return syncWriteThrough_X_o(); }
  public static String syncWriteThrough_G_p() { Source.unrelated(); l=fresh(); l.contains("z"); view=Collections.synchronizedList(l); view.contains("z"); view.add(u()); return "prepared"; }
  public static String syncWriteThrough_G_o() { return l.size()+":"+String.valueOf(l.get(2)); }
  public static String syncWriteThrough_G_s() { syncWriteThrough_G_p(); return syncWriteThrough_G_o(); }
  public static String syncWriteThroughNoWarm_G_p() { Source.unrelated(); l=fresh(); view=Collections.synchronizedList(l); view.add(u()); return "prepared"; }
  public static String syncWriteThroughNoWarm_G_o() { return l.size()+":"+String.valueOf(l.get(2)); }
  public static String syncWriteThroughNoWarm_G_s() { syncWriteThroughNoWarm_G_p(); return syncWriteThroughNoWarm_G_o(); }
  public static String asListTwoViews_X_p() { Source.unrelated(); a=new Object[]{"a","b"}; view=Arrays.asList(a); l2=Arrays.asList(a); l2.contains("z"); view.set(0,u()); return "prepared"; }
  public static String asListTwoViews_X_o() { return b(l2.contains("x")); }
  public static String asListTwoViews_X_s() { asListTwoViews_X_p(); return asListTwoViews_X_o(); }
  public static String asListTwoViews_G_p() { Source.unrelated(); a=new Object[]{"a","b"}; view=Arrays.asList(a); l2=Arrays.asList(a); l2.contains("z"); view.set(0,u()); return "prepared"; }
  public static String asListTwoViews_G_o() { return String.valueOf(l2.get(0))+":"+String.valueOf(a[0]); }
  public static String asListTwoViews_G_s() { asListTwoViews_G_p(); return asListTwoViews_G_o(); }
  public static String collectionsCopy_X_p() { Source.unrelated(); src=new ArrayList<>(); src.add(u()); l=fresh(); l.contains("z"); Collections.copy(l,src); return "prepared"; }
  public static String collectionsCopy_X_o() { return b(l.contains("x")); }
  public static String collectionsCopy_X_s() { collectionsCopy_X_p(); return collectionsCopy_X_o(); }
  public static String collectionsCopy_G_p() { Source.unrelated(); src=new ArrayList<>(); src.add(u()); l=fresh(); l.contains("z"); Collections.copy(l,src); return "prepared"; }
  public static String collectionsCopy_G_o() { return String.valueOf(l.get(0)); }
  public static String collectionsCopy_G_s() { collectionsCopy_G_p(); return collectionsCopy_G_o(); }
  public static String listReplaceAll_X_p() { Source.unrelated(); l=fresh(); l.contains("z"); l.replaceAll(x->u()); return "prepared"; }
  public static String listReplaceAll_X_o() { return b(l.contains("x")); }
  public static String listReplaceAll_X_s() { listReplaceAll_X_p(); return listReplaceAll_X_o(); }
  public static String listReplaceAll_G_p() { Source.unrelated(); l=fresh(); l.contains("z"); l.replaceAll(x->u()); return "prepared"; }
  public static String listReplaceAll_G_o() { return String.valueOf(l.get(0)); }
  public static String listReplaceAll_G_s() { listReplaceAll_G_p(); return listReplaceAll_G_o(); }
  public static String countedTouch_X_p() { Source.unrelated(); l=fresh(); l.contains("z"); Source.touch(l); return "prepared"; }
  public static String countedTouch_X_o() { return b(l.contains("x")); }
  public static String countedTouch_X_s() { countedTouch_X_p(); return countedTouch_X_o(); }
  public static String countedTouch_G_p() { Source.unrelated(); l=fresh(); l.contains("z"); Source.touch(l); return "prepared"; }
  public static String countedTouch_G_o() { return Integer.toString(l.size()); }
  public static String countedTouch_G_s() { countedTouch_G_p(); return countedTouch_G_o(); }
  public static String countedTouchNested_G_p() { Source.unrelated(); l=fresh(); l2=List.of(l); l2.contains("z"); Source.touch(l); return "prepared"; }
  public static String countedTouchNested_G_o() { return Integer.toString(l2.get(0).hashCode()); }
  public static String countedTouchNested_G_s() { countedTouchNested_G_p(); return countedTouchNested_G_o(); }
  public static String simpleEntryJar_X_p() { Source.unrelated(); l=fresh(); AbstractMap.SimpleEntry<Object,Object> e=new AbstractMap.SimpleEntry<>("k","v"); l.add(e); keep=e; l.contains("z"); e.setValue(u()); return "prepared"; }
  public static String simpleEntryJar_X_o() { return b(l.contains(new AbstractMap.SimpleEntry<>("k","x"))); }
  public static String simpleEntryJar_X_s() { simpleEntryJar_X_p(); return simpleEntryJar_X_o(); }
  public static String simpleEntryJar_G_p() { Source.unrelated(); l=fresh(); AbstractMap.SimpleEntry<Object,Object> e=new AbstractMap.SimpleEntry<>("k","v"); l.add(e); keep=e; l.contains("z"); e.setValue(u()); return "prepared"; }
  public static String simpleEntryJar_G_o() { return String.valueOf(((Map.Entry<?,?>)keep).getValue()); }
  public static String simpleEntryJar_G_s() { simpleEntryJar_G_p(); return simpleEntryJar_G_o(); }
  public static String asListRawArray_G_p() { return asListTwoViews_G_p(); }
  public static String asListRawArray_G_o() { return String.valueOf(a[0]); }
  public static String asListRawArray_G_s() { asListRawArray_G_p(); return asListRawArray_G_o(); }
  public static String asListFreshView_G_p() { return asListTwoViews_G_p(); }
  public static String asListFreshView_G_o() { return String.valueOf(Arrays.asList(a).get(0)); }
  public static String asListFreshView_G_s() { asListFreshView_G_p(); return asListFreshView_G_o(); }
  public static String localTouch_G_p() { Source.unrelated(); return "prepared"; }
  public static String localTouch_G_o() { List<Object> local=fresh(); local.contains("z"); Source.touch(local); return Integer.toString(local.size()); }
  public static String localTouch_G_s() { localTouch_G_p(); return localTouch_G_o(); }
  public static String localTouch_X_p() { Source.unrelated(); return "prepared"; }
  public static String localTouch_X_o() { List<Object> local=fresh(); local.contains("z"); Source.touch(local); return b(local.contains("x")); }
  public static String localTouch_X_s() { localTouch_X_p(); return localTouch_X_o(); }
  public static String localTouchNested_G_p() { Source.unrelated(); return "prepared"; }
  public static String localTouchNested_G_o() { List<Object> local=fresh(); List<Object> nested=List.of(local); nested.contains("z"); Source.touch(local); return Integer.toString(nested.get(0).hashCode()); }
  public static String localTouchNested_G_s() { localTouchNested_G_p(); return localTouchNested_G_o(); }
  public static String immutableEntry_G_p() { Source.unrelated(); keep=new AbstractMap.SimpleImmutableEntry<>("k","v"); Source.obj(); return "prepared"; }
  public static String immutableEntry_G_o() { return String.valueOf(((Map.Entry<?,?>)keep).getValue()); }
  public static String immutableEntry_G_s() { immutableEntry_G_p(); return immutableEntry_G_o(); }
  public static String descendingSet_G_p() { Source.unrelated(); c=new TreeSet<>(List.of("a","b")); Source.touchSet(c); return "prepared"; }
  public static String descendingSet_G_o() { return Integer.toString(((NavigableSet<Object>)c).descendingSet().size()); }
  public static String descendingSet_G_s() { descendingSet_G_p(); return descendingSet_G_o(); }
  public static String asListSaturated_G_p() { Source.unrelated(); a=new Object[]{"a","b"}; view=Arrays.asList(a); Object[] wide=new Object[5000]; wide[4999]=view; Source.touchWide(wide); return "prepared"; }
  public static String asListSaturated_G_o() { return String.valueOf(a[0]); }
  public static String asListSaturated_G_s() { asListSaturated_G_p(); return asListSaturated_G_o(); }
  public static void main(String[] args) throws Exception {
    for (String n : new String[]{"subListSet_X","subListSet_G","subListAdd_X","subListAdd_G","listIterSet_X","listIterSet_G","mapEntrySetValue_X","mapEntrySetValue_G","syncWriteThrough_X","syncWriteThrough_G","syncWriteThroughNoWarm_G","asListTwoViews_X","asListTwoViews_G","collectionsCopy_X","collectionsCopy_G","listReplaceAll_X","listReplaceAll_G","countedTouch_X","countedTouch_G","countedTouchNested_G","simpleEntryJar_X","simpleEntryJar_G","asListRawArray_G","asListFreshView_G","localTouch_G","localTouch_X","localTouchNested_G","immutableEntry_G","descendingSet_G","asListSaturated_G"}) {
      String p = (String) CacheProbe.class.getMethod(n+"_p").invoke(null); String o = (String) CacheProbe.class.getMethod(n+"_o").invoke(null);
      System.out.println(n+"="+p+","+o); }
  }
}

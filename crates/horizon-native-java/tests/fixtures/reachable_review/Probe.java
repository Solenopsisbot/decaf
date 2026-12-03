package demo;
import java.util.*;
import java.util.concurrent.atomic.*;
import java.lang.ref.*;
import lib.Mutator;
public class Probe {
 public static List<String> global;
 public static class Holder { public Object child; }
 public static Holder holder;
 public static Object[] array;
 public static String staticFieldLater() { var x=one(); holder=new Holder(); Mutator.nothing(); holder.child=x; Mutator.staticField(); return ""+x.size(); }
 public static String staticArrayLater() { var x=one(); array=new Object[1]; Mutator.nothing(); array[0]=x; Mutator.staticArray(); return ""+x.size(); }
 static ArrayList<String> one() { return new ArrayList<>(List.of("x")); }
 public static String staticReach() { global=one(); Mutator.staticTouch(); return ""+global.size(); }
 public static String staticNamedGetter() { global=one(); new Mutator().getHand(); return ""+global.size(); }
 public static String staticMetadataGetter() { global=one(); net.fabricmc.loader.api.metadata.ModMetadata m=new Mutator(); m.getLicense(); return ""+global.size(); }
 public static String localReach() { var x=one(); var t=new ThreadLocal<Object>(); t.set(x); Mutator.clear(t); return ""+x.size(); }
 public static String atomicReach() { var x=one(); var r=new AtomicReference<>(x); Mutator.clear(r); return ""+x.size(); }
 public static String atomicArrayReach() { var x=one(); var r=new AtomicReferenceArray<Object>(new Object[]{x}); Mutator.clear(r); return ""+x.size(); }
 public static String softReach() { var x=one(); var r=new SoftReference<>(x); Mutator.clear(r); return ""+x.size(); }
 public static String weakReach() { var x=one(); var r=new WeakReference<>(x); Mutator.clear(r); return ""+x.size(); }
 public static String optionalReach() { var x=one(); Mutator.clear(Optional.of(x)); return ""+x.size(); }
 public static String entryReach() { var x=one(); Mutator.clear(new AbstractMap.SimpleEntry<>("k",x)); return ""+x.size(); }
 public static class Props extends Properties { public Props(Properties d) {super(d);} public void clearDefaults() { defaults.clear(); } }
 public static String defaultsReach() { var d=new Properties(); d.put("k","v"); Mutator.clear(new Props(d)); return ""+d.size(); }
 static TreeMap<String,String> map() { var m=new TreeMap<String,String>(); m.put("k","v"); Mutator.add(m); return m; }
 public static String entryView() { return ""+map().entrySet().size(); }
 public static String keyView() { return ""+map().keySet().size(); }
 public static String valuesView() { return ""+map().values().size(); }
 public static String streamView() { return ""+map().values().stream().count(); }
 public static String entryValue() { return map().entrySet().iterator().next().getValue(); }
 public static String reversedView() { var x=one(); Mutator.clearAndSet(x); return ""+x.reversed().size(); }
 public static String subListView() { var x=one(); Mutator.clearAndSet(x); return ""+x.subList(0,1).size(); }
 public static String headView() { return ""+map().headMap("z").size(); }
 public static String tailView() { return ""+map().tailMap("a").size(); }
 public static String subMapView() { return ""+map().subMap("a","z").size(); }
 public static String descendingView() { return ""+map().descendingMap().size(); }
 public static String navigableKeys() { return ""+map().navigableKeySet().size(); }
 public static String descendingKeys() { return ""+map().descendingKeySet().size(); }
 public static String unmodifiableView() { return ""+Collections.unmodifiableMap(map()).size(); }
 public static String synchronizedView() { return ""+Collections.synchronizedMap(map()).size(); }
 public static String sequencedListView() { var x=one(); Mutator.clearAndSet(x); return ""+((SequencedCollection<String>)x).reversed().size(); }
 public static String sequencedSetView() { var x=new TreeSet<String>(List.of("x")); Mutator.addSet(x); return ""+((SequencedSet<String>)x).reversed().size(); }
 public static String sequencedMapView() { return ""+((SequencedMap<String,String>)map()).reversed().size(); }
 public static String sequencedKeyView() { return ""+((SequencedMap<String,String>)map()).sequencedKeySet().size(); }
 public static String sequencedValuesView() { return ""+((SequencedMap<String,String>)map()).sequencedValues().size(); }
 public static String sequencedEntryView() { return ""+((SequencedMap<String,String>)map()).sequencedEntrySet().size(); }
 public static String unmodifiableSequencedList() { var x=one(); Mutator.clearAndSet(x); return ""+Collections.unmodifiableSequencedCollection(x).size(); }
 public static String unmodifiableSequencedSet() { var x=new TreeSet<String>(List.of("x")); Mutator.addSet(x); return ""+Collections.unmodifiableSequencedSet(x).size(); }
 public static String unmodifiableSequencedMap() { return ""+Collections.unmodifiableSequencedMap(map()).size(); }
 public static String opaqueResultView() { return ""+Mutator.collection().size(); }
 public static String opaqueResultText() { return Mutator.collection().toString(); }
 public static String opaqueResultString() { return String.valueOf(Mutator.collection()); }
 // #603 review (`views.txt`). #705 refuses the first use of a view a counted
 // call makes, so the rows above stop at the producer. Here every view is made
 // BEFORE the opaque call (early*), or the view is what the opaque call gets
 // (via*): either way the later read must count.
 static TreeMap<String,String> tm() { var m=new TreeMap<String,String>(); m.put("k","v"); return m; }
 public static String earlyEntrySet() { var m=tm(); var v=m.entrySet(); Mutator.add(m); return ""+v.size(); }
 public static String earlyKeySet() { var m=tm(); var v=m.keySet(); Mutator.add(m); return ""+v.size(); }
 public static String earlyValues() { var m=tm(); var v=m.values(); Mutator.add(m); return ""+v.size(); }
 public static String earlyStream() { var m=tm(); var s=m.values().stream(); Mutator.add(m); return ""+s.count(); }
 public static String earlyEntry() { var m=tm(); var e=m.entrySet().iterator().next(); Mutator.put(m); return ""+"changed".equals(e.getValue()); }
 public static String earlyReversed() { var x=one(); var v=x.reversed(); Mutator.clearAndSet(x); return ""+v.contains("changed"); }
 public static String earlySubList() { var x=one(); var v=x.subList(0,1); Mutator.clearAndSet(x); return ""+v.contains("changed"); }
 public static String earlyIterator() { var x=one(); var it=x.iterator(); Mutator.clearAndSet(x); return ""+"changed".equals(it.next()); }
 public static String earlyUnmodMap() { var m=tm(); var v=Collections.unmodifiableMap(m); Mutator.add(m); return ""+v.size(); }
 public static String earlySyncMap() { var m=tm(); var v=Collections.synchronizedMap(m); Mutator.add(m); return ""+v.size(); }
 public static String viaKeySet() { var m=tm(); Mutator.clearColl(m.keySet()); return ""+m.size(); }
 public static String viaValues() { var m=tm(); Mutator.clearColl(m.values()); return ""+m.size(); }
 public static String viaEntrySet() { var m=tm(); Mutator.clearColl(m.entrySet()); return ""+m.size(); }
 public static String viaReversed() { var x=one(); Mutator.clearColl(x.reversed()); return ""+x.size(); }
 public static String viaHeadMap() { var m=tm(); Mutator.clearMap(m.headMap("z")); return ""+m.size(); }
 public static String viaDescMap() { var m=tm(); Mutator.clearMap(m.descendingMap()); return ""+m.size(); }
 public static String viaSeqKeys() { var m=tm(); Mutator.clearColl(((SequencedMap<String,String>)m).sequencedKeySet()); return ""+m.size(); }
 public static String viaIterator() { var x=one(); Mutator.drain(x.iterator()); return ""+x.size(); }
 public static String viaSyncList() { var x=one(); Mutator.clearColl(Collections.synchronizedList(x)); return ""+x.size(); }
 public static String viaCheckedList() { var x=one(); Mutator.clearColl(Collections.checkedList(x,String.class)); return ""+x.size(); }
 public static String viaSubList() { var x=one(); Mutator.clearColl(x.subList(0,1)); return ""+x.size(); }
 public static void main(String[] names) throws Exception {for(String n:names) System.out.println(n+"="+Probe.class.getMethod(n).invoke(null));}
}

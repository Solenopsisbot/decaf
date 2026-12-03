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
 public static void main(String[] names) throws Exception {for(String n:names) System.out.println(n+"="+Probe.class.getMethod(n).invoke(null));}
}

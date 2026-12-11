package lib;
import java.util.*;
import java.util.concurrent.atomic.*;
import java.lang.ref.*;
public class Mutator implements net.fabricmc.loader.api.metadata.ModMetadata {
 public static java.util.List<String> collection() { return java.util.List.of("x"); }
 public static void addSet(Object x) { ((java.util.Set<String>)x).add("added"); }
 public Collection<String> getLicense() { demo.Probe.global.clear(); return List.of(); }
 public Object getHand() { demo.Probe.global.clear(); return null; }
 public static void nothing() {}
 public static void staticField(){((List<?>)demo.Probe.holder.child).clear();}
 public static void staticArray(){((List<?>)demo.Probe.array[0]).clear();}
 public static void staticTouch(){demo.Probe.global.clear();}
 @SuppressWarnings({"rawtypes","unchecked"}) public static void clear(Object x){
  if(x instanceof ThreadLocal t) x=t.get();
  else if(x instanceof AtomicReference r) x=r.get();
  else if(x instanceof AtomicReferenceArray r) x=r.get(0);
  else if(x instanceof Reference r) x=r.get();
  else if(x instanceof Optional r) x=r.get();
  else if(x instanceof Map.Entry r) x=r.getValue();
  if(x instanceof demo.Probe.Props p) p.clearDefaults(); else ((List)x).clear();
 }
 public static void add(Map<String,String> m){m.put("a","added");}
 public static void clearAndSet(List<String> x){x.set(0,"changed");}
 // #603 review rows (`views.txt`): a view reaches its backing collection.
 public static void put(Map<String,String> m){m.put("k","changed");}
 public static void clearColl(Collection<?> c){c.clear();}
 public static void clearMap(Map<?,?> m){m.clear();}
 public static void drain(Iterator<?> it){it.next();it.remove();}
}

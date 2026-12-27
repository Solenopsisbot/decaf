package demo;
import java.util.*;
import lib.Mutator;
public class Probe {
 public static List<?>[] roots;
 static String copy(boolean toArray, boolean firstBad) {
  roots=new List<?>[2];
  var x=new ArrayList<String>(List.of("a"));
  Object[] src=firstBad ? new Object[]{"bad",x}:new Object[]{x,"bad"};
  var list=new ArrayList<Object>(); list.add(src[0]); list.add(src[1]);
  Mutator.nothing();
  try { if(toArray) list.toArray(roots); else System.arraycopy(src,0,roots,0,2); }
  catch(ArrayStoreException expected) {}
  Mutator.touch();
  return ""+x.size();
 }
 public static String arraycopyPartial(){return copy(false,false);}
 public static String toArrayPartial(){return copy(true,false);}
 public static String arraycopyNoStore(){return copy(false,true);}
 public static String toArrayNoStore(){return copy(true,true);}
 public static String lazyOfReach(){var x=new ArrayList<String>(List.of("a"));Mutator.lazy(kotlin.LazyKt.lazyOf(x));return ""+x.size();}
 public static String lazyCaptureReach(){var x=new ArrayList<String>(List.of("a"));Mutator.lazy(kotlin.LazyKt.lazy(()->x));return ""+x.size();}
 public static String lazyUnreachable(){var x=new ArrayList<String>(List.of("a"));Mutator.lazy(kotlin.LazyKt.lazyOf(new ArrayList<String>()));return ""+x.size();}
 public static kotlin.Lazy<ArrayList<String>> lazyRoot;
 public static String lazyStaticReach(){lazyRoot=kotlin.LazyKt.lazy(()->new ArrayList<String>(List.of("a")));Mutator.nothing();var x=lazyRoot.getValue();Mutator.lazyStatic();return ""+x.size();}
 public static String hashMapUnknownValueUnreachable(){var u=Collections.newSetFromMap(new IdentityHashMap<Object,Boolean>());var m=new HashMap<String,Object>();m.put("k",u);return ""+m.containsKey("k");}
 public static String hashMapUnknownKeyReach(){var u=Collections.newSetFromMap(new IdentityHashMap<Object,Boolean>());var m=new HashMap<Object,String>();m.put(u,"v");return ""+m.containsKey(u);}
 public static String hashMapTaintedValueUnreachable(){var u=new ArrayList<String>(List.of("a"));Mutator.lazy(kotlin.LazyKt.lazyOf(u));var m=new HashMap<String,Object>();m.put("k",u);return ""+m.containsKey("k");}
 public static String hashMapTaintedKeyReach(){var u=new ArrayList<String>(List.of("a"));Mutator.lazy(kotlin.LazyKt.lazyOf(u));var m=new HashMap<Object,String>();m.put(u,"v");return ""+m.containsKey(u);}
 private static List<String> privateRoot;
 public static List<String> publicRoot;
 static void freshRoots(){privateRoot=new ArrayList<>(List.of("a"));publicRoot=new ArrayList<>(List.of("a"));}
 public static void mutateRoots(){privateRoot.add("b");publicRoot.add("b");}
 public static class CallbackMap extends java.util.IdentityHashMap<Object,Boolean> {
  public boolean isEmpty(){mutateRoots();return super.isEmpty();}
 }
 public static String newSetUnreachable(){freshRoots();Collections.newSetFromMap(new IdentityHashMap<Object,Boolean>());return privateRoot.size()+":"+publicRoot.size();}
 public static String newSetOverrideReach(){freshRoots();Collections.newSetFromMap(new CallbackMap());return ""+privateRoot.size();}
 public enum PlainEnum { A }
 public enum FieldEnum { A; public static Object TYPE; }
 public interface HasType { Object TYPE = new Object(); }
 public enum InterfaceEnum implements HasType { A }
 public static String reflectEnumUnreachable()throws Exception {freshRoots();try{PlainEnum.class.getField("TYPE").get(null);return "missing-throw";}catch(NoSuchFieldException expected){}return privateRoot.size()+":"+publicRoot.size();}
 public static String reflectEnumOwn(){try{return FieldEnum.class.getField("TYPE").getName();}catch(Exception e){return e.getClass().getName();}}
 public static String reflectEnumInterface(){try{return InterfaceEnum.class.getField("TYPE").getDeclaringClass().getName();}catch(Exception e){return e.getClass().getName();}}
 public static String reflectInitReach()throws Exception {var field=lib.Initializing.class.getField("VALUE");freshRoots();field.get(null);return ""+privateRoot.size();}
 public static void main(String[] names)throws Exception{for(String n:names)System.out.println(n+"="+Probe.class.getMethod(n).invoke(null));}
}

package demo;
import java.util.*; import unknown.Source;
public final class Probe {
 static List<Object> saved;
 public static String prepare(){saved=Arrays.asList(new Object[]{Source.nullValue()});return "prepared";}
 public static String prepareArgument(Object value){saved=Arrays.asList(new Object[]{value});return "prepared";}
 public static String contains(){return Boolean.toString(saved.contains(null));}
 public static String index(){return Integer.toString(saved.indexOf(null));}
 public static String lastIndex(){return Integer.toString(saved.lastIndexOf(null));}
 public static String reversedEquals(){return Boolean.toString(Arrays.asList(new Object[]{null}).equals(saved));}
 public static String equals(){return Boolean.toString(saved.equals(Arrays.asList(new Object[]{null})));}
 public static String nestedEquals(){return Boolean.toString(List.of(Arrays.asList(new Object[]{null})).equals(List.of(saved)));}
 public static String remove(){return Boolean.toString(new ArrayList<>(saved).remove(null));}
 public static String hash(){return Integer.toString(saved.hashCode());}
 public static String objectsNull(){return Boolean.toString(Objects.isNull(Source.nullValue()));}
 public static String objectsNonNull(){return Boolean.toString(Objects.nonNull(Source.nullValue()));}
 public static String objectsEquals(){return Boolean.toString(Objects.equals(null,Source.nullValue()));}
 public static String narrowStore(){try {Object[] a=new String[1];a[0]=Source.object();return "stored";}catch(ArrayStoreException e){return "array-store";}}
 public static void main(String[] args){System.out.println("prepare="+prepare());for(String method:new String[]{"contains","index","lastIndex","reversedEquals","equals","nestedEquals","remove","hash","objectsNull","objectsNonNull","objectsEquals","narrowStore"}){try{System.out.println(method+"="+Probe.class.getMethod(method).invoke(null));}catch(Exception e){throw new RuntimeException(e);}}}
}
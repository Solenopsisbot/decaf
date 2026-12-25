package demo;

import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.Collections;

public final class Probe {
  public interface Named {
    String name();
    default String greet() { return "hi " + name(); }
  }

  public interface Loud extends Named {
    default String greet() { return "HI " + name(); }
    void shout();
  }

  public interface Quiet {
    void whisper();
  }

  public interface Wide extends Quiet {
  }

  public static class Base {
    public String id() { return "base"; }
    public Object made() { return null; }
    public void overridden() { }
    public static void util() { }
    private void hidden() { }
  }

  public static class Leaf extends Base implements Loud {
    public String name() { return "leaf"; }
    public void shout() { }
    public String made() { return "leaf"; }
    public void overridden() { }
  }

  public static abstract class Box<T> {
    public abstract T open();
  }

  public static class StringBox extends Box<String> {
    public String open() { return "s"; }
  }

  private static String of(Method m) {
    return m.getDeclaringClass().getName() + "#" + m.getName();
  }

  public static String viaGetMethod() throws Exception {
    return of(Leaf.class.getMethod("id")) + "|" + of(Leaf.class.getMethod("overridden")) + "|"
        + of(Leaf.class.getMethod("name")) + "|" + of(Leaf.class.getMethod("util"));
  }

  public static String covariant() throws Exception {
    return of(Leaf.class.getMethod("made")) + "|" + of(Base.class.getMethod("made")) + "|"
        + of(StringBox.class.getMethod("open"));
  }

  public static String interfaceDefaults() throws Exception {
    return of(Leaf.class.getMethod("greet")) + "|" + of(Loud.class.getMethod("greet")) + "|"
        + of(Named.class.getMethod("greet")) + "|" + of(Loud.class.getMethod("name"))
        + "|" + of(Wide.class.getMethod("whisper"));
  }

  public static String objectMethods() throws Exception {
    return of(Leaf.class.getMethod("hashCode")) + "|" + of(Leaf.class.getMethod("toString")) + "|"
        + of(Leaf.class.getMethod("equals", Object.class)) + "|" + of(Base.class.getMethod("getClass"))
        + "|" + of(Object.class.getMethod("notify"));
  }

  public static String declared() throws Exception {
    return of(Leaf.class.getDeclaredMethod("shout")) + "|" + of(Base.class.getDeclaredMethod("hidden"))
        + "|" + of(Leaf.class.getDeclaredMethod("overridden")) + "|" + of(Loud.class.getDeclaredMethod("greet"));
  }

  public static String declaredList() {
    StringBuilder out = new StringBuilder();
    for (Method m : Leaf.class.getDeclaredMethods()) {
      out.append(of(m).replace("demo.Probe$", "")).append(m.isBridge() ? "(bridge)" : "").append(';');
    }
    return sorted(out.toString());
  }

  public static String publicList() {
    StringBuilder out = new StringBuilder();
    for (Method m : Leaf.class.getMethods()) {
      out.append(of(m).replace("demo.Probe$", "")).append(':').append(m.getReturnType().getName().replace("demo.Probe$", "")).append(';');
    }
    return sorted(out.toString());
  }

  public static String interfaceList() {
    StringBuilder out = new StringBuilder();
    for (Method m : Wide.class.getMethods()) {
      out.append(of(m).replace("demo.Probe$", "")).append(';');
    }
    for (Method m : Loud.class.getMethods()) {
      out.append(of(m).replace("demo.Probe$", "")).append(';');
    }
    return sorted(out.toString());
  }

  private static String sorted(String joined) {
    java.util.List<String> parts = new java.util.ArrayList<>(java.util.Arrays.asList(joined.split(";")));
    java.util.Collections.sort(parts);
    StringBuilder out = new StringBuilder();
    for (String part : parts) {
      if (out.length() > 0) {
        out.append(',');
      }
      out.append(part);
    }
    return out.toString();
  }

  public static String sameMethodTwice() throws Exception {
    Method a = Leaf.class.getMethod("id");
    Method b = Leaf.class.getMethod("id");
    return (a.getDeclaringClass() == b.getDeclaringClass()) + "|" + (a.getDeclaringClass() == Base.class)
        + "|" + a.getDeclaringClass().getSimpleName();
  }

  public static String proxyObjectMethods() {
    StringBuilder seen = new StringBuilder();
    InvocationHandler handler = (proxy, method, args) -> {
      seen.append(of(method)).append(';');
      if (method.getReturnType() == int.class) {
        return 7;
      }
      if (method.getReturnType() == boolean.class) {
        return true;
      }
      return method.getName().equals("toString") ? "p" : null;
    };
    Quiet p = (Quiet) Proxy.newProxyInstance(Probe.class.getClassLoader(), new Class<?>[] {Quiet.class}, handler);
    p.whisper();
    p.hashCode();
    p.equals(p);
    p.toString();
    return seen.toString();
  }

  public static String proxyDeclaringInterface() {
    StringBuilder seen = new StringBuilder();
    InvocationHandler handler = (proxy, method, args) -> {
      seen.append(of(method)).append(';');
      return null;
    };
    Loud p = (Loud) Proxy.newProxyInstance(Probe.class.getClassLoader(), new Class<?>[] {Loud.class}, handler);
    p.shout();
    p.greet();
    return seen.toString();
  }

  public static String proxyInherited() {
    StringBuilder seen = new StringBuilder();
    InvocationHandler handler = (proxy, method, args) -> {
      seen.append(of(method)).append(';');
      return null;
    };
    Wide p = (Wide) Proxy.newProxyInstance(Probe.class.getClassLoader(), new Class<?>[] {Wide.class}, handler);
    p.whisper();
    return seen.toString();
  }

  public static String jdkValueClasses() throws Exception {
    return of(Boolean.class.getMethod("toString")) + "|" + of(Boolean.class.getMethod("toString", boolean.class))
        + "|" + of(Integer.class.getMethod("hashCode")) + "|" + of(Integer.class.getMethod("intValue"))
        + "|" + of(Integer.class.getMethod("compareTo", Integer.class))
        + "|" + of(Long.class.getMethod("equals", Object.class)) + "|" + of(String.class.getMethod("length"))
        + "|" + of(String.class.getMethod("isEmpty")) + "|" + of(String.class.getMethod("getClass"))
        + "|" + of(Character.class.getMethod("charValue")) + "|" + of(Double.class.getMethod("wait"));
  }

  public static String jdkValueTypes() throws Exception {
    Method toString = Boolean.class.getMethod("toString");
    Method parse = Integer.class.getMethod("parseInt", String.class);
    return toString.getReturnType().getName() + "|" + toString.getParameterCount() + "|"
        + parse.getReturnType().getName() + "|" + parse.getParameterTypes()[0].getName()
        + "|" + parse.getName() + "|" + parse.getDeclaringClass().getSimpleName();
  }

  public static String jdkDeclared() throws Exception {
    return of(Boolean.class.getDeclaredMethod("toString")) + "|" + of(Integer.class.getDeclaredMethod("parseInt", String.class))
        + "|" + of(String.class.getDeclaredMethod("length"));
  }

  public static String jdkNoSuchMethod() {
    try {
      return of(Boolean.class.getMethod("nope"));
    } catch (NoSuchMethodException e) {
      return e.getClass().getName() + "|" + e.getMessage();
    }
  }

  public static String jdkClassMethod() throws Exception {
    return of(Collections.class.getMethod("emptyList"));
  }

  public static String objectWait() throws Exception {
    return of(Leaf.class.getMethod("wait", long.class)) + "|" + of(Leaf.class.getMethod("wait"));
  }

  public static class Names extends java.util.ArrayList<String> {
  }

  public static String jdkSuperclassMethod() throws Exception {
    return of(Names.class.getMethod("size"));
  }

  // A lookup that finds no method throws; the handle Horizon makes when it cannot tell has no name to read.
  public static String jdkUnsettledDeclared() {
    try {
      return String.class.getDeclaredMethod("getClass").getName();
    } catch (NoSuchMethodException e) {
      return e.getClass().getName() + "|" + e.getMessage();
    }
  }

  public static String jdkUnsettledNullParameter() {
    try {
      return String.class.getMethod("valueOf", (Class<?>) null).getName();
    } catch (NoSuchMethodException e) {
      return e.getClass().getName() + "|" + e.getMessage();
    }
  }

  public static class Param { }

  public static class Takes {
    public String take(Param p, int n) { return "take"; }
  }

  public static class TakesSub extends Takes { }

  // A lookup on program classes by program parameter types is settled.
  public static String programParameterTypes() throws Exception {
    String out = of(TakesSub.class.getMethod("take", Param.class, int.class)) + "|"
        + of(Takes.class.getDeclaredMethod("take", Param.class, int.class));
    try { TakesSub.class.getMethod("take", Param.class); } catch (NoSuchMethodException e) { out += "|no-public"; }
    try { TakesSub.class.getDeclaredMethod("take", Param.class, int.class); } catch (NoSuchMethodException e) { out += "|not-declared"; }
    return out;
  }

  // The branch a mod takes on a lookup it never reads.
  public static String jdkUnsettledUnread() {
    try {
      String.class.getDeclaredMethod("getClass");
      return "found";
    } catch (NoSuchMethodException e) {
      return "fallback";
    }
  }

  public static String jdkUnsettledNullUnread() {
    try {
      String.class.getMethod("valueOf", (Class<?>) null);
      return "found";
    } catch (NoSuchMethodException e) {
      return "fallback";
    }
  }

  // A lookup runs no code, so identity collections stay known after it.
  public static String jdkUnsettledKeepsIdentity() {
    java.util.IdentityHashMap<Object, String> map = new java.util.IdentityHashMap<>();
    Object key = new Object();
    map.put(key, "kept");
    try { String.class.getDeclaredMethod("getClass"); } catch (NoSuchMethodException e) { }
    return map.get(key);
  }

  // A `null` member name is refused before any search.
  interface Lookup { Object run() throws ReflectiveOperationException; }
  static String refused(Lookup lookup) {
    try { lookup.run(); return "found"; }
    catch (NullPointerException | ReflectiveOperationException e) { return e.getClass().getSimpleName(); }
  }
  public static String nullMemberNames() {
    return refused(() -> Probe.class.getMethod(null)) + "," + refused(() -> Probe.class.getDeclaredMethod(null))
        + "," + refused(() -> String.class.getMethod(null)) + "," + refused(() -> String.class.getDeclaredMethod(null))
        + "," + refused(() -> Probe.class.getField(null)) + "," + refused(() -> Probe.class.getDeclaredField(null));
  }

  static final StringBuilder ran = new StringBuilder();
  static final class Getter extends java.util.ArrayList<Object> {
    public String get(String s) { ran.append("ran"); return s; }
  }

  // No method takes a `null` parameter type: nothing is there to invoke.
  public static String jdkUnsettledInvoke() {
    ran.setLength(0);
    try { Getter.class.getMethod("get", (Class<?>) null).invoke(new Getter(), "s"); }
    catch (ReflectiveOperationException e) { }
    return "<" + ran + ">";
  }

  public static void main(String[] args) throws Exception {
    System.out.println("viaGetMethod=" + viaGetMethod());
    System.out.println("covariant=" + covariant());
    System.out.println("interfaceDefaults=" + interfaceDefaults());
    System.out.println("objectMethods=" + objectMethods());
    System.out.println("declared=" + declared());
    System.out.println("declaredList=" + declaredList());
    System.out.println("publicList=" + publicList());
    System.out.println("interfaceList=" + interfaceList());
    System.out.println("sameMethodTwice=" + sameMethodTwice());
    System.out.println("proxyObjectMethods=" + proxyObjectMethods());
    System.out.println("proxyDeclaringInterface=" + proxyDeclaringInterface());
    System.out.println("proxyInherited=" + proxyInherited());
    System.out.println("objectWait=" + objectWait());
    System.out.println("jdkValueClasses=" + jdkValueClasses());
    System.out.println("jdkValueTypes=" + jdkValueTypes());
    System.out.println("jdkDeclared=" + jdkDeclared());
    System.out.println("jdkNoSuchMethod=" + jdkNoSuchMethod());
    System.out.println("jdkClassMethod=" + jdkClassMethod());
    System.out.println("jdkSuperclassMethod=" + jdkSuperclassMethod());
    System.out.println("programParameterTypes=" + programParameterTypes());
    System.out.println("nullMemberNames=" + nullMemberNames());
    System.out.println("jdkUnsettledInvoke=" + jdkUnsettledInvoke());
  }
}

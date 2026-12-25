# `Method.getDeclaringClass()`

`getDeclaringClass()` of a `java.lang.reflect.Method` is the class the lookup found the method in, never the class it
was asked on: `Leaf.class.getMethod("id")` is `Base.id` (inherited), `getMethod("greet")` is the most specific
interface default, `getMethod("hashCode")` is `java.lang.Object`, a covariant override has both its own method and its
bridge in the subclass, and a proxy's `Method` is the interface that declares the call (or `Object` for
`hashCode`/`equals`/`toString`).

Horizon answers it for the `Method` handles a settled lookup hands out (`Class.getMethod`, `getDeclaredMethod`,
`getMethods`, `getDeclaredMethods` over classes it holds and `Object`'s public methods, and the `Method` a proxy passes to its
`InvocationHandler` when the declaring interface is certain). It stays counted (an unknown host call) for a lookup that
reaches a class the runtime does not hold (`String.class.getMethod("length")`, a jar class that extends a JDK class) and
for a proxy method inherited from a superinterface, where Java picks the first interface of the `newProxyInstance` list.

A lookup that cannot tell whether the method exists at all (`String.class.getDeclaredMethod("getClass")` is a
`NoSuchMethodException` in Java, `getMethod("valueOf", (Class<?>) null)` too) hands out a `Method` that answers nothing:
`getName` is counted like `getDeclaringClass`, so Horizon never prints a name Java would have thrown for
(`jdkUnsettledDeclared`, `jdkUnsettledNullParameter`; counted rows, so `java25.txt` has no line for them).

The lookup itself is counted too, as `Class#getMethod<unsettled>`/`getDeclaredMethod<unsettled>` (#741): a mod that
only asks whether the lookup throws (`jdkUnsettledUnread`, `jdkUnsettledNullUnread`) would otherwise skip its
`catch` in a run that looks clean. It runs no code, so identity collections stay known (`jdkUnsettledKeepsIdentity`).
`invoke` on such a handle runs nothing and is counted (`jdkUnsettledInvoke`). A `null` member name is the
`NullPointerException` of Java, before any search (`nullMemberNames`).

`demo/Probe.java` is the only class the test ships. Each public static `String` method is one row, `name=<result>`;
`main` prints them in the order of `java25.txt`, the raw output, unedited.

```sh
cd crates/horizon-native-java/tests/fixtures/method_declaring_class
/usr/lib/jvm/java-25-openjdk/bin/java -version
/usr/lib/jvm/java-25-openjdk/bin/javac --release 21 -d classes demo/Probe.java
/usr/lib/jvm/java-25-openjdk/bin/java -XX:ActiveProcessorCount=1 -Xmx512m -cp classes demo.Probe > java25.txt
rm -r classes
```

`java -version` (captured 2026-12-12):

```
openjdk version "25.0.5.1" 2026-11-17
OpenJDK Runtime Environment (build 25.0.5.1)
OpenJDK 64-Bit Server VM (build 25.0.5.1, mixed mode, sharing)
```

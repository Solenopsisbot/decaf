# `Collections.newSetFromMap` and its map-backed set

`demo/Probe.java` is the only class the test ships. Each public static `String` method is one row, `name=<result>`;
`main` prints the answered rows in the order of `java25.txt`, the raw output, unedited. A row that returns
`counted` has no line there: Horizon does not answer it (the test asserts the calls it counts).

What Horizon answers exactly, over a map it models:

- `HashMap`, `LinkedHashMap`: `add`/`remove`/`contains`/`size`/`isEmpty`/`clear`, iteration order, `toString`,
  `hashCode`, `equals`, `retainAll`, `removeIf`, write-through to the map and the fail-fast iterators.
- `ConcurrentHashMap`: the same membership calls and the bulk `addAll`/`removeAll`, null elements throwing as the
  map does; every call that shows its iteration order is counted.
- `IdentityHashMap` (rows `identity*`): `add` is `put(e, TRUE) == null`, `contains` is `containsKey`, `remove` is
  `remove(o) != null`, `size`, `isEmpty`, `clear`, `equals`, null elements, the write-through to the map and the
  `IllegalArgumentException` for a non-empty map. Members compare by `==`. Everything that depends on identity
  hash codes is counted: iteration, `toString`, `hashCode`, `forEach`, streams, `toArray`, the bulk calls, and
  copying a set of two or more elements into another collection or string.

Every other backing map (`WeakHashMap`, `TreeMap`, `ConcurrentSkipListMap`, `EnumMap`, `Hashtable`, a jar subclass)
keeps `newSetFromMap` counted.

```sh
cd crates/horizon-native-java/tests/fixtures/new_set_from_map
J=/usr/lib/jvm/java-25-openjdk/bin   # openjdk 25.0.5.1
$J/javac --release 21 -d classes demo/Probe.java
$J/java -XX:ActiveProcessorCount=1 -Xmx512m -cp classes demo.Probe > java25.txt
rm -r classes
```

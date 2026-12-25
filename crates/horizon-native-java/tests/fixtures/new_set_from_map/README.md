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
  `IllegalArgumentException` for a non-empty map. Members compare by `==`, also through `Collections.synchronizedSet`
  (row `identitySyncMembership`). `equals` is `AbstractSet.equals` over this model's `size` and `contains`, so an
  element equal by value to a member but with no allocation token (one that came out of a collection) is counted.
  Everything that depends on identity hash codes is counted: iteration, `toString`, `hashCode`, `forEach`, streams,
  `toArray`, the bulk calls, and copying a set of two or more elements into another collection or string, also when
  it goes through a synchronized view that grew after it was made (`identitySyncGrown`, `identitySyncIterator`).
  The same holds wherever the host would print, hash or walk the set as if it were an ordinary value:
  - Hash: `hashCode` is the sum of the keys' identity hashes, so it is exact only for an empty set or one holding
    only `null` (`identityEmptyHash`, `identityNullHash`: `0`, and `31` for a one-element list or `Objects.hash` of
    it), and counted otherwise. A map keyed by the set, a list, array, record, entry or optional holding it, a
    `Set.of`/`Map.of` laid out over it and `new HashSet<>(List.of(s))` are counted, never hashed by value (`Set.of(a)`
    is not a key equal to it, `identityHash*`).
  - Nested print: a set of two or more keys inside a `Map.of`, `Optional`, `List`, record, `Deque`, `Arrays.asList` or
    the like prints in identity-hash order, so printing the container is counted (`identityNested*`). One key prints
    the same on every run and stays exact (`identityNestedSingle`).
  - Walked in order: `containsAll`, `equals` and `addAll` of the set on a `HashSet`, `LinkedHashSet`, `Set.of`, a
    list or a tree set ask the receiver's own `contains` (its elements' `hashCode` and `equals`) in the set's order,
    which shows in a logged `hashCode` (`identityContainsAll*`, `identity*SetEquals`).
  Handing the set to code that looks elements up in it is counted, since the host collection models compare by
  value: `removeAll`/`retainAll` with the set as argument (on a list or a hash set, also through a synchronized
  view) and `Collections.disjoint` (`identityArg*`). An unmodifiable or checked view of the set is counted when it
  is made, at any size, because a view made while the set held one key would iterate in identity hash order once it
  grew (`identityViewGrown`, `identityViewCollection`). A `MethodHandle` call on the set reaches the host, which
  counts everything except the map's own `size`, `isEmpty` and `clear`.

A `Collections.synchronizedSet` of an identity set and a `newSetFromMap` over a `Collections.synchronizedMap` (empty or
not, over any map) are counted when made: the model stands a stand-in collection in for the wrapper, whose class
(`Collections$SynchronizedSet`) and write-through to the wrapped map it does not model (`sync*` rows, and the `identity*Sync*`
rows, which keep their oracle lines).

`Set.of`/`Map.of` over an identity set (rows `imm*`): a stored key keeps the hash it had when the table was laid out, so a
lookup hashes its argument once and never runs a stored key's `hashCode` again. Whatever the table cannot place is counted
where it is met, before any further user `equals`/`hashCode` runs: a handle key probed with an unknown hash or an unknown
table (Java compares only at the slots its probe visits, so no scan of every stored key; `immConstructExtraEquals`,
`immLookupExtraEquals`, `immStoredKeyHashOnce`, which prints Java's `k.calls` but is counted), a key whose hash stopped
before an element's `hashCode` (`List.hashCode` visits every element: `immListHashSkippedMapOf`/`SetOf`), and a duplicate
or a hit between keys equal by `equals` but not proved to hash alike (an identity set against a value set,
`immDuplicate*`, `immLookup*`). `immDuplicate*` rows have a fixed Java answer (the `code`s visit every starting slot);
`immLookup*` rows depend on the identity hash and have no line.

Rows `identityView*` (#752): `contains`/`containsAll` on an `IdentityHashMap`'s own `keySet`, `values` and
`entrySet`, also through `Collections.synchronizedSet`/`unmodifiableSet`/`synchronizedMap`/`unmodifiableMap`,
compare by `==`; an identity the runtime doesn't keep is counted (`identityViewUnknownString`). An element that is
`null` or no `Map.Entry` is absent from an `entrySet` without its `equals`; an entry of the program's own is counted
where Java would call its `getKey`/`getValue` (`identityViewEntry*`), and `containsAll(null)` throws. Lookups through
`Collections.unmodifiableMap`, and method references to the map's and its views' lookups, compare by `==` too
(`identityUnmodifiableLookups`, `identityReferenceLookups`); a reference does not keep which `String` it was handed, so
that is counted (`identityReferenceString*`).

Every other backing map (`WeakHashMap`, `TreeMap`, `ConcurrentSkipListMap`, `EnumMap`, `Hashtable`, a jar subclass)
keeps `newSetFromMap` counted.

```sh
cd crates/horizon-native-java/tests/fixtures/new_set_from_map
J=/usr/lib/jvm/java-25-openjdk/bin   # openjdk 25.0.5.1
$J/javac --release 21 -d classes demo/Probe.java
$J/java -XX:ActiveProcessorCount=1 -Xmx512m -cp classes demo.Probe > java25.txt
rm -r classes
```

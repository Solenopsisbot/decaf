# fastutil iteration order

Open-hash, tree and `Reference` open-hash fastutil collections do not iterate in
insertion order, which is the order the host keeps. A call on one, or given one,
is counted unless it is free of the order: it does not read the elements, or it
only looks up, compares, hashes or walks them for an answer no order changes,
running nothing of the jar's and meeting nothing a walker rejects.

`counted.txt` names the methods of `demo/Probe.java` that must be counted. A
second word is either `exact` (the method reads the order without depending on
it, so it must also answer as `java25.txt`; the count taints nothing), a member
that must be among the counted calls, or `-member`, one that must not. Every
other method must answer as `java25.txt` with no count.

`java25.txt` is the raw output of JDK 25 with fastutil 8.5.18 (Apache-2.0):

    javac -d out -cp fastutil-8.5.18.jar demo/Probe.java
    java -cp out:fastutil-8.5.18.jar demo.Probe > java25.txt

The `late...` rows take a stream or an iterator and then change the collection:
Java reads it at the terminal or at each step. The `...Walk` rows look up,
compare, hash or walk in a way the order can show: elements whose `equals`,
`hashCode` or `compareTo` record their calls, a `null` or a value of another
class that a walker rejects, or a jar walker. They are only counted.
`unchangedStream`, `unchangedViewIterator`, `unchangedDirectIterator`,
`emptyTreeStream`, `linkedWalk`, `pureHash`, `pureFill` and `pureWalks` are
their exact neighbours. `unequalSizes` is counted where it builds a set of loud
keys and not for the `equals`, which walks nothing.

A stream's `iterator()` of an unchanged set answers as Java does, also in a
later call (a row `a>b` calls `a`, then `b` on the same host); one whose set
changes afterwards is counted. A walker whose code is the JDK's
(`jdkComparatorWalk`, `plainSubclassWalk`) shows no order. `ciRemoveAll` is the
exception: fastutil's `removeAll` asks the argument for every element, the host
runs `AbstractSet`'s, so a walker with a comparator is counted there.

Only the elements a member reads are judged, so these are not counted: a keyed
call with a loud value (`silentKeyLoudValue`, `silentComparedValue`), a keyed
call on a `Reference` collection (`referenceKeyed`), and a `java.util` list,
deque or map that stores (`quietListStores`, `quietMapStores`, `quietSetKey`).
Their counted neighbours end in `Walk`. A loud value that
`replace(k, old, new)` or an entry set's `contains` compares stays counted
(`loudComparedValueWalk`, `referenceEntryWalk`): the host does not run its
`equals` there.
The rows from `sizedUnequal` on are about jar overrides (issue 810): a jar
`size()`, `iterator()`, `get()` or `containsKey()` that Java runs behind
`equals` or a map's view is run or counted. A set that compares by
`containsAll` both ways asks no `size()`, and a jar argument of it is walked by
its own members.
`demo/Picks.java` holds the calls whose answer is one element that the order
picks (`first`, `firstKey`, `pollFirstEntry`, `findFirst`, ...). Such a call is
answered as any other counted call, so it must not answer as `picks.txt`; a
method named `same...` picks nothing and must. `picks.txt` is JDK 25's output,
sorted:

    java -cp out:fastutil-8.5.18.jar demo.Picks | sort > picks.txt

Two rows are not deterministic in Java: `referenceMap` (identity hashes order
it, run by run) and `parallelFindAny` (any element may be found). Their
recorded values are one run's; the tests only require that they are counted.

`platform/` holds compile-time stand-ins for the default test. The ignored test
compiles the same probe against the real jar (`FASTUTIL_JAR`), whose call
descriptors are the ones a mod has.

A third probe, inside the test file, checks that a walk makes the item bar
computed by it inexact, as is every later result of the same host (the value it
read may be kept anywhere in the jar's state), and that a collection nested in
what Gson or a stream codec writes is counted.

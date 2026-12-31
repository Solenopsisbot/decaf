# fastutil tree picks

A fastutil RB or AVL tree set or map made in natural order (its own class, no
argument or a `null` comparator) answers its first and last key, on the set, the
map and a map's `keySet()`, when every key is a `String` without U+FFFD or all
keys are of one box class. The methods of `demo/Probe.java` named in
`counted.txt` must stay counted and the ones the test lists as refused must fail
(a set nothing was added to has no list); every other one must answer as
`java25.txt` with no count.

A keyed call given `null` or a key of another class drops the tree's mark: Java
may reject the key, and the model runs on without the throw.

A method reference stays counted, and so does a pick after a write the runtime
does not run (`addAll`, `computeIfAbsent`, a view's `remove`, ...): the pick
must not be answered from a list that write did not reach.

`java25.txt` is the output of JDK 25 with fastutil 8.5.18 (Apache-2.0), sorted:

    javac -d out -cp fastutil-8.5.18.jar demo/Probe.java
    java -Dstdout.encoding=UTF-8 -cp out:fastutil-8.5.18.jar demo.Probe | LC_ALL=C sort > java25.txt

`platform/` holds compile-time stand-ins for the default test. The ignored test
compiles the same probe against the real jar (`FASTUTIL_JAR`), whose call
descriptors are the ones a mod has.

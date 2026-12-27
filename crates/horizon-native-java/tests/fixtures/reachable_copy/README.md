Oracle: Temurin 25.0.5+8, with the real `org.jetbrains.kotlin:kotlin-stdlib:2.2.20`.
The Kotlin Java stubs are only for the offline fixture compiler; they are omitted
from the probe jar. The oracle run used the real library instead of those stubs.

```sh
javac --release 21 -cp kotlin-stdlib-2.2.20.jar -d oracle Probe.java Mutator.java Initializing.java
java -cp oracle:kotlin-stdlib-2.2.20.jar demo.Probe \
  arraycopyPartial toArrayPartial arraycopyNoStore toArrayNoStore \
  lazyOfReach lazyCaptureReach lazyUnreachable lazyStaticReach \
  hashMapUnknownValueUnreachable hashMapUnknownKeyReach \
  newSetUnreachable newSetOverrideReach reflectEnumUnreachable \
  reflectEnumOwn reflectEnumInterface reflectInitReach \
  hashMapTaintedValueUnreachable hashMapTaintedKeyReach > java25.txt
```

`lib.Mutator` and `lib.Initializing` are omitted from Decaf's fixture jar, so
those calls are opaque. Positive reachability rows require a counted later
collection read. Negative rows require the exact oracle result and no counted
collection read. The two partial-copy rows first warm the static-root cache,
then copy one collection reference before throwing `ArrayStoreException`.

# Counted reference observations (#591 review)

`Source` is compiled for javac but excluded from the native jar. Its real
Java answers are null and a fresh Object. `prepare` persists a list containing
the counted reference, and each observation runs in a separate invocation on
the same host. The native observation must refuse or add a new count.
`Objects` predicates and the narrow array store must refuse with the producing
Source call, before bytecode can use a primitive default or catch a Java error.

Capture with Temurin 25.0.5+8:

```
javac --release 21 -d classes Source.java Probe.java
java -cp classes demo.Probe > java25.txt
```

The Rust host-only cases additionally exercise model comparisons invoked by
other models, without passing through bytecode dispatch.

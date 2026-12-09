# File stream honesty fixture

`rows()` is what JDK 25.0.5 prints (`java25.txt`); Decaf must give the same text. `countedRows()`
runs calls Decaf counts instead of answering (OS-worded `FileNotFoundException`s, a charset the
reader does not decode, a write the model cannot follow); the test lists them and checks that
every later read of a file whose contents became unknown counts too.

`Round2.java` is review round 2: `exact()` is `java25-round2.txt`, and `counted()` returns
normally where JDK 25 answers or throws, every call it counts listed in the test.

From a clean copy of this folder, with JDK 25.0.5 (`openjdk version "25.0.5" 2026-10-20 LTS`):
```sh
J=/opt/jdk25/bin   # or any JDK 25.0.5
rm -rf hon hon2 demo/*.class
"$J/javac" --release 21 demo/Probe.java demo/Round2.java
"$J/java" -cp . demo.Probe
"$J/java" -cp . demo.Round2 | head -1
```

`Round5.java` is review round 5: `exact()` and `fresh()` are the two lines of
`java25-round5.txt`, printed from a folder that holds an empty `config/` (every game folder has
one):
```sh
rm -rf hon5 && mkdir -p config
"$J/javac" --release 21 demo/Round5.java && "$J/java" -cp . demo.Round5
```

`Round6.java` is review round 6, one method per reviewer probe. Decaf answers three of them
(`lines`, `exec`, `noFollow`), the three lines of `java25-round6.txt`, from the same folder
(`config/` and `mods/` both exist in every game folder); the test lists every call the others
count. JDK 25's answers for the counted ones are in the method comments.
```sh
rm -rf hon6 && mkdir -p config mods
"$J/javac" --release 21 demo/Round6.java && "$J/java" -cp . demo.Round6
```

`Round7.java` is review round 7 (stacked and reassigned jar filters, JDK filters with a bad size
or a null stream, non-UTF-8 readers, null option arrays, null `File` paths, a three-resource
try, the class of `Files.newOutputStream`); `R7Default.java` is the default-package mod
subclasses. Each prints `probe=answer`, the lines of `java25-round7.txt`; the test checks the
probes Decaf answers against those lines and lists the counted calls for the rest.
```sh
rm -rf hon7 && mkdir -p config mods
"$J/javac" --release 21 demo/Round7.java R7Default.java
"$J/java" -cp . demo.Round7 && "$J/java" -cp . R7Default
```

`Round8.java` is review round 8 (Reader/Writer constructor shapes outside the allow-list,
malformed UTF-8 readers, counted read loops, a counted reader over a jar resource, a Latin-1
writer's byte array, a `Scanner` over a directory). Each prints `probe=answer`, the lines of
`java25-round8.txt`; `r8.txt` ("abc") must be on the class path.
```sh
rm -rf hon8 && mkdir -p config && printf abc > r8.txt
"$J/javac" --release 21 demo/Round8.java && "$J/java" -cp . demo.Round8
```

`Round9.java` is review round 9 (JDK constructors no model answers, `null` files and the
in-memory constructors, modelled arms with wrong answers, counted primitives that still
answered, an in-memory sink under a counted wrapper). Each prints `probe=answer`, the lines of
`java25-round9.txt`, captured on JDK 25.0.5 under `unshare -rn` from an empty folder.
```sh
rm -rf hon9
"$J/javac" --release 21 demo/Round9.java && "$J/java" -cp . demo.Round9
```

`Round10.java` is review round 10 (a `ByteArrayInputStream` slice whose `offset + length`
wraps, zero-length reads at a stream's end, `getProperty` after a counted `load`, a stream
`Properties.load` read to its end, constructors in the JDK's packages past `sun/`). Each prints
`probe=answer`, the lines of `java25-round10.txt`, captured on JDK 25.0.4.1 under `unshare -rn`
from an empty folder.
```sh
rm -rf hon10
"$J/javac" --release 21 demo/Round10.java && "$J/java" -cp . demo.Round10
```

`Round11.java` is fileio round 11 (the JDK file I/O of four real-pack mods' Mixin config plugins:
`File.list`/`listFiles`, a write-open over a file a reader still holds, night-config's
`newBufferedWriter` options and its atomic move into place). Each prints `probe=answer`, the
lines of `java25-round11.txt`, captured on JDK 25.0.4.1 under `unshare -rn` from an empty folder.
`readAfterLeftOpen` is printed after `writeAfterLeftOpen`; the test runs it on a host of its own.
```sh
rm -rf hon11
"$J/javac" --release 21 demo/Round11.java && "$J/java" -cp . demo.Round11
```

`Round11b.java` is fileio round 11b (the review of round 11: a null array written to a raw file
stream, a write-open its options refuse, `close` of a retired reader, an atomic move across
folders onto a missing target, a closed writer from an earlier invocation) and ferrite-core's
config save (`Files.write(Path, Iterable, ..)`, also over the input stream it never closed; round
11c adds the listed JDK lists, `listKinds`, and a stale `subList`, `staleSubList`). Each prints
`probe=answer`, the lines of `java25-round11b.txt`, captured on JDK 25.0.4.1 under `unshare -rn`
from an empty folder. `Round11bGson.java` reads a retired reader through Gson and `JsonParser`;
the test compiles it against signature-only Gson copies and checks that each read is counted.
Its answers on JDK 25.0.4.1 with the real gson-2.14.0 jar are in its comments.
```sh
rm -rf hon11b
"$J/javac" --release 21 demo/Round11b.java && "$J/java" -cp . demo.Round11b
```

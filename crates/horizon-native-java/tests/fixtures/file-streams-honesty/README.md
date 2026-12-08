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

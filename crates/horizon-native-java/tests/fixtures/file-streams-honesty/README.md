# File stream honesty fixture

`rows()` is what JDK 25.0.5 prints (`java25.txt`); Decaf must give the same text. `countedRows()`
runs calls Decaf counts instead of answering (OS-worded `FileNotFoundException`s, a charset the
reader does not decode, a write the model cannot follow); the test lists them and checks that
every later read of a file whose contents became unknown counts too.

From a clean copy of this folder, with JDK 25.0.5 (`openjdk version "25.0.5" 2026-10-20 LTS`):
```sh
J=/opt/jdk25/bin   # or any JDK 25.0.5
rm -rf hon demo/*.class
"$J/javac" --release 21 demo/Probe.java
"$J/java" -cp . demo.Probe
```

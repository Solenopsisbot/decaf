The `java25.txt` exact rows were captured by running `Main` with Temurin
25.0.5+8. The source enum `Direction` supplies only the captured vanilla
constant names/order to javac. Tests compare its set sizes and membership,
not a stub's enum text. Only `demo/` ships in the fixture jar; `outside/`
intentionally stands for an unavailable library enum.

From the repository root (JDK 25 tools on PATH):

```sh
mkdir -p scratch/enumset-oracle/classes
javac --release 21 -d scratch/enumset-oracle/classes \
  crates/horizon-native-java/tests/fixtures/enumset_outside_jar/demo/Probe.java \
  crates/horizon-native-java/tests/fixtures/enumset_outside_jar/net/minecraft/core/Direction.java \
  crates/horizon-native-java/tests/fixtures/enumset_outside_jar/outside/LibraryEnum.java \
  crates/horizon-native-java/tests/fixtures/enumset_outside_jar/net/neoforged/fml/loading/FMLPaths.java \
  crates/horizon-native-java/tests/fixtures/enumset_outside_jar/Main.java
java -cp scratch/enumset-oracle/classes Main > \
  crates/horizon-native-java/tests/fixtures/enumset_outside_jar/java25.txt
```

The Rust test explicitly lists counted rows for all factories, all `of`
arities, both `copyOf` overloads and all EnumMap constructors. Each row
checks the factory count grew and the following direct size read counted.
Their neutral values are never compared to Java answers.

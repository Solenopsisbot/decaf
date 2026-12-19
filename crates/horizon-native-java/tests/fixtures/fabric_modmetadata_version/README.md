# Fabric `ModMetadata.getVersion()` Java 25 capture

`java25.txt` is the raw output of `oracle/OracleMain.java` run on a real JDK 25 against the real
Fabric Loader 0.20.1 jar (Apache-2.0). For each `version` text a Fabric mod might carry in its
`fabric.mod.json`, it calls `Version.parse(text)` (what `ModMetadata.getVersion()` returns) and
prints `demo/Probe.java`'s `single` (friendly string, `toString`, `instanceof SemanticVersion`,
components, pre-release and build keys), `type` and `nullCompare`, then, for a `SemanticVersion`,
`describe` against each of seven game version texts: `compareTo` both ways and with itself,
`equals`, `hashCode`. It also prints `pair(a, b)` rows: `describe` of two pre-release texts, which
a seeded game version cannot reach (the game's own version is a release id), so the
`PAIRS` table in `src/fabric_version.rs`'s unit tests holds them (numeric identifiers compare by
length, `1.0.0-beta.2` before `1.0.0-beta.11`).

```
/usr/lib/jvm/java-25-openjdk/bin/java -version
  openjdk version "25.0.5.1" 2026-11-17
  OpenJDK Runtime Environment (build 25.0.5.1)
JAR=fabric-loader-0.20.1.jar   # SHA-256 d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad
/usr/lib/jvm/java-25-openjdk/bin/javac -encoding UTF-8 -cp $JAR -d out demo/Probe.java oracle/OracleMain.java
/usr/lib/jvm/java-25-openjdk/bin/java -Dstdout.encoding=UTF-8 -cp out:$JAR oracle.OracleMain > java25.txt
```

The Decaf side (`tests/fixture_fabric_modmetadata_version.rs`) compiles `demo/Probe.java` against
the compile-only stubs of `../fabric_semantic_version/stubs/` (never run on Java), builds a mod jar
whose `fabric.mod.json` `version` is each text, seeds the game version with each second text, and
checks `Probe.mod()` (own version against the `minecraft` mod's) equals the `describe` row and
`Probe.alone()` the `single` row, byte for byte with no unknown host call.

What is answered, from the oracle: every ASCII text the loader parses to a `SemanticVersion`
(`1.2.3`, `0.4.0-beta.1+build.5`, `26.3`, empty pre-release or build such as `1.0.0-`, leading
zeros such as `01.2` whose friendly string is `1.2`, up to `2147483647`), with
`getFriendlyString`, `toString`, `instanceof`, the components, `compareTo`, `equals` and `hashCode`
between two such versions.

What stays counted (the test checks each): the texts the loader turns into a `StringVersion`
(`v1.0.0`, `abc`, `x`, `1.x`, `1..2`, `2147483648`, `1.0.0-a..b`, ...), whose class this runtime
does not model; the `SemanticVersion` texts with non-ASCII characters (`1.0.0+é`); the empty text;
`compareTo(null)`; `getClass()` on a version.

The game version is not parsed as it is: Fabric Loader's `McVersionLookup.normalizeVersion` rewrites
it first (`1.21.1-pre1` to `1.21.1-beta.1`, `26.3-snapshot-1` to `26.3-alpha.1`, `26.3+v260915` to
`26.3.v.260915`), so the runtime answers a seeded game version only when it is a release id (ASCII
digits and dots), and counts every other one. Among the release ids exactly one is rewritten: `2.0`
(the 2013 April Fools snapshot) becomes `1.5.2-2.0`, components `1,5,2` and pre-release `2.0`
(the `single("1.5.2-2.0")` row), so the runtime counts a seeded game version `2.0`
(`a_non_release_game_version_is_counted`). Checked on Java 25 by comparing `Version.parse(text)`
with `Version.parse(McVersionLookup.normalizeVersion(text, null))` (also with the release id as the
second argument) for every digits-and-dots text of up to 7 characters that parses as a
`SemanticVersion` (21.4 million texts): `2.0` is the only one whose version changes. Running
`McVersionLookup` needs the ASM jar on the class path besides the loader jar.

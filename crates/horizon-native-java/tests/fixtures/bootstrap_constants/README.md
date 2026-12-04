# Bootstrap constants: Java 25 oracle

`java25.txt` is the output of `oracle/Run.java`, run on Temurin 25.0.5+8 (`/opt/jdk25`, agentbox
standard-4, under `unshare -rn`) against the real Minecraft 26.3 server, NeoForge 26.3.0.101 and
Fabric Loader 0.20.1. `Run` prints one `method=value` row for every probe of `demo/Probe.java`.

```sh
CP="$(ls oracle-jars/*.jar libs/*.jar | tr '\n' ':')"   # the jars below
javac --release 25 -cp "$CP" -d out demo/Probe.java oracle/Run.java
unshare -rn java -cp "out:$CP" oracle.Run > java25.txt
```

| Jar | SHA-256 |
| --- | --- |
| `server-26.3.jar` (Minecraft 26.3, Mojang) | `a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6` |
| `neoforge-26.3.0.101-universal.jar` | `bc8904db92ad31f721a5cb7a20cd2565deccb66809fd04e8169a7d5a43bbcbf8` |
| `fabric-loader-0.20.1.jar` | `d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad` |
| `authlib-10.0.77.jar` | `521672866582633a412c82171d3cfa416ecaccdf05a43baf809c16f9aec07068` |
| `asm-9.11.jar` (and `asm-analysis`, `asm-commons`, `asm-tree`, `asm-util` 9.11) | `5fe3b469b8646e5bc53a897840952d63b712d4923d2a7a26aebc585f1fec7676` |

The rest of the class path is the server's own libraries: `datafixerupper-10.0.21`,
`brigadier-1.3.11`, `gson-2.14.0`, `guava-33.6.0-jre`, `failureaccess-1.0.3`, `fastutil-8.5.18`,
`logging-1.7.12`, `log4j-api-2.26.0`, `slf4j-api-2.0.17` and the four `netty-*-4.2.16.Final` jars.

What the rows cover, and what they do not:

- `MapColor.ICE` is `(5, 10526975)` and `MapColor.WATER` is `(12, 4210943)`, by `id` and `col`.
- The four `PermissionTypes` constants answer their `typeName` and the name of the class their
  `typeToken` is.
- `BlockPos.CODEC` is not null, and two reads give the same object. Its class is a DataFixerUpper implementation detail that the
  interpreter does not reproduce, so no row asks for it.
- Fabric Loader answers `getInstance()`, `getGameDir()` and `getConfigDir()` with the same object
  on every call: each reads a field. `Run` sets the game directory first, to a directory it can
  write, because `getConfigDir()` creates the config directory when asked. The directory names in
  the rows are the ones the loader derives: `game`, and `config` under it.
- `getModsDir()` has no row. No Fabric Loader release declares it in `FabricLoader` (checked
  0.12.12, 0.14.22, 0.16.14 and 0.20.1), so there is nothing real to compare with. The
  interpreter keeps answering it, as it did before this fixture.

`stubs/` are compile-only stand-ins for the classes `demo/Probe.java` names, so the Decaf side of
the test compiles. They are never run: only the `demo/` classes are packed, and every member of a
stand-in reaches the interpreter's host.

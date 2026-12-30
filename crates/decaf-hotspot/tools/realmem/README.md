# `realmem` — JVM Memory Attribution and Safe Post-Startup Release Tools

Tools for measuring, attributing, and safely reducing the HotSpot JVM's memory footprint
on the real-startup prototype (real Fabric Loader 0.20.1 + dedicated server 26.3 over the
pinned 198-jar pack, stopped right before `DedicatedServerSettings.<init>`, just past the
registry freeze and before `server.properties`, `eula.txt`, `Services`, and world loading).

## Components

- `agent/src/realmem/RealMemAgent.java` — Java agent (`-javaagent`) hooking:
  - `FabricLoaderImpl.invokeEntrypoints` for entrypoint outcome verification (238/238)
  - `net.minecraft.server.Main.main` right before `new DedicatedServerSettings` (`post-freeze`)
  - `jdk.nio.zipfs.ZipFileSystem` (when `zipfs`/`all`/`ladder`/`dp-opt` is active) to allow
    evicting idle read-only `cen`/`inodes` and transparently reloading via `initCEN()` on
    `beginRead()` / `iteratorOf()` — preserving `isOpen() == true`, `FileSystem` identity,
    and any pre-cached `ZipPath` references held by mods.
- `agent/src/realmem/Hook.java` — Minimal bootstrap-classpath checkpoint and hook bridge.
- `agent/src/realmem/RealMemHelper.java` — Shippable post-startup memory release helper:
  - `releaseMemoryReserve(knotCl)` — nulls `net.minecraft.util.MemoryReserve.reserve` (10 MiB)
  - `closeIdleJarLoaders(knotCl)` — closes idle `JarFile`s in `KnotClassLoader`'s
    `URLClassPath$JarLoader` (leaving `closed=false, jar=null` so `ensureOpen()` reopens on demand)
  - `evictIdleZipFileSystems()` — evicts `cen`/`inodes`/`end` on idle read-only `ZipFileSystem`s
  - `releaseCompletedMixinState(knotCl)` — clears `MixinInfo$State.classNode` only for Mixins
    whose all targets are already loaded, and evicts pure unmutated entries from `ClassInfo.cache`
  - `deduplicateBlockStateCaches(knotCl)` — identity-preserving deduplication of
    `BlockStateBase$Cache` (refused automatically if extra fields exist) and
    `BlockStateBase.occlusionShapesByFace` (strict `==` matching on every `VoxelShape`)
  - `releaseLoadedGamePatches(knotCl)` — drops already-loaded entries from `GameTransformer.patchedClasses`
  - `gcAndTrimNativeHeap()` / `cardCleanYoungGc()` — single full GC + `System.trim_native_heap`
    via JMX DiagnosticCommand + optional SerialGC card-cleaning young GC.
- `agent/src/realmem/DataPackRunner.java` — invokes `WorldLoader.load` at `post-freeze`
  (matching lane `real-m1`) to measure post-data-pack-load resident memory.
- `hprof_attr.py` — streaming HPROF 1.0.2 (`.hprof` / `.hprof.gz`) live-heap attribution tool.
- `launch.sh`, `go.sh`, `sidecar.sh`, `summarize.py`, `analyze_ladder.py`, `verify_parity.py` —
  offline (`unshare -rnm`) measurement harness using the shared launch locks.
- `tests/RealMemTests.java` + `run-tests.sh` — standalone JDK 25 unit tests for the release primitives.

## Running Unit Tests

```bash
bash crates/decaf-hotspot/tools/realmem/run-tests.sh
```

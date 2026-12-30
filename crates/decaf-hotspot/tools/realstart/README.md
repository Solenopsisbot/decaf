# `tools/realstart`: Real-Startup Acceleration Agent and Verified Woven-Class Cache

Optional, off-by-default Java 25 `-javaagent` tooling for accelerating the real-startup prototype (`BRIEF-REAL.md`) without changing any mod-visible answer.

## Components

- `EnvKey`: computes a deterministic SHA-256 environment key covering format version, JVM build/arch/OS, launch side, all `fabric.*` and `mixin.*` system properties, and full-byte SHA-256 digests of every classpath jar, the user's local game jar, and every mod jar in canonical order (parallelised across cores).
- `WovenCacheStore`: atomic, single-file compressed binary cache for Mixin-woven class bytes. Verifies header magic (`DCFWVN01`), format version, full `envDigest`, whole-payload SHA-256, and per-entry key/output SHA-256 before returning any entry. Any stale key, truncation, trailing bytes, or single-bit tamper causes the entire cache to be refused and ignored. Refuses to write when usable disk space is below 4 GiB.
- `PluginInspector`: inspects `IMixinConfigPlugin` class hierarchies at runtime via `java.lang.classfile` (never keyed on mod ids, jar names, or class names) and conservatively disables caching for any target class touched by a config whose plugin has a non-empty `preApply` or `postApply` method.
- `JarUrlIndex`: parallel O(1) resource-name to first-jar URL index for Fabric Knot's `DynamicURLClassLoader`, preserving exact `URLClassPath` insertion order, handling Multi-Release Jars conservatively, and falling back to `super.findResource` on any non-jar URL or existing manifest `Class-Path` entry.
- `RealStartAgent` / `RealStartRuntime`: `-javaagent` launcher integration with independent flags (all off by default):
  - `-javaagent:<dir>/realstart-agent.jar=<dir>/realstart-boot.jar`
  - `-Ddecaf.realstart.fastMixinLookup=true` — O(1) `MixinProcessor.couldTransformClass` target/package index
  - `-Ddecaf.realstart.wovenCache=<local-path>` — local-only woven-class cache (lives beside the user's own game jar, never committed or synced; automatically and conservatively bypasses weaving when any non-allowlisted third-party Mixin `IExtension` such as MixinSquared is active)
  - `-Ddecaf.realstart.jarIndex=true` — parallel O(1) `JarUrlIndex` on `DynamicURLClassLoader`
  - `-Ddecaf.realstart.shapeCache=true` — bounded identity-keyed memoizer for pure geometric `SupportType.{FULL,CENTER,RIGID}` face checks on immutable `VoxelShape` instances (strictly gated by the pinned Minecraft 26.3 inner server jar SHA-256 and strict immutable-shape class allow-list; always calls `BlockState.getBlockSupportShape` first so all mod virtual methods run identically)
  - `-Ddecaf.realstart.shapeCacheVerify=true` — self-verification mode that runs both the cache lookup and the original computation and counts any mismatch
  - `-Ddecaf.realstart.verifyDigestOut=<path>` — logs `className\tsha256` for every class defined by `KnotClassLoader` for byte-for-byte verification
  - `-Ddecaf.realstart.stats=true` — prints hit/miss/bypass/fallback counters at shutdown

## Storage and Policy Notice

Woven game classes are derived from the user's own local game jar. The woven-class cache file MUST live only in a local, non-synced cache directory on the user's machine beside their own game jar and MUST NEVER be committed, uploaded, or redistributed.

## Build and Tests

Requires JDK 25 (`DECAF_JAVA_HOME` or `JAVA_HOME`). Needs no game jar, no mod jars, and no network:

```bash
bash crates/decaf-hotspot/tools/realstart/test.sh
```

### What CI can and cannot test

- **CI tests (`RealStartTests`)**: `EnvKey` sensitivity to side/JVM/properties/jar order/1-byte jar edits; `WovenCacheStore` round-trip, atomic save, refusal of stale env key, single-bit payload tamper, truncation, bad magic, trailing bytes, entry-key changes (phase, active mixin plan, input class bytes), and the 4 GiB free-disk guard; `PluginInspector` trivial vs non-trivial and inherited `preApply`/`postApply` detection; `JarUrlIndex` exact URL precedence, absent sentinel, Multi-Release Jar fallback, and manifest `Class-Path` handling; and `ClassFile.verify()` on every transformed class emitted by `RealStartAgent`.
- **CI cannot test**: full-pack end-to-end execution against the user's local Minecraft 26.3 server jar, Fabric Loader 0.20.1, Sponge Mixin, and the 198-jar pack (entry outcomes, registry tables, file trees, and 21k-class SHA-256 byte-equality proof). Those require the local offline reference rig (`unshare -rn`).

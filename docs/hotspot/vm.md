# Embedded HotSpot runtime

The Linux x64 image occupies **112.54 MiB**. It preserves the full Temurin 25.0.5+8 system
module catalog, providers and Java debug metadata. The 60-mod corpus determines which
classes are statically referenced. Mods can also observe providers and modules at runtime.

## Owning the VM

Use `decaf_hotspot::vm::{Vm, VmConfig}`. The binary uses the same API for `bare`, `copies`
and `run`. Startup reads the image’s `release` file and requires Java major version 25.
Set `DECAF_JAVA_HOME` to the linked image or a full JDK home. The next choice is
`JAVA_HOME`, then jni-rs discovery. The agentbox JDK home is `/opt/jdk25`.
On macOS the full JDK home is inside `Contents/Home`. On Windows the loader must also be
able to resolve DLL dependencies from the runtime's `bin` directory.

```rust
let config = VmConfig::from_env(class_path)?;
let vm = Vm::create(&config)?;
let run = (|| -> Result<(), Box<dyn std::error::Error>> {
    let mut attachment = vm.attach()?;
    attachment.find_class("java/lang/String")?;
    attachment.detach()?;
    Ok(())
})();
// The host has joined its native workers and released every global and weak JNI ref.
unsafe { vm.destroy()? };
run?;
```

Keep the owner at the command boundary so errors also reach shutdown. Each native worker
holds one thread-affine guard. Safe operations on the guard return local references tied to
its borrow. Audited integration code can use `unsafe { attachment.raw_env() }` provided it
keeps all derived VM handles and environments within the attachment. Explicit `detach()`
drops the jni-rs guard and checks JNI `GetEnv` for `JNI_EDETACHED`. jni-rs discards the
numeric detach status. Automatic drop performs the same check and logs failures.

Creation is process-wide. After JNI startup or destruction, another creation attempt requires
a fresh process. The CLI drops all command-owned JNI references, prints and flushes its JSON
report, then calls `DestroyJavaVM` on a worker. Both `Vm::destroy` and the CLI give HotSpot
five seconds. If a live non-daemon thread or stuck hook exceeds that deadline, the
library returns `VmError::ShutdownTimeout` to the embedding host. The shutdown worker can
still be running. Keep the JVM and callback code loaded for the rest of the process.
The standalone CLI maps this error directly to `_exit(124)` without writing to stderr.
Pass `--report-file PATH` to any CLI command for a flushed JSON report independent of
Java stdout, including late output from shutdown hooks. The measurement scripts use this flag.
Embedders can supply a deadline with `destroy_bounded`. The caller must
release all JNI references, stop native workers and quiesce callbacks into host-owned data.

**H2 native entry points.** Wrap the outer body of every registered `extern "system"` function
in `decaf_hotspot::native::boundary(&mut env, fallback, |env| ...)`. It catches Rust
unwinds (build with Rust panic unwinding enabled) and leaves a pending Java `InternalError`, preserving a pending Java exception.
The five host-model natives additionally check thread-local state on entry. A shutdown hook
or foreign thread without an active bridge receives `decaf.rt.Refused`; the bridge increments
a process-wide refusal count and logs the refusal. The CLI reports the count observed before
shutdown. Later hook refusals appear on stderr. JNI measurement failures carry an error.

## Image and module census

From the repository root, with Python 3.11+ and Temurin 25.0.5+8:

```bash
export JAVA_HOME=/opt/jdk25
export DECAF_JMOD_PATH=/path/to/matching/temurin-25.0.5+8/jmods
rt=crates/decaf-hotspot/scripts/runtime
"$rt/package-rt.sh" scratch/build/classes scratch/build/rt.jar
"$rt/link.py" scratch/image "$CORPUS"/{fabric,neoforge}/*.jar \
  scratch/build/rt.jar scratch/build/shims-{fabric,neoforge}.jar scratch/libs/*.jar
export DECAF_JAVA_HOME="$PWD/scratch/image" LD_LIBRARY_PATH="$PWD/scratch/image/lib/server"
DECAF_JVM_PROFILE=lowmem crates/decaf-hotspot/target/release/decaf-hotspot bare
```

`link.py` analyzed 40 Fabric mods, 20 NeoForge mods, 17 real library jars, two generated
shim jars and the runtime jar. It followed nested jars recursively, deduplicated by SHA-256,
and found **122 unique archives**. It ran `jdeps --multi-release 25 -s` on the class-containing
archives with classpath semantics.
Optional game and third-party references remained unresolved. Each input is a root so an
unreferenced class in a mod still contributes its JDK dependencies.

| Source | Included modules |
| --- | --- |
| Direct jdeps references | `java.base`, `java.compiler`, `java.datatransfer`, `java.desktop`, `java.logging`, `java.management`, `java.naming`, `java.net.http`, `java.scripting`, `java.sql`, `java.xml`, `jdk.jfr`, `jdk.management`, `jdk.unsupported` |
| Service lookup | `jdk.zipfs` supplies the archive filesystem. CrashAssistant's `JarInJarHelper`, Iris and Servux call `FileSystems.newFileSystem`. |
| Transitive closure | `java.prefs`, `java.security.sasl`, `java.transaction.xa` |

The original 18-module closure occupied 66,582,009 bytes. Adding only `jdk.localedata` and
`jdk.charsets` under the same linker settings cost **11.22 MiB**, reaching 78,350,125 bytes.
The production image links all 69 Linux modules reported by the reference JDK, retains Java debug
attributes, and uses zip-9 compression. It occupies **118,011,793 regular-file bytes**,
a **49.05 MiB** increase over the original image. The full-module intermediate image with
debug attributes stripped occupied 109,779,001 bytes. These are Linux x64 agentbox sizes.

| Observable API | Image coverage and differential checks |
| --- | --- |
| Locales and charsets | German January display name, IBM942 lookup, complete charset catalog |
| Modules and ServiceLoader | Full system and boot module names, every module descriptor's declared service implementations |
| Compiler and scripting | System Java compiler implementation, script engine factory names |
| Filesystems and security | Installed filesystem schemes, security provider order and service algorithms |
| ImageIO | Reader and writer format names from the desktop registry |

`test-image.sh IMAGE` compiles one probe and requires byte-identical output from full Temurin
and the linked runtime. The shipped module catalog covers even tooling modules such as
`jdk.jlink` and `jdk.jpackage`; missing tool providers are observable. Temurin's JDK archive
omits packaged modules and its runtime-image linker refuses to include `jdk.jlink` in that
mode. Supply the matching official JMOD set. Provisioning downloads and verifies it.
H6 still owns policy for side effects when mods invoke any of these APIs.

## Profiles and archives

| `DECAF_JVM_PROFILE` | Options |
| --- | --- |
| `lowmem` | Serial GC, compact object headers, 16–512 MiB heap with an 8 MiB young generation that gives memory back after a full collection (`MinHeapFreeRatio=10`, `MaxHeapFreeRatio=30`, `-ShrinkHeapInSteps`; see [Sizing lowmem's heap](#sizing-lowmems-heap)), 512 KiB stacks for JVM-created threads, 48 MiB code cache, C1 tier 1 |
| `throughput` | G1, 32–768 MiB heap, full tiered compilation |
| Unset | Existing HotSpot ergonomics |

Both profiles leave metaspace uncapped. Debug builds use `-Xss4m` for the deeper debug
callback stack. Native Rust workers use the stack set by their creator. `DECAF_JVM_OPTS`
appends whitespace-separated options. Inherited tuning or properties in `JAVA_TOOL_OPTIONS` and `_JAVA_OPTIONS` disable application
archiving. Archive controls and indirect flag files in those variables cause a configuration error.

Set `DECAF_ARCHIVE_MODE` to `cds`, `aot` or `selective` and `DECAF_ARCHIVE_DIR` to a host-owned directory.
The archive key binds the JDK release file, canonical JDK home, profile and effective flags,
ordered classpath, canonical jar paths, timestamps and SHA-256 of every jar. A file of at most
1 MiB is hashed in full every time and never looked up. A larger file's digest record matches,
on local Unix filesystems, device, inode, size, nanosecond mtime, nanosecond ctime and birth
time where the filesystem records one, plus a SHA-256 of the file's first and last 64 KiB (read
again after hashing). On Windows the identity fields are volume serial, file ID, size,
last-write time and change time, with the same end sample. A record is stored only when the
file's change time is at least 2 s older than the moment hashing began (git's racy-index rule).
That rule is what keeps a record sound: the identity alone repeats when an inode is reused for a
same-size file, or a file is rewritten in place, within one timestamp tick, and the end sample
does not cover a jar's whole central directory or a facts file's member rows. A file changed in
the last 2 s is hashed in full until it ages (`file_digest.rs` module docs). The facts cache
keys its digests the same way. If the filesystem cannot supply that identity or a change time,
the selector hashes the bytes.
A changed identity triggers a fresh hash, including when a replacement preserves size and
mtime. The same check applies to archive bytes. Deterministic manifest Class-Path refusals
are cached by the complete key. Transient I/O and training failures can retry. A new
key trains into a private staging directory, verifies the inputs again, and publishes by
rename under a per-key file lock. Reuse verifies the key and archive content digest. A damaged
entry is rebuilt under the same lock. Install pack updates
between VM sessions and keep the active classpath and cache read-only to mods. A JVM reads
classpath files lazily through the lifetime of the pack.

The classpath begins with `package-rt.sh`'s runtime jar and the loader-specific shim jar.
The trainer loads their classes without initialization. AOT uses `AOTCacheOutput`; static CDS
records a loaded class list and feeds it to `-Xshare:dump`. Automatic replay uses
`-XX:AOTMode=auto` or `-Xshare:auto`. Input, integrity or training failures log a reason and
run without an application archive. HotSpot logs its own archive acceptance or rejection to
stderr. A direct archive path or strict replay flag passed to the CLI disables application
sharing with a diagnostic. Unsupported archival options or an indirect manifest classpath
also disable the cache. The benchmark verifies actual shared class loads and AOT linking.

```bash
libs=(scratch/libs/*.jar)
cp="scratch/build/rt.jar:scratch/build/shims-fabric.jar:$(IFS=:; echo "${libs[*]}")"
export DECAF_JVM_PROFILE=lowmem DECAF_ARCHIVE_DIR="$PWD/scratch/cache" DECAF_ARCHIVE_MODE=cds
# Optional prewarm, using the same training and validation path as normal startup.
"$rt/archive.sh" cds lowmem "$cp" "$DECAF_ARCHIVE_DIR"
crates/decaf-hotspot/target/release/decaf-hotspot bare --cp "$cp"
```

### Selective mode (`hotspot-floor`)

`selective` trains a static CDS archive of only the classes one launch actually loads, instead of the whole shim jar.
The first launch with a new key runs without an archive and records its loaded classes (`-XX:DumpLoadedClassList`
into a private staging directory). `archive::finish()` runs after a clean VM destroy, dumps
(`-Xshare:dump -XX:SharedClassListFile`) and publishes under the same per-key lock and content digest as `cds`. The
next launch maps it with `-Xshare:auto`. Key: mode, JDK release file, JDK home, class path, each jar's path, SHA-256
and mtime, and the JVM flags. A stale key (any of those changed) rebuilds; a missing, damaged or unverifiable archive
falls back to no archive; a mismatched archive is never mapped. Archives live under `DECAF_ARCHIVE_DIR`, 26–30 MiB
each, and are never committed or shipped. Measured: 100–290 ms faster, RSS flat to +7 MiB, +2 s on first launch.

The dump runs with the launch's options minus every `-Xlog` (a `file=` output would be truncated), inside whatever is left of `destroy_bounded`'s deadline (past it the dump is killed and nothing is published), and a launch sweeps staging directories a day old (a killed launch's) under the key's lock; a `Vm::create` that fails drops its recording. It is an option and not the default (`scale.md`, "Selective archive").

## Measurements

### VM creation with cached file digests

Linux x64 agentbox standard-4, Temurin 25.0.5+8, the 69-module linked image, release
binary and lowmem profile. Each result is the median of three fresh processes after
one warmup. JVM create time includes archive selection and JNI startup. The CDS cells
verified that HotSpot loaded the static archive.

| Classpath | Jar contents | No application archive | Warm CDS |
| --- | ---: | ---: | ---: |
| 19 jars (runtime, Fabric shims, 17 libraries) | 32.27 MiB | 58.95 ms | 18.06 ms |
| 200 distinct jar files | 376.84 MiB | 58.55 ms | 24.32 ms |

The larger classpath extends the 19 jars with independent file copies of the libraries.
It measures lookup cost for 200 files. Initial hashing and archive training occur during
warmup. The timed processes use a warm filesystem cache.

These archives were trained on a small shim jar (16 MiB). With H3's full Fabric shim jar, as in a pack launch, the archive
is 112–116 MiB and a CDS launch's JVM create is 45–55 ms, not 18–24 ms (`scale.md`, "Archives").

```bash
. crates/decaf-hotspot/scripts/build.sh
rt=crates/decaf-hotspot/scripts/runtime
"$rt/package-rt.sh" "$OUT/classes" "$OUT/rt.jar"
export DECAF_JAVA_HOME=/path/to/linked/image
export LD_LIBRARY_PATH="$DECAF_JAVA_HOME/lib/server"
unshare -rn python3 "$rt/measure-create.py"
```

### Profile and tick-loop qualification before digest memoization

Temurin 25.0.5+8, Linux x64, agentbox standard-4 (4 vCPUs, 12 GiB), release harness, same
linked image throughout. Each cell is the median of three fresh processes. The baseline uses
the jlink output as built, with no generated base or application archive. Create time covers
input/archive hashing, the JNI invocation and library load. The timed replay uses a prewarmed cache. Empty RSS is the total process RSS just after creation.
Entrypoint time includes Rust jar parsing and seeding, VM creation, loading and running
Collective. Peak RSS is sampled through entrypoint completion.

| Profile | Archive | VM create (ms) | Empty RSS (MiB) | Entrypoint done (ms) | Peak RSS (MiB) | Archive (MiB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| lowmem | none | 59.06 | 35.77 | 451.96 | 96.07 | — |
| lowmem | CDS | 61.88 | 38.39 | 394.51 | 98.87 | 16.46 |
| lowmem | AOT | 77.96 | 41.77 | 394.04 | 99.35 | 16.35 |
| throughput | none | 58.80 | 39.40 | 482.28 | 119.39 | — |
| throughput | CDS | 59.71 | 40.64 | 443.20 | 120.55 | 15.51 |
| throughput | AOT | 76.22 | 44.93 | 436.74 | 121.84 | 15.69 |

Input verification increased the empty-VM creation time in both cached profiles. Lowmem AOT
saved 57.92 ms through the Collective entrypoint and added 3.28 MiB to peak RSS. Lowmem
CDS saved 57.45 ms and added 2.80 MiB. These are single-process measurements with a warm
filesystem cache. Shared physical pages across multiple processes were **not measured**.

The spike's tick loop runs 3,000 ticks, 20 Collective listener invocations per tick and a
nominal 2 MiB of allocations per tick. It retains every 64th allocation in a 200,000-slot
ring. The GC log uses epoch timestamps to select completed stop-the-world pauses during the
loop, excluding setup and benchmark warmup. P99 uses nearest rank per process. With 35–36 G1
samples, p99 and max coincide.

| Profile | Pauses | GC p99 (ms) | GC max (ms) | Worst pause in all 3 (ms) | Tick p99 (ms) | Whole-run peak RSS (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lowmem | 1,373 | 0.440 | 0.895 | 0.951 | 0.865 | 203.72 |
| throughput | 36 | 3.630 | 3.630 | 5.377 | 1.779 | 580.20 |

To reproduce on agentbox, provide the corpus root containing `fabric/` and `neoforge/`
and use the spike's storage credentials for its libraries. Game-side runs use `unshare -rn`.

```bash
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH JAVA_HOME=/opt/jdk25
CORPUS=scratch/h1-corpus bash crates/decaf-hotspot/scripts/measure2.sh --vm-profiles
```

The script writes per-run JSON, GC and class-load logs, archive warmup logs, the image and the
archives under the printed `scratch/vm-results.*` directory. It checks Collective's verdict,
registrations, unknown calls and failures across both profiles and all cache modes. Collective
reported `ran-hollow` with two existing unknown host calls (`MapColor.ICE` and `WATER`).
Carryon reported `ran-hollow` with six counted `ModConfigSpec.Builder` calls. VM configuration failures are
host startup errors and do not increment the mod's unknown-call counter.

## Sizing lowmem's heap

**Measured 2026-12-04** on agentbox standard-4, with H9's pack harness (`tools/hotspot_pack_bench.py`) at 10, 50 and
200 Fabric mods. Every cell is a median of 3, and no archive was used. H9 found the old profile holding 176–205 MiB
of heap committed for 62–90 MiB live. The new profile keeps the committed heap within 1.2× of live at 200 mods. That
cuts **104–124 MiB of RSS after entrypoints at 200 mods**, and **cuts every GC pause on the tick loop to 8.3 ms or
less, from up to 153 ms**. Wall time doesn't change.

```
-Xmn8m -XX:MinHeapFreeRatio=10 -XX:MaxHeapFreeRatio=30 -XX:-ShrinkHeapInSteps
```

### Why SerialGC kept the heap

- **It never collects the old generation while it can still grow.** When a young collection can't promote into the
  old generation, SerialGC expands the old generation, up to `-Xmx`. It runs a full collection only when expansion
  is impossible. On the tick loop below (about 1.5 s of ticks), the old profile's committed heap reached 237–286 MiB
  with no full collection.
- **It shrinks only after a full collection, and by default in steps.** After a full collection the heap is
  resized to `MinHeapFreeRatio`/`MaxHeapFreeRatio` (default 40/70). With `ShrinkHeapInSteps` on (the default),
  consecutive full collections shrink by 0 %, 10 %, 40 % and then 100 % of the excess. So the first full collection
  gives nothing back. Old `lowmem`'s committed heap even *grew* at the final full collection: from 113 to 156 MiB at
  10 mods.
- **`-Xms16m` sets the young generation by accident.** With no `-Xmn`, young is a third of the initial heap (about
  5 MiB) until the first full collection, which then resizes it from the old generation's size. A full collection
  late in a launch leaves a large young generation behind, and each young pause copies more. That is where the old
  profile's 10–23 ms p99 and 52–135 ms worst tick pauses came from.

### What was tried

All nine variants ran interleaved in one sandbox (`--variants`; the flags were appended to the old profile). At 200
mods:

| Flags added to old `lowmem` | RSS after entrypoints MiB (cold / warm) | Heap committed / live MiB (cold) | RSS after trim MiB (cold / warm) | Total s (cold / warm) | Tick GC p99 / max ms | Committed after ticks MiB |
|---|---:|---:|---:|---:|---:|---:|
| old `lowmem` | 1142 / 1120 | 205 / 90 | 1143 / 1120 | 25.5 / 23.0 | 23.21 / 52.0 | 286 |
| `SoftMaxHeapSize=48m` | 1142 / 1119 | 205 / 90 | 1143 / 1120 | 25.3 / 23.0 | 22.80 / 53.8 | 286 |
| ratios 10/30 | 1140 / 1114 | 202 / 90 | 1133 / 1093 | 25.8 / 23.1 | 3.44 / 16.3 | 281 |
| ratios 10/30, `-ShrinkHeapInSteps` | 1065 / 1018 | 132 / 93 | 1065 / 1020 | 25.6 / 23.3 | 2.26 / 11.5 | 272 |
| ratios 5/20, `-ShrinkHeapInSteps` | 1061 / 1015 | 129 / 93 | 1061 / 1015 | 25.8 / 22.8 | 1.83 / 11.6 | 278 |
| `-Xmn8m` | 1079 / 1065 | 148 / 91 | 1079 / 1065 | 25.7 / 23.8 | 0.66 / 7.5 | 249 |
| `-Xmn24m` | 1093 / 1079 | 161 / 89 | 1093 / 1079 | 25.5 / 23.1 | 1.47 / 8.3 | 260 |
| **ratios 10/30, `-ShrinkHeapInSteps`, `-Xmn8m` (new)** | 1037 / 996 | 106 / 93 | 1037 / 996 | 25.6 / 22.7 | 0.66 / 5.0 | 252 |
| ratios 10/30, `-ShrinkHeapInSteps`, `-Xmn24m` | 1048 / 1009 | 116 / 92 | 1049 / 1011 | 25.5 / 22.9 | 1.55 / 23.5 | 276 |

"Heap committed" is taken just before the final full collection, and "live" just after it. "Trim" is that final
full collection, `DECAF_SCALE_GC`'s `System.gc()`, which is the same call as `vm::trim_heap` below. Findings:

- **`-XX:SoftMaxHeapSize` does nothing on SerialGC in JDK 25.** The JVM accepts the flag, but every number matches
  the old profile. Only ZGC and Shenandoah read it.
- **The free ratios do nothing without `-XX:-ShrinkHeapInSteps`.** A launch has 0–2 full collections, and the
  first steps of the stepped shrink give back almost nothing.
- **`-Xms`** only sets the starting size, because SerialGC grows from it at once. Its real effect was the
  young-generation size above, which `-Xmn` now sets explicitly, so `-Xms16m` stays.
- **The young-generation size trades pause length against pause count.** `-Xmn8m` gives the shortest pauses
  (p99 0.53–0.66 ms) at about one young collection every 3 ticks under 2 MiB of garbage per tick. `-Xmn24m` collects
  3× less often, but its p99 is 2–4× higher, its maximum up to 5× higher, and it commits 10–14 MiB more at 200 mods.
  A Minecraft tick is 50 ms, so short pauses win. During a launch, `-Xmn8m` makes more young collections (189 rather
  than 146 at 200 mods, cold), which adds about 0.1 s of GC time to a 25 s launch.
- **Ratios 5/20 shrank 3–8 MiB more than 10/30 at 200 mods,** with mixed pause results, and weren't measured together
  with `-Xmn8m`. 10/30 stays. Trying 5/20 with `-Xmn8m` is a cheap follow-up.

### Before and after (old `lowmem` → new `lowmem`)

| N | Cache | RSS after entrypoints MiB | Heap committed MiB | Live heap MiB | RSS after trim MiB | Committed after trim MiB | Trim pause ms | Total s | GCs during launch (ms) |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 10 | cold | 548 → 550 | 113 → 114 | 20 → 19 | 549 → 471 | 156 → 34 | 33 → 42 | 3.67 → 3.67 | 36 (78) → 24 (71) |
| 10 | warm | 538 → 541 | 107 → 108 | 14 → 14 | 539 → 459 | 147 → 26 | 19 → 26 | 3.34 → 3.43 | 22 (42) → 14 (37) |
| 50 | cold | 724 → 725 | 187 → 62 | 39 → 38 | 725 → 654 | 186 → 61 | 69 → 62 | 7.76 → 7.68 | 99 (262) → 67 (246) |
| 50 | warm | 711 → 713 | 169 → 48 | 29 → 28 | 709 → 637 | 166 → 47 | 41 → 38 | 7.11 → 6.94 | 57 (158) → 39 (144) |
| 200 | cold | 1142 → 1037 | 205 → 106 | 90 → 93 | 1143 → 1037 | 214 → 109 | 159 → 155 | 25.52 → 25.55 | 146 (596) → 189 (694) |
| 200 | warm | 1120 → 996 | 189 → 72 | 62 → 62 | 1120 → 996 | 189 → 75 | 81 → 82 | 22.99 → 22.73 | 89 (308) → 90 (323) |

The trim pause is the cost of one `vm::trim_heap`. Above 50 mods the new profile has already shrunk at the launch's
own full collections, so the trim gives little more there. A pack's total varies up to 4 % between repetitions,
and every total above is within that.

At 50 mods the committed heap had already fallen to 48–62 MiB at the launch's one full collection, yet RSS only
fell (by 71–72 MiB) at the trim. The mechanism wasn't isolated, because the GC logs didn't survive the sandbox. The
drop repeated in all three runs.

The JVM made the same calls in every run: entrypoints, counted calls, failures, refusals, registrations and classes
defined are identical in all 162 measured launches of the 9 variants (for example 244 entrypoints, 173 counted, 98
failed and 3,862 classes at 200 mods). H8's parity board is identical, too: 70 of 70 jars, with the board's own
flags and with the new heap flags added to them.

### GC pauses on a tick loop

This is the spike's loop (3,000 ticks, 20 listener calls and 2 MiB of garbage per tick, every 64th allocation
retained in a 200,000-slot ring), now run at pack scale with `--tick`. The listener is Collective's level-tick
lambda, swapped in for a pack's last jar when the pack is too small to hold it. The launch's final full collection
runs before the loop, so the loop starts from a trimmed heap. Pauses are the completed stop-the-world pauses inside
the loop's window, with nearest-rank p99 per run. Old `lowmem` → new:

| N | Pauses | GC p99 ms | GC max ms (worst of 3) | GC total ms | Tick p99 ms | Committed at end MiB | RSS at end MiB |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 10 | 136 → 924 | 10.70 → 0.55 | 130.6 (131.4) → 7.7 (8.3) | 421 → 363 | 2.67 → 0.95 | 237 → 194 | 754 → 704 |
| 50 | 130 → 924 | 10.96 → 0.55 | 135.2 (152.6) → 7.7 (8.1) | 470 → 377 | 3.20 → 0.92 | 247 → 213 | 893 → 854 |
| 200 | 115 → 924 | 23.21 → 0.66 | 52.0 (57.2) → 5.0 (8.3) | 444 → 460 | 3.55 → 1.06 | 286 → 252 | 1255 → 1217 |

Neither profile ran a full collection inside the loop. Both grow committed heap under this promotion rate, the new
one by 30–40 MiB less. A trim is what returns that memory.

### Trimming at the tick boundary (for H10)

SerialGC returns memory only at a full collection, so a long-running server's heap only grows unless the host
asks. `decaf_hotspot::vm` provides:

- `heap_usage(env)` (or `ThreadAttachment::heap_usage`): the committed and used bytes from `java.lang.Runtime`.
  It's cheap (three JNI calls in one local frame, no safepoint), so it's fine at every tick boundary.
- `trim_heap(env)` (or `ThreadAttachment::trim_heap`): one `System.gc()`. With the new profile, one call shrinks
  the heap to the 8 MiB young generation plus at most 1.43× the live old generation, and releases the pages. It returns the heap before and after and the pause.
  `tests/heap_trim.rs` inflates the heap by 96 MiB and requires one call to return over half of it. That test fails
  on the old profile.

The trim is stop-the-world: about 26–42 ms at 10 mods, 38–62 ms at 50 and 82–155 ms at 200. That is one to three
ticks, so H10 shouldn't trim every tick. A rule H10 can start from, run at the collection point after
`collection_point()`:

- **Wait for real growth:** trim only when `committed` exceeds the `used` the last trim left by both 2× and
  64 MiB.
- **Pick a moment that absorbs the pause:** right after the pack's entrypoints, after an autosave, or while no
  player is online.

The calls belong on the owner thread, outside any mod's Java frame. Under `-XX:+DisableExplicitGC` (which no
profile sets) the trim collects nothing, and `after` equals `before`.

### Archives were silently off, and now aren't

`archive::select` caches only allow-listed flags. Since `56e8f949f` (2026-12-03), `Vm::create` adds
`-Djava.awt.headless=true` to every launch, and that flag wasn't on the list. So every `DECAF_ARCHIVE_MODE=cds|aot`
launch logged `proceeding without application archive: uncacheable VM option -Djava.awt.headless=true` and ran with
`-Xshare:off`, which disables even the JDK's default CDS archive. `test_cli.py` would have caught this, but it
couldn't compile its fixture.

The list now has that exact property and the new heap flags. `archive::tests::profiles_are_cacheable` requires
every profile, plus that property, to be cacheable.

**This affected H9's archive cells, and they have been re-measured (2026-12-07).** In `docs/hotspot/scale.md`, the
cds and aot rows ran without an archive for four reasons, three of them the harness's own: the headless property
(fixed above), `-Ddecaf.rewrite.cache=…` (not cacheable), a classes directory instead of `rt.jar` on the class path
(`select` needs jars), and a per-run GC log path, which is a JVM option and so gave every launch its own archive key
and retrained it inside the timed run. The harness no longer does any of those, and records per launch that its archive
was used. Result, on `46e2d4e83` at 10, 50 and 200 mods: **54 of 54 launches used their archive** (Decaf's `requesting`
line once, no `proceeding without`, no HotSpot warning), the answers are unchanged, and neither archive is worth making
the default. A real archive here is 112–116 MiB, takes 12–13 s to train on first launch, raises JVM create from
20–28 ms to 45–55 ms (CDS) or ~250 ms (AOT), adds ~90 MiB of RSS after entrypoints, and does not change total time
beyond noise. See `scale.md`, "Archives", for the table, the evidence and the verdict.

**Locale pins stay cacheable.** `archive::cacheable` now also accepts exactly `-Duser.language=en`,
`-Duser.country=US` and `-Duser.timezone=UTC`, which the parity board (`tools/hotspot_parity.py`) and a launcher add to pin
what mods compute. Without that, the board could not run with an archive at all, and "answers must not change with an
archive" could not be checked. No other value is accepted (`archive::tests::profiles_are_cacheable`).

### Reproduce

```bash
V='lowmem=;new=-Xmn8m -XX:MinHeapFreeRatio=10 -XX:MaxHeapFreeRatio=30 -XX:-ShrinkHeapInSteps'
python3 tools/hotspot_pack_bench.py --agentbox --id decaf-hs-vm2 --sizes 10,50,200 --reps 3 \
  --archives none --no-interpreter --sandbox-timeout 170m --tick --variants "$V" \
  --base BedrockSkins,CustomPlayerModels,Jade,NoChatRestrictions,PatPat,StringDupersReturn,appleskin,architectury,armor-stand-poses,baguettelib,clientsort,collective,e4mc,jei,konkrete,locator-heads,mcwifipnp,modernregsyncfix,naturally_trimmed,runes,shogi,swinginglanterns,takeitout
python3 tools/hotspot_pack_bench.py table scratch/results/scale.json
```

`--base` is H9's selected base set (`docs/hotspot/scale.md`). Leave it out to select it again. With the variants
given, `lowmem=` is the profile file as committed. To compare against the old profile, put the old flags back into
`scripts/runtime/lowmem.opts` for the baseline run, or measure from `origin/hotspot` at `b16195ffe`. The full
9-variant run took 70 minutes.

## Regression checks

```bash
rt=crates/decaf-hotspot/scripts/runtime
m=crates/decaf-hotspot/Cargo.toml
cargo fmt --manifest-path "$m" --check
env -u RUST_MIN_STACK cargo clippy --manifest-path "$m" --locked --all-targets -- -D warnings
env -u RUST_MIN_STACK cargo test --manifest-path "$m" --locked
env -u RUST_MIN_STACK cargo build --manifest-path "$m" --locked
export DECAF_HOTSPOT_BIN=crates/decaf-hotspot/target/debug/decaf-hotspot
unshare -rn python3 -m unittest discover -v -s "$rt"
unshare -rn bash "$rt/test-image.sh" "$DECAF_JAVA_HOME"
```

The CLI tests replace a class body while retaining the jar's path, byte count and timestamp;
exercise a corrupt archive in both auto modes; raise a JNI measurement exception; call a
bridge native from a shutdown hook; and retain a live non-daemon thread through the deadline.
The Rust suite checks panic translation, explicit detachment, single-owner creation, archive
inputs and compile-time rejection of safe VM handle escape. Provisioning tests cover tree
and marker corruption, offline misses, invalid downloads, online repair and competing installers.
A separate library test returns to the host with a live non-daemon Java worker. CLI regressions
exercise full and closed stderr pipes, a closed stderr descriptor and shutdown-hook stdout.

## Provisioning machines without Java

The host can ship the linked runtime or use the following provisioning flow before loading
mods. The prototype is `scripts/runtime/provision.py` (Python 3.11.4+); H10 can implement its
contract in the mod's Rust host, avoiding a player-side Python dependency.

1. Prefer a compatible bundled image or an explicitly configured runtime. Otherwise look
   for a completed installation under `GAME_DATA/decaf/runtimes`. The cache key includes the
   platform-specific JDK and JMOD digests and the image recipe version.
2. In offline mode, use an installed image or select the interpreter immediately.
3. When downloads are enabled, fetch the fixed Temurin **25.0.5+8 JDK and JMOD assets** for the
   current OS and CPU. The JDK supplies jlink. The helper pins the Adoptium release URL,
   compressed byte count and SHA-256 for each platform. It verifies the entire asset
   before extraction and obtains no checksums or version selectors at installation time.
4. Unpack into a unique staging directory beside the destination, run the downloaded JDK's
   jlink with all reference system modules, verify the launcher build string, record the
   pinned runtime version in `release` and retain the legal notices. A completion marker
   binds the recipe, pinned build, file paths, modes, symlink targets and SHA-256 of every
   regular file. Offline reuse validates the complete tree and release version. The install
   directory and marker must be host-owned. Concurrent installations reuse the valid winner
   of publication under a cross-process file lock. Online mode stages a verified replacement
   before moving aside a corrupt installation. Offline mode only reuses a valid image.
   The archive and full JDK are discarded after linking.
5. The helper prints the selected home and exits zero on success. On an unsupported target,
   offline cache miss, fetch, checksum, extraction or link failure it reports the reason and
   exits 3. The host selects the interpreter before running any mod entrypoint. A failed
   JNI creation also requires a fresh process for another HotSpot attempt. Replaying a mod
   that already made host calls would duplicate side effects.

```bash
python3 crates/decaf-hotspot/scripts/runtime/provision.py "$GAME_DATA"
DECAF_OFFLINE=1 python3 crates/decaf-hotspot/scripts/runtime/provision.py "$GAME_DATA"
```

| Platform | Pinned JDK bytes | Pinned JMOD bytes | Combined download (MiB) | Image (MiB) |
| --- | ---: | ---: | ---: | ---: |
| Linux x64 | 141,341,188 | 86,836,880 | 217.61 | 112.54 |
| Windows x64 | 141,285,173 | 83,521,563 | 214.39 | not measured |
| macOS AArch64 | 136,446,056 | 81,344,251 | 207.70 | not measured |

Download lengths and SHA-256 values come from the publisher's release metadata. A fresh
Linux install and network-isolated reuse both passed; the published tree including marker and
pinned release field occupied 118,012,064 bytes. Windows and macOS have
distinct native libraries and launchers. Their image sizes require those platform builds;
the Linux result does not estimate them. Temurin ships under GPLv2 with the Classpath
Exception for designated code. Preserve the bundled licenses, notices and corresponding-source
information when redistributing the image.
[Adoptium's pinned release and assets](https://github.com/adoptium/temurin25-binaries/releases/tag/jdk-25.0.5%2B8)

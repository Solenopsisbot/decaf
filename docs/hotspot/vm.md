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
| `lowmem` | Serial GC, compact object headers, 16–512 MiB heap, 512 KiB stacks for JVM-created threads, 48 MiB code cache, C1 tier 1 |
| `throughput` | G1, 32–768 MiB heap, full tiered compilation |
| Unset | Existing HotSpot ergonomics |

Both profiles leave metaspace uncapped. Debug builds use `-Xss4m` for the deeper debug
callback stack. Native Rust workers use the stack set by their creator. `DECAF_JVM_OPTS`
appends whitespace-separated options. Inherited tuning or properties in `JAVA_TOOL_OPTIONS` and `_JAVA_OPTIONS` disable application
archiving. Archive controls and indirect flag files in those variables cause a configuration error.

Set `DECAF_ARCHIVE_MODE` to `cds` or `aot` and `DECAF_ARCHIVE_DIR` to a host-owned directory.
The archive key binds the JDK release file, canonical JDK home, profile and effective flags,
ordered classpath, canonical jar paths, timestamps and SHA-256 of every jar. On local Unix
filesystems, digest records match device, inode, size, nanosecond mtime and nanosecond ctime.
On Windows the equivalent fields are volume serial, file ID, size, last-write time and change
time. If the filesystem cannot supply that identity, the selector hashes the bytes.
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

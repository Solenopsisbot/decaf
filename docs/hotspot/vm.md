# Embedded HotSpot runtime

On Linux x64, the JDK 25 image for the 60-mod corpus occupies **63.50 MiB**.
On the Collective entrypoint, `lowmem` with a static CDS archive reached the end of startup
in **337 ms** at **96.74 MiB** peak RSS. The same image without an application archive took
**389 ms** at **92.37 MiB**. The measured tradeoff is faster startup for a few more resident
MiB in a single process. Pack-scale startup and memory with these archives are **not measured**.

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
    let mut env = attachment.env();
    env.find_class("java/lang/String")?;
    Ok(())
})();
// The host has joined its native workers and released every global and weak JNI ref.
unsafe { vm.destroy()? };
run?;
```

Keep the owner at the command boundary so errors also reach shutdown. Each native worker
holds one thread-affine guard. Borrow its environment for nested calls. Dropping the guard
detaches the worker and invalidates its local references. Java callbacks use the environment
supplied by HotSpot. The CLI drops its bridge installation, including cached global refs,
while its guard is still live.

Creation is process-wide and serialized. A missing library can be corrected before a JNI
creation attempt. A second creation after successful startup, shutdown or a failed JNI
invocation returns `VmError::AlreadyStarted`. Argument encoding, library loading, JNI
startup, attachment and destruction expose typed errors. Calling `destroy` consumes the owner
and waits for Java's non-daemon threads. JNI global refs and raw VM handles carry no Rust
owner lifetime. The embedder must release them, stop callbacks and detach native daemon
workers before calling it. The H6 thread policy and the H2 bridge must preserve that contract.

## Image and module census

From the repository root, with Python 3.11+ and Temurin 25.0.5+8:

```bash
export JAVA_HOME=/opt/jdk25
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

The resulting 18-module image uses `--strip-debug --compress=zip-9 --no-header-files
--no-man-pages`. Sizes count regular-file bytes and exclude symlinks. Fabric Collective and
NeoForge carryon both ran on this image. A pack with additional reflective, service-provider
or native dependencies can add roots with `link.py --add-module NAME`; rerun its entrypoints
before distributing the image. Module selection also leaves H6's side-effect policy necessary.

## Profiles and archives

| `DECAF_JVM_PROFILE` | Options |
| --- | --- |
| `lowmem` | Serial GC, compact object headers, 16–512 MiB heap, 512 KiB stacks for JVM-created threads, 48 MiB code cache, C1 tier 1 |
| `throughput` | G1, 32–768 MiB heap, full tiered compilation |
| Unset | Existing HotSpot ergonomics |

Both profiles leave metaspace uncapped. The Rust worker stack is set by its native creator.
`DECAF_JVM_OPTS` appends whitespace-separated options for the CLI. Embedders can supply
individual strings directly through `VmConfig.options`.

Use the same runtime build, flags, ordered classpath, paths, jar contents and timestamps
during training and replay. Start with the runtime jar produced by `package-rt.sh`, then the
shim jar for the loader side, followed by the real library jars. Give each pack and profile a
separate archive. Cache invalidation should key on these inputs. Keep archives on the machine
whose runtime uses them.

```bash
libs=(scratch/libs/*.jar)
cp="scratch/build/rt.jar:scratch/build/shims-fabric.jar:$(IFS=:; echo "${libs[*]}")"
export DECAF_JVM_PROFILE=lowmem
"$rt/archive.sh" cds lowmem "$cp" scratch/lowmem.cds
"$rt/archive.sh" aot lowmem "$cp" scratch/lowmem.aot
bin=crates/decaf-hotspot/target/release/decaf-hotspot
DECAF_JVM_OPTS="-Xshare:on -XX:SharedArchiveFile=scratch/lowmem.cds" "$bin" bare --cp "$cp"
DECAF_JVM_OPTS="-XX:AOTMode=on -XX:AOTCache=scratch/lowmem.aot" "$bin" bare --cp "$cp"
```

The Java launcher trains with the application's loader. The trainer loads classes with
initialization disabled, including 12/12 runtime-jar classes and 1,108/1,108 Fabric shim
classes here. It reports optional linkage failures individually. AOT uses the JDK 25
one-step `AOTCacheOutput` workflow. Static CDS records `DumpLoadedClassList` and feeds it
to `-Xshare:dump`. Both publish a completed archive by rename. This avoids the spike's
zero-byte configuration from recording in a JNI-created VM. During embedded replay, the
measurement script requires sharing and verifies `decaf.rt.Driver` and Minecraft shim
classes have `source: shared objects file`. Both profiles reported `Using AOT-linked classes:
true`. Lowmem replay also loaded NeoForge shim classes from both archive types. AOT training
skipped three unlinked JOML classes and the generated `Matrix3x2fStack$$Impl` subclass.
They load on demand. Custom mod-loader classes are outside training.
Use strict flags for qualification. For opportunistic production use, choose HotSpot's
automatic sharing mode and record whether a cached startup actually occurred.
[HotSpot CDS controls](https://docs.oracle.com/en/java/javase/25/vm/class-data-sharing.html)

## Measurements

Temurin 25.0.5+8, Linux x64, agentbox standard-4 (4 vCPUs, 12 GiB), release harness, same
linked image throughout. Each cell is the median of three fresh processes. The baseline uses
the jlink output as built, with no generated base or application archive. Create time covers
the JNI invocation and library load. Empty RSS is the total process RSS just after creation.
Entrypoint time includes Rust jar parsing and seeding, VM creation, loading and running
Collective. Peak RSS is sampled through entrypoint completion.

| Profile | Archive | VM create (ms) | Empty RSS (MiB) | Entrypoint done (ms) | Peak RSS (MiB) | Archive (MiB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| lowmem | none | 45.89 | 33.62 | 389.37 | 92.37 | — |
| lowmem | CDS | 18.08 | 36.90 | 336.94 | 96.74 | 15.30 |
| lowmem | AOT | 30.40 | 40.14 | 320.74 | 97.47 | 15.18 |
| throughput | none | 49.66 | 37.22 | 490.77 | 115.07 | — |
| throughput | CDS | 19.74 | 39.12 | 390.92 | 118.10 | 14.36 |
| throughput | AOT | 38.04 | 43.39 | 398.09 | 118.66 | 14.52 |

Lowmem AOT saved 68.63 ms through the entrypoint and added 5.10 MiB to peak RSS. Lowmem CDS
saved 52.43 ms and added 4.37 MiB. These are single-process measurements with a warm
filesystem cache. Shared physical pages across multiple processes were **not measured**.

The spike's tick loop runs 3,000 ticks, 20 Collective listener invocations per tick and a
nominal 2 MiB of allocations per tick. It retains every 64th allocation in a 200,000-slot
ring. The GC log uses epoch timestamps to select completed stop-the-world pauses during the
loop, excluding setup and benchmark warmup. P99 uses nearest rank per process. With 35 G1
samples, p99 and max coincide.

| Profile | Pauses | GC p99 (ms) | GC max (ms) | Worst pause in all 3 (ms) | Tick p99 (ms) | Whole-run peak RSS (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lowmem | 1,373 | 0.363 | 1.048 | 1.149 | 0.834 | 198.48 |
| throughput | 35 | 3.394 | 3.394 | 4.770 | 1.748 | 565.92 |

To reproduce on agentbox, provide the corpus root containing `fabric/` and `neoforge/`
and use the spike's storage credentials for its libraries. Game-side runs use `unshare -rn`.

```bash
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH JAVA_HOME=/opt/jdk25
CORPUS=scratch/h1-corpus bash crates/decaf-hotspot/scripts/measure2.sh --vm-profiles
```

The script writes per-run JSON, GC and class-load logs, trainer output, the image and the
archives under the printed `scratch/vm-results.*` directory. It checks Collective's verdict,
registrations, unknown calls and failures across both profiles and all cache modes. Collective
reported `ran-hollow` with two existing unknown host calls (`MapColor.ICE` and `WATER`).
Carryon reported `ran-hollow` with six counted `ModConfigSpec.Builder` calls. VM configuration failures are
host startup errors and do not increment the mod's unknown-call counter.

## Provisioning machines without Java

The host can ship the linked runtime or use the following provisioning flow before loading
mods. The prototype is `scripts/runtime/provision.py` (Python 3.11.4+); H10 can implement its
contract in the mod's Rust host, avoiding a player-side Python dependency.

1. Prefer a compatible bundled image or an explicitly configured runtime. Otherwise look
   for a completed installation under `GAME_DATA/decaf/runtimes`. The cache key includes the
   platform-specific Temurin asset digest and the corpus module roots.
2. In offline mode, use an installed image or select the interpreter immediately.
3. When downloads are enabled, fetch the fixed Temurin **25.0.5+8 JDK** asset for the
   current OS and CPU. The JDK supplies jlink. The helper pins the Adoptium release URL,
   compressed byte count and SHA-256 for each platform. It verifies the entire asset
   before extraction and obtains no checksums or version selectors at installation time.
4. Unpack into a unique staging directory beside the destination, run the downloaded JDK's
   jlink with the census roots, smoke-test the new Java launcher, retain the linked image's
   legal notices and publish it by rename. Concurrent installations can reuse the winner.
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

| Platform | Pinned JDK download (bytes) | Download (MiB) | Linked image (MiB) |
| --- | ---: | ---: | ---: |
| Linux x64 | 141,341,188 | 134.79 | 63.50 |
| Windows x64 | 141,285,173 | 134.74 | not measured |
| macOS AArch64 | 136,446,056 | 130.13 | not measured |

Download lengths and SHA-256 values come from the publisher's release metadata. The Linux
asset was downloaded, verified and linked in agentbox. The helper's published image had
66,582,265 regular-file bytes, including its 256-byte completion marker. A network-isolated
second invocation reused it and the embedded VM started from it. Windows and macOS have
distinct native libraries and launchers. Their image sizes require those platform builds;
the Linux result does not estimate them. Temurin ships under GPLv2 with the Classpath
Exception for designated code. Preserve the bundled licenses, notices and corresponding-source
information when redistributing the image.
[Adoptium's pinned release and assets](https://github.com/adoptium/temurin25-binaries/releases/tag/jdk-25.0.5%2B8)

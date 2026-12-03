# HotSpot JDK boundaries

Decaf counts an unmodelled outside-world call and uses the interpreter's neutral result, or refuses the call
when the interpreter stops. The HotSpot mod loader applies this policy before it defines classes from a mod
or its nested jars. It uses the same `StdHost` count table and persistent virtual filesystem as the interpreter.

## Interpreter inventory and HotSpot behavior

| Surface | Interpreter | HotSpot |
|---|---|---|
| URLs, connections and DNS | `host_url.rs` models `URI.toURL` and basic URL observations. Opening a URL is counted. DNS and socket operations fall back to unknown calls. | `URI.toURL` uses the host's URL model and a handler with no network access. Connection operations and DNS count, including calls naming an inherited `URLConnection` member through a mod subclass. The no-arg `Socket` constructor can create an unbound object. Constructors that can connect or bind are refused. |
| HTTP | `http_client.rs` models request and client builders and client options. Requests and transfers such as `send` and `sendAsync` are separate. Transfer calls and unmodelled body factories count. | Request builders run on the JDK. The client builder makes an inert client with the modeled defaults and options. Transfers count without starting a selector thread. |
| Files | `invoke_io`, `host_path.rs`, `file_attributes.rs`, `files_copy.rs`, `files_move.rs` and `open_options.rs` model a persistent virtual filesystem. Relative paths use `/horizon/game`, and the config directory is `/horizon/game/config`. An outside path never names a real host file. Some outside observations count, such as reading an unseeded absolute path outside `/horizon`. | The interpreter answers whole-file text, line and byte reads, whole-file writes, common UTF-8 buffered readers and writers, directory listing, basic stats, creation and deletion, absolute and real paths, and common `File` methods. Byte and option arrays for writers are built in the interpreter so its open-option validation and VFS bounds apply. The bridge materializes loader config paths as Java `Path` values. Unsupported file operations count or are refused before a provider is called. |
| Resources and console | `StdHost` exposes explicitly seeded resources and byte streams. The host captures console writes in memory. | Resource lookups source their names and bytes from `StdHost`. Resource URLs use an inert handler. Direct reads of `System.out` and `System.err` reach the host console sink. |
| Processes | `ProcessBuilder.start` is counted. `Runtime.exec` ends with `MissingMethod` before starting a process. | An inert `ProcessBuilder` can be constructed. Starting a process counts and answers null. Direct `Runtime.exec` is refused. |
| Exit and halt | `System.exit` counts and returns void. `Runtime.halt` ends with `MissingMethod`. The `Runtime` host model treats shutdown-hook registration as a no-op. | Exit counts and returns, halt is refused, and shutdown-hook and other modeled `Runtime` calls use `StdHost`. |
| Environment and properties | `System.getenv` exposes the seeded environment, with an immutable map for the no-arg call. Properties come from the host or the live modeled `Properties` object. | Both environment accessors and both property lookups use seeded values. Mods sharing a loader see the same `Properties` object across VM threads. Process environment and JVM-global property mutation are outside the model. |
| Threads, executors, timers and futures | `parked_threads.rs` counts `Thread.start` without running the thread. `executors.rs` runs modeled tasks and one-shot scheduled work inline. A latch that would block, periodic jobs and `CompletableFuture` async operations count. An unmodelled `Timer` allocation can survive as an object with no worker. | `Thread.start` and async calls count. Supported factories and interface-typed calls on constructed pools run inline. The latch guard counts waits that would block. `Timer` construction is refused because the JDK constructor starts a worker immediately. |
| Sleep and time | `Thread.sleep` counts. `System.currentTimeMillis` returns the seeded value, which defaults to 0. `nanoTime` is elapsed real monotonic time from the host's own origin. `Instant.now` counts. | Sleep counts without waiting. The two `System` clocks call the host. `Instant.now` counts and answers null. |
| Randomness | `random_source.rs` models explicitly seeded `Random` draws and models the default seed with a seed uniquifier and monotonic time. Unsupported draws and secure-random factories count. | Explicitly seeded LCG draws use the JDK implementation. No-arg `Random` is initialized without ambient entropy and its unmodeled draws count. Unsupported draws and secure-random factories count. Secure-random constructors are refused. |
| Reflection and method handles | `host_reflect.rs`, `reflect_override.rs`, `jdk_reflect_proxy.rs` and `method_handles.rs` model local member resolution and access. Reflective `Runtime.exec` counts at `Method.invoke`. A direct handle lookup for it throws `NoSuchMethodException`. Shim internals and `Unsafe` are outside the interpreter's class universe. | Reflective execution, construction, field access and lookup are guarded. Reflection and handle lookup for `Runtime.exec` have the interpreter outcomes above. Reflection on a guarded JDK method counts at `Method.invoke`. The guards refuse access to shim and runtime internals and privileged reflection across the mod loader boundary. Local access checks remain on HotSpot. |
| Class definition and instrumentation | The interpreter runs classes from its class table. `Lookup.defineClass` counts and answers null. It does not expose a live JVM instrumentation service. | Lookup class definition counts. Loader class definition, instrumentation entry points, unsupported bootstraps, and raw dynamic constants and method-handle constants are refused. |
| Native libraries | `native_library.rs` ends the invocation with a named `NativeLibrary` error for `System.load`, `System.loadLibrary` and their `Runtime` counterparts. | The load is refused and logged before JNI loading. Mod classes declaring native methods are refused before definition. |

A JDK site without a modeled or audited operation counts by default. An unknown constructor gets a
counted refusal because it cannot safely produce a typed JVM object. The pass list is a conservative
projection of the interpreter's value and container models, including `jdk_string_builder.rs`,
`java_numbers.rs`, `jdk_model.rs`, `jdk_skeletons`, `host_optional.rs`, `jdk_base64.rs`, and
`stream_pipeline.rs`. Additional compatibility cases, including resource and provider lookup, are
covered by explicit policy entries. Operand-dependent interpreter limits and the full API surface
of the approved value families still need differential coverage.

The loader resolves declared members before inheriting a JDK rule. Ordinary mod calls keep their
targets. Protected direct invocations link through a typed `invokedynamic` site. For a virtual site
named on a JDK type, an actual mod or trusted-library override uses the JVM's normal virtual dispatch.
The classfile pass keeps line numbers. It drops local-variable tables in rewritten methods because
a refused constructor can make their slots unreachable. The loader routes method references through synthetic forwarders when necessary, preserving
the original target and bytecode offset in Decaf's lambda keys. Ordinary lambda bodies are transformed
along with their enclosing class. Refusals appear under `bridge_refusals`. Calls returning a counted
placeholder appear in `unknown_host_calls` under the interpreter's owner, name, and descriptor.

## Scope and remaining gaps

- The pass covers classes defined by `ModClassLoader`. Parent-loaded libraries, JDK internal calls and
  code transformed or generated outside that loader can perform operations that never visit these
  guards. The launcher supplies trusted jars only on the parent classpath. Any future Mixin or
  alternate-loader path must run the policy after its last bytecode transformation. The product
  isolation gate still needs operating-system restrictions.
- The VFS adapter covers common config operations. Stateful file stream and writer constructors,
  memory-mapped and provider-specific I/O, and the modeled copy, move and watch APIs need more bridge
  support. The direct `FileReader` divergence has a regression probe. Non-default buffered-writer
  options and edge cases such as malformed input may differ. Seeded resource streams carry the bytes,
  while some stream state and URL identity observations still differ. Host-side consumers of a changed Java `Properties` object still see the
  original host snapshot.
- The guards cover the listed entry points and common indirect access. The rest of the JDK and
  trusted dependency surface still needs an audit for filesystem, entropy, clocks, ambient settings
  and concurrency. Thread metadata, executor exceptions and chosen
  implementation classes can differ. The interpreter counts `CountDownLatch::countDown` when called
  through a method reference. On HotSpot that reference executes the modeled latch operation.
  Reflection can produce additional refusals when the interpreter
  would have modeled a JDK member.
- `Refused` extends Java `Error`. The Fabric and NeoForge stage wrappers check the refusal log after
  invocation, so a mod catch cannot convert a refused stage to success. Code in a catch-all handler
  can still run before the stage returns. Interpreter fatal errors cut execution off earlier.
- The interpreter can represent an unknown constructor with an inert object. HotSpot refuses constructors
  that could run outside-world code, including file-backed logging and formatting, JavaBeans and JFR.
  The probes explicitly preserve these refusal differences.
- H4 should take over the VFS and resource adapters when the shared model context is available. H8 can
  use the count table and refusal log to distinguish placeholder parity from deliberate early stops.

## Checks and measurements

The differential test compiles one probe jar and compares values and per-method count keys for 80
cases on the interpreter and HotSpot. It also checks recorded refusals
for host-only privilege boundaries, checks caught errors at the real stage boundary, verifies shared
properties and source line numbers, and compares both runtimes' captured console text. It uses inert
inputs for probes of the previously unlisted APIs. Both Rust tests passed under JDK 25.
Strict Clippy reports the nine inherited diagnostics in `main.rs` and `bridge.rs`. The H6 sources
report zero diagnostics. H1 remained separate from the integration branch.

The Collective Fabric entrypoint also ran under `unshare -rn` with the generated Fabric shims. It
reported `ran-hollow`, zero entrypoint failures and zero bridge refusals. Its three counted calls
were `URL.openConnection` once and the same two unknown `MapColor` fields as the spike.

```sh
cargo fmt --manifest-path crates/decaf-hotspot/Cargo.toml --check
# In agentbox standard-4 with JDK 25
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
export LD_LIBRARY_PATH=/opt/jdk25/lib/server
env -u RUST_MIN_STACK cargo clippy --manifest-path crates/decaf-hotspot/Cargo.toml --all-targets -- -D warnings
env -u RUST_MIN_STACK cargo test --manifest-path crates/decaf-hotspot/Cargo.toml
```

Temurin 25.0.5+8 on agentbox standard-4, median of three separate JVMs per loader.

| Measurement | Baseline at `360638f83` | With the sandbox pass |
|---|---:|---:|
| Eager transform of one Collective Fabric jar, 809 classes, ms per mod | 94.89 | 190.65 |
| Classes emitted by the transformer | 360 | 414 |
| Ordinary hot computation in a transformed mod method, ns per call | 3.58 | 3.36 |
| Concrete mod executor call, ns per call | 3.72 | 3.16 |

The eager pass added **95.75 ms per Collective jar**. The independent review measured **83.9 ms**
on the previous H6 revision. Both ordinary-call ranges overlapped in the current comparison.
The benchmark measures transformation with class bytes in memory. Cold JVM startup, full modpack
startup, and JDK-typed guarded invocation were not measured here.

For reproduction, put the read-only Collective 26.3.0-8.88 Fabric jar and the baseline Java loader
sources in `scratch/h6-benchmark/input`. Get the two sources with
`git show 360638f83:crates/decaf-hotspot/java/decaf/rt/ModClassLoader.java` and the same path ending
in `Lambdas.java`. Run the following in the agentbox with those inputs. `Bench` averages five
warmed transform passes per JVM, using a fresh loader for each pass. Each runtime probe measures a
12-million-call loop after four warmups. Both checksums were `554202021` in all six JVMs.

```sh
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
P=crates/decaf-hotspot
F=$P/java/decaf/rt/sandbox/fixtures
B=scratch/h6-benchmark
mkdir -p "$B"/{before,after,probe}
javac --release 25 -d "$B/after" "$P"/java/decaf/rt/*.java "$P"/java/decaf/rt/sandbox/*.java "$F"/Bench.java
javac --release 25 -cp "$B/after" -d "$B/before" "$B/input"/*.java
javac --release 25 -d "$B/probe" "$F"/Probe.java
for variants in 'before after' 'after before' 'before after'; do
    for variant in $variants; do
        java -Xms128m -Xmx512m -XX:+UseSerialGC -cp "$B/$variant:$B/after" decaf.rt.Bench \
            "$B/input/collective-h6.jar" "$P/facts/fabric.txt" "$B/probe"
    done
done
```

# HotSpot JDK boundaries

HotSpot runs in-memory JDK operations directly. Decaf models, counts or refuses calls that can reach the
outside world or read ambient state. The mod loader applies the policy before defining classes from a mod
or its nested jars. It uses the same `StdHost` count table and virtual filesystem as the interpreter.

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

## Package policy

`java.util` and its subpackages pass for in-memory work, including collections, locks and atomics,
functions, sequential streams, regex and checksums. `java.lang` passes for strings, boxing, math,
`Iterable`, `ThreadLocal`, records and enums. Exception constructors and value reflection such as
`Modifier` and `ParameterizedType` pass. `java.lang.ref`, `java.math`, `java.text` and `java.time`
pass for their in-memory operations. In-memory `java.io` carriers, heap byte buffers and a few typed
values from gated packages also pass. The gates below take precedence over package defaults.

| Gate | Reason |
|---|---|
| `java.lang.System`, `Runtime`, `ProcessBuilder`, `Process` and `ProcessHandle` | Environment and JVM state, native loading, process creation, and VM termination. |
| `java.lang.Thread`, `ThreadGroup`, `Object` monitors and `java.lang.ref.Cleaner` | Starting workers, waiting or interrupting, and scheduling cleanup. A thread object can be constructed without starting it. |
| `java.util.concurrent` and `java.util.stream` async entry points | Executors, fork/join, futures, parallel maps, arrays and streams can submit work or create workers. Modeled pools run inline and modeled parallel streams evaluate serially. |
| `java.util.Timer` and `TimerTask` | Timer construction and scheduling can start workers. |
| Ambient random, locale, time and charset entry points | Unseeded generators, secure entropy, UUIDs, defaults, `now` and system clocks can read machine state. |
| `ClassLoader`, class definition, `java.lang.instrument`, `java.lang.foreign`, `Unsafe` and JVM internals | Bytecode and native loading, privileged runtime access, and access to non-Java memory. |
| `java.lang.reflect` and `java.lang.invoke` privileged operations | Reflective execution, accessible members and handle lookups can reach gated APIs or shims. Pure metadata stays on the JDK. |
| `java.util.ServiceLoader` and `ResourceBundle` resolution | Discovery can load host providers or bundle classes. A mod-owned service discovers its local providers through the supplied mod jars. |
| File-backed `java.io`, `Scanner`, `Formatter`, ZIP and JAR APIs | File constructors, serialization, archive access and implicit ZIP entry timestamps can reach the host. |
| `java.nio.file` | Files, directory providers and real paths can reach the host filesystem. |
| `java.nio.channels` | Channels can open files or sockets, map memory, and perform asynchronous I/O. |
| `java.net` and `javax.net` | Socket, URL and DNS transports can access the network. |
| `java.net.http` | Requests can open connections and start selector threads. |
| `java.util.logging` | The logging manager can load configuration and handlers can open files or sockets. |
| `java.util.prefs` | Reads and writes persistent user or system preferences. |
| `java.beans` | Expressions, event handlers and decoders can invoke other APIs indirectly. |
| `java.awt` | Toolkit, desktop and display operations can reach host services. |
| `javax.imageio` | Image factories can discover providers, open streams or write files. |
| `javax.xml`, `org.w3c.dom` and `org.xml.sax` | Parsers and resolvers can fetch documents or external entities. |
| `jdk.jfr` | Recording touches VM state and can write to disk. |
| `java.lang.management` and `javax.management` | Management APIs expose host state and control JVM services. |
| `javax.script` | Engine discovery and evaluation can execute code through another runtime. |
| `java.rmi` | Remote lookup and invocation can open network connections. |
| `javax.naming` | Naming providers can perform remote lookups and load objects. |
| Other JDK packages | A new or unclassified package defaults to counting. An unmodeled constructor is refused because HotSpot needs a typed initialized object. |

The loader resolves declared members before inheriting a JDK rule. Ordinary mod calls keep their
targets. Protected direct invocations link through a typed `invokedynamic` site. A virtual site caches
the resolved target by receiver class. Frequently seen mod or trusted-library overrides get a direct
typed target so repeated calls avoid reflection, boxing and the bridge.
The classfile pass keeps line numbers. It drops local-variable tables in rewritten methods because
a refused constructor can make their slots unreachable. The loader routes method references through synthetic forwarders when necessary, preserving
the original target and bytecode offset in Decaf's lambda keys. Ordinary lambda bodies are transformed
along with their enclosing class. Refusals appear under `bridge_refusals`. Calls returning a counted
placeholder appear in `unknown_host_calls` under the interpreter's owner, name, and descriptor.

## Rewrite cache

Each loader memoizes the policy decision by symbolic owner, name, descriptor and invocation kind.
It checks inherited declarations only when the owner chain can reach a gated member. All loaders
share parsed platform class shapes. On a restart, the disk cache can serve both transformed classes
and decisions to pass a class through unchanged.

The cache validates the original class hash, the cache policy version, the JDK build, the facts
hash, and the class-resource hashes read for member, shim and stack-map resolution. Full-surface
facts include the matching shim fingerprint. Resource presence participates in the key, including
an absent type appearing on the classpath. An entry is published atomically and its payload is
checked before use. Changing the transformer policy requires bumping its cache version.

The default path is `~/.cache/decaf/hotspot/rewrites`. Set `-Ddecaf.rewrite.cache=/path` to choose
a trusted local directory or `-Ddecaf.rewrite.cache=off` to disable it. The cache stores executable
bytecode and must be writable only by the trusted launcher user. Missing, damaged and unreadable
entries fall back to rewriting.

## Scope and remaining gaps

- The pass covers classes defined by `ModClassLoader`. Parent-loaded libraries, JDK internal calls and
  code transformed or generated outside that loader can perform operations that never visit these
  guards. The launcher supplies trusted jars only on the parent classpath. Any future Mixin or
  alternate-loader path must run the policy after its last bytecode transformation. The product
  isolation gate still needs operating-system restrictions. In-memory call families may make
  indirect JDK calls to load default data, such as locale data in formatters. The package policy
  covers the explicit entry points listed above.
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
- `Logger.getLogger(String)` counts and returns null because the real global manager can load
  configured handlers. The interpreter can return a named inert logger. Constructors such as
  `java.awt.Color` also follow the package gate even when their arguments are all values.
- H4 should take over the VFS and resource adapters when the shared model context is available. H8 can
  use the count table and refusal log to distinguish placeholder parity from deliberate early stops.

## Checks and measurements

Strict Clippy reports zero diagnostics across the rebased crate. All Rust tests passed under
JDK 25. The Collective Fabric entrypoint ran under `unshare -rn` with the generated Fabric shims
and returned `ran-hollow`, with zero entrypoint failures and zero bridge refusals. Its three
counts were `URL.openConnection` once and the two existing unknown `MapColor` fields.

The differential test runs the original probe suite and a new mod-local provider case. It also
replays all 60 extra review probes. Of those, 41 match the interpreter, 18 are HotSpot-better and
one is gated. HotSpot-better means the JDK or model returns an exact usable answer with no count
where the interpreter counts or approximates. The `Files.list` and mod-local service probes have the
same answer on both runtimes. HotSpot avoids the interpreter's count for closing a virtual
directory snapshot or instantiating a mod-owned provider.

The static sweep of 40 Fabric and 20 NeoForge jars found **11,541 gated symbolic JDK invoke sites**.
The review reported 16,279 at the member-list revision and 6,866 before count-by-default. The new
count includes 3,971 modeled calls, 3,745 counted calls, 3,092 refused sites, 668 guarded calls and
65 initialization replacements. The count represents static sites. It excludes nested jars,
inherited calls named on mod classes, dynamic targets and execution frequency. The explicit AWT
gate accounts for 2,516 RGB/RGBA `Color` constructor sites.

```sh
cargo fmt --manifest-path crates/decaf-hotspot/Cargo.toml --check
# In agentbox standard-4 with JDK 25
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
export JAVA_HOME=/opt/jdk25 LD_LIBRARY_PATH=/opt/jdk25/lib/server
env -u RUST_MIN_STACK cargo clippy --manifest-path crates/decaf-hotspot/Cargo.toml --all-targets -- -D warnings
DECAF_H6_REVIEW=1 env -u RUST_MIN_STACK cargo test --manifest-path crates/decaf-hotspot/Cargo.toml -- --nocapture
```

The load benchmark uses Temurin 25.0.5+8 on agentbox standard-4. Each result is the median of
three fresh JVMs. Each JVM eagerly transforms all classes from one jar, with class bytes already
in memory. An empty cache measures transformation and publication. A warm cache serves all
classes, including unchanged ones. The cache-off column measures transformation alone.

| Mod | Classes | Cold cache, ms/mod | Warm cache, ms/mod | Cache off, ms/mod |
|---|---:|---:|---:|---:|
| Collective Fabric 26.3.0-8.88 | 809 | 944.39 | 197.94 | 608.81 |
| Xaero's Minimap NeoForge 26.3-26.6.2 | 662 | 827.31 | 186.08 | 548.80 |

The previous independent review measured about **87 ms of added transformation per mod** using
warmed iterations in the same JVM. The table reports absolute startup-phase time in fresh JVMs.
Populating the disk cache adds time to a first load. Cache reuse cuts the transform phase by about
two-thirds relative to running without the cache. These measurements exclude ZIP input reads,
class verification and full modpack startup.

In the same environment, the warmed 12-million-call loop measured 4.02 ns per JDK-interface call
on a mod receiver. The review measured about 210 ns before caching. The transformed ordinary
computation took 3.85 ns/call and the concrete mod executor took 3.78 ns/call. The earlier unguarded
baseline measured 3.58 and 3.72 ns/call for those two probes.

Set `COLLECTIVE`, `XAERO` and `CORPUS` to the two read-only jars and the 60-jar corpus root.
The following runs a single cold/warm pair for each mod, the call benchmark and the static
sweep. Use fresh cache paths and repeat three times for the medians.

```sh
P=crates/decaf-hotspot
F=$P/java/decaf/rt/sandbox/fixtures
mkdir -p scratch
B=$(mktemp -d scratch/h6-bench.XXXXXX)
mkdir -p "$B"/{rt,probe}
javac --release 25 -d "$B/rt" "$P"/java/decaf/rt/*.java "$P"/java/decaf/rt/sandbox/*.java "$F"/{CacheBench,Sweep}.java
javac --release 25 -d "$B/probe" "$F"/Probe.java
bench() {
    java -Xms128m -Xmx512m -XX:+UseSerialGC -Ddecaf.rewrite.cache="$1" -cp "$B/rt" decaf.rt.CacheBench "${@:2}"
}
for phase in cold warm; do
    bench "$B/collective" "$COLLECTIVE" "$P/facts/fabric.txt"
    bench "$B/xaero" "$XAERO" "$P/facts/neoforge.txt"
done
bench off "$COLLECTIVE" "$P/facts/fabric.txt" "$B/probe"
bench off "$XAERO" "$P/facts/neoforge.txt"
java -Xmx384m -cp "$B/rt" decaf.rt.sandbox.Sweep "$CORPUS"/{fabric,neoforge}/*.jar |
    awk -F '\t' '{ sites += $2 } END { print sites }'
```

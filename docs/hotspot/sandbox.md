# HotSpot JDK boundaries

HotSpot runs in-memory JDK operations directly. Decaf models, counts or refuses calls that can reach the
outside world or read ambient state, with the JVM clock exception below. The mod loader applies the
policy before defining classes from a mod
or its nested jars. It uses the same `StdHost` count table and virtual filesystem as the interpreter.

## Interpreter inventory and HotSpot behavior

| Surface | Interpreter | HotSpot |
|---|---|---|
| URLs, connections and DNS | `host_url.rs` models `URI.toURL` and basic URL observations. Opening a URL is counted. DNS and socket operations fall back to unknown calls. | `URI.toURL` uses the host's URL model and a handler with no network access. Connection operations and DNS count, including calls naming an inherited `URLConnection` member through a mod subclass, except in a process without a network (below). The no-arg `Socket` constructor can create an unbound object. In a process without a network `new ServerSocket(0)` binds a real port (see "Ephemeral ports"). Other constructors that can connect or bind are refused. A `jar:` connection over a selected mod archive answers its manifest (fabric.md). |
| HTTP | `http_client.rs` models request and client builders and client options. Requests and transfers such as `send` and `sendAsync` are separate. Transfer calls and unmodelled body factories count. | Request builders run on the JDK. The client builder makes an inert client with the modeled defaults and options. Transfers count without starting a selector thread. |
| Files | `invoke_io`, `host_path.rs`, `file_attributes.rs`, `files_copy.rs`, `files_move.rs` and `open_options.rs` model a persistent virtual filesystem. Relative paths use `/horizon/game`, and the config directory is `/horizon/game/config`. An outside path never names a real host file. Some outside observations count, such as reading an unseeded absolute path outside `/horizon`. | The interpreter answers whole-file text, line and byte reads, whole-file writes, common UTF-8 buffered readers and writers, directory listing, basic stats, creation and deletion, absolute and real paths, and common `File` methods. Byte and option arrays for writers are built in the interpreter so its open-option validation and VFS bounds apply. The bridge materializes loader config paths as Java `Path` values. `FileOutputStream`, `FileInputStream`, `FileWriter`, `FileReader`, `Files.newOutputStream` and `Files.newInputStream` are answered by the session's own stream model (see "File streams"). Unsupported file operations count or are refused before a provider is called. |
| Resources and console | `StdHost` exposes explicitly seeded resources and byte streams. The host captures console writes in memory. | On a Fabric launch a mod's `getResource`, `getResourceAsStream` and `getResources` answer as Knot does or are counted ("Resources a mod asks its loader for"). Elsewhere resource lookups source their names and bytes from `StdHost`. Direct reads of `System.out` and `System.err` reach the host console sink. |
| Processes | `ProcessBuilder.start` is counted. `Runtime.exec` ends with `MissingMethod` before starting a process. | An inert `ProcessBuilder` can be constructed. Starting a process counts and answers null. Direct `Runtime.exec` is refused. |
| Exit, halt and runtime queries | `System.exit` counts and returns void. `Runtime.halt` ends with `MissingMethod`. The `Runtime` host model treats shutdown-hook registration as a no-op, answers `availableProcessors`, and counts `freeMemory`/`totalMemory`/`maxMemory` (no Java heap). | Exit counts and returns, halt is refused, and shutdown-hook and other modeled `Runtime` calls use `StdHost`. `Runtime.maxMemory()` answers the recorded heap limit on a declared launch and is counted on any other; `freeMemory()` and `totalMemory()` remain counted (GC timing and Decaf's own allocations). |
| Environment and properties | `System.getenv` exposes the seeded environment, with an immutable map for the no-arg call. Properties come from the host or the live modeled `Properties` object. | Both environment accessors and property lookups use a per-launch overlay seeded from `StdHost` (see "System properties"). Mod-owned writes via `System.setProperty`, `System.clearProperty`, `System.setProperties(null)` (when untainted), and the live `System.getProperties()` object are visible to `System.getProperty`, `Boolean.getBoolean`, `Integer.getInteger`, and `Long.getLong` within the same launch without touching Decaf's own `java.lang.System.props`. Writes to reserved JDK/library/game/Decaf keys and non-null `System.setProperties(custom)` stay counted and taint affected reads. |
| Threads, executors, timers and futures | `parked_threads.rs` counts `Thread.start` without running the thread. `executors.rs` runs modeled tasks and one-shot scheduled work inline. A latch that would block, periodic jobs and `CompletableFuture` async operations count. An unmodelled `Timer` allocation can survive as an object with no worker. | Tagged platform threads, supervised pools and supported future callbacks run on the JDK under [thread supervision](threads.md). Untimed blocking observations import completed work. Timed waits count and polling before observation counts. Named daemon timers use the supervised JDK worker. Each periodic submission counts. |
| Sleep and time | `Thread.sleep` counts. `System.currentTimeMillis` returns the seeded value, which defaults to 0. `nanoTime` is elapsed real monotonic time from the host's own origin. `Instant.now` counts. | The JDK performs sleep and monitor waits. The two `System` clocks and `Instant.now()` use the running JVM. See “JVM clocks”. |
| Randomness | `random_source.rs` models explicitly seeded `Random` draws and models the default seed with a seed uniquifier and monotonic time. Unsupported draws and secure-random factories count. | Explicitly seeded LCG draws use the JDK implementation. No-arg `Random` is initialized without ambient entropy and its unmodeled draws count. Unsupported draws and secure-random factories count. `new SecureRandom()` and its draws use the JDK (see "Secure randomness"). Other secure-random constructors are refused. |
| Reflection and method handles | `host_reflect.rs`, `reflect_override.rs`, `jdk_reflect_proxy.rs` and `method_handles.rs` model local member resolution and access. Reflective `Runtime.exec` counts at `Method.invoke`. A direct handle lookup for it throws `NoSuchMethodException`. Shim internals and `Unsafe` are outside the interpreter's class universe. | Reflective execution, construction, field access and lookup are guarded. Reflection on `Runtime.exec` has the interpreter outcome above. A handle lookup (`findVirtual`, `findStatic`, `findConstructor`, the field getters and setters, `findSpecial`, `bind`, `unreflect*`) for a JDK member that does not pass is refused, naming the member. Since realpack-r10 that includes `findVirtual` and `findStatic`, which used to throw the interpreter's `NoSuchMethodException`. Real Java returns the handle for a member that exists, so a mod that caught the exception ran on a wrong answer. A lookup of a member absent from a passing class still runs the JDK's own lookup and throws its `NoSuchMethodException`. In a class that does not pass, an absent member is refused, not answered. Reflection on a guarded JDK method counts at `Method.invoke`. The guards refuse access to shim and runtime internals and privileged reflection across the mod loader boundary. Local access checks remain on HotSpot. |
| Class definition and instrumentation | The interpreter runs classes from its class table. `Lookup.defineClass` counts and answers null. It does not expose a live JVM instrumentation service. | Lookup class definition counts. Loader class definition, instrumentation entry points, unsupported bootstraps, and raw dynamic constants and method-handle constants are refused. |
| Native libraries | `native_library.rs` ends the invocation with a named `NativeLibrary` error for `System.load`, `System.loadLibrary` and their `Runtime` counterparts. | The load is refused and logged before JNI loading. Mod classes declaring native methods are refused before definition. |

## Inline executor limits

A simulated service cannot supply a real pool's name, configuration or identity.
String conversion and class observations count and refuse. A cast of the simulated
service to `ThreadPoolExecutor` counts and refuses at the cast, before any code
can use a substitute pool. A real `ThreadPoolExecutor` keeps its own timeout flags.

The inline scheduler has no timer. A positive one-shot delay counts and refuses
without running the task early or producing a completed future. The service
remembers the omitted work if the caller catches the refusal. Nonpositive delays
keep the inline path. These rules apply only to simulated executors.

## JVM clocks

HotSpot mods share the game's JVM, including its wall clock, monotonic origin and default
time zone. Direct calls, reflective invocations, method handles and method references use
the original Java implementation for these reads, with no bridge count or injected time.

- `System.currentTimeMillis()` reads epoch milliseconds. `System.nanoTime()` keeps the
  running VM's arbitrary origin so durations can span mod and library calls.
- `new java.util.Date()` records the same clock as `System.currentTimeMillis()`.
- `Instant.now()`, `Clock.systemUTC()` and `Clock.systemDefaultZone()` use the JDK clock.
- `TimeZone.getDefault()` and `ZoneId.systemDefault()` see the VM's current default.
- `LocalDateTime`, `LocalDate`, `LocalTime`, `ZonedDateTime` and `OffsetDateTime` use Java's
  `now()`, `now(ZoneId)` and `now(Clock)`. A supplied clock controls the instant and zone.
  Its methods execute normally, including exceptions and effects from mod code.

These answers can vary between launches. The interpreter keeps its seeded milliseconds
and independent elapsed-time origin. Changing the default zone, sleeping and scheduling
work retain their own policies.

## Ephemeral ports

In a process without a network (below), `new ServerSocket(0)` runs on the JDK. It asks the kernel for a
free port, as the game's JVM would, and the port really is bound until the socket is closed. The number
differs on every launch of the game too. `getLocalPort()`, `isBound()`, `isClosed()` and `close()` run on
that socket. The report's `random_sources` names each one (see "Random sources").

- With a network it refuses. The socket would listen on every address of the machine, so anyone who
  reaches the machine could connect to it.
- Any other port refuses. Whether it is free depends on what the game and its host have bound.
- A mod subclass refuses, as does `new ServerSocket(0)` inside one.
- `accept`, options, channels, addresses and every other member count. Nothing accepts or connects for a
  mod. A peer that finds the port waits in the kernel's backlog.
- A library's own use stays gated, since its constructor call isn't rewritten (`LibraryGen`).

## Secure randomness

`new SecureRandom()`, `nextBytes`, `nextInt`, `nextLong`, `nextBoolean`, `nextFloat` and `nextDouble` run
on the JDK, also through a `Random` reference. The generator reads the kernel source the game's JVM would
read, and no draw can be predicted there, so there is no other value to compare with. A report that prints
such a value differs between launches, as it does on real Fabric. `random_sources` names each generator.

`setSeed` counts: the JDK may write the seed back to the device. A supplied seed, a named algorithm, a
provider, `getInstanceStrong`, `getAlgorithm` and mod subclasses stay counted or refused.

## Random sources

An ephemeral port, a `new SecureRandom()` and a `UUID.randomUUID()` are exact answers, so nothing counts
them, but each value differs in every launch and can end up in a registered name or a file. The report's
`random_sources` lists every use: `source` (the member), `by` (the stage and class of the entrypoint, or
`mod-thread <mod> (<stage>)`) and `uses`. When two launches differ, start there. The mod gets the same
value it got before. Nothing follows the value further, so a row does not say that it reached anything.

`timing_dependent` is the other list of that kind. Some answers hold only while no call was counted or
refused since: a `Vec3`'s numbers, a `putInt` into a mod's own tag, a temporary file. A mod thread's call
counts too, and when it comes is chance. Such an answer is then lost, which is loud, but the next launch
may keep it. Each row has `lost` (what was asked), `by`, `because_of` (the thread's call) and `times`. A
launch with no row lost none of these three. See [threads](threads.md), 7.8.

## Package policy

`java.util` and its subpackages pass for in-memory work, including collections, locks and atomics,
functions, sequential streams, regex and checksums. `java.lang` passes for strings, boxing, math,
`Iterable`, `ThreadLocal`, records and enums. Exception constructors and value reflection such as
`Modifier` and `ParameterizedType` pass. `java.lang.ref`, `java.math`, `java.text` and `java.time`
pass for their in-memory operations. In-memory `java.io` carriers, heap byte buffers and a few typed
values from gated packages also pass. Other value families that need no host state pass too:
`java.awt.Color`, `java.awt.geom`, `BufferedImage` with `Raster` and `DataBuffer`, the typed NIO
buffers with `ByteOrder`, `DataInput` and `DataOutput`, the methods of `java.io` exceptions,
`MessageDigest`, seeded `SplittableRandom`, the `Date` getters, `AccessController.doPrivileged`
(which runs its action), `Thread.isInterrupted`, `isAlive` and `holdsLock`,
`System.identityHashCode`, and the `ScheduledThreadPoolExecutor` constructor. Its scheduling
methods still count. `Throwable.printStackTrace()` writes to the console sink. `Properties`
passes except `loadFromXML` and (fileio round 11b) `store` and `save`: JDK 25's `store` writes
`#` and `new Date().toString()`, the host's clock in the host's time zone, unless
`java.properties.date` is set. `Date#toString` and the interpreter's `store`
remain counted, so HotSpot counts `store` too. Setting
`java.properties.date` would make the bytes fixed but not a real launch's (which carries the
launch's time), so it would trade one wrong answer for another. `storeToXML` writes no date and
stays the JDK's own. The gates below take precedence over package defaults.

### Caller names during static initialization

Some logger constructors scan the current thread's trace solely to append the
first caller's class name. `InitializerCaller` recognizes one exact private
helper after weaving. It checks the loop, branches, exclusions and return
value and requires the constructor to pass the result directly into
`StringBuilder.append(String)`. A local store, a handler or an altered filter
keeps the ordinary stack-trace policy.

The rewrite also checks the live call site on the dispatch thread. It recognizes
Mixin plugin class loading and dispatch of a class-only Fabric server entrypoint
using the default adapter. The latter requires the actual declaration and loader
and both class definitions must belong solely to the declaring provider. A stage
name alone cannot select either path.

The helper, its own no-argument constructor and a different
class's static initializer must be consecutive frames in the same mod loader.
The guard checks for hidden frames and truncated or disabled traces. It returns
only the class name, preserving the usual scheduling check for pending virtual
file writes. All misses take the original counted path. This gives no permission
to start a worker or to read a directory after file state becomes unknown.

### Thread text in formatters

Thread text can expose the JVM's numeric thread ID. Rewritten formatting calls
and reflective invocation guard conversions before later callbacks can see
the text. Supported mutable destinations remain live during formatting.

With nonempty argument arrays, mutable `MessageFormat` counts and refuses
subclasses, custom `FieldPosition` callbacks, explicit subformats (including
ones installed during conversion), and more than 64 arguments or format
elements. For Log4j's `ParameterizedMessage`, the guard inspects the trusted
implementation's arguments. It conservatively rejects inherited base methods
on subclasses, more than 64 arguments, recursive containers, JDK thread text
and arguments that could invoke callbacks before the last slot. This can
refuse an unused argument. A final observer can still read the real builder.
These checks cover the supported formatting paths. Custom formatters may
perform conversions outside those paths.

### Inline executor identity

Modeled pool tasks run on the dispatch thread until real starts are enabled.
Inside a task, `Thread.currentThread`, `Thread.holdsLock` and thread-local
`get`, `set` and `remove` count. This includes method references, nested
tasks and synchronous callbacks invoked by the task. The guard ends when
the outermost task returns or throws. A task that captured the dispatch
thread cannot silently rename it or replace its handler. A child constructed
there has no known inherited daemon status. Accessing that status counts.
Thread-local reads can skip an initializer, so they can invalidate file answers.

The guard covers rewritten calls and the library paths identified below.
An inline task still shares the caller's physical stack and Java monitors.
Implicit JVM behavior such as copying inheritable thread locals when a
thread is constructed, custom logging providers, and callbacks scheduled
outside the synchronous task can have additional effects. This is a limit
of inline execution. The guard does not simulate a separate worker.

| Gate | Reason |
|---|---|
| `java.lang.System`, `Runtime`, `ProcessBuilder`, `Process` and `ProcessHandle` | Environment and JVM state, native loading, process creation, and VM termination. |
| `java.lang.Thread`, `ThreadGroup`, `Object` monitors and `java.lang.ref.Cleaner` | Starting workers, waiting or interrupting, and scheduling cleanup. A thread object can be constructed without starting it. |
| `java.util.concurrent` and `java.util.stream` async entry points | Executors, fork/join, futures, parallel maps, arrays and streams can submit work or create workers. Registered executors run supervised tasks. Parallel streams evaluate serially. Unsupported submissions count. |
| `java.util.Timer` and `TimerTask` | Only an exact `Timer(String, true)` may start a worker. Supervision binds the private JDK 25 thread before any submission. Same-origin periodic schedules with a long delay and period use the original task. Other constructors and schedules are refused. |
| Ambient random, time and charset entry points | Unseeded generators, secure entropy outside "Secure randomness" and clock factories outside “JVM clocks” can read machine state. Locale and timezone defaults pass as described in “Locale and timezone”. |
| `ClassLoader`, class definition, `java.lang.instrument`, `java.lang.foreign`, `Unsafe` and JVM internals | Bytecode and native loading, privileged runtime access, and access to non-Java memory. |
| `java.lang.reflect` and `java.lang.invoke` privileged operations | Reflective execution, accessible members and handle lookups can reach gated APIs or shims. Pure metadata stays on the JDK. |
| `java.util.ServiceLoader` and `ResourceBundle` resolution | Discovery can load host providers or bundle classes. A mod-owned service discovers its local providers through the supplied mod jars. |
| File-backed `java.io`, `Scanner`, `Formatter`, ZIP and JAR APIs | File constructors, serialization, archive access and implicit ZIP entry timestamps can reach the host. |
| `java.nio.file` | Files, directory providers and real paths can reach the host filesystem. The JDK can construct, convert, compare and format immutable `FileTime` values from supplied arguments. Reading or setting a file's timestamps remains subject to the file rules. |
| `java.nio.channels` | Channels can open files or sockets, map memory, and perform asynchronous I/O. |
| `java.net` and `javax.net` | Socket, URL and DNS transports can access the network. An ephemeral port may be bound only without a network. See "Host names". |
| `java.net.http` | Requests can open connections and start selector threads. |
| `java.util.logging` | The manager can load configuration and its handlers can open files or sockets. See "Logging". |
| `java.util.prefs` | Reads and writes persistent user or system preferences. |
| `java.beans` | Expressions, event handlers and decoders can invoke other APIs indirectly. |
| `java.awt` | Toolkit, desktop and display operations can reach host services. The JVM runs with `-Djava.awt.headless=true`. `BufferedImage.getGraphics` and `createGraphics` count. |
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
H7 adversarial round (details in `mixin.md`, "The sandbox around Mixin"): a call through a mod-declared
abstract or interface method selects its target in the receiver's class, which may be a JDK method
(`class W extends Thread implements Startable`, then `((Startable) w).start()`). When some gated JDK
method has that name and descriptor (`GatedMembers`, generated from this policy by
`fixtures/GatedGen.java`), the call links as a SELECT site, which gives each receiver class the
selected JDK method's own action. The trusted parent libraries (sponge-mixin, MixinExtras, ASM) have
their own rules in `LibraryPolicy`, and the boundary never runs a library method directly where it
would not run a JDK one.
The classfile pass keeps line numbers. It drops local-variable tables in rewritten methods because
a refused constructor can make their slots unreachable. The loader routes method references through synthetic forwarders when necessary, preserving
the original target and bytecode offset in Decaf's lambda keys. Ordinary lambda bodies are transformed
along with their enclosing class. Refusals appear under `bridge_refusals`. Calls returning a counted
placeholder appear in `unknown_host_calls` under the interpreter's owner, name, and descriptor.

## Logging

`Logger.getLogger(String)` returns the real logger, so a mod's log lines reach the player. Before
the first mod class loads, trusted loader code resets the `LogManager` with an empty configuration
and installs one root handler. Its output is `Boundary.console(true)`, the host console sink, and
never the process's own stderr. The JVM options reject inherited `java.util.logging.*` system
properties, so no mod or environment can select another configuration file or class. The handler's
`ErrorManager` is Decaf's too (realpack-r5b). A failing record, such as a throwable whose
`toString` throws inside the formatter, is reported to it, and the JDK's default one would print
`java.util.logging.ErrorManager: 5` and the stack trace to the process's real stderr. Decaf's prints
the same report once to `Boundary.console(true)` and drops anything that fails while reporting
(`tests/mixin.rs`, `a_failing_log_record_prints_nothing`).

A handler the mod makes gets one too (realpack-r6, `JulErrors`). A mod can only build a handler
through `Handler.<init>` or `StreamHandler.<init>`: every other JDK handler's constructor is counted or
refused, and so is `ErrorManager`'s. Those two constructors are INIT sites. The rewrite constructs as
written, then passes the new handler to `JulErrors.contain`, before anything else in the mod's
constructor runs. That installs a contained manager and records the handler in an identity set that
holds it weakly. A subclass that overrides `setErrorManager` is refused there, because calling the
override would run mod code and need not install the manager. This covers a mod subclass's own
`reportError`, and the JDK's own paths through a mod's `StreamHandler`: a formatter failure inside
`Logger.log` and a failed `flush` or `close`. The JDK's handler constructors call `setLevel`,
`setFilter`, `setFormatter`, `setEncoding` and `setOutputStream` virtually, so a subclass's override
runs while the handler still holds the JDK's manager. So every member that can reach a handler's
manager is a GUARD site, and it is refused on a handler `JulErrors` has not contained, which is only
ever that constructor window. These members are `reportError`, `get`/`setErrorManager`, `publish`,
`flush`, `close`, `setOutputStream`, `setEncoding`, and `Logger.addHandler` of such a handler.
Reflection on these members counts, as it does for every gated member. Tests:
`a_mod_jul_handler_reports_to_the_contained_stderr` and
`a_report_from_a_jul_handler_constructor_is_refused` in `tests/mixin.rs`.

`System.getLogger(String)` passes too (realpack-r5). The JDK answers it in the mod's own frame, so
the caller's module picks the logger, as it does for a mod on the real server. No library of
Minecraft 26.3 ships a `System.LoggerFinder` provider, and mods are not on the system class loader,
so the default finder serves it: `LoggingProviderImpl$JULWrapper` over the `java.util.logging`
logger of that name, a new wrapper per call. Its records reach the root handler above, never the
process's stderr (`tests/mixin.rs`, `system_get_logger_is_the_jdks_and_prints_nothing`).
`System.getLogger(String, ResourceBundle)` counts, because it loads a bundle.

| `java.util.logging` member | Behavior |
|---|---|
| `Logger`, except the two rows below | Pass. |
| `Logger.getLogger(String, String)`, `Logger.getAnonymousLogger(String)`, `Logger.setResourceBundle` | Count: they load a resource bundle. |
| `Level`, `Handler`, `StreamHandler`, `Filter` | Pass. A handler's stream is whatever the mod supplies. |
| `LogManager.readConfiguration`, `updateConfiguration`, `reset` | Count, without touching the trusted configuration. |
| `LogRecord.getMillis`, `getInstant`, `getSequenceNumber`, `getThreadID`, `getLongThreadID` | Count: clocks and thread identity. |
| `SimpleFormatter.format` | Count, because it reads the clock. The root handler has its own formatter. |
| `FileHandler`, `SocketHandler` | Refused. |
| Anything else in the package | Count; constructors are refused. |

## Locale and timezone

`Locale.getDefault()` and `TimeZone.getDefault()` pass, and so do the JDK operations that use them
implicitly, such as `String.format` and `DateFormat`. The player's real locale and timezone are the
true answer, where the interpreter counts these calls and (since #705) refuses any use of the unknown value it
returns, such as the probe's `== null` check. This is a
deliberate HotSpot-better difference. `Locale.setDefault` and `TimeZone.setDefault` count. Nothing
in production pins either value; the parity harness pins them only to compare the two runtimes.

## Counted numbers that are only compared

A counted call that answers a number answers `0`, and nothing marks it. So two rules stop answering
once one was counted: the coordinates of a mod's `Vec3` (`bridge/vec3_values.rs`) and an `int` in its
own tag (`bridge/own_tag_ints.rs`). A mod thread can count one at any time, and then whether another
mod is answered depends on which came first.

`Math.random()` is left out of those rules where `decaf.rt.ComparedNumbers` proves from the bytecode
that the number leaves the method only as a branch: it may be multiplied by locals, it goes to one
local, and every load of that local is an operand of `dcmpl` or `dcmpg`. The call is still counted.
Cicada's `Weighted.chooseWeighted` is such a method, on its own thread. Every other use keeps the
old rule.

## Counted placeholders after #705 (main merge, 2026-12-04)

On `main` the interpreter answers a counted reference call with an unknown value and refuses any use of it. The sandbox
still hands Java the neutral answer it computes for a counted gated call (`null`, an empty collection or array). In
`mod_boundary_matches_interpreter_and_blocks_privileged_calls`, 24 probes now differ: HotSpot gives the same answer as
before, and the interpreter refuses, naming the counted call. Both count the same calls. `REFUSED_SINCE_705` in the
test lists the 24 probes. JDK 25 gives none of those answers; they are the gap the 2026-12-04 placeholder decision in
`README.md` leaves for the next H2/H6 wave. A model answer that is itself an unknown value (`outsideRead`, which reads
a file outside the game directory) is refused at return with `UnknownValueUsed`.

## Files

Round 4 of the file-model review replaced every per-path rule with five coarse ones; round 5
turned the epoch's deny-list into an allow-list; round 6 made "JDK data" an exact-class list and
added the option and wrapper-chain rules (6 and 4). This section is the source of truth: the
interpreter (`Runtime::io_unknown_file_gate`, `io_epoch.rs`) and HotSpot
(`HostContext::stream_verdict`, `Boundary.operandTier`, the `count`, `model` and `io` natives)
apply the same rules, and anything they do not answer under them is counted.

These rules cover the modelled (default) file system. Since realpack-r7, HotSpot also answers one other kind of path: a jar
mod's root and the paths under it, which are a read-only JDK zip file system over the mod's own jar (since realpack-r8 a
Jar-in-Jar mod's too, and the archive is a one-file read-only `JarFiles` path that prints the jar's place in the presented
`/horizon` install, never a host path). A `Files` or `Path` call whose path operands are all such paths is the JDK's own
call. It never reaches the model or its epoch. Since realpack-r9 that is an allow-list of exact `Files` members whose
answers depend on no host clock, time zone or locale (content reads, existence and type tests, `size`, name listings, and
the changes, which throw); every other `Files` member naming a jar path is counted, times and attributes included.
`Files.getFileStore`, the file system's `provider`, `getFileStores`, and `close` stay counted because each would reach a host path.
Selected Fabric mod classes expose their presented archive URLs through the protection domain and
resource lookups. Unmapped domains remain counted or refused.
The String URL constructor accepts a selected archive's exact manifest URL. Its `openStream`
uses the loader's private table of known archive entries. No mod path is resolved on the host.
Other String URL constructions refuse. Other streams and connections remain counted. The presented install's own files (`/horizon/game/mods/<file>.jar`, `/horizon/game/.fabric/**`) are
marked unknown in the default model, so calls on them are counted. See
[fabric.md](fabric.md), "Mod roots".

1. **The epoch.** By default a counted call makes the whole modelled file system unknown (one
   `?unknown-path:/` row, `Runtime::io_set_epoch`, persisted with the files), unless it is on
   the file-inert allow-list (`io_epoch::file_inert_tier`). From then on every file call is
   counted; only `close` still answers. A call refused at its return was counted first, so it
   sets the epoch too. The allow-list is one definition both runtimes use; an entry names a
   member and the richest *operand tier* it stays inert with, receiver included
   (`io_epoch::OperandTier`):
   - **Pure**: primitives, boxes, `null`, plain `String`s.
   - **JDK data**: also values whose runtime class is *exactly* one of
     `io_epoch::JDK_DATA_CLASSES` (round 6: the option and attribute enums, the JDK charsets,
     `java.io.File`, `URI`, `UnixPath`, `ZipPath`, `FileTime`, the Unix attribute snapshots
     and owner, the Linux watch service, its keys and events), and arrays of these or of
     primitives. The list is the one source both runtimes read (HotSpot through the
     `jdkDataClasses` native); neither decides from a loader or a package. The interpreter's
     shared empty array (`<class>#empty`, matched by its key) is JDK data too (realpack-r13).
     It is never a mod's own allocation (every `new X[n]` gets its own `<class>#N` key). It is
     the stand-in for an unmodelled or counted call's array result, which may stand for a
     non-empty array, and HotSpot's file model passes one for every option array a `Files`
     member takes. That is sound because the tier matters only for the read-only members of
     the allow-list. A stand-in from a counted call that is not inert already set the epoch.
     The inert producers return only arrays of pure or JDK-data values. HotSpot's option
     stand-in is only ever JDK constants (`Models`/`FileStreams` refuse any other option, and
     `Boundary.optionsAllowed` makes a mod's option array Other). Widening the allow-list to a
     member that returns mod objects in an array means re-checking this (`io_operand_tier`).
     Before r13 it was Other, so a counted `Files.exists` outside the roots set the epoch
     inside the model's own run, and that mark leaked back to HotSpot. A subclass, a
     `Proxy`, a hidden class or a mod's class is Other, and so is a *receiver* of that kind:
     a mod's subclass of `FileInputStream`, `StringReader` or `File` counts every call (the
     interpreter also counts a mod object passed where a `File` is taken). As a receiver of a
     read, the interpreter also takes a stream the model built itself over a file or a text.
   - **Other**: anything else (a lambda or functional interface, a `Runnable`, `Callable` or
     `Thread`, a mod type, a JDK stream that may wrap a mod's, a collection). Only an
     explicit rule for the operation can establish that it is file-inert.

   The entries:
   - A. the `final` value classes of `pure_jdk.rs` (boxes, `Math`, `StrictMath`, `String`,
     `MathContext`, `RoundingMode`, the `java.time` values, `UUID`), at Pure;
   - B. members that only read the file system (`io_epoch::read_only_file_member`: stats,
     whole-file reads, listings, `toRealPath`) and the read-only opens `FileInputStream(..)` and
     `FileReader(..)`, at JDK data (a callback operand, as in `Files.find` or
     `listFiles(FileFilter)`, is Other, so those fall out);
   - C. watch services and attribute snapshots, at JDK data;
   - D. the read side (`read*`, `skip*`, `available`, `ready`, `mark`, `reset`, `close`) of
     `InputStream`, `FileInputStream`, `BufferedInputStream`, `Reader`, `FileReader`,
     `InputStreamReader`, `BufferedReader`, `StringReader`, and E. `Scanner`'s reads, at JDK
     data: only the interpreter's model-built streams qualify as receivers.
   - F. (realpack-r17) Mixin's `MixinService.getService()`, by exact owner, name and
     descriptor, at Pure. In the sponge-mixin Fabric Loader 0.20.1 ships it is
     `getInstance().getServiceInstance()`: the static singleton's `service` field, built by
     `initService` (a `ServiceLoader` lookup) only while the field is null, and Knot runs
     `MixinBootstrap.init` before any config plugin. A plugin calling it to reach the bytecode
     provider used to set the epoch in the interpreter's run of that jar's plugins. A jar that
     ships its own `MixinService` is a jar owner and still sets the epoch.
   - G. Thread identity and protocol observations listed in
     `io_epoch::thread_protocol_file_inert` (M19). Supervision can also count an
     observation of work that ran. Skipping `Thread.start` or an executor submission
     can omit the body's file effects, so neither qualifies on that basis.
   - H. `java/lang/Runtime#maxMemory()J`, up to JDK data. JDK 25's
     `java.lang.Runtime` is final. This native instance method queries the VM's
     heap limit without operands, an overridable receiver, a callback or a
     collection request. HotSpot's `model` native records the count at JDK data.
     The limit depends on the launch and stays counted, except on a declared
     launch, which records it and answers it (M1). This rule leaves any
     earlier marks in place and gives no exemption to `System.gc()`.

   **When can a count affect fewer paths?** At the operation itself, establish the
   actual implementation and bound the union of possible writes on every reachable
   path, including class initialization, exceptions, callbacks and deferred work.
   Check the defining loader, operands and live state that the proof depends on.
   Account for aliases, directory creation up to missing parents, both ends of a
   rename, open streams and watch events. A skipped callback with unbounded reach
   leaves the root unknown, even if none of its arguments is a path.

   Keep the count. If only a known file's contents can differ, mark
   `?unknown-file:<path>` (the guarded `Properties.store` case below). If existence
   or type can differ, cover each affected subtree with `?unknown-path:<path>`.
   A listing must consider affected descendants. Preserve all earlier marks.
   Leaving a path known requires proof that every possible effect is disjoint
   from the observation. If the proof is missing, use the ordinary root mark.

   **Counted game methods.** The optional [server analysis](fabric.md#game-method-file-effects)
   admits only exact owner, name and descriptor triples with a closed bytecode
   proof. It applies to an ordinary game bridge call on the dispatch context.
   A game method can call a mod method that Decaf rewrites. The rewrite accounts
   for I/O when the callback actually runs. Counting the outer call can skip
   that callback entirely. An open receiver or listener edge therefore ends
   the traversal with an unknown effect. Always keep the root mark in that case.

   A proof covers its full transitive method and initialization closure.
   Any selected Mixin that can edit a member of that closure invalidates
   the proof, including game mixins left to H5a. Use the unfiltered launch
   inventory and the prepared reference maps. Widen an unresolved edit to
   the entire target, and an unresolved target to the entire game. Revoke
   the snapshot if Mixin selects a late config. An unchanged caller alone
   cannot establish that its callees are unchanged.

   An eligible direct host or model invocation must record exactly one new
   count for that same member. A different or additional count cannot borrow
   the proof. In the model session the scope ends on return, error or unwind.
   Workers and inline tasks keep E4. No proof changes the return value, count,
   object taint, placeholder, prior path marks or refusal on use. Static field
   reads and synthetic load counts have no method proof.

   **Parent libraries and file effects.** The loader rewrites calls from mod
   classes. It does not rewrite the internals of a parent library. A permitted
   library body uses host JDK I/O. A counted call skips the body. Neither case
   provides a second route into the virtual game tree. Fabric seeds the tree
   from explicit config bytes and snapshots it across plugin selection.
   `Runtime::file_kind` checks virtual directories, files and seeded resources.
   There is no fallback to the process working directory on a miss.

   Host isolation alone cannot justify a file-inert count. The epoch covers
   effects missing from the simulation. For example, a skipped library call
   creating a relative directory in the stock launch could change a later
   `Files.exists` result there, even though the simulation never wrote to the
   host or the virtual tree. Apply the disjointness proof above to the
   operation on the stock launch.

   A jar class under a JDK name is never on the list. `createSymbolicLink` and `createLink` are
   never answered, so they always set the epoch. With `DECAF_EPOCH_TRACE=<file>` set, the first
   member that sets the epoch in a process is written there (`tools/hotspot_parity.py` reports
   it per row as `epoch_first`).

   A Fabric CLI launch also reports `fabric_boot` in the ordinary JSON output. Read
   `before_open`, `after_open` and `after_entrypoints` to locate the transition in the
   active file model. Each has a `root_unknown` flag. When a counted call set that flag,
   `cause.member` and `cause.operand_tier` identify the call. A direct mark can have a
   null cause. Restoring the files after an interpreter plugin run restores the cause too.
   The process trace can therefore name a different member.

   `first_open_refusal` is the first refusal recorded on the dispatch thread during loader
   opening, even if a plugin caught it. `selection_failure` is the error Mixin selection
   contributed to `failed`. Either can be null. An earlier bootstrap failure is excluded.
   A failed selection skips entrypoints, so both later samples show the state before any
   entrypoint ran. The facts JSON format is unchanged.
2. **The strict path rule** (`Runtime::io_path_answerable`, before any model and before any
   Java-side `Path.of`). A path is answered only when it is relative to the game folder or
   absolute below a modelled root (`/horizon/game`, `/horizon/game/config`,
   `/horizon/game/mods`; realpack-r11 retired `/horizon/config` and
   `/horizon/defaultconfigs`, and realpack-r12 `/horizon/mods`, which no loader hands out); has no `.` or `..` segment (a leading `./` included) and no
   empty one, except that a leading `./` (realpack-r13) is read away for the members whose
   answer cannot carry the path's spelling (`File`'s `exists`, `isDirectory`, `isFile`, `mkdir`,
   `mkdirs`; `Files`' `exists`, `notExists`, `isDirectory`, `isRegularFile`: booleans, no
   exception with the path's text; and the `FileInputStream`, `FileReader`, `FileOutputStream`,
   `FileWriter` and `PrintWriter` constructors that open a named file: every stream is keyed
   by the canonical path, and a failed open, read or write, is counted in both runtimes, never
   thrown with the path's text). A leading `.` is the working directory, the game folder,
   so those name the same file. The strip never applies to a text over 4095 bytes (review
   B1): Linux refuses such a path string with `ENAMETOOLONG` however many `./` it holds, so it
   keeps its `.` segments and is counted. The kernel's other checks on the raw string survive
   the strip (a NUL stays in the rest; each removed segment is one byte). Everything that returns or reports the path, and an inner or
   trailing `.`, keeps the rule (`fixture_file_leading_dot`), except for the session-owned
   spelling described below; holds no NUL and no lone surrogate (counted in `Models` before the text leaves
   Java); has no segment over 255 UTF-8 bytes and is at most 4095 bytes; and every directory
   above it is an existing directory the model knows (the loader folders and the game folder's
   own `config` and `mods` always are). A null or malformed path is counted, never thrown.
   Two narrowings of the ancestor clause, both exact: a call that only reads (the read-only
   list below, or a `FileInputStream`/`FileReader`/`Scanner` open) is answered below a
   *missing* directory, where the JDK gives exactly its missing-file answer (`ENOENT`: `false`,
   `NoSuchFileException` with the path as given, `"(No such file or directory)"`); and
   `createDirectories`/`File.mkdirs` create missing directories above their target
   themselves. An ancestor that is a regular file (`ENOTDIR`) or unknown is counted for every
   call.

   One inner `.` is answered (`Runtime::io_session_dot_path`). Simple Voice Chat makes
   `Path.of(".").resolve("config")` absolute, which gives `/horizon/game/./config/...`. The JDK
   keeps the `.` in the path, and the kernel resolves it to the game folder. The model reads the
   path without it when all of these hold:
   - The text starts with exactly `/horizon/game/./config/` and is at most 4095 bytes as written.
     What follows must pass this rule, so a second `.`, any `..` and an empty segment are counted.
   - The path is a session file, or a session folder or something below one
     ([fabric.md](fabric.md)). Neither it nor anything above it may be unknown. As for any session
     path, an epoch set by a counted call does not make it unknown.
   - The call is `Files.exists`, `Files.createDirectories` with no attributes, or
     `Files.newOutputStream` with no options or a create-or-truncate set.

   The mod's `Path` is untouched. It keeps its text and stays unequal to the plain path, and
   `createDirectories` returns the same object. A create or open that would fail is counted.
   Files, open streams and thread conflicts are keyed by the path without the `.`.
   `newInputStream` and every other member still count this spelling.
   In the game, saved worlds are withheld (`StdHost::withhold_folder`). Their files are on the
   player's disk, Decaf is given none of them and opens none. A path at or below a withheld
   folder is unknown, as are a listing above one and a parent the model does not hold, so a
   reopened world's `serverconfig` is counted and never answered as missing.
   `/horizon/game/saves` is withheld from the start of every jar. The open world's own folder
   follows once Sunrise names it, which covers a dedicated server's `<level-name>`. Until then
   that folder is not guessed. A withheld folder stays withheld when another world opens. Only
   session files and session folders declared strictly below one stay known. The list is on the
   host and not among the marks, because an open session keeps its own copy of the marks. The
   CLI withholds nothing: it opens no saved world.
3. **Creates and writes** (`Files` members but the read-only ones, `File`'s changing members,
   opens for writing) are answered only when the parent is a known directory (rule 2), the
   target is a known regular file or missing (never a directory; a directory create answers
   over an existing directory and counts over a regular file), nothing at or above the target
   is unknown, and no stream is open on it. A create on a path that exists is exact (round 5):
   `createNewFile`, `mkdir` and `mkdirs` answer false, `createFile` and `createDirectory` throw
   `FileAlreadyExistsException`; `mkdirs` records every directory it makes. A directory is
   never a `Files.move` source or target, and an `ATOMIC_MOVE` onto a path that exists is
   counted, except (fileio round 11) one regular file onto another in the same directory:
   JDK 25's atomic move is `rename(2)` alone, which replaces the target and cannot fail with
   `EXDEV` inside one directory (night-config's `REPLACE_ATOMIC` save moves `x.toml.new.tmp`
   onto `x.toml`). Across directories (two file systems are possible) it stays counted, and
   (round 11b) so does a cross-directory `ATOMIC_MOVE` onto a missing target: `rename(2)` fails
   with `EXDEV` before it looks at the target, and nothing shows the sandbox's directories are
   one file system. `Files.lines`, `walk` and `list` are lazy in the JDK and always counted. A whole-file
   read (`readString`, `readAllBytes`, `readAllLines`) of a directory is counted (JDK 25 throws
   `IOException: Is a directory`, an OS `strerror`); `readAllLines` splits as
   `BufferedReader.readLine` does (`\n`, `\r`, `\r\n`, no trailing empty line).
   `isExecutable` answers true for a directory, false for a missing path and false for a file
   the model created (the JDK creates files `0666 & ~umask`, never executable); a file only a
   jar seeds is the host's, with a mode the model does not know, and is counted.
   HotSpot also models one `Files.move(source, target, options)` on the dispatch thread outside
   tasks and with no supervised work. Both paths must be exact default paths naming different
   siblings. The source must be a closed regular file whose stored bytes match its UTF-8 view.
   The target must be absent or a closed regular file. Both paths must pass the strict path
   and unknown checks, with no resource alias or unknown descendant.
   The options are `ATOMIC_MOVE` alone or once
   alongside `REPLACE_EXISTING` in either order. The session executes the interpreter move
   with an owned option array and returns the Java target object. Other default moves keep
   the counted path. This rule never clears a file mark.

   Forge config backups use the single-string `FilenameUtils.removeExtension` and
   `getExtension` methods. Only the pinned Commons IO 2.20.0 parent jar can answer,
   and a mod copy keeps the call counted. Neither method opens the named file.
   A counted `Files` call taints a `--fabric-session-config` file only where it could have
   changed it. `copy(Path, Path, ..)` names its target, never its source. `createTempFile` in a
   directory with an empty attribute array creates a new name there, so it taints only the
   declared files of that directory that the model does not hold, and those further down
   whose directory there is missing. Both need exact default
   paths. Any other operand taints every declared file. The calls stay counted and still set
   the epoch.

   Under the same dispatch guard, HotSpot handles NightConfig's
   `Files.copy(InputStream, Path, CopyOption...)` with no options. The source must be
   an open private resource stream from an absolute, flat `Class.getResourceAsStream`
   lookup on the calling mod loader. Its cursor must still follow from single-byte
   reads or prior model copies, with at most 64 KiB remaining. A reset, external
   transfer or untracked advance disqualifies the stream. Under its monitor the
   session validates a strictly spelled, known missing default path with a known
   parent, no resource alias, related marks or open streams, and room for both byte
   and text views. It applies the interpreter's create and modify events and stores
   the exact bytes. Only then does Java advance to EOF and return the byte count.
   A declined copy counts without reading the source or calling caller code.

   On the dispatch thread outside tasks, `Files.readAttributes(Path, Class, LinkOption...)`
   throws JDK 25's `NoSuchFileException` with the original path when the session can prove
   the file is missing. This requires a plain default filesystem path outside `mods/`,
   exactly `BasicFileAttributes.class`, a known directory as the nearest existing ancestor,
   no resource alias and no open stream. The options array must be empty or contain only
   one `NOFOLLOW_LINKS`. The virtual tree has no symbolic links. A global unknown mark
   prevents the answer except inside an explicitly declared session folder. Local unknown
   marks still apply, including those above or below the path. This does not make an
   undeclared folder known or establish that skipped callbacks left a folder alone.

   An unrelated worker does not prevent this check. The session orders it as an
   existence check before deciding absence. An unordered worker creation at the same
   path conflicts in either order (see §7.2 of `threads.md`). Workers and tasks
   themselves still count the call.

   Present files, paths below regular files and all other unproved cases retain their
   previous handling. This check supplies no timestamps or file keys. Archive roots still
   use the existing jar model.

   `Files.write(path, lines, [charset,] options)` (round 11b, ferrite-core's config save)
   writes each element's `String.valueOf` and `\n` (JDK 25's `System.lineSeparator()` on
   Linux) through a UTF-8 `BufferedWriter`, after the open its options make
   (`newOutputStream`'s: only the default create-or-truncate open is answered). It is answered
   under UTF-8 for `String`s and `null`s (written `"null"`) held by exactly one of the JDK lists
   of **`io_epoch::FILES_WRITE_LINE_SOURCES`** (round 11c): `ArrayList`, `LinkedList`,
   `Arrays$ArrayList`, `ImmutableCollections$List12`/`ListN`, `Collections$SingletonList` and
   `EmptyList`. Each iterates its own array or nodes in index order, runs no other object's
   code and cannot throw while nothing else runs, so reading the lines before the open (as the
   model does) shows the same sequence JDK 25 shows reading them after it. Both runtimes read
   the one list: the interpreter's `Host::line_source_values` (only the row itself, never a
   view, a wrapper, a `subList` or a map view's copy, whatever class it is filed under) and
   HotSpot's `Boundary.lineSource` (the exact runtime class, defined by the boot loader,
   through the `lineSourceClasses` native). Everything else is counted without being iterated,
   the file unknown from then on (JDK 25 truncated it before the first element): a wrapper,
   view or `subList` (its iteration may run a mod's code or throw
   `ConcurrentModificationException`, which JDK 25 does only after the open and its option
   checks), a hash- or identity-ordered set (`Set.of`, `HashSet`, `ConcurrentHashMap` key
   sets, `IdentityHashMap` sets: JDK 25's order is the table's), a `LinkedHashSet` (its order
   is exact, but the interpreter files `ConcurrentHashMap.newKeySet()` under that class too),
   Guava's collections (on both
   runtimes), a jar or library `Iterable`, a mod's class that is both a `CharSequence` and an
   `Iterable` (`write(Path, Iterable, ..)` is told from `writeString(Path, CharSequence, ..)` by
   its descriptor, never by `instanceof`), any other element (another `CharSequence`, or a
   non-`CharSequence` the JDK's `checkcast` rejects), a lone surrogate (the encoder throws),
   another charset. HotSpot's `Models` sends the lines' text to the interpreter's same
   `Files.write` (`VfsCalls.writeLines`). Round 4 counted every such call (it had stored an
   empty file); round 11b answered any JDK `Iterable` (any collection row in the interpreter),
   iterated before the open. **`IO_ANSWER_WRITES`** (`lib.rs`) is the switch: off, every create, write,
   move, delete and open for writing is counted on both runtimes, and the model answers reads
   only.
4. **One stream, nothing else.** While any stream is open on a file (a reader or writer of
   any kind: `FileInputStream`, `newBufferedWriter`'s, `PrintWriter(File)`, `Scanner(File)`, a
   reader over a seeded resource, a stream whose constructor was counted), every other call
   naming that file is counted: a read, a stat, a change, a second open. There are two
   exceptions.

   *Text readers of a declared file* (MidnightConfig opens its file again under a reader it
   never closed). While only text readers (`FileReader`, `Files.newBufferedReader`) hold a
   `--fabric-session-config` file, `Files.exists` and another such reader are answered
   (`Runtime::io_only_text_readers_open_on`). JDK 25 gives each open its own descriptor,
   position and decoder, and a reader changes nothing. Each reader keeps its own position,
   and closing one leaves the others holding the file. A reader that is never closed holds
   it for good, whether or not Java has collected it. The file must be known, and its bytes
   must be those every one of the readers opened. The usual per-file rule for declared
   session copies applies across a global epoch. A direct mark on the file or parent
   invalidates the answer. Undeclared files, other operations (`Files.size`, `File.exists`,
   `Files.readString`) and conflicts with byte streams, scanners or writers remain
   counted. On HotSpot a call on the file off the
   dispatch thread ends the exception until the readers open at that point are closed or
   retired.

   *Writes over readers* (fileio round 11, Packet Fixer's `Properties` loaded through a
   `Files.newInputStream` it never closes, then saved): a **write-open**
   (`FileOutputStream`/`FileWriter` naming a file,
   `Files.newOutputStream`, `newBufferedWriter`) over a file that only **readers** hold
   (read-only chains rooted at `FileInputStream`, `FileReader`, `BufferedReader` or `Scanner`,
   a reader left open by an earlier invocation included) goes ahead. On Linux a read
   descriptor changes nothing about what `open(O_TRUNC)` and the writes after it do to the
   file; only the reader's own later reads differ (the new bytes, from its old position). So
   the open **retires** those readers (`Runtime::io_retire_readers_on`, HotSpot's
   `stream_write_open`): every later call on them is counted, and they no longer hold the file.
   Round 11b: the readers are retired only once the open succeeds (`io_open_writer`), so an open
   its options refuse (`Files.newOutputStream(p, READ)`) leaves them readable. Retiring drops
   each reader's text, position and `Scanner` (with every wrapper over it), and the consumers
   that read a reader's text without being `java.io` members, which the file gate never sees
   (Gson's `fromJson(Reader, Class)` and `fromJson(Reader, TypeToken)`, `JsonParser`'s
   `parseReader`/`parse(Reader)`, the text-wrapper allow-list), read it only through
   `Runtime::io_reader_text`: a retired, closed or counted reader, or one at an unknown
   position, has none, and the call is counted. Round 11 handed Gson the pre-write text. The
   one call a retired reader answers is `close` (and its wrapper's): JDK 25's reader `close`
   changes nothing in the file, so it is exact and sets no epoch.
   Round 11b (ferrite-core: `props.load(Files.newInputStream(p))`, never closed, then
   `Files.write(p, lines)`): a **whole-file write** (`Files.write`, `Files.writeString`) is an
   open, a write and a close, and goes ahead over a file only readers hold as a write-open
   does (`Runtime::io_write_open`; HotSpot's `HostContext::whole_file_write_over_readers`
   before `Boundary.model` would count it). The readers retire once it went through, stored or
   counted (`open_options::invoke_files`, the sandbox's `model_answer`); one the JDK refuses
   before it opens the file (`READ`) leaves them readable. Round 11 had counted it, and the
   counted write set the epoch: every config read of the pack after ferrite-core's was counted.
   A writer still holds its file against any open and any whole-file write, with one exception.
   An **idle writer** (`Runtime::io_idle_writer`) is a `FileWriter`, or the writer of
   `Files.newBufferedWriter`, whose file already has every character it was given: nothing was
   written, or `flush` came last. It holds a file like a reader: a write-open or a whole-file
   write goes ahead and retires it, and if Java collects it unclosed the file stays known and
   held. Night Config 3.8.4 leaves two of them for each config it creates and saves
   (`ConfigFormat.initEmptyFile`, `AsyncFileConfig.saveNow`). A later `write` or `flush` on a
   retired writer is counted and makes the file unknown, since it would write at its own old
   position. A writer that still holds text back stays as it was. Every interpreter
   stream registers through `Runtime::io_register_stream`; HotSpot's carry their tables
   across collection points. A wrapper (`BufferedReader` over a `FileReader`, `PrintWriter`
   over a `FileOutputStream`) is one stream with what it wraps (`Runtime::io_link_wrapper`),
   answered only while it is used and closed from its outermost wrapper (round 5): a call on a
   stream another stream wraps, whether that wrapper is open or closed, is counted, and
   poisons the chain and its file. The one exception is exact: `close` of the inner stream
   once its wrapper was closed (two-resource try-with-resources), a no-op in every JDK stream. Every call on a chain holding a stream whose constructor was
   counted is counted, its `close` included. An appending `FileWriter` registers like every
   other writer. Round 6 narrows the chain to the shape the model follows exactly: a stream
   has at most **one** wrapper, and it was open and untouched (no call but its constructor)
   when wrapped. Wrapping a stream a second time, wrapping a closed one or one already read
   or written is counted and poisons the inner stream, its chain and its file (the JDK's
   `BufferedWriter`/`InputStreamReader` buffers make the later text depend on what the
   model does not track). In the interpreter a JDK `FilterInputStream` (`BufferedInputStream`,
   `DataInputStream`, `PushbackInputStream`, exact class) is modelled only over a chain with
   no file, no null stream and no jar class in it, with a buffer size above zero: its
   constructor counts otherwise. Over a memory or resource stream it is linked like any
   wrapper, `skip`/`mark`/`reset` over a buffering filter count, and a call after it was
   closed answers only `close`. Round 7 removed the jar-subclass forwarding: every call on a
   jar `FilterInputStream` subclass (any package, the default one included) that would run a
   JDK body (its constructor, `read`, `skip`, `available`, `close`, `mark`, `reset`) is
   counted, because an override at any layer or a reassigned `in` field changes which bytes
   come back and the model cannot prove it follows them. A jar filter's own methods still run.
   HotSpot runs these filters as the real JDK classes over its stand-ins. In particular,
   `PushbackInputStream` only buffers bytes from the supplied stream. Unread bytes stay in
   the wrapper, while reads from the original stream advance its own cursor. Opening the
   underlying stream still goes through the existing checks.
5. **Streams across invocations.** The interpreter's stream tables end with its invocation.
   A stream still open when `persist_io_state` runs leaves its file unknown and is poisoned (a
   `?poisoned:<marker>` row): every later call on it is counted. A read-only chain left open
   (round 11) changed nothing in its file, so it leaves an `?open-reader:<path>` row instead:
   the file stays known, every call naming it is still counted under rule 4 (the exception
   for text readers of a declared file holds here too, by a second row,
   `?open-reader:text:<path>`), and a later write-open retires the rows as above.
   A stream's `io_paths` row outlives its invocation but
   its closed state does not, so rule 4 sees an earlier invocation's stream only if it was left
   open (its `?poisoned:` row, round 11b): a writer opened and closed in an earlier invocation
   holds nothing. HotSpot's streams are Java
   objects whose session keeps their tables, so they stay exact; a stream Java collects before
   it was closed leaves its file unknown (a writer's JDK buffer flushed some of it, in 8192-byte
   blocks); a reader collected unclosed leaves the same `?open-reader:<path>` row (round 11), so
   its file is held exactly as while it was open, whenever the collector runs. Round 7 made this independent of GC timing:
   a stream whose open was counted never registers its path, and its file is marked unknown
   when it opens, so no answer depends on when, or whether, the collector runs.
6. **Open, copy and link options** (round 6, `io_epoch::option_allowed`). A member taking
   `OpenOption`, `CopyOption` or `LinkOption` varargs is answered only when every option is
   on that member's list; anything else (`DELETE_ON_CLOSE`, `NOFOLLOW_LINKS` off a stat, a
   mod's option, an option on a member with no list) is counted and sets the epoch.
   `newInputStream` lists `READ` as file-inert. The stream gate also recognizes the exact
   array `[CREATE]` on its own. On JDK 25 Unix this is a read-only open. A mixed array
   containing `CREATE` still counts and sets the epoch.
   The writes (`newOutputStream`, `newBufferedWriter`,
   `write`, `writeString`) take `READ`, `WRITE`, `APPEND`, `TRUNCATE_EXISTING`, `CREATE`,
   `CREATE_NEW` and also `SPARSE`, `SYNC` and `DSYNC`, which change durability and layout,
   never contents (Sound Physics writes its configs with `SYNC`); `copy` takes
   `REPLACE_EXISTING`; `move` takes `REPLACE_EXISTING` and `ATOMIC_MOVE` (rule 3 still
   applies). A copy option the JDK *rejects* on a member before touching a file is listed
   too, since the model throws the same: `ATOMIC_MOVE` on `copy(Path, Path)`,
   `COPY_ATTRIBUTES` on `move`, both on `copy(InputStream, Path)` (`UnsupportedOperationException`,
   the `files_move` and `files_copy` fixtures). `COPY_ATTRIBUTES` on `copy(Path, Path)` is
   honoured by the JDK and counted. The list is keyed by member and descriptor; the stats (`exists`, `notExists`, `isDirectory`, `isRegularFile`,
   `readAttributes`, `getAttribute`, `getLastModifiedTime`, `getPosixFilePermissions`,
   `getOwner`) and `Path.toRealPath` take `NOFOLLOW_LINKS`, exact because the model keeps no
   symbolic links. A null option array or a null element (round 7) is counted on both sides
   rather than thrown: the JDK's `NullPointerException` text there names a JDK local
   (`"<local2>"` is null) or is empty, depending on the member.

Where the JDK's text depends on what the model does not keep (an OS `strerror`, a path's
resolution), the call is counted. No mark ever goes away (not by a truncating open, a write
or a delete), with two exceptions from round 11: a write-open that retires the readers left
open on a file drops their `?open-reader:` row (rule 4), and the config plugins' shadow runs
are undone whole (below).

### Directory listings

Fileio round 11 (kiwi and Snow! Real Magic list `gameDir/kiwipacks` from their Mixin config
plugins; round 10 counted every listing, the placeholder refused at `ifnull`, and kiwi's
refusal is what stopped the settled-198 real-pack launch). `File.list()`, `list(FilenameFilter)`,
`listFiles()`, `listFiles(FileFilter)` and `listFiles(FilenameFilter)` are modelled
(`file_attributes::directory_listing`, the interpreter's `File` model; HotSpot routes them to it
through `Policy.fileModel` and `Models.listing`). The JDK's order is `readdir(3)`'s, which no
specification fixes and which differs between file systems (ext4's hash order, tmpfs's
creation order), so the model answers exactly the listings where no order has to be chosen
and counts the rest:

- not a directory (missing, or a regular file): `null` on every overload, filters never called
  (JDK 25 `File.normalizedList` returns null when `list` fails);
- an empty known directory: an empty array on every overload, filters never called;
- one entry, no filter (or a null one): that entry, as a `String` or as
  `new File(this, name)` (the path as the receiver spelled it, then `/name`);
- counted: two or more entries, any entry under a non-null filter (the filter is mod code, and
  its answer decides the array), the loader's own folders and their ancestors (the game folder,
  `config`, `mods`: what the loader put there is not all in the model), and anything outside
  the modelled roots or unknown (rules 1 to 3 first). A counted filtered listing is noted at
  the Other tier, so it sets the epoch; an unfiltered one is JDK data (entry B).

### Temporary files

XaeroPlus's `Globals` makes two files with `File.createTempFile(prefix, suffix)`, asks for their
deletion at exit and moves one onto the other with `ATOMIC_MOVE`, to learn whether the disk can
rename. `TempFiles` answers this in the launch's temporary directory.

- **`File.createTempFile(String, String)`** stays counted, without marking the files unknown. JDK 25
  names the file `prefix`, an unsigned random `long`, `suffix`, so its name is random on Fabric too.
  The answer is a `File` with a name drawn the same way, and nothing is made on the host. This needs
  the dispatch thread, a prefix of 3 to 32 and a suffix of up to 32 letters, digits, `-`, `_` and `.`
  (or a `null` suffix, `.tmp`), and `java.io.tmpdir` at a writable, real `/tmp` that no mod may have
  changed. `/tmp` is outside the game folder, so the new file changes nothing the file model holds.
  The mod can read the name, and nothing marks what it computes from it: a length, a hash, a
  comparison, a digit of the path or URI. So handing it out does to the session what a counted number
  does (`StdHost::note_counted_value`): no model takes a later number as known without a proof.
- **`deleteOnExit()`** on such a file does nothing before the JVM exits, and is not counted.
- **`Files.move` with `ATOMIC_MOVE`**, alone or with `REPLACE_EXISTING`, from one such file onto
  another is one `rename` in one directory, which succeeds whatever the names are. It returns the
  target and is not counted. The source is gone afterwards.

The files are forgotten as soon as the session counts or refuses any call on any thread, because
that call may have removed them. A creation compares the session's total from right before its own
count, read in the same step. Anything else that names such a path is counted, as every path
outside the game folder is. So is `createTempFile` with a directory, and `Files.createTempFile`.

### Config plugins and the file model

A Mixin config plugin's file I/O takes the same path as entrypoint code once the JVM runs it: the
real Mixin calls the plugin, and every JDK call it makes crosses the same `Boundary` natives into
the same session and file model. The gap was before that. Before the JVM starts, `loader/fabric.rs`
checks entrypoints (`check_fabric_entrypoint` → `prepare_config_plugins_for_entrypoint`), which
runs each jar's config plugins in the interpreter on the launch host itself. (The load decisions'
plugin sessions run on a host of their own, `config_plugin_host`, not this one.) That shadow run
left its file effects behind: a `createNewFile` made the JVM's own call answer `false`, and a
counted call in it (Packet Fixer's write-open under its open reader) set the epoch, so the JVM's
later `exists`/`newInputStream` were counted and the read refused. On Fabric a plugin runs once.
Round 11 snapshots the host's files, marks and epoch before the entrypoint checks
(`StdHost::files_snapshot`) and puts them back after (`StdHost::restore_files`), so the JVM's run
starts from the files Fabric's would. Everything about the files goes back (contents, directories,
every `?unknown-…` and `?open-reader:` mark, and every stream row: a reader the shadow run left
open would otherwise hold its file against the JVM's own open of it under rule 4: Packet Fixer's
unclosed `newInputStream`). Only two kinds of row the shadow run made stay, since the plugin
classes' interpreted statics may still reach those objects and the JVM never does: a path given to
one of the interpreter's own `File` objects (no stream, it holds nothing) and a `?poisoned:` stream
(it only ever counts more). The interpreter's bootstrap injectors run before the checks and keep
their effects (the JVM does not rerun them). Their counted calls make the root unknown only once the
game may have been used (`bridge/bootstrap_hold.rs`, `docs/hotspot/fabric.md`). The shadow run's
counted calls stay counted.

### Properties.store (realpack-r18)

`Properties.store(OutputStream, String)` is counted (fileio round 11b): JDK 25 writes `#` plus
`new Date().toString()`, the host clock in the host's zone. Before r18 that count set the file epoch.
packet-fixer's Mixin plugin saves `config/packetfixer.properties` this way in its `onLoad`, so every
config read in selection after it was counted. That stopped zfastnoise (zconfig) and Do a Barrel Roll.

On HotSpot (`FileStreams.storeIntoStandIn`/`store`, sandbox.rs `IO_SCOPED`), a store qualifies when the
receiver is exactly `java.util.Properties` and `out` is a stand-in stream of the file model
(`new FileOutputStream`, `Files.newOutputStream`). Then:
- the JDK's own `store` runs, and every byte reaches the model through the stand-in's members, which
  answer or count each write as they would for the mod;
- the call is counted, and the stream's file, only it, becomes unknown; the epoch is not set;
- the count is made whether `store` returned or threw, and the JDK's exception is the mod's.

The clock reaches nothing but `out`: `store` wraps it in an `OutputStreamWriter` (ISO-8859-1) and a
`BufferedWriter`, writes the comment, the date and the entries, and flushes. On an exact `Properties`
nothing it calls is a mod's. A subclass could override `entrySet`, the iteration it reads.

Every other store keeps the old rule (counted, epoch set):
- a mod's or JDK wrapper stream;
- a `ByteArrayOutputStream`, whose bytes the mod can read back;
- a stream counted earlier;
- a stream from another session;
- a subclass receiver;
- `store(Writer, ..)`.

The interpreter, frozen, still sets the epoch for every store. Its plugin runs are rolled back
before the JVM's (`restore_files`).

`FileProbe.r18Store*` pins four cases on HotSpot, with JDK 25's answers in its comments:
- **Scoped**: another file stays answered.
- **Own file**: the stored file's own `exists` is counted.
- **To memory**: the store sets the epoch.
- **Subclass**: the store sets the epoch.

### File channels (realpack-r19)

servercore's config library (dazzleconf, `ConfigManager.reloadConfigData`) runs in Mixin selection. It
opens its YAML config through `FileChannel.open` three times:
1. `(CREATE_NEW, WRITE)` writes the defaults through `Channels.newWriter(ch, encoder, -1)`;
2. `(READ)` loads them through `Channels.newReader(ch, decoder, -1)`;
3. `(WRITE, TRUNCATE_EXISTING)` writes them back.

All of `FileChannel` was counted, so the first open set the epoch and servercore was dropped.

On JDK 25's default file system, `FileChannel.open`, `Files.newInputStream` and `Files.newOutputStream`
all open through `newByteChannel` with the same option set. So a channel can be modelled from the
factories, which answer two opens: reading an existing file, and the default create-or-truncate
write. `FileChannels.open` (Policy's MODEL row) handles:
- **read-only** (no options, or `READ`);
- **write-only** (`WRITE` plus any of `CREATE`, `CREATE_NEW`, `TRUNCATE_EXISTING`).

It asks the model about the path's ancestors first, walking up from the parent. The model counts a
stat below a regular file, so the file's own `exists` comes only once its parent is a directory:
- an ancestor that is a regular file: `FileSystemException` "Not a directory" (ENOTDIR), whatever the
  options;
- a missing parent: `NoSuchFileException` (ENOENT), whatever the options.

Then it asks the model's `Files.exists` of the file:
- `CREATE_NEW` of an existing file throws `FileAlreadyExistsException`;
- a read, or a write with neither `CREATE` nor `CREATE_NEW`, of a missing file throws
  `NoSuchFileException`;
- a write-only open of an existing file without `TRUNCATE_EXISTING` overwrites in place. The model has
  no answer for that, so it is counted;
- everything else opens through the factory (`FileStreams.openChannel`, with no options) and wraps the
  stand-in stream in `FileChannels.Channel`.

A check the model counts makes the whole open counted.

The channel answers these members, and counts the rest (positioned I/O, `size`, `truncate`, `force`, `map`,
locks, transfers):
- `read(ByteBuffer)` is one bulk read of the stand-in. If the model counted that read, it refuses
  instead of returning a placeholder: `StreamDecoder` loops until `-1`, and only the answer could
  end that loop (the r16 counted-return rule);
- `write(ByteBuffer)` writes every byte;
- `position()`, `close` and `isOpen`;
- after `close`, `ClosedChannelException`; reading a write channel throws `NonReadableChannelException`,
  writing a read channel `NonWritableChannelException`;
- reading into a read-only buffer throws `IllegalArgumentException("Read-only buffer")` before anything
  is read, so the position does not move, whatever room the buffer has and wherever the file is
  (review r19 B1).

The checks run in JDK 25's order (`FileChannelImpl.implRead`/`implWrite`/`position`, then `IOUtil`):
open, mode, interrupt, buffer. A null buffer is counted: the JDK's `NullPointerException` text names
its own frame. A call on an interrupted thread is counted as well. JDK 25 would close the channel and
throw `ClosedByInterruptException`, but a mod cannot reach that in a clean run, because
`Thread#interrupt` is counted and never sets the status (review r19 L2).

Review r19 audited every channel member against `FileChannelImpl`:
- `read(ByteBuffer)`: open, readable, interrupt, read-only, empty (0), end (-1). Fixed: the read-only
  check was missing.
- `write(ByteBuffer)`: open, writable, interrupt, then the bytes. A read-only source is read like any
  other, which is JDK 25's behaviour (`IOUtil.write` only `put`s from it).
- `position()`: open, interrupt.
- Scattering and gathering `read`/`write(ByteBuffer[], int, int)`, and positioned
  `read`/`write(ByteBuffer, long)`: counted, including the JDK's index and negative-position checks.
- `transferTo`/`transferFrom`, `position(long)`, `size`, `truncate`, `force`, `map`, `lock`, `tryLock`:
  counted.
- `close` and `isOpen`: `AbstractInterruptibleChannel`'s own.

`Channels.newReader`/`newWriter` (the `CharsetDecoder`/`CharsetEncoder` + `int` forms and the `Charset`
forms) pass for such a channel with a boot-loader coder, and are otherwise counted.

These are counted, as before: any other option set (`APPEND`, read and write together,
`DELETE_ON_CLOSE`, `SYNC`, a mod's own `OpenOption`), a `Path` from another file system, and
`FileChannel`'s constructor (REFUSE). The interpreter, frozen, still counts all of `FileChannel`, so
the probe rows are HotSpot-only.

`FileProbe.r19Channel*` pins these against JDK 25:
- **RoundTrip**: dazzleconf's three opens and both coders;
- **Edges**: partial read, position, write to a read channel, closed, missing;
- **Missing**: `TRUNCATE_EXISTING` of a missing file, ENOTDIR for a read and for `CREATE_NEW` (by exact
  class: `getReason` is counted);
- **Append**: counted; a `FileChannel` has no placeholder, so the answer is refused at its return;
- **ReadOnlyBuffer**: a read-only buffer with room, with none, and at the end of the file (review r19 B1);
- **DeleteOnClose**, **AppendCreate**, **WriteAppendCreate**: `(WRITE, CREATE, TRUNCATE_EXISTING,
  DELETE_ON_CLOSE)`, `(APPEND, CREATE)` and `(WRITE, APPEND, CREATE)` of a missing file, all counted.
  A looser write-only test would answer each as a create-or-truncate open (review r19 M1).

**Declared files.** A counted `open(Path, OpenOption...)` used to make every `--fabric-session-config`
file and session folder unknown. It now names its path when it could reach nothing else:
- the path is an exact default path, spelled without empty, `.` or `..` segments, in the game folder;
- every option is a `StandardOpenOption`. `DELETE_ON_CLOSE` too: it deletes that file.

Then only what is at, above or below the path becomes unknown. The call is still counted, refused and
sets the epoch. A mod's option, a null one, the `Set` overload, another spelling, a path outside the
game folder and another file system leave every declared file unknown, as before.

Decaf refuses the open before the mod gets a channel. A later counted `Files.move` marks its target
unknown. A counted `File.renameTo`, `createLink`, `createSymbolicLink` or reflective operation
with no path makes every declared file unknown.

This guarantee covers only calls the session reaches. For example, if a mod catches the refusal of
a temporary file open and skips a subsequent move over a declared file, Decaf retains the declared
bytes. A reference launch that completed the move could read different bytes. A run with supplied
session files remains partial even if the mod handles the refusal.

A counted operation through an open channel can change its file or affect where the next write lands.
`write`, `truncate`, `map`, `position(long)`, `transferFrom` and `transferTo` make every declared
file unknown. The same applies to counted `Channels.newWriter`, `Channels.newOutputStream` and
`Channels.newChannel(OutputStream)` wrappers that could hide writes.

**Position after a skipped operation.** A skipped read can leave a file's bytes known while
its channel offset is unknown. A scattering read, a read through a channel interface, a gathering
write, an untracked position change or passing the channel directly to unmodelled code can
invalidate the offset. Decaf tracks this for each open channel.

While the offset is unknown, a nonempty relative read counts and refuses. A nonempty relative
write consumes the buffer and counts, making declared files unknown. Reading the position also
counts. The offset stays unknown until close. Absolute reads and writes, size, force, locks and
mapping do not themselves move the offset. An operation on a channel hidden inside another
object can escape this check.

### Asynchronous file writes (realpack-r16)

nightconfig 3.6's `WriteAsyncFileConfig`, the default `FileConfig` its builders make, saves through
`java.nio.channels.AsynchronousFileChannel`. zfastnoise's Mixin plugin reaches it through zconfig's
`loadDefaults`. `AsyncFiles` models exactly the four members it uses. Everything else in
`java.nio.channels` stays counted. That includes the `Future` form of `write`, the executor form of
`open`, `read`, `force`, `lock` and `truncate`.

**What the JDK does.** On Linux, `AsynchronousFileChannel.open(path, options)` is
`SimpleAsynchronousFileChannelImpl`. `write(src, position, attachment, handler)` submits a task to
the default thread pool and returns. The pool thread writes, then calls
`handler.completed(Integer n, attachment)` on itself, never on the caller's thread.

**What the model does.**
- **`open`** (MODEL) accepts only exactly `{WRITE, CREATE}` or `{WRITE, CREATE, TRUNCATE_EXISTING}`,
  as a set (order and repeats do not matter). Those are nightconfig's APPEND and REPLACE modes. Any
  other set, a non-`StandardOpenOption`, or a path outside the default file system is counted.
  - The open itself is the model's `Files.writeString(path, "", same options)`, with `APPEND`
    added to `{WRITE, CREATE}`: appending nothing is the same no-op on an existing file, and the
    model counts a non-truncating, non-appending write over one. The file model's
    byte `write` answers only create-or-truncate, while its `writeString` applies `WRITE`,
    `CREATE`, `APPEND` and `TRUNCATE_EXISTING` itself. The JDK opens both through
    `UnixChannelFactory` with the same flags: create if missing, truncate if asked, write nothing.
  - What open(2) refuses there is checked first in the model: `exists` and `isDirectory` of the
    parent, then `isDirectory` of the path, in open(2)'s own order. A counted check stays in the
    launch's counts. It throws
    what `UnixException.translateToIOException` makes of it: `NoSuchFileException` for a missing
    parent, and `FileSystemException(path, null, "Is a directory")` or `"Not a directory"`.
    The model's `writeString` would count those instead.
- **`size`** is the model file's length. It throws `ClosedChannelException` after `close`. On a
  file the model no longer knows (a counted write made it unknown), the model's read refuses, as
  any `readAllBytes` of it does.
- **`write`** is answered only when all of these hold:
  - the handler is nightconfig's own (below);
  - the attachment is null;
  - the channel is open;
  - the position equals the model file's size at that moment.

  The remaining bytes must be strict UTF-8 that re-encodes to the same bytes (nightconfig's
  default charset); otherwise the write is counted. They are appended in the model *now*, with
  `writeString(path, text, WRITE, APPEND)`, and the buffer's position moves to its limit. The JDK does the same after a full write to a regular file, so this is the pool doing the
  I/O at once. `completed(Integer.valueOf(n), null)` is queued. Anything else is counted, and
  nothing is written or queued.
- **`close`** is idempotent and `isOpen` reports it.

**The open file, not the path (review B2).** The JDK's channel holds a descriptor. After its path
is deleted and recreated, or replaced, `size` is still the length of the file it opened, and a
`write` goes to that file. The file model knows files by path only. So the channel answers `size`
and `write` from the path only while no file call at all has been made since its own last step.
`Boundary.fileCalls()` counts every whole-file model call and every file-stream call, on any
thread. Once anything has moved it, the channel is stale for good: `size` is counted, and an
allow-listed `write` is counted and wedges its config. nightconfig's `save` makes its open, `size`
and `write` with no file call between them, so it is still answered.

**Counted model steps.** After the file epoch (a counted file call that is not file-inert),
the model's own `exists`, `isDirectory`, `readAllBytes` and `writeString` are counted too. A
counted model call answers a placeholder, such as `false` for `exists`, not the file. So
`AsyncFiles` reads `Boundary.countedCalls()` (the session's counted host calls) before and after
its steps, and treats any step that moved it as unanswered:
- `open` is counted and answers a placeholder channel, as before r16, instead of throwing
  `NoSuchFileException` from a placeholder `false`.
- `size` is counted.
- the allow-listed handler's `write` is counted, and its guard is marked wedged (below).

The stand-in is a `FileStreams.standIn`, so reflection on it is counted. Its `toString` names the
JDK's class. Its `getClass()` (review B1) is counted, as the channel streams' is
(`FileStreams.jdkClass`): the JDK's `SimpleAsynchronousFileChannelImpl` is not its superclass, so
mapping it would make `isInstance` and `cast` answer wrongly. Its `hashCode` is identity, as the
JDK's.

**When the handler runs (`AsyncFiles.drain`).** The handler is deferred, never run inline. It runs
on the calling thread at the first of these points:
1. **A mod call site** (`Boundary.Site.invoke`). The thread must hold no monitor and no ownable
   synchronizer (ThreadMXBean `getLockedMonitors`/`getLockedSynchronizers`), and no `<clinit>` may
   be on its stack. After 64 failed checks on a queue, it waits for point 3.
2. **`Object.wait()` on the handler's own guard** (`channelGuard`). A real `wait()` releases the
   guard, the pool's handler takes it, closes the channel and calls `notify()`, and the wait
   returns. So the queue runs and the wait returns as if notified. The handler takes no lock but
   its own guard, so monitors and `ReentrantLock`s the thread holds besides do not delay it on the
   JDK, and do not stop it here (review B3). Two things do:
   - A queued handler whose guard the thread holds (another config's, entered around this one)
     would block on the JDK until the block ends. It stays queued, and only the others run.
   - A `<clinit>` on the stack of a class the handler could touch (nightconfig's, the JDK's or
     Decaf's) would be seen half-initialised. That wait is refused. A mod's own class initialiser
     (a config holder's `static {}`) is none of these, and the handler runs.

   Inside a drain, the handler's own `notify()`/`notifyAll()` on that guard is answered as a no-op.
   That holds when the thread holds the guard and no other thread waits on it (`dumpAllThreads`,
   by identity hash and class). Otherwise it stays counted.
3. **The end of the step.** That is after Mixin's config selection (`Entrypoints.open`), after each
   Fabric entrypoint (`Entrypoints.invoke`, before its refusals are read), and after each NeoForge
   stage (`Boundary.stageGuard`). No mod frame is left there, so no mod monitor is held. The drain
   still skips any handler whose guard the thread holds (review F3), so the argument does not
   rest on its callers.

**Why that is a schedule real Java can produce.** Each point is an instruction boundary at which
the pool thread could have run the handler from start to end while the caller was preempted.
- It never blocks there:
  - the caller holds no monitor the handler takes (point 2: its guard, which a real `wait`
    releases; handlers whose guard is held stay queued);
  - no other thread runs mod code that could hold one;
  - no class it may initialise is half-initialised by this thread.
- The handler sees every write the caller made before that point, which is a sequentially
  consistent execution, and those are always allowed.
- Running it later than the pool would is also allowed, since the pool may be slow.

Against nightconfig's bytecode (identical in 3.6.5 and 3.6.7), `save(boolean)` is:
`synchronized (channelGuard) { channel = open(path, options); channel.write(buf, channel.size(), null, handler); }`.
The handler's second branch is `synchronized (channelGuard) { channel.close(); channel = null; } finally { channelGuard.notify(); }`,
so on the JDK it cannot pass `monitorenter` until the caller leaves that block. With deferral it
cannot run inside it either: inside the block the thread holds the guard, so point 1 never fires
there, and point 2 needs a `wait`. Anything the caller does in the block after `write` (reading or
swapping `channel`, a second `save` that sets `mustWriteAgain`) happens before the handler, as on
the JDK. Inline execution would have put the handler inside the block, an order the JDK cannot
produce.

**The exact handler.** `ModClassLoader` records the SHA-256 of the jar bytes it defined
`WriteAsyncFileConfig` and `WriteAsyncFileConfig$WriteCompletedHandler` from. A class Mixin wove
records nothing. `AsyncFiles.allowed` accepts a handler only when all of these hold:
- its class has that name and was defined by a mod loader;
- its `this$0` is that loader's `WriteAsyncFileConfig`;
- the two digests are one of nightconfig 3.6.5's or 3.6.7's pairs. Those are the copies in the
  pack: Iceberg and C2ME ship 3.6.5; GlitchCore, Biomes O' Plenty, Serene Seasons and TerraBlender
  ship 3.6.7. Their `javap -c -p` listings are equal once constant-pool indices are dropped.

From that bytecode:
- The handler reads no thread identity (`Thread.currentThread`), no thread name, no thread local,
  no interrupt status and no context loader. None of nightconfig 3.6 uses a `ThreadLocal` or a
  `java.util.concurrent.locks` lock. Its only `currentThread` is `close()`'s re-interrupt, on the
  caller's side.
- It sets `currentlyWriting` false, then either calls `save(false)` (when `mustWriteAgain` was set)
  or closes and clears the channel under the guard and notifies.
- `save(false)` runs the config's `ConfigWriter`, which is not on the allow-list. On the JDK that
  runs on the pool thread. So a handler about to take that branch is counted
  (`WriteCompletedHandler#completed`) and not run. Run after the count, it would meet the epoch
  the count set, and its own file steps would answer placeholders.
- A handler that throws would end at the pool thread's uncaught-exception handler, which Decaf
  does not run, so it is counted.

**Wedged configs.** A config whose handler will never complete stays `currentlyWriting`, and its
`close()` loops on `while (currentlyWriting.get()) channelGuard.wait()`. A counted `wait` returns
at once, so that loop would spin for ever. `AsyncFiles` marks the guard wedged when:
- the allow-listed handler's `write` is counted;
- its save-again is counted;
- a drained handler ends (returns, throws or is refused) with the config still
  `currentlyWriting` and no handler for that guard queued.

A `wait()` on a wedged guard the thread holds is refused ("a channelGuard whose deferred write was
counted"), so the step fails with a reason instead of hanging. The JDK's handler would have run
and the wait returned, so this is never an answer.

**No handler coming (review F1).** A save whose open fails (a missing parent: nightconfig's
`failed` throws `WritingException`) leaves the config `currentlyWriting` with nothing queued. Its
`close()` then waits for ever, on the JDK too. A `wait` made by the allow-listed
`WriteAsyncFileConfig#close` (the mod frame below the call, by class, loader and digest) on a
guard no thread has a handler queued for is refused ("no write of the config is pending"). As a
rule, no `wait` that only a deferred handler can end is ever counted: a counted `wait` returns at
once, and nightconfig's `while (currentlyWriting) wait()` would spin.

**Format probes.** nightconfig's `FormatDetector.<clinit>` calls `Class.forName` on HOCON,
JSON and YAML. Iceberg ships only TOML, so each is a load no path supplies, counted as before
r16 (`record_missing_loads`). That is not this model's to answer.

**Not modelled.** A mod that spins on `currentlyWriting` with no mod call site in the loop would
never see the handler run (the JDK's pool would). nightconfig and zconfig do not do this.

Tests (`tests/fabric_entrypoints.rs`, with `DECAF_NIGHTCONFIG_JAR` set to Iceberg 1.4.3.1):
- `nightconfig_async_save_defers_its_handler_past_the_callers_lock`:
  - a JDK oracle under `unshare -rn` for `open`'s option sets and its three errors, `size`, `close` twice,
    `size` after `close`, and REPLACE and APPEND saves read back;
  - the ordering case: in the block after `save`, the caller still sees the open channel and swaps
    the field for another, which the handler then closes;
  - the step's-end drain;
  - the counted save-again, and the refused `close()` on its wedged guard;
  - an open after the file epoch, counted rather than answered from placeholder `exists`;
  - counted `Future` writes, mod handlers, `force` and other option sets.
  - review B1-B3 and F1-F3: `getClass` counted; a file deleted and recreated under an open
    channel (the JDK's `size` is 5, the old file's) counted; `save` and `close` under a mod
    monitor, a `ReentrantLock` and in a mod's `static {}`, as the JDK answers them; another
    config's `close()` inside a held guard, whose own handler stays queued (the JDK's
    `outerOpen=true`); `close()` after a failed open refused.
- `a_handler_named_as_nightconfigs_but_not_its_bytes_is_counted`.

`DECAF_NIGHTCONFIG_JAR` is a path list. `scripts/fetch_nightconfig.sh` (sourced by
`fetch_inputs.sh`, so by `build.sh`) sets nightconfig 3.6.5's `core` and `toml` from Maven
Central, pinned by SHA-256; their classes are byte-identical to Iceberg 1.4.3.1's copy. With
`DECAF_REQUIRE_MIXIN=1` or `DECAF_REQUIRE_NIGHTCONFIG=1`, an unset jar fails the test instead of
skipping it. CI has no decaf-hotspot test job (its inputs live in agentbox storage), so these run
in the gates, as `RUNES_JAR` and the modmeta tests do.

### Watch services without a key

JEI's `main` entrypoint registers a server config through MezzConfig 0.7.1. That starts its daemon
`FileWatcherThread`, whose constructor calls `FileSystems.getDefault().newWatchService()` and whose
loop calls `poll(timeout, unit)`. No path is registered before a server starts:
`ServerConfigPathResolver` maps `ServerConfigRuntime.worldConfigRoot`, which is null until then.

`WatchServices` answers that much and no more.

- `FileSystems.getDefault` is answered for that class alone, by the SHA-256 of its unwoven bytes.
  Every other caller is counted, as before.
- `newWatchService` on that answer is **answered and counted** (file-inert). On Linux the real call
  opens an inotify instance and can fail when the host has none left, which MezzConfig catches. No
  instance is opened here.
- `poll(timeout, unit)` waits, then returns null. A JDK watch service only queues keys registered
  with it, so this holds whatever happens to any file. `close`, a poll on a closed service and an
  interrupt behave as `sun.nio.fs.AbstractWatchService` in JDK 25.
- `Path.register` stays counted and marks the service it names. Every later poll of that service is
  counted too, one already waiting included. No event is ever delivered.

The thread itself is an ordinary supervised raw thread. It never ends, so it still counts as
outliving the session and still blocks JVM reuse.

Tests, in `tests/fabric_entrypoints.rs`: `an_empty_watch_service_answers_as_the_jdks` compares it
with the JDK's own and checks that `register` ends the answers, `a_watcher_named_as_mezz_configs_but_not_its_bytes_is_counted` checks the pin, and
`mezz_configs_watcher_starts_and_polls` runs the released classes from
`DECAF_MEZZ_CONFIG_JAR` (skipped when unset).

## File streams

The interpreter models JDK file streams in `invoke_io` and `open_options.rs`: a stream is a
jar object (`java/io/FileOutputStream#4`) or writer handle whose open file, position, pending
bytes and closed flag live in per-runtime tables keyed by that object. HotSpot answers a stream
call by running the interpreter's own instruction for it in H4's model session, but only for
the calls on an allow-list it can show are exact (below, "Allow-list"); it counts every other
call before the interpreter sees it.

- **Who is modelled.** `FileOutputStream`, `FileInputStream`, `FileWriter` and `FileReader`
  (`FileStreams.modelledClass`), and the two `Files` factories `newOutputStream` and
  `newInputStream`. Every other file-backed `java.io` type keeps its old rule: `RandomAccessFile`,
  `FileDescriptor`, object streams and `PrintWriter`/`PrintStream(String|File)` are refused, and
  `FileChannel` stays in the `java.nio.channels` gate.
- **The object.** The rewrite replaces `new java/io/FileOutputStream` and its `<init>` with a
  final subclass in `FileStreams` (`$Output`, `$Input`, `$TextOutput`, `$TextInput`) that has the
  JDK's constructors. A constructor reference (`FileOutputStream::new`) goes through the same
  forwarder. The subclass is constructed over a fresh, unopened `FileDescriptor`, so the JDK
  superclass never opens anything. It overrides every public non-final member the mod can reach and
  routes it, with the JDK owner, through `Boundary.io` to the session. `instanceof`, casts,
  `toString` (`java.io.FileOutputStream@…`) and passing the stream to JDK wrappers
  (`OutputStreamWriter`, `BufferedReader`, `PrintWriter`) behave as for the JDK type; the wrappers
  are real JDK objects that call back into the overrides. The two `Files` factories return
  package-private `OutputStream`/`InputStream` subclasses that print as the JDK's
  `sun.nio.ch.Channel*Stream`.
- **Calls.** Each call marshals strings, `File`, `Path`, charsets (`charset/UTF-8`), open options
  (the interpreter's `enum/…/StandardOpenOption/CREATE` markers) and `byte[]`/`char[]` operands,
  runs the member with `HostContext::call_member` (no prebound route; `hotspot_api.rs` builds and
  caches its site per process) and copies array operands back, so `read(byte[])` fills the
  caller's buffer. A counted answer comes back as `FileStreams.COUNTED` and becomes the call's
  placeholder (`Placeholders.forCall`) or, for a type without one, a refusal at return.
- **State.** The session keeps stream tables across collection points (`HostSession` stashes them
  in `store` and restores them in `open`), so a stream stays open across ticks. When the Java
  object is collected, a phantom reference queues its marker and the next `Boundary.io` call
  drops the stream's rows and the hold (`HostContext::forget_stream`); the file it wrote stays.
  The whole-file `Files`/`File` models run in a runtime of their own over the host; they now run
  inside `HostSession::with_host_io`, which publishes the session's files to the host first and
  adopts the host's back after, so a `FileOutputStream`'s bytes are visible to a later
  `Files.readString` and the other way round. Before this, the session's next store could put a
  stale copy back over a `Files.write`.
  Realpack r14 added three rules for those runs (docs/hotspot/scale.md, "Realpack r14"):
  - **Numbering.** They number their objects and arrays past every number the host session
    has handed out, through `StdHost`'s allocation floor. Before, they started at `#0` and took
    the session's keys and host rows.
  - **No collection.** Collections are paused while they run. Their stores would otherwise
    collect without the session's roots.
  - **Their objects join the session.** The session takes in, by allow-list, the rows of
    objects and arrays those runs numbered (past the floor when `with_host_io` began) and any
    per-collection uncertain mark. Rows of anything older and every `<...>` sentinel stay out:
    those describe the nested runtime, and its static-walk cache (`STATICS_SCANNED`) would make
    the session's next counted call skip the session's own statics. A nested run whose
    counted-reachability walk was truncated (`ALL_UNCERTAIN`) marked only the shared host's
    mutable collections; its sentinel also covered its arrays, mutable map entries and
    multimaps. Each of those it deposits, or that a deposited value names, gets a per-key
    uncertain mark instead, so a collection the session builds later stays certain.
  - **No nested run writes a session object** (realpack r15). The only caller is
    `Boundary.model`'s file branch (`sandbox::model_answer`), and every operand it passes is a
    Java `String`'s text: a path, a payload, option bits. The helpers make fresh handles from
    those texts (`Path`, `File`, `#empty` option arrays). The runtime they run in starts from
    an empty heap, because the session holds the resident one. Their code is the interpreter's
    own `Files`/`File`/`Path` models and the sandbox's `VfsCalls`, and neither reads a jar
    static or a host collection that could hand them a session object. A host collection the
    session owns lives on the shared `StdHost` and would change in place, with no row to lose.
    So no row a nested run deposits can name an object the session numbered.
  - **If that ever changes**, a deposited row under a floor-numbered marker below the floor,
    whose value differs from the session's, is a nested write to a session object.
    `adopt_nested_deposits` does not take it in, because the nested run saw none of the
    object's other rows. It is not dropped silently either:
    - a collection, array, map entry or multimap it names turns uncertain, so the session's
      later reads of it count;
    - the launch counts one call, `decaf/HostSession#withHostIo(nested write to a session
      object)V`, since a scalar field has no uncertain state.

    Every pack launch would then show that call, and the byte-for-byte comparison of verdicts
    and greedy results in every round would catch it. Test:
    `a_nested_write_to_a_session_object_is_counted_not_lost`. Markers with counters of their
    own (`#entry<n>`, `kotlin-lazy|…`) cannot be placed by the floor; nested rows of those
    are still dropped, as every deposit was before r14.

    **The fallback is not a complete tripwire** (r15 review L1, L2). It sees only the four
    resident-heap tables a nested run deposits: `fields`, `arrays`, `string_builders` and
    `enum_constants`. A nested write to any other session state would still be lost
    silently, with no count:
    - class statics (the nested runtime loads the host's persisted class state, and the
      session's own store overwrites it afterwards);
    - unnumbered rows (`#entry<n>`, `kotlin-lazy|…`), which are dropped as above;
    - `io_paths` rows of the session's `File` objects, which are never lent;
    - runtime-side tables outside `JavaHeap` (`hash_tables`, `red_black_trees`, view
      tables and the rest).

    Only the no-path argument above covers those. Its one count is also charged to the file
    call in flight when the nested run made the write, not to whatever reads the stale row
    later: a scalar field has no uncertain state, so that later read is answered uncounted,
    and per-mod verdicts credit the count to the mod whose file call was running, not to a
    different mod that reads the stale value afterwards. If the no-path argument ever
    weakens, refuse or poison the session object instead of counting once; do not lean on
    this count.
- **What stays counted or refused, and why.**
  - A mod subclass of a modelled class (`class Sub extends FileOutputStream`) reaches the JDK
    constructor through `super(…)`, which no stand-in can replace: refused, as before.
  - A constructor taking a `FileDescriptor` is refused, except `new FileOutputStream(FileDescriptor.out)`
    and `.err` (by identity). That stream writes to the host console, as `System.out` does for mod
    code. Its array checks throw the JDK's exceptions without a message, and `flush` does nothing.
    `getChannel`, `getFD` and a null array passed to `write(byte[])` stay counted. Any other
    descriptor, `FileDescriptor.in` and null included, is refused.
  - Closing such a stream, a stream around it, or `System.out` or `System.err` itself closes the
    JDK's one descriptor object. From then on, as on JDK 25, a write through any file stream over it
    throws `IOException: Stream Closed` after the array checks, and one through a print stream is lost
    and sets its trouble flag. Closing it again does nothing. The host's console stays open for the
    game's own log, which real Java would lose too, so the first close of a descriptor is counted.
    `a_closed_console_descriptor_answers_as_the_jdk_does` (`tests/fabric_modmeta.rs`) compares every
    answer with the same class run by the JDK.
  - `getFD` is final on the JDK class, so the stand-in cannot answer it: counted, and so are
    `wait`/`notify` on the stream.
  - `getChannel` and `transferTo` are counted by the interpreter. `getChannel`'s `FileChannel`
    has no Java placeholder, so HotSpot refuses it at return (e4mc's
    `getChannel().transferFrom`).
  - Whatever the interpreter counts stays counted, e.g. an appending `FileOutputStream` (both
    sides, review round 3) and `Files.newOutputStream(…, APPEND)`.
  - A modelled member called on a receiver that is not a stand-in counts. This covers a mod
    subclass instance and a stream object from elsewhere typed as `FileOutputStream`.
  - Reflection on these members goes through the reflection guard and counts.
- **Composed members.** The interpreter has no `FileReader.read(char[], int, int)`. The stand-in
  composes it from `read()`, which the interpreter answers, so `BufferedReader` over a
  `FileReader` reads lines exactly. Review round 3: no JDK check runs in Java first. The stand-in
  asks the session (`Boundary.io` with `VERDICT`), which answers only an open reader over a
  known file with a non-null array and a valid range and counts anything else; then a zero
  length answers 0. `FileWriter.append(csq, start, end)` sends a `String`'s range to the model
  as `write(str, start, end - start)` (answered only for a range inside the text, where
  `subSequence` would not have thrown); any other `CharSequence` is counted and poisons the
  stream. The channel streams send every write as it is, a null array included.
- **Exact or counted (review round).** Every answer is the JDK's or the call is counted:
  - A writer's text and charset belong to the open stream: closing the last stream on a file
    drops them, so a later writer starts from the file, and a new `FileWriter` encodes UTF-8
    whatever the last one used. An appending `FileWriter` starts from the file's bytes; if they
    are not UTF-8, the append's charset is not UTF-8, or the file's contents are unknown, the
    open is counted.
  - A counted write (a lone surrogate from `write(int)` or `write(char[])`, an unmodelled open
    option, a counted append, copy or move) sets the epoch ("Files", rule 1). Nothing makes a
    path known again.
  - Opening a missing file, a directory, or a file under a missing parent is counted: the JDK's
    `FileNotFoundException` message (`"(No such file or directory)"`, `"(Is a directory)"`) comes
    from the OS. So is an unseeded path outside the modelled directories.
  - A `FileReader` with a charset other than UTF-8 is counted. After `close`, `read`, `ready`
    and `skip` throw `IOException("Stream closed")`.
  - **Text constructors, by allow-list (review round 8).** In the interpreter one check
    (`io_text.rs`, `Runtime::io_text_constructor_allowed`) decides every `FileReader`,
    `InputStreamReader`, `BufferedReader`, `FileWriter`, `PrintWriter`, `OutputStreamWriter`,
    `BufferedWriter` and `PrintStream` constructor before its model runs, and counts every
    shape it does not list: only the owner's listed descriptors; a buffer size above zero; a
    charset that is a `Charset` object (never a name, an encoder or `null`), exactly UTF-8 for
    a reader and one the writer model encodes exactly for a writer, or the model's own UTF-8
    `CharsetDecoder`; a wrapped writer or stream that is a model sink of the JDK's own class
    (never `null` or a mod's `Writer`, whose `write` a model sink would never call); a wrapped
    reader or stream that the model holds the text of; and, for every reader, bytes that are
    valid UTF-8. The model reads malformed bytes one replacement character per byte, where
    JDK 25 replaces each malformed sequence (`F0 90 80 61` is two characters in Java), so a
    reader over them is counted. Valid UTF-8, a literal U+FFFD included, decodes the same under
    every error action and is answered. The source is checked without being read, so a
    counted reader leaves a jar resource undrained. A new constructor or charset entry point
    is counted until it is listed. The `Files` readers take their charset through the same
    rule. A `ByteArrayOutputStream`'s bytes, or size, under a writer charset other than UTF-8
    are counted (its sink keeps text), and so is a `Scanner` over a directory (the OS's
    `FileNotFoundException` text).
  - **Counted primitives are refused (review round 8).** A counted stream or reader call with
    a primitive result (`read`, `skip`, `available`, `ready`, `transferTo`, `readInt`), on a
    stream class, on `DataInput`/`ObjectInput`/`Readable`, or on a receiver whose class (or a
    mod subclass's JDK base) is a stream class, is refused where every dispatched answer
    converges (`finish_invoke_dispatch`), as HotSpot's `FileStreams.call` refuses it: the
    host's neutral `0` passed for a byte count Java never gave, and `while ((n = in.read(b))
    != -1)` spun on it. Counted `Files` predicates (`exists`) still answer `false`; they are
    counted, and no loop waits on them.
  - **Every counted call sets the epoch (review round 8).** A call HotSpot counts on the
    model's behalf (`HostContext::record_unknown_host_call`) or a host-direct bridge call
    (`Door::Host`) that counted sets the file epoch unless it is file-inert, as the
    interpreter's own counted calls do.
  - **Unmodelled JDK constructors are counted (review round 9).** `StdHost`'s fallback used to
    answer every constructor no model handled with a clean `void`, so `new
    GZIPInputStream(fis)` (which reads its header from `fis`), `new ObjectOutputStream(fos)`
    (which writes one), `new Formatter(file)` (which truncates the file), `new
    RandomAccessFile(f, "rw")` (which creates it), and every constructor's own operand checks
    (`null`, a size <= 0) ran with no count, no poisoned stream and no epoch. Now every
    constructor of a `java/`, `javax/`, `jdk/` or `sun/` class that reaches the fallback is
    counted, with the usual effects (the stream it wraps poisoned, the epoch set). The two
    empty base constructors, `Object()` and `Record()` (every record's `super()`), stay
    answered: they leave nothing the host has not seen, and counting `Record()` would have
    turned every answer after a record's construction into a count (~90% of what the rule
    newly counted on the board and the real pack). HotSpot has no such fallback for mod
    bytecode: a JDK constructor there runs for real when `Audited` passes it, and is refused
    otherwise. The interpreted model session HotSpot runs reaches the same `StdHost`
    fallback, so the rule applies to it too. A mod subclass's `super(..)` into a JDK stream
    constructor (`class TextReader extends Reader`) is counted but does not poison the object:
    it is the mod's, and its overrides are its own code. Where the interpreter counts such a
    constructor and HotSpot runs it for real, the sandbox parity test lists the probe and its
    one extra count in `B1_CONSTRUCTORS`; the answers and every other count still match.
  - **Round 10 follow-ups.** The interpreter's JDK packages are `Policy.jdk`'s own list
    (`horizon_native_java::JDK_PACKAGE_PREFIXES`; `crates/decaf-hotspot/tests/jdk_packages.rs`
    parses `Policy.jdk` and fails if the two differ), so a constructor in `com/sun/` (not
    `com/sun/jna/`), `org/xml/sax/`, `org/w3c/dom/`, `org/ietf/jgss/`, `org/jcp/xml/dsig/` or
    `netscape/javascript/` is counted too. A `ByteArrayInputStream` slice whose
    `offset + length` overflows an `int` is counted (JDK 25 wraps it: `count` goes negative,
    `read()` is -1, `readAllBytes()` an `OutOfMemoryError`), and its zero-length `read` at the
    end is -1, as in JDK 25. A `Properties` is a collection from its construction, so
    `getProperty` after a counted `load` is counted; `load(InputStream)` leaves the stream at
    its end. `IOUtils.toString` honours its charset: UTF-8 (or `null`, the default) over
    valid UTF-8, or an ASCII-compatible charset over ASCII bytes, answers; anything else is
    counted.
  - **The allow-list covers the in-memory constructors (review round 9).** The text-constructor
    check runs once at the head of the dispatch chain (`io_text_constructor_gate`), and also
    decides `StringWriter`, `ByteArrayOutputStream`, `StringReader` and
    `ByteArrayInputStream`: a size that is not negative, a string that is not `null`, an
    array the model holds, and a slice that starts inside the array with a length that is not
    negative. A file named by `null` (`new PrintWriter((String) null)`) is counted, never a
    dummy in-memory sink.
  - **Modelled arms that cannot be exact are counted (review round 9).** `Files.writeString` of
    a `CharSequence` that is not a `String`, or an `APPEND` under a charset other than UTF-8 or
    onto bytes that are not valid UTF-8; `Files.newBufferedReader` over bytes that are not
    valid UTF-8 (at open, as `FileReader`; JDK 25's 8192-byte buffer decides where its
    exception lands); a byte above 0x7f or a byte array into a `ByteArrayOutputStream` or
    `PrintStream` (their sinks keep text); a `null` string written to any writer but the two
    encoders (each class answers its own way); `Properties.load` from a closed, counted or
    already-read stream; a `null` array read or written through a byte stream (JDK 25's NPE is
    the JVM's helpful one, naming the JDK method's local: counted at the top of `invoke_io`,
    by `closed_channel_write` and by HotSpot's `stream_call`; round 11b made the file-stream
    `write` arms behind that check count a `null` array too, where they threw a bare NPE).
  - **Every counted stream primitive is refused (review round 9).** Also on a JDK filter's
    forwarded call (counted under `InputStream`), on the opaque-argument path (a mod's filter
    reading into an opaque buffer), and on `StreamTokenizer.nextToken`. An in-memory sink
    (`ByteArrayOutputStream`, `StringWriter`) is a stream the model follows, so a counted
    wrapper around one poisons it.
  - `FileWriter` checks in the JDK's order: a negative length, then a null string (the JDK's
    helpful NPE text), then the range (`StringIndexOutOfBoundsException("Range [1, 11) out of
    bounds for length 3")`), then closed (`"Stream closed"`, lower case, unlike
    `FileOutputStream`'s `"Stream Closed"`); `flush` after close throws too. `write(int)` keeps
    the low 16 bits (`0x10041` writes `A`).
  - In the interpreter, a zero-length `write(b, 0, 0)` or `write(new byte[0])` after close
    succeeds, and a zero-length read after close answers 0, as on the JDK.
    `FileInputStream.read`'s bad range has no message; the channel streams' says
    `Range [0, 0 + 5) out of bounds for length 1`. HotSpot counts every call on a closed
    stream but `close`, and every bad range (review round 3).
  - `getClass()` on a stand-in is the JDK class (`java.io.FileOutputStream`): the rewrite
    follows every `getClass()` call with `FileStreams.jdkClass`, which maps a stand-in class and
    passes any other. `Object::getClass` as a method reference goes through a forwarder
    (`FileStreams.classOf`) that does the same. A `Files` channel stream's `getClass()` is
    counted (round 2): its JDK class (`sun.nio.ch.ChannelOutputStream`) is no superclass of
    the stand-in, so `isInstance` or `cast` on it would answer wrongly.
  - `raise` throws a null message as null, and a class with no `(String)` constructor
    (`ClosedChannelException`) is built with its no-arg one.
- **Allow-list.** `HostContext::stream_verdict` decides each call before the interpreter runs
  it, under the rules in "Files": every path an open names must pass the strict path rule, and
  nothing at or above it may be unknown. HotSpot answers only:

  | Call | Answered when |
  |---|---|
  | `FileInputStream(String\|File)`, `FileReader(String\|File)`, `FileReader(…, UTF_8)` | the file is known, exists, is no directory, no other stream is open on it (`FileReader`: but for text readers of a declared file, rule 4), and (`FileReader`) its bytes are UTF-8 |
  | `FileOutputStream(String\|File)`, `FileOutputStream(…, false)` | writes are on, the path is an existing file or a new one in a known directory, and no other stream is open on it |
  | `FileWriter(String\|File[, boolean])`, `FileWriter(…, UTF_8[, boolean])` | as `FileOutputStream`, and an append starts from a known file whose bytes are UTF-8 |
  | `Files.newBufferedReader(p[, UTF_8])` | a `BufferedReader` over the `FileReader` stand-in for `p` (a missing file answers the model's `NoSuchFileException`) |
  | `Files.newBufferedWriter(p[, UTF_8][, CREATE, TRUNCATE_EXISTING, …])` | a `BufferedWriter` over the `FileWriter` stand-in for `p`, with the options `newOutputStream` takes (round 11: night-config's `WRITE, CREATE, TRUNCATE_EXISTING` is the default open, `Models.createOrTruncate`) |
  | `Files.newInputStream(p[, CREATE])` | Existing files follow the `FileInputStream` rules. With no options, a proven missing file throws `NoSuchFileException` with the given path, even below missing directories. The nearest existing ancestor must be a known directory. With `CREATE` alone the immediate parent must be known. Neither open creates a file (`FileProbe.channelDefaultMissing`, `FileProbe.channelCreateMissing`). |
  | `Files.newOutputStream(p[, CREATE, TRUNCATE_EXISTING, …])` | no options, or `CREATE` and `TRUNCATE_EXISTING` with only `WRITE`/`SYNC`/`DSYNC`/`SPARSE` (Sound Physics' configs), under the `FileOutputStream` conditions; over a file only readers hold, the readers are retired (rule 4) |
  | `write(int)`, `write(byte[])`, `write(byte[], int, int)` on a byte stream | the stream is open, its file known, the array non-null and the range valid |
  | `FileWriter.write(int\|String\|String, int, int\|char[]\|char[], int, int)` | open, known file, valid range, and no surrogate anywhere in the text written |
  | `read()`, `read(byte[])`, `read(byte[], int, int)`, `readAllBytes()`, `available()` | open, known file, valid range |
  | `readNBytes(int)` | open `Files.newInputStream` channel on a known file, nonnegative length. A fresh array holds at most the remaining bytes, including an empty array at EOF |
  | `skip(long)` | `0 ≤ n ≤` what is left (byte streams), `n ≥ 0` (`FileReader`) |
  | `FileReader.read()`, `ready()` | open, known file |
  | `FileReader.read(char[], int, int)`, `read(char[])` | open, known file, non-null array, valid range (then composed from `read()`) |
  | `flush()` | open, known file |
  | `close()` | a stream the model holds: it answers `void` and keeps an unknown file unknown. A stream whose constructor was counted closes counted |

  Everything else is counted, and sets the epoch unless it is a read on the allow-list ("Files",
  rule 1):
  other charsets, other open options, null operands, a second stream on a file, a stream on an
  unknown file, any call on a closed stream other than `close`, out-of-range arguments,
  surrogates, `read(CharBuffer)` (counted by the stand-in), and reflection or a method handle
  aimed at a stand-in (`Boundary`'s reflection guard and lookup check; the stand-in is
  poisoned, `FileStreams.poison`). A counted call that returns a number (`read()`, `ready()`,
  `skip`) or a `Class` has no Java placeholder, so HotSpot refuses it at the call (#705),
  where the interpreter answers a closed reader's `IOException("Stream closed")`. A counted
  constructor still makes its stand-in; every call on that stream is counted too
  (`bridge::State::counted_streams`). The whole-file `Files`/`File` models run through the
  interpreter's gate in their own runtime; `Boundary.model` counts a whole-file call under a
  stream the session holds open before it gets there (rule 4), but for a whole-file write
  over a file only readers hold, which goes ahead and retires them (round 11b), and
  `Files.exists` on a declared file only text readers hold.
- *Interpreter.* `Files.newOutputStream(p).write(int)` (`OutputStream#write(I)V`) writes the
  byte at the stream's position, as the bulk writes do.
- **Sessions.** `FileStreams`' collected-marker queue is JVM-wide, and a JVM can host one
  session after another. The markers HotSpot hands Java are prefixed with the session's number
  (`"<n>|java/io/FileWriter#3"`, `State::stream_session`), so a marker from another session is
  counted, never confused with this session's object of the same number. A session replaced
  mid-run (a route bound late, `ensure_models_bound`) hands its stream tables to the next one
  (`HostSession::finish_keeping_streams`, `adopt_streams`).
- **Differences left.** A constructor reference to a modelled class is HotSpot-better: the
  interpreter's method-handle path never reaches its stream model and counts the stream's calls;
  HotSpot answers them.

The differential probe `fixtures/FileProbe.java` checks each modelled member against the
interpreter, along with the cases above that stay counted or refused (see "Checks and
measurements").

A null receiver at a boundary site (SELECT, counted, guarded or modelled virtual call) used to
throw `NullPointerException` from `Boundary` itself (entityculling's `TRansition`). The rewrite
now checks the receiver before linking. If it is null, it runs the original invoke instruction
on it, with the arguments already evaluated, so the JVM raises its own NPE at the call with its
own helpful message. The loader drops local-variable tables (above), so the message names the
local by slot (`"<local0>"`), as it does for any NPE in a rewritten method.
`Boundary.receiverTarget(null)` keeps a fallback that raises the same JVM NPE through a method
handle.

## A process without a network

Whether a host answers is a fact about the machine, so an open connection, a socket and a DNS lookup
count or refuse. One case is certain: a process that has no network. Real Fabric started in the same
network namespace fails there too, in the same JDK code, and nothing can leave the process.
`Offline.java` checks for it at each use:

- `/proc/net/dev` lists `lo` and nothing else, and `/proc/net/fib_trie` and `/proc/net/if_inet6` are
  empty: the loopback is down and no address exists, 127.0.0.1 included. `unshare -rn` gives this.
- A member that connects to a host given by name also needs a lookup that stays in the process (see
  "Host names").
- `java.net.useSystemProxies` is off, as a property and in the JDK's `conf/net.properties`.

A check that cannot be made, as on another OS, means there may be a network. Then these run in the JDK:

| Member | Condition |
|---|---|
| `new URL(String)` and `URL#openConnection()` for `http` and `https` | no network. The connection is the JDK's own. |
| The request setters and getters of that connection, and `disconnect` | a connection made above |
| Its `connect`, `getResponseCode`, `getInputStream` and the other members that connect | that, no network, and a literal address or lookups that stay in the process |
| `new DatagramSocket()`, `connect(InetAddress, int)`, `getLocalAddress`, `isBound`, `isConnected`, `isClosed`, `close` | no network, and the JDK's own class. A subclass is refused. |
| `InetAddress.getByName` of a dotted IPv4 address | always: the JDK parses it. Any other name counts. |

An interface can be added later, so the files are read again at each of these calls. Two windows stay.
One lies between the check and the JDK's call: whoever adds an interface in it (another process with
rights over this namespace) could let that one packet out. The other is a port bound earlier. It goes on
listening, but `accept` always counts, so a peer waits in the kernel and no mod code reads from it.

With a network, every row but the last counts or refuses as before. So a report from a machine with a
network and one from `unshare -rn` differ here, as real Fabric's two runs do.

## Host names

A URL looks its host up when it is hashed or compared, so `new HashSet<>(List.of(url))` can send a name
out with no call of a mod's to count. So the check is not at the call site alone. The JDK (25) has one way
to a name service, the system-wide `InetAddressResolver`, for names and addresses, from any class and
thread. `NameLookups.java` becomes that resolver before any mod class loads. It passes a lookup on to the
JDK's own only when one of these holds at that moment, and refuses it otherwise ("the lookup of … may
leave the process"):

- `jdk.net.hosts.file` is set. The JDK then reads that file and nothing else.
- The process has no network (above), the C library hands names to no daemon (below), and no mod ships a
  resolver of its own. Real Fabric would ask that one, and Decaf does not run it.

One lookup is exempt: the game's Log4j asks for this machine's own name when it starts, on the thread that
starts it, before any mod loader exists.

**The C library.** A network namespace stops packets but no Unix socket, so a name can still leave through
a daemon. `Offline.lookups` reads what glibc reads, and takes everything it does not know as a way out:

| Source | Stays in the process when |
|---|---|
| `nscd`, asked before any other | there is no `nscd/socket` in `/run` or `/var/run` |
| `files`, `dns` | always: a file, and packets that go nowhere |
| `myhostname` | always: it reads this machine's name and addresses |
| `mymachines` | `/run/systemd/machines` is absent or empty. The module (systemd 219 to 262) asks machined over the system bus only for a name with a file there. |
| `resolve` | `/run/systemd/resolve` is absent, and there is no system bus or the installed module cannot use it. Up to systemd 246 the module asks resolved over the bus. From 247 it uses only a socket in that directory. Every `libnss_resolve.so.2` the dynamic loader could find is read for the two names. |
| `mdns*`, `wins`, `nis`, `sss`, `libvirt`, `ldap`, `db` and any other | never |
| no `hosts` line, or two | never |

A file that does not read, or a path that cannot be checked, is a way out too. The files are read again
at each lookup. Not looked for: a module put in by `LD_PRELOAD`, and an `nsswitch.conf` that someone
changed after a glibc older than 2.33, which reads it once, had read it.

**The routes.** `no_host_name_leaves_the_process_uncounted` (`tests/fabric_entrypoints.rs`) runs each of
these with a network, without one, and with a listener in place of `nscd`:

| Route | With a network | Without |
|---|---|---|
| `new URL(String)` | refused | runs, and hashing or comparing it asks the resolver |
| `URI.toURL()` | runs, and a lookup is refused | the same as above |
| `URL#openConnection()` to a name | refused | runs through the resolver. Counted when a daemon may hear it. |
| other `URL` constructors, `URL.of` | refused, counted | the same |
| `openStream`, `getContent`, `openConnection(Proxy)` | counted | counted |
| `InetAddress.getByName`, `getAllByName`, `getLocalHost`, `getHostName`, `getCanonicalHostName`, `isReachable`, `ofLiteral` | counted, but for `getByName` of a dotted address | the same |
| `new InetSocketAddress(String, int)`, `createUnresolved`, `new Socket(…)` with an address, `SocketPermission`, `URLClassLoader`, `SocketHandler`, `InitialContext` | refused or counted | the same |
| `SocketChannel` (a Unix address too), `DatagramChannel`, `System.inheritedChannel`, `NetworkInterface`, `HttpClient#send`, XML parsers, `ProcessBuilder#start` | counted | the same |

## Rewrite cache

Each loader memoizes the policy decision by symbolic owner, name, descriptor and invocation kind.
It checks inherited declarations only when the owner chain can reach a gated member. All loaders
share parsed platform class shapes. On a restart, the disk cache serves both transformed classes
and decisions to pass a class through unchanged.

**Layout.** There is one cache file per source jar. Its name is a SHA-256 of the JDK build, a
digest of the transformer's own classes, the loader class, the facts hash and the jar's
fingerprint. A class is an entry in that file, keyed by its entry name. A jar whose manifest
`Class-Path` names other jars is cacheable too: the resolved entries are part of the jar set, each
one is fingerprinted in the file name, and a class from a linked jar is cached in that jar's own
file. Only an entry the cache cannot watch keeps the jar uncacheable, such as a directory
classpath entry, an unreadable jar or a non-`file:` URL, because those classes would then be decided
by bytes no fingerprint covers. `URLClassPath` ignores a `Class-Path` entry that names another
scheme; this cache does the same. It also skips an entry that names no file at all, so that entry
supplies no classes: the cache records the missing path in its version (H9, `docs/hotspot/scale.md`),
and every file name changes once that file exists. Before this, appleskin's `jankson-1.2.3.jar` and
konkrete's `exp4j` and `asm` entries switched the cache off for every pack that held either mod.

**Transformer version.** The cache version is derived from the compiled classes that shape the
rewrite: `decaf.rt.sandbox.*`, `ModClassLoader`, `ShimFields` and `Lambdas`, with everything else
in the same `decaf.rt` artifact. A policy change therefore invalidates every cache file on the
next build. A test recompiles `Policy` with one action changed and expects a miss.

**Dependencies.** Each entry records the class resources the decision read. Platform classes need
no per-class hashing: the JDK build is part of the file name. Classes of a local jar use that jar's
fingerprint, and classes of a trusted parent jar, such as shims, use that jar's CRC32 and size,
computed once per JVM. Which jar a name belongs to follows the loader's lookup order: where a parent
jar and a mod jar both hold the class, the JVM loads the parent's copy for a parent-first name, and
the mod's copy only where the loader is child-first (`FabricClassLoader`'s delegation policy). A
dependency therefore names whichever copy the rewrite read, and the shim superclass walk records the
same thing. The fast path that answers a local jar from memory is used only for a child-first name;
a parent-first name asks the loader, so a class that exists on both sides cannot hide a changed
parent copy. Only a class from a directory classpath entry is hashed on its own. Dependencies whose
fingerprint the file name already contains are not recorded: the JDK build, the jar set and the
transformer decide the file name, so the whole file changes with them. An absent class and a parent
jar are still checked per entry, because neither is part of the name.

**Integrity and size.** A file starts with its payload format, ends with a CRC32 of its payload and
is published by an atomic rename. Its payload is checked before use. Missing, damaged and
unreadable files fall back to rewriting. Leftover `.part` files older than an hour are deleted, and
when the directory exceeds 512 MiB the least recently used files are evicted.

The default path is `~/.cache/decaf/hotspot/rewrites`. Set `-Ddecaf.rewrite.cache=/path` to choose
a trusted local directory or `-Ddecaf.rewrite.cache=off` to disable it. The cache stores executable
bytecode and must be writable only by the trusted launcher user. The fingerprints of mod and parent
jars are change detectors, not security controls. The file name is a SHA-256 of a version string
built from those CRC fingerprints, so it too is change detection, not collision resistance against
crafted jars. It is computed by `Sha256`, a small implementation in
this package, because `MessageDigest` costs 15–33 ms in a fresh JVM (the JCA provider framework
loads the security properties and the provider classes) and the name is needed before the first mod
class is rewritten. Everything that only needs change detection uses `CRC32`/`CRC32C`, which have a
native path.

**First-mod cost.** The classes a first mod loads are put into the application archive by
`ArchiveWarmup`, which `CacheTrainer` calls while training (see `vm.md`): the policy and its
tables, the jar and manifest readers, the resource-lookup path, the CRC and file plumbing, the
classfile API and the `java.util.logging` classes. Training only loads; nothing is initialized that
could install a handler or call a sandbox native.

## Game libraries

The parent class path serves the game's libraries (Guava, Gson, fastutil, JOML, netty, log4j, LWJGL, oshi, JNA and
the rest) to mods. Their code is never rewritten, so before H7's second adversarial round a call into one ran as
trusted code. Guava's `Files.write` and commons-io's `FileUtils.writeStringToFile` created host files, a Guava
`MoreExecutors` decorator ran a real worker thread, and oshi spawned a process, all with no count.

`LibraryPolicy` now classifies every parent-first library family by package prefix, and `Policy` consults it like
a JDK owner. A mod call reaches the boundary the same way a JDK call does: direct sites, constructors, method
references, and SELECT sites through a mod type (`class DuckMatrix extends Matrix4f`) whose selected declaration
is a library's. Five kinds:
- **MIXIN**: sponge-mixin, MixinExtras and ASM, the hand-written rules of the first round (mixin.md, "The
  mod-facing Mixin API").
- **REFUSE**: raw memory and native code, `org.lwjgl.system` (`MemoryUtil`), oshi (its `util.tuples` pass) and
  JNA. No count can describe what they did. One pinned plugin's two `Platform` checks run and count instead
  ("JNA's platform checks" below).
- **COUNT**: libraries for the host. Guava `io` and `util.concurrent`, commons-io, netty except its buffers,
  log4j `core` (the appenders; "Game logging"), the rest of `org.apache` but commons-lang3, the rest of LWJGL, and the real game's
  libraries the harness has no jars for (authlib, Jackson, ICU, jopt-simple, lz4 and so on). Every member counts;
  every constructor refuses, since a constructor has no value to count.
  Minecraft's authlib 10.0.77 belongs on the parent too, because the real launcher serves it there and a mod's
  descriptors name it: linking JourneyMap's chat listener needs `GameProfile`. Its presence only lets those types
  link. Calls still count and constructors still refuse. A read of its public `DISCOVERY_EXECUTOR` counts, since
  the field holds a real thread pool. `scripts/local_authlib.sh` checks and copies a local jar and never downloads.
  Minecraft's `com.mojang:logging` (`LogUtils`) is
  on the parent since the real-pack round (`scripts/fetch_mojang_logging.sh`, pinned, never from Mojang), so a mod
  sees the class as on a real server. It stays COUNT, except `LogUtils.getLogger()`, which answers the caller's
  logger from the game's Log4j binding ("Game logging").
  Guava `io` has one answered route, **Guava's file sink** (`GuavaSinks`):
  `Files.asCharSink(file, UTF_8).write(text)`, JourneyMap's config save. `asCharSink` opens nothing, so it runs and
  isn't counted. `write` runs Guava's own steps on the file model's `FileWriter` stand-in: open (truncating, or
  appending with `FileWriteMode.APPEND`), append, close. A step the model can't deliver counts as that `FileWriter`
  member and makes the file unknown. The mod holds a real Guava sink built over a path no JDK stream can open, so
  the sink can't reach a host file even if trusted code runs it. Everything else counts: another charset, a `File`
  subclass, a `CharSequence` that isn't a `String`, the sink's other members, and reflection
  (`guava_char_sink_writes_the_file_model`, tests/mixin.rs).
- **TAINT**: in-memory libraries with a few members that reach the host. Guava's other packages, Gson, fastutil,
  JOML, slf4j, the log4j API and its slf4j binding, netty buffers, commons-lang3, brigadier, DataFixerUpper, Mojang serialization and
  night-config. `LibraryMembers` lists the members that count or refuse, and everything else in an analysed
  package passes. A TAINT package the generator never saw counts.
  slf4j and the log4j API are bound to the game's Log4j ("Game logging"), so a logger, a marker and the MDC answer
  as in the game; the members whose answer is the game's logging state count. The real-pack round's stopgap,
  which counted every mod call into `LoggerFactory`, `MarkerFactory` and `MDC` while the parent's slf4j had no
  provider, is gone.
- **PASS**: annotations (errorprone, j2objc, jcip, checkerframework, jspecify).

Blanket PASS was wrong for some of the families the brief named pure, so they are TAINT, member by member.
fastutil has file IO in `it.unimi.dsi.fastutil.io` and parallel sorts on the ForkJoin pool. JOML has
absolute-address `*FromAddress` methods (refused). Guava's `cache` takes executors (`CacheLoader.asyncReloading`,
`RemovalListeners.asynchronous`), and `collect` has Java-serialization members.

The server's libraries with other than parent-first names (`oshi`, JNA, jopt-simple, lz4) are not
on the parent class path. `--fabric-server-jar` puts them on the mod loader
([fabric.md](fabric.md#the-servers-libraries)), where the rules for mod code apply to them, not the
families above.

A name is only a library while the parent defines it. A mod that bundles its own copy of a non-parent-first package
(night-config or Jackson on Fabric) runs that copy as rewritten mod code: `ModClassLoader` registers
`definesItself` through `Rewrite.localClasses`. Only one mod loader per JVM is supported, which is all Decaf runs.

**The generator.** `fixtures/LibraryGen.java` builds `LibraryMembers` from the jars on JDK 25. It is a taint
analysis over the libraries' bytecode:
- edges are static and special calls (exact), virtual and interface calls (symbolic owner), and the method
  handles of `invokedynamic` sites;
- sinks are JDK members whose `Policy.direct` action is not PASS, calls into COUNT and REFUSE families (whether or
  not the jars hold them) and into unanalysed TAINT packages, and members that take an `Executor` (except inside
  Guava `util.concurrent`, which is COUNT as a whole);
- a class with a tainted override that a caller cannot see (a hidden instance subclass) taints that class's
  constructors, to a fixpoint;
- a member reaching a REFUSE sink refuses, otherwise it counts; a tainted constructor always refuses.

After those rules reach a fixed point, a second pass propagates access to
current thread identity, monitor ownership and thread-local state. A method
that reaches only these additional sinks runs normally outside inline work.
It counts inside an inline task, where constructors on the same paths refuse
before invocation. This preserves ordinary Guava cache and Gson operations.
The existing exception for restoring an interrupt flag covers the
`interrupt()` instruction alone. Every `currentThread()` and
`Thread::currentThread` remains a separate input to the second pass.
The provider chooses the thread-local storage behind SLF4J and Log4j.
The second pass starts at the methods declared by `MDC`, `MDCAdapter` and
`ThreadContext` too. This includes a captured `MDCCloseable.close()` through
its call to `MDC.remove` and the game binding's `Log4jMDCAdapter.put` through
`ThreadContext.put`. Only the mod's call counts, once. Outside the task the
same closeable removes the key normally. Regenerate `LibraryMembers` before
`GatedMembers` so the interface dispatch table includes conditional guards.

For a parent library method declared with a conditional guard,
`Lookup.findVirtual`, `findStatic` and `unreflect` run the JDK access checks
and return a handle that applies the direct call's guard at invocation.
A mod can bind that handle with `MethodHandle.bindTo` outside a task and
invoke it inside one. The handle is an adapter, so it cannot be cracked as
a direct handle with `revealDirect`. Conditional constructors, special
invocation and `Lookup.bind` still refuse at lookup.

For a passing JDK interface member listed in `GatedMembers.interfaceSelects`,
`findVirtual` and `unreflect` also select the implementation at invocation,
as the direct rewrite does. For example, the same `Closeable.close` handle
can run a mod's own close method and count a captured `MDCCloseable.close`
in an inline task. Outside the task both run normally. Ordinary
`Method.invoke` already checks the selected override and counts a skipped
call at `Method.invoke`. Other passing supertypes remain outside this
handle selection rule.

Some sinks are harmless or out of a mod's reach, and the generator excludes them with a reason in the code:
environment and clock reads, `Random`, `Charset` identity and the coders, `printStackTrace` to a given stream, the self-interrupt
idiom, `PrivilegedAction#run`, Guava's internal executor and proxy use, the slf4j and log4j provider bootstrap,
fixed-target reflection (log4j `StackLocator`, slf4j `SubstituteLogger` and the like), IO through a caller-supplied
stream or channel, Gson's reflective binding, and `Unsafe` on an object with an offset. Static initializers are not
analysed (they run once, at the library's first use, for the host as well); `LibraryGen --list` prints them as
`CLINIT` lines.

**Console, exposed constructors and dead edges (hotspot-slf4j-binding round 2, 2026-12-09).** Three rules came
from the review of the game-logging binding:
- A library's `getstatic` of `System.out`, `System.err` or `System.in` is a COUNT sink ("the host's console"), and
  so is the no-argument `Throwable#printStackTrace()`. Before, slf4j's `Reporter` and `Util.report`, log4j's
  `StatusConsoleListener` and similar members printed to the host's console and passed. A read that is only
  compared by identity (`is == System.in` in fastutil's `BinIO`, the next instruction an `if_acmp`) is exempt.
- A public, non-final TAINT class with a public or protected constructor whose overridable methods or visible
  fields name a game-logging handle (`LibraryPolicy.GAME_LOGGING_HANDLES` or anything in log4j-core) has its
  constructors refused (`--why` prints the reason). A mod subclass would otherwise be handed that handle: a
  subclass of `Log4jLoggerFactory` overriding `newLogger(String, LoggerContext)` receives the game's context. The
  refusal does not propagate, since library code that builds the same class (the binding's own provider) is not
  a mod subclass. The rule is per class shape, so any future library class of that shape is caught too.
- `LibraryGen.BOUND` lists edges a fixed bytecode fact makes dead after the parent has initialized logging, each
  with its reason: `LoggerFactory#getProvider` only initializes while `INITIALIZATION_STATE` is 0, `MDC#getMDCAdapter`
  only binds while the adapter is null, and `getLogger(Class)` warns only under the host property
  `slf4j.detectLoggerNameMismatch` (a residual, see "Game logging").

38 members change: fastutil `BigArrays#main` and commons-lang3 `ExceptionUtils#printRootCauseStackTrace(Throwable)`
PASS → COUNT; slf4j `Reporter`, `Util#report`, `MessageFormatter`'s `format`/`arrayFormat`/`basicArrayFormat` (a
throwing argument `toString` reaches `Reporter#error`) and `LoggerFactory`'s provider search → COUNT; log4j
`StatusLogger` and `StatusConsoleListener` members → COUNT and their constructors, `AbstractLoggerAdapter#<init>`,
`Log4jLoggerFactory#<init>` and `SimpleLoggerContextFactory#<init>` → REFUSE. Netty, Guava, gson and fastutil's
buffered streams are unchanged, and `LoggerFactory.getLogger`, `Logger#info` and `MDC` still pass.

**COUNT families the jars hold (hotspot-librarygen, 2026-12-08).** Before this round a call into a COUNT or REFUSE
class the jars contained was walked like library code: netty-common (`io/netty/util/`, COUNT) beside the TAINT
`io/netty/buffer/`, Guava `util/concurrent` beside `cache/`. So `ByteBufUtil#encodeString` passed although it
allocates off-heap from `ByteBufAllocator.DEFAULT` and uses `CharsetUtil`'s thread-local encoder cache. Such a
call is now a sink, and the edge is still walked, so a refused sink further in still refuses. `LibraryGen.INERT`
is the allow-list of COUNT-family members read whole and found to have no host effect: exact classes or exact
members with descriptors, each with a one-line reason, never a prefix. An entry is a leaf (not walked into),
changes only the analysis (a mod's own call into netty-common still counts), and `LibraryGen` fails on an entry
the jars don't hold. It holds Guava's `ExecutionError`, `UncheckedExecutionException`, the completed and settable
futures, `directExecutor`, `getUninterruptibly`, `ListenableFuture#addListener` and `Futures#transform` (the
members `LocalCache` uses, each the counterpart of a `CompletableFuture` member Policy passes). For netty it holds
`IllegalReferenceCountException`, `ObjectUtil`, `MathUtil`, `SWARUtil`, `RefCnt`, the abstract
`ReferenceCounted#refCnt`/`release`, `PlatformDependent`'s configuration flags and VarHandle getters, and a few
pure `StringUtil`/`AsciiString` members. Recyclers, leak trackers, `CharsetUtil`'s coders, `FastThreadLocal`,
direct buffers, `allocateUninitializedArray`, `PlatformDependent`'s Unsafe array accessors (the protected
`_getByte` family reaches them with an unchecked index) and `ByteProcessor#process` (a caller callback) stay sinks.

The result: Guava's table is unchanged; 841 netty members move (782 PASS → COUNT, 59 PASS → REFUSE, all in
`io/netty/buffer` and `io/netty/buffer/search`). `AbstractByteBuf`'s `getCharSequence`, `toString(Charset)`,
`forEachByte` and `setCharSequence` reach such sinks and override abstract `ByteBuf` members, so every buffer
constructor refuses and the factories count (`Unpooled#wrappedBuffer([B)`, `copiedBuffer`, `compositeBuffer`).
Reads and writes on an existing buffer (`getByte`, `readInt`, `writeBytes`) still pass. The
`AdvancedLeakAware*` buffers (363 members) count throughout; their methods record into the global leak detector.

From the harness's pinned jars it gates a little under 2,900 members (2,059 counted, 839 refused; re-review 2 B3 added `ClassPath$ClassInfo#load` and log4j's `Provider#loadLoggerContextFactory`/`loadThreadContextMap`, which reach the gated `ClassLoader#loadClass(String)`). The corpus's mods use three of them, all real
effects: night-config's `GenericBuilder#build` (BetterF3, NeoForge's configs), netty's
`Unpooled#wrappedBuffer(ByteBuffer)` (refused, e4mc) and fastutil's `IntArrays#stabilize` (sodium). `new Gson()`,
`GsonBuilder#create`, `ImmutableList.of`, `CacheBuilder#build`, `IntArrayList`, `RecordCodecBuilder`,
`LoggerFactory.getLogger`, `LogManager.getLogger` (the game's real binding, "Game logging") and `new Matrix4f`
all pass. `Unpooled.buffer` passes too,
but only through the abstract-dispatch gap below.

`scripts/fetch_gamelibs.sh` (sourced by `fetch_inputs.sh`) fetches oshi, JNA and LWJGL by pinned SHA-256 for the
checks:
- `library_policy_covers_the_parent_libraries` runs `LibraryGen --check`, which fails when the committed table
  differs from the jars, and `--coverage`, which fails when a package of a parent jar or a prefix in
  `FabricClassLoader`'s parent-first list has no family.
- `parent_library_calls_are_gated` drives Guava, commons-io, executor, oshi, `MemoryUtil`, JNA, method-reference
  and duck-type calls from a mod and checks each counts or refuses with no host file, plus the pure calls that
  must pass with no unknown host call.

`GatedGen` reads the same jars (`--lib`), so a library class a mod can extend adds its gated members to
`GatedMembers`. That includes the non-PASS members of Mixin, MixinExtras and ASM's extendable classes.

Remaining gaps:
- The tables come from the harness's pinned library versions. A real game's different version of a TAINT library
  is classified by the old table; a library family the harness lacks counts whole.
- A parent class outside every family passes. The coverage test guards the harness's jars only.
- Abstract dispatch onto an object no gated call built. The dangerous-class rule taints constructors, so it
  assumes a mod gets a library object whose methods reach the host only from a gated call. Static singletons
  (`ByteBufAllocator.DEFAULT`, `Unpooled.ALLOC`, built in static initializers) and buffers the game hands a mod
  break that: `ByteBufAllocator.DEFAULT.buffer(16)` is the abstract `ByteBufAllocator#buffer(I)` and passes, and so
  do `ByteBuf#release()` on a pooled game buffer and `Unpooled.buffer()`. Closing it needs a receiver-aware rule
  (taint the declarations a host-built dangerous class overrides), which would also count most `ByteBuf` reads,
  since the `AdvancedLeakAware*` overrides record on every call.
- Static initializers run unchecked, once. Gson's built-in `InetAddress` adapter resolves a name in
  `fromJson(…, InetAddress.class)`; netty's and log4j's bootstrap read properties and files.
- Library reads of the environment and clock are not counted. Library console output is counted where the library
  names `System.out`/`err` itself; a `PrintStream` the host built earlier and stored (log4j's `SimpleLogger`) is
  not seen. `Rewrite.deniedField` refuses a mod's read of a library's `PrintStream` field
  (`SimpleProvider.Config.INSTANCE.stream`, LWJGL's `APIUtil.DEBUG_STREAM`, the only public ones).
- Gson can construct any class with a no-argument constructor, mod or JDK. Constructing a gated JDK class that way
  runs its constructor unchecked.

## Game logging

Minecraft binds slf4j to Log4j: `log4j-slf4j2-impl` and `log4j-core` sit on its class path next to `slf4j-api` and
`log4j-api`. The parent class path used to have only the two APIs. slf4j then handed a mod `NOPLogger` (name
`NOP`, every level off, arguments never formatted), `BasicMarker` and an MDC that forgot every value, and log4j-api
fell back to its `SimpleLogger`. Those answers passed, and the game gives none of them. The real-pack round's
stopgap counted every mod call into `LoggerFactory`, `MarkerFactory` and `MDC`. This section is the real fix, and
it replaced the stopgap.

**The jars.** `scripts/fetch_logging.sh` (sourced by `fetch_inputs.sh`) puts `log4j-core` and `log4j-slf4j2-impl`
2.26.0 in `scratch/libs`, pinned by SHA-256, and checks that the `log4j-api` 2.26.0 and `slf4j-api` 2.0.17 from
`libs.tgz` are the game's. The versions and hashes come from the real Fabric 26.3 server's library list
(`crates/horizon-native-java/src/fabric_server_bootstrap_classes_26_3.txt`), and NeoForge 26.3.0.101's
`unix_args.txt` names the same versions. Maven Central's jars are byte-identical to the game's. Nothing is
fetched from Mojang.

**The configuration.** `decaf.rt.logging.GameLogging` installs what the real launcher installs. Each
configuration is built with Log4j's own classes (levels, `MarkerFilter`, `ThresholdFilter`, `RegexFilter`,
`PatternLayout`), so Log4j itself makes every level and filter decision. The launcher picks it, and the choice
differs by loader and side:

| `GameLogging.Config` | Who uses it | Real source |
|---|---|---|
| `SERVER` | A vanilla or Fabric dedicated server (`fabric::Plan::open`, side `SERVER`) | `log4j2.xml` in Mojang's `com.mojang:logging:1.7.12`, which Log4j finds on the class path (nothing sets `log4j.configurationFile`). Root INFO with a `NETWORK_PACKETS` DENY marker filter. Appenders: SysOut, File, ServerGuiConsole, Tracy |
| `FML_SERVER` | A NeoForge dedicated server (`loader::neoforge`) | FML's `net/neoforged/fml/startup/log4j2.xml` (fancymodloader loader 12.0.12), installed by `Entrypoint.overwriteLoggingConfiguration`, which also sets `log4j2.disable.jmx`. Root ALL; configuration filters: WARN and above ACCEPT, twelve markers DENY, `FORGEMOD`/`LOADING`/`CORE` ACCEPT. INFO for `com.mojang`, `net.minecraft` and FML's `ClassTransformer`; netty's two regex filters. Console, ServerGuiConsole and File at INFO, DebugFile at DEBUG. The `${sys:forge.logging.*}` lookups take their defaults |
| `CLIENT` | A vanilla or Fabric client (`fabric-client`) | The launcher's `-Dlog4j.configurationFile=client-1.21.2.xml` (the 26.3 version JSON's `logging.client`). Root INFO with the same marker filter. Appenders: SysOut (`LegacyXMLLayout`), File, Tracy |
| `FML_CLIENT` | A NeoForge client (`--kind client`) | `CLIENT`'s XML: FML's `Entrypoint.startup` calls `overwriteLoggingConfiguration` only when `hasCustomLoggingConfiguration()` is false, and that checks `log4j2.configurationFile`, `log4j.configurationFile` and `LOG4J_CONFIGURATION_FILE`, one of which the launcher sets. So no JMX property and no FML XML, but FML's `Logging` markers (below) |

A launcher installs its configuration before the first mod loader opens. `Boundary.initializeLogging`, which every
`ModClassLoader` runs, falls back to the dedicated server's configuration for whichever loader's shims the parent
serves.

**Silent appenders.** Each real appender becomes `Log4jBinding.Silent`, with the same name, level and layout
pattern. It formats each event exactly as the real appender does and then writes the text nowhere. Formatting is
the part a mod can observe. Log4j calls the mod's objects while it formats: `toString` of a parameter it
formats lazily, a mod `Message`'s `getFormattedMessage` once per appender, and a mod `Throwable`'s `getMessage`,
`getLocalizedMessage` and `getStackTrace` once per appender that renders it. The stand-ins differ from the real
appenders only where a mod cannot look:
- the bytes go nowhere: no console, no `logs/latest.log`, no GUI queue;
- Tracy is left out. On a server, and on a client without `--tracy`, it has no listener, and
  `LogListeners.Target.post` returns before formatting;
- FML's `%highlightForge` and terminalconsoleappender's `%minecraftFormatting` only rewrite the text their inner
  pattern produced, so the inner pattern is kept. FML's `%tEx` is `Log4jBinding.FmlThrowable`: core's
  `ThrowableProxy` rendering, as FML's converter calls it, with a plain text renderer in place of FML's
  `ExtraDataTextRenderer` (which only appends transformer audit text);
- Mojang's `LegacyXMLLayout` is `Log4jBinding.legacyXml`: the calls it makes on the event, in order;
- there is no JVM shutdown hook. Decaf owns the process's shutdown.

The appenders also format the event's timestamp and thread name. A mod never sees that text.

**Why the answers are the game's.** `tests/logging/LogRows.java` asks 76 questions. They cover logger names and
classes, every level with and without the game's markers, how often each argument, message and throwable is
formatted (counted by the probe's own `toString`, `getFormattedMessage` and `getStackTrace`), event-builder
classes, marker identity and links, the MDC and Log4j's `ThreadContext`. `tests/logging/oracle/oracle.sh` ran
the probe as a mod on the real Fabric 26.3 server and the real NeoForge 26.3.0.101 server (each under
`unshare -rn`), and under the launcher's client configuration. Its rows are `tests/logging/*.txt`, and the three
configurations differ a lot. A Fabric server never formats a debug argument and renders a throwable three times
(`3/3/3`). On NeoForge, debug and trace are on, marker filters decide, and a throwable is read `5/4/5`. The
client's XML layout asks a `MultiformatMessage` for its formats. The root logger's `NETWORK_PACKETS` filter shows only in what the appenders render, since Log4j formats a parameterized message when it creates the event, before the logger's filters: the real server reads a filtered throwable `0/0/0`. `tests/game_logging.rs` installs each
configuration in a plain JVM and gets every row exactly, with nothing on stdout or stderr.
`fabric_mods_log_through_the_games_log4j` (tests/mixin.rs) and `neoforge_mods_log_through_fmls_configuration`
(tests/neoforge.rs) run the same probe as a Decaf mod and get every row but the counted ones below. The probe's
throwable answers one fixed frame from its `getStackTrace` override, on both sides: `super.getStackTrace()` would
end in whatever launched the mod, which on Decaf is its own launcher, and reading that counts (M-stack,
[bridge.md](bridge.md)). How often logging reads a trace doesn't depend on its frames, and `tests/game_logging.rs`
checks the rows against the recorded ones with the fixed frame.

**Nothing a mod supplies changes it.** `GameLogging.install` runs on the parent with the parent as the thread's
context loader. It sets the `ConfigurationFactory` programmatically, so Log4j never looks up `log4j2.xml`,
`log4j2-test.xml` or a `log4j2.configurationFile`, and every context gets the same configuration, including one a
later call creates. Log4j's properties (`log4j2.component.properties`), its provider and plugin registries, and
slf4j's provider, MDC adapter and marker factory are all read and bound there, once, from the parent. A mod's
own copies are never consulted. `a_mods_logging_configuration_changes_nothing` bundles a `log4j2.xml`, a
`log4j2-test.xml`, a component properties file that names another configuration, factory, context selector and
context factory, and service files for both providers. Every answer stays the same, and nothing prints.
`log4j-core` stays a COUNT family: a mod cannot reach `LoggerContext`, `Configuration`, `Configurator`, an
appender or a `LoggerConfig` except through a counted call.

**Counted state.** Some answers come from the game's logging state at that moment, not from the configuration, so
they count (`LibraryPolicy.gameLoggingState`):
- `LogManager.getContext`, `getFactory`, `setFactory` and `shutdown`, and the adapter's routes to a context (`AbstractLoggerAdapter`'s and
  `Log4jLoggerFactory`'s `getContext`, `getLoggerContexts`, `getLoggersInContext`, `contextShutdown` and `close`).
  Which context a caller gets is the context selector's choice (FML's `MLClassLoaderContextSelector`), and a context
  answers `hasLogger` for the game's loggers.
  - **`vmp-fabric` (`LogManager#getContext(false)`):** on real Fabric 0.20.1 + MC 26.3, `LogManager.getContext(false)`
    returns the live `org.apache.logging.log4j.core.LoggerContext` configured from `com.mojang:logging:1.7.12`'s
    `log4j2.xml` (server: `SysOut`, `File`, `ServerGuiConsole`, `Tracy`; client: `SysOut`, `File`, `Tracy`).
    `vmp-fabric`'s `VMPMixinPlugin.onLoad` calls `AsyncAppenderBootstrap.boot()`, which immediately checks
    `instanceof org.apache.logging.log4j.core.LoggerContext`, calls `coreCtx.getConfiguration()` (`log4j-core` COUNT
    family), reads `absCfg.getAppenders()`, iterates `coreCtx.getRootLogger().get().getAppenderRefs()`, constructs
    `AsyncAppender` wrappers via `AsyncAppender.Builder`, calls `async.start()` (spawning real
    `AsyncAppenderEventDispatcher` daemon threads inside unrewritten `log4j-core`), and rewires every `LoggerConfig`
    with `removeAppender`/`addAppender`. Passing `LogManager#getContext(Z)` through cannot be honest or safe: Decaf's
    `Log4jBinding.GameConfiguration` holds `Log4jBinding.Silent` stand-in appenders and omits `Tracy`, mutating the
    shared JVM-wide `LoggerContext` corrupts logging across the host process, and starting `AsyncAppender` background
    threads breaks the deterministic synchronous formatting counts pinned by `tests/logging/LogRows.java` (`3/3/3`).
    Returning a fake non-`core.LoggerContext` would violate the honesty rule (wrong answer in a `ran-clean` run).
    `LogManager#getContext(Z)` therefore stays counted.
- `LogManager.exists`, `MarkerManager.exists` and `clear`, and `IMarkerFactory.exists` and `detachMarker`: which
  loggers and markers the game has made so far;
- the logging system's own handles, whole (`LibraryPolicy.GAME_LOGGING_HANDLES`): `LoggerContextFactory`,
  `spi.LoggerContext`, `Terminable`, `LoggerContextShutdownEnabled` and `LoggerContextShutdownAware`
  (`terminate()` on the game's context turns every logger off), `LoggerAdapter#close`, `StatusLogger` and
  `StatusConsoleListener` (the launch's buffered status data, the listeners, and a stream to the host's stderr;
  their constructors refuse) and slf4j's `LoggerFactoryFriend` (`reset` reruns provider discovery);
- log4j `PropertiesUtil`'s `addPropertySource`, `removePropertySource` and `reload`, which change what every later
  property read in the JVM answers.

A mod cannot subclass its way to these either. `Log4jLoggerFactory#newLogger(String, LoggerContext)` is protected
and overridable, so a subclass would be handed the game's context; its constructor and `AbstractLoggerAdapter`'s
refuse, by the generator's exposed-constructor rule ("Game libraries"), which applies to every class of that
shape. `a_mod_cannot_reach_the_games_logging_state` (tests/mixin.rs) runs one attack per hole from a mod
(`tests/logging/Holes.java`): each is refused or counted, the game's logger is still on afterwards, and nothing
reaches stdout or stderr. `logging_state_members_are_gated` checks `Policy.direct` for every member above.

**Markers the game links.** Named markers live in one global registry, and the game links some of them.
`net.minecraft.network.Connection`'s static initializer makes `NETWORK_PACKETS` a child of `NETWORK`, and
`PACKET_RECEIVED` and `PACKET_SENT` children of `NETWORK_PACKETS`. On both real servers none of these links exists
yet when mods initialize (the oracle's `link.*` rows). They appear once anything loads `Connection`, which another
mod's code may do, and they change `contains`, `hasReferences` and the `NETWORK_PACKETS` filter's decision for a
child. Decaf runs no game class initializers. A mod's lookup by one of those three names therefore counts
(`GameMarkers`, a MODEL on `MarkerFactory.getMarker`, `IMarkerFactory.getMarker`, `Log4jMarkerFactory.getMarker`
and `getLog4jMarker`, and the `MarkerManager.getMarker` overloads), and every other lookup runs as is. `getDetachedMarker` on `MarkerFactory`, `IMarkerFactory` and
`Log4jMarkerFactory` is in the same model: the binding answers it with the global marker, not a detached one.
On NeoForge, FML's `Logging` class gives `FORGEMOD` the parent `LOADING` before any mod loads, so the
`FML_SERVER` and `FML_CLIENT` installs do the same (the real server answers `FORGEMOD[ LOADING ]`). The client
evidence is FML's own bytecode: `AutomaticEventSubscriber.inject` reads `Logging.LOADING` unconditionally, and
`FMLModContainer.constructMod` calls it for every mod after construction, so `Logging`'s initializer has run
once the first mod (NeoForge's own) is built, on either side.

**Minecraft's `LogUtils`.** `scripts/fetch_mojang_logging.sh` puts the game's `com.mojang:logging` 1.7.12 on the
parent class path (pinned by SHA-256, from agentbox storage, never from Mojang), and `com/mojang/logging/` stays a
COUNT family. One member is answered: `LogUtils.getLogger()`, which most mods use for their `LOGGER` field. Its 26.3
bytecode is `LoggerFactory.getLogger(STACK_WALKER.getCallerClass())`, and slf4j's `getLogger(Class)` is
`getLogger(clazz.getName())` (plus the host-property warning above). `decaf.rt.sandbox.MojangLogging` gives the call
site's class name to the game's `LoggerFactory.getLogger(String)`, so the mod gets the same object its own
`LoggerFactory.getLogger(thatName)` returns. The call site's class is the caller `StackWalker` reports, except for
two routes that count instead: a method reference (`LogUtils::getLogger` as a `Supplier`, whose real caller is
whoever runs `get()`, since the lambda proxy is a hidden frame) and a site in a hidden class. `isLoggerActive` (the
game context's state), `configureRootLoggingLevel` (it changes the game's root level) and `defer` still count. The
static fields are answered exactly: `FATAL_MARKER` is a plain `getstatic` that runs `LogUtils.<clinit>`
(`MarkerFactory.getMarker("FATAL")`) on the game's slf4j and returns the game's own `Log4jMarker`, and
`FATAL_MARKER_ID` is the compile-time constant `"FATAL"`. `logutils_get_logger_is_the_callers_slf4j_logger` (tests/mixin.rs) checks a static field
initializer and a lambda body (answered, named after their own classes) and a method reference (counted).

Remaining gaps:
- A mod's own `org.slf4j.Marker` implementation (not the binding's `Log4jMarker`) passed to a logger is converted
  through the registry by its name inside `Log4jLogger`, which no site sees. One named `PACKET_SENT` or
  `PACKET_RECEIVED` gets a filter decision that depends on whether `Connection` has loaded.
- Cross-mod state: one mod's markers, `ThreadContext` entries and logger levels are visible to the next mod in the
  same JVM, as in the game. Decaf's per-jar verdicts run each mod alone.
- Log4j's `PropertiesUtil` reads the host's system properties, as the other libraries' reads of the environment do
  ("Game libraries"). One such property, `slf4j.detectLoggerNameMismatch`, makes `LoggerFactory.getLogger(Class)`
  print a warning; the generator assumes it unset (`LibraryGen.BOUND`).
- `MessageFormatter.format` and `arrayFormat` count when a mod calls them directly, since an argument whose
  `toString` throws makes slf4j print to stderr. Logging through a logger still passes.
- `StackLocatorUtil` can return `Class` objects of `decaf.rt` frames to a mod (it walks the real stack).
- Dispatch through an ungated supertype onto a handle the game built is not seen, as for netty's buffers
  ("Game libraries"). `core.Logger` is not such a case, though a mod gets one uncounted from
  `LogManager.getLogger(String)`: it is also a `util.Supplier` whose `get` returns its `LoggerConfig`, and
  `GatedMembers` selects `core/Logger#get()Ljava/lang/Object;`, so `Supplier#get` on it counts and its
  placeholder refuses on use.

## System properties (per-launch overlay with mod-key write-through)

Real Fabric runs mods inside one JVM where `System.setProperty`, `System.clearProperty`, `System.setProperties`, and mutations to `System.getProperties()` update `java.lang.System.props` globally, and later reads anywhere in the JVM — including parent-loaded libraries such as Log4j `PropertiesUtil` and commons-lang3 `SystemProperties` — observe them. In Decaf, the HotSpot JVM is shared with Decaf's own runtime (`decaf.rt.*`) and hosts multiple launches sequentially (tests, embedded server restarts).

### Property model: stock Fabric 0.20.1 dedicated-server launch

Decaf models a **stock Fabric 0.20.1 dedicated-server launch**: `java -jar fabric-server-launch.jar` with no extra `-D` flags, running on the same `JAVA_HOME` (JDK 25) and host machine. Five invariants govern this model:

1. **"Unset" means unset at the moment mods run**, not at JVM start: anything the launcher, Knot, MC, or libraries set before or lazily during mod init (`fabric.gameJarPath*`, `user.timezone`, `jna.loaded`, `jnidispatch.path`, `jna.platform.library.path`, `org.apache.logging.log4j.assignedSequences`) stays counted.
2. **Fixed-value keys answer their value or stay counted; they never answer `null`:** `user.dir` (`"/horizon/game"`), `file.encoding` (`"UTF-8"`) and `log4j2.formatMsgNoLookups` (`"true"`) answer their exact fixed value on direct reads; `mixin.service`, `mixin.bootstrapService` (which name Knot classes Decaf does not run), `jdk.debug`, `sun.java.launcher`, and `java.awt.headless` stay counted.
3. **Host-dependent JVM keys never flip to `null` as a group:** `(b2)` uses an explicit allow-list (`fabric.*` minus `fabric.gameJarPath*`, `fabric-api.*`, `fabricloader.*`, `mixin.*` minus `mixin.service`/`mixin.bootstrapService`, `org.spongepowered.*`, `max.bg.threads`, `bundlerMainClass`), never broad JDK/host/third-party library prefixes (`java.*`, `jdk.*`, `sun.*`, `user.*`, `minecraft.*`, etc.).
4. **Per-side scoping:** the `(b1)`/`(b2)` tables are a **Fabric dedicated server's**. `Entrypoints.open` selects them only for a `SERVER` launch (`SystemProperties.useLaunchModel("fabric-server")`); a Fabric client launch (`--kind fabric-client`, `main-client`) and a NeoForge launch (`loader/neoforge.rs` after `Driver.open`) count every unspecified `(b1)`/`(b2)` key, because their launchers pass their own `-D`s (the vanilla launcher's Fabric profile sets `FabricMcEmu`; the working directory is the launcher's) and FML is not Fabric's launcher. A production or play client may declare that directory with `--fabric-client-game-cwd`. Only a direct `System.getProperty("user.dir")` then answers `"/horizon/game"`, while the key stays launch-counted for writes, `getProperties()` and library reads (`fabric.md`). `reset()` restores the default, the server model, which plain-jar `Driver.open` runs keep. On a NeoForge launch the keys FML's server args file passes (`libraryDirectory`, `ignoreList`, `mergeModules`, `legacyClassPath`, `legacyClassPath.file`, and `fml.*`, `neoforge.*`, `forge.*`, `cpw.*`) count too (`NEOFORGE_COUNTED_EXACT`/`_PREFIXES`); before calls-r4 they fell to `(c)` and answered a clean `null` that a real FML server never gives. Keys that differ between client and server on every launch (`java.awt.headless`, `minecraft.launcher.*`, `jna.tmpdir`, `org.lwjgl.*`, `io.netty.native.workdir`, `log4j.configurationFile`) are `(b3)` on both sides. The optional `--fabric-production-client` input for `run --kind fabric-client` specifies that `fabric.development` and `fabric.client.gametest` are absent. Both follow the protected unset rules, including taint after a counted write. The report lists these keys in `fabric_client_unset`. The play client (`--fabric-play-client`) also launches without `max.bg.threads` (`Util#getMaxThreads` reads it, and the version's JVM arguments do not set it). A mod may write it, so there it is an ordinary table entry: the first read answers `null`, a write is applied, and a later read answers what was written. The report lists it in `fabric_client_unset`.
5. **`null` comes strictly from the model, never from Decaf's host JVM properties:** direct reads and `overlay_property` never consult Decaf's host `System.props` for `(b2)` or uninitialized `(c)` keys, and `canLibraryRead` counts any `(c)` key that already existed on Decaf's host JVM before this launch wrote it.

Every system property key in `decaf.rt.sandbox.SystemProperties` is classified from bytecode audits of stock HotSpot JDK 25, `fabric-loader-0.20.1.jar` (770 classes), `sponge-mixin-0.17.5+mixin.0.8.7.jar` (1,034 classes), `server-26.3.jar` (7,762 classes), `fabric-api-0.168.0+26.3.jar` (47 nested jars), and all 39 MC 26.3 dedicated-server library jars:

1. **(a) JVM- and machine-intrinsic keys (`INTRINSIC_EXACT`, 30 keys):** properties of the embedded HotSpot JVM and host machine on which the mods actually execute (under the same-`JAVA_HOME` premise — production resolves `JAVA_HOME` in `engine_hotspot.rs`).
   - **Reads:** answer **exactly** from a launch-start snapshot of the embedded JVM's real `java.lang.System.getProperty(k)` (`os.name`, `os.arch`, `os.version`, `sun.arch.data.model`, `sun.cpu.endian`, `sun.io.unicode.encoding`, `java.version`, `java.version.date`, `java.runtime.*`, `java.vendor*`, `java.specification.*`, `java.vm.{name,vendor,version,specification.*}`, `java.class.version`, `java.home`, `file`/`path`/`line.separator`, `user.name`, and `user.home`). The test for (a) is: does the value depend on anything but the JDK build and the machine? Environment-dependent keys fail it and are `(b3)`: the default locale `user.{language,country,script,variant}` and `sun.jnu.encoding`/`native.encoding` (from `LC_ALL`/`LC_CTYPE`/`LANG` on Unix; the embedded JVM's environment is the game process's, and the parity board pins `-Duser.language`/`-Duser.country` on it), `java.io.tmpdir` (`TMP`/`TEMP` on Windows), and `user.region` (only ever a `-D` input). Keys depending on JVM flags (`java.vm.compressedOopsMode`, `java.vm.info`, `sun.management.compiler`), console/tty redirection (`stdout`/`stderr`/`stdin.encoding`), or lazy initialization/env (`user.timezone`, `user.*.format`/`.display`, `sun.desktop`) are **excluded** and stay `(b3)` counted.
   - **Writes:** stay **counted** and taint the key (mutating JVM/OS intrinsic properties would split-brain JDK/library caches and host code). `System.lineSeparator()` always answers the immutable `initPhase1` intrinsic snapshot, matching JDK 25 even after a counted write attempt on `line.separator`.
2. **(b1) Stock fixed keys (`STOCK_FIXED`):** keys unconditionally set to a fixed constant by `fabric-loader-0.20.1.jar` or Decaf's virtual launch root before any Mixin plugin or mod entrypoint runs on a stock dedicated-server launch:
   - `user.dir` → `"/horizon/game"` (on a stock dedicated server with no `--gameDir`, `MinecraftGameProvider#getLaunchDirectory` resolves `"."` to `user.dir`, so `user.dir == FabricLoader#getGameDir()`; absolute `File`/`Path` under `/horizon/game/...` resolves through `host_path::sandbox_canonical` identically to `getGameDir()`/`getConfigDir()`, and `File#getAbsolutePath`/`Path#toAbsolutePath` use `SANDBOX_CWD = "/horizon/game"`);
   - `file.encoding` → `"UTF-8"` (JEP 400: a JDK 25 launch with no `-Dfile.encoding` always has it; calls-r4 ruling 4). It moved here from `(a)` because the host value depends on a flag: `SystemProperties.useLaunchModel` checks the host JVM's `Charset.defaultCharset()` when the session opens and **refuses the session** if it is not UTF-8 (a host started with `-Dfile.encoding=COMPAT` under a non-UTF-8 locale), naming the flag, so mod code's `new String(bytes)` always agrees with the answer;
   - `log4j2.formatMsgNoLookups` → `"true"` (`MinecraftGameProvider#setupLogHandler` bc 0–7).
   - **Direct reads** (`System.getProperty`, `Boolean.getBoolean`, `OverlayProperties.get*`/`containsKey`) answer the fixed value exactly (unless tainted). **Writes** stay **counted** and taint the key. **Parent-library reads** stay **counted** because Decaf's host JVM does not hold Fabric's/Decaf's values for those keys (for example, Decaf's host `user.dir` is the host cwd).
3. **(b2) Stock unset keys (`STOCK_UNSET_EXACT` + `STOCK_UNSET_PREFIXES`):** explicit allow-list of keys verified from bytecode to be left unset (`null`) at mod entrypoint time on a stock dedicated-server launch:
   - `fabric.*` (except `fabric.gameJarPath`, `fabric.gameJarPath.client`, `fabric.gameJarPath.server`, which stay in `(b3)`), covering `fabric.development`, `fabric.event.dumpInvokers`, `fabric.debug.*`, `fabric.resource_loader.*`, `fabric.networking.*`, `fabric.registry.*`, `fabric.attachment.*`, `fabric.indigo.*`, `fabric.modsFolder`, etc.;
   - `fabric-api.*` (e.g. `fabric-api.datagen`, `fabric-api.datagen.output-dir`, `fabric-api.datagen.strict-validation`, `fabric-api.datagen.modid` — `FabricDataGenHelper` would run datagen and exit if set; 0 `setProperty` calls across all 47 Fabric API jars);
   - `fabricloader.*`;
   - `mixin.*` (except `mixin.bootstrapService` and `mixin.service`, which stay in `(b3)` counted because they name Knot classes Decaf does not run — `mixin.env.remapRefMap` is dev-only under `if (launcher.isDevelopment())`, `mixin.hotSwap` is javaagent-only) and `org.spongepowered.*`;
   - `max.bg.threads` (`net.minecraft.util.Util#getMaxThreads` reads only; 0 `setProperty` calls in `server-26.3.jar`), `bundlerMainClass` (`BundlerProcessor` restores/clears it in `finally` before mods run), `FabricMcEmu` (set only by the vanilla launcher's Fabric *client* profile, `-DFabricMcEmu= net.minecraft.client.main.Main`; `fabric-server-mc.26.3-loader.0.20.1-launcher.1.1.2.jar`'s `ServerLauncher` sets only `fabric.gameJarPath`).
   - **Parent-library static caches (`LIBRARY_CACHED_UNSET`, every side):** `nightconfig.accessDeniedRetryDelayMillis` and `nightconfig.accessDeniedRetryMaxTimes`, which night-config 3.9.0 `IoUtils$OptionHolder.<clinit>` caches at its first use in the JVM (calls-r4 ruling 2). Unset on every stock launch and in no counted namespace, so reads answer `null` on server and client alike; a write counts and taints, since on a real launch it would land before or after the class initialised. See "Parent-library static caches" below.
   - **Direct reads** answer `null` (or default / `false`) **exactly** from the model (unless tainted). **Writes** stay **counted** and taint the key so mods cannot mutate launcher/library keys across launches. **Parent-library reads** pass when untainted and also unset on Decaf's host JVM, else count.
4. **(b3) Launch-/host-dependent, side-dependent, and JVM-cached keys (`LAUNCH_COUNTED_EXACT` + `LAUNCH_COUNTED_PREFIXES`):** keys set with launch-, flag-, console-, side-, or host-dependent values, or cached once per JVM process in parent-loaded static initializers that cannot be reset across launches:
   - **Both reads and writes are COUNTED** (and writes taint the key; parent-library reads count; `overlay_property` reports `Unknown`).
   - **Launcher/invocation/path keys:** `java.class.path`, `java.library.path`, `jdk.module.path`, `sun.java.command`, `sun.boot.library.path`, `fabric.gameJarPath*` (`FabricServerLauncher#setup` bc 14–20 sets the host path to `server-26.3.jar`), `mixin.service`, `mixin.bootstrapService`.
   - **Flag-, console-, and lazy-init-dependent JVM keys (M1):** `java.vm.compressedOopsMode`, `java.vm.info`, `sun.management.compiler`, `stdout.encoding`, `stderr.encoding`, `stdin.encoding`, `user.timezone`, `jdk.debug`, `sun.java.launcher`, `sun.desktop`, `user.*.format`/`.display`, plus all other non-intrinsic keys under `java.`, `jdk.`, `sun.`, `os.`, `user.`, `file.`, `path.`, `line.`, `stdout.`, `stderr.`, `stdin.`, `awt.`, `swing.`, `javax.`, `com.sun.`, `org.xml.`, `org.w3c.`, `org.ietf.`, `org.jcp.`, `org.openjdk.`, `jdbc.`, `http.`, `https.`, `ftp.`, `socks`, `networkaddress.`, `apple.`, `prism.`, `glass.`, `quantum.` (including `java.awt.headless`, which `Vm::create` sets to `"true"` on Decaf's host JVM and differs between client and server). A [declared server launch](fabric.md#the-declared-launch-default) answers `stdout.encoding` and `stderr.encoding` when they equal `native.encoding`: it runs on Linux, where JDK 25 gives both the locale's codeset whether or not the descriptor is a terminal, and it records them as inputs. `stdin.encoding`, and writes to any of the three, stay counted.
   - **Minecraft and third-party library namespaces:** `com.mojang.*`, `net.minecraft.*`, `minecraft.*` (including client-set `minecraft.launcher.*`), `com.google.*`, `guava.*`, `org.objectweb.*`, `oshi.*`, `joml.*`, `com.ibm.icu.*`, `org.apache.commons.*`, `it.unimi.dsi.*`, `joptsimple.*`, `slf4j.*`, `org.slf4j.*`.
   - **Parent-loaded libraries with runtime `setProperty` or once-per-JVM static caches:**
     - `io.netty.*`: `io.netty.buffer.PooledByteBufAllocator.<clinit>` (`netty-buffer-4.2.16.Final.jar`, parent-loaded `AppClassLoader`, `Family.TAINT` with methods `PASS` in `LibraryMembers`) caches `io.netty.allocator.maxOrder`, `pageSize`, and `directMemoryCacheAlignment` into `static final` fields once per JVM process. Because Decaf cannot re-run `PooledByteBufAllocator.<clinit>` between launches in a shared JVM, `io.netty.allocator.maxOrder` and `io.netty.*` stay **counted** on both reads and writes.
     - `jna.*`, `jnidispatch.*` (`jna-5.17.0.jar` sets `jna.loaded`, `jnidispatch.path`, `jna.platform.library.path`, `jna.nounpack`; client passes `-Djna.tmpdir`).
     - `log4j.*`, `log4j2.*` (other than `log4j2.formatMsgNoLookups` in `(b1)`), `Log4j*`, `LOG4J_*`, `org.apache.logging.*` (`log4j-core-2.26.0.jar` sets `log4j1.compatibility`, `Log4jContextSelector`, `org.apache.logging.log4j.assignedSequences` and caches config once per JVM).
     - `org.lwjgl.*` (client passes `-Dorg.lwjgl.system.SharedLibraryExtractPath`; static `Configuration` caches).
   - **Decaf's own runtime properties:** `decaf.rewrite.`, `decaf.loader.`, `decaf.spike.`, `decaf.mixin.`, `decaf.placeholders.` (leaving `decaf.h6.*` mod-owned for sandbox probe tests).
5. **(c) Mod-owned keys (everything else):** absent at real launch start; reads and writes execute against the per-launch `OverlayProperties` **and write through to host `java.lang.System.props`** so parent-loaded libraries (Log4j `PropertiesUtil`, commons-lang3 `SystemProperties`, Netty `SystemPropertyUtil`) observe mod writes identically to real Java.

### Safety of (c) write-through and cross-launch isolation

An audit of every `System.getProperty` / `Boolean.getBoolean` call in `crates/decaf-hotspot/java/decaf/rt/` shows Decaf's own runtime reads exclusively (a)/(b) keys (`decaf.mixin.verbose`, `decaf.rewrite.cache`, `decaf.placeholders.unguarded`, `decaf.spike.facts`, `decaf.loader.index`, `log4j2.disable.jmx`, `java.vendor`, `java.runtime.version`, `java.vm.version`, `user.home`). Because all (a)/(b) writes are blocked and counted before mutating either the overlay or host `System.props`, mod writes to (c) keys can never affect Decaf's runtime.

On the first write or removal of any (c) key during a launch, `SystemProperties` records the pre-launch host value in a static `Map<String, Object> HOST_ORIGINALS` (strictly `String` keys with an `ABSENT` sentinel, independent of `WeakHashMap<ClassLoader, State>` GC). Because `OverlayProperties` rejects non-`String` keys and values before touching `super` or host `System.props`, `SystemProperties.reset()` never executes mod code, detaches and taints all active overlays, wraps every host restoration entry so no single failure can abort remaining restores, and clears `STATES` and `HOST_ORIGINALS` at every launch/session boundary (`Entrypoints.resetLaunchState()`, `Driver.open()`, `Bridge.resetHandles()`, `Bridge.shutdown()`). Untainted `System.setProperties(null)` restores `HOST_ORIGINALS` as well.

### Semantics and edge cases

1. **Validation & `setProperty` / `clearProperty` / `getProperty`:**
   - Exact JDK 25 `System.checkKey(key)` runs first: `null` throws `NullPointerException("key can't be null")`, `""` throws `IllegalArgumentException("key can't be empty")`; `setProperty(k, null)` throws `NullPointerException`.
   - Mod-owned `(c)` untainted keys update both `OverlayProperties` and host `System.props`, returning `(String)` of the previous value.
   - Writes to `(a)` or `(b)` keys, reads of `(b3)` keys, any access to a tainted key, and any non-`String` key or non-`String` value operation on `OverlayProperties` are **counted** (writes taint the key; non-`String` key/value writes taint the launch and never write through or invoke mod `equals`/`hashCode`).
2. **Lazy JDK property helpers (`Boolean.getBoolean`, `Integer.getInteger`, `Long.getLong`, `System.lineSeparator`):**
   - `null` / `""` returns `false` / default without reading any key.
   - Untainted `(a)` intrinsic, `(b1)` fixed, `(b2)` stock-unset, and `(c)` mod-owned keys answer identically to JDK 25 (`"true".equalsIgnoreCase`, `Integer.decode` / `Long.decode` including hex `0x`, `#`, and octal). `System.lineSeparator()` always returns the immutable `initPhase1` intrinsic snapshot.
   - `(b3)` launch-dependent and tainted keys are **counted**.
3. **Live `System.getProperties()`, whole-table views, and `System.setProperties`:**
   - `System.getProperties()` returns the launch's single live `OverlayProperties` (`==` identity preserved). `FileStreams.jdkClass` maps `OverlayProperties` to `java.util.Properties.class` and **counts** `Object#getClass()` on all `SystemProperties$*` inner view/entry/iterator classes so no `decaf.` class name leaks.
   - `Objects.toIdentityString` on the table uses the public class name and the real identity hash. On a private view it counts. Each view is a fresh Serializable wrapper. None exposes AbstractCollection. The JDK 25 control checks null handling, empty bulk adds, entry accessor order, and the public table monitor during view, compute, merge and putAll callbacks. On a populated table, `putAll` calls the source size before iteration and reads each key and value once. Later callbacks see earlier accepted entries. A blocked batch records one bulk call and checks every pair for non-String writes in either order.
   - Null handling on `OverlayProperties` and its views (`keySet().remove(null)` → `NullPointerException`, `containsValue(null)` → `NullPointerException`, `remove(k, null)` / `values().remove(null)` / `entrySet().remove(null-value)` → `false`) is oracle-checked against JDK 25 `Properties` (`ConcurrentHashMap`).
   - A non-`String` value in `remove(k, v)`, `replace(k, old, new)`'s `old`, and `entrySet().contains`/`remove` is **counted**, not answered `false`: `ConcurrentHashMap` runs `value.equals(current)` with the caller's object as the receiver, so the real JDK runs the mod's `equals` and may answer `true`.
   - Per-key operations on `OverlayProperties` (`getProperty`, `get`, `getOrDefault`, `containsKey`, `setProperty`, `put`, `putIfAbsent`, `putAll`, `remove`, `replace`, `compute*`, `merge`, `load`, `keySet().contains/remove/removeAll`, `entrySet().contains/remove/removeAll`) require `String` keys (and `String` values on writes) and follow the `(a)`/`(b)`/`(c)` rule per key without ever invoking mod `equals`/`hashCode` against protected entries.
   - **Whole-table operations** on `OverlayProperties` (`size`, `isEmpty`, `keys`, `elements`, `propertyNames`, `stringPropertyNames`, `contains`, `containsValue`, `toString`, `equals(otherMap)`, `hashCode`, `forEach`, `list`, `store`, `storeToXML`, `save`, `clone`, `clear`, `replaceAll`, view `iterator`/`spliterator`/`retainAll`/`removeIf`, and `values().remove`) are **always counted** — both while attached AND after `System.setProperties(null)` detaches a held handle — because the real JVM's table (including the old table held across `setProperties(null)`) contains `(b3)` launch-dependent keys.
   - Untainted `System.setProperties(null)` restores `HOST_ORIGINALS`, detaches the old `OverlayProperties` (which keeps counting `(b3)` keys like `java.class.path` and whole-table ops, while allowing detached per-key `(c)` String operations without writing through to host `System.props`), and installs a fresh `OverlayProperties`. The fresh VM defaults omit the launcher's one-time `log4j2.formatMsgNoLookups` write. The old table retains that write. A skipped `loadFromXML`, a whole-table clear or a values-view `removeAll` makes the affected table unknown, even after detachment. A detached table has independent taint. An unrelated plain Properties cannot invalidate the launch. `System.setProperties(nonNull)` and any whole-table wipe (`clear`, `replaceAll`) count and set `allTainted = true`.
4. **Parent-loaded library property readers (`LibraryGen`, `LibraryPolicy.libraryPropertyAction`, `Boundary`, `Placeholders`, `Rewrite`):**
   - **`LibraryGen.harmless` (calls-r3 re-review M2):** `System#getProperty`, `System#getProperties`, `System#getenv`, `Boolean#getBoolean`, `Integer#getInteger`, `Long#getLong`, and `Runtime#maxMemory`/`freeMemory`/`totalMemory` are **not** marked harmless in `LibraryGen.java`. Every unguarded TAINT-family wrapper (`EnumUtils#getEnumSystemProperty`, `DurationUtils#get*`, `StrLookup$SystemPropertiesStrLookup`, `TimeZones#getTimeZone`, etc.) is therefore counted automatically in `LibraryMembers.java`. The regenerated table adds 245 COUNT and 9 REFUSE rows relative to `659f6da3d`. All 254 previously passed at member-policy level. Handwritten rules now decide 229 before the table (203 Commons SystemProperties, 12 SystemUtils, 2 Guava, 5 Log4j environment source, 4 system source, 1 PropertiesUtil and 2 SLF4J). A GUARD can still answer exactly. The remaining **25 table-driven changes** comprise 17 COUNT and 8 REFUSE. They include Commons time helpers and constructors, StrLookup, EnumUtils, ArchUtils, Guava FinalizableReferenceQueue and the Log4j system-source constructor. Numeric-only `DateUtils.parseDate` and no-argument `ArchUtils.getProcessor` count conservatively. A residual path through the cached `FastDateFormat.getInstance` factories can construct named-zone parsers inside parent code and read `org.apache.commons.lang3.time.TimeZones.mapShortIDs`. Constructor rows alone do not cover it. No date-result difference has been measured. Static initializers stay out of the analysis (see "The generator"); a parent `<clinit>` that caches a property read keeps the value of the JVM's first launch, and each one is covered by the key rules instead ("Parent-library static caches" below). That leaves only three exact-literal internal reads (`gson.allowCapturingTypeVariables` in `TypeToken`, `nightconfig.preserveInsertionOrder` in `Config`, and `line.separator` in `NewlineStyle#system`) plus the explicit `Action.GUARD` allow-list below:
   - **Guava `StandardSystemProperty` (calls-r4 ruling 1): counted whole for mod code.** A constant's `toString()` is `key + "=" + value()` read from Decaf's host JVM, and any JDK code reaching it (`String.format("%s", c)`, `Arrays.toString(values())`, `List.of(c).toString()`) leaks the host's value with no mod call to guard. Even an `(a)` constant such as `OS_ARCH` hands over the rest through `getDeclaringClass().getEnumConstants()`, so there are no intrinsic exceptions: mod code never holds a constant, the `Class` or an array class of it.
     - **Members:** `Rewrite` counts every `GETSTATIC` on the class (the read refuses, since an enum can have no placeholder); every method (`value`, `key`, `toString`, `values`, `valueOf`) is `Action.COUNT` (`libraryPropertyAction`); `Boundary.memberAction` counts reflective `Field#get` on any of its fields.
     - **Class constants:** an `ldc` of the class, its array types, or a `MethodType` naming it refuses at that site (`class constant com/google/common/base/StandardSystemProperty`).
     - **By-name routes:** `Class.forName` (`Models`, element type of `[Lcom.google.common.base.StandardSystemProperty;` too), `ClassLoader#loadClass`/`findClass`/`findSystemClass`/`findLoadedClass`, `MethodType.fromMethodDescriptorString`, `resolveConstantDesc` on `ClassDesc`/`ConstantDesc`/`MethodTypeDesc`/`Enum$EnumDesc`, `MethodHandles.Lookup#find*`, and every parent-library member returning `Class` or `Class[]` (commons-lang3 `ClassUtils#getClass`, ...: `LibraryPolicy.action` makes such a PASS member GUARD) run, and the result is checked (`Boundary.exposesStandardSystemProperty`: a `Class` with arrays stripped, a `Class[]`, a `MethodType`'s return and parameters, an enum constant): one naming the class counts. The JDK ones are on `LibraryGen.harmless`, so library-internal use is unchanged and stays under `LibraryPolicy` as before.
     - **Bulk lookup.** Check the fresh list from Commons Lang 3.20.0 `ClassUtils.convertClassNamesToClasses` for the enum and array classes. Ordinary classes and unresolved null slots pass unchanged. The result guard never iterates arbitrary mod collections. Reflective invocation of guarded class lookups such as `ClassUtils.getClass(String)` counts even for ordinary names, and acquiring a method handle refuses because invocation would bypass the result check.
     - **Class shape:** `Rewrite.validate` refuses a mod class whose own shape names the type outside those gated sites (super type, field or method descriptor, signature, annotation, inner-class/nest/record/permitted attributes, a call or field reference on another owner whose descriptor names it, a non-concat `invokedynamic` type or bootstrap argument, `anewarray`): `StandardSystemPropertyScan`, which runs only on class files containing the bytes `StandardSystemProperty`.
     - **Not gated:** `Class#arrayType`/`componentType`/`getComponentType` only transform a `Class` the mod already holds, and every way to obtain one is gated above, so they stay PASS (a GUARD there could fail no test).
     - No realpack jar references `StandardSystemProperty` (200-jar scan, nested jars included), so the rule costs nothing.
   - **commons-lang3 `SystemUtils`:** The 80 boolean `IS_OS_*` and `IS_JAVA_*` fields in 3.20.0 pass through for direct and reflective reads. Their static initializers use intrinsic values only. Java flags compare `java.specification.version`. OS flags compare `os.name` and sometimes `os.version`, except Android checks `java.vendor` and Unix combines OS flags. ModernFix reads `IS_OS_MAC` and `IS_OS_WINDOWS`. `GETSTATIC` on every String constant whose key is not `(a)` intrinsic (derived from the field name in `LibraryPolicy.isCountedSystemUtilsField`, so a reclassified key cannot leave a stale list: today `USER_DIR`, `USER_TIMEZONE`, `USER_LANGUAGE`, `USER_COUNTRY`, `JAVA_IO_TMPDIR`, `JAVA_CLASS_PATH`, `JAVA_LIBRARY_PATH`, `JAVA_VM_INFO`, `JAVA_AWT_*`, `AWT_TOOLKIT`, `JAVA_COMPILER`, `JAVA_ENDORSED_DIRS`, `JAVA_EXT_DIRS`, `JAVA_UTIL_PREFS_PREFERENCES_FACTORY`) uses a linked getter that resolves the declaration with the caller's access rights. The same field policy counts reflective reads and refuses getter and VarHandle acquisition. An inherited field keeps the original rule. A mod field hiding it keeps its own value. `getUserDir*`, `isJavaAwtHeadless`, `getEnvironmentVariable`, `getHostName` are `Action.COUNT`; `getJavaHome*`, `getJavaIoTmpDir*`, `getUserHome*`, `getUserName` are `Action.GUARD`.
   - **commons-lang3 `SystemProperties`:** generic key readers (`getProperty`, `getBoolean`, `getInt`, `getLong`, `getPath`, `isPropertySet`) and `(a)` intrinsic named getters are `Action.GUARD` (observing `(c)` write-through and counting `(b)`/tainted); all other `get*` named getters (including `getJavaVmInfo`, `getStdOutEncoding`, `getStdErrEncoding`, `getUserTimezone`) are `Action.COUNT`.
   - **Log4j `PropertiesUtil` & `SystemPropertiesPropertySource` / `EnvironmentPropertySource`:** `hasProperty` and `get*Property` on the global `PropertiesUtil.getProperties()` singleton are `Action.GUARD` — counting any key present in the host environment (`System.getenv().containsKey(key)` such as `PATH`), any key that `PropertySource$Util.tokenize(key)` tokenizes (`log4j*`, `org.apache.logging.log4j.*`, `AsyncLogger*`, and pre-cached legacy names such as `disableThreadContext`), any `(b)` key (`decaf.*`, `user.dir`, `java.class.path`, etc.), and non-standard charsets in `getCharsetProperty`; `getSystemProperties`, `addPropertySource`, `removePropertySource`, `reload`, `SystemPropertiesPropertySource#forEach`/`getPropertyNames`/`provider`, and `EnvironmentPropertySource` are `Action.COUNT`.
   - **SLF4J `org.slf4j.helpers.Util`:** `safeGetSystemProperty` and `safeGetBooleanSystemProperty` are `Action.GUARD` (enforcing the exact same `(a)`/`(b)`/`(c)` property rule, while `null`/`""` pass through to throw SLF4J's `IllegalArgumentException`).
   - **Netty `SystemPropertyUtil`:** `contains`, `get(String)`, `get(String, String)`, `getBoolean`, `getInt`, and `getLong` are `Action.GUARD` in `LibraryPolicy` (enforcing the same `(a)`/`(b)`/`(c)` rule: untainted intrinsic keys such as `os.arch` and mod-owned write-through keys pass through to Netty's exact parser; `(b)` launch-dependent keys such as `io.netty.*` and `java.class.path` or tainted keys stay counted). The rest of `io/netty/util/internal/*` (including `PlatformDependent`) remains `Family.COUNT`.

### Parent-library static caches

A parent-loaded library that reads a property in its static initializer keeps the first launch's value for the life of the JVM; Decaf cannot run the `<clinit>` again between launches. Each one is covered by (a) a host check (the host JVM holds the key when the session opens: every library member that reads through the cache counts, or library reads of the key count) and/or (b) a write gate (a mod write counts). Keys come from the `<clinit>` reads `LibraryGen --list` prints for MC 26.3's server libraries and Fabric's.

| Class (jar) | Keys cached | Covered by |
|---|---|---|
| night-config `IoUtils$OptionHolder` (core 3.9.0) | `nightconfig.accessDeniedRetryDelayMillis`, `nightconfig.accessDeniedRetryMaxTimes` (and `os.name`, `(a)`) | (a): its only readers (`IoUtils#retryIfAccessDenied` ×2, `ConfigWriter#write` ×5, `AsyncFileConfig` load/save/asyncLoad) are COUNT in `LibraryMembers` on every session, so no clean answer reads the cache; `canLibraryRead` also counts a library read while the host holds the key. (b): `LIBRARY_CACHED_UNSET`, a write counts. |
| netty `PooledByteBufAllocator`, `PoolChunk` (buffer 4.2.16) | `io.netty.allocator.*` | (a)+(b): `io.netty.*` is `(b3)`, reads and writes count. |
| netty `AdaptivePoolingAllocator`, `PooledByteBufAllocator` sizing (buffer 4.2.16) | none: sizes from `Runtime#maxMemory` | Not a property: the shared allocators count where mod code takes them; see below. |
| JOML `Options` | `joml.*` | (a)+(b): `(b3)`. |
| slf4j `LoggerFactory`, `Reporter` | `slf4j.*` | (a)+(b): `(b3)`. |
| Log4j `StatusLogger$Config`, `Constants`, property sources | `log4j2.*`, `Log4j*`, `org.apache.logging.*` | (a)+(b): `(b3)`. |
| commons-lang3 `SystemUtils` | every constant's key | Non-`(a)` constants count at `GETSTATIC`; `(a)` keys are machine facts, and writes to them count. |
| commons-lang3 `JavaVersion`, Guava `LittleEndianByteArray`/`UnsignedBytes`, gson `JavaVersion` | `java.version`, `java.specification.version`, `os.arch` | `(a)`: the same on every launch on this JVM; writes count. |

**Netty's shared allocators (`Runtime#maxMemory`):** `AdaptivePoolingAllocator.IS_LOW_MEM = maxMemory <= 512 MiB` picks `MAX_CHUNK_SIZE` (2 MiB vs 8 MiB), `MAX_POOLED_BUF_SIZE` (256 KiB vs 1 MiB) and `MAX_STRIPES`, and `PooledByteBufAllocator` sizes its arena count from `maxMemory` and the core count, each once per JVM. Mod code can read that sizing with nothing counted: a box probe (calls-r4 phase 1) read `ByteBufAllocator.DEFAULT.heapBuffer(300000).maxFastWritableBytes()` as 524288 on Decaf's default heap and 300000 under `lowmem`'s 512 MiB. Heap size is a launch choice (`Runtime#maxMemory` is counted), so taking a shared allocator counts (`LibraryPolicy.nettySharedAllocatorField`): `GETSTATIC` of `ByteBufAllocator.DEFAULT` (including inherited references such as `AdaptiveByteBufAllocator.DEFAULT`, resolved by the JVM with the exact descriptor), `PooledByteBufAllocator.DEFAULT` and `ByteBufUtil.DEFAULT_ALLOCATOR`, reflective `Field#get` of them, and `PooledByteBufAllocator`'s static `default*` getters. Getter and VarHandle acquisition for these declarations refuses. A mod's own `ByteBufAllocator DEFAULT` referencing the unpooled allocator stays exact. The allocators' constructors were REFUSE already. Unpooled buffers size themselves and stay answered. A shared allocator reached from an object the game hands a mod (`ByteBuf#alloc()` on a game buffer, `Channel#alloc()`) is the "abstract dispatch" gap under "Game libraries"; Decaf runs entrypoints with no network, and no settled-pack mod takes a shared allocator at init (the realpack references are network-pipeline code in krypton, e4mc, emotecraft and fancymenu).

### Real-pack caller audit

| Mod / bundled library | Call & key | Classification | Behavior |
|---|---|---|---|
| `c2me-fabric` (`ModuleEntryPoint`) | `System.setProperty("com.ishland.c2me.opts.natives_math.duringGameInit", "true")` | (c) Mod-owned | **Exact (overlay + write-through)** |
| `c2me-fabric` (`jctools`, `rxjava`) | `Integer.getInteger("jctools.mpmc.max.lookahead.step", 4096)`, `Long.getLong("rx3.io-keep-alive-time", 60L)`, `Integer.getInteger("rx3.*-priority", 5)` | (c) Mod-owned (child-first bundled libs) | **Exact (overlay)** |
| `fancymenu` (`AfmaIoHelper`) | `System.setProperty("fancymenu.afma.temp_dir", path)` | (c) Mod-owned | **Exact (overlay + write-through)** |
| `nightconfig` (`Config`) | `System.setProperty("nightconfig.preserveInsertionOrder", ...)` | (c) Mod-owned (child-first bundled lib) | **Exact (overlay + write-through)** |
| `controlify`, `distanthorizons`, `axiom`, `almanac` | `System.getProperty("os.arch")`, `"os.name"`, `"java.version"`, `"java.vm.name"`, `"line.separator"` | (a) JVM/machine-intrinsic | **Exact (embedded HotSpot snapshot)** |
| `kiwi`, `snowrealmagic` | `System.getProperty("fabric-api.datagen")` | (b2) Stock unset | **Exact `null`** (writes still counted) |
| `formations`, `tcdcommons`, `cardinal-components`, `distanthorizons` | `System.getProperty("fabric.development")`, `Boolean.getBoolean("fabric.*")`, `Integer.getInteger("fabric.*")` | (b2) Stock unset (`fabric.*` except `fabric.gameJarPath`) | **Exact `null` / `false` / default** (writes still counted) |
| `betterstats`, `tcdcommons` (`ModConfig`) | `System.getProperty("user.dir")` | (b1) Stock fixed (`"/horizon/game"`) | Direct reads give `"/horizon/game"` on the stock Fabric server and clients declaring `--fabric-client-game-cwd`. Other clients count the read. Parent-library reads and writes stay counted. |
| `axiom` (`typesafe-config`), `jei` (shaded Lucene), `libjf`, `modernfix`, `packetfixer`, `yacl` (`twelvemonkeys`) | `System.getProperties()` whole-table iteration / `stringPropertyNames` / `setProperties` | Whole-table view / replacement | **Counted** |
| `krypton` (`KryptonSharedInitializer`) | `System.getProperty("io.netty.allocator.maxOrder")` / `System.setProperty(..., "9")` | (b3) JVM-cached (`io.netty.*`) | **Counted** (`PooledByteBufAllocator.<clinit>` caches per-JVM) |
| `modernfix` (`ModernFixMixinPlugin`, `RuntimeDatagen`) | `System.setProperty("max.bg.threads", ...)`, `setProperty`/`clearProperty("fabric-api.datagen")` | (b2) Stock unset (write-protected) | **Counted** on write (reads exact `null`) |
| `distanthorizons`, `worldedit`, `sodium` | `System.setProperty("java.awt.headless", "false")`, `System.setProperty("awt.useSystemAAFontSettings", ...)` | (b) Launch-dependent / JDK AWT | **Counted** (refuses at return) |
| `puzzleslib`, `yacl` (`twelvemonkeys`) | `System.setProperties(...)` | Global table replacement | **Counted** + taints launch overlay |

### Host/runtime overlay query (`fabric.event.dumpInvokers`)

Decaf runtime and host gates (for example, realpack r20 gating Fabric API file-inert entries on `fabric.event.dumpInvokers` being unset in the launch's property state) can inspect the active launch's property state without mutating the overlay, recording a count, or advancing the file epoch:

- **Java:** `SystemProperties.lookup(ClassLoader loader, String key)` / `SystemProperties.lookupActive(String key)` returning `OverlayLookup(OverlayStatus status, String value)` (`isSet()`, `isUnset()`, `isUnknown()`), plus the JNI-friendly `SystemProperties.lookupEncoded(String key)` (`"U"`, `"?"`, or `"S:<value>"`).
- **Rust:** `crate::sandbox::overlay_property(&mut env, key)` returning `OverlayProperty::{Unset, Set(String), Unknown}`.

The query reports the current state of the launch model. It does not track earlier writes or table escapes.

- **`Unset`** means untainted and absent from this launch. A host JVM property can still exist. A gate that also depends on host absence must check that separately.
- **`Set(value)`** covers intrinsic snapshots, fixed launch values and mod-owned strings.
- **`Unknown`** covers tainted keys, skipped whole-table mutations, invalid keys and launch-dependent values such as `java.class.path`, independent of their presence on the host.

### Remaining property gaps

- The supported Fabric and NeoForge launch paths select a launch model and validate the default charset. A plain harness that calls `Driver.open` alone bypasses that check.
- The stock host has no mod-owned property seeds. A custom host supplying seeds can observe a miss through a guarded parent reader or side-effect-free query before the first overlay initialization.

- `OverlayProperties.load` parses into a temporary `Properties` before merging. Malformed input leaves the overlay unchanged.
- Host-side Rust consumers of `StdHost.properties` are unaffected by mod overlay writes.
- **Known NeoForge gaps:** only FML's server args-file keys are modelled (counted); the rest of NeoForge's launch property table (what FML's `Entrypoint`/`BootstrapLauncher` set or read) is not audited, so NeoForge launches count every `(b1)`/`(b2)` key and treat other keys as mod-owned.

## Reflection and module reads

Mods and their bundled Mixin libraries reflect into runtime objects and adjust module readability during Mixin config selection. Decaf's honesty rule for reflection and modules:

- **Exact pass-through is allowed only when the target is real code whose state is real** — a mod jar class, a bundled library, real parent-loaded `sponge-mixin` classes backing Decaf's real Mixin transformer, or JDK classes over JDK-owned data where the real JVM allows it.
- **Reflection into a Decaf shim, a `FileStreams` stand-in, or the `decaf.rt` runtime must stay refused.** A shim is not the real Minecraft class, so its fields and methods are not the real ones; a stand-in carries synthetic stream state; `decaf.rt` is the sandbox itself.
- **Module mutations (`addReads`, `addExports`, `addOpens`, `addUses`)** are allowed only where the real Fabric launch (Knot) has the same module arrangement and would permit the exact same operation.

### Settled-198 boot-blocker audit

Inspecting the four reflection/module drops from the 198-mod settled greedy launch (`docs/hotspot/realpack-results/greedy-r14.json`):

| Mod(s) | Call site (loader) | Target class & member(s) | Defining loader | Real state? | Policy |
|---|---|---|---|---|---|
| `servercore` | `space.arim.dazzleconf.internal.util.jdk11.Java11DefaultMethodProvider#getMethodHandle` (bundled `dazzleconf-core-1.3.0-M2.jar`, `FabricClassLoader`) | `Module#addReads(Module)` on `MethodUtil.class.getModule()` reading `declaringClass.getModule()` (`servercore` config interfaces), followed by `privateLookupIn` + `unreflectSpecial` on `declaringClass` | Both caller and target are in `FabricClassLoader`'s unnamed module (`!isNamed()`) | Yes: matches Fabric Knot (`KnotClassLoader` puts all mod/JiJ classes in one unnamed module). In JDK 25 `Module#addReads`, `!isNamed()` checks `Objects.requireNonNull(other)` and returns `this` as a pure no-op. | **Guard (`Action.GUARD`)**: pass only when receiver is the caller's own `ModClassLoader` unnamed module and `other` is `null` (throws JDK `NPE`), the same unnamed module, or a named module. Named receivers (`java.base`, etc.) and the parent loader's unnamed module (shims, stand-ins, `decaf.rt`) as either receiver or target stay **refused**. `addExports`, `addOpens`, `addUses`, `getResourceAsStream` stay **refused**. |
| `servercore` | `space.arim.dazzleconf.internal.util.ConfigurationInvoker#<init>` (bundled `dazzleconf-core-1.3.0-M2.jar`, `FabricClassLoader`) | `java.lang.reflect.Proxy#getInvocationHandler(Object)` on dazzleconf's own config `Proxy` instances | `Proxy` handler is defined by `FabricClassLoader` (mod / bundled library) | Yes: pure JDK field read `((Proxy) proxy).h` returning the exact `InvocationHandler` identity passed to `Proxy.newProxyInstance`. | **Guard (`Action.GUARD`)**: `null` throws JDK `NullPointerException`; non-proxy throws JDK `IllegalArgumentException("not a proxy instance")`; a counted placeholder refuses as unknown-value-used (`Placeholders.check`); a proxy whose handler belongs to `decaf.rt.*` (such as `ParallelStreams`) or a Decaf shim is **refused**; a proxy whose handler belongs to the caller's `ModClassLoader` returns the exact handler identity; any other proxy (JDK-internal such as `sun.reflect.annotation.AnnotationInvocationHandler`, or parent-library handlers) stays **counted**. Reflective calls (`Method#invoke`, `Lookup#findStatic`) remain gated because the policy is `GUARD`, not `PASS`. |
| `c2me-fabric` | `com.bawnorton.mixinsquared.reflection.{FieldReference,MethodReference}` via `ExtensionsExtension`, `TargetClassContextExtension`, `MixinInfoExtension`, `StateExtension` (bundled `mixinsquared-fabric-0.3.7-beta.1.jar`, `FabricClassLoader`) | `org.spongepowered.asm.mixin.transformer.ext.Extensions`: fields `extensions` (`List`, get only), `activeExtensions` (`List`, get/set), method `getActiveExtensions()`; `TargetClassContext`: field `mixins` (`SortedSet`, get only); `MixinInfo`: methods `getState()`, `remapClassName(String)`; `MixinInfo$State`: field `classNode` (`ClassNode`, get and modeled publication below) | Parent `AppClassLoader` serving the real `sponge-mixin-0.17.5+mixin.0.8.7.jar` (pinned by `CodeSource` location to `MixinBootstrap`) | Yes: Decaf's real Mixin transformer (`Weaving`) creates and executes these real `sponge-mixin` instances; none is a shim, stand-in, or `decaf.rt` class. | **Exact allow-list**: `AccessibleObject#setAccessible` / `trySetAccessible` and reflective `Field#get`/`Field#set` pass only for these exact 6 `(class, member, type)` pairs on parent-loaded non-shim `sponge-mixin` classes pinned to `MixinBootstrap`'s jar (only `Extensions#activeExtensions` permits a raw write, and only `MixinInfo$State#classNode` supports the copy protocol below). `LibraryPolicy.mixin` passes `Extensions#getActiveExtensions()`, `MixinInfo#getState()`, and `MixinInfo#remapClassName(String)`. Every other Mixin class/member, every JDK field (e.g. `sun.misc.Unsafe#theUnsafe`), every shim, every stand-in, and every `decaf.rt` class stays **refused**. |
| `axiom`, `subtle-effects` | `com.moulberry.mixinconstraints.util.MixinHacks#tryInit` (bundled `mixinconstraints-1.0.9.jar` / `1.1.0.jar`, `FabricClassLoader`) | `MethodHandles.privateLookupIn` + `Lookup.{findGetter,findSetter,findVirtual}` on the same four real `sponge-mixin` classes: `TargetClassContext#mixins` (`SortedSet`, get only), `MixinInfo#getState()` (`MixinInfo$State`), `MixinInfo$State#classNode` (`ClassNode`, get only), `Extensions#extensions` (`List`, get only), `Extensions#activeExtensions` (`List`, get/set) | Parent `AppClassLoader` serving real `sponge-mixin-0.17.5+mixin.0.8.7.jar` (pinned by `CodeSource` location to `MixinBootstrap`) | Yes: same real `sponge-mixin` transformer state as above. | **Exact allow-list**: `MethodHandles#privateLookupIn` passes for these exact 4 parent-loaded non-shim `sponge-mixin` classes pinned to `MixinBootstrap`'s jar. Any `Lookup` whose `lookupClass()` is in `org/spongepowered/asm/mixin/` may perform **only** the exact allow-listed `findGetter`/`findSetter`/`findVirtual`/`unreflectGetter`/`unreflectSetter`/`unreflect` operations above (with writes allowed only on `Extensions#activeExtensions`). `unreflectVarHandle`, `findVarHandle`, `in`, `bind`, `accessClass`, `findClass`, every non-listed member (e.g. `Extensions#generators`, `TargetClassContext#classNode`), every write to a read-only field (`findSetter`/`unreflectSetter` on `TargetClassContext#mixins`), every shim, every stand-in, every JDK class, and every `decaf.rt` class stays **refused**. |

Note on `vmp-fabric`: `AbstractModMetadata#getCustomValue` / `getCustomValues` and all six `CustomValueImpl$*` final classes are modelled exactly against real Fabric Loader 0.20.1 (`fabric_exact.rs`, `CustomValues.java`, oracle-checked in `tests/fabric_modmeta.rs`). After passing `CustomValue#getType`, `vmp-fabric`'s next stop is `Files#newOutputStream` (settled pack, file-I/O lane) or `LogManager#getContext(false)` (alone, intentionally counted per "Game logging" above because `AsyncAppenderBootstrap` rewires root `log4j-core` appenders onto background threads).

### Mixin extension copies

The real `MixinInfo$State#classNode` field stays read-only. For the pinned
[Mixin extension protocol](mixin.md#failure-model), `Field.set` has a separate
`Action.MODEL` case. The caller must use the selected mod loader and an accessible
field on the real parent class. The value must be the exact fresh copy produced
by that State's `createClassNode(0)` during this target's extension `preApply`.
The State's mixin must belong to the initial selection. The check runs at every
invocation and consumes the copy once. No raw `Field.set` executes. Another target,
a later callback outside the scope, an inline task, a different State, the old
value, arbitrary nodes and null keep the original refusal. Getter handles and
`Field.get` use the published object after their ordinary access checks. The two
getter handles are adapters, as with other invocation guards, so `revealDirect`
cannot crack them as direct field accessors. Setter handles and VarHandles stay
refused even during `preApply`.

### Required refusal invariants

Every allow-listed path above is paired with negative tests proving that:
1. `Module#addReads` refuses a named JDK module (`java.base`), refuses when the receiver is a Decaf shim's or `decaf.rt` class's module (parent unnamed module), and refuses when the target `other` is a Decaf shim's or `FileStreams` stand-in's module.
2. `Field#setAccessible` / `Method#setAccessible` / `trySetAccessible` and `Field#get`/`Field#set` refuse any Decaf shim, any `FileStreams` stand-in, any `decaf.rt` class, JDK fields and non-public methods (e.g. `String#value` and `Object#clone`), any non-allow-listed `sponge-mixin` field/method (e.g. `Extensions#generators`, `TargetClassContext#classNode`, `MixinEnvironment#options`), and any `Field#set` on `TargetClassContext#mixins` or `Extensions#extensions`. For `MixinInfo$State#classNode`, every `Field#set` outside the copy protocol above stays refused. Java 25 permits setting the per-copy access flag of a public method declared by `java.lang.Object`. WorldEdit enumerates these methods along with its own. The exception covers only that flag change and leaves invocation, method handles and all other JDK declaring classes subject to their original checks. Three members of Fabric Loader's own classes are the other exception, and only in a `run` launch: `FabricLoaderImpl.entrypointStorage`, `EntrypointStorage.entryMap` and the constructor of `EntrypointStorage$NewEntry`. `LoaderStorage` answers their `get` and `newInstance` on the dispatch thread ([fabric.md](fabric.md#the-loaders-entrypoint-storage)); `set` and every other member stay refused.
3. `MethodHandles#privateLookupIn` and all `Lookup` operations (`find*`, `unreflect*`, `in`, `bind`, `accessClass`, `findClass`) refuse any Decaf shim, any `FileStreams` stand-in, any `decaf.rt` class, any JDK class, any non-allow-listed member (`unreflectGetter` on `Extensions#generators` or `TargetClassContext#classNode`), any `unreflectVarHandle`/`findVarHandle`, any `Lookup#in`/`bind`/`accessClass`/`findClass` escape from a Mixin lookup, and any write (`findSetter`/`unreflectSetter`) on a read-only field (`TargetClassContext#mixins`).
4. `Proxy#getInvocationHandler` refuses Decaf stand-in/runtime proxies (`List.of(1).parallelStream()`, whose handler is `decaf.rt.sandbox.ParallelStreams`), counts JDK-internal proxies (e.g. `@Retention(RUNTIME)` annotations backed by `sun.reflect.annotation.AnnotationInvocationHandler`), refuses counted placeholders as unknown-value-used, and keeps reflective calls (`Method#invoke`, `Lookup#findStatic`, `Field#setAccessible` on `Proxy.h`) gated.

## Runtime memory and background threads (`c2me-fabric`)

- **`Runtime#maxMemory()J` on a declared launch (exact, M1):** the [declared launch](fabric.md#declaring-the-server-temporary-directory) records the heap limit with the JVM build and options, and its reference is real Fabric in a JVM with those same options, so the JVM's own answer is that launch's. `DeclaredLaunch.heap` answers it while it still equals the recorded value. On every other launch (clients, declared ones included, embedded, `--fabric-undeclared`) it counts, for the reason below.
- **`Runtime#maxMemory()J` elsewhere, `freeMemory()J`, `totalMemory()J`, and JVM management beans (all counted/refused):** under the stock-launch model, `-Xmx` / heap sizing is a launch choice rather than a machine-fixed constant — Decaf's own embedded heap (512 MiB lowmem, 640 MiB board, 768 MiB throughput, or ergonomic default) does not match a real dedicated server's `-Xmx`, and passing it through caused mods like `c2me-fabric` to persist mis-sized worker counts and `distanthorizons` to emit false low-memory warnings. `Runtime#maxMemory()`, `Runtime#freeMemory()`, and `Runtime#totalMemory()` therefore all stay `Action.MODEL` (counted on HotSpot, matching the interpreter). The full heap/memory audit confirms `java.lang.management.*` (`ManagementFactory`, `MemoryMXBean`, `OperatingSystemMXBean`, `MemoryPoolMXBean`, `BufferPoolMXBean`) and `com.sun.management.*` (`OperatingSystemMXBean`, `HotSpotDiagnosticMXBean`) stay `Action.COUNT` (constructors `Action.REFUSE`), `javax.management.*` stays `Action.REFUSE`, `ByteBuffer#allocateDirect` stays `Action.COUNT`, and `sun.misc.*` / `jdk.internal.*` / `com.sun.jna.*` / `oshi.*` / `org.lwjgl.system.*` stay `Action.REFUSE`.

The configured 198-jar Fabric server launch recorded the following calls during
Mixin selection. These are observations of the gated launch. The worker count can
depend on CPU and heap inputs, so it is not a constant of C2ME.

* **Netty initialization.** C2ME's `ModuleEntryPoint.tryEvaluateExpression` calls
  `PlatformDependent.isWindows()` and `isJ9Jvm()`. The first static call can run
  the initializer. In Netty 4.2.16.Final, `tmpdir0` tries `io.netty.tmpdir`, then
  `java.io.tmpdir`. Each non-null candidate goes through `File.mkdirs()` before
  `isDirectory()`. If neither works, the Unix branch tries the environment's
  `TMPDIR`, which may name a relative path. Even with no extra JVM flags and
  no Netty property override, a default JDK path alone does not establish that
  this fallback is unreachable. `NativeLibraryLoader` separately checks
  `io.netty.native.workdir` and defaults to `PlatformDependent.tmpdir()`.
  The getter body reads a cached flag. The first active use also needs a
  proof for initialization in the stock defining loader. Decaf's empty
  default environment for rewritten `System.getenv` calls does not constrain
  an unrewritten parent. Guarded reads through `SystemPropertyUtil` still
  use the launch property model. Without a verified bound the ordinary root
  mark applies.
* **Netty's platform checks (exact on a declared launch, M1).** On the
  [declared Linux server](fabric.md#declaring-the-server-temporary-directory) and on an
  [explicitly declared client](fabric.md#declaring-a-client-experiment),
  `NettyTemp` answers the direct static no-argument sites of
  `PlatformDependent.isWindows()Z`, `isJ9Jvm()Z` and
  `newMpscQueue()Ljava/util/Queue;` by running the real member. Netty is a real
  library in Decaf's JVM, and the declared launch pins the JVM, its options, the
  OS properties and the temporary directory, so with the same inputs its answer
  is real Fabric's. `NettyTemp.exact` checks, on every call and without
  initializing the target:
  - the site runs on the dispatch thread, outside an inline task;
  - the active mod loader resolves the parent definition, from the pinned Netty
    common 4.2.16.Final jar (hashed once);
  - the launch inputs and the directory's identity still hold;
  - no mod wrote a protected property Netty reads
    (`SystemProperties.NETTY_READS`, any `io.netty.*`), through an alias
    included, and no unknown table mutation or wholesale reset happened. A write
    of an unprotected property reaches the real table, where Netty reads it as
    it does on Fabric.

  The first call can run the initializers, so their effects have to be bounded
  too. On JDK 25 with the declared options they read `/etc/os-release` and
  Netty's own jar, ask whether JFR is available, load JDK management libraries
  and log through the trusted Log4j binding. They start no thread, write no file
  and set no property. In `tmpdir0` the first candidate is absent and the second
  is the existing absolute `/tmp`, so `File.mkdirs()` creates nothing and no
  later fallback runs; there is no separate native workdir override. JDK 25
  denies Netty `Unsafe` by default, so the queue is JCTools' atomic-array one, an ordinary
  heap object. Launch options can allow it, and the queue is then the other JCTools class, as on
  Fabric with those options. `Queue.poll` and `offer` on it run as written, like any JDK
  queue's. Nothing is marked: `/tmp` keeps the state it had.

  Any other member, thread, launch or failed check keeps the ordinary count with
  its root mark (`declared_launch_answers_netty_and_the_heap_limit_exactly`,
  `an_explicitly_declared_client_answers_netty_exactly`).
* **Netty's platform checks on an undeclared client (M1).** A client is not declared by default, and
  its `TMPDIR` can be set. C2ME's plugin still asks `isWindows()Z`, `isJ9Jvm()Z` and
  `newMpscQueue()Ljava/util/Queue;`. On the command line with a client profile the reference is
  real Fabric in a JVM with this one's build, options and environment, so
  `NettyTemp.clientExact` runs the real member and counts nothing. The flags come from `os.name`
  and `java.vm.name`, which already answer exactly on every launch. The queue's class follows the
  JVM's options (`--sun-misc-unsafe-memory-access`, `-Dio.netty.noUnsafe`), and those are this
  JVM's own. The initializer's only possible directory write is in `tmpdir0`, which returns at
  `java.io.tmpdir` when that is a directory and only otherwise asks for `TMPDIR`. It never reads
  `io.netty.native.workdir`. All of these must hold on every call:
  - the launch is a client given the pinned 26.3 client's version file, with IMBlocker 7.3.4
    selected. The file reaches the loader only beside that mod, so without it the call keeps
    its root mark although the report still lists `fabric_client_version_input`;
  - the call is on the dispatch thread, in a plugin window and outside a task;
  - Netty is the parent's, from the pinned jar, and no mod wrote a property it reads;
  - `os.name` is `Linux`, `java.io.tmpdir` is the real directory `/tmp`, `io.netty.tmpdir` is
    unset and the host has no `/horizon`;
  - `JDK_JAVA_OPTIONS` is unset. The `java` command alone reads it, so the real launch would have
    options this JVM does not.

  An embedded client runs in another process with that process's options. There
  `NettyTemp.clientPlatform` still runs `isWindows()Z` for a plugin under the first four
  conditions, counted without a root mark, and every other member keeps its mark. So does every
  other member, thread, site and launch
  (`a_client_plugin_asking_for_windows_keeps_the_files_known`).
* **JNA's platform checks (exact but counted, M1).** IMBlocker 7.3.4's config plugin calls
  `Platform.isWindows()` first in its static initializer, before it looks up the client's
  protocol version. A real 26.3 client has JNA on its class path. When Decaf's parent class
  path has none, the call site fails to link (`BootstrapMethodError`), Mixin drops the plugin
  and the selection is globally uncertain. When it has one, `JnaPlatform` runs the real
  `isWindows()Z` or `isLinux()Z` if, on that call:
  - the caller is the released plugin with unchanged bytes, defined by the active mod loader,
    inside its own plugin window and outside an inline task;
  - `Platform` comes from the parent, with the bytes of `net.java.dev.jna:jna:5.17.0`, the
    version 26.3's client manifest names;
  - the JVM is 64-bit HotSpot on x86-64 Linux, `jna.prefix` is unset, and no mod wrote
    `os.name`, `os.arch`, `java.vm.name` or any `jna.*`.

  There the initializer reads those four properties and looks up `java.nio.Buffer`. It writes
  nothing, opens no file and loads no native library. Every other JNA call is refused as before,
  and a refusal while Mixin selects stops the launch even if the plugin catches it.

  With Cloth Config installed, IMBlocker's client initializer then builds `IMBlockerAutoConfig`.
  Its constructor asks both checks to pick a settings object, and `BasicSettings` asks
  `isWindows()Z` for a default. Those constructors get the same real, counted answer, under the
  same conditions on `Platform`, the JVM and the properties, when all of this holds:
  - the launch is a client given the pinned 26.3 client's version file;
  - `IMBlocker` and `BasicSettings` have their released bytes, and `IMBlockerAutoConfig` has the
    bytes Mixin writes after the plugin's `postApply` on Linux, which drops one field;
  - the asking frame is that class's constructor, and `IMBlocker.onInitializeClient` is on the
    stack, outside any plugin window or inline task.

  These answers are not inputs of the plugin's decisions. A config built elsewhere,
  `isIngameIMEEnabled`, `FocusManager`, `IMManager` and `RimeAsciiModeManager` are still refused:
  the last three lead to the desktop's input method (`imblocker_client_config_asks_the_platform`).

  Both checks still count. The plugin's next step is the protocol lookup, whose answer decides
  its companion list, and at this point a missing `version.json` is swallowed uncounted. Without
  the count, Decaf would call a wrong list certain. Only a complete verified read of the client's
  own file lets the plugin's decisions leave them out (mixin.md, "IMBlocker's exact initializer").
* **Thread starts.** Stage 1 construction tags and dispatch origins agree on
  `c2me` and `c2me-notickvd` in the plugin's `onLoad`. The observed starts
  are one FlowSched `WorkerThread`, one `UrgentWorkerThread` and C2ME's
  `SingleThreadExecutor`. The ordinary worker runs the mod's priority prologue
  before waiting. Both FlowSched workers can dispatch `Task.run`. The scheduler
  obtains a queue via Netty's `newMpscQueue()`, then polls it and invokes
  `Runnable.run`. The factory can itself be the first active use of
  `PlatformDependent`. Its nested `Mpsc` helper also initializes and logs
  before choosing a JCTools implementation. On an undeclared launch the counted
  factory returns a placeholder, whose first `Queue.poll` refuses on use without
  a second count or epoch mark, attributed to both owners. On a declared launch
  the queue is real and the scheduler polls it. An
  interface-wide exemption would also include user-defined queues.
* **Executor submission.** During Distant Horizons plugin initialization,
  `DhLogger` submits its repeating ticker to a `ThreadPoolExecutor`. Its custom
  thread factory and task run mod code.
- **Supervised starts.** C2ME's FlowSched threads and single-thread scheduler run as tagged JVM daemons. Distant Horizons submits the logger loop through a wrapped pool factory. The runtime preserves the logical daemon flag and the factory's context class loader. Starting a worker does not invalidate the file model. Worker writes and non-inert counts invalidate it, as does a worker read conflicting with a dispatch write before an untimed join. See [the ordering rules](threads.md#72-formal-file-epoch-rules-e1e5--m1) and [the production fixture](../../crates/decaf-hotspot/tests/threads_production.rs).
- **Completion and refusal.** An unjoined raw thread or pool with unobserved tasks always counts as outliving the session and blocks JVM reuse, even after park or exit. Each unobserved task also counts against the dispatch, submitter and original callback owners. Lambda and method-reference ownership comes from the creating lookup class. A timer has one fixed worker origin. A submission requiring another origin counts against the submitting and callback owners and refuses before enqueue. A refused shim call or use of a placeholder on a worker fails the owning stage, including when mod code catches the exception. Periodic tasks and nonzero delays count at submission. Pool subclasses, custom rejection handlers and executors without a proven supervision record cannot receive ordinary supervised submissions. Unsupported calls count or refuse.
- **Drain and polling.** Raw workers, `execute`, delayed work and the first periodic tick share a drain of at most 400 ms or half the remaining budget. Finite work can publish its refusal before close even alongside a permanent ticker. The drain can end while a body is running. A refusal published before close gets normal attribution. After close, `fold_late_events` adds only the events already present in the old session’s late ledger, under separate late-event keys. Anything arriving after that snapshot stays out of the report. Later ticks and work beyond the cutoff can therefore change affected stages, count keys and frequencies. The unjoined-work counts and JVM poison still apply. See [§7.1](threads.md#71-separating-honesty-from-determinism-m4). Timed `Object.wait` always counts. Polls of another started supervised thread via `isAlive` or `getState` count once per context, thread and key until an untimed join. These checks leave the file epoch unchanged.
- **Netty `PlatformDependent` (three members exact on a declared launch and in a command-line client's config plugin, the rest counted); `SystemPropertyUtil` (guarded):** `io/netty/util/internal/*` remains a `COUNT` family in `LibraryPolicy` because `PlatformDependent.<clinit>` probes `Unsafe`, direct-buffer internals, and `/etc/os-release`, and an undeclared launch says nothing about the reference's. The three members above are the exception. In `c2me-fabric`, `ModuleEntryPoint` calls `PlatformDependent.isWindows()`/`isJ9Jvm()`, `C2MEStorageThread` calls `PlatformDependent.newMpscQueue()`, and `NativeLoader.<clinit>` calls `SystemPropertyUtil.get("os.arch", "")` (now guarded as `(a)` intrinsic exact, immediately before FFM `java.lang.foreign.SymbolLookup.libraryLookup`, which stays refused). Without the declared temporary directory, `PlatformDependent` advances the file epoch before the first start. Kiwi's subsequent `File#listFiles(FileFilter)` in a joint launch remains counted.

## Host carrier `Object#hashCode` (Serilum Collective)

Serilum's `collective` puts vanilla blocks (`Blocks.CAMPFIRE`, `Blocks.OAK_SIGN`) into a `HashMap<Block, BlockEntityType<?>>` during `GlobalVariables.generateHashMaps()`. Previously, `Block$$Carrier.hashCode()` routed `java/lang/Object#hashCode()I` to `StdHost` (`game_object::IDENTITY_METHODS.hash_code`), which counted it and advanced the file epoch, blocking subsequent config reads in `difficulty-lock`, `double-doors`, `starter-kit`, `tree-harvester`, and `villager-names`.

On HotSpot (`crates/decaf-hotspot/src/bridge/mod.rs`, `is_identity_hashed_registry_object` / `carrier_identity_hash`), canonical `HostKind::GameRegistryObject` carriers whose real Minecraft 26.3 class hierarchy inherits `Object#hashCode()` and `Object#equals(Object)` verbatim (verified from `facts.txt` across every superclass and subclass: `Block`/`BlockBehaviour` [299 subclasses], `Item` [68 subclasses], `EntityType`, `BlockEntityType`, `MobEffect`, `Attribute`, `ParticleType`, `MenuType`, `GameRule`) are session-pinned on cross and answer `Object#hashCode()` with `System.identityHashCode(receiver)` without counting or advancing the file epoch. Because each canonical handle maps to one session-pinned carrier object, `x.hashCode() == System.identityHashCode(x)` and `a.equals(b) => a == b => a.hashCode() == b.hashCode()`.

Carriers whose real class overrides (or may override) `hashCode()` stay counted: `BlockState` (`game/block-state/`, `game/default-block-state/`, which inherits `StateHolder#hashCode()`), `Registry` (`game/registry/`), `DataComponentType` (`game/data-component-type/`), and `Holder` (`client/effect-holder/`).

### `SoundType` constants (Sound Physics Remastered)

`SoundTypes.<clinit>` puts `SoundType.WOOD` and the rest into a `HashMap`. The 131 captured constants answer `Object#hashCode()` with the identity hash of their one session-pinned object, on the pinned Fabric surface only (`State::keeps_sound_type_hash`). 26.3 `SoundType` extends `Object` and overrides neither `hashCode` nor `equals`. The answer needs a finished Mixin selection in which nothing targets `SoundType`: even a `@Unique` method could override `Object#hashCode()`. Otherwise it stays counted, as do the constants' sounds, volume and pitch, and `MapColor`'s hash.

## `commons-io` `IOUtils#toString` on jar resources (`carpet`)

`fabric-carpet` (`carpet.script.Module`) reads bundled `.sc` script resources via `Class.getClassLoader().getResourceAsStream(path)` and decodes them with `org.apache.commons.io.IOUtils.toString(InputStream, StandardCharsets.UTF_8)`. Previously, `org/apache/commons/io/` was wholly `Family.COUNT`, which counted `IOUtils#toString` and advanced the file epoch.

In `LibraryPolicy.commonsIoAction` and `Boundary.Guard`, the three exact `InputStream` overloads `IOUtils#toString(InputStream)`, `IOUtils#toString(InputStream, Charset)`, and `IOUtils#toString(InputStream, String)` are `Action.GUARD`:
- Verified from `commons-io-2.20.0.jar` bytecode: `IOUtils.<clinit>` only reads `File.separatorChar`, `System.lineSeparator()`, and allocates `ThreadLocal` scratch buffers; `toString(InputStream, Charset)` copies the stream through `InputStreamReader(input, Charsets.toCharset(charset))` into a `StringBuilderWriter` without touching files, URLs, or host state.
- Pass-through is allowed **only** when the stream is a read-only jar resource opened by Decaf (`Models.isJarResourceStream`: either `Models.ResourceStream` from `Class`/`ClassLoader#getResourceAsStream` or a JDK zipfs `InputStream` recorded by `JarRoots.ownsInputStream` from `Files.newInputStream` over a mod archive; `null` passes through to throw `NullPointerException`) and the charset is `null` (UTF-8 on JDK 25), an exact boot-loader JDK `Charset`, or a standard JDK charset name validated with ASCII-only `Charset.checkName` (mod `CharsetProvider` names stay counted; non-ASCII names such as Kelvin sign throw `IllegalCharsetNameException`).
- Any non-jar stream (arbitrary `InputStream`, mod subclass, VFS `FileStreams`), every `URL`/`URI`/`Reader` overload, and every other `org/apache/commons/io/*` member (`IOUtils.resourceToString`, `FileUtils.*` but the one below, etc.) stay `Action.COUNT`.

## `commons-io` `FileUtils#readFileToString(File)` (Biomes O' Plenty)

Biomes O' Plenty reads `config/biomesoplenty/biome_toggles.json` with it. The whole class was counted, so the read refused even for a supplied file. With no path named, the count also made every declared session config file unknown.

`CommonsFiles` answers this one overload from the file model. In the pinned commons-io 2.20.0 the member opens `Files.newInputStream(file.toPath())`, decodes it with an `InputStreamReader` in the default charset, and closes it. Decaf runs the same steps over the model, not commons-io's code:
- **Known file:** its bytes, decoded as UTF-8. Malformed input becomes U+FFFD and a byte order mark stays, unlike `Files.readString`, which throws on malformed input. The launch already refuses a host whose default charset isn't UTF-8.
- **File known to be missing:** the JDK's `NoSuchFileException` with the path as written.
- **Unknown file, a directory, or a file another stream holds:** counted as the `Files` read it is, and refused, since a `String` has no placeholder. A read changes nothing, so other declared files stay known.

Still counted under its own name: a `File` subclass, a null, a path the model can't hold, a commons-io that isn't the pinned jar, a mod's own copy, and every other `FileUtils` member, `write` and the charset overloads included. Reflection counts as `Method#invoke` (`commons_io_reads_a_known_file_from_the_model`, tests/mixin.rs).

## Resources a mod asks its loader for

`getResource`, `getResourceAsStream` and `getResources`, of a mod's class loader, of a `Class`
and of the application class loader (`getSystemResource*`), on a Fabric launch
(`sandbox/ClassResources.java`). These once answered null, or an empty enumeration, for every
name no mod jar held, so a mod that asked for a JDK, library or game class took a branch real
Fabric never takes, with nothing counted.

**What Knot does** (Loader 0.20.1, read with `javap` and seen in runs with the 26.3 server).
`KnotClassLoader` asks a `URLClassLoader` over its own class path first: the libraries Loader
makes visible before the mods (Log4j, SLF4J, Mojang logging, authlib, Gson; their order among
themselves changes from run to run), the mods, the server game jar, the other libraries. Only when
that has nothing does it ask the application class loader: the JDK's modules, then the launcher's
jars (Loader, ASM, Mixin). `getResources` lists its own copies, or else the parent's. A class under
a Mixin still answers with the jar's entry, not the transformed bytes. A directory entry of a jar
gives a URL and an empty stream.

The mods are every selected one, nested ones too, sorted by mod id, with the
`fabric.debug.loadLate` ids moved to the end. Loader's own nested MixinExtras is one of them, at
the place of the id `mixinextras`. A nested jar sorts by its own id, not beside its parent.

**What Decaf has** is the other mods' jars and the same JDK. It has the names, never the bytes, of
everything else: `data/launch-26.3-classpath.txt`, written by `tools/launch_classpath.py` from
jars whose digests the server bundle and the client manifest pin, and from Loader's nested jar,
and read by `loader/launch_classpath.rs`. The game's own entries and MixinExtras's are kept
exactly, the libraries' by directory, so the index says "maybe" too often rather than "no"
wrongly. The client's part lists Linux libraries, so on another system a client's names are all
"maybe". The JDK is asked for every name the other jars do not decide, also outside the packages
of its modules.

**One judge.** `ClassResources.holders` says which sources of the declared launch may hold a
name: the mod loader's copies (the mods', and with `--fabric-server-jar` the server libraries'),
the JDK's, and the jars Decaf lacks, from the index. Every rule that asks goes through it: these
resource methods, and `RealLoads`' class lookups, whose answer decides what ends the file hold.

**The rule.** A name is absent, answered null, an empty enumeration or `ClassNotFoundException`
with nothing counted, only where a proof covering the whole declared class path says so. A name
that a source Decaf has holds, and that Knot's order gives to it, is answered. Anything else is
counted.

The proof is the index, and it covers this launch only where:

- the shim surface is the pinned one (its server or client game jar is the index's);
- the first jar of the JVM's class path that holds Mixin has the digest the index header gives
  (`app sponge-mixin`). Loader and ASM are pinned at resolve (`DECAF_FABRIC_RESOLVER_CP`); the
  copies of them on the JVM's class path are not read again;
- a server jar given with `--fabric-server-jar` has the header's `server.jar` digest, which pins
  its libraries.

Otherwise (another shim surface, another Mixin, another server jar) nothing is absent: a mod's own
entry is still served, unless a jar of the indexed launches may come before it, and every other
request is counted, `getResources` too, since another jar may hold a copy.

| The name is | Answer |
|---|---|
| maybe in a library that is before the mods | counted |
| in a mod's jar | that jar's entry, from the first mod in the order above; `getResources` lists all, and also needs that no jar Decaf lacks may have it |
| in MixinExtras, and in no mod's jar before its place | surely there: a placeholder that refuses every use (a URL has none, so `getResource` refuses) |
| in two mods' jars, where one selected jar's `Class-Path` names another | the order is not the ids': surely there, and `getResources` counted |
| in the server game jar, and no mod's (a server library's copy loses to it) | surely there |
| maybe in another library, the client's jars or the launcher's | counted |
| in a server library Decaf has (with `--fabric-server-jar`), and in no mod's jar | that library's entry |
| a JDK module's | the JDK's own URL and stream |
| in no jar of the launch, proven | null, or an empty enumeration |

The module set is this JVM's. Where `JDK_JAVA_OPTIONS`, which `java` reads and an embedded JVM
does not, names a module option, `-Xbootclasspath`, or an argument file, or where
`JAVA_TOOL_OPTIONS`, `_JAVA_OPTIONS` or `DECAF_JVM_OPTS` names `-Xbootclasspath`, every JDK answer
(including `Class#getResource*` on a named JDK module class) is counted instead. Otherwise a `Class`
of a JDK module asks that module, under its encapsulation rules, and `Class#getResource(null)` throws
the JDK's own exception.

A stream over a mod's entry is the JDK's own jar stream, as Knot's is, so `markSupported`, `reset`
and a read after `close` behave as there. A file that is not a class is read through the host
first, so a jar changed on disk since resolve is still refused at the open. The audited library readers and `Files.copy` know the
stream of a file that is not a class. No game, library or launcher byte is ever supplied, even
where Decaf holds an identical jar.

`getSystemResource*` asks the application class loader, which sees the JDK and the launch's
`-cp`: on a server only Loader, ASM and Mixin, on a client also every library and the client jar.
So a client's system lookup of a game or library name is counted, never null.

Inside a Mixin config plugin window a request that would be counted is counted there and
answered with the host's copy or null, as a game class was before: a window's count makes that
plugin's decisions unknown and selection goes on. So a plugin, unlike other mod code, can still
see a null that Fabric would not give; its decisions are not trusted. The request also ends the
file hold.

A lookup of a class that finds nothing asks `holders` too: any miss that is not proven absent
(whether a jar surely has it or only may have it) ends the file hold and is counted once (mod
loader misses via `ModClassLoader.missingLoads`, misses on any other loader — including
`TypeNotPresentException` from `MethodType.fromMethodDescriptorString` — via `RealLoads.failed`,
and swallowed `null` slots in `ClassUtils.convertClassNamesToClasses` via `RealLoads.swallowedClassMiss`
returning a counted placeholder list), and only a proven absence leaves the hold and counts nothing.
Unaudited library class-lookup wrappers (`org.apache.logging.log4j.util.LoaderUtil` and
`com.google.common.reflect.ClassPath$ClassInfo#load`) are counted unconditionally. The one
exception is `Class.forName(name, initialize, null)` when `JDK_JAVA_OPTIONS` is unset: the
bootstrap loader is the same here as in the real launch, so its `ClassNotFoundException` is
neither signed nor counted. Conversely, every audited name-to-class and descriptor-to-class entry
point (`Class.forName`, `ClassLoader#{loadClass,findClass,findSystemClass,findLoadedClass}`,
`ClassUtils#getClass`, `MethodType.fromMethodDescriptorString` — where a null loader defaults to
`AppClassLoader`, `ConstantDesc#resolveConstantDesc`, and `MethodHandles.Lookup#findClass`) passes
through `RealLoads.auditClassLookup`: a lookup through a non-mod `ClassLoader` (not inheriting
from the mod loader, or `findSystemClass`) that resolves a class from Decaf's application class
path is counted and refused when the reference launch's application class loader does not hold
that class (such as server libraries on a dedicated server; on an unproven launch where
`referenceSide == UNKNOWN`, direct `AppClassLoader` lookups remain handled by `RealLoads.named`).

`ServiceLoader.load` on a mod-defined service requires the effective loader (the explicit second
argument for the 2-arg form, or the current thread's context class loader for the 1-arg form) to be
the mod loader itself; on Fabric launches (`fabricSources() != null`) it also asks `holders` for
`META-INF/services/<service>` and counts when the launch is unproven or a jar Decaf lacks may hold
a provider file (pinned `client.jar` has no `META-INF/services/` entries, verified against the jar).

Counted still: `ClassLoader#resources` (a placeholder), reflective and method-handle calls of
these methods, `URL#openStream`,
`openConnection` and `equals` on an answered URL, a receiver that is not a Fabric mod loader, and
the Mixin service's `getResourceAsStream` and `getClassBytes`. NeoForge and other launches keep
the old host answer, but a null or empty one, a `getResources` list and a system lookup of theirs
are counted and end the hold: nothing says what their class path holds. A `Class-Path` link to an unselected
file in the game folder is not followed.
`resource_requests_answer_as_knot_or_count` (`tests/fabric_roots.rs`) and
`non_mod_loader_class_miss_counts_once_without_double_counting_mod_loader` (`tests/mixin.rs`) cover
the table, the proof's conditions, `ServiceLoader`, non-mod loaders and the class lookups.

## Scope and remaining gaps

- The pass covers classes defined by `ModClassLoader`. Calls into parent-loaded libraries are gated
  ("Game libraries" above), but what their code does inside an ungated member, JDK internal calls and
  code transformed or generated outside that loader can perform operations that never visit these
  guards. The launcher supplies trusted jars only on the parent classpath. Any future Mixin or
  alternate-loader path must run the policy after its last bytecode transformation. The product
  isolation gate still needs operating-system restrictions. In-memory call families may make
  indirect JDK calls to load default data, such as locale data in formatters. The package policy
  covers the explicit entry points listed above.
- The VFS adapter covers common config operations, and the four file stream classes and two `Files`
  stream factories go to the session's model ("File streams"). `RandomAccessFile`, memory-mapped and
  provider-specific I/O, channels, and the modeled copy, move and watch APIs need more bridge
  support. Non-default buffered-writer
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
- `Refused` extends Java `Error`, and its constructor logs the refusal in Rust, so a refusal thrown
  from anywhere reaches the refusal log. The Fabric and NeoForge stage wrappers
  (`Driver.fabric`, `Driver.neoforge`) compare the refusal count before and after the call, and
  `Boundary.stageGuard` offers the same check to another trusted loader. A mod that catches a
  refusal cannot therefore convert a refused stage to success. Code in a catch-all handler can
  still run before the stage returns. Interpreter fatal errors cut execution off earlier.
- The interpreter can represent an unknown constructor with an inert object. HotSpot refuses constructors
  that could run outside-world code, including file-backed logging and formatting, JavaBeans and JFR.
  The probes explicitly preserve these refusal differences.
- H4 should take over the VFS and resource adapters when the shared model context is available. H8 can
  use the count table and refusal log to distinguish placeholder parity from deliberate early stops.

## Checks and measurements

Strict Clippy reports zero diagnostics across the rebased crate. All Rust tests passed under
JDK 25. At the previous revision, the Collective Fabric entrypoint ran under `unshare -rn` with the
generated Fabric shims and returned `ran-hollow`, with zero entrypoint failures and zero bridge
refusals. Its three counts were `URL.openConnection` once and the two existing unknown `MapColor`
fields. That entrypoint run was not repeated after the changes on this page.

The differential test replays 60 extra review probes: **39 match the interpreter and 21 are
HotSpot-better**, with none gated. HotSpot-better means the JDK or model returns an exact usable
answer with no count where the interpreter counts or approximates. The former `julLogger` probe
was the one gated case; it now returns a real logger.

`fixtures/FileProbe.java` (2026-12-07) runs each modelled file-stream member against the interpreter, from
hosts seeded alike:
- **Same answer, nothing counted (9 probes):** FileOutputStream's three writes, truncation on reopen,
  FileInputStream's `available`/`read`/`read(byte[])`/`skip`/`readAllBytes`/EOF, an `OutputStreamWriter`
  and `BufferedReader` round trip, `FileWriter` with a charset and `write(String, int, int)`, `FileReader`,
  `Files.newOutputStream` under a `PrintWriter`, and `Files.newInputStream`.
- **Same answer, nothing counted, JDK 25.0.5's text (review round):** an append after a
  `FileOutputStream` and a charset reset (`appendAfterStream`), `FileWriter`'s range, null,
  closed and `write(int)` checks (`writerChecks`), and zero-length and out-of-range calls after
  close (`zeroAndBounds`).
- **Same answer, same exception text:** a write after close (`IOException: Stream Closed`).
- **Same counted call:** an appending `FileOutputStream` and `newOutputStream(…, APPEND)`; a
  missing file, a directory and a missing parent (`inputMissing`, `openChecks`); a non-UTF-8
  `FileReader` (`readerChecks`); and the reads of a file a lone surrogate made unknown
  (`surrogate`). Each must count on both sides.
- **HotSpot only, JDK's answer:** the stand-ins' classes (`standInClasses`), the composed bulk
  read's checks (`bulkReadChecks`) and the channel stream's range message (`channelWrites`).
- **Across ticks:** `tickWrite`, `tickReplace`, `tickAppend` with a collection point before each
  give `Zb` on both sides.
- **HotSpot-better:** a constructor reference (`methodRef`).
- **Counted, then refused at return:** `getChannel`.
- **Refused:** a mod subclass of `FileOutputStream`.

The probe also checks that the stand-in is an `instanceof FileOutputStream` with the JDK's `toString`, that
no `h6-fs-*` file reaches the real disk, and the three null-receiver NPEs. `fixture_hotspot_routes` checks
`call_member` and the stream stash across collection points through the public API.

The rewrite-cache probes cover a class that a mod jar and the parent class path both supply: the
cold rewrite follows the parent's copy, a warm loader hits, and replacing the parent copy makes the
next run miss and produce the new rewrite. The probe runs one phase per JVM because a parent jar is
fingerprinted once per JVM.

The static sweep of 40 Fabric and 20 NeoForge jars now finds **8,240 gated symbolic JDK invoke sites**
across 699 members (re-measured in the 2026-12-04 review, identical before and after the startup
work). It found 11,541 at an earlier revision. The review reported 16,279 at the member-list revision and 6,866 before
count-by-default. That count includes 3,971 modeled calls, 3,745 counted calls, 3,092 refused
sites, 668 guarded calls and 65 initialization replacements. It is a static count. It excludes
nested jars, inherited calls named on mod classes, dynamic targets and execution frequency. The
explicit AWT gate accounted for 2,516 RGB/RGBA `Color` constructor sites, which now pass. The
sweep was not repeated after that change.

A pattern `switch` over enum constants compiles to a `typeSwitch` bootstrap whose labels are
dynamic constants of `Enum$EnumDesc`. Those constants are exactly the enum's own constants, so the
rewriter accepts them, and a pattern switch on an enum now passes.

The load benchmark uses Temurin 25.0.5+8 on agentbox standard-4. Each cell is the median of five
fresh JVMs, and the two revisions alternate inside every repetition because the machine is shared.
**Total** is the `ModClassLoader` construction plus the eager transform of every class in the jar
with the class bytes already in memory. **First** is the first mod in a fresh JVM with a warm cache;
**later** is the second and later loader of the same JVM; **cold** uses a fresh cache, so every
class is rewritten and the cache file written.

| Mod | Revision | Cold, ms | First mod, ms | Later mod, ms |
|---|---|---:|---:|---:|
| Collective Fabric 26.3.0-8.88 (809 classes) | before | 741.25 | 157.56 | 24.77 |
| | after | 716.52 | **97.34** | 22.67 |
| Xaero's Minimap NeoForge 26.3-26.6.2 (662 classes) | before | 625.38 | 117.92 | 22.80 |
| | after | 618.08 | **93.91** | 17.13 |

The same run with an application archive trained by `CacheTrainer` (`archive.sh`), which now calls
`ArchiveWarmup`, so the sandbox's classes and the JDK classes the first mod touches are inside the
archive. These cells use a jar classpath, which is what the launcher supplies:

| Archive | Mod | Plain first mod, ms | With archive, first mod, ms | Plain later, ms | With archive, later, ms |
|---|---|---:|---:|---:|---:|
| AOT | Collective | 82.23 | **75.35** | 23.27 | **17.40** |
| AOT | Xaero's | 77.92 | **75.01** | 15.84 | **15.05** |
| CDS | Collective | — | 89.72 | — | 19.38 |
| CDS | Xaero's | — | 78.74 | — | 14.15 |

The first mod's cost was split with per-stage timing and `-Xlog:class+load` on the pre-change code
(Collective, warm cache, fresh JVM, loader 88 ms plus loop 60 ms in that run):

| Cause | ms | Where |
|---|---:|---|
| `MessageDigest.getInstance("SHA-256")` for the transformer digest, jar fingerprints and facts hash | 26–33 | JCA provider framework, one-time |
| `Transformer.DIGEST`: reading every `decaf.rt` class and SHA-256ing it | 15–17 | loader construction |
| Jar fingerprint and class-entry list, two `JarFile` passes | 19–22 | loader construction |
| Facts parse: `BufferedReader` + `String.split` (compiles a `Pattern`) over 3.6k rows | 12–13 | loader construction |
| `Boundary`'s static initializer: four `MethodHandles` lookups for linked sites | 4 | loader construction |
| Logging setup (`LogManager` and the root `ConsoleHandler`) | 6–8 | loader construction |
| Cache payload: `DataInputStream.readUTF` per entry (1,569 calls) and 1,002 dependency checks | 46–51 | first transform, one file |
| Everything else: JDK class loading, `HashSet.of` tables, `Set.of` allocated per call | the rest | both |

Per class, the rewrite cache now keeps the same decisions and writes the same entries: the changed
parts are how the name is hashed, how dependencies are filtered, how the payload is laid out and
what the policy tables cost. The two fees that remain are the one-time JDK class loading the archive
covers and the CRC32 of the 3 MB payload.

With the cache off, one run each measured 542.67 ms for Collective and 428.93 ms for Xaero's at the
earlier revision.

The warmed 12-million-call loop measures guarded dispatch after JIT compilation, as the median of
three fresh JVMs:

| Probe | ns per call |
|---|---:|
| Ordinary mod computation | 3.42 |
| Mod executor through its class | 3.31 |
| JDK-interface call on a mod receiver | 3.30 |
| The same interface call with eight receiver classes | 11.94 |
| Guarded `Field.get` on a mod field | 4.12 |
| Guarded `Method.invoke` on a mod method | 4.57 |

The review measured 68–78 ns for the megamorphic case and 325–341 ns for the guarded reflection
calls. A virtual site now selects its target through a per-receiver-class `ClassValue`, and
reflection caches its decision per `Member` and calls through an exact invoker. The earlier
unguarded baseline measured 3.58 and 3.72 ns/call for the first two probes.

Set `COLLECTIVE`, `XAERO` and `CORPUS` to the two read-only jars and the 60-jar corpus root.
`CacheBench` takes a jar, a facts file, then optionally a probe jar and a number of loaders to
construct in one JVM. The following runs a cold/warm pair for each mod, the call benchmark and the
static sweep. Use fresh cache paths and repeat three times for the medians.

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
    bench "$B/collective" "$COLLECTIVE" "$P/facts/fabric.txt" ""
    bench "$B/xaero" "$XAERO" "$P/facts/neoforge.txt" ""
done
# Three loaders in one JVM: the first is cold, the later ones show the steady state.
bench "$B/steady" "$COLLECTIVE" "$P/facts/fabric.txt" "" 3
bench off "$COLLECTIVE" "$P/facts/fabric.txt" "$B/probe"
java -Xmx384m -cp "$B/rt" decaf.rt.sandbox.Sweep "$CORPUS"/{fabric,neoforge}/*.jar |
    awk -F '\t' '{ sites += $2 } END { print sites }'
```

### `Lookup.lookupClass()`

Event buses call `lookupClass()` on a lookup they made themselves. The answer is the real one when the class is the caller's own loader's and stands for itself, or the `Object` of `publicLookup()`. A shim, a hidden class, a JDK class and anything under `net/minecraft/` or `com/mojang/` still counts: a Mixin handler can run from a class of Decaf's beside its game target.

### Explicit lambda conversion

A direct Java 25 `LambdaMetafactory.metafactory` call checks its lookup and implementation each time. The lookup must belong to the rewritten caller and retain full access. The interface must declare the requested abstract method, and be the mod loader's own, `Runnable` or one of `java.util.function`. A direct mod implementation needs a passable static or virtual method of a class the mod loader defined. An override of such a method is a mod subclass's, rewritten by the same loader, so whichever body the JVM selects is one the mod could call itself. A second supported shape captures one `MethodHandle` using the JDK's own `MethodHandles.invoker` for the same SAM and instantiated signature. This adapter only invokes a handle already held by the caller. JVM linkage, invocation, argument conversion and target exceptions remain Java's. Parent implementations, shims, arbitrary adapters, unrelated lookups and explicit `altMetafactory` calls remain refused.

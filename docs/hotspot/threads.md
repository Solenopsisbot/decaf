# Honest Mod-Thread Execution on HotSpot

> **Status:** Design round (based on `origin/hotspot` at `2c8a424b8`, 2026-12-11).
> No production implementation is landed with this document; small standalone validation spikes
> live under [`crates/decaf-hotspot/spikes/threads/`](../../crates/decaf-hotspot/spikes/threads/README.md).

## Problem statement

On `2c8a424b8`, `greedy-198` (from the 198-mod settled realpack in
[`docs/hotspot/realpack-results/vanilla/settle.json`](realpack-results/vanilla/settle.json))
keeps **192** mods and drops **6**: `c2me-fabric`, `distanthorizons`, `vmp-fabric`, `servercore`,
`do-a-barrel-roll`, and `zfastnoise`. A single launch of all 198 mods is refused during Mixin
config selection at Kiwi's `File#listFiles(FileFilter)` (`snownee.kiwi.customization.CustomizationServiceFinder#shouldEnable`),
because earlier Mixin-plugin-phase calls have already tainted the file-model epoch:

- **`distanthorizons`**: `DhLogger.<clinit>` calls `ThreadPoolExecutor#execute(Runnable)` (×2) to
  start its daemon log-rate-limiter ticker thread;
- **`c2me-fabric`**: `GlobalExecutors.<clinit>` calls `Thread#start()` (×3) to start flowsched's
  `ExecutorManager` worker threads and `SingleThreadExecutor`, alongside Netty `PlatformDependent`
  checks (`isWindows`, `isJ9Jvm`, `newMpscQueue`), `Runtime#maxMemory`, and `System#setProperty`.

Because Decaf currently counts `Thread#start`, `ThreadPoolExecutor#execute`/`submit`, and
`CompletableFuture#*Async` — and none of them is on the file-inert allow-list
([`crates/horizon-native-java/src/io_epoch.rs`](../../crates/horizon-native-java/src/io_epoch.rs)) —
any thread start immediately sets the global file epoch (`?unknown-path:/`). Once the epoch is
tainted, every subsequent file read in every later mod is counted, and Kiwi's `listFiles(FileFilter)`
returns a counted placeholder that refuses on `ifnull` / `arraylength`.

This document specifies how to execute mod threads **honestly** on HotSpot without weakening
Decaf's honesty rule, determinism guarantees, file-model soundness, or bounded VM shutdown.

---

## 1. What real Java does

On a real Fabric 0.20.1 / Minecraft 26.3 server on JDK 25, mod threads run concurrently with
Mixin selection, entrypoint execution, and the 20 Hz game tick loop. Bytecode inspection
(`javap -c -p`) of the realpack jars on `2c8a424b8` shows the exact patterns mods rely on:

| Mod | Class & method | Thread / executor mechanism | Daemon? | What the thread actually does |
|---|---|---|---|---|
| `distanthorizons` | `DhLogger.<clinit>` (loaded by `AbstractDhMixinPlugin.<clinit>` during Mixin selection) | `ThreadUtil.makeSingleDaemonThreadPool("Log Ticker")` (`ThreadPoolExecutor` + `DhThreadFactory`, priority `MIN_PRIORITY`) → `TICKER_THREAD.execute(DhLogger::runTickerLoop)` | Yes (`isDaemon = true`) | **Infinite loop:** `Thread.sleep(1000L)`, prune GC'd `WeakReference<DhLogger>` from `Collections.synchronizedList` (logging a warning via Log4j if collected), reset each logger's `AtomicInteger logCountsThisSecondRef` to `0`. Touches **no files** and **no game shims**. |
| `c2me-fabric` | `GlobalExecutors.<clinit>` (loaded during Mixin selection) | `new ExecutorManager(GLOBAL_EXECUTOR_PARALLELISM, ...)` spawns `WorkerThread`s (`c2me-worker-%d`) + `UrgentWorkerThread` (`c2me-urgent`), plus `new SingleThreadExecutor()` (`c2me-sched`) → `Thread#start()` ×3 | Yes (`setDaemon(true)`) | `WorkerThread.run()` runs `ThreadPriorityPresets.applyToCurrentThread()` then loops on `waitObj.acquireUninterruptibly()` + `Thread.onSpinWait()`. `UrgentWorkerThread.run()` loops on `urgentWakeup.acquireUninterruptibly()`. `SingleThreadExecutor.run()` loops draining a Netty MPSC queue and blocking in `sync.wait()`. During Mixin selection no tasks are submitted; all 3 threads park immediately. Touches **no files** and **no game shims**. |
| `fabric-api` | `net.fabricmc.fabric.impl.base.event.ArrayBackedEvent.<clinit>` (`fabric-api-base`) | `UPGRADES = Executors.newSingleThreadExecutor(r -> new Thread(r, "Fabric event invoker generator"))` | Yes (`setDaemon(true)`, priority 1) | When an event's handler array reaches `CombinedInvokerFactory.minUnrolled()`, `scheduleUpgrade` submits a job to asynchronously define/swap an unrolled invoker class (`CombinedInvokerFactory`) under `this.lock`. Today `net.fabricmc.fabric.*` runs as parent shims rather than jar bytecode, so this is latent for now, but any real Fabric API event implementation or Sunrise runtime executes it. |
| `cicada` | `nl.enjarai.cicada.Cicada#onInitialize` (entrypoint phase) | `CompletableFuture.runAsync(Runnable, ConversationManager.getThreadPool())` | Pool daemon | Runs `ConversationManager#init()`, which calls **`FabricLoader.getInstance().getEntrypoints("cicada", CicadaEntrypoint.class)`** (crosses `Bridge` into Decaf's loader/entrypoint model) and loads conversation JSON/YAML resources. |
| `prickle` | `net.darkhax.pricklemc.fabric.PrickleMCFabric#onInitialize` (entrypoint phase) | `CompletableFuture.runAsync(PrickleMCFabric::checkForUpdates, UPDATE_EXECUTOR)` (`Executors.newSingleThreadExecutor`, `"PrickleMC-Update-Checker"`) | Yes (`setDaemon(true)`) | Calls **`DetectedVersion.tryDetectVersion()`** (game shim crossing `Bridge`), builds an HTTP URL, and calls **`URL#openConnection()`** (`HttpURLConnection`, HEAD with 5 s timeouts; catches `Exception` and logs via SLF4J). |
| `better-stats` | `BetterStatsRestAPI$RateLimitingInfo.<clinit>` (entrypoint phase) | `CompletableFuture.supplyAsync(computeNicMacAddr)` and `supplyAsync(computeMachineGuidHash)` on **`ForkJoinPool.commonPool()`** | ForkJoin daemon | Opens a `DatagramSocket`, connects to `1.1.1.1:53`, reads `NetworkInterface.getHardwareAddress()`, and hashes machine GUID. Callers poll `future.state() == Future.State.SUCCESS ? future.resultNow() : null`. |

Two critical structural facts fall straight out of this bytecode:

1. **Worker threads run infinite blocking loops (`Thread.sleep`, `Object.wait`, `Semaphore.acquireUninterruptibly`).**
   `DhLogger.runTickerLoop()` never returns; `c2me`'s `WorkerThread`, `UrgentWorkerThread`, and
   `SingleThreadExecutor` loop until `shutdown` is set. Any design that tries to execute their
   tasks synchronously on the calling thread will **hang the launch forever**.
2. **Some background tasks perform real host/bridge or gated I/O calls (`cicada`, `prickle`, `better-stats`),
   while others perform zero host/file/game work (`distanthorizons`, `c2me-fabric`, `fabric-api`).**
   A thread's existence is not a host effect; what the thread *calls* is.

---

## 2. Why Decaf counts today

Today's policy ([`Policy.java`](../../crates/decaf-hotspot/java/decaf/rt/sandbox/Policy.java),
[`Boundary.java`](../../crates/decaf-hotspot/java/decaf/rt/sandbox/Boundary.java),
[`InlineExecutor.java`](../../crates/decaf-hotspot/java/decaf/rt/sandbox/InlineExecutor.java))
counts `Thread#start`, `ThreadPoolExecutor#execute`/`submit`, `ScheduledThreadPoolExecutor#schedule*`,
`CompletableFuture#*Async`, `Thread#sleep`/`join`/`interrupt`/`onSpinWait`, `Object#wait`/`notify`/`notifyAll`,
`ForkJoinPool`, `LockSupport`, and `Cleaner`, refuses `Timer` and `ThreadGroup`, and models
`Executors.new*` (plus `Executor`-typed calls on `ThreadPoolExecutor`) via `InlineExecutor`.

Six concrete invariants drove that choice. Any design for real mod threads must address all six:

### 2.1 Determinism of counts and verdicts
Decaf's parity harness, regression board, and `StdHost` verdict (`ran-clean`, `ran-hollow`,
`ran-partial`, `refused`) depend on repeatable `unknown_host_calls` and `bridge_refusals`. If a
background thread runs concurrently with entrypoints and calls a counted API (`prickle` calling
`URL#openConnection()`, `better-stats` calling `DatagramSocket#<init>`), whether that count lands
before `close_with_host` reads `StdHost` depends on OS thread scheduling. A launch could read
`ran-clean` on run 1 and `ran-hollow` on run 2.

### 2.2 Host and bridge calls from threads outside dispatch windows
[`crates/decaf-hotspot/src/bridge/mod.rs`](../../crates/decaf-hotspot/src/bridge/mod.rs) enforces
strict single-thread admission through a Rust `thread_local!`:

- `THREAD_CONTEXT` (`Outside` / `Ready` / `InCall`) is `Ready` **only** on the dispatch thread
  inside `bridge::scope` / `register`.
- `check_thread()` (`bridge/mod.rs:429-438`) returns `Err(Fail::WrongThread)` whenever any other
  thread calls a `Bridge` or `Boundary` native while `LIFECYCLE == ACTIVE`, and `Err(Fail::Inactive)`
  once `close_with_host` / `Installation::drop` flips `LIFECYCLE` to `STARTING_OR_CLOSING` or `QUIESCED`.
- `embed.rs` (`start_prepared`) closes the bridge session immediately after entrypoints return
  (`bridge::close_with_host`), releasing all JNI `GlobalRef`s for model-kept objects. Any background
  thread still calling `Bridge` or `Boundary` after `start_prepared` returns would either race
  teardown or find no session.

### 2.3 File I/O racing the file model
`StdHost`'s virtual filesystem and `HostSession`'s open-stream tables
([`sandbox.rs`](../../crates/decaf-hotspot/src/sandbox.rs),
[`FileStreams.java`](../../crates/decaf-hotspot/java/decaf/rt/sandbox/FileStreams.java)) assume
a single sequential mutator. While `STATE` is protected by `Locked<State>`, allowing unsynchronized
or uncoordinated file writes from a background thread while the dispatch thread is reading configs
makes the dispatch thread's file answers depend on thread scheduling — violating the honesty rule
that Decaf never silently guesses a race outcome.

### 2.4 Count and refusal attribution to a mod or jar
Two subtle mechanisms break if background threads record directly into global state:

- **`Boundary.stageGuard` and `Entrypoints.invoke` (`Boundary.java:250`, `Entrypoints.java:588`)**
  snapshot `int before = Boundary.refusalCount()` before running mod B's entrypoint and fail **mod B**
  if `refusalAt(before) != null` afterwards. If a background thread spawned earlier by **mod A**
  triggers `Bridge.refuse(...)` while mod B is executing, `Bridge::log_refusal` appends to the
  single `state.raised` vector and **falsely fails mod B**.
- **`MixinWeaver.countedHere()` (`MixinWeaver.java:228`, `FabricClassLoader.java:140`)** reads
  `COUNTED_LOADS`, a `ThreadLocal<long[]>`. If a background thread loads a counted class during
  Mixin selection or weaving, the main thread's `COUNTED_LOADS` misses it entirely.

### 2.5 Verdict on a thread still running at window end
When all entrypoints finish (or a Sunrise tick ends), daemon workers like `DhLogger`'s ticker and
`c2me`'s flowsched threads are **still alive** (parked waiting for future work). That is normal
real-Java behavior, not a failure. By contrast, a one-shot async task launched by `cicada` or
`prickle` that is *still running* when a launch finishes has unfinished side effects (it might still
be about to call `FabricLoader.getEntrypoints` or `URL#openConnection`). The design must cleanly
distinguish "live idle daemon" from "unobserved pending effect."

### 2.6 Shutdown (`Vm::destroy`)
[`crates/decaf-hotspot/src/vm.rs:338-376`](../../crates/decaf-hotspot/src/vm.rs#L338-L376) destroys
the JVM via `JavaVM::destroy()` (`JNI_DestroyJavaVM`) on a worker thread with a 5-second deadline
(`VmError::ShutdownTimeout`). Per the JNI specification, `DestroyJavaVM()` blocks until **every
non-daemon Java thread exits**. A single non-daemon mod thread parked in `Object.wait()`,
`Thread.sleep()`, or `Semaphore.acquireUninterruptibly()` wedges `DestroyJavaVM()` past its 5 s
deadline.

**Spike 1 empirical proof** ([`destroy_vm_spike.c`](../../crates/decaf-hotspot/spikes/threads/destroy_vm_spike.c)
and [`ThreadSemanticsSpike.java`](../../crates/decaf-hotspot/spikes/threads/ThreadSemanticsSpike.java),
run on Temurin 25.0.5+8 under `unshare -rn`):

```text
=== ThreadSemanticsSpike ===
logicalDaemon=false jvmDaemon=true threwSetDaemonAfterStart=true
tcclInheritedAtInit=true
acquireUninterruptiblyStillAliveAfterInterrupt=true
uehCaptured=boom-from-subclass

=== destroy_vm_spike ===
mode=daemon    result=DESTROYED                  elapsed_ms=0.30
mode=nondaemon result=TIMEOUT_BLOCKED_AT_1000MS
```

Because `c2me`'s `WorkerThread` and `UrgentWorkerThread` block in `Semaphore.acquireUninterruptibly()`,
calling `Thread.interrupt()` on them does **not** wake them. Daemonization before `start()` is
mandatory to guarantee bounded `DestroyJavaVM`.

---

## 3. Design options

### Option (a): Real threads with boundary-gated host/bridge calls

Allow `Thread#start` (and real `ThreadPoolExecutor` / `ScheduledThreadPoolExecutor` / `Executors` /
`CompletableFuture#*Async`) to start real JVM threads. `Thread#start` itself is exact and does not
taint the file epoch; the file epoch advances only when a thread actually executes a file-affecting
or non-inert counted call. Any host or `Bridge` call from a non-dispatch thread is refused or
counted *at that call*.

- **Pros:**
  - 100% honest Java thread semantics for pure in-memory concurrency (`DhLogger`, `c2me` flowsched,
    `ArrayBackedEvent.UPGRADES`).
  - Never deadlocks on infinite worker loops (`DhLogger.runTickerLoop`, `c2me` workers) or
    producer-consumer barriers.
  - Naturally matches real HotSpot for Sunrise's persistent multi-tick server lifecycle.
- **Gaps if implemented naïvely:**
  - **Spin-loop hazard:** Keeping `Thread#sleep` or `Object#wait` as `COUNT` (which return
    immediately without blocking) turns `DhLogger.runTickerLoop()` and `c2me`'s
    `SingleThreadExecutor.run()` into 100%-CPU hot loops hammering `Boundary.count` millions of
    times per second! Blocking primitives *must* become exact alongside `Thread#start`.
  - **Cross-mod refusal bleed:** Without per-thread refusal tagging, an off-thread `WrongThread`
    refusal from mod A trips `Boundary.stageGuard` for mod B.
  - **Shutdown hang:** Non-daemon mod threads block `DestroyJavaVM()` past its 5 s deadline.
  - **Classloader / Mixin races:** `MixinWeaver` and `ModClassLoader` currently have unsynchronized
    mutable fields, and SpongePowered Mixin's `MixinProcessor` is not thread-safe during `select()`.
  - **Non-deterministic counts:** If an off-thread `count()` simply adds to `StdHost` while racing
    session close, counts vary from run to run.

### Option (b): Deterministic executor modelling (expanding `InlineExecutor`)

Execute submitted tasks synchronously/cooperatively on the dispatch thread (in FIFO or
deterministic queue order), keeping the JVM single-threaded for all mod code.

- **Pros:**
  - Perfectly deterministic execution order and count attribution; zero thread races; zero
    `DestroyJavaVM` shutdown risk.
  - Works today for trivial one-shot `Executors.newSingleThreadExecutor().submit(shortTask)` calls.
- **Fatal flaws on realpack & honesty:**
  1. **Deadlocks on infinite worker loops:** `DhLogger.<clinit>` submits `DhLogger::runTickerLoop`
     (`while (true) { Thread.sleep(1000); ... }`) to a `ThreadPoolExecutor`. `c2me` calls
     `Thread#start()` on `WorkerThread`, `UrgentWorkerThread`, and `SingleThreadExecutor`, all of
     which loop forever on `Semaphore` / `Object.wait()`. Running any of these inline hangs the
     launch permanently.
  2. **Deadlocks on inter-task synchronization:** Any mod that spawns a thread/task and then waits
     on a `CountDownLatch`, `CompletableFuture.join()`, or `BlockingQueue.take()` for that task
     deadlocks if tasks are deferred, or deadlocks if the task waits on the caller to finish `<clinit>`
     (classic Java class-initialization deadlock: a task launched in `<clinit>` that touches the
     initializing class blocks on the `<clinit>` lock if run on another thread, or runs with
     half-initialized static fields if run inline!).
  3. **Violates the honesty rule:** Mods can observe `Thread.currentThread()`, `Thread.isAlive()`,
     `ThreadLocal` isolation, `Future.isDone()` before completion, and asynchronous `Event` invoker
     upgrades. Even today, `InlineExecutor` (`Boundary.java:735-741`) silently runs `Executor`-typed
     `ThreadPoolExecutor` submissions inline, which is only safe while no mod submits a blocking
     loop through the `Executor` interface.

**Verdict on Option (b):** Unviable as the general mechanism for `Thread#start` or
`ThreadPoolExecutor#execute`. It cannot boot `distanthorizons` or `c2me-fabric`.

### Option (c): Recommended — Supervised Real Mod Threads (Option A + Safety/Attribution Envelope)

Adopt **Option (a)** as the execution model, wrapped in a thin **supervision envelope**
(`decaf.rt.sandbox.ModThreads` + Rust `ThreadContext::ModWorker`) that closes every gap listed
under Option (a) without sacrificing honesty:

1. **Mod-thread registry (`ModThreads`):**
   - Intercept `Thread#start()` (and `Thread$Builder#start` when virtual threads are enabled) via
     `MODEL` rather than `COUNT`.
   - Before calling the real `Thread.start()`, `ModThreads.start(Thread t)`:
     - Checks the per-launch thread cap (`DECAF_MAX_MOD_THREADS`, default 64; excess starts throw
       `Bridge.refuse("mod thread limit exceeded")`).
     - Records the mod's logical `isDaemon()` flag in a synchronized `WeakHashMap<Thread, Boolean>`,
       then forces `t.setDaemon(true)` on the JVM thread while `t.getState() == Thread.State.NEW`.
       (`Thread#isDaemon` is a `MODEL` reading the logical map, so mod code sees the exact boolean
       it set while `DestroyJavaVM` is guaranteed never to block!)
     - Wraps `t`'s `UncaughtExceptionHandler` (preserving any mod-installed handler) so uncaught
       `decaf.rt.Refused` exceptions are always captured into the launch's off-thread refusal log
       and uncaught `Throwable`s print to Decaf's contained stderr, never the host process's stderr.
     - Records `(launchEpoch, originContext, threadWeakRef)` in `ModThreads.LIVE` and registers
       the thread as a supervised mod worker.
   - Because this hooks `Thread#start()` rather than wrapping `Runnable`, it works identically for:
     - `new Thread(runnable).start()`,
     - `Thread` subclasses overriding `run()` (`c2me`'s `WorkerThread`, `UrgentWorkerThread`,
       `SingleThreadExecutor`),
     - `ThreadPoolExecutor` / `ScheduledThreadPoolExecutor` workers (their internal `addWorker`
       calls `Thread.start()` — wait: `ThreadPoolExecutor` lives in `java.base`, which is NOT
       rewritten! See §3.1 below for how `ThreadPoolExecutor` / `Executors` / `CompletableFuture`
       route their worker creation through `ModThreads`!).
2. **Exact blocking primitives (eliminating spin-loop hazards):**
   - Move `Thread#sleep`, `Thread#onSpinWait`, `Thread#yield`, `Thread#join`, `Object#wait`/`notify`/`notifyAll`,
     `TimeUnit#sleep`/`timedWait`/`timedJoin`, and `CountDownLatch#await` to exact JDK execution
     (with a `GUARD` on `Thread#interrupt` so a mod can only interrupt mod-owned threads or itself,
     never Decaf's `decaf-handle-reaper` or JVM system threads!).
   - On `Thread#sleep` / `Object#wait` / `Thread#join` from the **dispatch thread**, keep a bounded
     deadline or watch for launch timeout (in `engine_hotspot.rs`, `START_BUDGET` already bounds the
     whole launch; CLI `run` has its harness timeout).
3. **Explicit `ThreadContext` split in Rust (`bridge/mod.rs`):**
   - Replace the binary `Ready` / `Outside` model with three roles:
     - **`Dispatch` (`Ready`):** full access to `Bridge` shims, `StdHost`, file model, `stageGuard`.
     - **`ModWorker` (identified via `ModThreads.isCurrentModThread(launchEpoch)`):**
       - **Pure Java + JDK in-memory APIs:** runs natively at full speed (no JNI crossing at all).
       - **File model (`Boundary.model` for `File`/`Files`/`Path`, `Boundary.io` for `FileStreams`,
         `JarRoots`):** admitted and serialized under `STATE.lock()`, obeying the formal File-Epoch
         Invariant (§4).
       - **Game/Loader `Bridge` calls (shims, `FabricLoader`, `DetectedVersion`, registries, event
         registration):** **refused at the call** (`Fail::OffThreadBridge`), recorded in the launch's
         off-thread refusal log (NOT in the current dispatch entrypoint's `stageGuard`!), and throwing
         `decaf.rt.Refused` to the worker thread.
       - **Counted JDK/library calls (`Boundary.count`):** serialized under `STATE.lock()`, recorded
         in `State::off_thread_counts` (merged into the launch verdict so the launch can never read
         `ran-clean`, and taints the file epoch per §4 if non-inert!), **without** tripping the
         currently executing dispatch entrypoint's `stageGuard`.
       - **Console writes (`Boundary.writeConsole`):** serialized under `STATE.lock()` into the host
         console sink (so background `System.err` / JUL logging works without `WrongThread`).
     - **`Outside` / stale launch epoch:** refused immediately (`Fail::WrongThread` / `Fail::Inactive`).
4. **How `ThreadPoolExecutor`, `ScheduledThreadPoolExecutor`, `Executors`, and `CompletableFuture`
   register workers (closing the `java.base` gap):**
   - Because `java.util.concurrent.ThreadPoolExecutor` is in `java.base` (not bytecode-rewritten),
     its internal `Worker` thread calls `Thread.start()` inside `java.base`, bypassing mod-side
     `Thread#start` rewrites!
   - **Solution (clean and complete):**
     - `ThreadPoolExecutor` / `ScheduledThreadPoolExecutor` constructors (`INIT` or `MODEL` hook, or
       `setThreadFactory` `GUARD`): wrap the caller's `ThreadFactory` (or `Executors.defaultThreadFactory()`)
       with `ModThreads.wrapFactory(delegate, originContext)`, which configures `setDaemon(true)`
       (recording logical daemon), installs the UEH wrapper, captures the launch's `ModClassLoader`
       as TCCL, and registers the thread in `ModThreads` upon creation!
     - `Executors.new*` factories: return real JDK pools constructed with `ModThreads.wrapFactory(...)`
       (retiring `InlineExecutor` once Stage 3 lands, so `ArrayBackedEvent.UPGRADES`, `cicada`, and
       `prickle` get real supervised pools!).
     - `CompletableFuture.*Async(fn, executor)`: passes directly when `executor` is a real supervised
       pool (or mod `Executor`); for the **no-executor overloads** (`CompletableFuture.runAsync(r)`,
       `supplyAsync(s)` — used by `better-stats`!), redirect from JVM-global `ForkJoinPool.commonPool()`
       to a **per-launch supervised `ForkJoinPool`** (or bounded daemon pool) created with
       `ModThreads.wrapForkJoinWorkerThreadFactory(...)` so workers never leak across launches, carry
       `FabricClassLoader` as TCCL, and are cleanly shut down when the launch ends!
5. **Class-loading and Mixin-selection lock:**
   - Synchronize `MixinWeaver.weave()` / `generate()` / `start()` on a loader-scoped lock (or
     `ReadWriteLock`: `start()` holds the write lock so no mod thread can enter `MixinProcessor`
     while selection is in flight; post-selection `weave()` serializes calls into SpongePowered Mixin).
   - Convert `ModClassLoader`'s `cacheHits`, `transformed`, `transformNanos` to atomics (`AtomicInteger` /
     `AtomicLong`) and make `FabricClassLoader.COUNTED_LOADS` an `AtomicLong` (or per-launch
     accumulator) so `MixinWeaver.countedHere()` never misses a counted class load made by a
     background thread!

### Comparison matrix

| Criterion | Today (`COUNT` + `InlineExecutor`) | (a) Raw real threads | (b) Deterministic inline executors | (c) Supervised real mod threads (recommended) |
|---|---|---|---|---|
| Boots `distanthorizons` Mixin selection | No (epoch tainted) | Spin-loops on `Thread.sleep` | Deadlocks (`while(true)`) | **Yes** (epoch stays clean, sleeps cleanly) |
| Clears `c2me` `Thread#start` ×3 | No (epoch tainted) | Spin-loops on `Object.wait` | Deadlocks (`while(!shutdown)`) | **Yes** (parks cleanly on Semaphore/wait) |
| Honest `Thread` / `Executor` semantics | Partial (`InlineExecutor` fakes async) | Yes, except spin-loops & `commonPool` | No (breaks `isAlive`, `ThreadLocal`, blocking) | **Yes** (real OS threads, logical `isDaemon`) |
| Deterministic `stageGuard` & attribution | Yes | No (off-thread refusal fails innocent mod) | Yes | **Yes** (dispatch vs off-thread attribution split) |
| Bounded `DestroyJavaVM` (no 5 s timeout) | Yes | No (non-daemon hangs `DestroyJavaVM`) | Yes | **Yes** (forced JVM daemon → 0.30 ms teardown) |
| Mixin / `ModClassLoader` thread safety | N/A (single thread) | Races in `MixinWeaver` & `ModClassLoader` | N/A | **Yes** (selection lock + atomic counters) |
| Compatible with Sunrise tick loop | No | Partial | No (blocks tick thread) | **Yes** (workers run across ticks; bridge gated) |

---

## 4. File-epoch interaction

### Formal File-Epoch Invariant

Recall Round 5 of the file-model rules ([`docs/hotspot/sandbox.md`](sandbox.md), "Files", and
[`crates/horizon-native-java/src/io_epoch.rs`](../../crates/horizon-native-java/src/io_epoch.rs)):
every counted call sets the global file epoch (`?unknown-path:/`) unless its member is on
`file_inert_tier` and its operands are at or below that entry's `OperandTier`.

Under Supervised Real Mod Threads, **when may a live background thread leave the file epoch clean?**

> **Invariant.** The existence of one or more live supervised mod threads leaves the file epoch
> **clean** if and only if:
>
> 1. **Total mediation:** Every file API reachable from mod bytecode (`File`, `Files`, `Path`,
>    `FileStreams`, `JarRoots`) and every parent library family (`LibraryPolicy`) is rewritten/gated
>    identically regardless of which thread executes the class.
> 2. **Serialized model access:** Every file-model call (`Boundary.model` for files, `Boundary.io`
>    for streams) acquires `STATE.lock()`, giving every VFS operation a total linear order.
> 3. **Rule E1 (Zero file ops ⇒ clean):** Starting a supervised mod thread (`Thread#start`,
>    `ThreadPoolExecutor#execute`/`submit`, `ScheduledThreadPoolExecutor#schedule*`,
>    `CompletableFuture#*Async`) does **not** touch the VFS and does **not** set the file epoch.
>    Idle or pure-compute threads (`DhLogger`, `c2me` flowsched, `ArrayBackedEvent.UPGRADES`) keep
>    the epoch 100% clean.
> 4. **Rule E2 (Read-only VFS / `JarRoots` ops from a mod thread ⇒ clean):** A read-only VFS call
>    (`io_epoch::read_only_file_member`) or a `JarRoots` zip-archive read from a mod thread mutates
>    no VFS state, so it cannot change any answer the dispatch thread observes. Serialized through
>    `STATE.lock()`, it leaves the epoch clean (unless the read itself counts at tier `Other`, e.g.,
>    a filtered `listFiles(FileFilter)` or unmodeled option, which already taints the epoch).
> 5. **Rule E3 (Any VFS mutation from a non-dispatch thread ⇒ MUST set the file epoch):** If a
>    `ModWorker` thread performs **any** VFS-mutating operation (write, create, mkdir, delete, move,
>    copy, or opening a write stream `FileOutputStream`/`FileWriter`/`Files.newOutputStream`/
>    `newBufferedWriter`), Rust **immediately sets the file epoch** (`io_set_epoch`) under
>    `STATE.lock()`.
>    - *Why:* Even though `STATE.lock()` prevents Rust data races, whether a later dispatch-thread
>      read observes the pre-write or post-write bytes is a real scheduling race! Under Decaf's
>      honesty rule, an answer that depends on thread-scheduling luck must not be served as exact;
>      setting the epoch forces subsequent VFS calls to count cleanly rather than return a racy
>      snapshot.
>    - *Future relaxation (not needed for v1):* If a mod ever writes a config on a worker thread and
>      synchronously `join()`s / `Future.get()`s before reading it, we could track happens-before
>      edges; in v1, **no** mod in `settled-198` does this during Mixin selection, so tainting on
>      any off-thread VFS write is strictly sound and zero-complexity.
> 6. **Rule E4 (Any non-inert counted call on a mod thread ⇒ MUST set the file epoch):** If a
>    `ModWorker` hits a counted call not on `file_inert_tier` (e.g., `prickle` calling
>    `URL#openConnection()`, `better-stats` calling `DatagramSocket`, or an unmodeled library call
>    that could touch disk), `Boundary.count` calls `note_counted_call` under `STATE.lock()` and
>    sets the file epoch immediately, exactly as on the dispatch thread.
> 7. **Rule E5 (`files_snapshot` / `restore_files` fencing):** `loader/fabric.rs:1144-1156` runs
>    `files_snapshot` / `restore_files` in the Rust interpreter *before* the JVM starts
>    `ModClassLoader`, so no HotSpot mod thread can exist during that window. If a future round
>    ever snapshots VFS state inside the JVM, any live mod thread that performed a VFS write would
>    already have tripped Rule E3.

### Empirical verification of the `all-198` Mixin-selection epoch chain (Spike 2)

On `2c8a424b8`, we instrumented `io_epoch::trace_epoch` (temporary sandbox-only probe, not
committed) to separate the pre-JVM interpreter shadow run from the JVM Mixin-selection phase
(after `host.restore_files(files_before_plugins)`). Running `all-198`, `base192` (the 192 kept
mods), and `base192` plus each of the 6 dropped mods individually yielded:

| Launch | Booted? | First JVM-phase epoch tainter (after `restore_files`) | Failure during Mixin selection |
|---|---|---|---|
| `base192` (192 kept mods) | **Yes** | `java/util/Properties#store(OutputStream, String)` (post-Mixin, during entrypoints) | None — Mixin selection completes with clean epoch |
| `base192 + distanthorizons` | No | **`java/util/concurrent/ThreadPoolExecutor#execute(Runnable)`** (`DhLogger.<clinit>`) | Kiwi `File#listFiles(FileFilter)` refused |
| `base192 + c2me-fabric` | No | **`io/netty/util/internal/PlatformDependent#isWindows()Z`** (precedes `Thread#start()` ×3!) | Kiwi `File#listFiles(FileFilter)` refused |
| `base192 + vmp-fabric` | No | `java/util/Properties#store(OutputStream, String)` | `Files#newOutputStream` refused (and `LogManager#getContext(false)`) |
| `base192 + servercore` | No | (no prior taint needed; direct refusal) | `FileChannel#open` refused |
| `base192 + do-a-barrel-roll` | No | `org/spongepowered/asm/service/IMixinService#getLogger(String)` | `Files#newInputStream` → `InputStream#read([B)I` refused |
| `base192 + zfastnoise` | No | `java/util/Properties#store(OutputStream, String)` | `Files#newInputStream` → `InputStream#read([BII)I` refused |
| `all-198` | No | `io/netty/util/internal/PlatformDependent#isWindows()Z` (from `c2me-fabric`, before `distanthorizons`) | Kiwi `File#listFiles(FileFilter)` refused |

**Honest takeaway from Spike 2:**
- Fixing threads **immediately unblocks `base192 + distanthorizons` through Mixin selection**
  (192 → 193 booted mods), because `ThreadPoolExecutor#execute` is the *only* pre-Kiwi epoch
  tainter `distanthorizons` introduces! (DH's `server` entrypoint then runs until it hits
  `dhcomgithubluben/zstd/Zstd#native member`, which is an entrypoint failure, not a Mixin boot
  refusal.)
- Fixing threads is **necessary but not sufficient alone** for `c2me-fabric`: `c2me-fabric`'s Mixin
  plugins also call `io/netty/util/internal/PlatformDependent#{isWindows, isJ9Jvm, newMpscQueue}`,
  `Runtime#maxMemory` (addressed on the separate `calls-r3` branch `f79b38757`, not yet merged into
  `2c8a424b8`), and `System#setProperty` (in `c2me-fabric-opts-natives-math`, which refuses on use).
  Once the calls lane clears those, `Thread#start()` ×3 would immediately be the next epoch tainter
  unless thread execution is in place.

---

## 5. Measured counts in `settled-198` and `realpack-200`

All measurements below were run fresh on `origin/hotspot` (`2c8a424b8`) in an agentbox `standard-4`
sandbox under `unshare -rn`, `DECAF_JVM_PROFILE=lowmem`, pinned shims `70d9b323f`, and the 200
Modrinth Fabric 26.3 jars (`realpack.manifest.json`, of which 198 are in `settle.json`).

### 5.1 Dynamic runtime thread/concurrency counts (213 per-mod delta launches + pack launches)

Every unique `(mod + dependency closure)` and `(closure alone)` across all 200 realpack mods was
launched (213 launches total) and diffed against its closure, alongside single launches of `all-198`
and `base192`:

| Counted member | `realpack-200` per-mod delta | `settled-198` per-mod delta | `all-198` (up to refusal) | `base192` (booted) | Triggering mod(s) & phase | Cleared by this design? |
|---|---:|---:|---:|---:|---|---|
| `java/lang/Thread#start()V` | 3 | 3 | 3 | 0 | `c2me-fabric` (Mixin selection) | **Yes** (Stage 3) |
| `java/util/concurrent/ThreadPoolExecutor#execute(Ljava/lang/Runnable;)V` | 2 | 2 | 2 | 0 | `distanthorizons` (Mixin selection) | **Yes** (Stage 3) |
| `java/util/concurrent/CompletableFuture#runAsync(Ljava/lang/Runnable;Ljava/util/concurrent/Executor;)Ljava/util/concurrent/CompletableFuture;` | 2 | 2 | 0 | 2 | `cicada` (1), `prickle` (1) (entrypoints; **both currently refuse on placeholder**) | **Yes** (Stage 3) — see downstream note below |
| `java/util/concurrent/CompletableFuture#supplyAsync(Ljava/util/function/Supplier;)Ljava/util/concurrent/CompletableFuture;` | 1 | 1 | 0 | 1 | `better-stats` (1) (entrypoint; **currently refuses on placeholder**) | **Yes** (Stage 3 via per-launch default async pool) — see downstream note below |
| *(Related game-model key, not JDK threads)* `net/minecraft/util/Util#backgroundExecutor()Lnet/minecraft/TracingExecutor;` | 1 | 1 | 0 | 1 | `base192` entrypoint | Owned by game-models lane (can back onto supervised pool once modelled) |

**Total dynamic JDK thread/async counts today:** **8 calls across 4 members in 5 mods** (all 5 are
in `settled-198`; the 2 non-settled mods `krypton` and `justenoughbreeding` add 0 thread counts),
plus **3 bridge refusals** (`cicada`, `prickle`, `better-stats`) caused by `CompletableFuture`
having no concrete placeholder.

**Honest downstream disclosure for the 3 entrypoint mods:** Clearing `CompletableFuture#*Async`
removes the `CompletableFuture` count and placeholder refusal, which lets the submitted lambdas
actually run on supervised worker threads — where they immediately expose their *real* work:
- `cicada`: calls `FabricLoader.getEntrypoints("cicada", ...)` from the worker thread → hits the
  off-thread `Bridge` gate (refused on the worker thread, not falsely failing another mod's
  `stageGuard`).
- `prickle`: calls `DetectedVersion.tryDetectVersion()` (off-thread `Bridge` refusal) and
  `URL#openConnection()` (counted network call, caught by `PrickleMCFabric#checkForUpdates`'s
  `catch (Exception)`).
- `better-stats`: calls `DatagramSocket#<init>` / `InetAddress.getByName("1.1.1.1")` /
  `NetworkInterface.getHardwareAddress()` (counted network/hardware calls; `NIC_MAC_HASH` /
  `MACHINE_GUID_HASH` complete exceptionally or with counted placeholders).

### 5.2 Latent static thread/concurrency surface across `realpack-200` and `settled-198`

The dynamic numbers above look small only because (a) 123 of 222 entrypoints in `base192` still
stop early on game-model/codec counts before reaching later init code, (b) `Executors.new*` is
currently hidden behind `InlineExecutor`, and (c) no in-game ticks have run yet. A static bytecode
scan across all 200 jars (including nested `META-INF/jars/*.jar`) shows the full latent surface
that will execute as Sunrise boots and ticks the pack:

| JDK concurrency symbol referenced in bytecode | `realpack-200` mods | `settled-198` mods |
|---|---:|---:|
| `java/lang/Thread#start` | 64 / 200 | 64 / 198 |
| `java/lang/ThreadLocal` | 61 / 200 | 61 / 198 |
| `java/util/concurrent/CompletableFuture#*Async` | 58 / 200 | 58 / 198 |
| `java/lang/Thread#interrupt` | 43 / 200 | 43 / 198 |
| `java/lang/Thread#join` | 39 / 200 | 39 / 198 |
| `java/util/concurrent/Executors` | 39 / 200 | 39 / 198 |
| `java/lang/Thread#sleep` | 33 / 200 | 33 / 198 |
| `java/util/concurrent/ThreadPoolExecutor` | 14 / 200 | 14 / 198 |
| `java/lang/Thread#setContextClassLoader` | 10 / 200 | 10 / 198 |
| `java/util/concurrent/ForkJoinPool` | 9 / 200 | 9 / 198 |
| `java/lang/Thread#setUncaughtExceptionHandler` | 7 / 200 | 7 / 198 |
| `java/util/concurrent/ScheduledThreadPoolExecutor` | 7 / 200 | 7 / 198 |
| `java/lang/Runtime#addShutdownHook` | 6 / 200 | 5 / 198 |
| `java/util/Timer` | 5 / 200 | 5 / 198 |
| `java/lang/ref/Cleaner` | 4 / 200 | 4 / 198 |
| `java/lang/InheritableThreadLocal` | 1 / 200 | 1 / 198 |
| `java/lang/Thread#setDefaultUncaughtExceptionHandler` | 1 / 200 | 1 / 198 |

---

## 6. Risks and mitigations

### 6.1 Races in the file model
- **Risk:** Concurrent `Boundary.model` / `Boundary.io` calls from a `ModWorker` and the `Dispatch`
  thread could corrupt `StdHost` or `HostSession` tables, or produce schedule-dependent file answers.
  Separately, `Models.SYSTEM` (`WeakHashMap`), `FileStreams.COLLECTED` (`ReferenceQueue`), and
  `JarRoots` zip file systems can be reached concurrently.
- **Mitigation:**
  - All `Boundary.model` and `Boundary.io` natives already serialize on `STATE.lock()` (`Locked<State>`
    in `bridge/mod.rs`); admitting `ModWorker` to `sandbox.rs`'s file natives (not `Bridge` shims)
    keeps `StdHost` and `HostSession` strictly single-writer in Rust.
  - Rule E3 (§4) sets the file epoch immediately on any VFS write/create/delete/move/write-open from
    a `ModWorker`, eliminating schedule-dependent exact answers.
  - Audit `Models.SYSTEM` (already `synchronized (SYSTEM)` + `synchronized (system)`), `FileStreams`
    (`LIVE` is `ConcurrentHashMap.newKeySet()`, `COLLECTED.poll()` is thread-safe, `io` holds
    `STATE.lock()`), and `JarRoots` (confirm `ZipFileSystem` read calls are thread-safe — JDK's
    `ZipFileSystem` synchronizes channel reads internally, and `JarRoots.reset()` runs only between
    launches after worker teardown).

### 6.2 Listeners and game hooks called from mod threads
- **Risk:** A mod background thread may invoke a Fabric event invoker, call a Minecraft shim method
  (`MinecraftServer`, `ServerLevel`, `Registry`, `FabricLoader`), or fire a listener that re-enters
  `Bridge`. Even in real Minecraft, calling world/registry mutators off the server thread is a race,
  and in Decaf `HostSession`, `Bridge.handles`, and Sunrise's Rust world state are strictly pinned
  to the dispatch thread.
- **Mitigation:**
  - `Bridge` natives (`call`, `invoke0..3`, `object0..3`, `getStatic`, `getField`, `linkHandle`,
    `linkReceiver`, `alias`, `declaredRoute`) continue to require `ThreadContext::Dispatch` and
    refuse `ModWorker` calls with `Fail::OffThreadBridge`.
  - Crucially, `Fail::OffThreadBridge` records into `State::off_thread_refusals` (tagged with
    worker thread name and spawning phase), **not** into `State::raised` for the dispatch thread's
    `stageGuard`, so an off-thread refusal never falsely fails an unrelated entrypoint running on
    the dispatch thread while still guaranteeing the launch verdict cannot be `ran-clean`.
  - For Sunrise's future in-game tick loop: the standard Minecraft pattern (`server.execute(Runnable)`
    / `BlockableEventLoop#execute`) can later be modelled as a lock-free MPSC queue drained on the
    dispatch thread at the start of each tick — keeping all game-state mutation single-threaded
    just as vanilla Minecraft does.

### 6.3 `Thread#interrupt`, `join`, `sleep`, and `Object#wait`/`notify`
- **Risk A (Spin-loop CPU burn):** As `DhLogger.runTickerLoop()` (`Thread.sleep(1000L)`) and
  `c2me`'s `SingleThreadExecutor` (`sync.wait()`) prove, keeping `sleep`/`wait` counted while
  allowing `Thread#start` turns parked workers into tight 100%-CPU loops spamming `Boundary.count`.
  - *Mitigation:* Make `Thread#sleep`, `Thread#onSpinWait`, `Thread#yield`, `Object#wait`/`notify`/
    `notifyAll`, `TimeUnit#sleep`/`timedWait`/`timedJoin`, and `CountDownLatch#await` exact in the
    same stage as (or before) `Thread#start`.
- **Risk B (`Thread#interrupt` escape):** An unguarded `Thread#interrupt()` lets a mod interrupt
  Decaf's `decaf-handle-reaper` thread (see `Bridge.java:358`) or JVM/dispatch threads.
  - *Mitigation:* `GUARD` `Thread#interrupt()`: allow only when the target is `Thread.currentThread()`
    or a thread registered in `ModThreads` for the current launch epoch; refuse otherwise.
- **Risk C (`Thread#join` deadlock):** If the dispatch thread calls `worker.join()` while `worker`
  is deadlocked waiting on the dispatch thread (e.g., `<clinit>` lock cycle) or never exits, the
  launch hangs until `START_BUDGET` expires.
  - *Mitigation:* Real Java deadlocks identically in `<clinit>` cycles; `START_BUDGET` (in
    `engine_hotspot.rs`) and harness timeouts remain the outer safety net. If `worker` dies from
    an off-thread `Refused`, `join()` unblocks immediately because the worker thread terminates.
- **Risk D (`Semaphore.acquireUninterruptibly`):** Spike 1 proved `interrupt()` does **not** wake
  `c2me`'s `WorkerThread` or `UrgentWorkerThread`.
  - *Mitigation:* Never rely on `interrupt()` alone for VM shutdown; force JVM daemonization before
    `start()` (next subsection).

### 6.4 Daemon versus non-daemon at shutdown (and multi-session JVMs)
- **Risk A (`DestroyJavaVM` hang):** Spike 1 (`destroy_vm_spike.c`) proved that a single live
  non-daemon thread parked in `Semaphore.acquireUninterruptibly()` causes `DestroyJavaVM()` to hang
  past its deadline, whereas daemonizing it lets `DestroyJavaVM()` complete in **0.30 ms**.
  - *Mitigation:* Force `t.setDaemon(true)` inside `ModThreads.start(t)` (and inside
    `ModThreads.wrapFactory`) while `t.getState() == Thread.State.NEW`. Preserve honest
    `Thread#isDaemon()` by recording the mod's logical daemon value in a synchronized
    `WeakHashMap<Thread, Boolean>` and routing `Thread#isDaemon` through `Models`. (Note:
    `Thread#setDaemon(boolean)` updates the logical map while `State == NEW` and throws the JDK's
    `IllegalThreadStateException` after `start()`, matching JDK 25.)
- **Risk B (Multi-session JVM leakage):** Unit tests and embedder restarts can run Launch N+1 in
  the same JVM after Launch N closes. Daemon threads from Launch N survive across sessions!
  - *Mitigation:* Stamp every `ModThreads` entry with a monotonic `launchEpoch`. On session close
    (`bridge::close_with_host` / `Installation::drop`), `ModThreads.teardown(launchEpoch)` marks
    the epoch dead, interrupts every live thread of that epoch, shuts down the launch's
    `ForkJoinPool` and any tracked `ExecutorService`s (`shutdownNow()`), and waits a brief grace
    period (e.g. 50 ms) for cooperative exit. Any uninterruptible straggler from an old epoch is
    permanently rejected by `check_thread` (`Fail::Inactive`) on its stale epoch and cannot reach
    Launch N+1's `Bridge`, `StdHost`, or `ModClassLoader`.

### 6.5 `ThreadLocal` (mod `ThreadLocal`s and Decaf's internal `ThreadLocal`s)
- **Mod `ThreadLocal` / `InheritableThreadLocal` (61 / 198 and 1 / 198 mods):** Already `PASS` and
  work natively on real threads. Because each mod thread is a real OS thread, `ThreadLocal` values
  are genuinely isolated per thread (fixing a subtle dishonesty of `InlineExecutor`, where pooled
  tasks saw the dispatch thread's `ThreadLocal`s!).
- **Decaf's own internal `ThreadLocal`s — audit required before Stage 3:**

| Internal `ThreadLocal` | Location | Risk under real mod threads | Required fix (Stage 0) |
|---|---|---|---|
| `FabricClassLoader.COUNTED_LOADS` | `FabricClassLoader.java:140` | `MixinWeaver.countedHere()` reads only the dispatch thread's counter; misses counted loads on mod threads. | Replace with a per-loader `AtomicLong` (or `LongAdder`). |
| `Boundary.CONSOLES` | `Boundary.java:228` | Allocates a `PrintStream[]` per mod thread calling `writeConsole`, which currently hits `WrongThread`. | Admit `ModWorker` in `sandbox::write_console` (serialized on `STATE.lock()`), or use a single shared thread-safe `PrintStream` pair (removing the `ThreadLocal` altogether!). |
| `Bridge.LOOKUP` | `Bridge.java:155` | Cleaned only on the dispatch thread in `Bridge.shutdown()`; mod threads never cross `Bridge` successfully, so `entry()` should check `ModWorker` *before* populating `LOOKUP`. | No `LOOKUP.get()` before admission check; `WeakReference` entries avoid pinning objects. |
| `InlineExecutor.CONSTRUCTED` | `InlineExecutor.java:21` | `ThreadLocal<WeakHashMap>` loses pool identity across threads. | Retired in Stage 3 when `ThreadPoolExecutor` runs real pools. |
| `ClassInputs.recording`, `Rewrite.SUPERCLASS`, `Scale.FRAMES` | `ClassInputs.java:55`, `Rewrite.java:152`, `Scale.java:61` | Safe per-thread, provided shared loader/weaver fields are synchronized and `SUPERCLASS` is cleared in `finally`! | Clear `Rewrite.SUPERCLASS` in `finally` (avoid pinning strings on worker threads); make `ModClassLoader.cacheHits`/`transformed`/`transformNanos` atomic. |
| Rust `THREAD_CONTEXT`, `ALREADY_COUNTED` | `bridge/mod.rs:410-413` | `ALREADY_COUNTED` is per-thread (safe); `THREAD_CONTEXT` must distinguish `Dispatch` vs `ModWorker` vs `Outside`. | Add `ModWorker(u64 /* launch_epoch */)` check or JNI-free atomic thread-ID/epoch lookup in `bridge/mod.rs`. |

### 6.6 Context Class Loader (`TCCL`)
- **Risk:** Spike 1 verified that JDK 25 copies the parent thread's TCCL inside `Thread.<init>`,
  **not** at `Thread.start()`. Three failure modes arise:
  1. Threads created inside `ForkJoinPool.commonPool()` (or a parent library's static initializer)
     inherit the parent `AppClassLoader` instead of `FabricClassLoader`, breaking `ServiceLoader`
     and `Thread.currentThread().getContextClassLoader().loadClass(...)` (used directly by
     `AbstractDhMixinPlugin.isClassPresent`!).
  2. `Thread#setContextClassLoader` (10 / 198 mods) is currently `COUNT`. If a mod sets TCCL to
     `null` or its own `ModClassLoader`, counting it taints the file epoch needlessly.
  3. A stale daemon thread from Launch N retains Launch N's `FabricClassLoader` as its TCCL,
     pinning the old loader's metaspace until the thread dies.
- **Mitigation:**
  - All `ModThreads.wrapFactory` / per-launch `ForkJoinPool` workers explicitly set
    `t.setContextClassLoader(launchModLoader)` before starting.
  - Model `Thread#setContextClassLoader(ClassLoader cl)`: allow when `target` is a current-launch
    mod thread (or dispatch thread) and `cl` is `null`, the current `ModClassLoader`, or a
    mod-defined `ClassLoader` subclass whose parent is `ModClassLoader` (refuse setting Decaf's
    internal/parent loader if it would expose non-mod services, though `ServiceLoader` is already
    `MODEL`ed).
  - On `ModThreads.teardown`, clear `t.setContextClassLoader(null)` for any thread that exits (and
    avoid retaining strong references to `ModClassLoader` in `ModThreads` after teardown).

### 6.7 `UncaughtExceptionHandler`
- **Risk:**
  - If a mod thread throws an uncaught `Throwable` without a handler, HotSpot's default
    `ThreadGroup.uncaughtException` prints the stack trace directly to **real `System.err`**
    (violating Decaf's console containment).
  - If a mod thread hits `decaf.rt.Refused` and has no handler (or a mod handler swallows it!),
    the refusal must still be recorded in the launch verdict so a background refusal can never
    disappear silently.
  - `Thread#setDefaultUncaughtExceptionHandler` (1 / 198 mods) mutates a **JVM-global** static
    field, leaking across launches and interfering with Decaf's own threads.
- **Mitigation:**
  - `ModThreads.start(t)` installs a wrapper UEH on every mod thread:
    1. If `e` is `decaf.rt.Refused` (or has a `Refused` cause), ensure it is logged in
       `State::off_thread_refusals` before anything else runs.
    2. Delegate to the thread's mod-installed UEH (if any), else the launch-scoped default UEH
       (from our modelled `Thread#setDefaultUncaughtExceptionHandler`), else print `"Exception in thread ..."`
       to Decaf's contained `Boundary.console(true)` — never real `System.err`.
  - Route `Thread#setUncaughtExceptionHandler` / `getUncaughtExceptionHandler` (7 / 198 mods)
    through `ModThreads` so a mod installing a handler after `start()` stays wrapped by Decaf's
    outer UEH and `getUncaughtExceptionHandler()` returns the exact handler the mod set.

### 6.8 `MixinWeaver` and `ModClassLoader` concurrency
- **Risk:** Today `ModClassLoader` calls `registerAsParallelCapable()`, so two threads can enter
  `findClass()` simultaneously. Inside `findClass()`:
  - `MixinWeaver.weave()` calls `Service.transformer.transformClassBytes(...)` on SpongePowered
    Mixin's `MixinProcessor`, which mutates non-thread-safe lists (`configs`, `pendingConfigs`,
    `MixinWeaver.counts` `ArrayList`, `candidates` `LinkedHashSet`, `woven`/`generated`/`failed`).
  - Worse, if a thread spawned during `MixinWeaver.start()` (e.g., `c2me`'s `WorkerThread`
    initializing `ThreadPriorityPresets` or `DhLogger`'s ticker loading a lambda class) calls
    `FabricClassLoader.loadClass()` *while* `MixinWeaver.start()` is mid-selection, it re-enters
    `MixinProcessor` concurrently with `select()`!
- **Mitigation (Stage 0 prerequisite):**
  - Guard all `MixinWeaver` entry points (`start()`, `weave()`, `generate()`, `counts()`,
    `summary()`) with a single `ReentrantLock` (or monitor on `MixinWeaver`).
    - **Deadlock check:** Could the dispatch thread hold `MixinWeaver`'s lock in `start()` while
      waiting (`join()`) on a worker thread that tries to load a class through `MixinWeaver`?
      Neither `DhLogger` nor `c2me` joins its workers during `MixinWeaver.start()`, and during
      `selecting == true` no class is woven anyway (`MixinWeaver.weave()` can return `bytes`
      unchanged for non-target plugin classes without re-entering `MixinProcessor`, or serialize only
      the `Service.transformer` call!). Specifically: acquire `MixinWeaver`'s lock around
      `Service.transformer.transformClassBytes` and state updates; if a worker thread loads a class
      while `selecting == true`, wait for selection to finish *unless* `start()` is blocked (never
      the case for daemon workers) — and if a deadlock ever occurs, `START_BUDGET` bounds it.
  - Make `ModClassLoader.cacheHits`, `transformed`, `transformNanos` atomic and audit `RewriteCache`
    for concurrent `lookup`/`store` (synchronize per-jar cache file mutations).

### 6.9 Other concurrency APIs (`Timer`, `Cleaner`, `ForkJoinPool`, `Runtime#addShutdownHook`, virtual threads)
- **`ForkJoinPool` (9 / 198 mods):** Keep `ForkJoinPool.commonPool()` redirected to a per-launch
  supervised `ForkJoinPool` (bounded parallelism, daemon `ForkJoinWorkerThreadFactory` setting
  TCCL + UEH + `ModThreads` registration); allow mod-constructed `new ForkJoinPool(...)` with the
  same factory wrapping.
- **`java.util.Timer` (5 / 198 mods):** Currently `REFUSE` because `new Timer()` immediately starts
  a real thread inside `java.base`. Can be safely modelled in Stage 4 as a thin stand-in backed by a
  supervised `ScheduledThreadPoolExecutor(1, ModThreads.wrapFactory(...))` (matching `Timer`'s
  single-thread sequential execution, `isDaemon` flag, and `cancel()`/`purge()` semantics), or
  kept `REFUSE` until a mod in the pack actually hits it at runtime (0 hits in `settled-198` today).
- **`java.lang.ref.Cleaner` (4 / 198 mods):** Currently `COUNT`/`REFUSE`. In Stage 4,
  `Cleaner.create()` can delegate to `Cleaner.create(ModThreads.wrapFactory(...))` so its single
  daemon cleaner thread is supervised and torn down at session end (0 dynamic hits today).
- **`Runtime#addShutdownHook` (5 / 198 settled mods):** Keep as a launch-scoped hook list (or
  counted no-op as today) — **never** register mod hooks on the host JVM's `Runtime.addShutdownHook`,
  because Decaf owns VM shutdown (and `-Xrs` is active in Sunrise).
- **Virtual threads (`Thread.ofVirtual()`, `Thread.startVirtualThread`, `Thread$Builder`):** JDK 25
  virtual threads are always daemon (`isDaemon() == true`) and run on a carrier pool; they still
  need `ModThreads` registration, UEH wrapping, TCCL inheritance, and per-launch thread-cap
  accounting. Defer to Stage 4 (0 dynamic hits in `settled-198` today).

---

## 7. Staged implementation plan

Each stage is independently reviewable, keeps answers byte-identical on already-passing tests, and
ships with explicit **tests** and **revert proofs** (demonstrating that reverting the stage causes
its target test to fail, proving the check is not vacuous).

### Stage 0 — Loader, Mixin, and Attribution Concurrency Hardening (no policy change yet)

**Scope:**
- Synchronize `MixinWeaver` (`start`, `weave`, `generate`, `counts`, `summary`); replace
  `FabricClassLoader.COUNTED_LOADS` `ThreadLocal` with a per-loader `AtomicLong`.
- Make `ModClassLoader.cacheHits`, `transformed`, `transformNanos` atomic; clear
  `Rewrite.SUPERCLASS` in `finally`; verify `RewriteCache` thread-safety on concurrent `lookup`/`store`.
- Replace `Boundary.CONSOLES` `ThreadLocal` with a shared thread-safe `PrintStream` pair (or keep
  console writes thread-safe) and prepare `bridge::State` to separate `raised`/`refusals` (dispatch
  thread, observed by `stageGuard`) from `off_thread_refusals` and `off_thread_counts` (merged into
  the launch verdict at `close_with_host` / report time).

**Tests:**
- Multi-threaded `ModClassLoader` stress test (8 threads concurrently loading/rewriting overlapping
  classes from a shared jar with warm & cold `RewriteCache`, asserting byte-identical classes and
  exact `cacheHits + transformed` totals).
- Concurrent `MixinWeaver` load test confirming no `ConcurrentModificationException` and exact
  `countedLoads` across threads.
- Unit test proving an off-thread refusal increments `off_thread_refusals` and prevents `ran-clean`
  without failing an unrelated dispatch-thread `Boundary.stageGuard`.

**Revert proof:**
- Reverting the `COUNTED_LOADS` atomic fix fails the cross-thread counted-load test; reverting the
  `stageGuard` attribution split causes the unrelated dispatch entrypoint to fail on the off-thread
  refusal.

---

### Stage 1 — `ModThreads` Supervision Registry, Daemonization, UEH, and Exact Blocking Primitives

**Scope:**
- Add `decaf.rt.sandbox.ModThreads`: per-launch epoch, thread registry (`LIVE` weak set),
  configurable thread cap (`DECAF_MAX_MOD_THREADS`, default 64), logical-daemon map
  (`isDaemon`/`setDaemon` `MODEL` while enforcing JVM `setDaemon(true)` before `start()`),
  wrapper `UncaughtExceptionHandler` (capturing `Refused` + contained stderr), per-launch default
  UEH (`setDefaultUncaughtExceptionHandler` `MODEL`), and `teardown(launchEpoch)` invoked from
  `bridge::Installation::drop` / `close_with_host`.
- Move blocking/waiting primitives from `COUNT` to `PASS`/`GUARD`:
  - `PASS`: `Thread#sleep`, `Thread#onSpinWait`, `Thread#yield`, `Thread#join`,
    `Object#wait`/`notify`/`notifyAll`, `TimeUnit#sleep`/`timedWait`/`timedJoin`,
    `CountDownLatch#await`.
  - `GUARD`: `Thread#interrupt` (allowed only on `Thread.currentThread()` or a current-epoch
    `ModThreads` thread; refused on `decaf-handle-reaper` or JVM/dispatch threads).

**Tests:**
- Logical-daemon parity test: mod creates non-daemon thread, checks `isDaemon() == false`, starts it,
  calls `setDaemon(false)` after start (receives `IllegalThreadStateException`), thread blocks in
  `Semaphore.acquireUninterruptibly()`, and `Vm::destroy_bounded(1s)` still finishes cleanly.
- UEH containment test: uncaught `RuntimeException` on a mod thread writes to Decaf's contained
  stderr (zero bytes on real process stderr); uncaught `Refused` records in `off_thread_refusals`.
- `Thread#interrupt` negative test: mod attempting to interrupt `decaf-handle-reaper` (or dispatch
  thread) is refused.
- Spin-loop guard test: a `DhLogger`-shaped `while(true) { Thread.sleep(1000); }` thread stays
  parked with 0 `Boundary.count` calls and ~0% CPU.

**Revert proof:**
- Reverting forced JVM daemonization makes the `Semaphore.acquireUninterruptibly()` `Vm::destroy_bounded`
  test fail with `VmError::ShutdownTimeout` (matching Spike 1).
- Reverting `Thread#sleep` / `Object#wait` exactness makes the `DhLogger` / `SingleThreadExecutor`
  fixture hit `Thread#sleep` / `Object#wait` counts immediately.

---

### Stage 2 — Cross-Thread File-Model Serialization & Formal File-Epoch Invariant

**Scope:**
- Extend `bridge/mod.rs` admission so `sandbox.rs`'s `model` (file owners only), `io`, `count`,
  and `write_console` recognize `ThreadContext::ModWorker(current_launch_epoch)` (serializing on
  `STATE.lock()`), while keeping **all** `Bridge` shim/loader natives strictly `Dispatch`-only
  (`Fail::OffThreadBridge`).
- Enforce Rules E1–E5 (§4) in `sandbox.rs`:
  - Read-only VFS calls (`read_only_file_member`) and `JarRoots` reads from `ModWorker` leave the
    file epoch clean.
  - Any VFS-mutating call (write, create, mkdir, delete, move, copy, write-open) from `ModWorker`
    calls `s.model_context().io_set_epoch(...)` under `STATE.lock()` (Rule E3).
  - Any non-inert counted call from `ModWorker` sets the epoch (Rule E4) and records into
    `off_thread_counts` (launch verdict cannot be `ran-clean`).
  - Stale-epoch workers (after `close_with_host` / `Installation::drop`) fail closed with
    `Fail::Inactive`.

**Tests:**
- **Clean-epoch fixture (Rules E1 & E2):** a mod spawns a background thread that sleeps and reads a
  known VFS config file; the main thread then calls `File#listFiles(FileFilter)` on a missing
  directory and gets exact `null` (zero counts, clean epoch).
- **Off-thread write taint fixture (Rule E3):** a mod spawns a background thread that writes
  `config/a.txt`; assert the file epoch is set and a subsequent main-thread `Files.exists` is
  counted (never serving a racy exact answer).
- **Off-thread `Bridge` refusal fixture (`cicada`/`prickle` shape):** a mod spawns a background
  thread that calls `FabricLoader.getInstance().isModLoaded(...)` (or `DetectedVersion`); assert
  `Refused` is thrown on the worker, recorded in `off_thread_refusals`, launch verdict is not
  `ran-clean`, and an unrelated second entrypoint running concurrently on the dispatch thread does
  **not** fail `stageGuard`.
- **Post-close fencing fixture:** a worker sleeping past `close_with_host` wakes up and calls
  `Files.exists` → receives `Fail::Inactive`, zero mutation to the closed host or Launch 2's host.

**Revert proof:**
- Reverting Rule E3 causes the off-thread write fixture's subsequent main-thread read to answer
  without counting (failing the epoch assertion).
- Reverting `Bridge` `Dispatch`-only gating allows the off-thread `FabricLoader` call to cross
  unchecked (failing the refusal assertion).

---

### Stage 3 — Exact `Thread#start`, `ThreadPoolExecutor`, `ScheduledThreadPoolExecutor`, `Executors`, and `CompletableFuture#*Async`

**Scope:**
- Route `Thread#start` to `ModThreads.start(thread)` (`MODEL`).
- Wrap `ThreadFactory` in `ThreadPoolExecutor` / `ScheduledThreadPoolExecutor` constructors and
  `setThreadFactory` (`INIT`/`GUARD`) via `ModThreads.wrapFactory(...)`, and make their execution
  methods (`execute`, `submit`, `schedule*`, `shutdown`, `shutdownNow`, `awaitTermination`,
  `getQueue`, etc.) exact `PASS`/`GUARD` on supervised pools!
- Replace `InlineExecutor` in `Executors.new*` (`Models.java:136`) with real JDK pools backed by
  `ModThreads.wrapFactory(...)` (and track created pools in `ModThreads` for `shutdownNow()` at
  session teardown).
- Make `CompletableFuture#*Async` / `orTimeout` / `completeOnTimeout` / `delayedExecutor` exact:
  - Overloads with an explicit `Executor`: pass directly (runs on the supervised pool / mod executor).
  - Overloads using `ForkJoinPool.commonPool()` (e.g., `CompletableFuture.supplyAsync(Supplier)`):
    route to `ModThreads.launchCommonPool()` (per-launch supervised `ForkJoinPool` with
    `FabricClassLoader` TCCL, daemon workers, and teardown on session close).
- Make `Thread#setContextClassLoader` `MODEL` (allowing `null`, current `ModClassLoader`, or
  mod-defined child loaders; refusing foreign/parent escapes).

**Tests:**
- **`distanthorizons` regression fixture:** `DhLogger`-shaped `ThreadPoolExecutor` + daemon ticker
  loop (`Thread.sleep(1000)`) started during Mixin plugin `onLoad()`, followed by a Kiwi-shaped
  `File#listFiles(FileFilter)` in a second Mixin plugin → Mixin selection succeeds, 0 counts, clean
  epoch, `DestroyJavaVM` finishes in < 50 ms.
- **`c2me` flowsched regression fixture:** `WorkerThread` + `UrgentWorkerThread` (blocking in
  `Semaphore.acquireUninterruptibly()`, calling `Thread.onSpinWait()`) + `SingleThreadExecutor`
  (blocking in `Object.wait()`) started during Mixin selection → 0 `Thread#start` counts, clean
  epoch, `DestroyJavaVM` finishes in < 50 ms.
- **`CompletableFuture` fixtures:** both explicit-executor `runAsync` (with `ThreadLocal` isolation
  check proving it ran off-thread, not inline!) and no-executor `supplyAsync` (asserting it ran on
  `ModThreads.launchCommonPool()`, NOT `ForkJoinPool.commonPool()`, and saw `FabricClassLoader` as
  TCCL).
- **Thread-cap negative test:** mod spawning 65 threads refuses cleanly at thread 65.
- **Full realpack gate:** verify `base192 + distanthorizons` now boots cleanly (193 kept mods!),
  verify `c2me-fabric`'s 3 `Thread#start` counts drop to 0, and verify `base192`'s
  `CompletableFuture` counts/refusals clear (documenting the newly exposed downstream calls in
  `cicada`, `prickle`, `better-stats`).

**Revert proof:**
- Reverting `ThreadPoolExecutor#execute` exactness re-taints the file epoch in the `distanthorizons`
  + Kiwi fixture and breaks `base192 + distanthorizons`.
- Reverting `ModThreads.launchCommonPool()` causes the `supplyAsync` fixture to observe
  `ForkJoinPool.commonPool()`'s `AppClassLoader` TCCL and fail the pool-isolation assertion.

---

### Stage 4 — Remaining Concurrency Surface & Sunrise In-Game Integration (deferred until needed)

**Scope:**
- Supervised stand-in for `java.util.Timer` (backed by a 1-thread supervised
  `ScheduledThreadPoolExecutor`), `java.lang.ref.Cleaner` (backed by `ModThreads.wrapFactory`), and
  virtual threads (`Thread.ofVirtual` / `Thread.startVirtualThread` / `Thread$Builder`).
- Persistent bridge session across Sunrise game ticks (`embed.rs` / `engine_hotspot.rs`): keep
  `LIFECYCLE == ACTIVE` while Sunrise ticks the world, with `Dispatch` entering/leaving tick
  windows and `BlockableEventLoop#execute` bridging mod-worker tasks back onto the main tick thread
  safely.
- Per-tick `ModThreads` health & leak metrics (active worker count, off-thread refusal count,
  accumulated off-thread CPU time).

**Tests & revert proof:**
- `Timer` / `Cleaner` / virtual-thread daemon & shutdown tests; multi-tick Sunrise integration test
  where a mod worker enqueues a task via `server.execute(...)` that mutates game state on the next
  tick without triggering `Fail::OffThreadBridge`.

---

## Stage summary

| Stage | Primary deliverable | Dynamic `settled-198` effect | Key safety invariant |
|---|---|---|---|
| **0** | `MixinWeaver` / `ModClassLoader` thread safety + off-thread attribution split | No count change (prerequisite) | Off-thread refusals never fail an innocent mod's `stageGuard` |
| **1** | `ModThreads` registry, logical daemon, UEH wrapper, exact `sleep`/`wait`/`join`/`interrupt` | Clears spin-loop & shutdown hazards | `DestroyJavaVM` < 50 ms even with `acquireUninterruptibly()` workers |
| **2** | `ModWorker` serialized file-model access + Rules E1–E5 | Ready for clean-epoch background threads | Off-thread VFS writes always taint epoch; `Bridge` stays `Dispatch`-only |
| **3** | Exact `Thread#start`, `ThreadPoolExecutor`, `ScheduledThreadPoolExecutor`, `Executors`, `CompletableFuture#*Async` | Clears all **8** dynamic thread/async counts (**4** members, **5** mods); boots **`base192 + distanthorizons`** (192 → 193) | `ForkJoinPool.commonPool()` never shared; 64-thread cap enforced |
| **4** | `Timer`, `Cleaner`, virtual threads, Sunrise persistent tick-loop handoff | Covers latent static surface (64/198 mods) during in-game ticks | Game-state mutations stay single-threaded on Sunrise's tick thread |

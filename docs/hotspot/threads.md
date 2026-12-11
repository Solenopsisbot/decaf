# Honest Mod-Thread Execution on HotSpot

> **Status:** Design round (revised after targeted re-read of `c61785bd0`, **APPROVE WITH
> CHANGES**; based on `origin/hotspot` at `2c8a424b8`, 2026-12-11).
> Stage 0 is approved; Stage 1 waits on the targeted re-read of §4.1, §6.1, and the updated
> sections below. No production implementation is landed with this document; standalone validation
> spikes and the reproducible constant-pool scanner live under
> [`crates/decaf-hotspot/spikes/threads/`](../../crates/decaf-hotspot/spikes/threads/README.md).

## Problem statement

On `2c8a424b8`, `greedy-198` (from the 198-mod settled realpack in
[`docs/hotspot/realpack-results/vanilla/settle.json`](realpack-results/vanilla/settle.json))
keeps **192** mods and drops **6**: `c2me-fabric`, `distanthorizons`, `vmp-fabric`, `servercore`,
`do-a-barrel-roll`, and `zfastnoise`. A single launch of all 198 mods is refused during Mixin
config selection at Kiwi's `File#listFiles(FileFilter)` (`snownee.kiwi.customization.CustomizationServiceFinder#shouldEnable`),
because earlier Mixin-plugin-phase calls have already tainted the file-model epoch:

- **`distanthorizons`**: `DhLogger.<clinit>` calls `ThreadPoolExecutor#execute(Runnable)` (×2) to
  start its daemon log-rate-limiter ticker thread (whose `DhThreadFactory#newThread` also calls
  `Thread#setPriority(int)`);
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
Decaf's honesty rule, verdict determinism, per-mod attribution, multi-session isolation, file-model
soundness, or bounded VM shutdown.

---

## 1. What real Java does

On a real Fabric 0.20.1 / Minecraft 26.3 server on JDK 25, mod threads run concurrently with
Mixin selection, entrypoint execution, and the 20 Hz game tick loop. Bytecode inspection
(`javap -c -p`) of the realpack jars on `2c8a424b8` shows the exact patterns mods rely on:

| Mod | Class & method | Thread / executor mechanism | Daemon? | What the thread actually does |
|---|---|---|---|---|
| `distanthorizons` | `DhLogger.<clinit>` (loaded by `AbstractDhMixinPlugin.<clinit>` during Mixin selection) | `ThreadUtil.makeSingleDaemonThreadPool("Log Ticker")` (`ThreadPoolExecutor` + `DhThreadFactory`, priority `5`, explicit name `"DH-Log Ticker Thread[0]"`) → `TICKER_THREAD.execute(DhLogger::runTickerLoop)` | Yes (`setDaemon(true)`) | **Infinite loop:** `Thread.sleep(1000L)`, prune GC'd `WeakReference<DhLogger>` from `Collections.synchronizedList` (logging a warning via Log4j if collected), reset each logger's `AtomicInteger logCountsThisSecondRef` to `0`. Exception table covers `0..33` for `java/lang/Exception` (`catch (Exception e) { LOGGER.error(...); }` then `goto 0`), so **`InterruptedException` is caught and the loop never exits**. Touches **no files** and **no game shims**. |
| `c2me-fabric` | `GlobalExecutors.<clinit>` (loaded during Mixin selection) | `new ExecutorManager(GLOBAL_EXECUTOR_PARALLELISM, ...)` spawns `WorkerThread`s (`c2me-worker-%d`) + `UrgentWorkerThread` (`c2me-urgent`), plus `new SingleThreadExecutor()` (`c2me-sched`) → `Thread#start()` ×3 | Yes (`setDaemon(true)`) | `WorkerThread.run()` runs `ThreadPriorityPresets.applyToCurrentThread()` then loops on `waitObj.acquireUninterruptibly()` + `Thread.onSpinWait()`. `UrgentWorkerThread.run()` loops on `urgentWakeup.acquireUninterruptibly()`. `SingleThreadExecutor.run()` loops draining a Netty MPSC queue and blocking in `sync.wait()`. During Mixin selection no tasks are submitted; all 3 threads park immediately. **`acquireUninterruptibly()` ignores `Thread.interrupt()`**, so these threads also survive interrupts. Touches **no files** and **no game shims**. |
| `fabric-api` | `net.fabricmc.fabric.impl.base.event.ArrayBackedEvent.<clinit>` (`fabric-api-base`) | `UPGRADES = Executors.newSingleThreadExecutor(r -> new Thread(r, "Fabric event invoker generator"))` | Yes (`setDaemon(true)`, priority `1`) | When an event's handler array reaches `CombinedInvokerFactory.minUnrolled()`, `scheduleUpgrade` submits a job to asynchronously define/swap an unrolled invoker class (`CombinedInvokerFactory`) under `this.lock`. Today `net.fabricmc.fabric.*` runs as parent shims rather than jar bytecode, so this is latent for now, but any real Fabric API event implementation or Sunrise runtime executes it. |
| `cicada` | `nl.enjarai.cicada.Cicada#onInitialize` (entrypoint phase) | `CompletableFuture.runAsync(Runnable, ConversationManager.getThreadPool())` | Pool daemon | Runs `ConversationManager#init()`, which calls **`FabricLoader.getInstance().getEntrypoints("cicada", CicadaEntrypoint.class)`** (crosses `Bridge` into Decaf's loader/entrypoint model) and loads conversation JSON/YAML resources. |
| `prickle` | `net.darkhax.pricklemc.fabric.PrickleMCFabric#onInitialize` (entrypoint phase) | `CompletableFuture.runAsync(PrickleMCFabric::checkForUpdates, UPDATE_EXECUTOR)` (`Executors.newSingleThreadExecutor`, `"PrickleMC-Update-Checker"`) | Yes (`setDaemon(true)`) | Calls **`DetectedVersion.tryDetectVersion()`** (game shim crossing `Bridge`), builds an HTTP URL, and calls **`URL#openConnection()`** (`HttpURLConnection`, HEAD with 5 s timeouts; catches `Exception` and logs via SLF4J). |
| `better-stats` | `BetterStatsRestAPI$RateLimitingInfo.<clinit>` (entrypoint phase) | `CompletableFuture.supplyAsync(computeNicMacAddr)` and `supplyAsync(computeMachineGuidHash)` on **`ForkJoinPool.commonPool()`** | ForkJoin daemon | Opens a `DatagramSocket`, connects to `1.1.1.1:53`, reads `NetworkInterface.getHardwareAddress()`, and hashes machine GUID. Callers poll `future.state() == Future.State.SUCCESS ? future.resultNow() : null`. |

Three structural facts fall directly out of this bytecode:

1. **Worker threads run infinite blocking loops (`Thread.sleep`, `Object.wait`, `Semaphore.acquireUninterruptibly`).**
   `DhLogger.runTickerLoop()` and `c2me`'s three workers never return on their own. Any design that
   runs their tasks synchronously on the calling thread will **hang the launch forever**.
2. **Neither DH's ticker nor c2me's workers can be stopped by `Thread.interrupt()`.**
   `DhLogger` catches `Exception` (including `InterruptedException`) and loops back to `sleep(1000)`;
   `c2me` blocks in `Semaphore.acquireUninterruptibly()`, which ignores interrupts. `Thread.stop()`
   was removed in JDK 20+ (always throws `UnsupportedOperationException`). Any multi-session JVM
   design must account for threads that **cannot be forcibly terminated**.
3. **Some background tasks perform real host/bridge or gated I/O calls (`cicada`, `prickle`, `better-stats`),
   while others perform zero host/file/game work (`distanthorizons`, `c2me-fabric`, `fabric-api`).**
   A thread's start is not itself a host effect; what the thread *calls* — and whether it outlives
   the launch window — determines the session's verdict.

---

## 2. Why Decaf counts today

Today's policy ([`Policy.java`](../../crates/decaf-hotspot/java/decaf/rt/sandbox/Policy.java),
[`Boundary.java`](../../crates/decaf-hotspot/java/decaf/rt/sandbox/Boundary.java),
[`InlineExecutor.java`](../../crates/decaf-hotspot/java/decaf/rt/sandbox/InlineExecutor.java))
counts `Thread#start`, `ThreadPoolExecutor#execute`/`submit`, `ScheduledThreadPoolExecutor#schedule*`,
`CompletableFuture#*Async`, `Thread#sleep`/`join`/`interrupt`/`onSpinWait`/`setPriority`,
`Object#wait`/`notify`/`notifyAll`, `ForkJoinPool`, `LockSupport`, and `Cleaner`, refuses `Timer`
and `ThreadGroup`, and models `Executors.new*` (plus `Executor`-typed calls on `ThreadPoolExecutor`)
via `InlineExecutor`.

Six concrete invariants drove that choice:

### 2.1 Determinism of counts and verdicts
Decaf's parity harness, regression board, and `StdHost` verdict (`ran-clean`, `ran-hollow`,
`ran-partial`, `refused`) require the **same pack to produce the same verdict on fast and slow
hardware**. If a background thread races `close_with_host` (`prickle` calling `URL#openConnection()`,
`better-stats` polling `Future.State.SUCCESS`, or a delayed task firing after 500 ms), whether a
count or refusal lands before the verdict depends on wall-clock speed. Today, `bridge::log_refusal`
(`bridge/mod.rs:513-527`) silently drops any refusal arriving after `close_with_host` stores
`STARTING_OR_CLOSING`, and `context_refusal` (`bridge/mod.rs:5376-5391`) increments a process-global
`OUTSIDE_CONTEXT` counter that nobody reads after `take_host` (`embed.rs:296`) and that the next
`install` zeroes (`bridge/mod.rs:462`).

### 2.2 Host and bridge calls from threads outside dispatch windows
[`crates/decaf-hotspot/src/bridge/mod.rs`](../../crates/decaf-hotspot/src/bridge/mod.rs) enforces
single-thread admission via a Rust `thread_local!`:

- `THREAD_CONTEXT` (`Outside` / `Ready` / `InCall`) is `Ready` **only** on the dispatch thread
  inside `bridge::scope` / `register`.
- `check_thread()` (`bridge/mod.rs:429-438`) returns `Err(Fail::WrongThread)` whenever any other
  thread calls a `Bridge` or `Boundary` native while `LIFECYCLE == ACTIVE`, and `Err(Fail::Inactive)`
  once `close_with_host` / `Installation::drop` flips `LIFECYCLE` to `STARTING_OR_CLOSING` or `QUIESCED`.
- `embed.rs:260-273` closes the bridge session immediately after entrypoints return
  (`bridge::close_with_host`), releasing all JNI `GlobalRef`s for model-kept objects.

### 2.3 File I/O racing the file model
`StdHost`'s virtual filesystem and `HostSession`'s open-stream tables
([`sandbox.rs`](../../crates/decaf-hotspot/src/sandbox.rs),
[`FileStreams.java`](../../crates/decaf-hotspot/java/decaf/rt/sandbox/FileStreams.java)) assume
single-writer access. Even when serialized by `STATE.lock()`, unsynchronized concurrent writes and
reads between threads produce interleaving-dependent answers unless explicitly fenced.

### 2.4 Count and refusal attribution to a mod or jar
Five separate refusal windows in Java read one global `state.raised` vector via
`Boundary.refusalCount()` / `Boundary.refusalAt(int)` (`sandbox.rs:218-232`):
1. `Boundary.stageGuard` (`Boundary.java:250`),
2. `Entrypoints.invoke` (`Entrypoints.java:588`),
3. `Driver.fabric` (`Driver.java:78-81`),
4. `MixinWeaver.start` (`MixinWeaver.java:227, 245`),
5. `MixinWeaver.weave` (`MixinWeaver.java:471, 477`).

Without per-thread refusal windows and transitive mod attribution, an off-thread refusal from mod A
either bleeds into whichever innocent mod B happens to be executing on the dispatch thread, or (if
isolated without mod attribution) leaves failing mods like `cicada` and `prickle` reporting their
entrypoints as passed while their actual initialization refused on a worker.

### 2.5 Verdict on a thread still running at window end
When entrypoints finish, `DhLogger` and `c2me` still have live daemon threads, and unjoined
one-shot tasks (`cicada`, `prickle`, `better-stats`) or delayed tasks may still be running or
queued. Without an explicit window-end protocol (§4), the verdict either drops late failures or
varies with machine speed.

### 2.6 Shutdown (`Vm::destroy`)
[`crates/decaf-hotspot/src/vm.rs:338-376`](../../crates/decaf-hotspot/src/vm.rs#L338-L376) destroys
the JVM via `JavaVM::destroy()` (`JNI_DestroyJavaVM`) with a 5-second deadline
(`VmError::ShutdownTimeout`). Per the JNI spec, `DestroyJavaVM()` blocks until **every non-daemon
Java thread exits**.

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

Because `c2me`'s workers block in `Semaphore.acquireUninterruptibly()`, `Thread.interrupt()` does
not wake them. Daemonizing mod threads before `start()` (plus draining in-flight Rust worker
natives before `Vm::destroy_bounded`, §7.4) is required for bounded shutdown.

---

## 3. Design options

### Option (a): Raw real threads with boundary-gated host/bridge calls

Make `Thread#start` and pool execution run real JVM threads without tainting the file epoch; refuse
or count host/bridge calls from non-dispatch threads at the call.

- **Pros:** Honest concurrency for pure in-memory workers (`DhLogger`, `c2me`, `ArrayBackedEvent`);
  never deadlocks on infinite loops or barriers.
- **Unresolved gaps without a supervision envelope:**
  - Spin-loop CPU burn if `Thread#sleep` / `Object#wait` stay `COUNT` (returning immediately).
  - Non-daemon threads wedge `DestroyJavaVM()` past 5 s.
  - Off-thread refusals bleed across `stageGuard` windows or go unattributed (promoting `cicada`
    and `prickle` from refused to passing).
  - Late post-close refusals are dropped and stale threads corrupt Session N+1.
  - Default thread IDs/names, inherited `isDaemon`, and `ForkJoinPool.commonPool()` leak host/JVM
    history or give wrong exact answers.
  - Class loading on a worker thread hits `Counted.total()` → `bridge::with` panic → uncounted
    `InternalError`!

### Option (b): Deterministic executor modelling (expanding `InlineExecutor`)

Run submitted tasks synchronously/cooperatively on the dispatch thread.

- **Pros:** Deterministic execution and zero `DestroyJavaVM` risk for tiny one-shot tasks.
- **Fatal flaws:**
  1. **Deadlocks on infinite loops:** `DhLogger.runTickerLoop()` and `c2me`'s three worker classes
     loop forever; running them inline hangs the launch permanently.
  2. **Deadlocks on synchronization:** Producer-consumer `CountDownLatch`, `BlockingQueue.take`,
     `CompletableFuture.join()`, or `<clinit>`-initiated work deadlocks on one thread.
  3. **Violates honesty:** Breaks `Thread.currentThread()`, `ThreadLocal` isolation, `isAlive()`,
     and async `Event` invoker upgrades.

**Verdict:** Unviable as the general thread mechanism. `InlineExecutor` is retired in Stage 3.

### Option (c): Recommended — Supervised Real Mod Threads

Adopt **Option (a)** wrapped in a complete **supervision, attribution, and session-fencing
envelope** (`decaf.rt.sandbox.ModThreads` + Rust `SessionLedger` + `ThreadContext::ModWorker`):

1. **Per-session immutable thread tags & `SessionLedger` (B1, B2, B3, M12, M13, m1, m10):**
   - Every launch allocates a monotonic `session_id: u64` and a durable `Arc<Mutex<SessionLedger>>`
     that **outlives `close_with_host` / `Installation::drop`**.
   - Every supervised thread is tagged at creation (`Thread.<init>` or `ModThreads.wrapFactory`) in a
     `Thread`-keyed weak map with `(session_id, attribution_set, origin_stage)` where
     `attribution_set = {dispatching_mod, constructing_class_mod}` (captured from the **current
     session dispatch context** — including rewritten Mixin plugin `<clinit>`/`<init>`/callbacks —
     plus a define-time `ClassValue` class → owning-mod index resolving JiJ jars to their owning
     mod ID). Wrapped mod functions carry their own per-task attribution set and publish
     `TaskOutcome` *before* returning to `java.base` (**M8**).
   - Every refusal (`log_refusal`, `log_raised`), count (`count`), and off-thread context refusal
     routes **exclusively by the calling thread's `session_id` tag** into that session's
     `SessionLedger` — never into process-global `OUTSIDE_CONTEXT`/`REENTRANT_REFUSALS` and never
     into whichever session happens to be active later.
2. **Blocking-only observed-completion window-end protocol & grace-free JVM-poisoning rule (§4, B1″, B2, M5, M6, M7, M9):**
   - A started thread or submitted task counts as **finished** *only* if session code observed its
     completion through a **blocking** happens-before edge (`Thread#join`, `Future#get`/`CompletableFuture#join`,
     `awaitTermination` returning `true`, or `CountDownLatch#await`). Non-blocking polls
     (`isDone`, `state`, `getNow`, `resultNow`, `exceptionNow`, `isCompletedExceptionally`,
     `isCancelled`) on a future that nothing has blocked on yet **`COUNT` once per future per key**
     and never mark a task finished (**B1″**). Everything else gets a deterministic count (`mod
     thread not joined in session` / `outlived session`), whether or not it terminated before close;
     delayed/periodic tasks count at submission; quiescent idle pool workers whose tasks were all
     blocking-observed complete are waited for up to `START_BUDGET` to reach their idle park before
     classification (**M9**).
   - A drain bounded by the existing `START_BUDGET` (no separate 500 ms threshold) lets attributed
     refusals from unjoined one-shot tasks land before the report without ever flipping clean vs.
     counted.
   - Every session with an unjoined non-quiescent thread deterministically poisons the JVM against
     opening Session N+1 (no 50 ms grace); Sunrise launches once per game process
     (`engine_hotspot.rs:723-745`) and never hits Session N+1.
3. **Exact JDK 25 thread identity, factory daemon handling, `toString` hook, and `commonPool` (§5, B2′, B4, B5, M1, M4, M11, m8, m9, m11):**
   - Logical `isDaemon` registered on the dispatch thread (`false`) at session open (**m8**),
     inherited at **`Thread.<init>`** (`INIT` hook) from the creator's logical value AND snapshotted
     in **`ModThreads.wrapFactory`** for JDK/library-built workers before forcing JVM
     `setDaemon(true)` (fail-closed: `isDaemon()` **counts** for any unregistered thread, never
     falling back to `t.isDaemon()`).
   - `Thread#getId()` / `threadId()` move `PASS → COUNT`; `Thread#getName()` moves `PASS → MODEL`
     (exact for mod-set explicit names and for the dispatch thread's verified real phase name —
     `"main"` during Mixin selection and dedicated-server entrypoints, **m11**; `COUNT` for
     JVM/factory default names).
   - `Thread#toString()` is counted **whenever `Thread#toString()` actually runs, whatever the
     caller** (catching direct calls, concat, `List`/`Map`/`Optional`/`Arrays.toString`, records,
     and `String.format`), and from Stage 3 `ThreadPoolExecutor`, `ForkJoinPool`, `CompletableFuture`,
     and `FutureTask#toString()` are counted the same way (**M11**).
   - `Thread#setPriority` / `getPriority` become exact `GUARD` on current-session `ModThreads`
     threads (including `Thread.State.NEW`) and self (unblocking `DhThreadFactory#newThread`).
   - `wrapFactory` preserves inherited TCCL; `ModThreads.launchCommonPool()` uses a per-launch
     `ForkJoinPool` sized from **Decaf's modelled `Runtime#availableProcessors()`** (`max(1, procs - 1)`)
     with a `CommonPoolWorker extends ForkJoinWorkerThread` subclass (not overriding `run`/`onStart`/`onTermination`)
     whose `getContextClassLoader()`, unset alive `getUncaughtExceptionHandler()`, `getName()`,
     `getClass()` (via `FileStreams.jdkClass`), and `ForkJoinWorkerThread#getPool()`/`getPoolIndex()`
     all **`COUNT`** (**m9**).
4. **Per-thread refusal windows, per-thread `Counted.total()`, function-wrapped per-task HB propagation, and worker-safe class loading (§6, B6, B7, M3, M8):**
   - Keep `FabricClassLoader.COUNTED_LOADS` and `MixinWeaver.OWN_COUNTS` **strictly per-thread**
     (`MixinWeaver.java:435-440`).
   - Make `Counted.total()` **per-thread** and non-panicking, wrapping the **mod's function** (not
     the executor `Runnable`) so `TaskOutcome` (both counts and refusals) is published *before*
     `java.base` makes completion observable on any blocking edge (**B1″, M8**).
   - Make `Boundary.refusalCount()` / `refusalAt(int)` **per-thread** across all 5 refusal windows.
   - Explicitly classify every native reachable during class definition, weaving, and call-site
     linking on a worker thread.
5. **Atomic Stage 3 cutover of thread starts + blocking primitives (§10, M2):**
   - `Thread#start`, `ThreadPoolExecutor`, `ScheduledThreadPoolExecutor`, `Executors` (retiring
     `InlineExecutor`), and `CompletableFuture#*Async` flip from `COUNT` to supervised execution
     **in the same stage** as `Thread#sleep`, `Object#wait`/`notify`/`notifyAll`, `Thread#join`,
     `Thread#onSpinWait`, `Thread#yield`, `TimeUnit#sleep`/`timedWait`/`timedJoin`,
     `CountDownLatch#await`, `LockSupport#park*`/`unpark`, and guarded `Thread#interrupt`.
   - Before Stage 3, nothing hangs waiting on an unstarted counted thread; at Stage 3, nothing
     spin-loops on a counted `sleep`/`wait`.

### Comparison matrix

| Criterion | Today (`COUNT` + `InlineExecutor`) | (a) Raw real threads | (b) Deterministic inline | (c) Supervised real mod threads (recommended) |
|---|---|---|---|---|
| Passes DH & c2me Mixin thread starts | No (epoch tainted) | Spin-loops on `sleep`/`wait` | Deadlocks (`while(true)`) | **Yes** (epoch stays clean, parks cleanly) |
| Timing-independent verdict (fast vs slow CPU) | Yes | No | Yes | **Yes** (§4.1 observed-completion rule + `START_BUDGET` drain + durable ledger) |
| Per-mod attribution (`cicada`/`prickle` stay refused) | Yes | No | Yes | **Yes** (§4.3 dispatch-context attribution carried on threads & tasks) |
| Multi-session isolation (no Session N → N+1 bleed) | Yes | No | Yes | **Yes** (§4.2 epoch routing + grace-free poison gate for N+1) |
| Honest JDK 25 identity (`isDaemon`, `getName`, `toString`, `commonPool`) | Partial | Partial (leaks JVM history) | No | **Yes** (§5: `<init>` + `wrapFactory` daemon, `toString` guard, `commonPool` counts) |
| Bounded `DestroyJavaVM` (no 5 s timeout) | Yes | No (hangs on non-daemon) | Yes | **Yes** (forced JVM daemon + in-flight native drain) |
| Worker class loading never panics (`InternalError`) | N/A | Panics in `Counted.total()` | N/A | **Yes** (§6) |

---

## 4. Window-end protocol, session fencing, and mod attribution (B1″, B2, B3, M2, M5, M6, M7, M8, M9, M12, M13, m1, m6, m10, m12)

This section specifies the three lifecycle mechanisms that make Option (c) deterministic, leak-free,
and honestly attributed.

### 4.1 Window-end protocol (B1″, M7, M9, m6, m12 — blocking observed completion, zero lost events)

Every launch owns a `SessionLedger`:

```rust
pub struct SessionLedger {
    pub session_id: u64,
    pub closed: bool,
    pub teardown_in_progress: bool,
    /// Per-thread refusal windows (for Boundary.refusalCount / refusalAt).
    pub thread_refusals: HashMap<ThreadId, Vec<String>>,
    /// Per-thread counted-call totals (for MixinWeaver / Counted.total()).
    pub thread_counted: HashMap<ThreadId, u64>,
    /// Attributed off-thread refusals: (mod_ids: BTreeSet<String>, stage, thread_name, reason, post_close).
    pub off_thread_refusals: Vec<AttributedEvent>,
    /// Attributed off-thread counted calls: (mod_ids, key, count, post_close).
    pub off_thread_counts: BTreeMap<(Vec<String>, String), usize>,
    /// Outside-context / off-thread-bridge refusals tagged to THIS session (replaces global OUTSIDE_CONTEXT).
    pub off_thread_bridge_refusals: Vec<AttributedEvent>,
    /// Post-close late events arriving after close_with_host().
    pub late_events: Vec<AttributedEvent>,
    /// Diagnostic events triggered specifically by cooperative teardown interrupts (m6).
    pub teardown_diagnostics: Vec<AttributedEvent>,
}
```

A compact process-wide registry `SESSIONS: Mutex<HashMap<u64, Arc<Mutex<SessionLedger>>>>` maps
`session_id → ledger` (retaining closed ledgers while any thread of that `session_id` is still alive,
and handing a clone of the `Arc<Mutex<SessionLedger>>` into `FabricStart` / the CLI report handle).

**Core rule — classify by blocking observed completion, never by wall-clock liveness or polls (B1″):**
Both wall-clock liveness (`isAlive()` at a 500 ms bound) and non-blocking polls (`isDone()`,
`state()`, `getNow()`, `resultNow()`) depend on scheduler speed (an immediate `runAsync(r).isDone()`
poll reads `true` 1–2% of the time on the same machine). We therefore accept **only blocking edges**
as observed completion:

1. **Blocking observed completion (the ONLY path to "finished" — B1″):**
   - A started raw thread (`Thread#start`) or submitted task (`ThreadPoolExecutor#execute`/`submit`,
     `ScheduledThreadPoolExecutor#schedule` with zero delay, `CompletableFuture#*Async`) counts as
     **finished** *only* if session code observed its completion through a **blocking** happens-before
     edge Decaf tracks:
     - `Thread#join()` (unbounded), or timed `Thread#join(millis[, nanos])` **only when it returned
       completion** (`!t.isAlive()`; a timed `join` that times out is timing-dependent and
       **`COUNT`s**);
     - `Future#get()` / `CompletableFuture#join()`, or timed `Future#get(timeout, unit)` **only when
       it returned completion** (a `TimeoutException` is timing-dependent and **`COUNT`s**);
     - `ExecutorService#awaitTermination(timeout, unit)` returning `true` (covering all tasks
       submitted to that pool; returning `false` counts);
     - `CountDownLatch#await()` (unbounded), or timed `await(timeout, unit)` returning `true`
       (returning `false` counts), for tasks that called `countDown()` on that latch.
   - **Non-blocking polls on unobserved futures (`B1″`):** Calling `isDone()`, `state()`,
     `getNow(...)`, `resultNow()`, `exceptionNow()`, `isCompletedExceptionally()`, or `isCancelled()`
     on a supervised future that session code has **not yet observed through a blocking edge**
     **`COUNT`s**, whatever it returns — **counted once per future per key** (so a spin-poll loop
     cannot make the count total vary with CPU speed) — and **never** marks the task finished! Once
     a blocking edge has completed on that future, subsequent polls are exact and free.
   - **Every other started thread or submitted task** gets a deterministic count — **whether or not
     it happened to terminate before close**:
     - `hotspot: mod thread not joined in session (<mod_ids>: <role>)` (for unjoined one-shot
       threads/tasks), or
     - `hotspot: mod thread outlived session (<mod_ids>: <role>)` (for infinite/unjoined long-lived
       workers like `DhLogger`, `c2me`, or `CoroutineScheduler` workers).
   - **Every periodic or delayed task** (`schedule` with non-zero delay, `scheduleAtFixedRate`,
     `scheduleWithFixedDelay`) counts **at submission** (`hotspot: scheduled delayed/periodic task
     (<mod_ids>)`), because its execution time is clock-dependent by construction.
2. **Quiescent idle pool workers — waited to park before classification (M7, M9, M13):**
   - A supervised pool worker thread (`ThreadPoolExecutor` / `ScheduledThreadPoolExecutor` /
     `launchCommonPool` / `newWorkStealingPool`) whose pool has:
     1. an **empty work queue** and **no pending delayed/periodic tasks**,
     2. **every task ever submitted to it observed-complete through a B1″ blocking edge** (never
        polls!), and
     3. after the bounded park wait in step 3 below (**M9**), the worker is parked inside its pool's
        own idle `getTask()` / work-stealing park with **no mod frames on its stack**
     is classified as **quiescent, not outlived**.
   - **Why the bounded park wait is required (M9):** Immediately after `get()`/`join()` returns, a
     worker still executes `FutureTask.finishCompletion()`/`done()`, any `afterExecute` override, or
     already-registered `CompletableFuture.postComplete` dependents before reaching `getTask()`.
     Evaluating condition 3 without waiting would race between fast and slow machines. Waiting up to
     `START_BUDGET` for those pools' workers to park makes condition 3 deterministic: any worker
     that has not parked by `START_BUDGET` is classified as **outlived** (and if `afterExecute` or a
     dependent blocks indefinitely, `START_BUDGET` expires as the ordinary launch-timeout refusal).
   - *Custom worker loops are never quiescent (M13):* Non-TPE/STPE/FJP custom worker loops — such as
     `kotlinx-coroutines`' `CoroutineScheduler$Worker` (`fabric-language-kotlin` JiJ), `c2me`'s
     flowsched `WorkerThread`, and `DhLogger`'s infinite ticker — are **never** classified quiescent;
     any pack touching `Dispatchers.Default` during start is permanently non-clean alongside DH and
     c2me.
   - *Benefit for standard pools:* `Executors.newFixedThreadPool(n)` and Fabric API's
     `ArrayBackedEvent` `"Fabric event invoker generator"` (§1) remain **`ran-clean`** once all
     their tasks are blocking-joined, and `shutdownNow()` interrupts their idle park cleanly so they
     do not poison Session N+1.
3. **Drain & idle-park wait bounded by `START_BUDGET` (B1″, M9):**
   - Before closing the session (while `LIFECYCLE == ACTIVE`), the dispatch thread performs two
     `START_BUDGET`-bounded waits (sharing the existing launch budget, with **no separate 500 ms
     threshold**):
     1. **Attributed-refusal drain:** wait for submitted unjoined one-shot tasks
        (`CompletableFuture#*Async`, `submit`, zero-delay `schedule`) to finish so their attributed
        refusals and counts (`cicada`, `prickle`, `better-stats`) land before the report is printed.
     2. **Quiescent-pool park wait (M9):** for every tracked pool whose submitted tasks were all
        blocking-observed complete (B1″), wait for its workers to reach their idle park (`getTask()`
        / work-stealing park, no mod frames) before evaluating quiescence.
   - Hitting `START_BUDGET` is the existing launch-timeout refusal (and classifies any unparked
     worker as outlived) — the drain **never** flips an unjoined task from counted to clean.
   - *Verdict determinism check across all cases:*
     - A mod that starts a helper thread (or pool task) and blocking-joins it is **`ran-clean`** on
       every machine (even if the idle pool worker remains parked in `getTask()`).
     - `cicada`, `prickle`, and `better-stats` are deterministically counted as unjoined on every
       machine (and `better-stats`'s pre-blocking `state()` poll counts once per future), while
       their attributed refusals/counts land through the drain.
     - `distanthorizons` and `c2me-fabric` are deterministically counted as unjoined/outlived on
       every machine (making any pack containing them **permanently non-clean**, **M7**), while
       keeping the file epoch clean during Mixin selection so Kiwi succeeds.
4. **Close, teardown, post-teardown CLI re-read, and teardown-noise isolation (B1″, m6):**
   - `take_host` merges `ledger.off_thread_counts`, `ledger.off_thread_refusals`, and
     `ledger.off_thread_bridge_refusals` into `StdHost` and `FabricStart::failures` (§4.3).
   - `close_with_host` marks `ledger.closed = true` and flips `LIFECYCLE` to `STARTING_OR_CLOSING`.
   - `ModThreads.teardown(session_id)` sets `ledger.teardown_in_progress = true`:
     - Calls `shutdownNow()` on all tracked pools of `session_id` (stopping quiescent idle pool
       workers cleanly).
     - **Teardown interrupt noise (m6):** Interrupting `DhLogger` causes it to catch
       `InterruptedException` and call `LOGGER.error(...)`, running code a real server never runs at
       this point. In **single-launch CLI runs** (`decaf-hotspot run`), surviving non-quiescent
       daemon threads exit immediately with the process, so teardown skips calling `Thread#interrupt`
       on them (only calling `shutdownNow()` on quiescent pools and waiting for
       `IN_FLIGHT_WORKER_NATIVES == 0`, §7.4). In multi-session processes (tests/`parity`), any
       console/refusal event raised while `ledger.teardown_in_progress == true` on a closing session
       is recorded in `ledger.teardown_diagnostics` rather than polluting `late_events` as a mod
       refusal.
     - Waits for `IN_FLIGHT_WORKER_NATIVES` to reach `0` (§7.4).
   - **CLI post-teardown ledger re-read (B1′):** Today `embed.rs:283-321` builds the report in
     `take_host` *before* teardown runs. The CLI / `embed.rs` must re-read `SessionLedger` **after**
     `ModThreads.teardown` completes and before printing or returning `FabricStart`, folding any
     post-close `late_events` into the final report.
5. **Durable late-event recording & key structural consequence (B1″, m12):**
   - If any surviving thread of `session_id` wakes up *after* `close_with_host` and triggers a
     `Refused`, a `Boundary.count`, or a `Bridge`/`Boundary` native call (`Fail::Inactive`), Rust
     routes it by the thread's immutable `session_id` tag into `SessionLedger.late_events` —
     **never dropped**, **never routed to a process-global `OUTSIDE_CONTEXT`**, and **never leaked
     into Session N+1**.
   - **Structural consequence for the start session (B1″, m12):** Under the blocking
     observed-completion rule above, **every thread capable of executing mod code after
     `close_with_host` without new post-start submissions is already deterministically counted at
     close**. For the start session itself, a late event can therefore refine the report's
     *refused/hollow* category, never flip `ran-clean` into non-clean.
   - **Explicit Sunrise Stage 3 boundary (m12):** If post-start in-game mod code (Stage 4 listeners)
     submits new work to a start-phase pool that was classified quiescent at start end, those
     in-game events land in `late_events` with no live consumer until Stage 4. Therefore, **the
     start session's `ran-clean` verdict covers only the start window, never post-start in-game
     work** (which requires Stage 4's process-spanning persistent session and live monitor).

**Sunrise in-game constraint (B1″, M6, m12):** Sunrise calls `embed::start_prepared` once per game
process (`mod/src/engine_hotspot.rs:723-745`), and `embed.rs:260-273` currently closes the bridge
session right after entrypoints return. In Stage 3, **no *new* supervised mod thread may start after
the start window** (any such attempt happens outside an active session and refuses). Pre-existing
start-phase threads (`DhLogger`, `c2me`) keep running during gameplay and their in-game late events
have no live consumer until Stage 4's process-spanning persistent session and monitor land — which
is safe for the start verdict because B1″ already counted those sessions at start.

### 4.2 Session-epoch fencing & grace-free multi-session JVM poisoning (B1″, B2, M5, M6, M9)

Because `DhLogger.runTickerLoop()` catches `Exception` (including `InterruptedException`) and loops
forever, and `c2me`'s `WorkerThread` / `UrgentWorkerThread` block in `Semaphore.acquireUninterruptibly()`,
**no cooperative teardown can stop them in Java 25**. Every session that runs DH or c2me leaves
those threads alive until the JVM process exits.

Consequences if a second session (Session N+1) were allowed to open in the same JVM while Session
N's threads remain alive:
1. **Metaspace leak:** Each surviving thread pins its own class's loader (`FabricClassLoader` of
   Session N) — not merely via TCCL, but via the thread object's own class (`WorkerThread`) and live
   stack frames (`DhLogger.runTickerLoop`). On a 198-mod pack that leaks hundreds of MiB of
   metaspace per reload on low-end hardware.
2. **Global-state corruption:** Live Session N threads continue executing mod code against
   JVM-global parent libraries (Log4j, Guava, Netty statics) and Decaf Java statics
   (`Placeholders.MARKS`, `Lambdas`, `JarRoots` during `JarRoots.reset()` at `JarRoots.java:85`).

**Explicit design decision (grace-free, matching B1″ + M9 — M5, M6):**
1. **Epoch-stamped routing everywhere:** `log_refusal`, `log_raised`, `count`, `model`, `io`,
   `write_console`, and `context_refusal` all key off the calling thread's immutable `session_id`
   tag. A stale Session N thread can **never** mutate Session N+1's `raised`, `refusals`,
   `StdHost`, or `OUTSIDE_CONTEXT`.
2. **Grace-free JVM poison gate for Session N+1 (B1″ + M5 + M9):**
   - Refusing Session N+1 **must NOT depend on a 50 ms cooperative grace** (where an interruptible
     worker exiting in 80 ms poisons a slow box and passes a fast box) and **must NOT depend on
     non-blocking polls** (B1″).
   - Apply B1″'s blocking observed-completion rule + M9's bounded park wait directly to the poison
     gate:
     - **A session leaves the JVM reusable for Session N+1 iff** every supervised thread started in
       Session N was either **(a) observed-joined by session code through a B1″ blocking edge before
       close**, or **(b) a quiescent idle pool worker (M7 + M9)** (all tasks blocking-observed
       complete, parked within `START_BUDGET`) whose `shutdownNow()` exited cleanly during teardown
       (bounded by `START_BUDGET`; because quiescent workers are parked inside `java.base`'s
       `LockSupport.park` with no mod frames, `shutdownNow()` interrupts them reliably).
     - **Any session with an unjoined non-quiescent thread** (`DhLogger`, `c2me`,
       `acquireUninterruptibly`, `CoroutineScheduler`, or any unjoined/poll-only fire-and-forget
       worker) **deterministically marks the JVM poisoned at close** (`JVM_POISONED = true`)
       regardless of whether the thread happens to terminate milliseconds later!
     - At `bridge::install` (and `Driver.open` / `Entrypoints.open`), if `JVM_POISONED` is set or
       any prior-session supervised thread is still `isAlive()`, **`bridge::install` refuses to open
       Session N+1** with:
       `"JVM poisoned by unjoined/surviving mod thread(s) from session K (<names>); start a fresh JVM process"`.
   - *Process-reuse scope:* Single-launch CLI runs (`decaf-hotspot run`) and Sunrise never open
     Session N+1. Multi-session test binaries and `parity` only reuse a JVM across sessions whose
     threads were blocking-joined (or quiescent idle pools); every fixture that spawns unjoined or
     un-stoppable threads runs in its own dedicated test executable (§10, **M5**).
   - *`LibraryPolicy` dependency note (M5):* Today parent-library thread creation
     (`com/google/common/util/concurrent/`, `io/netty/`) is `COUNT` (`LibraryPolicy.java:53-56`), so
     tracking supervised threads covers every thread mods can create. If any future library lane
     passes a thread-starting library member, the poison gate must also snapshot
     `Thread.getAllStackTraces()` at session open and poison if any non-JVM thread added during
     Session N survives teardown.
3. **Sunrise integration — one launch per game process (M6):**
   - Sunrise invokes `embed::start_prepared` **once per game process**
     (`mod/src/engine_hotspot.rs:723-745`, serving until `Job::Shutdown`) and destroys the JVM only
     at dedicated-server or client stop (`crates/decaf-hotspot/src/lib.rs:930-933, 1986`) —
     matching real Fabric, which runs `onInitialize` once per process, not per world.
   - Accordingly, **Sunrise never opens Session N+1 and never hits the poison gate**; no
     "one-JVM-per-world" or per-world subprocess architecture is needed. Stage 4's persistent bridge
     session spans the **game process** (§10).

### 4.3 Dispatch-context + attribution-set mod attribution, Mixin plugin hooks & per-thread refusal windows (B3, M2, M3, M8, M12, M13, m1, m10)

**Why `CodeSource` is NOT used (M2):**
- `ModClassLoader.java:427` defines every mod class via `defineClass(name, bytes, 0, len)` with no
  `ProtectionDomain`, so `cls.getProtectionDomain().getCodeSource()` is **`null`** today (and
  synthesizing a `CodeSource` would alter `Class#getProtectionDomain`, which belongs to the sandbox
  lane).

**How threads and tasks are tagged, Mixin plugins are attributed, and library infrastructure avoids greedy cascades (M2, M8, M12, M13, m1, m10):**

1. **Loader-side define-time `ClassValue` class → owning-mod-id index (M13 — NO `CodeSource`):**
   - When `FabricClassLoader` defines any class from a jar (without altering `ProtectionDomain`), it
     records `CLASS_OWNER_MOD.get(cls) → owningModId` using a loader-side map/index keyed by jar
     index at define time.
   - **JiJ resolution to owning mod ID (M13):** Every nested `META-INF/jars/*.jar` (Jar-in-Jar)
     archive resolves to its **owning/declaring top-level mod ID** (the same mod ID `loader::fabric`
     registers for greedy reduction — e.g., `kotlinx-coroutines-core-jvm` inside
     `fabric-language-kotlin`'s `META-INF/jars/` resolves to **`fabric-language-kotlin`**), never an
     orphan nested filename or `null`.
2. **Explicit `DispatchContext` stack — including Mixin plugin construction & callbacks (M2, M12, m10):**
   - Maintain a per-thread dispatch stack `ThreadLocal<Deque<Origin>>` (`record Origin(long
     sessionId, Set<String> modIds, String stage)`) pushed and popped around every Decaf dispatch
     boundary:
     - `Entrypoints.invoke` (mod entrypoint `main`/`client`/`server` for `declaringModId`),
     - **Explicit Mixin plugin hook (M12):** Because `MixinWeaver.start()` invokes
       `Service.transformer.transformClassBytes(PROBE, ...)` once and sponge-mixin's `PluginHandle`
       constructs plugins and calls their callbacks internally, Decaf cannot push plugin `Origin`
       from outside `transformClassBytes`. Instead, `MixinWeaver`/`Configs` already knows every
       Mixin config's `(pluginClassInternalName → declaringModId)` from `config_rows` before
       `transformClassBytes` runs. `ModClassLoader`/`Rewrite` injects a
       `ModThreads.pushDispatchOrigin(modId, "mixin-plugin")` / `finally { popDispatchOrigin(); }`
       prologue/epilogue directly into **`<clinit>`, `<init>`, and every `IMixinConfigPlugin`
       callback (`onLoad`, `shouldApplyMixin`, `acceptTargets`, `preApply`, `postApply`,
       `getMixins`)** of every registered plugin class! Inside a single transform, each plugin's
       `<clinit>` (where `AbstractDhMixinPlugin.<clinit>` → `DhLogger.<clinit>` starts DH's ticker!),
       `<init>`, and callbacks push **that plugin's own config `modId`** (`distanthorizons`).
     - Stage 4 event listener dispatch (the listener's declaring `modId`).
   - **Unset `Origin` fallback (m10):** If `DispatchContext` is empty when a thread/task is created
     (e.g., Decaf-driven class loading between dispatches or preLaunch), resolve `owningModId` from
     the innermost mod-defined stack frame via the `ClassValue` index; if no mod-defined frame
     exists at all, **refuse the thread start as unattributable** (`new Refused("unattributable mod
     thread start")`) — never recording a null-mod event that no mod's result reflects!
3. **Attribution SET `{dispatching_mod, constructing_class_mod}` (M13):**
   - At every `Thread.<init>` (`INIT` hook), `ModThreads.wrapFactory`, and task submission, compute:
     - `dispatchingModId`: the active `Origin` from `DispatchContext` (or active `TASK_ORIGIN` /
       `ThreadTag` on a worker thread);
     - `constructingClassModId`: the `CLASS_OWNER_MOD` owning mod ID of the innermost mod-defined
       class constructing the thread, factory, or task (with JiJ jars resolved to their owning mod
       ID).
   - Store the **attribution set** `modIds = Set.of(dispatchingModId, constructingClassModId)`
     (deduplicated; size 1 when a mod constructs its own thread, size 2 when mod A calls library L
     which constructs a shared pool/ticker/worker!).
   - **Why a set prevents the greedy cascade (M13):** When a library infrastructure thread (e.g.,
     `fabric-language-kotlin`'s `CoroutineScheduler`, a library's lazy `<clinit>` ticker, or
     `beforeExecute`/`afterExecute`) refuses, **every mod in `modIds` fails** (both the dispatching
     mod A AND the library L). Greedy reduction therefore drops the library L along with its user
     instead of leaving L in and cascading through every user one launch at a time!
4. **Thread-keyed immutable tag (`WeakHashMap`) + function-level task wrappers (M8, m1):**
   - Because a `ThreadLocal` cannot be written for *another* thread at `Thread.<init>` — and a
     `Thread` subclass overriding `run()` (`c2me`'s `WorkerThread`) executes without a `Runnable`
     wrapper prologue — `ModThreads` stores each supervised thread's creation tag in a
     synchronized **`WeakHashMap<Thread, ThreadTag>`** (`record ThreadTag(long sessionId,
     Set<String> modIds, String originStage)`), populated by the creating thread inside:
     - `ModThreads.onConstruct(Thread t)` (`INIT` hook on `Thread.<init>`), AND
     - `ModThreads.wrapFactory(delegate)` right after `delegate.newThread(r)` returns (catching
       JDK/library factory workers that never execute mod-side `new Thread(...)`, **B2′a**).
   - **Function-level wrapping (M8):** At every mod call site passing a function
     (`ThreadPoolExecutor#execute`/`submit`, `ScheduledThreadPoolExecutor#schedule*`,
     `CompletableFuture.*Async`, AND dependent stages `thenApply`/`thenRun`/`thenAccept`/`handle`/
     `whenComplete` and their `*Async` variants), **wrap the mod's function (`Supplier`/`Runnable`/
     `Callable`/`Function`/`Consumer`/`BiFunction`/`BiConsumer`) itself — NOT the executor-level
     `Runnable`!**
     - Each function wrapper captures the registering/submitting thread's attribution set `modIds`
       and publishes its `TaskOutcome` in `finally` **before returning to `java.base`** (§6.1, **M8**).
     - Non-async dependent stages (`thenApply`, `thenAccept`, etc.) therefore carry the
       **registering** thread's attribution set (not whatever `TASK_ORIGIN` the completing worker
       had!) and publish their own `TaskOutcome`.
     - *Uncovered pool-hook note (m1):* Mod overrides of `ThreadPoolExecutor#beforeExecute` /
       `afterExecute` execute outside the function wrapper and therefore inherit the worker thread's
       pool-creation `ThreadTag` (attribution set `{poolCreatorDispatchMod, poolClassMod}`).
5. **How Rust learns the worker's `session_id` tag (m1):**
   - On the first `ModWorker`-admitted JNI call from a thread whose Rust `THREAD_CONTEXT` is still
     `Outside`, Java `Boundary` reads the thread's `ThreadTag` from `ModThreads`'s `WeakHashMap`
     (caching `sessionId` in a per-thread `ThreadLocal<Long>` after the first lookup) and invokes a
     one-time native `ModThreads.bindWorker(long sessionId)`. Rust verifies `sessionId` exists in
     `SESSIONS` and binds the thread's Rust `THREAD_CONTEXT = ModWorker(session_id)` for the
     lifetime of that thread.
   - Mod bytecode cannot forge `sessionId` because `ModThreads` and `Boundary` are non-rewritten
     trusted classes in `decaf.rt`.
6. **Failing every mod in the attribution set (preventing `cicada` / `prickle` false passes & greedy cascades):**
   - At any off-thread refusal or count, the event carries the active `TASK_ORIGIN.modIds` (if
     inside a wrapped function), falling back to the worker's creation `ThreadTag.modIds`.
   - When `take_host` / post-teardown CLI re-read builds `failures` and per-mod verdicts, every
     `AttributedEvent` in `ledger.off_thread_refusals` and `ledger.off_thread_bridge_refusals` is
     emitted as a **stage failure for EVERY `mod_id` in `event.mod_ids`** (e.g., `main <mod_id>
     (off-thread <thread>): <reason>`), even if `mod_id`'s `onInitialize()` had already returned on
     the dispatch thread before the worker refused.
   - **Result on realpack:** `cicada` (refused on `FabricLoader.getEntrypoints` off-thread) and
     `prickle` (refused on `DetectedVersion.tryDetectVersion` off-thread) stay **refused/failed**,
     never silently promoted from refused to passing.
7. **Per-thread refusal windows + blocking-edge refusal propagation (all 5 sites — B3, B1″, M3, M8):**
   - `Boundary.refusalCount()` and `Boundary.refusalAt(int)` index **only `ledger.thread_refusals[current_thread]`**,
     never a global `state.raised` vector.
   - All 5 refusal windows (`Boundary.stageGuard`, `Entrypoints.invoke`, `Driver.fabric`,
     `MixinWeaver.start`, `MixinWeaver.weave`) observe only refusals raised on the calling thread
     **plus** any refusals explicitly propagated into the calling thread's window at a B1″ blocking
     observed-completion edge (§6.1, **M3, M8**).

---

## 5. Exact JDK 25 thread identity, daemon inheritance, and `commonPool` (B2′, B4, B5, M1, M4, m2, m3, m7)

All JDK 25 facts below were verified on Temurin 25.0.5+8 (Linux, non-root, under `unshare -rn`)
with [`Jdk25ThreadProbe.java`](../../crates/decaf-hotspot/spikes/threads/Jdk25ThreadProbe.java)
across `ActiveProcessorCount = 4, 2, 1`. Verbatim output at 4 CPUs (identical at 2 and 1 CPUs
apart from `procs=2` / `procs=1`):

```text
priority: initial=5 min=1 max=10 iae0=true iae11=true
ueh: newIsGroup=true afterTerm=null setDaemonAfterTermThrew=false
daemonInheritance: childOfDaemonIsDaemon=true
commonPool: name=ForkJoinPool.commonPool-worker-1 daemon=true tccl=jdk.internal.loader.ClassLoaders$AppClassLoader ueh=java.lang.ThreadGroup[java.lang.ThreadGroup[name=InnocuousForkJoinWorkerThreadGroup,maxpri=10]] procs=4
tpeFactorySame=true
```

Additional JDK 25 facts verified on the same build across 4 and 1 CPUs:
- A worker built by `Executors.defaultThreadFactory()` (even when the pool is created on a daemon
  thread) reads `isDaemon() == false` (because `DefaultThreadFactory` explicitly calls
  `t.setDaemon(false)`), whereas a raw `r -> new Thread(r)` factory run on a daemon thread inherits
  `isDaemon() == true`.
- `Thread#toString()` (and `"w:" + t`, `String.valueOf(t)`) formats
  `Thread[#<id>,<name>,<priority>,<group>]` — e.g. `Thread[#23,daemon-creator,5,main]` at 4 CPUs vs
  `Thread[#15,…]` at 1 CPU.
- A real `ForkJoinPool.commonPool()` worker has runtime class
  `java.util.concurrent.ForkJoinWorkerThread$InnocuousForkJoinWorkerThread`, group/UEH
  `InnocuousForkJoinWorkerThreadGroup`, priority `5`, `ForkJoinTask.getPool() ==
  ForkJoinPool.commonPool()`, and pool parallelism `Math.max(1, availableProcessors - 1)` (3 at
  4 CPUs, 1 at 1 CPU).

### 5.1 Daemon flag inheritance, factory-built workers & fail-closed `isDaemon` (B2′a, B4, m8)
- **Why mod-call-site `Action.INIT` alone is not enough (B2′a):** `Action.INIT`
  (`Rewrite.java:229, 288, 615`) only fires where mod bytecode executes `new Thread(...)` or
  `super(...)`. Pool workers created inside `java.base` (`Executors.defaultThreadFactory()`),
  Guava's `ThreadFactoryBuilder` (allowed by `LibraryPolicy.java:134-137, 258-279`), or any
  parent-library factory are constructed outside mod bytecode and started inside
  `ThreadPoolExecutor.addWorker` (not via `ModThreads.start`). Without factory-side registration,
  forcing JVM `setDaemon(true)` makes `t.isDaemon()` wrongly answer `true` where JDK 25 answers
  `false` for every `Executors.newFixedThreadPool(n)` and Guava pool without `.setDaemon(true)`.
- **Exact design:**
  1. **Dispatch-thread registration at session open (m8):** At session open, register the dispatch
     thread itself in `LOGICAL_DAEMON.put(dispatchThread, false)` (matching a real Java `main` /
     `Server thread`), so `Thread.currentThread().isDaemon()` on the dispatch thread answers `false`
     exact with 0 counts.
  2. **Mod call sites (`Thread.<init>` `INIT` hook):** Immediately after construction,
     `ModThreads.onConstruct(Thread t)` records:
     - `Boolean creatorDaemon = LOGICAL_DAEMON.get(Thread.currentThread())`; if `creatorDaemon != null`,
       set `LOGICAL_DAEMON.put(t, creatorDaemon)` (inheriting from the creator's **logical** daemon
       flag). If `creatorDaemon == null` (an unregistered creator, **m8**), leave `t` **unregistered**
       in `LOGICAL_DAEMON` so `t.isDaemon()` counts — never fall back to the JVM flag!
     - `THREAD_TAGS.put(t, currentOriginSet())` (registering `t` as a current-session `NEW` thread
       in the synchronized `WeakHashMap`, **m1, m2, M13**).
  3. **Factory-built workers (`ModThreads.wrapFactory(delegate)`):** Wraps every `ThreadFactory`
     passed to `ThreadPoolExecutor`, `ScheduledThreadPoolExecutor`, `Executors.new*`, and
     `setThreadFactory`:
     - Records the creating thread's logical daemon flag (`LOGICAL_DAEMON.get(creator)`) before
       calling `Thread t = delegate.newThread(r)`.
     - Right after `delegate.newThread(r)` returns — and **before** forcing JVM `t.setDaemon(true)`:
       - **Tagging:** calls `THREAD_TAGS.putIfAbsent(t, poolCreationOriginSet)` so every
         factory-built worker is tagged with `(session_id, attribution_set, origin_stage)`
         (**B2′a, M13, m1**).
       - **Logical daemon snapshot (m8 — generic, zero Guava reflection):**
         - If `t` already has a `LOGICAL_DAEMON` entry (from a mod-side `new Thread` / `setDaemon`
           call inside `delegate`), keep it.
         - Otherwise, if `delegate` is `Executors.defaultThreadFactory()`, OR if `t.isDaemon() ==
           false` (proving `delegate` explicitly cleared any inherited flag), OR if
           `creatorLogical != null && creator.isDaemon() == creatorLogical` (e.g., on the dispatch
           thread where both are `false`, or a logically-daemon worker where both are `true`),
           snapshot `LOGICAL_DAEMON.put(t, t.isDaemon())` **before** forcing JVM `setDaemon(true)`.
           *(This handles `Executors.defaultThreadFactory()` and Guava's `ThreadFactoryBuilder`
           cleanly without any reflection into Guava's anonymous factory!)*
         - Otherwise (an opaque parent-library factory invoked from a forced-daemon worker whose
           logical flag is `false` or unregistered, returning `t.isDaemon() == true` where explicit
           `setDaemon(true)` cannot be distinguished from JVM inheritance): leave `t` **unregistered**
           in `LOGICAL_DAEMON` so `Thread#isDaemon()` **counts** honestly rather than returning a
           wrong `true`!
       - **Non-explicit default name:** do **not** add `t` to `EXPLICIT_NAME` in `wrapFactory`;
         only mod call sites (`Thread.<init>(..., String)` or `Thread#setName`) populate
         `EXPLICIT_NAME`, so JDK/factory default names like `pool-N-thread-M` remain non-explicit
         and count on `getName()`.
       - **Force JVM daemon:** call `t.setDaemon(true)` on the JVM object while `t` is `NEW`.
  4. **`Thread#setDaemon(boolean on)` (`MODEL`):** Matches JDK 25's exact `isAlive()` rule — if
     `t.isAlive()`, throw `new IllegalThreadStateException()` (matching JDK 25, where calling
     `setDaemon` on a `TERMINATED` thread does *not* throw); otherwise update
     `LOGICAL_DAEMON.put(t, on)`. Never clears JVM daemonization on a thread about to start.
  5. **Fail-closed `Thread#isDaemon()` (`MODEL` — B2′a):** Look up `Boolean logical = LOGICAL_DAEMON.get(t)`.
     If present, return `logical` **exact**. If `logical == null` (any unregistered thread, or the
     opaque-library-factory-on-forced-daemon residual above), **`COUNT`** the call — **never** fall
     back to `t.isDaemon()`!

### 5.2 Thread IDs, modelled dispatch-thread name, default names, and `toString` leaks (B4, M4, M11, m11)
- Real HotSpot's `Thread.nextThreadID()`, `Thread-N`, `pool-N-thread-M` (`Executors.DefaultThreadFactory`'s
  static `poolNumber`), and `ForkJoinPool.commonPool-worker-N` / `ForkJoinPool-N-worker-M` depend on
  JVM process history (Decaf's `decaf-handle-reaper`, prior sessions, worker scheduling order).
  Our reproducible constant-pool scan (§8.2) finds 5/198 settled mods referencing `getId`/`threadId`
  and 16/198 referencing `getName` (including 38 direct `Thread.currentThread().getName()` sites
  across 10 mods, notably REI `FileLogger.log`, libjf `PrintStreamLogger.generateMessage`, and
  `fabric-language-kotlin`'s atomicfu trace formatter).
- **Verified real Fabric Loader 0.20.1 dispatch-thread name per phase (m11):**
  Bytecode inspection (`javap -c -p`) of the pinned `fabric-loader-0.20.1.jar`
  (`net.fabricmc.loader.impl.launch.knot.Knot#launch`, `MinecraftGameProvider#launch`,
  `EntrypointPatch#process`, and `Hooks#startServer`/`startClient`) confirms **zero**
  `Thread#setName` calls anywhere in Fabric Loader 0.20.1:
  - **Knot bootstrap, Mixin selection, and `preLaunch` (both sides):** **`"main"`** (`Knot.launch`
    runs directly on the JVM startup thread).
  - **Dedicated server `main` (`ModInitializer`) and `server` (`DedicatedServerModInitializer`)
    entrypoints:** **`"main"`** (`EntrypointPatch`'s 20w22a+ path injects `Hooks.startServer(null,
    null)` directly into `net.minecraft.server.Main.main(String[])` *before* loading
    `server.properties` and *before* `MinecraftServer.spin` spawns the server tick thread).
  - **Dedicated server in-game tick / server events (Stage 4 / Sunrise):** **`"Server thread"`**
    (spawned by `MinecraftServer.spin`; verify against the MC 26.3 server jar's
    `MinecraftServer.spin` bytecode before Stage 4 enables it exact).
  - **Client `main` + `client` entrypoints:** `EntrypointPatch` injects `Hooks.startClient` inside
    `Minecraft.<init>` (after MC's client `Main.main` renames the thread to `"Render thread"`;
    verify against the MC 26.3 client jar's `Main.main` bytecode before answering `"Render thread"`
    exact — `COUNT` on the client dispatch thread until verified).
- **Policy:**
  - `Thread#getId()` and `Thread#threadId()`: change `PASS → COUNT` (JVM-history-dependent).
  - `Thread#getName()`: change `PASS → MODEL`:
    - **Dispatch thread (m11):** Maintain a per-phase `MODELLED_NAME` for the dispatch thread
      (`"main"` during Mixin selection, `preLaunch`, and dedicated-server `main`/`server`
      entrypoints; `"Server thread"` for Stage 4 Sunrise ticks once verified; `COUNT` on client
      entrypoints until `"Render thread"` is verified against MC 26.3 client bytecode). If a mod
      explicitly calls `Thread.currentThread().setName(s)`, record `s` in `EXPLICIT_NAME` and
      restore the phase name on session reset. This keeps REI, libjf, and atomicfu **`ran-clean`**
      with 0 spurious `getName` counts!
    - **Mod threads:** Track explicitly named threads in `EXPLICIT_NAME` (populated by mod call
      sites to `Thread.<init>` overloads taking a `String name` parameter — e.g., `DhThreadFactory`'s
      `"DH-Log Ticker Thread[0]"`, `ArrayBackedEvent`'s `"Fabric event invoker generator"`,
      `PrickleMCFabric`'s `"PrickleMC-Update-Checker"` — and by `Thread#setName(String)` — e.g.,
      `c2me`'s `"c2me-worker-0"`, `"c2me-urgent"`, `"c2me-sched"`). If `t` is in `EXPLICIT_NAME`,
      return `t.getName()` **exact** (0 counts).
    - Otherwise (JVM-assigned `Thread-N`, `pool-N-thread-M`, `ForkJoinPool...-worker-N`, or any
      unmodelled thread), **`COUNT`** the call (never returning a JVM-history-dependent or
      `"decaf-jvm"` name as exact!).
  - **`Thread#toString()` and Stage 3 pool/future `toString()` leaks — counted whenever they run, whatever the caller (M4, M11):**
    - On JDK 25, `Thread#toString()` **always** embeds `#<threadId>` (`Thread[#23,…]` at 4 CPUs vs
      `Thread[#15,…]` at 1 CPU), and leaks through **containers and records** too (`"" + List.of(t)`,
      `Optional.of(t)`, `Map.toString()`, `Arrays.toString(Thread[])`, `StringJoiner`, record
      `ObjectMethods` `toString`, `String.format("%s", t)`).
    - From Stage 3 onward, live pools and futures also expose timing-dependent `toString()` state:
      - `ThreadPoolExecutor#toString()` embeds live pool size, active threads, queued tasks, and
        completed task count;
      - `ForkJoinPool#toString()` embeds live steals, running, and active counts;
      - `CompletableFuture#toString()` and `FutureTask#toString()` embed live `[Not completed]` /
        `[Completed normally]` (a poll in disguise under **B1″**!).
    - **Uniform fix — count whenever the JDK `toString()` actually executes (M11):**
      - Because Decaf creates its embedded HotSpot JVM directly via `JNI_CreateJavaVM`
        (`crates/decaf-hotspot/src/vm.rs`), install a tiny 5-method JVMTI `ClassFileLoadHook` (or
        built-in retransformer) that inserts a one-line active-session hook `ModThreads.onJdkToString(key)`
        at the entry of:
        - **Stage 1:** `java/lang/Thread#toString()Ljava/lang/String;`
        - **Stage 3:** `java/util/concurrent/ThreadPoolExecutor#toString()`,
          `java/util/concurrent/ForkJoinPool#toString()`,
          `java/util/concurrent/CompletableFuture#toString()`, and
          `java/util/concurrent/FutureTask#toString()`.
      - When `ModThreads.onJdkToString(key)` runs on a dispatch or supervised `ModWorker` thread
        inside an active session (and not inside Decaf's own trusted logging/diagnostic code), it
        records a `Boundary.count(key)`!
      - **Why this is both simplest and completely airtight:**
        1. It catches **100% of callers** — direct calls, `"x" + t`, `String.valueOf`,
           `StringBuilder#append`, `List.of(t)`, `Map`, `Optional.of(t)`, `Arrays.toString`,
           `StringJoiner`, record `ObjectMethods`, `String.format`, and parent libraries!
        2. A mod `Thread` / `Executor` / `Future` subclass that **overrides `toString()`** without
           calling `super.toString()` never invokes the JDK `toString()` and stays exact
           automatically!
        3. For `CompletableFuture#toString()` and `FutureTask#toString()`: on a future already
           observed complete through a B1″ blocking edge, the `[Completed ...]` suffix is
           deterministic (though counting all 4 pool/future `toString()`s unconditionally — or
           gating `CompletableFuture`/`FutureTask` on `!blockingObserved` — is explicit and simple;
           counting unconditionally on `ThreadPoolExecutor` and `ForkJoinPool` is always required
           because pool counters stay live).
        4. Zero static `makeConcatWithConstants` `Thread`-operand sites exist in the 200-mod
           realpack, so over-count is negligible.

### 5.3 `Thread#setPriority`, `getPriority`, and `DhThreadFactory` audit (M1, m2, m5)
Complete `javap -c` inspection of `DhThreadFactory#newThread` (`DistantHorizons-3.4.0-26.3-fabric-neoforge.jar`)
shows every `Thread` call made when `DhLogger.<clinit>` executes `TICKER_THREAD.execute(DhLogger::runTickerLoop)`:
1. `new Thread(runnable, threadName + "[" + (threadCount++) + "]")` (explicit name `"DH-Log Ticker Thread[0]"`)
2. `t.setPriority(this.priority)` (`priority = 5`)
3. `t.setDaemon(this.isDaemon)` (`isDaemon = true`)

On Linux non-root JDK 25, `Thread#setPriority(int)` validates `1 <= p <= 10` (throwing
`IllegalArgumentException` outside bounds), clamps to `getThreadGroup().getMaxPriority()`, and
stores the exact Java integer returned by `getPriority()` (`Jdk25ThreadProbe` confirmed
`initial=5 min=1 max=10 iae0=true iae11=true`). The OS ignores nice values for non-root, so the
Java-observable behavior is 100% deterministic and identical on Linux!

- **Definition — "current-session `ModThreads` thread" (m2):** Any `Thread` present in
  `THREAD_TAGS` with `tag.sessionId == activeSessionId`, **including `Thread.State.NEW` (constructed
  at `Thread.<init>` or `ModThreads.wrapFactory` but not yet started)**. This is essential because
  `DhThreadFactory#newThread` calls `setPriority(5)` and `setDaemon(true)` while the thread is still
  `NEW`, before `ThreadPoolExecutor` starts it.
- **Policy for `Thread` metadata & factory methods (M1, m2, m5):**
  - `Thread#setPriority(int)` / `Thread#getPriority()`: **`GUARD`** — run the exact JDK method
    when the target is `Thread.currentThread()` or a current-session `ModThreads` thread (including
    `NEW` threads, **m2**); refuse on `decaf-handle-reaper` or JVM threads. (Restore dispatch thread
    priority to `NORM_PRIORITY` at session open.)
  - `Thread#setUncaughtExceptionHandler` / `getUncaughtExceptionHandler`: **`MODEL`** via
    `ModThreads` — store the mod's handler in a weak map while keeping Decaf's wrapper installed on
    the JVM thread; `getUncaughtExceptionHandler()` returns the mod's handler if set, else `null`
    after termination, else on a `COMMON_POOL_WORKER` **`COUNT`s** (§5.4, **B2′b**, where JDK 25
    returns package-private `InnocuousForkJoinWorkerThreadGroup`), else returns `t.getThreadGroup()`
    (matching `Jdk25ThreadProbe`: `newIsGroup=true afterTerm=null`).
  - `ThreadPoolExecutor#getThreadFactory()` (and `ScheduledThreadPoolExecutor#getThreadFactory()`):
    **`MODEL`** — return the **mod's original `ThreadFactory`** (unwrapped from `ModThreads.wrapFactory`),
    matching `Jdk25ThreadProbe`: `tpeFactorySame=true`.
  - `Thread#getState()`: **`PASS`** (exact `Thread.State`, same visibility class as already-passing
    `isAlive()`).
  - `Thread#getThreadGroup()`: stays **`COUNT`** (`ThreadGroup` itself stays `REFUSE`).
  - `LockSupport#park*` / `unpark`: `park*` exact on mod threads (`PASS`/`GUARD` with launch-bound
    awareness); `unpark(Thread)` `GUARD`ed to current-session `ModThreads` threads or
    `Thread.currentThread()` (never unparking `decaf-handle-reaper` or JVM threads).

### 5.4 `ForkJoinPool.commonPool()` substitute and complete real-`commonPool` enumeration (B2′b, B5, m3)
- **`wrapFactory` MUST NOT override TCCL:** Real Java inherits the creating thread's TCCL inside
  `Thread.<init>` (verified in Spike 1). `ModThreads.wrapFactory(delegate)` calls
  `delegate.newThread(r)` and leaves whatever TCCL `Thread.<init>` inherited or `delegate` set
  completely untouched.
- **Per-launch `commonPool` substitute for `CompletableFuture.*Async(fn)` (no-executor overloads) (B2′b, B5):**
  - On real JDK 25 (verified across 4, 2, and 1 CPUs), `CompletableFuture.runAsync(r)` /
    `supplyAsync(s)` runs on a worker with:
    - class: `ForkJoinWorkerThread$InnocuousForkJoinWorkerThread` (package-private in `java.base`,
      cannot be instantiated outside `java.base`);
    - group & UEH: `InnocuousForkJoinWorkerThreadGroup` (priority `5`);
    - TCCL: `jdk.internal.loader.ClassLoaders$AppClassLoader`;
    - pool identity: `ForkJoinTask.getPool() == ForkJoinPool.commonPool()`;
    - parallelism: `Math.max(1, availableProcessors - 1)` (3 at 4 CPUs, 1 at 1 CPU).
  - **Honest per-launch substitute (`ModThreads.launchCommonPool()`):**
    1. **Parallelism from Decaf's modelled processor count (B2′b):** Construct a per-launch
       `ForkJoinPool` with parallelism **`Math.max(1, modelledAvailableProcessors() - 1)`**, using
       Decaf's modelled `Runtime#availableProcessors()` (`Policy.java:151`) — **never** the host's
       physical CPU count (so a starvation-shaped mod where task A waits on task B behaves
       identically on 1-core and 16-core hosts).
    2. **Worker subclass & `instanceof` / `getClass()` / stack-frame honesty (B2′b, m9):** Use a
       custom `ForkJoinWorkerThreadFactory` returning a private subclass
       `ModThreads.CommonPoolWorker extends ForkJoinWorkerThread` (marked `COMMON_POOL_WORKER`,
       registered with `LOGICAL_DAEMON = true` and priority `5`, named
       `ForkJoinPool.commonPool-worker-N` as a non-explicit name):
       - **`CommonPoolWorker` MUST NOT override `run`, `onStart`, or `onTermination` (m9):**
         because `Thread#getStackTrace()` is `PASS` (`Policy.java:163`), overriding those methods
         would leak `decaf.rt.sandbox.ModThreads$CommonPoolWorker` frames into stack traces. (Note
         the existing stack-frame residue: function wrappers in `ModThreads` still appear in stack
         traces, matching the existing dispatch-thread `decaf.rt` stack-frame residue.)
       - `t instanceof ForkJoinWorkerThread` answers **`true`** (exact match with JDK 25).
       - `t.getClass()` is already intercepted at every mod call site and `Object::getClass` method
         reference by `FileStreams.jdkClass` / `FileStreams.classOf` (`Rewrite.java:255-261, 281-286`):
         extend that hook so `CommonPoolWorker.class` **`COUNT`s** `java/lang/Object#getClass()Ljava/lang/Class;`
         instead of leaking `ModThreads$CommonPoolWorker.class` (zero new bytecode rewrite sites!).
         *(Narrow residual: `Class#isInstance`/`cast` against `InnocuousForkJoinWorkerThread` is
         already unreachable because `Class.forName` is gated.)*
    3. **UEH honesty (B2′b):** On any `COMMON_POOL_WORKER` thread with no mod-installed UEH while
       alive, `Thread#getUncaughtExceptionHandler()` **`COUNT`s** (never returning our substitute's
       non-innocuous `ThreadGroup` where JDK 25 returns `InnocuousForkJoinWorkerThreadGroup`;
       returns a mod-set handler or `null` after termination exact).
    4. **TCCL & name honesty (B5):** On any `COMMON_POOL_WORKER` thread,
       `Thread#getContextClassLoader()` **`COUNT`s** (never falsely returning `FabricClassLoader`,
       and never exposing Decaf's `AppClassLoader`), and `Thread#getName()` **`COUNT`s** per §5.2.
    5. **`ForkJoinWorkerThread#getPool()` / `getPoolIndex()` & `ForkJoinTask#getPool()` (B2′b, m9):**
       `ForkJoinTask` and `ForkJoinPool` members already stay **`COUNT`** (`Policy.java:176-180`),
       **but** `java/util/concurrent/ForkJoinWorkerThread` is NOT in `Policy.java:176-180` and
       currently reaches `Audited.purePackage` (`PASS`)! Stage 3 must add
       `java/util/concurrent/ForkJoinWorkerThread` (`getPool`, `getPoolIndex`) to `Policy.java` as
       **`MODEL`/`COUNT` on `COMMON_POOL_WORKER`** so `((ForkJoinWorkerThread) Thread.currentThread()).getPool()`
       never leaks the substitute pool reference (identity, `hashCode`, `Executor` guard, or
       `toString`) where JDK 25 returns `ForkJoinPool.commonPool()`.
- **Complete enumeration of `java.base` paths that reach the REAL `ForkJoinPool.commonPool()` (m3):**

| `java.base` API reaching real `commonPool()` | Stage 3 policy | Reason |
|---|---|---|
| `CompletableFuture#runAsync(Runnable)`, `supplyAsync(Supplier)`, `*Async` without `Executor` | `MODEL` → `ModThreads.launchCommonPool()` | Intercepted at mod call site; never touches real `commonPool()`. |
| `CompletableFuture#orTimeout`, `completeOnTimeout`, `delayedExecutor` | **Stays `COUNT`** | JDK 25's `CompletableFuture.Delayer` uses a JVM-global `ScheduledThreadPoolExecutor` + `ForkJoinPool.commonPool()`; call-site redirect cannot stop internal scheduling. |
| `ForkJoinTask#fork`, `invoke`, `invokeAll`, `getPool` (and all `ForkJoinPool`/`ForkJoinTask` members) | **Stays `COUNT`** (`Policy.java:176-180`) | Calls `ForkJoinPool.commonPool()` internally inside `java.base` or exposes pool identity. |
| `Collection#parallelStream()`, `Stream#parallel()` | **Already `MODEL`** (`Policy.java:499-500, 526-527`) | Already modelled sequentially by `ParallelStreams.java`; never touches `commonPool()`. |
| `Arrays#parallel*` (`parallelSort`, `parallelPrefix`, `parallelSetAll`) | **Already `COUNT`** (`Policy.java:498`) | Uses `ForkJoinPool.commonPool()` internally; already blocked. |
| `ConcurrentHashMap` bulk parallel ops (`forEach*`, `search*`, `reduce*` taking `long parallelismThreshold`) | **Stage 3: `PASS → MODEL`/`COUNT`** | Currently `PASS` via `Audited.purePackage` (`Audited.java:53`) and dispatches onto real `commonPool()` when `parallelismThreshold < Long.MAX_VALUE`! Change to **`COUNT`** whenever `parallelismThreshold < Long.MAX_VALUE` (passing `Long.MAX_VALUE` through sequentially so real `commonPool()` is never reached). |
| `Executors#newWorkStealingPool` | `MODEL` → supervised per-launch `ForkJoinPool` | Constructed with `ModThreads.wrapForkJoinFactory(...)` (sized from modelled `availableProcessors()`); never touches `commonPool()`. |
| `Executors#newVirtualThreadPerTaskExecutor` | **Stays `COUNT`** (deferred to Stage 4) | Runs on JVM-global `ForkJoinPool` virtual-thread carrier pool. |
| Non-async `CompletableFuture` dependents (`thenApply`, `thenRun`) | Safe once no mod task enters real `commonPool()` | Only run on whichever thread completes the stage (dispatch or supervised worker). |

---

## 6. Per-thread `MixinWeaver` counters, per-task HB propagation & worker class-loading natives (B6, B7, M3)

### 6.1 Preserving the per-thread `MixinWeaver` counter invariant & per-task HB propagation (B6, M3)
`MixinWeaver.java:435-440` explicitly states:

> *"Each is per thread, so another thread's counts do not mark this thread's selection or weave."*

- **`FabricClassLoader.COUNTED_LOADS` (`FabricClassLoader.java:140`) and `MixinWeaver.OWN_COUNTS`
  (`MixinWeaver.java:433`) MUST remain `ThreadLocal<long[]>`!** Replacing `COUNTED_LOADS` with a
  shared `AtomicLong` would cause `selectionCounted` (`MixinWeaver.java:256`) and `uncertain`
  (`MixinWeaver.java:494`) to vary non-deterministically depending on when a background worker loads
  a class.
- **Fixing the hidden global bug in `Counted.total()` (`crates/decaf-hotspot/src/mixin/mod.rs:50-53`):**
  - Today, `Counted.total()` calls `bridge::with(|s| s.unknown_count() as i64)`. That has **two**
    bugs once workers exist:
    1. It reads the **global** `unknown_count()`, violating `MixinWeaver.java:438`'s per-thread
       invariant!
    2. It calls `bridge::with(...)`, which **panics** on `Err(WrongThread)` — and
       `native::boundary` (`src/native.rs:27-46`) turns that panic into an **uncounted
       `InternalError("panic in Decaf JNI native")`**, which a mod `catch (Throwable)` swallows!
  - **Fix (Stage 0 + Stage 1/3):**
    1. Track a per-thread counted-call total (`THREAD_COUNTED_CALLS: Cell<u64>` in Rust, mirrored
       into `SessionLedger.thread_counted`), incremented whenever that thread counts a call.
    2. Change `counted_total` to use non-panicking `bridge::try_with_thread_counted` (admitting both
       `Dispatch` and `ModWorker(session_id)`, returning that thread's own count, and rejecting any
       stale/outside thread with a **counted refusal**, never an `InternalError` panic!).
    3. **Function-wrapped per-task snapshot HB propagation of BOTH counts AND refusals on blocking edges (B1″, M3, M8):**
       - **Unit is per-task, NOT per-worker-thread:** A pooled worker executes many tasks over its
         lifetime; merging the worker thread's running total at `Future#get()` would bleed counts
         from *later* tasks depending on timing. Instead, every wrapped mod function captures a
         delta snapshot `TaskOutcome(counted_calls: u64, refusals: Vec<String>)` (`counted_end -
         counted_start` and the refusals raised during that task).
       - **Publication point — wrap the mod's function, NOT the executor `Runnable` (M8):**
         Wrapping at the executor-`Runnable` layer (`CompletableFuture$AsyncSupply`) races with
         observers: `cf.join()` / `get()` can return *before* the executor wrapper's epilogue stores
         `TaskOutcome` (probe-confirmed: `join() == 1` with `epilogueDoneAtObservation == false`).
         - **Standard submissions & dependent stages:** Wrap the mod's `Supplier`/`Runnable`/
           `Callable`/`Function`/`Consumer`/`BiFunction`/`BiConsumer` **itself** at every submission
           and dependent-stage call site (`*Async`, `submit`, `execute(Runnable)`, `schedule*`,
           `thenApply`/`thenRun`/`thenAccept`/`handle`/`whenComplete`). The function wrapper stores
           `TaskOutcome` in `finally` **before returning to `java.base`**, so `java.base` completes
           the `CompletableFuture`/`FutureTask` only *after* `TaskOutcome` is published! Every
           dependent stage gets its own wrapper, its own `TaskOutcome`, and the registering thread's
           attribution set (§4.3).
         - **Opaque mod-built `FutureTask` passed to `execute(Runnable)` (M8):** When the inner
           callable is unreachable, the executor wrapper signals a tiny `epilogueDone` latch right
           after publishing `TaskOutcome`, and blocking `Future#get()` on that future awaits
           `epilogueDone` before merging (the epilogue runs zero mod code, so the wait is bounded).
         - **Raw `Thread` subclasses overriding `run()` (M8):** These have no wrapper; their outcome
           is read directly from Rust's per-thread `ledger.thread_counted[t]` and
           `ledger.thread_refusals[t]` *after* `Thread#join()` returns (exact by JMM happens-before:
           thread termination happens-before `join()` returns).
       - **ONLY blocking observed-completion edges propagate counts & refusals (B1″):**
         Non-blocking polls (`isDone()`, `state()`, `getNow()`, `resultNow()`, `exceptionNow()`,
         `isCompletedExceptionally()`, `isCancelled()`) are **NOT** propagation edges and
         **`COUNT` once per unobserved future** (§4.1). Only **blocking** edges merge `TaskOutcome`
         into the observing thread's `THREAD_COUNTED_CALLS` and `SessionLedger.thread_refusals[observer]`
         (deduplicated per `(task_id, observer_thread)`):
         - `Thread#join()` (or timed `join(millis[, nanos])` returning completion);
         - `Future#get()` / `CompletableFuture#join()` (or timed `get(timeout, unit)` returning
           completion);
         - `ExecutorService#awaitTermination(timeout, unit)` returning `true` (merging all tasks
           completed in that pool);
         - `CountDownLatch#await()` (or timed `await` returning `true`, merging `TaskOutcome`s of
           tasks that called `countDown()` on that latch);
         - Non-async dependent `CompletableFuture` stages (`thenApply`, `thenRun`, `thenAccept`,
           `handle`, `whenComplete`) running on the dispatch thread (merging the upstream stage's
           already-published `TaskOutcome` before running the dependent).
       - **Why refusals must ride the same edges (M3):** `MixinWeaver.start` fails selection on any
         refusal in its per-thread window (`MixinWeaver.java:240-247`), because Mixin's
         `PluginHandle` swallows exceptions. With per-thread refusal windows (§4.3), a Mixin plugin
         that joins a failing worker and catches `ExecutionException(Refused)` would otherwise leave
         selection standing on a guess (attribution alone fails the worker's mod, not selection).
         Merging `TaskOutcome.refusals` into the joiner's window fails selection honestly.
       - **Residual stated plainly (untracked volatile/CAS edges):** Counts and refusals can
         **never escape the session** (`SessionLedger` marks the session non-clean regardless).
         However, if a Mixin plugin observes a worker's counted primitive result purely through an
         untracked `volatile` or CAS field without any of the blocking edges above, `selectionCounted`
         / `uncertain` on other mods' weaves may miss it (session non-clean, per-mod results of
         other mods may be affected).

### 6.2 Every JNI native reachable from class definition, weaving, and linking on a worker (B7)

Pure mod code still triggers class loading, Mixin weaving, and `invokedynamic` call-site linking on
worker threads. Every native reachable on that path has an explicit decision:

| Native | Reachable from worker via | Current behavior on worker | Designed behavior (`ModWorker(session_id)`) |
|---|---|---|---|
| `Counted#total()` (`src/mixin/mod.rs:50`) | `MixinWeaver.weave` (`:472`) | **BUG:** `bridge::with` panics → uncounted `InternalError` | **Admit `ModWorker`** (returns calling thread's per-thread count; stale/outside → counted refusal, never panic). |
| `Boundary#refusalCount()` / `refusalAt(I)` (`src/sandbox.rs:218-232`) | `MixinWeaver.weave` (`:471, 477`) | `WrongThread` refusal (every woven class load fails!) | **Admit `ModWorker`** using **per-thread** refusal window in `SessionLedger.thread_refusals`. |
| `Boundary#logRefusal` / `logRaised` (`src/sandbox.rs:176-190`) | `new Refused(...)` anywhere | Appends to global `state.raised` / `refusals` (or drops if closed) | **Admit `ModWorker`**, routing by thread's `session_id` into `SessionLedger` (per-thread window + attributed off-thread refusal list + durable late-event record). |
| `Boundary#jdkDataClasses`, `lineSourceClasses`, `optionAllowed` (`src/sandbox.rs:108-174`) | `Boundary.operandTier` / `optionsAllowed` | Pure static Rust tables (thread-free) | **Already safe (`PASS` on all threads).** |
| `Bridge#isShim`, `Carriers` natives (`ACTIVE_FACTS`) | `ModClassLoader` rewriting & `ShimFields` | Protected by `ACTIVE_FACTS` `Mutex` (thread-free) | **Already safe (`PASS` on all threads).** |
| `Boundary#model` (files), `io`, `count`, `writeConsole` (`src/sandbox.rs:247-600`) | Rewritten JDK file / counted / console sites | `WrongThread` refusal | **Admit `ModWorker`**, serialized on `STATE.lock()`, following §7 file-epoch rules and `SessionLedger` attribution. |
| `Bridge#linkVirtual`, `declaredRoute`, `alias` (`SymbolicCall.java:105-107, 332`, `Bridge.java:35`) | Linking an `invokedynamic` or shim call site on a worker | `WrongThread` refusal | **Remains `Dispatch`-only (`Fail::OffThreadBridge`)** — refuses cleanly at link time, attributed to worker's `(session_id, mod_id)` in `SessionLedger`, never panicking into `InternalError`. |
| `Bridge#call`, `invoke0..3`, `object0..3`, `getStatic`, `getField`, `bindHandle`, `bindReceiver` | Calling any game/loader shim from a worker | `WrongThread` refusal | **Remains `Dispatch`-only (`Fail::OffThreadBridge`)** — gated *before* touching `Bridge.LOOKUP` or `Bridge.IDS`/`OBJECTS`/`FREE`. |

### 6.3 Mixin thread safety — no extra weaver lock (M3)
In the pinned `sponge-mixin-0.17.5+mixin.0.8.7`, `MixinTransformer.{transformClass, couldTransformClass, generateClass}`
and `MixinProcessor.applyMixins` are already `synchronized`, and `MixinWeaver` already synchronizes
its own counters (`MixinWeaver.java:279, 407, 427, 480, 488, 499, 535, 631`).

Adding a broad `ReentrantLock` around `MixinWeaver.start()` would hold a lock across arbitrary
plugin code (`DhLogger.<clinit>`), creating a **class-init-lock ↔ weaver-lock deadlock** that real
Fabric does not have. We therefore **do NOT add a weaver lock**. Instead, Stage 0 publishes the
plain fields read by `weave()` with `volatile` (`failure`, `started`, `selectionCounted` are
already `volatile` at `MixinWeaver.java:73, 79, 84`; make `selectedRead` `volatile` as well, and
ensure `candidates` / `configs.keptBy` reads in `reselect()` stay inside `synchronized (this)`).

---

## 7. File-epoch interaction, honesty vs. determinism, and `STATE` lock order (M1, M4, m5)

### 7.1 Separating honesty from determinism (M4)
Two distinct properties govern cross-thread file-model operations:

- **Honesty:** Every answer served by the VFS model must be **a legal JDK 25 execution outcome**.
  Because every `Boundary.model` (file) and `Boundary.io` call serializes on `STATE.lock()`, the
  VFS has a single total linear order; any read or write served in that order is a legal real-Java
  interleaving (and `sandbox.md` rule 4 already counts any call on a path held open by a stream).
- **Determinism:** Even when an answer is legal for *one* interleaving, an unsynchronized write on
  one thread racing a read on another can return different legal answers across machines or runs.

### 7.2 Formal File-Epoch Rules (E1–E5 — M1)

Maintain a monotonic VFS sequence counter `vfs_seq: u64` (incremented under `STATE.lock()` on every
VFS mutation), per-path `last_write_seq[path]`, and per-thread/per-task `start_seq` captured under
`STATE.lock()` at `Thread#start` or task `execute`/`submit`/`*Async` (the free start/submit
happens-before edge):

| Rule | Operation | File-epoch effect | Justification (Honesty vs Determinism) |
|---|---|---|---|
| **E1** | Starting a supervised thread (`Thread#start`, `ThreadPoolExecutor#execute`/`submit`, `CompletableFuture#*Async`) with zero file ops | **Clean** | *Honesty & Determinism:* no VFS state touched (`DhLogger`, `c2me`, `ArrayBackedEvent` leave epoch clean). |
| **E2** | `ModWorker` performs a read-only VFS call (`io_epoch::read_only_file_member`) or `JarRoots` zip read | **Order-free, observation-keyed & count-symmetric rule (M1, M10):** Clean **iff** `last_write_seq[P] <= worker_or_task.start_seq` AND no dispatch write touches `P` before the worker/task is ordered before the write by a **B1″ blocking observed-completion edge**. On conflict in **either** order: answer the worker's read exact, **record `hotspot: concurrent file access (<path>, <mod>)`**, AND **set the file epoch**! | *Honesty:* linearizable under `STATE.lock()` (answering exact in both orders is a legal JDK interleaving). *Determinism (M10):* Keying on blocking observed completion — never on thread liveness — removes fast/slow termination races. Recording a deterministic conflict count *and* setting the epoch in **both** worker-reads-first and dispatch-writes-first orders guarantees both orders produce the exact same conflict count and non-clean verdict even if nothing reads VFS afterwards. |
| **E3** | `ModWorker` performs **any VFS mutation** (write, create, mkdir, delete, move, copy, or write-open) | **Sets epoch** (`io_set_epoch`) under `STATE.lock()` | *Determinism choice (not an honesty violation):* linearizable under `STATE.lock()` would still be a legal JDK outcome, but without happens-before tracking between the worker and dispatch thread, later dispatch reads would depend on OS scheduling. Setting the epoch forces subsequent VFS calls to count cleanly rather than vary across runs. |
| **E4** | `ModWorker` hits any counted call not on `io_epoch::file_inert_tier` at its `OperandTier` | **Sets global epoch** (`io_set_epoch`) under `STATE.lock()` and records which mod's worker set it | *Honesty (with explicit schedule-dependent residue — M1):* global taint is the only honest choice, because untracked HB edges (volatile/CAS/concurrent collections) mean serving pre-write answers is not provably legal. **Residue stated plainly:** if a concurrent worker makes a non-inert counted call during selection or entrypoints, the session is always non-clean (count is in `SessionLedger`), *but* which later mods hit the tainted epoch (per-mod refusal / greedy keep-set) can vary by schedule across machines. On today's realpack neither DH nor c2me makes any counted call during Mixin selection once Stage 3 lands. |
| **E5** | `files_snapshot` / `restore_files` (`loader/fabric.rs:1144-1156`) | **Clean (pre-JVM)** | Runs in the Rust interpreter before HotSpot starts `ModClassLoader`; no HotSpot mod threads can exist yet. |

### 7.3 `STATE` lock-order invariant (M4)
`STATE` (`Locked<State>` in `bridge/mod.rs:269-310`) is a non-reentrant spin-then-park mutex. If a
worker thread acquired `STATE` and then made a JNI upcall that blocked on a JVM monitor or class
initialization lock held by the dispatch thread (which in turn waited on `STATE`), the JVM would
deadlock.

**Lock-order invariant (enforced in Stage 2):**
> **No native holding `STATE` may invoke any JNI method that can run Java code, trigger class
> loading/initialization, or acquire a JVM monitor.**
> Every `sandbox.rs` native admitted for `ModWorker` (`model`, `io`, `count`, `write_console`) must
> extract all JNI strings/arrays *before* locking `STATE`, execute pure Rust logic while holding
> `STATE`, and allocate/populate Java return objects *after* dropping the `STATE` guard.
> (Verified in current `sandbox.rs:258-600`: `count`, `model`, `io`, and `write_console` already
> follow this extract → lock → release → marshal pattern.)

### 7.4 In-flight worker native drain before `Vm::destroy_bounded` (m5)
Spike 1 proved `DestroyJavaVM()` does not wait for parked daemon threads. However, if a daemon
worker thread is **currently inside a Rust JNI native holding `STATE`** when `DestroyJavaVM()`
runs, HotSpot blocks the thread on return to Java and `STATE` remains locked for the rest of the
process.

**Mitigation:** Maintain an atomic counter `IN_FLIGHT_WORKER_NATIVES: AtomicUsize` incremented on
entry to every `ModWorker`-admitted native (with an RAII drop guard) *after* checking
`LIFECYCLE == ACTIVE`. After `close_with_host` flips `LIFECYCLE` to `STARTING_OR_CLOSING`,
`ModThreads.teardown` spins/waits (bounded, e.g., 250 ms) until `IN_FLIGHT_WORKER_NATIVES == 0`
before `Vm::destroy_bounded` can run. **On drain timeout (m5):** if `IN_FLIGHT_WORKER_NATIVES` is
still non-zero after the bound, `Vm::destroy_bounded` **must refuse to call `DestroyJavaVM()`**
(returning an explicit drain-timeout error and leaving the JVM for process exit) — never calling
`DestroyJavaVM()` while `STATE` may be held.

### 7.5 Empirical `all-198` Mixin-selection epoch chain (Spike 2, `2c8a424b8`)

Instrumenting `io_epoch::trace_epoch` after `host.restore_files(files_before_plugins)` on
`2c8a424b8` yielded the exact first JVM-phase epoch tainter for `base192` and each of the 6 dropped
mods:

| Launch | Passed Mixin selection? | First JVM-phase epoch tainter (after `restore_files`) | Failure during Mixin selection |
|---|---|---|---|
| `base192` (192 kept mods) | **Yes** (boots cleanly) | `java/util/Properties#store(OutputStream, String)` (post-Mixin, during entrypoints) | None — Mixin selection completes with clean epoch |
| `base192 + distanthorizons` | No | **`java/util/concurrent/ThreadPoolExecutor#execute(Runnable)`** (`DhLogger.<clinit>`, followed by `DhThreadFactory` calling `Thread#setPriority(int)` once `execute` runs!) | Kiwi `File#listFiles(FileFilter)` refused |
| `base192 + c2me-fabric` | No | **`io/netty/util/internal/PlatformDependent#isWindows()Z`** (precedes `Thread#start()` ×3) | Kiwi `File#listFiles(FileFilter)` refused |
| `base192 + vmp-fabric` | No | `java/util/Properties#store(OutputStream, String)` | `Files#newOutputStream` refused (and `LogManager#getContext(false)`) |
| `base192 + servercore` | No | (direct refusal) | `FileChannel#open` refused |
| `base192 + do-a-barrel-roll` | No | `org/spongepowered/asm/service/IMixinService#getLogger(String)` | `Files#newInputStream` → `InputStream#read([B)I` refused |
| `base192 + zfastnoise` | No | `java/util/Properties#store(OutputStream, String)` | `Files#newInputStream` → `InputStream#read([BII)I` refused |
| `all-198` | No | `io/netty/util/internal/PlatformDependent#isWindows()Z` (from `c2me-fabric`, before `distanthorizons`) | Kiwi `File#listFiles(FileFilter)` refused |

**Honest DH & c2me expectations (M1, M7, m5):**
- With both `ThreadPoolExecutor#execute` AND `Thread#setPriority` exact (Stage 3),
  `base192 + distanthorizons` **passes Mixin selection** (clearing Kiwi's refusal and allowing
  entrypoints to run; DH's own `server` entrypoint still refuses later on the unrelated
  `dhcomgithubluben/zstd/Zstd#native member` JNI refusal, so `distanthorizons` does not boot
  cleanly yet).
- Because `DhLogger` and `c2me`'s workers never terminate and are never joined, **any pack
  containing `distanthorizons` or `c2me-fabric` is permanently non-clean** (deterministic
  `outlived session` / `not joined` count, **M7**). Stage 3's payoff is keeping the **file epoch
  clean** so Kiwi passes Mixin selection and DH passes Mixin selection.
- For `base192 + c2me-fabric`, clearing `Thread#start()` ×3 is necessary but not sufficient alone:
  `PlatformDependent#{isWindows, isJ9Jvm, newMpscQueue}`, `Runtime#maxMemory` (`calls-r3`), and
  `System#setProperty` (`c2me-fabric-opts-natives-math`) also taint or refuse during Mixin selection.

---

## 8. Measured counts in `settled-198` and `realpack-200` (M5)

All measurements below were run on `origin/hotspot` (`2c8a424b8`) in an agentbox `standard-4`
sandbox (`--snapshot decaf-dev`) under `unshare -rn`, `DECAF_JVM_PROFILE=lowmem`, pinned shims
`70d9b323f`, and the 200 Modrinth Fabric 26.3 jars (`realpack.manifest.json`, of which 198 are in
`settle.json`, excluding `krypton` and `justenoughbreeding`).

### 8.1 Dynamic runtime thread/concurrency counts (213 per-mod delta launches + pack launches)

| Counted member | `realpack-200` per-mod delta | `settled-198` per-mod delta | `all-198` (up to refusal) | `base192` (booted) | Triggering mod(s) & phase | Effect after Stage 3 |
|---|---:|---:|---:|---:|---|---|
| `java/lang/Thread#start()V` | 3 | 3 | 3 | 0 | `c2me-fabric` (Mixin selection) | Start count cleared (file epoch stays clean); replaced by deterministic `outlived session` count at window end (**pack permanently non-clean — M7**) |
| `java/util/concurrent/ThreadPoolExecutor#execute(Ljava/lang/Runnable;)V` | 2 | 2 | 2 | 0 | `distanthorizons` (Mixin selection) | Start count cleared alongside `setPriority` (file epoch stays clean, unblocking Kiwi); replaced by deterministic `outlived session` count at window end (**pack permanently non-clean — M7**) |
| `java/util/concurrent/CompletableFuture#runAsync(Ljava/lang/Runnable;Ljava/util/concurrent/Executor;)Ljava/util/concurrent/CompletableFuture;` | 2 | 2 | 0 | 2 | `cicada` (1), `prickle` (1) (entrypoints; both refuse on placeholder today) | `CompletableFuture` count replaced by deterministic `not joined` count (B1′); **both mods remain failed** via §4.3 dispatch-context off-thread attribution (`cicada` → `FabricLoader.getEntrypoints`; `prickle` → `DetectedVersion` + `URL#openConnection`) |
| `java/util/concurrent/CompletableFuture#supplyAsync(Ljava/util/function/Supplier;)Ljava/util/concurrent/CompletableFuture;` | 1 | 1 | 0 | 1 | `better-stats` (1) (entrypoint; refuses on placeholder today) | `CompletableFuture` count cleared via `launchCommonPool()` (replaced by deterministic `not joined` count, and pre-blocking `state()` poll counts once per future per **B1″**); worker hits `DatagramSocket` / `NetworkInterface` counts attributed to `better-stats` |
| *(Game-model key, not JDK threads)* `net/minecraft/util/Util#backgroundExecutor()Lnet/minecraft/TracingExecutor;` | 1 | 1 | 0 | 1 | `base192` entrypoint | Owned by game-models lane |

**Total dynamic JDK thread/async counts on `2c8a424b8`:** **8 calls across 4 members in 5 settled
mods**, plus **3 bridge refusals** (`cicada`, `prickle`, `better-stats`). Note (**M7**): every one
of those 8 dynamic counts is **replaced** by a deterministic unjoined/outlived count (no pack
containing `distanthorizons` or `c2me-fabric` can ever read `ran-clean`); Stage 3's payoff is
keeping the **file epoch clean** during Mixin selection so Kiwi and DH pass selection.

### 8.2 Reproducible static bytecode constant-pool surface (M5)

Generated directly by [`crates/decaf-hotspot/spikes/threads/scan_realpack_threads.py`](../../crates/decaf-hotspot/spikes/threads/scan_realpack_threads.py)
parsing binary JVM constant pools (`CONSTANT_Methodref`, `CONSTANT_InterfaceMethodref`,
`CONSTANT_Class`, plus intra-jar `Thread`-subclass resolution) across all 200 jars and their nested
`META-INF/jars/*.jar` archives. Each cell is the number of **distinct mods** (out of 200 realpack /
198 settled) referencing that symbol:

| Constant-pool reference (`Methodref` / `InterfaceMethodref` / `Class`) | `realpack-200` mods | `settled-198` mods |
|---|---:|---:|
| `java/lang/Thread#start` (exact owner) | 40 / 200 | 40 / 198 |
| `java/lang/Thread#start` (+ `Thread` subclasses) | 43 / 200 | 43 / 198 |
| `java/lang/Thread#sleep` | 32 / 200 | 32 / 198 |
| `java/lang/Thread#join` | 11 / 200 | 11 / 198 |
| `java/lang/Thread#interrupt` (exact) | 34 / 200 | 34 / 198 |
| `java/lang/Thread#interrupt` (+ `interrupted`/`isInterrupted`) | 39 / 200 | 39 / 198 |
| `java/lang/Thread#getName` | 16 / 200 | 16 / 198 |
| `java/lang/Thread#getId` / `threadId` | 5 / 200 | 5 / 198 |
| `java/lang/Thread#setPriority` / `getPriority` | 13 / 200 | 13 / 198 |
| `java/lang/Thread#getState` | 2 / 200 | 2 / 198 |
| `java/lang/Thread#setContextClassLoader` | 8 / 200 | 8 / 198 |
| `java/lang/Thread#setUncaughtExceptionHandler` | 4 / 200 | 4 / 198 |
| `java/lang/Thread#setDefaultUncaughtExceptionHandler` | 1 / 200 | 1 / 198 |
| `java/lang/ThreadLocal` (`CONSTANT_Class`) | 61 / 200 | 61 / 198 |
| `java/lang/InheritableThreadLocal` (`CONSTANT_Class`) | 1 / 200 | 1 / 198 |
| `java/util/concurrent/CompletableFuture#*Async` | 55 / 200 | 55 / 198 |
| `java/util/concurrent/Executors` (`CONSTANT_Class`) | 39 / 200 | 39 / 198 |
| `java/util/concurrent/ThreadPoolExecutor` (`CONSTANT_Class`) | 14 / 200 | 14 / 198 |
| `java/util/concurrent/ScheduledThreadPoolExecutor` (`CONSTANT_Class`) | 7 / 200 | 7 / 198 |
| `java/util/concurrent/ForkJoinPool` (`CONSTANT_Class`) | 9 / 200 | 9 / 198 |
| `java/util/concurrent/locks/LockSupport` (`CONSTANT_Class`) | 13 / 200 | 13 / 198 |
| `java/lang/Runtime#addShutdownHook` | 6 / 200 | 5 / 198 |
| `java/util/Timer` (`CONSTANT_Class`) | 5 / 200 | 5 / 198 |
| `java/lang/ref/Cleaner` (`CONSTANT_Class`) | 4 / 200 | 4 / 198 |

---

## 9. Complete concurrency & risk inventory (M6, m1–m7)

### 9.1 Full shared-state, `ThreadLocal`, and refusal-window audit (M6)

| Component / symbol | Location | Current thread-safety status | Action required |
|---|---|---|---|
| **All 5 refusal windows:** `Boundary.stageGuard`, `Entrypoints.invoke`, `Driver.fabric`, `MixinWeaver.start`, `MixinWeaver.weave` | `Boundary.java:250`, `Entrypoints.java:588`, `Driver.java:78-81`, `MixinWeaver.java:227,245,471,477` | Index one global `state.raised` vector | **Stage 0:** switch `refusalCount`/`refusalAt` to per-thread windows in `SessionLedger.thread_refusals`. |
| `OUTSIDE_CONTEXT`, `REENTRANT_REFUSALS` | `bridge/mod.rs:400-401` | Process-global `AtomicUsize`, zeroed on next `install` | **Stage 0:** replace with per-session fields in `SessionLedger` (routed by thread's `session_id`). |
| `Counted.total()` / `counted_total` | `src/mixin/mod.rs:50-53` | Global `s.unknown_count()` + panics via `bridge::with` | **Stage 0:** per-thread `THREAD_COUNTED_CALLS` + non-panicking `try_with` (counted refusal on outside thread). |
| `FabricClassLoader.COUNTED_LOADS`, `MixinWeaver.OWN_COUNTS` | `FabricClassLoader.java:140`, `MixinWeaver.java:433` | `ThreadLocal<long[]>` (intentionally per-thread, B6) | **Keep `ThreadLocal`!** Never globalize. |
| `SymbolicCall.PARKED` | `SymbolicCall.java:49` | `ThreadLocal<Alias>` | Safe per-thread; shim linking stays `Dispatch`-only. |
| `InlineExecutor.CONSTRUCTED` | `InlineExecutor.java:21-22` | `ThreadLocal<WeakHashMap>` | Retired in Stage 3 when real pools replace `InlineExecutor`. |
| `Boundary.CONSOLES` | `Boundary.java:228` | `ThreadLocal<PrintStream[]>` calling `writeConsole` | **Stage 0:** replace with shared thread-safe `PrintStream` pair; **Stage 2:** admit `ModWorker` in `write_console`. |
| `Bridge.LOOKUP` + `Bridge.IDS`/`OBJECTS`/`FREE` | `Bridge.java:152-155` | `LOOKUP` is `ThreadLocal`; `IDS`/`OBJECTS`/`FREE` are plain collections guarded by `HANDLE_LOCK` | **Stage 0:** gate `Bridge` entry points to `Dispatch` *before* touching `LOOKUP` or `HANDLE_LOCK` so workers never mutate handle tables. |
| `Lambdas.evaluation` | `Lambdas.java:98, 201` | Plain `static long`, incremented inside `synchronized (FRESH)`, never reset per session | Safe from data races under `FRESH`; only reached via `Bridge` (`Dispatch`-only); note JVM-global monotonic counter across sessions (B2). |
| `ModClassLoader.cacheHits`, `transformed`, `transformNanos` | `ModClassLoader.java:109-111` | Plain unsynchronized fields | **Stage 0:** convert to `AtomicInteger` / `AtomicLong`. |
| `MixinWeaver.selectedRead` | `MixinWeaver.java:104` | Plain `int` read outside `synchronized (this)` in `reselect()` | **Stage 0:** make `volatile` (no broad `ReentrantLock` — M3!). |
| `MixinWeaver.h5aExtensionCounted` | `MixinWeaver.java:86` | Plain `boolean`, read/written solely inside `synchronized void checkH5aExtension()` (`:279`) | Documented safe under `this` monitor (**m4**); keep synchronized. |
| `ClassInputs.recording`, `Rewrite.SUPERCLASS`, `Scale.FRAMES` | `ClassInputs.java:55`, `Rewrite.java:152`, `Scale.java:61` | `ThreadLocal` | Safe per-thread; clear `Rewrite.SUPERCLASS` in `finally` (Stage 0) and audit `RewriteCache` concurrent `lookup`/`store`. |
| Rust `THREAD_CONTEXT`, `ALREADY_COUNTED` | `bridge/mod.rs:410-413` | `thread_local! Cell` | **Stage 2:** extend `THREAD_CONTEXT` / thread-tag lookup for `ModWorker(session_id)`. |
| Dispatch-thread ambient state (interrupt flag, priority, UEH, TCCL) | `Driver.java:39`, `Entrypoints.java:74` | TCCL reset per launch; interrupt flag, priority, and UEH persist across sessions | **Stage 0 (m3):** clear `Thread.interrupted()`, restore `NORM_PRIORITY`, and reset UEH on dispatch thread at session open. |
| **Already synchronized / read-only (do NOT re-lock):** `Placeholders.MARKS`, `Lambdas.SITES`/`FRESH`, `Models.SYSTEM`/`unseeded`, `JarRoots` (except `reset()` vs stale threads — B2), `JulErrors`, `DfuCodecs`, `ShimFields`, `mixin.impl.Log`, `FabricClassLoader.refused` | Various | Synchronized or read-only after construction | Documented as safe; no redundant locks. |

### 9.2 Additional operational risks & mitigations

- **Thread-start cap (m1):** Cap **total thread starts per launch** (`DECAF_MAX_MOD_THREADS`, default
  64), *not* currently-live threads, so the cap never depends on whether earlier short-lived threads
  happened to exit first. On exceeding the cap, throw `new decaf.rt.Refused("mod thread start limit exceeded")`
  **directly in Java** (never calling `Bridge.refuse`, which is a `Dispatch`-only Bridge native!).
- **Listeners & game hooks from mod threads:** Any `Bridge` shim call from a `ModWorker` refuses
  with `Fail::OffThreadBridge`, attributed to the worker's mod in `SessionLedger` (§4.3). In Sunrise
  (Stage 4), `BlockableEventLoop#execute` (`MinecraftServer#execute`) can bridge worker-enqueued
  `Runnable`s safely onto the main tick thread.
- **`Thread#interrupt` escape:** `GUARD` `Thread#interrupt()` to allow only `Thread.currentThread()`
  or a current-session `ModThreads` thread; refuse interrupting `decaf-handle-reaper` or JVM/dispatch
  threads.
- **UEH console containment:** `ModThreads`' outer UEH wrapper catches any uncaught `Refused` (ensuring
  it is recorded in `SessionLedger`), delegates to any mod-installed UEH or launch-scoped default
  UEH, and prints uncaught non-refusal exceptions to Decaf's contained `Boundary.console(true)` —
  never raw host `System.err`.
- **`Runtime#addShutdownHook` (5/198 settled), `Timer` (5/198), `Cleaner` (4/198), virtual threads:**
  `Runtime#addShutdownHook` stays a launch-scoped no-op/model (never registering on the host JVM's
  `Runtime`). `Timer`, `Cleaner`, and `Thread.ofVirtual` / `Thread$Builder` stay refused/counted
  through Stage 3 (0 dynamic hits in `settled-198`) and are deferred to Stage 4.

---

## 10. Staged implementation plan (M2, M5, M6, M7, m1)

Every stage below is **independently honest** (no stage hangs where today Decaf counts, and no
stage breaks existing invariants) and **independently testable** with explicit revert proofs.

**Test-process isolation rule (M5):** Because each integration test binary owns a single
process-wide JVM that cannot be re-created after `DestroyJavaVM` (`tests/shutdown_timeout.rs:1`),
**every fixture that poisons the JVM or calls `Vm::destroy_bounded` runs in its own dedicated
integration test executable (`crates/decaf-hotspot/tests/<fixture>.rs`)** — never sharing a binary
with multi-session reuse tests.

### Stage 0 — Concurrency Hardening, Per-Thread Windows, `Counted.total()` Fix & `SessionLedger`

**Scope:**
- Fix `Counted.total()` (`src/mixin/mod.rs:50-53`): track per-thread `THREAD_COUNTED_CALLS`,
  replace panicking `bridge::with` with non-panicking `try_with` (counted refusal on un-admitted
  threads, never `InternalError`). Keep `FabricClassLoader.COUNTED_LOADS` and `MixinWeaver.OWN_COUNTS`
  strictly `ThreadLocal` (**B6**).
- Introduce `SessionLedger` (`session_id`-keyed) and per-thread refusal windows for
  `Boundary.refusalCount()` / `refusalAt(int)` across all 5 refusal windows (**B3, M6**). Route
  `log_refusal`, `log_raised`, and `context_refusal` into `SessionLedger` instead of global
  `OUTSIDE_CONTEXT`/`REENTRANT_REFUSALS` — routing in Stage 0 by **"active session, dispatch thread
  only"** (worker thread tags arrive in Stage 1, **m1**).
- Harden shared Java state: `ModClassLoader` atomic counters, `Rewrite.SUPERCLASS` `finally`,
  `MixinWeaver.selectedRead` `volatile` (**no extra `ReentrantLock` — M3**; `h5aExtensionCounted`
  stays guarded by `synchronized checkH5aExtension`, **m4**), thread-safe `Boundary.CONSOLES`,
  `Bridge` dispatch gate before `LOOKUP`/`HANDLE_LOCK` mutation, and dispatch-thread ambient reset
  (interrupt flag, priority, UEH at session open).
- **No policy changes yet** (all mod thread/blocking policies stay identical to `2c8a424b8`).

**Tests:**
- Calling `Counted.total()` from an un-admitted thread produces a **counted refusal**, never an
  uncounted `InternalError`.
- Multi-threaded `ModClassLoader` stress test (8 threads concurrently loading/rewriting classes
  with warm & cold `RewriteCache` → byte-identical bytecode and exact atomic `cacheHits + transformed`).
- Per-thread `MixinWeaver` counter test: a counted load on thread B does **not** mutate thread A's
  `MixinWeaver.countedHere()` or `selectionCounted`.
- Dispatch-thread reset test: setting interrupt flag + `MIN_PRIORITY` on dispatch thread in Session 1
  is cleared to un-interrupted + `NORM_PRIORITY` at Session 2 open.

**Revert proof:**
- Reverting the `Counted.total()` fix turns the un-admitted-thread test back into an uncounted
  `InternalError`.
- Reverting per-thread `refusalCount`/`refusalAt` causes a refusal logged on another thread to trip
  an unrelated thread's `Boundary.stageGuard`.

---

### Stage 1 — `ModThreads` Supervision, Attribution Sets, Blocking Observed-Completion Protocol & Grace-Free Poison Gate

**Scope:**
- Implement `decaf.rt.sandbox.ModThreads`:
  - Per-launch `session_id`, total thread-start cap (`DECAF_MAX_MOD_THREADS`, default 64, throwing
    Java-constructed `new Refused(...)`).
  - Synchronized `WeakHashMap<Thread, ThreadTag>` populated at `Thread.<init>` (`INIT` hook) AND
    inside `ModThreads.wrapFactory` (catching JDK/library factory workers and `Thread.State.NEW`
    threads, **B2′a, m1, m2**), plus lazy Rust `ModThreads.bindWorker(sessionId)` binding (**m1**).
  - Register dispatch thread in `LOGICAL_DAEMON` (`false`) at session open (**m8**); inherit
    logical `isDaemon` at `Thread.<init>` from creator's logical flag (leaving children of
    unregistered creators unregistered, **m8**) AND snapshot in `wrapFactory` before forcing JVM
    `setDaemon(true)` (fail-closed: `isDaemon()` **`COUNT`s** for any unregistered thread, never
    falling back to `t.isDaemon()`, **B2′a, B4**).
  - `MODELLED_NAME` for the dispatch thread (`"main"` during Mixin selection, `preLaunch`, and
    dedicated-server `main`/`server` entrypoints, verified against `fabric-loader-0.20.1.jar`,
    **m11**), `EXPLICIT_NAME` tracking + `Thread#getName` (`MODEL`), `Thread#getId`/`threadId`
    (`COUNT`), and JVMTI/retransformer `Thread#toString()` active-session count hook (catching
    direct calls, concat, containers, records, and `String.format` — **M4, M11**).
  - Wrapper UEH (capturing `Refused` + contained stderr + `getUncaughtExceptionHandler` returning
    `ThreadGroup` when unset and `null` after termination, and **`COUNT`** on unset alive
    `COMMON_POOL_WORKER`) + launch-scoped default UEH.
  - `wrapFactory` preserving inherited TCCL + `ThreadPoolExecutor#getThreadFactory` unwrapping;
    `ModThreads.launchCommonPool()` backed by a per-launch `ForkJoinPool` sized from modelled
    `Runtime#availableProcessors()` (`max(1, procs - 1)`) using `CommonPoolWorker extends
    ForkJoinWorkerThread` (without overriding `run`/`onStart`/`onTermination`, **m9**) whose
    `getContextClassLoader()`, unset alive `getUncaughtExceptionHandler()`, `getName()`, `getClass()`
    (via `FileStreams.jdkClass`), and `ForkJoinWorkerThread#getPool()`/`getPoolIndex()` all
    **`COUNT`** (**B2′b, B5, m9**).
  - Dispatch-context + attribution-set `{dispatching_mod, constructing_class_mod}` tracking
    (**M2, M13**): define-time `ClassValue` class → owning-mod index (resolving JiJ archives to
    their owning mod ID, **no `CodeSource`**), rewritten Mixin plugin `<clinit>`/`<init>`/callback
    `DispatchContext` push/pop hooks (**M12**), unset-`Origin` fallback/refusal (**m10**), and
    **function-level** wrappers publishing `TaskOutcome` *before* returning to `java.base` (**M8**),
    propagating both counts and refusals across **B1″ blocking edges only** (non-blocking polls on
    unobserved futures **`COUNT` once per future per key**, **B1″**).
  - Blocking observed-completion window-end protocol (§4.1, **B1″, M9**): `START_BUDGET`-bounded
    attributed-refusal drain AND quiescent-pool park wait (workers unparked by `START_BUDGET`
    classify as outlived, **M9**), deterministic `not joined` / `outlived session` keys (plus
    `scheduled delayed/periodic task` at submission), quiescent idle pool worker rule (**M7**),
    post-teardown CLI ledger re-read (**B1′**), teardown-noise isolation (**m6**),
    `IN_FLIGHT_WORKER_NATIVES` drain (refusing destroy on drain timeout, **m5**), and **grace-free
    JVM poisoning for Session N+1** on any unjoined non-quiescent thread (**B1″, B2, M5**).
- **Mod-facing policy unchanged (`Thread#start` and blocking primitives stay `COUNT`)** so Stage 1
  introduces zero hang risk. Expose an explicit test-only hook (`ModThreads.startForTest`, gated
  behind a test-only system property, inaccessible to mod bytecode) to exercise every supervision
  invariant directly in Stage 1.

**Tests (using `ModThreads.startForTest` + deterministic `CountDownLatch` handshakes; separate test binaries per M5):**
- **Dedicated binary `tests/threads_destroy_bounded.rs` (M5):** spawn a non-daemon worker (plus a
  child thread constructed *inside* that forced-daemon worker asserting child logical `isDaemon() ==
  false`, plus a `wrapFactory(Executors.defaultThreadFactory())` worker asserting logical
  `isDaemon() == false` — **B2′a, B4**), block it in `Semaphore.acquireUninterruptibly()`, assert
  `Vm::destroy_bounded` returns `Ok(())` well within its 5 s deadline.
- **Dedicated binary `tests/threads_poison_gate.rs` (B1″, B2, M5):**
  1. Unjoined worker (including a poll-only future observed via `isDone()`/`state()` without
     `get()`/`join()`, plus one blocked past close) → session deterministically records `not joined`
     / `outlived session` (never `ran-clean`), and deterministically poisons the JVM at close (no
     50 ms grace!).
  2. Latch releases blocked worker *after* `close_with_host` to throw a `Refused` → verified
     recorded in Session 1's durable `SessionLedger.late_events` (not dropped, not in global
     `OUTSIDE_CONTEXT`) and visible to post-teardown CLI re-read.
  3. Attempting to open Session 2 is **refused** with `"JVM poisoned by unjoined/surviving mod
     thread(s)"`.
- **Dedicated binary `tests/threads_session_reuse.rs` (B1″, M5, M7, M9):**
  1. Session 1 starts a worker and observes completion via `Thread#join()` (plus a pool task
     observed via `Future#get()` leaving a quiescent idle worker that parks within `START_BUDGET`) →
     **`ran-clean`**, `shutdownNow()` stops the idle pool worker cleanly, and **Session 2 opens
     cleanly** in the same JVM with zero counts/refusals from Session 1!
- **Identity, `toString`, polls, M8 publication & attribution tests (in standard unit-test binary — all workers blocking-joined):**
  - Dispatch-thread `isDaemon()` returns `false` exact (**m8**) and `getName()` returns `"main"`
    exact (**m11**); report dynamic dispatch-thread `getName()` counts on the Stage 1 board gate
    (**m11**).
  - `getId()`/`threadId()`, un-named `Thread-N` / `pool-N-thread-M` `getName()`, unregistered
    `isDaemon()`, and `Thread#toString()` reached directly, via `"x" + t`, `String.valueOf(t)`,
    `List.of(t).toString()`, `Optional.of(t).toString()`, `Arrays.toString(new Thread[]{t})`, and
    record `toString()` are all **`COUNT`** (**B2′a, B4, M4, M11**); a mod `Thread` subclass
    overriding `toString()` and `new Thread(r, "my-worker").getName()` stay exact.
  - **Join-before-epilogue probe (M8):** `CompletableFuture.supplyAsync(s, supervisedPool)` where `s`
    executes a counted call and raises/returns immediately while the dispatch thread calls
    `cf.join()` in a tight loop (200 iterations) → assert `TaskOutcome` is ALWAYS published and
    merged into the joiner's `THREAD_COUNTED_CALLS` / refusal window (0 missed snapshots!).
  - **B1″ poll & per-task HB propagation test (B1″, M3):** pooled worker runs Task 1 (clean) and
    Task 2 (counted + refused); pre-`get` `state()` / `isDone()` poll on Task 2 **`COUNT`s once per
    future** (even in a loop) without marking it finished; observing Task 1 via `Future#get()` does
    NOT inherit Task 2's counts, while observing Task 2 via `Future#get()` propagates Task 2's
    counts and refusal into the observer's window (and post-`get` `state()` is free)!
  - **Attribution-set & Mixin-plugin `<clinit>` test (B3, M12, M13):**
    1. Mod A invokes a helper in library jar L (and JiJ jar inside L) that constructs and starts a
       worker; worker waits on `modBEntered` latch, refuses while Mod B is inside `stageGuard`,
       releases `workerRefused` latch → Mod B's `stageGuard` **passes**, and **both Mod A AND
       library L** fail (attribution set `{A, L}`, **M13**).
    2. A Mixin config plugin for mod `pluginmod` starts a worker inside `<clinit>` → worker is
       tagged `pluginmod` via the rewritten plugin prologue (**M12**).
  - Thread-start cap test: start & join 64 short threads, then start thread 65 → refuses at 65
    (Java-constructed `Refused`).
  - UEH & `getThreadFactory` identity tests: unset UEH returns `ThreadGroup` while alive and `null`
    after termination; uncaught exception writes 0 bytes to real process stderr;
    `tpe.getThreadFactory() == originalFactory`.

**Revert proof:**
- Reverting function-level wrapping to executor-`Runnable` wrapping makes the M8
  join-before-epilogue probe miss snapshots (**M8**).
- Reverting pre-blocking poll counting lets `state()`/`isDone()` silently pass without counting
  (**B1″**).
- Reverting the `Thread.<init>` / `wrapFactory` logical-daemon hooks breaks the child-of-forced-daemon
  and `defaultThreadFactory` `isDaemon() == false` assertions (**B2′a, B4**).
- Reverting the `Thread#toString()` active-session hook lets `List.of(t).toString()` return a raw
  `Thread[#id,…]` string without counting (**M11**).
- Reverting forced JVM daemonization makes `tests/threads_destroy_bounded.rs` fail with
  `VmError::ShutdownTimeout`.
- Reverting durable late-event routing or the grace-free poison check breaks
  `tests/threads_poison_gate.rs`.

---

### Stage 2 — Cross-Thread File-Model Serialization, Lock-Order Audit & Rules E1–E5

**Scope:**
- Admit `ThreadContext::ModWorker(session_id)` to `sandbox.rs` (`model` for files, `io`, `count`,
  `write_console`, `refusalCount`/`refusalAt`) and `Counted.total()`, incrementing
  `IN_FLIGHT_WORKER_NATIVES` around every worker native.
- Keep all `Bridge` shim/loader natives (`call`, `invoke*`, `object*`, `getStatic`, `getField`,
  `linkVirtual`, `declaredRoute`, `alias`) strictly `Dispatch`-only (`Fail::OffThreadBridge`),
  attributed to the worker's mod set in `SessionLedger`.
- Implement Rules E1–E5 (§7.2, **M1, M10**): clean epoch on zero file ops (E1) and observation-keyed,
  order-free, count-symmetric read-only worker VFS / `JarRoots` calls (E2: clean iff
  `last_write_seq[P] <= start_seq` and no dispatch write before a B1″ blocking observed-completion
  edge; on conflict in **either** order, answer the read exact, record `hotspot: concurrent file
  access (<path>, <mod>)`, AND set the epoch); taint on any worker VFS write (E3) or non-inert
  counted call (E4, recording which mod's worker set the epoch).
- Enforce and test the `STATE` lock-order invariant (§7.3: zero JNI calls inside `with_model` /
  `with_state`).

**Tests (using Stage 1's `ModThreads.startForTest` + `CountDownLatch` handshakes; all workers blocking-joined):**
- **Clean-epoch fixture (E1, E2):** worker reads a VFS file written *before* `start_seq` and a
  `JarRoots` entry; dispatch thread then calls `File#listFiles(FileFilter)` on a missing directory →
  exact `null`, 0 counts, clean epoch.
- **Observation-keyed count-symmetric E2 race fixture (M1, M10):** test **both** orderings with
  latches (including when the worker has already terminated before the dispatch write without
  having been joined!): (a) worker reads `config/a.txt` then dispatch writes `config/a.txt`, AND
  (b) dispatch writes `config/a.txt` after `worker.start_seq` then worker reads `config/a.txt` →
  **both** answer the read exact, record the identical `hotspot: concurrent file access` conflict
  count, AND set the epoch!
- **Off-thread VFS write fixture (E3):** worker writes `config/a.txt` → epoch is set; subsequent
  main-thread `Files.exists` is counted.
- **Off-thread `Bridge` & `SymbolicCall` link refusal fixture (B7):** worker calls a game/loader
  shim (`FabricLoader.isModLoaded` and an inherited shim via `SymbolicCall`) → refuses cleanly with
  `Fail::OffThreadBridge`, attributed to the worker's mod set in `SessionLedger`, never panicking
  into `InternalError`.
- **Worker Mixin class-load test (B7):** worker loads a Mixin-woven mod class → `MixinWeaver.weave`
  succeeds without `WrongThread` or `InternalError`.

**Revert proof:**
- Reverting either direction of Rule E2, its conflict count, or Rule E3 causes the corresponding
  race/write fixture to miss the conflict count or answer subsequent main-thread reads without
  counting (**M10**).
- Reverting `ModWorker` admission in `refusalCount`/`Counted.total` causes the worker class-load
  test to fail with `WrongThread` / `InternalError`.

---

### Stage 3 — Atomic Cutover: Exact `Thread#start`, Pools, `CompletableFuture#*Async` & Blocking Primitives Together

**Scope (landed atomically so nothing can hang on unstarted threads or spin-loop on counted `sleep`/`wait`):**
- `Thread#start` → `MODEL` (`ModThreads.start`).
- `ThreadPoolExecutor` & `ScheduledThreadPoolExecutor` constructors / `setThreadFactory` → wrap
  factory via `ModThreads.wrapFactory`; execution & lifecycle methods (`execute`, `submit`,
  `schedule*`, `shutdown`, `shutdownNow`, `awaitTermination`, `getQueue`, etc.) → exact on
  supervised pools (with delayed/periodic tasks counted at submission per **B1″**, and
  `ThreadPoolExecutor`/`ForkJoinPool`/`CompletableFuture`/`FutureTask#toString` counted via the
  active-session hook per **M11**).
- `Executors.new*` → real supervised JDK pools (retiring `InlineExecutor`; `newWorkStealingPool`
  uses supervised per-launch `ForkJoinPool` sized from modelled `availableProcessors()`;
  `newVirtualThreadPerTaskExecutor` stays `COUNT`).
- `CompletableFuture#*Async` → exact with explicit executor; no-executor overloads routed to
  `ModThreads.launchCommonPool()` (`getContextClassLoader()`, unset alive
  `getUncaughtExceptionHandler()`, `getName()`, `getClass()`, and
  `ForkJoinWorkerThread#getPool()`/`getPoolIndex()` counted; parallelism `max(1, modelledProcs - 1)`
  — **B2′b, B5, m9**).
  **`orTimeout`, `completeOnTimeout`, `delayedExecutor`, `ForkJoinTask#fork/invoke/getPool`,
  `Arrays#parallel*` stay `COUNT`, `Collection#parallelStream`/`Stream#parallel` stay `MODEL`
  sequential, and `ConcurrentHashMap` bulk parallel ops (`parallelismThreshold < Long.MAX_VALUE`)
  become `COUNT`** (**B5, m3**).
- Exact `Thread` metadata & blocking primitives landed in the same commit:
  - `Thread#setPriority`/`getPriority` (`GUARD` on current-session threads including `NEW` — **m2**),
    `Thread#setContextClassLoader` (`MODEL`), `Thread#setUncaughtExceptionHandler`/
    `getUncaughtExceptionHandler` (`MODEL`), `Thread#getState` (`PASS`).
  - `Thread#sleep`, `Thread#onSpinWait`, `Thread#yield`, `Thread#join`, `Object#wait`/`notify`/
    `notifyAll`, `TimeUnit#sleep`/`timedWait`/`timedJoin`, `CountDownLatch#await`,
    `LockSupport#park*` (`PASS`) and `Thread#interrupt` / `LockSupport#unpark` (`GUARD` to
    current-session `ModThreads` threads + self).
- **Sunrise guard (B1″, M6, m12):** No *new* supervised mod thread may start after the start window
  (outside an active session anyway). Pre-existing start-phase threads (`DhLogger`, `c2me`)
  continue running during gameplay and their in-game late events have no live consumer until Stage 4
  — safe for the start verdict because B1″ already counted those sessions at start (and start-phase
  `ran-clean` covers start only, not post-start in-game submissions to quiescent pools, **m12**).
- **Plain non-clean verdict statement (M7, M13):** Under B1″, every one of the 8 dynamic
  thread/async counts is **replaced** by a deterministic unjoined/outlived count, so **every pack
  containing `distanthorizons` or `c2me-fabric` (or touching `kotlinx-coroutines`
  `Dispatchers.Default` during start) is permanently non-clean** (`ran-hollow` / `refused`).
  Stage 3's payoff is keeping the **file epoch clean** during Mixin selection (unblocking Kiwi) and
  passing Mixin selection for DH; meanwhile packs whose pools finish and are blocking-joined stay
  **`ran-clean`** via the quiescent idle pool worker rule (**M7, M9**).

**Tests & realpack gates (DH and c2me each in their own test binary per M5):**
- **Dedicated binary `tests/threads_dh_kiwi.rs` (M1, M5, M12):** `DhLogger`-shaped
  `ThreadPoolExecutor` + `DhThreadFactory` (`setPriority(5)` on `NEW` thread, `setDaemon(true)`,
  explicit name) + `while(true) { Thread.sleep(1000); }` started from a Mixin plugin `<clinit>`
  during Mixin selection, followed by Kiwi's `File#listFiles(FileFilter)` → Mixin selection
  succeeds, 0 `ThreadPoolExecutor#execute` / `setPriority` / `sleep` counts, clean file epoch,
  ticker **attributed to `distanthorizons`** (**M12**), deterministic `outlived session` key at
  window end (pack non-clean, **M7**), `Vm::destroy_bounded` succeeds within 5 s.
- **Dedicated binary `tests/threads_c2me_flowsched.rs` (M5):** `WorkerThread`
  (`acquireUninterruptibly` + `onSpinWait`) + `UrgentWorkerThread` + `SingleThreadExecutor`
  (`sync.wait()`) → 0 `Thread#start` / `wait` / `onSpinWait` counts, clean epoch, deterministic
  `outlived session` key at window end (pack non-clean, **M7**), `Vm::destroy_bounded` succeeds
  within 5 s.
- **`CompletableFuture`, Guava factory, pool/future `toString`, & `commonPool` honesty fixtures (B2′a, B2′b, B5, M7, M9, M11, m9):**
  - `Executors.newFixedThreadPool(2)` + Guava `ThreadFactoryBuilder` (without `.setDaemon(true)`):
    asserts workers read logical `isDaemon() == false`, default `pool-N-thread-M` `getName()` is
    `COUNT`, `"" + pool` / `"" + future` are `COUNT` (**M11**), and once all tasks are blocking-joined
    via `Future#get()` the idle workers park within `START_BUDGET` and are classified **quiescent**
    (`ran-clean`, **M7, M9**);
  - explicit-executor `runAsync`: verifies `ThreadLocal` isolation (truly off-thread) and inherited
    TCCL;
  - no-executor `supplyAsync(Supplier)`: verifies worker does **not** run on JVM-global
    `ForkJoinPool.commonPool()`, `t instanceof ForkJoinWorkerThread == true`, parallelism follows
    `max(1, modelledAvailableProcessors - 1)`, and **`getContextClassLoader()`, unset alive
    `getUncaughtExceptionHandler()`, `getName()`, `getClass()`, and
    `ForkJoinWorkerThread#getPool()`/`getPoolIndex()` are all `COUNT`ed** (**B2′b, B5, m9**);
  - `ConcurrentHashMap#forEach(1L, ...)` is `COUNT`ed (never reaching real `commonPool()`, **m3**).
- **Realpack verification on `2c8a424b8`:**
  - `base192 + distanthorizons`: **passes Mixin selection** (Kiwi no longer refused; DH's own
    `server` entrypoint still refuses later on `Zstd#native member`, so `distanthorizons` does not
    boot cleanly yet, **m5**; pack is permanently non-clean due to `DhLogger` outlived count, **M7**).
  - `c2me-fabric`: `Thread#start` drops 3 → 0 (replaced by `outlived session`, **M7**; remaining
    Mixin-selection blockers are `PlatformDependent` / `Runtime#maxMemory` / `System#setProperty`
    in the calls lane).
  - `cicada` and `prickle`: `CompletableFuture#runAsync` count drops to 0 (replaced by `not joined`),
    **and both mods remain refused/failed** via attribution-set off-thread attribution (**B3, M2, M13**).
  - `better-stats`: `CompletableFuture#supplyAsync` count drops to 0 (replaced by `not joined` +
    once-per-future pre-blocking `state()` poll count per **B1″**); worker counts attributed to
    `better-stats`.

**Revert proof:**
- Reverting `Thread#setPriority` exactness (or `NEW`-thread admission, **m2**) re-taints the file
  epoch in `DhThreadFactory.newThread` and breaks `tests/threads_dh_kiwi.rs`.
- Reverting any of `COMMON_POOL_WORKER`'s counted `getContextClassLoader` /
  `getUncaughtExceptionHandler` / `getClass` / `ForkJoinWorkerThread#getPool` hooks makes the
  `supplyAsync` honesty test fail (**B2′b, B5, m9**).
- Reverting `Thread#sleep` / `Object#wait` exactness causes the DH / c2me fixtures to hit `sleep`/`wait`
  counts immediately.

---

### Stage 4 — Remaining Concurrency Surface & Sunrise Persistent Process-Spanning Session (M6)

**Scope:**
- Supervised stand-ins for `java.util.Timer` (backed by 1-thread supervised
  `ScheduledThreadPoolExecutor`), `java.lang.ref.Cleaner` (backed by `ModThreads.wrapFactory`), and
  virtual threads (`Thread.ofVirtual` / `Thread.startVirtualThread` / `Thread$Builder` /
  `Executors.newVirtualThreadPerTaskExecutor`).
- Persistent bridge session spanning the **Sunrise game process** (`embed.rs` /
  `mod/src/engine_hotspot.rs:723-745`): keep `LIFECYCLE == ACTIVE` from `embed::start_prepared`
  until `Job::Shutdown` (matching real Fabric's once-per-process lifecycle — no "one-JVM-per-world"
  needed, **M6**), drain `BlockableEventLoop#execute` (`MinecraftServer#execute`) on the main tick
  thread, and wire `SessionLedger` into Sunrise's live health/verdict monitor so post-start worker
  events are consumed continuously.

**Tests & revert proof:**
- `Timer` / `Cleaner` / virtual-thread daemon & teardown tests; multi-tick Sunrise test where a mod
  worker enqueues a game mutation via `server.execute(...)` that runs cleanly on the next tick
  without `Fail::OffThreadBridge`.

---

## Stage summary

| Stage | Primary deliverable | Independently testable & honest? | Key safety invariant |
|---|---|---|---|
| **0** | `Counted.total()` per-thread + non-panicking fix, per-thread refusal windows (5 sites), `SessionLedger` (dispatch-only routing), `ModClassLoader`/`MixinWeaver` hardening, dispatch-thread reset | Yes (no policy change) | Zero `InternalError` panics; `COUNTED_LOADS` stays per-thread; no extra weaver lock |
| **1** | `ModThreads` supervision (`WeakHashMap` tags + `wrapFactory` daemon/tags + dispatch `LOGICAL_DAEMON=false` + fail-closed `isDaemon`), modelled dispatch `getName` (`"main"`), active-session `Thread#toString` hook, attribution sets `{dispatch, classOwner}` + Mixin plugin prologue, function-wrapped M8 `TaskOutcome`, blocking-only B1″ protocol (`START_BUDGET` drain + M9 park wait), grace-free Session N+1 poison gate | Yes (via `startForTest` + latches; dedicated test binaries for poison/destroy fixtures; mod policy unchanged) | Timing-independent verdict (polls counted once/future, never finish); `TaskOutcome` published before completion; zero grace flakiness |
| **2** | `ModWorker` serialized file-model access, `STATE` lock-order audit, Rules E1–E5 (observation-keyed count-symmetric E2 + global E4 with explicit residue), `IN_FLIGHT_WORKER_NATIVES` drain (refuse destroy on timeout) | Yes (via `startForTest` + latches) | `Bridge` stays `Dispatch`-only; no JNI calls under `STATE`; E2/E3 prevent racy exact VFS answers & count symmetrically |
| **3** | Atomic cutover: `Thread#start`, pools, `Executors`, `CompletableFuture#*Async` (modelled-CPU `launchCommonPool` + `ForkJoinWorkerThread#getPool` count), pool/future `toString` hooks, `ConcurrentHashMap` parallel threshold, `setPriority`/`getPriority` (incl. `NEW`), and all blocking primitives together | Yes (atomic flip prevents hangs and spin-loops; dedicated DH & c2me test binaries) | Keeps file epoch clean (Kiwi passes; DH passes Mixin selection); DH/c2me/coroutine packs remain permanently non-clean via `outlived session`; `cicada`/`prickle` remain attributed failures |
| **4** | `Timer`, `Cleaner`, virtual threads, Sunrise process-spanning persistent tick session (`engine_hotspot.rs:723-745`) | Yes | Game-state mutations stay single-threaded on Sunrise's tick thread; live `SessionLedger` consumption |

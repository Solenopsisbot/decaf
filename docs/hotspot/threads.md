# Honest Mod-Thread Execution on HotSpot

> **Status:** Design round (reworked after cross-model review of `4256ed8b4`; based on
> `origin/hotspot` at `2c8a424b8`, 2026-12-11).
> No production implementation is landed with this document; standalone validation spikes and the
> reproducible constant-pool scanner live under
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

1. **Per-session immutable thread tags & `SessionLedger` (B1, B2, B3):**
   - Every launch allocates a monotonic `session_id: u64` and a durable `Arc<Mutex<SessionLedger>>`
     that **outlives `close_with_host` / `Installation::drop`**.
   - Every supervised thread is tagged at creation with `(session_id, origin_mod_id, origin_stage)`
     (and pooled workers carry a dynamic `currentTaskOwner` swapped per submitted task so
     attribution flows transitively through shared executors and `CompletableFuture` chains).
   - Every refusal (`log_refusal`, `log_raised`), count (`count`), and off-thread context refusal
     routes **exclusively by the calling thread's `session_id` tag** into that session's
     `SessionLedger` — never into process-global `OUTSIDE_CONTEXT`/`REENTRANT_REFUSALS` and never
     into whichever session happens to be active later.
2. **Window-end quiescence protocol & JVM-poisoning rule for un-stoppable threads (§4, B1, B2):**
   - Bounded drain of finite one-shot tasks before `take_host`, deterministic
     `hotspot: mod thread outlived session` count for any thread or delayed/periodic job still alive
     at close, durable late-event recording after close, and **refusing Session N+1 in the same JVM
     whenever any earlier-session mod thread is still alive**.
3. **Exact JDK 25 thread identity & daemon inheritance (§5, B4, B5, M1):**
   - Logical `isDaemon` inherited at **`Thread.<init>`** (an `INIT` hook) from the creator's logical
     value, updated by `setDaemon(boolean)` (throwing `IllegalThreadStateException` only while
     `isAlive()`, matching JDK 25), while forcing JVM `setDaemon(true)` before `start()`.
   - `Thread#getId()` / `threadId()` move `PASS → COUNT`; `Thread#getName()` moves `PASS → MODEL`
     (exact only when the mod explicitly set the name; `COUNT` for JVM-assigned default names
     `Thread-N`, `pool-N-thread-M`, `ForkJoinPool...-worker-N`, and unmodelled harness thread names).
   - `Thread#setPriority` / `getPriority` become exact `GUARD` on current-epoch mod threads and self
     (unblocking `DhThreadFactory#newThread`).
   - `wrapFactory` preserves inherited TCCL (never forcing `ModClassLoader`); `commonPool` substitute
     keeps `ForkJoinPool.commonPool-worker-N` naming and counts `getContextClassLoader()` instead of
     falsely returning `FabricClassLoader`.
4. **Per-thread refusal windows, per-thread `Counted.total()`, and worker-safe class loading (§6, B6, B7):**
   - Keep `FabricClassLoader.COUNTED_LOADS` and `MixinWeaver.OWN_COUNTS` **strictly per-thread**
     (`MixinWeaver.java:435-440`).
   - Make `Counted.total()` **per-thread** and non-panicking (fixing the existing global bug and
     `InternalError` panic).
   - Make `Boundary.refusalCount()` / `refusalAt(int)` **per-thread** across all 5 refusal windows.
   - Explicitly classify every native reachable during class definition, weaving, and call-site
     linking on a worker thread.
5. **Atomic Stage 3 cutover of thread starts + blocking primitives (§9, M2):**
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
| Timing-independent verdict (fast vs slow CPU) | Yes | No | Yes | **Yes** (§4 quiescence + `outlived session` + durable ledger) |
| Per-mod attribution (`cicada`/`prickle` stay refused) | Yes | No | Yes | **Yes** (§4.3 transitive stack + task attribution) |
| Multi-session isolation (no Session N → N+1 bleed) | Yes | No | Yes | **Yes** (§4.2 epoch routing + refuse N+1 if prior threads live) |
| Honest JDK 25 identity (`isDaemon`, `getName`, `commonPool` TCCL) | Partial | Partial (leaks JVM history) | No | **Yes** (§5) |
| Bounded `DestroyJavaVM` (no 5 s timeout) | Yes | No (hangs on non-daemon) | Yes | **Yes** (forced JVM daemon + in-flight native drain) |
| Worker class loading never panics (`InternalError`) | N/A | Panics in `Counted.total()` | N/A | **Yes** (§6) |

---

## 4. Window-end protocol, session fencing, and mod attribution (B1, B2, B3)

This section specifies the three lifecycle mechanisms that make Option (c) deterministic, leak-free,
and honestly attributed.

### 4.1 Window-end protocol (B1 — timing-independent verdicts, zero lost events)

Every launch owns a `SessionLedger`:

```rust
pub struct SessionLedger {
    pub session_id: u64,
    pub closed: bool,
    /// Per-thread refusal windows (for Boundary.refusalCount / refusalAt).
    pub thread_refusals: HashMap<ThreadId, Vec<String>>,
    /// Per-thread counted-call totals (for MixinWeaver / Counted.total()).
    pub thread_counted: HashMap<ThreadId, u64>,
    /// Attributed off-thread refusals: (mod_id, stage, thread_name, reason, post_close).
    pub off_thread_refusals: Vec<AttributedEvent>,
    /// Attributed off-thread counted calls: (mod_id, key, count, post_close).
    pub off_thread_counts: BTreeMap<(String, String), usize>,
    /// Outside-context / off-thread-bridge refusals tagged to THIS session (replaces global OUTSIDE_CONTEXT).
    pub off_thread_bridge_refusals: Vec<AttributedEvent>,
    /// Post-close late events arriving after take_host().
    pub late_events: Vec<AttributedEvent>,
}
```

A compact process-wide registry `SESSIONS: Mutex<HashMap<u64, Arc<Mutex<SessionLedger>>>>` maps
`session_id → ledger` (retaining closed ledgers while any thread of that `session_id` is still alive,
and handing a clone of the `Arc<Mutex<SessionLedger>>` into `FabricStart` / the CLI report handle).

**Exact end-of-window sequence (runs before `take_host`, while `LIFECYCLE == ACTIVE`):**

1. **Bounded one-shot quiescence drain:**
   - Every finite one-shot task submitted during the launch (`CompletableFuture.*Async`,
     `ExecutorService#submit`, zero-delay `ScheduledExecutorService#schedule`, and tracked finite
     `ThreadPoolExecutor#execute` tasks) is tracked in `ModThreads` via a task counter /
     `CompletableFuture` set.
   - Before closing the session, the dispatch thread waits (up to `DECAF_QUIESCE_MS`, default
     `500 ms`, capped by remaining `START_BUDGET`) for submitted one-shot tasks to finish.
   - *Effect:* Fast-completing one-shot tasks (`cicada`, `prickle`, `better-stats`) deterministically
     run to their real refusal/count *before* the verdict is computed, on both fast and slow CPUs.
2. **Deterministic classification of surviving threads & pending tasks:**
   - After the drain, `ModThreads` snapshots every thread and supervised pool belonging to
     `session_id`:
     - **Case A — All supervised threads `TERMINATED` and all pool queues empty** (e.g., a mod
       started a helper thread and `join()`ed it before returning): zero threads outlived the
       session. If counts and refusals are zero, the launch can honestly read **`ran-clean`** on
       both fast and slow hardware.
     - **Case B — Any supervised thread is still `isAlive()`, OR any pool still has queued,
       delayed, or periodic tasks** (`DhLogger`'s infinite ticker, `c2me`'s three workers, an
       unjoined `CompletableFuture` that hit the drain bound, or any `scheduleWithFixedDelay` /
       delayed job):
       - Record a deterministic counted key per surviving `(origin_mod_id, role)`:
         `hotspot: mod thread outlived session (<mod_id>: <thread_name_or_role>)`
         (and `hotspot: pending scheduled task at session end (<mod_id>)` for non-empty delayed/periodic
         queues).
       - **Why this is timing-independent:** `DhLogger` (`while (true) sleep(1000)`) and `c2me`'s
         workers (`while (!shutdown) acquireUninterruptibly()`) are **always** alive at window end,
         whether the launch took 200 ms on a fast workstation or 5000 ms on a low-end laptop. They
         therefore produce the **exact same non-clean (`ran-hollow`) verdict** on every machine,
         while **never tainting the file epoch during Mixin selection** (so Kiwi still succeeds)
         and **never being refused**!
       - Similarly, a delayed task (`schedule(fn, 500, MILLISECONDS)`) is either executed inside the
         window (recording its real counts) or pending at window end (recording `pending scheduled
         task`) — in neither case can fast hardware falsely report `ran-clean` where slow hardware
         reports `ran-hollow`.
3. **Close + cooperative teardown + in-flight native drain:**
   - `take_host` merges `ledger.off_thread_counts`, `ledger.off_thread_refusals`, and
     `ledger.off_thread_bridge_refusals` into `StdHost` and `FabricStart::failures` (§4.3).
   - `close_with_host` marks `ledger.closed = true` and flips `LIFECYCLE` to `STARTING_OR_CLOSING`.
   - `ModThreads.teardown(session_id)` calls `shutdownNow()` on all tracked pools of `session_id`,
     interrupts all live threads of `session_id`, waits a short cooperative grace period (e.g.,
     50 ms) for cooperative threads to exit, and waits for `IN_FLIGHT_WORKER_NATIVES` to reach `0`
     (§7.4, **m6**) before returning.
4. **Durable late-event recording (nothing is ever dropped):**
   - If any surviving thread of `session_id` wakes up *after* `close_with_host` and triggers a
     `Refused`, a `Boundary.count`, or a `Bridge`/`Boundary` native call (`Fail::Inactive`):
     - Rust looks up the thread's immutable `session_id` tag → appends the event to that session's
       durable `SessionLedger.late_events` (setting `late_events_non_clean = true`)!
     - **Never dropped**, **never routed to a process-global `OUTSIDE_CONTEXT`**, and **never
       leaked into Session N+1**.
     - Callers holding `FabricStart` (including Sunrise's running verdict monitor) observe
       `ledger.late_events` and downgrade any clean status immediately.

**Sunrise in-game constraint (B1 item 3):** Stage 3 **must not** activate real mod threads during
Sunrise's in-game phase until Stage 4's persistent bridge session exists (`embed.rs:260-273`
currently closes the bridge session immediately after entrypoints). While `embed.rs` closes after
entrypoints, any mod thread spawned during start that wakes up during gameplay would hit
`Fail::Inactive` and land in `late_events` (correctly refusing clean status, never silently lost).

### 4.2 Session-epoch fencing & multi-session JVM poisoning (B2)

Because `DhLogger.runTickerLoop()` catches `Exception` (including `InterruptedException`) and loops
forever, and `c2me`'s `WorkerThread` / `UrgentWorkerThread` block in `Semaphore.acquireUninterruptibly()`,
**no cooperative teardown can stop them in Java 25**. Every session that runs DH or c2me leaves
those threads alive until the JVM process exits.

Consequences if a second session (Session N+1) were allowed to open in the same JVM while Session
N's threads remain alive:
1. **Metaspace leak:** Each surviving thread pins its own class's loader (`FabricClassLoader` of
   Session N) — not merely via TCCL, but via the thread object's own class (`WorkerThread`) and live
   stack frames (`DhLogger.runTickerLoop`). On a 198-mod pack that leaks hundreds of MiB of
   metaspace per world reload on low-end hardware.
2. **Global-state corruption:** Live Session N threads continue executing mod code against
   JVM-global parent libraries (Log4j, Guava, Netty statics) and Decaf Java statics
   (`Placeholders.MARKS`, `Lambdas`, `JarRoots` during `JarRoots.reset()` at `JarRoots.java:85`).

**Explicit design decision:**
1. **Epoch-stamped routing everywhere:** `log_refusal`, `log_raised`, `count`, `model`, `io`,
   `write_console`, and `context_refusal` all key off the calling thread's immutable `session_id`
   tag. A stale Session N thread can **never** mutate Session N+1's `raised`, `refusals`,
   `StdHost`, or `OUTSIDE_CONTEXT`.
2. **Poison the JVM for further sessions if any prior mod thread survives teardown:**
   - At `bridge::install` (and `Driver.open` / `Entrypoints.open`), Decaf checks
     `ModThreads.survivingThreadsFromPriorSessions()`.
   - If **any** supervised thread from an earlier session is still `isAlive()`, **`bridge::install`
     refuses to open Session N+1** with an explicit error:
     `"JVM poisoned by N surviving mod thread(s) from session K (<names>); start a fresh JVM process"`.
   - If all threads from Session N exited cooperatively during teardown (e.g., unit tests with
     interruptible workers or joined threads), Session N+1 opens cleanly in the same JVM with zero
     cross-session bleed.
3. **Sunrise multi-world policy (stated plainly):** Because `DhLogger` and `c2me` threads cannot be
   stopped and pin Session N's `FabricClassLoader`, **Sunrise cannot reload worlds with un-stoppable
   mod threads inside one long-lived JVM process**. When Sunrise switches worlds or packs after any
   session whose mod threads survived teardown, it must spawn a fresh JVM process (or host the JVM
   in a dedicated per-world subprocess). For single-launch CLI runs (`decaf-hotspot run`), every
   launch already owns its own process.

### 4.3 Transitive mod attribution & per-thread refusal windows (B3)

**How every off-thread refusal and count is attributed to a mod:**

1. **`FabricClassLoader` jar → mod-id index:** `FabricClassLoader` already receives the selected
   jar list and mod metadata; expose a read-only `Map<URL, String> jarModIds` (code-source URL →
   `mod_id`) plus a fast helper `String modIdOf(Class<?> cls)` reading
   `cls.getProtectionDomain().getCodeSource().getLocation()` (O(1) hash lookup, no I/O).
2. **Transitive origin capture:**
   - Maintain a `ThreadLocal<Origin>` on every thread (`record Origin(long sessionId, String modId, String stage)`).
   - During `Entrypoints.invoke` / Mixin config plugin invocation on the dispatch thread, set the
     dispatch thread's current `Origin` to `(sessionId, declaringModId, stage)`.
   - At `Thread.<init>` (`INIT` hook) and at every task submission (`ThreadPoolExecutor#execute`/`submit`,
     `ScheduledThreadPoolExecutor#schedule*`, `CompletableFuture.*Async` and dependent async stages
     `thenApplyAsync`/`thenRunAsync`/`thenAcceptAsync`/`handleAsync`/`whenCompleteAsync`):
     - Compute submitter `Origin`: walk `StackWalker.getInstance(RETAIN_CLASS_REFERENCE)` for the
       first frame whose defining loader is `ModClassLoader` → `modIdOf(frame)`, falling back to
       the calling thread's current `Origin` (handling nested submissions from workers or parent
       libraries).
     - For `Thread.<init>`: attach this `Origin` as the new thread's default `Origin`.
     - For executor / `CompletableFuture` submissions: wrap the `Runnable`/`Callable`/`Supplier`/
       `Function`/`Consumer`/`BiFunction`/`BiConsumer` so the worker thread pushes the **task's**
       `Origin` for the duration of the task and restores its previous `Origin` in `finally`.
       (If mod B submits a task to mod A's pool or to `launchCommonPool`, the refusal attributes
       to **mod B**, not mod A!)
3. **Attribution at refusal/count time:**
   - When an off-thread refusal or count occurs, walk the refusing thread's stack for the first
     `ModClassLoader`-defined frame → `modIdOf(frame)`, falling back to the worker's current task
     `Origin`, falling back to the worker's creation `Origin`.
4. **Failing the attributed mod's result (preventing `cicada` / `prickle` false passes):**
   - When `take_host` / the CLI report builds `failures` and per-mod verdicts, every
     `AttributedEvent` in `ledger.off_thread_refusals` and `ledger.off_thread_bridge_refusals` is
     emitted as a **stage failure for `event.mod_id`** (e.g., `main <mod_id> (off-thread <thread>): <reason>`),
     even if `mod_id`'s `onInitialize()` had already returned on the dispatch thread before the
     worker refused!
   - **Result on realpack:** `cicada` (refused on `FabricLoader.getEntrypoints` off-thread) and
     `prickle` (refused on `DetectedVersion.tryDetectVersion` off-thread) stay **refused/failed**,
     never silently promoted from refused to passing. Likewise, a mod that calls
     `CompletableFuture.supplyAsync(x).join()` and catches `CompletionException(Refused)` still
     fails its own stage because the refusal was attributed to it in `SessionLedger`.
5. **Per-thread refusal windows (all 5 sites):**
   - `Boundary.refusalCount()` and `Boundary.refusalAt(int)` index **only `ledger.thread_refusals[current_thread]`**,
     never a global `state.raised` vector.
   - All 5 refusal windows (`Boundary.stageGuard`, `Entrypoints.invoke`, `Driver.fabric`,
     `MixinWeaver.start`, `MixinWeaver.weave`) therefore observe **only refusals raised on the
     calling thread**, eliminating cross-mod refusal bleed while `SessionLedger` guarantees zero
     off-thread refusals are lost.

---

## 5. Exact JDK 25 thread identity, daemon inheritance, and `commonPool` (B4, B5, M1)

All JDK 25 facts below were verified on Temurin 25.0.5+8 (Linux, non-root, under `unshare -rn`)
with [`Jdk25ThreadProbe.java`](../../crates/decaf-hotspot/spikes/threads/Jdk25ThreadProbe.java)
across `ActiveProcessorCount = 4, 2, 1`:

```text
priority: initial=5 min=1 max=10 iae0=true iae11=true
ueh: newIsGroup=true afterTerm=null setDaemonAfterTermThrew=false
daemonInheritance: childOfDaemonIsDaemon=true
commonPool (procs=4,2,1):
  name=ForkJoinPool.commonPool-worker-1
  daemon=true
  tccl=jdk.internal.loader.ClassLoaders$AppClassLoader
  ueh=java.lang.ThreadGroup[name=InnocuousForkJoinWorkerThreadGroup,maxpri=10]
tpeFactorySame=true
```

### 5.1 Daemon flag inheritance & `setDaemon` / `isDaemon` (B4)
- **Bug fixed from earlier draft:** Recording `logicalDaemon` at `Thread#start()` is wrong because
  `Thread.<init>` copies the *creating thread's JVM* daemon flag. A thread constructed on a
  forced-daemon worker would wrongly inherit `true` even when its creator is logically non-daemon.
- **Exact design:**
  - Add an `INIT` hook on every `Thread.<init>(...)` constructor: immediately after construction,
    `ModThreads.onConstruct(Thread t)` sets `LOGICAL_DAEMON.put(t, logicalDaemon(Thread.currentThread()))`,
    inheriting from the creator's **logical** daemon flag (where the dispatch thread's logical
    daemon flag is `false`, matching a real Java `main` / `Server thread`).
  - `Thread#setDaemon(boolean on)` (`MODEL`): matches JDK 25's exact `isAlive()` rule — if
    `t.isAlive()`, throw `new IllegalThreadStateException()` (matching JDK 25, where calling
    `setDaemon` on a `TERMINATED` thread does *not* throw!); otherwise update `LOGICAL_DAEMON.put(t, on)`.
    Never clears JVM daemonization on a thread about to start; `ModThreads.start(t)` still calls
    `t.setDaemon(true)` on the JVM object while `t.getState() == Thread.State.NEW`.
  - `Thread#isDaemon()` (`MODEL`): returns `LOGICAL_DAEMON.getOrDefault(t, t.isDaemon())`.

### 5.2 Thread IDs and default names (B4)
- Real HotSpot's `Thread.nextThreadID()`, `Thread-N`, `pool-N-thread-M` (`Executors.DefaultThreadFactory`'s
  static `poolNumber`), and `ForkJoinPool.commonPool-worker-N` / `ForkJoinPool-N-worker-M` depend on
  JVM process history (Decaf's `decaf-handle-reaper`, prior sessions, worker scheduling order).
  Our reproducible constant-pool scan (§8.2) finds 5/198 settled mods referencing `getId`/`threadId`
  and 16/198 referencing `getName`.
- **Policy:**
  - `Thread#getId()` and `Thread#threadId()`: change `PASS → COUNT` (JVM-history-dependent).
  - `Thread#getName()`: change `PASS → MODEL`:
    - Track explicitly named threads in `EXPLICIT_NAME` (populated by `Thread.<init>` overloads
      taking a `String name` parameter — e.g., `DhThreadFactory`'s `"DH-Log Ticker Thread[0]"`,
      `ArrayBackedEvent`'s `"Fabric event invoker generator"`, `PrickleMCFabric`'s
      `"PrickleMC-Update-Checker"` — and by `Thread#setName(String)` — e.g., `c2me`'s
      `"c2me-worker-0"`, `"c2me-urgent"`, `"c2me-sched"`).
    - If `t` is in `EXPLICIT_NAME`, return `t.getName()` **exact** (0 counts).
    - Otherwise (JVM-assigned `Thread-N`, `pool-N-thread-M`, `ForkJoinPool...-worker-N`, or the
      unmodelled harness thread name), **`COUNT`** the call (never returning a JVM-history-dependent
      or `"decaf-jvm"` name as exact!).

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

- **Policy for `Thread` metadata & factory methods (M1, m2, m5):**
  - `Thread#setPriority(int)` / `Thread#getPriority()`: **`GUARD`** — run the exact JDK method
    when the target is `Thread.currentThread()` or a current-session `ModThreads` thread; refuse on
    `decaf-handle-reaper` or JVM threads. (Restore dispatch thread priority to `NORM_PRIORITY` at
    session open, **m3**.)
  - `Thread#setUncaughtExceptionHandler` / `getUncaughtExceptionHandler`: **`MODEL`** via
    `ModThreads` — store the mod's handler in a weak map while keeping Decaf's wrapper installed on
    the JVM thread; `getUncaughtExceptionHandler()` returns the mod's handler if set, else
    `t.getThreadGroup()` while `t.getState() != Thread.State.TERMINATED`, else `null` after
    termination (matching `Jdk25ThreadProbe`: `newIsGroup=true afterTerm=null`, **m2**).
  - `ThreadPoolExecutor#getThreadFactory()` (and `ScheduledThreadPoolExecutor#getThreadFactory()`):
    **`MODEL`** — return the **mod's original `ThreadFactory`** (unwrapped from `ModThreads.wrapFactory`),
    matching `Jdk25ThreadProbe`: `tpeFactorySame=true` (**m2**).
  - `Thread#getState()`: **`PASS`** (exact `Thread.State`, same visibility class as already-passing
    `isAlive()`).
  - `Thread#getThreadGroup()`: stays **`COUNT`** (`ThreadGroup` itself stays `REFUSE`).
  - `LockSupport#park*` / `unpark`: `park*` exact on mod threads (`PASS`/`GUARD` with launch-bound
    awareness); `unpark(Thread)` `GUARD`ed to current-session mod threads or `Thread.currentThread()`
    (never unparking `decaf-handle-reaper` or JVM threads, **m5**).

### 5.4 `ForkJoinPool.commonPool()` and `wrapFactory` TCCL honesty (B5)
- **`wrapFactory` MUST NOT override TCCL:** Real Java inherits the creating thread's TCCL inside
  `Thread.<init>` (verified in Spike 1). `ModThreads.wrapFactory(delegate)` calls
  `delegate.newThread(r)` and leaves whatever TCCL `Thread.<init>` inherited or `delegate` set
  completely untouched.
- **Per-launch `commonPool` substitute for `CompletableFuture.*Async(fn)` (no-executor overloads):**
  - On JDK 25 (verified across 4, 2, and 1 CPUs), `CompletableFuture.runAsync(r)` / `supplyAsync(s)`
    runs on `ForkJoinPool.commonPool-worker-N`, `isDaemon() == true`, **`TCCL == AppClassLoader`**,
    `UEH == InnocuousForkJoinWorkerThreadGroup`.
  - Exposing the real `AppClassLoader` would leak Decaf's parent classpath/shims (`getSystemClassLoader`
    is `REFUSE` at `Policy.java:280`), while substituting `FabricClassLoader` as TCCL gives a **wrong
    exact answer** where real Java gives `AppClassLoader`!
  - **Honest rule:** Per-launch `ModThreads.launchCommonPool()` creates daemon workers named
    `ForkJoinPool.commonPool-worker-N` (whose `getName()` counts per §5.2 because it is not a
    mod-set explicit name) and marks them with `COMMON_POOL_WORKER = true`. When a mod calls
    `Thread#getContextClassLoader()` on a `COMMON_POOL_WORKER` thread, `Boundary` **`COUNT`s** it
    (never falsely returning `FabricClassLoader`, and never exposing Decaf's `AppClassLoader`).
- **`java.base` paths that still reach the REAL `ForkJoinPool.commonPool()` (explicitly enumerated):**

| `java.base` API reaching real `commonPool()` | Stage 3 policy | Reason |
|---|---|---|
| `CompletableFuture#runAsync(Runnable)`, `supplyAsync(Supplier)`, `*Async` without `Executor` | `MODEL` → `ModThreads.launchCommonPool()` | Intercepted at mod call site; never touches real `commonPool()`. |
| `CompletableFuture#orTimeout`, `completeOnTimeout`, `delayedExecutor` | **Stays `COUNT`** | JDK 25's `CompletableFuture.Delayer` uses a JVM-global `ScheduledThreadPoolExecutor` + `ForkJoinPool.commonPool()`; call-site redirect cannot stop internal scheduling. |
| `ForkJoinTask#fork`, `invoke`, `invokeAll` (from non-FJ thread) | **Stays `COUNT`** | Calls `ForkJoinPool.commonPool()` internally inside `java.base`. |
| `Executors#newWorkStealingPool` | `MODEL` → supervised per-launch `ForkJoinPool` | Constructed with `ModThreads.wrapForkJoinFactory(...)`; never touches `commonPool()`. |
| `Executors#newVirtualThreadPerTaskExecutor` | **Stays `COUNT`** (deferred to Stage 4) | Runs on JVM-global `ForkJoinPool` virtual-thread carrier pool. |
| Non-async `CompletableFuture` dependents (`thenApply`, `thenRun`) | Safe once no mod task enters real `commonPool()` | Only run on whichever thread completes the stage (dispatch or supervised worker). |

---

## 6. Per-thread `MixinWeaver` counters & worker class-loading natives (B6, B7, M3)

### 6.1 Preserving the per-thread `MixinWeaver` counter invariant (B6)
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
  - **Fix (Stage 0):**
    1. Track a per-thread counted-call total (`THREAD_COUNTED_CALLS: Cell<u64>` in Rust, mirrored
       into `SessionLedger.thread_counted`), incremented whenever that thread counts a call.
    2. Change `counted_total` to use non-panicking `bridge::try_with_thread_counted` (admitting both
       `Dispatch` and `ModWorker(session_id)`, returning that thread's own count, and rejecting any
       stale/outside thread with a **counted refusal**, never an `InternalError` panic!).
    3. **Happens-before propagation:** If a worker executes a counted call and the dispatch thread
       later synchronizes on that worker via `Thread#join()` or `Future#get()` (or receives a
       counted placeholder, which already refuses on use), propagate `worker.counted_calls` into the
       joining thread's `THREAD_COUNTED_CALLS` at the `join`/`get` boundary so plugin decisions that
       actually depend on joined worker results still mark `selectionCounted` deterministically.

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

## 7. File-epoch interaction, honesty vs. determinism, and `STATE` lock order (M4, m6)

### 7.1 Separating honesty from determinism (M4)
Two distinct properties govern cross-thread file-model operations:

- **Honesty:** Every answer served by the VFS model must be **a legal JDK 25 execution outcome**.
  Because every `Boundary.model` (file) and `Boundary.io` call serializes on `STATE.lock()`, the
  VFS has a single total linear order; any read or write served in that order is a legal real-Java
  interleaving (and `sandbox.md` rule 4 already counts any call on a path held open by a stream).
- **Determinism:** Even when an answer is legal for *one* interleaving, an unsynchronized write on
  one thread racing a read on another can return different legal answers across machines or runs.

### 7.2 Formal File-Epoch Rules (E1–E5)

| Rule | Operation | File-epoch effect | Justification (Honesty vs Determinism) |
|---|---|---|---|
| **E1** | Starting a supervised thread (`Thread#start`, `ThreadPoolExecutor#execute`/`submit`, `CompletableFuture#*Async`) with zero file ops | **Clean** | *Honesty & Determinism:* no VFS state touched (`DhLogger`, `c2me`, `ArrayBackedEvent` leave epoch clean). |
| **E2** | `ModWorker` performs a read-only VFS call (`io_epoch::read_only_file_member`) or `JarRoots` zip read | **Clean** (records `worker_read_paths` if VFS) | *Honesty:* linearizable under `STATE.lock()`. *Determinism:* read-only against immutable/previously written state; if the **dispatch thread** subsequently writes a path in `worker_read_paths` without a join edge, set the epoch symmetrically so dispatch-write vs worker-read races are handled identically to E3! |
| **E3** | `ModWorker` performs **any VFS mutation** (write, create, mkdir, delete, move, copy, or write-open) | **Sets epoch** (`io_set_epoch`) under `STATE.lock()` | *Determinism choice (not an honesty violation):* linearizable under `STATE.lock()` would still be a legal JDK outcome, but without happens-before tracking between the worker and dispatch thread, later dispatch reads would depend on OS scheduling. Setting the epoch forces subsequent VFS calls to count cleanly rather than vary across runs. |
| **E4** | `ModWorker` hits any counted call not on `io_epoch::file_inert_tier` at its `OperandTier` | **Sets epoch** (`io_set_epoch`) under `STATE.lock()` | *Honesty:* identical to Round 5 on the dispatch thread (`prickle`'s `URL#openConnection`, `better-stats`'s `DatagramSocket`). |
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

### 7.4 In-flight worker native drain before `Vm::destroy_bounded` (m6)
Spike 1 proved `DestroyJavaVM()` does not wait for parked daemon threads. However, if a daemon
worker thread is **currently inside a Rust JNI native holding `STATE`** when `DestroyJavaVM()`
runs, HotSpot blocks the thread on return to Java and `STATE` remains locked for the rest of the
process.

**Mitigation:** Maintain an atomic counter `IN_FLIGHT_WORKER_NATIVES: AtomicUsize` incremented on
entry to every `ModWorker`-admitted native (with an RAII drop guard) *after* checking
`LIFECYCLE == ACTIVE`. After `close_with_host` flips `LIFECYCLE` to `STARTING_OR_CLOSING`,
`ModThreads.teardown` spins/waits (bounded, e.g., 250 ms) until `IN_FLIGHT_WORKER_NATIVES == 0`
before `Vm::destroy_bounded` can run.

### 7.5 Empirical `all-198` Mixin-selection epoch chain (Spike 2, `2c8a424b8`)

Instrumenting `io_epoch::trace_epoch` after `host.restore_files(files_before_plugins)` on
`2c8a424b8` yielded the exact first JVM-phase epoch tainter for `base192` and each of the 6 dropped
mods:

| Launch | Booted? | First JVM-phase epoch tainter (after `restore_files`) | Failure during Mixin selection |
|---|---|---|---|
| `base192` (192 kept mods) | **Yes** | `java/util/Properties#store(OutputStream, String)` (post-Mixin, during entrypoints) | None — Mixin selection completes with clean epoch |
| `base192 + distanthorizons` | No | **`java/util/concurrent/ThreadPoolExecutor#execute(Runnable)`** (`DhLogger.<clinit>`, followed by `DhThreadFactory` calling `Thread#setPriority(int)` once `execute` runs!) | Kiwi `File#listFiles(FileFilter)` refused |
| `base192 + c2me-fabric` | No | **`io/netty/util/internal/PlatformDependent#isWindows()Z`** (precedes `Thread#start()` ×3) | Kiwi `File#listFiles(FileFilter)` refused |
| `base192 + vmp-fabric` | No | `java/util/Properties#store(OutputStream, String)` | `Files#newOutputStream` refused (and `LogManager#getContext(false)`) |
| `base192 + servercore` | No | (direct refusal) | `FileChannel#open` refused |
| `base192 + do-a-barrel-roll` | No | `org/spongepowered/asm/service/IMixinService#getLogger(String)` | `Files#newInputStream` → `InputStream#read([B)I` refused |
| `base192 + zfastnoise` | No | `java/util/Properties#store(OutputStream, String)` | `Files#newInputStream` → `InputStream#read([BII)I` refused |
| `all-198` | No | `io/netty/util/internal/PlatformDependent#isWindows()Z` (from `c2me-fabric`, before `distanthorizons`) | Kiwi `File#listFiles(FileFilter)` refused |

**Honest DH & c2me expectations (M1, m4):**
- With both `ThreadPoolExecutor#execute` AND `Thread#setPriority` exact (Stage 3),
  `base192 + distanthorizons` **passes Mixin selection** (clearing Kiwi's refusal and allowing the
  193-mod pack's entrypoints to run — moving `greedy-198`'s booted set from 192 → 193, where DH's
  `server` entrypoint still fails later on the unrelated `dhcomgithubluben/zstd/Zstd#native member`
  JNI refusal).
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
| `java/lang/Thread#start()V` | 3 | 3 | 3 | 0 | `c2me-fabric` (Mixin selection) | Cleared (0 counts; `outlived session` at window end) |
| `java/util/concurrent/ThreadPoolExecutor#execute(Ljava/lang/Runnable;)V` | 2 | 2 | 2 | 0 | `distanthorizons` (Mixin selection) | Cleared (0 counts alongside `setPriority`; `outlived session` at window end) |
| `java/util/concurrent/CompletableFuture#runAsync(Ljava/lang/Runnable;Ljava/util/concurrent/Executor;)Ljava/util/concurrent/CompletableFuture;` | 2 | 2 | 0 | 2 | `cicada` (1), `prickle` (1) (entrypoints; both refuse on placeholder today) | `CompletableFuture` count cleared; **both mods remain failed** via §4.3 off-thread attribution (`cicada` → `FabricLoader.getEntrypoints`; `prickle` → `DetectedVersion` + `URL#openConnection`) |
| `java/util/concurrent/CompletableFuture#supplyAsync(Ljava/util/function/Supplier;)Ljava/util/concurrent/CompletableFuture;` | 1 | 1 | 0 | 1 | `better-stats` (1) (entrypoint; refuses on placeholder today) | `CompletableFuture` count cleared via `launchCommonPool()`; worker hits `DatagramSocket` / `NetworkInterface` counts attributed to `better-stats` |
| *(Game-model key, not JDK threads)* `net/minecraft/util/Util#backgroundExecutor()Lnet/minecraft/TracingExecutor;` | 1 | 1 | 0 | 1 | `base192` entrypoint | Owned by game-models lane |

**Total dynamic JDK thread/async counts on `2c8a424b8`:** **8 calls across 4 members in 5 settled
mods**, plus **3 bridge refusals** (`cicada`, `prickle`, `better-stats`).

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

## 10. Staged implementation plan (M2, m7)

Every stage below is **independently honest** (no stage hangs where today Decaf counts, and no
stage breaks existing invariants) and **independently testable** with explicit revert proofs.

### Stage 0 — Concurrency Hardening, Per-Thread Windows, `Counted.total()` Fix & `SessionLedger`

**Scope:**
- Fix `Counted.total()` (`src/mixin/mod.rs:50-53`): track per-thread `THREAD_COUNTED_CALLS`,
  replace panicking `bridge::with` with non-panicking `try_with` (counted refusal on un-admitted
  threads, never `InternalError`). Keep `FabricClassLoader.COUNTED_LOADS` and `MixinWeaver.OWN_COUNTS`
  strictly `ThreadLocal` (**B6**).
- Introduce `SessionLedger` (`session_id`-keyed) and per-thread refusal windows for
  `Boundary.refusalCount()` / `refusalAt(int)` across all 5 refusal windows (**B3, M6**). Route
  `log_refusal`, `log_raised`, and `context_refusal` into `SessionLedger` instead of global
  `OUTSIDE_CONTEXT`/`REENTRANT_REFUSALS` (**B1, B2**).
- Harden shared Java state: `ModClassLoader` atomic counters, `Rewrite.SUPERCLASS` `finally`,
  `MixinWeaver.selectedRead` `volatile` (**no extra `ReentrantLock` — M3**), thread-safe
  `Boundary.CONSOLES`, `Bridge` dispatch gate before `LOOKUP`/`HANDLE_LOCK` mutation, and
  dispatch-thread ambient reset (interrupt flag, priority, UEH at session open — **m3**).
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

### Stage 1 — `ModThreads` Supervision, Transitive Attribution, Window-End Protocol & JVM Poisoning

**Scope:**
- Implement `decaf.rt.sandbox.ModThreads`:
  - Per-launch `session_id`, total thread-start cap (`DECAF_MAX_MOD_THREADS`, default 64, throwing
    Java-constructed `new Refused(...)` — **m1**).
  - Logical `isDaemon` inherited at `Thread.<init>` (`INIT` hook) from creator's logical flag,
    updated by `setDaemon` (`isAlive()` check), forced JVM `setDaemon(true)` before `start()`
    (**B4**).
  - `EXPLICIT_NAME` tracking + `Thread#getName` (`MODEL`: exact for explicit names, `COUNT` for
    JVM defaults) and `Thread#getId`/`threadId` (`COUNT`) (**B4**).
  - Wrapper UEH (capturing `Refused` + contained stderr + `getUncaughtExceptionHandler` returning
    `ThreadGroup` when unset and `null` after termination — **m2**) + launch-scoped default UEH.
  - `wrapFactory` preserving inherited TCCL + `ThreadPoolExecutor#getThreadFactory` unwrapping
    (**B5, m2**); `ModThreads.launchCommonPool()` with `COMMON_POOL_WORKER` counted-TCCL rule
    (**B5**).
  - Transitive mod attribution (`FabricClassLoader.modIdOf`, `StackWalker`, task wrappers for
    executors and `CompletableFuture` chains — **B3**).
  - Window-end protocol: bounded one-shot drain, deterministic `hotspot: mod thread outlived session`
    / `pending scheduled task` keys, durable late-event `SessionLedger`, `IN_FLIGHT_WORKER_NATIVES`
    drain before `Vm::destroy_bounded` (**m6**), and **refusing Session N+1 if any prior-session
    mod thread is still alive** (**B1, B2**).
- **Mod-facing policy unchanged (`Thread#start` and blocking primitives stay `COUNT`)** so Stage 1
  introduces zero hang risk (**M2**). Expose an explicit test-only hook (`ModThreads.startForTest`,
  gated behind a test-only system property, inaccessible to mod bytecode) to exercise every
  supervision invariant directly in Stage 1.

**Tests (using `ModThreads.startForTest` + deterministic `CountDownLatch` handshakes):**
- **Logical-daemon & shutdown test:** spawn a non-daemon worker (plus a child thread constructed
  *inside* that forced-daemon worker, asserting child's logical `isDaemon() == false` — **B4**!),
  block it in `Semaphore.acquireUninterruptibly()`, assert `Vm::destroy_bounded` returns `Ok(())`
  well within its 5 s deadline (no flaky ms wall-clock threshold — **m7**).
- **Default name & ID honesty test:** verify `getId()`/`threadId()` and un-named `Thread-N`
  `getName()` are `COUNT`, while `new Thread(r, "my-worker").getName()` answers `"my-worker"` exact.
- **Window-end & durable late-event test (replaces old Stage 2 loss test — B1/B2):**
  1. Worker blocked past window end → session deterministically records `outlived session` (never
     `ran-clean`).
  2. Latch releases worker *after* `close_with_host` to throw a `Refused` → verified recorded in
     Session 1's durable `SessionLedger.late_events` (not dropped, not in global `OUTSIDE_CONTEXT`).
  3. Attempting to open Session 2 while Session 1's un-stoppable worker is still alive is **refused**
     with `"JVM poisoned by 1 surviving mod thread(s)"` (**B2**).
  4. When Session 1's worker exits cooperatively at teardown, Session 2 opens cleanly with zero
     counts/refusals from Session 1.
- **Attribution + latch-synchronized concurrent entrypoint test (B3, M2):** worker spawned by Mod A
  waits on `modBEntered` latch, then triggers a refusal while Mod B is inside `stageGuard`, then
  releases `workerRefused` latch before Mod B returns → assert Mod B's `stageGuard` **passes** and
  Mod A's report entry **fails**!
- **Thread-start cap test (m1):** start & join 64 short threads, then start thread 65 → refuses at
  65 (proving total-starts cap, independent of exit timing, with Java-constructed `Refused`).
- **UEH & `getThreadFactory` identity tests (m2):** unset UEH returns `ThreadGroup` while alive and
  `null` after termination; uncaught exception writes 0 bytes to real process stderr;
  `tpe.getThreadFactory() == originalFactory`.

**Revert proof:**
- Reverting the `Thread.<init>` logical-daemon hook makes the child-of-forced-daemon assertion fail
  (`true` instead of `false`).
- Reverting forced JVM daemonization makes the `acquireUninterruptibly` `Vm::destroy_bounded` test
  fail with `VmError::ShutdownTimeout`.
- Reverting durable late-event routing causes the post-close refusal to vanish from `SessionLedger`.
- Reverting the Session N+1 poison check lets Session 2 open while Session 1's worker is still alive.

---

### Stage 2 — Cross-Thread File-Model Serialization, Lock-Order Audit & Rules E1–E5

**Scope:**
- Admit `ThreadContext::ModWorker(session_id)` to `sandbox.rs` (`model` for files, `io`, `count`,
  `write_console`, `refusalCount`/`refusalAt`) and `Counted.total()`, incrementing
  `IN_FLIGHT_WORKER_NATIVES` around every worker native.
- Keep all `Bridge` shim/loader natives (`call`, `invoke*`, `object*`, `getStatic`, `getField`,
  `linkVirtual`, `declaredRoute`, `alias`) strictly `Dispatch`-only (`Fail::OffThreadBridge`),
  attributed to the worker's mod in `SessionLedger`.
- Implement Rules E1–E5 (§7.2): clean epoch on zero file ops (E1) and read-only worker VFS /
  `JarRoots` calls (E2, with symmetric taint if dispatch later writes a worker-read path); taint on
  any worker VFS write (E3) or non-inert counted call (E4).
- Enforce and test the `STATE` lock-order invariant (§7.3: zero JNI calls inside `with_model` /
  `with_state`).

**Tests (using Stage 1's `ModThreads.startForTest` + `CountDownLatch` handshakes):**
- **Clean-epoch fixture (E1, E2):** worker reads a known VFS file and a `JarRoots` entry; dispatch
  thread then calls `File#listFiles(FileFilter)` on a missing directory → exact `null`, 0 counts,
  clean epoch.
- **Off-thread VFS write & symmetric race fixtures (E3, E2-sym):** worker writes `config/a.txt`
  (or worker reads `config/a.txt` then dispatch writes `config/a.txt`) → epoch is set; subsequent
  main-thread `Files.exists` is counted.
- **Off-thread `Bridge` & `SymbolicCall` link refusal fixture (B7):** worker calls a game/loader
  shim (`FabricLoader.isModLoaded` and an inherited shim via `SymbolicCall`) → refuses cleanly with
  `Fail::OffThreadBridge`, attributed to the worker's mod in `SessionLedger`, never panicking into
  `InternalError`.
- **Worker Mixin class-load test (B7):** worker loads a Mixin-woven mod class → `MixinWeaver.weave`
  succeeds without `WrongThread` or `InternalError`.

**Revert proof:**
- Reverting Rule E3 causes the off-thread write fixture's subsequent main-thread read to answer
  without counting.
- Reverting `ModWorker` admission in `refusalCount`/`Counted.total` causes the worker class-load
  test to fail with `WrongThread` / `InternalError`.

---

### Stage 3 — Atomic Cutover: Exact `Thread#start`, Pools, `CompletableFuture#*Async` & Blocking Primitives Together

**Scope (landed atomically so nothing can hang on unstarted threads or spin-loop on counted `sleep`/`wait` — M2):**
- `Thread#start` → `MODEL` (`ModThreads.start`).
- `ThreadPoolExecutor` & `ScheduledThreadPoolExecutor` constructors / `setThreadFactory` → wrap
  factory via `ModThreads.wrapFactory`; execution & lifecycle methods (`execute`, `submit`,
  `schedule*`, `shutdown`, `shutdownNow`, `awaitTermination`, `getQueue`, etc.) → exact on
  supervised pools.
- `Executors.new*` → real supervised JDK pools (retiring `InlineExecutor`; `newWorkStealingPool`
  uses supervised per-launch `ForkJoinPool`; `newVirtualThreadPerTaskExecutor` stays `COUNT`).
- `CompletableFuture#*Async` → exact with explicit executor; no-executor overloads routed to
  `ModThreads.launchCommonPool()` (`getContextClassLoader()` counted per **B5**).
  **`orTimeout`, `completeOnTimeout`, `delayedExecutor`, and `ForkJoinTask#fork/invoke` stay `COUNT`**
  (**B5**).
- Exact `Thread` metadata & blocking primitives landed in the same commit:
  - `Thread#setPriority`/`getPriority` (`GUARD`, **M1**), `Thread#setContextClassLoader` (`MODEL`),
    `Thread#setUncaughtExceptionHandler`/`getUncaughtExceptionHandler` (`MODEL`), `Thread#getState`
    (`PASS`).
  - `Thread#sleep`, `Thread#onSpinWait`, `Thread#yield`, `Thread#join`, `Object#wait`/`notify`/
    `notifyAll`, `TimeUnit#sleep`/`timedWait`/`timedJoin`, `CountDownLatch#await`,
    `LockSupport#park*` (`PASS`) and `Thread#interrupt` / `LockSupport#unpark` (`GUARD` to
    current-session mod threads + self — **m5**).
- **Sunrise guard (B1 item 3):** Keep real mod threads gated off inside Sunrise's post-entrypoint
  in-game phase until Stage 4's persistent bridge session lands.

**Tests & realpack gates:**
- **`distanthorizons` + Kiwi fixture (M1):** `DhLogger`-shaped `ThreadPoolExecutor` +
  `DhThreadFactory` (`setPriority(5)`, `setDaemon(true)`, explicit name) + `while(true) { Thread.sleep(1000); }`
  started during Mixin selection, followed by Kiwi's `File#listFiles(FileFilter)` → Mixin selection
  succeeds, 0 `ThreadPoolExecutor#execute` / `setPriority` / `sleep` counts, clean file epoch,
  deterministic `outlived session` key at window end, `Vm::destroy_bounded` succeeds within 5 s.
- **`c2me` flowsched fixture:** `WorkerThread` (`acquireUninterruptibly` + `onSpinWait`) +
  `UrgentWorkerThread` + `SingleThreadExecutor` (`sync.wait()`) → 0 `Thread#start` / `wait` /
  `onSpinWait` counts, clean epoch, `Vm::destroy_bounded` succeeds within 5 s.
- **`CompletableFuture` honesty fixtures (B5):**
  - explicit-executor `runAsync`: verifies `ThreadLocal` isolation (truly off-thread) and inherited TCCL;
  - no-executor `supplyAsync(Supplier)`: verifies worker does **not** run on JVM-global
    `ForkJoinPool.commonPool()`, and **`getContextClassLoader()` is `COUNT`ed** (never falsely
    returning `FabricClassLoader`!).
- **Realpack verification on `2c8a424b8`:**
  - `base192 + distanthorizons`: **passes Mixin selection** (Kiwi no longer refused; 192 → 193
    booted mods; DH's `server` entrypoint still fails later on `Zstd#native member`, **m4**).
  - `c2me-fabric`: `Thread#start` drops 3 → 0 (remaining Mixin-selection blockers are
    `PlatformDependent` / `Runtime#maxMemory` / `System#setProperty` in the calls lane).
  - `cicada` and `prickle`: `CompletableFuture#runAsync` count drops to 0, **and both mods remain
    refused/failed** via attributed off-thread refusals (**B3**).
  - `better-stats`: `CompletableFuture#supplyAsync` count drops to 0; worker counts attributed to
    `better-stats`.

**Revert proof:**
- Reverting `Thread#setPriority` exactness re-taints the file epoch in `DhThreadFactory.newThread`
  and breaks the `distanthorizons` + Kiwi gate (**M1**).
- Reverting `COMMON_POOL_WORKER` counted-TCCL makes the `supplyAsync` honesty test fail by exposing
  a wrong TCCL (**B5**).
- Reverting `Thread#sleep` / `Object#wait` exactness causes the DH / c2me fixtures to hit `sleep`/`wait`
  counts immediately.

---

### Stage 4 — Remaining Concurrency Surface & Sunrise Persistent In-Game Session

**Scope:**
- Supervised stand-ins for `java.util.Timer` (backed by 1-thread supervised
  `ScheduledThreadPoolExecutor`), `java.lang.ref.Cleaner` (backed by `ModThreads.wrapFactory`), and
  virtual threads (`Thread.ofVirtual` / `Thread.startVirtualThread` / `Thread$Builder` /
  `Executors.newVirtualThreadPerTaskExecutor`).
- Persistent bridge session across Sunrise game ticks (`embed.rs` / `engine_hotspot.rs`): keep
  `LIFECYCLE == ACTIVE` for the world's lifetime, enforce one-JVM-per-world when un-stoppable mod
  threads exist (**B2**), drain `BlockableEventLoop#execute` (`MinecraftServer#execute`) on the
  main tick thread, and wire `SessionLedger` into Sunrise's live health/verdict monitor.

**Tests & revert proof:**
- `Timer` / `Cleaner` / virtual-thread daemon & teardown tests; multi-tick Sunrise test where a mod
  worker enqueues a game mutation via `server.execute(...)` that runs cleanly on the next tick
  without `Fail::OffThreadBridge`.

---

## Stage summary

| Stage | Primary deliverable | Independently testable & honest? | Key safety invariant |
|---|---|---|---|
| **0** | `Counted.total()` per-thread + non-panicking fix, per-thread refusal windows (5 sites), `SessionLedger`, `ModClassLoader`/`MixinWeaver` hardening, dispatch-thread reset | Yes (no policy change) | Zero `InternalError` panics; `COUNTED_LOADS` stays per-thread; no extra weaver lock |
| **1** | `ModThreads` supervision, `<init>` logical-daemon inheritance, `getName`/`getId` honesty, transitive mod attribution, window-end protocol, durable late-event ledger, Session N+1 poison gate | Yes (via test-only `startForTest` + latches; mod policy unchanged so zero hang risk) | Timing-independent verdict; zero lost late refusals; stale threads never bleed into N+1 |
| **2** | `ModWorker` serialized file-model access, `STATE` lock-order audit, Rules E1–E5, `IN_FLIGHT_WORKER_NATIVES` drain | Yes (via `startForTest` + latches) | `Bridge` stays `Dispatch`-only; no JNI calls under `STATE`; E3/E2-sym prevent racy exact VFS answers |
| **3** | Atomic cutover: `Thread#start`, pools, `Executors`, `CompletableFuture#*Async`, `setPriority`/`getPriority`, and all blocking primitives together | Yes (atomic flip prevents both hangs and spin-loops) | Clears all 8 dynamic thread/async counts; `base192 + distanthorizons` passes Mixin selection; `cicada`/`prickle` remain attributed failures |
| **4** | `Timer`, `Cleaner`, virtual threads, Sunrise persistent tick session + one-JVM-per-world policy | Yes | Game-state mutations stay single-threaded on Sunrise's tick thread |

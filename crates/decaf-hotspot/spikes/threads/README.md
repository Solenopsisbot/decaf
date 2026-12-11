# Thread Execution Design Validation Spikes

> **SPIKE CODE ONLY — NOT PRODUCTION.**
> These standalone programs validate specific JDK 25 / HotSpot JNI behaviors cited in
> [`docs/hotspot/threads.md`](../../../../docs/hotspot/threads.md). They are not part of
> `decaf-hotspot`'s build, `rt.jar`, or CI gates.

## Files

- [`ThreadSemanticsSpike.java`](ThreadSemanticsSpike.java): validates JDK 25 `Thread` lifecycle
  invariants that constrain Decaf's supervised mod-thread design:
  1. Logical `isDaemon()` vs JVM-daemon enforcement (`setDaemon(true)` before `start()`;
     `IllegalThreadStateException` after `start()`).
  2. `Thread` subclasses overriding `run()` (`c2me`'s `WorkerThread`, `UrgentWorkerThread`,
     `SingleThreadExecutor`) vs `Runnable` targets.
  3. Context class loader (`TCCL`) inheritance at `Thread.<init>` rather than `Thread.start()`.
  4. `UncaughtExceptionHandler` delivery for `Thread` subclasses without rewriting `run()`.
  5. `Semaphore.acquireUninterruptibly()` ignoring `Thread.interrupt()` (proving why interrupt-only
     shutdown cannot stop `c2me`'s flowsched workers).
- [`destroy_vm_spike.c`](destroy_vm_spike.c): minimal JNI Invocation API probe proving that
  HotSpot 25's `DestroyJavaVM()` blocks indefinitely when a mod spawns a non-daemon thread parked
  in `Semaphore.acquireUninterruptibly()`, whereas daemonizing mod threads at `Thread#start`
  allows `DestroyJavaVM()` to finish in milliseconds.

## Running in agentbox

```sh
export PATH=/opt/jdk25/bin:$PATH
javac --release 25 -d /tmp/threads-spike crates/decaf-hotspot/spikes/threads/ThreadSemanticsSpike.java
unshare -rn java -cp /tmp/threads-spike ThreadSemanticsSpike

gcc -O2 -I/opt/jdk25/include -I/opt/jdk25/include/linux \
  crates/decaf-hotspot/spikes/threads/destroy_vm_spike.c \
  -L/opt/jdk25/lib/server -Wl,-rpath,/opt/jdk25/lib/server -ljvm -lpthread \
  -o /tmp/threads-spike/destroy_vm_spike
unshare -rn /tmp/threads-spike/destroy_vm_spike /tmp/threads-spike daemon
unshare -rn /tmp/threads-spike/destroy_vm_spike /tmp/threads-spike nondaemon
```

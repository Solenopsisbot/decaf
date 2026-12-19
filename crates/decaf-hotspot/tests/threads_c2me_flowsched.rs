//! The three C2ME opening workers run unjoined on their actual platform threads.
#[path = "support/opening.rs"]
mod opening;

#[test]
fn flowsched_and_monitor_workers_during_selection() {
    opening::run(
        "c2me",
        r#"
abstract class Base {
    static final CountDownLatch ready = new CountDownLatch(3);
    static {
        new WorkerThread().start();
        new UrgentWorkerThread().start();
        new SingleThreadExecutor().start();
    }
}
class WorkerThread extends Thread {
    public void run() {
        Thread.onSpinWait();
        Base.ready.countDown();
        new Semaphore(0).acquireUninterruptibly();
    }
}
class UrgentWorkerThread extends WorkerThread {}
class SingleThreadExecutor extends Thread {
    final Object sync = new Object();
    public void run() {
        synchronized (sync) {
            Base.ready.countDown();
            try { for (;;) sync.wait(); }
            catch (InterruptedException e) { throw new AssertionError(e); }
        }
    }
}
"#,
        3,
        0,
    );
}

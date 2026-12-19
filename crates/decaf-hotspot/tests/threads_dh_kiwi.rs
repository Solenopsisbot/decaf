//! Abstract plugin superclass initialization starts DH's ticker before Kiwi's file probe.
#[path = "support/opening.rs"]
mod opening;

#[test]
fn superclass_ticker_during_mixin_selection() {
    opening::run(
        "distanthorizons",
        r#"
abstract class Base {
    static final CountDownLatch ready = new CountDownLatch(1);
    static {
        var pool = new ThreadPoolExecutor(1, 1, 0L, TimeUnit.SECONDS,
                new LinkedBlockingQueue<>(), new DhThreadFactory());
        pool.execute(() -> {
            if (!Thread.currentThread().isDaemon()) throw new AssertionError();
            ready.countDown();
            try { for (;;) Thread.sleep(1000); }
            catch (InterruptedException e) { throw new AssertionError(e); }
        });
    }
}
class DhThreadFactory implements ThreadFactory {
    public Thread newThread(Runnable work) {
        Thread t = new Thread(work, "DhLogger");
        t.setPriority(5);
        t.setDaemon(true);
        return t;
    }
}
"#,
        1,
        1,
    );
}

//! Retained Rust allocations in a dedicated test binary, excluding javac and jar loading.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: both methods forward the caller's pointer and layout to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[test]
fn ten_thousand_catches_preserve_the_escaped_exception_with_bounded_history() {
    let fixture = Fixture::build(
        "exception-memory",
        &[(
            "demo/Probe.java",
            include_str!("fixtures/exception_memory/Probe.java"),
        )],
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
    // Inspecting the log before an entrypoint must not force an eager
    // diagnostic copy of every subsequent call.
    assert_eq!(host.calls().len(), host.invocations().len());
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let mut expected = include_str!("fixtures/exception_memory/java25.txt").lines();
    assert_eq!(fixture.text_on(&mut host, "run"), expected.next().unwrap());
    let growth = LIVE.load(Ordering::Relaxed).saturating_sub(before);
    let peak = PEAK.load(Ordering::Relaxed).saturating_sub(before);
    eprintln!("10,000 catches: {peak} peak additional bytes, {growth} retained bytes");
    assert!(
        growth < 1024 * 1024,
        "10,000 catches retained {growth} bytes (limit 1 MiB)"
    );
    assert!(
        peak < 6 * 1024 * 1024,
        "10,000 catches peaked at {peak} extra bytes (limit 6 MiB)"
    );
    assert_eq!(
        fixture.text_on(&mut host, "observe"),
        expected.next().unwrap()
    );
    assert_eq!(host.unknown_host_call_count(), 0);
    // An embedder that asks for the complete history still sees every call.
    let parses = host
        .invocations()
        .iter()
        .filter(|row| row.method.owner == "java/lang/Integer" && row.method.name == "parseInt");
    assert_eq!(parses.count(), 10_000);
}

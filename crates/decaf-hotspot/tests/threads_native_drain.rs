//! This timeout deliberately leaves a running VM, so use a dedicated test process.
use decaf_hotspot::threads_test_support::native_ticket;
use decaf_hotspot::vm::{Vm, VmConfig, VmError};
use std::time::{Duration, Instant};

#[test]
fn held_native_refuses_destroy_and_closes_admission_permanently() {
    let vm = Vm::create(&VmConfig::from_env(".").unwrap()).unwrap();
    let held = native_ticket().expect("admission before shutdown");
    let before = Instant::now();
    // SAFETY: no outstanding VM attachments. The simulated callback holds only
    // the admission ticket, and must prevent the underlying destroy call.
    let result = unsafe { vm.destroy_bounded(Duration::from_millis(100)) };
    assert!(
        matches!(result, Err(VmError::WorkerNativeDrainTimeout(1))),
        "{result:?}"
    );
    assert!(before.elapsed() < Duration::from_secs(2));
    assert!(native_ticket().is_none());
    drop(held);
    assert!(native_ticket().is_none());
}

// A separate test executable owns its own process-wide VM.
use decaf_hotspot::vm::{Vm, VmConfig, VmError};
use std::time::Duration;

#[test]
fn timeout_returns_to_the_embedding_host() {
    let vm = Vm::create(&VmConfig::from_env("").unwrap()).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: no local references or handles escape this attachment.
        let mut env = unsafe { thread.raw_env() };
        let pool = env
            .new_object(
                "java/util/concurrent/ScheduledThreadPoolExecutor",
                "(I)V",
                &[1.into()],
            )
            .unwrap();
        assert!(
            env.call_method(pool, "prestartCoreThread", "()Z", &[])
                .unwrap()
                .z()
                .unwrap()
        );
    }
    // SAFETY: all native workers and references have been released.
    let result = unsafe { vm.destroy_bounded(Duration::from_millis(100)) };
    assert!(matches!(result, Err(VmError::ShutdownTimeout)));
}

// A separate test executable owns its own process-wide VM, here under the `lowmem` profile.
//
// `vm::trim_heap` is how a host gives SerialGC's committed heap back (docs/hotspot/vm.md,
// "Sizing lowmem's heap"): the heap grows while a pack loads and never shrinks on its own.
// This inflates the heap with 96 MiB of arrays, drops them, trims once and requires the
// committed heap to fall to under half, in that one call (lowmem's -XX:-ShrinkHeapInSteps).
use decaf_hotspot::vm::{Vm, VmConfig, VmError};
use jni::objects::JObject;

const MIB: u64 = 1 << 20;

#[test]
fn trim_gives_the_heap_back_in_one_call() {
    let mut config = VmConfig::from_env("").unwrap();
    config.options = VmConfig::with_settings(config.java_home.clone(), "", "lowmem", "")
        .unwrap()
        .options;
    let vm = Vm::create(&config).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        let empty = thread.heap_usage().unwrap();
        assert!(empty.used <= empty.committed, "{empty:?}");

        // SAFETY: every reference below is local to this frame on this attachment.
        let mut env = unsafe { thread.raw_env() };
        env.with_local_frame(8, |env| -> jni::errors::Result<()> {
            let held = env.new_object_array(96, "java/lang/Object", JObject::null())?;
            for i in 0..96 {
                env.with_local_frame(2, |env| -> jni::errors::Result<()> {
                    let array = env.new_long_array((MIB / 8) as i32)?;
                    env.set_object_array_element(&held, i, array)
                })?;
            }
            let full = decaf_hotspot::vm::heap_usage(env).unwrap();
            assert!(full.committed >= 96 * MIB, "inflated heap {full:?}");
            Ok(())
        })
        .unwrap();

        // The arrays are unreachable now; only a full collection returns their space.
        let trim = thread.trim_heap().unwrap();
        assert!(trim.before.committed >= 96 * MIB, "{trim:?}");
        assert!(trim.after.used < 32 * MIB, "{trim:?}");
        assert!(
            trim.after.committed < trim.before.committed / 2,
            "one trim should shrink the heap all the way: {trim:?}"
        );
        assert!(trim.pause.as_nanos() > 0);

        // With an exception pending, the heap calls refuse and leave it for the caller.
        // SAFETY: as above.
        let mut env = unsafe { thread.raw_env() };
        env.throw_new("java/lang/IllegalStateException", "pending")
            .unwrap();
        assert!(matches!(
            decaf_hotspot::vm::trim_heap(&mut env),
            Err(VmError::Heap(jni::errors::Error::JavaException))
        ));
        assert!(env.exception_check().unwrap());
        env.exception_clear().unwrap();
        assert!(thread.heap_usage().is_ok());
        thread.detach().unwrap();
    }
    // SAFETY: the attachment has detached and no reference escaped it.
    unsafe { vm.destroy() }.unwrap();
}

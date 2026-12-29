//! Thread-local mod-call nesting tracker (`mod_call` and `native_body`).
//!
//! Each run of mod code the host starts (an entrypoint, a listener, a task, a command, a callback)
//! enters one [`mod_call`], giving it a unique nonzero id on this thread. Inside a JNI native
//! boundary ([`native_body`]), `running` becomes 0 and `caller` holds the enclosing `mod_call`, so
//! callbacks from native code never appear to be the Java code that called the native.
//!
//! Extracted from the clean call-nesting tracker of PR #778's `bridge/live_translations.rs`
//! (audited sound in `review-pr778-driver.md`), without any server-language or translation model.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic id source for [`mod_call`]s, starting from 1.
static MOD_CALLS: AtomicU64 = AtomicU64::new(0);

/// The [`mod_call`]s of this thread, 0 for none.
#[derive(Clone, Copy)]
struct Calls {
    /// The one whose Java code runs now. None inside a native: what a native calls back is not
    /// the code that called the native.
    running: u64,
    /// The one that called the native running now.
    caller: u64,
}

thread_local! {
    static CALLS: Cell<Calls> = const { Cell::new(Calls { running: 0, caller: 0 }) };
}

/// Puts back what [`CALLS`] was, also when the code inside unwinds.
struct Restore(Calls);

impl Drop for Restore {
    fn drop(&mut self) {
        CALLS.set(self.0);
    }
}

/// Run `call`, which enters mod code once: an entrypoint, a listener, a task, a command. More than
/// one entry must not share a `mod_call`, since the host may use the first one's answer in between.
pub(crate) fn mod_call<R>(call: impl FnOnce() -> R) -> R {
    super::stack_window::entering_mod_code();
    let running = MOD_CALLS.fetch_add(1, Ordering::AcqRel) + 1;
    let _restore = Restore(CALLS.replace(Calls { running, caller: 0 }));
    call()
}

/// Run `body`, a native's, for the Java code that called it (`native::boundary`).
#[inline]
pub(crate) fn native_body<R>(body: impl FnOnce() -> R) -> R {
    let before = CALLS.get();
    CALLS.set(Calls {
        running: 0,
        caller: before.running,
    });
    let _restore = Restore(before);
    body()
}

pub(crate) fn running_mod_call() -> u64 {
    CALLS.get().running
}

/// Whether the [`mod_call`] `run` runs now, or called the native running now.
pub(super) fn called_by(run: u64) -> bool {
    let calls = CALLS.get();
    calls.running == run || calls.caller == run
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_call_and_native_body_nest_and_restore() {
        assert_eq!(running_mod_call(), 0);
        let first = mod_call(|| {
            let outer = running_mod_call();
            assert_ne!(outer, 0);
            native_body(|| {
                assert_eq!(running_mod_call(), 0);
                assert_eq!(CALLS.get().caller, outer);
                let inner = mod_call(|| {
                    let id = running_mod_call();
                    assert_ne!(id, 0);
                    assert_ne!(id, outer);
                    id
                });
                assert_eq!(running_mod_call(), 0);
                assert_eq!(CALLS.get().caller, outer);
                inner
            });
            assert_eq!(running_mod_call(), outer);
            outer
        });
        assert_eq!(running_mod_call(), 0);
        assert_ne!(mod_call(running_mod_call), first);
    }
}

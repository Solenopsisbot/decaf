//! Shutdown of an embedded session's supervised workers (threads.md §4.2 item 3, §7.6).
//!
//! An embedded installation (`open_embedded`, the Sunrise owner and `decaf-hotspot ticks`) is the
//! only session its process opens: Sunrise starts the pack once per process and `Vm::create`
//! refuses a second JVM. So its entrypoint boundary closes attribution windows only
//! (`finish_window` counts every unobserved worker, `seal_report` cuts the report), and its pools
//! and threads keep running, supervised, until the session closes at game shutdown. Here they are
//! stopped with the JVM's own rule: daemon workers are abandoned, pools quiescent at the boundary
//! and non-daemon pools are shut down, raw threads are never interrupted, and a non-daemon survivor
//! is counted (`ModThreads.shutdownSession`). The CLI and `bridge::scope` keep `teardown_threads`.

use std::time::Duration;

use jni::JNIEnv;
use jni::objects::JValue;

use super::{SessionLedger, ledger_for_session, mark_jvm_poisoned};

/// The workers' share of the shutdown budget: the default close budget a session without a start
/// deadline already had (`ModThreads.DEFAULT_DRAIN_NANOS`). `ModThreads` takes its native drain
/// (at most 250 ms) from what is left of this budget, not on top of it, so after a slow pool stop
/// the drain can be 0 ms. It fits inside the Sunrise owner's unchanged `SHUTDOWN_WAIT` (10 s)
/// ahead of `Vm::destroy`'s unchanged five seconds.
pub const SHUTDOWN_BUDGET: Duration = Duration::from_millis(1_000);

/// Stop an embedded session's supervised workers once, at shutdown (see the module docs). The
/// session must be closed. The note (`Some` when a non-daemon worker outlived the budget, each
/// one counted under `hotspot#mod thread outlived shutdown()V`) is kept in the ledger for
/// [`shutdown_note`]. `Err` is a supervision failure (a pool quiescent at the boundary did not
/// certify, or worker natives did not drain): the JVM is poisoned, as `teardown_threads` does.
pub fn shutdown_threads(env: &mut JNIEnv, session_id: u64) -> Result<(), String> {
    let ledger = ledger_for_session(session_id).ok_or("missing shutdown ledger")?;
    {
        let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
        if l.retired {
            return Ok(());
        }
        if !l.closed {
            return Err("shutdown before session close".into());
        }
        l.retired = true;
    }
    let budget = SHUTDOWN_BUDGET.as_nanos().min(i64::MAX as u128) as i64;
    let note = env
        .with_local_frame(4, |env| -> Result<Option<String>, jni::errors::Error> {
            let value = env
                .call_static_method(
                    "decaf/rt/sandbox/ModThreads",
                    "shutdownSession",
                    "(JJ)Ljava/lang/String;",
                    &[JValue::Long(session_id as i64), JValue::Long(budget)],
                )?
                .l()?;
            if value.is_null() {
                Ok(None)
            } else {
                Ok(Some(String::from(env.get_string((&value).into())?)))
            }
        })
        .map_err(|e| {
            let why = format!("shutdown supervision: {e}: {}", crate::hotspot::java_error(env));
            mark_jvm_poisoned(why.clone());
            set_note(&ledger, Some(why.clone()));
            why
        })?;
    set_note(&ledger, note);
    Ok(())
}

fn set_note(ledger: &std::sync::Mutex<SessionLedger>, note: Option<String>) {
    ledger
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .shutdown_note = note;
}

/// What the shutdown of `session_id` left running and counted, or why it failed: `None` when
/// every worker it had to stop stopped (daemon workers it abandoned are not in it: the boundary
/// already counted any of them that was unobserved).
pub fn shutdown_note(session_id: u64) -> Option<String> {
    let ledger = ledger_for_session(session_id)?;
    ledger
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .shutdown_note
        .clone()
}

//! Two things about a launch that no count shows, for its report.
//!
//! **Random sources** (`random_sources`). A port the kernel picked, the JDK's default
//! `SecureRandom` and `UUID.randomUUID` give the mod what they would give it in the game: a value no
//! other launch gives. That is an exact answer, so it is not counted, and it can reach a block's
//! name or a file. Each use is noted with the entrypoint that ran, so a difference between two
//! launches can be traced to it.
//!
//! **Answers lost to a mod thread** (`timing_dependent`). Some values stay known only while no call
//! was counted or refused since (`vec3_values.rs`, `own_tag_ints.rs`, `TempFiles.java`), and a call
//! of a mod thread counts too: it may have changed them, and nothing shows whether it could. When
//! that call comes is chance, so whether the value is still known is chance too. Losing one is
//! loud, since the read is counted or refused, but the next launch may not lose it. The report records possible losses
//! and the last observed worker call. Concurrent calls can obscure the cause or leave no row.
use super::*;

/// The rows of one session.
#[derive(Debug, Default)]
pub(super) struct Notes {
    /// The stage and class of the entrypoint that runs now, or what runs instead.
    running: Option<String>,
    random: BTreeMap<(String, String), usize>,
    timing: BTreeMap<(String, String, String), usize>,
}

/// Which mod thread runs here, in the form of its failure records.
pub(super) fn mod_thread() -> Option<String> {
    if WORKER_BINDING.with(|slot| slot.borrow().is_none()) {
        return None;
    }
    let (_, mods, stage, _) = off_dispatch_origin()?;
    Some(format!("mod-thread {} ({stage})", mods.join(",")))
}

fn noted(f: impl FnOnce(&mut Notes, String)) {
    let session = off_dispatch_origin().map_or_else(active_session_id, |origin| origin.0);
    let Some(ledger) = ledger_for_session(session) else {
        return;
    };
    let mut ledger = ledger.lock().unwrap_or_else(|e| e.into_inner());
    let by = mod_thread().unwrap_or_else(|| {
        let running = ledger.notes.running.clone();
        running.unwrap_or_else(|| "outside the entrypoints".to_owned())
    });
    f(&mut ledger.notes, by);
}

/// `running` starts now on the dispatch thread. `None`: no entrypoint does.
pub fn entrypoint(running: Option<String>) {
    noted(|notes, _| notes.running = running);
}

/// A mod got a value from `source` that no other launch gives it.
pub fn random_source(source: &str) {
    noted(|notes, by| *notes.random.entry((source.to_owned(), by)).or_default() += 1);
}

/// `what` was not known any more, and only because of `event` on a mod thread.
pub fn lost_to_a_thread(what: &str, event: &str) {
    noted(|notes, by| {
        let row = (what.to_owned(), by, event.to_owned());
        *notes.timing.entry(row).or_default() += 1;
    });
}

/// `random_sources` and `timing_dependent` for the report.
pub fn report(state: &State) -> (serde_json::Value, serde_json::Value) {
    let ledger = state.ledger.lock().unwrap_or_else(|e| e.into_inner());
    let random =
        ledger.notes.random.iter().map(
            |((source, by), uses)| serde_json::json!({"source": source, "by": by, "uses": uses}),
        );
    let timing = ledger.notes.timing.iter().map(|((what, by, event), times)| {
        serde_json::json!({"lost": what, "by": by, "because_of": event, "times": times})
    });
    (random.collect(), timing.collect())
}

//! Which registrations have no one position.
//!
//! A mod that registers in a loop over a set keyed by identity hash (Waystones: `HashSet` of a
//! class with no `hashCode`) or over a salted `Map.of` (Lithostitched) registers in an order that
//! Java does not fix, so real Fabric's own order is not known here. `decaf.rt.sandbox.HashOrder`
//! recognizes the loop. The launch keeps the order that happened. The report says which rows it
//! covers and lists each such run by id, and [`State::registry_order_known`] is what an answer that
//! depends on the order (a numeric id, a walk of the registry) has to ask first.
use super::*;
use crate::runtime::RegistryEntry;
use std::cell::Cell;
use std::ops::Range;

thread_local! {
    /// The rows the current native's state calls added on this thread.
    static ADDED: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

/// Note the rows one state call added, for [`observe`] once the state is released.
pub(super) fn added(before: usize, after: usize) {
    if after > before {
        ADDED.set(Some(match ADDED.get() {
            // Another thread's rows can lie between two calls of one native. They are not this
            // loop's, so only an unbroken range grows.
            Some((start, end)) if end == before => (start, after),
            _ => (before, after),
        }));
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// Which collection the loop walks. Rows of one loop share it.
    group: i32,
    reason: Arc<str>,
}

#[derive(Default)]
pub(super) struct Open {
    rows: BTreeMap<usize, Row>,
}

/// One run of registrations whose order among themselves is not known.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub rows: Range<usize>,
    pub reason: Arc<str>,
}

impl Open {
    fn mark(&mut self, rows: Range<usize>, group: i32, reason: Arc<str>) {
        for row in rows {
            self.rows.insert(
                row,
                Row {
                    group,
                    reason: reason.clone(),
                },
            );
        }
    }

    /// The marked rows as runs. A single row has only one order.
    fn runs(&self) -> Vec<Run> {
        let mut runs: Vec<(i32, Run)> = Vec::new();
        for (&at, row) in &self.rows {
            match runs.last_mut() {
                Some((group, run)) if *group == row.group && run.rows.end == at => {
                    run.rows.end = at + 1;
                }
                _ => runs.push((
                    row.group,
                    Run {
                        rows: at..at + 1,
                        reason: row.reason.clone(),
                    },
                )),
            }
        }
        runs.into_iter()
            .map(|(_, run)| run)
            .filter(|run| run.rows.len() > 1)
            .collect()
    }
}

/// After a native returned: ask whether the rows it added were registered in a loop with no fixed
/// order. The state is not borrowed, and a pending exception stays the caller's.
pub(super) fn observe(env: &mut JNIEnv) {
    let Some((start, end)) = ADDED.take() else {
        return;
    };
    let answer = set_aside_pending(env, |env| {
        let answer = env.with_local_frame(8, |env| -> Result<_, jni::errors::Error> {
            const LOOKUP: &str = "java/lang/invoke/MethodHandles$Lookup";
            let trusted = env
                .get_static_field(LOOKUP, "IMPL_LOOKUP", format!("L{LOOKUP};"))?
                .l()?;
            let answer = env
                .call_static_method(
                    "decaf/rt/sandbox/HashOrder",
                    "observe",
                    format!("(L{LOOKUP};)Ljava/lang/String;"),
                    &[JValue::Object(&trusted)],
                )?
                .l()?;
            if answer.is_null() {
                return Ok(None);
            }
            Ok(Some(String::from(env.get_string((&answer).into())?)))
        });
        if answer.is_err() {
            let _ = env.exception_clear();
        }
        answer
    });
    let (group, reason) = match answer {
        Ok(None) => return,
        Ok(Some(text)) => match text.split_once('\t') {
            Some((group, reason)) => (group.parse().unwrap_or(-1), reason.to_owned()),
            None => (-1, text),
        },
        // Not looked at is not known.
        Err(error) => (-1, format!("the registering frames were not read: {error}")),
    };
    // A session that is closing has no report to mark.
    let _ = try_with_context(|state| {
        state
            .registration_order
            .mark(start..end, group, reason.into());
    });
}

impl State {
    pub(crate) fn unordered_registrations(&self) -> Vec<Run> {
        self.registration_order.runs()
    }

    /// Whether every registration `registry` has seen so far has a known place among the others.
    /// While this is false, a numeric id, `byId` or a walk of `registry` must stay counted.
    #[allow(
        dead_code,
        reason = "no order-dependent registry read is answered yet; the first one has to ask"
    )]
    pub fn registry_order_known(&mut self, registry: &str) -> bool {
        let runs = self.registration_order.runs();
        order_known(&runs, self.backend.host().registrations(), registry)
    }
}

/// A run with one row of `registry` leaves that registry's own order as it is.
fn order_known(runs: &[Run], rows: &[RegistryEntry], registry: &str) -> bool {
    !runs.iter().any(|run| {
        rows.get(run.rows.clone())
            .is_none_or(|rows| rows.iter().filter(|row| row.registry == registry).count() > 1)
    })
}

/// The report's registrations and the runs in them that have no one order. Each run is listed by
/// registry and id: the launch's own order there is one of several, and two launches that differ
/// only in it report the same.
pub(crate) fn report(state: &mut State) -> (Vec<serde_json::Value>, Vec<serde_json::Value>) {
    let runs = state.unordered_registrations();
    let mut rows = crate::runtime::verdict::registration_facts(state.backend.host());
    let notes = runs
        .into_iter()
        .filter_map(|run| {
            let rows = rows.get_mut(run.rows.clone())?;
            rows.sort_by_key(|row| {
                ["registry", "id"].map(|key| row[key].as_str().unwrap_or_default().to_owned())
            });
            Some(serde_json::json!({
                "first": run.rows.start, "count": run.rows.len(), "reason": &*run.reason,
            }))
        })
        .collect();
    (rows, notes)
}

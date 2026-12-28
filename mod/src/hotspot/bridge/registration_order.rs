//! Which registrations have no one position.
//!
//! A mod that registers in a loop over a set keyed by identity hash (Waystones: `HashSet` of a
//! class with no `hashCode`) or over a salted `Map.of` (Lithostitched) registers in an order that
//! Java does not fix, so real Fabric's own order is not known here. `decaf.rt.sandbox.HashOrder`
//! names the tables that the running code takes elements from, and says which have no fixed order.
//!
//! The unit is the table. Everything from the first row registered from such a table to the last is
//! one run, whatever loops there were and whatever was registered between them. Which loop or which
//! element a row belongs to is not asked: both attempts to tell showed an arbitrary order as the
//! only one, or reported one program in two ways. So a run can cover rows that have an order after
//! all. It is the same run in every launch.
//!
//! The launch keeps the order that happened. The report lists each run by registry and id, and gives
//! the launch's own order in a field that two launches may differ in. A registry with two rows in a
//! run is unordered for the host too (`StdHost::registry_order_known`), so an answer that depends on
//! the order is counted.
//!
//! When the frames cannot be read, the report is refused and the registries of those rows are
//! unordered for the host, for good: in the game nobody reads the report.
//!
//! No mark is not a proof: `HashOrder` lists the forms that it does not recognize. The report then
//! shows the order that happened as if it were the only one.
use super::*;
use serde_json::{Value as Json, json};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::ops::Range;

thread_local! {
    /// The rows the current native's state calls added on this thread.
    static ADDED: Cell<Vec<Range<usize>>> = const { Cell::new(Vec::new()) };
}

/// Note the rows one state call added, for [`observed`] once the state is released.
pub(super) fn added(before: usize, after: usize) {
    if after > before {
        let mut rows = ADDED.take();
        match rows.last_mut() {
            Some(last) if last.end == before => last.end = after,
            // Another thread's rows can lie between two calls of one native. They are not its own.
            _ => rows.push(before..after),
        }
        ADDED.set(rows);
    }
}

/// Run one native and look at the tables around the rows it added. Rows of a native around this one
/// wait for that native's own end, when its frames are the innermost again.
pub(super) fn observed<'l, T>(env: &mut JNIEnv<'l>, body: impl FnOnce(&mut JNIEnv<'l>) -> T) -> T {
    let outer = ADDED.take();
    let out = body(env);
    let rows = ADDED.replace(outer);
    if !rows.is_empty() {
        observe(env, &rows);
    }
    out
}

/// What `HashOrder` says of one table: its number in this process, and why it has no fixed order.
type Taken = (i32, Option<Arc<str>>);

#[derive(Default)]
pub(super) struct Open {
    /// From the first row registered from a table to the last, and why it has no order. A table
    /// whose order is fixed so far can lose it, and its earlier rows are then in the run too.
    tables: BTreeMap<i32, (Range<usize>, Option<Arc<str>>)>,
    /// How many rows were registered where the frames could not be read, and why the first were not.
    unread: Option<(usize, String)>,
}

impl Open {
    /// Note that `row` was registered from `tables`. Answers the runs that changed.
    fn mark(&mut self, row: usize, tables: &[Taken]) -> Vec<Range<usize>> {
        let mut runs = Vec::new();
        for (table, reason) in tables {
            let (rows, known) = self
                .tables
                .entry(*table)
                .or_insert_with(|| (row..row + 1, None));
            *rows = rows.start.min(row)..rows.end.max(row + 1);
            if reason.is_some() {
                known.clone_from(reason);
            }
            // One row has one order.
            if known.is_some() && rows.len() > 1 {
                runs.push(rows.clone());
            }
        }
        runs
    }

    /// Why the rows of `run` have no order.
    fn reason(&self, run: &Range<usize>) -> String {
        let reasons: BTreeSet<&str> = self
            .tables
            .values()
            .filter(|(rows, _)| rows.len() > 1 && run.start <= rows.start && rows.end <= run.end)
            .filter_map(|(_, reason)| reason.as_deref())
            .collect();
        reasons.into_iter().collect::<Vec<_>>().join("; ")
    }
}

/// What `HashOrder.observe` answered.
fn taken(text: &str) -> Option<Vec<Taken>> {
    text.lines()
        .map(|line| {
            let (table, reason) = line.split_once('\t')?;
            Some((
                table.parse().ok()?,
                (!reason.is_empty()).then(|| reason.into()),
            ))
        })
        .collect()
}

/// After a native returned: ask which tables the rows it added were registered from. The state is
/// not borrowed, and a pending exception stays the caller's.
fn observe(env: &mut JNIEnv, rows: &[Range<usize>]) {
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
        match answer {
            Ok(None) => Ok(Vec::new()),
            Ok(Some(text)) => taken(&text).ok_or_else(|| format!("unreadable answer {text:?}")),
            Err(jni::errors::Error::JavaException) => Err(crate::hotspot::java_error(env)),
            Err(error) => {
                let _ = env.exception_clear();
                Err(error.to_string())
            }
        }
    });
    // A session that is closing has no report to mark.
    let _ = try_with_context(|state| match answer {
        Ok(tables) => state.registered_from(rows, &tables),
        Err(error) => state.order_not_read(rows, &error),
    });
}

impl State {
    fn registered_from(&mut self, rows: &[Range<usize>], tables: &[Taken]) {
        for row in rows.iter().cloned().flatten() {
            for run in self.registration_order.mark(row, tables) {
                self.backend.host().registered_in_no_order(run);
            }
        }
    }

    /// Not looked at is not known, and it is not the mod's doing: the report cannot say which of
    /// its rows have an order, so it is refused. An answer cannot say so either, and is counted.
    fn order_not_read(&mut self, rows: &[Range<usize>], why: &str) {
        for row in rows.iter().cloned().flatten() {
            let host = self.backend.host();
            let registry = host
                .registrations()
                .get(row)
                .map(|row| row.registry.clone());
            host.registration_order_not_read(registry.as_deref());
        }
        let unread = &mut self.registration_order.unread;
        let (count, first) = unread.get_or_insert_with(|| (0, why.to_owned()));
        *count += rows.iter().map(Range::len).sum::<usize>();
        let text = format!("{NOT_READ} around {count} registrations were not read: {first}");
        match &mut self.report_refused {
            // Of two reasons the first stays, but this one is one reason with a count.
            Some(other) if !other.starts_with(NOT_READ) => {}
            refused => *refused = Some(text),
        }
    }
}

const NOT_READ: &str = "registration order: the loops";

/// The report's registrations, the runs in them that have no one order, and the order that happened
/// in each of those (the listed positions of its rows, in turn).
pub(crate) fn report(state: &mut State) -> (Vec<Json>, Vec<Json>, Vec<Json>) {
    let host = state.backend.host();
    let rows = crate::runtime::verdict::registration_facts(host);
    let runs = host.runs_in_no_order().to_vec();
    listing(&state.registration_order, &runs, rows)
}

fn listing(
    open: &Open,
    runs: &[Range<usize>],
    mut rows: Vec<Json>,
) -> (Vec<Json>, Vec<Json>, Vec<Json>) {
    let mut notes = Vec::new();
    let mut happened = Vec::new();
    for run in runs {
        let Some(listed) = rows.get_mut(run.clone()) else {
            continue;
        };
        let mut order: Vec<usize> = (0..listed.len()).collect();
        // By the whole row last, so that rows with one id are listed in one order too.
        order.sort_by_cached_key(|&row| {
            let text = |key: &str| listed[row][key].as_str().unwrap_or_default().to_owned();
            [text("registry"), text("id"), listed[row].to_string()]
        });
        let sorted: Vec<Json> = order.iter().map(|&row| listed[row].take()).collect();
        let mut place = vec![0; order.len()];
        for (at, &row) in order.iter().enumerate() {
            place[row] = run.start + at;
        }
        for (row, sorted) in listed.iter_mut().zip(sorted) {
            *row = sorted;
        }
        notes.push(json!({"first": run.start, "count": run.len(), "reason": open.reason(run)}));
        happened.push(json!({"first": run.start, "order": place}));
    }
    (rows, notes, happened)
}

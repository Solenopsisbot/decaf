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
            Err(jni::errors::Error::JavaException) => Err(crate::java_error(env)),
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
    let rows = horizon_native_java::verdict::registration_facts(host);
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

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_native_java::{Host, StdHost};

    /// The runs and what is said of them, for rows registered from the tables of `marks` in turn.
    /// A capital marks a table with no order.
    fn runs(marks: &[&str]) -> Vec<(Range<usize>, String)> {
        let mut open = Open::default();
        let mut host = StdHost::new();
        for (row, tables) in marks.iter().enumerate() {
            let tables: Vec<Taken> = tables
                .chars()
                .map(|one| {
                    let reason = one.is_uppercase().then(|| format!("why {one}").into());
                    (one.to_ascii_lowercase() as i32, reason)
                })
                .collect();
            for run in open.mark(row, &tables) {
                host.registered_in_no_order(run);
            }
        }
        let runs = host.runs_in_no_order().iter();
        runs.map(|run| (run.clone(), open.reason(run))).collect()
    }

    #[test]
    fn a_run_is_everything_between_the_rows_of_one_table() {
        assert_eq!(runs(&["", "A", "A", "A", ""]), [(1..4, "why A".into())]);
        // Two tables one after the other do not mix: every row of the first comes before.
        assert_eq!(
            runs(&["A", "A", "B", "B"]),
            [(0..2, "why A".into()), (2..4, "why B".into())]
        );
        // One table again, after a row of no table and rows of another.
        assert_eq!(
            runs(&["A", "", "B", "B", "A", ""]),
            [(0..5, "why A; why B".into())]
        );
        // Tables that overlap are one run.
        assert_eq!(
            runs(&["A", "AB", "B", "BC", "C", "D", "D"]),
            [(0..5, "why A; why B; why C".into()), (5..7, "why D".into())]
        );
        // One row has one order, and a table that is only looked at is no reason.
        assert!(runs(&["A", "B", "c", "c"]).is_empty());
        assert_eq!(runs(&["A", "AB", "Ac"]), [(0..3, "why A".into())]);
        // The order was found to be none at the third row.
        assert_eq!(runs(&["a", "a", "A"]), [(0..3, "why A".into())]);
        assert!(runs(&["a", "a", "a"]).is_empty());
    }

    #[test]
    fn a_run_is_listed_by_row_and_what_happened_beside_it() {
        let rows = |ids: &[&str]| -> Vec<Json> {
            let rows = ids.iter().map(|id| {
                let (registry, id) = id.split_once('/').unwrap();
                json!({"registry": registry, "id": id})
            });
            rows.collect()
        };
        let mut open = Open::default();
        for row in 1..5 {
            open.mark(row, &[(7, Some("why".into()))]);
        }
        let launches = [
            ["b/z", "i/k", "b/k", "b/a", "i/a", "b/0"],
            ["b/z", "b/a", "i/a", "i/k", "b/k", "b/0"],
        ];
        let [one, two] = launches.map(|ids| listing(&open, &[1..5], rows(&ids)));
        assert_eq!(one.0, rows(&["b/z", "b/a", "b/k", "i/a", "i/k", "b/0"]));
        assert_eq!(one.1, [json!({"first": 1, "count": 4, "reason": "why"})]);
        assert_eq!((&one.0, &one.1), (&two.0, &two.1));
        // Only this tells the launches apart.
        assert_eq!(one.2, [json!({"first": 1, "order": [4, 2, 1, 3]})]);
        assert_eq!(two.2, [json!({"first": 1, "order": [1, 3, 4, 2]})]);
    }

    #[test]
    fn an_answer_names_tables() {
        assert_eq!(
            taken("3\t\n11\twhy: x\n"),
            Some(vec![(3, None), (11, Some("why: x".into()))])
        );
        assert_eq!(taken("why"), None);
        assert_eq!(taken("x\twhy"), None);
    }

    const REGISTRY: &str = "net/minecraft/core/Registry";
    const ID: &str = "net/minecraft/resources/Identifier";

    fn call(owner: &str, name: &str, descriptor: String) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor,
        }
    }

    fn id(host: &mut StdHost, path: &str) -> Value {
        let text = |text: &str| Value::Ref(Some(text.into()));
        let descriptor = format!("(Ljava/lang/String;Ljava/lang/String;)L{ID};");
        let of = call(ID, "fromNamespaceAndPath", descriptor);
        host.invoke(&of, &[text("demo"), text(path)]).unwrap()
    }

    /// A registry a mod built, which the host answers a walk of.
    fn built_registry() -> (State, Value) {
        const BUILDER: &str = "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder";
        const KEY: &str = "net/minecraft/resources/ResourceKey";
        let facts = Facts::read("facts/fabric.txt").unwrap();
        let host = StdHost::new().with_strict_unknown_host_calls();
        let mut state = State::try_new(host, facts).unwrap();
        let host = state.backend.host();
        host.set_root_registry_open(true);
        let things = id(host, "things");
        let key = call(KEY, "createRegistryKey", format!("(L{ID};)L{KEY};"));
        let key = host.invoke(&key, &[things]).unwrap();
        let create = call(BUILDER, "create", format!("(L{KEY};)L{BUILDER};"));
        let builder = host.invoke(&create, &[key]).unwrap();
        let build = call(
            BUILDER,
            "buildAndRegister",
            "()Lnet/minecraft/core/WritableRegistry;".into(),
        );
        let registry = host.invoke_instance(&build, &builder, &[]).unwrap();
        (state, registry)
    }

    fn register(state: &mut State, registry: &Value, path: &str, tables: &[Taken]) -> usize {
        let host = state.backend.host();
        let row = host.registrations().len();
        let id = id(host, path);
        let object = "Ljava/lang/Object;";
        let descriptor = format!("(L{REGISTRY};L{ID};{object}){object}");
        let register = call(REGISTRY, "register", descriptor);
        host.invoke(&register, &[registry.clone(), id.clone(), id])
            .unwrap();
        assert_eq!(host.registrations().len(), row + 1);
        state.registered_from(&[row..row + 1], tables);
        row
    }

    /// Whether a walk was answered, and the calls counted so far.
    fn walk(state: &mut State, registry: &Value) -> (bool, usize) {
        let iterator = call(REGISTRY, "iterator", "()Ljava/util/Iterator;".into());
        let host = state.backend.host();
        let answered = host.invoke_instance(&iterator, registry, &[]).is_ok();
        (answered, host.unknown_host_call_count())
    }

    /// What the detector found reaches the host's own answer: a walk of a registry the mod built.
    #[test]
    fn a_walk_is_counted_once_two_rows_came_from_a_table_with_no_order() {
        let (mut state, registry) = built_registry();
        let without: Taken = (1, Some("why".into()));
        register(&mut state, &registry, "first", &[]);
        register(&mut state, &registry, "b", &[(2, None)]);
        register(&mut state, &registry, "c", &[(2, None)]);
        assert_eq!(walk(&mut state, &registry), (true, 0));
        register(&mut state, &registry, "d", std::slice::from_ref(&without));
        assert_eq!(walk(&mut state, &registry), (true, 0));
        register(&mut state, &registry, "a", &[without]);
        assert_eq!(walk(&mut state, &registry), (false, 1));
    }

    /// A detector that failed closes the same answer, and only for the registry of its rows.
    #[test]
    fn a_walk_is_counted_once_a_row_was_not_read() {
        let (mut state, registry) = built_registry();
        register(&mut state, &registry, "first", &[]);
        assert_eq!(walk(&mut state, &registry), (true, 0));
        let row = register(&mut state, &registry, "second", &[]);
        state.order_not_read(&[row..row + 1], "no frames");
        assert_eq!(walk(&mut state, &registry), (false, 1));
        assert!(state.backend.host().registry_order_known("minecraft:block"));
        // It stays so: a later row says nothing of an earlier one.
        register(&mut state, &registry, "third", &[]);
        assert_eq!(walk(&mut state, &registry), (false, 2));
    }

    /// A detector that failed says nothing about the order, and the report is refused for it.
    #[test]
    fn rows_that_were_not_read_refuse_the_report() {
        let facts = Facts::read("facts/fabric.txt").unwrap();
        let mut state = State::try_new(StdHost::new(), facts).unwrap();
        assert_eq!(state.report_refused(), None);
        state.order_not_read(&[2..4, 7..8], "no frames");
        let text = |count: usize| {
            format!(
                "registration order: the loops around {count} registrations were not read: no frames"
            )
        };
        assert_eq!(state.report_refused(), Some(&*text(3)));
        assert!(state.registration_order.tables.is_empty());
        // The rows of the next failure are counted too.
        state.order_not_read(&[9..10], "no bytecode");
        assert_eq!(state.report_refused(), Some(&*text(4)));
        // Another reason that was first stays.
        state.report_refused = Some("the jar changed".into());
        state.order_not_read(&[10..11], "no frames");
        assert_eq!(state.report_refused(), Some("the jar changed"));
        // Rows that cannot be named can be in any registry.
        let host = state.backend.host();
        assert!(!host.registry_order_known("minecraft:block"));
    }

    #[test]
    fn a_native_reports_only_its_own_rows() {
        added(4, 4);
        assert!(ADDED.take().is_empty());
        added(4, 5);
        added(5, 7);
        added(9, 10);
        assert_eq!(ADDED.take(), [4..7, 9..10]);
    }
}

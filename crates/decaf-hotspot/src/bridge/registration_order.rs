//! Which registrations have no one position.
//!
//! A mod that registers in a loop over a set keyed by identity hash (Waystones: `HashSet` of a
//! class with no `hashCode`) or over a salted `Map.of` (Lithostitched) registers in an order that
//! Java does not fix, so real Fabric's own order is not known here. `decaf.rt.sandbox.HashOrder`
//! recognizes the loop and says what one loop is and what a step of it. The steps of one loop have no
//! known order among themselves. The rows that one step registers do, and so do the rows of two loops
//! that ran one after the other. Where two loops mix (one goes on after rows outside it, or both
//! move on in turns), which row fell in which step is the order's too, and every row from the first
//! to the last of them is a step of its own.
//!
//! The launch keeps the order that happened. The report says which rows are covered and lists the
//! steps of each such loop by registry and id. A registry with rows in two steps of one loop is
//! unordered for the host too (`StdHost::registry_order_known`), so an answer that depends on the
//! order is counted.
//!
//! When the frames cannot be read, the report is refused and the registries of those rows are
//! unordered for the host, for good: in the game nobody reads the report.
//!
//! No mark is not a proof. A list or a linked map that such a loop filled has the order of that
//! loop, and a later loop over it is not recognized (`HashOrder` lists the forms). The report then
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

/// Run one native and look at the loops around the rows it added. Rows of a native around this one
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

/// One loop with no fixed order around a row, and the step of it that registered the row.
#[derive(Clone, Debug, PartialEq)]
struct Mark {
    /// Loops are numbered once per process.
    of: i32,
    step: i32,
    reason: Arc<str>,
}

#[derive(Default)]
pub(super) struct Open {
    /// The loops around a row, outermost first.
    rows: BTreeMap<usize, Vec<Mark>>,
    /// The rows of each registry one loop added.
    loops: BTreeMap<(i32, String), Placed>,
    /// How many rows were registered where the frames could not be read, and why the first were not.
    unread: Option<(usize, String)>,
}

struct Placed {
    step: i32,
    several: bool,
    ids: Vec<String>,
}

/// A row, or a loop whose steps have no known order.
#[derive(Clone, Debug, PartialEq)]
enum Node {
    Row(usize),
    Loop {
        reason: Arc<str>,
        steps: Vec<Vec<Node>>,
    },
}

impl Open {
    fn mark(&mut self, rows: Range<usize>, marks: &[Mark]) {
        for row in rows {
            self.rows.insert(row, marks.to_vec());
        }
    }

    /// Note a marked row's place in its registry. Answers the ids that have no known order among
    /// each other because of it, by loop.
    fn place(&mut self, marks: &[Mark], registry: &str, id: &str) -> Vec<(i32, Vec<String>)> {
        let mut unordered = Vec::new();
        for mark in marks {
            let placed = self
                .loops
                .entry((mark.of, registry.to_owned()))
                .or_insert_with(|| Placed {
                    step: mark.step,
                    several: false,
                    ids: Vec::new(),
                });
            placed.ids.push(id.to_owned());
            placed.several |= placed.step != mark.step;
            if placed.several {
                unordered.push((mark.of, std::mem::take(&mut placed.ids)));
            }
        }
        unordered
    }

    /// The first `rows` rows in the order that happened, with the loops around them.
    fn tree(&self, rows: usize) -> Vec<Node> {
        let mut steps = BTreeMap::<i32, BTreeSet<i32>>::new();
        for mark in self.rows.values().flatten() {
            steps.entry(mark.of).or_default().insert(mark.step);
        }
        // What one step registered has an order.
        let several = |mark: &&Mark| steps[&mark.of].len() > 1;
        let chains: Vec<Vec<&Mark>> = (0..rows)
            .map(|row| {
                self.rows
                    .get(&row)
                    .into_iter()
                    .flatten()
                    .filter(several)
                    .collect()
            })
            .collect();
        let rows: Vec<usize> = (0..rows).collect();
        nodes(&chains, &rows, 0)
    }
}

/// `rows` in the order that happened, inside `depth` loops.
fn nodes(chains: &[Vec<&Mark>], rows: &[usize], depth: usize) -> Vec<Node> {
    // Where each loop has its last row.
    let mut last = BTreeMap::new();
    for (at, &row) in rows.iter().enumerate() {
        for mark in chains[row].iter().skip(depth) {
            last.insert(mark.of, at);
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        let Some(mark) = chains[rows[at]].get(depth) else {
            out.push(Node::Row(rows[at]));
            at += 1;
            continue;
        };
        // The rows up to its last one, and to the last of every loop met on the way.
        let mut end = at;
        let mut next = at;
        while next <= end {
            for mark in chains[rows[next]].iter().skip(depth) {
                end = end.max(last[&mark.of]);
            }
            next += 1;
        }
        let span = &rows[at..=end];
        at = end + 1;
        // In the order each step was first met. A step can be met again.
        let mut steps: Vec<Vec<usize>> = Vec::new();
        let mut place = BTreeMap::new();
        // A loop in two steps of this one went on while this one moved.
        let mut inside = BTreeMap::new();
        let mut clean = true;
        for &row in span {
            let Some(own) = chains[row].get(depth).filter(|own| own.of == mark.of) else {
                clean = false;
                break;
            };
            let step = *place.entry(own.step).or_insert(steps.len());
            if step == steps.len() {
                steps.push(Vec::new());
            }
            steps[step].push(row);
            for inner in &chains[row][depth + 1..] {
                clean &= *inside.entry(inner.of).or_insert(own.step) == own.step;
            }
        }
        let steps = if clean {
            steps
                .iter()
                .map(|rows| nodes(chains, rows, depth + 1))
                .collect()
        } else {
            span.iter().map(|&row| vec![Node::Row(row)]).collect()
        };
        out.push(Node::Loop {
            reason: mark.reason.clone(),
            steps,
        });
    }
    out
}

/// The rows of `nodes` in listed order.
fn listed(nodes: &[Node]) -> Vec<usize> {
    nodes
        .iter()
        .flat_map(|node| match node {
            Node::Row(row) => vec![*row],
            Node::Loop { steps, .. } => steps.iter().flat_map(|step| listed(step)).collect(),
        })
        .collect()
}

/// List the steps of every loop by what they registered: the launch's own order there is one of
/// several, and two launches that differ only in it report the same.
fn settle(nodes: &mut [Node], key: &impl Fn(usize) -> [String; 3]) {
    for node in nodes {
        if let Node::Loop { steps, .. } = node {
            steps.iter_mut().for_each(|step| settle(step, key));
            steps.sort_by_cached_key(|step| listed(step).into_iter().map(key).collect::<Vec<_>>());
        }
    }
}

/// The loops of settled `nodes`, whose first row is listed at `first`. `steps` are the rows each
/// step registered, and `inside` the loops in them.
fn notes(nodes: &[Node], mut first: usize) -> Vec<Json> {
    let mut out = Vec::new();
    for node in nodes {
        let Node::Loop { reason, steps } = node else {
            first += 1;
            continue;
        };
        let mut note = json!({"first": first, "reason": &**reason});
        let mut sizes = Vec::new();
        let mut inside = Vec::new();
        for step in steps {
            inside.extend(notes(step, first));
            sizes.push(listed(step).len());
            first += sizes[sizes.len() - 1];
        }
        note["count"] = sizes.iter().sum::<usize>().into();
        note["steps"] = json!(sizes);
        if !inside.is_empty() {
            note["inside"] = inside.into();
        }
        out.push(note);
    }
    out
}

/// What `HashOrder.observe` answered.
fn marks(text: &str) -> Option<Vec<Mark>> {
    text.lines()
        .map(|line| {
            let mut parts = line.splitn(3, '\t');
            Some(Mark {
                of: parts.next()?.parse().ok()?,
                step: parts.next()?.parse().ok()?,
                reason: parts.next()?.into(),
            })
        })
        .collect()
}

/// After a native returned: ask whether the rows it added were registered in a loop with no fixed
/// order. The state is not borrowed, and a pending exception stays the caller's.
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
            Ok(Some(text)) => marks(&text).ok_or_else(|| format!("unreadable answer {text:?}")),
            Err(jni::errors::Error::JavaException) => Err(crate::java_error(env)),
            Err(error) => {
                let _ = env.exception_clear();
                Err(error.to_string())
            }
        }
    });
    // A session that is closing has no report to mark.
    let _ = try_with_context(|state| match answer {
        Ok(marks) if marks.is_empty() => {}
        Ok(marks) => state.unordered(rows, &marks),
        Err(error) => state.order_not_read(rows, &error),
    });
}

impl State {
    fn unordered(&mut self, rows: &[Range<usize>], marks: &[Mark]) {
        for row in rows.iter().cloned().flatten() {
            self.registration_order.mark(row..row + 1, marks);
            let Some((registry, id)) = self
                .backend
                .host()
                .registrations()
                .get(row)
                .map(|row| (row.registry.clone(), row.id.clone()))
            else {
                continue;
            };
            for (of, ids) in self.registration_order.place(marks, &registry, &id) {
                self.backend
                    .host()
                    .registered_in_no_order(&registry, of, ids);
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

/// The report's registrations, the loops in them that have no one order, and the order that
/// happened in each of those (the listed positions of its rows, in turn).
pub(crate) fn report(state: &mut State) -> (Vec<Json>, Vec<Json>, Vec<Json>) {
    let rows = horizon_native_java::verdict::registration_facts(state.backend.host());
    listing(&state.registration_order, rows)
}

fn listing(open: &Open, mut rows: Vec<Json>) -> (Vec<Json>, Vec<Json>, Vec<Json>) {
    let mut tree = open.tree(rows.len());
    settle(&mut tree, &|row| {
        let row: &Json = &rows[row];
        let text = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
        [text("registry"), text("id"), row.to_string()]
    });
    let order = listed(&tree);
    let mut place = vec![0; order.len()];
    for (at, &row) in order.iter().enumerate() {
        place[row] = at;
    }
    let notes = notes(&tree, 0);
    let happened = notes
        .iter()
        .map(|note| {
            let at = |key: &str| note[key].as_u64().unwrap_or(0) as usize;
            // A loop's rows are listed where they were registered.
            let first = at("first");
            json!({"first": first, "order": &place[first..first + at("count")]})
        })
        .collect();
    let rows = order.iter().map(|&row| rows[row].take()).collect();
    (rows, notes, happened)
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_native_java::Host;

    fn mark(of: i32, step: i32) -> Mark {
        Mark {
            of,
            step,
            reason: format!("loop {of}").into(),
        }
    }

    /// The rows of each loop that needs a note, outermost only. Every row of `marks` is a step.
    fn runs(marks: &[(Range<usize>, i32)]) -> Vec<Range<usize>> {
        let mut open = Open::default();
        let rows = marks.iter().map(|(rows, _)| rows.end).max().unwrap_or(0);
        for (rows, of) in marks {
            for row in rows.clone() {
                open.mark(row..row + 1, &[mark(*of, row as i32)]);
            }
        }
        notes(&open.tree(rows), 0)
            .iter()
            .map(|note| {
                let at = |key: &str| note[key].as_u64().unwrap() as usize;
                at("first")..at("first") + at("count")
            })
            .collect()
    }

    #[test]
    fn a_run_is_one_loops_unbroken_rows() {
        assert_eq!(runs(&[(3..4, 0), (4..6, 0)]), [3..6]);
        // Two loops back to back do not mix: every row of the first precedes the second's.
        assert_eq!(runs(&[(3..5, 0), (5..7, 1)]), [3..5, 5..7]);
        // One that goes on after a row outside it covers that row: how many steps came before the
        // row is known, and not which. Listed as two runs, each launch had other rows in the first.
        assert_eq!(runs(&[(3..5, 0), (6..8, 0)]), [3..8]);
        assert_eq!(
            runs(&[(3..4, 0), (4..5, 1), (5..6, 0), (6..7, 1), (7..9, 2)]),
            [3..7, 7..9]
        );
        // One row has one order.
        assert!(runs(&[(3..4, 0), (4..5, 1)]).is_empty());
    }

    fn rows(ids: &[&str]) -> Vec<Json> {
        ids.iter()
            .map(|id| json!({"registry": "block", "id": id}))
            .collect()
    }

    /// The listed ids, the notes and what happened, for rows registered in `ids`' order.
    fn listed_as(ids: &[&str], marks: &[(usize, &[Mark])]) -> (Vec<String>, Json, Json) {
        let mut open = Open::default();
        for (row, marks) in marks {
            open.mark(*row..row + 1, marks);
        }
        let (rows, notes, happened) = listing(&open, rows(ids));
        let ids = rows
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect();
        (ids, notes.into(), happened.into())
    }

    #[test]
    fn the_rows_of_one_step_keep_their_order() {
        let (a, b) = ([mark(7, 0)], [mark(7, 1)]);
        let marks: &[(usize, &[Mark])] = &[(1, &a), (2, &a), (3, &b), (4, &b)];
        let one = listed_as(&["first", "z2", "a2", "z1", "a1", "last"], marks);
        assert_eq!(one.0, ["first", "z1", "a1", "z2", "a2", "last"]);
        assert_eq!(
            one.1,
            json!([{"first": 1, "count": 4, "steps": [2, 2], "reason": "loop 7"}])
        );
        assert_eq!(one.2, json!([{"first": 1, "order": [3, 4, 1, 2]}]));

        // The other order of the same loop reports the same, except for what happened.
        let other = listed_as(&["first", "z1", "a1", "z2", "a2", "last"], marks);
        assert_eq!((&one.0, &one.1), (&other.0, &other.1));
        assert_eq!(other.2, json!([{"first": 1, "order": [1, 2, 3, 4]}]));

        // Two rows that change places inside a step are a difference.
        let wrong = listed_as(&["first", "a2", "z2", "z1", "a1", "last"], marks);
        assert_ne!(one.0, wrong.0);
    }

    #[test]
    fn a_loop_in_a_step_is_listed_in_its_own_place() {
        let at = |step, inner, inner_step| [mark(1, step), mark(inner, inner_step)];
        let (b, a) = ([mark(1, 0)], [mark(1, 1)]);
        let (b2, b1, a2, a1) = (at(0, 2, 0), at(0, 2, 1), at(1, 3, 0), at(1, 3, 1));
        let marks: &[(usize, &[Mark])] =
            &[(0, &b), (1, &b2), (2, &b1), (3, &a), (4, &a2), (5, &a1)];
        let (ids, notes, happened) = listed_as(&["b", "b_2", "b_1", "a", "a_2", "a_1"], marks);
        assert_eq!(ids, ["a", "a_1", "a_2", "b", "b_1", "b_2"]);
        assert_eq!(
            notes,
            json!([{"first": 0, "count": 6, "steps": [3, 3], "reason": "loop 1", "inside": [
                {"first": 1, "count": 2, "steps": [1, 1], "reason": "loop 3"},
                {"first": 4, "count": 2, "steps": [1, 1], "reason": "loop 2"},
            ]}])
        );
        assert_eq!(happened, json!([{"first": 0, "order": [3, 5, 4, 0, 2, 1]}]));
        // One step has one order, and what it did inside is all that is left.
        let one = listed_as(&["b", "b_2", "b_1"], &marks[..3]);
        assert_eq!(one.0, ["b", "b_1", "b_2"]);
        assert_eq!(
            one.1,
            json!([{"first": 1, "count": 2, "steps": [1, 1], "reason": "loop 2"}])
        );
    }

    /// Two calls from one place are one loop, and the elements are its steps: which of them each call
    /// came to first is the order's, and the rows of one element are not.
    #[test]
    fn a_step_met_again_is_the_same_step() {
        let (a, b, c) = ([mark(1, 0)], [mark(1, 1)], [mark(1, 2)]);
        let one = listed_as(
            &["a", "b", "a2", "c"],
            &[(0, &a), (1, &b), (2, &a), (3, &c)],
        );
        assert_eq!(one.0, ["a", "a2", "b", "c"]);
        assert_eq!(
            one.1,
            json!([{"first": 0, "count": 4, "steps": [2, 1, 1], "reason": "loop 1"}])
        );
        assert_eq!(one.2, json!([{"first": 0, "order": [0, 2, 1, 3]}]));
        let other = listed_as(
            &["b", "a", "a2", "c"],
            &[(0, &a), (1, &b), (2, &b), (3, &c)],
        );
        assert_eq!((&one.0, &one.1), (&other.0, &other.1));
    }

    /// An outer loop whose iterator the inner one moves: how the inner steps fall into the outer ones
    /// is another in each launch, so no row is listed as part of a step.
    #[test]
    fn two_loops_that_move_in_turns_are_one_run_of_rows() {
        let at = |outer, inner| [mark(1, outer), mark(2, inner)];
        let (one, two, three, four) = (at(0, 0), at(0, 1), at(1, 2), at(1, 3));
        let marks: &[(usize, &[Mark])] = &[(0, &one), (1, &two), (2, &three), (3, &four)];
        let first = listed_as(&["d", "a", "c", "b", "end"], marks);
        assert_eq!(first.0, ["a", "b", "c", "d", "end"]);
        assert_eq!(
            first.1,
            json!([{"first": 0, "count": 4, "steps": [1, 1, 1, 1], "reason": "loop 1"}])
        );
        let second = listed_as(&["a", "b", "c", "d", "end"], marks);
        assert_eq!((&first.0, &first.1), (&second.0, &second.1));
    }

    #[test]
    fn a_registry_with_rows_in_two_steps_has_no_known_order() {
        let mut open = Open::default();
        let mut place = |marks: &[Mark], registry: &str, id: &str| {
            open.place(marks, registry, id)
                .into_iter()
                .map(|(of, ids)| format!("{of}: {}", ids.join(" ")))
                .collect::<Vec<_>>()
        };
        assert!(place(&[], "block", "demo:first").is_empty());
        assert!(place(&[mark(1, 0)], "block", "demo:a").is_empty());
        assert!(place(&[mark(1, 0)], "block", "demo:a2").is_empty());
        assert!(place(&[mark(1, 0)], "item", "demo:a").is_empty());
        assert_eq!(
            place(&[mark(1, 1)], "block", "demo:b"),
            ["1: demo:a demo:a2 demo:b"]
        );
        assert_eq!(place(&[mark(1, 2)], "block", "demo:c"), ["1: demo:c"]);
        // Another loop, and one row in a loop.
        assert!(place(&[mark(2, 0)], "block", "demo:d").is_empty());
        assert!(place(&[mark(2, 1)], "sound", "demo:s").is_empty());
        // One step of an outer loop, two of the inner.
        assert!(place(&[mark(3, 0), mark(4, 0)], "menu", "demo:x").is_empty());
        assert_eq!(
            place(&[mark(3, 0), mark(4, 1)], "menu", "demo:y"),
            ["4: demo:x demo:y"]
        );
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

    fn register(state: &mut State, registry: &Value, path: &str, marks: &[Mark]) -> usize {
        let host = state.backend.host();
        let row = host.registrations().len();
        let id = id(host, path);
        let object = "Ljava/lang/Object;";
        let descriptor = format!("(L{REGISTRY};L{ID};{object}){object}");
        let register = call(REGISTRY, "register", descriptor);
        host.invoke(&register, &[registry.clone(), id.clone(), id])
            .unwrap();
        assert_eq!(host.registrations().len(), row + 1);
        if !marks.is_empty() {
            state.unordered(&[row..row + 1], marks);
        }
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
    fn a_walk_is_counted_once_two_steps_registered() {
        let (mut state, registry) = built_registry();
        register(&mut state, &registry, "first", &[]);
        register(&mut state, &registry, "b", &[mark(1, 0)]);
        assert_eq!(walk(&mut state, &registry), (true, 0));
        register(&mut state, &registry, "c", &[mark(1, 0)]);
        assert_eq!(walk(&mut state, &registry), (true, 0));
        register(&mut state, &registry, "a", &[mark(1, 1)]);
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
        assert!(state.registration_order.rows.is_empty());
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
    fn a_native_reports_all_its_rows_and_no_others() {
        added(4, 4);
        assert!(ADDED.take().is_empty());
        added(4, 5);
        added(5, 7);
        assert_eq!(ADDED.take(), [4..7]);
        // Another thread's rows lie between.
        added(4, 5);
        added(9, 10);
        assert_eq!(ADDED.take(), [4..5, 9..10]);
    }

    #[test]
    fn an_answer_is_read_by_line() {
        assert_eq!(
            marks("3\t0\tone, two\n4\t12\ta\tb"),
            Some(vec![
                Mark {
                    of: 3,
                    step: 0,
                    reason: "one, two".into()
                },
                Mark {
                    of: 4,
                    step: 12,
                    reason: "a\tb".into()
                },
            ])
        );
        assert_eq!(marks("3\tone"), None);
        assert_eq!(marks("three\t1\tone"), None);
    }
}

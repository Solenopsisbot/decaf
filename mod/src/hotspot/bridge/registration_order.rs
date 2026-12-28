//! Which registrations have no one position.
//!
//! A mod that registers in a loop over a set keyed by identity hash (Waystones: `HashSet` of a
//! class with no `hashCode`) or over a salted `Map.of` (Lithostitched) registers in an order that
//! Java does not fix, so real Fabric's own order is not known here. `decaf.rt.sandbox.HashOrder`
//! recognizes the loop. The steps of one loop have no known order among themselves. The rows that
//! one step registers do, and so do the rows of two loops.
//!
//! The launch keeps the order that happened. The report says which rows are covered and lists the
//! steps of each such loop by registry and id. A registry with rows in two steps of one loop is
//! unordered for the host too (`StdHost::registry_order_known`), so an answer that depends on the
//! order is counted.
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
        nodes(&chains, 0..rows, 0)
    }
}

fn nodes(chains: &[Vec<&Mark>], rows: Range<usize>, depth: usize) -> Vec<Node> {
    let mut out = Vec::new();
    let mut at = rows.start;
    while at < rows.end {
        let Some(mark) = chains[at].get(depth) else {
            out.push(Node::Row(at));
            at += 1;
            continue;
        };
        // A row registered between them, by another thread, keeps its place.
        let run = |from: usize, same: &dyn Fn(&Mark) -> bool| {
            (from..rows.end)
                .find(|&row| !chains[row].get(depth).is_some_and(|mark| same(mark)))
                .unwrap_or(rows.end)
        };
        let end = run(at, &|other| other.of == mark.of);
        let mut steps = Vec::new();
        while at < end {
            let step = chains[at][depth].step;
            let stop = run(at, &|other| other.step == step).min(end);
            steps.push(nodes(chains, at..stop, depth + 1));
            at = stop;
        }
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
            Err(jni::errors::Error::JavaException) => Err(crate::hotspot::java_error(env)),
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
    /// its rows have an order, so it is refused.
    fn order_not_read(&mut self, rows: &[Range<usize>], why: &str) {
        let count: usize = rows.iter().map(Range::len).sum();
        self.report_refused.get_or_insert_with(|| {
            format!(
                "registration order: the loops around {count} registrations were not read: {why}"
            )
        });
    }
}

/// The report's registrations, the loops in them that have no one order, and the order that
/// happened in each of those (the listed positions of its rows, in turn).
pub(crate) fn report(state: &mut State) -> (Vec<Json>, Vec<Json>, Vec<Json>) {
    let rows = crate::runtime::verdict::registration_facts(state.backend.host());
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

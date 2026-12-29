//! Every distinct thing that sets, or would set, the Rust latch of `prelaunch_hold.rs`, up to the
//! end of `preLaunch`: `fabric_hold_causes`, part of `--fabric-epoch-ladder`.
//!
//! Report only. No latch, permit, answer, count or refusal reads anything here, and nothing is
//! recorded without the flag. The latch keeps its first cause alone. This keeps the later ones too,
//! so that one launch names all that must be proven before the hold can start.
//!
//! - **A row is a trigger, not a game use.** It says why Rust could not rule one out.
//! - **Names are checked, never copied.** A member is a route's own, or the target of a compiled
//!   call. One read out of a refusal must be a whole member of a JDK or shim class. Anything else is
//!   null: no argument, path, value or message is kept.
//! - **An outcome is what the native did**, not what the mod's code did with it. A trigger whose
//!   native gave none is counted in `outcomes_unseen`.
//! - It takes only the trace's own lock (`game_init_trace.rs`), and runs no Java. A receiver's
//!   class is JVMTI's word for it.

use super::{THREAD_CONTEXT, THREAD_COUNTED_CALLS, ThreadContext, WORKER_BINDING, in_task_window};
use crate::facts::Facts;
use crate::game_init_trace::{self, Phase};
use horizon_native_java::{MethodRef, OperandTier};
use jni::JNIEnv;
use jni::objects::JObject;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};

/// Distinct rows kept in each phase, so a busy selection cannot hide a `preLaunch` trigger.
const ROWS: usize = 512;
/// Receiver classes named in one row. The rest are counted together.
const RECEIVERS: usize = 16;
/// Bytes of the longest name kept.
const NAME: usize = 512;

/// Decaf's own labels for a thread count (`ModThreads.java`), under the owner `hotspot`.
const LABELS: &[&str] = &[
    "cross-origin Timer submission",
    "mod thread not joined",
    "mod thread outlived session",
    "mod thread outlived shutdown",
    "scheduled delayed/periodic task",
    "unbounded thread pool",
];
/// The same, where text follows the label. The text is dropped.
const LABEL_PREFIXES: &[&str] = &["saturable pool submission"];

/// Where the latch is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Door {
    Call,
    StaticRead,
    FieldRead,
    Lane,
    ObjectLane,
    /// A count or audit in the sandbox that is not harmless.
    Count,
    /// A counted call whose name could not be read.
    UnnamedCount,
    /// `recordAttributedCount`: a thread or task count, made on whichever thread asked.
    ThreadCount,
    /// `countAndRefuse`: a counted answer was used.
    CountRefused,
    /// A file model for a member that is not the JDK's.
    Model,
    Constructor,
    /// A class initializer, not Loader's, inside a crossing `prelaunch_hold::exact_call` permitted.
    Initializer,
    /// A `Refused` was built.
    Refused,
    /// The same, for a use that was counted before.
    RefusedAgain,
    /// The bridge refused the thread or the moment, before any route.
    RefusedOutside,
    /// The Rust latch copied Java's. Java's own reasons are in `java`.
    JavaLatch,
}

impl Door {
    fn text(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::StaticRead => "static_read",
            Self::FieldRead => "field_read",
            Self::Lane => "lane",
            Self::ObjectLane => "object_lane",
            Self::Count => "count",
            Self::UnnamedCount => "unnamed_count",
            Self::ThreadCount => "thread_count",
            Self::CountRefused => "count_and_refuse",
            Self::Model => "model",
            Self::Constructor => "refused_constructor",
            Self::Initializer => "initializer",
            Self::Refused => "refused",
            Self::RefusedAgain => "refused_already_counted",
            Self::RefusedOutside => "refused_outside_dispatch",
            Self::JavaLatch => "java_latch",
        }
    }
}

/// What a trigger is about, before its name is checked.
#[derive(Clone, Copy)]
enum Subject<'a> {
    None,
    Route(i32),
    /// The target of a compiled call, or one of [`LABELS`].
    Counted {
        owner: &'a str,
        name: &'a str,
        descriptor: &'a str,
    },
    /// A refusal's text, which can hold anything.
    Refusal(&'a str),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Member {
    Unknown,
    Route(i32),
    Named(String),
}

pub(crate) struct Cause<'a> {
    door: Door,
    detail: &'static str,
    thread: &'static str,
    subject: Subject<'a>,
}

/// A recorded trigger, for its outcome. The default is one that was not recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen(Option<(u64, usize)>);

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    stage: usize,
    door: Door,
    detail: &'static str,
    thread: &'static str,
    member: Member,
}

struct Row {
    key: Key,
    count: u64,
    receivers: BTreeMap<String, u64>,
    outcomes: BTreeMap<&'static str, u64>,
}

/// The rows of one trace, in the order each was first seen.
pub(crate) struct Causes {
    /// Which trace this is. A worker may finish a call of an earlier one.
    generation: u64,
    rows: Vec<Row>,
    index: HashMap<Key, usize>,
    kept: [usize; 2],
    dropped: [u64; 2],
}

impl Causes {
    pub(crate) fn new(generation: u64) -> Self {
        Self {
            generation,
            rows: Vec::new(),
            index: HashMap::new(),
            kept: [0; 2],
            dropped: [0; 2],
        }
    }

    pub(crate) fn add(
        &mut self,
        stage: usize,
        phase: Phase,
        facts: Option<&Facts>,
        cause: &Cause,
    ) -> Seen {
        let member = match cause.subject {
            Subject::None => None,
            Subject::Route(id) => Some(Member::Route(id)),
            Subject::Counted {
                owner,
                name,
                descriptor,
            } => counted_member(facts, owner, name, descriptor).map(Member::Named),
            Subject::Refusal(text) => match super::refused_store(text) {
                Some(id) => Some(Member::Route(id)),
                None => refused_member(facts, text).map(Member::Named),
            },
        };
        let key = Key {
            stage,
            door: cause.door,
            detail: cause.detail,
            thread: cause.thread,
            member: member.unwrap_or(Member::Unknown),
        };
        let at = if let Some(at) = self.index.get(&key) {
            *at
        } else if self.kept[phase as usize] == ROWS {
            self.dropped[phase as usize] += 1;
            return Seen::default();
        } else {
            self.kept[phase as usize] += 1;
            self.index.insert(key.clone(), self.rows.len());
            self.rows.push(Row {
                key,
                count: 0,
                receivers: BTreeMap::new(),
                outcomes: BTreeMap::new(),
            });
            self.rows.len() - 1
        };
        self.rows[at].count += 1;
        Seen(Some((self.generation, at)))
    }

    /// How the native behind `seen` ended. `receiver` is a class signature, or one of this
    /// module's own words.
    pub(crate) fn finish(
        &mut self,
        seen: Seen,
        facts: Option<&Facts>,
        receiver: Option<&str>,
        outcome: &'static str,
    ) {
        let Some((generation, at)) = seen.0 else {
            return;
        };
        if generation != self.generation {
            return;
        }
        let Some(row) = self.rows.get_mut(at) else {
            return;
        };
        *row.outcomes.entry(outcome).or_default() += 1;
        if let Some(receiver) = receiver {
            let mut kind = receiver_kind(facts, receiver);
            if row.receivers.len() >= RECEIVERS && !row.receivers.contains_key(kind) {
                kind = "more_classes";
            }
            match row.receivers.get_mut(kind) {
                Some(count) => *count += 1,
                None => {
                    row.receivers.insert(kind.to_owned(), 1);
                }
            }
        }
    }

    pub(crate) fn json(&self, stages: &[String], member: &dyn Fn(i32) -> String) -> Value {
        let rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(seq, row)| {
                let seen: u64 = row.outcomes.values().sum();
                json!({
                    "seq": seq,
                    "stage": stages.get(row.key.stage),
                    "door": row.key.door.text(),
                    "detail": row.key.detail,
                    "thread": row.key.thread,
                    "member": match &row.key.member {
                        Member::Unknown => Value::Null,
                        Member::Route(id) => member(*id).into(),
                        Member::Named(name) => name.as_str().into(),
                    },
                    "count": row.count,
                    "receivers": row.receivers,
                    "outcomes": row.outcomes,
                    "outcomes_unseen": row.count.saturating_sub(seen),
                })
            })
            .collect();
        json!({
            "stages": stages,
            "rows": rows,
            "dropped": {"open": self.dropped[0], "preLaunch": self.dropped[1]},
        })
    }
}

/// `fabric_hold_causes`: the rows [`Causes::json`] left in `trace`, beside the reasons Java kept
/// (`GameTouch.reasons`) in the same stages. Null when nothing was recorded.
pub(crate) fn report(trace: &mut Value, touch: &Value) -> Value {
    let Some(mut own) = trace
        .as_object_mut()
        .and_then(|trace| trace.remove("hold_triggers"))
    else {
        return Value::Null;
    };
    let none = Vec::new();
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let stages = list(&own["stages"]);
    let rust = own["rows"].take();
    let reasons = touch["reasons"].as_array().unwrap_or(&none);
    let (mut by_rust, mut by_java) = (false, false);
    let by_stage: Vec<_> = stages
        .iter()
        .map(|stage| {
            let rows: Vec<_> = rust
                .as_array()
                .unwrap_or(&none)
                .iter()
                .filter(|row| row["stage"] == *stage && row["door"] != Door::JavaLatch.text())
                .map(|row| row["seq"].clone())
                .collect();
            // Its number only: Java's subject is what a mod asked for, and is in its own report.
            let java: Vec<_> = reasons
                .iter()
                .filter(|reason| reason["stage"] == *stage)
                .map(|reason| json!({"seq": reason["seq"], "door": reason["door"]}))
                .collect();
            by_rust |= !rows.is_empty();
            by_java |= !java.is_empty();
            json!({
                "stage": stage,
                "rust": rows,
                "java": java,
                // By the end of this stage. Neither latch ever opens again.
                "closed_by": match (by_rust, by_java) {
                    (true, true) => "both",
                    (true, false) => "rust",
                    (false, true) => "java",
                    (false, false) => "none",
                },
            })
        })
        .collect();
    let unplaced = reasons
        .iter()
        .filter(|reason| !stages.contains(&reason["stage"]))
        .count();
    let java_complete = touch["window"] == "closed"
        && touch["errors"].as_array().is_some_and(Vec::is_empty)
        && touch["gaps"].as_array().is_some_and(Vec::is_empty);
    json!({
        "rust": rust,
        "by_stage": by_stage,
        "gaps": {
            "rust_rows_dropped": own["dropped"].take(),
            "java_reasons_unplaced": unplaced,
            // False: Java may have had a reason that is not here, so `rust` and `none` are not certain.
            "java_complete": java_complete,
        },
    })
}

/// A class signature's name if the JDK or the shim facts have it, and otherwise only its sort.
fn receiver_kind<'a>(facts: Option<&Facts>, receiver: &'a str) -> &'a str {
    if receiver.starts_with('[') {
        return "array";
    }
    match receiver
        .strip_prefix('L')
        .and_then(|name| name.strip_suffix(';'))
    {
        Some(name) if class_name(name) && known_owner(facts, name) => name,
        Some(_) => "other_class",
        None => receiver,
    }
}

fn known_owner(facts: Option<&Facts>, owner: &str) -> bool {
    horizon_native_java::is_jdk_owner(owner)
        || facts.is_some_and(|facts| facts.contains_class(owner))
}

fn counted_member(
    facts: Option<&Facts>,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Option<String> {
    if owner == "hotspot" {
        let label = LABELS.iter().find(|label| **label == name).or_else(|| {
            LABEL_PREFIXES
                .iter()
                .find(|label| name.starts_with(**label))
        })?;
        return Some(format!("{owner}#{label}"));
    }
    // The owner of a counted load is the name the mod asked for.
    let asked = name == "<load>";
    (class_name(owner)
        && member_name(name)
        && self::descriptor(descriptor)
        && (!asked || known_owner(facts, owner)))
    .then(|| format!("{owner}#{name}{descriptor}"))
}

/// The member a refusal starts with, if it is a whole one of a class that is known.
fn refused_member(facts: Option<&Facts>, text: &str) -> Option<String> {
    let first = text.split(' ').next()?;
    let first = first.strip_suffix(':').unwrap_or(first);
    let (owner, rest) = first.split_once('#')?;
    let at = rest.find('(')?;
    let (name, descriptor) = rest.split_at(at);
    (class_name(owner)
        && member_name(name)
        && self::descriptor(descriptor)
        && known_owner(facts, owner))
    .then(|| first.to_owned())
}

/// Which of Decaf's own phrases a refusal has. The text itself is not kept.
fn refusal_kind(text: &str) -> &'static str {
    const KINDS: &[(&str, &str)] = &[
        ("unknown value from counted host call", "unknown_value_used"),
        ("unknown native host call", "unknown_host_call"),
        ("external superclass constructor", "superclass_constructor"),
        ("bridge call from mod thread", "mod_thread"),
        ("reentrant bridge call", "reentrant"),
        ("no active bridge context", "no_context"),
        ("post-close", "post_close"),
    ];
    KINDS
        .iter()
        .find(|(phrase, _)| text.contains(phrase))
        .map_or("other", |(_, kind)| *kind)
}

fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}

fn class_name(name: &str) -> bool {
    name.len() <= NAME && name.split('/').all(identifier)
}

fn member_name(name: &str) -> bool {
    name.len() <= NAME && (matches!(name, "<init>" | "<clinit>" | "<load>") || identifier(name))
}

/// Whether `text` is one whole method or field descriptor.
fn descriptor(text: &str) -> bool {
    fn field(text: &str) -> Option<&str> {
        let text = text.trim_start_matches('[');
        match text.chars().next()? {
            'B' | 'C' | 'D' | 'F' | 'I' | 'J' | 'S' | 'Z' => Some(&text[1..]),
            'L' => {
                let (name, rest) = text[1..].split_once(';')?;
                class_name(name).then_some(rest)
            }
            _ => None,
        }
    }
    if text.len() > 4 * NAME {
        return false;
    }
    let Some(mut rest) = text.strip_prefix('(') else {
        return field(text) == Some("");
    };
    loop {
        if let Some(result) = rest.strip_prefix(')') {
            return result == "V" || field(result) == Some("");
        }
        match field(rest) {
            Some(after) => rest = after,
            None => return false,
        }
    }
}

/// Which sort of thread asks.
fn thread() -> &'static str {
    if WORKER_BINDING.with(|slot| slot.try_borrow().is_ok_and(|slot| slot.is_some())) {
        "mod_worker"
    } else if in_task_window() {
        "task_window"
    } else if THREAD_CONTEXT.get() == ThreadContext::Outside {
        // Also a mod worker's first crossing, which is what binds it.
        "unbound"
    } else {
        "dispatch"
    }
}

fn record(door: Door, detail: &'static str, subject: Subject) -> Seen {
    if !game_init_trace::recording() {
        return Seen::default();
    }
    game_init_trace::hold_cause(&Cause {
        door,
        detail,
        thread: thread(),
        subject,
    })
}

/// How the native behind `seen` ended.
pub(crate) fn outcome(seen: Seen, outcome: &'static str) {
    if seen != Seen::default() {
        game_init_trace::hold_outcome(seen, None, outcome);
    }
}

thread_local! {
    /// The trigger of the crossing this thread is in, from [`crossing`] to its [`Watch`].
    static CROSSING: Cell<Seen> = const { Cell::new(Seen(None)) };
}

/// A bridge crossing sets the latch. Only next to `prelaunch_hold::touch`: a crossing that does not
/// come there is no trigger.
#[inline]
pub(super) fn crossing(door: Door, id: i32) {
    if game_init_trace::recording() {
        CROSSING.set(record(door, "-", Subject::Route(id)));
    }
}

/// Reads how one crossing ends, from outside it.
pub(super) struct Watch {
    outer: Seen,
    counted: (u64, u64),
    receiver: Option<String>,
}

impl Watch {
    /// `None` when nothing is recorded. `receiver` is `None` for a lane, which has a handle only.
    #[inline]
    pub(super) fn enter(env: &JNIEnv, receiver: Option<&JObject>) -> Option<Self> {
        game_init_trace::recording().then(|| Self {
            outer: CROSSING.replace(Seen::default()),
            counted: THREAD_COUNTED_CALLS.get(),
            receiver: Some(match receiver {
                None => "handle".to_owned(),
                Some(object) if object.is_null() => "null_or_static".to_owned(),
                Some(object) => game_init_trace::class_signature(env, object)
                    .unwrap_or_else(|| "unread".to_owned()),
            }),
        })
    }

    /// `null`: whether the native answered null, or `None` for one that answers a number.
    pub(super) fn finish(self, env: &JNIEnv, null: Option<bool>) {
        let seen = CROSSING.replace(self.outer);
        if seen == Seen::default() {
            return;
        }
        let outcome = if env.exception_check().unwrap_or(true) {
            "raised"
        } else if THREAD_COUNTED_CALLS.get() != self.counted {
            // This call, or one it made on this thread. A worker's counts are not read here.
            "counted"
        } else {
            match null {
                Some(true) => "null_or_void",
                Some(false) => "object",
                None => "number_or_handle",
            }
        };
        game_init_trace::hold_outcome(seen, self.receiver.as_deref(), outcome);
    }
}

fn counted_subject(call: &MethodRef) -> Subject<'_> {
    Subject::Counted {
        owner: &call.owner,
        name: &call.name,
        descriptor: &call.descriptor,
    }
}

/// A count that is not harmless. `tier` is `None` for one its caller argued file-inert.
pub(super) fn count(call: &MethodRef, tier: Option<OperandTier>) -> Seen {
    let detail = match tier {
        None => "file_inert",
        Some(OperandTier::Pure) => "pure",
        Some(OperandTier::JdkData) => "jdk_data",
        Some(OperandTier::Other) => "other",
    };
    record(Door::Count, detail, counted_subject(call))
}

pub(crate) fn unnamed_count() -> Seen {
    record(Door::UnnamedCount, "-", Subject::None)
}

/// What a count native told Java. `shape` is its answer. For a file-inert count this is not the
/// mod's answer, which Java makes itself or takes from the real call.
pub(crate) fn count_shape(env: &JNIEnv, seen: Seen, shape: i32) {
    if seen == Seen::default() {
        return;
    }
    outcome(
        seen,
        match shape {
            _ if env.exception_check().unwrap_or(true) => "raised",
            -2 => "late_count",
            -1 => "placeholder",
            1..=4 => "empty_container",
            _ => "plain",
        },
    );
}

/// What an audited entrypoint's count told Java: null when every condition held.
pub(crate) fn audit_answer(env: &JNIEnv, seen: Seen, null: bool) {
    if seen == Seen::default() {
        return;
    }
    outcome(
        seen,
        if env.exception_check().unwrap_or(true) {
            "raised"
        } else if null {
            "audit_passed"
        } else {
            "audit_failed"
        },
    );
}

pub(super) fn thread_count(owner: &str, name: &str, descriptor: &str, inert: bool) -> Seen {
    record(
        Door::ThreadCount,
        if inert { "file_inert" } else { "file_effect" },
        Subject::Counted {
            owner,
            name,
            descriptor,
        },
    )
}

pub(super) fn count_refused(call: &MethodRef) {
    outcome(
        record(Door::CountRefused, "-", counted_subject(call)),
        "refused",
    );
}

pub(super) fn model(call: &MethodRef) {
    record(Door::Model, "-", counted_subject(call));
}

pub(super) fn initializer(class: &str) {
    record(
        Door::Initializer,
        "-",
        Subject::Counted {
            owner: class,
            name: "<clinit>",
            descriptor: "()V",
        },
    );
}

pub(super) fn constructor(id: i32) {
    outcome(
        record(Door::Constructor, "-", Subject::Route(id)),
        "refused",
    );
}

/// `counted`: whether the use was counted before the refusal was built.
pub(super) fn refusal(door: Door, text: &str, counted: bool) {
    if game_init_trace::recording() {
        outcome(
            record(door, refusal_kind(text), Subject::Refusal(text)),
            if counted {
                "already_counted"
            } else {
                "refused"
            },
        );
    }
}

/// Java's latch closed the Rust one. `answered`: Java said so, rather than fail to answer.
pub(super) fn java_latch(answered: bool) {
    outcome(
        record(Door::JavaLatch, "-", Subject::None),
        if answered { "possible" } else { "no_answer" },
    );
}

#[cfg(test)]
mod tests {
    //! No JVM, and nothing global: each test has rows of its own.
    use super::*;

    const NODE: &str = "(Ljava/lang/String;ZI)Lorg/objectweb/asm/tree/ClassNode;";
    const PROVIDER: &str = "org/spongepowered/asm/service/IClassBytecodeProvider";

    fn cause<'a>(door: Door, detail: &'static str, subject: Subject<'a>) -> Cause<'a> {
        Cause {
            door,
            detail,
            thread: "dispatch",
            subject,
        }
    }

    fn counted<'a>(owner: &'a str, name: &'a str, descriptor: &'a str) -> Subject<'a> {
        Subject::Counted {
            owner,
            name,
            descriptor,
        }
    }

    fn stages() -> Vec<String> {
        vec!["before open".into(), "slot 0 a.A".into()]
    }

    #[test]
    fn later_triggers_are_kept_apart_by_stage_door_and_thread() {
        let mut causes = Causes::new(1);
        let call = cause(Door::Call, "-", Subject::Route(7));
        for _ in 0..3 {
            let seen = causes.add(0, Phase::Open, None, &call);
            causes.finish(seen, None, Some("Ljava/util/ArrayList;"), "object");
        }
        let node = cause(
            Door::Count,
            "file_inert",
            counted(PROVIDER, "getClassNode", NODE),
        );
        let seen = causes.add(0, Phase::Open, None, &node);
        causes.finish(seen, None, None, "plain");
        let mut worker = cause(
            Door::ThreadCount,
            "file_inert",
            counted("hotspot", "scheduled delayed/periodic task", "()V"),
        );
        causes.add(0, Phase::Open, None, &worker);
        worker.thread = "mod_worker";
        causes.add(0, Phase::Open, None, &worker);
        causes.add(1, Phase::PreLaunch, None, &call);
        let report = causes.json(&stages(), &|id| format!("route{id}"));
        let rows = report["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 5, "{report}");
        assert_eq!(
            rows[0],
            json!({"seq": 0, "stage": "before open", "door": "call", "detail": "-",
                "thread": "dispatch", "member": "route7", "count": 3,
                "receivers": {"java/util/ArrayList": 3}, "outcomes": {"object": 3},
                "outcomes_unseen": 0})
        );
        assert_eq!(rows[1]["member"], format!("{PROVIDER}#getClassNode{NODE}"));
        assert_eq!(rows[1]["detail"], "file_inert");
        assert_eq!(
            rows[2]["member"], "hotspot#scheduled delayed/periodic task",
            "{report}"
        );
        assert_eq!(rows[2]["outcomes_unseen"], 1);
        assert_eq!(rows[3]["thread"], "mod_worker");
        assert_eq!(rows[4]["stage"], "slot 0 a.A");
    }

    #[test]
    fn no_argument_or_message_text_is_kept() {
        let member = "java/io/OutputStream#write([BII)V";
        assert_eq!(
            refused_member(None, &format!("{member}: unknown value of /home/me/secret")).as_deref(),
            Some(member)
        );
        for text in [
            "/home/me/secret#a()V",
            "java/io/File#<init>",
            "java/io/File#a(secret)V",
            "java/io/File#a()Vsecret",
            "java/io/File#my secret()V",
            "demo/Mod#secret()V",
            "Mixin service class bytes java/lang/Secret",
            "secret",
            "",
        ] {
            assert_eq!(refused_member(None, text), None, "{text}");
        }
        // A load is counted under the name the mod asked for.
        assert_eq!(counted_member(None, "demo/Secret", "<load>", "()V"), None);
        assert!(counted_member(None, "java/lang/String", "<load>", "()V").is_some());
        assert_eq!(counted_member(None, "hotspot", "secret", "()V"), None);
        assert_eq!(
            counted_member(None, "hotspot", "saturable pool submission secret", "()V").as_deref(),
            Some("hotspot#saturable pool submission")
        );
        let mut causes = Causes::new(1);
        let text = "secret: unknown value from counted host call secret was used";
        let seen = causes.add(
            0,
            Phase::Open,
            None,
            &cause(Door::Refused, refusal_kind(text), Subject::Refusal(text)),
        );
        causes.finish(seen, None, Some("Ldemo/Secret;"), "refused");
        let store = cause(
            Door::Refused,
            "other",
            Subject::Refusal("putfield member 9"),
        );
        causes.add(0, Phase::Open, None, &store);
        let report = causes.json(&stages(), &|id| format!("route{id}"));
        assert!(!report.to_string().to_lowercase().contains("secret"));
        assert_eq!(report["rows"][0]["member"], Value::Null);
        assert_eq!(report["rows"][0]["detail"], "unknown_value_used");
        assert_eq!(report["rows"][0]["receivers"], json!({"other_class": 1}));
        assert_eq!(report["rows"][1]["member"], "route9");
    }

    #[test]
    fn an_initializer_is_named_by_its_class() {
        let mut causes = Causes::new(1);
        let subject = counted("demo/Main", "<clinit>", "()V");
        let first = cause(Door::Initializer, "-", subject);
        causes.add(0, Phase::Open, None, &first);
        let report = causes.json(&stages(), &|id| id.to_string());
        assert_eq!(report["rows"][0]["door"], "initializer");
        assert_eq!(report["rows"][0]["member"], "demo/Main#<clinit>()V");
        assert_eq!(report["rows"][0]["outcomes_unseen"], 1);
    }

    #[test]
    fn only_whole_descriptors_pass() {
        for good in ["()V", "(I[JLjava/lang/String;)[[Z", "Ljava/util/List;", "F"] {
            assert!(descriptor(good), "{good}");
        }
        for bad in [
            "",
            "V",
            "()",
            "(V)V",
            "(I",
            "(L;)V",
            "()VV",
            "II",
            "(Ljava/x)V",
        ] {
            assert!(!descriptor(bad), "{bad}");
        }
    }

    #[test]
    fn rows_and_receivers_are_bounded_and_say_so() {
        let mut causes = Causes::new(1);
        let route = |id| cause(Door::Call, "-", Subject::Route(id));
        for id in 0..ROWS as i32 {
            assert_ne!(
                causes.add(0, Phase::Open, None, &route(id)),
                Seen::default()
            );
        }
        assert_eq!(
            causes.add(0, Phase::Open, None, &route(-1)),
            Seen::default()
        );
        // A known row still counts, and `preLaunch` has rows of its own.
        let first = causes.add(0, Phase::Open, None, &route(0));
        let late = causes.add(1, Phase::PreLaunch, None, &route(0));
        assert_ne!(late, Seen::default());
        for n in 0..RECEIVERS + 2 {
            causes.finish(first, None, Some(&format!("Ljava/util/C{n};")), "object");
        }
        let report = causes.json(&stages(), &|id| id.to_string());
        assert_eq!(report["dropped"], json!({"open": 1, "preLaunch": 0}));
        assert_eq!(report["rows"][0]["count"], 2);
        assert_eq!(report["rows"][0]["receivers"]["more_classes"], 2);
    }

    #[test]
    fn an_outcome_of_an_earlier_trace_is_dropped() {
        let route = cause(Door::Call, "-", Subject::Route(1));
        let old = Causes::new(1).add(0, Phase::Open, None, &route);
        let mut causes = Causes::new(2);
        causes.add(0, Phase::Open, None, &route);
        causes.finish(old, None, None, "object");
        causes.finish(Seen::default(), None, None, "object");
        let report = causes.json(&stages(), &|id| id.to_string());
        assert_eq!(report["rows"][0]["outcomes"], json!({}));
        assert_eq!(report["rows"][0]["outcomes_unseen"], 1);
    }

    #[test]
    fn both_latches_are_shown_side_by_side() {
        let mut causes = Causes::new(1);
        // Rust's copy of Java's latch is no cause of its own.
        causes.add(
            0,
            Phase::Open,
            None,
            &cause(Door::JavaLatch, "-", Subject::None),
        );
        causes.add(
            1,
            Phase::PreLaunch,
            None,
            &cause(Door::Call, "-", Subject::Route(1)),
        );
        let trace =
            || json!({"hold_triggers": causes.json(&stages(), &|id| id.to_string()), "kept": 1});
        let touch = json!({"window": "closed", "errors": [], "gaps": [], "reasons": [
            {"seq": 1, "stage": "before open", "door": "loader", "subject": "net.minecraft.Asked"},
            {"seq": 2, "stage": "elsewhere", "door": "member", "subject": "x"},
        ]});
        let mut own = trace();
        let both = report(&mut own, &touch);
        assert_eq!(own, json!({"kept": 1}));
        assert_eq!(
            both["by_stage"],
            json!([
                {"stage": "before open", "rust": [], "java": [{"seq": 1, "door": "loader"}],
                    "closed_by": "java"},
                {"stage": "slot 0 a.A", "rust": [1], "java": [], "closed_by": "both"},
            ])
        );
        assert_eq!(both["gaps"]["java_reasons_unplaced"], 1);
        assert_eq!(both["gaps"]["java_complete"], true);
        assert!(!both.to_string().contains("Asked"));
        // Without Java's report, Rust's word alone is not a clean Java latch.
        let alone = report(&mut trace(), &Value::Null);
        assert_eq!(alone["by_stage"][0]["closed_by"], "none");
        assert_eq!(alone["by_stage"][1]["closed_by"], "rust");
        assert_eq!(alone["gaps"]["java_complete"], false);
        assert_eq!(report(&mut Value::Null, &touch), Value::Null);
    }
}

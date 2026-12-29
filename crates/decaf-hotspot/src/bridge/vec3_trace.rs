//! Why a `Vec3` a mod built is not known: the report's `fabric_vec3_corners`.
//!
//! `vec3_values.rs` leaves a constructor or a read to the host for one of many reasons, and the
//! report's counts name only the member. With `--fabric-epoch-ladder` this module keeps the reason
//! of each such call, what became of the numbers that were known, and where the module closed.
//! `decaf.rt.ShapeTurns` keeps the same for the corners it is asked to prove.
//!
//! It is written after each decision and read only by the report. No answer, count or gate depends
//! on it, and it is absent without the flag. A row holds counts, the ladder's slot (`open`, an
//! entrypoint's index, `end`) and fixed words of Decaf's own: no name, path, number, digest or
//! offset of a mod's. It takes no stack: `ShapeTurns` describes the frames its proof has read.
use jni::JNIEnv;
use jni::objects::JObjectArray;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// Calls left to the host that are kept in order. The counts by slot go on.
const ROWS: usize = 64;
/// Objects whose fate is kept for a later read.
const FATES: usize = 4096;

const JAVA: &str = "decaf/rt/ShapeTurns";

#[derive(Debug, PartialEq, Eq)]
struct Row {
    /// Number of this unanswered call, from 0.
    seq: u64,
    slot: String,
    member: &'static str,
    reason: &'static str,
    /// For a read, what became of the object's numbers.
    fate: Option<&'static str>,
    /// Which call of `ShapeTurns.verified` this constructor made, from 0.
    proof: Option<u64>,
}

/// `(member, reason, fate)`.
type Why = (&'static str, &'static str, Option<&'static str>);

#[derive(Debug, Default)]
pub(crate) struct Trace {
    slot: String,
    /// The slot in which a write past the bridge was first seen to have closed the module.
    closed: Option<String>,
    /// The slot of the first call that met a counted number, and whether only mod threads had one.
    number: Option<(String, bool)>,
    asked: BTreeMap<&'static str, u64>,
    answered: BTreeMap<&'static str, u64>,
    /// Constructors whose numbers were kept by a proof of `ShapeTurns`.
    proven: u64,
    proofs: u64,
    /// Known objects whose numbers were forgotten, by why.
    lost: BTreeMap<&'static str, u64>,
    unanswered: u64,
    by_slot: Vec<(String, BTreeMap<Why, u64>)>,
    rows: Vec<Row>,
    fates: HashMap<i64, &'static str>,
    /// Objects past [`FATES`].
    fates_dropped: u64,
    /// `Bridge.vec3Written()` calls in this process before the session, and since.
    pub(super) writes: (u64, u64),
}

impl Trace {
    pub(super) fn at(slot: &str) -> Self {
        Self {
            slot: slot.into(),
            ..Self::default()
        }
    }

    /// The current slot ends, with the module `closed` or not.
    pub(super) fn end_slot(&mut self, closed: bool) {
        if closed && self.closed.is_none() {
            self.closed = Some(self.slot.clone());
        }
    }

    pub(super) fn slot(&mut self, label: &str) {
        self.slot = label.into();
    }

    pub(super) fn asked(&mut self, member: &'static str) {
        *self.asked.entry(member).or_default() += 1;
    }

    pub(super) fn answered(&mut self, member: &'static str) {
        *self.answered.entry(member).or_default() += 1;
    }

    /// A counted number is known to have been answered.
    pub(super) fn number(&mut self, only_threads: bool) {
        if self.number.is_none() {
            self.number = Some((self.slot.clone(), only_threads));
        }
    }

    /// `ShapeTurns.verified` is about to be asked. Its number, from 0.
    pub(super) fn proof(&mut self) -> u64 {
        self.proofs += 1;
        self.proofs - 1
    }

    /// The numbers of `id` are kept.
    pub(super) fn kept(&mut self, id: i64, proven: bool) {
        self.fates.remove(&id);
        self.proven += u64::from(proven);
    }

    /// The numbers of these objects were known and are forgotten.
    pub(super) fn lose(&mut self, ids: impl Iterator<Item = i64>, why: &'static str) {
        for id in ids {
            *self.lost.entry(why).or_default() += 1;
            self.fate(id, why);
        }
    }

    fn fate(&mut self, id: i64, why: &'static str) {
        if self.fates.len() < FATES || self.fates.contains_key(&id) {
            self.fates.insert(id, why);
        } else {
            self.fates_dropped += 1;
        }
    }

    pub(super) fn released(&mut self, id: i64) {
        self.fates.remove(&id);
    }

    /// A constructor is left to the host. `id` is its object, once that is known.
    pub(super) fn not_kept(&mut self, id: Option<i64>, reason: &'static str, proof: Option<u64>) {
        if let Some(id) = id {
            self.fate(id, reason);
        }
        self.leave("constructor", reason, None, proof);
    }

    /// A read is left to the host before its object's numbers were looked for.
    pub(super) fn not_read(&mut self, reason: &'static str) {
        self.leave("read", reason, None, None);
    }

    /// A read found no numbers for `id`.
    pub(super) fn unknown(&mut self, id: i64) {
        let fate = self.fates.get(&id).copied();
        let fate = fate.unwrap_or(if self.fates_dropped == 0 {
            "constructor_not_seen"
        } else {
            "constructor_not_seen_or_dropped"
        });
        self.leave("read", "numbers_not_known", Some(fate), None);
    }

    fn leave(
        &mut self,
        member: &'static str,
        reason: &'static str,
        fate: Option<&'static str>,
        proof: Option<u64>,
    ) {
        if self.by_slot.last().is_none_or(|(at, _)| *at != self.slot) {
            self.by_slot.push((self.slot.clone(), BTreeMap::new()));
        }
        if let Some((_, reasons)) = self.by_slot.last_mut() {
            *reasons.entry((member, reason, fate)).or_default() += 1;
        }
        if self.rows.len() < ROWS {
            self.rows.push(Row {
                seq: self.unanswered,
                slot: self.slot.clone(),
                member,
                reason,
                fate,
                proof,
            });
        }
        self.unanswered += 1;
    }
}

/// One of the fixed words `ShapeTurns` writes. Anything else is not passed on.
fn word(text: &str) -> &str {
    if text.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
        text
    } else {
        "unexpected_word"
    }
}

/// [`word`], or `None` for a column a row does not have.
fn given(text: &str) -> Option<&str> {
    (text != "-").then(|| word(text))
}

/// The rows of `ShapeTurns.traceRows`: the counts by group, and the refused proofs by number.
fn java_rows(rows: &[String]) -> (Value, HashMap<u64, Value>) {
    let mut groups: BTreeMap<&str, BTreeMap<&str, u64>> = BTreeMap::new();
    let mut refused = HashMap::new();
    for row in rows {
        match row.split('\t').collect::<Vec<_>>()[..] {
            ["count", group, what, count] => {
                let count = count.parse::<u64>().unwrap_or(0);
                *groups
                    .entry(word(group))
                    .or_default()
                    .entry(word(what))
                    .or_default() += count;
            }
            ["row", call, why, found, detail] => {
                let Ok(call) = call.parse::<u64>() else {
                    continue;
                };
                refused.insert(
                    call,
                    json!({"check": word(why), "found": given(found), "detail": given(detail)}),
                );
            }
            _ => {}
        }
    }
    (json!(groups), refused)
}

/// The report's `fabric_vec3_corners`. Null when nothing recorded; `java` is `None` when
/// `ShapeTurns` could not be asked.
fn render(trace: Option<&Trace>, java: Option<&[String]>) -> Value {
    let Some(trace) = trace else {
        return Value::Null;
    };
    let (groups, refused) = java.map(java_rows).unwrap_or_default();
    let closed_by = || match groups["write"].as_object() {
        Some(kinds) if kinds.len() == 1 => kinds.keys().next().map(String::as_str),
        Some(kinds) if !kinds.is_empty() => Some("one_of_several_kinds"),
        _ => Some("not_found"),
    };
    let of = |counts: &BTreeMap<&str, u64>, member: &str| counts.get(member).copied().unwrap_or(0);
    let why =
        |(member, reason, fate): &Why| json!({"member": member, "reason": reason, "numbers": fate});
    json!({
        "constructors": {
            "asked": of(&trace.asked, "constructor"),
            "kept": of(&trace.answered, "constructor"),
            "kept_by_proof": trace.proven,
        },
        "reads": {"asked": of(&trace.asked, "read"), "answered": of(&trace.answered, "read")},
        "closed": trace.closed.as_ref().map(|slot| json!({"slot": slot, "by": closed_by()})),
        "writes_past_the_bridge": {"before_open": trace.writes.0, "since_open": trace.writes.1},
        "counted_number": trace.number.as_ref()
            .map(|(slot, threads)| json!({"slot": slot, "only_mod_threads": threads})),
        "known_then_lost": trace.lost,
        "unanswered": trace.unanswered,
        "by_slot": trace.by_slot.iter().map(|(slot, reasons)| json!({
            "slot": slot,
            "reasons": reasons.iter().map(|(key, count)| {
                let mut row = why(key);
                row["count"] = json!(count);
                row
            }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "rows": trace.rows.iter().map(|row| {
            let mut told = why(&(row.member, row.reason, row.fate));
            told["seq"] = json!(row.seq);
            told["slot"] = json!(row.slot);
            told["proof"] = json!(row.proof.and_then(|call| refused.get(&call)));
            told
        }).collect::<Vec<_>>(),
        "rows_kept": ROWS,
        "fates_dropped": trace.fates_dropped,
        "shape_turns": if java.is_some() { groups } else { Value::Null },
    })
}

/// Run `f` on `ShapeTurns` and leave no exception behind. `None` when it failed: the trace then
/// lacks that part and the launch goes on.
fn call<T>(env: &mut JNIEnv, f: impl FnOnce(&mut JNIEnv) -> jni::errors::Result<T>) -> Option<T> {
    super::set_aside_pending(env, |env| {
        let done = env.with_local_frame(16, f);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        done.ok()
    })
}

/// Trace this launch, from before the loader opens. Never with the bridge state borrowed.
pub(crate) fn start(env: &mut JNIEnv) {
    let _ = super::try_with(|s| s.trace_vec3("open"));
    call(env, |env| {
        env.call_static_method(JAVA, "traceStart", "()V", &[])
            .map(drop)
    });
}

/// Stops, and gives the report's `fabric_vec3_corners`. Never with the bridge state borrowed.
pub(crate) fn report(env: &mut JNIEnv) -> Value {
    let trace = super::try_with(|s| s.take_vec3_trace()).ok().flatten();
    let rows = call(env, |env| {
        let rows = env
            .call_static_method(JAVA, "traceRows", "()[Ljava/lang/String;", &[])?
            .l()?;
        Ok(crate::mixin::string_array(env, &JObjectArray::from(rows)).ok())
    });
    render(trace.as_ref(), rows.flatten().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(rows: &[&str]) -> Vec<String> {
        rows.iter().map(|&row| row.to_owned()).collect()
    }

    #[test]
    fn a_launch_without_the_flag_reports_nothing() {
        assert_eq!(render(None, None), Value::Null);
        assert_eq!(
            render(None, Some(&rows(&["count\tproof\tasked\t3"]))),
            Value::Null
        );
    }

    #[test]
    fn a_read_says_why_its_constructor_was_not_kept() {
        let mut trace = Trace::at("open");
        trace.slot("16");
        trace.asked("constructor");
        trace.number(false);
        let proof = trace.proof();
        trace.not_kept(Some(7), "not_proven", Some(proof));
        trace.asked("read");
        trace.unknown(7);
        trace.asked("read");
        trace.unknown(8);
        trace.slot("17");
        trace.not_read("gate_selection_unknown");
        let java = rows(&[
            "count\tproof\tasked\t1",
            "count\tcaller\tstopped_at_store\t1",
            "row\t0\tcaller_site\t-\tscan_stopped_at_store",
        ]);
        let report = render(Some(&trace), Some(&java));
        assert_eq!(
            report["rows"][0],
            json!({"seq": 0, "slot": "16", "member": "constructor", "reason": "not_proven",
                "numbers": null, "proof": {"check": "caller_site", "found": null,
                    "detail": "scan_stopped_at_store"}})
        );
        assert_eq!(report["rows"][1]["numbers"], "not_proven");
        assert_eq!(report["rows"][1]["proof"], Value::Null);
        assert_eq!(report["rows"][2]["numbers"], "constructor_not_seen");
        assert_eq!(report["by_slot"][0]["slot"], "16");
        assert_eq!(report["by_slot"][0]["reasons"].as_array().unwrap().len(), 3);
        assert_eq!(
            report["by_slot"][1]["reasons"],
            json!([{"member": "read", "reason": "gate_selection_unknown", "numbers": null, "count": 1}])
        );
        assert_eq!(
            report["counted_number"],
            json!({"slot": "16", "only_mod_threads": false})
        );
        assert_eq!(report["shape_turns"]["caller"]["stopped_at_store"], 1);
        assert_eq!(report["closed"], Value::Null);
        // Without the Java half the rest still stands.
        let alone = render(Some(&trace), None);
        assert_eq!(alone["shape_turns"], Value::Null);
        assert_eq!(alone["rows"][0]["proof"], Value::Null);
        assert_eq!(alone["rows"][0]["reason"], "not_proven");
    }

    #[test]
    fn the_first_closed_slot_stays_and_its_cause_is_named_only_when_there_is_one() {
        let mut trace = Trace::at("open");
        trace.end_slot(false);
        trace.slot("3");
        trace.end_slot(true);
        trace.slot("4");
        trace.end_slot(true);
        for (java, by) in [
            (&["count\twrite\tfield_store\t2"][..], "field_store"),
            (
                &["count\twrite\tfield_store\t2", "count\twrite\tother\t1"][..],
                "one_of_several_kinds",
            ),
            (&[][..], "not_found"),
        ] {
            let report = render(Some(&trace), Some(&rows(java)));
            assert_eq!(report["closed"], json!({"slot": "3", "by": by}));
        }
    }

    #[test]
    fn rows_and_fates_are_bounded_and_the_counts_go_on() {
        let mut trace = Trace::at("open");
        for id in 0..FATES as i64 + 5 {
            trace.not_kept(Some(id), "closed", None);
        }
        assert_eq!((trace.rows.len(), trace.fates.len()), (ROWS, FATES));
        assert_eq!(trace.unanswered, FATES as u64 + 5);
        trace.unknown(FATES as i64 + 1);
        let report = render(Some(&trace), None);
        assert_eq!(report["fates_dropped"], 5);
        let reasons = report["by_slot"][0]["reasons"].as_array().unwrap();
        assert_eq!(reasons[0]["count"], FATES + 5);
        assert_eq!(reasons[1]["numbers"], "constructor_not_seen_or_dropped");
        // A released handle's fate goes with it.
        trace.released(0);
        assert_eq!(trace.fates.len(), FATES - 1);
    }

    /// Whatever Java gives, only its fixed words come out.
    #[test]
    fn a_word_that_is_not_decafs_own_is_not_reported() {
        let mut trace = Trace::at("open");
        trace.not_kept(None, "not_proven", Some(0));
        let java = rows(&[
            "row\t0\tcom.example.Block\t/home/mod.jar\t263",
            "count\tcom/example/Block\tSHAPE\t1",
            "com.example.Block",
        ]);
        let said = render(Some(&trace), Some(&java)).to_string();
        for leaked in ["example", "home", "263", "SHAPE"] {
            assert!(!said.contains(leaked), "{said}");
        }
        assert!(said.contains("unexpected_word"), "{said}");
    }
}

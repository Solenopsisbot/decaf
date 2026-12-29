//! `fabric_first_game_touch`: game classes a launch asked for by name (`GameTouch.java`).
//! Part of `--fabric-epoch-ladder`, report only. Never call it with the bridge state borrowed.
use crate::hotspot::bridge;
use jni::JNIEnv;
use jni::objects::{JObjectArray, JValue};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const CLASS: &str = "decaf/rt/sandbox/GameTouch";
static ON: AtomicBool = AtomicBool::new(false);
/// A call that failed leaves a hole, so the report says so. It never fails the launch.
static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn failed(what: &str, why: impl std::fmt::Display) {
    let mut errors = ERRORS.lock().unwrap_or_else(|e| e.into_inner());
    if errors.len() < 16 {
        errors.push(format!("{what}: {why}"));
    }
}

fn call<T>(
    env: &mut JNIEnv,
    what: &str,
    f: impl FnOnce(&mut JNIEnv) -> jni::errors::Result<T>,
) -> Option<T> {
    bridge::set_aside_pending(env, |env| {
        let done = env.with_local_frame(16, f);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        done.map_err(|e| failed(what, e)).ok()
    })
}

fn labelled(env: &mut JNIEnv, method: &str, label: &str) {
    call(env, method, |env| {
        let label = env.new_string(label)?;
        env.call_static_method(
            CLASS,
            method,
            "(Ljava/lang/String;)V",
            &[JValue::Object(&label)],
        )
        .map(drop)
    });
}

pub(crate) fn start(env: &mut JNIEnv, label: &str) {
    ERRORS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    ON.store(true, Ordering::Release);
    labelled(env, "start", label);
}

/// Sample the Java latch even when an earlier Rust latch has already closed the hold.
/// The caller records the sampling boundary, not an inferred time of first use.
pub(crate) fn possible_cause(env: &mut JNIEnv) -> Option<String> {
    call(env, "cause", |env| {
        let cause = env
            .call_static_method(CLASS, "cause", "()Ljava/lang/String;", &[])?
            .l()?;
        if cause.is_null() {
            return Ok(None);
        }
        let value: String = env.get_string(&jni::objects::JString::from(cause))?.into();
        Ok(Some(value))
    })
    .flatten()
}

pub(crate) fn stage(env: &mut JNIEnv, label: &str) {
    if ON.load(Ordering::Acquire) {
        labelled(env, "stage", label);
    }
}

pub(crate) fn stop(env: &mut JNIEnv) {
    if ON.load(Ordering::Acquire) {
        call(env, "stop", |env| {
            env.call_static_method(CLASS, "stop", "()V", &[]).map(drop)
        });
    }
}

/// Stops, and gives the report's `fabric_first_game_touch`.
pub(crate) fn report(env: &mut JNIEnv) -> Value {
    stop(env);
    if !ON.swap(false, Ordering::AcqRel) {
        return Value::Null;
    }
    let rows = trace_rows(env, "rows");
    let reasons = trace_rows(env, "reasons");
    let facts = bridge::active_facts();
    let (mut touches, mut stages, mut gaps) = (Vec::new(), Vec::new(), Vec::new());
    let mut first = serde_json::Map::new();
    let mut window = Value::Null;
    for row in &rows {
        let columns: Vec<&str> = row.split('\t').collect();
        match columns[..] {
            [
                "touch",
                seq,
                kind,
                class,
                _,
                stage,
                door,
                thread,
                caller,
                within,
            ] => {
                let touch = json!({
                    "seq": seq.parse::<u64>().ok(), "kind": kind, "class": class,
                    // Null without facts. False also covers a name nothing supplies.
                    "shim": facts.as_ref().map(|facts| facts.class(class).is_some()),
                    "stage": stage, "door": door, "thread": thread, "caller": caller,
                    "within": within,
                });
                first.entry(kind).or_insert_with(|| touch.clone());
                touches.push(touch);
            }
            ["stage", _, label] => stages.push(label),
            ["window", state] => window = state.into(),
            _ => gaps.push(columns.join(" ")),
        }
    }
    let mut signals = Vec::new();
    for row in &reasons {
        let columns: Vec<_> = row.split('\t').collect();
        match columns[..] {
            ["reason", seq, _, stage, door, subject] => signals.push(json!({
                "seq": seq.parse::<u64>().ok(), "stage": stage, "door": door, "subject": subject
            })),
            _ => gaps.push(columns.join(" ")),
        }
    }
    let mut outcomes = Vec::new();
    for row in trace_rows(env, "outcomes") {
        let columns: Vec<_> = row.split('\t').collect();
        match columns[..] {
            ["outcome", stage, what, class, outcome, count] => outcomes.push(json!({
                "stage": stage, "what": what, "class": class, "outcome": outcome,
                "count": count.parse::<u64>().ok(),
            })),
            _ => gaps.push(columns.join(" ")),
        }
    }
    let errors = ERRORS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    json!({"first": first, "touches": touches, "stages": stages, "gaps": gaps,
           "window": window, "reasons": signals, "outcomes": outcomes, "errors": errors})
}

fn trace_rows(env: &mut JNIEnv, method: &str) -> Vec<String> {
    let rows = call(env, method, |env| {
        let rows = env
            .call_static_method(CLASS, method, "()[Ljava/lang/String;", &[])?
            .l()?;
        Ok(crate::hotspot::mixin::string_array(env, &JObjectArray::from(rows)))
    });
    match rows {
        Some(Ok(rows)) => rows,
        Some(Err(why)) => {
            failed(method, why);
            Vec::new()
        }
        None => Vec::new(),
    }
}

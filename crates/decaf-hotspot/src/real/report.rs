//! The report of a real startup: the modelled launch's fields where they still mean something, null
//! and named in `not_applicable` where they do not, and what a comparison with real Fabric needs.

use super::files::{self, Folder};
use super::record::{self, Entry, Event, Outcome, Record};
use super::stop::AtStop;
use super::{GAME, Launch};
use serde_json::{Map, Value, json};
use std::time::Duration;

/// Fields of a modelled launch that describe its models. Here nothing is modelled before the stop,
/// so there is nothing they could count.
const NOT_APPLICABLE: &[&str] = &[
    "host_calls",
    "unknown_host_call_count",
    "unknown_host_calls",
    "bridge_refusals",
    "bridge_poisoned",
    "outside_context_refusals",
    "reentrant_bridge_refusals",
    "registrations",
    "registration_order_unknown",
    "listeners",
    "game_listeners",
    "lambdas_crossed",
    "lambdas_live",
    "model_pins",
    "random_sources",
    "timing_dependent",
    "mixin",
    "mixin_configs",
    "scale",
    "fabric_boot",
    "fabric_bootstrap_hold",
];

pub(super) struct Report {
    fields: Map<String, Value>,
    prepared: Duration,
    stopped: bool,
}

impl Report {
    pub fn new(launch: &Launch, prepared: Duration) -> Self {
        let mut fields = Map::new();
        for (name, value) in [
            ("status", json!("error")),
            ("runtime", json!("hotspot")),
            ("mode", json!("real-startup")),
            ("kind", json!("preLaunch,main,server")),
            ("verdict", json!("real-startup-failed")),
            ("report_refused", Value::Null),
            (
                "real_startup",
                json!({
                    "game": GAME.version,
                    "server_jar_sha256": launch.game_jar.sha256,
                    "game_jar_sha256": crate::loader::builtin_roots::INDEX_GAME_JAR_SHA256,
                    "loader_jar_sha256": crate::loader::real::LOADER_SHA256,
                    "jvm_options": launch.options,
                    "game_folder": launch.folder.to_string_lossy(),
                }),
            ),
        ] {
            fields.insert(name.into(), value);
        }
        for name in NOT_APPLICABLE {
            fields.insert((*name).into(), Value::Null);
        }
        fields.insert(
            "not_applicable".into(),
            json!({
                "reason": "a real startup models nothing: Fabric Loader, Mixin and the game's own \
                           classes ran up to the stop, so no call was answered or counted by Decaf",
                "fields": NOT_APPLICABLE,
            }),
        );
        Self {
            fields,
            prepared,
            stopped: false,
        }
    }

    fn set(&mut self, name: &str, value: Value) {
        self.fields.insert(name.into(), value);
    }

    /// Everything known once the launch has ended one way or another.
    pub fn ended(&mut self, event: &Event) {
        let (how, error) = match event {
            Event::Stopped(at) => {
                self.stopped = true;
                self.at_stop(at);
                self.data_packs(at);
                (json!({"how": "stopped"}), None)
            }
            Event::Returned => (
                json!({"how": "returned"}),
                Some("the game's main came to its end before the stop".to_owned()),
            ),
            Event::Threw(thrown) => (
                json!({"how": "threw", "thrown": thrown}),
                Some(format!("Knot threw before the stop: {thrown}")),
            ),
            Event::Exited(code) => (
                json!({"how": "exited", "exit_code": code}),
                Some(format!(
                    "System.exit or Runtime.halt with code {code} before the stop"
                )),
            ),
            Event::Refused(why) => (json!({"how": "refused"}), Some(format!("refused: {why}"))),
            Event::NoJvm(why) => (json!({"how": "no-launch"}), Some(why.clone())),
        };
        if let Some(error) = error {
            self.set("error", json!(error));
        } else {
            self.set("status", json!("ok"));
        }
        self.set("ended", how);
        let prepared = self.prepared.as_secs_f64() * 1e3;
        record::read(|record| {
            for (name, value) in recorded(record, prepared) {
                self.set(name, value);
            }
        });
        let clean = self.stopped
            && self
                .fields
                .get("failed")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty);
        if clean {
            self.set("verdict", json!("real-startup-stopped"));
        }
    }

    fn at_stop(&mut self, at: &AtStop) {
        self.set(
            "registries",
            at.registries
                .iter()
                .map(|r| {
                    json!({"registry": r.name, "size": r.size,
                    "sha256_ordered": r.ordered, "sha256_sorted": r.sorted})
                })
                .collect(),
        );
        let total: u64 = at.classes.iter().map(|(_, n)| n).sum();
        let by: Map<String, Value> = at
            .classes
            .iter()
            .map(|(name, n)| (name.clone(), json!(n)))
            .collect();
        self.set("classes", json!({"total": total, "by_source": by}));
        self.set(
            "at_stop",
            json!({
                "reached_ms": at.reached_ms,
                "read_ms": at.read_ms,
                "rss_kib": at.memory_kib[0],
                "hwm_kib": at.memory_kib[1],
                "swap_kib": at.memory_kib[2],
                "heap_used_bytes": at.heap.map(|h| h.used),
                "heap_committed_bytes": at.heap.map(|h| h.committed),
                "main_thread": at.stack,
                "threads": at.threads.iter().map(|row| {
                    let mut parts = row.split('\t');
                    json!({"name": parts.next(), "daemon": parts.next() == Some("true"),
                        "state": parts.next()})
                }).collect::<Vec<_>>(),
                "classes_after_the_stop_loaded": at.after_loaded.iter().map(|(name, ran)| {
                    json!({"class": name, "initialized": ran})
                }).collect::<Vec<_>>(),
            }),
        );
    }

    fn data_packs(&mut self, read: &AtStop) {
        if let Some(measured) = &read.data_packs {
            self.set("data_pack_measurement", measured.clone());
        }
    }

    pub fn files_at_end(&mut self, before: &Folder, now: &Folder, name: &str) {
        self.set(name, files::changes(before, now));
        self.set("eula_untouched", json!(files::eula_untouched(before, now)));
    }

    pub fn shutdown(&mut self, how: Value) {
        self.set("shutdown", how);
    }

    /// The report and the process's exit code: 0 only for a launch that reached the stop with
    /// every entrypoint returned.
    pub fn finish(mut self, total: Duration) -> (Value, i32) {
        if let Some(timing) = self.fields.get_mut("timing") {
            timing["total_ms"] = json!(total.as_secs_f64() * 1e3);
        }
        let clean = self.fields["verdict"] == json!("real-startup-stopped");
        (Value::Object(self.fields), i32::from(!clean))
    }
}

/// The fields that come from the loader's own calls.
fn recorded(record: &Record, prepared_ms: f64) -> Vec<(&'static str, Value)> {
    // An entrypoint stage a mod runs itself, inside an entrypoint, is no row of the launch's own.
    let own = || record.entries.iter().filter(|e| e.depth == 0);
    let nested: Vec<Value> = record
        .entries
        .iter()
        .filter(|e| e.depth > 0)
        .map(entry)
        .collect();
    let mut stages: Vec<Value> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for stage in &record.stages {
        stages.push(json!({
            "stage": stage.name, "depth": stage.depth, "started_ms": stage.started_ms,
            "ended_ms": stage.ended_ms, "threw": stage.threw, "rss_kib": stage.rss_kib,
        }));
    }
    for one in &record.entries {
        let what = match &one.outcome {
            Outcome::Returned => continue,
            Outcome::Running => "the launch ended while it ran".to_owned(),
            Outcome::Threw(chain) => chain
                .iter()
                .map(|t| format!("{}: {}", t.class, t.message))
                .collect::<Vec<_>>()
                .join(" caused by "),
        };
        failed.push(format!("{} {}: {what}", one.stage, class(one)));
    }
    // Fabric aborts at the end of the first stage in which one throws, so only what returned
    // before the first failure is a launch real Fabric also has.
    let before_failure = own().take_while(|e| e.outcome == Outcome::Returned).count();
    let mut main = json!({"checked": !record.main.is_empty()});
    let mut calls = Vec::new();
    let mut after = Vec::new();
    let mut handlers = Vec::new();
    for row in &record.main {
        match row.split_once(' ') {
            Some(("call", call)) => calls.push(call),
            Some(("after", class)) => after.push(class),
            Some(("cut-handler", call)) => handlers.push(call),
            Some((name, n)) => main[name] = json!(n.parse::<u64>().ok()),
            None => (),
        }
    }
    main["calls_left"] = json!(calls);
    main["only_after_the_stop"] = json!(after);
    main["mixin_handlers_after_the_stop"] = json!(handlers);
    vec![
        ("booted", json!(!record.stages.is_empty())),
        (
            "entrypoints",
            own().map(|e| json!(class(e))).collect::<Value>(),
        ),
        (
            "entrypoint_stages",
            own().map(|e| json!(e.stage)).collect::<Value>(),
        ),
        ("entrypoint_results", own().map(entry).collect::<Value>()),
        ("nested_entrypoint_results", json!(nested)),
        ("nested_entrypoints", json!(!nested.is_empty())),
        ("returned_before_first_failure", json!(before_failure)),
        ("failed", json!(failed)),
        ("stages", json!(stages)),
        (
            "decaf_changes",
            json!({"changed_classes": record.changed, "game_main": main}),
        ),
        (
            "timing",
            json!({
                "prepare_ms": prepared_ms,
                "jvm_create_ms": record.jvm_create.map(|d| d.as_secs_f64() * 1e3),
            }),
        ),
    ]
}

/// The class an entrypoint names, as the modelled launch and the reference table key it.
fn class(entry: &Entry) -> &str {
    entry.definition.split("::").next().unwrap_or_default()
}

fn entry(entry: &Entry) -> Value {
    let mut row = json!({
        "stage": entry.stage,
        "class": class(entry),
        "definition": entry.definition,
        "mod": entry.provider,
        "returned": entry.outcome == Outcome::Returned,
        "started_ms": entry.started_ms,
        "ms": entry.ms,
        "thread": entry.thread,
    });
    match &entry.outcome {
        Outcome::Returned => (),
        Outcome::Running => row["unfinished"] = json!(true),
        Outcome::Threw(chain) => {
            row["thrown"] = chain
                .iter()
                .map(|t| json!({"class": t.class, "message": t.message, "frames": t.frames}))
                .collect();
        }
    }
    row
}

#[cfg(test)]
mod tests {
    use super::super::record::{Stage, Thrown};
    use super::*;

    fn one(stage: &str, definition: &str, depth: usize, outcome: Outcome) -> Entry {
        Entry {
            stage: stage.into(),
            provider: "mod".into(),
            definition: definition.into(),
            depth,
            thread: "main".into(),
            started_ms: 1.0,
            ms: Some(2.0),
            outcome,
        }
    }

    fn record() -> Record {
        let thrown = Thrown {
            class: "a.E".into(),
            message: "no".into(),
            frames: vec!["f".into()],
        };
        let mut record = Record::default();
        record.stages.push(Stage {
            name: "main".into(),
            depth: 0,
            started_ms: 0.5,
            ended_ms: Some(9.0),
            threw: true,
            rss_kib: Some(1),
        });
        record.entries = vec![
            one("main", "a.A", 0, Outcome::Returned),
            one("custom", "a.Nested", 1, Outcome::Returned),
            one("main", "a.B::init", 0, Outcome::Returned),
            one("main", "a.C", 0, Outcome::Threw(vec![thrown])),
            one("main", "a.D", 0, Outcome::Returned),
            one("server", "a.S", 0, Outcome::Running),
        ];
        record.main = [
            "left 7",
            "cut 9",
            "hooks 1",
            "after x/Eula",
            "cut-handler x/Main.h$1",
            "call a.b",
        ]
        .map(String::from)
        .to_vec();
        record
    }

    #[test]
    fn entrypoints_keep_the_schema_and_name_their_failure() {
        let fields: Map<String, Value> = recorded(&record(), 1.0)
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        let results = fields["entrypoint_results"].as_array().unwrap();
        assert_eq!(results.len(), 5, "the nested one is apart");
        assert_eq!(results[1]["class"], "a.B");
        assert_eq!(results[1]["definition"], "a.B::init");
        assert_eq!(results[2]["returned"], false);
        assert_eq!(results[2]["thrown"][0]["class"], "a.E");
        assert_eq!(results[4]["unfinished"], true);
        assert_eq!(fields["returned_before_first_failure"], 2);
        assert_eq!(
            fields["failed"],
            json!([
                "main a.C: a.E: no",
                "server a.S: the launch ended while it ran"
            ])
        );
        assert_eq!(
            fields["nested_entrypoint_results"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let main = &fields["decaf_changes"]["game_main"];
        assert_eq!((&main["left"], &main["hooks"]), (&json!(7), &json!(1)));
        assert_eq!(main["only_after_the_stop"], json!(["x/Eula"]));
        assert_eq!(main["mixin_handlers_after_the_stop"], json!(["x/Main.h$1"]));
        assert_eq!(main["calls_left"], json!(["a.b"]));
    }

    fn launch() -> Launch {
        Launch {
            java_home: "/jdk".into(),
            class_path: "a.jar".into(),
            options: vec!["-Xmx1g".into()],
            game_jar: super::super::game::Checked {
                path: "/server.jar".into(),
                sha256: "ab".into(),
            },
            folder: "/game".into(),
            classes: Vec::new(),
            keys: None,
            data_packs: None,
        }
    }

    /// Only the stop is a success. Every other end is an error with a non-zero exit code, and no
    /// field of the models can be read as an answer.
    #[test]
    fn only_the_stop_ends_well() {
        let end = |event: Event| {
            let mut report = Report::new(&launch(), Duration::ZERO);
            report.ended(&event);
            report.finish(Duration::ZERO)
        };
        let (_, code) = end(Event::Stopped(Box::default()));
        // No launch is recorded in this process, so nothing says that no entrypoint failed.
        assert_eq!(code, 1);
        for event in [
            Event::Returned,
            Event::Threw("x".into()),
            Event::Exited(0),
            Event::Refused("x".into()),
            Event::NoJvm("x".into()),
        ] {
            let (report, code) = end(event);
            assert_eq!(code, 1, "{report}");
            assert_eq!(report["status"], "error");
            assert_eq!(report["verdict"], "real-startup-failed");
            assert!(report["error"].is_string());
            for name in NOT_APPLICABLE {
                assert_eq!(report[*name], Value::Null, "{name}");
            }
        }
    }
}

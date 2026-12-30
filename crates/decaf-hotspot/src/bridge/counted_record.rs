//! Single private refusal and bridge-counter recording primitives for `decaf-hotspot`.
//!
//! `RefusalList` and `BridgeCounterMap` keep their underlying collections private to this
//! module. Outside this module, code can only read them (via `Deref` / read-only accessors)
//! and must record every refusal, constructor count, or poison count through
//! [`record_refusal_primitive`] or [`record_bridge_count_primitive`], which apply
//! session-file taint on the host whenever session files are declared unless an explicit
//! [`NoSessionTaint`] proof is supplied.

use std::collections::BTreeMap;
use std::ops::Deref;

use horizon_native_java::{NoSessionTaint, StdHost};

/// Append-only list of refusal strings whose inner `Vec<String>` is private to this module.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RefusalList(Vec<String>);

impl RefusalList {
    pub fn as_slice(&self) -> &[String] {
        &self.0
    }
}

impl Deref for RefusalList {
    type Target = [String];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Bridge-local counter table (`constructor_counts`, `poison_counts`) whose inner map and
/// running total are private to this module.
#[derive(Clone, Debug, Default)]
pub(super) struct BridgeCounterMap {
    counts: BTreeMap<String, usize>,
    total: usize,
}

impl BridgeCounterMap {
    pub(super) fn total(&self) -> usize {
        self.total
    }

    pub(super) fn iter(&self) -> std::collections::btree_map::Iter<'_, String, usize> {
        self.counts.iter()
    }
}

/// The single private refusal-recording primitive in `decaf-hotspot`.
///
/// Every refusal (from `Refusal::record`, `SECOND_SERVER`, `State::counted_refusal`, or
/// `loader::neoforge::refuse`) reaches `refusals` / `raised` only through this function.
/// Whenever `!already_counted`, it applies session-file taint on `host` unless a real
/// [`NoSessionTaint`] proof is passed.
pub(super) fn record_refusal_primitive(
    refusals: &mut RefusalList,
    raised: &mut RefusalList,
    host: Option<&mut StdHost>,
    text: String,
    already_counted: bool,
    record_in_raised: bool,
    proof: Option<NoSessionTaint>,
) {
    if !already_counted {
        if let Some(host) = host {
            host.note_refusal_taint(proof);
        }
        refusals.0.push(text.clone());
    }
    if record_in_raised {
        raised.0.push(text);
    }
}

/// The single private bridge-counter primitive in `decaf-hotspot` (for `constructor_counts`
/// and `poison_counts`). Always taints declared session files on `host` when a count is added.
pub(super) fn record_bridge_count_primitive(
    map: &mut BridgeCounterMap,
    host: Option<&mut StdHost>,
    key: String,
    once: bool,
) {
    if once {
        if let std::collections::btree_map::Entry::Vacant(entry) = map.counts.entry(key) {
            entry.insert(1);
            map.total += 1;
            if let Some(host) = host {
                host.note_refusal_taint(None);
            }
        }
    } else {
        *map.counts.entry(key).or_default() += 1;
        map.total += 1;
        if let Some(host) = host {
            host.note_refusal_taint(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{State, record_attributed_count, try_install};
    use crate::facts::Facts;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read_dir src") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    /// Source-level guard: no code in `crates/decaf-hotspot/src` outside `counted_record.rs`
    /// may directly mutate refusal/raised lists, constructor/poison counters, or bypass the
    /// single counter primitive with raw struct literals or `mutates_files`.
    #[test]
    fn no_code_outside_counted_record_touches_raw_refusals_or_counters() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        assert!(!files.is_empty(), "expected rust sources under {src_dir:?}");

        let forbidden = [
            ".refusals.push(",
            ".refusals.extend(",
            ".raised.push(",
            ".raised.extend(",
            "constructor_counts.entry(",
            "constructor_counts_total",
            "poison_counts.entry(",
            "poison_counts_total",
            "RefusalList(",
            "BridgeCounterMap {",
            "unknown_host_calls.count(",
            "NoSessionTaint {",
            "ConfinedSessionTaint {",
            "mutates_files",
        ];

        let mut violations = Vec::new();
        for path in files {
            let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if file_name == "counted_record.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read source");
            for (idx, raw_line) in text.lines().enumerate() {
                let code = raw_line.split("//").next().unwrap_or("");
                for pat in forbidden {
                    if code.contains(pat) {
                        violations.push(format!(
                            "{}:{}: forbidden `{pat}`",
                            path.display(),
                            idx + 1
                        ));
                    }
                }
            }
        }
        assert!(
            violations.is_empty(),
            "raw refusal/counter bypasses found outside counted_record.rs:\n{}",
            violations.join("\n")
        );
    }

    fn session_host() -> StdHost {
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &BTreeMap::from([("foo.json".into(), "old".into())]),
            &BTreeSet::from(["foo.json".into()]),
        )
        .unwrap();
        host.declare_session_folders(&BTreeSet::from(["packs".into()]))
            .unwrap();
        host
    }

    #[test]
    fn refusal_and_bridge_counts_taint_declared_session_files() {
        // 1. State::record_refusal_only (used by loader::neoforge::refuse) taints.
        let mut state = State::try_new(session_host(), Facts::default()).unwrap();
        assert!(
            !state
                .host()
                .io_file_unknown("/horizon/game/config/foo.json")
        );
        state.record_refusal_only("unmodelled neoforge callback".into());
        assert!(
            state
                .host()
                .io_file_unknown("/horizon/game/config/foo.json")
        );
        assert!(state.host().io_file_unknown("/horizon/game/packs"));

        // 2. State::counted_refusal taints.
        let mut state = State::try_new(session_host(), Facts::default()).unwrap();
        let _ = state.counted_refusal("bridge refusal".into());
        assert!(
            state
                .host()
                .io_file_unknown("/horizon/game/config/foo.json")
        );
        assert!(state.host().io_file_unknown("/horizon/game/packs"));

        // 3. Constructor count taints.
        let mut state = State::try_new(session_host(), Facts::default()).unwrap();
        state.record_constructor_count("demo/Sub#<init>()V".into());
        assert!(
            state
                .host()
                .io_file_unknown("/horizon/game/config/foo.json")
        );
        assert!(state.host().io_file_unknown("/horizon/game/packs"));

        // 4. Poison count taints.
        let mut state = State::try_new(session_host(), Facts::default()).unwrap();
        state.record_poison_count("bridge: poisoned");
        assert!(
            state
                .host()
                .io_file_unknown("/horizon/game/config/foo.json")
        );
        assert!(state.host().io_file_unknown("/horizon/game/packs"));
    }

    #[test]
    fn attributed_file_inert_count_still_taints_declared_session_files() {
        let _install_lock = crate::bridge::installing();
        let state = State::try_new(session_host(), Facts::default()).unwrap();
        let _guard = try_install(state).unwrap();
        let sid = crate::bridge::active_session_id();
        let before = crate::bridge::with_active_state(|s| {
            Ok(s.host().io_file_unknown("/horizon/game/config/foo.json"))
        })
        .unwrap();
        assert!(!before);
        // Even with file_inert == true (which spares the global epoch when no session files are
        // declared), declared session files MUST be tainted at the counter.
        record_attributed_count(
            sid,
            vec!["demo".into()],
            "java/util/concurrent/ExecutorService".into(),
            "invokeAll".into(),
            "(Ljava/util/Collection;)Ljava/util/List;".into(),
            true,
        );
        let (cfg_unknown, folder_unknown, global_unknown) = crate::bridge::with_active_state(|s| {
            Ok((
                s.host().io_file_unknown("/horizon/game/config/foo.json"),
                s.host().io_file_unknown("/horizon/game/packs"),
                s.model_context().file_epoch().0,
            ))
        })
        .unwrap();
        assert!(
            cfg_unknown,
            "file_inert attributed count must taint foo.json"
        );
        assert!(
            folder_unknown,
            "file_inert attributed count must taint packs"
        );
        assert!(
            !global_unknown,
            "global epoch without session files remains unchanged by file_inert"
        );
    }
}

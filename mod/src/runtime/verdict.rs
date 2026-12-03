//! The label one in-game run gets, from its entrypoint stages and host calls.
//!
//! A loader runs more than one entrypoint stage (`main` then `server` on a
//! server). The game's report keeps the jar running as long as one stage ran,
//! because the listeners that stage registered stay live, but a jar with a
//! failed stage must never read as clean: a real loader would have thrown, so
//! the failure is this interpreter's, not evidence about the jar. `ran-partial`
//! is that state and outranks the host-call distinction.

/// The verdict for one jar.
///
/// * no stage ran: `refused`;
/// * at least one stage failed and at least one ran: `ran-partial`, whatever
///   its host-call count;
/// * every stage ran: `ran-hollow` when a host call was answered neutrally,
///   else `ran-clean`.
pub fn verdict(stages_ran: usize, failed_stages: usize, unknown_host_calls: usize) -> &'static str {
    if stages_ran == 0 {
        "refused"
    } else if failed_stages > 0 {
        "ran-partial"
    } else if unknown_host_calls > 0 {
        "ran-hollow"
    } else {
        "ran-clean"
    }
}

/// The census and the embedded VM compare the same observable host state, including
/// registrations and subscriptions made before a failing entrypoint stopped.
pub fn registration_facts(host: &crate::runtime::StdHost) -> Vec<serde_json::Value> {
    use crate::runtime::RegistryDeclaration::*;
    host.registrations()
        .iter()
        .map(|e| {
            let kind = e.declaration.as_ref().map(|d| match d {
                Block { .. } => "block".into(),
                Item { .. } => "item".into(),
                MobEffect { .. } => "mob_effect".into(),
                Recipe { .. } => "recipe".into(),
                Ingredient { .. } => "ingredient".into(),
                Custom { kind, .. } => format!("custom:{kind}"),
            });
            serde_json::json!({
                "registry": e.registry, "id": e.id, "type": kind, "typed": kind.is_some(),
            })
        })
        .collect()
}

/// A warm load resolves entrypoint types without running their initializers.
pub fn entry_class_loaded(jar: &crate::runtime::NativeJar, binary_name: &str) -> bool {
    jar.classes.contains_key(&binary_name.replace('.', "/"))
}

/// All counted keys, including the diagnostic rows suppressed in the legacy CLI list.
pub fn counted_calls(host: &crate::runtime::StdHost) -> &std::collections::BTreeMap<String, usize> {
    &host.unknown_host_calls
}

/// Game-dispatchable subscriptions by event, and unsupported subscriptions by source.
pub fn event_facts(
    host: &crate::runtime::StdHost,
    jar: &crate::runtime::NativeJar,
    server: bool,
) -> serde_json::Value {
    let found = host.game_listeners(jar, server);
    let mut events = std::collections::BTreeMap::<&str, usize>::new();
    for listener in &found.listeners {
        *events.entry(listener.event.name()).or_default() += 1;
    }
    serde_json::json!({ "events": events, "unsupported": found.unsupported })
}

#[cfg(test)]
mod tests {
    use super::verdict;

    #[test]
    fn one_failed_stage_among_running_ones_is_partial() {
        assert_eq!(verdict(1, 1, 0), "ran-partial");
        assert_eq!(verdict(2, 1, 0), "ran-partial");
    }

    #[test]
    fn every_stage_failing_is_refused() {
        assert_eq!(verdict(0, 0, 0), "refused");
        assert_eq!(verdict(0, 2, 7), "refused");
    }

    #[test]
    fn all_stages_running_cleanly_is_ran_clean() {
        assert_eq!(verdict(1, 0, 0), "ran-clean");
        assert_eq!(verdict(2, 0, 0), "ran-clean");
    }

    #[test]
    fn unmodelled_calls_make_a_full_run_hollow() {
        assert_eq!(verdict(1, 0, 3), "ran-hollow");
    }

    #[test]
    fn a_failed_stage_outranks_unknown_host_calls() {
        assert_eq!(verdict(1, 1, 9), "ran-partial");
    }
}

//! `GsonHelper`'s reads run by `decaf.rt.GsonReads`: which members, by which number, and on
//! which surface. `tests/gamemodel_carriers.rs` (`gson_helper_reads_the_mods_own_tree`) runs them
//! on HotSpot behind the pinned shims.

use super::{Facts, Fast, GSON_HELPER, GSON_READ_OPS, State, fast_routes};
use crate::facts::Shim;
use horizon_native_java::StdHost;

/// The op numbers are the ones `decaf.rt.GsonReads` switches on.
#[test]
fn numbers_match_the_runtime() {
    let source = include_str!("../../java/decaf/rt/GsonReads.java");
    let constants = [
        ("GET_STRING", "getAsString"),
        ("GET_OBJECT", "getAsJsonObject"),
        ("GET_ARRAY", "getAsJsonArray"),
        ("TO_OBJECT", "convertToJsonObject"),
    ];
    assert_eq!(GSON_READ_OPS.len(), constants.len());
    for ((constant, name), (row, _, op)) in constants.iter().zip(GSON_READ_OPS) {
        assert_eq!(name, row);
        let line = format!("static final int {constant} = {op};");
        assert!(source.contains(&line), "{line}");
    }
}

/// Only the exact static members of the pinned surface are answered in Java: not another
/// overload, nor any of them where the surface is not the one the bodies were read from.
#[test]
fn only_the_pinned_static_members_are_fast() {
    let mut facts = Facts::default();
    facts.insert_class(GSON_HELPER, Shim::default());
    for (name, descriptor, _) in GSON_READ_OPS {
        facts.push_member(false, true, GSON_HELPER, name, descriptor);
    }
    facts.push_member(
        false,
        true,
        GSON_HELPER,
        "getAsString",
        "(Lcom/google/gson/JsonObject;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
    );
    let state = State::try_new(StdHost::with_counted_history(), facts).unwrap();
    let ops = |pinned| -> Vec<(i32, i32)> {
        fast_routes(&state.routes, pinned)
            .into_iter()
            .filter_map(|(id, fast)| match fast {
                Fast::GsonRead(op) => Some((id, op)),
                _ => None,
            })
            .collect()
    };
    assert_eq!(ops(true), [(0, 0), (1, 1), (2, 2), (3, 3)]);
    assert!(ops(false).is_empty());
}

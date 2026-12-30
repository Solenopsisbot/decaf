//! Structural enforcement of the single game-member gate (B-W1, N1):
//!
//! * **Routes (`Routes::get_gated`):** requires [`super::GateToken`], whose field is private to
//!   `bridge/member_gate.rs`. Any production code outside `bridge/member_gate.rs` that tries to
//!   read a [`super::Route`] out of `Routes` fails to compile.
//! * **Natives (`every_native_is_known`):** inspects the actual `NativeMethod` lists returned by
//!   `bridge_native_methods()`, `worker_answer_native_methods()`, and `carrier_native_methods()`
//!   (catching macros, renamed helpers, and raw structs) AND recursively scans every `.rs` file
//!   under `crates/decaf-hotspot/src/` (including subdirectories) for any other
//!   `register_native_methods` call or raw `JNINativeMethod` / `NativeMethod` construction.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Recursively collect every non-test `.rs` file under `dir`, keyed by relative path.
fn collect_rs(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path: PathBuf = entry.unwrap().path();
        if path.is_dir() {
            collect_rs(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if rel.ends_with("tests.rs") || rel.ends_with("/bench.rs") || rel == "bench.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            out.insert(rel, without_tests(&text));
        }
    }
}

/// Whether a `#[cfg(...)]` attribute gates a test-only module (true for `#[cfg(test)]` and
/// `#[cfg(all(..., test))]`, false for `#[cfg(not(test))]`).
fn is_cfg_test_attr(line: &str) -> bool {
    let s = line.trim();
    let Some(rest) = s.strip_prefix("#[cfg(") else {
        return false;
    };
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    let mut not_depth = 0usize;
    let mut paren_stack: Vec<bool> = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &rest[start..i];
            if ident == "not" {
                // Next `(` opens a negation scope.
                let mut j = i;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'(' {
                    not_depth += 1;
                    paren_stack.push(true);
                    i = j + 1;
                }
            } else if ident == "test" && not_depth == 0 {
                return true;
            }
        } else if b == b'(' {
            paren_stack.push(false);
            i += 1;
        } else if b == b')' {
            if paren_stack.pop() == Some(true) {
                not_depth = not_depth.saturating_sub(1);
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    false
}

/// `text` without its test modules, each of which ends at the next `}` that starts a line.
fn without_tests(text: &str) -> String {
    let (mut out, mut attribute, mut inside) = (String::new(), false, false);
    for line in text.lines() {
        if inside {
            inside = line != "}";
            continue;
        }
        if is_cfg_test_attr(line) {
            attribute = true;
        } else if !line.starts_with("#[") {
            inside = attribute && line.contains("mod ") && line.ends_with('{');
            attribute = false;
        }
        if !inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Extract the body of top-level or `impl`-level function `fn_name` in `text` (from its `fn <name>`
/// signature to the matching closing brace at the same indentation).
fn extract_fn_body<'a>(text: &'a str, fn_name: &str) -> Option<&'a str> {
    let needle = format!("fn {fn_name}(");
    let needle_gen = format!("fn {fn_name}<");
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.contains(&needle) || trimmed.contains(&needle_gen) {
            let indent = line.len() - trimmed.len();
            let rest = &text[offset..];
            let mut end = offset;
            let mut saw_open = false;
            for body_line in rest.split_inclusive('\n') {
                end += body_line.len();
                if body_line.contains('{') {
                    saw_open = true;
                }
                if saw_open
                    && body_line.len() > indent
                    && body_line.as_bytes()[..indent].iter().all(|&b| b == b' ')
                    && body_line[indent..].starts_with('}')
                {
                    return Some(&text[offset..end]);
                }
            }
            return Some(rest);
        }
        offset += line.len();
    }
    None
}

/// Structural check: `Routes::get_gated` requires `GateToken(())` (private to `member_gate.rs`),
/// and no production file outside `member_gate.rs` and `routes.rs` can read a `Route` out of
/// `Routes` — verified recursively across all files and subdirectories under `src/`.
#[test]
fn every_route_read_is_known() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = BTreeMap::new();
    collect_rs(&src, &src, &mut files);
    assert!(
        files.keys().any(|k| k.contains("bridge/block_states/")),
        "recursive scan must visit bridge subdirectories"
    );
    for (rel, text) in &files {
        if matches!(rel.as_str(), "bridge/member_gate.rs" | "bridge/routes.rs") {
            continue;
        }
        for (line_no, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            assert!(
                !code.contains("get_gated(") && !code.contains("GateToken("),
                "ungated route table reader in {rel}:{}: {line}",
                line_no + 1
            );
        }
    }
}

/// The natives that answer a game member without a route id, where they live, and the exact
/// intra-file call chain from the JNI entry function to the function whose body asks the gate.
const ANSWERS: &[(&str, &str, &[&str])] = &[
    ("blockDrops", "bridge/default_drops.rs", &["block_drops"]),
    ("craftingRemainder", "bridge/item_templates.rs", &["get"]),
    ("dispenserBrushBehavior", "bridge/dispenser.rs", &["brush_behavior", "dispenser_brush"]),
    ("exactVersionQuery", "bridge/mod.rs", &["exact_version_query"]),
    ("ingredientKeys", "bridge/root_stream.rs", &["ingredient_keys"]),
    ("ingredientOfKeys", "bridge/root_stream.rs", &["ingredient_of_keys"]),
    ("noteEnumRead", "bridge/mod.rs", &["note_enum_read"]),
    ("packComponent", "bridge/mod.rs", &["pack_component"]),
    ("pinnedVersion", "bridge/worker_answers.rs", &["pinned_version"]),
    ("readValidBeaconEffects", "bridge/beacon_effects.rs", &["read_valid", "valid_set"]),
    ("readVillagerGifts", "bridge/villager_gifts.rs", &["read", "gifts"]),
    ("recordPoiStates", "bridge/poi_types.rs", &["record_states", "register", "record_poi_states"]),
    ("registryKeyPresent", "bridge/registry_keys.rs", &["key_present", "registry_key_present"]),
    ("setComponentCodec", "bridge/mod.rs", &["set_component_codec"]),
    ("validBlocks", "bridge/valid_blocks.rs", &["read", "read_set", "beehive_read"]),
    ("vanillaItem", "bridge/root_stream.rs", &["vanilla_item"]),
    ("vanillaItemKey", "bridge/root_stream.rs", &["vanilla_item_key"]),
];

/// Those that go through a route, and meet the gate via `member_gate.rs`.
const ROUTED: &[&str] = &[
    "call",
    "getField",
    "getStatic",
    "invoke0",
    "invoke1",
    "invoke2",
    "invoke3",
    "object0",
    "object1",
    "object2",
    "object3",
];

/// Those that answer no game member of 26.3 directly (or ask `exact_version_query`), and why.
const OTHERS: &[(&str, &[&str])] = &[
    (
        "links, names or releases, and calls nothing",
        &[
            "alias",
            "allocateExactDfuShim",
            "bindHandle",
            "bindReceiver",
            "declaredRoute",
            "linkVirtual",
            "release",
        ],
    ),
    (
        "counts, refuses, or gives a value up",
        &[
            "checkAdmitted",
            "checkApiOperand",
            "countAndRefuse",
            "exposeDispenserBrush",
            "exposeEntrypointStorage",
            "exposePoiMap",
            "exposeRegistryKeys",
            "gameFileReselected",
            "refuse",
            "refuseConstructor",
            "vec3Written",
        ],
    ),
    (
        "keeps what a mod stored in a field. Whatever reads the field asks",
        &[
            "keepBeaconEffects",
            "keepVillagerGifts",
            "putBlockItemRow",
            "putValidBlocks",
            "recordCraftingRemainder",
            "recordPoiPut",
            "storeSchemaFlag",
        ],
    ),
    (
        "a method that a mod's Mixin adds, by a proof about that Mixin",
        &[
            "categoryCapacity",
            "categoryExtended",
            "poiExtended",
            "recordCategoryWrite",
            "recordPoiTag",
        ],
    ),
    (
        "a question about a launch, a class or a value, for an answer that is made elsewhere",
        &[
            "carrierCheckCast",
            "carrierGetClass",
            "carrierInstanceOf",
            "consumableBuilt",
            "factsEpoch",
            "initializeKeyOwner",
            "isShim",
            "isShimClass",
            "keyCategoriesExact",
            "keyMixinsReviewed",
            "poiMapReceiver",
            "poiMapSession",
            "registryViewCurrent",
            "registryWalkUnordered",
            "registryWrites",
            "serverOptionSession",
            "shimDeclaresMethod",
        ],
    ),
    (
        "Fabric's loader",
        &[
            "modContainer",
            "modLoaded",
            "queryFabricLaunchArguments",
            "readyLoader",
        ],
    ),
    ("a benchmark's empty call", &["hot", "nop"]),
];

/// Structural check: inspects the ACTUAL `NativeMethod` lists registered by `bridge/mod.rs`, AND
/// recursively scans all production `.rs` files under `crates/decaf-hotspot/src/` to ensure no
/// other file registers native methods or builds raw `JNINativeMethod` / `NativeMethod` tables.
#[test]
fn every_native_is_known() {
    let mut found = BTreeSet::new();
    for method in super::super::bridge_native_methods()
        .into_iter()
        .chain(super::super::worker_answer_native_methods())
        .chain(super::super::carrier_native_methods())
    {
        assert!(
            found.insert(String::from_utf8_lossy(method.name.to_bytes()).into_owned()),
            "duplicate native registered"
        );
    }
    assert!(found.len() > 80, "{found:?}");

    let others = OTHERS.iter().flat_map(|(_, names)| names.iter().copied());
    let answers = ANSWERS.iter().map(|answer| answer.0);
    let known: Vec<&str> = answers
        .chain(ROUTED.iter().copied())
        .chain(others)
        .collect();
    let unique: BTreeSet<&str> = known.iter().copied().collect();
    assert_eq!(unique.len(), known.len(), "a native is in two lists");
    let found_refs: BTreeSet<&str> = found.iter().map(String::as_str).collect();
    let new: Vec<_> = found_refs.difference(&unique).collect();
    assert!(new.is_empty(), "how do these meet the member gate? {new:?}");
    let gone: Vec<_> = unique.difference(&found_refs).collect();
    assert!(gone.is_empty(), "no such native any more: {gone:?}");

    // Recursive scan across ALL production files under src/ (including subdirectories) for any
    // other native registration or raw JNINativeMethod / NativeMethod construction.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = BTreeMap::new();
    collect_rs(&src, &src, &mut files);
    let allowed_register = BTreeSet::from(["bridge/mod.rs", "mixin/mod.rs", "sandbox.rs"]);
    let allowed_native_type = BTreeSet::from([
        "bridge/mod.rs",
        "bridge/lanes.rs",
        "mixin/mod.rs",
        "sandbox.rs",
    ]);
    for (rel, text) in &files {
        for (line_no, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            if code.contains("register_native_methods") && !allowed_register.contains(rel.as_str())
            {
                panic!(
                    "unexpected register_native_methods outside audited bridge/mixin/sandbox in {rel}:{}: {line}",
                    line_no + 1
                );
            }
            if (code.contains("JNINativeMethod") || code.contains("NativeMethod {"))
                && !allowed_native_type.contains(rel.as_str())
            {
                panic!(
                    "unexpected raw NativeMethod/JNINativeMethod in {rel}:{}: {line}",
                    line_no + 1
                );
            }
        }
    }
    for (native, rel, chain) in ANSWERS {
        let text = files[*rel].as_str();
        assert!(!chain.is_empty(), "{native} chain empty");
        for pair in chain.windows(2) {
            let caller = pair[0];
            let callee = pair[1];
            let caller_body = extract_fn_body(text, caller)
                .unwrap_or_else(|| panic!("N-W1: could not locate fn {caller} for {native} in {rel}"));
            assert!(
                caller_body.contains(&format!("{callee}(")),
                "N-W1: native {native} (fn {caller} in {rel}) does not call {callee}:\n{caller_body}"
            );
        }
        let gate_fn = *chain.last().unwrap();
        let gate_body = extract_fn_body(text, gate_fn)
            .unwrap_or_else(|| panic!("N-W1: could not locate fn {gate_fn} for {native} in {rel}"));
        let asks = [
            "answers_for(",
            "admits_members(",
            ".admits(",
            "admit_route(",
        ];
        assert!(
            asks.iter().any(|ask| gate_body.contains(ask)),
            "N-W1: native {native} (fn {gate_fn} in {rel}) does not call the gate in its own body:\n{gate_body}"
        );
    }
}

#[test]
fn nw1_without_tests_keeps_cfg_not_test_and_strips_cfg_test() {
    let sample = "\
#[cfg(not(test))]
mod release_only {
    fn sneaky() { register_native_methods(); }
}
#[cfg(test)]
mod unit_tests {
    fn ok() { register_native_methods(); }
}
#[cfg(all(unix, not(test)))]
mod unix_release {
    fn sneaky2() { GateToken(()); }
}
#[cfg(all(unix, test))]
mod unix_tests {
    fn ok2() { GateToken(()); }
}
";
    let filtered = without_tests(sample);
    assert!(filtered.contains("sneaky()"), "N-W1: #[cfg(not(test))] module was stripped");
    assert!(filtered.contains("sneaky2()"), "N-W1: #[cfg(all(unix, not(test)))] module was stripped");
    assert!(!filtered.contains("ok()"), "#[cfg(test)] module was not stripped");
    assert!(!filtered.contains("ok2()"), "#[cfg(all(unix, test))] module was not stripped");
}

#[test]
fn bw5_unadmitted_constructor_returns_placeholder() {
    use super::super::*;
    let route = RouteSpec {
        kind: RouteKind::Virtual,
        member: MethodRef {
            owner: "net/minecraft/sounds/SoundEvent".into(),
            name: "<init>".into(),
            descriptor: "(Lnet/minecraft/resources/Identifier;Ljava/util/Optional;)V".into(),
        },
    };
    let mut state = State::try_new(
        horizon_native_java::StdHost::new(),
        crate::facts::Facts::default(),
    )
    .unwrap()
    .with_routes([route])
    .unwrap();
    let route = Arc::clone(state.route(0).unwrap());
    let answer = state.backend.count_unadmitted(&route, None, &[]).unwrap();
    assert!(
        placeholder_call(&answer).is_some(),
        "B-W5: count_unadmitted returned {answer:?} instead of a Placeholder for constructor"
    );
    // B2: post-freeze intrusive-holder decision comes from the generated 26.3 table via
    // StdHost::proves_post_freeze_intrusive_throw (no hand list in Rust).
    assert!(
        !state
            .backend
            .host()
            .proves_post_freeze_intrusive_throw(&route.member)
    );
}

#[test]
fn b1_backend_admits_counts_when_session_is_none() {
    use super::super::*;
    let route = RouteSpec {
        kind: RouteKind::Static,
        member: MethodRef {
            owner: "net/minecraft/resources/Identifier".into(),
            name: "tryParse".into(),
            descriptor: "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;".into(),
        },
    };
    let mut state = State::try_new(
        horizon_native_java::StdHost::new(),
        crate::facts::Facts::default(),
    )
    .unwrap()
    .with_routes([route])
    .unwrap();
    // Simulate no open HostSession (`session == None`): Backend::admits and admits_members
    // must fail closed instead of answering `true`.
    state.backend.session = None;
    let route = Arc::clone(state.route(0).unwrap());
    assert!(
        !state.backend.admits(&route, None),
        "B1: Backend::admits returned true when session is None"
    );
    assert!(
        !state.backend.admits_members(&[(
            "net/minecraft/resources/Identifier",
            "tryParse",
            "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"
        )]),
        "B1: Backend::admits_members returned true when session is None"
    );
}

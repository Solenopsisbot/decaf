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

/// `text` without its test modules, each of which ends at the next `}` that starts a line.
fn without_tests(text: &str) -> String {
    let (mut out, mut attribute, mut inside) = (String::new(), false, false);
    for line in text.lines() {
        if inside {
            inside = line != "}";
            continue;
        }
        if line.starts_with("#[cfg(") && line.contains("test") {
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

/// The natives that answer a game member without a route id, and where they ask the gate.
const ANSWERS: &[(&str, &str)] = &[
    ("blockDrops", "bridge/default_drops.rs"),
    ("craftingRemainder", "bridge/item_templates.rs"),
    ("dispenserBrushBehavior", "bridge/dispenser.rs"),
    ("ingredientKeys", "bridge/root_stream.rs"),
    ("ingredientOfKeys", "bridge/root_stream.rs"),
    ("noteEnumRead", "bridge/mod.rs"),
    ("packComponent", "bridge/mod.rs"),
    ("readValidBeaconEffects", "bridge/beacon_effects.rs"),
    ("readVillagerGifts", "bridge/villager_gifts.rs"),
    ("recordPoiStates", "bridge/poi_types.rs"),
    ("registryKeyPresent", "bridge/registry_keys.rs"),
    ("setComponentCodec", "bridge/mod.rs"),
    ("validBlocks", "bridge/valid_blocks.rs"),
    ("vanillaItem", "bridge/root_stream.rs"),
    ("vanillaItemKey", "bridge/root_stream.rs"),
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
        "Fabric's loader (and `pinnedVersion` asks `exact_version_query`)",
        &[
            "modContainer",
            "modLoaded",
            "pinnedVersion",
            "queryFabricLaunchArguments",
            "readyLoader",
        ],
    ),
    (
        "`StdHost::exact_version_query` checks `FieldScan`, jar digest, and `game_method_exact`",
        &["exactVersionQuery"],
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
    for (native, rel) in ANSWERS {
        let text = files[*rel].as_str();
        let asks = ["answers_for(", ".admits(", "admit_route("];
        assert!(
            asks.iter().any(|ask| text.contains(ask)),
            "{native} in {rel}"
        );
    }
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
    // Also verify post-freeze intrusive-holder constructors are recognized.
    assert!(super::is_intrusive_holder_constructor(&MethodRef {
        owner: "net/minecraft/world/level/block/entity/BlockEntityType".into(),
        name: "<init>".into(),
        descriptor: "(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;)V".into(),
    }));
    assert!(!super::is_intrusive_holder_constructor(&route.member));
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

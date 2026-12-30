//! What holds the bridge to its one gate: a reader of the route table, or a native, that these
//! lists do not name fails the build's tests until somebody says how it meets the gate.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The sources of the bridge without their tests, by file name.
fn sources() -> BTreeMap<String, String> {
    let bridge = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/bridge");
    std::fs::read_dir(bridge)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "rs"))
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&path).unwrap())
        })
        .filter(|(name, _)| !name.ends_with("tests.rs") && name != "bench.rs")
        .map(|(name, text)| (name, without_tests(&text)))
        .collect()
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

/// The function a line of a source starts, if it does.
fn starts(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let (before, after) = line.split_once("fn ")?;
    let words = [
        "pub",
        "pub(super)",
        "pub(crate)",
        "const",
        "unsafe",
        "extern",
        "\"system\"",
        "\"C\"",
    ];
    if !before.split_whitespace().all(|word| words.contains(&word)) {
        return None;
    }
    let end = after.find(|c: char| !c.is_alphanumeric() && c != '_')?;
    Some(&after[..end])
}

/// Every function that takes a route out of the table by its id, and how a call that comes by it
/// meets the gate.
const ROUTE_READERS: &[(&str, &str, &str)] = &[
    ("attachment_targets.rs", "fast_rows", LISTS),
    ("chat_events.rs", "fast_rows", LISTS),
    ("chat_events.rs", "admits_chat_call", FAST),
    ("command_source.rs", "admit_success", ASKS),
    (
        "command_source.rs",
        "finish_success",
        "admit_success asked, in the same call",
    ),
    ("component_fields.rs", "captured_component_codec", ASKS),
    ("lanes.rs", "invoke", ENTERS),
    ("member_gate.rs", "admits_fast_route", ASKS),
    ("mod.rs", "fast_routes", LISTS),
    ("mod.rs", "record", "names a call for a log"),
    ("mod.rs", "model_call", "the session's dispatch asks"),
    (
        "mod.rs",
        "enum_constant",
        "which constant a Java enum object is: no member's answer",
    ),
    ("mod.rs", "boxed_answer", "notes a call that was refused"),
    ("mod.rs", "member_text", "names a call for a log"),
    ("mod.rs", "map_or_default", FAST),
    ("mod.rs", "alias", "links a route, and calls none"),
    ("mod.rs", "refuse_constructor", "refuses"),
    ("mod.rs", "set_component_codec", ASKS),
    ("registration_effects.rs", "enter_boxed_route", ENTERS),
    ("registration_effects.rs", "enter_scalar_lane", ENTERS),
    ("registration_effects.rs", "enter_object_lane", ENTERS),
    (
        "registration_effects.rs",
        "note_fast_route_entry",
        "notes; the call native asks next",
    ),
    ("reload_listeners.rs", "fast_rows", LISTS),
    (
        "reload_listeners.rs",
        "loader_call",
        "Fabric's loader, and `dispatch` asks",
    ),
    ("schema_flag.rs", "schema_flag_store", "a store, not a read"),
    ("weapon_files.rs", "fast_rows", LISTS),
];
const ENTERS: &str = "hands out an `Entry`, or whether the member is admitted";
const FAST: &str = "a fast row, so the `call` native asked `admits_fast_route`";
const ASKS: &str = "asks `Backend::admits` or `answers_for` itself";
const LISTS: &str = "lists the fast rows, and answers none";

#[test]
fn every_route_read_is_known() {
    let mut found = BTreeSet::new();
    let sources = sources();
    for (file, text) in &sources {
        let mut function = "";
        for line in text.lines() {
            function = starts(line).unwrap_or(function);
            let code = line.split("//").next().unwrap_or_default();
            if code.contains("routes.get(") || code.contains(".route(") {
                found.insert((file.as_str(), function));
            }
        }
    }
    let known: BTreeSet<(&str, &str)> = ROUTE_READERS.iter().map(|r| (r.0, r.1)).collect();
    let new: Vec<_> = found.difference(&known).collect();
    assert!(new.is_empty(), "how do these meet the member gate? {new:?}");
    let gone: Vec<_> = known.difference(&found).collect();
    assert!(gone.is_empty(), "no such reader any more: {gone:?}");
    for (file, function, how) in ROUTE_READERS {
        let body = body(&sources[*file], function);
        let asks = [".admits(", ".answers_for(", ".entry("];
        if [ASKS, ENTERS].contains(how) && !asks.iter().any(|ask| body.contains(ask)) {
            // The scalar lanes' `invoke` enters by the one function that asks.
            assert!(body.contains("enter_scalar_lane("), "{file} {function}");
        }
    }
}

/// The text of the function `name`, up to the next function's.
fn body<'t>(text: &'t str, name: &str) -> &'t str {
    let at = text.lines().scan(0, |at, line| {
        let start = *at;
        *at += line.len() + 1;
        Some((start, line))
    });
    let functions: Vec<(usize, &str)> = at
        .filter_map(|(at, line)| Some((at, starts(line)?)))
        .collect();
    let index = functions.iter().position(|f| f.1 == name).unwrap();
    let end = functions.get(index + 1).map_or(text.len(), |f| f.0);
    &text[functions[index].0..end]
}

/// The natives by what they do with the gate. One that answers a game member without a route's id
/// is in `ANSWERS`, with the function that asks for it.
const ANSWERS: &[(&str, &str, &str)] = &[
    ("blockDrops", "default_drops.rs", "block_drops"),
    ("craftingRemainder", "item_templates.rs", "get"),
    ("dispenserBrushBehavior", "dispenser.rs", ""),
    ("ingredientKeys", "root_stream.rs", "ingredient_keys"),
    ("ingredientOfKeys", "root_stream.rs", "ingredient_of_keys"),
    ("noteEnumRead", "mod.rs", "note_enum_read"),
    ("packComponent", "mod.rs", "pack_component"),
    ("readValidBeaconEffects", "beacon_effects.rs", "valid_set"),
    ("readVillagerGifts", "villager_gifts.rs", "gifts"),
    ("recordPoiStates", "poi_types.rs", "record_poi_states"),
    ("registryKeyPresent", "registry_keys.rs", ""),
    ("setComponentCodec", "mod.rs", "set_component_codec"),
    ("validBlocks", "valid_blocks.rs", "beehive_read"),
    ("vanillaItem", "root_stream.rs", "vanilla_item"),
    ("vanillaItemKey", "root_stream.rs", "vanilla_item_key"),
];

/// Those that go through a route, and meet the gate as [`ROUTE_READERS`] says.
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

/// Those that answer no game member of 26.3, and why.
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
            "pinnedVersion",
            "queryFabricLaunchArguments",
            "readyLoader",
        ],
    ),
    (
        "`StdHost::exact_version_query` asks `game_method_exact` and more for all it stands for",
        &["exactVersionQuery"],
    ),
    ("a benchmark's empty call", &["hot", "nop"]),
];

#[test]
fn every_native_is_known() {
    let sources = sources();
    let mut found = BTreeSet::new();
    for text in sources.values() {
        for call in text.split("native(").skip(1) {
            let call = call.trim_start();
            if let Some((name, rest)) = call.strip_prefix('"').and_then(|c| c.split_once('"'))
                && rest.trim_start_matches([',', ' ', '\n']).starts_with("\"(")
            {
                found.insert(name);
            }
        }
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
    let new: Vec<_> = found.difference(&unique).collect();
    assert!(new.is_empty(), "how do these meet the member gate? {new:?}");
    let gone: Vec<_> = unique.difference(&found).collect();
    assert!(gone.is_empty(), "no such native any more: {gone:?}");
    for (native, file, function) in ANSWERS {
        let text = sources[*file].as_str();
        let text = if function.is_empty() {
            text
        } else {
            body(text, function)
        };
        let asks = ["answers_for(", ".admits("];
        assert!(asks.iter().any(|ask| text.contains(ask)), "{native}");
    }
}

//! The release corpus is external. Set RUNES_JAR and DECAF_FABRIC_CP (runtime classes,
//! generated shims and real libraries). The facts must be the ones that generated those shims.
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

#[test]
#[ignore = "requires external Runes jar, runtime libraries and matching generated shims"]
fn runes_registers_bundle_components_altar_stones_and_pouches_in_order() {
    // `--include-ignored` runs this without the external inputs; say why instead of failing.
    let (Some(jar), Some(cp)) = (
        std::env::var_os("RUNES_JAR"),
        std::env::var_os("DECAF_FABRIC_CP"),
    ) else {
        eprintln!("skipped: RUNES_JAR and DECAF_FABRIC_CP are unset");
        return;
    };
    let facts = std::env::var_os("DECAF_FABRIC_FACTS").unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("facts/fabric.txt")
            .into()
    });
    let output = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .args(["run", "--kind", "fabric", "--facts"])
        .arg(facts)
        .arg("--cp")
        .arg(cp)
        .arg(jar)
        .output()
        .unwrap();
    let report: Value = output
        .stdout
        .split(|&b| b == b'\n')
        .rev()
        .find_map(|line| serde_json::from_slice(line).ok())
        .unwrap_or_else(|| {
            panic!(
                "missing HotSpot JSON report: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    assert!(output.status.success(), "{report}");
    assert_eq!(
        report["entrypoints"],
        json!([
            "com.github.theredbrain.fabric.FabricMod",
            "net.runes.fabric.FabricMod",
            "net.runes.fabric.compat.jei.JeiRecipeSync"
        ]),
        "{report}"
    );
    assert_eq!(report["failed"], json!([]), "{report}");
    assert_eq!(report["nested_entrypoints"], true);
    let calls = report["unknown_host_calls"].as_array().unwrap();
    for class in [
        "com/github/theredbrain/bundleapi/BundleAPI",
        "com/github/theredbrain/bundleapi/component/type/CustomBundleContentsComponent",
        "com/github/theredbrain/bundleapi/component/type/CustomBundleContentsComponent$Content",
        "com/github/theredbrain/bundleapi/predicate/item/CustomBundleContentsPredicate",
    ] {
        assert!(
            calls.contains(&json!([format!("{class}#<load>()V"), 1])),
            "{report}"
        );
    }
    let rows: Vec<_> = report["registrations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let expected_type = match row["registry"].as_str() {
                Some("minecraft:data_component_type") => Some("custom:data_component"),
                Some("minecraft:block") => Some("block"),
                Some("minecraft:item") => Some("item"),
                _ => None,
            };
            assert_eq!(row["type"].as_str(), expected_type, "{row}");
            (
                row["registry"].as_str().unwrap(),
                row["id"].as_str().unwrap(),
                row["typed"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "minecraft:data_component_type",
                "bundleapi:custom_bundle_contents",
                true
            ),
            (
                "minecraft:data_component_predicate_type",
                "bundleapi:custom_bundle_contents",
                false
            ),
            ("minecraft:sound_event", "runes:crafting", false),
            ("minecraft:recipe_type", "runes:crafting", false),
            ("minecraft:recipe_serializer", "runes:crafting", false),
            ("minecraft:menu", "runes:crafting", false),
            ("minecraft:block", "runes:crafting_altar", true),
            ("minecraft:item", "runes:crafting_altar", true),
            ("minecraft:item", "runes:arcane_stone", true),
            ("minecraft:item", "runes:fire_stone", true),
            ("minecraft:item", "runes:frost_stone", true),
            ("minecraft:item", "runes:healing_stone", true),
            ("minecraft:item", "runes:lightning_stone", true),
            ("minecraft:item", "runes:soul_stone", true),
            ("minecraft:item", "runes:small_rune_pouch", true),
            ("minecraft:item", "runes:medium_rune_pouch", true),
            ("minecraft:item", "runes:large_rune_pouch", true),
        ],
        "{report}"
    );
}

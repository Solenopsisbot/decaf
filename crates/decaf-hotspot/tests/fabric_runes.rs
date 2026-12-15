//! The release corpus is external. Set RUNES_JAR, DECAF_FABRIC_API_JAR, DECAF_MODMETA_SHIMS
//! (the pinned shim release: `shims.jar` and the `facts.txt` it was generated from) and
//! DECAF_FABRIC_CP (runtime classes and real libraries; its own `shims-fabric.jar` is dropped).
//!
//! realpack-r12: the launch uses the shim release the board, the real-pack bench and
//! `fabric_modmeta` launch with, the full generated surface (`# decaf-shims 1`). It used the
//! build's spike shims from `facts/fabric.txt`, a 3.6k-line hand-kept subset from 2026-12-03
//! whose `ModClassLoader` mode rewrites every field of a shim class to a `$g$` accessor, listed or
//! not: Fabric API's `ServerLifecycleEvents.SERVER_STARTED` and its siblings, absent from that
//! subset, then threw `NoSuchMethodError` in most Fabric API entrypoints, which no real launch
//! configuration of Decaf shows.
//!
//! Runes 1.3.2 depends on `fabric-api`. Since the real resolver (716c02855) Fabric Loader 0.20.1
//! selects every launch and refuses Runes alone, as the real loader does, so the launch holds the
//! jar a real install would: the pinned Fabric API jar the board and the real-pack harnesses use
//! (`realpack.manifest.json`, `tools/fabric_api.py fetch DIR`).
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::path::Path;
use std::process::Command;

#[test]
#[ignore = "requires external Runes jar, runtime libraries and matching generated shims"]
fn runes_registers_its_menu_block_and_items() {
    // `--include-ignored` runs this without the external inputs; say why instead of failing.
    let (Some(jar), Some(cp)) = (
        std::env::var_os("RUNES_JAR"),
        std::env::var("DECAF_FABRIC_CP").ok(),
    ) else {
        eprintln!("skipped: RUNES_JAR and DECAF_FABRIC_CP are unset");
        return;
    };
    let shims = std::path::PathBuf::from(
        std::env::var_os("DECAF_MODMETA_SHIMS")
            .expect("RUNES_JAR is set but DECAF_MODMETA_SHIMS (the pinned shim release) is not"),
    );
    let facts = shims.join("facts.txt");
    // The full generated surface, never the spike subset (see the module docs).
    let head = std::fs::read(&facts).unwrap();
    assert!(
        head.starts_with(b"# decaf-shims 1 "),
        "{} is not the generated shim surface",
        facts.display()
    );
    // The release's shim jar in, the build's own out, everything else as the build put it
    // (`fabric_modmeta`'s rule).
    // The build's own shim jar swapped for the release's in its place (realpack-r20): Decaf's
    // runtime classes stay ahead of every shim, since the release has a stub of the Mixin
    // service's name (`MixinServiceKnot`) and Decaf's own must be the one found.
    let release_jar = shims.join("shims.jar").to_str().unwrap().to_owned();
    let cp = cp
        .split(':')
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            if entry.ends_with("shims-fabric.jar") {
                release_jar.clone()
            } else {
                entry.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(":");
    assert!(
        cp.split(':').any(|entry| entry == release_jar),
        "the build's class path has no shims-fabric.jar to swap: {cp}"
    );
    // With the Runes jar given, a missing Fabric API jar is an error, not a skip: without it the
    // real resolver refuses the launch and the test would only ever see that refusal.
    let api = std::env::var_os("DECAF_FABRIC_API_JAR")
        .expect("RUNES_JAR is set but DECAF_FABRIC_API_JAR is not (tools/fabric_api.py fetch DIR)");
    assert_pinned_fabric_api(Path::new(&api));
    let output = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .args(["run", "--kind", "fabric", "--facts"])
        .arg(facts)
        .arg("--cp")
        .arg(cp)
        .arg(jar)
        .arg(&api)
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
    // The real resolver accepts Runes with its real dependency and orders the entrypoints:
    // bundle-api (nested in Runes), the Fabric API modules that have `main` entrypoints, Runes.
    let mut expected = vec!["com.github.theredbrain.fabric.FabricMod"];
    expected.extend(FABRIC_API_MAIN);
    expected.extend([
        "net.runes.fabric.FabricMod",
        "net.runes.fabric.compat.jei.JeiRecipeSync",
    ]);
    assert_eq!(report["entrypoints"], json!(expected), "{report}");
    assert_eq!(report["nested_entrypoints"], true);
    let calls = report["unknown_host_calls"].as_array().unwrap();
    for class in [
        "com/github/theredbrain/bundleapi/BundleAPI",
        "com/github/theredbrain/bundleapi/component/type/CustomBundleContentsComponent",
        "com/github/theredbrain/bundleapi/component/type/CustomBundleContentsComponent$Content",
    ] {
        assert!(
            calls.contains(&json!([format!("{class}#<load>()V"), 1])),
            "{report}"
        );
    }
    // bundle-api registers its component and predicate types exactly, then stops on a game
    // value Decaf counts. Runes registers its crafting sound, recipe type and recipe serializer,
    // menu, crafting altar and items. In Runes 1.3.2, FabricMod.onInitialize offsets 9..20
    // call registerBlocks, registerItems and BundleApiCompat.register in order. The first two
    // register RuneCraftingBlock.INSTANCE, its ITEM and the RuneItems.entries list. The last
    // registers the three pouches when the nested bundle-api is present.
    //
    // The recipe type and serializer (hotspot-merge-gm21, r21's exact registries with codecs-r3's
    // recipe codecs): `RunesMod.registerRecipeType()` is `RuneCrafting.registerRecipe()`, which
    // is `Registry.register(BuiltInRegistries.RECIPE_TYPE, ID, RuneCraftingRecipe.TYPE)` then
    // `Registry.register(BuiltInRegistries.RECIPE_SERIALIZER, ID, RuneCraftingRecipe.SERIALIZER)`,
    // with no condition (javap, same jar). `RuneCraftingRecipe.<clinit>` builds `SERIALIZER`
    // from the recipe codecs codecs-r3 answers, so both registrations are made, as in the real
    // game. The next call, `registerScreenHandler()`, reads `RuneCraftingScreenHandler
    // .HANDLER_TYPE`, whose `<clinit>` is `new MenuType(supplier, FeatureFlags.VANILLA_SET)`:
    // the pinned Fabric shim now carries that static set through to the menu registration.
    //
    // The sound (gamemodels r21, review F3): `BuiltInRegistries.SOUND_EVENT` crosses as its
    // exact `MappedRegistry` since r21, so the registration that real 26.3 + Fabric makes is
    // made here too. Oracle, `javap -c -p` of runes-fabric-1.3.2+26.3.jar (sha256 8515d3c5…):
    // `FabricMod.onInitialize` calls `RunesMod.registerSounds()` first, which is
    // `Registry.register(BuiltInRegistries.SOUND_EVENT, RuneCrafting.ID, RuneCrafting.SOUND)`
    // with no condition, and `RuneCrafting.<clinit>` makes `ID` `runes:crafting` and `SOUND`
    // `SoundEvent.createVariableRangeEvent(ID)`. Only `registerRecipeType()`, next, reaches the
    // counted `Recipe$CommonInfo#MAP_CODEC`. Fabric does not freeze the built-in registries
    // before `main` entrypoints, so the real game holds `runes:crafting` there too.
    // History (bisected in realpack-r11, docs/hotspot/scale.md): the test last passed on
    // 940334306. d575d19aa (the session bridge, 2026-12-04) refused bundle-api's use of a
    // counted `ContainerComponentManipulators#ALL_MANIPULATORS`, which Runes' 15 registrations
    // survived. Nobody saw it: build.sh exported no DECAF_FABRIC_CP until 85a18a560, so the test
    // skipped, and no gate set RUNES_JAR after that. 716c02855 (the real resolver) then refused
    // the launch outright for want of `fabric-api`. With Fabric API in the launch, Runes'
    // registrations are lost as well, to a counted codec (realpack-r11 pinned the sound-event
    // registry here: that stop came from the spike shims, see the module docs).
    let rows: Vec<_> = report["registrations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["registry"].as_str().unwrap(),
                row["id"].as_str().unwrap(),
                row["typed"].as_bool().unwrap(),
                row["type"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "minecraft:data_component_type",
                "bundleapi:custom_bundle_contents",
                true,
                Some("custom:data_component")
            ),
            (
                "minecraft:data_component_predicate_type",
                "bundleapi:custom_bundle_contents",
                false,
                None
            ),
            ("minecraft:sound_event", "runes:crafting", false, None),
            ("minecraft:recipe_type", "runes:crafting", false, None),
            ("minecraft:recipe_serializer", "runes:crafting", false, None),
            ("minecraft:menu", "runes:crafting", false, None),
            (
                "minecraft:block",
                "runes:crafting_altar",
                true,
                Some("block")
            ),
            ("minecraft:item", "runes:crafting_altar", true, Some("item")),
            ("minecraft:item", "runes:arcane_stone", true, Some("item")),
            ("minecraft:item", "runes:fire_stone", true, Some("item")),
            ("minecraft:item", "runes:frost_stone", true, Some("item")),
            ("minecraft:item", "runes:healing_stone", true, Some("item")),
            (
                "minecraft:item",
                "runes:lightning_stone",
                true,
                Some("item")
            ),
            ("minecraft:item", "runes:soul_stone", true, Some("item")),
            (
                "minecraft:item",
                "runes:small_rune_pouch",
                true,
                Some("item")
            ),
            (
                "minecraft:item",
                "runes:medium_rune_pouch",
                true,
                Some("item")
            ),
            (
                "minecraft:item",
                "runes:large_rune_pouch",
                true,
                Some("item")
            ),
        ],
        "{report}"
    );
    let failed: Vec<&str> = report["failed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    // The menu, flag set and facing field cross without a counted answer.
    assert!(
        !calls.iter().any(|row| {
            let key = row[0].as_str().unwrap();
            key.starts_with("net/minecraft/world/flag/FeatureFlags#VANILLA_SET")
                || key.starts_with("net/minecraft/world/inventory/MenuType#<init>")
                || key.starts_with("net/minecraft/world/level/block/state/properties/BlockStateProperties#HORIZONTAL_FACING")
        }),
        "{report}"
    );
    assert!(
        failed.iter().all(|f| !f.contains("NoSuchMethodError")),
        "{report}"
    );
    assert_eq!(
        failed
            .iter()
            .map(|f| f.split(": ").next().unwrap())
            .collect::<Vec<_>>(),
        ["main com.github.theredbrain.fabric.FabricMod"],
        "{report}"
    );
    // bundle-api clears StreamCodec#apply + ByteBufCodecs.list() (codecs-r4) and the full
    // CollectionPredicate.codec(ItemPredicate.CODEC) chain (codecs-r5), finishes
    // CustomBundleContentsPredicate.<clinit> and BundleAPI.<clinit>, and now stops in
    // BundleAPI.init() at `synchronized (ContainerComponentManipulators.ALL_MANIPULATORS)`.
    let counted = "net/minecraft/world/level/storage/loot/ContainerComponentManipulators#ALL_MANIPULATORSLjava/util/Map;";
    assert_eq!(
        failed[0],
        format!(
            "main com.github.theredbrain.fabric.FabricMod: monitorenter: unknown value from counted host call {counted} was used"
        ),
        "{report}"
    );
    assert_eq!(report["bridge_refusals"], json!([]), "{report}");
    assert_eq!(report["bridge_poisoned"], Value::Null, "{report}");
    assert_eq!(report["outside_context_refusals"], 0, "{report}");
    assert_eq!(report["reentrant_bridge_refusals"], 0, "{report}");
    // No Registry.register invocation is counted. Export of the altar item's
    // description id remains incomplete and is counted separately.
    assert!(calls.contains(&json!([
        "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry the item's description id",
        1
    ])), "{report}");
    assert!(
        !calls.iter().any(|c| c[0]
            .as_str()
            .unwrap()
            .starts_with("net/minecraft/core/Registry#register(")),
        "{report}"
    );
    // Runes' JEI sync now finds its serializer registered (it threw `serializer can't be null!`
    // while `registerRecipe` stopped first) and hands it to Fabric API's
    // `RecipeSynchronization`, a counted call, so it runs to the end.
    assert!(
        calls.contains(&json!([
            "net/fabricmc/fabric/api/recipe/v1/sync/RecipeSynchronization#synchronizeRecipeSerializer(Lnet/minecraft/world/item/crafting/RecipeSerializer;)V",
            1
        ])),
        "{report}"
    );
}

/// Fabric API 0.168.0+26.3's `main` entrypoints, in the order the resolver gives them.
const FABRIC_API_MAIN: [&str; 19] = [
    "net.fabricmc.fabric.impl.lookup.ApiLookupImpl",
    "net.fabricmc.fabric.impl.biome.modification.data.BiomeModifiersImpl",
    "net.fabricmc.fabric.impl.tag.convention.v2.TranslationConventionLogWarnings",
    "net.fabricmc.fabric.impl.attachment.AttachmentEntrypoint",
    "net.fabricmc.fabric.impl.attachment.sync.AttachmentSync",
    "net.fabricmc.fabric.impl.dimension.DimensionModificationImpl",
    "net.fabricmc.fabric.impl.event.interaction.InteractionEventsRouter",
    "net.fabricmc.fabric.impl.event.lifecycle.LifecycleEventsImpl",
    "net.fabricmc.fabric.impl.menu.Networking",
    "net.fabricmc.fabric.impl.modprotocol.ModProtocolInit",
    "net.fabricmc.fabric.impl.networking.CommonPacketsImpl",
    "net.fabricmc.fabric.impl.networking.NetworkingImpl",
    "net.fabricmc.fabric.impl.particle.ExtendedBlockParticleOptionSync",
    "net.fabricmc.fabric.impl.recipe.ingredient.CustomIngredientInit",
    "net.fabricmc.fabric.impl.recipe.ingredient.CustomIngredientSync",
    "net.fabricmc.fabric.impl.recipe.sync.RecipeSyncImpl",
    "net.fabricmc.fabric.impl.registry.sync.FabricRegistryInit",
    "net.fabricmc.fabric.impl.resource.conditions.ResourceConditionsImpl",
    "net.fabricmc.fabric.impl.tag.TagInit",
];

/// The jar must be the pinned Fabric API, `realpack.manifest.json`'s `fabric-api` entry, the one
/// the board and the real-pack measurements launch with: another version would select differently.
fn assert_pinned_fabric_api(jar: &Path) {
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/realpack.manifest.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let pin = manifest["mods"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["slug"] == "fabric-api")
        .unwrap();
    let bytes = std::fs::read(jar).unwrap_or_else(|e| panic!("{}: {e}", jar.display()));
    let digest: String = Sha512::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        digest,
        pin["sha512"].as_str().unwrap(),
        "{} is not the pinned {}",
        jar.display(),
        pin["filename"]
    );
}

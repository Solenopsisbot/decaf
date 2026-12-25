//! Fabric API's bootstrap callbacks that change nothing a mod can read without a count (F1-B).
//!
//! `bootstrap_mixins.rs` (hnj) runs or counts every selected Mixin callback at the end of a game
//! class's initializer. Fabric API 0.168.0 has five it can't run: their classes are the
//! platform's, or their target has no turn in the measured bootstrap order. Each was counted on
//! every launch with Fabric API, before the first entrypoint. The proof for each has two halves:
//!
//! * **What it does.** `javap -c -p` of the module, whose whole jar is pinned here by SHA-256,
//!   so every Fabric API class the callback reaches is the one that was read.
//! * **Who can see it.** Everything it changes is a private or codec static that the host does
//!   not answer from a model: each way a mod can read it is counted or refused at the read.
//!   `fabric_api_bootstrap_callbacks_are_counted_at_the_read` checks those reads, and that a mod's
//!   own accessor Mixin into either replaced map is refused.
//!
//! | Callback | Effect | Reads |
//! |---|---|---|
//! | `GiveGiftToHeroMixin#makeMutable` | `GIFTS = new HashMap(GIFTS)`: equal entries. The field is private; vanilla only calls `getOrDefault`, which answers the same. | An accessor Mixin; `VillagerInteractionRegistries`. |
//! | `DefaultAttributesMixin#injectAttributes` | `SUPPLIERS = new IdentityHashMap(SUPPLIERS)`: the same entries, and `EntityType` has identity equality. The field is private; vanilla calls `get` and `containsKey`. | `DefaultAttributes`' methods; an accessor Mixin. |
//! | `IngredientMixin#injectCodec` | `CODEC` also takes `fabric:type` ingredients. The rest of the callback builds codecs: `CustomIngredientImpl.<clinit>` makes an empty map and a codec. | `Ingredient.CODEC` and `Ingredient.{CONTENTS_STREAM_CODEC, OPTIONAL_CONTENTS_STREAM_CODEC}` are answered from the pinned Fabric API model only when `IngredientCodec.java` proves `IngredientMixin` is the sole Mixin on `Ingredient` (`clinit_hooks.rs`, `fabric_ingredient_codec.rs`); otherwise all three stay counted. |
//! | `TheEndBiomeSourceMixin#modifyCodec` | `CODEC = RecordCodecBuilder.mapCodec(..)`, which runs the builder lambda: `RegistryOps.retrieveGetter`, more codec building. | `TheEndBiomeSource.CODEC`: no model, and the same gate. |
//! | `EntityDataSerializersMixin#storeVanillaHandlers` | Copies the vanilla serializers into Fabric API's private `VANILLA_HANDLERS`, and logs at debug (vanilla's log configuration writes INFO and up). It changes no vanilla static. | Only `FabricEntityDataRegistryImpl`'s own methods, whose entry points are shims. |
//!
//! What it doesn't clear: `reaches_game` rows still set the file epoch. They call, read or hash
//! game members, which a selected Mixin may hook with any file effect
//! (`game_mixin_hooks.rs`); `IdentityHashMap` hashes by identity and runs no game code. And a
//! second mod's callback into the same class counts both, as before.
//!
//! Other versions of these modules have other bytes, so they are counted until someone reads
//! them and adds a pin.

use horizon_native_java::{NativeJar, UnobservableCallback};
use std::fs;

/// A module's SHA-256, and what was proven about it.
struct Proof {
    sha256: &'static str,
    callback: UnobservableCallback,
}

const PROOFS: [Proof; 5] = [
    Proof {
        sha256: "6388db3f010fe15a28dfe7200f56045678a1d82460f24e5f07904bd965868406",
        callback: UnobservableCallback {
            mod_id: "fabric-content-registries-v0",
            mixin: "net/fabricmc/fabric/mixin/content/registry/GiveGiftToHeroMixin",
            handler: "makeMutable",
            // `HashMap` hashes the `ResourceKey` keys.
            reaches_game: true,
        },
    },
    Proof {
        sha256: OBJECT_BUILDER,
        callback: UnobservableCallback {
            mod_id: "fabric-object-builder-api-v1",
            mixin: "net/fabricmc/fabric/mixin/object/builder/DefaultAttributesMixin",
            handler: "injectAttributes",
            reaches_game: false,
        },
    },
    Proof {
        sha256: OBJECT_BUILDER,
        callback: UnobservableCallback {
            mod_id: "fabric-object-builder-api-v1",
            mixin: "net/fabricmc/fabric/mixin/object/builder/EntityDataSerializersMixin",
            handler: "storeVanillaHandlers",
            reaches_game: true,
        },
    },
    Proof {
        sha256: "3e2506267b680f92894fac9f46ab52baafd4d4e037621af67b36fb58476081ee",
        callback: UnobservableCallback {
            mod_id: "fabric-recipe-api-v1",
            mixin: "net/fabricmc/fabric/mixin/recipe/ingredient/IngredientMixin",
            handler: "injectCodec",
            reaches_game: true,
        },
    },
    Proof {
        sha256: "defe40b4efb0de860defb537e5ea59327028656329a358e59a87209a2bae9d74",
        callback: UnobservableCallback {
            mod_id: "fabric-biome-api-v1",
            mixin: "net/fabricmc/fabric/mixin/biome/TheEndBiomeSourceMixin",
            handler: "modifyCodec",
            reaches_game: true,
        },
    },
];

/// fabric-object-builder-api-v1 24.1.15.
const OBJECT_BUILDER: &str = "33ea20931d64cbabfafac48c0db7f000bb70448dfdcc6e28d07a8f50bdac6dfd";

/// The proofs that hold for this launch: `providers` are the selected mods and `paths` their jars,
/// index for index. An unreadable jar proves nothing.
pub(super) fn callbacks(providers: &[NativeJar], paths: &[String]) -> Vec<UnobservableCallback> {
    let mut proven = Vec::new();
    for (provider, path) in providers.iter().zip(paths) {
        let rows: Vec<&Proof> = PROOFS
            .iter()
            .filter(|proof| provider.fabric_id.as_deref() == Some(proof.callback.mod_id))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let Ok(digest) = fs::File::open(path).and_then(crate::file_digest::hash) else {
            continue;
        };
        let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        proven.extend(
            rows.iter()
                .filter(|proof| proof.sha256 == digest)
                .map(|proof| proof.callback),
        );
    }
    proven
}

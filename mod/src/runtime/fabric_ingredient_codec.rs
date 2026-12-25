//! Pinned Fabric API 0.168.0 (`fabric-recipe-api-v1-10.0.14`) `Ingredient` codec models.
//!
//! In Fabric API 0.168.0, `net.fabricmc.fabric.mixin.recipe.ingredient.IngredientMixin`
//! hooks `net.minecraft.world.item.crafting.Ingredient.<clinit>`:
//!
//! * `useCustomIngredientStreamCodec` (`@ModifyExpressionValue` on `StreamCodec.map` ordinal 0)
//!   wraps `CONTENTS_STREAM_CODEC` in `new CustomIngredientStreamCodec(original)`.
//! * `useOptionalCustomIngredientStreamCodec` (`@ModifyExpressionValue` on `StreamCodec.map`
//!   ordinal 1) wraps `OPTIONAL_CONTENTS_STREAM_CODEC` in
//!   `new OptionalCustomIngredientStreamCodec(original)`.
//! * `injectCodec` (`@Inject(method = "<clinit>", at = @At("TAIL"))`) replaces `CODEC` with
//!   `Codec.either(CustomIngredientImpl.CODEC.dispatch("fabric:type", ...), CODEC).xmap(...)`,
//!   where `CustomIngredientImpl.CODEC` builds on `Identifier.CODEC`.
//!
//! These models are ONLY active when the loader's Mixin proof (`IngredientCodec.java`) proves
//! that pinned `IngredientMixin` is the sole Mixin targeting `Ingredient`, with no config plugin,
//! no unpinned Mixin `IExtension` or canceller, and no Mixin targeting any class read by the
//! proof (`ClinitHooks::with_fabric_ingredient_codec`). Any modified, unpinned, or additional
//! Mixin on `Ingredient` — or any late reselection — keeps all three fields counted.
//!
//! Because `CustomIngredientImpl.CODEC` reads `Identifier.CODEC`, `Ingredient.CODEC` also
//! requires `!clinit_hooks.hides(IDENTIFIER)` (`StdHost::ingredient_dfu_codec`). And because
//! `ClinitHooks::hides(INGREDIENT)` stays `true` under `IngredientCodec::FabricApi`, any
//! resolve-time bootstrap pass read that received vanilla's `Ingredient` codec before selection
//! is still retroactively counted at `settle_clinit_hooks` (F1 review P2-2).

use crate::runtime::clinit_hooks::IngredientCodec;
use crate::runtime::{Host, MethodRef, StdHost, Value};

pub const INGREDIENT: &str = "net/minecraft/world/item/crafting/Ingredient";
pub const CUSTOM_INGREDIENT_STREAM_CODEC: &str =
    "net/fabricmc/fabric/impl/recipe/ingredient/CustomIngredientStreamCodec";
pub const OPTIONAL_CUSTOM_INGREDIENT_STREAM_CODEC: &str =
    "net/fabricmc/fabric/impl/recipe/ingredient/OptionalCustomIngredientStreamCodec";

const CODEC_DESC: &str = "Lcom/mojang/serialization/Codec;";
const STREAM_CODEC: &str = "net/minecraft/network/codec/StreamCodec";
const STREAM_CODEC_DESC: &str = "Lnet/minecraft/network/codec/StreamCodec;";

/// Answer `Ingredient.{CODEC, CONTENTS_STREAM_CODEC, OPTIONAL_CONTENTS_STREAM_CODEC}` when
/// pinned Fabric API 0.168.0 `IngredientMixin` is proven to be the sole Mixin on `Ingredient`.
pub(crate) fn static_field(host: &StdHost, r: &MethodRef) -> Option<Value> {
    if r.owner != INGREDIENT {
        return None;
    }
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("CODEC", CODEC_DESC) if host.ingredient_dfu_codec() == IngredientCodec::FabricApi => {
            Some(crate::runtime::dfu_codec::fabric_ingredient_codec())
        }
        ("CONTENTS_STREAM_CODEC" | "OPTIONAL_CONTENTS_STREAM_CODEC", STREAM_CODEC_DESC)
            if host.ingredient_codec() == IngredientCodec::FabricApi
                && !host.is_neoforge_game_classes() =>
        {
            Some(crate::runtime::host_codec::static_codec_for_fabric(
                STREAM_CODEC,
                INGREDIENT,
                &r.name,
            ))
        }
        _ => None,
    }
}

/// Exact runtime class of a Fabric-API-wrapped `Ingredient` static `StreamCodec` field.
pub(crate) fn fabric_stream_codec_class(owner: &str, name: &str) -> Option<&'static str> {
    if owner != INGREDIENT {
        return None;
    }
    match name {
        "CONTENTS_STREAM_CODEC" => Some(CUSTOM_INGREDIENT_STREAM_CODEC),
        "OPTIONAL_CONTENTS_STREAM_CODEC" => Some(OPTIONAL_CUSTOM_INGREDIENT_STREAM_CODEC),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::clinit_hooks::{BEFORE_SELECTION, ClinitHooks, revoke, test_guard};
    use crate::runtime::{Host, StdHost};

    fn field(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn read(host: &mut StdHost, r: &MethodRef) -> (Value, bool) {
        let before = host.unknown_host_call_count();
        let value = host.get_static(r).unwrap();
        (value, host.unknown_host_call_count() > before)
    }

    #[test]
    fn fabric_ingredient_codecs_answer_only_when_proven_and_unrevoked() {
        let _guard = test_guard();
        let codec_f = field(INGREDIENT, "CODEC", CODEC_DESC);
        let stream_f = field(INGREDIENT, "CONTENTS_STREAM_CODEC", STREAM_CODEC_DESC);
        let opt_stream_f = field(
            INGREDIENT,
            "OPTIONAL_CONTENTS_STREAM_CODEC",
            STREAM_CODEC_DESC,
        );

        // Vanilla (no Mixin plan) answers vanilla handles.
        let mut vanilla_host = StdHost::new();
        let (vanilla_codec, counted) = read(&mut vanilla_host, &codec_f);
        assert!(!counted);
        let (vanilla_stream, counted) = read(&mut vanilla_host, &stream_f);
        assert!(!counted);
        assert_eq!(
            match &vanilla_stream {
                Value::Host(h) => h.class(),
                _ => None,
            },
            Some("net/minecraft/network/codec/StreamCodec$4")
        );

        // Unproven Mixin on Ingredient counts all three.
        let mut host = StdHost::new();
        host.set_clinit_hooks(ClinitHooks::from_selectors(&[format!(
            "{INGREDIENT}#<clinit>"
        )]));
        assert_eq!(host.ingredient_codec(), IngredientCodec::Counted);
        assert!(read(&mut host, &codec_f).1);
        assert!(read(&mut host, &stream_f).1);
        assert!(read(&mut host, &opt_stream_f).1);

        // Proven Fabric API IngredientMixin answers distinct Fabric handles with exact classes.
        host.set_clinit_hooks(
            ClinitHooks::from_selectors(&[format!("{INGREDIENT}#<clinit>")])
                .with_fabric_ingredient_codec(),
        );
        assert_eq!(host.ingredient_codec(), IngredientCodec::FabricApi);
        assert_eq!(host.ingredient_dfu_codec(), IngredientCodec::FabricApi);
        assert!(host.clinit_hooked(INGREDIENT));

        let (fabric_codec, counted) = read(&mut host, &codec_f);
        assert!(!counted);
        assert_ne!(fabric_codec, vanilla_codec);
        let Value::Host(fc_handle) = &fabric_codec else {
            panic!("expected Host handle");
        };
        assert!(crate::runtime::hotspot_api::is_fabric_ingredient_codec(fc_handle));
        assert_eq!(
            crate::runtime::hotspot_api::dfu_codec_static_constant(fc_handle),
            None
        );

        let (fabric_stream, counted) = read(&mut host, &stream_f);
        assert!(!counted);
        assert_ne!(fabric_stream, vanilla_stream);
        let Value::Host(fs_handle) = &fabric_stream else {
            panic!("expected Host handle");
        };
        assert_eq!(fs_handle.class(), Some(CUSTOM_INGREDIENT_STREAM_CODEC));
        assert!(host.is_strongly_reachable_handle(fs_handle));
        assert!(crate::runtime::stream_codec::is_stream_codec(&fabric_stream));

        let (fabric_opt, counted) = read(&mut host, &opt_stream_f);
        assert!(!counted);
        let Value::Host(fo_handle) = &fabric_opt else {
            panic!("expected Host handle");
        };
        assert_eq!(
            fo_handle.class(),
            Some(OPTIONAL_CUSTOM_INGREDIENT_STREAM_CODEC)
        );
        assert!(host.is_strongly_reachable_handle(fo_handle));
        assert!(crate::runtime::stream_codec::is_stream_codec(&fabric_opt));

        // Revocation immediately counts all three again.
        revoke();
        assert_eq!(host.ingredient_codec(), IngredientCodec::Counted);
        assert_eq!(host.ingredient_dfu_codec(), IngredientCodec::Counted);
        assert!(read(&mut host, &codec_f).1);
        assert!(read(&mut host, &stream_f).1);
        assert!(read(&mut host, &opt_stream_f).1);
    }

    #[test]
    fn unpinned_identifier_mixin_blocks_fabric_ingredient_dfu_codec_only() {
        let _guard = test_guard();
        let codec_f = field(INGREDIENT, "CODEC", CODEC_DESC);
        let stream_f = field(INGREDIENT, "CONTENTS_STREAM_CODEC", STREAM_CODEC_DESC);

        // Unpinned Identifier Mixin + proven IngredientMixin -> CODEC counted, stream codec ok.
        let mut host = StdHost::new();
        host.set_clinit_hooks(
            ClinitHooks::from_selectors(&[
                format!("{INGREDIENT}#<clinit>"),
                format!(
                    "{}#toString()Ljava/lang/String;",
                    crate::runtime::host_ids::IDENTIFIER
                ),
            ])
            .with_fabric_ingredient_codec(),
        );
        assert_eq!(host.ingredient_codec(), IngredientCodec::FabricApi);
        assert_eq!(host.ingredient_dfu_codec(), IngredientCodec::Counted);
        assert!(read(&mut host, &codec_f).1);
        assert!(!read(&mut host, &stream_f).1);

        // Proven c2me Identifier cache + proven IngredientMixin -> CODEC answered too.
        host.set_clinit_hooks(
            ClinitHooks::from_selectors(&[
                format!("{INGREDIENT}#<clinit>"),
                format!(
                    "{}#toString()Ljava/lang/String;",
                    crate::runtime::host_ids::IDENTIFIER
                ),
            ])
            .with_identifier_cache()
            .with_fabric_ingredient_codec(),
        );
        assert_eq!(host.ingredient_dfu_codec(), IngredientCodec::FabricApi);
        assert!(!read(&mut host, &codec_f).1);
    }

    #[test]
    fn resolve_time_ingredient_read_is_still_counted_when_fabric_api_settles() {
        let _guard = test_guard();
        let codec_f = field(INGREDIENT, "CODEC", CODEC_DESC);
        let mut host = StdHost::new();
        // Resolve-time pass got vanilla's Ingredient.CODEC.
        let (_, counted) = read(&mut host, &codec_f);
        assert!(!counted);
        // Settling Fabric API still counts that before-selection vanilla read!
        let settled = host.settle_clinit_hooks(
            ClinitHooks::from_selectors(&[format!("{INGREDIENT}#<clinit>")])
                .with_fabric_ingredient_codec(),
        );
        assert_eq!(settled, 1);
        let pass_key = format!("{INGREDIENT}#CODEC({BEFORE_SELECTION}){CODEC_DESC}");
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(k, n)| k == &pass_key && *n == 1)
        );
    }
}

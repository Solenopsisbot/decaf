//! The game's codec factories that return an object a bootstrap only stores.
//!
//! `StringRepresentable.fromEnum(Supplier)` builds the `EnumCodec` a class
//! keeps in a static field (fzzy_config's `ContextInput.CODEC`). It never
//! returns null on the JVM, and a Kotlin bootstrap calls
//! `Intrinsics.checkNotNullExpressionValue` on the result, so a neutral null
//! turned a valid class initializer into a NullPointerException. The host
//! answers the object, not its encode/decode behaviour: those calls stay
//! unmodelled and are still reported.

use crate::runtime::{Host, MethodRef, Runtime, Value, game_codec_fields, host_codec};

impl<H: Host> Runtime<'_, H> {
    /// The game codec factories this module answers; `None` for any other.
    pub(super) fn invoke_game_codec_factory(&mut self, r: &MethodRef) -> Option<Value> {
        match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            (
                "net/minecraft/util/StringRepresentable",
                "fromEnum",
                "(Ljava/util/function/Supplier;)Lnet/minecraft/util/StringRepresentable$EnumCodec;",
                // `fromEnumWithMapping` builds `new EnumCodec<>(..)`: an object
                // of that class, one per call (it was text a cast read as a
                // `String`, #236's re-check).
            ) => Some(self.new_object("net/minecraft/util/StringRepresentable$EnumCodec")),
            _ => None,
        }
    }
}

/// A Minecraft-owned static `StreamCodec` or oracle-verified `Codec` constant
/// is a canonical object in the game. Reading the field is pure and must not be
/// counted; `encode`/`decode`/`parse`/`encodeStart`, `toString`, `hashCode` and
/// `getClass` remain counted.
pub(super) fn static_field(r: &MethodRef, neoforge: bool) -> Option<Value> {
    let declared = r.descriptor.strip_prefix("L")?.strip_suffix(";")?;
    if declared == "net/minecraft/network/codec/StreamCodec" {
        let (declaring_owner, declaring_name) =
            game_codec_fields::stream_codec_field(&r.owner, &r.name)?;
        return Some(host_codec::static_codec_for_loader(
            declared,
            declaring_owner,
            declaring_name,
            neoforge,
        ));
    }
    if declared == "com/mojang/serialization/Codec" {
        let (declaring_owner, declaring_name, _, _) = vanilla_dfu_codec_field(&r.owner, &r.name)?;
        return Some(host_codec::static_codec(
            declared,
            declaring_owner,
            declaring_name,
        ));
    }
    None
}

/// Oracle-verified 26.3 `public static final Codec` fields (`26.3.jar` under
/// `unshare -rn`, `OracleCodecs`, `OracleCodecsAlias`, and `OracleExact`, 2026-12-08):
/// every entry is non-null, distinct from every other entry and every modelled
/// DFU/`Codec` constant (36 checked, 0 aliases), and carries its exact 26.3 runtime
/// class plus whether that class overrides `Object.equals` (`MapCodec$MapCodecCodec`).
const VANILLA_DFU_CODEC_FIELDS: &[(&str, &str, &str, bool)] = &[
    // Identity-equals (`eqDecl == java.lang.Object`).
    (
        "net/minecraft/network/chat/ComponentSerialization",
        "CODEC",
        "com/mojang/serialization/Codec$RecursiveCodec",
        false,
    ),
    (
        "net/minecraft/world/level/block/state/BlockState",
        "CODEC",
        "com/mojang/serialization/Codec$2",
        false,
    ),
    (
        "net/minecraft/world/level/block/state/BlockState",
        "FULL_CODEC",
        "com/mojang/serialization/Codec$1",
        false,
    ),
    (
        "net/minecraft/world/item/component/ItemLore",
        "CODEC",
        "com/mojang/serialization/Codec$2",
        false,
    ),
    (
        "net/minecraft/core/UUIDUtil",
        "CODEC",
        "com/mojang/serialization/Codec$2",
        false,
    ),
    (
        "net/minecraft/core/UUIDUtil",
        "AUTHLIB_CODEC",
        "com/mojang/serialization/Codec$2",
        false,
    ),
    (
        "net/minecraft/core/UUIDUtil",
        "LENIENT_CODEC",
        "com/mojang/serialization/Codec$2",
        false,
    ),
    (
        "net/minecraft/core/UUIDUtil",
        "STRING_CODEC",
        "com/mojang/serialization/Codec$2",
        false,
    ),
    (
        "net/minecraft/util/ExtraCodecs",
        "VECTOR3F",
        "com/mojang/serialization/Codec$2",
        false,
    ),
    (
        "net/minecraft/world/entity/ai/attributes/AttributeModifier$Operation",
        "CODEC",
        "net/minecraft/util/StringRepresentable$EnumCodec",
        false,
    ),
    (
        "net/minecraft/world/item/ItemStack",
        "CODEC",
        "com/mojang/serialization/Codec$RecursiveCodec",
        false,
    ),
    // CustomData.<clinit> bci 42..47 stores the fresh result of Codec.xmap.
    // DFU 10.0.21 Codec.of(Encoder, Decoder, String) constructs Codec$2.
    (
        "net/minecraft/world/item/component/CustomData",
        "CODEC",
        "com/mojang/serialization/Codec$2",
        false,
    ),
    // Value-equals (`eqDecl == com.mojang.serialization.MapCodec$MapCodecCodec`):
    // `equals` against any other non-null object stays counted.
    (
        "net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate",
        "CODEC",
        "com/mojang/serialization/MapCodec$MapCodecCodec",
        true,
    ),
    (
        "net/minecraft/world/effect/MobEffectInstance",
        "CODEC",
        "com/mojang/serialization/MapCodec$MapCodecCodec",
        true,
    ),
    (
        "net/minecraft/world/entity/ai/attributes/AttributeModifier",
        "CODEC",
        "com/mojang/serialization/MapCodec$MapCodecCodec",
        true,
    ),
];

fn vanilla_dfu_codec_field(
    owner: &str,
    name: &str,
) -> Option<(&'static str, &'static str, &'static str, bool)> {
    VANILLA_DFU_CODEC_FIELDS
        .iter()
        .copied()
        .find(|&(o, n, _, _)| o == owner && n == name)
}

/// Exact 26.3 runtime class of a modelled vanilla static `Codec` field (`OracleExact`,
/// `26.3.jar` under `unshare -rn`), including `Identifier.CODEC`.
pub(crate) fn vanilla_dfu_codec_class(owner: &str, name: &str) -> Option<&'static str> {
    if owner == "net/minecraft/resources/Identifier" && name == "CODEC" {
        return Some("com/mojang/serialization/Codec$1");
    }
    vanilla_dfu_codec_field(owner, name).map(|(_, _, class, _)| class)
}

/// Exact 26.3 runtime class of a modelled vanilla static `StreamCodec` field,
/// keyed on `neoforge` (vanilla/Fabric `26.3.jar` vs NeoForge `26.3.0.101`,
/// where Vineflower recompilation places `<clinit>` classes at `$1..$19`,
/// factory classes at `$20..$37`, and swaps `ItemStack$1`/`$2`). Every listed
/// class is verified by `EnclosingMethod` on both `70d9b323f/fabric.tgz` and
/// `70d9b323f/neoforge.tgz` and implements `StreamCodec` with no unguarded
/// library default methods.
pub(crate) fn vanilla_stream_codec_class(
    owner: &str,
    name: &str,
    neoforge: bool,
) -> Option<&'static str> {
    match (owner, name, neoforge) {
        ("net/minecraft/network/codec/ByteBufCodecs", field, false) => match field {
            "BOOL" => Some("net/minecraft/network/codec/ByteBufCodecs$1"),
            "BYTE" => Some("net/minecraft/network/codec/ByteBufCodecs$2"),
            "ROTATION_BYTE" => Some("net/minecraft/network/codec/StreamCodec$4"),
            "SHORT" => Some("net/minecraft/network/codec/ByteBufCodecs$3"),
            "UNSIGNED_SHORT" => Some("net/minecraft/network/codec/ByteBufCodecs$4"),
            "INT" => Some("net/minecraft/network/codec/ByteBufCodecs$5"),
            "VAR_INT" => Some("net/minecraft/network/codec/ByteBufCodecs$6"),
            "OPTIONAL_VAR_INT" => Some("net/minecraft/network/codec/StreamCodec$4"),
            "LONG" => Some("net/minecraft/network/codec/ByteBufCodecs$7"),
            "VAR_LONG" => Some("net/minecraft/network/codec/ByteBufCodecs$8"),
            "FLOAT" => Some("net/minecraft/network/codec/ByteBufCodecs$9"),
            "DOUBLE" => Some("net/minecraft/network/codec/ByteBufCodecs$10"),
            "BYTE_ARRAY" => Some("net/minecraft/network/codec/ByteBufCodecs$12"),
            "LONG_ARRAY" => Some("net/minecraft/network/codec/ByteBufCodecs$13"),
            "STRING_UTF8" | "PLAYER_NAME" => Some("net/minecraft/network/codec/ByteBufCodecs$14"),
            "BIT_SET" => Some("net/minecraft/network/codec/ByteBufCodecs$15"),
            "TAG" | "TRUSTED_TAG" => Some("net/minecraft/network/codec/ByteBufCodecs$18"),
            "COMPOUND_TAG" | "TRUSTED_COMPOUND_TAG" | "INSTANT" | "PUBLIC_KEY" => {
                Some("net/minecraft/network/codec/StreamCodec$4")
            }
            "OPTIONAL_COMPOUND_TAG" => Some("net/minecraft/network/codec/ByteBufCodecs$21"),
            "VECTOR3F" => Some("net/minecraft/network/codec/ByteBufCodecs$22"),
            "QUATERNIONF" => Some("net/minecraft/network/codec/ByteBufCodecs$23"),
            "CONTAINER_ID" => Some("net/minecraft/network/codec/ByteBufCodecs$24"),
            "GAME_PROFILE_PROPERTIES" => Some("net/minecraft/network/codec/ByteBufCodecs$35"),
            "GAME_PROFILE" => Some("net/minecraft/network/codec/StreamCodec$9"),
            "RGB_COLOR" => Some("net/minecraft/network/codec/ByteBufCodecs$36"),
            _ => None,
        },
        ("net/minecraft/network/codec/ByteBufCodecs", field, true) => match field {
            "BOOL" => Some("net/minecraft/network/codec/ByteBufCodecs$1"),
            "BYTE" => Some("net/minecraft/network/codec/ByteBufCodecs$2"),
            "ROTATION_BYTE" => Some("net/minecraft/network/codec/StreamCodec$4"),
            "SHORT" => Some("net/minecraft/network/codec/ByteBufCodecs$3"),
            "UNSIGNED_SHORT" => Some("net/minecraft/network/codec/ByteBufCodecs$4"),
            "INT" => Some("net/minecraft/network/codec/ByteBufCodecs$5"),
            "VAR_INT" => Some("net/minecraft/network/codec/ByteBufCodecs$6"),
            "OPTIONAL_VAR_INT" => Some("net/minecraft/network/codec/StreamCodec$4"),
            "LONG" => Some("net/minecraft/network/codec/ByteBufCodecs$7"),
            "VAR_LONG" => Some("net/minecraft/network/codec/ByteBufCodecs$8"),
            "FLOAT" => Some("net/minecraft/network/codec/ByteBufCodecs$9"),
            "DOUBLE" => Some("net/minecraft/network/codec/ByteBufCodecs$10"),
            "BYTE_ARRAY" => Some("net/minecraft/network/codec/ByteBufCodecs$11"),
            "LONG_ARRAY" => Some("net/minecraft/network/codec/ByteBufCodecs$12"),
            "BIT_SET" => Some("net/minecraft/network/codec/ByteBufCodecs$13"),
            "OPTIONAL_COMPOUND_TAG" => Some("net/minecraft/network/codec/ByteBufCodecs$14"),
            "VECTOR3F" => Some("net/minecraft/network/codec/ByteBufCodecs$15"),
            "QUATERNIONF" => Some("net/minecraft/network/codec/ByteBufCodecs$16"),
            "CONTAINER_ID" => Some("net/minecraft/network/codec/ByteBufCodecs$17"),
            "GAME_PROFILE_PROPERTIES" => Some("net/minecraft/network/codec/ByteBufCodecs$18"),
            "RGB_COLOR" => Some("net/minecraft/network/codec/ByteBufCodecs$19"),
            "STRING_UTF8" | "PLAYER_NAME" => Some("net/minecraft/network/codec/ByteBufCodecs$21"),
            "TAG" | "TRUSTED_TAG" => Some("net/minecraft/network/codec/ByteBufCodecs$24"),
            "COMPOUND_TAG" | "TRUSTED_COMPOUND_TAG" | "INSTANT" | "PUBLIC_KEY" => {
                Some("net/minecraft/network/codec/StreamCodec$4")
            }
            "GAME_PROFILE" => Some("net/minecraft/network/codec/StreamCodec$9"),
            _ => None,
        },
        ("net/minecraft/resources/Identifier", "STREAM_CODEC", _) => {
            Some("net/minecraft/network/codec/StreamCodec$4")
        }
        (
            "net/minecraft/world/item/ItemStack",
            "OPTIONAL_STREAM_CODEC" | "OPTIONAL_UNTRUSTED_STREAM_CODEC",
            false,
        ) => Some("net/minecraft/world/item/ItemStack$1"),
        (
            "net/minecraft/world/item/ItemStack",
            "OPTIONAL_STREAM_CODEC" | "OPTIONAL_UNTRUSTED_STREAM_CODEC",
            true,
        ) => Some("net/minecraft/world/item/ItemStack$2"),
        ("net/minecraft/world/item/ItemStack", "STREAM_CODEC", false) => {
            Some("net/minecraft/world/item/ItemStack$2")
        }
        ("net/minecraft/world/item/ItemStack", "STREAM_CODEC", true) => {
            Some("net/minecraft/world/item/ItemStack$1")
        }
        ("net/minecraft/world/item/ItemStack", "OPTIONAL_LIST_STREAM_CODEC", false) => {
            Some("net/minecraft/network/codec/ByteBufCodecs$26")
        }
        ("net/minecraft/world/item/ItemStack", "OPTIONAL_LIST_STREAM_CODEC", true) => {
            Some("net/minecraft/network/codec/ByteBufCodecs$28")
        }
        ("net/minecraft/core/UUIDUtil", "STREAM_CODEC", _) => Some("net/minecraft/core/UUIDUtil$1"),
        ("net/minecraft/core/BlockPos", "STREAM_CODEC", _) => Some("net/minecraft/core/BlockPos$1"),
        ("net/minecraft/core/GlobalPos", "STREAM_CODEC", _) => {
            Some("net/minecraft/network/codec/StreamCodec$8")
        }
        ("net/minecraft/world/item/crafting/Recipe$CommonInfo", "STREAM_CODEC", _) => {
            Some("net/minecraft/network/codec/StreamCodec$7")
        }
        (
            "net/minecraft/world/item/crafting/Ingredient",
            "CONTENTS_STREAM_CODEC" | "OPTIONAL_CONTENTS_STREAM_CODEC",
            _,
        ) => Some("net/minecraft/network/codec/StreamCodec$4"),
        ("net/minecraft/world/item/ItemStackTemplate", "STREAM_CODEC", _) => {
            Some("net/minecraft/network/codec/StreamCodec$9")
        }
        (
            "net/minecraft/network/chat/ComponentSerialization",
            "STREAM_CODEC" | "TRUSTED_STREAM_CODEC",
            false,
        ) => Some("net/minecraft/network/codec/ByteBufCodecs$20"),
        (
            "net/minecraft/network/chat/ComponentSerialization",
            "STREAM_CODEC" | "TRUSTED_STREAM_CODEC",
            true,
        ) => Some("net/minecraft/network/codec/ByteBufCodecs$26"),
        (
            "net/minecraft/network/chat/ComponentSerialization",
            "OPTIONAL_STREAM_CODEC" | "TRUSTED_OPTIONAL_STREAM_CODEC",
            false,
        ) => Some("net/minecraft/network/codec/ByteBufCodecs$25"),
        (
            "net/minecraft/network/chat/ComponentSerialization",
            "OPTIONAL_STREAM_CODEC" | "TRUSTED_OPTIONAL_STREAM_CODEC",
            true,
        ) => Some("net/minecraft/network/codec/ByteBufCodecs$27"),
        (
            "net/minecraft/network/chat/ComponentSerialization",
            "TRUSTED_CONTEXT_FREE_STREAM_CODEC",
            false,
        ) => Some("net/minecraft/network/codec/ByteBufCodecs$19"),
        (
            "net/minecraft/network/chat/ComponentSerialization",
            "TRUSTED_CONTEXT_FREE_STREAM_CODEC",
            true,
        ) => Some("net/minecraft/network/codec/ByteBufCodecs$25"),
        _ => None,
    }
}

/// Whether `(owner, name)` is a modelled static `Codec` whose real 26.3 runtime
/// class overrides `Object.equals` (`MapCodec$MapCodecCodec`).
pub(crate) fn is_value_equals_dfu_codec(owner: &str, name: &str) -> bool {
    vanilla_dfu_codec_field(owner, name).is_some_and(|(_, _, _, value_eq)| value_eq)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Host, StdHost};

    const CODEC_DESC: &str = "Lcom/mojang/serialization/Codec;";

    fn field(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    // Verified against Minecraft 26.3 (`26.3.jar`) under `unshare -rn`
    // (`OracleCodecs` and `OracleCodecsAlias`, 2026-12-08).
    #[test]
    fn vanilla_dfu_codec_fields_are_canonical_and_distinct() {
        let mut seen = Vec::new();
        for &(owner, name, expected_class, _) in VANILLA_DFU_CODEC_FIELDS {
            for side in ["SERVER", "CLIENT"] {
                let mut host = StdHost::new().with_environment_type(side);
                let first = host.get_static(&field(owner, name, CODEC_DESC)).unwrap();
                let second = host.get_static(&field(owner, name, CODEC_DESC)).unwrap();
                assert!(
                    host.unknown_host_calls().is_empty(),
                    "{owner}#{name} on {side} counted: {:?}",
                    host.unknown_host_calls()
                );
                assert_eq!(first, second, "{owner}#{name} must be canonical");
                let Value::Host(handle) = &first else {
                    panic!("{owner}#{name} must be a host handle");
                };
                assert_eq!(
                    handle.class(),
                    Some(expected_class),
                    "{owner}#{name} exact class"
                );
                assert_eq!(
                    host_codec::opaque_codec_type(&first).as_deref(),
                    Some("com/mojang/serialization/Codec")
                );
                if side == "SERVER" {
                    seen.push((owner, name, first));
                }
            }
        }
        for i in 0..seen.len() {
            for j in (i + 1)..seen.len() {
                assert_ne!(
                    seen[i].2, seen[j].2,
                    "{}#{} aliased {}#{}",
                    seen[i].0, seen[i].1, seen[j].0, seen[j].1
                );
            }
        }
    }

    #[test]
    fn value_equals_codecs_count_non_identical_equals_while_identity_codecs_answer() {
        let mut host = StdHost::new();
        let equals = field("java/lang/Object", "equals", "(Ljava/lang/Object;)Z");

        let comp = host
            .get_static(&field(
                "net/minecraft/network/chat/ComponentSerialization",
                "CODEC",
                CODEC_DESC,
            ))
            .unwrap();
        let state = host
            .get_static(&field(
                "net/minecraft/world/level/block/state/BlockState",
                "CODEC",
                CODEC_DESC,
            ))
            .unwrap();
        let pred = host
            .get_static(&field(
                "net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate",
                "CODEC",
                CODEC_DESC,
            ))
            .unwrap();

        // Identity-equals codecs answer exact `true`/`false` without counting.
        assert_eq!(
            host.invoke_instance(&equals, &comp, std::slice::from_ref(&comp))
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            host.invoke_instance(&equals, &comp, std::slice::from_ref(&state))
                .unwrap(),
            Value::Int(0)
        );
        // Value-equals codec (`MapCodec$MapCodecCodec`) answers reflexive `true` and `null` `false`.
        assert_eq!(
            host.invoke_instance(&equals, &pred, std::slice::from_ref(&pred))
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            host.invoke_instance(&equals, &pred, &[Value::Ref(None)])
                .unwrap(),
            Value::Int(0)
        );
        assert!(host.unknown_host_calls().is_empty());

        // Comparing a value-equals codec against a different non-null object must count.
        let before = host.unknown_host_call_count();
        let _ = host
            .invoke_instance(&equals, &pred, std::slice::from_ref(&state))
            .unwrap();
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }

    #[test]
    fn unmodelled_codec_fields_and_wrong_descriptors_stay_counted() {
        let mut host = StdHost::new();
        for (owner, name, desc) in [
            (
                "net/minecraft/network/chat/ComponentSerialization",
                "UNKNOWN",
                CODEC_DESC,
            ),
            (
                "net/minecraft/world/level/block/state/BlockState",
                "CODEC",
                "Lnet/minecraft/network/codec/StreamCodec;",
            ),
            (
                "net/minecraft/world/level/block/state/BlockState",
                "CODEC",
                "Lcom/mojang/serialization/MapCodec;",
            ),
        ] {
            let before = host.unknown_host_call_count();
            let _ = host.get_static(&field(owner, name, desc)).unwrap();
            assert_eq!(
                host.unknown_host_call_count(),
                before + 1,
                "{owner}#{name}:{desc} must stay counted"
            );
        }
    }

    #[test]
    fn recipe_ingredient_item_stack_template_stream_codec_classes() {
        const STREAM_CODEC_DESC: &str = "Lnet/minecraft/network/codec/StreamCodec;";
        let cases = [
            (
                "net/minecraft/world/item/crafting/Recipe$CommonInfo",
                "STREAM_CODEC",
                "net/minecraft/network/codec/StreamCodec$7",
            ),
            (
                "net/minecraft/world/item/crafting/Ingredient",
                "CONTENTS_STREAM_CODEC",
                "net/minecraft/network/codec/StreamCodec$4",
            ),
            (
                "net/minecraft/world/item/crafting/Ingredient",
                "OPTIONAL_CONTENTS_STREAM_CODEC",
                "net/minecraft/network/codec/StreamCodec$4",
            ),
            (
                "net/minecraft/world/item/ItemStackTemplate",
                "STREAM_CODEC",
                "net/minecraft/network/codec/StreamCodec$9",
            ),
        ];
        for neoforge in [false, true] {
            let mut host = StdHost::new().with_neoforge_game_classes(neoforge);
            for (owner, name, expected_class) in cases {
                let val = host
                    .get_static(&field(owner, name, STREAM_CODEC_DESC))
                    .unwrap();
                assert!(
                    host.unknown_host_calls().is_empty(),
                    "{owner}#{name} (neoforge={neoforge}) counted: {:?}",
                    host.unknown_host_calls()
                );
                let Value::Host(handle) = val else {
                    panic!("{owner}#{name} must be a host handle");
                };
                assert_eq!(
                    handle.class(),
                    Some(expected_class),
                    "{owner}#{name} (neoforge={neoforge}) exact class"
                );
            }
        }
    }
}

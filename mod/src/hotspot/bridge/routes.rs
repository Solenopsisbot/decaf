//! H2's route table: one row per route ID, in the shim generator's order.
//!
//! Shims call by ID, so the table is index-complete from install, but a row is only its member's
//! text (a position in H3's facts, or its own copy for a row linked later). The [`Route`] a call
//! reads (parameter list, result shape, the model flags) is built the first time its ID is read,
//! and the row's H4 model route is bound the first time a call needs it. Every member is still
//! validated at install, exactly as an eager table did, so a malformed table is refused there
//! and never at a first call (docs/hotspot/bridge.md, "Route table").

use crate::hotspot::facts::Facts;
use crate::runtime::hotspot_api::{Access, Routes as ModelRoutes};
use crate::runtime::{HostKind, MethodRef, Value};
use std::collections::HashMap;
use std::hash::{BuildHasher, BuildHasherDefault, Hasher, RandomState};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RouteKind {
    Static,
    Virtual,
    StaticField,
    InstanceField,
}

/// An entry in the generator-independent link table, in route-ID order.
pub struct RouteSpec {
    pub kind: RouteKind,
    pub member: MethodRef,
}

/// Not `Clone`: a copy would split its once-bound model routes. Share it as `Arc<Route>`.
pub(super) struct Route {
    pub(super) kind: RouteKind,
    pub(super) member: MethodRef,
    pub(super) params: Vec<String>,
    /// The declared result type, shared with every answer that carries it.
    pub(super) result: Arc<str>,
    pub(super) result_code: u8,
    pub(super) param_codes: Vec<u8>,
    pub(super) direct: Direct,
    /// Only a declaration from the pinned facts, never an alias or a custom table.
    pub(super) food_declaration: bool,
    pub(super) shape_union: bool,
    pub(super) config_model: bool,
    pub(super) neoforge_listener: bool,
    /// `InterModComms.getMessages`: the host's queue, filtered by a predicate
    /// that is the mod's own code and runs once the state is released.
    pub(super) imc_read: bool,
    /// `ModConfigSpec.Builder.configure(Function)`: runs the mod's Java `Function` on HotSpot
    /// with the state released, calls `builder.build()`, and returns `Pair.of(left, spec)`.
    pub(super) configure_spec: bool,
    /// JVM-side DFU codec factory (`ExtraCodecs.idResolverCodec`, `ExtraCodecs.intRange`,
    /// `Weighted.codec`, `RegistryCodecs.holderSet`, `HolderSetCodec.create`): runs real DFU
    /// or verified codec-shim allocation on HotSpot with the state released.
    pub(super) dfu_codec_call: Option<DfuCodecCall>,
    /// Static `final` DFU `Codec`/`MapCodec` field materialized and pinned JVM-side by
    /// `decaf.rt.DfuCodecs` when DFU and any required shim members are available.
    pub(super) dfu_static_codec: bool,
    /// `Commands.literal(String)` or `Commands.argument(String, ArgumentType)`: vanilla answers
    /// Brigadier's own `LiteralArgumentBuilder.literal` / `RequiredArgumentBuilder.argument`,
    /// and so does the bridge, with the state released (H10 in-game round 4). Brigadier is the
    /// game's library on the JVM's class path, not a shim: the builder, and everything the mod
    /// chains on it, is the real one.
    pub(super) brigadier_builder: Option<BrigadierBuilder>,
    /// The argument a model keeps past the call. The bridge pins that
    /// argument's Java object until the model gives it up.
    pub(super) keeps: Keeps,
    /// Whether any parameter is an array: only then does a call look for a Java
    /// array to import.
    pub(super) has_array_param: bool,
    /// Whether this route is a constructor (`<init>`): only then does a call install a
    /// freshly initialized handle value.
    pub(super) is_constructor: bool,
    /// This route's indices in H4's model table, bound the first time a call
    /// needs them ([`Route::models`]).
    models: OnceLock<Models>,
    pub(super) interface_member: Option<(HostKind, MethodRef)>,
    /// Exact key kind required for an identity-returning Registry.register overload.
    registration_key: Option<HostKind>,
    /// The real member answers a `String` its receiver (or, for a static field, its class)
    /// keeps in a field, so repeated reads are one Java object. The bridge encodes such an
    /// answer once per receiver (`State::stored_string`).
    pub(super) stored_string: bool,
    /// The real member answers a boxed `Double` its receiver keeps in a final field
    /// (`CustomValueImpl$NumberImpl.value`), so repeated reads are one Java `Double` object.
    pub(super) stored_double: bool,
    /// The real member answers a `String` constant (an `ldc` literal, which the JVM interns), so
    /// every call, on every receiver, is the one interned object a mod's own `"..."` literal is
    /// too. The bridge encodes such an answer with `String#intern` (`Produced::Interned`).
    pub(super) interned_string: bool,
}

/// How a `HolderSetCodec` factory call handles an incoming `elementCodec` argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HolderSetMode {
    /// `RegistryCodecs.holderSet(ResourceKey[, boolean])`: no mod-supplied `elementCodec`.
    RegistryFixed,
    /// `RegistryCodecs.holderSet(ResourceKey, Codec[, boolean])`: wraps `elementCodec` in
    /// `RegistryFileCodec`, invoking `elementCodec.toString()` eagerly when inline is allowed.
    RegistryWithCodec,
    /// `HolderSetCodec.create(ResourceKey, Codec, boolean)`: eagerly invokes `elementCodec.listOf()`
    /// (throwing NPE if null) and, when inline is allowed, `elementCodec.toString()` via `EitherCodec`.
    Create,
}

impl HolderSetMode {
    pub(super) const fn code(self) -> i32 {
        match self {
            Self::RegistryFixed => 0,
            Self::RegistryWithCodec => 1,
            Self::Create => 2,
        }
    }
}

/// A JVM-side DFU codec factory routed to `decaf.rt.DfuCodecs` with the bridge lock released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DfuCodecCall {
    IdResolverCodec,
    IdResolverCodecInt,
    FromValues,
    OrCompressed,
    IntRange,
    IntProvidersCodec,
    IntProvidersValidateCodec,
    Vec3iOffsetCodec,
    NonEmptyList,
    CompactList,
    ResourceKeyCodec,
    ResourceKeyStreamCodec,
    TagKeyCodec,
    TagKeyStreamCodec,
    HashedTagKeyCodec,
    RegistryByNameCodec { defaulted: bool, holder: bool },
    WeightedFromMapCodec,
    WeightedFromCodec,
    HolderSet { mode: HolderSetMode },
    ByIdMapContinuous,
    StreamCodecApply,
    ByteBufList,
    ByteBufListBounded,
    ByteBufCollectionOp,
    ByteBufCollectionBoundedOp,
    ByteBufFixedSizeList,
    ByteBufFixedSizeCollectionOp,
    SinglePoolElementTemplateCodec,
    SinglePoolElementProcessorsCodec,
    SinglePoolElementOverrideLiquidSettingsCodec,
    StructurePoolElementProjectionCodec,
    CollectionContentsPredicateCodec,
    CollectionCountsEntryCodec,
    CollectionCountsPredicateCodec,
    CollectionPredicateCodec,
}

impl DfuCodecCall {
    pub(super) const fn factory_name(self) -> &'static str {
        match self {
            Self::IdResolverCodec => "idResolverCodec",
            Self::IdResolverCodecInt => "idResolverCodecInt",
            Self::FromValues => "fromValues",
            Self::OrCompressed => "orCompressed",
            Self::IntRange => "intRange",
            Self::IntProvidersCodec => "intProvidersCodec",
            Self::IntProvidersValidateCodec => "intProvidersValidateCodec",
            Self::Vec3iOffsetCodec => "vec3iOffsetCodec",
            Self::NonEmptyList => "nonEmptyList",
            Self::CompactList => "compactListCodec",
            Self::ResourceKeyCodec => "resourceKeyCodec",
            Self::ResourceKeyStreamCodec => "resourceKeyStreamCodec",
            Self::TagKeyCodec => "tagKeyCodec",
            Self::TagKeyStreamCodec => "tagKeyStreamCodec",
            Self::HashedTagKeyCodec => "hashedTagKeyCodec",
            Self::RegistryByNameCodec { .. } => "registryByNameCodec",
            Self::WeightedFromMapCodec => "weightedCodecFromMapCodec",
            Self::WeightedFromCodec => "weightedCodecFromCodec",
            Self::HolderSet { .. } => "holderSetCodec",
            Self::ByIdMapContinuous => "byIdMapContinuous",
            Self::StreamCodecApply => "streamCodecApply",
            Self::ByteBufList => "byteBufList",
            Self::ByteBufListBounded => "byteBufListBounded",
            Self::ByteBufCollectionOp => "byteBufCollectionOp",
            Self::ByteBufCollectionBoundedOp => "byteBufCollectionBoundedOp",
            Self::ByteBufFixedSizeList => "byteBufFixedSizeList",
            Self::ByteBufFixedSizeCollectionOp => "byteBufFixedSizeCollectionOp",
            Self::SinglePoolElementTemplateCodec => "singlePoolElementTemplateCodec",
            Self::SinglePoolElementProcessorsCodec => "singlePoolElementProcessorsCodec",
            Self::SinglePoolElementOverrideLiquidSettingsCodec => {
                "singlePoolElementOverrideLiquidSettingsCodec"
            }
            Self::StructurePoolElementProjectionCodec => "structurePoolElementProjectionCodec",
            Self::CollectionContentsPredicateCodec => "collectionContentsPredicateCodec",
            Self::CollectionCountsEntryCodec => "collectionCountsEntryCodec",
            Self::CollectionCountsPredicateCodec => "collectionCountsPredicateCodec",
            Self::CollectionPredicateCodec => "collectionPredicateCodec",
        }
    }
}

fn dfu_codec_call(kind: RouteKind, m: &MethodRef) -> Option<DfuCodecCall> {
    if kind == RouteKind::Virtual {
        return match (m.owner.as_str(), m.name.as_str(), m.descriptor.as_str()) {
            (
                "net/minecraft/network/codec/StreamCodec",
                "apply",
                "(Lnet/minecraft/network/codec/StreamCodec$CodecOperation;)Lnet/minecraft/network/codec/StreamCodec;",
            ) => Some(DfuCodecCall::StreamCodecApply),
            (
                "net/minecraft/core/Registry" | "net/minecraft/core/DefaultedRegistry",
                "byNameCodec" | "holderByNameCodec",
                "()Lcom/mojang/serialization/Codec;",
            ) => Some(DfuCodecCall::RegistryByNameCodec {
                defaulted: m.owner == "net/minecraft/core/DefaultedRegistry",
                holder: m.name == "holderByNameCodec",
            }),
            _ => None,
        };
    }
    if kind != RouteKind::Static {
        return None;
    }
    match (m.owner.as_str(), m.name.as_str(), m.descriptor.as_str()) {
        (
            "net/minecraft/util/ExtraCodecs",
            "idResolverCodec",
            "(Lcom/mojang/serialization/Codec;Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::IdResolverCodec),
        (
            "net/minecraft/util/ExtraCodecs",
            "idResolverCodec",
            "(Ljava/util/function/ToIntFunction;Ljava/util/function/IntFunction;I)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::IdResolverCodecInt),
        (
            "net/minecraft/util/StringRepresentable",
            "fromValues",
            "(Ljava/util/function/Supplier;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::FromValues),
        (
            "net/minecraft/util/ExtraCodecs",
            "orCompressed",
            "(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::OrCompressed),
        ("net/minecraft/util/ExtraCodecs", "intRange", "(II)Lcom/mojang/serialization/Codec;") => {
            Some(DfuCodecCall::IntRange)
        }
        (
            "net/minecraft/util/valueproviders/IntProviders",
            "codec",
            "(II)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::IntProvidersCodec),
        (
            "net/minecraft/util/valueproviders/IntProviders",
            "validateCodec",
            "(IILcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::IntProvidersValidateCodec),
        ("net/minecraft/core/Vec3i", "offsetCodec", "(I)Lcom/mojang/serialization/Codec;") => {
            Some(DfuCodecCall::Vec3iOffsetCodec)
        }
        (
            "net/minecraft/util/ExtraCodecs",
            "nonEmptyList",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::NonEmptyList),
        (
            "net/minecraft/util/ExtraCodecs",
            "compactListCodec",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::CompactList),
        (
            "net/minecraft/resources/ResourceKey",
            "codec",
            "(Lnet/minecraft/resources/ResourceKey;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::ResourceKeyCodec),
        (
            "net/minecraft/resources/ResourceKey",
            "streamCodec",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;",
        ) => Some(DfuCodecCall::ResourceKeyStreamCodec),
        (
            "net/minecraft/tags/TagKey",
            "codec",
            "(Lnet/minecraft/resources/ResourceKey;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::TagKeyCodec),
        (
            "net/minecraft/tags/TagKey",
            "streamCodec",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;",
        ) => Some(DfuCodecCall::TagKeyStreamCodec),
        (
            "net/minecraft/tags/TagKey",
            "hashedCodec",
            "(Lnet/minecraft/resources/ResourceKey;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::HashedTagKeyCodec),
        (
            "net/minecraft/util/random/Weighted",
            "codec",
            "(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::WeightedFromMapCodec),
        (
            "net/minecraft/util/random/Weighted",
            "codec",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::WeightedFromCodec),
        (
            "net/minecraft/core/registries/codec/RegistryCodecs",
            "holderSet",
            "(Lnet/minecraft/resources/ResourceKey;)Lcom/mojang/serialization/Codec;"
            | "(Lnet/minecraft/resources/ResourceKey;Z)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::HolderSet {
            mode: HolderSetMode::RegistryFixed,
        }),
        (
            "net/minecraft/core/registries/codec/RegistryCodecs",
            "holderSet",
            "(Lnet/minecraft/resources/ResourceKey;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;"
            | "(Lnet/minecraft/resources/ResourceKey;Lcom/mojang/serialization/Codec;Z)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::HolderSet {
            mode: HolderSetMode::RegistryWithCodec,
        }),
        (
            "net/minecraft/core/registries/codec/HolderSetCodec",
            "create",
            "(Lnet/minecraft/resources/ResourceKey;Lcom/mojang/serialization/Codec;Z)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::HolderSet {
            mode: HolderSetMode::Create,
        }),
        (
            "net/minecraft/util/ByIdMap",
            "continuous",
            "(Ljava/util/function/ToIntFunction;[Ljava/lang/Object;Lnet/minecraft/util/ByIdMap$OutOfBoundsStrategy;)Ljava/util/function/IntFunction;",
        ) => Some(DfuCodecCall::ByIdMapContinuous),
        (
            "net/minecraft/network/codec/ByteBufCodecs",
            "list",
            "()Lnet/minecraft/network/codec/StreamCodec$CodecOperation;",
        ) => Some(DfuCodecCall::ByteBufList),
        (
            "net/minecraft/network/codec/ByteBufCodecs",
            "list",
            "(I)Lnet/minecraft/network/codec/StreamCodec$CodecOperation;",
        ) => Some(DfuCodecCall::ByteBufListBounded),
        (
            "net/minecraft/network/codec/ByteBufCodecs",
            "collection",
            "(Ljava/util/function/IntFunction;)Lnet/minecraft/network/codec/StreamCodec$CodecOperation;",
        ) => Some(DfuCodecCall::ByteBufCollectionOp),
        (
            "net/minecraft/network/codec/ByteBufCodecs",
            "collection",
            "(Ljava/util/function/IntFunction;I)Lnet/minecraft/network/codec/StreamCodec$CodecOperation;",
        ) => Some(DfuCodecCall::ByteBufCollectionBoundedOp),
        (
            "net/minecraft/network/codec/ByteBufCodecs",
            "fixedSizeList",
            "(I)Lnet/minecraft/network/codec/StreamCodec$CodecOperation;",
        ) => Some(DfuCodecCall::ByteBufFixedSizeList),
        (
            "net/minecraft/network/codec/ByteBufCodecs",
            "fixedSizeCollection",
            "(Ljava/util/function/IntFunction;I)Lnet/minecraft/network/codec/StreamCodec$CodecOperation;",
        ) => Some(DfuCodecCall::ByteBufFixedSizeCollectionOp),
        (
            "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement"
            | "net/minecraft/world/level/levelgen/structure/pools/LegacySinglePoolElement",
            "templateCodec",
            "()Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
        ) => Some(DfuCodecCall::SinglePoolElementTemplateCodec),
        (
            "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement"
            | "net/minecraft/world/level/levelgen/structure/pools/LegacySinglePoolElement",
            "processorsCodec",
            "()Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
        ) => Some(DfuCodecCall::SinglePoolElementProcessorsCodec),
        (
            "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement"
            | "net/minecraft/world/level/levelgen/structure/pools/LegacySinglePoolElement",
            "overrideLiquidSettingsCodec",
            "()Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
        ) => Some(DfuCodecCall::SinglePoolElementOverrideLiquidSettingsCodec),
        (
            "net/minecraft/world/level/levelgen/structure/pools/StructurePoolElement"
            | "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement"
            | "net/minecraft/world/level/levelgen/structure/pools/LegacySinglePoolElement"
            | "net/minecraft/world/level/levelgen/structure/pools/ListPoolElement"
            | "net/minecraft/world/level/levelgen/structure/pools/FeaturePoolElement",
            "projectionCodec",
            "()Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
        ) => Some(DfuCodecCall::StructurePoolElementProjectionCodec),
        (
            "net/minecraft/advancements/predicates/CollectionContentsPredicate",
            "codec",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::CollectionContentsPredicateCodec),
        (
            "net/minecraft/advancements/predicates/CollectionCountsPredicate$Entry",
            "codec",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::CollectionCountsEntryCodec),
        (
            "net/minecraft/advancements/predicates/CollectionCountsPredicate",
            "codec",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::CollectionCountsPredicateCodec),
        (
            "net/minecraft/advancements/predicates/CollectionPredicate",
            "codec",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => Some(DfuCodecCall::CollectionPredicateCodec),
        _ => None,
    }
}

fn dfu_static_codec(kind: RouteKind, m: &MethodRef) -> bool {
    kind == RouteKind::StaticField
        && matches!(
            (m.owner.as_str(), m.name.as_str(), m.descriptor.as_str()),
            (
                "net/minecraft/core/GlobalPos",
                "CODEC",
                "Lcom/mojang/serialization/Codec;"
            ) | (
                "net/minecraft/core/GlobalPos",
                "MAP_CODEC",
                "Lcom/mojang/serialization/MapCodec;"
            ) | (
                "net/fabricmc/fabric/api/transfer/v1/fluid/FluidVariant",
                "CODEC",
                "Lcom/mojang/serialization/Codec;"
            ) | (
                "net/minecraft/util/ExtraCodecs",
                "JSON" | "ARGB_COLOR_CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/client/color/item/ItemTintSources",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/world/item/crafting/Recipe$CommonInfo",
                "MAP_CODEC",
                "Lcom/mojang/serialization/MapCodec;",
            ) | (
                "net/minecraft/world/level/levelgen/GenerationStep$Decoration",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/world/item/crafting/Ingredient",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/world/level/biome/MobSpawnSettings$SpawnerData",
                "CODEC",
                "Lcom/mojang/serialization/MapCodec;",
            ) | (
                "net/minecraft/client/renderer/block/dispatch/Variant"
                    | "net/minecraft/client/renderer/block/dispatch/Variant$SimpleModelState"
                    | "net/minecraft/client/renderer/item/CuboidItemModelWrapper$Unbaked",
                "MAP_CODEC",
                "Lcom/mojang/serialization/MapCodec;",
            ) | (
                "net/minecraft/world/attribute/EnvironmentAttributeMap",
                "CODEC_ONLY_POSITIONAL",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/world/item/ItemStackTemplate",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/network/chat/ComponentSerialization",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/util/valueproviders/IntProviders",
                "CODEC" | "NON_NEGATIVE_CODEC" | "POSITIVE_CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/core/Vec3i",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement",
                "TEMPLATE_CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                // DyeColor.<clinit> at 630..638 stores fromEnum(values).
                "net/minecraft/core/Direction"
                    | "net/minecraft/world/item/DyeColor"
                    | "net/minecraft/world/level/levelgen/structure/pools/StructureTemplatePool$Projection",
                "CODEC",
                "Lnet/minecraft/util/StringRepresentable$EnumCodec;",
            ) | (
                "net/minecraft/world/level/levelgen/structure/templatesystem/LiquidSettings",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/core/component/DataComponentType",
                "CODEC" | "PERSISTENT_CODEC" | "VALUE_MAP_CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/core/component/DataComponentExactPredicate",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/core/component/predicates/DataComponentPredicate$Type",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/core/component/predicates/DataComponentPredicate",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/advancements/predicates/DataComponentMatchers",
                "CODEC",
                "Lcom/mojang/serialization/MapCodec;",
            ) | (
                "net/minecraft/advancements/predicates/MinMaxBounds$Ints",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/advancements/predicates/ItemPredicate",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/world/effect/MobEffect",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ) | (
                "net/minecraft/world/effect/MobEffectInstance",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            )
        )
}

/// What a route's model keeps of its arguments: listeners, consumers, deferred
/// work, attachment handlers and IMC suppliers outlive their last Java
/// reference once they are registered. `unregister` gives the target back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keeps {
    None,
    Argument(usize),
    /// The argument, when the model accepted the call: `InterModComms.sendTo`
    /// keeps its supplier only when it answers `true`.
    Accepted(usize),
    /// A registration returning a holder also retains the registered product.
    RegisteredProduct(usize),
    /// Invalidate a previous root when a codec setter only counted.
    BuilderCodec,
    Release(usize),
    /// A builder keeps one handler of each `role`. The argument is pinned, and
    /// the handler the same builder kept before this call is released: the
    /// model no longer holds it.
    Replace {
        argument: usize,
        role: &'static str,
    },
}

/// The classes whose attachment builders keep a handler a mod passed in.
const ATTACHMENT_TYPE: &str = "net/neoforged/neoforge/attachment/AttachmentType";
const ATTACHMENT_BUILDER: &str = "net/neoforged/neoforge/attachment/AttachmentType$Builder";

impl Keeps {
    fn new(kind: RouteKind, m: &MethodRef, params: &[String]) -> Self {
        if kind == RouteKind::Virtual
            && crate::runtime::ContentBuilderEvent::is_codec_setter(m)
        {
            return Self::BuilderCodec;
        }
        match (
            kind,
            m.owner.as_str(),
            m.name.as_str(),
            m.descriptor.as_str(),
        ) {
            (
                RouteKind::Static,
                "net/minecraft/core/Registry",
                "registerForHolder",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;"
                | "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
            ) => return Self::RegisteredProduct(2),
            (
                RouteKind::Virtual,
                "net/minecraft/core/MappedRegistry" | "net/minecraft/core/DefaultedMappedRegistry",
                "register",
                "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;Lnet/minecraft/core/RegistrationInfo;)Lnet/minecraft/core/Holder$Reference;",
            ) => return Self::RegisteredProduct(1),
            // The item model id mappers hold the codec a mod registered.
            (
                RouteKind::Virtual,
                "net/minecraft/util/ExtraCodecs$LateBoundIdMapper",
                "put",
                "(Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;",
            ) => return Self::Argument(1),
            _ => {}
        }
        let reference = |i: usize| params.get(i).is_some_and(|p| p.starts_with('L'));
        let last = params.len().checked_sub(1);
        let bus = matches!(
            m.owner.as_str(),
            "net/neoforged/bus/api/IEventBus"
                | "net/neoforged/bus/EventBus"
                | "net/minecraftforge/eventbus/api/IEventBus"
        );
        if kind == RouteKind::Virtual && bus {
            return match (m.name.as_str(), params.len()) {
                ("addListener", 1) if reference(0) => Self::Argument(0),
                ("addListener", 2) if reference(1) => Self::Argument(1),
                ("register", 1) if reference(0) => Self::Argument(0),
                ("unregister", 1) if reference(0) => Self::Release(0),
                ("enqueueWork", 1) if reference(0) => Self::Argument(0),
                _ => Self::None,
            };
        }
        // Work a lifecycle event queues. The host runs it at the next stage.
        if kind == RouteKind::Virtual
            && m.name == "enqueueWork"
            && m.owner.starts_with("net/neoforged/fml/event/lifecycle/")
            && let Some(last) = last
            && reference(last)
        {
            return Self::Argument(last);
        }
        // A `DeferredRegister` entry's supplier. The host records it; a loader
        // that runs mod bytecode may run it later.
        if kind == RouteKind::Virtual
            && m.owner == "net/neoforged/neoforge/registries/DeferredRegister"
            && m.name == "register"
            && let Some(last) = last
            && params[last].starts_with("Ljava/util/function/")
        {
            return Self::Argument(last);
        }
        // Every Fabric API event registers its listener through one `register`: the
        // listener alone, or `register(Identifier phase, T listener)` (Fabric's `Event`),
        // whose listener the real event keeps in that phase's array just the same.
        let fabric_event = m.owner.starts_with("net/fabricmc/fabric/api/")
            || m.owner == "net/fabricmc/fabric/impl/base/event/ArrayBackedEvent";
        if fabric_event && m.name == "register" {
            match params {
                [listener] if listener.starts_with('L') => return Self::Argument(0),
                [phase, listener]
                    if phase == "Lnet/minecraft/resources/Identifier;"
                        && listener.starts_with('L') =>
                {
                    return Self::Argument(1);
                }
                _ => {}
            }
        }
        if let Some(last) = last
            && kind == RouteKind::Static
            && m.owner == "net/neoforged/fml/InterModComms"
            && matches!(m.name.as_str(), "send" | "sendTo")
            && params[last] == "Ljava/util/function/Supplier;"
        {
            return Self::Accepted(last);
        }
        // A NeoForge attachment type keeps its default supplier and, through
        // the builder, the handlers a mod gives it. A holder's `getData`,
        // `hasData` or `removeData` keeps nothing: its argument is the type.
        // Fabric declarations keep only a codec label. The JVM references
        // for a verified builder and registration live on their carriers
        // (fabric_attachment.rs), outside the callback retain table.
        let function = |i: usize| {
            params
                .get(i)
                .is_some_and(|p| p.starts_with("Ljava/util/function/"))
        };
        if kind == RouteKind::Static
            && m.owner == ATTACHMENT_TYPE
            && params.len() == 1
            && function(0)
            && matches!(m.name.as_str(), "builder" | "serializable")
        {
            return Self::Argument(0);
        }
        if kind == RouteKind::Virtual && m.owner == ATTACHMENT_BUILDER {
            let is = |i: usize, ty: &str| params.get(i).is_some_and(|p| p == ty);
            let handler = match (m.name.as_str(), params.len()) {
                ("serialize", 2)
                    if is(0, "Lcom/mojang/serialization/MapCodec;")
                        && is(1, "Ljava/util/function/Predicate;") =>
                {
                    Some((1, "predicate"))
                }
                ("copyHandler", 1) => Some((0, "copyHandler")),
                ("sync", 1) => Some((0, "sync")),
                ("sync", 2)
                    if is(0, "Ljava/util/function/BiPredicate;")
                        && params[1].starts_with("Lnet/minecraft/network/codec/StreamCodec") =>
                {
                    Some((1, "sync"))
                }
                _ => None,
            };
            return handler.map_or(Self::None, |(argument, role)| Self::Replace {
                argument,
                role,
            });
        }
        Self::None
    }
}

/// A route's indices in H4's model table.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Models {
    /// The member's own model route. A member H4 cannot bind has none, and the
    /// model path refuses it.
    pub(super) model: Option<i32>,
    /// The index of the route's interface member (see `Route::interface_member`)
    /// in the model table: the call the interpreter makes for a receiver of that kind.
    pub(super) interface: Option<i32>,
}

/// The parameter and result types of a member, or why its descriptor is not one.
///
/// This is every fallible step of building a [`Route`], and a pure function of the kind and the
/// descriptor. [`Routes`] runs it for every row when the row enters the table, so building the
/// route later, at its first call, cannot fail (see [`Routes::get`]).
fn shape(kind: RouteKind, desc: &str) -> Result<(Vec<String>, String), String> {
    crate::hotspot::facts::validate_member_descriptor(
        matches!(kind, RouteKind::StaticField | RouteKind::InstanceField),
        desc,
    )
}

/// The vanilla `Commands` builder a route is, by member: see [`Route::brigadier_builder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BrigadierBuilder {
    /// `Commands.literal(String)`: `LiteralArgumentBuilder.literal(name)`.
    Literal,
    /// `Commands.argument(String, ArgumentType)`: `RequiredArgumentBuilder.argument(name, type)`.
    Argument,
}

impl BrigadierBuilder {
    fn of(kind: RouteKind, member: &MethodRef) -> Option<Self> {
        if kind != RouteKind::Static || member.owner != "net/minecraft/commands/Commands" {
            return None;
        }
        match (member.name.as_str(), member.descriptor.as_str()) {
            (
                "literal",
                "(Ljava/lang/String;)Lcom/mojang/brigadier/builder/LiteralArgumentBuilder;",
            ) => Some(Self::Literal),
            (
                "argument",
                "(Ljava/lang/String;Lcom/mojang/brigadier/arguments/ArgumentType;)Lcom/mojang/brigadier/builder/RequiredArgumentBuilder;",
            ) => Some(Self::Argument),
            _ => None,
        }
    }

    /// Brigadier's own static factory vanilla's member calls: `(class, name, descriptor)`.
    pub(crate) const fn factory(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Literal => (
                "com/mojang/brigadier/builder/LiteralArgumentBuilder",
                "literal",
                "(Ljava/lang/String;)Lcom/mojang/brigadier/builder/LiteralArgumentBuilder;",
            ),
            Self::Argument => (
                "com/mojang/brigadier/builder/RequiredArgumentBuilder",
                "argument",
                "(Ljava/lang/String;Lcom/mojang/brigadier/arguments/ArgumentType;)Lcom/mojang/brigadier/builder/RequiredArgumentBuilder;",
            ),
        }
    }

    /// How many arguments the call takes.
    pub(crate) const fn arity(self) -> i32 {
        match self {
            Self::Literal => 1,
            Self::Argument => 2,
        }
    }
}

const LOADER_API: &str = "net/fabricmc/loader/api/FabricLoader";

/// `FabricLoaderImpl`'s implementation of a method Fabric Loader 0.20.1's `FabricLoader` interface
/// declares. The class is final and its one instance is the loader, so the two members are one
/// call. The host names it by the interface.
fn loader_api_method(member: &MethodRef) -> bool {
    member.owner == crate::hotspot::loader::exact::LOADER_IMPL
        && matches!(
            (member.name.as_str(), member.descriptor.as_str()),
            (
                "getEntrypoints" | "getEntrypointContainers",
                "(Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;"
            ) | (
                "invokeEntrypoints",
                "(Ljava/lang/String;Ljava/lang/Class;Ljava/util/function/Consumer;)V"
            ) | ("getObjectShare", "()Lnet/fabricmc/loader/api/ObjectShare;")
                | (
                    "getMappingResolver",
                    "()Lnet/fabricmc/loader/api/MappingResolver;"
                )
                | (
                    "getModContainer",
                    "(Ljava/lang/String;)Ljava/util/Optional;"
                )
                | ("getAllMods", "()Ljava/util/Collection;")
                | ("isModLoaded", "(Ljava/lang/String;)Z")
                | ("isDevelopmentEnvironment", "()Z")
                | ("getEnvironmentType", "()Lnet/fabricmc/api/EnvType;")
                | ("getRawGameVersion", "()Ljava/lang/String;")
                | ("getGameInstance", "()Ljava/lang/Object;")
                | ("getGameDir" | "getConfigDir", "()Ljava/nio/file/Path;")
                | (
                    "getGameDirectory" | "getConfigDirectory",
                    "()Ljava/io/File;"
                )
                | ("getLaunchArguments", "(Z)[Ljava/lang/String;")
        )
}

impl Route {
    pub(super) fn simple_registry_insertion(&self) -> bool {
        self.registration_key.is_some()
            || (self.kind == RouteKind::Static
                && self.member.owner == "net/minecraft/core/Registry"
                && self.member.name == "registerForHolder"
                && matches!(
                    self.member.descriptor.as_str(),
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;"
                        | "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;"
                ))
    }

    pub(super) fn simple_registry_factory(&self) -> bool {
        self.kind == RouteKind::Static
            && self.member.owner == "net/minecraft/core/registries/BuiltInRegistries"
            && self.member.name == "registerSimple"
            && self.member.descriptor
                == "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/registries/BuiltInRegistries$RegistryBootstrap;)Lnet/minecraft/core/Registry;"
    }

    pub(super) fn command_permission_factory(&self) -> bool {
        self.member.name == "hasPermission"
            && self.member.owner == "net/minecraft/commands/Commands"
    }

    fn new(mut spec: RouteSpec) -> Result<Self, String> {
        if spec.kind == RouteKind::Virtual && loader_api_method(&spec.member) {
            spec.member.owner = LOADER_API.into();
        }
        let desc = &spec.member.descriptor;
        let (params, result) = shape(spec.kind, desc)?;
        Ok(Self {
            direct: Direct::new(spec.kind, &spec.member),
            food_declaration: false,
            shape_union: spec.kind == RouteKind::Static
                && spec.member.owner == "net/minecraft/world/phys/shapes/Shapes"
                && spec.member.name == "or"
                && desc
                    == "(Lnet/minecraft/world/phys/shapes/VoxelShape;[Lnet/minecraft/world/phys/shapes/VoxelShape;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
            config_model: spec.member.owner == "net/neoforged/neoforge/common/ModConfigSpec"
                || spec
                    .member
                    .owner
                    .starts_with("net/neoforged/neoforge/common/ModConfigSpec$")
                || (spec.member.owner == "net/neoforged/fml/ModContainer"
                    && spec.member.name == "registerConfig")
                || matches!(
                    spec.member.owner.as_str(),
                    "net/minecraft/core/Vec3i"
                        | "net/minecraft/core/BlockPos"
                        | "net/minecraft/core/BlockPos$MutableBlockPos"
                        | "net/minecraft/world/item/crafting/Recipe$CommonInfo"
                ),
            neoforge_listener: spec.kind == RouteKind::Virtual
                && matches!(
                    spec.member.owner.as_str(),
                    "net/neoforged/bus/api/IEventBus" | "net/neoforged/bus/EventBus"
                )
                && matches!(
                    spec.member.name.as_str(),
                    "addListener" | "register" | "unregister"
                ),
            imc_read: spec.kind == RouteKind::Static
                && spec.member.owner == "net/neoforged/fml/InterModComms"
                && spec.member.name == "getMessages"
                && matches!(
                    desc.as_str(),
                    "(Ljava/lang/String;)Ljava/util/stream/Stream;"
                        | "(Ljava/lang/String;Ljava/util/function/Predicate;)Ljava/util/stream/Stream;"
                ),
            configure_spec: spec.kind == RouteKind::Virtual
                && spec.member.owner == "net/neoforged/neoforge/common/ModConfigSpec$Builder"
                && spec.member.name == "configure"
                && desc == "(Ljava/util/function/Function;)Lorg/apache/commons/lang3/tuple/Pair;",
            dfu_codec_call: dfu_codec_call(spec.kind, &spec.member),
            dfu_static_codec: dfu_static_codec(spec.kind, &spec.member),
            brigadier_builder: BrigadierBuilder::of(spec.kind, &spec.member),
            keeps: Keeps::new(spec.kind, &spec.member, &params),
            has_array_param: params.iter().any(|p| p.starts_with('[')),
            is_constructor: spec.member.name == "<init>",
            models: OnceLock::new(),
            interface_member: (spec.kind == RouteKind::Virtual)
                .then(|| event_interface(&spec.member))
                .flatten(),
            registration_key: if spec.kind == RouteKind::Static
                && spec.member.owner == "net/minecraft/core/Registry"
                && spec.member.name == "register"
            {
                match desc.as_str() {
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;" => {
                        Some(HostKind::Identifier)
                    }
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;" => {
                        Some(HostKind::ResourceKey)
                    }
                    _ => None,
                }
            } else {
                None
            },
            stored_string: stored_string(spec.kind, &spec.member),
            stored_double: stored_double(spec.kind, &spec.member),
            interned_string: interned_string(spec.kind, &spec.member),
            kind: spec.kind,
            member: spec.member,
            result_code: result.as_bytes()[0],
            param_codes: params.iter().map(|p| p.as_bytes()[0]).collect(),
            params,
            result: result.into(),
        })
    }

    /// This route's model routes, bound into `models` (the model session's own
    /// table) the first time a call asks. Reads bind as field reads: a write has
    /// no model route yet. `interface` tells whether a shim class is an interface.
    ///
    /// A table bound eagerly gave every route the same indices' meaning: the
    /// member and access are the same, and `ModelRoutes::bind` reads nothing else,
    /// so binding at first use answers as binding at install did.
    pub(super) fn models(
        &self,
        models: &mut ModelRoutes,
        interface: impl Fn(&str) -> bool,
    ) -> Models {
        if let Some(bound) = self.models.get() {
            return *bound;
        }
        let access = match self.kind {
            RouteKind::Static => Access::Static,
            RouteKind::Virtual if self.member.name == "<init>" => Access::Constructor,
            RouteKind::Virtual if interface(&self.member.owner) => Access::Interface,
            RouteKind::Virtual => Access::Virtual,
            RouteKind::StaticField => Access::GetStatic,
            RouteKind::InstanceField => Access::GetField,
        };
        let bind = |models: &mut ModelRoutes, member: &MethodRef| {
            models
                .bind(access, member.clone())
                .ok()
                .map(|id| id.index())
        };
        let bound = Models {
            model: bind(models, &self.member),
            interface: self
                .interface_member
                .as_ref()
                .and_then(|(_, member)| bind(models, member)),
        };
        *self.models.get_or_init(|| bound)
    }

    pub(super) fn reference_result(&self) -> bool {
        matches!(self.result_code, b'L' | b'[')
    }

    pub(super) fn host_member(&self, receiver: Option<&Value>) -> &MethodRef {
        match (&self.interface_member, receiver) {
            (Some((kind, member)), Some(Value::Host(handle))) if handle.kind() == *kind => member,
            _ => &self.member,
        }
    }

    fn returned_object_key_kind(answer: &Value, args: &[Value]) -> Option<HostKind> {
        match (answer, args) {
            (
                Value::Host(answer),
                [Value::Host(registry), Value::Host(id), Value::Host(object)],
            ) if registry.kind() == HostKind::Registry && answer.origin() == object.origin() => {
                Some(id.kind())
            }
            _ => None,
        }
    }

    /// Keep the counted-call and declaration-omission exceptions exact.
    pub(super) fn returns_registered_object(&self, answer: &Value, args: &[Value]) -> bool {
        self.registration_key
            .is_some_and(|kind| Self::returned_object_key_kind(answer, args) == Some(kind))
    }

    /// Both kinds are Java Identifiers. Only a completed Identifier overload
    /// needs a new key carrier, after dispatch has handled any counted calls.
    pub(super) fn returns_object_for_identifier(&self, answer: &Value, args: &[Value]) -> bool {
        self.registration_key == Some(HostKind::Identifier)
            && matches!(
                Self::returned_object_key_kind(answer, args),
                Some(HostKind::Identifier | HostKind::FabricStaticIdentifier)
            )
    }
}

fn event_interface(member: &MethodRef) -> Option<(HostKind, MethodRef)> {
    let (kind, owner) = match (
        member.owner.as_str(),
        member.name.as_str(),
        member.descriptor.as_str(),
    ) {
        (
            "net/fabricmc/fabric/impl/base/event/ArrayBackedEvent",
            "register",
            "(Ljava/lang/Object;)V" | "(Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)V",
        )
        | (
            "net/fabricmc/fabric/impl/base/event/ArrayBackedEvent",
            "invoker",
            "()Ljava/lang/Object;",
        ) => (HostKind::FabricEvent, "net/fabricmc/fabric/api/event/Event"),
        ("net/neoforged/bus/EventBus", "addListener" | "register" | "unregister", _) => {
            (HostKind::NeoForgeBus, "net/neoforged/bus/api/IEventBus")
        }
        _ => return None,
    };
    Some((
        kind,
        MethodRef {
            owner: owner.into(),
            ..member.clone()
        },
    ))
}

/// These exact operand shapes are owned by StdHost. Other shapes keep the
/// runtime model path, including receiver types that a mod could override.
#[derive(Clone, Debug)]
pub(super) enum Direct {
    None,
    Coordinate,
    RegistryContains,
    ForgePost,
    ListSize,
    LevelTime,
}

impl Direct {
    fn new(kind: RouteKind, m: &MethodRef) -> Self {
        if kind != RouteKind::Virtual {
            return Self::None;
        }
        match (m.owner.as_str(), m.name.as_str(), m.descriptor.as_str()) {
            (
                "net/minecraft/core/BlockPos" | "net/minecraft/core/Vec3i",
                "getX" | "getY" | "getZ",
                "()I",
            ) => Self::Coordinate,
            (
                "net/minecraft/core/Registry",
                "containsKey",
                "(Lnet/minecraft/resources/Identifier;)Z",
            ) => Self::RegistryContains,
            (
                "net/minecraftforge/eventbus/api/IEventBus",
                "post",
                "(Lnet/minecraftforge/eventbus/api/Event;)Z",
            ) => Self::ForgePost,
            ("java/util/List" | "java/util/Collection", "size", "()I") => Self::ListSize,
            (
                "net/minecraft/server/level/ServerLevel"
                | "net/minecraft/world/level/Level"
                | "net/minecraft/world/level/LevelAccessor",
                "getGameTime" | "getDayTime",
                "()J",
            ) => Self::LevelTime,
            _ => Self::None,
        }
    }

    pub(super) fn accepts(&self, receiver: &Value, args: &[Value]) -> bool {
        match (self, receiver, args) {
            (Self::Coordinate, Value::Host(pos), []) => {
                pos.kind() == HostKind::GameValue && pos.key().starts_with("block-pos/")
            }
            (Self::RegistryContains, Value::Host(registry), [Value::Host(key)]) => {
                registry.kind() == HostKind::Registry && key.kind() == HostKind::Identifier
            }
            (Self::ForgePost, Value::Ref(Some(bus)), [Value::Host(event)]) => {
                bus == "net/minecraftforge/eventbus/api/IEventBus"
                    && event.kind() == HostKind::PostedEvent
            }
            (Self::ListSize, Value::Host(list), []) => {
                list.kind() == HostKind::Collection
                    && list.class() == Some("java/util/Collections$SingletonList")
            }
            (Self::LevelTime, Value::Host(level), []) => level.kind() == HostKind::GameLevel,
            _ => false,
        }
    }
}

/// Two-level chunk size for lazily allocated [`Route`] slots over [`Facts`].
/// 256 slots per chunk turns H3's ~169k rows (~6.5 MiB eager) into ~663 chunk
/// pointers (~10.6 KiB empty), allocating only chunks whose routes are called.
const CHUNK_SHIFT: usize = 8;
const CHUNK_SIZE: usize = 1 << CHUNK_SHIFT;

struct ExtraRow {
    kind: RouteKind,
    member: Box<MethodRef>,
    /// The route, built the first time its ID is read.
    route: OnceLock<Arc<Route>>,
}

/// The first row for each `(kind, owner, name, descriptor)`, keyed by a hash of that text. A
/// hit is checked against the row's own text, so a collision can never answer the wrong row;
/// a colliding member lands in `overflow`. The text itself is not copied: the rows hold it.
#[derive(Default)]
struct MemberIndex {
    /// Tests only: every key hashes alike, so every lookup goes through `overflow`.
    #[cfg(test)]
    collide: bool,
    hasher: RandomState,
    first: HashMap<u64, i32, BuildHasherDefault<Prehashed>>,
    overflow: Vec<(u64, i32)>,
}

/// The index's keys are already hashes.
#[derive(Default)]
struct Prehashed(u64);

impl Hasher for Prehashed {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 << 8) | u64::from(b);
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = value;
    }
}

#[inline]
fn kind_of(field: bool, is_static: bool) -> RouteKind {
    match (field, is_static) {
        (false, false) => RouteKind::Virtual,
        (false, true) => RouteKind::Static,
        (true, false) => RouteKind::InstanceField,
        (true, true) => RouteKind::StaticField,
    }
}

#[inline]
fn kind_flags(kind: RouteKind) -> (bool, bool) {
    match kind {
        RouteKind::Virtual => (false, false),
        RouteKind::Static => (false, true),
        RouteKind::InstanceField => (true, false),
        RouteKind::StaticField => (true, true),
    }
}

type RouteChunk = OnceLock<Box<[OnceLock<Option<Arc<Route>>>]>>;

#[derive(Default)]
pub(super) struct Routes {
    facts: Arc<Facts>,
    /// Number of rows backed directly by `facts.try_member(0..fact_len)`.
    fact_len: usize,
    /// Two-level sparse cache of lazily-built [`Route`]s for `0..fact_len`.
    fact_chunks: Vec<RouteChunk>,
    /// Lazily-built member index used only when `facts` has no pre-built mmap hash table.
    owned_fact_index: OnceLock<MemberIndex>,
    #[cfg(test)]
    collide_facts: bool,
    /// Rows added via `from_table` or `link()`, indexed at `fact_len + i`.
    extra_rows: Vec<ExtraRow>,
    extra_by_member: MemberIndex,
}

impl Routes {
    /// The table of a session's facts: row `i` is `facts.try_member(i)`, as the shim generator
    /// numbered them. Every row is validated here (or pre-validated when written to the
    /// checksum-verified mmap'd `facts.bin` cache); only the route each row builds waits for its
    /// first call.
    pub(super) fn from_facts(facts: Arc<Facts>) -> Result<Self, String> {
        let count = facts.member_count();
        if count > 0 {
            i32::try_from(count - 1).map_err(|e| e.to_string())?;
        }
        if !facts.is_routes_validated() {
            // A descriptor's shape depends on nothing else, so each distinct interned descriptor is
            // checked once per kind (bit 1 = method, bit 2 = field). The first failing row is still
            // the one reported: a failure is never remembered.
            let mut checked = vec![0u8; facts.string_count()];
            for i in 0..count {
                let m = facts
                    .try_member(i)
                    .ok_or_else(|| format!("corrupted facts member row {i}"))?;
                let kind = kind_of(m.field, m.is_static);
                let bit = if matches!(kind, RouteKind::Static | RouteKind::Virtual) {
                    1u8
                } else {
                    2u8
                };
                let slot = checked
                    .get_mut(m.desc_id as usize)
                    .ok_or_else(|| format!("corrupted facts descriptor id {}", m.desc_id))?;
                if *slot & bit == 0 {
                    shape(kind, m.desc)?;
                    *slot |= bit;
                }
            }
        }
        let num_chunks = count.div_ceil(CHUNK_SIZE);
        let mut fact_chunks = Vec::with_capacity(num_chunks);
        fact_chunks.resize_with(num_chunks, OnceLock::new);
        Ok(Self {
            facts,
            fact_len: count,
            fact_chunks,
            owned_fact_index: OnceLock::new(),
            #[cfg(test)]
            collide_facts: false,
            extra_rows: Vec::new(),
            extra_by_member: MemberIndex::default(),
        })
    }

    /// A replacement route table cannot prove the pinned stubs still route by declaration.
    pub(super) fn uses_facts(&self, facts: &Arc<Facts>) -> bool {
        Arc::ptr_eq(&self.facts, facts)
    }

    pub(super) fn from_table(table: impl IntoIterator<Item = RouteSpec>) -> Result<Self, String> {
        let mut routes = Self::default();
        for spec in table {
            routes.append(spec)?;
        }
        Ok(routes)
    }

    /// The route with this ID, built on its first read. Only [`super::member_gate`] can construct
    /// [`super::member_gate::GateToken`], so no other production module can read a [`Route`] out
    /// of the table without passing through the gate.
    pub(super) fn get_gated(
        &self,
        id: i32,
        _gate: super::member_gate::GateToken,
    ) -> Option<&Arc<Route>> {
        self.get_inner(id)
    }

    #[cfg(test)]
    pub(super) fn get(&self, id: i32) -> Option<&Arc<Route>> {
        self.get_inner(id)
    }

    fn get_inner(&self, id: i32) -> Option<&Arc<Route>> {
        if id < 0 {
            return None;
        }
        let idx = id as usize;
        if idx < self.fact_len {
            let chunk = self.fact_chunks[idx >> CHUNK_SHIFT].get_or_init(|| {
                let len = (self.fact_len - ((idx >> CHUNK_SHIFT) << CHUNK_SHIFT)).min(CHUNK_SIZE);
                (0..len)
                    .map(|_| OnceLock::new())
                    .collect::<Vec<_>>()
                    .into_boxed_slice()
            });
            let slot = &chunk[idx & (CHUNK_SIZE - 1)];
            return slot
                .get_or_init(|| {
                    let m = self.facts.try_member(idx)?;
                    let spec = RouteSpec {
                        kind: kind_of(m.field, m.is_static),
                        member: MethodRef {
                            owner: m.owner.into(),
                            name: m.name.into(),
                            descriptor: m.desc.into(),
                        },
                    };
                    let mut route = Route::new(spec).ok()?;
                    route.food_declaration = matches!((route.kind, m.owner, m.name),
                        (RouteKind::Virtual, "net/minecraft/world/food/FoodProperties$Builder"
                           | "net/minecraft/world/item/component/Consumable$Builder", _)
                        | (RouteKind::Virtual, "net/minecraft/world/item/Item$Properties", "food" | "attributes" | "component")
                        | (RouteKind::Virtual, "net/minecraft/world/effect/MobEffectInstance"
                           | "net/minecraft/world/item/consume_effects/ApplyStatusEffectsConsumeEffect", "<init>")
                        | (RouteKind::Static, "net/minecraft/world/item/component/Consumables", "defaultFood" | "defaultDrink")
                    ) && self.facts.pinned_fabric_surface();
                    Some(Arc::new(route))
                })
                .as_ref();
        }
        let extra = self.extra_rows.get(idx - self.fact_len)?;
        Some(extra.route.get_or_init(|| {
            let spec = RouteSpec {
                kind: extra.kind,
                member: (*extra.member).clone(),
            };
            Arc::new(Route::new(spec).expect("a row's descriptor is validated when it is added"))
        }))
    }

    /// Metadata-only helpers: none of these return a [`Route`] or dispatch a call.
    pub(super) fn kind(&self, id: i32) -> Option<RouteKind> {
        self.get_inner(id).map(|r| r.kind)
    }

    pub(super) fn spec(&self, id: i32) -> Option<(RouteKind, MethodRef)> {
        self.get_inner(id).map(|r| (r.kind, r.member.clone()))
    }

    pub(super) fn is_constructor(&self, id: i32) -> bool {
        self.get_inner(id).is_some_and(|r| r.is_constructor)
    }

    pub(super) fn is_schema_flag(&self, id: i32) -> bool {
        self.get_inner(id).is_some_and(|r| {
            r.kind == RouteKind::StaticField
                && r.member.name == crate::runtime::SCHEMA_FLAG
                && r.member.owner == crate::runtime::SCHEMA_FLAG_OWNER
                && r.member.descriptor == "Z"
        })
    }

    pub(super) fn member_text(&self, id: i32) -> String {
        self.get_inner(id).map_or_else(
            || format!("route {id}"),
            |r| {
                let r = &r.member;
                format!("{}#{}{}", r.owner, r.name, r.descriptor)
            },
        )
    }

    pub(super) fn params_and_member(&self, id: i32) -> Option<(MethodRef, Vec<String>)> {
        self.get_inner(id)
            .map(|r| (r.member.clone(), r.params.clone()))
    }

    /// How many routes the table holds.
    pub(super) fn len(&self) -> usize {
        self.fact_len + self.extra_rows.len()
    }

    fn next_id(&self) -> Result<i32, String> {
        i32::try_from(self.len()).map_err(|e| e.to_string())
    }

    fn fact_index(&self) -> &MemberIndex {
        self.owned_fact_index.get_or_init(|| {
            let mut idx = MemberIndex::with_capacity(self.fact_len);
            #[cfg(test)]
            {
                idx.collide = self.collide_facts;
            }
            for i in 0..self.fact_len {
                let Some(m) = self.facts.try_member(i) else {
                    continue;
                };
                let kind = kind_of(m.field, m.is_static);
                let hash = idx.hash(kind, m.owner, m.name, m.desc);
                if self
                    .find_in_fact_index(&idx, hash, kind, m.owner, m.name, m.desc)
                    .is_some()
                {
                    continue;
                }
                let id = i as i32;
                match idx.first.entry(hash) {
                    std::collections::hash_map::Entry::Occupied(_) => {
                        idx.overflow.push((hash, id));
                    }
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(id);
                    }
                }
            }
            idx
        })
    }

    fn find_in_fact_index(
        &self,
        idx: &MemberIndex,
        hash: u64,
        kind: RouteKind,
        owner: &str,
        name: &str,
        desc: &str,
    ) -> Option<i32> {
        let matches = |id: i32| {
            let Some(m) = self.facts.try_member(id as usize) else {
                return false;
            };
            kind_of(m.field, m.is_static) == kind
                && (m.owner, m.name, m.desc) == (owner, name, desc)
        };
        let first = *idx.first.get(&hash)?;
        if matches(first) {
            return Some(first);
        }
        idx.overflow
            .iter()
            .find(|(h, id)| *h == hash && matches(*id))
            .map(|(_, id)| *id)
    }

    fn find_in_extra(
        &self,
        hash: u64,
        kind: RouteKind,
        owner: &str,
        name: &str,
        desc: &str,
    ) -> Option<i32> {
        let matches = |id: i32| {
            let row = &self.extra_rows[id as usize - self.fact_len];
            row.kind == kind
                && (
                    row.member.owner.as_str(),
                    row.member.name.as_str(),
                    row.member.descriptor.as_str(),
                ) == (owner, name, desc)
        };
        let first = *self.extra_by_member.first.get(&hash)?;
        if matches(first) {
            return Some(first);
        }
        self.extra_by_member
            .overflow
            .iter()
            .find(|(h, id)| *h == hash && matches(*id))
            .map(|(_, id)| *id)
    }

    fn lookup(&self, kind: RouteKind, owner: &str, name: &str, desc: &str) -> Option<i32> {
        if self.fact_len > 0 {
            let use_mapped = {
                #[cfg(test)]
                {
                    !self.collide_facts && self.facts.has_member_hash()
                }
                #[cfg(not(test))]
                {
                    self.facts.has_member_hash()
                }
            };
            if use_mapped {
                let (field, is_static) = kind_flags(kind);
                if let Some(id) = self
                    .facts
                    .lookup_member(field, is_static, owner, name, desc)
                {
                    return Some(id as i32);
                }
            } else {
                let idx = self.fact_index();
                let hash = idx.hash(kind, owner, name, desc);
                if let Some(id) = self.find_in_fact_index(idx, hash, kind, owner, name, desc) {
                    return Some(id);
                }
            }
        }
        if !self.extra_rows.is_empty() {
            let hash = self.extra_by_member.hash(kind, owner, name, desc);
            if let Some(id) = self.find_in_extra(hash, kind, owner, name, desc) {
                return Some(id);
            }
        }
        None
    }

    fn append(&mut self, spec: RouteSpec) -> Result<i32, String> {
        let id = self.next_id()?;
        shape(spec.kind, &spec.member.descriptor)?;
        let kind = spec.kind;
        self.extra_rows.push(ExtraRow {
            kind,
            member: Box::new(spec.member),
            route: OnceLock::new(),
        });
        let row = self.extra_rows.last().unwrap();
        let (owner, name, desc) = (
            row.member.owner.as_str(),
            row.member.name.as_str(),
            row.member.descriptor.as_str(),
        );
        let hash = self.extra_by_member.hash(kind, owner, name, desc);
        if self.find_in_extra(hash, kind, owner, name, desc).is_some() {
            return Ok(id);
        }
        match self.extra_by_member.first.entry(hash) {
            std::collections::hash_map::Entry::Occupied(_) => {
                self.extra_by_member.overflow.push((hash, id));
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(id);
            }
        }
        Ok(id)
    }

    pub(super) fn link(&mut self, spec: RouteSpec) -> Result<i32, String> {
        let m = &spec.member;
        if let Some(id) = self.lookup(spec.kind, &m.owner, &m.name, &m.descriptor) {
            return Ok(id);
        }
        self.append(spec)
    }

    /// An alias appended at runtime cannot prove that the shim declared a field.
    pub(super) fn fact_static_field(&self, owner: &str, name: &str, descriptor: &str) -> bool {
        self.lookup(RouteKind::StaticField, owner, name, descriptor)
            .is_some_and(|id| id >= 0 && (id as usize) < self.fact_len)
    }

    pub(super) fn static_field(&self, owner: &str, name: &str, descriptor: &str) -> Option<i32> {
        self.lookup(RouteKind::StaticField, owner, name, descriptor)
    }

    /// The table's first row for a declared method, static or virtual: the ID a
    /// generated stub carries. Used when an inherited call's site is linked.
    pub(super) fn declared(&self, owner: &str, name: &str, descriptor: &str) -> Option<i32> {
        [RouteKind::Static, RouteKind::Virtual]
            .into_iter()
            .find_map(|kind| self.lookup(kind, owner, name, descriptor))
    }
}

impl MemberIndex {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            #[cfg(test)]
            collide: false,
            hasher: RandomState::default(),
            first: HashMap::with_capacity_and_hasher(capacity, BuildHasherDefault::default()),
            overflow: Vec::new(),
        }
    }

    fn hash(&self, kind: RouteKind, owner: &str, name: &str, desc: &str) -> u64 {
        #[cfg(test)]
        if self.collide {
            return 7;
        }
        self.hasher.hash_one((kind, owner, name, desc))
    }
}

/// Accessors whose real body is `getfield; areturn` of a `String` field, so every call on one
/// receiver answers the same object. Each was checked with `javap -c -p` on the 26.3 server jar.
/// An accessor that builds its answer (`Identifier#toString`, `toLanguageKey`, `Component#getString`)
/// answers a new `String` on each call, as the bridge already does, and is not listed.
const STORED_STRING_ACCESSORS: &[(&str, &str)] = &[
    ("net/minecraft/resources/Identifier", "getPath"),
    ("net/minecraft/resources/Identifier", "getNamespace"),
    // hotspot-modmeta, `javap -c -p` on fabric-loader-0.20.1.jar: `V1ModMetadata.getId` and
    // `getDescription` are `getfield; areturn`; `ModOriginImpl.getParentModId` and
    // `getParentSubLocation` check the kind, then `getfield; areturn` (the host counts the
    // throwing branch). `getName` is left out: it answers the `id` field's object when `name`
    // is empty, which a per-route kept `String` would not.
    ("net/fabricmc/loader/impl/metadata/V1ModMetadata", "getId"),
    (
        "net/fabricmc/loader/impl/metadata/V1ModMetadata",
        "getDescription",
    ),
    (
        "net/fabricmc/loader/impl/metadata/ModOriginImpl",
        "getParentModId",
    ),
    (
        "net/fabricmc/loader/impl/metadata/ModOriginImpl",
        "getParentSubLocation",
    ),
    (
        "net/fabricmc/loader/impl/metadata/CustomValueImpl",
        "getAsString",
    ),
    // `SimplePerson.getName` is `getfield; areturn`, and `ContactInfoBackedPerson` inherits it.
    ("net/fabricmc/loader/impl/metadata/SimplePerson", "getName"),
];

/// Accessors that answer an interned `String` constant, so their answer is one object across
/// every receiver and equal (`==`) to the same literal in a mod's own class. Each was checked with
/// `javap -c -p` on fabric-loader-0.20.1.jar (hotspot-modmeta review):
/// - `V1ModMetadata.getType` is `ldc "fabric"; areturn`.
/// - `BuiltinMetadataWrapper.getId` delegates to its parent `BuiltinModMetadata.getId`, a
///   `getfield id`. The loader builds only two built-ins, and both ids are literals:
///   `ModDiscoverer.createJavaMod` passes `ldc "java"`, and `MinecraftGameProvider.getGameId` is
///   `ldc "minecraft"`. `getName` is `ldc "Minecraft"` for the game. The `java` one is
///   `System.getProperty("java.vm.name")`, which is not interned: the host answers it as a
///   `FabricExactJavaName` handle, never as text, so this rule does not reach it.
const INTERNED_STRING_ACCESSORS: &[(&str, &str)] = &[
    // Fabric Loader 0.20.1 AnyVersionPredicate.toString is ldc "*", areturn.
    (super::ANY_VERSION_PREDICATE, "toString"),
    ("net/fabricmc/loader/impl/metadata/V1ModMetadata", "getType"),
    (
        "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper",
        "getId",
    ),
    (
        "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper",
        "getType",
    ),
    (
        "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper",
        "getDescription",
    ),
    (
        "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper",
        "getName",
    ),
];

/// Whether a route's answer is an interned `String` constant (see `Route::interned_string`).
fn interned_string(kind: RouteKind, member: &MethodRef) -> bool {
    kind == RouteKind::Virtual
        && member.descriptor == "()Ljava/lang/String;"
        && INTERNED_STRING_ACCESSORS.contains(&(member.owner.as_str(), member.name.as_str()))
}

/// Whether a route's answer is a `Double` the real JVM keeps in a final field (checked with
/// `javap -c -p` on `fabric-loader-0.20.1.jar`: `CustomValueImpl$NumberImpl.value` is stored once
/// in its constructor and returned by `CustomValueImpl.getAsNumber()`).
fn stored_double(kind: RouteKind, member: &MethodRef) -> bool {
    kind == RouteKind::Virtual
        && member.owner == "net/fabricmc/loader/impl/metadata/CustomValueImpl"
        && member.name == "getAsNumber"
        && member.descriptor == "()Ljava/lang/Number;"
}

/// Whether a route's answer is a `String` the real JVM keeps in a field (see
/// `Route::stored_string`): a `String` field read, or a listed accessor.
fn stored_string(kind: RouteKind, member: &MethodRef) -> bool {
    match kind {
        RouteKind::StaticField | RouteKind::InstanceField => {
            member.descriptor == "Ljava/lang/String;"
        }
        RouteKind::Virtual => {
            member.descriptor == "()Ljava/lang/String;"
                && STORED_STRING_ACCESSORS.contains(&(member.owner.as_str(), member.name.as_str()))
        }
        RouteKind::Static => false,
    }
}

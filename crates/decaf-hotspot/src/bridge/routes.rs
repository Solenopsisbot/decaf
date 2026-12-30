//! H2's route table: one row per route ID, in the shim generator's order.
//!
//! Shims call by ID, so the table is index-complete from install, but a row is only its member's
//! text (a position in H3's facts, or its own copy for a row linked later). The [`Route`] a call
//! reads (parameter list, result shape, the model flags) is built the first time its ID is read,
//! and the row's H4 model route is bound the first time a call needs it. Every member is still
//! validated at install, exactly as an eager table did, so a malformed table is refused there
//! and never at a first call (docs/hotspot/bridge.md, "Route table").

use crate::facts::Facts;
use horizon_native_java::hotspot_api::{Access, Routes as ModelRoutes};
use horizon_native_java::{HostKind, MethodRef, Value};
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
            && horizon_native_java::ContentBuilderEvent::is_codec_setter(m)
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
    crate::facts::validate_member_descriptor(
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
    member.owner == crate::loader::exact::LOADER_IMPL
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
                && r.member.name == horizon_native_java::SCHEMA_FLAG
                && r.member.owner == horizon_native_java::SCHEMA_FLAG_OWNER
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

#[cfg(test)]
mod tests {
    use super::*;

    fn virtual_route(name: &str, descriptor: &str) -> RouteSpec {
        RouteSpec {
            kind: RouteKind::Virtual,
            member: MethodRef {
                owner: "probe/Owner".into(),
                name: name.into(),
                descriptor: descriptor.into(),
            },
        }
    }

    /// The loader object's own class answers as the interface it implements, and nothing else moves.
    #[test]
    fn the_loader_implementation_answers_as_the_loader_interface() {
        let owner = |kind, owner: &str, name: &str, descriptor: &str| {
            let route = Route::new(RouteSpec {
                kind,
                member: MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            })
            .unwrap();
            route.member.owner.to_string()
        };
        let implementation = crate::loader::exact::LOADER_IMPL;
        let present = ("isModLoaded", "(Ljava/lang/String;)Z");
        let v = RouteKind::Virtual;
        assert_eq!(owner(v, implementation, present.0, present.1), LOADER_API);
        for (kind, class, name, descriptor) in [
            // Another method, another descriptor, another kind and another class.
            (v, implementation, "getGameProvider", "()Ljava/lang/Object;"),
            (v, implementation, present.0, "(Ljava/lang/String;)I"),
            (RouteKind::Static, implementation, present.0, present.1),
            (v, "net/fabricmc/loader/FabricLoader", present.0, present.1),
        ] {
            assert_eq!(
                owner(kind, class, name, descriptor),
                class,
                "{name}{descriptor}"
            );
        }
    }

    #[test]
    fn static_identifier_retention_does_not_extend_counted_call_exceptions() {
        use horizon_native_java::HostRef;

        const REGISTRY: &str = "net/minecraft/core/Registry";
        let register = |kind, owner: &str, key: &str| {
            Route::new(RouteSpec {
                kind,
                member: MethodRef {
                    owner: owner.into(),
                    name: "register".into(),
                    descriptor: format!("(L{REGISTRY};Lnet/minecraft/resources/{key};Ljava/lang/Object;)Ljava/lang/Object;"),
                },
            })
            .unwrap()
        };
        let direct = register(RouteKind::Static, REGISTRY, "Identifier");
        let keyed = register(RouteKind::Static, REGISTRY, "ResourceKey");
        let registry = Value::Host(HostRef::new(HostKind::Registry, "1minecraft:sound_event"));
        let object = || Value::Host(HostRef::new(HostKind::JarObject, "probe/Sound#1"));
        let args = |kind| {
            [
                registry.clone(),
                Value::Host(HostRef::new(kind, "fabric:default")),
                object(),
            ]
        };

        let ordinary = args(HostKind::Identifier);
        assert!(direct.returns_object_for_identifier(&ordinary[2], &ordinary));
        assert!(direct.returns_registered_object(&ordinary[2], &ordinary));
        let key = args(HostKind::ResourceKey);
        assert!(keyed.returns_registered_object(&key[2], &key));
        assert!(!direct.returns_object_for_identifier(&key[2], &key));
        assert!(!keyed.returns_object_for_identifier(&key[2], &key));

        let mut phase = args(HostKind::FabricStaticIdentifier);
        let answer = phase[2].clone();
        assert!(direct.returns_object_for_identifier(&answer, &phase));
        assert!(!direct.returns_registered_object(&answer, &phase));
        assert!(!keyed.returns_registered_object(&answer, &phase));
        assert!(!direct.returns_object_for_identifier(&object(), &phase));
        for wrong in [
            keyed,
            register(RouteKind::Virtual, REGISTRY, "Identifier"),
            register(
                RouteKind::Static,
                "net/minecraft/core/MappedRegistry",
                "Identifier",
            ),
        ] {
            assert!(!wrong.returns_object_for_identifier(&answer, &phase));
        }
        phase[0] = object();
        assert!(!direct.returns_object_for_identifier(&answer, &phase));
    }

    #[test]
    fn holder_registration_retains_only_the_registered_product_argument() {
        let keeps = |owner: &str, name: &str, descriptor: &str, kind| {
            Route::new(RouteSpec {
                kind,
                member: MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            })
            .unwrap()
            .keeps
        };
        const REGISTRY: &str = "net/minecraft/core/Registry";
        const MAPPED: &str = "net/minecraft/core/MappedRegistry";
        const REGISTER: &str = "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;Lnet/minecraft/core/RegistrationInfo;)Lnet/minecraft/core/Holder$Reference;";
        for id in ["Identifier", "ResourceKey"] {
            let desc = format!(
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/{id};Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;"
            );
            assert_eq!(
                keeps(REGISTRY, "registerForHolder", &desc, RouteKind::Static),
                Keeps::RegisteredProduct(2)
            );
            assert_eq!(
                keeps(REGISTRY, "registerForHolder", &desc, RouteKind::Virtual),
                Keeps::None
            );
            assert_eq!(
                keeps(MAPPED, "registerForHolder", &desc, RouteKind::Static),
                Keeps::None
            );
            assert_eq!(
                keeps(REGISTRY, "register", &desc, RouteKind::Static),
                Keeps::None
            );
        }
        for owner in [MAPPED, "net/minecraft/core/DefaultedMappedRegistry"] {
            assert_eq!(
                keeps(owner, "register", REGISTER, RouteKind::Virtual),
                Keeps::RegisteredProduct(1)
            );
            assert_eq!(
                keeps(owner, "register", REGISTER, RouteKind::Static),
                Keeps::None
            );
            assert_eq!(
                keeps(
                    owner,
                    "register",
                    "(Ljava/lang/Object;)V",
                    RouteKind::Virtual
                ),
                Keeps::None
            );
        }
    }

    #[test]
    fn routes_that_keep_a_callback_name_its_argument() {
        let keeps = |owner: &str, name: &str, descriptor: &str, kind| {
            Route::new(RouteSpec {
                kind,
                member: MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            })
            .unwrap()
            .keeps
        };
        let bus = "net/neoforged/bus/api/IEventBus";
        assert_eq!(
            keeps(
                bus,
                "addListener",
                "(Ljava/util/function/Consumer;)V",
                RouteKind::Virtual
            ),
            Keeps::Argument(0)
        );
        assert_eq!(
            keeps(
                bus,
                "addListener",
                "(Ljava/lang/Class;Ljava/util/function/Consumer;)V",
                RouteKind::Virtual
            ),
            Keeps::Argument(1)
        );
        assert_eq!(
            keeps(
                bus,
                "unregister",
                "(Ljava/lang/Object;)V",
                RouteKind::Virtual
            ),
            Keeps::Release(0)
        );
        assert_eq!(
            keeps(
                bus,
                "post",
                "(Lnet/neoforged/bus/api/Event;)Z",
                RouteKind::Virtual
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(
                "net/fabricmc/fabric/api/event/lifecycle/v1/ServerTickEvents",
                "register",
                "(Lnet/fabricmc/fabric/api/event/lifecycle/v1/ServerTickEvents$StartTick;)V",
                RouteKind::Static
            ),
            Keeps::Argument(0)
        );
        // Fabric's `Event#register(Identifier phase, T listener)` keeps the listener, not the
        // phase; a two-argument `register` whose first argument is no phase keeps nothing.
        let event = "net/fabricmc/fabric/api/event/Event";
        assert_eq!(
            keeps(
                event,
                "register",
                "(Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)V",
                RouteKind::Virtual
            ),
            Keeps::Argument(1)
        );
        assert_eq!(
            keeps(
                event,
                "register",
                "(Ljava/lang/Object;)V",
                RouteKind::Virtual
            ),
            Keeps::Argument(0)
        );
        assert_eq!(
            keeps(
                event,
                "register",
                "(Ljava/lang/String;Ljava/lang/Object;)V",
                RouteKind::Virtual
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(
                "net/neoforged/fml/InterModComms",
                "sendTo",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/util/function/Supplier;)Z",
                RouteKind::Static
            ),
            Keeps::Accepted(2)
        );
        // Work a lifecycle event queues, and a `DeferredRegister` entry's supplier.
        assert_eq!(
            keeps(
                "net/neoforged/fml/event/lifecycle/ParallelDispatchEvent",
                "enqueueWork",
                "(Ljava/lang/Runnable;)Ljava/util/concurrent/CompletableFuture;",
                RouteKind::Virtual
            ),
            Keeps::Argument(0)
        );
        assert_eq!(
            keeps(
                "net/neoforged/neoforge/registries/DeferredRegister",
                "register",
                "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;",
                RouteKind::Virtual
            ),
            Keeps::Argument(1)
        );
        // An item model id mapper's codec, by its exact member only.
        let mapper = "net/minecraft/util/ExtraCodecs$LateBoundIdMapper";
        assert_eq!(
            keeps(
                mapper,
                "put",
                "(Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;",
                RouteKind::Virtual
            ),
            Keeps::Argument(1)
        );
        assert_eq!(
            keeps(
                mapper,
                "put",
                "(Ljava/lang/Object;Ljava/lang/Object;)V",
                RouteKind::Virtual
            ),
            Keeps::None
        );
        // A registration without a callback keeps nothing.
        assert_eq!(
            keeps(
                "net/neoforged/neoforge/registries/DeferredRegister",
                "register",
                "(Lnet/neoforged/bus/api/IEventBus;)V",
                RouteKind::Virtual
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(
                "net/neoforged/fml/InterModComms",
                "getMessages",
                "(Ljava/lang/String;Ljava/util/function/Predicate;)Ljava/util/stream/Stream;",
                RouteKind::Static
            ),
            Keeps::None
        );
        // A primitive-only call, and a registration outside the loader APIs, keep nothing.
        assert_eq!(
            keeps(
                "net/minecraft/core/BlockPos",
                "register",
                "(I)V",
                RouteKind::Static
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(
                "com/example/Mod",
                "register",
                "(Ljava/lang/Object;)V",
                RouteKind::Static
            ),
            Keeps::None
        );
    }

    #[test]
    fn attachment_calls_pin_only_what_a_model_stores() {
        let keeps = |owner: &str, name: &str, descriptor: &str, kind| {
            Route::new(RouteSpec {
                kind,
                member: MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            })
            .unwrap()
            .keeps
        };
        let virtual_ = RouteKind::Virtual;
        let static_ = RouteKind::Static;
        let holder = "net/neoforged/neoforge/attachment/IAttachmentHolder";
        let r#type = "net/neoforged/neoforge/attachment/AttachmentType";
        let builder = "net/neoforged/neoforge/attachment/AttachmentType$Builder";
        let attachment_type = "Lnet/neoforged/neoforge/attachment/AttachmentType;";
        // A holder's calls keep nothing: their argument is the type, not a callback.
        for name in ["getData", "getExistingDataOrNull", "hasData", "removeData"] {
            assert_eq!(
                keeps(
                    holder,
                    name,
                    &format!("({attachment_type})Ljava/lang/Object;"),
                    virtual_
                ),
                Keeps::None,
                "{name}"
            );
        }
        assert_eq!(
            keeps(
                holder,
                "setData",
                &format!("({attachment_type}Ljava/lang/Object;)Ljava/lang/Object;"),
                virtual_
            ),
            Keeps::None
        );
        // Fabric's registry keeps a codec's label, not the serializer object.
        let fabric = "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry";
        assert_eq!(
            keeps(
                fabric,
                "createPersistent",
                "(Lnet/minecraft/resources/Identifier;Lnet/fabricmc/fabric/api/attachment/v1/IAttachmentSerializer;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;",
                static_
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(
                fabric,
                "create",
                "(Lnet/minecraft/resources/Identifier;Ljava/util/function/Consumer;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;",
                static_
            ),
            Keeps::None
        );
        // NeoForge's builder family keeps the default supplier and its handlers.
        for name in ["builder", "serializable"] {
            for function in [
                "Ljava/util/function/Supplier;",
                "Ljava/util/function/Function;",
            ] {
                assert_eq!(
                    keeps(r#type, name, &format!("({function})L{builder};"), static_),
                    Keeps::Argument(0),
                    "{name}{function}"
                );
            }
        }
        let builder_type = format!("L{builder};");
        assert_eq!(
            keeps(
                builder,
                "serialize",
                &format!("(Lcom/mojang/serialization/MapCodec;){builder_type}"),
                virtual_
            ),
            Keeps::None,
            "a codec's key is stored, not the codec object"
        );
        let replace = |name: &str, descriptor: &str, argument, role| {
            assert_eq!(
                keeps(builder, name, descriptor, virtual_),
                Keeps::Replace { argument, role },
                "{name}{descriptor}"
            );
        };
        replace(
            "serialize",
            &format!(
                "(Lcom/mojang/serialization/MapCodec;Ljava/util/function/Predicate;){builder_type}"
            ),
            1,
            "predicate",
        );
        replace(
            "copyHandler",
            &format!("(Lnet/neoforged/neoforge/attachment/IAttachmentCopyHandler;){builder_type}"),
            0,
            "copyHandler",
        );
        replace(
            "sync",
            &format!("(Lnet/neoforged/neoforge/attachment/AttachmentSyncHandler;){builder_type}"),
            0,
            "sync",
        );
        replace(
            "sync",
            &format!("(Lnet/minecraft/network/codec/StreamCodec;){builder_type}"),
            0,
            "sync",
        );
        replace(
            "sync",
            &format!(
                "(Ljava/util/function/BiPredicate;Lnet/minecraft/network/codec/StreamCodec;){builder_type}"
            ),
            1,
            "sync",
        );
        // A serializer object is kept by its class name only.
        assert_eq!(
            keeps(
                builder,
                "serialize",
                &format!(
                    "(Lnet/neoforged/neoforge/attachment/IAttachmentSerializer;){builder_type}"
                ),
                virtual_
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(builder, "build", &format!("(){attachment_type}"), virtual_),
            Keeps::None
        );
    }

    #[derive(Clone)]
    struct TestMember {
        field: bool,
        is_static: bool,
        owner: String,
        name: String,
        desc: String,
    }

    fn member(field: bool, is_static: bool, owner: &str, name: &str, desc: &str) -> TestMember {
        TestMember {
            field,
            is_static,
            owner: owner.into(),
            name: name.into(),
            desc: desc.into(),
        }
    }

    fn facts(members: Vec<TestMember>) -> Arc<Facts> {
        let mut table = Facts::default();
        for m in members {
            table.push_member(m.field, m.is_static, &m.owner, &m.name, &m.desc);
        }
        Arc::new(table)
    }

    fn spec_of(m: crate::facts::MemberRef<'_>) -> RouteSpec {
        RouteSpec {
            kind: match (m.field, m.is_static) {
                (false, false) => RouteKind::Virtual,
                (false, true) => RouteKind::Static,
                (true, false) => RouteKind::InstanceField,
                (true, true) => RouteKind::StaticField,
            },
            member: MethodRef {
                owner: m.owner.to_owned(),
                name: m.name.to_owned(),
                descriptor: m.desc.to_owned(),
            },
        }
    }

    /// Everything a call reads of a route.
    fn summary(r: &Route) -> String {
        format!(
            "{:?} {:?} {:?} {} {} {:?} {:?} {} {} {} {} {} {:?} {} {:?} {:?} {} {:?} {:?} {} {} {}",
            r.kind,
            r.member,
            r.params,
            r.result,
            r.result_code,
            r.param_codes,
            r.direct,
            r.shape_union,
            r.config_model,
            r.neoforge_listener,
            r.imc_read,
            r.configure_spec,
            r.dfu_codec_call,
            r.dfu_static_codec,
            r.brigadier_builder,
            r.keeps,
            r.has_array_param,
            r.interface_member,
            r.registration_key,
            r.stored_string,
            r.stored_double,
            r.interned_string,
        )
    }

    type FirstRows = HashMap<(RouteKind, String, String, String), i32>;

    /// The table as it was built before routes were lazy: a `Route` per row, built in
    /// order, and a map from each member's text to its first row.
    fn eager(facts: &Facts) -> Result<(Vec<Route>, FirstRows), String> {
        let mut routes = Vec::new();
        let mut first = HashMap::new();
        for m in facts.members() {
            let id = i32::try_from(routes.len()).map_err(|e| e.to_string())?;
            let route = Route::new(spec_of(m))?;
            first
                .entry((
                    route.kind,
                    route.member.owner.clone(),
                    route.member.name.clone(),
                    route.member.descriptor.clone(),
                ))
                .or_insert(id);
            routes.push(route);
        }
        Ok((routes, first))
    }

    /// A lazy table answers every ID, every member lookup and every route exactly as the
    /// eager table did, for a facts file's every row.
    fn assert_same_as_eager(facts: Arc<Facts>, collide: bool) {
        let (eager_routes, first) = eager(&facts).expect("an eager table");
        let mut lazy = Routes::from_facts(Arc::clone(&facts)).expect("a lazy table");
        if collide {
            lazy.collide_facts = true;
            lazy.extra_by_member.collide = true;
        }
        assert_eq!(lazy.len(), eager_routes.len());
        assert!(
            lazy.fact_chunks.iter().all(|chunk| chunk.get().is_none()),
            "no route chunk is allocated at install"
        );
        assert!(
            lazy.owned_fact_index.get().is_none(),
            "fallback member index is not built eagerly at install"
        );
        for (id, route) in eager_routes.iter().enumerate() {
            assert_eq!(
                summary(lazy.get(id as i32).unwrap()),
                summary(route),
                "row {id}"
            );
        }
        assert!(lazy.get(eager_routes.len() as i32).is_none());
        assert!(lazy.get(-1).is_none());
        for ((kind, owner, name, desc), id) in &first {
            assert_eq!(lazy.lookup(*kind, owner, name, desc), Some(*id));
            let declared = [RouteKind::Static, RouteKind::Virtual]
                .into_iter()
                .find_map(|k| {
                    first
                        .get(&(k, owner.clone(), name.clone(), desc.clone()))
                        .copied()
                });
            assert_eq!(lazy.declared(owner, name, desc), declared);
            let linked = lazy
                .link(RouteSpec {
                    kind: *kind,
                    member: MethodRef {
                        owner: owner.clone(),
                        name: name.clone(),
                        descriptor: desc.clone(),
                    },
                })
                .unwrap();
            assert_eq!(linked, *id, "a known member links to its first row");
        }
        assert_eq!(
            lazy.len(),
            eager_routes.len(),
            "linking a known member adds no row"
        );
    }

    #[test]
    fn lazy_table_answers_as_the_eager_one_on_the_spike_facts() {
        for side in ["fabric", "neoforge"] {
            let path = format!("{}/facts/{side}.txt", env!("CARGO_MANIFEST_DIR"));
            let facts = Arc::new(Facts::read(&path).unwrap());
            assert!(facts.member_count() > 1_000);
            assert_same_as_eager(Arc::clone(&facts), false);
            assert_same_as_eager(facts, true);
        }
    }

    /// H3's full surface (~186,000 rows), when `DECAF_FULL_FACTS` names its `facts.txt`.
    #[test]
    fn lazy_table_answers_as_the_eager_one_on_the_full_facts() {
        let Some(path) = std::env::var_os("DECAF_FULL_FACTS") else {
            eprintln!("DECAF_FULL_FACTS is not set: skipped");
            return;
        };
        let facts = Arc::new(Facts::read(path.to_str().unwrap()).unwrap());
        assert!(facts.member_count() > 100_000);
        assert_same_as_eager(facts, false);
    }

    #[test]
    fn a_malformed_table_is_refused_at_install_as_before() {
        let good = member(false, false, "probe/Owner", "ok", "()V");
        let cases = [
            // Not a method descriptor.
            vec![good.clone(), member(false, true, "probe/Owner", "bad", "I")],
            // Valid as a field, then the same text as a method: checked per kind.
            vec![
                member(true, true, "probe/Owner", "field", "I"),
                member(false, false, "probe/Owner", "method", "I"),
            ],
            // The parser refuses it.
            vec![
                good.clone(),
                member(false, false, "probe/Owner", "bad", "(Q)V"),
            ],
            vec![
                good.clone(),
                member(true, false, "probe/Owner", "bad", "Lunterminated"),
            ],
            vec![good.clone(), member(true, false, "probe/Owner", "bad", "")],
            // Two bad rows: the first is the one reported, even after a good row of the
            // same descriptor's other kind.
            vec![
                good.clone(),
                member(false, false, "probe/Owner", "first", "(X)V"),
                member(false, false, "probe/Owner", "second", "(Y)V"),
            ],
        ];
        for members in cases {
            let facts = facts(members);
            let eager = eager(&facts)
                .map(|_| ())
                .expect_err("the eager table refuses it");
            let lazy = Routes::from_facts(Arc::clone(&facts))
                .map(|_| ())
                .expect_err("refused at install");
            assert_eq!(lazy, eager);
            let specs = Routes::from_table(facts.members().map(spec_of))
                .map(|_| ())
                .expect_err("a spec table is refused too");
            assert_eq!(specs, eager);
        }
    }

    #[test]
    fn model_routes_bind_once_at_first_use() {
        let facts = facts(vec![
            member(false, false, "probe/Iface", "run", "()V"),
            member(false, false, "probe/Owner", "<init>", "()V"),
            member(true, true, "probe/Owner", "COUNT", "I"),
            member(
                false,
                false,
                "net/neoforged/bus/EventBus",
                "addListener",
                "(Ljava/util/function/Consumer;)V",
            ),
        ]);
        let routes = Routes::from_facts(facts).unwrap();
        let mut models = ModelRoutes::default();
        let interface = |owner: &str| owner == "probe/Iface";
        let first = routes.get(0).unwrap().models(&mut models, interface);
        assert_eq!(first.model, Some(0));
        assert_eq!(first.interface, None);
        // Bound once: asking again binds nothing more.
        let again = routes.get(0).unwrap().models(&mut models, interface);
        assert_eq!((again.model, again.interface), (Some(0), None));
        let bus = routes.get(3).unwrap().models(&mut models, interface);
        assert_eq!(
            (bus.model, bus.interface),
            (Some(1), Some(2)),
            "the member, then its interface member"
        );
        assert_eq!(
            routes.get(2).unwrap().models(&mut models, interface).model,
            Some(3)
        );
        assert_eq!(
            routes.get(1).unwrap().models(&mut models, interface).model,
            Some(4)
        );
        assert!(models.get(4).is_some() && models.get(5).is_none());
    }

    #[test]
    fn preserves_row_ids_and_links_new_members_once() {
        let mut routes = Routes::from_table([
            virtual_route("first", "()J"),
            virtual_route("first", "()J"),
            virtual_route("unknown", "([D)Ljava/lang/Object;"),
        ])
        .unwrap();
        assert_eq!(routes.get(1).unwrap().member.name, "first");
        let unknown = routes.get(2).unwrap();
        assert_eq!(unknown.param_codes, [b'[']);
        assert!(unknown.reference_result());
        assert_eq!(routes.link(virtual_route("first", "()J")).unwrap(), 0);
        assert_eq!(routes.link(virtual_route("external", "()I")).unwrap(), 3);
        assert_eq!(routes.link(virtual_route("external", "()I")).unwrap(), 3);
        assert!(routes.link(virtual_route("bad", "I")).is_err());
    }

    /// Blocking #2 defence in depth: even if a crafted `facts.bin` has a valid checksum and
    /// `HEADER_FLAG_ROUTES_VALIDATED` set alongside a corrupt descriptor, lazy `Routes::get`
    /// returns `None` cleanly instead of panicking.
    #[test]
    fn lazy_route_get_handles_corrupt_forged_facts_bin_without_panicking() {
        let _env_guard = crate::facts::ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let txt = dir.path().join("facts.txt");
        let cache = dir.path().join("cache");
        std::fs::write(&txt, "M 0x0001 probe/Owner ok ()V\n").unwrap();
        let prev_cache = std::env::var_os("DECAF_CACHE_DIR");
        let prev_off = std::env::var_os("DECAF_FACTS_CACHE");
        unsafe {
            std::env::remove_var("DECAF_FACTS_CACHE");
            std::env::set_var("DECAF_CACHE_DIR", &cache);
        }
        let seeded = Facts::read(txt.to_str().unwrap()).unwrap();
        assert!(seeded.is_routes_validated());
        let bin_file = std::fs::read_dir(cache.join("facts"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "factsbin"))
            .expect("cached factsbin");
        let mut raw = std::fs::read(&bin_file).unwrap();
        // Restore env before assertions.
        unsafe {
            match prev_cache {
                Some(v) => std::env::set_var("DECAF_CACHE_DIR", v),
                None => std::env::remove_var("DECAF_CACHE_DIR"),
            }
            if let Some(v) = prev_off {
                std::env::set_var("DECAF_FACTS_CACHE", v);
            }
        }
        let off_strings = u32::from_le_bytes(raw[60..64].try_into().unwrap()) as usize;
        let str_len = u32::from_le_bytes(raw[32..36].try_into().unwrap()) as usize;
        let rel = raw[off_strings..off_strings + str_len]
            .windows(3)
            .position(|w| w == b"()V")
            .expect("()V in string table");
        raw[off_strings + rel..off_strings + rel + 3].copy_from_slice(b"XXX");
        // Re-sign checksum so MappedFacts::open accepts it and exercises Routes::get defence in depth.
        let forged = dir.path().join("forged.factsbin");
        Facts::resign_binary_for_test(&mut raw);
        std::fs::write(&forged, &raw).unwrap();
        let forged_facts = Arc::new(Facts::open_binary_for_test(&forged).unwrap());
        assert!(forged_facts.is_routes_validated());
        let routes = Routes::from_facts(forged_facts).unwrap();
        assert!(
            routes.get(0).is_none(),
            "corrupt descriptor must return None, not panic"
        );
    }
}

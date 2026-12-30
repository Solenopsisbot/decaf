//! The Mixins on `Vec3`, `Util` and `UUIDUtil` that leave some entity builder calls alone, and
//! those on `ResourceKey`, `Identifier`, `Registries`, `BuiltInRegistries`, `MappedRegistry`,
//! `Holder$Reference` and `Registry` that leave `build` alone.
//!
//! Read with `javap -c -p` from `server-26.3.jar`. `EntityType$Builder.<init>` builds the default
//! dimensions, and with them a full `EntityAttachments`. That path runs `Util.makeEnumMap` and
//! the initializers of `Vec3` and `Util`, reads `Vec3.ZERO` and calls `new Vec3(DDD)`. It calls no
//! other method of either class and reads no coordinate. The same holds for the calls that make
//! dimensions or an attachment point from floats ([`helper_call`]).
//!
//! A cold `MobCategory`, the argument of both factories, runs `UUIDUtil.<clinit>` by way of
//! `ExtraCodecs`. That is only asked about when `MobCategory` has a Mixin itself.
//!
//! `Util.<clinit>` makes three executors and starts no thread. It also runs `Mth.clamp` with
//! `Mth.<clinit>`, and the constructor of `TracingExecutor`. The pack has Mixins on those two
//! classes as well, so the proof for `Util` covers them.
//!
//! [`PINS`] lists every Mixin the proof knows, by the SHA-256 of its file. Each was read, and all
//! 32 sets of the ones on `Vec3` and `Util` were woven by sponge-mixin 0.17.5 and run, with and
//! without the ones on `TracingExecutor` and `Mth`. Both factories left the same builder as
//! vanilla in each. So a config plugin's vote does not matter here: a class may have any part of
//! the listed Mixins. It may not have another one, and the launch has to know every Mixin that
//! can be there ([`StdHost::possible_mixins`]).
//!
//! For `build(ResourceKey)`, the same pins apply only to the construction of attachment
//! points, the enum map and the description. The caller checks the schema lookup and
//! the history of the attachment points with [`StdHost::entity_build_outside_proof`].
//!
//! This proves no other answer. Cicada's `fromVector3d` writes the coordinates of the vector it
//! is called on, which may be `Vec3.ZERO`, so whatever reads a coordinate still counts.
//!
//! [`BUILD_PINS`] is a second list, for `EntityType$Builder.build(ResourceKey)` and, below, for
//! `keySet()` of a registry.
//! It rests on reading the bytecode of the 26.3 client jar and of each Mixin. The pinned holder and builder paths were also compared with vanilla on JDK 25.
//!
//! * `ResourceKey`: `build` reads the key's identifier and makes the loot table's key. ModernFix
//!   replaces the weak table of keys with one that never lets go. The two answer alike when the
//!   loot table's key was never made, or when its first object is still live. The proof only holds
//!   then ([`HelperEdit::keeps_keys`]), and the host refuses any other `build`. After the freeze
//!   the game reads data packs, which makes such keys out of the bridge's sight, so this one needs
//!   the same phase as `BuiltInRegistries`.
//! * `Identifier`: `build` reads both strings of the key's identifier, joins them, and makes the
//!   loot table's identifier with `withPrefix`. It returns no string of an identifier, so a
//!   listed Mixin can only change which of two equal strings a later getter returns. The key is
//!   an argument, so the class is initialized before the call.
//! * `Registries`: `build` reads `LOOT_TABLE`. The initializer calls neither `elementsDirPath`
//!   nor `tagsDirPath`, the only methods the listed Mixins change.
//! * `BuiltInRegistries`: `build` reads `ENTITY_TYPE`, a final field that no listed Mixin
//!   replaces. Some run mod code when the class is initialized or frozen, so the proof only
//!   holds between those two ([`HelperEdit::before_freeze`]).
//! * `MappedRegistry`: `EntityType.<init>` calls `createIntrusiveHolder`. That reads
//!   `unregisteredIntrusiveHolders` and `frozen`, and adds to the first, an identity map. No listed
//!   Mixin changes that method, its lambda or `validateWrite`, or writes either field. `freeze`
//!   sets both, so this too only holds before it.
//! * `Holder$Reference`: `createIntrusive` stores the registry and the product, and no key. No
//!   listed Mixin changes it or the constructor.
//! * `Registry`: the interface that declares `createIntrusiveHolder`. The method the JVM selects
//!   is the class's, whatever an interface declares.
//!
//! `MappedRegistry`, `Holder$Reference` and `Registry` have proofs specific to holder construction. They say nothing
//! about `register`, `freeze` or a lookup, which the listed Mixins do change, nor about the holder:
//! `builtInRegistryHolder` of a product still counts.
//!
//! `registry.keySet()` before the freeze ([`StdHost::registry_key_set`]) has a proof by the same list,
//! for one question: whether an id that a mod's `register` put in is still a key. It says nothing
//! about any other id, nor about what `register` or a lookup returns.
//! * No listed Mixin changes `MappedRegistry.keySet`. It returns an unmodifiable view of
//!   `byLocation`, a `HashMap`. Fabric's aliases change `get`, `getValue` and `containsKey`, not
//!   this method.
//! * Two write `byLocation`. Core Lib removes the id at the head of `register` while its override
//!   flag is set, and the rest of that call puts it back. Fabric's `unmap` puts back the entries
//!   from before a remap. Each is reached through an interface the Mixin adds, and the bridge
//!   answers nothing more after a use of one (`decaf-hotspot`'s `registry_keys.rs`).
//! * Wover calls the watchers of the registry at the head of `register`, and cannot cancel it. The
//!   pack's only watcher is for Wover's own biome data, which is no built-in registry.
//! * No listed Mixin changes `Identifier.equals` or `hashCode`, nor the identifier of a
//!   `ResourceKey`. The other handlers in `register` run after the id is in.
//!
//! The game's own references of `minecraft:point_of_interest_type` (`vanilla_poi_types.rs`) and of
//! sounds (`sound_event.rs`) use the same list through [`StdHost::register_binds`], and the first
//! [`StdHost::resource_keys_listed`] as well.
//!
//! `HolderOwner` is left out on purpose. A holder only stores its owner, and Core Lib's jar has a
//! development Mixin on `canSerialize` there that its plugin declines.
use crate::runtime::entity_builder::{
    ENTITY_BUILDER, ENTITY_DIMENSIONS, REGISTRY, UTIL, VEC3, boxed_factory, entity_companions,
};
use crate::runtime::graph_mixins::digest;
use crate::runtime::host_ids::{IDENTIFIER, RESOURCE_KEY};
use crate::runtime::host_registry::MAPPED_REGISTRY;
use crate::runtime::mixin_handlers::MixinSummary;
use crate::runtime::{GameMixins, MethodRef, Selection, StdHost};
use std::sync::Arc;

const TRACING_EXECUTOR: &str = "net/minecraft/TracingExecutor";
const MTH: &str = "net/minecraft/util/Mth";
const UUID_UTIL: &str = "net/minecraft/core/UUIDUtil";
const REGISTRIES: &str = "net/minecraft/core/registries/Registries";
const BUILT_IN_REGISTRIES: &str = "net/minecraft/core/registries/BuiltInRegistries";
const HOLDER_REFERENCE: &str = "net/minecraft/core/Holder$Reference";
const WRITABLE_REGISTRY: &str = "net/minecraft/core/WritableRegistry";

/// The calls beside the two factories that use `Vec3` and `Util` in the same way: they make
/// dimensions with default attachments, or one point from floats. The overloads that take a
/// `Vec3`, `EntityDimensions.scale` and `withAttachments` can read a coordinate later or depend
/// on what the caller made. Those have no proof.
fn float_call(r: &MethodRef) -> bool {
    let Some((params, result)) = r.descriptor.split_once(')') else {
        return false;
    };
    result
        .strip_prefix('L')
        .and_then(|name| name.strip_suffix(';'))
        == Some(r.owner.as_str())
        && match r.owner.as_str() {
            ENTITY_BUILDER => matches!(
                (r.name.as_str(), params),
                ("sized", "(FF")
                    | ("ridingOffset" | "nameTagOffset", "(F")
                    | ("passengerAttachments", "([F")
                    | (
                        "attach",
                        "(Lnet/minecraft/world/entity/EntityAttachment;FFF"
                    )
            ),
            ENTITY_DIMENSIONS => matches!((r.name.as_str(), params), ("scalable" | "fixed", "(FF")),
            _ => false,
        }
}

/// `EntityType$Builder.build(ResourceKey)`, which [`BUILD_PINS`] was read for first.
fn build_call(r: &MethodRef) -> bool {
    r.owner == ENTITY_BUILDER
        && r.name == "build"
        && r.descriptor
            == "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;"
}

/// Whether a proof for `owner` can clear it for `r`.
fn helper_call(r: &MethodRef, owner: &str) -> bool {
    if StdHost::registry_key_set(r) {
        return matches!(
            owner,
            RESOURCE_KEY
                | IDENTIFIER
                | BUILT_IN_REGISTRIES
                | MAPPED_REGISTRY
                | HOLDER_REFERENCE
                | REGISTRY
        );
    }
    if build_call(r) {
        return matches!(
            owner,
            VEC3 | UTIL
                | RESOURCE_KEY
                | IDENTIFIER
                | REGISTRIES
                | BUILT_IN_REGISTRIES
                | MAPPED_REGISTRY
                | HOLDER_REFERENCE
                | REGISTRY
        );
    }
    if owner == UUID_UTIL {
        return boxed_factory(r);
    }
    (boxed_factory(r) || float_call(r)) && entity_companions(r).contains(&owner)
}

/// Each class this proof can clear, with the classes whose Mixins it has to know: its own,
/// and those its initializer runs that the pack also edits.
const COVERED: &[(&str, &[&str])] = &[
    (VEC3, &[VEC3]),
    (UTIL, &[UTIL, TRACING_EXECUTOR, MTH]),
    (UUID_UTIL, &[UUID_UTIL]),
    (RESOURCE_KEY, &[RESOURCE_KEY]),
    (IDENTIFIER, &[IDENTIFIER]),
    (REGISTRIES, &[REGISTRIES]),
    (BUILT_IN_REGISTRIES, &[BUILT_IN_REGISTRIES]),
    (MAPPED_REGISTRY, &[MAPPED_REGISTRY]),
    (HOLDER_REFERENCE, &[HOLDER_REFERENCE]),
    (REGISTRY, &[REGISTRY]),
];

/// Interfaces a 26.3 class has already. A Mixin that declares one again adds nothing to it.
const IMPLEMENTED: &[(&str, &str)] = &[(MAPPED_REGISTRY, WRITABLE_REGISTRY)];

/// The one interface that a class tweak of the pack adds to each class. None of them has a parent
/// or an initializer.
const INJECTED: &[(&str, Pinned)] = &[
    (RESOURCE_KEY, IDENTIFIABLE),
    (HOLDER_REFERENCE, IDENTIFIABLE),
    (REGISTRY, FABRIC_REGISTRY),
];

const IDENTIFIABLE: Pinned = (
    "cc/cassian/mru/util/Identifiable",
    "0c46d9400e0cccfbd442ef16a6a4a080782a01d86fecc001fcd20da6f2cf71e9",
);
const FABRIC_REGISTRY: Pinned = (
    "net/fabricmc/fabric/api/event/registry/FabricRegistry",
    "9ee47187d4d0a2966017aa842218e27280be216dcc842b224b50de77dcc0fd96",
);

/// What else each initializer runs, or `build` itself for `MappedRegistry` and `Holder$Reference`.
/// No Mixin or class tweak may reach these. `build` starts none of `ResourceKey`, `Identifier` and
/// `BuiltInRegistries`, and `Registries` only runs `ResourceKey` and `Identifier`, which are
/// companions of `build` with checks of their own.
const INITIALIZED: &[(&str, &[&str])] = &[
    (
        VEC3,
        &[
            "net/minecraft/core/Position",
            "net/minecraft/network/codec/StreamCodec",
            "net/minecraft/network/codec/StreamEncoder",
            "net/minecraft/network/codec/StreamDecoder",
            "com/mojang/serialization/Codec",
            "com/mojang/serialization/codecs/PrimitiveCodec",
        ],
    ),
    (
        UTIL,
        &[
            "net/minecraft/util/Util$1",
            "net/minecraft/util/TimeSource",
            "net/minecraft/util/TimeSource$NanoTimeSource",
            "com/mojang/logging/LogUtils",
        ],
    ),
    (
        UUID_UTIL,
        &[
            "net/minecraft/core/UUIDUtil$1",
            "net/minecraft/network/codec/StreamCodec",
            "net/minecraft/network/codec/StreamEncoder",
            "net/minecraft/network/codec/StreamDecoder",
            "com/mojang/serialization/Codec",
            "com/mojang/serialization/codecs/PrimitiveCodec",
        ],
    ),
    (MAPPED_REGISTRY, &[WRITABLE_REGISTRY]),
    (
        HOLDER_REFERENCE,
        &[
            "net/minecraft/core/Holder",
            "net/minecraft/core/Holder$Reference$Type",
        ],
    ),
];

/// A file by its name and SHA-256.
type Pinned = (&'static str, &'static str);

/// One Mixin the proof knows.
#[derive(Debug)]
pub struct Pin {
    /// Internal names.
    pub target: &'static str,
    pub mixin: &'static str,
    pub sha256: &'static str,
    /// The interfaces it adds. None may have a parent, or an initializer that a default method
    /// makes the target run, unless the target has it already ([`IMPLEMENTED`]).
    pub(crate) declared: &'static [&'static str],
    /// The mod classes that its code on this path runs, or that its config plugin's hooks run.
    pub(crate) used: &'static [Pinned],
    /// The refmap of its config. `None`: the config maps no name.
    pub refmap: Option<Pinned>,
    /// A field that needs a mod's access widener, or the initializer throws.
    pub(crate) opened: Option<&'static str>,
}

/// `getMixins` and `getRefMapperConfig` answer null and the hooks only return. Both C2ME plugins
/// below inherit that.
const C2ME_PLUGIN: Pinned = (
    "com/ishland/c2me/base/common/ModuleMixinPlugin",
    "d4c8f31d4fba90a52962fb0e570e0eb585eebd4cc6ad1da5d2913943d687b585",
);

/// `ModernFixMixinPlugin.postApply` hands every target to the platform's `applyASMTransformers`.
/// The one for Fabric only returns.
const MODERNFIX_HOOKS: [Pinned; 3] = [
    (
        "org/embeddedt/modernfix/platform/ModernFixPlatformHooks",
        "36d906c36bb18541d78be8edf91e888fe8a65dd678aee7506e3be993db5e7eec",
    ),
    (
        "org/embeddedt/modernfix/platform/PlatformHookLoader",
        "5eba522e5c0f3f95af4e70a51202f28a5610576fd293f8024062c129500c8a9e",
    ),
    (
        "org/embeddedt/modernfix/platform/fabric/ModernFixPlatformHooksImpl",
        "4f1549a5d597c552ee1f9add097ed90bf8f220f81fb224d4b5e212b254656275",
    ),
];

/// It maps `forName` of the Mixin on `TracingExecutor` to the same method, and names nothing of
/// the one on `Util`.
const DISTANT_HORIZONS_REFMAP: Pinned = (
    "DistantHorizons.fabric.mixins-refmap.json",
    "f4b996acdfa3d0fd6221526be63a78ebe9667dd6d41c2b5a1592691559124f75",
);

pub(crate) const PINS: &[Pin] = &[
    // Cicada 0.15.3. Removes `final` from the coordinates and adds two methods. Its interface
    // has two default methods and no initializer.
    Pin {
        target: VEC3,
        mixin: "nl/enjarai/cicada/mixin/Vec3dMixin",
        sha256: "ca9533dc260b7ca54fc1043cabb7acfb59f3d8e1414916306c17e84b8e7effb5",
        declared: &["nl/enjarai/cicada/util/duck/ConvertibleVec3d"],
        used: &[(
            "nl/enjarai/cicada/util/duck/ConvertibleVec3d",
            "54faa217fc92168e7e08ba7d866fbfd16565849d9cf7e7ba28bd04e239be2edb",
        )],
        refmap: None,
        opened: None,
    },
    // C2ME 0.4.2-alpha.0.126. Replaces `sequence`, `sequenceFailFast` and
    // `sequenceFailFastAndCancel`.
    Pin {
        target: UTIL,
        mixin: "com/ishland/c2me/opts/allocs/mixin/MixinUtil",
        sha256: "24487741201b0a35775bba6fdcaae72fb91b68db79ca4d14fdbbc69a45a1d396",
        declared: &[],
        used: &[C2ME_PLUGIN],
        refmap: None,
        opened: None,
    },
    // Distant Horizons 3.4.0. Empty.
    Pin {
        target: UTIL,
        mixin: "com/seibel/distanthorizons/fabric/mixins/server/MixinUtilBackgroundThread",
        sha256: "8d6e49c1243fc71db1a0bb28b19e4e9ef8077e4b34a61780199d1dbd4952ed7b",
        declared: &[],
        used: &[],
        refmap: Some(DISTANT_HORIZONS_REFMAP),
        opened: None,
    },
    // ModernFix 5.27.21, off by default. The initializer ends by storing another executor. Its
    // constructor makes a single thread pool, which starts no thread before the first task.
    Pin {
        target: UTIL,
        mixin: "org/embeddedt/modernfix/common/mixin/feature/cause_lag_by_disabling_threads/UtilMixin",
        sha256: "567095dcbcd97d169db7059ce1e192c086ca5c11b8cbc50842fbb2764c00220b",
        declared: &[],
        used: &[
            (
                "org/embeddedt/modernfix/util/SingleThreadedWorkerService",
                "2c3c7d85e9d61259c7e32a296019f0ad07a2a81f763a87f5edb9f79c6890ce4b",
            ),
            MODERNFIX_HOOKS[0],
            MODERNFIX_HOOKS[1],
            MODERNFIX_HOOKS[2],
        ],
        refmap: None,
        opened: None,
    },
    // ModernFix 5.27.21. Wraps the thread factory given to `ForkJoinPool`. The wrapper runs when
    // the pool makes a thread.
    Pin {
        target: UTIL,
        mixin: "org/embeddedt/modernfix/common/mixin/perf/thread_priorities/UtilMixin",
        sha256: "bd1d6deb78ed53bcc59253dee0faacfa6883ede62ff388e702c3f7db7dba6f85",
        declared: &[],
        used: &MODERNFIX_HOOKS,
        refmap: None,
        opened: None,
    },
    // Distant Horizons 3.4.0. A hook on `forName`, which the initializer does not call.
    Pin {
        target: TRACING_EXECUTOR,
        mixin: "com/seibel/distanthorizons/fabric/mixins/server/MixinTracingExecutor",
        sha256: "175ec53847cbd6bd92c2325af4c7a7dd37a051d5641eb490840790897820c76d",
        declared: &[],
        used: &[],
        refmap: Some(DISTANT_HORIZONS_REFMAP),
        opened: None,
    },
    // C2ME 0.4.2-alpha.0.126. An interface with one static `@Invoker`.
    Pin {
        target: TRACING_EXECUTOR,
        mixin: "com/ishland/c2me/base/mixin/access/INameableExecutor",
        sha256: "8be5e83bce6e6b4c2ee3b7ba7454b972e0f2910262e2e6b030550fa63889959c",
        declared: &[],
        used: &[C2ME_PLUGIN],
        refmap: None,
        opened: None,
    },
    // Lithium 0.26.5. Replaces `sin` and `cos`. `Mth.<clinit>` ends by running
    // `CompactSineLUT.<clinit>`, which reads the private `Mth.SIN` and throws an
    // `IllegalAccessError` unless `lithium.accesswidener` opened it.
    Pin {
        target: MTH,
        mixin: "net/caffeinemc/mods/lithium/mixin/math/sine_lut/MthMixin",
        sha256: "89b2f92aef78dabf906e5638845c12724978d2486840e13b143c513dc4a5da65",
        declared: &[],
        used: &[(
            "net/caffeinemc/mods/lithium/common/util/math/CompactSineLUT",
            "4a04cba5577ff05dad4e367909ae6032d95b6192d8ff8f22251295449ddef619",
        )],
        refmap: None,
        opened: Some("net/minecraft/util/Mth#SIN:[F"),
    },
    // mcwifipnp 2.1.4. A cancellable hook on `createOfflinePlayerUUID`, which the initializer
    // does not call.
    Pin {
        target: UUID_UTIL,
        mixin: "io/github/satxm/mcwifipnp/mixin/MixinUUIDUtil",
        sha256: "cf055b2f4b6ccf04d2205def3e570fc821cc4fcd8118c29caf3fd131830b19f4",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
];

/// The pack's Mixins on six classes that `build` uses. [`PINS`] says nothing about that call, and
/// this says nothing about any other.
pub(crate) const BUILD_PINS: &[Pin] = &[
    // ModernFix 5.27.21. The private `create` always answers from strong maps, which compare
    // identifiers with `equals` and keep the first key.
    Pin {
        target: RESOURCE_KEY,
        mixin: "org/embeddedt/modernfix/common/mixin/perf/mojang_registry_size/ResourceKeyMixin",
        sha256: "03b8cb3799f01e973eb73d077b51e0f9d276af71d28f4b2d0c3dd0530119e887",
        declared: &[],
        used: &MODERNFIX_HOOKS,
        refmap: None,
        opened: None,
    },
    // ModernFix 5.27.21. A static `@Invoker` of the constructor, for the Mixin above.
    Pin {
        target: RESOURCE_KEY,
        mixin: "org/embeddedt/modernfix/common/mixin/perf/mojang_registry_size/ResourceKeyInvoker",
        sha256: "c79468651f113641fdd767791950c947c5bb971f154690e80bf6d3096e6adc45",
        declared: &[],
        used: &MODERNFIX_HOOKS,
        refmap: None,
        opened: None,
    },
    // MRU 1.0.45. Adds a getter of `identifier`. The mod's class tweak adds the interface as well
    // ([`INJECTED`]).
    Pin {
        target: RESOURCE_KEY,
        mixin: "cc/cassian/mru/mixin/ResourceKeyMixin",
        sha256: "a4a3833539a1c0eb3e7afc0676825ba5d3a8cf276a0eca86d1d92d707803d283",
        declared: &[IDENTIFIABLE.0],
        used: &[IDENTIFIABLE],
        refmap: None,
        opened: None,
    },
    // C2ME 0.4.2-alpha.0.126. `toString` keeps its text in a new field. Same text.
    Pin {
        target: IDENTIFIER,
        mixin: "com/ishland/c2me/opts/allocs/mixin/MixinIdentifier",
        sha256: "48b610d5607cf0520753f405a25b2657c8267e202b699070c27b0ea1c24df84a",
        declared: &[],
        used: &[C2ME_PLUGIN],
        refmap: None,
        opened: None,
    },
    // C2ME 0.4.2-alpha.0.126. Adds `getStringBytes` and its field. The interface has no parent,
    // default method or initializer.
    Pin {
        target: IDENTIFIER,
        mixin: "com/ishland/c2me/rewrites/chunk_serializer/mixin/IdentifierMixin",
        sha256: "1254ff794642761fe3fd587250fffef80b8400d87d2574152b7066f61831dc0b",
        declared: &[
            "com/ishland/c2me/rewrites/chunk_serializer/common/utils/StringBytesConvertible",
        ],
        used: &[(
            "com/ishland/c2me/rewrites/chunk_serializer/common/utils/StringBytesConvertible",
            "f18774c3fa3ffac3e67925f8786bf0548c2d39bca90ba8c9e70a49218ac0bfad",
        )],
        refmap: None,
        opened: None,
    },
    // ModernFix 5.27.21, off by default. The constructor ends by swapping both strings for equal
    // ones from a set that compares with `Objects.equals`.
    Pin {
        target: IDENTIFIER,
        mixin: "org/embeddedt/modernfix/common/mixin/perf/deduplicate_location/MixinIdentifier",
        sha256: "b79a32d85122b649230ca03a96653a2ce2831853ba58fee8583db4fb0a7a8244",
        declared: &[],
        used: &[
            (
                "org/embeddedt/modernfix/dedup/IdentifierCaches",
                "c34e00f3517517dbf0ab73db1d4cd829c0ecd285449119d399db23d3d17cb226",
            ),
            (
                "org/embeddedt/modernfix/dedup/DeduplicationCache",
                "bf796dddeedc88cd7fd40468ed5902e5f8d1ea849e7eeab373034a9282952d0c",
            ),
            (
                "org/embeddedt/modernfix/dedup/DeduplicationCache$1",
                "bedf2047b92562925a24bf1c424690e6c2b53439b5c4baac072a59754c3d2c23",
            ),
            MODERNFIX_HOOKS[0],
            MODERNFIX_HOOKS[1],
            MODERNFIX_HOOKS[2],
        ],
        refmap: None,
        opened: None,
    },
    // WorldWeaver 26.302.2. A hook on `elementsDirPath` that sets the value it returned.
    Pin {
        target: REGISTRIES,
        mixin: "de/ambertation/wover/core/mixin/registry/RegistryDataLoaderMixinEarly",
        sha256: "6369052d516d4044a5882a376e02918abdd3db780627d5accdf26e18ba37ec69",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric registry sync. Changes what `elementsDirPath` and `tagsDirPath` return.
    Pin {
        target: REGISTRIES,
        mixin: "net/fabricmc/fabric/mixin/registry/sync/RegistriesMixin",
        sha256: "d9af2057f8fb3cd3fd0f58372a35724e15ee7df1724558aeca53dfc0dd2b7e24",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Repurposed Structures 7.8.5. The initializer ends by making one new registry of the mod's
    // own with two entries. It names no other registry.
    Pin {
        target: BUILT_IN_REGISTRIES,
        mixin: "com/telepathicgrunt/repurposedstructures/mixins/resources/BuiltInRegistriesMixin",
        sha256: "94348ae0ca846e5d1fa727f001a6e92685089420657b4a583e68cd1cda8e38d6",
        declared: &[],
        used: &[
            (
                "com/telepathicgrunt/repurposedstructures/modinit/RSConditionsRegistry",
                "0ac52ed0dcc2ffe1fab7edd8ff3215de11436aec8cd6bc1f3640ec019a25236f",
            ),
            (
                "com/telepathicgrunt/repurposedstructures/modinit/registry/CustomRegistry",
                "7153b5ba0ed8ac72a02f63e422d150e3e68baa34dc140602114f0987d6f1411c",
            ),
            (
                "com/telepathicgrunt/repurposedstructures/modinit/registry/CustomRegistry$1",
                "d15cc6bfe799cbb007984321345be5b6afed65dfee0626320e83aa7493fbdd44",
            ),
            (
                "com/telepathicgrunt/repurposedstructures/services/ResourcefulRegistriesService",
                "908b2ca6edc471694b4167affe639bbd70cca456f448f85d104637cff8bdbb02",
            ),
            (
                "com/telepathicgrunt/repurposedstructures/services/fabric/FabricResourcefulRegistriesService",
                "363afb26d707d3e5f3dbf8ff8bfccbfea0926de29c5108e28426106128ec97e6",
            ),
            (
                "com/telepathicgrunt/repurposedstructures/modinit/registry/fabric/CustomResourcefulRegistry",
                "d69ff2c8d7c95bddaa5e1886c40d720ccc12f1fbc39818fb2aa32ec770e40425",
            ),
        ],
        refmap: None,
        opened: None,
    },
    // TerraBlender 26.3.0.0.9. A hook on `registerSimple` that acts on `MATERIAL_RULE_TYPE` only.
    // `ENTITY_TYPE` comes from `registerDefaultedWithIntrusiveHolders`.
    Pin {
        target: BUILT_IN_REGISTRIES,
        mixin: "terrablender/mixin/MixinBuiltInRegistries",
        sha256: "7fe033f1a63a37c3383496869835a862f07480ece19f9d2e94f7fee1cf508ddd",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // WorldWeaver 26.302.2. Runs its listeners at the head of `freeze`.
    Pin {
        target: BUILT_IN_REGISTRIES,
        mixin: "de/ambertation/wover/item/mixin/registry/BuiltInRegistriesFreezeMixin",
        sha256: "5858bfdb73de5a6029c47cc3f2020fbfb33d8a4159b775299fd16450b179268a",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric item API. An empty hook at the head of `freeze`.
    Pin {
        target: BUILT_IN_REGISTRIES,
        mixin: "net/fabricmc/fabric/mixin/item/BuiltInRegistriesMixin",
        sha256: "e082c373b9b6963f4237714831c3b18b5b05eea40813b85aaed5f1d3d660eca4",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric mod protocol API. Sets its own flag at the end of `freeze`.
    Pin {
        target: BUILT_IN_REGISTRIES,
        mixin: "net/fabricmc/fabric/mixin/modprotocol/BuiltInRegistriesMixin",
        sha256: "b88baf5da520d3532fe569a4e71a26058820fac44081b0bfc9599283c10eaf49",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric object builder API. Runs its attribute listeners at the head of `freeze`.
    Pin {
        target: BUILT_IN_REGISTRIES,
        mixin: "net/fabricmc/fabric/mixin/object/builder/BuiltInRegistriesMixin",
        sha256: "323d97d962c294080d8eb2e07e2e55a780ebd0e19b4fe7d262944d8bffe41654",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric registry sync. A static `@Accessor` of `WRITABLE_REGISTRY`.
    Pin {
        target: BUILT_IN_REGISTRIES,
        mixin: "net/fabricmc/fabric/mixin/registry/sync/BuiltInRegistriesAccessor",
        sha256: "a19333d632376eee3f34d810f217ce1b3715cb5b633a2e0bc439d545fcc44272",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric registry sync. A flag of its own that cancels a second `createContents`.
    Pin {
        target: BUILT_IN_REGISTRIES,
        mixin: "net/fabricmc/fabric/mixin/registry/sync/BuiltInRegistriesMixin",
        sha256: "f98e03496d82edaf017981ed6e55be29702b38a4a4562ec788a34fdc50de3868",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // MRU 1.0.45. Adds `mru$identifier`, which reads the key. MRU also adds the interface with a
    // class tweak ([`INJECTED`]).
    Pin {
        target: HOLDER_REFERENCE,
        mixin: "cc/cassian/mru/mixin/HolderMixin",
        sha256: "37da6237006dba8439a9167697eecca05edc4b09b76303a16773a3cc50d8e28b",
        declared: &[IDENTIFIABLE.0],
        used: &[IDENTIFIABLE],
        refmap: None,
        opened: None,
    },
    // SuperMartijn642's Core Lib 1.1.27. Adds one method that replaces the key and value. Its
    // `MappedRegistryMixin` calls it from hooks on `register`.
    Pin {
        target: HOLDER_REFERENCE,
        mixin: "com/supermartijn642/core/mixin/HolderReferenceMixin",
        sha256: "25ad9165c0437718be0b5ed9a10182c665d7a8f7d9240e3bb8b6bc175fa7c95d",
        declared: &["com/supermartijn642/core/extensions/CoreLibHolderReference"],
        used: &[(
            "com/supermartijn642/core/extensions/CoreLibHolderReference",
            "772c360f394223a9c8f517119ab6b1a170c3ff5cd1dbfd75d263eb5b71013bbc",
        )],
        refmap: None,
        opened: None,
    },
    // WorldWeaver 26.302.2. `@Accessor`s of `tags`.
    Pin {
        target: HOLDER_REFERENCE,
        mixin: "de/ambertation/wover/biome/mixin/HolderReferenceAccessor",
        sha256: "d1e8bbc9a1f17dcbc8a4fcef9d148060b4874a537d8ac10161b2ce37dff6f6eb",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Lithostitched 2.0.8. An `@Accessor` that sets `value`.
    Pin {
        target: HOLDER_REFERENCE,
        mixin: "dev/worldgen/lithostitched/mixin/common/HolderReferenceAccessor",
        sha256: "77fe8e993a2bb1542fb879afec68e4c35b0ae25ba06c9cc8d4f244b50c7ddae7",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // SuperMartijn642's Core Lib 1.1.27. Hooks on `register`, and a map and a flag of its own.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "com/supermartijn642/core/mixin/MappedRegistryMixin",
        sha256: "d7c4fc75edb66403a2594032230c38d1b0e1eb4e946d450673a8eea3c87dd4c0",
        declared: &["com/supermartijn642/core/extensions/CoreLibMappedRegistry"],
        used: &[(
            "com/supermartijn642/core/extensions/CoreLibMappedRegistry",
            "dc3d23975c69e2aaa484b76eece8b522fffdcf5963b5b6beff9fc485d38a034b",
        )],
        refmap: None,
        opened: None,
    },
    // WorldWeaver 26.302.2. A hook on `register`, and a map of its own.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "de/ambertation/wover/core/mixin/registry/MappedRegistryMixin",
        sha256: "8a22119efb152fb1b170a8b26b0707c8db444868c81a915ce043b1e79f42e35d",
        declared: &["de/ambertation/wover/common/registry/api/CustomRegistryData"],
        used: &[(
            "de/ambertation/wover/common/registry/api/CustomRegistryData",
            "b5bed3ef038a574bd23dc40123e95278a223aed6084cef3330f5d97993e28472",
        )],
        refmap: None,
        opened: None,
    },
    // Lithostitched 2.0.8. `@Accessor`s that read `registrationInfos`, `byValue` and `toId`.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "dev/worldgen/lithostitched/mixin/common/MappedRegistryAccessor",
        sha256: "760f212e2aa4343312b836f00d2df87c7daa067ed1108d3f9c660a535a9675f6",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Lithium 0.26.5. A hook at the end of `refreshTagsInHolders`.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "net/caffeinemc/mods/lithium/mixin/util/initialization/MappedRegistryMixin",
        sha256: "ecf6c076a394f24524be3ea736a4c82f208cdd2399e4187f546889774693f173",
        declared: &[WRITABLE_REGISTRY],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric dimensions. An `@Accessor` of `registrationInfos`.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "net/fabricmc/fabric/mixin/dimension/MappedRegistryAccessor",
        sha256: "e066102ecc36225a2fef398d22afda303267e5bbf970e99ad40905991816f7bd",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric registry sync. An `@Accessor` that reads `frozen`.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "net/fabricmc/fabric/mixin/registry/sync/MappedRegistryAccessor",
        sha256: "61f9d4fc200cc0d4207d8ee589e51cb547d5b293bdd929db8bb92f0d199c9b64",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric registry sync. Hooks on `register` and on lookups by id or key. The constructor ends by
    // making two events of its own.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "net/fabricmc/fabric/mixin/registry/sync/MappedRegistryMixin",
        sha256: "8a22cbc96056e52836f7c433cce3442f55e21ece25afa659d37faa8ae7260de1",
        declared: &[
            WRITABLE_REGISTRY,
            "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry",
            "net/fabricmc/fabric/impl/registry/sync/ListenableRegistry",
            FABRIC_REGISTRY.0,
        ],
        used: &[
            (
                "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry",
                "88242c8f6f237ee3ba9fdd0c42692d7c9c7551321d6cfd0da679667366c7bdbc",
            ),
            (
                "net/fabricmc/fabric/impl/registry/sync/ListenableRegistry",
                "e565c91830a12de56806efd7c0ec91ffddb818297d09848197e4a1772e989693",
            ),
            FABRIC_REGISTRY,
        ],
        refmap: None,
        opened: None,
    },
    // Fabric tag API. Adds methods for tag aliases, and a logger.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "net/fabricmc/fabric/mixin/tag/MappedRegistryMixin",
        sha256: "e47b8f8272523a671ece82bb480e1e8e21d88b592859957ddedb9f6522858f43",
        declared: &[
            "net/fabricmc/fabric/impl/tag/MappedRegistryExtension",
            "net/fabricmc/fabric/impl/tag/TagAliasEnabledRegistryLookup",
        ],
        used: &[
            (
                "net/fabricmc/fabric/impl/tag/MappedRegistryExtension",
                "cec7c0b7b35e6e0a0a10dd54d9d69672d295ce3fe7857d5c090c0f7a58f729a4",
            ),
            (
                "net/fabricmc/fabric/impl/tag/TagAliasEnabledRegistryLookup",
                "79c4472ab626ceb36515b3de75108f88a8e13cf84ac237d76b57680e5c583411",
            ),
        ],
        refmap: None,
        opened: None,
    },
    // BetterNether 26.302.2. A hook on `freeze`.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "org/betterx/betternether/mixin/common/MappedRegistryMixin",
        sha256: "febe44a08abcf7f8c65ab1d1665bf38ca240b2539cfddfc9067f37be839b6f46",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // ModernFix 5.27.21. The constructor ends by replacing `registrationInfos`, which
    // `createIntrusiveHolder` does not read.
    Pin {
        target: MAPPED_REGISTRY,
        mixin: "org/embeddedt/modernfix/common/mixin/perf/compact_mojang_registries/MappedRegistryMixin",
        sha256: "aaf47641b9bb5277cacb0dc362e864d778c4dfeea4ed1c0d63f8a7b18a746858",
        declared: &[],
        used: &[
            (
                "org/embeddedt/modernfix/registry/LifecycleMap",
                "75dff110e6f62a565a0e5004f0be33268b0e80376ccbea224f2c6f1192d455c9",
            ),
            MODERNFIX_HOOKS[0],
            MODERNFIX_HOOKS[1],
            MODERNFIX_HOOKS[2],
        ],
        refmap: None,
        opened: None,
    },
    // Fabric registry sync. Empty but for its interface, which Fabric also adds with a class tweak
    // ([`INJECTED`]).
    Pin {
        target: REGISTRY,
        mixin: "net/fabricmc/fabric/mixin/registry/sync/RegistryMixin",
        sha256: "444d5364adc29a3987016b233c330582a3614ed357b6b9e2f4e0f2ca5a2cdcf0",
        declared: &[FABRIC_REGISTRY.0],
        used: &[FABRIC_REGISTRY],
        refmap: None,
        opened: None,
    },
];

/// Two Mixins that only work together, whose plugin cannot answer differently for them. The proof
/// needs one more live check while the launch cannot say how it voted.
#[derive(Debug)]
pub struct VotePair {
    /// The one config that lists both.
    pub config: Pinned,
    /// Internal names.
    pub mixins: [&'static str; 2],
    /// The classes that decide the vote beside the plugin, which the bridge pins itself.
    pub voters: &'static [Pinned],
    /// The files with which the mod can turn off one of the packages. The jar has none of them.
    pub packages: &'static [&'static str],
}

/// ModernFix 5.27.21. `ResourceKeyMixin` calls the constructor through `ResourceKeyInvoker`, and
/// fails without it. Either both apply or neither does (`javap -c -p`):
///
/// * `shouldApplyMixin` does not read the target. It asks for the option of the Mixin's package,
///   `mixin.perf.mojang_registry_size`. It never looks up an option by the name of the class.
/// * It then looks the class up in a map of refused ones. The scan that fills it reads three
///   annotations of the class and of the `package-info` of each package. The two files have none
///   of them.
/// * Mixin takes every vote as yes if the plugin failed to construct. The config is `required`, so
///   a Mixin that fails stops the game.
pub static KEY_PAIR: VotePair = VotePair {
    config: (
        "modernfix-common.mixins.json",
        "543d8fc0b77c3a6235601c801f748b389451fe9172c9c5344b9df7ebf217d10a",
    ),
    mixins: [
        "org/embeddedt/modernfix/common/mixin/perf/mojang_registry_size/ResourceKeyMixin",
        "org/embeddedt/modernfix/common/mixin/perf/mojang_registry_size/ResourceKeyInvoker",
    ],
    voters: &[
        (
            "org/embeddedt/modernfix/core/config/ModernFixEarlyConfig",
            "237c54f6883c0c7511a42119152062e88b52c3111ef9b860b7da9a3ece0cc7f0",
        ),
        (
            "org/embeddedt/modernfix/core/config/ModernFixEarlyConfig$DefaultSettingMapBuilder",
            "3ac251aa6715200d6daba84233432b4cba6871e8e0117a1e5f94f4ad2ae86cce",
        ),
        (
            "org/embeddedt/modernfix/core/config/ModernFixEarlyConfig$PackageMetadata",
            "83ef4e9e06bf44db600f5ad85be68c8bbea40ecf480b273cede81a845ef6d52c",
        ),
        (
            "org/embeddedt/modernfix/core/config/Option",
            "f62bcbb9f08b2f68f47193a5a1b793c425989ed57f62d687c9747937b3b83c7e",
        ),
        (
            "org/embeddedt/modernfix/core/config/OptionType",
            "68dc5eaacea48cdbc5827af9f2b1c77d3df731daa14599e37bb44f8daa2cef7c",
        ),
        (
            "org/embeddedt/modernfix/core/config/OptionType$1",
            "b8e388b09bec472f6fcbcf0e1f7ae3cd7a45327986e4061f650008b33c4135ad",
        ),
        (
            "org/embeddedt/modernfix/core/config/OptionType$2",
            "8e22177b8a11f6aca9062d631d4e12ce7b3e0935bfd3680680d341c7b7e09ba1",
        ),
    ],
    packages: &[
        "org/embeddedt/modernfix/common/mixin/package-info.class",
        "org/embeddedt/modernfix/common/mixin/perf/package-info.class",
        "org/embeddedt/modernfix/common/mixin/perf/mojang_registry_size/package-info.class",
    ],
};

/// Evidence for one class that a call of [`helper_call`] runs. The bridge must also check the live
/// configs, plugins, refmaps, widened fields and loader bytes before dispatching.
#[derive(Debug)]
pub struct HelperEdit {
    generation: u64,
    selection: Arc<Selection>,
    owner: &'static str,
    /// Each covered class with every Mixin that may be on it.
    edited: Vec<(&'static str, Vec<&'static Pin>)>,
    /// The covered classes with none.
    untouched: Vec<&'static str>,
    /// Set by the bridge for a proof that [`Self::keeps_keys`].
    loot_key_live: bool,
    /// Two Mixins on [`Self::owner`] that the launch could not decide.
    pair: Option<&'static VotePair>,
    /// Set by the bridge for a proof with a `pair`.
    pair_shares_vote: bool,
}

impl HelperEdit {
    /// The class this clears.
    pub fn owner(&self) -> &'static str {
        self.owner
    }

    /// Whether this only holds in a main initializer that runs after bootstrap and before the
    /// registry freeze. The bridge knows the phase and has to check it.
    pub fn before_freeze(&self) -> bool {
        matches!(
            self.owner,
            RESOURCE_KEY | BUILT_IN_REGISTRIES | MAPPED_REGISTRY | HOLDER_REFERENCE | REGISTRY
        )
    }

    /// Whether a Mixin may keep every `ResourceKey` for good, so this only holds for a `build`
    /// whose loot table key has a settled history ([`StdHost::loot_key_settled`]).
    pub fn keeps_keys(&self) -> bool {
        self.owner == RESOURCE_KEY
    }

    /// Say whether the JVM has an object for that key. The caller must hold it until the product
    /// does.
    pub fn set_loot_key_live(&mut self, live: bool) {
        self.loot_key_live = live;
    }

    pub(crate) fn loot_key_live(&self) -> bool {
        self.loot_key_live
    }

    /// The Mixins this only holds for if one vote covers both. The bridge has to check that, and
    /// then call [`Self::set_pair_shares_vote`].
    pub fn pair(&self) -> Option<&'static VotePair> {
        self.pair
    }

    /// Say that the live plugin answers alike for [`Self::pair`]. The proof does not hold before.
    pub fn set_pair_shares_vote(&mut self) {
        self.pair_shares_vote = true;
    }

    /// The one interface, with its SHA-256, that a class tweak may add to [`Self::owner`].
    pub fn injected(&self) -> Option<(&'static str, &'static str)> {
        INJECTED
            .iter()
            .find(|(owner, _)| *owner == self.owner)
            .map(|(_, interface)| *interface)
    }

    pub fn edited(&self) -> impl Iterator<Item = (&'static str, &[&'static Pin])> {
        self.edited
            .iter()
            .map(|(target, pins)| (*target, pins.as_slice()))
    }

    fn pins(&self) -> impl Iterator<Item = &'static Pin> {
        self.edited.iter().flat_map(|(_, pins)| pins).copied()
    }

    /// Classes that no Mixin or class tweak may reach.
    pub fn dependencies(&self) -> impl Iterator<Item = &'static str> {
        INITIALIZED
            .iter()
            .filter(move |(owner, _)| *owner == self.owner)
            .flat_map(|(_, classes)| *classes)
            .chain(&self.untouched)
            .copied()
            .chain(self.used().map(|(class, _)| class))
            .chain(self.injected().map(|(class, _)| class))
    }

    /// The mod classes the proof read, by internal name, with their SHA-256.
    pub fn used(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        self.pins()
            .flat_map(|pin| pin.used)
            .chain(self.pair.into_iter().flat_map(|pair| pair.voters))
            .copied()
    }

    /// Fields an access widener has to open, as `owner#name:descriptor`.
    pub fn opened(&self) -> impl Iterator<Item = &'static str> {
        self.pins().filter_map(|pin| pin.opened)
    }

    /// Whether the launch still has the Mixins this was made from.
    pub(crate) fn current(&self, host: &StdHost, r: &MethodRef) -> bool {
        helper_call(r, self.owner)
            && (self.owner != RESOURCE_KEY
                || key_pair(host).is_some_and(|pair| pair.is_some() == self.pair.is_some())
                    && (self.pair.is_none() || self.pair_shares_vote))
            && self.generation == host.launch_mixin_generation()
            && matches!(host.game_mixins(), GameMixins::Selected(s)
                if Arc::ptr_eq(s, &self.selection))
            && self.edited.iter().all(|(target, pins)| {
                host.possible_mixins(target)
                    .is_some_and(|edits| edits.len() == pins.len())
            })
            && self
                .untouched
                .iter()
                .all(|target| !host.entity_owner_hooked(target))
    }
}

/// The pin for the Mixin of `summary` on `target`, if the launch supplies exactly that file.
pub(crate) fn pinned(
    pins: &'static [Pin],
    selection: &Selection,
    target: &str,
    summary: &MixinSummary,
) -> Option<&'static Pin> {
    let pin = pins
        .iter()
        .find(|pin| pin.target == target && pin.mixin == summary.mixin)?;
    let classes = selection.launch_classes.as_ref()?;
    let (sha256, edges) = classes.mixins.get(pin.mixin)?;
    let leaves = pin.declared.iter().all(|&name| {
        IMPLEMENTED.contains(&(pin.target, name))
            || classes.entity_source(name)
                && classes
                    .interfaces
                    .get(name)
                    .is_some_and(|facts| !facts.default_initializer && facts.parents.is_empty())
    });
    (digest(pin.sha256) == Some(*sha256)
        && classes.entity_source(pin.mixin)
        && edges.soft.is_empty()
        && edges.declared == pin.declared
        && leaves
        && summary.targets == [target]
        && selection.plugin_edits_harmless(target, pin.mixin)
        && selection
            .rows()
            .any(|row| row.mixin == pin.mixin && row.targets == [target]))
    .then_some(pin)
}

/// What the launch says about [`KEY_PAIR`]. `None`: one may apply without the other, or a row is
/// missing. `Some(None)`: both surely apply, or neither can. `Some(Some(_))`: it could not say for
/// either, so the bridge has to show that one vote covers both.
fn key_pair(host: &StdHost) -> Option<Option<&'static VotePair>> {
    #[derive(PartialEq)]
    enum Vote {
        Absent,
        Applies,
        Open,
    }
    let launch = host.launch_mixin_decisions()?;
    let possible = host.possible_mixins(RESOURCE_KEY)?;
    let rows = launch.mixins_targeting(RESOURCE_KEY);
    let vote = |mixin: &str| {
        let listed = possible
            .iter()
            .filter(|edit| edit.summary.mixin == mixin)
            .count();
        let mut rows = rows.iter().filter(|(name, _)| name == mixin);
        match (listed, rows.next(), rows.next()) {
            (0, None, None) => Some(Vote::Absent),
            (1, Some((_, true)), None) => Some(Vote::Applies),
            (1, Some((_, false)), None) if launch.undecided_on(mixin, RESOURCE_KEY) => {
                Some(Vote::Open)
            }
            _ => None,
        }
    };
    let [first, second] = KEY_PAIR.mixins;
    let first = vote(first)?;
    (first == vote(second)?).then(|| (first == Vote::Open).then_some(&KEY_PAIR))
}

/// Fabric registry sync 8.0.4 and 8.0.7: the hook at the end of `MappedRegistry.register` that
/// binds the reference it returns to the registered object.
pub(crate) const BINDER: &str = "net/fabricmc/fabric/mixin/registry/sync/MappedRegistryMixin";

impl StdHost {
    /// Whether a reference that vanilla's `Registry.registerForHolder` returned is bound to the
    /// very object registered, in this launch.
    ///
    /// 26.3 binds it only in `freeze`, which Fabric moves behind the mod initializers. Fabric's
    /// `binder` binds it at the end of `register`, so it has to be surely applied. Every Mixin that
    /// may be on the four classes has to be one of `pins`. Of those, only Core Lib's and
    /// Lithostitched's can store another value later, each through an interface it adds
    /// ([`StdHost::note_holder_rebinding`]). None changes `Holder$Reference.value`, `bindValue` or
    /// what `register` returns, or stores a registry field of `BuiltInRegistries`. TerraBlender's
    /// makes the registry itself, as a plain `MappedRegistry` like vanilla's.
    ///
    /// The mod classes the listed Mixins run are not asked about. The interfaces declare no code
    /// that a class method would lose to, and one that fails inside `register` stops the game.
    pub(crate) fn register_binds(&self, pins: &'static [Pin], binder: &str) -> bool {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        self.launch_mixin_decisions().is_some_and(|launch| {
            launch
                .mixins_targeting(MAPPED_REGISTRY)
                .iter()
                .any(|(mixin, certain)| *certain && mixin == binder)
        }) && [
            MAPPED_REGISTRY,
            HOLDER_REFERENCE,
            REGISTRY,
            BUILT_IN_REGISTRIES,
        ]
        .into_iter()
        .all(|target| {
            self.possible_mixins(target).is_some_and(|edits| {
                edits
                    .iter()
                    .all(|edit| pinned(pins, selection, target, &edit.summary).is_some())
            })
        })
    }

    /// Whether every Mixin that may be on `ResourceKey` is one of `pins`, so that equal keys are one
    /// object while a static field holds it. ModernFix's strong maps keep the first key, which for a
    /// key of the game is that field's. Its other Mixin only adds an invoker, and MRU's a getter.
    pub(crate) fn resource_keys_listed(&self, pins: &'static [Pin]) -> bool {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        self.possible_mixins(RESOURCE_KEY).is_some_and(|edits| {
            edits
                .iter()
                .all(|edit| pinned(pins, selection, RESOURCE_KEY, &edit.summary).is_some())
        })
    }

    /// [`Self::resource_keys_listed`] against [`BUILD_PINS`]: equal keys are one object, and none
    /// of those files gives a key its own `hashCode` or `equals`.
    pub fn resource_keys_interned(&self) -> bool {
        self.resource_keys_listed(BUILD_PINS)
    }

    /// Clear `owner` for the call `r` when every Mixin that may be on it, and on the
    /// classes its initializer needs, is one of [`PINS`]. The classes that only `build` and
    /// `keySet` ask about have theirs in [`BUILD_PINS`]. `None` for a class without a Mixin, which needs no
    /// proof.
    pub(crate) fn helper_edit(&self, r: &MethodRef, owner: &str) -> Option<HelperEdit> {
        let pins = if StdHost::registry_key_set(r) || build_call(r) && !matches!(owner, VEC3 | UTIL)
        {
            BUILD_PINS
        } else {
            PINS
        };
        self.helper_edit_from(pins, r, owner)
    }

    fn helper_edit_from(
        &self,
        pins: &'static [Pin],
        r: &MethodRef,
        owner: &str,
    ) -> Option<HelperEdit> {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return None;
        };
        let &(owner, covered) = COVERED.iter().find(|(name, _)| *name == owner)?;
        if !helper_call(r, owner) || self.possible_mixins(owner)?.is_empty() {
            return None;
        }
        let mut edited = Vec::new();
        let mut untouched = Vec::new();
        for &target in covered {
            let edits = self.possible_mixins(target)?;
            if edits.is_empty() {
                untouched.push(target);
                continue;
            }
            let found = edits
                .iter()
                .map(|edit| pinned(pins, selection, target, &edit.summary))
                .collect::<Option<Vec<_>>>()?;
            edited.push((target, found));
        }
        let pair = match owner {
            RESOURCE_KEY => key_pair(self)?,
            _ => None,
        };
        Some(HelperEdit {
            generation: self.launch_mixin_generation(),
            selection: selection.clone(),
            owner,
            edited,
            untouched,
            loot_key_live: false,
            pair,
            pair_shares_vote: false,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::runtime::entity_builder::{FactoryEdits, facet};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, Host, LaunchMixinDecisions, NativeError, SelectedRow, Supplied, Value};
    use std::collections::{BTreeMap, BTreeSet};

    type Files = BTreeMap<String, Vec<u8>>;

    const BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/util/Util.java",
            "package net.minecraft.util; public class Util {}",
        ),
        (
            "net/minecraft/util/Mth.java",
            "package net.minecraft.util; public class Mth {}",
        ),
        (
            "net/minecraft/TracingExecutor.java",
            "package net.minecraft; public class TracingExecutor {}",
        ),
        (
            "net/minecraft/world/phys/Vec3.java",
            "package net.minecraft.world.phys; public class Vec3 {}",
        ),
        (
            "net/minecraft/core/UUIDUtil.java",
            "package net.minecraft.core; public class UUIDUtil {}",
        ),
        (
            "net/minecraft/resources/Identifier.java",
            "package net.minecraft.resources; public class Identifier {}",
        ),
        (
            "net/minecraft/resources/ResourceKey.java",
            "package net.minecraft.resources; public class ResourceKey {}",
        ),
        (
            "net/minecraft/core/registries/Registries.java",
            "package net.minecraft.core.registries; public class Registries {}",
        ),
        (
            "net/minecraft/core/registries/BuiltInRegistries.java",
            "package net.minecraft.core.registries; public class BuiltInRegistries {}",
        ),
        (
            "net/minecraft/core/Registry.java",
            "package net.minecraft.core; public interface Registry {}",
        ),
        (
            "net/minecraft/core/WritableRegistry.java",
            "package net.minecraft.core; public interface WritableRegistry extends Registry {}",
        ),
        (
            "net/minecraft/core/MappedRegistry.java",
            "package net.minecraft.core; public class MappedRegistry implements WritableRegistry {}",
        ),
        (
            "net/minecraft/core/Holder.java",
            "package net.minecraft.core; public interface Holder { class Reference implements Holder {} }",
        ),
        (
            "net/minecraft/world/entity/MobCategory.java",
            "package net.minecraft.world.entity; public enum MobCategory { MONSTER }",
        ),
        (
            "net/minecraft/world/entity/EntityType.java",
            "package net.minecraft.world.entity; public class EntityType { public static class Builder {} }",
        ),
        (
            "net/fabricmc/fabric/mixin/object/builder/EntityTypeBuilderMixin.java",
            "package net.fabricmc.fabric.mixin.object.builder; @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.EntityType.Builder.class) public class EntityTypeBuilderMixin {}",
        ),
        (
            "org/embeddedt/modernfix/common/mixin/perf/mojang_registry_size/ResourceKeyMixin.java",
            "package org.embeddedt.modernfix.common.mixin.perf.mojang_registry_size; @org.spongepowered.asm.mixin.Mixin(net.minecraft.resources.ResourceKey.class) public class ResourceKeyMixin {}",
        ),
        (
            "org/embeddedt/modernfix/common/mixin/perf/mojang_registry_size/ResourceKeyInvoker.java",
            "package org.embeddedt.modernfix.common.mixin.perf.mojang_registry_size; @org.spongepowered.asm.mixin.Mixin(net.minecraft.resources.ResourceKey.class) public interface ResourceKeyInvoker {}",
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public void setReturnValue(R value) {} }",
        ),
        (
            "demo/Sources.java",
            r#"package demo;
            import net.minecraft.TracingExecutor;
            import net.minecraft.core.*;
            import net.minecraft.core.registries.*;
            import net.minecraft.resources.*;
            import net.minecraft.util.*;
            import net.minecraft.world.entity.MobCategory;
            import net.minecraft.world.phys.Vec3;
            import org.spongepowered.asm.mixin.Mixin;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
            interface Leaf { default void leaf() {} }
            interface Busy { Object MADE = new Object(); default void busy() {} }
            interface Child extends Leaf {}
            @Mixin(Vec3.class) class Vector implements Leaf {}
            @Mixin(Vec3.class) class BusyVector implements Busy {}
            @Mixin(Vec3.class) class ChildVector implements Child {}
            @Mixin(Util.class) class First {}
            @Mixin(Util.class) class Second {}
            @Mixin(Util.class) class Unknown {}
            @Mixin({Util.class, Mth.class}) class Both {}
            @Mixin(TracingExecutor.class) class Tracing {}
            @Mixin(TracingExecutor.class) class UnknownTracing {}
            @Mixin(Mth.class) class UnknownMth {}
            @Mixin(UUIDUtil.class) class Offline {}
            @Mixin(UUIDUtil.class) class UnknownOffline {}
            @Mixin(Identifier.class) class Name implements Leaf {}
            @Mixin(Identifier.class) class UnknownName {}
            @Mixin(Registries.class) class Keys {}
            @Mixin(Registries.class) class UnknownKeys {}
            @Mixin(BuiltInRegistries.class) class Roots {}
            @Mixin(BuiltInRegistries.class) class UnknownRoots {}
            @Mixin(MappedRegistry.class) class Stored implements WritableRegistry, Leaf {}
            @Mixin(MappedRegistry.class) class UnknownStored {}
            @Mixin(Holder.Reference.class) class Held implements Leaf {}
            @Mixin(Holder.Reference.class) class UnknownHeld {}
            @Mixin(Holder.Reference.class) class RegistryHeld implements WritableRegistry {}
            @Mixin(Registry.class) interface Lookups extends Leaf {}
            @Mixin(Registry.class) interface UnknownLookups {}
            @Mixin(ResourceKey.class) class Interned {}
            @Mixin(ResourceKey.class) class UnknownInterned {}
            @Mixin(MobCategory.class) class Capacity {
                @Inject(method="getMaxInstancesPerChunk", at=@At("HEAD"), cancellable=true)
                private void capacity(CallbackInfoReturnable<Integer> ci) { ci.setReturnValue(1); }
            }"#,
        ),
    ];

    fn call(name: &str) -> MethodRef {
        let factory = if name == "of" {
            "Lnet/minecraft/world/entity/EntityType$EntityFactory;"
        } else {
            ""
        };
        MethodRef {
            owner: BUILDER.into(),
            name: name.into(),
            descriptor: format!("({factory}Lnet/minecraft/world/entity/MobCategory;)L{BUILDER};"),
        }
    }

    fn builder(name: &str, params: &str) -> MethodRef {
        MethodRef {
            owner: BUILDER.into(),
            name: name.into(),
            descriptor: format!("({params})L{BUILDER};"),
        }
    }

    fn build() -> MethodRef {
        MethodRef {
            descriptor:
                "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;"
                    .into(),
            ..builder("build", "")
        }
    }

    fn dimensions(name: &str, params: &str) -> MethodRef {
        MethodRef {
            owner: ENTITY_DIMENSIONS.into(),
            name: name.into(),
            descriptor: format!("({params})L{ENTITY_DIMENSIONS};"),
        }
    }

    pub(crate) fn hex(bytes: &[u8]) -> String {
        crate::runtime::hotspot_api::blocks::sha256::sha256(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Pins for the fixture's own Mixins.
    fn pins(files: &Files) -> &'static [Pin] {
        let listed: [(_, _, &'static [&'static str]); 19] = [
            (VEC3, "demo/Vector", &["demo/Leaf"]),
            (VEC3, "demo/BusyVector", &["demo/Busy"]),
            (VEC3, "demo/ChildVector", &["demo/Child"]),
            (UTIL, "demo/First", &[]),
            (UTIL, "demo/Second", &[]),
            (UTIL, "demo/Both", &[]),
            (MTH, "demo/Both", &[]),
            (TRACING_EXECUTOR, "demo/Tracing", &[]),
            (UUID_UTIL, "demo/Offline", &[]),
            (RESOURCE_KEY, "demo/Interned", &[]),
            (RESOURCE_KEY, KEY_PAIR.mixins[0], &[]),
            (RESOURCE_KEY, KEY_PAIR.mixins[1], &[]),
            (IDENTIFIER, "demo/Name", &["demo/Leaf"]),
            (REGISTRIES, "demo/Keys", &[]),
            (BUILT_IN_REGISTRIES, "demo/Roots", &[]),
            (
                MAPPED_REGISTRY,
                "demo/Stored",
                &[WRITABLE_REGISTRY, "demo/Leaf"],
            ),
            (HOLDER_REFERENCE, "demo/Held", &["demo/Leaf"]),
            (HOLDER_REFERENCE, "demo/RegistryHeld", &[WRITABLE_REGISTRY]),
            (REGISTRY, "demo/Lookups", &["demo/Leaf"]),
        ];
        let listed = listed.into_iter().map(|(target, mixin, declared)| Pin {
            target,
            mixin,
            sha256: hex(&files[mixin]).leak(),
            declared,
            used: &[],
            refmap: None,
            opened: None,
        });
        listed.collect::<Vec<_>>().leak()
    }

    /// A launch that supplies `files` and selects each `(mixin, target)`. `rows` are its
    /// decisions about them.
    fn launch(files: &Files, selected: &[(&str, &str)], rows: &[String]) -> StdHost {
        launch_with(files, selected, rows, |_| {})
    }

    /// [`launch`], with `edit` run on the selection before the host has it.
    pub(crate) fn launch_with(
        files: &Files,
        selected: &[(&str, &str)],
        rows: &[String],
        edit: impl FnOnce(&mut Selection),
    ) -> StdHost {
        let mods: BTreeMap<String, ClassFile> = files
            .iter()
            .filter(|(name, _)| !name.starts_with("net/minecraft/"))
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let mut by_mixin = BTreeMap::<String, BTreeSet<String>>::new();
        for &(mixin, target) in selected {
            by_mixin
                .entry(mixin.into())
                .or_default()
                .insert(target.into());
        }
        let listed = by_mixin
            .iter()
            .map(|(mixin, targets)| SelectedRow {
                mod_id: "demo".into(),
                mixin: mixin.clone(),
                targets: targets.iter().cloned().collect(),
            })
            .collect();
        let lookup = |name: &str| mods.get(name);
        let mut selection = Selection::build(&by_mixin, listed, &lookup).with_empty_field_stores();
        selection
            .resolve_graph_classes(&lookup, &|name| files.get(name).cloned().map(Supplied::Mod));
        edit(&mut selection);
        let mut host = StdHost::new()
            .with_strict_unknown_host_calls()
            .with_game_version("26.3");
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(rows).unwrap());
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        host
    }

    pub(crate) fn row(vote: &str, (mixin, target): (&str, &str)) -> String {
        match vote {
            "early" => format!("{mixin}\tearly\t{target}\t{target}"),
            _ => format!("{mixin}\t{vote}\t{target}"),
        }
    }

    pub(crate) fn voted(files: &Files, vote: &str, selected: &[(&str, &str)]) -> StdHost {
        let rows: Vec<_> = selected.iter().map(|&edit| row(vote, edit)).collect();
        launch(files, selected, &rows)
    }

    /// Both factories with a null category, which the host answers by itself.
    fn answered(
        host: &mut StdHost,
        prove: impl Fn(&StdHost, &MethodRef) -> Vec<HelperEdit>,
    ) -> bool {
        let mut next = 0;
        let answers = ["of", "createNothing"].map(|name| {
            let r = call(name);
            let mut args = vec![Value::Ref(None)];
            if name == "of" {
                args.insert(0, crate::runtime::callback_marker::test_token("factory"));
            }
            let edits = FactoryEdits {
                entity_type: None,
                category: None,
                helpers: prove(host, &r),
            };
            match host.dispatch_audited_entity_builder(&r, None, &args, &mut next, edits) {
                Some(Ok(Value::Host(_))) => true,
                Some(Err(NativeError::UnknownHostCall(_))) => false,
                other => panic!("{name}: {other:?}"),
            }
        });
        assert_eq!(answers[0], answers[1]);
        answers[0]
    }

    #[test]
    fn listed_mixins_are_accepted_whatever_their_plugins_voted() {
        let Some(files) = javac("helper-votes", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        for vote in ["1", "0", "early"] {
            for selected in [
                &[("demo/First", UTIL)][..],
                &[("demo/First", UTIL), ("demo/Second", UTIL)],
                &[("demo/Second", UTIL), ("demo/Tracing", TRACING_EXECUTOR)],
            ] {
                let mut host = voted(&files, vote, selected);
                assert!(host.entity_owner_hooked(UTIL));
                let proof = host.helper_edit_from(pins, &call("of"), UTIL).unwrap();
                assert_eq!(proof.pins().count(), selected.len());
                let traced = selected.len() == 2 && selected[1].1 == TRACING_EXECUTOR;
                let dependencies: Vec<_> = proof.dependencies().collect();
                assert_eq!(dependencies.contains(&TRACING_EXECUTOR), !traced);
                assert!(dependencies.contains(&MTH));
                assert!(dependencies.contains(&"net/minecraft/util/Util$1"));
                assert!(answered(&mut host, |host, r| {
                    vec![host.helper_edit_from(pins, r, UTIL).unwrap()]
                }));
                // The class still counts for everything that brings no proof.
                assert!(!answered(&mut host, |_, _| Vec::new()));
            }
            let mut host = voted(&files, vote, &[("demo/Vector", VEC3)]);
            assert!(answered(&mut host, |host, r| {
                vec![host.helper_edit_from(pins, r, VEC3).unwrap()]
            }));
        }
    }

    #[test]
    fn anything_but_a_complete_list_of_listed_files_is_refused() {
        let Some(files) = javac("helper-refusals", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let refused =
            |host: &StdHost, owner: &str| host.helper_edit_from(pins, &call("of"), owner).is_none();
        let first = ("demo/First", UTIL);
        assert!(!refused(&voted(&files, "0", &[first]), UTIL));
        for vote in ["1", "0", "early"] {
            for other in [
                ("demo/Unknown", UTIL),
                ("demo/UnknownTracing", TRACING_EXECUTOR),
                ("demo/UnknownMth", MTH),
            ] {
                assert!(
                    refused(&voted(&files, vote, &[first, other]), UTIL),
                    "{other:?}"
                );
            }
            // An interface with an initializer, and one with a parent.
            for mixin in ["demo/BusyVector", "demo/ChildVector"] {
                assert!(
                    refused(&voted(&files, vote, &[(mixin, VEC3)]), VEC3),
                    "{mixin}"
                );
            }
        }
        // One Mixin with two targets is not the one that was read, whichever it applies to.
        let both = launch(
            &files,
            &[("demo/Both", UTIL), ("demo/Both", MTH)],
            &[format!("demo/Both\t0\t{UTIL},{MTH}")],
        );
        assert!(refused(&both, UTIL));
        // Another file under a listed name, and a file the launch cannot supply.
        for supplied in [true, false] {
            let mut changed = files.clone();
            if supplied {
                // Only the SourceFile text differs.
                let bytes = changed.get_mut("demo/First").unwrap();
                let at = bytes.windows(5).position(|w| w == b".java").unwrap();
                bytes[at + 1] = b'J';
            } else {
                changed.remove("demo/First");
            }
            assert!(refused(&voted(&changed, "1", &[first]), UTIL));
        }
        // A target the launch cannot vouch for, on the class itself or on one it runs.
        for unknown in [UTIL, TRACING_EXECUTOR, MTH] {
            let rows = [row("1", first), format!("?\t{unknown}")];
            assert!(refused(&launch(&files, &[first], &rows), UTIL), "{unknown}");
        }
        let rows = [row("0", first), "*\tglobal".into()];
        assert!(refused(&launch(&files, &[first], &rows), UTIL));
        // A Mixin the launch names and the selection does not have.
        let rows = [row("1", first), row("0", ("demo/Second", UTIL))];
        assert!(refused(&launch(&files, &[first], &rows), UTIL));
        let mut late = voted(&files, "1", &[first]);
        late.note_late_selection();
        assert!(refused(&late, UTIL));
        // No Mixin needs no proof, and no other class or member has one.
        let host = voted(&files, "1", &[first]);
        assert!(refused(&host, VEC3));
        assert!(refused(&host, TRACING_EXECUTOR));
        for (owner, name, descriptor) in [
            (BUILDER, "sized", format!("(DD)L{BUILDER};")),
            (BUILDER, "sized", format!("(FF)L{ENTITY_DIMENSIONS};")),
            (BUILDER, "of", format!("()L{BUILDER};")),
            (UTIL, "of", call("of").descriptor),
        ] {
            let r = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor,
            };
            assert!(host.helper_edit_from(pins, &r, UTIL).is_none(), "{name}");
        }
    }

    #[test]
    fn a_proof_covers_one_class_of_one_selection() {
        let Some(files) = javac("helper-scope", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [("demo/Vector", VEC3), ("demo/First", UTIL)];
        let mut host = voted(&files, "0", &selected);
        let prove = |owners: &'static [&'static str]| {
            move |host: &StdHost, r: &MethodRef| {
                owners
                    .iter()
                    .map(|owner| host.helper_edit_from(pins, r, owner).unwrap())
                    .collect::<Vec<_>>()
            }
        };
        assert!(!answered(&mut host, prove(&[VEC3])));
        assert!(!answered(&mut host, prove(&[UTIL])));
        assert!(answered(&mut host, prove(&[VEC3, UTIL])));
        // The same Mixins selected again are another selection.
        let other = voted(&files, "0", &selected);
        assert!(!answered(&mut host, |_, r| prove(&[VEC3, UTIL])(&other, r)));
        let stale = [VEC3, UTIL].map(|owner| host.helper_edit_from(pins, &call("of"), owner));
        host.note_late_selection();
        for proof in stale {
            assert!(!proof.unwrap().current(&host, &call("of")));
        }
    }

    #[test]
    fn calls_that_take_floats_are_cleared_and_no_others() {
        const ATTACHMENT: &str = "Lnet/minecraft/world/entity/EntityAttachment;";
        const POINT: &str = "Lnet/minecraft/world/phys/Vec3;";
        let Some(files) = javac("helper-floats", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [("demo/Vector", VEC3), ("demo/First", UTIL)];
        let mut host = voted(&files, "0", &selected);
        let prove = |host: &StdHost, r: &MethodRef| -> Vec<_> {
            [VEC3, UTIL]
                .into_iter()
                .filter_map(|owner| host.helper_edit_from(pins, r, owner))
                .collect()
        };
        let owners =
            |r: &MethodRef| -> Vec<_> { prove(&host, r).iter().map(HelperEdit::owner).collect() };
        for r in [
            builder("sized", "FF"),
            dimensions("scalable", "FF"),
            dimensions("fixed", "FF"),
        ] {
            assert_eq!(owners(&r), [VEC3, UTIL], "{r:?}");
        }
        // One point from floats does not run `Util`.
        for r in [
            builder("ridingOffset", "F"),
            builder("nameTagOffset", "F"),
            builder("passengerAttachments", "[F"),
            builder("attach", &format!("{ATTACHMENT}FFF")),
        ] {
            assert_eq!(owners(&r), [VEC3], "{r:?}");
        }
        assert_eq!(owners(&build()), [VEC3, UTIL]);
        let constant = MethodRef {
            owner: "net/minecraft/world/entity/EntityAttachment".into(),
            name: "PASSENGER".into(),
            descriptor: ATTACHMENT.into(),
        };
        for r in [
            builder("build", "Lnet/minecraft/resources/ResourceKey;"),
            constant,
            builder("passengerAttachments", &format!("[{POINT}")),
            builder("vehicleAttachment", POINT),
            builder("attach", &format!("{ATTACHMENT}{POINT}")),
            dimensions("scale", "F"),
            dimensions("scale", "FF"),
            dimensions(
                "withAttachments",
                "Lnet/minecraft/world/entity/EntityAttachments$Builder;",
            ),
        ] {
            assert!(entity_companions(&r).contains(&VEC3), "{r:?}");
            assert_eq!(owners(&r), [""; 0], "{r:?}");
        }

        let mut next = 0;
        let of = call("createNothing");
        let edits = FactoryEdits {
            entity_type: None,
            category: None,
            helpers: prove(&host, &of),
        };
        let made = host
            .dispatch_audited_entity_builder(&of, None, &[Value::Ref(None)], &mut next, edits)
            .unwrap()
            .unwrap();
        // Each call needs its own proofs, and the host asks for all of them.
        for (r, args) in [
            (builder("sized", "FF"), &[1.5, 2.0][..]),
            (builder("ridingOffset", "F"), &[0.25]),
            (builder("nameTagOffset", "F"), &[0.5]),
        ] {
            let args: Vec<_> = args.iter().map(|&value| Value::Float(value)).collect();
            let mut dispatch = |host: &mut StdHost, helpers| {
                let edits = FactoryEdits {
                    entity_type: None,
                    category: None,
                    helpers,
                };
                host.dispatch_audited_entity_builder(&r, Some(&made), &args, &mut next, edits)
                    .unwrap()
            };
            let proofs = prove(&host, &r);
            assert_eq!(dispatch(&mut host, proofs).unwrap(), made, "{r:?}");
            let mut proofs = prove(&host, &r);
            proofs.pop();
            assert!(
                matches!(
                    dispatch(&mut host, proofs),
                    Err(NativeError::UnknownHostCall(_))
                ),
                "{r:?}"
            );
        }
        // Without a proof, as from a lane or the interpreter, the setter still counts.
        let answer = host.invoke_instance(
            &builder("sized", "FF"),
            &made,
            &[Value::Float(1.0), Value::Float(1.0)],
        );
        assert!(
            !matches!(answer, Ok(ref value) if *value == made),
            "{answer:?}"
        );
    }

    #[test]
    fn build_needs_a_proof_for_each_edited_class() {
        const FROZEN: [&str; 5] = [
            RESOURCE_KEY,
            BUILT_IN_REGISTRIES,
            MAPPED_REGISTRY,
            HOLDER_REFERENCE,
            REGISTRY,
        ];
        const OWNERS: [&str; 7] = [
            RESOURCE_KEY,
            IDENTIFIER,
            REGISTRIES,
            BUILT_IN_REGISTRIES,
            MAPPED_REGISTRY,
            HOLDER_REFERENCE,
            REGISTRY,
        ];
        let Some(files) = javac("helper-build", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [
            ("demo/Interned", RESOURCE_KEY),
            ("demo/Name", IDENTIFIER),
            ("demo/Keys", REGISTRIES),
            ("demo/Roots", BUILT_IN_REGISTRIES),
            ("demo/Stored", MAPPED_REGISTRY),
            ("demo/Held", HOLDER_REFERENCE),
            ("demo/Lookups", REGISTRY),
        ];
        // Whether `build` answers with the proofs for `owners`.
        let answers = |host: &mut StdHost, owners: &[&str]| {
            let mut next = 0;
            let of = call("createNothing");
            let made = host
                .dispatch_audited_entity_builder(
                    &of,
                    None,
                    &[Value::Ref(None)],
                    &mut next,
                    FactoryEdits::default(),
                )
                .unwrap()
                .unwrap();
            let edits = FactoryEdits {
                entity_type: None,
                category: None,
                helpers: owners
                    .iter()
                    .map(|owner| host.helper_edit_from(pins, &build(), owner).unwrap())
                    .collect(),
            };
            let key = crate::runtime::host_ids::resource_key_named("minecraft:entity_type", "demo:thing");
            match host.dispatch_audited_entity_builder(
                &build(),
                Some(&made),
                &[key],
                &mut next,
                edits,
            ) {
                Some(Ok(Value::Host(_))) => true,
                Some(Err(NativeError::UnknownHostCall(_))) => false,
                other => panic!("{other:?}"),
            }
        };
        for vote in ["1", "0", "early"] {
            let mut host = voted(&files, vote, &selected);
            for owner in OWNERS {
                let proof = host.helper_edit_from(pins, &build(), owner).unwrap();
                assert_eq!(proof.before_freeze(), FROZEN.contains(&owner));

                assert_eq!(proof.keeps_keys(), owner == RESOURCE_KEY);
                // No other call has a proof for these, and `build` has none by another list.
                for r in [call("of"), call("createNothing"), builder("sized", "FF")] {
                    assert!(host.helper_edit_from(pins, &r, owner).is_none(), "{r:?}");
                    assert!(!proof.current(&host, &r), "{r:?}");
                }
                assert!(host.helper_edit(&build(), owner).is_none(), "{owner}");
                let others: Vec<_> = OWNERS.into_iter().filter(|name| *name != owner).collect();
                assert!(!answers(&mut host, &others), "{owner}");
            }
            assert!(answers(&mut host, &OWNERS), "{vote}");

            for (other, owner) in [
                ("demo/UnknownInterned", RESOURCE_KEY),
                ("demo/UnknownName", IDENTIFIER),
                ("demo/UnknownKeys", REGISTRIES),
                ("demo/UnknownRoots", BUILT_IN_REGISTRIES),
                ("demo/UnknownStored", MAPPED_REGISTRY),
                ("demo/UnknownHeld", HOLDER_REFERENCE),
                // Listed, but only `MappedRegistry` has that interface already.
                ("demo/RegistryHeld", HOLDER_REFERENCE),
                ("demo/UnknownLookups", REGISTRY),
            ] {
                let mut selected = selected.to_vec();
                selected.push((other, owner));
                let host = voted(&files, vote, &selected);
                let proof = host.helper_edit_from(pins, &build(), owner);
                assert!(proof.is_none(), "{other}");
            }
        }
        let overload = MethodRef {
            descriptor: format!("()L{BUILDER};"),
            ..build()
        };
        let host = voted(&files, "1", &selected);
        for owner in OWNERS {
            assert!(host.helper_edit_from(pins, &overload, owner).is_none());
        }
    }

    fn key_set(owner: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: "keySet".into(),
            descriptor: "()Ljava/util/Set;".into(),
        }
    }

    #[test]
    fn a_registrys_keys_need_a_proof_for_each_edited_class() {
        const OWNERS: [&str; 6] = [
            RESOURCE_KEY,
            IDENTIFIER,
            BUILT_IN_REGISTRIES,
            MAPPED_REGISTRY,
            HOLDER_REFERENCE,
            REGISTRY,
        ];
        let Some(files) = javac("helper-keys", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [
            ("demo/Interned", RESOURCE_KEY),
            ("demo/Name", IDENTIFIER),
            ("demo/Keys", REGISTRIES),
            ("demo/Roots", BUILT_IN_REGISTRIES),
            ("demo/Stored", MAPPED_REGISTRY),
            ("demo/Held", HOLDER_REFERENCE),
            ("demo/Lookups", REGISTRY),
            ("demo/Vector", VEC3),
            ("demo/First", UTIL),
        ];
        let calls = [
            REGISTRY,
            MAPPED_REGISTRY,
            "net/minecraft/core/DefaultedMappedRegistry",
        ]
        .map(key_set);
        for vote in ["1", "0", "early"] {
            let mut host = voted(&files, vote, &selected);
            for r in &calls {
                for owner in OWNERS {
                    let proof = host.helper_edit_from(pins, r, owner).unwrap();
                    assert_eq!(proof.before_freeze(), owner != IDENTIFIER, "{owner}");
                    assert!(proof.current(&host, r), "{owner}");
                    // It clears no other call, and the fixture's files are not the listed ones.
                    assert!(!proof.current(&host, &call("of")), "{owner}");
                    assert!(host.helper_edit(r, owner).is_none(), "{owner}");
                }
                for owner in [REGISTRIES, VEC3, UTIL, UUID_UTIL] {
                    assert!(host.helper_edit_from(pins, r, owner).is_none(), "{owner}");
                }
            }
            for (name, descriptor) in [
                ("registryKeySet", "()Ljava/util/Set;"),
                ("keySet", "()Ljava/lang/Object;"),
                ("containsKey", "(Lnet/minecraft/resources/Identifier;)Z"),
            ] {
                let r = MethodRef {
                    name: name.into(),
                    descriptor: descriptor.into(),
                    ..key_set(MAPPED_REGISTRY)
                };
                assert!(host.helper_edit_from(pins, &r, MAPPED_REGISTRY).is_none());
            }
            for (other, owner) in [
                ("demo/UnknownInterned", RESOURCE_KEY),
                ("demo/UnknownName", IDENTIFIER),
                ("demo/UnknownRoots", BUILT_IN_REGISTRIES),
                ("demo/UnknownStored", MAPPED_REGISTRY),
                ("demo/UnknownHeld", HOLDER_REFERENCE),
                ("demo/UnknownLookups", REGISTRY),
            ] {
                let mut selected = selected.to_vec();
                selected.push((other, owner));
                let host = voted(&files, vote, &selected);
                let proof = host.helper_edit_from(pins, &calls[1], owner);
                assert!(proof.is_none(), "{other}");
            }
            // A proof does not outlive its selection.
            let proof = host.helper_edit_from(pins, &calls[1], MAPPED_REGISTRY);
            let proof = proof.unwrap();
            host.install_game_mixins(GameMixins::Pending);
            assert!(!proof.current(&host, &calls[1]));
            let pending = host.helper_edit_from(pins, &calls[1], MAPPED_REGISTRY);
            assert!(pending.is_none());
        }
    }

    #[test]
    fn an_undecided_key_pair_needs_one_vote() {
        let Some(files) = javac("helper-key-pair", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let [mixin, invoker] = KEY_PAIR.mixins.map(|mixin| (mixin, RESOURCE_KEY));
        let both = [mixin, invoker];
        let prove = |host: &StdHost| host.helper_edit_from(pins, &build(), RESOURCE_KEY);
        // Whether `build` answers when the bridge did or did not vouch for the pair.
        let answers = |host: &mut StdHost, vouched: bool| {
            let mut next = 0;
            let made = host
                .dispatch_audited_entity_builder(
                    &call("createNothing"),
                    None,
                    &[Value::Ref(None)],
                    &mut next,
                    FactoryEdits::default(),
                )
                .unwrap()
                .unwrap();
            let mut proof = prove(host).unwrap();
            if vouched {
                proof.set_pair_shares_vote();
            }
            assert_eq!(
                proof.current(host, &build()),
                vouched || proof.pair().is_none()
            );
            let edits = FactoryEdits {
                entity_type: None,
                category: None,
                helpers: vec![proof],
            };
            let key = crate::runtime::host_ids::resource_key_named("minecraft:entity_type", "demo:thing");
            match host.dispatch_audited_entity_builder(
                &build(),
                Some(&made),
                &[key],
                &mut next,
                edits,
            ) {
                Some(Ok(Value::Host(_))) => true,
                Some(Err(NativeError::UnknownHostCall(_))) => false,
                other => panic!("{other:?}"),
            }
        };

        // Certain votes need no live check, and say nothing about the plugin's classes.
        let mut settled = voted(&files, "1", &both);
        let proof = prove(&settled).unwrap();
        assert!(proof.pair().is_none());
        assert_eq!(proof.used().count(), 0);
        assert!(answers(&mut settled, false));

        let mut open = voted(&files, "0", &both);
        let proof = prove(&open).unwrap();
        assert!(std::ptr::eq(proof.pair().unwrap(), &KEY_PAIR));
        for voter in KEY_PAIR.voters {
            assert!(proof.used().any(|used| used == *voter), "{voter:?}");
            assert!(proof.dependencies().any(|class| class == voter.0));
        }
        assert!(!answers(&mut open, false));
        let mut open = voted(&files, "0", &both);
        assert!(answers(&mut open, true));
        // A proof from one launch does not hold in another, whatever was vouched for.
        let mut proof = prove(&open).unwrap();
        proof.set_pair_shares_vote();
        assert!(!proof.current(&settled, &build()));

        // Another Mixin on the class changes nothing about the pair.
        let third = ("demo/Interned", RESOURCE_KEY);
        let rows = [row("0", mixin), row("0", invoker), row("1", third)];
        let host = launch(&files, &[mixin, invoker, third], &rows);
        assert!(prove(&host).unwrap().pair().is_some());
        let host = voted(&files, "0", &[third]);
        assert!(prove(&host).unwrap().pair().is_none());

        for (selected, rows) in [
            // One without the other.
            (&both[..1], vec![row("0", mixin)]),
            (&both[1..], vec![row("0", invoker)]),
            (&both[..1], vec![row("1", mixin)]),
            (&both[1..], vec![row("1", invoker)]),
            // Known for one of them only.
            (&both[..], vec![row("1", mixin), row("0", invoker)]),
            (&both[..], vec![row("0", mixin), row("1", invoker)]),
            // No row for one, or for both.
            (&both[..], vec![row("0", mixin)]),
            (&both[..], vec![row("1", invoker)]),
            (&both[..], vec![]),
            (
                &both[..],
                vec![row("0", mixin), format!("{}\t0\t-", invoker.0)],
            ),
            // The target loaded too early.
            (&both[..], vec![row("early", mixin), row("early", invoker)]),
            (&both[..], vec![row("0", mixin), row("early", invoker)]),
            // A second target.
            (
                &both[..],
                vec![
                    row("0", mixin),
                    format!("{}\t0\t{RESOURCE_KEY},{UTIL}", invoker.0),
                ],
            ),
            // The launch does not know everything on the class.
            (
                &both[..],
                vec![row("0", mixin), row("0", invoker), "*\tglobal".into()],
            ),
            (
                &both[..],
                vec![
                    row("0", mixin),
                    row("0", invoker),
                    format!("?\t{RESOURCE_KEY}"),
                ],
            ),
        ] {
            let host = launch(&files, selected, &rows);
            assert!(prove(&host).is_none(), "{rows:?}");
        }
    }

    #[test]
    fn the_key_pair_names_listed_files() {
        for mixin in KEY_PAIR.mixins {
            let pin = BUILD_PINS.iter().find(|pin| pin.mixin == mixin).unwrap();
            assert_eq!(pin.target, RESOURCE_KEY);
            // Each package that `ModernFixEarlyConfig` asks for annotations, `mixin` and below.
            let mut packages = 0;
            for (at, _) in mixin.match_indices('/') {
                if mixin[..at].contains("/mixin") {
                    let file = format!("{}/package-info.class", &mixin[..at]);
                    assert!(KEY_PAIR.packages.contains(&file.as_str()), "{file}");
                    packages += 1;
                }
            }
            assert_eq!(packages, KEY_PAIR.packages.len());
        }
        for (_, sha256) in KEY_PAIR.voters.iter().chain([&KEY_PAIR.config]) {
            assert!(digest(sha256).is_some(), "{sha256}");
        }
    }

    #[test]
    fn build_is_cleared_only_past_the_schema_lookup_and_with_known_points() {
        const WRAPPER: &str = "net/fabricmc/fabric/mixin/object/builder/EntityTypeBuilderMixin";
        let Some(files) = javac("helper-build", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let vector = ("demo/Vector", VEC3);
        let first = ("demo/First", UTIL);
        let wrapper = (WRAPPER, BUILDER);
        let dispatch = |host: &mut StdHost,
                        r: &MethodRef,
                        on: Option<&Value>,
                        args: &[Value],
                        owners: &[&str]| {
            let helpers = owners
                .iter()
                .filter_map(|owner| host.helper_edit_from(pins, r, owner))
                .collect();
            let edits = FactoryEdits {
                entity_type: None,
                category: None,
                helpers,
            };
            // Later builders need other handles.
            let mut next = host.allocation_floor().0;
            let answer = host.dispatch_audited_entity_builder(r, on, args, &mut next, edits);
            host.raise_allocation_floor(next, 0);
            answer.unwrap()
        };
        let make = |host: &mut StdHost| {
            let r = call("createNothing");
            dispatch(host, &r, None, &[Value::Ref(None)], &[VEC3, UTIL]).unwrap()
        };
        let key = |id: &str| crate::runtime::host_ids::resource_key_named("minecraft:entity_type", id);
        let built = |host: &mut StdHost, on: &Value, key: Value, owners: &[&str]| match dispatch(
            host,
            &build(),
            Some(on),
            &[key],
            owners,
        ) {
            Ok(Value::Host(_)) => true,
            Err(NativeError::UnknownHostCall(_)) => false,
            other => panic!("{other:?}"),
        };
        for vote in ["1", "0", "early"] {
            let rows = [row(vote, vector), row(vote, first), row("1", wrapper)];
            let mut host = launch(&files, &[vector, first, wrapper], &rows);
            let made = make(&mut host);
            assert!(
                built(&mut host, &made, key("demo:thing"), &[VEC3, UTIL]),
                "{vote}"
            );
            for owners in [&[][..], &[VEC3], &[UTIL]] {
                assert!(
                    !built(&mut host, &made, key("demo:thing"), owners),
                    "{owners:?}"
                );
            }
            // Fabric's wrapper runs the lookup for the game's own namespace.
            assert!(!built(
                &mut host,
                &made,
                key("minecraft:thing"),
                &[VEC3, UTIL]
            ));
            assert!(!built(
                &mut host,
                &made,
                Value::Ref(Some("demo:thing".into())),
                &[VEC3, UTIL]
            ));
            // The key is read before the lookup, so a null one throws as in the game.
            assert!(matches!(
                dispatch(&mut host, &build(), Some(&made), &[Value::Ref(None)], &[VEC3, UTIL]),
                Err(NativeError::UncaughtException { class, .. })
                    if class == "java/lang/NullPointerException"
            ));
            // The game stored this null point, and its `build` throws. Decaf refused the setter.
            let point = builder("vehicleAttachment", "Lnet/minecraft/world/phys/Vec3;");
            assert!(matches!(
                dispatch(&mut host, &point, Some(&made), &[Value::Ref(None)], &[VEC3]),
                Err(NativeError::UnknownHostCall(_))
            ));
            assert!(
                !built(&mut host, &made, key("demo:thing"), &[VEC3, UTIL]),
                "{vote}"
            );
            // Another builder still knows its points.
            let made = make(&mut host);
            assert!(
                built(&mut host, &made, key("demo:thing"), &[VEC3, UTIL]),
                "{vote}"
            );

            // After a counted number no float is proven. The points it makes are still not null,
            // so the game's `build` returns, and only what the product's points are is unknown.
            host.mark_counted_numeric_for_test();
            for setter in ["ridingOffset", "nameTagOffset", "passenger", "attach"] {
                let made = make(&mut host);
                let set = match setter {
                    "passenger" => host
                        .entity_builder_passenger_floats(&made, &[Value::Float(0.5)])
                        .unwrap(),
                    "attach" => host
                        .entity_builder_attach_vec3(&made, "VEHICLE", Some([0.0, 0.5, 0.0]))
                        .unwrap(),
                    _ => {
                        let r = builder(setter, "F");
                        dispatch(&mut host, &r, Some(&made), &[Value::Float(-0.6)], &[VEC3])
                    }
                };
                assert_eq!(set.unwrap(), made, "{vote} {setter}");
                assert!(host.entity_build_blockers(&made).is_empty(), "{setter}");
                let counted = host.unknown_host_call_count();
                let id = [key("demo:thing")];
                let product = dispatch(&mut host, &build(), Some(&made), &id, &[VEC3, UTIL]);
                let product = product.unwrap();
                assert_eq!(host.unknown_host_call_count(), counted, "{vote} {setter}");
                let unknown = host.entity_type_uncertain_facets(&product).unwrap();
                assert_ne!(unknown & facet::ATTACHMENTS, 0, "{vote} {setter}");
                assert!(host.entity_type_attachments(&product).is_none());
                // The other conditions still hold for such a builder.
                for owners in [&[][..], &[VEC3], &[UTIL]] {
                    assert!(
                        !built(&mut host, &made, key("demo:thing"), owners),
                        "{owners:?}"
                    );
                }
                assert!(!built(
                    &mut host,
                    &made,
                    key("minecraft:thing"),
                    &[VEC3, UTIL]
                ));
                // A refused `Vec3` setter may have stored a null beside that point.
                assert!(matches!(
                    dispatch(&mut host, &point, Some(&made), &[Value::Ref(None)], &[VEC3]),
                    Err(NativeError::UnknownHostCall(_))
                ));
                assert_eq!(host.entity_build_blockers(&made), ["points_unknown"]);
                assert!(
                    !built(&mut host, &made, key("demo:thing"), &[VEC3, UTIL]),
                    "{vote} {setter}"
                );
            }
            // So may a callback that ran one out of the host's sight.
            let made = make(&mut host);
            host.forget_callback_builder(Some(&made), Some(&point));
            assert_eq!(host.entity_build_blockers(&made), ["points_unknown"]);
            assert!(!built(&mut host, &made, key("demo:thing"), &[VEC3, UTIL]));
        }
        // Without the wrapper `build` always runs the lookup.
        let mut host = voted(&files, "1", &[vector, first]);
        let made = make(&mut host);
        assert!(!built(&mut host, &made, key("demo:thing"), &[VEC3, UTIL]));
        // A wrapper that may be missing is no wrapper.
        let rows = [row("1", vector), row("1", first), row("0", wrapper)];
        let mut host = launch(&files, &[vector, first, wrapper], &rows);
        let r = call("createNothing");
        let answer = dispatch(&mut host, &r, None, &[Value::Ref(None)], &[VEC3, UTIL]);
        assert!(matches!(answer, Err(NativeError::UnknownHostCall(_))));
    }

    #[test]
    fn a_holder_proof_lists_what_may_not_change() {
        let Some(files) = javac("helper-holder", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [
            ("demo/Interned", RESOURCE_KEY),
            ("demo/Stored", MAPPED_REGISTRY),
            ("demo/Held", HOLDER_REFERENCE),
            ("demo/Lookups", REGISTRY),
        ];
        const HOLDER: &str = "net/minecraft/core/Holder";
        const TYPE: &str = "net/minecraft/core/Holder$Reference$Type";
        for vote in ["1", "0", "early"] {
            let host = voted(&files, vote, &selected);
            for (owner, listed, injected) in [
                (RESOURCE_KEY, &[IDENTIFIABLE.0][..], Some(IDENTIFIABLE)),
                (MAPPED_REGISTRY, &[WRITABLE_REGISTRY], None),
                (
                    HOLDER_REFERENCE,
                    &[HOLDER, TYPE, IDENTIFIABLE.0],
                    Some(IDENTIFIABLE),
                ),
                (REGISTRY, &[FABRIC_REGISTRY.0], Some(FABRIC_REGISTRY)),
            ] {
                let proof = host.helper_edit_from(pins, &build(), owner).unwrap();
                assert_eq!(proof.dependencies().collect::<Vec<_>>(), listed);
                assert_eq!(proof.injected(), injected);
            }
        }
        // `build` runs the registry and the holder whether or not another companion has a Mixin.
        for owner in &[MAPPED_REGISTRY, HOLDER_REFERENCE, REGISTRY] {
            assert!(entity_companions(&build()).contains(owner), "{owner}");
        }
    }

    /// `build` under a proof that a Mixin may keep every key, for each history of the loot key.
    #[test]
    fn a_kept_key_proof_refuses_a_lost_loot_key() {
        let Some(files) = javac("helper-key-lifetime", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let key = crate::runtime::host_ids::resource_key_named("minecraft:entity_type", "demo:thing");
        let loot = crate::runtime::entity_builder::default_entity_loot_table("demo:thing");
        let other = crate::runtime::entity_builder::default_entity_loot_table("demo:other");
        // What was made before, whether that object is live, and whether `build` answers.
        type Note = fn(&mut StdHost, &Value);
        let made: Note = StdHost::note_new_resource_key;
        let unseen: Note = StdHost::note_unseen_resource_key;
        let answered: Note = StdHost::note_answered_resource_key;
        // A counted `ResourceKey.create`, which names no key.
        let counted: Note = |host, _| {
            let create = MethodRef {
                owner: RESOURCE_KEY.into(),
                name: "create".into(),
                descriptor: crate::runtime::hotspot_api::RESOURCE_KEY_CREATE.into(),
            };
            assert!(host.unknown_host_call(&create).is_err());
        };
        let cases: [(&[(Note, &Value)], bool, bool); 11] = [
            (&[], false, true),
            (&[(made, &other), (made, &other)], false, true),
            (&[(made, &loot)], true, true),
            (&[(made, &loot)], false, false),
            (&[(made, &loot), (made, &loot)], true, false),
            (&[(unseen, &loot)], false, false),
            (&[(answered, &loot)], false, false),
            (&[(answered, &loot), (made, &loot)], true, true),
            (&[(counted, &loot)], false, false),
            (&[(made, &loot), (counted, &loot)], true, false),
            (&[(counted, &loot), (made, &loot)], true, false),
        ];
        for (history, live, expected) in cases {
            for (proven, no_loot) in [(true, false), (true, true), (false, false)] {
                let selected: &[_] = if proven {
                    &[("demo/Interned", RESOURCE_KEY)]
                } else {
                    &[]
                };
                let mut host = voted(&files, "0", selected);
                for (note, key) in history {
                    note(&mut host, key);
                }
                let mut next = 0;
                let mut call =
                    |host: &mut StdHost, r: &MethodRef, on: Option<&Value>, arg: &[Value]| {
                        let mut edits = FactoryEdits::default();
                        if proven && r.name == "build" {
                            let proof = host.helper_edit_from(pins, r, RESOURCE_KEY).unwrap();
                            edits.helpers.push(proof);
                            edits.key_lifetime().unwrap().set_loot_key_live(live);
                        }
                        host.dispatch_audited_entity_builder(r, on, arg, &mut next, edits)
                            .unwrap()
                    };
                let null = [Value::Ref(None)];
                let made = call(&mut host, &self::call("createNothing"), None, &null).unwrap();
                if no_loot {
                    call(&mut host, &builder("noLootTable", ""), Some(&made), &[]).unwrap();
                }
                let before = host.unknown_host_call_count();
                // A null key throws before any loot table key is made.
                let thrown = call(&mut host, &build(), Some(&made), &null);
                assert!(matches!(thrown, Err(NativeError::UncaughtException { .. })));
                assert_eq!(host.unknown_host_call_count(), before);

                let answer = call(&mut host, &build(), Some(&made), std::slice::from_ref(&key));
                let expected = expected || no_loot || !proven;
                match answer {
                    Ok(Value::Host(_)) => assert!(expected),
                    Err(NativeError::UnknownHostCall(_)) => assert!(!expected),
                    other => panic!("{other:?}"),
                }
                let counted = host.unknown_host_call_count() - before;
                assert_eq!(counted, usize::from(!expected));
            }
        }
    }

    #[test]
    fn an_added_category_reaches_the_builder_and_its_product() {
        const CATEGORY: &str = crate::runtime::entity_builder::MOB_CATEGORY;
        let mut sources = SOURCES.to_vec();
        sources.push((
            "demo/More.java",
            r#"package demo;
            import org.spongepowered.asm.mixin.*;
            @Mixin(net.minecraft.world.entity.MobCategory.class) enum More {
                GLARES("demo:glares", "GL", 15, true, false, 128);
                @Shadow More(String name, String shortName, int cap, boolean friendly,
                        boolean persistent, int distance) {}
            }"#,
        ));
        let Some(files) = javac("helper-added-category", &sources) else {
            return;
        };
        let more = ClassFile::parse(&files["demo/More"]).unwrap();
        let r = call("of");
        let field = MethodRef {
            owner: CATEGORY.into(),
            name: "GLARES".into(),
            descriptor: format!("L{CATEGORY};"),
        };
        let selected = [("demo/More", CATEGORY)];
        let mut next = 0;
        let mut host = voted(&files, "1", &selected);
        let edit = host.category_capacity_edit(&r, &[&more]).unwrap();
        assert_eq!(edit.enum_extension(), Some("demo.More"));
        assert_eq!(edit.added_constants().collect::<Vec<_>>(), ["GLARES"]);
        // The proof alone adds nothing: the JVM's enum has to have the constant first.
        assert!(host.allocating_static_field(&field, &mut next).is_none());
        // It is for one selection only, and a Mixin a plugin may leave out has none.
        assert!(!voted(&files, "1", &selected).extend_categories(&r, &edit));
        let left_out = voted(&files, "0", &selected);
        assert!(left_out.category_capacity_edit(&r, &[&more]).is_none());

        assert!(host.extend_categories(&r, &edit));
        assert_eq!(host.added_categories().collect::<Vec<_>>(), ["GLARES"]);
        let mut read = |host: &mut StdHost| {
            host.allocating_static_field(&field, &mut next)
                .unwrap()
                .unwrap()
        };
        let glares = read(&mut host);
        assert_eq!(read(&mut host), glares);
        let edits = FactoryEdits {
            entity_type: None,
            category: Some(edit),
            helpers: Vec::new(),
        };
        let args = [crate::runtime::callback_marker::test_token("factory"), glares];
        let made = host
            .dispatch_audited_entity_builder(&r, None, &args, &mut next, edits)
            .unwrap()
            .unwrap();
        let build = MethodRef {
            owner: BUILDER.into(),
            name: "build".into(),
            descriptor:
                "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;"
                    .into(),
        };
        let key = crate::runtime::host_ids::resource_key_named("minecraft:entity_type", "demo:glare");
        let product = host
            .dispatch_audited_entity_builder(
                &build,
                Some(&made),
                &[key],
                &mut next,
                FactoryEdits::default(),
            )
            .unwrap()
            .unwrap();
        // Not the `None` of a null category.
        assert_eq!(host.entity_type_category(&product), Some(Some("GLARES")));
    }

    #[test]
    fn a_category_proof_needs_the_one_for_its_edited_dependency() {
        const CATEGORY: &str = crate::runtime::entity_builder::MOB_CATEGORY;
        let Some(files) = javac("helper-category", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let capacity = ClassFile::parse(&files["demo/Capacity"]).unwrap();
        // Whether both factories answer with the category's proof and `helper`.
        let answers = |host: &mut StdHost, helper: bool| {
            let mut next = 0;
            ["of", "createNothing"].map(|name| {
                let r = call(name);
                let mut args = vec![Value::Ref(None)];
                if name == "of" {
                    args.insert(0, crate::runtime::callback_marker::test_token("factory"));
                }
                let category = host.category_capacity_edit(&r, &[&capacity]);
                assert!(category.is_some(), "{name}");
                let helpers = helper
                    .then(|| host.helper_edit_from(pins, &r, UUID_UTIL))
                    .flatten();
                let edits = FactoryEdits {
                    entity_type: None,
                    category,
                    helpers: helpers.into_iter().collect(),
                };
                match host.dispatch_audited_entity_builder(&r, None, &args, &mut next, edits) {
                    Some(Ok(Value::Host(_))) => true,
                    Some(Err(NativeError::UnknownHostCall(_))) => false,
                    other => panic!("{name}: {other:?}"),
                }
            })
        };
        let capacity_edit = ("demo/Capacity", CATEGORY);
        let offline = ("demo/Offline", UUID_UTIL);
        let mut alone = voted(&files, "1", &[capacity_edit]);
        assert_eq!(answers(&mut alone, false), [true; 2]);
        for vote in ["1", "0", "early"] {
            let selected = [capacity_edit, offline];
            let rows = [row("1", capacity_edit), row(vote, offline)];
            let mut host = launch(&files, &selected, &rows);
            assert_eq!(answers(&mut host, false), [false; 2], "{vote}");
            assert_eq!(answers(&mut host, true), [true; 2], "{vote}");
            // Only a call that takes a category can run `UUIDUtil`.
            let sized = builder("sized", "FF");
            assert!(host.helper_edit_from(pins, &sized, UUID_UTIL).is_none());

            let other = ("demo/UnknownOffline", UUID_UTIL);
            let selected = [capacity_edit, offline, other];
            let rows = [row("1", capacity_edit), row("1", offline), row(vote, other)];
            let mut host = launch(&files, &selected, &rows);
            assert_eq!(answers(&mut host, true), [false; 2], "{vote}");
        }
        // Without a Mixin on the enum, nothing asks about `UUIDUtil`.
        let mut plain = voted(&files, "0", &[offline]);
        assert!(answered(&mut plain, |_, _| Vec::new()));
    }

    #[test]
    fn every_pin_is_well_formed() {
        let pins: Vec<_> = PINS.iter().chain(BUILD_PINS).collect();
        let hashes = pins
            .iter()
            .flat_map(|pin| {
                std::iter::once(pin.sha256).chain(pin.used.iter().chain(&pin.refmap).map(|f| f.1))
            })
            .collect::<Vec<_>>();
        assert!(hashes.iter().all(|hash| digest(hash).is_some()));
        assert!(
            BUILD_PINS
                .iter()
                .all(|pin| helper_call(&build(), pin.target))
        );
        for (at, pin) in pins.iter().enumerate() {
            assert!(
                COVERED
                    .iter()
                    .any(|(_, covered)| covered.contains(&pin.target))
            );
            assert!(pins[..at].iter().all(|other| other.mixin != pin.mixin));
        }
    }

    /// The files `pins` lists, read from the pack's jars and checked by hash. Only classes are kept.
    pub(crate) fn pack_files(pins: &[Pin]) -> Files {
        use std::io::{Cursor, Read};
        fn read(jar: Vec<u8>, wanted: &BTreeSet<String>, files: &mut Files) {
            let mut zip = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
            for index in 0..zip.len() {
                let mut entry = zip.by_index(index).unwrap();
                let name = entry.name().unwrap().trim_end_matches(".class").to_owned();
                let nested = name.ends_with(".jar");
                if !nested && !wanted.contains(&name) {
                    continue;
                }
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                if nested {
                    read(bytes, wanted, files);
                } else {
                    // The pack has Fabric API more than once.
                    let old = files.insert(name.clone(), bytes);
                    assert!(old.is_none_or(|old| old == files[&name]), "{name} differs");
                }
            }
        }
        let known: BTreeMap<String, &str> = pins
            .iter()
            .flat_map(|pin| {
                std::iter::once((pin.mixin, pin.sha256))
                    .chain(pin.used.iter().chain(&pin.refmap).copied())
            })
            .map(|(name, sha256)| (name.to_owned(), sha256))
            .collect();
        let wanted = known.keys().cloned().collect();
        let root = std::env::var_os("DECAF_FACTORY_HELPER_JARS").unwrap();
        let mut files = Files::new();
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "jar") {
                read(std::fs::read(path).unwrap(), &wanted, &mut files);
            }
        }
        for (name, sha256) in &known {
            assert_eq!(hex(&files[name]), *sha256, "{name}");
        }
        files.retain(|name, _| !name.ends_with(".json"));
        files
    }

    /// The Fabric 198 pack's own files, in every set a config plugin could leave.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_files_are_the_listed_ones_in_every_set() {
        let files = pack_files(PINS);
        for set in 1_usize..1 << PINS.len() {
            let selected: Vec<_> = PINS
                .iter()
                .enumerate()
                .filter(|(at, _)| (set >> at) & 1 == 1)
                .map(|(_, pin)| (pin.mixin, pin.target))
                .collect();
            let host = voted(&files, "0", &selected);
            for owner in [VEC3, UTIL, UUID_UTIL] {
                let hooked = selected.iter().any(|(_, target)| *target == owner);
                let proof = host.helper_edit(&call("createNothing"), owner);
                assert_eq!(proof.is_some(), hooked, "{owner} {selected:?}");
            }
        }
    }

    /// The same for `build`, one class at a time.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_files_are_the_listed_ones_for_build() {
        let files = pack_files(BUILD_PINS);
        for owner in [
            RESOURCE_KEY,
            IDENTIFIER,
            REGISTRIES,
            BUILT_IN_REGISTRIES,
            MAPPED_REGISTRY,
            HOLDER_REFERENCE,
            REGISTRY,
        ] {
            let pins: Vec<_> = BUILD_PINS.iter().filter(|p| p.target == owner).collect();
            for set in 1_usize..1 << pins.len() {
                let selected: Vec<_> = pins
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| (set >> at) & 1 == 1)
                    .map(|(_, pin)| (pin.mixin, pin.target))
                    .collect();
                let host = voted(&files, "0", &selected);
                let proof = host.helper_edit(&build(), owner);
                let pair = selected
                    .iter()
                    .filter(|(name, _)| name.contains("/mojang_registry_size/ResourceKey"))
                    .count();
                if owner == RESOURCE_KEY {
                    let certain = voted(&files, "1", &selected);
                    assert_eq!(
                        certain.helper_edit(&build(), owner).is_some(),
                        pair != 1,
                        "{selected:?}"
                    );
                    assert_eq!(proof.is_some(), pair != 1, "{selected:?}");
                    if let Some(mut proof) = proof {
                        assert_eq!(proof.pair().is_some(), pair == 2, "{selected:?}");
                        assert_eq!(proof.current(&host, &build()), pair == 0, "{selected:?}");
                        if pair == 2 {
                            proof.set_pair_shares_vote();
                            assert!(proof.current(&host, &build()), "{selected:?}");
                        }
                    }
                } else {
                    assert!(proof.is_some(), "{selected:?}");
                }
                // `keySet` goes by the same files.
                let keys = host.helper_edit(&key_set(MAPPED_REGISTRY), owner);
                let expected = owner != REGISTRIES && (owner != RESOURCE_KEY || pair != 1);
                assert_eq!(keys.is_some(), expected, "{selected:?}");
            }
        }
    }
}

//! Whether the launch's Mixins leave `Item.<init>` making what the host records for a new item.
//!
//! The host answers `new Item(properties)`, `new BlockItem(block, properties)` and the
//! [`ITEM_SUPER_ONLY_SUBCLASSES`](crate::runtime::ITEM_SUPER_ONLY_SUBCLASSES) constructors by keeping the
//! builder's record for the new object, which its registration then declares. In 26.3 (javap) all
//! of them end in `Item.<init>(Item$Properties)`: it takes the description id, the model and the
//! finished component initializer from the builder, hands the initializer to
//! `DataComponentInitializers.add` under the builder's id, and stores the crafting remainder and
//! the required features. Real Fabric weaves the selected Mixins into the game and Decaf weaves
//! none, so a constructor one of them may reach is counted, and nothing is recorded for the
//! object.
//!
//! The rule starts from the constructor, not from the ways a Mixin could change it. [`ROWS`] has
//! every game class whose code or statics the constructor uses. Each selected Mixin on one of
//! them is taken to reach the constructor unless each of its parts is shown not to
//! ([`Row::reached`]), or unless its files were read and are pinned ([`PINS`]). What code of a mod
//! does elsewhere (a handler on another method that later stores into a registry, say) is not a
//! change of the constructor, and is outside this rule.
//!
//! The three subclasses need one proof more when a Mixin names the class itself: the object is
//! then answered as an `Item` for every method it inherits, so the Mixin may not override one
//! ([`StdHost::game_item_overrides_nothing`]).
use crate::runtime::game_mixin_gate::{SelectedMixin, may_run_in, plain_inject, replaces_other_calls};
use crate::runtime::mixin_handlers::{MemberSummary, Point, Role};
use crate::runtime::{
    ClassFile, GameMixins, ITEM_CLASS, ITEM_PROPERTIES_CLASS, MethodRef, NativeError, StdHost,
    Value, expect_ref, item_fuel, jar_object, super_only_item_properties,
};

/// One game class of the constructor's closure, with what the constructor uses of it.
struct Row {
    class: &'static str,
    /// The methods it runs there, or that the component map runs for what it left. An inherited
    /// one is listed where a Mixin could override it.
    methods: &'static [(&'static str, &'static str)],
    makes: Makes,
    /// The static fields it reads, and what `<clinit>` calls to make them.
    statics: &'static [&'static str],
    makers: &'static [&'static str],
    /// The fields 26.3 declares, or `None` where no table lists them.
    fields: Option<&'static [&'static str]>,
}

/// Whether the constructor makes an object of the class, so that its field initializers run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Makes {
    Nothing,
    /// A helper object.
    Helper,
    /// The item: this is its class or a superclass.
    Item,
}

/// A class of which only `<clinit>` or statics matter unless a field says otherwise.
const fn row(class: &'static str) -> Row {
    Row {
        class,
        methods: &[],
        makes: Makes::Nothing,
        statics: &[],
        makers: &[],
        fields: None,
    }
}

const UTIL: &str = "net/minecraft/util/Util";
const HASH: (&str, &str) = ("hashCode", "()I");

/// The classes of the item itself. A row applies to a constructor of its class or a subclass.
/// (Nothing of 26.3 calls `hashCode` while the item is made. The variant Fabric's transfer API
/// caches in every item does.)
const ITEMS: &[Row] = &[
    Row {
        methods: &[
            ("<init>", "(Lnet/minecraft/world/item/Item$Properties;)V"),
            HASH,
        ],
        makes: Makes::Item,
        fields: Some(&[
            "CODEC",
            "STREAM_CODEC",
            "CODEC_WITH_BOUND_COMPONENTS",
            "LOGGER",
            "BY_BLOCK",
            "BASE_ATTACK_DAMAGE_ID",
            "BASE_ATTACK_SPEED_ID",
            "DEFAULT_MAX_STACK_SIZE",
            "ABSOLUTE_MAX_STACK_SIZE",
            "MAX_BAR_WIDTH",
            "APPROXIMATELY_INFINITE_USE_DURATION",
            "builtInRegistryHolder",
            "craftingRemainingItem",
            "descriptionId",
            "requiredFeatures",
        ]),
        ..row(ITEM_CLASS)
    },
    Row {
        methods: &[
            (
                "<init>",
                "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
            ),
            HASH,
        ],
        makes: Makes::Item,
        fields: Some(&["block"]),
        ..row("net/minecraft/world/item/BlockItem")
    },
    Row {
        methods: &[
            ("<init>", "(Lnet/minecraft/world/item/Item$Properties;)V"),
            HASH,
        ],
        makes: Makes::Item,
        fields: Some(&[]),
        ..row("net/minecraft/world/item/SpawnEggItem")
    },
    Row {
        methods: &[
            ("<init>", "(Lnet/minecraft/world/item/Item$Properties;)V"),
            HASH,
        ],
        makes: Makes::Item,
        fields: Some(&[]),
        ..row("net/minecraft/world/item/ArrowItem")
    },
    Row {
        methods: &[
            (
                "<init>",
                "(Lnet/minecraft/world/entity/EntityType;ILnet/minecraft/world/item/Item$Properties;)V",
            ),
            HASH,
        ],
        makes: Makes::Item,
        fields: Some(&["canInteractWith", "consumeItemDamage"]),
        ..row("net/minecraft/world/item/FoodOnAStickItem")
    },
];

const INTRUSIVE: &[(&str, &str)] = &[
    (
        "createIntrusiveHolder",
        "(Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
    ),
    ("validateWrite", "()V"),
    (
        "lambda$createIntrusiveHolder$0",
        "(Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
    ),
];

/// Every other game class of the closure (javap of 26.3), in the order `Item.<init>` comes to it.
/// Two reads are not here. `SharedConstants.IS_RUNNING_IN_IDE` only guards a log line. The
/// builder's own fields are what its record holds: the builder's gates answer for its
/// constructor, its setters and its `<clinit>`.
const ROWS: &[Row] = &[
    // Initialized with the item's class, as they declare default methods (JVMS 5.5).
    row("net/minecraft/world/flag/FeatureElement"),
    row("net/minecraft/world/level/ItemLike"),
    row("net/minecraft/world/item/ProjectileItem"),
    Row {
        methods: &[
            (
                "registerDefaultedWithIntrusiveHolders",
                "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/String;Lnet/minecraft/core/registries/BuiltInRegistries$RegistryBootstrap;)Lnet/minecraft/core/DefaultedRegistry;",
            ),
            (
                "internalRegister",
                "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/WritableRegistry;Lnet/minecraft/core/registries/BuiltInRegistries$RegistryBootstrap;)Lnet/minecraft/core/WritableRegistry;",
            ),
        ],
        statics: &["ITEM", "DATA_COMPONENT_INITIALIZERS"],
        makers: &[
            "registerDefaultedWithIntrusiveHolders",
            "DataComponentInitializers",
        ],
        ..row("net/minecraft/core/registries/BuiltInRegistries")
    },
    Row {
        methods: INTRUSIVE,
        ..row("net/minecraft/core/MappedRegistry")
    },
    Row {
        methods: INTRUSIVE,
        ..row("net/minecraft/core/DefaultedMappedRegistry")
    },
    Row {
        methods: &[
            (
                "createIntrusive",
                "(Lnet/minecraft/core/HolderOwner;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
            ),
            (
                "<init>",
                "(Lnet/minecraft/core/Holder$Reference$Type;Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)V",
            ),
        ],
        makes: Makes::Helper,
        fields: Some(&["owner", "tags", "components", "type", "key", "value"]),
        ..row("net/minecraft/core/Holder$Reference")
    },
    Row {
        methods: &[
            ("itemIdOrThrow", "()Lnet/minecraft/resources/ResourceKey;"),
            ("effectiveDescriptionId", "()Ljava/lang/String;"),
            ("effectiveModel", "()Lnet/minecraft/resources/Identifier;"),
            (
                "finalizeInitializer",
                "(Lnet/minecraft/network/chat/Component;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/core/component/DataComponentInitializers$Initializer;",
            ),
            (
                "lambda$finalizeInitializer$0",
                "(Lnet/minecraft/network/chat/Component;Lnet/minecraft/resources/Identifier;Lnet/minecraft/core/component/DataComponentMap$Builder;Lnet/minecraft/core/HolderLookup$Provider;Lnet/minecraft/resources/ResourceKey;)V",
            ),
            (
                "lambda$finalizeInitializer$1",
                "(Lnet/minecraft/core/component/DataComponentMap;)V",
            ),
            (
                "lambda$new$0",
                "(Lnet/minecraft/core/component/DataComponentMap$Builder;Lnet/minecraft/core/HolderLookup$Provider;Lnet/minecraft/resources/ResourceKey;)V",
            ),
            (
                "lambda$static$0",
                "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/String;",
            ),
            (
                "lambda$static$1",
                "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/String;",
            ),
        ],
        fields: Some(&[
            "BLOCK_DESCRIPTION_ID",
            "ITEM_DESCRIPTION_ID",
            "componentInitializer",
            "craftingRemainingItem",
            "requiredFeatures",
            "id",
            "descriptionId",
            "model",
        ]),
        ..row(ITEM_PROPERTIES_CLASS)
    },
    Row {
        methods: &[
            (
                "get",
                "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/Object;",
            ),
            (
                "lambda$fixed$0",
                "(Ljava/lang/Object;Lnet/minecraft/resources/ResourceKey;)Ljava/lang/Object;",
            ),
        ],
        fields: Some(&[]),
        ..row("net/minecraft/resources/DependantName")
    },
    Row {
        methods: &[("identifier", "()Lnet/minecraft/resources/Identifier;")],
        fields: Some(&[
            "REGISTRY_STREAM_CODEC",
            "VALUES",
            "registryName",
            "identifier",
        ]),
        ..row("net/minecraft/resources/ResourceKey")
    },
    Row {
        methods: &[
            ("getNamespace", "()Ljava/lang/String;"),
            ("getPath", "()Ljava/lang/String;"),
        ],
        ..row("net/minecraft/resources/Identifier")
    },
    Row {
        methods: &[(
            "makeDescriptionId",
            "(Ljava/lang/String;Lnet/minecraft/resources/Identifier;)Ljava/lang/String;",
        )],
        ..row(UTIL)
    },
    // ModernFix may install a replacement background executor in Util.<clinit>.
    // The pinned Mixin calls this record constructor. A hook there can add
    // effects even when the caller's own bytes are unchanged.
    Row {
        methods: &[("<init>", "(Ljava/util/concurrent/ExecutorService;)V")],
        makes: Makes::Helper,
        fields: Some(&["service"]),
        ..row("net/minecraft/TracingExecutor")
    },
    Row {
        methods: &[(
            "translatable",
            "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
        )],
        fields: Some(&[]),
        ..row("net/minecraft/network/chat/Component")
    },
    Row {
        methods: &[(
            "<init>",
            "(Ljava/lang/String;Ljava/lang/String;[Ljava/lang/Object;)V",
        )],
        makes: Makes::Helper,
        statics: &["NO_ARGS"],
        ..row("net/minecraft/network/chat/contents/TranslatableContents")
    },
    Row {
        methods: &[
            (
                "create",
                "(Lnet/minecraft/network/chat/ComponentContents;)Lnet/minecraft/network/chat/MutableComponent;",
            ),
            (
                "<init>",
                "(Lnet/minecraft/network/chat/ComponentContents;Ljava/util/List;Lnet/minecraft/network/chat/Style;)V",
            ),
        ],
        makes: Makes::Helper,
        fields: Some(&[
            "contents",
            "siblings",
            "style",
            "visualOrderText",
            "decomposedWith",
        ]),
        ..row("net/minecraft/network/chat/MutableComponent")
    },
    Row {
        statics: &["EMPTY"],
        makers: &["Style"],
        ..row("net/minecraft/network/chat/Style")
    },
    Row {
        statics: &["EMPTY"],
        fields: Some(&["EMPTY"]),
        ..row("net/minecraft/util/FormattedCharSequence")
    },
    Row {
        methods: &[(
            "add",
            "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/component/DataComponentInitializers$Initializer;)V",
        )],
        fields: Some(&["initializers"]),
        ..row("net/minecraft/core/component/DataComponentInitializers")
    },
    Row {
        methods: &[(
            "<init>",
            "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/component/DataComponentInitializers$Initializer;)V",
        )],
        makes: Makes::Helper,
        fields: Some(&["key", "initializer"]),
        ..row("net/minecraft/core/component/DataComponentInitializers$InitializerEntry")
    },
    Row {
        methods: &[
            (
                "andThen",
                "(Lnet/minecraft/core/component/DataComponentInitializers$Initializer;)Lnet/minecraft/core/component/DataComponentInitializers$Initializer;",
            ),
            (
                "lambda$andThen$0",
                "(Lnet/minecraft/core/component/DataComponentInitializers$Initializer;Lnet/minecraft/core/component/DataComponentMap$Builder;Lnet/minecraft/core/HolderLookup$Provider;Lnet/minecraft/resources/ResourceKey;)V",
            ),
        ],
        fields: Some(&[]),
        ..row("net/minecraft/core/component/DataComponentInitializers$Initializer")
    },
    Row {
        methods: &[
            (
                "set",
                "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/core/component/DataComponentMap$Builder;",
            ),
            (
                "addAll",
                "(Lnet/minecraft/core/component/DataComponentMap;)Lnet/minecraft/core/component/DataComponentMap$Builder;",
            ),
            (
                "setUnchecked",
                "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)V",
            ),
            (
                "addValidator",
                "(Ljava/util/function/Consumer;)Lnet/minecraft/core/component/DataComponentMap$Builder;",
            ),
        ],
        fields: Some(&["map", "validator"]),
        ..row("net/minecraft/core/component/DataComponentMap$Builder")
    },
    Row {
        statics: &["ITEM_NAME", "ITEM_MODEL", "COMMON_ITEM_COMPONENTS"],
        makers: &["register"],
        ..row("net/minecraft/core/component/DataComponents")
    },
];

impl Row {
    /// How `m`, a Mixin on this class, may reach the constructor. `None` only when every part of
    /// it is shown not to:
    ///
    /// - its methods, by role. An injector, an overwrite and a merged method must select none of
    ///   [`Self::methods`]. So must an accessor or invoker by its own name, which Mixin merges
    ///   like a method (`mergeMethod`). An injector in `<clinit>` must leave every store of
    ///   [`Self::statics`] as it is, and may not be on the item's own class;
    /// - its field initializers, when the constructor makes the class, and its static ones, with
    ///   the interfaces it adds: inert ([`crate::runtime::inert_initializers`]), and not stored in a field
    ///   26.3 has;
    /// - `@Mutable` and setters of the statics.
    fn reached(&self, m: &SelectedMixin) -> Option<String> {
        let s = &*m.summary;
        let member = |member: &MemberSummary| format!("{:?} {}", member.role, member.name);
        if let Some(found) = s.members.iter().find(|m| self.member_reaches(m)) {
            return Some(member(found));
        }
        let kept = |stores: &Option<std::collections::BTreeSet<(String, String)>>| {
            stores.as_ref().is_some_and(|stores| {
                stores.is_empty()
                    || self.fields.is_some_and(|fields| {
                        !stores
                            .iter()
                            .any(|(name, _)| fields.contains(&name.as_str()))
                    })
            })
        };
        if self.makes != Makes::Nothing && !kept(&m.initializers.instance) {
            return Some("its field initializers".to_owned());
        }
        if !kept(&m.initializers.class) {
            return Some("its static initializer or an interface's".to_owned());
        }
        s.mutable
            .iter()
            .find(|(name, _)| self.statics.contains(&name.as_str()))
            .map(|(name, _)| format!("it opens {name}"))
    }

    fn member_reaches(&self, member: &MemberSummary) -> bool {
        let runs = |(name, descriptor): &(&str, &str)| match member.role {
            Role::Accessor | Role::Invoker => {
                member.name == *name && member.descriptor == *descriptor
            }
            _ => may_run_in(member, self.class, name, descriptor),
        };
        if self.methods.iter().any(runs) {
            return true;
        }
        match &member.role {
            Role::Injector(kind) if may_run_in(member, self.class, "<clinit>", "()V") => {
                self.makes == Makes::Item
                    || !plain_inject(member, kind)
                        && !(replaces_other_calls(member, kind, None)
                            && member.points.iter().all(|point| {
                                matches!(point, Point::Invoke(Some(target))
                                    if !self.makers.iter().any(|maker| target.contains(maker)))
                            }))
            }
            Role::Accessor => {
                member.descriptor.ends_with(")V")
                    && self
                        .statics
                        .iter()
                        .any(|name| member.selectors.iter().any(|sel| sel.may_select(name)))
            }
            _ => false,
        }
    }
}

/// A Mixin on a class of the closure that does reach the constructor and was read: what it does
/// there leaves what the host records alone. The proof is of bytes, so every class whose code the
/// constructor then runs is pinned with it, by the SHA-256 of its file in the mods' own jars, which
/// real Fabric loads. Another version of any of them counts.
struct Pin {
    /// The row the pin holds on. Its Mixin counts as ever on any other.
    target: &'static str,
    mixin: &'static str,
    holds: Holds,
    files: &'static [(&'static str, &'static str)],
}

/// Of which items a [`Pin`] holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    Every,
    /// Not of `item_fuel::OWN_ITEMS`.
    ForeignItems,
    /// Not of a class with its own `hashCode`, which would run on the unfinished item.
    PlainHash,
}

const PINS: &[Pin] = &[
    // Fabric item API 14.8.3. At `RETURN`, `FabricItemInternals.onBuild` copies the equipment slot
    // provider and the damage handler kept for the builder into two fields this Mixin adds.
    Pin {
        target: ITEM_CLASS,
        mixin: "net/fabricmc/fabric/mixin/item/ItemMixin",
        holds: Holds::Every,
        files: &[
            (
                "net/fabricmc/fabric/mixin/item/ItemMixin",
                "0e082bfba513734eb4e9171af6d6ee147e125290e9599b1334ee378c9af6f932",
            ),
            (
                "net/fabricmc/fabric/impl/item/FabricItemInternals",
                "ef7d7a4673f5e21c74b6196f2af3bad3950f53bf8f78efc3b7d1b14ab93bd9cc",
            ),
            (
                "net/fabricmc/fabric/impl/item/FabricItemInternals$ExtraData",
                "a591ca9345e72e911db287d851092eca1f590a25e13fbb6038c8e77591155292",
            ),
        ],
    },
    // Fabric transfer API 8.0.29. A field initializer makes the item's blank variant: it stores
    // the item and `DataComponentPatch.EMPTY` in its own fields, and hashes both.
    // `ItemVariant.<clinit>` and `VariantCodecs.<clinit>` make codecs and store them in their own.
    Pin {
        target: ITEM_CLASS,
        mixin: "net/fabricmc/fabric/mixin/transfer/ItemMixin",
        holds: Holds::PlainHash,
        files: &[
            (
                "net/fabricmc/fabric/mixin/transfer/ItemMixin",
                "b4753916fbc9aabffa49a8c78bcf85d97ad864e4ce66aa68353fad78471b65ae",
            ),
            (
                "net/fabricmc/fabric/impl/transfer/item/ItemVariantImpl",
                "169fab7ae1d30d9de6eb8b6a767d860ba93d371c70c4c83a4f4383d77c0ba04f",
            ),
            (
                "net/fabricmc/fabric/api/transfer/v1/item/ItemVariant",
                "97131e834bc507052fd22b9607842179732080a9e1363e39e1803e833d809e17",
            ),
            (
                "net/fabricmc/fabric/api/transfer/v1/storage/TransferVariant",
                "b87a1ec1a5428c52bf6cc93764b9ac9015cfd1d88965ac81053ec576df99526e",
            ),
            (
                "net/fabricmc/fabric/impl/transfer/VariantCodecs",
                "f69829d599465e67f79f806c6ca3b576bc85a68bcfa91e1af878cd30f5d86466",
            ),
        ],
    },
    // Architectury 22.1.7. At `RETURN`, an item whose builder was given a creative tab
    // (`arch$tab`, a method of the Mixin on the builder) is noted in Architectury's own multimap
    // of that tab's items. Any other item: nothing.
    Pin {
        target: ITEM_CLASS,
        mixin: "dev/architectury/mixin/inject/MixinItem",
        holds: Holds::Every,
        files: &[
            (
                "dev/architectury/mixin/inject/MixinItem",
                "b396a1d29a04b059969994151079ec8884d187d367cbc6459e328a3eb972b957",
            ),
            (
                "dev/architectury/mixin/inject/MixinItemProperties",
                "2081906b7eb9c5d8b14f47fc4662b03bd2890de28c6c655a0fb8051a5733091d",
            ),
            (
                "dev/architectury/registry/CreativeTabRegistry",
                "7cb813d7aa27a36bee56651fb309cee341b1f56233a637da6ffd23d2e637d656",
            ),
            (
                "dev/architectury/registry/fabric/CreativeTabRegistryImpl",
                "83f0323695e2ab2914927e1810df8f80800dd47a24a4c4cd21bffe834147a9b3",
            ),
        ],
    },
    // SuperMartijn642's Core Lib 1.1.27: `@WrapWithCondition` on `DataComponentInitializers.add`,
    // false only for an instance of one of its own two item classes. The handler calls nothing.
    Pin {
        target: ITEM_CLASS,
        mixin: item_fuel::OWN_ITEMS_ONLY.0,
        holds: Holds::ForeignItems,
        files: &[item_fuel::OWN_ITEMS_ONLY],
    },
    // AdventureZ 1.6.1. The static initializer asks Fabric Loader, through its platform service,
    // whether another mod is present, and stores the answer in a field this Mixin adds.
    Pin {
        target: ITEM_CLASS,
        mixin: "net/adventurez/mixin/compat/EnchantedBookItemMixin",
        holds: Holds::Every,
        files: &[
            (
                "net/adventurez/mixin/compat/EnchantedBookItemMixin",
                "c254fdd400de2c90c7ef04c3eaf25fe682ab7decaaeffd5567511f39d2ecfca4",
            ),
            (
                "net/adventurez/platform/Services",
                "9e6472762f09c05f404d19b8c52d109ec9b158f8731fa85d4447617b54719779",
            ),
            (
                "net/adventurez/platform/services/IPlatformHelper",
                "3fdde6fffbc6ce338f32bd4dbb54fcfe54b3a9b5272a2f38c6c82e6c345b8be7",
            ),
            (
                "net/adventurez/fabric/platform/FabricPlatformHelper",
                "6690a90731610420447ac9199f599625c354506e0a0af562e579127ce397e4bc",
            ),
        ],
    },
    // ModernFix 5.27.21 `cause_lag_by_disabling_threads`, off by default, which the selection
    // cannot tell. Its initializer replaces `Util.BACKGROUND_EXECUTOR` with a `TracingExecutor`
    // over a new single thread pool, which starts no thread before its first task. The
    // constructor reads no static of `Util`, so the answer is the same with the Mixin and
    // without it. `helper_mixins::PINS` has the same files.
    Pin {
        target: UTIL,
        mixin: "org/embeddedt/modernfix/common/mixin/feature/cause_lag_by_disabling_threads/UtilMixin",
        holds: Holds::Every,
        files: &[
            (
                "org/embeddedt/modernfix/common/mixin/feature/cause_lag_by_disabling_threads/UtilMixin",
                "567095dcbcd97d169db7059ce1e192c086ca5c11b8cbc50842fbb2764c00220b",
            ),
            (
                "org/embeddedt/modernfix/util/SingleThreadedWorkerService",
                "2c3c7d85e9d61259c7e32a296019f0ad07a2a81f763a87f5edb9f79c6890ce4b",
            ),
        ],
    },
];

/// Whether `mixin` has a [`Pin`] on one of its targets, and `lookup`, the mods' own classes,
/// answers all the pin names with the files that were read.
pub(crate) fn pinned<'a>(
    mixin: &str,
    targets: &dyn Fn(&str) -> bool,
    lookup: &dyn Fn(&str) -> Option<&'a ClassFile>,
) -> bool {
    PINS.iter()
        .find(|pin| pin.mixin == mixin)
        .is_some_and(|pin| targets(pin.target) && files_match(pin.files, lookup))
}

fn files_match<'a>(files: &[(&str, &str)], lookup: &dyn Fn(&str) -> Option<&'a ClassFile>) -> bool {
    files.iter().all(|(name, hex)| {
        lookup(name).is_some_and(|file| {
            file.name == *name
                && crate::runtime::graph_mixins::digest(hex)
                    == Some(crate::runtime::hotspot_api::blocks::sha256::sha256(&file.raw))
        })
    })
}

/// Feed what a stored selection depends on into a cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    for pin in PINS {
        sink(pin.target.as_bytes());
        for (name, hex) in pin.files {
            sink(name.as_bytes());
            sink(hex.as_bytes());
        }
    }
}

/// What the embedder says of the object whose constructor is the next call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnderConstruction {
    marker: String,
    own_item: bool,
    own_hash: bool,
}

impl StdHost {
    /// Whether what a selected Mixin does in `Item.<init>` depends on the class of the object, so
    /// that [`Self::offer_item_classes`] decides whether a mod's own item is counted.
    pub fn asks_item_classes(&self) -> bool {
        matches!(self.game_mixins(), GameMixins::Selected(selection)
        if selection.on(ITEM_CLASS).iter().any(|m| PINS.iter().any(|pin| {
            pin.holds != Holds::Every && pin.mixin == m.summary.mixin
        })))
    }

    /// Tell the host the classes `item`, whose constructor is the next call, is an instance of
    /// (internal names), and whether its `hashCode` is other than `Item`'s. Without this a mod's
    /// own item may be of any of them, and have one.
    pub fn offer_item_classes(&mut self, item: &Value, classes: &[String], own_hash: bool) {
        self.item_under_construction = expect_ref(item).map(|marker| UnderConstruction {
            marker: marker.to_owned(),
            own_item: classes
                .iter()
                .any(|class| item_fuel::OWN_ITEMS.contains(&class.as_str())),
            own_hash,
        });
    }

    /// Carry the receiver check past construction for this item's attribute declaration.
    /// Never attach it to the original builder, which can be used for a different subclass.
    pub(crate) fn record_item_properties(&mut self, marker: &str, mut row: crate::runtime::BuilderRow) {
        self.count_invalid_item_components(&row);
        let outside = row.item_attributes().is_some()
            && self
                .item_under_construction
                .as_ref()
                .is_some_and(|item| item.marker == marker && !item.own_item);
        if row.attributes_outside_core_lib != outside {
            std::sync::Arc::make_mut(&mut row).attributes_outside_core_lib = outside;
        }
        self.item_property_builders.insert(marker.to_owned(), row);
    }

    /// Whether the constructor of the vanilla item class `owner`, called on the item `marker`,
    /// leaves in it what 26.3 does, as far as the launch's Mixins go (module docs). `false` while
    /// the selection is pending, incomplete or changed since it was read, and for a class
    /// [`ITEMS`] does not have.
    pub(crate) fn item_constructor_kept(&self, owner: &str, marker: &str) -> bool {
        let vanilla =
            jar_object::key_class(marker).is_some_and(|class| class.starts_with("net/minecraft/"));
        let offered = self
            .item_under_construction
            .as_ref()
            .filter(|item| item.marker == marker);
        let read = |target: &str, mixin: &str| {
            PINS.iter().any(|pin| {
                pin.target == target
                    && pin.mixin == mixin
                    && self.item_constructor_pinned(target, mixin)
                    && match pin.holds {
                        Holds::Every => true,
                        Holds::ForeignItems => offered.map_or(vanilla, |item| !item.own_item),
                        Holds::PlainHash => offered.map_or(vanilla, |item| !item.own_hash),
                    }
            })
        };
        ITEMS.iter().any(|row| row.class == owner)
            && ITEMS
                .iter()
                .filter(|row| row.class == owner || row.class == ITEM_CLASS)
                .chain(ROWS)
                .all(|row| {
                    self.game_member_untouched(row.class, "<in an item's constructor>", &|m| {
                        if read(row.class, &m.summary.mixin) {
                            return None;
                        }
                        row.reached(m)
                    })
                })
    }

    /// Count, unanswered, one of the [`ITEM_SUPER_ONLY_SUBCLASSES`](crate::runtime::ITEM_SUPER_ONLY_SUBCLASSES)
    /// constructors: for an embedder that knows a selected game-target Mixin names the class, so
    /// its 26.3 body may not be the one that runs. `None` (nothing counted) for any other member,
    /// and for a constructor the launch's own selection leaves to [`Self::item_constructor_kept`],
    /// which the answer asks, with the object as 26.3 would treat it afterwards.
    pub fn count_super_only_item_constructor(
        &mut self,
        r: &MethodRef,
    ) -> Option<Result<Value, NativeError>> {
        // `Absent` proves nothing here: the caller asks because a Mixin does name the class.
        let kept = || {
            matches!(self.game_mixins(), GameMixins::Selected(_))
                && self.game_item_overrides_nothing(&r.owner)
        };
        let counted = r.name == "<init>"
            && super_only_item_properties(&r.owner, &r.descriptor).is_some()
            && !kept();
        counted.then(|| self.unknown_host_call(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::ITEM_PROPERTIES_DESC;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, Host, HostKind, HostRef, Selection, host_ids};
    use std::collections::{BTreeMap, BTreeSet};

    const INITIALIZERS: &str = "net/minecraft/core/component/DataComponentInitializers";
    const EGG: &str = "net/minecraft/world/item/SpawnEggItem";
    const ARROW: &str = "net/minecraft/world/item/ArrowItem";
    const STICK: &str = "net/minecraft/world/item/FoodOnAStickItem";
    const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";
    const SUPER_ONLY: [&str; 3] = [EGG, ARROW, STICK];

    const STUBS: &[(&str, &str)] = &[
        (
            "org/spongepowered/asm/mixin/Unique.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; \
             @Retention(RetentionPolicy.RUNTIME) public @interface Unique {}",
        ),
        (
            "org/spongepowered/asm/mixin/Overwrite.java",
            "package org.spongepowered.asm.mixin; public @interface Overwrite {}",
        ),
        (
            "com/llamalad7/mixinextras/injector/ModifyExpressionValue.java",
            "package com.llamalad7.mixinextras.injector; \
             import org.spongepowered.asm.mixin.injection.At; \
             public @interface ModifyExpressionValue { String[] method(); At[] at(); }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/ModifyArg.java",
            "package org.spongepowered.asm.mixin.injection; \
             public @interface ModifyArg { String[] method(); At at(); int index() default -1; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/Redirect.java",
            "package org.spongepowered.asm.mixin.injection; \
             public @interface Redirect { String[] method(); At at(); }",
        ),
        (
            "com/llamalad7/mixinextras/injector/wrapoperation/WrapOperation.java",
            "package com.llamalad7.mixinextras.injector.wrapoperation; \
             import org.spongepowered.asm.mixin.injection.At; \
             public @interface WrapOperation { String[] method(); At[] at(); }",
        ),
        (
            "com/llamalad7/mixinextras/injector/v2/WrapWithCondition.java",
            "package com.llamalad7.mixinextras.injector.v2; \
             import org.spongepowered.asm.mixin.injection.At; \
             public @interface WrapWithCondition { String[] method(); At[] at(); }",
        ),
        (
            "other/CustomInject.java",
            "package other; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) \
             public @interface CustomInject { String[] method(); }",
        ),
        (
            "net/minecraft/world/item/Item.java",
            "package net.minecraft.world.item; public class Item {}",
        ),
        (
            "net/minecraft/core/component/DataComponentInitializers.java",
            "package net.minecraft.core.component; public class DataComponentInitializers { \
             public void add(Object key, Object initializer) {} }",
        ),
        (
            "net/minecraft/core/registries/BuiltInRegistries.java",
            "package net.minecraft.core.registries; public class BuiltInRegistries { public static \
             net.minecraft.core.component.DataComponentInitializers DATA_COMPONENT_INITIALIZERS; }",
        ),
        (
            "org/slf4j/Logger.java",
            "package org.slf4j; public interface Logger { void info(String text); }",
        ),
        (
            "org/slf4j/LoggerFactory.java",
            "package org.slf4j; public class LoggerFactory { \
             public static Logger getLogger(String name) { return null; } \
             public static Logger getLogger(Class<?> c) { return null; } }",
        ),
        (
            "demo/Helper.java",
            "package demo; public class Helper { public static Object make() { return null; } \
             public static Object take(Object o) { return o; } }",
        ),
        (
            "demo/Setter.java",
            "package demo; public interface Setter { void demo$set(Object value); }",
        ),
        (
            "demo/Quiet.java",
            "package demo; public interface Quiet { default int demo$quiet() { return 1; } }",
        ),
        (
            "demo/Loud.java",
            "package demo; public interface Loud extends Louder { }",
        ),
        (
            "demo/Louder.java",
            "package demo; public interface Louder { Object MADE = Helper.make(); \
             default int demo$loud() { return 1; } }",
        ),
        (
            "net/minecraft/world/flag/FeatureFlagSet.java",
            "package net.minecraft.world.flag; public class FeatureFlagSet {}",
        ),
        (
            "demo/Named.java",
            "package demo; public interface Named { default boolean isEnabled() { return false; } }",
        ),
    ];

    /// A Mixin's name, target (internal), and what follows `class <name>`.
    type Source<'a> = (&'a str, &'a str, &'a str);

    fn hook(method: &str) -> String {
        format!(
            "{{ @Inject(method = \"{method}\", at = @At(\"HEAD\")) \
             private void hook(CallbackInfo ci) {{ System.nanoTime(); }} }}"
        )
    }

    /// The class files of `mixins`. `None` without a javac.
    fn compiled(mixins: &[Source<'_>]) -> Option<BTreeMap<String, ClassFile>> {
        let sources: Vec<(String, String)> = mixins
            .iter()
            .map(|(name, target, body)| {
                let (package, simple) = name.rsplit_once('/').unwrap();
                (
                    format!("{name}.java"),
                    format!(
                        "package {}; import org.spongepowered.asm.mixin.*; \
                         import org.spongepowered.asm.mixin.gen.*; \
                         import org.spongepowered.asm.mixin.injection.*; \
                         import org.spongepowered.asm.mixin.injection.callback.*; \
                         import com.llamalad7.mixinextras.injector.*; \
                         import com.llamalad7.mixinextras.injector.v2.*; \
                         import com.llamalad7.mixinextras.injector.wrapoperation.*; \
                         @Mixin(targets = \"{}\") public abstract class {simple} {body}",
                        package.replace('/', "."),
                        target.replace('/', ".")
                    ),
                )
            })
            .collect();
        let mut all = STUBS.to_vec();
        all.extend(sources.iter().map(|(p, b)| (p.as_str(), b.as_str())));
        let classes = javac("item-constructors", &all)?;
        let parsed = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()));
        Some(parsed.collect())
    }

    /// The selection of exactly `mixins` (name, target) among `classes`.
    fn select(classes: &BTreeMap<String, ClassFile>, mixins: &[(&str, &str)]) -> Selection {
        let rows: BTreeMap<String, BTreeSet<String>> = mixins
            .iter()
            .map(|(name, target)| ((*name).to_owned(), [(*target).to_owned()].into()))
            .collect();
        Selection::build(&rows, vec![], &|name| classes.get(name)).with_empty_field_stores()
    }

    fn call(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn object(class: &str) -> Value {
        Value::Host(HostRef::new(HostKind::JarObject, format!("{class}#1")))
    }

    fn constructor(owner: &str) -> MethodRef {
        let before = match owner {
            STICK => "Lnet/minecraft/world/entity/EntityType;I",
            BLOCK_ITEM => "Lnet/minecraft/world/level/block/Block;",
            _ => "",
        };
        call(
            owner,
            "<init>",
            &format!("({before}{ITEM_PROPERTIES_DESC})V"),
        )
    }

    /// An item builder with an id. Made before the Mixins are known: its own calls are other
    /// gates' affair.
    fn builder(host: &mut StdHost) -> Value {
        let builder = object(ITEM_PROPERTIES_CLASS);
        host.invoke_instance(&call(ITEM_PROPERTIES_CLASS, "<init>", "()V"), &builder, &[])
            .unwrap();
        let id = host_ids::resource_key_named("minecraft:item", "demo:egg");
        let set_id = format!("(Lnet/minecraft/resources/ResourceKey;){ITEM_PROPERTIES_DESC}");
        host.invoke_instance(
            &call(ITEM_PROPERTIES_CLASS, "setId", &set_id),
            &builder,
            &[id],
        )
        .unwrap();
        assert!(host.unknown_host_calls().is_empty());
        builder
    }

    /// Construct an item of `class` from `builder` through `owner`'s constructor as the bridge
    /// does, asking the embedder's question first when `named` (a Mixin names `owner`).
    fn construct(host: &mut StdHost, builder: Value, owner: &str, class: &str, named: bool) {
        let init = constructor(owner);
        if named && let Some(counted) = host.count_super_only_item_constructor(&init) {
            counted.unwrap();
            return;
        }
        let mut args = match owner {
            STICK => vec![
                object("net/minecraft/world/entity/EntityType"),
                Value::Int(7),
            ],
            BLOCK_ITEM => vec![object("net/minecraft/world/level/block/Block")],
            _ => vec![],
        };
        args.push(builder);
        host.invoke_instance(&init, &object(class), &args).unwrap();
    }

    /// Whether `owner`'s constructor is answered, with the builder's record on the object, and
    /// not counted once with nothing recorded.
    fn answered(host: &StdHost, owner: &str, class: &str) -> bool {
        let init = constructor(owner);
        let key = format!("{owner}#<init>{}", init.descriptor);
        let recorded = host
            .item_property_builders
            .contains_key(&format!("{class}#1"));
        let counted = host.unknown_host_calls();
        if recorded {
            assert!(counted.is_empty(), "{counted:?}");
        } else {
            assert_eq!(counted, vec![(key, 1)]);
        }
        recorded
    }

    fn answers(mixins: GameMixins, owner: &str, class: &str, named: bool) -> bool {
        let mut host = StdHost::new();
        let builder = builder(&mut host);
        host.install_game_mixins(mixins);
        construct(&mut host, builder, owner, class, named);
        answered(&host, owner, class)
    }

    /// A Mixin on one of the three subclasses counts the constructor when it may have code in it,
    /// or when it gives the class a method the host answers as `Item`'s.
    #[test]
    fn a_super_only_constructor_counts_under_a_mixin_that_reaches_the_item() {
        let merged = |body: &str| format!("{{ public {body} }}");
        let cases: Vec<(String, bool)> = vec![
            (hook("useOn"), true),
            (hook("use"), true),
            ("{ @Unique private int demo$uses = 3; }".into(), true),
            ("{}".into(), true),
            (
                "{ @Unique private void demo$run() { Runnable r = () -> System.nanoTime(); r.run(); } }"
                    .into(),
                true,
            ),
            (
                "{ @Accessor(\"consumeItemDamage\") abstract int demo$damage(); }".into(),
                true,
            ),
            (hook("<init>"), false),
            (hook("*"), false),
            (
                "{ @other.CustomInject(method = \"<init>\") private void custom() {} }".into(),
                false,
            ),
            (
                "{ @other.CustomInject(method = \"useOn\") private void custom() {} }".into(),
                false,
            ),
            (merged("net.minecraft.world.item.Item asItem() { return null; }"), false),
            (merged("boolean isEnabled(net.minecraft.world.flag.FeatureFlagSet flags) { return false; }"), false),
            (merged("String toString() { return \"egg\"; }"), false),
            (merged("int hashCode() { return 1; }"), false),
            (merged("boolean equals(Object other) { return true; }"), false),
            (
                "{ @Accessor(\"consumeItemDamage\") abstract int getDefaultMaxStackSize(); }"
                    .into(),
                false,
            ),
            ("implements demo.Named {}".into(), false),
            // Another Mixin gives `Item` this one, and the class overrides it.
            (merged("String demo$name() { return \"egg\"; }"), false),
            (
                "{ @Shadow private Object descriptionId; { this.descriptionId = null; } }".into(),
                false,
            ),
        ];
        let on_item = "{ public String demo$name() { return \"item\"; } }";
        for owner in SUPER_ONLY {
            let names: Vec<String> = (0..cases.len())
                .map(|at| format!("demo/Case{at}"))
                .collect();
            let mut mixins: Vec<Source<'_>> = names
                .iter()
                .zip(&cases)
                .map(|(name, (body, _))| (name.as_str(), owner, body.as_str()))
                .collect();
            mixins.push(("demo/OnItem", ITEM_CLASS, on_item));
            let Some(classes) = compiled(&mixins) else {
                return;
            };
            for (name, (body, kept)) in names.iter().zip(&cases) {
                let selection = select(&classes, &[(name, owner), ("demo/OnItem", ITEM_CLASS)]);
                let mixins = GameMixins::Selected(selection.into());
                assert_eq!(answers(mixins, owner, owner, true), *kept, "{owner} {body}");
            }
        }
    }

    /// `demo$name` in the case above counts for the Mixin on `Item` alone.
    #[test]
    fn a_name_no_other_mixin_gives_items_overrides_nothing() {
        let body = "{ public String demo$name() { return \"egg\"; } }";
        let Some(classes) = compiled(&[("demo/Name", EGG, body)]) else {
            return;
        };
        let selection = select(&classes, &[("demo/Name", EGG)]);
        assert!(answers(
            GameMixins::Selected(selection.into()),
            EGG,
            EGG,
            true
        ));
    }

    /// Code in `Item.<init>`, or in what it calls with the builder's settings, counts every item:
    /// a plain one, a block item and the three subclasses, named by a harmless Mixin or not.
    #[test]
    fn a_mixin_in_the_item_constructor_counts_every_item() {
        let add = "Lnet/minecraft/core/component/DataComponentInitializers;add(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/component/DataComponentInitializers$Initializer;)V";
        let around = |annotation: &str, handler: &str| {
            format!(
                "{{ @{annotation}(method = \"<init>\", at = @At(value = \"INVOKE\", target = \"{add}\")) {handler} }}"
            )
        };
        let cases: Vec<(&str, String, bool)> =
            vec![
            (ITEM_CLASS, hook("<init>"), false),
            (
                ITEM_CLASS,
                around("ModifyArg", "private Object h(Object o) { return null; }"),
                false,
            ),
            (ITEM_CLASS, around("Redirect", "private void h(Object o) {}"), false),
            (
                ITEM_CLASS,
                around("WrapOperation", "private void h(Object o) {}"),
                false,
            ),
            (
                ITEM_CLASS,
                around(
                    "WrapWithCondition",
                    "private boolean h(Object o) { return false; }",
                ),
                false,
            ),
            (
                ITEM_CLASS,
                "{ @other.CustomInject(method = \"<init>\") private void custom() {} }".into(),
                false,
            ),
            (
                ITEM_CLASS,
                "{ @Shadow private Object requiredFeatures; { this.requiredFeatures = null; } }"
                    .into(),
                false,
            ),
            (ITEM_PROPERTIES_CLASS, hook("finalizeInitializer"), false),
            (ITEM_PROPERTIES_CLASS, hook("effectiveModel"), false),
            (INITIALIZERS, hook("add"), false),
            (ITEM_CLASS, hook("appendHoverText"), true),
            (
                ITEM_CLASS,
                "{ @Unique private final Object demo$seen = new Object(); }".into(),
                true,
            ),
            (
                ITEM_CLASS,
                "{ @Unique private static final boolean demo$on = System.nanoTime() > 0; }".into(),
                true,
            ),
            (ITEM_PROPERTIES_CLASS, hook("rarity"), true),
            (INITIALIZERS, hook("build"), true),
        ];
        let harmless = hook("useOn");
        let names: Vec<String> = (0..cases.len())
            .map(|at| format!("demo/Case{at}"))
            .collect();
        let mut mixins: Vec<Source<'_>> = names
            .iter()
            .zip(&cases)
            .map(|(name, (target, body, _))| (name.as_str(), *target, body.as_str()))
            .collect();
        mixins.push(("demo/Harmless", EGG, harmless.as_str()));
        let Some(classes) = compiled(&mixins) else {
            return;
        };
        for (name, (target, body, kept)) in names.iter().zip(&cases) {
            for owner in [ITEM_CLASS, BLOCK_ITEM, EGG, ARROW, STICK] {
                for named in [false, true] {
                    if named && !SUPER_ONLY.contains(&owner) {
                        continue;
                    }
                    let mut rows = vec![(name.as_str(), *target)];
                    if named {
                        rows.push(("demo/Harmless", owner));
                    }
                    let mixins = GameMixins::Selected(select(&classes, &rows).into());
                    assert_eq!(
                        answers(mixins, owner, owner, named),
                        *kept,
                        "{owner} named {named}: {target} {body}"
                    );
                }
            }
        }
    }

    /// Only a whole selection proves anything. Without one (`Absent`: no launch) the constructors
    /// are answered, unless the embedder knows that a Mixin names the class.
    #[test]
    fn an_unsettled_selection_counts_the_constructors() {
        for owner in [ITEM_CLASS, BLOCK_ITEM, EGG] {
            assert!(answers(GameMixins::Absent, owner, owner, false));
            assert!(!answers(GameMixins::Pending, owner, owner, false));
            let mut selection = Selection::default();
            selection.mark_incomplete(&[ITEM_CLASS.to_owned()].into());
            assert!(!answers(
                GameMixins::Selected(selection.into()),
                owner,
                owner,
                false
            ));
            assert!(answers(
                GameMixins::Selected(Selection::default().into()),
                owner,
                owner,
                false
            ));
        }
        for mixins in [GameMixins::Absent, GameMixins::Pending] {
            assert!(!answers(mixins, EGG, EGG, true));
        }
        // It grew after it was read.
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Selected(
            Selection::default().with_empty_field_stores().into(),
        ));
        host.note_late_selection();
        assert!(!host.item_constructor_kept(ITEM_CLASS, &format!("{ITEM_CLASS}#1")));
        assert!(
            host.count_super_only_item_constructor(&constructor(EGG))
                .is_some()
        );
    }

    /// Take the selected Mixins, compiled here and so not of the pinned bytes, for the real ones.
    fn as_pinned(selection: &mut Selection, pinned: bool) {
        selection.replace_mixins(|_, mixin| {
            assert!(!mixin.item_constructor_pinned);
            let mut mixin = SelectedMixin::clone(mixin);
            mixin.item_constructor_pinned = pinned;
            Some(mixin.into())
        });
    }

    /// The cases whose answer is not the one given: for each of `owners`, a body of a Mixin on
    /// `target` and whether it leaves the constructor answered.
    fn misjudged(target: &str, owners: &[&str], cases: &[(&str, bool)]) -> Vec<String> {
        let names: Vec<String> = (0..cases.len())
            .map(|at| format!("demo/Case{at}"))
            .collect();
        let mixins: Vec<Source<'_>> = names
            .iter()
            .zip(cases)
            .map(|(name, (body, _))| (name.as_str(), target, *body))
            .collect();
        let mut wrong = Vec::new();
        let Some(classes) = compiled(&mixins) else {
            return wrong;
        };
        for (name, (body, kept)) in names.iter().zip(cases) {
            for owner in owners {
                let mixins = GameMixins::Selected(
                    select(&classes, &[(name, target)])
                        .with_empty_field_stores()
                        .into(),
                );
                let named = target == *owner && SUPER_ONLY.contains(owner);
                if answers(mixins, owner, owner, named) != *kept {
                    wrong.push(format!("{owner}, {kept} is right: {target} {body}"));
                }
            }
        }
        wrong
    }

    /// Mixin merges a field initializer into every constructor and a static one into `<clinit>`,
    /// calls and all. Only code known to do nothing the game sees leaves the item alone.
    #[test]
    fn an_initializer_counts_unless_all_it_does_is_known() {
        let mut wrong = Vec::new();
        let cases = [
            ("{}", true),
            ("{ @Unique private int demo$uses = 3; }", true),
            ("{ private Object demo$plain = new Object(); }", true),
            (
                "{ @Unique private final java.util.List<Object> demo$list = new java.util.ArrayList<>(); }",
                true,
            ),
            (
                "{ @Unique private java.util.Map<Object, Object> demo$map = new java.util.HashMap<>(16); }",
                true,
            ),
            (
                "{ @Unique private Integer demo$boxed = 7; @Unique private Object demo$none = null; }",
                true,
            ),
            (
                "{ @Unique private java.util.concurrent.atomic.AtomicInteger demo$n = new java.util.concurrent.atomic.AtomicInteger(-1); }",
                true,
            ),
            (
                "{ @Unique private static final java.util.Set<String> demo$set = java.util.Set.of(\"a\", \"b\"); }",
                true,
            ),
            (
                "{ @Unique private static final org.slf4j.Logger demo$log = org.slf4j.LoggerFactory.getLogger(\"demo\"); \
               static { demo$log.info(\"loaded\"); } }",
                true,
            ),
            (
                "{ @Unique private static final org.slf4j.Logger demo$log = org.slf4j.LoggerFactory.getLogger(demo.Helper.class); }",
                true,
            ),
            (
                "{ @Unique private static final long demo$at = System.nanoTime() * 3 + 1; }",
                true,
            ),
            ("implements demo.Quiet {}", true),
            // The review's.
            (
                "{ @Unique private Object demo$x; { net.minecraft.core.registries.BuiltInRegistries.DATA_COMPONENT_INITIALIZERS.add(null, null); } }",
                false,
            ),
            (
                "{ { ((demo.Setter) (Object) this).demo$set(null); } }",
                false,
            ),
            (
                "{ @Unique private Object demo$x = demo.Helper.take(this); }",
                false,
            ),
            (
                "{ @Unique private static Object demo$x; static { net.minecraft.core.registries.BuiltInRegistries.DATA_COMPONENT_INITIALIZERS.add(null, null); } }",
                false,
            ),
            // A call that is given nothing may still do anything.
            (
                "{ @Unique private Object demo$x = demo.Helper.make(); }",
                false,
            ),
            (
                "{ @Unique private static final Object demo$x = demo.Helper.make(); }",
                false,
            ),
            // The Mixin's own method: another Mixin may have code in it.
            (
                "{ @Unique private int demo$x = demo$one(); @Unique private int demo$one() { return 1; } }",
                false,
            ),
            // `this` in the hands of the JDK, which calls `hashCode` or keeps it.
            (
                "{ @Unique private int demo$x = java.util.Objects.hash(this); }",
                false,
            ),
            (
                "{ @Unique private java.util.List<Object> demo$x = java.util.List.of(this); }",
                false,
            ),
            ("{ @Unique private Object[] demo$x = { this }; }", false),
            ("{ @Unique private Object demo$x = this; }", false),
            (
                "{ @Unique private Runnable demo$x = () -> demo.Helper.take(this); }",
                false,
            ),
            (
                "{ @Unique private String demo$x = \"item \" + this; }",
                false,
            ),
            ("{ @Unique private Thread demo$x = new Thread(); }", false),
            // They throw: no item is made.
            (
                "{ @Unique private Object demo$x = new java.util.ArrayList<Object>(-1); }",
                false,
            ),
            (
                "{ @Unique private static final Object demo$x = java.util.Set.of(\"a\", \"a\"); }",
                false,
            ),
            (
                "{ @Unique private long demo$x = 1 / System.nanoTime(); }",
                false,
            ),
            ("{ { if (System.nanoTime() > 0) throw null; } }", false),
            ("{ { synchronized (new Object()) { } } }", false),
            ("{ { while (System.nanoTime() > 0) { } } }", false),
            // Merged into the item's own field.
            ("{ private String descriptionId = \"demo\"; }", false),
            ("{ @Unique public String descriptionId = \"demo\"; }", false),
            ("{ @Unique private String descriptionId = \"demo\"; }", true),
            ("{ private static Object BY_BLOCK = null; }", false),
            // Its initialization is the item's (JVMS 5.5).
            ("implements demo.Loud {}", false),
        ];
        wrong.extend(misjudged(
            ITEM_CLASS,
            &[ITEM_CLASS, BLOCK_ITEM, EGG],
            &cases,
        ));
        // The same on the class of the constructor itself, but for the names of `Item`'s fields.
        let own: Vec<(&str, bool)> = cases
            .iter()
            .filter(|(body, _)| !body.contains("descriptionId") && !body.contains("BY_BLOCK"))
            // An interface's default may be a method the item inherits: counted for that.
            .filter(|(body, _)| !body.contains("demo.Quiet"))
            .copied()
            .collect();
        for owner in [BLOCK_ITEM, EGG, ARROW, STICK] {
            wrong.extend(misjudged(owner, &[owner], &own));
        }
        wrong.extend(misjudged(
            BLOCK_ITEM,
            &[ITEM_CLASS, EGG],
            &[(own[12].0, true)],
        ));
        wrong.extend(misjudged(
            BLOCK_ITEM,
            &[BLOCK_ITEM],
            &[("{ private Object block = null; }", false)],
        ));
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Every method the constructor runs, in every class it runs one of, counts it under a handler
    /// on, an overwrite of or an accessor merged over that method. A helper's field initializers
    /// count it where the constructor makes the helper.
    #[test]
    fn a_mixin_on_any_method_the_constructor_runs_counts_it() {
        let mut wrong = Vec::new();
        let make = "{ @Unique private Object demo$x = demo.Helper.make(); }";
        let init_static = "{ @Unique private static Object demo$x = demo.Helper.make(); }";
        for row in ITEMS.iter().chain(ROWS) {
            let mut cases: Vec<(String, bool)> = vec![
                ("{}".into(), true),
                (hook("demo$other"), true),
                (hook("*"), row.methods.is_empty()),
                (make.into(), row.makes == Makes::Nothing),
                (init_static.into(), false),
                (
                    "{ @other.CustomInject(method = \"x\") private void custom() {} }".into(),
                    false,
                ),
            ];
            for (name, _) in row.methods {
                cases.push((hook(name), false));
                if *name != "<init>" {
                    let own = format!(
                        "{{ @Inject(method = \"{name}(I)V\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) {{}} }}"
                    );
                    cases.push((own, true));
                }
            }
            for name in row.statics {
                cases.extend([
                    (
                        format!("{{ @Accessor(\"{name}\") static Object demo$get() {{ return null; }} }}"),
                        true,
                    ),
                    (
                        format!("{{ @Accessor(\"{name}\") static void demo$set(Object o) {{}} }}"),
                        false,
                    ),
                    (format!("{{ @Shadow @Mutable static Object {name}; }}"), false),
                    (format!("{{ static Object {name} = null; }}"), false),
                ]);
            }
            let owner = if row.makes == Makes::Item {
                row.class
            } else {
                ITEM_CLASS
            };
            let cases: Vec<(&str, bool)> = cases
                .iter()
                .map(|(body, kept)| (body.as_str(), *kept))
                .collect();
            wrong.extend(misjudged(row.class, &[owner], &cases));
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Accessors and invokers merge under their own names, over a method of the target's.
    #[test]
    fn an_accessor_named_as_a_method_the_constructor_runs_counts_it() {
        let mut wrong = Vec::new();
        wrong.extend(misjudged(
            ITEM_PROPERTIES_CLASS,
            &[ITEM_CLASS, BLOCK_ITEM],
            &[
                (
                    "{ @Accessor(\"descriptionId\") abstract String effectiveDescriptionId(); }",
                    false,
                ),
                (
                    "{ @Invoker(\"other\") abstract String effectiveDescriptionId(); }",
                    false,
                ),
                (
                    "{ @Accessor(\"descriptionId\") abstract String demo$id(); }",
                    true,
                ),
                (
                    "{ public String effectiveDescriptionId() { return null; } }",
                    false,
                ),
                (
                    "{ @Overwrite public String effectiveDescriptionId() { return null; } }",
                    false,
                ),
                (
                    "{ public String effectiveDescriptionId(int other) { return null; } }",
                    true,
                ),
            ],
        ));
        wrong.extend(misjudged(
            ITEM_CLASS,
            &[ITEM_CLASS, BLOCK_ITEM, EGG],
            &[
                ("{ public int hashCode() { return 1; } }", false),
                ("{ public String toString() { return null; } }", true),
            ],
        ));
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A handler in the `<clinit>` that makes the registry the item goes to: a plain one runs
    /// beside it, and one that replaces another call leaves it. Code in the item's own counts.
    #[test]
    fn a_handler_in_a_static_initializer_keeps_only_what_it_cannot_replace() {
        let mut wrong = Vec::new();
        const REGISTRIES: &str = "net/minecraft/core/registries/BuiltInRegistries";
        let around = |call: &str| {
            format!(
                "{{ @ModifyExpressionValue(method = \"<clinit>\", at = @At(value = \"INVOKE\", \
                 target = \"L{REGISTRIES};{call}()Lnet/minecraft/core/DefaultedRegistry;\")) \
                 private static Object h(Object o) {{ return o; }} }}"
            )
        };
        let (made, other) = (
            around("registerDefaultedWithIntrusiveHolders"),
            around("registerDefaulted"),
        );
        let plain = "{ @Inject(method = \"<clinit>\", at = @At(\"RETURN\")) \
                     private static void h(CallbackInfo ci) { demo.Helper.make(); } }";
        wrong.extend(misjudged(
            REGISTRIES,
            &[ITEM_CLASS, EGG],
            &[(plain, true), (&other, true), (&made, false)],
        ));
        wrong.extend(misjudged(ITEM_CLASS, &[ITEM_CLASS, EGG], &[(plain, false)]));
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The variant Fabric's transfer API makes in every item hashes it before its class's own
    /// constructor has run.
    #[test]
    fn an_item_with_its_own_hash_is_counted_under_the_transfer_api() {
        let name = "net/fabricmc/fabric/mixin/transfer/ItemMixin";
        let body = "{ @Unique private final Object demo$variant = demo.Helper.take(this); }";
        let mine = "demo/MyItem";
        let Some(classes) = compiled(&[(name, ITEM_CLASS, body)]) else {
            return;
        };
        for (class, own_hash, pinned, kept) in [
            (ITEM_CLASS, None, true, true),
            (ITEM_CLASS, None, false, false),
            (mine, None, true, false),
            (mine, Some(false), true, true),
            (mine, Some(false), false, false),
            (mine, Some(true), true, false),
        ] {
            for cached in [false, true] {
                let mut selection = select(&classes, &[(name, ITEM_CLASS)]);
                as_pinned(&mut selection, pinned);
                if cached {
                    selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
                }
                let mut host = StdHost::new();
                let builder = builder(&mut host);
                host.install_game_mixins(GameMixins::Selected(selection.into()));
                assert!(host.asks_item_classes());
                if let Some(own_hash) = own_hash {
                    host.offer_item_classes(&object(class), &[class.to_owned()], own_hash);
                }
                construct(&mut host, builder, ITEM_CLASS, class, false);
                assert_eq!(
                    answered(&host, ITEM_CLASS, class),
                    kept,
                    "{class} {own_hash:?}"
                );
            }
        }
    }

    /// A pin holds for the exact files of the Mixin and of all it runs, and for no others.
    #[test]
    fn a_pin_is_of_every_file() {
        let sources = [("demo/A", ITEM_CLASS, "{}"), ("demo/B", ITEM_CLASS, "{}")];
        let Some(classes) = compiled(&sources) else {
            return;
        };
        let hex = |name: &str| -> &'static str {
            let digest = crate::runtime::hotspot_api::blocks::sha256::sha256(&classes[name].raw);
            let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            hex.leak()
        };
        let (a, b) = (("demo/A", hex("demo/A")), ("demo/B", hex("demo/B")));
        let lookup = |name: &str| classes.get(name);
        assert!(files_match(&[a, b], &lookup));
        assert!(!files_match(&[a, ("demo/B", a.1)], &lookup));
        assert!(!files_match(&[a, ("demo/Missing", b.1)], &lookup));
        assert!(!files_match(&[a, b], &|name| classes
            .get(name)
            .filter(|_| name != "demo/B")));
        // Each has its Mixin's own file, one entry, and hashes that can be read.
        for pin in PINS {
            assert!(pin.files.iter().any(|(name, _)| *name == pin.mixin));
            assert_eq!(PINS.iter().filter(|p| p.mixin == pin.mixin).count(), 1);
            assert!(
                pin.files
                    .iter()
                    .all(|(_, hex)| crate::runtime::graph_mixins::digest(hex).is_some())
            );
        }
    }

    /// Core Lib's Mixin drops the initializer of its own items and of no other. Whether a mod's
    /// item is one is the embedder's to say, for the very object.
    #[test]
    fn core_lib_items_are_counted_and_no_others() {
        let name = item_fuel::OWN_ITEMS_ONLY.0;
        let body = hook("<init>");
        let mine = "demo/MyItem";
        let chain = |parents: &[&str]| -> Vec<String> {
            [&[mine], parents, &[ITEM_CLASS]]
                .concat()
                .iter()
                .map(|class| (*class).to_owned())
                .collect()
        };
        let cases = [
            (ITEM_CLASS, ITEM_CLASS, None, true),
            (BLOCK_ITEM, BLOCK_ITEM, None, true),
            (EGG, EGG, None, true),
            (ITEM_CLASS, mine, None, false),
            (ITEM_CLASS, mine, Some((mine, chain(&[]))), true),
            (BLOCK_ITEM, mine, Some((mine, chain(&[BLOCK_ITEM]))), true),
            (
                ITEM_CLASS,
                mine,
                Some((mine, chain(&["demo/Base", item_fuel::OWN_ITEMS[0]]))),
                false,
            ),
            (
                BLOCK_ITEM,
                mine,
                Some((mine, chain(&[item_fuel::OWN_ITEMS[1], BLOCK_ITEM]))),
                false,
            ),
            // The classes of another object say nothing about this one.
            (ITEM_CLASS, mine, Some(("demo/Other", chain(&[]))), false),
        ];
        let Some(classes) = compiled(&[(name, ITEM_CLASS, body.as_str())]) else {
            return;
        };
        for (owner, class, offer, kept) in cases {
            for known in [true, false] {
                let mut selection = select(&classes, &[(name, ITEM_CLASS)]);
                as_pinned(&mut selection, known);
                let mut host = StdHost::new();
                let builder = builder(&mut host);
                assert!(!host.asks_item_classes());
                host.install_game_mixins(GameMixins::Selected(selection.into()));
                assert!(host.asks_item_classes());
                if let Some((object_class, classes)) = &offer {
                    host.offer_item_classes(&object(object_class), classes, false);
                }
                construct(&mut host, builder, owner, class, false);
                assert_eq!(
                    answered(&host, owner, class),
                    kept && known,
                    "{owner} {class} {offer:?} {known}"
                );
            }
        }
    }

    /// Core Lib's conditional call to DataComponentInitializers.add depends on the
    /// receiver. Two items made from one builder must not inherit one another's proof.
    #[test]
    fn core_lib_receiver_proof_follows_only_the_constructed_attribute_list() {
        use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
        let (name, digest) = item_fuel::OWN_ITEMS_ONLY;
        let body = hook("<init>");
        let Some(classes) = compiled(&[(name, ITEM_CLASS, body.as_str())]) else {
            return;
        };
        for owner in [BLOCK_ITEM, ITEM_CLASS] {
            for genuine in [true, false] {
                let mut selection = select(&classes, &[(name, ITEM_CLASS)]);
                as_pinned(&mut selection, true);
                let mut launch = LaunchClasses::default();
                launch.mixins.insert(
                    name.into(),
                    (
                        if genuine {
                            crate::runtime::graph_mixins::digest(digest).unwrap()
                        } else {
                            [0; 32]
                        },
                        MixinInterfaces {
                            is_interface: false,
                            accessor: false,
                            declared: vec![],
                            soft: vec![],
                        },
                    ),
                );
                selection.launch_classes = Some(launch);
                let mut host = StdHost::new();
                let builder = builder(&mut host);
                let key = expect_ref(&builder).unwrap();
                crate::runtime::builder_row_mut(&mut host.item_property_builders, key)
                    .unwrap()
                    .set_item_attributes(Some("[]".into()));
                host.install_game_mixins(GameMixins::Selected(selection.into()));
                let class = "demo/OtherItem";
                let item = object(class);
                let mut chain = vec![class.to_owned()];
                if owner == BLOCK_ITEM {
                    chain.push(BLOCK_ITEM.to_owned());
                }
                chain.push(ITEM_CLASS.to_owned());
                host.offer_item_classes(&item, &chain, false);
                construct(&mut host, builder.clone(), owner, class, false);
                assert!(answered(&host, owner, class));
                let row = &host.item_property_builders[expect_ref(&item).unwrap()];
                assert!(row.attributes_outside_core_lib);
                assert!(!host.item_property_builders[key].attributes_outside_core_lib);
                assert!(
                    !host.item_components_kept(&item),
                    "fuel must still be withheld"
                );
                let mut properties = std::collections::BTreeMap::new();
                host.declare_item_attributes(&item, row, &mut properties);
                assert_eq!(
                    properties
                        .get("component:minecraft:attribute_modifiers")
                        .map(String::as_str),
                    genuine.then_some("[]")
                );
                // Still offering the first receiver, then explicitly Core Lib's own class.
                let second = "demo/SecondItem";
                construct(&mut host, builder.clone(), owner, second, false);
                assert!(!answered(&host, owner, second));
                host.offer_item_classes(
                    &object(second),
                    &[
                        second.to_owned(),
                        item_fuel::OWN_ITEMS[1].to_owned(),
                        ITEM_CLASS.to_owned(),
                    ],
                    false,
                );
                construct(&mut host, builder.clone(), owner, second, false);
                assert!(
                    !host
                        .item_property_builders
                        .contains_key(expect_ref(&object(second)).unwrap())
                );
            }
        }
    }

    /// ModernFix's executor swap on `Util` leaves the constructor alone, with these files only.
    /// Any other initializer there counts, as does this Mixin's name on another class.
    #[test]
    fn only_the_read_util_initializer_leaves_the_constructor() {
        const NAME: &str =
            "org/embeddedt/modernfix/common/mixin/feature/cause_lag_by_disabling_threads/UtilMixin";
        const OTHER: &str = "demo/UtilMixin";
        let body = "{ private static Object demo$executor = demo.Helper.make(); }";
        for (name, target, pinned, kept) in [
            (NAME, UTIL, true, true),
            (NAME, UTIL, false, false),
            (OTHER, UTIL, true, false),
            (NAME, ITEM_CLASS, true, false),
            (NAME, "net/minecraft/resources/Identifier", true, false),
        ] {
            let Some(classes) = compiled(&[(name, target, body)]) else {
                return;
            };
            for owner in [ITEM_CLASS, BLOCK_ITEM, EGG] {
                let mut selection = select(&classes, &[(name, target)]);
                as_pinned(&mut selection, pinned);
                let mixins = GameMixins::Selected(selection.into());
                assert_eq!(
                    answers(mixins, owner, owner, false),
                    kept,
                    "{owner} {name} {target} {pinned}"
                );
            }
        }
        // A class of the same name with other bytes is not pinned.
        let Some(classes) = compiled(&[(NAME, UTIL, body)]) else {
            return;
        };
        let lookup = |name: &str| classes.get(name);
        assert!(!super::pinned(NAME, &|target| target == UTIL, &lookup));
    }
}

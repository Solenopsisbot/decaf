//! `MinecraftServer.getResourceManager()` while Fabric's `SERVER_STARTING` listeners run.
//!
//! Better Combat's listener asks the server it is handed for its resource manager, then lists
//! `weapon_attributes` in it. This module answers which object the first call returns. It says
//! nothing about what the manager holds.
//!
//! **What 26.3 does** (the members and types are the shim facts'; what the bodies do is read, not run):
//!
//! - `MinecraftServer.resources` is one private `ReloadableResources` record of a
//!   `CloseableResourceManager` and the data built from it. `getResourceManager()` returns the
//!   record's manager, so it gives the same object until `reloadResources` stores another record.
//! - The first manager comes in the `WorldStem` given to the server's constructor.
//!   `WorldLoader$PackConfig.createResourceManager` makes it, as a `MultiPackResourceManager`.
//!
//! **What the façade does:**
//!
//! - **Identity.** The answer is [`KEY`], a `server-owned` singleton with the scope of the server
//!   attempt (`StdHost::scope_server_level`): one object for one server, never the next one's.
//! - **Only while the first manager is proved to be there.** That is during a `ServerStarting`
//!   firing which carries the verified weapon files ([`StdHost::starting_weapon_files`]). No
//!   later firing answers, so nothing is said about the manager a reload installs.
//! - **Receiver.** Only the running server's own handle. An unscoped or earlier one refuses.
//! - **Reload by the listener.** Decaf runs no reload for a mod. After a call without an answer
//!   that could have been one, the listener expects another manager than the live server holds,
//!   and the rest of that listener refuses ([`StdHost::note_unanswered_world_call`]).
//! - **Launch.** Only an exact Fabric launch of 26.3 with the reviewed resource loader module.
//! - **Mixins.** None may change the getter, store one of the fields on the way, replace what the
//!   constructors are given, or give the manager's class another type or `Object` method.
//!   Four Mixins the rules cannot clear were read whole ([`PINS`]). Each is known by its file and
//!   those its code runs, and is excused from the one question it was read for. One of them is
//!   Fabric's `MultiPackResourceManagerMixin`, the only one that may add an interface.
//!
//! Every other case refuses (`UnknownHostCall`, counted), and so does every member of the manager.

use crate::runtime::events::{EventFiring, GameEvent};
use crate::runtime::game_mixin_gate::{SelectedMixin, may_run_in};
use crate::runtime::graph_mixins::digest;
use crate::runtime::helper_mixins::Pin;
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::runtime::mixin_handlers::{MemberSummary, MixinSummary, Role};
use crate::runtime::{ClassFile, GameMixins, HostKind, MethodRef, StdHost, Value};
use std::collections::BTreeSet;

/// The first resource manager of the running server.
pub(crate) const KEY: &str = "game/server-owned/resource-manager";
/// What [`KEY`] surely is: its class, and all that class extends and implements.
pub(crate) const TYPES: &[&str] = &[
    MANAGER,
    CLOSEABLE,
    RESOURCE_MANAGER,
    PROVIDER,
    "java/lang/AutoCloseable",
];

const MANAGER: &str = "net/minecraft/server/packs/resources/MultiPackResourceManager";
const CLOSEABLE: &str = "net/minecraft/server/packs/resources/CloseableResourceManager";
const RESOURCE_MANAGER: &str = "net/minecraft/server/packs/resources/ResourceManager";
const PROVIDER: &str = "net/minecraft/server/packs/resources/ResourceProvider";
const SERVER: &str = "net/minecraft/server/MinecraftServer";
const DEDICATED: &str = "net/minecraft/server/dedicated/DedicatedServer";
const INTEGRATED: &str = "net/minecraft/client/server/IntegratedServer";
const RESOURCES: &str = "net/minecraft/server/MinecraftServer$ReloadableResources";
const STEM: &str = "net/minecraft/server/WorldStem";
const LOADER: &str = "net/minecraft/server/WorldLoader";
const PACKS: &str = "net/minecraft/server/WorldLoader$PackConfig";
const OPEN_FLOWS: &str = "net/minecraft/client/gui/screens/worldselection/WorldOpenFlows";

const GETTER: (&str, &str) = (
    "getResourceManager",
    "()Lnet/minecraft/server/packs/resources/ResourceManager;",
);
/// The records' accessor, and the field it reads.
const HELD: (&str, &str) = (
    "resourceManager",
    "()Lnet/minecraft/server/packs/resources/CloseableResourceManager;",
);
const HELD_TYPE: &str = "Lnet/minecraft/server/packs/resources/CloseableResourceManager;";
const RESOURCES_TYPE: &str = "Lnet/minecraft/server/MinecraftServer$ReloadableResources;";

const SERVER_CTOR: &str = "(Ljava/lang/Thread;Lnet/minecraft/world/level/storage/LevelStorageSource$LevelStorageAccess;Lnet/minecraft/server/packs/repository/PackRepository;Lnet/minecraft/server/WorldStem;Ljava/util/Optional;Ljava/net/Proxy;Lcom/mojang/datafixers/DataFixer;Lnet/minecraft/server/Services;Lnet/minecraft/server/level/progress/LevelLoadListener;ZLnet/minecraft/server/notifications/NotificationManager;)V";
const DEDICATED_CTOR: &str = "(Ljava/lang/Thread;Lnet/minecraft/world/level/storage/LevelStorageSource$LevelStorageAccess;Lnet/minecraft/server/packs/repository/PackRepository;Lnet/minecraft/server/WorldStem;Ljava/util/Optional;Lnet/minecraft/server/dedicated/DedicatedServerSettings;Lcom/mojang/datafixers/DataFixer;Lnet/minecraft/server/Services;Lnet/minecraft/server/jsonrpc/ManagementServer;Lnet/minecraft/server/notifications/NotificationManager;)V";
const INTEGRATED_CTOR: &str = "(Ljava/lang/Thread;Lnet/minecraft/client/Minecraft;Lnet/minecraft/world/level/storage/LevelStorageSource$LevelStorageAccess;Lnet/minecraft/server/packs/repository/PackRepository;Lnet/minecraft/server/WorldStem;Ljava/util/Optional;Lnet/minecraft/server/Services;Lnet/minecraft/server/level/progress/LevelLoadListener;)V";
const RESOURCES_CTOR: &str = "(Lnet/minecraft/server/packs/resources/CloseableResourceManager;Lnet/minecraft/server/ReloadableServerResources;)V";
const STEM_CTOR: &str = "(Lnet/minecraft/server/packs/resources/CloseableResourceManager;Lnet/minecraft/server/ReloadableServerResources;Lnet/minecraft/core/LayeredRegistryAccess;Lnet/minecraft/world/level/storage/LevelDataAndDimensions$WorldDataAndGenSettings;)V";
const LOAD: (&str, &str) = (
    "load",
    "(Lnet/minecraft/server/WorldLoader$InitConfig;Lnet/minecraft/server/WorldLoader$WorldDataSupplier;Lnet/minecraft/server/WorldLoader$ResultFactory;Ljava/util/concurrent/Executor;Ljava/util/concurrent/Executor;)Ljava/util/concurrent/CompletableFuture;",
);
const LOAD_STEM: (&str, &str) = (
    "loadWorldStem",
    "(Lnet/minecraft/world/level/storage/LevelStorageSource$LevelStorageAccess;Lcom/mojang/serialization/Dynamic;ZLnet/minecraft/server/packs/repository/PackRepository;)Lnet/minecraft/server/WorldStem;",
);

/// MixinExtras' references to a target method's locals, which a handler may write.
const LOCAL_REFS: &str = "Lcom/llamalad7/mixinextras/sugar/ref/";
/// The types under which a handler can be given, or return, the manager or what carries it: their
/// own, what `@Coerce` may widen them to, and `@ModifyArgs`' bundle.
const CARRIERS: [&str; 12] = [
    "Lnet/minecraft/server/WorldStem;",
    RESOURCES_TYPE,
    HELD_TYPE,
    "Lnet/minecraft/server/packs/resources/MultiPackResourceManager;",
    "Lnet/minecraft/server/packs/resources/ResourceManager;",
    "Lnet/minecraft/server/packs/resources/ResourceProvider;",
    "Lcom/mojang/datafixers/util/Pair;",
    "Ljava/lang/Object;",
    "Ljava/lang/Record;",
    "Ljava/lang/AutoCloseable;",
    "Lorg/spongepowered/asm/mixin/injection/invoke/arg/Args;",
    LOCAL_REFS,
];

/// The game and the module these facts were read for.
const GAME_VERSION: &str = "26.3";
const MODULE: &str = "fabric-resource-loader-v1";
const MODULE_VERSION: &str = "3.1.2+5d24f3835d";
/// What that module's Mixin adds to the manager's class. Its one method is Fabric's own.
const FABRIC_MANAGER: &str = "net/fabricmc/fabric/impl/resource/FabricMultiPackResourceManager";

/// What the two ModernFix 5.27.21 handlers run: a getter and the logger of `ModernFix`, whose
/// initializer asks the config for an option and may make a thread pool. Its plugin is here too.
const MODERNFIX: &[(&str, &str)] = &[
    (
        "org/embeddedt/modernfix/ModernFix",
        "ce1ab42580f241357ef3f345ffc7d47ab89be966954e2ceac37bf0de1503c38b",
    ),
    (
        "org/embeddedt/modernfix/resources/ReloadExecutor",
        "cee1ac7ed0b3f56f059e1c2b755952805c25574de0433cfc975550989ef167ba",
    ),
    (
        "org/embeddedt/modernfix/resources/ReloadExecutor$1",
        "3c722865078e53ef55378cc4a1785f9bf520cee0ab17e93e6d6a7367b161ed88",
    ),
    (
        "org/embeddedt/modernfix/core/ModernFixMixinPlugin",
        "06001ab49517d67716a3c6815475fb01c2b20bd48f0cc9dcf538096181f8cf12",
    ),
    (
        "org/embeddedt/modernfix/core/config/ModernFixEarlyConfig",
        "237c54f6883c0c7511a42119152062e88b52c3111ef9b860b7da9a3ece0cc7f0",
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

/// The Mixins that were read whole (javap), as the rules below refuse a harmless one or, for the
/// last, cannot tell its interface from another of that name. A pin excuses its Mixin from one
/// question alone ([`StdHost::first_manager_kept`], [`StdHost::manager_class_kept`]); every other
/// rule still reads the Mixin's summary.
const PINS: &[Pin] = &[
    // `@ModifyArg` in any method, on argument 6 (an `Executor`) of
    // `ReloadableServerResources.loadResources`. `getResourceManager` makes no such call.
    Pin {
        target: SERVER,
        mixin: "org/embeddedt/modernfix/common/mixin/perf/dedicated_reload_executor/MinecraftServerMixin",
        sha256: "ec0922e787090ba7245eb1f5db653c882ab5dc4f7432cbcdb85dc4cfcf8d71a6",
        declared: &[],
        used: MODERNFIX,
        refmap: None,
        opened: None,
    },
    // Starts a stopwatch as `load` begins and returns `whenComplete` of its future, which completes
    // with the same result or fails. The `LocalRef` is a `@Share` of this Mixin, no local of `load`.
    Pin {
        target: LOADER,
        mixin: "org/embeddedt/modernfix/common/mixin/feature/measure_time/WorldLoaderMixin",
        sha256: "d21a964631bbee43cf51befa979a28a7bffe72062236edb28249fbe3ceb80d36",
        declared: &[],
        used: MODERNFIX,
        refmap: None,
        opened: None,
    },
    // Fabric registry sync 8.0.7. Is given the `WorldStem` by value, reads its registries and returns
    // a `Lifecycle`. The other handler makes the backup screen with the callbacks it was given.
    Pin {
        target: OPEN_FLOWS,
        mixin: "net/fabricmc/fabric/mixin/registry/sync/client/WorldOpenFlowsMixin",
        sha256: "c408f8c72b8dd7138c704f48e8e8380ff2378fe1d4c7c7f9d4d2dc5a84ab8993",
        declared: &[],
        used: &[
            (
                "net/fabricmc/fabric/impl/registry/sync/validate/RegistryCustomContentState",
                "4d7ef9992d313e4b36c1e1d5a399452e130f6be752f0baa99d6689be09e68844",
            ),
            (
                "net/fabricmc/fabric/impl/registry/sync/validate/RegistryCustomContentState$Missing",
                "22d2e3f0e408b3877c7e0a5194ce56b1682aa2fad0221d0a787d86ad8baf05a9",
            ),
            (
                "net/fabricmc/fabric/impl/registry/sync/validate/RegistryCustomContentState$Status",
                "d0a14f3b8e3b66bd10f62fc1d8472f1e4357937bb2a72cb2343a0cfec4570d55",
            ),
            (
                "net/fabricmc/fabric/impl/client/registry/sync/validate/DetailedBackupConfirmScreen",
                "8c8fea4ab62ae66337292bf34b1e1bc7c9b1543a4f5862a9f80e9133b8396a40",
            ),
        ],
        refmap: None,
        opened: None,
    },
    // Keeps the constructor's `PackType` in a field of its own and adds [`FABRIC_MANAGER`], one
    // abstract method.
    Pin {
        target: MANAGER,
        mixin: "net/fabricmc/fabric/mixin/resource/MultiPackResourceManagerMixin",
        sha256: "e6d7848ecc38b949fcf99553b6776306f4c3a884cacaeab6edaaea985aa6cca6",
        declared: &[],
        used: &[(
            FABRIC_MANAGER,
            "506bd4959d2e484e0db88dc6fceecd3e0cdf7c40adb52335f832c2c6f34e12e2",
        )],
        refmap: None,
        opened: None,
    },
];

/// Whether the Mixin of `summary`, selected on `targets`, is one of [`PINS`] on that target alone,
/// and `lookup`, the mods' own classes, answers all the pin names with the files that were read.
pub(crate) fn pinned<'a>(
    summary: &MixinSummary,
    targets: &BTreeSet<&str>,
    lookup: &dyn Fn(&str) -> Option<&'a ClassFile>,
) -> bool {
    pinned_in(PINS, summary, targets, lookup)
}

fn pinned_in<'a>(
    pins: &[Pin],
    summary: &MixinSummary,
    targets: &BTreeSet<&str>,
    lookup: &dyn Fn(&str) -> Option<&'a ClassFile>,
) -> bool {
    pins.iter()
        .find(|pin| pin.mixin == summary.mixin)
        .is_some_and(|pin| {
            targets.len() == 1
                && targets.contains(pin.target)
                && summary.targets == [pin.target]
                && std::iter::once((pin.mixin, pin.sha256))
                    .chain(pin.used.iter().copied())
                    .all(|(name, hex)| {
                        lookup(name).is_some_and(|file| {
                            file.name.as_str() == name && digest(hex) == Some(sha256(&file.raw))
                        })
                    })
        })
}

/// Feed what a stored selection depends on into a cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    for pin in PINS {
        sink(pin.target.as_bytes());
        for (name, hex) in std::iter::once((pin.mixin, pin.sha256)).chain(pin.used.iter().copied())
        {
            sink(name.as_bytes());
            sink(hex.as_bytes());
        }
    }
}

/// Whether `r` is `MinecraftServer.getResourceManager()`, as a listener's bytecode names it.
pub(crate) fn is_getter(r: &MethodRef) -> bool {
    r.owner == SERVER && (r.name.as_str(), r.descriptor.as_str()) == GETTER
}

/// A handler that only runs beside the target's code: it neither skips any nor writes a local.
fn runs_beside(member: &MemberSummary) -> bool {
    matches!(&member.role, Role::Injector(kind) if kind == "Inject")
        && !member.cancellable
        && !member.descriptor.contains(LOCAL_REFS)
}

/// Whether `member`, an injector, may put another object where the manager or its carrier goes.
fn may_swap(member: &MemberSummary) -> bool {
    member.of_unknown_injector()
        || !runs_beside(member) && CARRIERS.iter().any(|kind| member.descriptor.contains(kind))
}

fn named(member: &MemberSummary) -> Option<String> {
    Some(format!("{:?} {}", member.role, member.name))
}

/// Why `m` may make `owner.name(descriptor)` answer something else.
fn changes_getter(
    m: &SelectedMixin,
    owner: &str,
    (name, descriptor): (&str, &str),
) -> Option<String> {
    let changes = |member: &&MemberSummary| {
        may_run_in(member, owner, name, descriptor)
            // A generated method of the getter's name replaces it, whatever it reads.
            || matches!(member.role, Role::Accessor | Role::Invoker)
                && (member.name.as_str(), member.descriptor.as_str()) == (name, descriptor)
    };
    m.summary.members.iter().find(changes).and_then(named)
}

/// Why `m` may change which manager `owner.name(descriptor)` takes, makes or passes on.
fn changes_passage(
    m: &SelectedMixin,
    owner: &str,
    (name, descriptor): (&str, &str),
) -> Option<String> {
    let changes = |member: &&MemberSummary| {
        may_run_in(member, owner, name, descriptor)
            && !runs_beside(member)
            // A cancelled or replaced method gives its caller something else, whatever the types.
            && (!matches!(&member.role, Role::Injector(kind) if kind != "Inject")
                || may_swap(member))
    };
    m.summary.members.iter().find(changes).and_then(named)
}

/// Why `m` may swap the manager in any method of a class that passes it through its lambdas.
fn swaps_anywhere(m: &SelectedMixin) -> Option<String> {
    let swaps = |member: &&MemberSummary| match member.role {
        Role::Overwrite => true,
        Role::Injector(_) => may_swap(member),
        _ => false,
    };
    m.summary.members.iter().find(swaps).and_then(named)
}

impl StdHost {
    /// The manager shim lacks FabricMultiPackResourceManager. Charge each exposure after
    /// dispatch so this limitation cannot be mistaken for a failed getter or a reload.
    pub fn count_resource_manager_reads(&mut self) {
        for _ in 0..std::mem::take(&mut self.resource_manager_reads) {
            self.note_unknown_game_hook(
                "MultiPackResourceManager: Fabric implementation interface unavailable",
            );
        }
    }

    /// The answer to `MinecraftServer.getResourceManager()` on `receiver`, or `None` when it must
    /// refuse (module docs).
    pub(crate) fn starting_resource_manager(
        &self,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Value> {
        let Value::Host(server) = receiver else {
            return None;
        };
        if !args.is_empty()
            || server.kind() != HostKind::GameSingleton
            || server.key() != "game/server"
            || !self.server_running()
            || self.stale_server(receiver)
        {
            return None;
        }
        // `None` outside a `ServerStarting` firing.
        self.starting_weapon_files()?;
        if !self.reviewed_resource_loader() {
            return None;
        }
        let dedicated = self.game_event.as_deref()?.facade.dedicated;
        self.first_manager_kept(dedicated)
            .then(|| self.scope_server_level(crate::runtime::game_object::server_value(KEY.into())))
    }

    /// Whether this is an exact Fabric launch of the game and module the facts are of.
    fn reviewed_resource_loader(&self) -> bool {
        self.fabric_exact_builtins
            .get("minecraft")
            .is_some_and(|version| version == GAME_VERSION)
            && self
                .fabric_exact
                .as_ref()
                .and_then(|mods| mods.get(MODULE))
                .and_then(|module| module.document["version"].as_str())
                == Some(MODULE_VERSION)
    }

    /// Whether `m`, on `owner`, is one of [`PINS`] there as it was read: no plugin may edit the
    /// class under it, no refmap gives its names another meaning, and no Mixin is on what it runs.
    fn read_whole(&self, owner: &str, m: &SelectedMixin) -> bool {
        m.first_manager
            && m.summary.opaque.is_none()
            && PINS
                .iter()
                .find(|pin| pin.target == owner && pin.mixin == m.summary.mixin)
                .is_some_and(|pin| {
                    self.mixin_unmapped(pin.mixin)
                        && pin.used.iter().all(|&(class, _)| {
                            !self.entity_owner_hooked(class)
                                && self.pack_mixin_configs(class).is_empty()
                        })
                })
    }

    /// Whether every selected Mixin leaves a starting server the manager 26.3 gives it, and that
    /// manager the class and identity 26.3 gives it. `Absent`: true; `Pending`: false.
    fn first_manager_kept(&self, dedicated: bool) -> bool {
        let (server, constructor) = if dedicated {
            (DEDICATED, DEDICATED_CTOR)
        } else {
            (INTEGRATED, INTEGRATED_CTOR)
        };
        let getter = |owner: &str, method: (&str, &str)| {
            self.game_member_untouched(owner, &format!("{}{}", method.0, method.1), &|m| {
                changes_getter(m, owner, method)
                    .filter(|_| method != GETTER || !self.read_whole(owner, m))
            })
        };
        let passes = |owner: &str, method: (&str, &str)| {
            self.game_member_untouched(
                owner,
                &format!("manager in {}{}", method.0, method.1),
                &|m| {
                    changes_passage(m, owner, method)
                        .filter(|_| method != LOAD || !self.read_whole(owner, m))
                },
            )
        };
        let lambdas = |owner: &str| {
            self.game_member_untouched(owner, "manager in any method", &|m| {
                swaps_anywhere(m).filter(|_| !self.read_whole(owner, m))
            })
        };
        getter(SERVER, GETTER)
            && getter(server, GETTER)
            && self.game_field_never_stored(SERVER, "resources", RESOURCES_TYPE)
            && [RESOURCES, STEM].into_iter().all(|record| {
                getter(record, HELD)
                    && self.game_field_untouched(record, HELD.0, HELD_TYPE)
                    && self.game_initializers_leave(record, HELD.0, HELD_TYPE)
            })
            && passes(SERVER, ("<init>", SERVER_CTOR))
            && passes(server, ("<init>", constructor))
            && passes(RESOURCES, ("<init>", RESOURCES_CTOR))
            && passes(STEM, ("<init>", STEM_CTOR))
            && passes(
                PACKS,
                (
                    "createResourceManager",
                    "()Lcom/mojang/datafixers/util/Pair;",
                ),
            )
            && passes(LOADER, LOAD)
            && lambdas(LOADER)
            && (dedicated || passes(OPEN_FLOWS, LOAD_STEM) && lambdas(OPEN_FLOWS))
            && self.manager_class_kept()
    }

    /// Whether the manager still has the types and the `Object` methods of 26.3's class, but for
    /// the interface Fabric's pinned Mixin adds.
    fn manager_class_kept(&self) -> bool {
        let soft = |mixin: &str| match self.game_mixins() {
            GameMixins::Selected(selection) => selection
                .launch_classes
                .as_ref()
                .and_then(|classes| classes.mixins.get(mixin))
                .is_some_and(|(_, edges)| !edges.soft.is_empty()),
            _ => false,
        };
        let types = |owner: &str, m: &SelectedMixin| {
            let s = &*m.summary;
            s.interfaces
                .iter()
                .find(|added| *added != FABRIC_MANAGER || !self.read_whole(owner, m))
                .map(|added| format!("it adds {added}"))
                .or_else(|| soft(&s.mixin).then(|| "it adds an interface".to_owned()))
        };
        [MANAGER, CLOSEABLE, RESOURCE_MANAGER, PROVIDER]
            .into_iter()
            .all(|owner| self.game_member_untouched(owner, "<types>", &|m| types(owner, m)))
            && [
                ("equals", "(Ljava/lang/Object;)Z"),
                ("hashCode", "()I"),
                ("toString", "()Ljava/lang/String;"),
            ]
            .into_iter()
            .all(|method| {
                self.game_member_untouched(MANAGER, &format!("{}{}", method.0, method.1), &|m| {
                    changes_getter(m, MANAGER, method)
                })
            })
    }
}

/// Whether `firing` is a `ServerStarting` one with verified weapon files, whose server still has
/// its first manager.
pub(crate) fn holds_first(firing: &EventFiring) -> bool {
    firing.event == GameEvent::ServerStarting
        && firing
            .facade
            .weapon_files
            .as_ref()
            .is_some_and(|files| !files.is_empty())
}

/// Whether `r` belongs to the server's own code or its commands, or takes something of theirs, so
/// that it may start a reload (`ReloadCommand.reloadPacks` takes only ids and a command source).
pub(crate) fn may_reload(r: &MethodRef) -> bool {
    const OWNERS: [&str; 3] = [
        "net/minecraft/server/",
        "net/minecraft/commands/",
        "com/mojang/brigadier/",
    ];
    let parameters = r
        .descriptor
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .map_or("", |(parameters, _)| parameters);
    OWNERS
        .iter()
        .any(|owner| r.owner.starts_with(owner) || parameters.contains(&format!("L{owner}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, GameListener, ListenerCall};
    use crate::runtime::helper_mixins::tests::{hex, launch_with, pack_files, row};
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{FabricExactMod, Host, HostRef, MixinConfig, NativeError, Selection};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    fn method(owner: &str, (name, descriptor): (&str, &str)) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn module(version: &str) -> BTreeMap<String, FabricExactMod> {
        let json = format!(r#"{{"schemaVersion":1,"id":"{MODULE}","version":"{version}"}}"#);
        let module = FabricExactMod::from_bytes(MODULE, json.as_bytes(), None).unwrap();
        [(MODULE.to_owned(), module)].into()
    }

    fn game(version: &str) -> BTreeMap<String, String> {
        [("minecraft".to_owned(), version.to_owned())].into()
    }

    /// The pinned launch, with a started server.
    fn pinned() -> StdHost {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.set_exact_fabric_mods(module(MODULE_VERSION));
        host.set_exact_fabric_builtins(game(GAME_VERSION));
        host.start_server_views();
        host
    }

    fn firing(event: GameEvent, files: Option<usize>, dedicated: bool) -> EventFiring {
        let facade = EventFacade {
            dedicated,
            weapon_files: files.map(|count| {
                (0..count)
                    .map(|i| (format!("demo:weapon_attributes/{i}.json"), b"{}".to_vec()))
                    .collect()
            }),
            ..EventFacade::default()
        };
        EventFiring::new(event, facade.into(), EventContext::default())
    }

    fn starting() -> EventFiring {
        firing(GameEvent::ServerStarting, Some(2), true)
    }

    fn listener(event: GameEvent) -> GameListener {
        GameListener::fabric_in_jvm(event, Value::Int(0)).unwrap()
    }

    /// Start a listener for `firing`: its call, and the server it was handed.
    fn enter(host: &mut StdHost, firing: &mut EventFiring) -> (ListenerCall, Value) {
        let entered = listener(firing.event).enter(firing, host).unwrap();
        let call = entered.unwrap();
        let server = call.arguments[0].clone();
        (call, server)
    }

    fn leave(host: &mut StdHost, firing: &mut EventFiring, call: ListenerCall) {
        listener(firing.event).leave(call, firing, host);
    }

    /// What `r` answers on `receiver`, or `None` for a refusal, which names the call.
    fn call(host: &mut StdHost, r: &MethodRef, receiver: &Value) -> Option<HostRef> {
        match host.invoke_instance(r, receiver, &[]) {
            Ok(Value::Host(answer)) => Some(answer),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(&refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn ask(host: &mut StdHost, receiver: &Value) -> Option<HostRef> {
        call(host, &method(SERVER, GETTER), receiver)
    }

    /// Whether a listener of `firing` on `host` gets the manager.
    fn answers(host: &mut StdHost, mut firing: EventFiring) -> bool {
        let (_, server) = enter(host, &mut firing);
        ask(host, &server).is_some()
    }

    #[test]
    fn a_starting_server_has_one_manager_for_all_its_listeners() {
        for dedicated in [true, false] {
            let mut host = pinned();
            let mut starting = firing(GameEvent::ServerStarting, Some(2), dedicated);
            let mut first: Option<HostRef> = None;
            for _ in 0..2 {
                let (call, server) = enter(&mut host, &mut starting);
                for _ in 0..2 {
                    let manager = ask(&mut host, &server).unwrap();
                    assert_eq!(manager.kind(), HostKind::GameSingleton);
                    assert_eq!(manager.key(), KEY);
                    assert!(manager.canonical() && manager.server_scope().is_some());
                    assert!(crate::runtime::game_object::ends_with_the_server(&manager));
                    assert_eq!(crate::runtime::game_object::declared_types(KEY), TYPES);
                    let first = first.get_or_insert_with(|| manager.clone());
                    assert_eq!(first.same_object(&manager), Some(true));
                }
                leave(&mut host, &mut starting, call);
            }
            assert_eq!(host.unknown_host_call_count(), 0);
            host.count_resource_manager_reads();
            assert_eq!(host.unknown_host_call_count(), 4);
            host.count_resource_manager_reads();
            assert_eq!(host.unknown_host_call_count(), 4);
        }
    }

    #[test]
    fn only_a_starting_firing_with_verified_files_answers() {
        let event = GameEvent::ServerStarting;
        assert!(answers(&mut pinned(), starting()));
        assert!(!answers(&mut pinned(), firing(event, None, true)));
        assert!(!answers(&mut pinned(), firing(event, Some(0), true)));
        // Even if another event's façade carried some: a reload may have run by then.
        for event in [
            GameEvent::ServerStarted,
            GameEvent::ServerTickStart,
            GameEvent::ServerStopping,
        ] {
            assert!(
                !answers(&mut pinned(), firing(event, Some(2), true)),
                "{event:?}"
            );
        }
    }

    #[test]
    fn only_the_pinned_launch_answers() {
        let with = |mods: Option<BTreeMap<_, _>>, builtins: Option<BTreeMap<_, _>>| {
            let mut host = StdHost::new().with_strict_unknown_host_calls();
            if let Some(mods) = mods {
                host.set_exact_fabric_mods(mods);
            }
            if let Some(builtins) = builtins {
                host.set_exact_fabric_builtins(builtins);
            }
            host.start_server_views();
            answers(&mut host, starting())
        };
        let mods = || Some(module(MODULE_VERSION));
        assert!(with(mods(), Some(game(GAME_VERSION))));
        assert!(!with(None, Some(game(GAME_VERSION))));
        assert!(!with(Some(BTreeMap::new()), Some(game(GAME_VERSION))));
        assert!(!with(
            Some(module("3.1.0+5af7744b5d")),
            Some(game(GAME_VERSION))
        ));
        assert!(!with(mods(), None));
        assert!(!with(mods(), Some(game("26.2"))));
    }

    #[test]
    fn only_the_getter_itself_on_the_live_server_answers() {
        let mut host = pinned();
        let (_, server) = enter(&mut host, &mut starting());
        assert!(ask(&mut host, &server).is_some());
        // The same key without this server's scope, and other objects.
        for key in ["game/server", "game/player-list", KEY] {
            let other = Value::Host(HostRef::new(HostKind::GameSingleton, key));
            assert_eq!(host.starting_resource_manager(&other, &[]), None, "{key}");
        }
        let text = Value::Ref(Some("game/server".into()));
        assert_eq!(host.starting_resource_manager(&text, &[]), None);
        assert_eq!(host.starting_resource_manager(&Value::Ref(None), &[]), None);
        assert_eq!(
            host.starting_resource_manager(&server, &[Value::Int(0)]),
            None
        );
        // Another owner, name or descriptor is another member.
        for r in [
            method("net/minecraft/client/Minecraft", GETTER),
            method(DEDICATED, GETTER),
            method(SERVER, ("resourceManager", GETTER.1)),
            method(SERVER, (GETTER.0, HELD.1)),
        ] {
            assert!(!is_getter(&r), "{r:?}");
        }
        // It had an answer all along.
        assert!(ask(&mut host, &server).is_some());
    }

    #[test]
    fn a_host_without_a_started_server_refuses() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.set_exact_fabric_mods(module(MODULE_VERSION));
        host.set_exact_fabric_builtins(game(GAME_VERSION));
        assert!(!answers(&mut host, starting()));
        let mut host = pinned();
        host.begin_server_stopped(None);
        assert!(!answers(&mut host, starting()));
        let mut host = pinned();
        host.begin_failed_server_stopped();
        assert!(!answers(&mut host, starting()));
    }

    #[test]
    fn the_next_server_has_another_manager() {
        let mut host = pinned();
        let mut one = starting();
        let (call, old_server) = enter(&mut host, &mut one);
        let old = ask(&mut host, &old_server).unwrap();
        leave(&mut host, &mut one, call);
        assert!(ask(&mut host, &old_server).is_none(), "after the listener");

        host.start_server_views();
        assert!(host.stale_server(&Value::Host(old.clone())));
        let (_, server) = enter(&mut host, &mut starting());
        assert!(ask(&mut host, &old_server).is_none(), "a kept server");
        let new = ask(&mut host, &server).unwrap();
        assert_eq!(old.same_object(&new), Some(false));

        // A next server whose files were not verified gets no manager from the last one.
        host.start_server_views();
        assert!(!answers(
            &mut host,
            firing(GameEvent::ServerStarting, None, true)
        ));
    }

    #[test]
    fn a_reload_ends_the_answer() {
        const COLLECTION: &str = "(Ljava/util/Collection;)Ljava/util/concurrent/CompletableFuture;";
        let mut host = pinned();
        let mut firing = starting();
        let (entered, server) = enter(&mut host, &mut firing);
        assert!(ask(&mut host, &server).is_some());
        assert!(host.starting_weapon_files().is_some());
        // Refused, so the live server keeps its manager and this listener expects another.
        let reload = method(SERVER, ("reloadResources", COLLECTION));
        assert!(
            host.invoke_instance(&reload, &server, &[Value::Ref(None)])
                .is_err()
        );
        assert!(ask(&mut host, &server).is_none());
        assert!(
            host.starting_weapon_files().is_none(),
            "retained manager or resource after reload"
        );
        leave(&mut host, &mut firing, entered);

        for (r, ends) in [
            (
                method(
                    "net/minecraft/server/commands/ReloadCommand",
                    (
                        "reloadPacks",
                        "(Ljava/util/Collection;Lnet/minecraft/commands/CommandSourceStack;)V",
                    ),
                ),
                true,
            ),
            (
                method(
                    "net/minecraft/commands/Commands",
                    (
                        "performPrefixedCommand",
                        "(Lnet/minecraft/commands/CommandSourceStack;Ljava/lang/String;)V",
                    ),
                ),
                true,
            ),
            (
                method(
                    "demo/Helper",
                    ("run", "(Lnet/minecraft/server/MinecraftServer;)V"),
                ),
                true,
            ),
            (
                method("net/minecraft/world/item/ItemStack", ("getCount", "()I")),
                false,
            ),
        ] {
            // The next listener reads the live server, which got no reload.
            let (entered, server) = enter(&mut host, &mut firing);
            assert!(ask(&mut host, &server).is_some());
            host.note_unanswered_world_call(&r, None, &[]);
            assert_eq!(ask(&mut host, &server).is_none(), ends, "{r:?}");
            assert_eq!(host.starting_weapon_files().is_none(), ends, "{r:?}");
            leave(&mut host, &mut firing, entered);
        }
        let (entered, server) = enter(&mut host, &mut firing);
        host.note_refused_call();
        assert!(ask(&mut host, &server).is_none());
        leave(&mut host, &mut firing, entered);
    }

    #[test]
    fn every_member_of_the_manager_still_refuses() {
        let mut host = pinned();
        let (_, server) = enter(&mut host, &mut starting());
        let manager = Value::Host(ask(&mut host, &server).unwrap());
        for owner in [MANAGER, RESOURCE_MANAGER] {
            for member in [
                ("getNamespaces", "()Ljava/util/Set;"),
                ("listPacks", "()Ljava/util/stream/Stream;"),
                ("close", "()V"),
            ] {
                assert!(call(&mut host, &method(owner, member), &manager).is_none());
            }
        }
    }

    fn under_selection(selection: Selection, dedicated: bool) -> bool {
        let mut host = pinned();
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        answers(
            &mut host,
            firing(GameEvent::ServerStarting, Some(2), dedicated),
        )
    }

    #[test]
    fn an_unread_pending_or_late_selection_refuses() {
        let mut host = pinned();
        host.install_game_mixins(GameMixins::Pending);
        assert!(!answers(&mut host, starting()));
        let unread = |target: &str| {
            let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
            Selection::build(&rows, vec![], &|_| None).with_empty_field_stores()
        };
        for target in [
            SERVER,
            RESOURCES,
            STEM,
            LOADER,
            PACKS,
            MANAGER,
            CLOSEABLE,
            RESOURCE_MANAGER,
            PROVIDER,
        ] {
            for dedicated in [true, false] {
                assert!(!under_selection(unread(target), dedicated), "{target}");
            }
        }
        // The other side's classes are not on the way.
        for (target, dedicated) in [(DEDICATED, true), (INTEGRATED, false), (OPEN_FLOWS, false)] {
            assert!(!under_selection(unread(target), dedicated), "{target}");
            assert!(under_selection(unread(target), !dedicated), "{target}");
        }
        let elsewhere = || unread("net/minecraft/server/level/ServerLevel");
        assert!(under_selection(elsewhere(), true));
        let mut partial = elsewhere();
        partial.mark_incomplete(&[STEM.to_owned()].into());
        assert!(!under_selection(partial, true));
        let mut host = pinned();
        host.install_game_mixins(GameMixins::Selected(elsewhere().into()));
        host.note_late_selection();
        assert!(!answers(&mut host, starting()));
    }

    const STUBS: [(&str, &str); 8] = [
        (
            "net/minecraft/server/packs/resources/ResourceManager.java",
            "package net.minecraft.server.packs.resources; public interface ResourceManager {}",
        ),
        (
            "net/minecraft/server/packs/resources/CloseableResourceManager.java",
            "package net.minecraft.server.packs.resources; public interface CloseableResourceManager extends ResourceManager {}",
        ),
        (
            "net/minecraft/server/WorldStem.java",
            "package net.minecraft.server; public class WorldStem {}",
        ),
        (
            "net/minecraft/server/MinecraftServer.java",
            "package net.minecraft.server; public class MinecraftServer { public static class ReloadableResources {} }",
        ),
        (
            "net/fabricmc/fabric/impl/resource/FabricMultiPackResourceManager.java",
            "package net.fabricmc.fabric.impl.resource; public interface FabricMultiPackResourceManager {}",
        ),
        (
            "com/llamalad7/mixinextras/sugar/ref/LocalRef.java",
            "package com.llamalad7.mixinextras.sugar.ref; public interface LocalRef<T> { void set(T value); }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/ModifyArg.java",
            "package org.spongepowered.asm.mixin.injection; public @interface ModifyArg { String[] method() default {}; At at(); }",
        ),
        (
            "org/spongepowered/asm/mixin/Overwrite.java",
            "package org.spongepowered.asm.mixin; public @interface Overwrite {}",
        ),
    ];

    /// One Mixin per case, the class it targets, what it implements, its body, and whether the
    /// manager still answers.
    const CASES: &[(&str, &str, &str, &str, bool)] = &[
        // The getter, its override and the field it reads.
        (
            "Getter",
            SERVER,
            "",
            r#"@Inject(method="getResourceManager",at=@At("HEAD")) private void x(CallbackInfo ci) {}"#,
            false,
        ),
        (
            "Override",
            DEDICATED,
            "",
            "public ResourceManager getResourceManager() { return null; }",
            false,
        ),
        (
            "Generated",
            SERVER,
            "",
            r#"@Accessor("other") public abstract ResourceManager getResourceManager();"#,
            false,
        ),
        (
            "Opened",
            SERVER,
            "",
            r#"@Accessor("resources") abstract void demo$set(MinecraftServer.ReloadableResources r);"#,
            false,
        ),
        (
            "Store",
            SERVER,
            "",
            r#"@Shadow private MinecraftServer.ReloadableResources resources; @Inject(method="tick",at=@At("HEAD")) private void x(CallbackInfo ci) { resources = null; }"#,
            false,
        ),
        // The two records.
        (
            "HeldGetter",
            RESOURCES,
            "",
            "@Overwrite public CloseableResourceManager resourceManager() { return null; }",
            false,
        ),
        (
            "StemField",
            STEM,
            "",
            "@Shadow @Final @Mutable private CloseableResourceManager resourceManager;",
            false,
        ),
        // What the constructors are given, and where the manager is made.
        (
            "Stem",
            DEDICATED,
            "",
            r#"@ModifyArg(method="<init>",at=@At("INVOKE")) private static WorldStem x(WorldStem s) { return s; }"#,
            false,
        ),
        (
            "Local",
            SERVER,
            "",
            r#"@Inject(method="<init>",at=@At("HEAD")) private static void x(CallbackInfo ci, com.llamalad7.mixinextras.sugar.ref.LocalRef<Object> s) {}"#,
            false,
        ),
        (
            "Made",
            PACKS,
            "",
            r#"@Inject(method="createResourceManager",at=@At("HEAD"),cancellable=true) private void x(CallbackInfo ci) {}"#,
            false,
        ),
        (
            "Lambda",
            LOADER,
            "",
            r#"@ModifyArg(method="lambda$load$4",at=@At("INVOKE")) private static CloseableResourceManager x(CloseableResourceManager m) { return m; }"#,
            false,
        ),
        // The manager's own class.
        (
            "Typed",
            MANAGER,
            "implements Runnable",
            "public void run() {}",
            false,
        ),
        (
            "TypedAbove",
            RESOURCE_MANAGER,
            "implements Runnable",
            "public void run() {}",
            false,
        ),
        (
            "Hash",
            MANAGER,
            "",
            "public int hashCode() { return 1; }",
            false,
        ),
        // The interface alone admits no Mixin ([`PINS`]).
        (
            "Fabric",
            MANAGER,
            "implements net.fabricmc.fabric.impl.resource.FabricMultiPackResourceManager",
            r#"private Object packType; @Inject(method="<init>",at=@At("TAIL")) private void init(CallbackInfo ci) { packType = null; }"#,
            false,
        ),
        // What leaves it alone, the shape of one of Fabric API's own Mixins first.
        (
            "Entries",
            LOADER,
            "",
            r#"@ModifyArg(method="lambda$load$1",at=@At("INVOKE")) private static java.util.List<?> x(java.util.List<?> l) { return l; }"#,
            true,
        ),
        (
            "Constructed",
            SERVER,
            "implements Runnable",
            r#"private Object seen; public void run() {} @Inject(method="<init>",at=@At("RETURN")) private void x(WorldStem s, CallbackInfo ci) { seen = s; }"#,
            true,
        ),
        (
            "Reads",
            SERVER,
            "",
            r#"@Accessor("resources") abstract MinecraftServer.ReloadableResources demo$get(); @Inject(method="tick",at=@At("HEAD"),cancellable=true) private void x(CallbackInfo ci) {}"#,
            true,
        ),
        (
            "Listing",
            MANAGER,
            "",
            r#"@Inject(method="listResources",at=@At("HEAD"),cancellable=true) private void x(CallbackInfo ci) {}"#,
            true,
        ),
    ];

    #[test]
    fn only_a_mixin_that_can_change_the_manager_refuses_it() {
        let mut source = String::from(
            "package demo;
             import net.minecraft.server.*;
             import net.minecraft.server.packs.resources.*;
             import org.spongepowered.asm.mixin.*;
             import org.spongepowered.asm.mixin.gen.*;
             import org.spongepowered.asm.mixin.injection.*;
             import org.spongepowered.asm.mixin.injection.callback.*;\n",
        );
        for (name, target, implements, body, _) in CASES {
            let target = target.replace('/', ".");
            source += &format!(
                "@Mixin(targets=\"{target}\") abstract class {name} {implements} {{ {body} }}\n"
            );
        }
        let mut sources = STUBS.to_vec();
        sources.push(("demo/Mixins.java", &source));
        let Some(files) = javac("facade-resource-manager", &sources) else {
            return;
        };
        let classes: BTreeMap<_, _> = files
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let select = |name: &str, target: &str| {
            let rows = [(format!("demo/{name}"), [target.to_owned()].into())].into();
            Selection::build(&rows, vec![], &|key| classes.get(key)).with_empty_field_stores()
        };
        for (name, target, _, _, expected) in CASES {
            let selected = select(name, target);
            let cached = Selection::from_bytes(&selected.to_bytes()).unwrap();
            assert_eq!(under_selection(selected, true), *expected, "{name}");
            assert_eq!(under_selection(cached, true), *expected, "cached {name}");
        }
        // An interface given by `@Implements`, which only the launch's class facts name.
        for (soft, expected) in [(vec![], true), (vec!["demo/Soft".to_owned()], false)] {
            let mut selected = select("Listing", MANAGER);
            let mut launch = LaunchClasses::default();
            let edges = MixinInterfaces {
                is_interface: false,
                accessor: false,
                declared: vec![],
                soft,
            };
            launch
                .mixins
                .insert("demo/Listing".into(), ([1; 32], edges));
            selected.launch_classes = Some(launch);
            assert_eq!(under_selection(selected, true), expected);
        }
    }

    /// Fixtures under the pins' own names, with the shapes of the real handlers. `{EXTRA}` is code
    /// at the head of the one on the server.
    const READ: &[(&str, &str)] = &[
        (
            "org/embeddedt/modernfix/ModernFix.java",
            "package org.embeddedt.modernfix; public class ModernFix { public static java.util.concurrent.Executor resourceReloadExecutor() { return null; } }",
        ),
        (
            "net/fabricmc/fabric/impl/registry/sync/validate/RegistryCustomContentState.java",
            "package net.fabricmc.fabric.impl.registry.sync.validate; public class RegistryCustomContentState {}",
        ),
        (
            "com/llamalad7/mixinextras/injector/ModifyReturnValue.java",
            "package com.llamalad7.mixinextras.injector; public @interface ModifyReturnValue { String[] method(); org.spongepowered.asm.mixin.injection.At[] at(); }",
        ),
        (
            "com/llamalad7/mixinextras/injector/ModifyExpressionValue.java",
            "package com.llamalad7.mixinextras.injector; public @interface ModifyExpressionValue { String[] method(); org.spongepowered.asm.mixin.injection.At[] at(); }",
        ),
        (
            "org/embeddedt/modernfix/common/mixin/perf/dedicated_reload_executor/MinecraftServerMixin.java",
            r#"package org.embeddedt.modernfix.common.mixin.perf.dedicated_reload_executor;
            import java.util.concurrent.Executor;
            import org.spongepowered.asm.mixin.*;
            import org.spongepowered.asm.mixin.injection.*;
            @Mixin(targets="net.minecraft.server.MinecraftServer") public class MinecraftServerMixin {
                @Shadow private net.minecraft.server.MinecraftServer.ReloadableResources resources;
                @ModifyArg(method="*", at=@At(value="INVOKE", target="Lnet/minecraft/server/ReloadableServerResources;loadResources()V"))
                private Executor getReloadExecutor(Executor e) { {EXTRA} return org.embeddedt.modernfix.ModernFix.resourceReloadExecutor(); }
            }"#,
        ),
        (
            "org/embeddedt/modernfix/common/mixin/feature/measure_time/WorldLoaderMixin.java",
            r#"package org.embeddedt.modernfix.common.mixin.feature.measure_time;
            import com.llamalad7.mixinextras.sugar.ref.LocalRef;
            import java.util.concurrent.CompletableFuture;
            import org.spongepowered.asm.mixin.*;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.*;
            @Mixin(targets="net.minecraft.server.WorldLoader") public class WorldLoaderMixin {
                @Inject(method="load", at=@At("HEAD"))
                private static void startStopwatch(CallbackInfo ci, LocalRef<Object> watch) { watch.set("on"); }
                @com.llamalad7.mixinextras.injector.ModifyReturnValue(method="load", at=@At("RETURN"))
                private static CompletableFuture<?> finishStopwatch(CompletableFuture<?> f, LocalRef<Object> watch) { return f; }
            }"#,
        ),
        (
            "net/fabricmc/fabric/mixin/registry/sync/client/WorldOpenFlowsMixin.java",
            r#"package net.fabricmc.fabric.mixin.registry.sync.client;
            import org.spongepowered.asm.mixin.*;
            import org.spongepowered.asm.mixin.injection.*;
            @Mixin(targets="net.minecraft.client.gui.screens.worldselection.WorldOpenFlows") public class WorldOpenFlowsMixin {
                @com.llamalad7.mixinextras.injector.ModifyExpressionValue(method="openWorldCheckWorldStemCompatibility", at=@At("INVOKE"))
                private String injectHereForCustomScreen(String original, net.minecraft.server.WorldStem stem) { return original; }
            }"#,
        ),
        (
            "net/fabricmc/fabric/mixin/resource/MultiPackResourceManagerMixin.java",
            r#"package net.fabricmc.fabric.mixin.resource;
            import org.spongepowered.asm.mixin.*;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.*;
            @Mixin(targets="net.minecraft.server.packs.resources.MultiPackResourceManager")
            public class MultiPackResourceManagerMixin implements net.fabricmc.fabric.impl.resource.FabricMultiPackResourceManager {
                private Object packType;
                @Inject(method="<init>", at=@At("TAIL")) private void init(CallbackInfo ci) { packType = null; }
            }"#,
        ),
        (
            "demo/Others.java",
            r#"package demo;
            import org.spongepowered.asm.mixin.*;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.*;
            @Mixin(targets="net.minecraft.server.MinecraftServer") class Any {
                @ModifyArg(method="*", at=@At("INVOKE")) private String any(String s) { return s; }
            }
            @Mixin(targets="net.minecraft.server.WorldLoader") class Local {
                @Inject(method="load", at=@At("HEAD"))
                private static void local(CallbackInfo ci, com.llamalad7.mixinextras.sugar.ref.LocalRef<Object> r) {}
            }
            @Mixin(targets="net.minecraft.client.gui.screens.worldselection.WorldOpenFlows") class Stem {
                @com.llamalad7.mixinextras.injector.ModifyExpressionValue(method="openWorldCheckWorldStemCompatibility", at=@At("INVOKE"))
                private String stem(String s, net.minecraft.server.WorldStem stem) { return s; }
            }
            @Mixin(targets="net.minecraft.server.packs.resources.MultiPackResourceManager")
            abstract class Same implements net.fabricmc.fabric.impl.resource.FabricMultiPackResourceManager {}
            @Mixin(targets="org.embeddedt.modernfix.ModernFix") class InHelper {}"#,
        ),
    ];

    type Files = BTreeMap<String, Vec<u8>>;
    type Edit = (&'static str, &'static str);

    fn read_fixtures(name: &str, extra: &str) -> Option<Files> {
        let bodies: Vec<_> = READ
            .iter()
            .map(|(path, body)| (*path, body.replace("{EXTRA}", extra)))
            .collect();
        let mut sources = STUBS.to_vec();
        sources.extend(bodies.iter().map(|(path, body)| (*path, body.as_str())));
        javac(name, &sources)
    }

    fn read_edits() -> Vec<Edit> {
        PINS.iter().map(|pin| (pin.mixin, pin.target)).collect()
    }

    fn config(mixin: &str, refmap: Option<&str>) -> Option<MixinConfig> {
        let (package, _) = mixin.rsplit_once('/').unwrap();
        Some(MixinConfig {
            path: format!("{package}.json"),
            package: Some(package.replace('/', ".")),
            mixins: vec![],
            client: vec![],
            server: vec![],
            required: true,
            priority: None,
            mixin_priority: None,
            plugin: None,
            refmap: refmap.map(str::to_owned),
            parent: None,
        })
    }

    /// The pinned launch with `selected` from `files`, after `edit`, read back from its cache form.
    fn launched(files: &Files, selected: &[Edit], edit: impl FnOnce(&mut Selection)) -> StdHost {
        let rows: Vec<_> = selected.iter().map(|&edit| row("0", edit)).collect();
        let mut host = launch_with(files, selected, &rows, |selection| {
            selection.graph.configs = selected.iter().map(|(m, _)| config(m, None)).collect();
            edit(selection);
            *selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
        });
        host.set_exact_fabric_mods(module(MODULE_VERSION));
        host.set_exact_fabric_builtins(game(GAME_VERSION));
        host.start_server_views();
        host
    }

    /// As if the bytes of every Mixin were those of a pin.
    fn admit(selection: &mut Selection) {
        selection.replace_mixins(|_, m| {
            let mut copy = (**m).clone();
            copy.first_manager = true;
            Some(Arc::new(copy))
        });
    }

    fn on_side(mut host: StdHost, dedicated: bool) -> bool {
        let event = firing(GameEvent::ServerStarting, Some(2), dedicated);
        answers(&mut host, event)
    }

    #[test]
    fn the_four_mixins_that_were_read_leave_the_manager() {
        let Some(files) = read_fixtures("first-manager-read", "") else {
            return;
        };
        let all = read_edits();
        for &edit in &all {
            let bare = launched(&files, &[edit], |selection| {
                assert!(selection.on(edit.1).iter().all(|m| !m.first_manager));
            });
            assert!(!on_side(bare, false), "a name alone pins nothing: {edit:?}");
            for dedicated in [true, false] {
                assert!(
                    on_side(launched(&files, &[edit], admit), dedicated),
                    "{edit:?}"
                );
            }
        }
        for dedicated in [true, false] {
            assert!(on_side(launched(&files, &all, admit), dedicated));
        }
    }

    #[test]
    fn a_read_mixin_the_launch_may_change_refuses() {
        let Some(files) = read_fixtures("first-manager-refusals", "") else {
            return;
        };
        let all = read_edits();
        let refuses = |what: &str, edit: &dyn Fn(&mut Selection)| {
            let host = launched(&files, &all, |selection| {
                admit(selection);
                edit(selection);
            });
            assert!(!on_side(host, false), "{what}");
        };
        for (at, &(mixin, target)) in all.iter().enumerate() {
            refuses(mixin, &|selection| {
                selection.replace_mixins(|_, m| {
                    (m.summary.mixin == mixin)
                        .then(|| Arc::new(m.opaque("its plugin may edit it".into())))
                });
            });
            refuses(target, &|selection| {
                selection.mark_incomplete(&[target.to_owned()].into());
            });
            refuses("a refmap", &|selection| {
                selection.graph.configs[at] = config(mixin, Some("demo.refmap.json"));
            });
            refuses("an unowned Mixin", &|selection| {
                selection.graph.configs.remove(at);
            });
        }
        refuses("an unknown config", &|selection| {
            selection.graph.configs.push(None)
        });

        // The same shapes under other names, though marked too, and a Mixin on what a handler runs.
        for beside in [
            ("demo/Any", SERVER),
            ("demo/Local", LOADER),
            ("demo/Stem", OPEN_FLOWS),
            ("demo/Same", MANAGER),
            ("demo/InHelper", "org/embeddedt/modernfix/ModernFix"),
            ("demo/InHelper", PINS[2].used[0].0),
            ("demo/InHelper", FABRIC_MANAGER),
        ] {
            let mut selected = all.clone();
            selected.push(beside);
            assert!(
                !on_side(launched(&files, &selected, admit), false),
                "{beside:?}"
            );
        }

        // A pin answers one question. The other rules still read the summary.
        let stores = read_fixtures("first-manager-store", "resources = null;").unwrap();
        assert!(!on_side(launched(&stores, &all[..1], admit), true));
    }

    #[test]
    fn a_pin_needs_every_file_and_its_one_target() {
        let Some(files) = read_fixtures("first-manager-files", "") else {
            return;
        };
        const HELPER: &str = "org/embeddedt/modernfix/ModernFix";
        let mixin = PINS[0].mixin;
        let hash = |name: &str| -> &'static str { hex(&files[name]).leak() };
        let pins = [Pin {
            target: SERVER,
            mixin,
            sha256: hash(mixin),
            declared: &[],
            used: vec![(HELPER, hash(HELPER))].leak(),
            refmap: None,
            opened: None,
        }];
        let holds = |files: &Files, targets: &[&str], own: &[&str]| {
            let classes: BTreeMap<_, _> = files
                .iter()
                .map(|(name, bytes)| (name.as_str(), ClassFile::parse(bytes).unwrap()))
                .collect();
            let lookup = |name: &str| classes.get(name);
            let mut summary = (*crate::runtime::mixin_handlers::summarize(mixin, &lookup)).clone();
            if !own.is_empty() {
                summary.targets = own.iter().map(ToString::to_string).collect();
            }
            pinned_in(&pins, &summary, &targets.iter().copied().collect(), &lookup)
        };
        assert!(holds(&files, &[SERVER], &[]));
        assert!(!holds(&files, &[LOADER], &[]));
        assert!(!holds(&files, &[SERVER, LOADER], &[]));
        assert!(!holds(&files, &[SERVER], &[SERVER, LOADER]));
        for name in [mixin, HELPER] {
            let mut changed = files.clone();
            alter(changed.get_mut(name).unwrap());
            assert!(!holds(&changed, &[SERVER], &[]), "{name} changed");
            // Another class's file under the name.
            let mut other = files.clone();
            other.insert(name.to_owned(), files["demo/Any"].clone());
            assert!(!holds(&other, &[SERVER], &[SERVER]), "{name} is another");
        }
        let mut lost = files.clone();
        lost.remove(HELPER);
        assert!(!holds(&lost, &[SERVER], &[]));

        for pin in PINS {
            assert_eq!(PINS.iter().filter(|p| p.mixin == pin.mixin).count(), 1);
            let mut hashes = pin.used.iter().map(|(_, hex)| *hex).chain([pin.sha256]);
            assert!(hashes.all(|hex| digest(hex).is_some()), "{}", pin.mixin);
        }
    }

    /// Change the text of the `SourceFile` attribute alone.
    fn alter(class: &mut [u8]) {
        let at = class.windows(5).position(|w| w == b".java").unwrap();
        class[at + 1] = b'J';
    }

    /// The pack's own files, read by the rules as a launch reads them.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_four_mixins_leave_the_manager_and_no_changed_file_does() {
        let files = pack_files(PINS);
        let all = read_edits();
        for dedicated in [true, false] {
            let host = launched(&files, &all, |selection| {
                for (_, target) in &all {
                    assert!(
                        selection.on(target).iter().all(|m| m.first_manager),
                        "{target}"
                    );
                }
            });
            assert!(on_side(host, dedicated));
        }
        for name in files.keys() {
            let mut changed = files.clone();
            alter(changed.get_mut(name).unwrap());
            assert!(!on_side(launched(&changed, &all, |_| {}), false), "{name}");
        }
    }
}

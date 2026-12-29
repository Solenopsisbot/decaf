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
//!   Fabric's own `MultiPackResourceManagerMixin` adds one interface of its implementation
//!   package, which is admitted by name.
//!
//! Every other case refuses (`UnknownHostCall`, counted), and so does every member of the manager.

use crate::runtime::events::{EventFiring, GameEvent};
use crate::runtime::game_mixin_gate::{SelectedMixin, may_run_in};
use crate::runtime::mixin_handlers::{MemberSummary, Role};
use crate::runtime::{GameMixins, HostKind, MethodRef, StdHost, Value};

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
            })
        };
        let passes = |owner: &str, method: (&str, &str)| {
            self.game_member_untouched(
                owner,
                &format!("manager in {}{}", method.0, method.1),
                &|m| changes_passage(m, owner, method),
            )
        };
        let lambdas = |owner: &str| {
            self.game_member_untouched(owner, "manager in any method", &swaps_anywhere)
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
    /// the interface Fabric's reviewed module adds.
    fn manager_class_kept(&self) -> bool {
        let soft = |mixin: &str| match self.game_mixins() {
            GameMixins::Selected(selection) => selection
                .launch_classes
                .as_ref()
                .and_then(|classes| classes.mixins.get(mixin))
                .is_some_and(|(_, edges)| !edges.soft.is_empty()),
            _ => false,
        };
        let types = |m: &SelectedMixin| {
            let s = &*m.summary;
            s.interfaces
                .iter()
                .find(|added| *added != FABRIC_MANAGER)
                .map(|added| format!("it adds {added}"))
                .or_else(|| soft(&s.mixin).then(|| "it adds an interface".to_owned()))
        };
        [MANAGER, CLOSEABLE, RESOURCE_MANAGER, PROVIDER]
            .into_iter()
            .all(|owner| self.game_member_untouched(owner, "<types>", &types))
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
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, FabricExactMod, Host, HostRef, NativeError, Selection};
    use std::collections::BTreeMap;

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
            Selection::build(&rows, vec![], &|_| None)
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
        // What leaves it alone, the shapes of Fabric API's own Mixins first.
        (
            "Fabric",
            MANAGER,
            "implements net.fabricmc.fabric.impl.resource.FabricMultiPackResourceManager",
            r#"private Object packType; @Inject(method="<init>",at=@At("TAIL")) private void init(CallbackInfo ci) { packType = null; }"#,
            true,
        ),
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
            Selection::build(&rows, vec![], &|key| classes.get(key))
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
}

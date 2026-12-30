//! Server mode and crouching pose of the player breaking a block while Fabric's
//! `PlayerBlockBreakEvents.BEFORE` listeners run.
//!
//! Snow Real Magic and FallingTree ask for creative mode. FallingTree also reads
//! `Entity.isCrouching()`, which compares the body's current pose with `Pose.CROUCHING`.
//! The game supplies this fact independently of the player's shift-key flag.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar): `Player` alone declares `isCreative()`,
//! as `gameMode() == GameType.CREATIVE`. `ServerPlayer.gameMode()` is
//! `this.gameMode.getGameModeForPlayer()`, and `ServerPlayerGameMode` returns its field
//! `gameModeForPlayer`, which only its constructor and `setGameModeForPlayer` store. It is not the
//! `instabuild` ability.
//!
//! **What the façade does:**
//!
//! - **The fact** is [`crate::runtime::events::EventContext::break_creative`], which the game reads for the
//!   breaking player as the firing starts (`mod/src/server_facts.rs`, from Sunrise's
//!   `player_is_creative`). It says nothing about the player's hands: a break carries no
//!   [`crate::runtime::events::HeldItems`], and those reads still refuse.
//! - **No default.** A mode the game did not give refuses (counted). So does another player, an
//!   old life, another login, a player who left, a stopped server, any other event and a call
//!   outside a firing.
//! - **A write the game never saw.** Once the running listener has made a call that may have
//!   changed a player and got no real answer, or anything of its own was refused, the mode refuses
//!   until the next listener ([`StdHost::note_unanswered_world_call`]).
//! - **Mixins.** Decaf weaves none into a game class, so every method the answer rests on is asked
//!   about ([`StdHost::game_method_untouched`]), with the two that change the stored mode, and
//!   both fields ([`StdHost::game_field_untouched`]).
//!
//! **The pose's handlers.** `Player.updatePlayerPose()` picks the pose each player tick and stores
//! it. Five known Mixins have a handler there ([`POSE_HANDLERS`], each file by SHA-256), and the
//! pose the live game gives is still the answer while none of them would have picked another:
//!
//! - Axiom's and Emotecraft's act on the client's own player, never on a `ServerPlayer`.
//! - Balm's stores a pose a mod forced, and Crawl's `CRAWLING` or `SWIMMING` while the player asked
//!   to crawl. Both inputs are set through an interface the Mixin adds, which no class has here, so
//!   the attempt is refused where the host hears of it ([`StdHost::note_unwoven_interface`]).
//!   From then on the answer refuses, for every player: the refusal does not say whose it was.
//!   Crawl never makes a pose `CROUCHING`, so a player who does not crouch still answers.
//! - Carpet's `creativeNoClip` lets a flying creative player keep the pose they want where they do
//!   not fit, and a flying player never wants `CROUCHING`. So it can only end a crouch the live
//!   game shows. The pose comes from the last player tick and the current mode may have
//!   changed since then. With this hook selected, decline a crouched pose in every mode.
//!
//! Crawl's plugin also adds a constant to `Pose`, which leaves `CROUCHING` alone
//! (`plugin_edits.rs`, "One edit that was read").

use crate::runtime::events::GameEvent;
use crate::runtime::game_object::handle_key;
use crate::runtime::plugin_edits::{CRAWL_POSE, POSE};
use crate::runtime::{GameMixins, MethodRef, StdHost, Value};

const SERVER_PLAYER: &str = "net/minecraft/server/level/ServerPlayer";
const PLAYER: &str = "net/minecraft/world/entity/player/Player";
const MODE: &str = "net/minecraft/server/level/ServerPlayerGameMode";

const READ: (&str, &str) = ("isCreative", "()Z");
const GAME_MODE: (&str, &str) = ("gameMode", "()Lnet/minecraft/world/level/GameType;");

/// The methods the stored mode is read through, and those that change it.
const STORED_MODE: [(&str, (&str, &str)); 5] = [
    (SERVER_PLAYER, GAME_MODE),
    (PLAYER, GAME_MODE),
    (
        MODE,
        (
            "getGameModeForPlayer",
            "()Lnet/minecraft/world/level/GameType;",
        ),
    ),
    (
        MODE,
        (
            "changeGameModeForPlayer",
            "(Lnet/minecraft/world/level/GameType;)Z",
        ),
    ),
    (
        MODE,
        (
            "setGameModeForPlayer",
            "(Lnet/minecraft/world/level/GameType;Lnet/minecraft/world/level/GameType;)V",
        ),
    ),
];

/// The fields the mode is read through.
const FIELDS: [(&str, &str, &str); 2] = [
    (
        SERVER_PLAYER,
        "gameMode",
        "Lnet/minecraft/server/level/ServerPlayerGameMode;",
    ),
    (
        MODE,
        "gameModeForPlayer",
        "Lnet/minecraft/world/level/GameType;",
    ),
];

const CROUCH: (&str, &str) = ("isCrouching", "()Z");
const ENTITY: &str = "net/minecraft/world/entity/Entity";
const SYNC: &str = "net/minecraft/network/syncher/SynchedEntityData";

/// Match the exact call through the classes of a server player that declare or inherit it.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    match (r.name.as_str(), r.descriptor.as_str()) {
        READ => [SERVER_PLAYER, PLAYER].contains(&r.owner.as_str()),
        CROUCH => crate::runtime::facade_stance::RECEIVERS.contains(&r.owner.as_str()),
        _ => false,
    }
}

/// What a reviewed handler on `Player.updatePlayerPose()` does to a server player's pose.
#[derive(Clone, Copy)]
enum PoseHandler {
    /// Nothing: it acts on the client's own player only.
    LocalPlayer,
    /// Any pose at all, once a mod forced one through [`POSE_INPUTS`].
    ForcedPose,
    /// Never `CROUCHING`, and another pose instead of it only once a mod asked through
    /// [`POSE_INPUTS`].
    CrawlRequest,
    /// Never `CROUCHING`, and another pose instead of it only for a flying creative player.
    CreativeNoClip,
}

/// The Mixins of Axiom 6.2.0, Balm 26.3.0.4, Carpet 26.3+v260915, Crawl 0.15.0 and Emotecraft
/// 3.5.0 with a handler on `Player.updatePlayerPose()`, each read whole (javap), by SHA-256.
const POSE_HANDLERS: [(&str, PoseHandler, [u8; 32]); 5] = [
    (
        "com/moulberry/axiom/mixin/MixinPlayerEntity",
        PoseHandler::LocalPlayer,
        [
            0xd6, 0x27, 0x24, 0xe6, 0x85, 0xad, 0xb0, 0x4d, 0x63, 0xcc, 0x54, 0x42, 0x17, 0x60,
            0x05, 0xa4, 0x68, 0xec, 0x48, 0xd9, 0x1c, 0x84, 0x33, 0x60, 0x13, 0x3c, 0xe6, 0x49,
            0xb5, 0x5d, 0x8b, 0x27,
        ],
    ),
    (
        "net/blay09/mods/balm/fabric/internal/mixin/PlayerMixin",
        PoseHandler::ForcedPose,
        [
            0x99, 0x01, 0xdc, 0x35, 0xeb, 0x9c, 0x0a, 0xeb, 0xda, 0xcf, 0xc7, 0xd4, 0xd9, 0x3e,
            0x9f, 0x18, 0xab, 0x43, 0x15, 0xd4, 0xe2, 0x80, 0x67, 0x16, 0x6d, 0x92, 0x2e, 0xf8,
            0x67, 0xd2, 0x4d, 0xc2,
        ],
    ),
    (
        "carpet/mixins/Player_creativeNoClipMixin",
        PoseHandler::CreativeNoClip,
        [
            0x72, 0x5b, 0x61, 0xb8, 0xda, 0x3c, 0x8b, 0xe3, 0xf1, 0xfa, 0x44, 0xee, 0x65, 0xbc,
            0xb5, 0x84, 0xd2, 0xa9, 0x6d, 0x98, 0x89, 0x90, 0xbe, 0x49, 0xc5, 0x3e, 0x95, 0x4c,
            0x7e, 0x98, 0xed, 0x8b,
        ],
    ),
    (
        "ru/fewizz/crawl/mixin/PlayerMixin",
        PoseHandler::CrawlRequest,
        [
            0x6a, 0x9d, 0x37, 0x4c, 0x3c, 0xd2, 0x44, 0xd9, 0x19, 0xe6, 0x9d, 0xc6, 0x6a, 0x7c,
            0xb4, 0x65, 0x84, 0x02, 0x54, 0x4f, 0xc6, 0x2c, 0x58, 0x48, 0xbd, 0x39, 0x87, 0xd0,
            0xdd, 0x70, 0x10, 0xfd,
        ],
    ),
    (
        "io/github/kosmx/emotes/arch/mixin/PlayerMixin",
        PoseHandler::LocalPlayer,
        [
            0x7b, 0xeb, 0x9f, 0x43, 0xe0, 0x94, 0xf5, 0xbf, 0x46, 0x77, 0x20, 0x42, 0xfd, 0xab,
            0x91, 0x2a, 0xaa, 0x87, 0x18, 0x02, 0xb9, 0x77, 0x16, 0x81, 0xbd, 0x1f, 0x73, 0xa1,
            0x60, 0xe4, 0x5c, 0xdd,
        ],
    ),
];

/// The interfaces Balm's and Crawl's Mixins add to `Player`, the only way in to the field their
/// handler reads.
const POSE_INPUTS: [&str; 2] = [
    "net/blay09/mods/balm/world/entity/BalmForcedPoseHolder",
    "ru/fewizz/crawl/PlayerExtended",
];

/// `PoseMixin` of Crawl 0.15.0: an empty class its plugin edits `Pose` under.
const CRAWL_POSE_MIXIN: [u8; 32] = [
    0x4f, 0x91, 0xca, 0x91, 0x0a, 0x1c, 0x35, 0xde, 0x6f, 0x30, 0x16, 0xf8, 0xed, 0x20, 0x85, 0xcf,
    0xb7, 0xf0, 0x7e, 0x8c, 0x53, 0xaf, 0xf8, 0x4f, 0x36, 0x92, 0x5c, 0xaf, 0xa8, 0xdd, 0xaa, 0xcc,
];

impl StdHost {
    /// A mod was refused with `refusal`. When it reached for one of [`POSE_INPUTS`], which no
    /// class has here, the real player may have a pose from then on that the live one has not.
    /// HotSpot's `GameMixins` words the refusal and names the interface in it.
    pub fn note_unwoven_interface(&mut self, refusal: &str) {
        self.pose_input_asked |= refusal.starts_with("unwoven game interface: ")
            && POSE_INPUTS.iter().any(|input| refusal.contains(input));
    }

    /// Whether a mod reached for one of [`POSE_INPUTS`] on this host.
    pub fn pose_input_asked(&self) -> bool {
        self.pose_input_asked
    }

    /// Whether the handler of `mixin` on `updatePlayerPose` leaves the answer `crouching` true
    /// (module docs, "The pose's handlers").
    fn pose_handler_inert(&self, mixin: &str, crouching: bool) -> bool {
        POSE_HANDLERS.iter().any(|(name, handler, digest)| {
            *name == mixin
                && self.launch_mixin_is(name, digest)
                && match handler {
                    PoseHandler::LocalPlayer => true,
                    PoseHandler::ForcedPose => !self.pose_input_asked,
                    PoseHandler::CrawlRequest => !crouching || !self.pose_input_asked,
                    PoseHandler::CreativeNoClip => !crouching,
                }
        })
    }

    /// Whether `Pose.CROUCHING` is the constant 26.3 makes: no Mixin on the enum may change it,
    /// or the only one is Crawl's, whose plugin adds a constant beside it.
    fn crouching_constant_kept(&self) -> bool {
        if let GameMixins::Selected(selection) = self.game_mixins()
            && let [only] = selection.on(POSE)
            && only.appends_pose
        {
            return selection.complete(POSE) && self.launch_mixin_is(CRAWL_POSE, &CRAWL_POSE_MIXIN);
        }
        self.game_field_untouched(POSE, "CROUCHING", "Lnet/minecraft/world/entity/Pose;")
            && self.game_method_untouched(POSE, "<clinit>", "()V", &|_| false)
    }

    /// In 26.3 isCrouching calls hasPose and getPose, which reads DATA_POSE.
    fn break_pose_kept(&self, crouching: bool) -> bool {
        let kept = |owner: &str, name: &str, desc: &str| {
            self.game_method_untouched(owner, name, desc, &|_| false)
        };
        crate::runtime::facade_stance::RECEIVERS.iter().all(|owner| {
            [
                CROUCH,
                ("hasPose", "(Lnet/minecraft/world/entity/Pose;)Z"),
                ("getPose", "()Lnet/minecraft/world/entity/Pose;"),
                ("setPose", "(Lnet/minecraft/world/entity/Pose;)V"),
            ]
            .iter()
            .all(|(name, desc)| kept(owner, name, desc))
        }) && [PLAYER, SERVER_PLAYER].iter().all(|owner| {
            self.game_method_untouched(owner, "updatePlayerPose", "()V", &|mixin| {
                self.pose_handler_inert(mixin, crouching)
            }) && [
                ("getDesiredPose", "()Lnet/minecraft/world/entity/Pose;"),
                (
                    "canPlayerFitWithinBlocksAndEntitiesWhen",
                    "(Lnet/minecraft/world/entity/Pose;)Z",
                ),
                // Emotecraft's handler asks it.
                ("isLocalPlayer", "()Z"),
            ]
            .iter()
            .all(|(name, desc)| kept(owner, name, desc))
        }) && self.game_field_untouched(
            ENTITY,
            "DATA_POSE",
            "Lnet/minecraft/network/syncher/EntityDataAccessor;",
        ) && self.game_field_untouched(
            ENTITY,
            "entityData",
            "Lnet/minecraft/network/syncher/SynchedEntityData;",
        ) && self.crouching_constant_kept()
            && kept(
                SYNC,
                "get",
                "(Lnet/minecraft/network/syncher/EntityDataAccessor;)Ljava/lang/Object;",
            )
            && kept(
                SYNC,
                "set",
                "(Lnet/minecraft/network/syncher/EntityDataAccessor;Ljava/lang/Object;)V",
            )
            && kept(
                SYNC,
                "set",
                "(Lnet/minecraft/network/syncher/EntityDataAccessor;Ljava/lang/Object;Z)V",
            )
    }

    /// Whether no Mixin of the launch may change what `isCreative()` answers.
    fn break_mode_kept(&self) -> bool {
        let (name, descriptor) = READ;
        [SERVER_PLAYER, PLAYER]
            .iter()
            .all(|owner| self.game_method_untouched(owner, name, descriptor, &|_| false))
            && self.stored_mode_kept()
    }

    /// Whether no Mixin of the launch may change the game mode a server player stores, or what
    /// `ServerPlayer.gameMode()` reads of it.
    pub(crate) fn stored_mode_kept(&self) -> bool {
        STORED_MODE.iter().all(|(owner, (name, descriptor))| {
            self.game_method_untouched(owner, name, descriptor, &|_| false)
        }) && FIELDS
            .iter()
            .all(|(owner, name, descriptor)| self.game_field_untouched(owner, name, descriptor))
    }

    /// The answer to a call [`is_read`] accepts on the player object `receiver`, or `None` when
    /// it must refuse (module docs).
    pub(crate) fn breaking_player_fact(
        &self,
        receiver: &Value,
        uuid: u128,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        if !is_read(r)
            || !args.is_empty()
            || self.unavailable_server_read(receiver, r)
            || !self.players_settled()
        {
            return None;
        }
        let firing = self.game_event.as_deref()?;
        if firing.event != GameEvent::BlockBreakBefore || firing.context.player != Some(uuid) {
            return None;
        }
        let player = firing.facade.players.iter().find(|p| p.uuid == uuid)?;
        let current = crate::runtime::game_object::listed_player(player);
        if player.session == 0 || handle_key(&current) != Some(handle_key(receiver)?) {
            return None;
        }
        if r.name == CROUCH.0 {
            let crouching = firing.context.break_crouching?;
            return self
                .break_pose_kept(crouching)
                .then(|| Value::Int(i32::from(crouching)));
        }
        let creative = firing.context.break_creative?;
        self.break_mode_kept()
            .then(|| Value::Int(i32::from(creative)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, EventFiring, FacadePlayer, GameListener};
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, Host, HostKind, HostRef, NativeError, Selection};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const SAM: u128 = 42;

    fn method(owner: &str, (name, descriptor): (&str, &str)) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn player(uuid: u128, life: &str) -> Value {
        Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/player/{uuid:032x}/{life}/7"),
        ))
    }

    fn listed(uuid: u128, session: u32, life: u32) -> FacadePlayer {
        FacadePlayer {
            uuid,
            name: "Player".into(),
            level: Some("minecraft:overworld".into()),
            entity_id: Some(7),
            session,
            life,
        }
    }

    /// `event` about Alex (session 2, life 1), with Sam (session 1, life 0) online too.
    fn firing(event: GameEvent, creative: Option<bool>) -> EventFiring {
        let facade = EventFacade {
            players: vec![listed(ALEX, 2, 1), listed(SAM, 1, 0)],
            ..EventFacade::default()
        };
        let context = EventContext {
            level: Some("minecraft:overworld".into()),
            player: Some(ALEX),
            pos: Some([1, 64, -3]),
            block: Some("minecraft:stone".into()),
            break_creative: creative,
            ..EventContext::default()
        };
        EventFiring::new(event, facade.into(), context)
    }

    fn breaking(creative: Option<bool>) -> EventFiring {
        firing(GameEvent::BlockBreakBefore, creative)
    }

    fn host_with(firing: EventFiring) -> StdHost {
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(firing));
        host
    }

    /// `receiver.isCreative()` as a mod calls it through `owner`, `None` when refused.
    fn ask(host: &mut StdHost, owner: &str, receiver: &Value) -> Option<bool> {
        let r = method(owner, READ);
        match host.invoke_instance(&r, receiver, &[]) {
            Ok(Value::Int(answer @ (0 | 1))) => Some(answer == 1),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn creative(host: &mut StdHost, uuid: u128, life: &str) -> Option<bool> {
        ask(host, PLAYER, &player(uuid, life))
    }

    #[test]
    fn the_breaking_player_answers_the_mode_the_game_gave() {
        for mode in [true, false] {
            for owner in [SERVER_PLAYER, PLAYER] {
                let mut host = host_with(breaking(Some(mode)));
                assert_eq!(ask(&mut host, owner, &player(ALEX, "2.1")), Some(mode));
                assert_eq!(host.unknown_host_call_count(), 0);
            }
        }
        for (name, descriptor) in [
            ("isSpectator", "()Z"),
            ("hasInfiniteMaterials", "()Z"),
            ("isCreative", "(I)Z"),
        ] {
            assert!(!is_read(&method(PLAYER, (name, descriptor))), "{name}");
        }
        assert!(!is_read(&method("demo/Player", READ)));
    }

    #[test]
    fn a_mode_the_game_did_not_give_is_never_survival() {
        assert_eq!(creative(&mut host_with(breaking(None)), ALEX, "2.1"), None);
        // The other player, who breaks nothing.
        let mut host = host_with(breaking(Some(true)));
        assert_eq!(creative(&mut host, SAM, "1.0"), None);
        // The object from before a respawn, another login's, a life not lived yet and no login.
        for life in ["2.0", "1.1", "2.2", "0.0"] {
            let mut host = host_with(breaking(Some(true)));
            assert_eq!(creative(&mut host, ALEX, life), None, "{life}");
        }
        // A player who is not listed, or whose login is not known.
        for players in [vec![listed(SAM, 1, 0)], vec![listed(ALEX, 0, 0)]] {
            let mut unlisted = breaking(Some(true));
            unlisted.facade = EventFacade {
                players,
                ..EventFacade::default()
            }
            .into();
            let mut host = host_with(unlisted);
            assert_eq!(creative(&mut host, ALEX, "2.1"), None);
            assert_eq!(creative(&mut host, ALEX, "0.0"), None);
        }
        // Outside a firing, and for a server that failed to start.
        assert_eq!(creative(&mut StdHost::new(), ALEX, "2.1"), None);
        let mut host = StdHost::new();
        host.begin_failed_server_stopped();
        host.set_game_event_firing(Some(breaking(Some(true))));
        let r = method(PLAYER, READ);
        assert_eq!(
            host.breaking_player_fact(&player(ALEX, "2.1"), ALEX, &r, &[]),
            None
        );
    }

    #[test]
    fn no_other_event_answers_from_a_breaks_mode() {
        for event in [
            GameEvent::BlockBreakAfter,
            GameEvent::BlockBreakCanceled,
            GameEvent::AttackBlock,
        ] {
            let mut host = host_with(firing(event, Some(true)));
            assert_eq!(creative(&mut host, ALEX, "2.1"), None, "{event:?}");
        }
    }

    /// The mode comes without the hands, which stay unknown rather than empty.
    #[test]
    fn a_breaks_mode_says_nothing_about_the_hands() {
        for name in ["getMainHandItem", "getOffhandItem"] {
            let mut host = host_with(breaking(Some(false)));
            let r = method(PLAYER, (name, "()Lnet/minecraft/world/item/ItemStack;"));
            let answer = host.invoke_instance(&r, &player(ALEX, "2.1"), &[]);
            assert!(
                matches!(answer, Err(NativeError::UnknownHostCall(_))),
                "{name}: {answer:?}"
            );
        }
    }

    /// The live player never got the write, so the listener that made it reads no mode after it.
    /// The next listener of the same break does, and the next break reads the game again.
    #[test]
    fn an_unanswered_write_ends_that_listeners_reads() {
        let handler = crate::runtime::game_object::server_value("game/server".into());
        let listener = GameListener::fabric_in_jvm(GameEvent::BlockBreakBefore, handler).unwrap();
        let mut host = StdHost::with_counted_history();
        let alex = player(ALEX, "2.1");
        let mut firing = breaking(Some(false));
        let set = "(Lnet/minecraft/world/level/GameType;)Z";
        for (owner, name) in [
            (SERVER_PLAYER, "setGameMode"),
            (MODE, "changeGameModeForPlayer"),
        ] {
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            assert_eq!(creative(&mut host, ALEX, "2.1"), Some(false));
            // Another read without an answer changes nobody.
            let health = method(PLAYER, ("getHealth", "()F"));
            host.note_unanswered_world_call(&health, Some(&alex), &[]);
            assert_eq!(creative(&mut host, ALEX, "2.1"), Some(false));
            host.note_unanswered_world_call(&method(owner, (name, set)), None, &[]);
            assert_eq!(creative(&mut host, ALEX, "2.1"), None, "{name}");
            listener.leave(call, &mut firing, &mut host);
            // The firing is over for this listener: a kept player answers nothing.
            assert_eq!(creative(&mut host, ALEX, "2.1"), None);
        }
        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        assert_eq!(creative(&mut host, ALEX, "2.1"), Some(false));
        host.note_refused_call();
        assert_eq!(creative(&mut host, ALEX, "2.1"), None);
        listener.leave(call, &mut firing, &mut host);

        let mut next = breaking(Some(true));
        let call = listener.enter(&mut next, &mut host).unwrap().unwrap();
        assert_eq!(creative(&mut host, ALEX, "2.1"), Some(true));
        listener.leave(call, &mut next, &mut host);
    }

    fn pose(host: &mut StdHost, target: Value) -> Option<bool> {
        match host.invoke_instance(&method(PLAYER, CROUCH), &target, &[]) {
            Ok(Value::Int(v @ (0 | 1))) => Some(v != 0),
            Err(NativeError::UnknownHostCall(_)) => None,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_pose_is_independent_of_shift_and_creative_mode() {
        for answer in [Some(true), Some(false), None] {
            let mut event = breaking(None);
            event.context.break_crouching = answer;
            std::sync::Arc::make_mut(&mut event.facade)
                .player_shift_keys
                .insert(ALEX, answer != Some(true));
            let mut host = host_with(event);
            assert_eq!(pose(&mut host, player(ALEX, "2.1")), answer);
            assert_eq!(pose(&mut host, player(ALEX, "2.0")), None);
            assert_eq!(pose(&mut host, player(SAM, "1.0")), None);
        }
    }

    #[test]
    fn a_break_pose_stops_at_an_unanswered_write() {
        for owner in [SYNC, ENTITY] {
            let mut event = breaking(None);
            event.context.break_crouching = Some(true);
            let mut host = host_with(event);
            assert_eq!(pose(&mut host, player(ALEX, "2.1")), Some(true));
            let set = if owner == SYNC {
                (
                    "set",
                    "(Lnet/minecraft/network/syncher/EntityDataAccessor;Ljava/lang/Object;)V",
                )
            } else {
                ("setPose", "(Lnet/minecraft/world/entity/Pose;)V")
            };
            host.note_unanswered_world_call(&method(owner, set), None, &[]);
            assert_eq!(pose(&mut host, player(ALEX, "2.1")), None);
        }
    }

    #[test]
    fn a_mixin_on_the_pose_path_refuses_the_read() {
        for target in crate::runtime::facade_stance::RECEIVERS
            .into_iter()
            .chain([SYNC, POSE])
        {
            let mut event = breaking(Some(false));
            event.context.break_crouching = Some(true);
            let mut host = host_with(event);
            let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
            host.install_game_mixins(GameMixins::Selected(
                Selection::build(&rows, vec![], &|_| None)
                    .with_empty_field_stores()
                    .into(),
            ));
            assert_eq!(pose(&mut host, player(ALEX, "2.1")), None, "{target}");
        }
    }

    /// A Mixin on `Player` under `mixin`'s name with a handler on `method`, and Crawl's empty one.
    fn pose_mixins(mixins: &[(&str, &str)]) -> Option<BTreeMap<String, ClassFile>> {
        let sources: Vec<(String, String)> = mixins
            .iter()
            .map(|(name, method)| {
                let (package, simple) = name.rsplit_once('/').unwrap();
                let body = if *name == CRAWL_POSE {
                    String::new()
                } else {
                    format!(
                        "@Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true)\n\
                         private void hook(CallbackInfo ci) {{}}"
                    )
                };
                let target = if *name == CRAWL_POSE { POSE } else { PLAYER };
                (
                    format!("{name}.java"),
                    format!(
                        "package {}; import org.spongepowered.asm.mixin.*;\n\
                         import org.spongepowered.asm.mixin.injection.*;\n\
                         import org.spongepowered.asm.mixin.injection.callback.*;\n\
                         @Mixin(targets = \"{}\") public abstract class {simple} {{ {body} }}",
                        package.replace('/', "."),
                        target.replace('/', ".")
                    ),
                )
            })
            .collect();
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let compiled = javac("break-pose", &sources)?;
        Some(
            compiled
                .into_iter()
                .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
                .collect(),
        )
    }

    /// The launch's selection of `mixins`, with the file digest it gives real Mixin for each.
    fn selected(classes: &BTreeMap<String, ClassFile>, mixins: &[(&str, [u8; 32])]) -> Selection {
        let rows = mixins
            .iter()
            .map(|(name, _)| {
                let target = if *name == CRAWL_POSE { POSE } else { PLAYER };
                ((*name).to_owned(), [target.to_owned()].into())
            })
            .collect();
        let mut selection =
            Selection::build(&rows, vec![], &|name| classes.get(name)).with_empty_field_stores();
        let mut launch = LaunchClasses::default();
        for (name, digest) in mixins {
            let edges = MixinInterfaces {
                is_interface: false,
                accessor: false,
                declared: vec![],
                soft: vec![],
            };
            launch.mixins.insert((*name).to_owned(), (*digest, edges));
        }
        selection.launch_classes = Some(launch);
        selection
    }

    /// Alex's `isCrouching()` when the live pose is `crouching` and their mode `creative`, after
    /// a mod was refused with each of `refusals`.
    fn posed(
        selection: Selection,
        crouching: bool,
        creative: Option<bool>,
        refusals: &[&str],
    ) -> Option<bool> {
        let mut event = breaking(creative);
        event.context.break_crouching = Some(crouching);
        let mut host = host_with(event);
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        for refusal in refusals {
            host.note_unwoven_interface(refusal);
        }
        pose(&mut host, player(ALEX, "2.1"))
    }

    const FORCED: &str = "unwoven game interface: mod=balm mixin=m target=t \
        observation=net/blay09/mods/balm/world/entity/BalmForcedPoseHolder";
    const CRAWLED: &str = "unwoven game interface: mod=crawl mixin=m target=t \
        observation=ru/fewizz/crawl/PlayerExtended";
    const UNRELATED: &str = "unwoven game interface: mod=balm \
        mixin=net.blay09.mods.balm.fabric.internal.mixin.EntityMixin target=t \
        observation=net/blay09/mods/balm/nbt/BalmDataHolder";

    #[test]
    fn a_reviewed_pose_handler_refuses_only_where_it_may_act() {
        let names = POSE_HANDLERS.map(|(name, _, _)| (name, "updatePlayerPose"));
        let Some(classes) = pose_mixins(&names) else {
            return;
        };
        for (name, handler, digest) in POSE_HANDLERS {
            let ask = |crouching, creative, refusals: &[&str]| {
                posed(
                    selected(&classes, &[(name, digest)]),
                    crouching,
                    creative,
                    refusals,
                )
            };
            // A survival player, and one whose mode the game did not give.
            assert_eq!(ask(false, Some(false), &[UNRELATED]), Some(false), "{name}");
            assert_eq!(
                ask(true, Some(false), &[UNRELATED]),
                (!matches!(handler, PoseHandler::CreativeNoClip)).then_some(true),
                "{name}"
            );
            assert_eq!(ask(false, None, &[]), Some(false), "{name}");
            let no_clip = matches!(handler, PoseHandler::CreativeNoClip);
            for creative in [None, Some(true)] {
                let expected = (!no_clip).then_some(true);
                assert_eq!(ask(true, creative, &[]), expected, "{name} {creative:?}");
                assert_eq!(ask(false, creative, &[]), Some(false), "{name}");
            }
            // A mod asked for a pose, so the live one may not be the real one.
            for refusal in [FORCED, CRAWLED] {
                let (up, down) = match handler {
                    PoseHandler::ForcedPose => (None, None),
                    PoseHandler::CrawlRequest | PoseHandler::CreativeNoClip => (Some(false), None),
                    _ => (Some(false), Some(true)),
                };
                assert_eq!(ask(false, Some(false), &[refusal]), up, "{name}");
                assert_eq!(ask(true, Some(false), &[refusal]), down, "{name}");
            }
            // Another file under the name.
            for crouching in [true, false] {
                let other = selected(&classes, &[(name, [0; 32])]);
                assert_eq!(posed(other, crouching, Some(false), &[]), None, "{name}");
            }
        }
        // All five together, and beside one nobody read.
        let all = POSE_HANDLERS.map(|(name, _, digest)| (name, digest));
        let ask = |crouching| posed(selected(&classes, &all), crouching, Some(false), &[]);
        assert_eq!((ask(false), ask(true)), (Some(false), None));
        let mut more = all.to_vec();
        more.push(("demo/Unread", [1; 32]));
        assert_eq!(
            posed(selected(&classes, &more), false, Some(false), &[]),
            None
        );
    }

    /// The review covers the handler on `updatePlayerPose`, not one on another method of the path.
    #[test]
    fn a_reviewed_name_excuses_no_other_method() {
        let (name, _, digest) = POSE_HANDLERS[0];
        for method in [
            "getDesiredPose",
            "canPlayerFitWithinBlocksAndEntitiesWhen",
            "isLocalPlayer",
            "isCrouching",
            "setPose",
        ] {
            let Some(classes) = pose_mixins(&[(name, method)]) else {
                return;
            };
            let selection = selected(&classes, &[(name, digest)]);
            assert_eq!(posed(selection, false, Some(false), &[]), None, "{method}");
        }
    }

    #[test]
    fn a_constant_added_to_the_enum_keeps_crouching() {
        let Some(classes) = pose_mixins(&[(CRAWL_POSE, "")]) else {
            return;
        };
        let ask = |digest, appends_pose| {
            let mut selection = selected(&classes, &[(CRAWL_POSE, digest)]);
            selection.replace_mixins(|_, m| {
                let mut edited = m.opaque("a plugin edit".into());
                edited.appends_pose = appends_pose;
                Some(Arc::new(edited))
            });
            posed(selection, true, Some(false), &[])
        };
        assert_eq!(ask(CRAWL_POSE_MIXIN, true), Some(true));
        assert_eq!(ask(CRAWL_POSE_MIXIN, false), None);
        assert_eq!(ask([0; 32], true), None);
    }

    #[test]
    fn only_a_refused_pose_interface_is_kept_in_mind() {
        let mut host = StdHost::new();
        for text in [UNRELATED, "ru/fewizz/crawl/PlayerExtended", ""] {
            host.note_unwoven_interface(text);
            assert!(!host.pose_input_asked(), "{text}");
        }
        host.note_unwoven_interface(CRAWLED);
        host.note_unwoven_interface(UNRELATED);
        assert!(host.pose_input_asked());
    }

    #[test]
    fn a_mixin_that_may_change_the_mode_refuses_it() {
        let answers = |mixins: GameMixins| {
            let mut host = host_with(breaking(Some(true)));
            host.install_game_mixins(mixins);
            creative(&mut host, ALEX, "2.1")
        };
        assert_eq!(answers(GameMixins::Absent), Some(true));
        // Before the launch's selection is read.
        assert_eq!(answers(GameMixins::Pending), None);
        // A Mixin that cannot be read, on each class the answer rests on and on another one.
        for (target, expected) in [
            (SERVER_PLAYER, None),
            (PLAYER, None),
            (MODE, None),
            ("net/minecraft/server/level/ServerLevel", Some(true)),
        ] {
            let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
            let selection = Selection::build(&rows, vec![], &|_| None).with_empty_field_stores();
            assert_eq!(
                answers(GameMixins::Selected(selection.into())),
                expected,
                "{target}"
            );
        }
    }
}

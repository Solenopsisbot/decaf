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

use crate::runtime::events::GameEvent;
use crate::runtime::game_object::handle_key;
use crate::runtime::{MethodRef, StdHost, Value};

const SERVER_PLAYER: &str = "net/minecraft/server/level/ServerPlayer";
const PLAYER: &str = "net/minecraft/world/entity/player/Player";
const MODE: &str = "net/minecraft/server/level/ServerPlayerGameMode";

const READ: (&str, &str) = ("isCreative", "()Z");
const GAME_MODE: (&str, &str) = ("gameMode", "()Lnet/minecraft/world/level/GameType;");

/// The methods an answer rests on, and those that change the stored mode.
const METHODS: [(&str, (&str, &str)); 7] = [
    (SERVER_PLAYER, READ),
    (PLAYER, READ),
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
const POSE: &str = "net/minecraft/world/entity/Pose";
const SYNC: &str = "net/minecraft/network/syncher/SynchedEntityData";

/// Match the exact call through the classes of a server player that declare or inherit it.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    match (r.name.as_str(), r.descriptor.as_str()) {
        READ => [SERVER_PLAYER, PLAYER].contains(&r.owner.as_str()),
        CROUCH => crate::runtime::facade_stance::RECEIVERS.contains(&r.owner.as_str()),
        _ => false,
    }
}

impl StdHost {
    /// In 26.3 isCrouching calls hasPose and getPose, which reads DATA_POSE.
    fn break_pose_kept(&self) -> bool {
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
        }) && [PLAYER, SERVER_PLAYER]
            .iter()
            .all(|owner| kept(owner, "updatePlayerPose", "()V"))
            && self.game_field_untouched(
                ENTITY,
                "DATA_POSE",
                "Lnet/minecraft/network/syncher/EntityDataAccessor;",
            )
            && self.game_field_untouched(
                ENTITY,
                "entityData",
                "Lnet/minecraft/network/syncher/SynchedEntityData;",
            )
            && self.game_field_untouched(POSE, "CROUCHING", "Lnet/minecraft/world/entity/Pose;")
            && kept(POSE, "<clinit>", "()V")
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
                .break_pose_kept()
                .then(|| Value::Int(i32::from(crouching)));
        }
        let creative = firing.context.break_creative?;
        let kept = METHODS.iter().all(|(owner, (name, descriptor))| {
            self.game_method_untouched(owner, name, descriptor, &|_| false)
        }) && FIELDS
            .iter()
            .all(|(owner, name, descriptor)| self.game_field_untouched(owner, name, descriptor));
        kept.then(|| Value::Int(i32::from(creative)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, EventFiring, FacadePlayer, GameListener};
    use crate::runtime::{GameMixins, Host, HostKind, HostRef, NativeError, Selection};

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
                Selection::build(&rows, vec![], &|_| None).into(),
            ));
            assert_eq!(pose(&mut host, player(ALEX, "2.1")), None, "{target}");
        }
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
            let selection = Selection::build(&rows, vec![], &|_| None);
            assert_eq!(
                answers(GameMixins::Selected(selection.into())),
                expected,
                "{target}"
            );
        }
    }
}

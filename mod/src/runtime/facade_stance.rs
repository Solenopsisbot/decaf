//! Whether a server player holds sneak (`Entity.isShiftKeyDown()`) on the listener façade.
//!
//! JourneyMap's `ServerEventHandler.sendPlayerTrackingData` asks it of every listed player on a
//! server tick, to leave the sneaking ones off the other players' maps.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar): `Entity` alone declares it, as
//! `getSharedFlag(1)`, a bit of the entity's own synched flags. None of `LivingEntity`, `Avatar`,
//! `Player` and `ServerPlayer` overrides either method. It is not `isCrouching()`, which reads the
//! pose.
//!
//! **What the façade does:**
//!
//! - **The fact** is `EventFacade::player_shift_keys`, which the game reads from each online
//!   player's own body as the firing starts (`mod/src/server_facts.rs`, from Sunrise's
//!   `entity_is_shift_key_down`, on a server the shift-key flag). It answers for every listed
//!   player, not only the one a firing is about, and only for the object of their current life.
//! - **No default.** A player the game gave no flag for refuses (counted). So does an old life,
//!   another login, a player who left, a stopped server and a call outside a firing.
//! - **A write the game never saw.** Nothing here answers `setShiftKeyDown`. Once the running
//!   listener has made a call that may have changed a player and got no real answer, or anything
//!   of its own was refused, the flag refuses until the next listener
//!   ([`StdHost::note_unanswered_world_call`]).
//! - **Mixins.** Decaf weaves none into a game class, so both methods are asked about on every
//!   class of the player ([`StdHost::game_method_untouched`]).

use crate::runtime::game_object::handle_key;
use crate::runtime::{MethodRef, StdHost, Value};

/// `ServerPlayer` and its superclasses down to the class that declares the method.
pub(crate) const RECEIVERS: [&str; 5] = [
    "net/minecraft/server/level/ServerPlayer",
    "net/minecraft/world/entity/player/Player",
    "net/minecraft/world/entity/Avatar",
    "net/minecraft/world/entity/LivingEntity",
    "net/minecraft/world/entity/Entity",
];
const SHIFT: (&str, &str) = ("isShiftKeyDown", "()Z");
const FLAG: (&str, &str) = ("getSharedFlag", "(I)Z");

/// Whether `r` is `isShiftKeyDown()`, through any class a server player's handle can name.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == SHIFT && RECEIVERS.contains(&r.owner.as_str())
}

impl StdHost {
    /// The answer to a call [`is_read`] accepts on the player object `receiver`, or `None` when
    /// it must refuse (module docs).
    pub(crate) fn player_shift_key(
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
        let facade = &self.game_event.as_deref()?.facade;
        let player = facade.players.iter().find(|p| p.uuid == uuid)?;
        let current = crate::runtime::game_object::listed_player(player);
        if player.session == 0 || handle_key(&current) != Some(handle_key(receiver)?) {
            return None;
        }
        let down = *facade.player_shift_keys.get(&uuid)?;
        RECEIVERS
            .iter()
            .all(|owner| {
                [SHIFT, FLAG].iter().all(|(name, descriptor)| {
                    self.game_method_untouched(owner, name, descriptor, &|_| false)
                })
            })
            .then(|| Value::Int(i32::from(down)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{
        EventContext, EventFacade, EventFiring, FacadePlayer, GameEvent, GameListener,
    };
    use crate::runtime::{GameMixins, Host, HostKind, HostRef, NativeError, Selection};

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const SAM: u128 = 42;
    const PLAYER: &str = RECEIVERS[0];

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

    /// A server tick with these players and flags. It is about no player, as JourneyMap's is.
    fn tick(players: Vec<FacadePlayer>, keys: &[(u128, bool)]) -> EventFiring {
        let facade = EventFacade {
            players,
            player_shift_keys: keys.iter().copied().collect(),
            ..EventFacade::default()
        };
        EventFiring::new(
            GameEvent::ServerTickStart,
            facade.into(),
            EventContext::default(),
        )
    }

    /// Alex (session 2, life 1) and Sam (session 1, life 0), both online.
    fn both(keys: &[(u128, bool)]) -> EventFiring {
        tick(vec![listed(ALEX, 2, 1), listed(SAM, 1, 0)], keys)
    }

    fn host_with(firing: EventFiring) -> StdHost {
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(firing));
        host
    }

    /// `receiver.isShiftKeyDown()` as a mod calls it through `owner`, `None` when refused.
    fn ask(host: &mut StdHost, owner: &str, receiver: &Value) -> Option<bool> {
        let r = method(owner, SHIFT);
        match host.invoke_instance(&r, receiver, &[]) {
            Ok(Value::Int(answer @ (0 | 1))) => Some(answer == 1),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn down(host: &mut StdHost, uuid: u128, life: &str) -> Option<bool> {
        ask(host, PLAYER, &player(uuid, life))
    }

    #[test]
    fn each_listed_player_answers_their_own_flag() {
        for (alex, sam) in [(true, false), (false, true), (true, true), (false, false)] {
            for owner in RECEIVERS {
                let mut host = host_with(both(&[(ALEX, alex), (SAM, sam)]));
                assert_eq!(ask(&mut host, owner, &player(ALEX, "2.1")), Some(alex));
                assert_eq!(ask(&mut host, owner, &player(SAM, "1.0")), Some(sam));
                assert_eq!(host.unknown_host_call_count(), 0);
            }
        }
        // The pose, the use key and the write are not this read.
        for (name, descriptor) in [
            ("isCrouching", "()Z"),
            ("isSecondaryUseActive", "()Z"),
            ("setShiftKeyDown", "(Z)V"),
            ("isShiftKeyDown", "(I)Z"),
        ] {
            assert!(!is_read(&method(PLAYER, (name, descriptor))), "{name}");
        }
        assert!(!is_read(&method("demo/Player", SHIFT)));
    }

    #[test]
    fn a_flag_the_game_did_not_give_is_never_false() {
        // One player's flag says nothing about the other's.
        let mut host = host_with(both(&[(ALEX, true)]));
        assert_eq!(down(&mut host, SAM, "1.0"), None);
        let mut host = host_with(both(&[(ALEX, true)]));
        assert_eq!(down(&mut host, ALEX, "2.1"), Some(true));
        // The object from before a respawn, another login's, a life not lived yet and no login.
        for life in ["2.0", "1.1", "2.2", "0.0"] {
            let mut host = host_with(both(&[(ALEX, true), (SAM, true)]));
            assert_eq!(down(&mut host, ALEX, life), None, "{life}");
        }
        let mut host = host_with(tick(vec![listed(ALEX, 0, 0)], &[(ALEX, true)]));
        assert_eq!(down(&mut host, ALEX, "0.0"), None);
        // A flag left for a player who is not listed.
        let mut host = host_with(tick(vec![listed(SAM, 1, 0)], &[(ALEX, true)]));
        assert_eq!(down(&mut host, ALEX, "2.1"), None);
        // Outside a firing, and for a server that failed to start.
        assert_eq!(down(&mut StdHost::new(), ALEX, "2.1"), None);
        let mut host = StdHost::new();
        host.begin_failed_server_stopped();
        host.set_game_event_firing(Some(both(&[(ALEX, true)])));
        let r = method(PLAYER, SHIFT);
        assert_eq!(
            host.player_shift_key(&player(ALEX, "2.1"), ALEX, &r, &[]),
            None
        );
    }

    #[test]
    fn the_next_firing_reads_the_flag_again() {
        let mut host = host_with(both(&[(ALEX, true), (SAM, false)]));
        assert_eq!(down(&mut host, ALEX, "2.1"), Some(true));
        host.set_game_event_firing(Some(both(&[(ALEX, false), (SAM, true)])));
        assert_eq!(down(&mut host, ALEX, "2.1"), Some(false));
        assert_eq!(down(&mut host, SAM, "1.0"), Some(true));
    }

    /// The live player never got the write, so the listener that made it reads no flag after it.
    /// The next listener of the same firing does.
    #[test]
    fn an_unanswered_write_ends_that_listeners_reads() {
        let handler = crate::runtime::game_object::server_value("game/server".into());
        let listener = GameListener::fabric_in_jvm(GameEvent::ServerTickStart, handler);
        let listener = listener.unwrap();
        let mut firing = both(&[(ALEX, false), (SAM, true)]);
        let mut host = StdHost::with_counted_history();

        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        assert_eq!(down(&mut host, ALEX, "2.1"), Some(false));
        // Another read without an answer changes nobody.
        let health = method(PLAYER, ("getHealth", "()F"));
        host.note_unanswered_world_call(&health, Some(&player(ALEX, "2.1")), &[]);
        assert_eq!(down(&mut host, ALEX, "2.1"), Some(false));
        let write = method(PLAYER, ("setShiftKeyDown", "(Z)V"));
        host.note_unanswered_world_call(&write, Some(&player(ALEX, "2.1")), &[Value::Int(1)]);
        assert_eq!(down(&mut host, ALEX, "2.1"), None);
        listener.leave(call, &mut firing, &mut host);

        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        assert_eq!(down(&mut host, ALEX, "2.1"), Some(false));
        assert_eq!(down(&mut host, SAM, "1.0"), Some(true));
        host.note_refused_call();
        assert_eq!(down(&mut host, SAM, "1.0"), None);
        listener.leave(call, &mut firing, &mut host);
    }

    #[test]
    fn a_mixin_that_may_change_the_read_refuses_it() {
        let answers = |mixins: GameMixins| {
            let mut host = host_with(both(&[(ALEX, true)]));
            host.install_game_mixins(mixins);
            down(&mut host, ALEX, "2.1")
        };
        assert_eq!(answers(GameMixins::Absent), Some(true));
        // Before the launch's selection is read.
        assert_eq!(answers(GameMixins::Pending), None);
        // A Mixin that cannot be read, on each class of the player and on another one.
        for (target, expected) in RECEIVERS
            .into_iter()
            .map(|owner| (owner, None))
            .chain([("net/minecraft/server/level/ServerLevel", Some(true))])
        {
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

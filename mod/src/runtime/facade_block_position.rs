//! The block a server player is in (`Entity.blockPosition()`) on the listener façade.
//!
//! LibWoverStory asks it on a server tick, which is about no player, so the position the firing
//! player's facts carry (`facade_distance.rs`) does not serve.
//!
//! **What the façade does:**
//!
//! - **The fact** is `EventFacade::player_block_positions`, which the game reads from each online
//!   player's own body as the firing starts (`mod/src/server_facts.rs`, from Sunrise's
//!   `EntityRef::block_position`, documented as `Entity.blockPosition`, derived from the live
//!   position). Decaf floors nothing itself. It answers only for the object of the player's
//!   current life.
//! - **No default.** A player the game gave no block for refuses (counted). So does an old life,
//!   another login, a player who left, a stopped server and a call outside a firing.
//! - **A move the game never saw.** Once the running listener has made a call that may have moved
//!   a player and got no real answer, the block refuses until the next listener
//!   ([`StdHost::note_unanswered_world_call`]).
//! - **Mixins.** Decaf weaves none into a game class, so `blockPosition()` is asked about on every
//!   class of the player, and so is `Entity.setPosRaw`, the one method that keeps the block in step
//!   with the position (javap 26.3: only it and the constructor store either field). No Mixin may
//!   store the two fields itself ([`StdHost::game_field_never_stored`]).
//!
//! **The object's identity is not known, and every answer says so.** 26.3's `blockPosition()`
//! returns the entity's own field, and `setPosRaw` stores a new `BlockPos` there only when a
//! coordinate changed. So a player who left a block and came back between two firings has another
//! object, one who stood still has the same one, and two players in one block have two. Sunrise's
//! read gives three numbers and nothing that tells these apart. The answer is the `BlockPos` value
//! every façade position is: right by its coordinates and `equals`, unproven for `==`. Each answer
//! is therefore counted once as [`IDENTITY_UNKNOWN`].
//!
//! The count cannot be made while the call is being answered: a reference call that counted has a
//! placeholder for its answer (#705), on both runtimes, and the coordinates would be lost with it.
//! So the read is noted, and [`StdHost::count_block_position_reads`] counts it once the call is
//! over: HotSpot's bridge after each dispatch, and the end of the listener for everything else.

use crate::runtime::game_object::handle_key;
use crate::runtime::{MethodRef, StdHost, Value};

const ENTITY: &str = "net/minecraft/world/entity/Entity";
const BLOCK_POSITION: (&str, &str) = ("blockPosition", "()Lnet/minecraft/core/BlockPos;");
const SET_POSITION: (&str, &str) = ("setPosRaw", "(DDD)V");
/// What `Entity` keeps the answer in, and the position it follows.
const FIELDS: [(&str, &str); 2] = [
    ("blockPosition", "Lnet/minecraft/core/BlockPos;"),
    ("position", "Lnet/minecraft/world/phys/Vec3;"),
];

/// What each answered read is counted as, under [`StdHost::note_unknown_game_hook`].
pub(crate) const IDENTITY_UNKNOWN: &str = "Entity#blockPosition: object identity not known";

/// Whether `r` is `blockPosition()`, through any class a server player's handle can name.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == BLOCK_POSITION
        && crate::runtime::facade_stance::RECEIVERS.contains(&r.owner.as_str())
}

impl StdHost {
    /// The answer to a call [`is_read`] accepts on the player object `receiver`, or `None` when
    /// it must refuse (module docs).
    pub(crate) fn player_block_position(
        &mut self,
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
        let pos = *facade.player_block_positions.get(&uuid)?;
        let kept =
            crate::runtime::facade_stance::RECEIVERS.iter().all(|owner| {
                self.game_method_untouched(owner, BLOCK_POSITION.0, BLOCK_POSITION.1, &|_| false)
            }) && self.game_method_untouched(ENTITY, SET_POSITION.0, SET_POSITION.1, &|_| false)
                && FIELDS.iter().all(|(name, descriptor)| {
                    self.game_field_never_stored(ENTITY, name, descriptor)
                });
        if !kept {
            return None;
        }
        self.block_position_reads += 1;
        Some(crate::runtime::client_frame::block_pos_value(pos))
    }

    /// Count each block position answered since the last time as one of unknown identity
    /// (module docs). Only for a caller whose call is over: what it answered is not a counted
    /// call's.
    pub fn count_block_position_reads(&mut self) {
        for _ in 0..std::mem::take(&mut self.block_position_reads) {
            self.note_unknown_game_hook(IDENTITY_UNKNOWN);
        }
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
    const PLAYER: &str = crate::runtime::facade_stance::RECEIVERS[0];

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

    /// Alex (session 2, life 1) and Sam (session 1, life 0) on a server tick, about no player.
    fn tick(blocks: &[(u128, [i32; 3])]) -> EventFiring {
        let facade = EventFacade {
            players: vec![listed(ALEX, 2, 1), listed(SAM, 1, 0)],
            player_block_positions: blocks.iter().copied().collect(),
            ..EventFacade::default()
        };
        EventFiring::new(
            GameEvent::ServerTickEnd,
            facade.into(),
            EventContext::default(),
        )
    }

    fn host_with(firing: EventFiring) -> StdHost {
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(firing));
        host
    }

    fn ask(host: &mut StdHost, owner: &str, receiver: &Value) -> Option<Value> {
        let r = method(owner, BLOCK_POSITION);
        match host.invoke_instance(&r, receiver, &[]) {
            Ok(value) => Some(value),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn identity_gaps(host: &StdHost) -> usize {
        let key = format!("bridge: {IDENTITY_UNKNOWN}");
        let calls = host.unknown_host_calls();
        calls.iter().find(|(k, _)| *k == key).map_or(0, |(_, n)| *n)
    }

    fn block(pos: [i32; 3]) -> Value {
        crate::runtime::client_frame::block_pos_value(pos)
    }

    #[test]
    fn each_listed_player_answers_their_own_block() {
        let (a, s) = ([-1, -64, 0], [30_000_000, 319, -30_000_000]);
        for owner in crate::runtime::facade_stance::RECEIVERS {
            let mut host = host_with(tick(&[(ALEX, a), (SAM, s)]));
            assert_eq!(ask(&mut host, owner, &player(ALEX, "2.1")), Some(block(a)));
            assert_eq!(ask(&mut host, owner, &player(SAM, "1.0")), Some(block(s)));
            // Counted once the calls are over, one for each, and nothing else is.
            assert_eq!(host.unknown_host_call_count(), 0);
            host.count_block_position_reads();
            assert_eq!(identity_gaps(&host), 2);
            assert_eq!(host.unknown_host_call_count(), 2);
            host.count_block_position_reads();
            assert_eq!(host.unknown_host_call_count(), 2);
        }
    }

    /// Two players in one block, and one player in two firings: equal, and never claimed to be
    /// one object or two.
    #[test]
    fn equal_blocks_have_no_known_identity() {
        let at = [1, 2, 3];
        let mut host = host_with(tick(&[(ALEX, at), (SAM, at)]));
        let alex = ask(&mut host, PLAYER, &player(ALEX, "2.1")).unwrap();
        let sam = ask(&mut host, PLAYER, &player(SAM, "1.0")).unwrap();
        host.set_game_event_firing(Some(tick(&[(ALEX, at)])));
        assert_eq!(
            identity_gaps(&host),
            2,
            "a new firing counts the last one's"
        );
        let later = ask(&mut host, PLAYER, &player(ALEX, "2.1")).unwrap();
        for other in [sam, later] {
            assert_eq!(alex, other);
            let (Value::Host(a), Value::Host(b)) = (&alex, &other) else {
                panic!("{other:?}");
            };
            assert_eq!(a.same_object(b), None);
        }
        host.set_game_event_firing(None);
        assert_eq!(identity_gaps(&host), 3);
        assert_eq!(ask(&mut host, PLAYER, &player(ALEX, "2.1")), None);
        host.set_game_event_firing(None);
        assert_eq!(identity_gaps(&host), 3, "a refusal is no answer");
    }

    #[test]
    fn a_missing_or_stale_block_refuses() {
        let at = [1, 2, 3];
        let ask_as = |firing, uuid, life| ask(&mut host_with(firing), PLAYER, &player(uuid, life));
        assert_eq!(ask_as(tick(&[(ALEX, at)]), SAM, "1.0"), None);
        for life in ["2.0", "1.1", "2.2", "0.0"] {
            assert_eq!(ask_as(tick(&[(ALEX, at)]), ALEX, life), None, "{life}");
        }
        assert_eq!(ask(&mut StdHost::new(), PLAYER, &player(ALEX, "2.1")), None);
        let mut host = StdHost::new();
        host.begin_failed_server_stopped();
        host.set_game_event_firing(Some(tick(&[(ALEX, at)])));
        let r = method(PLAYER, BLOCK_POSITION);
        assert_eq!(
            host.player_block_position(&player(ALEX, "2.1"), ALEX, &r, &[]),
            None
        );
        // A new firing reads again.
        let mut host = host_with(tick(&[(ALEX, at)]));
        host.set_game_event_firing(Some(tick(&[(ALEX, [4, 5, 6])])));
        assert_eq!(
            ask(&mut host, PLAYER, &player(ALEX, "2.1")),
            Some(block([4, 5, 6]))
        );
    }

    #[test]
    fn an_unanswered_move_ends_that_listeners_block() {
        let handler = crate::runtime::game_object::server_value("game/server".into());
        let listener = GameListener::fabric_in_jvm(GameEvent::ServerTickEnd, handler).unwrap();
        let mut firing = tick(&[(ALEX, [1, 2, 3])]);
        let mut host = StdHost::with_counted_history();
        let alex = player(ALEX, "2.1");

        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        assert!(ask(&mut host, PLAYER, &alex).is_some());
        // Counting the read is no move.
        host.count_block_position_reads();
        assert!(ask(&mut host, PLAYER, &alex).is_some());
        let teleport = method(PLAYER, ("teleportTo", "(DDD)V"));
        host.note_unanswered_world_call(&teleport, Some(&alex), &[]);
        assert_eq!(ask(&mut host, PLAYER, &alex), None);
        listener.leave(call, &mut firing, &mut host);
        assert_eq!(identity_gaps(&host), 2);

        // The live player never got the call, so their block is still the one the game read.
        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        assert!(ask(&mut host, PLAYER, &alex).is_some());
        host.note_refused_call();
        assert_eq!(ask(&mut host, PLAYER, &alex), None);
        listener.leave(call, &mut firing, &mut host);
        assert_eq!(identity_gaps(&host), 3);
    }

    #[test]
    fn a_mixin_that_may_change_the_read_refuses_it() {
        let answers = |mixins: GameMixins| {
            let mut host = host_with(tick(&[(ALEX, [1, 2, 3])]));
            host.install_game_mixins(mixins);
            ask(&mut host, PLAYER, &player(ALEX, "2.1")).is_some()
        };
        assert!(answers(GameMixins::Absent));
        assert!(!answers(GameMixins::Pending));
        for target in crate::runtime::facade_stance::RECEIVERS {
            let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
            let selection = Selection::build(&rows, vec![], &|_| None);
            assert!(!answers(GameMixins::Selected(selection.into())), "{target}");
        }
    }
}

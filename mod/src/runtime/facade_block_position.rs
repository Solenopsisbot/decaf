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
//! **The object's identity is not known, so every read refuses.** 26.3's `blockPosition()`
//! returns the entity's own field, and `setPosRaw` stores a new `BlockPos` there only when a
//! coordinate changed. So a player who left a block and came back between two firings has another
//! object, one who stood still has the same one, and two players in one block have two. Sunrise's
//! `EventFacade::player_block_positions` gives only three numbers and nothing that proves `==`
//! identity across ticks or between players. Rather than hand a `BlockPos` with unproven identity
//! to running mod code, [`StdHost::player_block_position`] refuses immediately (counted placeholder).

use crate::runtime::{MethodRef, StdHost, Value};

const BLOCK_POSITION: (&str, &str) = ("blockPosition", "()Lnet/minecraft/core/BlockPos;");

/// Whether `r` is `blockPosition()`, through any class a server player's handle can name.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == BLOCK_POSITION
        && crate::runtime::facade_stance::RECEIVERS.contains(&r.owner.as_str())
}

impl StdHost {
    /// Refuses `blockPosition()` (returning `None` so the caller counts it immediately as a
    /// refusing placeholder) because Sunrise does not prove `BlockPos` object identity.
    pub(crate) fn player_block_position(
        &mut self,
        _receiver: &Value,
        _uuid: u128,
        _r: &MethodRef,
        _args: &[Value],
    ) -> Option<Value> {
        None
    }

    /// Retained hook for embedders that previously flushed deferred `blockPosition()` counts.
    /// Always a no-op now that `player_block_position` refuses immediately.
    pub fn count_block_position_reads(&mut self) {
        self.block_position_reads = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, EventFiring, FacadePlayer, GameEvent};
    use crate::runtime::{Host, HostKind, HostRef, NativeError};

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

    #[test]
    fn b11_block_position_refuses_instead_of_returning_unproven_identity() {
        let mut host = host_with(tick(&[(ALEX, [1, 64, 2]), (SAM, [1, 64, 2])]));
        // Negative twin: an exact player identity read (getUUID) on the same firing still answers
        // with 0 unknown calls.
        let uuid_call = method(PLAYER, ("getUUID", "()Ljava/util/UUID;"));
        let uuid_ans = host
            .invoke_instance(&uuid_call, &player(ALEX, "2.1"), &[])
            .unwrap();
        assert_eq!(
            uuid_ans,
            crate::runtime::host_jdk_value::uuid("01234567-89ab-cdef-0011-223344556677")
        );
        assert_eq!(host.unknown_host_call_count(), 0);

        // Offending case: blockPosition() has unproven object identity and must refuse immediately
        // via UnknownHostCall (so the runtime counts it and hands back a refusing placeholder)
        // rather than returning a canonical BlockPos with a deferred count.
        for owner in crate::runtime::facade_stance::RECEIVERS {
            assert_eq!(ask(&mut host, owner, &player(ALEX, "2.1")), None, "{owner}");
        }
        host.count_block_position_reads();
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn is_read_recognizes_all_player_receiver_classes() {
        for owner in crate::runtime::facade_stance::RECEIVERS {
            assert!(is_read(&method(owner, BLOCK_POSITION)));
        }
        assert!(!is_read(&method("demo/Other", BLOCK_POSITION)));
        assert!(!is_read(&method(PLAYER, ("getUUID", "()Ljava/util/UUID;"))));
    }
}

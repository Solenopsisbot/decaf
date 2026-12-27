//! Differences between the signed SDK and Sunrise's player-record API.
//! A record can outlive its body. Resolve the current body for each snapshot
//! and keep the full entity handle for host calls and identity comparisons.

use mod_api::{EntityRef, Host, PlayerRef};

#[cfg(decaf_sunrise_main)]
pub(crate) fn player_entity(player: PlayerRef, host: &dyn Host) -> Option<EntityRef> {
    player.body(host).map(|body| body.entity())
}

#[cfg(not(decaf_sunrise_main))]
pub(crate) fn player_entity(player: PlayerRef, _host: &dyn Host) -> Option<EntityRef> {
    Some(player.entity())
}

pub(crate) fn entity_id(entity: EntityRef) -> u32 {
    #[cfg(decaf_sunrise_main)]
    return entity.id().get();
    #[cfg(not(decaf_sunrise_main))]
    entity.id()
}

#[cfg(test)]
pub(crate) fn test_entity(epoch: mod_api::WorldEpoch, id: u32) -> EntityRef {
    #[cfg(decaf_sunrise_main)]
    return EntityRef::new(
        epoch,
        mod_api::EntityId::new(id).unwrap(),
        mod_api::Incarnation::ENTITY,
    );
    #[cfg(not(decaf_sunrise_main))]
    EntityRef::new(epoch, id)
}

// Fixtures with a single body per player use the same numeric value for
// the record and the entity. Actual game records have no such relationship.
#[cfg(test)]
pub(crate) fn test_player(entity: EntityRef, uuid: u128) -> PlayerRef {
    #[cfg(decaf_sunrise_main)]
    return PlayerRef::new(
        entity.epoch(),
        mod_api::PlayerRecord::new(u64::from(entity_id(entity))).unwrap(),
        uuid,
    );
    #[cfg(not(decaf_sunrise_main))]
    mod_api::__private::game::player_ref(entity, uuid)
}

#[cfg(all(test, decaf_sunrise_main))]
pub(crate) fn test_body(player: PlayerRef) -> mod_api::PlayerBodyRef {
    let id = u32::try_from(player.record().get()).unwrap();
    mod_api::PlayerBodyRef::new(
        player,
        mod_api::EntityId::new(id).unwrap(),
        mod_api::Incarnation::ENTITY,
    )
}

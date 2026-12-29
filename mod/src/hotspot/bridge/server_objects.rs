//! These handles name objects, never snapshots of their contents. In particular,
//! an operator entry cannot be inferred from the player's command permission.
use super::{HostKind, HostRef};

pub(super) const OPS: &str = "net/minecraft/server/players/ServerOpList";
pub(super) const RESOURCE_MANAGER: &str =
    "net/minecraft/server/packs/resources/MultiPackResourceManager";
pub(super) const SCOREBOARD: &str = "net/minecraft/server/ServerScoreboard";
pub(super) const PLAY_LISTENER: &str = "net/minecraft/server/network/ServerGamePacketListenerImpl";
pub(super) const LEVEL_RESOURCE: &str = "net/minecraft/world/level/storage/LevelResource";
/// A player life's `Player.abilities` (`horizon_native_java` `facade_abilities.rs`): 26.3's
/// `private final` field, so one object per `ServerPlayer`.
pub(super) const ABILITIES: &str = "net/minecraft/world/entity/player/Abilities";

pub(super) fn is_root(handle: &HostRef) -> bool {
    handle.kind() == HostKind::GameValue && handle.key() == "level-resource/."
}

pub(super) fn owned_class(key: &str) -> Option<&'static str> {
    match key {
        "game/server-owned/ops" => Some(OPS),
        "game/server-owned/resource-manager" => Some(RESOURCE_MANAGER),
        "game/server-owned/scoreboard" => Some(SCOREBOARD),
        _ if key.starts_with("game/server-owned/abilities/") => abilities_key(key),
        _ => {
            let (uuid, session) = key
                .strip_prefix("game/server-owned/play/")?
                .split_once('/')?;
            let id = u128::from_str_radix(uuid, 16).ok()?;
            let login = session.parse::<u32>().ok()?;
            (login != 0 && uuid == format!("{id:032x}") && session == login.to_string())
                .then_some(PLAY_LISTENER)
        }
    }
}

/// `game/server-owned/abilities/<uuid>/<session>.<life>`, spelled exactly as the host spells it
/// (a lower-case 32-digit UUID, a login of 1 or more, a life): one player life's `Abilities`.
/// Any other spelling names no object.
fn abilities_key(key: &str) -> Option<&'static str> {
    let (uuid, life) = key
        .strip_prefix("game/server-owned/abilities/")?
        .split_once('/')?;
    let id = u128::from_str_radix(uuid, 16).ok()?;
    let (session, generation) = life.split_once('.')?;
    let login = session.parse::<u32>().ok()?;
    let born = generation.parse::<u32>().ok()?;
    (login != 0 && uuid == format!("{id:032x}") && life == format!("{login}.{born}"))
        .then_some(ABILITIES)
}

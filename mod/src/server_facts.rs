//! The server-wide facts and per-firing reads the listener façade answers from.
//!
//! The runtime's event façade answers `MinecraftServer#getWorldPath`,
//! `registryAccess()` and their kin from a [`ServerFacts`] snapshot
//! (`runtime/facade_server.rs`), and a player's held items from the firing's
//! [`HeldItems`] (`runtime/facade_world.rs`). Until the fourth in-game survey
//! the bridge filled neither, so every such read refused: collective's three
//! listener failures and stackrefill's one (`docs/in-game-survey.md`). This
//! module reads them from the fork's existing host calls:
//!
//! - **World folder.** `ConfigServerHost::world_dir`, spelled inside the
//!   interpreter's virtual game folder (`/horizon/game`, which
//!   `FabricLoader.getGameDir()` answers): `saves/<name>` on an integrated
//!   server, `<level-name>` on a dedicated one, as vanilla's
//!   `LevelStorageSource` lays them out under the game folder.
//! - **Registries.** `KeysHost`'s five key lists (blocks, items, entity types,
//!   menus, enchantments), named with `key.id(host)`, each with the order
//!   vanilla registers it in, which decides `keySet()`'s `HashMap` order. A
//!   list with a key the host cannot name is incomplete and left out.
//! - **Held items.** The use-item hook's own stack for the clicked hand, the
//!   other hand from `LivingRef::with_hand_item`, and `PlayerRef::is_creative`.
//!   A block click's two hands come from the player's inventory instead ([`clicked_hands`],
//!   `runtime/facade_held.rs`), and so does an attack's main hand ([`attacking_hand`]).
//! - **Clicked item's tags.** Every item tag the server binds as a block click starts, and whether
//!   `Tags::item_tags` lists it for the item in the clicked hand ([`clicked_item_tags`]).
//! - **Abilities.** `PlayerRef::abilities` of every online player (Sunrise's `player_abilities`,
//!   the server player's own `Abilities`), read at each firing that has a server host, for
//!   `Player.getAbilities()` (`runtime/facade_abilities.rs`).
//! - **Breaking player's mode.** `PlayerRef::is_creative` of the player breaking a block, for
//!   `isCreative()` in a `BEFORE` listener ([`player_creative`], `runtime/facade_break_mode.rs`).
//! - **Breaking player's tags.** `EntityRef::tags` of the same player's current body, for
//!   `entityTags()` ([`player_tags`], `runtime/facade_tags.rs`).
//! - **Broken block's tags.** Every block tag the server binds as the break starts, and whether
//!   `Tags::block_in_tag` finds the block in it, for `BlockState.is(TagKey)`
//!   ([`broken_block_tags`], `runtime/facade_block_tags.rs`).
//! - **Breaking player's main hand.** The same player's selected hotbar slot, with the item's live
//!   tags, its durability and whether it is the right tool for an oak log ([`breaking_hand`],
//!   `runtime/facade_break_hand.rs`).
//! - **Interaction ranges.** The clicking player's own `block_interaction_range` and
//!   `entity_interaction_range`, value and base ([`interaction_ranges`],
//!   `runtime/facade_attributes.rs`).
//! - **Operators.** `PlayerList.isOp` of every online player, where Sunrise's owner and
//!   permission reads settle it ([`player_operators`], `runtime/facade_identity.rs`).
//! - **Shift keys.** `EntityRef::is_shift_key_down` of every online player's current body, for
//!   `isShiftKeyDown()` ([`player_shift_keys`], `runtime/facade_stance.rs`).
//! - **Blocks.** `EntityRef::block_position` of every online player's current body, for
//!   `blockPosition()` ([`player_block_positions`], `runtime/facade_block_position.rs`).
//! - **Visibility.** Every online player's `PlayerRef::is_spectator` and
//!   `EntityRef::is_invisible`, and their scoreboard team while anyone is invisible, for
//!   `isInvisibleTo(Player)` ([`player_visibility`], `runtime/facade_visibility.rs`).
//! - **Attacked item frame.** `EntityRef::no_gravity`, `is_invisible`, `permanently_invulnerable`
//!   and `invulnerable_time` of the frame, and its item from `EntityRef::nbt`, the data the game
//!   saves ([`attacked_frame`], `runtime/facade_frame.rs`).
//! - **Client channels.** `PlayerRef::connection_type` and `PlayerRef::announced_channels` of
//!   every online player, for `ServerPlayNetworking.canSend` ([`client_channels`]).
//! - **Game rules.** `level.game_rules(host)` of an open level: every rule
//!   the world has with its current value (rules are the server's, so any
//!   level reads the same ones). Read again when a level loads and whenever
//!   a rule changes (`game_rule_changed`), so `getGameRules().get(rule)`
//!   answers the value a `/gamerule` just set.
//!
//! Whether the server-data stack is readable at those moments is logged beside these facts and
//! is not one of them (`server_data_probe.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mod_api::{
    BlockKey, BlockMetadata, Hand, Host, HostBlockStates, ItemKey, ItemStack, PlayerRef,
    ScoreHolder, ServerHost, Tag, Tags,
};

use crate::runtime::events::{
    BreakHand, Durability, FacadeAbilities, FacadeFrame, FacadeRange, FacadeStack, FacadeTeam,
    FacadeVisibility, GameRuleValue, HeldItems, ServerFacts,
};

/// The interpreter's virtual game folder (`FabricLoader.getGameDir()`).
const GAME_DIR: &str = "/horizon/game";

/// Where an integrated server's worlds are, under [`GAME_DIR`]. The jars' file model is given
/// none of their files, so every jar's host is told so when it is built, before any world's own
/// folder is known (`StdHost::withhold_folder`).
pub(crate) const WORLDS_DIR: &str = "/horizon/game/saves";

/// The facts the host gives now. A registry whose key list is empty (its
/// table not complete yet) is left out, so the façade refuses it instead of
/// answering an empty registry.
pub(crate) fn server_facts(host: &dyn ServerHost) -> ServerFacts {
    let world_dir = host
        .world_dir()
        .and_then(|world| virtual_world_dir(&host.instance_dir(), &world));
    let mut facts = ServerFacts {
        world_dir,
        game_rules: game_rules(host),
        ..ServerFacts::default()
    };
    // A key the host cannot name (`id` is `None`) makes its list incomplete: the whole list is
    // then empty, so the registry is left out below and the façade refuses it.
    fn named(ids: impl Iterator<Item = Option<String>>) -> Vec<String> {
        ids.collect::<Option<Vec<String>>>().unwrap_or_default()
    }
    let lists: [(&str, Vec<String>); 5] = [
        (
            "minecraft:block",
            named(
                host.block_keys()
                    .into_iter()
                    .map(|k| k.id(host).map(str::to_owned)),
            ),
        ),
        (
            "minecraft:item",
            named(
                host.item_keys()
                    .into_iter()
                    .map(|k| k.id(host).map(str::to_owned)),
            ),
        ),
        (
            "minecraft:entity_type",
            named(
                host.entity_type_keys()
                    .into_iter()
                    .map(|k| k.id(host).map(|id| id.to_string())),
            ),
        ),
        (
            "minecraft:menu",
            named(
                host.menu_keys()
                    .into_iter()
                    .map(|k| k.id(host).map(|id| id.to_string())),
            ),
        ),
        (
            "minecraft:enchantment",
            data_pack_registration_order(named(
                host.enchantment_keys()
                    .into_iter()
                    .map(|k| k.id(host).map(|id| id.to_string())),
            )),
        ),
    ];
    for (registry, ids) in lists {
        if ids.is_empty() {
            continue;
        }
        let set: BTreeSet<String> = ids.iter().cloned().collect();
        facts.registries.insert(registry.to_owned(), Arc::new(set));
        facts
            .registration_order
            .insert(registry.to_owned(), Arc::new(ids));
    }
    facts
}

/// Every online player's `Abilities` now (`PlayerRef::abilities`, Sunrise's `player_abilities`:
/// the server player's own five flags and two speeds), by UUID, for the façade's
/// `getAbilities()` (`runtime/facade_abilities.rs`). A player the host gives none for (stale,
/// or unavailable inside another player's turn) is left out, so the façade refuses their reads.
///
/// Both reads are best-effort, as in `sound::try_read_entity_facts`: a host that doesn't
/// provide the player list or the abilities read (the SDK's test `FakeHost` and the minimal
/// test hosts, whose defaults panic "not implemented") gives no entry, and the façade refuses
/// (counted) rather than answering. Sunrise implements both, so a real server always reads.
/// Every server firing calls this (wave 1220 P10), so an unprovided read must not abort the
/// firing: integration 1220b's mod tests caught exactly that (a death event and seven sound
/// firings ran no listener). A panic in `players()` drops every player for this firing; a
/// panic in one player's read drops only that player.
///
/// A panic is not silent, though (wave 1220b review, P3-1): the first one of each read in this
/// process is logged with its message ([`read_or_warn`]), so a Sunrise bug can be told apart
/// from a player who simply has no abilities, whose refusal is the same counted one.
pub(crate) fn player_abilities(host: &dyn ServerHost) -> BTreeMap<u128, FacadeAbilities> {
    static PLAYERS: AtomicBool = AtomicBool::new(false);
    static ABILITIES: AtomicBool = AtomicBool::new(false);
    let Some(players) = read_or_warn("ServerHost::players", &PLAYERS, || {
        host.players().server_players()
    }) else {
        return BTreeMap::new();
    };
    players
        .into_iter()
        .filter_map(|player| {
            let abilities = read_or_warn("PlayerRef::abilities", &ABILITIES, || {
                player.abilities(host)
            })
            .flatten()?;
            Some((player.uuid(), abilities_fact(abilities)))
        })
        .collect()
}

/// `PlayerList.isOp` for each online player, by UUID, where the host's reads settle it
/// ([`settled_operator`]); any other player is left out and the façade refuses (counted).
///
/// Read at each firing, so an `/op`, a `/deop` or a change of Allow Commands shows at the next
/// one. The reads are best-effort, as in [`player_abilities`].
pub(crate) fn player_operators(host: &dyn ServerHost) -> BTreeMap<u128, bool> {
    static PLAYERS: AtomicBool = AtomicBool::new(false);
    static PROFILE: AtomicBool = AtomicBool::new(false);
    static OWNER: AtomicBool = AtomicBool::new(false);
    static LEVEL: AtomicBool = AtomicBool::new(false);
    let players = read_or_warn("ServerHost::players", &PLAYERS, || {
        host.players().server_players()
    })
    .unwrap_or_default();
    if players.is_empty() {
        return BTreeMap::new();
    }
    // Only an integrated server was created with a profile.
    let Some(integrated) = read_or_warn("Players::singleplayer_profile", &PROFILE, || {
        host.players().singleplayer_profile().is_some()
    }) else {
        return BTreeMap::new();
    };
    players
        .into_iter()
        .filter_map(|player| {
            let owner = read_or_warn("PlayerRef::is_singleplayer_owner", &OWNER, || {
                player.is_singleplayer_owner(host)
            })?;
            let level = read_or_warn("Players::profile_permission_level", &LEVEL, || {
                let name = player.name(host).filter(|name| !name.is_empty())?;
                let level = host.players().profile_permission_level(player.uuid(), name);
                Some(level.level())
            })
            .flatten()?;
            Some((player.uuid(), settled_operator(integrated, owner, level)?))
        })
        .collect()
}

/// `PlayerList.isOp` from what Sunrise 814d486a answers about a player, or `None` when that does
/// not settle it. `level` is `MinecraftServer.getProfilePermissions`' level for the profile.
///
/// 26.3's `isOp` is "has an entry in the operator list, or owns this integrated server while the
/// world allows commands". Sunrise's mod API has no read of the list itself, only the level:
///
/// - **The owner.** `IntegratedServer.getProfilePermissions` gives an operator owner 4, by an
///   entry or by Allow Commands, and any other owner 0. Exact both ways.
/// - **Anyone else, above level 0.** Only a list entry gives a level, except that an integrated
///   server gives every guest 2 while guests may use commands, which makes nobody an operator.
/// - **Anyone else, at level 0.** Not settled: a player with no entry and one with a level-0
///   entry read the same, and only the second is an operator. On an integrated server that allows
///   commands a guest's own entry is hidden behind the guest level too.
fn settled_operator(integrated: bool, owner: bool, level: u8) -> Option<bool> {
    match (owner, level) {
        (true, _) => Some(level > 0),
        (false, 0) => None,
        (false, 2) if integrated => None,
        (false, _) => Some(true),
    }
}

/// `Entity.isShiftKeyDown()` of each online player's current body, by UUID. Sunrise's read is the
/// server player's own shift-key flag, not the crouching pose. A player without a body, or whose
/// body the host gives no flag for, is left out and the façade refuses (counted).
///
/// Read at each firing, best-effort as in [`player_abilities`].
pub(crate) fn player_shift_keys(host: &dyn ServerHost) -> BTreeMap<u128, bool> {
    static PLAYERS: AtomicBool = AtomicBool::new(false);
    static SHIFT: AtomicBool = AtomicBool::new(false);
    let Some(players) = read_or_warn("ServerHost::players", &PLAYERS, || {
        host.players().server_players()
    }) else {
        return BTreeMap::new();
    };
    players
        .into_iter()
        .filter_map(|player| {
            let down = read_or_warn("EntityRef::is_shift_key_down", &SHIFT, || {
                let body = crate::sunrise_compat::player_entity(player, host)?;
                body.is_shift_key_down(host)
            })
            .flatten()?;
            Some((player.uuid(), down))
        })
        .collect()
}

/// `Entity.blockPosition()` of each online player's current body, by UUID, from Sunrise's read,
/// which derives it from the live position. A player without a body, or whose body the host
/// gives no block for, is left out and the façade refuses (counted).
///
/// Read at each firing, best-effort as in [`player_abilities`].
pub(crate) fn player_block_positions(host: &dyn ServerHost) -> BTreeMap<u128, [i32; 3]> {
    static PLAYERS: AtomicBool = AtomicBool::new(false);
    static BLOCK: AtomicBool = AtomicBool::new(false);
    let Some(players) = read_or_warn("ServerHost::players", &PLAYERS, || {
        host.players().server_players()
    }) else {
        return BTreeMap::new();
    };
    players
        .into_iter()
        .filter_map(|player| {
            let pos = read_or_warn("EntityRef::block_position", &BLOCK, || {
                let body = crate::sunrise_compat::player_entity(player, host)?;
                body.block_position(host)
            })
            .flatten()?;
            Some((player.uuid(), pos))
        })
        .collect()
}

/// What `Entity.isInvisibleTo(Player)` asks of each online player, by UUID: whether they
/// spectate, their own invisible flag, and their team. A player without a current body is left
/// out; a read the host does not settle stays unsettled, and the façade refuses what rests on it
/// (counted).
///
/// Teams matter only for an invisible target, so the scoreboard is read only when there is one.
/// Read at each firing, best-effort as in [`player_abilities`].
pub(crate) fn player_visibility(host: &dyn ServerHost) -> BTreeMap<u128, FacadeVisibility> {
    static PLAYERS: AtomicBool = AtomicBool::new(false);
    static BODY: AtomicBool = AtomicBool::new(false);
    static SPECTATOR: AtomicBool = AtomicBool::new(false);
    static INVISIBLE: AtomicBool = AtomicBool::new(false);
    static BOARD: AtomicBool = AtomicBool::new(false);
    static TEAM: AtomicBool = AtomicBool::new(false);
    let Some(players) = read_or_warn("ServerHost::players", &PLAYERS, || {
        host.players().server_players()
    }) else {
        return BTreeMap::new();
    };
    let mut facts: Vec<(PlayerRef, FacadeVisibility)> = players
        .into_iter()
        .filter_map(|player| {
            let body = read_or_warn("PlayerRef::body", &BODY, || {
                crate::sunrise_compat::player_entity(player, host)
            })
            .flatten()?;
            let spectator = read_or_warn("PlayerRef::is_spectator", &SPECTATOR, || {
                player.is_spectator(host)
            })
            .flatten();
            let invisible = read_or_warn("EntityRef::is_invisible", &INVISIBLE, || {
                body.is_invisible(host)
            })
            .flatten();
            let visibility = FacadeVisibility {
                spectator,
                invisible: settled_invisible(invisible, spectator),
                team: FacadeTeam::Unsettled,
            };
            Some((player, visibility))
        })
        .collect();
    // `holder_team` answers `None` for "no team" and for a board it cannot read alike. The visit
    // tells them apart.
    if facts.iter().any(|(_, v)| v.invisible == Some(true))
        && read_or_warn("ServerHost::visit_teams", &BOARD, || {
            host.visit_teams(&mut |_| ControlFlow::Break(())).is_ok()
        }) == Some(true)
    {
        for (player, visibility) in &mut facts {
            visibility.team = read_or_warn("ServerHost::holder_team", &TEAM, || {
                player_team(host, *player)
            })
            .flatten()
            .unwrap_or_default();
        }
    }
    facts
        .into_iter()
        .map(|(player, visibility)| (player.uuid(), visibility))
        .collect()
}

/// `Entity.isInvisible()` from Sunrise's read, or `None` when that does not settle it.
///
/// 26.3's `ServerPlayer.updateInvisibilityStatus` sets the flag of every spectator, with no
/// effect. Sunrise's contract gives a player's read as the invisibility effect, so its `false`
/// for a spectator, or for someone who may be one, is not proof of a clear flag.
fn settled_invisible(invisible: Option<bool>, spectator: Option<bool>) -> Option<bool> {
    match (invisible, spectator) {
        (Some(true), _) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

/// `Entity.getTeam()` of a player on a scoreboard that reads, or `None` when it is not settled.
/// The board keys a player by the name in their profile, and a [`ScoreHolder::Name`] always
/// resolves, so no team for that name is no team.
fn player_team(host: &dyn ServerHost, player: PlayerRef) -> Option<FacadeTeam> {
    let name = player.name(host).filter(|name| !name.is_empty())?;
    let Some(team) = host.holder_team(ScoreHolder::Name(name.to_owned())) else {
        return Some(FacadeTeam::NoTeam);
    };
    Some(FacadeTeam::On {
        name: team.name(host)?.to_owned(),
        sees_friendly_invisibles: team.see_friendly_invisibles(host)?,
    })
}

/// The play channels each online player's client announced, for `ServerPlayNetworking.canSend`,
/// by UUID; a player the reads do not settle is left out and the façade refuses.
///
/// Fabric API 6.4.3's `canSend` is `getAddon(handler).getSendableChannels().contains(type.id())`:
/// what this connection's client sent in `minecraft:register` (or `c:register`, which only
/// answers a server that asked; Sunrise never asks). Neither a server payload type nor a
/// receiver registered in this process is part of it. Sunrise keeps the same announcements
/// (`player_announced_channels`).
pub(crate) fn client_channels(host: &dyn ServerHost) -> BTreeMap<u128, BTreeSet<String>> {
    static PLAYERS: AtomicBool = AtomicBool::new(false);
    static CONNECTION: AtomicBool = AtomicBool::new(false);
    static ANNOUNCED: AtomicBool = AtomicBool::new(false);
    let Some(players) = read_or_warn("ServerHost::players", &PLAYERS, || {
        host.players().server_players()
    }) else {
        return BTreeMap::new();
    };
    players
        .into_iter()
        .filter_map(|player| {
            let peer = read_or_warn("PlayerRef::connection_type", &CONNECTION, || {
                player.connection_type(host)
            })
            .flatten()?;
            let announced = read_or_warn("PlayerRef::announced_channels", &ANNOUNCED, || {
                player.announced_channels(host)
            })
            .flatten()?;
            Some((player.uuid(), settled_channels(peer, &announced)?))
        })
        .collect()
}

/// The play channels an announcement list proves, or `None` when it proves none either way.
///
/// Only a Sunrise peer's empty list is exact. A connection type also proves there is a connection
/// behind the list: an acting player with none reads as an empty one. The list cannot settle
/// more, because it carries configuration announcements into play (Fabric keeps the phases
/// apart), and because another client's entries may have been dropped for length or past 128.
fn settled_channels(
    peer: mod_api::ConnectionType,
    announced: &[String],
) -> Option<BTreeSet<String>> {
    (matches!(peer, mod_api::ConnectionType::Sunrise) && announced.is_empty()).then(BTreeSet::new)
}

/// Runs one host read, turning a panic into `None`. The first panic of the read named `read`
/// (one `warned` flag per read) is logged with its message; later ones aren't, since a host that
/// lacks the read panics at every firing.
pub(crate) fn read_or_warn<T>(
    read: &str,
    warned: &AtomicBool,
    body: impl FnOnce() -> T,
) -> Option<T> {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => Some(value),
        Err(payload) => {
            if !warned.swap(true, Ordering::Relaxed) {
                let message = payload
                    .downcast_ref::<&str>()
                    .map(|m| (*m).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "a non-text panic".to_owned());
                log::warn!(
                    "{}: host read panicked: {read}: {message} (the façade refuses what it \
                     answers for the players it drops, counted; later panics of this read aren't logged)",
                    crate::LOG
                );
            }
            None
        }
    }
}

/// Sunrise's `PlayerAbilities` by 26.3's `Abilities` field names: `may_fly` is `mayfly`,
/// `fly_speed` is `flyingSpeed` and `walk_speed` is `walkingSpeed`; the speeds stay `f32`.
fn abilities_fact(a: mod_api::PlayerAbilities) -> FacadeAbilities {
    FacadeAbilities {
        invulnerable: a.invulnerable,
        flying: a.flying,
        mayfly: a.may_fly,
        instabuild: a.instabuild,
        may_build: a.may_build,
        flying_speed: a.fly_speed,
        walking_speed: a.walk_speed,
    }
}

/// Every game rule the world has now, by vanilla's id without the namespace
/// (`keep_inventory`), as the façade keys them. Empty when no level is open
/// (at `server_about_to_start`) or the host cannot read one, so
/// `getGameRules()` refuses instead of answering defaults.
pub(crate) fn game_rules(host: &dyn ServerHost) -> BTreeMap<String, GameRuleValue> {
    crate::server_levels(host)
        .into_iter()
        .find_map(|level| {
            // The visit lends each rule; a refused read (stale level, no backend) lists none.
            let mut rules = Vec::new();
            level
                .visit_game_rules(host, &mut |id, value| {
                    rules.push((id.to_owned(), value));
                    std::ops::ControlFlow::Continue(())
                })
                .ok()
                .map(|_| rules)
        })
        .map(rule_facts)
        .unwrap_or_default()
}

/// The host's `(minecraft:id, value)` list as the façade keys it. A rule
/// outside the `minecraft` namespace (a native mod's) is left out: no
/// `GameRules` field names it.
pub(crate) fn rule_facts(
    rules: Vec<(String, mod_api::GameRuleValue)>,
) -> BTreeMap<String, GameRuleValue> {
    rules
        .into_iter()
        .filter_map(|(id, value)| {
            let id = id.strip_prefix("minecraft:")?.to_owned();
            let value = match value {
                mod_api::GameRuleValue::Bool(value) => GameRuleValue::Bool(value),
                mod_api::GameRuleValue::Int(value) => GameRuleValue::Int(value),
                // A value kind this runtime does not know: left out, so its
                // read refuses.
                _ => return None,
            };
            Some((id, value))
        })
        .collect()
}

/// One log line's worth of what the façade can answer: the world folder (or
/// that the host gave none yet) and each listed registry's size.
pub(crate) fn describe(facts: &ServerFacts) -> String {
    let registries: Vec<String> = facts
        .registries
        .iter()
        .map(|(id, entries)| format!("{id} {}", entries.len()))
        .collect();
    format!(
        "world folder {}, {} game rules, registries [{}]",
        facts.world_dir.as_deref().unwrap_or("unknown"),
        facts.game_rules.len(),
        registries.join(", ")
    )
}

/// The world folder as the façade spells it: under the virtual game folder
/// when it is inside the instance folder, else by its own name there.
/// `None` for a folder with no name or with a part that is not UTF-8.
pub(crate) fn virtual_world_dir(instance: &Path, world: &Path) -> Option<String> {
    let relative = world.strip_prefix(instance).ok().filter(|r| {
        r.components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
            && r.components().next().is_some()
    });
    let parts: Vec<&str> = match relative {
        Some(relative) => relative
            .components()
            .map(|part| part.as_os_str().to_str())
            .collect::<Option<_>>()?,
        None => vec![world.file_name()?.to_str()?],
    };
    Some(format!("{GAME_DIR}/{}", parts.join("/")))
}

/// A data-pack registry's ids in the order vanilla registers them:
/// `RegistryDataLoader` lists `<namespace>:<registry>/<path>.json` files and
/// registers them sorted by `Identifier.compareTo`, which compares the path
/// first and the namespace second. The `.json` suffix takes part in that
/// comparison (`a-b.json` sorts before `a.json`).
pub(crate) fn data_pack_registration_order(mut ids: Vec<String>) -> Vec<String> {
    ids.sort_by_cached_key(|id| {
        let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
        (format!("{path}.json"), namespace.to_owned())
    });
    ids
}

/// One mod-API stack as the façade carries it, from its item and count. `None` when the host
/// cannot name the item: no `FacadeStack` can stand for it.
fn facade_stack(host: &dyn Host, item: ItemKey, count: u32) -> Option<FacadeStack> {
    Some(FacadeStack {
        item: item.id(host)?.to_owned(),
        count: i32::try_from(count).unwrap_or(i32::MAX),
    })
}

/// What `player` holds and their game mode, for a use-item or use-entity
/// firing: the clicked hand is the hook's own stack (what `getItemInHand(hand)`
/// answers at `UseItemCallback`/`UseEntityCallback` time; `None` is an empty
/// hand), the other hand is read from the host. `None` when the host cannot
/// name the player's living entity, so the reads refuse.
pub(crate) fn held_items(
    host: &dyn ServerHost,
    player: PlayerRef,
    clicked: Hand,
    stack: Option<&ItemStack>,
) -> Option<HeldItems> {
    let living = host.living(crate::sunrise_compat::player_entity(player, host)?)?;
    let other = match clicked {
        Hand::Main => Hand::Off,
        _ => Hand::Main,
    };
    // The handle was just resolved, so `None` here is an empty hand. A stack whose item the host
    // cannot name refuses the reads as a whole: `None` in a hand would claim it is empty.
    let other_stack = match living.with_hand_item(host, other, |stack| {
        facade_stack(host, stack.item(), stack.count())
    }) {
        None => None,
        Some(stack) => Some(stack?),
    };
    let clicked_stack = match stack {
        None => None,
        Some(stack) => Some(facade_stack(host, stack.item(), stack.count())?),
    };
    let (main_hand, off_hand) = match clicked {
        Hand::Main => (clicked_stack, other_stack),
        _ => (other_stack, clicked_stack),
    };
    Some(HeldItems {
        main_hand,
        off_hand,
        creative: player.is_creative(host),
    })
}

/// Vanilla's off-hand number in `Inventory.getItem`, as `PlayerRef::with_inventory` counts.
const OFF_HAND_SLOT: u32 = 40;

/// Both hands of the player `uuid` as a block click starts: the selected hotbar slot and the off
/// hand of their live inventory, which is where `getMainHandItem()` and `getOffhandItem()` read.
/// The inventory view reports an unreadable slot and an empty slot alike. Only the hand
/// checked against `click.stack` can be reported empty. The runtime uses the same click’s
/// `off_hand` flag to refuse the other hand when its slot gave no stack.
///
/// `None`, which refuses both reads: no such player online, an inventory or selected slot the
/// host does not give, an item it cannot name, or a clicked hand that no longer holds the
/// `stack` the click came with. Best-effort, as in [`player_abilities`].
pub(crate) fn clicked_hands(
    host: &dyn ServerHost,
    uuid: u128,
    clicked: Hand,
    stack: Option<&ItemStack>,
) -> Option<HeldItems> {
    static HANDS: AtomicBool = AtomicBool::new(false);
    read_or_warn("PlayerRef::with_inventory", &HANDS, || {
        let player = host.player(uuid)?;
        let selected = u32::try_from(player.selected_slot(host)?).ok()?;
        if selected >= 9 {
            return None;
        }
        let (main_hand, off_hand) = player
            .with_inventory(host, |view| {
                let hand = |slot: u32| match view.get(slot) {
                    None => Some(None),
                    Some(stack) => facade_stack(host, stack.item(), stack.count()).map(Some),
                };
                Some((hand(selected)?, hand(OFF_HAND_SLOT)?))
            })
            .flatten()?;
        let came_with = match stack {
            None => None,
            Some(stack) => Some(facade_stack(host, stack.item(), stack.count())?),
        };
        let now = match clicked {
            Hand::Main => &main_hand,
            _ => &off_hand,
        };
        (*now == came_with).then_some(HeldItems {
            main_hand,
            off_hand,
            // Not read for a block click, so `isCreative()` stays refused there.
            creative: None,
        })
    })
    .flatten()
}

/// Every item tag the live server binds as a block click starts, and whether it holds the item in
/// the `clicked` hand. `held` is what [`clicked_hands`] answered for the same click: it has checked
/// `stack` against the live inventory, so the item is taken from `stack` and no slot is read again.
///
/// `None`, which refuses the tag reads alone: a click whose hands were refused, an empty clicked
/// hand, or a host that does not give the tags' names or the item's own. It is read again at each
/// click, so no answer outlives a data reload. Best-effort, as in [`player_abilities`].
pub(crate) fn clicked_item_tags(
    host: &dyn ServerHost,
    held: Option<&HeldItems>,
    clicked: Hand,
    stack: Option<&ItemStack>,
) -> Option<Arc<BTreeMap<String, bool>>> {
    static TAGS: AtomicBool = AtomicBool::new(false);
    clicked_stack(held, clicked)?;
    let item = stack?.item();
    read_or_warn("Tags::item_tags", &TAGS, || {
        let tags = host.tags();
        bound_item_tags(tags.item_tag_names(), tags.item_tags(item))
    })
    .flatten()
    .map(Arc::new)
}

/// What the `clicked` hand of `held` has, never the other hand's stack. `None` for an empty hand
/// and for a click whose hands were refused.
fn clicked_stack(held: Option<&HeldItems>, clicked: Hand) -> Option<&FacadeStack> {
    let held = held?;
    match clicked {
        Hand::Main => held.main_hand.as_ref(),
        _ => held.off_hand.as_ref(),
    }
}

/// [`clicked_item_tags`] of the `bound` tags and those `holding` the item. Only a bound tag is
/// listed: the façade must tell one the item is outside from one that is not bound.
fn bound_item_tags(
    bound: Option<Vec<mod_api::Identifier>>,
    holding: Option<Vec<mod_api::Identifier>>,
) -> Option<BTreeMap<String, bool>> {
    let mut rows: BTreeMap<_, _> = bound?
        .into_iter()
        .map(|name| (name.to_string(), false))
        .collect();
    for name in holding? {
        // A tag missing from the list of bound names contradicts the membership read.
        *rows.get_mut(&name.to_string())? = true;
    }
    Some(rows)
}

/// The main hand of the player `uuid` as their attack starts: the selected hotbar slot of their live
/// inventory. The hook names no stack to check it against, so a slot that gives none, empty or
/// unreadable, is `None`, which refuses the read. So does an item the host cannot name. The off hand
/// and the game mode are not read. Best-effort, as in [`player_abilities`].
pub(crate) fn attacking_hand(host: &dyn ServerHost, uuid: u128) -> Option<HeldItems> {
    static HAND: AtomicBool = AtomicBool::new(false);
    read_or_warn("PlayerRef::with_inventory", &HAND, || {
        let player = host.player(uuid)?;
        let selected = u32::try_from(player.selected_slot(host)?).ok()?;
        if selected >= 9 {
            return None;
        }
        let main_hand = player
            .with_inventory(host, |view| {
                let stack = view.get(selected)?;
                facade_stack(host, stack.item(), stack.count())
            })
            .flatten()?;
        Some(HeldItems {
            main_hand: Some(main_hand),
            off_hand: None,
            creative: None,
        })
    })
    .flatten()
}

/// What the player `uuid` breaks a block with: the stack in the selected hotbar slot of their live
/// inventory. As at an attack ([`attacking_hand`]), a slot that gives none, empty or unreadable, is
/// `None`, which refuses the read. Of the stack's further facts, one the host does not give is left
/// out and refuses alone. Best-effort, as in [`player_abilities`].
pub(crate) fn breaking_hand(host: &dyn ServerHost, uuid: u128) -> Option<BreakHand> {
    static HAND: AtomicBool = AtomicBool::new(false);
    static TAGS: AtomicBool = AtomicBool::new(false);
    static DURABILITY: AtomicBool = AtomicBool::new(false);
    static TOOL: AtomicBool = AtomicBool::new(false);
    let (held, stack) = read_or_warn("PlayerRef::with_inventory", &HAND, || {
        let player = host.player(uuid)?;
        let selected = u32::try_from(player.selected_slot(host)?).ok()?;
        if selected >= 9 {
            return None;
        }
        let held = player
            .with_inventory(host, |view| view.get(selected)?.project())
            .flatten()?;
        let stack = facade_stack(host, held.item(), held.count())?;
        Some((held, stack))
    })
    .flatten()?;
    let tags = read_or_warn("Tags::item_tags", &TAGS, || {
        let tags = host.tags().item_tags(held.item())?;
        Some(tags.iter().map(ToString::to_string).collect())
    })
    .flatten();
    let durability = read_or_warn("ItemsHost::item_default_component", &DURABILITY, || {
        durability(host, &held)
    })
    .unwrap_or_default();
    let cuts_oak_log = read_or_warn("BlockStates::is_correct_tool_for_drops", &TOOL, || {
        let states = host.block_states();
        let oak = states
            .default_state(states.key("minecraft:oak_log")?)
            .ok()?;
        states.is_correct_tool_for_drops(&held, oak)
    })
    .flatten();
    Some(BreakHand {
        stack,
        tags,
        durability,
        cuts_oak_log,
    })
}

/// `ItemStack.isDamageableItem()` of `stack`, with its maximum and stored damage: the stack's own
/// component patch over its item's defaults. A value that is no plain number is unknown.
fn durability(host: &dyn ServerHost, stack: &ItemStack) -> Durability {
    let component = |id: &str| -> Option<Tag> {
        if let Some(patch) = stack.components().map(|components| components.as_nbt()) {
            if patch.contains_key(&format!("!{id}").as_str().into()) {
                return None;
            }
            if let Some(value) = patch.get(&id.into()) {
                return Some(value.clone());
            }
        }
        host.item_default_component(stack.item(), id)
    };
    let max = component("minecraft:max_damage");
    // Damage is carried apart from the patch, which only says that it was removed.
    let damage = match stack.damage_component() {
        Some(damage) => i32::try_from(damage).ok().map(Tag::Int),
        None => component("minecraft:damage"),
    };
    if stack.damage_component().is_some() && damage.is_none() {
        return Durability::Unknown;
    }
    match (max, damage) {
        (None, _) | (_, None) => Durability::None,
        _ if component("minecraft:unbreakable").is_some() => Durability::None,
        (Some(Tag::Int(max)), Some(Tag::Int(damage))) => Durability::Worn { max, damage },
        _ => Durability::Unknown,
    }
}

/// Pose of the server player's body at the start of this break.
pub(crate) fn player_crouching(host: &dyn ServerHost, uuid: u128) -> Option<bool> {
    static CROUCH: AtomicBool = AtomicBool::new(false);
    read_or_warn("EntityRef::is_crouching", &CROUCH, || {
        crate::sunrise_compat::player_entity(host.player(uuid)?, host)?.is_crouching(host)
    })
    .flatten()
}

/// The most tags `Entity.addTag` lets an entity hold, and the longest `Tags` list it loads.
const MAX_TAGS: usize = 1024;

/// `Entity.entityTags()` of the server player's body at the start of this break: Sunrise's own
/// saved tags, which `/tag` writes. `None`, which refuses the read (counted), for a player who is
/// not online, tags the host does not give, a tag Rust cannot spell (an unpaired surrogate) and a
/// longer list than vanilla would load. Best-effort, as in [`player_abilities`].
pub(crate) fn player_tags(host: &dyn ServerHost, uuid: u128) -> Option<BTreeSet<String>> {
    static TAGS: AtomicBool = AtomicBool::new(false);
    read_or_warn("EntityRef::tags", &TAGS, || {
        let body = crate::sunrise_compat::player_entity(host.player(uuid)?, host)?;
        let tags = body.tags(host)?;
        if tags.iter_utf16().count() > MAX_TAGS {
            return None;
        }
        tags.iter_utf16()
            .map(|tag| String::from_utf16(tag).ok())
            .collect()
    })
    .flatten()
}

/// Every block tag the live server binds as a break of `block` starts, and whether it holds the
/// block. `None`, which refuses every read (counted), when the host does not give the tags' names
/// or one of the answers. It is read again at each break, so no answer outlives a data reload.
/// Best-effort, as in [`player_abilities`].
pub(crate) fn broken_block_tags(
    host: &dyn ServerHost,
    block: BlockKey,
) -> Option<Arc<BTreeMap<String, bool>>> {
    static TAGS: AtomicBool = AtomicBool::new(false);
    read_or_warn("Tags::block_in_tag", &TAGS, || {
        bound_block_tags(host.tags(), block)
    })
    .flatten()
    .map(Arc::new)
}

/// [`broken_block_tags`] of one tag service. `Tags::block_in_tag` says false for a tag that is not
/// bound, so only the bound names are asked: the façade must tell those two apart.
fn bound_block_tags(tags: &dyn Tags, block: BlockKey) -> Option<BTreeMap<String, bool>> {
    let registry = mod_api::Identifier::parse("minecraft:block").ok()?;
    tags.registry_tag_names(&registry)?
        .iter()
        .map(|name| {
            let held = tags.block_in_tag(block, tags.key(name)?.typed())?;
            Some((name.to_string(), held))
        })
        .collect()
}

/// `Player.isCreative()` of the player `uuid` as a block break starts, from the server player's own
/// game mode. `None`, which refuses the read (counted), for a player who is not online or whose
/// mode the host does not give. Best-effort, as in [`player_abilities`].
pub(crate) fn player_creative(host: &dyn ServerHost, uuid: u128) -> Option<bool> {
    static CREATIVE: AtomicBool = AtomicBool::new(false);
    read_or_warn("PlayerRef::is_creative", &CREATIVE, || {
        host.player(uuid)?.is_creative(host)
    })
    .flatten()
}

/// The block and the entity interaction range of the player `uuid`, as their own attribute map
/// gives them now: `LivingRef::attribute_value` is `AttributeMap.getValue` and `attribute_base`
/// `getBaseValue`. A number the host does not give leaves its range out, so the façade refuses it
/// (counted). Best-effort, as in [`player_abilities`].
pub(crate) fn interaction_ranges(
    host: &dyn ServerHost,
    uuid: u128,
) -> (Option<FacadeRange>, Option<FacadeRange>) {
    static LIVING: AtomicBool = AtomicBool::new(false);
    static RANGES: AtomicBool = AtomicBool::new(false);
    let living = read_or_warn("Host::living", &LIVING, || {
        let player = host.player(uuid)?;
        host.living(crate::sunrise_compat::player_entity(player, host)?)
    })
    .flatten();
    let range = |attribute: &str| {
        let living = living?;
        read_or_warn("LivingRef::attribute_value", &RANGES, || {
            range_fact(
                living.attribute_value(host, attribute),
                living.attribute_base(host, attribute),
            )
        })
        .flatten()
    };
    (
        range("minecraft:block_interaction_range"),
        range("minecraft:entity_interaction_range"),
    )
}

/// Whether an entity of the type `kind` is an `ItemFrame`: the two vanilla types whose attack
/// `runtime/facade_frame.rs` models.
fn is_item_frame(kind: &str) -> bool {
    matches!(kind, "minecraft:item_frame" | "minecraft:glow_item_frame")
}

/// The entity `entity` as an attack on it starts, when it is an item frame. Sunrise keeps both
/// types in one list with the same fields, so every read is the same for a glow one. A fact the
/// host does not give stays unsettled, and the façade refuses its read (counted). Best-effort, as
/// in [`player_abilities`]. The game's own save of an entity gives it a UUID if it has none yet.
pub(crate) fn attacked_frame(
    host: &mut dyn ServerHost,
    entity: i32,
    kind: &str,
) -> Option<FacadeFrame> {
    static ENTITY: AtomicBool = AtomicBool::new(false);
    static NBT: AtomicBool = AtomicBool::new(false);
    static NO_GRAVITY: AtomicBool = AtomicBool::new(false);
    static INVISIBLE: AtomicBool = AtomicBool::new(false);
    static PERMANENT: AtomicBool = AtomicBool::new(false);
    static TIME: AtomicBool = AtomicBool::new(false);
    if !is_item_frame(kind) {
        return None;
    }
    let id = crate::sound::sound_entity_id(entity)?;
    let frame = read_or_warn("Host::entity", &ENTITY, || host.entity(id)).flatten()?;
    let saved = read_or_warn("EntityRef::nbt", &NBT, || frame.nbt(&mut *host))
        .flatten()
        .map(mod_api::Tag::Compound);
    let host: &dyn ServerHost = host;
    let permanent = read_or_warn("EntityRef::permanently_invulnerable", &PERMANENT, || {
        frame.permanently_invulnerable(host)
    })
    .flatten();
    let time = read_or_warn("EntityRef::invulnerable_time", &TIME, || {
        frame.invulnerable_time(host)
    })
    .flatten()
    .or_else(|| saved_invulnerable_time(saved.as_ref()?));
    Some(FacadeFrame {
        item: saved.as_ref().and_then(saved_frame_item),
        no_gravity: read_or_warn("EntityRef::no_gravity", &NO_GRAVITY, || {
            frame.no_gravity(host)
        })
        .flatten(),
        invisible: read_or_warn("EntityRef::is_invisible", &INVISIBLE, || {
            frame.is_invisible(host)
        })
        .flatten(),
        invulnerable: invulnerable_fact(permanent, time),
        // Settled where the listeners run (`frame_write::Target`).
        writable: false,
    })
}

/// `Item` of a saved item frame. `ItemFrame.addAdditionalSaveData` leaves it out when the frame is
/// empty (`Some(None)`). `None` for a tag that is no stack.
fn saved_frame_item(saved: &mod_api::Tag) -> Option<Option<FacadeStack>> {
    let Some(item) = saved.get("Item") else {
        return Some(None);
    };
    let Some(mod_api::Tag::String(id)) = item.get("id") else {
        return None;
    };
    let count = match item.get("count") {
        // `ItemStack`'s codec reads a missing count as 1.
        None => 1,
        Some(mod_api::Tag::Int(count)) if *count > 0 => *count,
        Some(_) => return None,
    };
    let item = mod_api::Identifier::parse(&id.to_string().ok()?).ok()?;
    Some(Some(FacadeStack {
        item: item.to_string(),
        count,
    }))
}

/// `Entity.invulnerableTime` as saved: `saveWithoutId` writes it only above 0.
fn saved_invulnerable_time(saved: &mod_api::Tag) -> Option<i32> {
    match saved.get("invulnerable_time") {
        None => Some(0),
        Some(mod_api::Tag::Int(time)) => Some(*time),
        Some(_) => None,
    }
}

/// `Entity.isInvulnerable()`: the permanent flag, or time left. One that holds settles it alone.
fn invulnerable_fact(permanent: Option<bool>, time: Option<i32>) -> Option<bool> {
    match (permanent, time.map(|time| time > 0)) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

/// One range from the host's two reads. Both or neither: a listener divides one by the other.
fn range_fact(value: Option<f64>, base: Option<f64>) -> Option<FacadeRange> {
    let (value, base) = (value?, base?);
    (value.is_finite() && base.is_finite()).then_some(FacadeRange { value, base })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A server that binds `bound`, and answers no other tag's membership but with a false.
    struct BlockTagService {
        fake: mod_api::testing::FakeHost,
        bound: Option<Vec<&'static str>>,
        holding: Vec<&'static str>,
        unmapped: Option<&'static str>,
    }

    impl Tags for BlockTagService {
        fn key(&self, id: &mod_api::Identifier) -> Option<mod_api::TagKey> {
            Tags::key(&self.fake.registries, id)
        }
        fn registry_tag_names(
            &self,
            registry: &mod_api::Identifier,
        ) -> Option<Vec<mod_api::Identifier>> {
            assert_eq!(registry.to_string(), "minecraft:block");
            let id = |name: &&str| mod_api::Identifier::parse(name).unwrap();
            Some(self.bound.as_ref()?.iter().map(id).collect())
        }
        fn block_in_tag(&self, _: BlockKey, tag: mod_api::TagKey<BlockKey>) -> Option<bool> {
            let is = |id: &str| {
                let id = mod_api::Identifier::parse(id).unwrap();
                self.key(&id).unwrap() == tag.untyped()
            };
            if self.unmapped.is_some_and(is) {
                return None;
            }
            Some(self.holding.iter().any(|id| is(id)))
        }
    }

    /// A bound tag is told whether it holds the block or not, an unbound one is left out, and one
    /// answer the host does not have leaves nothing to read.
    #[test]
    fn a_broken_blocks_tags_are_the_bound_ones_as_they_stand() {
        const PREVENT: &str = "lootr:prevent_break";
        const ENABLE: &str = "lootr:enable_break";
        let block = mod_api::__private::parts_installation::block_key(0);
        let mut tags = BlockTagService {
            fake: mod_api::testing::FakeHost::new(),
            bound: Some(vec![PREVENT, ENABLE]),
            holding: vec![PREVENT],
            unmapped: None,
        };
        let read = |tags: &BlockTagService| bound_block_tags(tags, block);
        let expected = |rows: &[(&str, bool)]| {
            let rows = rows.iter().map(|(tag, held)| ((*tag).to_owned(), *held));
            Some(rows.collect::<BTreeMap<_, _>>())
        };
        assert_eq!(read(&tags), expected(&[(PREVENT, true), (ENABLE, false)]));

        // After a reload that empties the one and drops the other.
        tags.holding.clear();
        tags.bound = Some(vec![PREVENT]);
        assert_eq!(read(&tags), expected(&[(PREVENT, false)]));

        tags.unmapped = Some(PREVENT);
        assert_eq!(read(&tags), None);
        tags.unmapped = None;
        tags.bound = None;
        assert_eq!(read(&tags), None);
    }

    fn tag_names(names: &[&str]) -> Option<Vec<mod_api::Identifier>> {
        let id = |name: &&str| mod_api::Identifier::parse(name).unwrap();
        Some(names.iter().map(id).collect())
    }

    /// Each click's rows are the tags bound then: a reload that moves the item or drops a tag shows
    /// at the next one, and an unbound tag is left out, not false.
    #[test]
    fn a_clicked_items_tags_are_the_bound_ones_as_they_stand() {
        const FIRST: &str = "example:first";
        const SECOND: &str = "example:second";
        let expected = |rows: &[(&str, bool)]| {
            let rows = rows.iter().map(|(tag, held)| ((*tag).to_owned(), *held));
            Some(rows.collect::<BTreeMap<_, _>>())
        };
        let read = |bound: &[&str], holding: &[&str]| {
            bound_item_tags(tag_names(bound), tag_names(holding))
        };
        assert_eq!(
            read(&[FIRST, SECOND], &[FIRST]),
            expected(&[(FIRST, true), (SECOND, false)])
        );
        assert_eq!(
            read(&[FIRST, SECOND], &[SECOND]),
            expected(&[(FIRST, false), (SECOND, true)])
        );
        assert_eq!(read(&[FIRST], &[]), expected(&[(FIRST, false)]));
        // Read, and nothing is bound: a map with no rows, which is not an unread one.
        assert_eq!(read(&[], &[]), expected(&[]));
    }

    /// Either list missing leaves nothing to read, never a map of false answers.
    #[test]
    fn a_clicked_items_tags_need_both_of_the_hosts_lists() {
        let some = || tag_names(&["example:first"]);
        assert_eq!(bound_item_tags(None, some()), None);
        assert_eq!(bound_item_tags(some(), None), None);
        assert_eq!(bound_item_tags(None, None), None);
        assert_eq!(bound_item_tags(tag_names(&[]), some()), None);
    }

    /// Only the clicked hand's stack lets its tags be read: an empty one is not answered from the
    /// other hand, and a click whose stack the hand no longer holds has no hands (`clicked_hands`).
    #[test]
    fn only_a_validated_clicked_stack_has_tags_to_read() {
        let stack = FacadeStack {
            item: "minecraft:stick".to_owned(),
            count: 1,
        };
        let main = HeldItems {
            main_hand: Some(stack.clone()),
            ..HeldItems::default()
        };
        let off = HeldItems {
            off_hand: Some(stack.clone()),
            ..HeldItems::default()
        };
        assert_eq!(clicked_stack(Some(&main), Hand::Main), Some(&stack));
        assert_eq!(clicked_stack(Some(&main), Hand::Off), None);
        assert_eq!(clicked_stack(Some(&off), Hand::Off), Some(&stack));
        assert_eq!(clicked_stack(Some(&off), Hand::Main), None);
        assert_eq!(clicked_stack(None, Hand::Main), None);
        assert_eq!(clicked_stack(None, Hand::Off), None);
    }

    /// A mod's own frame, or another hanging entity, has no facts to read.
    #[test]
    fn only_the_two_vanilla_frames_are_item_frames() {
        assert!(is_item_frame("minecraft:item_frame"));
        assert!(is_item_frame("minecraft:glow_item_frame"));
        for other in ["minecraft:painting", "demo:glow_item_frame", ""] {
            assert!(!is_item_frame(other), "{other}");
        }
    }

    #[test]
    fn a_range_needs_both_of_the_hosts_numbers() {
        let both = range_fact(Some(7.25), Some(4.5));
        assert_eq!(
            both,
            Some(FacadeRange {
                value: 7.25,
                base: 4.5
            })
        );
        for (value, base) in [
            (None, Some(4.5)),
            (Some(4.5), None),
            (Some(f64::NAN), Some(4.5)),
            (Some(4.5), Some(f64::INFINITY)),
        ] {
            assert_eq!(range_fact(value, base), None, "{value:?} {base:?}");
        }
    }

    #[test]
    fn a_saved_frame_gives_its_item_or_says_it_is_empty() {
        use mod_api::Tag;
        let compound = |entries: Vec<(&str, Tag)>| Tag::compound(entries);
        let frame = |item: Tag| compound(vec![("Item", item)]);
        let id = |id: &str| ("id", Tag::String(id.into()));
        let map = |count| {
            Some(Some(FacadeStack {
                item: "minecraft:map".into(),
                count,
            }))
        };
        assert_eq!(saved_frame_item(&compound(vec![])), Some(None));
        for (item, expected) in [
            (vec![id("minecraft:map"), ("count", Tag::Int(1))], map(1)),
            (vec![id("map")], map(1)),
            // None of these is a stack the façade may call empty.
            (vec![], None),
            (vec![id("not an id")], None),
            (vec![("id", Tag::Int(3))], None),
            (vec![id("minecraft:map"), ("count", Tag::Int(0))], None),
            (vec![id("minecraft:map"), ("count", Tag::Byte(1))], None),
        ] {
            let saved = frame(compound(item));
            assert_eq!(saved_frame_item(&saved), expected, "{saved:?}");
        }
        assert_eq!(saved_frame_item(&frame(Tag::Int(1))), None);
    }

    #[test]
    fn invulnerability_needs_both_facts_to_be_false() {
        use mod_api::Tag;
        for (permanent, time, expected) in [
            (Some(true), None, Some(true)),
            (None, Some(5), Some(true)),
            (Some(false), Some(5), Some(true)),
            (Some(false), Some(0), Some(false)),
            (Some(false), None, None),
            (None, Some(0), None),
            (None, None, None),
        ] {
            let fact = invulnerable_fact(permanent, time);
            assert_eq!(fact, expected, "{permanent:?} {time:?}");
        }
        let saved = |entries: Vec<(&str, Tag)>| saved_invulnerable_time(&Tag::compound(entries));
        assert_eq!(saved(vec![]), Some(0));
        assert_eq!(saved(vec![("invulnerable_time", Tag::Int(7))]), Some(7));
        assert_eq!(saved(vec![("invulnerable_time", Tag::Byte(7))]), None);
    }

    /// An integrated world sits in `saves/` and a dedicated one beside the
    /// server, both under the game folder; a world outside the instance keeps
    /// its own name there.
    #[test]
    fn the_world_folder_is_spelled_under_the_virtual_game_folder() {
        let instance = PathBuf::from("/home/a/.horizon");
        assert_eq!(
            virtual_world_dir(&instance, &instance.join("saves").join("New World")).as_deref(),
            Some("/horizon/game/saves/New World")
        );
        assert_eq!(WORLDS_DIR, format!("{GAME_DIR}/saves"));
        assert_eq!(
            virtual_world_dir(&instance, &instance.join("world")).as_deref(),
            Some("/horizon/game/world")
        );
        assert_eq!(
            virtual_world_dir(&instance, Path::new("/srv/worlds/survival")).as_deref(),
            Some("/horizon/game/survival")
        );
    }

    /// The host names rules `minecraft:<id>`; the façade keys vanilla's by
    /// the bare id, and a native mod's own rule is no `GameRules` field.
    #[test]
    fn host_rules_are_keyed_by_their_vanilla_id() {
        let rules = rule_facts(vec![
            (
                "minecraft:keep_inventory".into(),
                mod_api::GameRuleValue::Bool(true),
            ),
            (
                "minecraft:random_tick_speed".into(),
                mod_api::GameRuleValue::Int(7),
            ),
            ("example:active".into(), mod_api::GameRuleValue::Bool(true)),
        ]);
        assert_eq!(
            rules,
            BTreeMap::from([
                ("keep_inventory".to_owned(), GameRuleValue::Bool(true)),
                ("random_tick_speed".to_owned(), GameRuleValue::Int(7)),
            ])
        );
    }

    /// Only what the reads prove is an answer. A dedicated server's ordinary player and a LAN
    /// guest stay unknown: "no entry" and "an entry at level 0" read the same.
    #[test]
    fn an_operator_is_settled_only_by_an_owner_or_a_list_level() {
        // The owner, with commands allowed and without.
        assert_eq!(settled_operator(true, true, 4), Some(true));
        assert_eq!(settled_operator(true, true, 0), Some(false));
        // A guest: level 2 is what every guest has while guests may use commands.
        for (level, expected) in [
            (0, None),
            (1, Some(true)),
            (2, None),
            (3, Some(true)),
            (4, Some(true)),
        ] {
            assert_eq!(settled_operator(true, false, level), expected, "{level}");
        }
        // A dedicated server's levels come from its operator list alone.
        for (level, expected) in [(0, None), (1, Some(true)), (2, Some(true)), (4, Some(true))] {
            assert_eq!(settled_operator(false, false, level), expected, "{level}");
        }
    }

    /// Each of Sunrise's ability fields lands on the 26.3 field of the same meaning: every flag
    /// is set alone in turn, so a swapped pair fails, and the speeds keep their `f32` bits.
    #[test]
    fn abilities_keep_each_field_of_the_game_s_abilities() {
        // The built form is not `Copy`: each case builds its own.
        let none = || mod_api::__private::built::PlayerAbilities {
            invulnerable: false,
            flying: false,
            may_fly: false,
            instabuild: false,
            may_build: false,
            fly_speed: 0.05,
            walk_speed: 0.1,
        };
        let base = FacadeAbilities {
            flying_speed: 0.05,
            walking_speed: 0.1,
            ..FacadeAbilities::default()
        };
        assert_eq!(abilities_fact(none().into()), base);
        type Set = fn(&mut mod_api::__private::built::PlayerAbilities);
        type Get = fn(&FacadeAbilities) -> bool;
        let cases: [(Set, Get); 5] = [
            (|a| a.invulnerable = true, |f| f.invulnerable),
            (|a| a.flying = true, |f| f.flying),
            (|a| a.may_fly = true, |f| f.mayfly),
            (|a| a.instabuild = true, |f| f.instabuild),
            (|a| a.may_build = true, |f| f.may_build),
        ];
        for (set, get) in cases {
            let mut one = none();
            set(&mut one);
            let fact = abilities_fact(one.into());
            assert!(get(&fact));
            let count = [
                fact.invulnerable,
                fact.flying,
                fact.mayfly,
                fact.instabuild,
                fact.may_build,
            ]
            .into_iter()
            .filter(|flag| *flag)
            .count();
            assert_eq!(count, 1);
        }
        let fast = mod_api::__private::built::PlayerAbilities {
            fly_speed: 0.2,
            walk_speed: 0.3,
            ..none()
        };
        let fact = abilities_fact(fast.into());
        assert_eq!(
            (fact.flying_speed.to_bits(), fact.walking_speed.to_bits()),
            (0.2f32.to_bits(), 0.3f32.to_bits())
        );
    }

    /// Only a Sunrise peer that announced nothing is settled. A listed channel may be a
    /// configuration one, and another client's empty list may have lost entries.
    #[test]
    fn only_a_sunrise_peer_s_empty_announcement_settles_its_channels() {
        use mod_api::ConnectionType::{Other, Sunrise};
        let listed = ["demo:sync".to_owned()];
        assert_eq!(settled_channels(Sunrise, &[]), Some(BTreeSet::new()));
        assert_eq!(settled_channels(Sunrise, &listed), None);
        assert_eq!(settled_channels(Other, &[]), None);
        assert_eq!(settled_channels(Other, &listed), None);
    }

    /// `RegistryDataLoader` sorts resource files by path, then namespace, with
    /// the `.json` suffix in the path: `a-b` (`'-'` sorts before `'.'`) comes
    /// before `a`, and a namespace only breaks a tie on the path.
    #[test]
    fn data_pack_entries_register_in_resource_file_order() {
        let ids = [
            "minecraft:a",
            "zz:a",
            "minecraft:a-b",
            "aa:b",
            "minecraft:a_b",
        ]
        .map(str::to_owned)
        .to_vec();
        assert_eq!(
            data_pack_registration_order(ids),
            [
                "minecraft:a-b",
                "minecraft:a",
                "zz:a",
                "minecraft:a_b",
                "aa:b"
            ]
        );
    }

    /// A panicking host read gives `None` and marks its read as warned, so only the first panic
    /// is logged; a read that returns gives its value and leaves the flag alone (wave 1220b
    /// review, P3-1).
    #[test]
    fn a_panicking_host_read_is_none_and_warns_once() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let warned = AtomicBool::new(false);
        assert_eq!(read_or_warn("test::ok", &warned, || 7), Some(7));
        assert!(!warned.load(Ordering::Relaxed));
        let none: Option<u8> = read_or_warn("test::panics", &warned, || panic!("not implemented"));
        assert_eq!(none, None);
        assert!(warned.load(Ordering::Relaxed));
        let again: Option<u8> = read_or_warn("test::panics", &warned, || panic!("not implemented"));
        assert_eq!(again, None);
    }
}

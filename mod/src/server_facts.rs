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
//! - **Abilities.** `PlayerRef::abilities` of every online player (Sunrise's `player_abilities`,
//!   the server player's own `Abilities`), read at each firing that has a server host, for
//!   `Player.getAbilities()` (`runtime/facade_abilities.rs`).
//! - **Game rules.** `level.game_rules(host)` of an open level: every rule
//!   the world has with its current value (rules are the server's, so any
//!   level reads the same ones). Read again when a level loads and whenever
//!   a rule changes (`game_rule_changed`), so `getGameRules().get(rule)`
//!   answers the value a `/gamerule` just set.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mod_api::{Hand, Host, ItemKey, ItemStack, PlayerRef, ServerHost};

use crate::runtime::events::{FacadeAbilities, FacadeStack, GameRuleValue, HeldItems, ServerFacts};

/// The interpreter's virtual game folder (`FabricLoader.getGameDir()`).
const GAME_DIR: &str = "/horizon/game";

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

/// Runs one host read, turning a panic into `None`. The first panic of the read named `read`
/// (one `warned` flag per read) is logged with its message; later ones aren't, since a host that
/// lacks the read panics at every firing.
fn read_or_warn<T>(read: &str, warned: &AtomicBool, body: impl FnOnce() -> T) -> Option<T> {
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
                    "{}: host read panicked: {read}: {message} (the façade refuses getAbilities \
                     for the players it drops, counted; later panics of this read aren't logged)",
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
    let living = host.living(player.entity())?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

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

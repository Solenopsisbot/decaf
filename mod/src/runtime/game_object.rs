//! Game objects (#156 P16): the one place that reads one.
//!
//! The game hands the runtime what it knows about its objects as snapshots
//! (`events::EventFacade`, `EventContext`: a player's UUID and name, a level's
//! dimension id, an entity's id and type) and the runtime has spelled each one
//! as marker text: `game/player/<uuid>`, `game/level/<dimension>`,
//! `block-pos/x,y,z`, `client/minecraft`... A `String` spelled the same way was
//! then that object, and the families' identity rules were the text's (two
//! absent players, `game/unknown/player`, were one object). P16 moves them to
//! handles, in steps (`hj-notes/p16-plan.md`):
//!
//! * **P16a (this layer):** the six kinds below, and one accessor every reader
//!   of a game object goes through: [`text`] answers a game handle's key, and
//!   (until P16 ends) the marker text every producer still answers. A handle's
//!   key is the marker it replaces, so a reader parses either alike. No
//!   producer changes, so no answer changes.
//! * **P16b–e:** the producers (server objects, value types, client objects,
//!   the game-hook tier) answer handles, each family with its vanilla 26.3
//!   identity, `equals`, `hashCode` and `toString` rules.
//! * **P17:** text is never a game object.
//!
//! The kinds, by vanilla's own identity rules (decompiled 26.3 server
//! sources), are below. The client families' rows are provisional until the
//! client classes are read (P16d).
//!
//! | kind | identity | families |
//! |---|---|---|
//! | [`HostKind::GameEntity`] | one per entity (`Entity.equals`/`hashCode` are by id) | `game/player/`, `game/entity/`, `game/original-player/`, `client/player` |
//! | [`HostKind::GameLevel`] | one per dimension | `game/level/`, `client/level` |
//! | [`HostKind::GameSingleton`] | one per name | `game/server`, `game/player-list`, `game/commands`, `game/rules/main`, `game/registries/…`, `game/saved-data/storage`, `game/world-border/<dim>`, `game/pack-source/BUILT_IN`, the client's services (`client/minecraft`, `client/gui`, `client/option/<name>`…) |
//! | [`HostKind::GameRegistryObject`] | one per registry entry | `game/item/`, `game/block/`, `game/block-family/`, `game/block-state/`, `game/registry/`, `game-rule/`, `client/item/`, `client/block/`, `client/mob-effect/`, `client/effect-holder/` |
//! | [`HostKind::GameValue`] | a value: `equals` by its fields, `==` per producer | `block-pos/`, `level-resource/`, `key-category/`, `client/style/`, `client/text-color/`, `client/vec3/`, `game/vec3/`, `client/awt-color/` |
//! | [`HostKind::GameTransient`] | its own object each time | `game/damage/`, `game/stack/`, `game/block-hit/`, `game/connection/`, `game/packet-sender/`, `game/unknown/…`, `game/<what>/0`, `client/stack/`, `client/effect/`, `made/`, the client's per-frame objects |
//!
//! Every kind's class is `ClassRule::Unknown` with the types the family surely
//! is, as the markers' answers are today: `getClass()` is counted, and
//! `instanceof` follows the declared types. P16b–e give each family its exact
//! class where the snapshot names it.

use crate::runtime::host_ref::{HostKind, HostRef, Methods, instance_of_class};
use crate::runtime::{NativeError, Value};

/// The client's service objects: one each for the life of the client, by
/// name (`client/minecraft`). The connection, its packet sender, the game
/// mode, the integrated server, the player's inventory and food data and the
/// tooltip flag are made again on each join, life or toggle, so they are
/// transient: `==` between two producers' handles is counted.
const CLIENT_SINGLETONS: &[&str] = &[
    "minecraft",
    "camera",
    "chat",
    "conditional-item-property-id-mapper",
    "debug-overlay",
    "default-language",
    "font",
    "game-renderer",
    "gui",
    "hud",
    "item-model-id-mapper",
    "item-tint-source-id-mapper",
    "options",
    "particle-provider-registry",
    "range-select-id-mapper",
    "select-item-property-id-mapper",
    "special-model-renderer-id-mapper",
    "texture-manager",
    "user",
    "window",
];

/// Which kind a game marker's text names, `None` for text that names no game
/// object (it is no game family's).
pub(crate) fn kind_of(marker: &str) -> Option<HostKind> {
    if let Some(rest) = marker.strip_prefix("game/") {
        return Some(server_kind(rest));
    }
    if let Some(rest) = marker.strip_prefix("client/") {
        return Some(client_kind(rest));
    }
    let (family, _) = marker.split_once('/')?;
    Some(match family {
        "block-pos" | "level-resource" | "key-category" | "sound-event" => HostKind::GameValue,
        "game-rule" => HostKind::GameRegistryObject,
        "made" => HostKind::GameTransient,
        _ => return None,
    })
}

/// The kind of a `game/<rest>` marker.
fn server_kind(rest: &str) -> HostKind {
    let (family, _) = rest.split_once('/').unwrap_or((rest, ""));
    match family {
        "player" | "entity" | "original-player" => HostKind::GameEntity,
        "level" => HostKind::GameLevel,
        "vec3" => HostKind::GameValue,
        // Stats.<clinit> holds this registered StatType as a static final.
        "stat-type" if rest == "stat-type/minecraft:custom" => HostKind::GameRegistryObject,
        "fluid"
            if matches!(
                rest,
                "fluid/minecraft:empty" | "fluid/minecraft:water" | "fluid/minecraft:lava"
            ) =>
        {
            HostKind::GameRegistryObject
        }
        "server" | "player-list" | "server-owned" | "commands" | "rules" | "registries"
        | "saved-data" | "world-border" | "recipe-manager" => HostKind::GameSingleton,
        // `PackSource.BUILT_IN`: the interface's static final, one object for the whole run.
        "pack-source" if rest == "pack-source/BUILT_IN" => HostKind::GameSingleton,
        // The object `DispenserBlock.DISPENSER_REGISTRY` holds for the brush, for the whole run.
        "dispense-behavior" if rest == "dispense-behavior/minecraft:brush" => {
            HostKind::GameSingleton
        }
        "item"
        | "block"
        | "block-family"
        | "block-state"
        | "default-block-state"
        | "registry"
        | "entity_type"
        | "data-component-type"
        | "menu-type" => HostKind::GameRegistryObject,
        // `damage`, `stack`, `block-hit`, `connection`, `packet-sender`,
        // `unknown`, `<what>/0` placeholders, and any family a model adds
        // before it gets a row: their own objects (never one shared object).
        _ => HostKind::GameTransient,
    }
}

/// The kind of a `client/<rest>` marker.
fn client_kind(rest: &str) -> HostKind {
    let (family, key) = rest.split_once('/').unwrap_or((rest, ""));
    match family {
        "player" if key.is_empty() => HostKind::GameEntity,
        "level" if key.is_empty() => HostKind::GameLevel,
        // `OptionInstance`s, vanilla `KeyMapping`s, and `RenderPipelines` constants: one per name.
        "option" | "vanilla-key" | "render-pipeline" => HostKind::GameSingleton,
        name if key.is_empty() && CLIENT_SINGLETONS.contains(&name) => HostKind::GameSingleton,
        "item" | "block" | "block-entity-type" | "mob-effect" | "effect-holder" | "attribute"
        | "particle-type" => HostKind::GameRegistryObject,
        "style" | "text-color" | "vec3" | "awt-color" => HostKind::GameValue,
        "click-event" | "hover-event" => HostKind::GameValue,
        "input-key" => HostKind::GameValue,
        "stack" if key == "empty" => HostKind::GameValue,
        // `stack`, `effect`, and the per-frame `gui-graphics`, `pose`,
        // `delta-tracker`, `tooltip-context`.
        _ => HostKind::GameTransient,
    }
}

/// Whether `kind` is one of the game kinds.
pub(crate) fn is_game_kind(kind: HostKind) -> bool {
    matches!(
        kind,
        HostKind::GameEntity
            | HostKind::GameLevel
            | HostKind::GameSingleton
            | HostKind::GameRegistryObject
            | HostKind::GameValue
            | HostKind::GameTransient
    )
}

/// The handle of the game object `marker` names (its kind by [`kind_of`]).
/// `None` for text that names no game object.
pub(crate) fn value(marker: &str) -> Option<Value> {
    Some(Value::Host(HostRef::new(kind_of(marker)?, marker)))
}

/// The marker a game object's value is read as: a game handle's key (the
/// marker it replaces), or, until #156 P16 ends, what `expect_ref` reads (the
/// text every producer still answers, a jar object's key). A reader of a game
/// object takes its text here, so it parses a handle and the old text alike.
pub(crate) fn text(value: &Value) -> Option<&String> {
    match value {
        Value::Host(handle) if is_game_kind(handle.kind()) => Some(handle.key_text()),
        // Every `game/…` object (#156 P16b, P16e: the hook tier's too) and
        // every `BlockPos`, `LevelResource` and `GameRule` (P16c) is a handle:
        // text spelling one is a jar's `String`, never read as one.
        Value::Ref(Some(text)) if is_handle_only_text(text) => None,
        other => crate::runtime::expect_ref(other),
    }
}

/// The key of a game handle (`game/player/…`), which a Mixin's fields on its
/// target object are kept under (`jar_object::instance_key`).
pub(crate) fn handle_key(value: &Value) -> Option<&str> {
    match value {
        Value::Host(handle) if is_game_kind(handle.kind()) => Some(handle.key()),
        _ => None,
    }
}

/// Whether `text` spells a family every object of which is a handle, so the
/// text is a `String` (`value_class::RETIRED_PREFIXES`).
fn is_handle_only_text(text: &str) -> bool {
    use crate::runtime::server_values::{BLOCK_POS, GAME_RULE, LEVEL_RESOURCE};
    ["game/", BLOCK_POS, LEVEL_RESOURCE, GAME_RULE]
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

/// A client value of the game (#156 P16d): the handle of a `client/…` or
/// `key-category/…` marker; any other text stays the text it was.
pub(crate) fn client_value(marker: String) -> Value {
    if (marker.starts_with("client/") || marker.starts_with(crate::runtime::client_values::CATEGORY))
        && let Some(value) = value(&marker)
    {
        return value;
    }
    Value::Ref(Some(marker))
}

/// A server-side value of the game: the handle of a `game/…` marker (#156
/// P16b), a `BlockPos`, a `LevelResource` or a `GameRule` (P16c). Text of
/// any other family stays the text it was.
pub(crate) fn server_value(marker: String) -> Value {
    use crate::runtime::server_values::{BLOCK_POS, GAME_RULE, LEVEL_RESOURCE};
    if ["game/", BLOCK_POS, LEVEL_RESOURCE, GAME_RULE]
        .iter()
        .any(|prefix| marker.starts_with(prefix))
        && let Some(value) = value(&marker)
    {
        return value;
    }
    Value::Ref(Some(marker))
}

/// [`server_value`] for the object a game `public static final` field holds (`root` names it,
/// `BlockPos.ZERO`): the same value, plus the provenance that makes every read of that field one
/// Java object ([`HostRef::with_static_root`]). A marker that is no handle stays text; a handle
/// that already carries other provenance cannot be the root: `None`.
pub(crate) fn static_server_value(marker: String, root: &'static str) -> Option<Value> {
    match server_value(marker) {
        Value::Host(handle) => handle.with_static_root(root).map(Value::Host),
        other => Some(other),
    }
}

/// Whether every object of `class` the runtime hands out is a game handle
/// (#156 P16d: the client's classes), so a `String` is never one: a cast of
/// one throws Java's CCE.
pub(crate) fn handle_only_class(class: &str) -> bool {
    matches!(
        class,
        "com/mojang/blaze3d/platform/InputConstants$Key"
            | "net/minecraft/client/KeyMapping"
            | "net/minecraft/world/item/ItemStack"
            | "net/minecraft/network/chat/Style"
            | "net/minecraft/network/chat/TextColor"
            | "net/minecraft/client/KeyMapping$Category"
            | "net/minecraft/world/phys/Vec3"
            | "net/minecraft/client/Minecraft"
            | "net/minecraft/client/Options"
            | "net/minecraft/client/gui/Gui"
            | "net/minecraft/client/gui/Font"
            | "net/minecraft/client/multiplayer/ClientLevel"
            | "net/minecraft/client/player/LocalPlayer"
    )
}

/// Whether two equal keys of a server or client object are one object: a
/// server's player, entity and level keys name one object each (P16b), the
/// client's `LocalPlayer` and `ClientLevel` are made again on each join and
/// respawn, and their keys do not say which (counted).
pub(crate) fn world_canonical(key: &str) -> bool {
    !key.starts_with("client/")
}

/// A player's key: `game/player/<uuid>/<session>.<life>[/<id>]`.
///
/// One `ServerPlayer` is one object from login to respawn: `PlayerList.respawn`
/// builds a new one and gives it the old id (`setId(serverPlayer.getId())`),
/// a relog builds a new one with a new id, and a dimension change keeps the
/// same object (`ServerPlayer.teleport` returns `this`). The game's bridge
/// counts the sessions (logins) and lives (respawns, the clone moment) of each
/// player (`events::FacadePlayer`), so one key is one object. The entity id,
/// when the façade knows it, ends the key: `Entity.equals`/`hashCode` go by it.
/// It is the same for every life of one session, so it splits no object.
///
/// A player the façade does not list is `game/player/<uuid>`: which session's
/// object it is is unknown, so the key is not canonical and its `equals` and
/// `hashCode` are counted (#228's review: a made-up session `0` was silently
/// one object for every unlisted session).
fn player_key(uuid: u128, player: Option<&crate::runtime::events::FacadePlayer>, life: u32) -> String {
    let Some(player) = player else {
        return format!("game/player/{uuid:032x}");
    };
    let session = player.session;
    match player.entity_id {
        Some(id) => format!("game/player/{uuid:032x}/{session}.{life}/{id}"),
        None => format!("game/player/{uuid:032x}/{session}.{life}"),
    }
}

/// The façade's player `uuid`, if it lists them: online, or leaving in this
/// firing (`EventFacade::departed`).
pub(crate) fn facade_player(
    facade: &crate::runtime::events::EventFacade,
    uuid: u128,
) -> Option<&crate::runtime::events::FacadePlayer> {
    facade
        .players
        .iter()
        .chain(&facade.departed)
        .find(|player| player.uuid == uuid)
}

/// Whether two equal entity keys are one object: every server key but an
/// unlisted player's (no session) names one (P16b); the client's `LocalPlayer`
/// is made again on each join and respawn and its key does not say which
/// (P16d, [`world_canonical`]).
pub(crate) fn entity_canonical(key: &str) -> bool {
    world_canonical(key) && player_parts(key).is_none_or(|(_, session)| session.is_some())
}

/// The row itself already identifies this player. Avoid a second UUID search.
pub(crate) fn listed_player(player: &crate::runtime::events::FacadePlayer) -> Value {
    server_value(player_key(player.uuid, Some(player), player.life))
}

/// The player `uuid` as the firing's façade knows them (session, life and id;
/// a non-canonical key for a player the façade does not list).
pub(crate) fn player_value(facade: &crate::runtime::events::EventFacade, uuid: u128) -> Value {
    let player = facade_player(facade, uuid);
    server_value(player_key(
        uuid,
        player,
        player.map_or(0, |player| player.life),
    ))
}

/// The player `uuid` before their last respawn (`AFTER_RESPAWN`'s `oldPlayer`):
/// their previous life's object, `None` when the façade counts no respawn.
pub(crate) fn previous_player_value(
    facade: &crate::runtime::events::EventFacade,
    uuid: u128,
) -> Option<Value> {
    let player = facade_player(facade, uuid)?;
    let life = player.life.checked_sub(1)?;
    Some(server_value(player_key(uuid, Some(player), life)))
}

/// The entity with id `id`: the player of that id when the façade lists one
/// (an attacked player is that player, not a second object), else
/// `game/entity/<id>/<incarnation>` when the façade tracks a live incarnation
/// for `id`, or `game/entity/<id>`.
pub(crate) fn entity_value(facade: &crate::runtime::events::EventFacade, id: i32) -> Value {
    match facade
        .players
        .iter()
        .chain(&facade.departed)
        .find(|player| player.entity_id == Some(id))
    {
        Some(player) => player_value(facade, player.uuid),
        None => match facade.entity_incarnations.get(&id) {
            Some(&incarnation) => server_value(format!("game/entity/{id}/{incarnation}")),
            None => server_value(format!("game/entity/{id}")),
        },
    }
}

/// PlayerList.placeNewPlayer constructs the play listener once. Respawn copies
/// the old connection to the new player. A UUID alone cannot identify a login.
pub(crate) fn play_connection(facade: &crate::runtime::events::EventFacade, uuid: u128) -> Value {
    match facade_player(facade, uuid) {
        Some(p) if p.session != 0 => {
            server_value(format!("game/server-owned/play/{uuid:032x}/{}", p.session))
        }
        _ => server_value(format!("game/connection/{uuid:032x}")),
    }
}

/// Do not rebind a retained connection to a later login of the same player.
pub(crate) fn connected_player(facade: &crate::runtime::events::EventFacade, key: &str) -> Option<u128> {
    let (id, session) = key
        .strip_prefix("game/server-owned/play/")?
        .split_once('/')?;
    let uuid = u128::from_str_radix(id, 16).ok()?;
    let current = facade_player(facade, uuid)?.session;
    (current != 0 && current == session.parse::<u32>().ok()?).then_some(uuid)
}

/// The UUID of a player marker (`game/player/<uuid>[/<session>.<life>[/<id>]]`).
pub(crate) fn player_uuid(marker: &str) -> Option<u128> {
    player_parts(marker).map(|(uuid, _)| uuid)
}

/// A player marker's UUID and session (`None` for the session of the old
/// key without one).
fn player_parts(marker: &str) -> Option<(u128, Option<u32>)> {
    let mut parts = marker.strip_prefix("game/player/")?.split('/');
    let hex = parts.next()?;
    let uuid = (hex.len() == 32).then(|| u128::from_str_radix(hex, 16).ok())??;
    let session = match parts.next() {
        Some(life) => Some(life.split_once('.')?.0.parse().ok()?),
        None => None,
    };
    Some((uuid, session))
}

/// The entity id an entity key carries: `game/entity/<id>[/<incarnation>]`,
/// or a player's trailing `/<id>`.
fn entity_id(marker: &str) -> Option<i32> {
    if let Some(rest) = marker.strip_prefix("game/entity/") {
        return rest.split('/').next()?.parse().ok();
    }
    let rest = marker.strip_prefix("game/player/")?;
    let mut parts = rest.split('/');
    parts.nth(2)?.parse().ok()
}

pub(crate) fn entity_id_of(marker: &str) -> Option<i32> {
    entity_id(marker)
}

/// `Entity.equals` (vanilla 26.3: `obj instanceof Entity e && e.getId() ==
/// getId()`) between two entity keys: one key is one object; two keys with
/// ids by id; two players without one equal when their UUID and session
/// match (a respawn keeps the id, a relog takes a new one). A player without
/// an id against an entity, or a clone's original against a player, is not
/// known here: `None`, counted by the caller.
pub(crate) fn entity_equals(a: &str, b: &str) -> Option<bool> {
    if a == b {
        return Some(true);
    }
    if let (Some(x), Some(y)) = (entity_id(a), entity_id(b)) {
        return Some(x == y);
    }
    match (player_parts(a), player_parts(b)) {
        (Some((u1, _)), Some((u2, _))) if u1 != u2 => Some(false),
        (Some((_, Some(s1))), Some((_, Some(s2)))) => Some(s1 == s2),
        _ => None,
    }
}

/// The types each family surely is (its `ClassRule::Unknown` declared
/// types): what a reader of the marker has always taken it for. The exact
/// class (a `ServerPlayer` or a mod's subclass, `ServerLevel`, a dedicated or
/// integrated server) comes with each family's producer in P16b–e.
pub(crate) fn declared_types(key: &str) -> &'static [&'static str] {
    let family = key
        .split_once('/')
        .map(|(head, rest)| match head {
            "game" | "client" => rest.split_once('/').map_or(rest, |(family, _)| family),
            other => other,
        })
        .unwrap_or(key);
    match (key.starts_with("client/"), family) {
        // Vanilla's fixed supertypes are sure too (#228's review).
        (false, "player") => &[
            "net/minecraft/server/level/ServerPlayer",
            "net/minecraft/world/entity/player/Player",
            "net/minecraft/world/entity/Avatar",
            "net/minecraft/world/entity/LivingEntity",
            "net/minecraft/world/entity/Entity",
        ],
        (false, "original-player") => &[
            "net/minecraft/world/entity/player/Player",
            "net/minecraft/world/entity/LivingEntity",
            "net/minecraft/world/entity/Entity",
        ],
        (false, "entity") => &["net/minecraft/world/entity/Entity"],
        (false, "level") => &[
            "net/minecraft/server/level/ServerLevel",
            "net/minecraft/world/level/Level",
        ],
        (false, "server") => &["net/minecraft/server/MinecraftServer"],
        (false, "recipe-manager") => &[
            "net/minecraft/world/item/crafting/RecipeManager",
            "net/minecraft/world/item/crafting/RecipeAccess",
        ],
        (false, "data-component-type") => &["net/minecraft/core/component/DataComponentType"],
        (false, "player-list") => &["net/minecraft/server/players/PlayerList"],
        (false, "pack-source") => &["net/minecraft/server/packs/repository/PackSource"],
        (false, "dispense-behavior") => &["net/minecraft/core/dispenser/DispenseItemBehavior"],
        (false, "server-owned") if key == "game/server-owned/ops" => &[
            "net/minecraft/server/players/ServerOpList",
            "net/minecraft/server/players/StoredUserList",
        ],
        (false, "server-owned") if key == "game/server-owned/scoreboard" => &[
            "net/minecraft/server/ServerScoreboard",
            "net/minecraft/world/scores/Scoreboard",
        ],
        (false, "server-owned") if key.starts_with("game/server-owned/play/") => {
            &["net/minecraft/server/network/ServerGamePacketListenerImpl"]
        }
        (false, "server-owned") if key == crate::runtime::facade_resource_manager::KEY => {
            crate::runtime::facade_resource_manager::TYPES
        }
        (false, "server-owned") if key.starts_with(crate::runtime::facade_abilities::PREFIX) => {
            &[crate::runtime::facade_abilities::ABILITIES]
        }
        (false, "commands") => &["net/minecraft/commands/Commands"],
        (false, "world-border") => &["net/minecraft/world/level/border/WorldBorder"],
        (false, "fluid") if key == "game/fluid/minecraft:empty" => {
            &["net/minecraft/world/level/material/Fluid"]
        }
        (false, "fluid")
            if matches!(
                key,
                "game/fluid/minecraft:water" | "game/fluid/minecraft:lava"
            ) =>
        {
            &[
                "net/minecraft/world/level/material/FlowingFluid",
                "net/minecraft/world/level/material/Fluid",
            ]
        }
        (false, "item") => &[
            "net/minecraft/world/item/Item",
            "net/minecraft/world/level/ItemLike",
        ],
        (false, "block") => &["net/minecraft/world/level/block/Block"],
        (false, "block-family") => &[crate::runtime::block_families::FAMILY],
        (false, "block-state" | "default-block-state") => {
            &["net/minecraft/world/level/block/state/BlockState"]
        }
        (false, "stack") => &[
            "net/minecraft/world/item/ItemStack",
            "net/minecraft/world/item/ItemInstance",
            "net/minecraft/core/component/DataComponentHolder",
            "net/minecraft/core/component/DataComponentGetter",
        ],
        (false, "damage") => &["net/minecraft/world/damagesource/DamageSource"],
        // The item-part façades (`item_parts.rs`).
        (false, "bees") => &["net/minecraft/world/item/component/Bees"],
        (false, "stat-type") => &["net/minecraft/stats/StatType"],
        (false, "stat") => &["net/minecraft/stats/Stat"],
        (false, "carried-slot-access") => &["net/minecraft/world/entity/SlotAccess"],
        (false, "destroyed-item-entity" | "dropped-item-entity") => &[
            "net/minecraft/world/entity/item/ItemEntity",
            "net/minecraft/world/entity/Entity",
        ],
        (false, "block-hit") => &[
            "net/minecraft/world/phys/BlockHitResult",
            "net/minecraft/world/phys/HitResult",
        ],
        (false, "menu-type") => &[
            "net/minecraft/world/inventory/MenuType",
            "net/minecraft/world/flag/FeatureElement",
        ],
        (_, "block-pos") => &["net/minecraft/core/BlockPos"],
        (_, "level-resource") => &["net/minecraft/world/level/storage/LevelResource"],
        (_, "game-rule") => &["net/minecraft/world/level/gamerules/GameRule"],
        (_, "sound-event") => &["net/minecraft/sounds/SoundEvent"],
        (true, "minecraft") => &["net/minecraft/client/Minecraft"],
        (
            true,
            "conditional-item-property-id-mapper"
            | "item-model-id-mapper"
            | "item-tint-source-id-mapper"
            | "range-select-id-mapper"
            | "select-item-property-id-mapper"
            | "special-model-renderer-id-mapper",
        ) => &["net/minecraft/util/ExtraCodecs$LateBoundIdMapper"],
        (true, "level") => &[
            "net/minecraft/client/multiplayer/ClientLevel",
            "net/minecraft/world/level/Level",
        ],
        (true, "player") => &[
            "net/minecraft/client/player/LocalPlayer",
            "net/minecraft/client/player/AbstractClientPlayer",
            "net/minecraft/world/entity/player/Player",
            "net/minecraft/world/entity/Avatar",
            "net/minecraft/world/entity/LivingEntity",
            "net/minecraft/world/entity/Entity",
        ],
        (true, "stack") => &[
            "net/minecraft/world/item/ItemStack",
            "net/minecraft/world/item/ItemInstance",
            "net/minecraft/core/component/DataComponentHolder",
            "net/minecraft/core/component/DataComponentGetter",
        ],
        (true, "item") => &["net/minecraft/world/item/Item"],
        (true, "mob-effect") => &["net/minecraft/world/effect/MobEffect"],
        (true, "attribute") => &["net/minecraft/world/entity/ai/attributes/Attribute"],
        (true, "block") => &["net/minecraft/world/level/block/Block"],
        (true, "block-entity-type") => &["net/minecraft/world/level/block/entity/BlockEntityType"],
        (true, "style") => &["net/minecraft/network/chat/Style"],
        (true, "text-color") => &["net/minecraft/network/chat/TextColor"],
        (true, "click-event") => &[
            crate::runtime::client_values::COPY_CLASS,
            "net/minecraft/network/chat/ClickEvent",
            "java/lang/Record",
        ],
        (true, "hover-event") => &[
            crate::runtime::client_values::SHOW_CLASS,
            "net/minecraft/network/chat/HoverEvent",
            "java/lang/Record",
        ],
        (_, "key-category") => &["net/minecraft/client/KeyMapping$Category"],
        (_, "vec3") => &["net/minecraft/world/phys/Vec3"],
        (true, "awt-color") => &["java/awt/Color"],
        (true, "input-key") => &["com/mojang/blaze3d/platform/InputConstants$Key"],
        (true, "options") => &["net/minecraft/client/Options"],
        (true, "font") => &["net/minecraft/client/gui/Font"],
        (true, "gui") => &["net/minecraft/client/gui/Gui"],
        (true, "render-pipeline") => &["com/mojang/renderpearl/api/pipeline/RenderPipeline"],
        // A `Font.split` line (`client_font.rs`): `Language.getVisualOrder`'s lambda, an object
        // of no class but its own, which implements `FormattedCharSequence` alone.
        (true, "char-sequence") => &["net/minecraft/util/FormattedCharSequence"],
        (true, "inventory") => &[
            "net/minecraft/world/entity/player/Inventory",
            "net/minecraft/world/Container",
            "net/minecraft/world/Nameable",
        ],
        // A family whose class P16b–e reads from its snapshot: only `Object`
        // is sure until then.
        _ => &[],
    }
}

fn input_key_fields(key: &str) -> Option<(&str, i32)> {
    let rest = key.strip_prefix("client/input-key/")?;
    let (kind, value) = rest.split_once('/')?;
    Some((kind, value.parse().ok()?))
}

fn input_key_name(key: &str) -> Option<String> {
    let (kind, value) = input_key_fields(key)?;
    if kind == "KEYBOARD" && value == 0 {
        return Some("key.keyboard.unknown".into());
    }
    if kind == "MOUSE" {
        return Some(match value {
            1 => "key.mouse.left".into(),
            2 => "key.mouse.middle".into(),
            3 => "key.mouse.right".into(),
            n => format!("key.mouse.{n}"),
        });
    }
    Some(match value {
        4 => "key.keyboard.a".into(),
        5 => "key.keyboard.b".into(),
        6 => "key.keyboard.c".into(),
        7 => "key.keyboard.d".into(),
        8 => "key.keyboard.e".into(),
        9 => "key.keyboard.f".into(),
        10 => "key.keyboard.g".into(),
        11 => "key.keyboard.h".into(),
        12 => "key.keyboard.i".into(),
        13 => "key.keyboard.j".into(),
        14 => "key.keyboard.k".into(),
        15 => "key.keyboard.l".into(),
        16 => "key.keyboard.m".into(),
        17 => "key.keyboard.n".into(),
        18 => "key.keyboard.o".into(),
        19 => "key.keyboard.p".into(),
        20 => "key.keyboard.q".into(),
        21 => "key.keyboard.r".into(),
        22 => "key.keyboard.s".into(),
        23 => "key.keyboard.t".into(),
        24 => "key.keyboard.u".into(),
        25 => "key.keyboard.v".into(),
        26 => "key.keyboard.w".into(),
        27 => "key.keyboard.x".into(),
        28 => "key.keyboard.y".into(),
        29 => "key.keyboard.z".into(),
        n => format!("key.keyboard.{n}"),
    })
}

/// `equals` of an object with one identity per key: the same object exactly
/// when [`HostRef::same_object`] says so; any other value (a `String` spelled
/// like the marker included) is another object.
fn identity_equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn crate::runtime::host_ref::Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) => handle.same_object(other),
        _ => Some(false),
    })
}

/// Entities, levels, singletons, registry entries and transient objects:
/// identity `equals` (an entity's is by id, which its key carries until P16b
/// adds incarnations); `hashCode` and `toString` counted until each family's
/// producer answers vanilla's (P16b–e). A game object is the game's, the same
/// object to every jar's runtime.
fn identity_instance_of(
    handle: &HostRef,
    wanted: &str,
    hierarchy: &dyn crate::runtime::host_ref::ClassHierarchy,
) -> Option<bool> {
    if handle.key().starts_with("game/entity_type/") {
        if !handle.is_vanilla_entity_type() && !handle.is_entity_constant() {
            return None;
        }
        if wanted == "java/lang/Object" || wanted == "net/minecraft/world/entity/EntityType" {
            return Some(true);
        }
        return hierarchy.is_instance("net/minecraft/world/entity/EntityType", wanted);
    }
    instance_of_class(handle, wanted, hierarchy)
}

pub(crate) const IDENTITY_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: identity_equals,
    instance_of: identity_instance_of,
    crosses_jars: |_, _| true,
    compare_to: None,
};

/// An entity (`Entity.equals`/`hashCode` are by `getId()`, vanilla 26.3):
/// `equals` by [`entity_equals`]; `hashCode` is the id where the key carries
/// it, counted where it does not (a player the façade gives no id).
/// `toString` needs the position: counted.
pub(crate) const ENTITY_METHODS: Methods = Methods {
    hash_code: |handle, _| Ok(entity_id(handle.key())),
    equals: |handle, other, _| {
        Ok(match other {
            Value::Host(other) if other.kind() == HostKind::GameEntity => {
                entity_equals(handle.key(), other.key())
            }
            _ => Some(false),
        })
    },
    ..IDENTITY_METHODS
};

/// A value (`BlockPos`, `LevelResource`, `Style`...): `equals` by its fields,
/// which its key spells exactly. The client's values answer Java's
/// `equals`, `hashCode` and `toString` from their key (`client_values.rs`);
/// the others compare keys, and count the rest until P16c.
pub(crate) const VALUE_METHODS: Methods = Methods {
    to_string: |handle, _| {
        let key = handle.key();
        if key == "client/stack/empty" {
            // `ItemStack.EMPTY.toString()` (`server-26.3.jar` `ItemStack.toString` 0..16).
            return Ok(Some("0 minecraft:air".to_owned()));
        }
        if let Some(value) = crate::runtime::sound_event::to_string(key) {
            return Ok(Some(value));
        }
        if let Some(name) = input_key_name(key) {
            return Ok(Some(name));
        }
        Ok(crate::runtime::client_values::to_string(key).or_else(|| crate::runtime::server_values::to_string(key)))
    },
    hash_code: |handle, _| {
        let key = handle.key();
        Ok(crate::runtime::sound_event::hash_code(key)
            .or_else(|| crate::runtime::client_values::hash_code(key))
            .or_else(|| crate::runtime::server_values::hash_code(key)))
    },
    equals: |handle, other, nested| {
        if matches!(other, Value::Host(h) if h.kind() == HostKind::ShapeProbe) {
            return Ok(None);
        }
        if let Value::Host(other) = other
            && other.kind() == HostKind::GameValue
            && let Some(result) = crate::runtime::sound_event::equals_keys(handle.key(), other.key())
        {
            return Ok(Some(result));
        }
        // A jar's own `BlockPos`/`LevelResource` compares by the key its
        // fields spell (`jar_server_values.rs`); unread fields stay counted.
        let jar_key = match crate::runtime::jar_object::is_object(other)
            .then(|| nested.server_value_key(other))
            .flatten()
        {
            Some(Some(key)) => Some(key),
            // A jar's own position or resource whose fields are not known.
            Some(None) => return Ok(None),
            None => None,
        };
        let other_key = match other {
            Value::Host(other) if other.kind() == handle.kind() => Some(other.key()),
            _ => jar_key.as_deref(),
        };
        let key = handle.key();
        Ok(crate::runtime::client_values::equals(key, other_key, other)
            .or_else(|| crate::runtime::server_values::equals(key, other_key, other))
            .unwrap_or_else(|| Some(other_key == Some(key))))
    },
    // `Vec3i` is `Comparable`; another value's order is counted. Only a value of
    // this kind is read as a position: another handle whose key happens to spell
    // `block-pos/…` (a `Path`) is not one (#239's review B1).
    compare_to: Some(|handle, other, nested| {
        Ok(match other {
            Value::Host(other_handle) if other_handle.kind() == handle.kind() => {
                crate::runtime::server_values::compare_keys(handle.key(), other_handle.key())
            }
            // A jar's own `BlockPos` (`jar_server_values.rs`).
            _ if crate::runtime::jar_object::is_object(other) => nested
                .server_value_key(other)
                .flatten()
                .and_then(|other| crate::runtime::server_values::compare_keys(handle.key(), &other)),
            _ => None,
        })
    }),
    instance_of: |handle, wanted, hierarchy| {
        if handle.key().starts_with("sound-event/") {
            // `SoundEvent` is a `final record` with no interfaces (MC 26.3).
            return Some(matches!(
                wanted,
                "net/minecraft/sounds/SoundEvent" | "java/lang/Record" | "java/lang/Object"
            ));
        }
        identity_instance_of(handle, wanted, hierarchy)
    },
    // A style's hover text is a component, whose state only its own jar's host has.
    crosses_jars: |handle, crosses| {
        handle.chat_value_class().is_none() || handle.held().iter().all(crosses)
    },
};

/// Whether two handles of one value key are one object: the client's
/// constants and `LevelResource`'s are (`client_values::canonical`,
/// `server_values::canonical`); any other value is per producer.
/// Exact runtime class for `HostKind::GameValue` keys whose concrete final class is proven.
pub(crate) fn exact_value_class(key: &str) -> Option<&'static str> {
    if key.starts_with("sound-event/") {
        Some("net/minecraft/sounds/SoundEvent")
    } else {
        None
    }
}

/// Exact runtime class for `HostKind::GameRegistryObject` keys whose class is proven. A
/// `game-rule/<id>` marker stands for a 26.3 `GameRules` static field or a rule
/// registered by the Fabric host (`fabric_game_rules`). In both cases
/// `GameRule` is `final` there (`javap`: `public final class GameRule<T> implements
/// FeatureElement`), so every rule is exactly that class. A `game/block-family/<id>` is what
/// `BlockFamily$Builder.<init>` made, always a plain `BlockFamily`. Every other registry object is of
/// many classes (`Item`, `Block` subclasses...) and keeps its declared types.
pub(crate) fn exact_registry_class(key: &str) -> Option<&'static str> {
    if let Some(class) = exact_fluid_class(key) {
        return Some(class);
    }
    if key.starts_with(crate::runtime::block_families::PREFIX) {
        return Some(crate::runtime::block_families::FAMILY);
    }
    key.starts_with(crate::runtime::server_values::GAME_RULE)
        .then_some("net/minecraft/world/level/gamerules/GameRule")
}

/// The exact class of each of the five `Fluids` statics' registry objects, from the w1220-p1b
/// offline capture (JDK 25.0.5 after `Bootstrap.bootStrap`, under `unshare -rn`): for each field,
/// `FLUID.getValue(getKey(f)) == f` and `f.getClass()` is the class here. Every class in each
/// chain (`LavaFluid$Source > LavaFluid > FlowingFluid > Fluid > Object`) is public, not final,
/// and declares no interface. A carrier for one of these subclasses the exact shim, so `instanceof`
/// answers from the class hierarchy; `getClass` on a carrier stays counted.
fn exact_fluid_class(key: &str) -> Option<&'static str> {
    Some(match key.strip_prefix("game/fluid/")? {
        "minecraft:empty" => "net/minecraft/world/level/material/EmptyFluid",
        "minecraft:water" => "net/minecraft/world/level/material/WaterFluid$Source",
        "minecraft:flowing_water" => "net/minecraft/world/level/material/WaterFluid$Flowing",
        "minecraft:lava" => "net/minecraft/world/level/material/LavaFluid$Source",
        "minecraft:flowing_lava" => "net/minecraft/world/level/material/LavaFluid$Flowing",
        _ => return None,
    })
}

pub(crate) fn value_canonical(key: &str) -> bool {
    crate::runtime::client_values::canonical(key)
        || crate::runtime::server_values::canonical(key)
        || key.starts_with("client/input-key/")
        || key.starts_with("game/entity_type/")
        || key.starts_with("sound-event/")
        || key == "client/stack/empty"
}

/// A registry entry (`Item`, `Block`, `BlockState`, `GameRule`...): identity
/// `equals` and `hashCode` (counted); `toString` from the key where it holds
/// the name (`server_values::to_string`), else counted.
pub(crate) const REGISTRY_METHODS: Methods = Methods {
    to_string: |handle, _| Ok(crate::runtime::server_values::to_string(handle.key())),
    ..IDENTITY_METHODS
};

/// Whether `handle` names one of the running server's own objects, which vanilla 26.3 builds
/// anew for each server: in a client each single player world is a new `IntegratedServer`
/// (`Minecraft.doWorldLoad`), so world 2's objects are never world 1's, though the host keys
/// them alike. An embedder that ends a server lets go of every handle this names (the HotSpot
/// bridge's `State::end_server`), so the next server's cross as new objects.
///
/// - Its entities (`game/player/`, `game/entity/`, `game/original-player/`) and its levels
///   (`game/level/`): `ServerLevel`s are built per server (`MinecraftServer#createLevels`).
///   A dedicated server keeps its levels for the run, and ends only with the process.
/// - Its one-per-server objects: the server, its `PlayerList`, `Commands`, `GameRules` (the
///   world data's), its `RegistryAccess` (`game/registries/main`) and `LayeredRegistryAccess`
///   (`game/registries/layered`, `MinecraftServer.registries`, loaded per world with the
///   world's data packs), its saved-data storage, its levels' world borders and its
///   `RecipeManager` (the server's `ReloadableServerResources`).
/// - A registry looked up through that access (`game/registry/<id>`) only when the id is no
///   built-in one: a data-pack registry (`minecraft:enchantment`, worldgen) is the world's,
///   while the access hands out `BuiltInRegistries`' own object for a built-in one, which
///   lives for the JVM.
/// - Its transients (`HostKind::GameTransient` under `game/`, every family but the four below):
///   a player's connection
///   (`game/connection/<uuid>`, `ServerPlayer.connection`) and packet sender, the stacks the
///   façade reads out of its players and levels (`game/stack/<uuid>/...`), damage sources
///   (`game/damage/`), block hits (`game/block-hit/`), the menus' slot accesses and the
///   firings' opaque and unknown objects (`game/<what>/0`, `game/unknown/...`). Each is made
///   by this server's game, and its key names what of the server it reads (a player's
///   connection by UUID, a stack by player and slot), so world 2 would answer a world-1
///   object's calls from world 2's state.
/// - The client's handle of it (`client/integrated-server`, `Minecraft.getSingleplayerServer()`),
///   which is the integrated server itself: a read of it between two worlds is refused and
///   counted, and the next world's is a new object.
/// - Its command objects (`host_brigadier::is_servers`): the dispatcher and build context its
///   `Commands` holds (keyed apart from the client's), and the contexts and sources of its
///   command runs.
///
/// Four `game/` families fall into `GameTransient` by default but are no server's, so they
/// stay (r22 second read B4): `game/stat-type/` (`Stats.ITEM_*`, made once in `Stats.<clinit>`
/// per class loader), `game/stat/` (`StatType.get` keeps each `Stat` in the type's own map for
/// the type's life), `game/bees/EMPTY` (`Bees.EMPTY`, a static constant) and `game/hit-result/`
/// (the client's frame pick, `Minecraft.hitResult`, which a server stop does not touch). A
/// `game/` family a model adds later without a row here ends: a late use of it is a counted
/// refusal, never a silently new object.
///
/// Built-in registry entries (`game/item/`, `game/block/`, `game-rule/`, ...), value objects,
/// the arena's command nodes, builders, argument types and permissions, and every client
/// object but its integrated server (the client's dispatcher, `client/stack/`, ...) stay:
/// none of them is the server's.
pub fn ends_with_the_server(handle: &HostRef) -> bool {
    // The client's integrated server (`Minecraft.getSingleplayerServer()`) is the server
    // itself, a new `IntegratedServer` per world (r22 second read B3): its handle ends with it.
    if crate::runtime::host_brigadier::is_servers(handle)
        || handle.key() == crate::runtime::client_surface::INTEGRATED_SERVER
    {
        return true;
    }
    let Some(rest) = handle.key().strip_prefix("game/") else {
        return false;
    };
    let (family, key) = rest.split_once('/').unwrap_or((rest, ""));
    match handle.kind() {
        HostKind::GameEntity => matches!(family, "player" | "entity" | "original-player"),
        HostKind::GameLevel => family == "level",
        HostKind::GameSingleton => matches!(
            family,
            "server"
                | "player-list"
                | "server-owned"
                | "commands"
                | "rules"
                | "registries"
                | "saved-data"
                | "world-border"
                | "recipe-manager"
        ),
        HostKind::GameRegistryObject => {
            family == "registry" && !crate::runtime::host_registry::is_stable_built_in(key)
        }
        HostKind::GameTransient => !NOT_THE_SERVERS.contains(&family),
        _ => false,
    }
}

/// The `game/` families of `HostKind::GameTransient` that are no server's (see
/// [`ends_with_the_server`]).
const NOT_THE_SERVERS: &[&str] = &["stat-type", "stat", "bees", "hit-result"];

/// [`ends_with_the_server`] for a key the host keeps rows under (a level's stream, an entity's
/// sound facts): the handle that key names, by [`kind_of`]. Text that names no game object is
/// no server's. The host's own reset decides by this, so it follows the same rule as the
/// bridge's release (r22 second read M3).
pub(crate) fn key_ends_with_the_server(key: &str) -> bool {
    kind_of(key).is_some_and(|kind| ends_with_the_server(&HostRef::new(kind, key)))
}

/// What an embedder counts, once, when a server starts after another stopped in the same
/// session (the HotSpot bridge's `State::start_server` after `State::end_server`, the
/// interpreter's next `ServerAboutToStartEvent` in the same process, once per jar). The first
/// server's objects are let go of at its stop (`ends_with_the_server`), but some of what it
/// made can still reach the next server: a value held inside another host object, a
/// collection under fixed text, the client's handles of the stopped server's world, the
/// host's caches. Until each is closed with a test, the second server runs as usual and its
/// run is never clean (r22 second read: B1, B2, B3, B9, B10, M2; `docs/hotspot/bridge.md`).
pub const SECOND_SERVER: &str =
    "second server in one session: per-server identity not yet verified";

/// What the host counts on each client join after the first (`StdHost::note_client_join`):
/// the client's dispatcher, its level and its player are keyed by side, so a second join's
/// would be the first's (r22 second read B8, B3).
pub const SECOND_CLIENT_JOIN: &str =
    "second client join in one session: per-connection identity not yet verified";

impl crate::runtime::StdHost {
    /// Record one accepted play login for an owner that does not dispatch Java JOIN.
    /// Owners dispatching JOIN use that firing's `notify_client_join` instead, including
    /// hosts without listeners. A level change or player clone never begins a connection.
    pub fn note_client_join(&mut self) {
        self.note_client_connection(&std::sync::Arc::new(()));
    }

    pub(crate) fn note_client_connection(&mut self, token: &std::sync::Arc<()>) {
        if let Some(previous) = &self.last_client_join {
            if std::sync::Arc::ptr_eq(previous, token) {
                return;
            }
            self.note_unknown_game_hook(SECOND_CLIENT_JOIN);
        }
        self.last_client_join = Some(token.clone());
        // Fabric creates a new dispatcher at login, before any registration callback.
        self.brigadier.new_client_connection();
    }

    /// The running server stopped: forget what this host knew of it, so the next server (in a
    /// client, the next world's new `IntegratedServer`) starts from none of it, as vanilla's
    /// does. The HotSpot bridge calls this from its own `end_server`, which lets go of every
    /// handle [`ends_with_the_server`] names; this is the host's half, the state those handles
    /// read.
    ///
    /// Forgotten, each because the next server builds its own:
    /// - the saved data the storage holds by type id (a new `SavedDataStorage`);
    /// - the server levels the firings named (`MinecraftServer#createLevels`);
    /// - the command tree's root and the runs of the server's commands (a new `Commands`
    ///   dispatcher, `brigadier::BrigadierState::end_server`);
    /// - every player's menu state, menu facts, open block use, block hits and taking slots
    ///   (new `ServerPlayer`s, `StdHost::reset_player_menus`);
    /// - every player's NeoForge attachment values (`StdHost::reset_attachment_values`);
    /// - the server levels' seeded `random` and `soundSeedGenerator` copies, which unmarks the
    ///   unknown server streams (`StdHost::forget_unknown_server_sound_streams`): the next
    ///   server's levels are new streams, which draw from a live host or count until seeded;
    /// - the sound facts of the server's entities and players (`game/...` markers).
    ///
    /// Kept, because they are the jar's or the process's, not the server's: registrations,
    /// built-in registries, `SavedDataType`s, attachment types, the brigadier arena (ids are
    /// never reused), every client object and state (the client's level streams, camera and
    /// player), the call and counted-call logs, payload registrations and the frames the game
    /// already exchanged, and the jar's heap. Seeded capabilities are the embedder's adapter
    /// state, which it seeds and owns.
    pub fn end_server(&mut self) {
        self.server_views.end();
        self.saved_data.end_server();
        self.levels.clear();
        self.brigadier.end_server();
        self.reset_player_menus();
        self.block_use.facts.clear();
        self.block_use.block_hits.clear();
        self.block_use.active_use = None;
        self.block_use.taking.clear();
        self.reset_attachment_values();
        // Every row keyed by a server object goes by the one rule the bridge releases by.
        let sound = &mut self.level_sound;
        sound
            .level_random_handles
            .retain(|level, _| !key_ends_with_the_server(level));
        sound
            .level_sound_seeds
            .retain(|level, _| !key_ends_with_the_server(level));
        sound
            .unknown_sound_streams
            .retain(|stream| !key_ends_with_the_server(stream));
        sound
            .entity_facts
            .retain(|entity, _| !key_ends_with_the_server(entity));
    }
}

/// A level: identity `equals`; `ClientLevel.toString()` is `ClientLevel`
/// (vanilla 26.3), a `ServerLevel`'s needs the world's name (counted).
pub(crate) const LEVEL_METHODS: Methods = Methods {
    to_string: |handle, _| Ok((handle.key() == "client/level").then(|| "ClientLevel".to_owned())),
    ..IDENTITY_METHODS
};

#[cfg(test)]
mod tests {
    use super::*;

    /// w1220-p1b: the five `Fluids` registry objects carry their captured exact classes; any
    /// other fluid id stays without one.
    #[test]
    fn fluid_handles_carry_their_captured_exact_class() {
        let material = "net/minecraft/world/level/material/";
        for (id, class) in [
            ("empty", "EmptyFluid"),
            ("water", "WaterFluid$Source"),
            ("flowing_water", "WaterFluid$Flowing"),
            ("lava", "LavaFluid$Source"),
            ("flowing_lava", "LavaFluid$Flowing"),
        ] {
            assert_eq!(
                exact_registry_class(&format!("game/fluid/minecraft:{id}")),
                Some(format!("{material}{class}").as_str()),
                "{id}"
            );
        }
        assert_eq!(exact_registry_class("game/fluid/mymod:oil"), None);
        assert_eq!(exact_registry_class("game/block/minecraft:water"), None);
    }

    /// `BlockPos.compareTo` reads only another position: a `Path` whose text
    /// spells a position key is no position, so its order is counted (`None`),
    /// never a silent `0` (#239's review B1; Java throws a CCE there).
    #[test]
    fn a_position_compares_only_with_a_position() {
        let Some(Value::Host(a)) = value("block-pos/1,2,3") else {
            panic!("a position is a handle");
        };
        let below = value("block-pos/1,1,9").expect("a position");
        let path = crate::runtime::host_path::path_value("block-pos/1,2,3");
        let mut nested = crate::runtime::MarkerText;
        assert_eq!(a.compare_to(&below, &mut nested).unwrap(), Some(1));
        assert_eq!(a.compare_to(&path, &mut nested).unwrap(), None);
    }

    /// A server's own objects end with it, its transients among them; built-in registries and
    /// their entries, values, the four transients that are no server's (second read B4) and
    /// the client's objects but its integrated server do not (`ends_with_the_server`).
    #[test]
    fn only_the_servers_own_objects_end_with_it() {
        let ends = |marker: &str| match value(marker) {
            Some(Value::Host(handle)) => ends_with_the_server(&handle),
            other => panic!("{marker} is no handle: {other:?}"),
        };
        for marker in [
            "game/server",
            "game/player-list",
            "game/player/00000000000000000000000000000001/1.0/42",
            "game/player/00000000000000000000000000000001",
            "game/entity/57",
            "game/level/minecraft:overworld",
            "game/level/demo:mine",
            "game/commands",
            "game/rules/main",
            "game/registries/main",
            "game/registries/layered",
            "game/registry/minecraft:enchantment",
            "game/saved-data/storage",
            "game/world-border/minecraft:overworld",
            "game/recipe-manager",
            "game/damage/1",
            "game/damage/minecraft:generic",
            "game/connection/00000000000000000000000000000001",
            "game/packet-sender/00000000000000000000000000000001",
            "game/stack/00000000000000000000000000000001/main",
            "game/block-hit/1,2,3/UP",
            "game/unknown/hand",
            "game/unknown/level",
            "game/entity-hit/0",
            "game/hand/0",
            "game/carried-slot-access/7",
            "game/destroyed-item-entity/7",
            "game/dropped-item-entity/7",
            // A family no model has given a row: a later use is refused and counted.
            "game/some-new-family/1",
            "client/integrated-server",
        ] {
            assert!(ends(marker), "{marker} outlived its server");
        }
        // The server's command objects end with it; the client's dispatcher and build
        // context, and the arena's nodes and permission values, stay.
        let brigadier = |value: Value| match value {
            Value::Host(handle) => ends_with_the_server(&handle),
            other => panic!("{other:?} is no handle"),
        };
        assert!(brigadier(crate::runtime::host_brigadier::dispatcher()));
        assert!(brigadier(crate::runtime::host_brigadier::build_context()));
        assert!(brigadier(crate::runtime::host_brigadier::context(3)));
        assert!(brigadier(crate::runtime::host_brigadier::source(3, 0)));
        assert!(!brigadier(crate::runtime::host_brigadier::client_dispatcher()));
        assert!(!brigadier(crate::runtime::host_brigadier::client_build_context()));
        assert!(!brigadier(crate::runtime::host_brigadier::node(
            0,
            crate::runtime::host_brigadier::ROOT,
            ""
        )));
        assert!(!brigadier(crate::runtime::host_brigadier::permission(
            crate::runtime::host_brigadier::REQUIRES,
            2
        )));
        for marker in [
            "game/registry/minecraft:item",
            "game/registry/minecraft:block",
            "game/registry/minecraft:menu",
            "game/item/minecraft:stone",
            "game/block/minecraft:stone",
            "game-rule/minecraft:keep_inventory",
            "block-pos/1,2,3",
            "client/stack/main",
            "client/level",
            "client/player",
            "client/minecraft",
            // The transients that are no server's (B4): `Stats.ITEM_*`, `StatType.get`'s
            // cached `Stat`, `Bees.EMPTY` and the client's frame pick.
            "game/stat-type/minecraft:used",
            "game/stat-type/minecraft:crafted",
            "game/stat/minecraft:used/minecraft:stone",
            "game/bees/EMPTY",
            "game/hit-result/block/1,2,3/1,2,3/UP",
            // A static final of the game, not of a server.
            "game/pack-source/BUILT_IN",
            "game/hit-result/miss/0,0,0",
        ] {
            assert!(!ends(marker), "{marker} ended with the server");
        }
    }

    /// A stopped server's state is the host's no longer (`StdHost::end_server`): its levels,
    /// its players' menu facts, its levels' seeded streams and its entities' sound facts go,
    /// while the client's level streams and facts stay.
    #[test]
    fn the_host_forgets_a_stopped_servers_state() {
        let mut host = crate::runtime::StdHost::new();
        host.levels.push(crate::runtime::events::FacadeLevel {
            id: "minecraft:overworld".into(),
            ..Default::default()
        });
        host.block_use
            .facts
            .insert(1, crate::runtime::live_menu::MenuPlayerFacts::default());
        // A player's menu state (its `containerCounter`, re-review MA2) and its NeoForge
        // attachment map: both live on the stopped server's `ServerPlayer`.
        host.block_use.players.insert(
            1,
            crate::runtime::block_use::PlayerMenus {
                incarnation: (1, 0),
                counter: Some(3),
                open: None,
                inventory: None,
                close_sent: false,
            },
        );
        crate::runtime::neoforge_attachments::allocate_for_test(&mut host, 1);
        host.seed_server_level_randoms("minecraft:overworld", 1, 2);
        host.seed_client_level_randoms(3, 4);
        host.mark_sound_stream_unknown(crate::runtime::level_sound::ANY_SERVER_LEVEL_SOUND_STREAM);
        let player = "game/player/00000000000000000000000000000001/1.0";
        host.set_entity_sound_facts(player, Default::default());
        host.set_entity_sound_facts("client/player", Default::default());

        host.end_server();

        assert!(host.levels.is_empty(), "the stopped server's levels stayed");
        assert!(
            host.block_use.facts.is_empty(),
            "a stopped player's facts stayed"
        );
        assert!(
            host.block_use.players.is_empty(),
            "a stopped player's menu state stayed (reset_player_menus)"
        );
        assert!(
            !crate::runtime::neoforge_attachments::allocated_for_test(&host, 1),
            "a stopped player's attachment map stayed (reset_attachment_values)"
        );
        let server_level = "game/level/minecraft:overworld";
        assert!(
            !host
                .level_sound
                .level_random_handles
                .contains_key(server_level)
        );
        assert!(
            !host
                .level_sound
                .level_sound_seeds
                .contains_key(server_level)
        );
        assert!(
            host.sound_stream_known(server_level),
            "the next server's level stream stayed unknown"
        );
        assert!(!host.level_sound.entity_facts.contains_key(player));
        // The client's own stay.
        let client_level = crate::runtime::client_surface::LEVEL;
        assert!(
            host.level_sound
                .level_random_handles
                .contains_key(client_level)
        );
        assert!(
            host.level_sound
                .level_sound_seeds
                .contains_key(client_level)
        );
        assert!(host.level_sound.entity_facts.contains_key("client/player"));
    }

    /// The first client join is no second one; every later join counts once, under its name,
    /// and counts nothing else (r22 second read B8).
    #[test]
    fn every_client_join_after_the_first_is_counted_once() {
        let mut host = crate::runtime::StdHost::new();
        host.note_client_join();
        assert_eq!(host.unknown_host_call_count(), 0, "the first join counted");
        for joins in 1..=2 {
            host.note_client_join();
            assert_eq!(host.unknown_host_call_count(), joins);
        }
        assert_eq!(
            host.unknown_host_calls(),
            vec![(format!("bridge: {SECOND_CLIENT_JOIN}"), 2)]
        );
    }

    /// The host's reset decides by the bridge's rule (second read M3): a key the rule keeps
    /// (the client's frame pick, the client's level) keeps its rows.
    #[test]
    fn the_host_reset_follows_the_release_rule() {
        for (key, ends) in [
            ("game/level/minecraft:overworld", true),
            ("game/player/00000000000000000000000000000001/1.0", true),
            ("game/entity/7", true),
            ("game/hit-result/miss/0,0,0", false),
            ("game/stat-type/minecraft:used", false),
            ("client/level", false),
            ("client/player", false),
            ("not a marker", false),
        ] {
            assert_eq!(key_ends_with_the_server(key), ends, "{key}");
        }
    }

    /// Every family names its kind; text of no game family names none.
    #[test]
    fn markers_name_their_kinds() {
        for (marker, kind) in [
            (
                "game/player/0000000000000000000000000000002a",
                HostKind::GameEntity,
            ),
            ("game/entity/7", HostKind::GameEntity),
            ("game/original-player/00", HostKind::GameEntity),
            ("client/player", HostKind::GameEntity),
            ("game/level/minecraft:overworld", HostKind::GameLevel),
            ("client/level", HostKind::GameLevel),
            ("game/server", HostKind::GameSingleton),
            ("game/rules/main", HostKind::GameSingleton),
            ("game/registries/layered", HostKind::GameSingleton),
            ("game/pack-source/BUILT_IN", HostKind::GameSingleton),
            (
                "game/dispense-behavior/minecraft:brush",
                HostKind::GameSingleton,
            ),
            (
                "game/world-border/minecraft:overworld",
                HostKind::GameSingleton,
            ),
            ("client/minecraft", HostKind::GameSingleton),
            ("client/default-language", HostKind::GameSingleton),
            ("client/option/fov", HostKind::GameSingleton),
            (
                "client/conditional-item-property-id-mapper",
                HostKind::GameSingleton,
            ),
            ("client/item-model-id-mapper", HostKind::GameSingleton),
            ("client/item-tint-source-id-mapper", HostKind::GameSingleton),
            ("client/range-select-id-mapper", HostKind::GameSingleton),
            (
                "client/select-item-property-id-mapper",
                HostKind::GameSingleton,
            ),
            (
                "client/special-model-renderer-id-mapper",
                HostKind::GameSingleton,
            ),
            ("game/item/minecraft:stone", HostKind::GameRegistryObject),
            (
                "game/block-state/minecraft:stone",
                HostKind::GameRegistryObject,
            ),
            ("game-rule/keep_inventory", HostKind::GameRegistryObject),
            (
                "client/mob-effect/minecraft:speed",
                HostKind::GameRegistryObject,
            ),
            ("block-pos/1,-2,3", HostKind::GameValue),
            ("level-resource/data", HostKind::GameValue),
            ("key-category/minecraft:misc", HostKind::GameValue),
            ("client/style/§4", HostKind::GameValue),
            ("game/damage/minecraft:generic", HostKind::GameTransient),
            ("game/unknown/player", HostKind::GameTransient),
            ("game/hand/0", HostKind::GameTransient),
            ("client/stack/main", HostKind::GameTransient),
            ("client/gui-graphics", HostKind::GameTransient),
            ("made/3", HostKind::GameTransient),
        ] {
            assert_eq!(kind_of(marker), Some(kind), "{marker}");
        }
        for text in [
            "hello",
            "list/3",
            "enum/a/B",
            "minecraft:stone",
            "demo/Main",
        ] {
            assert_eq!(kind_of(text), None, "{text}");
        }
    }

    /// A handle reads as the marker it replaces; text spelled like a `game/`
    /// marker is a jar's `String`, never read as the object (#156 P16e).
    #[test]
    fn text_reads_a_handle_and_never_forged_game_text() {
        let handle = value("game/player/2a").unwrap();
        assert_eq!(text(&handle).map(String::as_str), Some("game/player/2a"));
        let marker = Value::Ref(Some("game/player/2a".into()));
        assert_eq!(text(&marker), None);
        assert_eq!(text(&Value::Int(1)), None);
        assert_eq!(value("hello"), None);
    }

    /// One key, one object for the canonical kinds; values equal by key but
    /// two objects; transient objects never one by key.
    #[test]
    fn identity_follows_each_kind() {
        let same = |a: &Value, b: &Value| match (a, b) {
            (Value::Host(a), Value::Host(b)) => a.same_object(b),
            _ => unreachable!(),
        };
        let level = || value("game/level/minecraft:overworld").unwrap();
        assert_eq!(same(&level(), &level()), Some(true));
        let pos = || value("block-pos/1,2,3").unwrap();
        assert_ne!(same(&pos(), &pos()), Some(true));
        let damage = || value("game/damage/minecraft:generic").unwrap();
        assert_ne!(same(&damage(), &damage()), Some(true));
        // A server player is surely a `ServerPlayer` and every vanilla supertype.
        assert_eq!(
            declared_types("game/player/2a")[..2],
            [
                "net/minecraft/server/level/ServerPlayer",
                "net/minecraft/world/entity/player/Player"
            ]
        );
        assert_eq!(
            declared_types("block-pos/1,2,3"),
            &["net/minecraft/core/BlockPos"]
        );
        assert_eq!(
            declared_types("client/level"),
            &[
                "net/minecraft/client/multiplayer/ClientLevel",
                "net/minecraft/world/level/Level",
            ]
        );
    }

    /// A `GameRules` field's rule is exactly a `GameRule` (gamemodels r21): 26.3's `GameRule`
    /// is `final`, and the host makes a rule handle only for a field the jar declares, so the
    /// HotSpot bridge can hand out that exact class. Any other registry object (an `Item`, a
    /// `Block`, a client registry entry) is of many classes and keeps only its declared types.
    #[test]
    fn a_game_rule_is_exactly_a_game_rule() {
        let field = |name: &str| crate::runtime::MethodRef {
            owner: "net/minecraft/world/level/gamerules/GameRules".into(),
            name: name.into(),
            descriptor: "Lnet/minecraft/world/level/gamerules/GameRule;".into(),
        };
        let Some(Value::Host(rule)) = crate::runtime::facade_server::static_field(&field("KEEP_INVENTORY"))
        else {
            panic!("GameRules.KEEP_INVENTORY is a handle");
        };
        assert_eq!(rule.kind(), HostKind::GameRegistryObject);
        assert_eq!(
            rule.class(),
            Some("net/minecraft/world/level/gamerules/GameRule")
        );
        // No handle for a field 26.3's `GameRules` lacks.
        assert_eq!(
            crate::runtime::facade_server::static_field(&field("NOT_A_RULE")),
            None
        );
        for other in [
            "game/item/minecraft:stone",
            "game/block-state/minecraft:stone",
            "client/mob-effect/minecraft:speed",
        ] {
            let Some(Value::Host(handle)) = value(other) else {
                panic!("{other} is a handle");
            };
            assert_eq!(handle.kind(), HostKind::GameRegistryObject, "{other}");
            assert_eq!(handle.class(), None, "{other}");
        }
    }
}

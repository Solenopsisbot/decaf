//! The live Java menu bridge (#609 batch 3 item 4): a jar's menu, which the runtime runs with
//! Minecraft 26.3's own `AbstractContainerMenu` / `ItemCombinerMenu` bodies (`runtime/live_menu.rs`,
//! #652), shown and played on Sunrise as a blockless owned mod menu.
//!
//! # One authority
//!
//! The Java menu decides and Sunrise mirrors it. Every click Sunrise hears on a window this mod
//! opened for a Java menu reaches [`MenuPart::menu_clicked`], which hands the raw click (slot,
//! button, mode, as `ServerboundContainerClickPacket` carries them) to
//! [`runtime::NativeJar::click_player_menu`] and answers `Flow::Cancel`: Sunrise's own click
//! engine never moves a stack in these windows. What the Java click left (every menu slot, the
//! cursor, the player's inventory) is then written onto Sunrise, and its side effects (a stat,
//! recipe unlocks, drops, data slots) go out through Sunrise's matching calls. So vanilla's click
//! semantics, as #652 transcribed them, stay the one source of truth, including the mod's own
//! `createResult`, `onTake`, `quickMoveStack` and `mayPlace` overrides.
//!
//! Cancelling Sunrise's click also means Sunrise never tells other mods' `menu_slot_take` parts of
//! a take: that hook is the engine's to dispatch (its `BlockEntityScope` subject is built by the
//! game; a mod can't raise it). Each Java `Slot.onTake` is counted instead
//! (`sunrise#live_menu:menu_slot_take_not_dispatched`), so the gap shows.
//!
//! # The menu type
//!
//! The bake declares a jar's menu type from the menu its `MenuType` builds
//! ([`runtime::NativeJar::menu_type_declarations`]) only when the bytecode proves the layout can't
//! vary (`runtime/menu_structure.rs`): one owned slot per container slot, in Java's order, then
//! the player's 36 slots in vanilla's standard order, so a Java slot index is the Sunrise slot
//! index. It declares no `results`: a processing menu's close would make Sunrise return the
//! inputs itself, where the Java menu's `removed` decides that. Before a window opens, the live
//! Java menu's layout is compared with that declaration (built here the same way, once per jar
//! and type), and its initial data slot values (`sendInitialData`) are what the window opens
//! with: a mismatch, or data Decaf doesn't know, refuses the open (counted), never a mismatched
//! window. Every window a Java call opens (a block use's, a click's, a tick's, a close's) then
//! shows what the Java menu holds when the call ends, its slots and cursor, as vanilla's
//! `initMenu` sends them (`sendAllDataToRemote`) before the call's own `broadcastChanges`
//! ([`opened_window_contents`], [`show_contents`]).
//!
//! # The player
//!
//! Each call reads the player from Sunrise into [`runtime::MenuPlayerFacts`]: their 43 inventory
//! slots, selected hotbar slot, creative `instabuild`, position, eye position and block
//! interaction range, the block at the menu's `ContainerLevelAccess` position, their `tickCount`,
//! the menu's cursor, and their `containerCounter`, read fresh before every call that may open a
//! menu, so Java's window ids can't drift from Sunrise's. A fact Sunrise can't give stays
//! unknown, and the Java step that needs it counts.
//!
//! # Ticks
//!
//! 26.3 runs a player's menu twice a tick: `ServerPlayer.tick` (the level's entity tick)
//! `broadcastChanges` and checks `stillValid` (offsets 38-65, after `gameMode.tick`), and
//! `ServerPlayer.doTick` (the connection tick, after every level) checks `stillValid` again right
//! after `Player.tick` (offsets 18-38). The first runs at Sunrise's `entity_tick_pre` for the
//! player ([`entity_tick_pre`]; the player type is told alone, `entity_tick_each`), before
//! `gameMode.tick`: if that tick changes the block at the menu's position (a delayed break), the
//! check saw the block before the change, and `entity_tick_post` counts it. The second runs at
//! `player_tick_post` ([`player_tick`]), which Sunrise fires after the rest of `doTick` (its
//! food, statistics and score updates), none of which moves the player, changes a block or an
//! inventory slot: the facts the check reads are the ones vanilla's sees. A failed check closes
//! the Sunrise window after the Java close returned the cursor and inputs.
//!
//! # Closes
//!
//! A window that closes runs the Java close (`removed`, `clearContainer`) from `menu_removed`
//! ([`close_held`]) with the flags vanilla's `dropOrPlaceInInventory` reads, matching Sunrise's own
//! rule for its processing menus (`MenuRemoval::drops_items`, which the mod API doesn't carry):
//! a live player, or a dimension change, gets the inputs back; a dead player's close (Sunrise
//! closes a dead player's menu with `Killed`) is a removal for a reason other than a dimension
//! change, and one Sunrise tells after the player left (`menu_removed` follows the disconnect)
//! is a disconnect: both drop them, at the player's last known position when Sunrise has no
//! player to drop from. Sunrise already put the cursor back (or dropped it), so the call starts
//! from an empty one ([`runtime::MenuPlayerFacts::carried`]). A logout or respawn that reaches
//! this mod while a Java menu is still held closes it the same way first, so the player's new
//! `ServerPlayer` never loses what the old one's menu held: a respawn's close runs as the old
//! player, in its level and where it stood (`event.original`), removed with `KILLED` after a
//! death and with `CHANGED_DIMENSION` for the End's return ([`Removal::ChangedDimension`]).
//!
//! # Drops
//!
//! A Java drop goes out as the player's own throw (`drop_stack`). A throw Sunrise refuses (a mod
//! cancelled the toss, or the player died or left since the call read them) comes back, and is
//! put back as `Inventory.placeItemBackInInventory` would ([`place_back`]), or, with no live
//! player or no room, spawned where the player stood: a refused drop never loses items
//! (`sunrise#live_menu:drop_refused`, and `drop_refused_spawned` for a spawn).
//!
//! Nothing here names a mod.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use mod_api::{
    Flow, HostTransaction, ItemPlace, ItemResource, ItemStack, LevelRef, MenuClickedEvent,
    MenuPart, MenuRef, MenuRemovedEvent, MenuSlotBacking, PlayerRef, ServerHost, StatType,
    TransactionContext,
};

use crate::block_use::{self, MenuApplied};
use crate::game_dispatch::StateHandle;
use crate::level_random::run_with_level_random;
use crate::runtime::{
    self, BlockUsePlayerData, ContainerInput, ExecutionBudget, LiveMenuEffect, LiveMenuOutcome,
    MenuClick, MenuEffect, MenuLayout, MenuPlayerFacts, MenuSlotRole, PlayerContainer, SoundRecord,
    StdHost, Value,
};
use crate::sunrise_compat::{entity_id, player_entity};
use crate::{JAR_BUDGET, LOG, LoadedJar, State, caught};

/// What the bridge keeps between calls.
#[derive(Default)]
pub(crate) struct Bridge {
    /// Each player's last read: where a close finds them once Sunrise no longer can.
    seen: BTreeMap<u128, Seen>,
    /// Each jar's menu types as it declares them, by jar id then menu type id.
    layouts: BTreeMap<String, BTreeMap<String, Result<MenuLayout, String>>>,
    /// What each player's `ServerPlayer.tick` check read at `entity_tick_pre`.
    tick_facts: BTreeMap<u128, TickFacts>,
    /// Players who logged out while a jar held a Java menu for them, with their `ServerPlayer`'s
    /// game objects. `PlayerList.remove` posts the logout before `Player.remove` closes the
    /// menu, so the logout's listeners still see it held; the close (a disconnect's) runs from
    /// the removal hooks that follow ([`close_held`]), and only then is the old `ServerPlayer`
    /// forgotten ([`finish_disconnect`]).
    pub(crate) disconnecting: BTreeMap<u128, Vec<crate::runtime::GameObject>>,
}

impl Bridge {
    /// A new server: its players are new, and so are their positions.
    pub(crate) fn reset_server(&mut self) {
        self.seen.clear();
        self.tick_facts.clear();
    }
}

/// A player as the bridge last read them.
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    level: LevelRef,
    dimension: String,
    position: Option<[f64; 3]>,
    eye: Option<[f64; 3]>,
    name: String,
    entity_id: i32,
}

/// Why a window closed, as vanilla's `dropOrPlaceInInventory` reads it (`isRemoved`, its
/// `RemovalReason`, `hasDisconnected`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Removal {
    /// The player closed it, walked away or opened another: the inputs go back to the
    /// inventory.
    Live,
    /// The old `ServerPlayer` of the End's return went (`PlayerList.respawn` removes it with
    /// `CHANGED_DIMENSION` before it builds the new one): removed, but for a dimension change,
    /// so the inputs go back to its inventory, which the new player copies (`restoreFrom` with
    /// `keepEverything`).
    ChangedDimension,
    /// The player died (`Player.remove(KILLED)`): the inputs drop.
    Killed,
    /// The player left (`hasDisconnected()`): the inputs drop.
    Disconnected,
}

/// `Inventory`'s slots as `MenuPlayerFacts` and `PlayerRef::with_inventory` number them: 0-35
/// the items, 36-39 feet to head, 40 the off hand, 41 body, 42 saddle.
pub(crate) const INVENTORY_SLOTS: u32 = 43;

/// `Attributes.BLOCK_INTERACTION_RANGE`, which `Player.blockInteractionRange()` reads.
const BLOCK_INTERACTION_RANGE: &str = "minecraft:block_interaction_range";

/// The Sunrise [`MenuPart`] attached to each menu type a jar registered: the click half of the
/// bridge.
pub(crate) struct JavaMenuPart {
    state: Arc<Mutex<State>>,
    /// The state and dispatch gate, locked as the mod's own hooks lock them, for the close a
    /// `menu_removed` runs (`block_use::menu_closed`).
    handle: StateHandle,
}

impl JavaMenuPart {
    pub(crate) fn new(handle: StateHandle) -> Self {
        Self {
            state: handle.state(),
            handle,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[mod_api::sunrise_part]
impl MenuPart for JavaMenuPart {
    /// `ServerGamePacketListenerImpl.handleContainerClick` for a window showing a Java menu: the
    /// Java menu runs the click, Sunrise mirrors it, and Sunrise's own click is skipped.
    fn menu_clicked(&self, host: &mut dyn ServerHost, event: &mut MenuClickedEvent<'_>) -> Flow {
        let click = MenuClick {
            container_id: event.window,
            slot: event.slot,
            button: event.button,
            input: match container_input(event.mode) {
                Some(input) => input,
                None => {
                    // The packet's codec reads `ContainerInput` by id; no other id reaches Java.
                    let mut state = self.lock();
                    note_holder(
                        &mut state,
                        event.uuid,
                        event.window,
                        "sunrise#menu_clicked:mode",
                    );
                    return Flow::Cancel;
                }
            },
            // Sunrise owns the window's state ids and resends the menu after a cancelled
            // click: Decaf runs `broadcastChanges`, the matching-id branch.
            state_id_matches: true,
        };
        let prepared = {
            let mut state = self.lock();
            prepare(
                &mut state,
                host,
                event.uuid,
                event.window,
                Call::Click(click),
                None,
            )
        };
        let Some(prepared) = prepared else {
            // A window of a Java menu type no jar holds (its open was refused, or its Java menu
            // went away): Sunrise's own click would move mirrored stacks no menu stands behind.
            let mut state = self.lock();
            for jar in &mut state.jars {
                if jar
                    .host
                    .registrations()
                    .iter()
                    .any(|entry| entry.registry == "minecraft:menu" && entry.id == event.menu)
                {
                    jar.host
                        .note_unknown_game_hook("sunrise#menu_clicked:no_java_menu");
                }
            }
            return Flow::Cancel;
        };
        let applied = apply_and_show(host, &prepared, || self.lock());
        let mut state = self.lock();
        record(&mut state, prepared, applied);
        Flow::Cancel
    }

    /// `AbstractContainerMenu.removed` for a window of a Java menu type: the player closed it,
    /// walked out of reach, died, changed level, opened another menu, or left. The jar holding
    /// the Java menu runs its close (`block_use::menu_closed`). With
    /// `Hooks::player_container_close` this replaced the global `menu_closed` hook the pinned SDK removed: Sunrise asks this part
    /// only when this mod owns the menu type (its package is `served_by` this mod), and the
    /// later `player_container_close` finds the window already closed then.
    fn menu_removed(&self, host: &mut dyn ServerHost, event: &mut MenuRemovedEvent<'_>) {
        block_use::menu_closed(&self.handle, host, event.uuid, event.window);
    }
}

/// 26.3 `ContainerInput` by its `id()` (its ordinal), as the click packet carries it.
pub(crate) fn container_input(mode: i32) -> Option<ContainerInput> {
    Some(match mode {
        0 => ContainerInput::Pickup,
        1 => ContainerInput::QuickMove,
        2 => ContainerInput::Swap,
        3 => ContainerInput::Clone,
        4 => ContainerInput::Throw,
        5 => ContainerInput::QuickCraft,
        6 => ContainerInput::PickupAll,
        _ => return None,
    })
}

/// Count `hook_tag` on each jar that holds window `window` for the player.
fn note_holder(state: &mut State, uuid: u128, window: i32, hook_tag: &'static str) {
    for jar in &mut state.jars {
        if jar
            .host
            .player_open_menu(uuid)
            .is_some_and(|open| open.container_id == window)
        {
            jar.host.note_unknown_game_hook(hook_tag);
        }
    }
}

/// Which live-menu entry point a call runs.
pub(crate) enum Call {
    Click(MenuClick),
    /// `ServerPlayer.tick`'s `broadcastChanges` and `stillValid`.
    Tick,
    /// `ServerPlayer.doTick`'s second `stillValid`.
    Validity,
    /// `doCloseContainer` after Sunrise closed the window (`handleContainerClose`, or the
    /// player's removal).
    Close(Removal),
}

/// A stack the Java menu left somewhere, as Sunrise should show it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Desired {
    /// Write this (`None`: empty).
    Stack(Option<ItemStack>),
    /// Leave Sunrise's stack as it is: Java didn't change it.
    Keep,
    /// Java changed it to a stack the mod API can't carry (an opaque component): counted, left.
    Unconvertible,
}

/// One side effect of the Java call that Sunrise carries out with a call of its own.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SideEffect {
    /// `ServerPlayer.drop(stack, retainOwnership, prediction)`.
    Drop {
        stack: ItemStack,
        retain_ownership: bool,
    },
    /// `ServerPlayer.awardStat(type.get(value), amount)`.
    AwardStat {
        stat_type: StatType,
        key: String,
        amount: i32,
    },
    /// `ServerPlayer.awardRecipes`.
    AwardRecipes(Vec<String>),
    /// `DataSlot` `index` changed to `value` (`ClientboundContainerSetDataPacket`).
    Data { index: usize, value: i32 },
}

/// What one Java call asks of Sunrise: the state to mirror, then its side effects and the
/// opens and closes its Java made. Built under the state lock, carried out without it.
#[derive(Debug)]
pub(crate) struct Prepared {
    pub(crate) jar_index: usize,
    pub(crate) jar_id: String,
    pub(crate) uuid: u128,
    pub(crate) window: i32,
    /// Each menu slot, by Java (= Sunrise) index; empty when the menu is no longer held.
    pub(crate) slots: Vec<Desired>,
    /// The cursor; `Keep` leaves it.
    pub(crate) cursor: Desired,
    /// The player's inventory by `Inventory` number (43 entries), or nothing to write.
    pub(crate) inventory: Vec<(u32, Desired)>,
    pub(crate) effects: Vec<SideEffect>,
    pub(crate) menu_effects: Vec<MenuEffect>,
    /// Hook tags counted while building this (an effect Sunrise has no call for).
    pub(crate) counted: Vec<&'static str>,
    pub(crate) unknown_host_calls: BTreeMap<String, usize>,
    /// The key in `unknown_host_calls` that only says where the call stopped: the whole click
    /// (or tick), counted because a step of it counted on its own
    /// (`LiveMenuOutcome::stopped_at_counted_step`).
    pub(crate) stopped_at_counted_step: Option<String>,
    pub(crate) failure: Option<String>,
    /// Where the player was, for a drop Sunrise has no player to make.
    pub(crate) seen: Option<Seen>,
    /// Whether the player can throw a drop themselves (`drop_stack`): alive and on the server.
    /// A dead or departed player's drop is spawned where they were instead (counted).
    pub(crate) throws_from_player: bool,
    /// The menus this call opened, checked against their types (`opening_check`).
    pub(crate) openings: Vec<block_use::Opening>,
    /// The server sounds the call played (and seeds it drew), in call order.
    pub(crate) sounds: Vec<SoundRecord>,
    /// The sound streams unknown before the call ran.
    pub(crate) sound_streams: BTreeSet<String>,
}

/// What carrying out a [`Prepared`] on Sunrise did.
#[derive(Debug, Default)]
pub(crate) struct Applied {
    /// Hook tags to count: writes Sunrise refused, effects it couldn't carry.
    pub(crate) counted: Vec<&'static str>,
    pub(crate) menu_applied: Vec<MenuApplied>,
    /// Why a sound of the call didn't go out, one entry per sound.
    pub(crate) sounds_counted: Vec<String>,
    /// The sound streams unknown after the call's sounds went out.
    pub(crate) sound_streams: BTreeSet<String>,
}

/// The player's facts as Sunrise gives them, with the Sunrise stacks they were read from (for
/// [`Desired::Keep`] decisions). `None` when Sunrise can't resolve the player.
pub(crate) struct PlayerRead {
    pub(crate) facts: MenuPlayerFacts,
    pub(crate) data: BlockUsePlayerData,
    pub(crate) dimension: Option<String>,
    pub(crate) seen: Option<Seen>,
}

/// Read what a live-menu call needs of `player` from Sunrise, converting stacks with `jar_host`.
/// `menu` is the window whose cursor the call starts from (`None`: keep the Java cursor, or
/// `Some(None)` for an already emptied one: a close).
pub(crate) fn read_player(
    host: &dyn ServerHost,
    jar_host: &mut StdHost,
    incarnation: Option<(u32, u32)>,
    (player, entity): (PlayerRef, mod_api::EntityRef),
    access_pos: Option<[i32; 3]>,
    container: PlayerContainer,
    cursor: Option<Option<MenuRef>>,
) -> PlayerRead {
    let living = host.living(entity);
    // A slot whose stack the mod API can't project, or a hotbar selection it can't read, leaves
    // the whole inventory unknown: the Java steps that read it count.
    let selected = player.selected_slot(host);
    let inventory = selected.and_then(|_| {
        player
            .with_inventory(host, |view| {
                (0..INVENTORY_SLOTS)
                    .map(|slot| match view.get(slot) {
                        None => Some(None),
                        Some(stack) => stack.project().map(Some),
                    })
                    .collect::<Option<Vec<Option<ItemStack>>>>()
            })
            .flatten()
    });
    let inventory = inventory.and_then(|stacks| {
        stacks
            .iter()
            .map(|stack| match stack {
                None => Some(StdHost::empty_item_stack()),
                Some(stack) => crate::client::runtime_stack_from_api(host, jar_host, None, stack),
            })
            .collect::<Option<Vec<Value>>>()
    });
    let access_block = access_pos.and_then(|pos| {
        let level = entity.level(host)?;
        let state = level.block_state(host, pos)?;
        let raw = host.block_state_string(state)?;
        let (id, properties) = block_use::parse_block_state_str(&raw);
        Some((id.to_owned(), properties))
    });
    let health = living.and_then(|living| living.health(host));
    let carried = match cursor {
        None => None,
        Some(None) => Some(StdHost::empty_item_stack()),
        Some(Some(menu)) => match menu.carried(host) {
            Some(None) => Some(StdHost::empty_item_stack()),
            Some(Some(stack)) => {
                crate::client::runtime_stack_from_api(host, jar_host, None, &stack)
            }
            None => None,
        },
    };
    let facts = MenuPlayerFacts {
        inventory,
        selected_slot: selected.map_or(0, |slot| slot as i32),
        instabuild: player.has_infinite_materials(host),
        eye_position: entity.eye_position(host),
        position: entity.position(host),
        block_interaction_range: living
            .and_then(|living| living.attribute_value(host, BLOCK_INTERACTION_RANGE)),
        access_block,
        // Sunrise resolved the player, so they are on the server's list: not removed, not
        // disconnected. A close decides those from why it closed (`Removal`).
        removed: false,
        removed_for_dimension_change: false,
        disconnected: false,
        dead: health.is_some_and(|health| health <= 0.0),
        tick_count: entity.tick_count(host),
        carried,
    };
    let data = BlockUsePlayerData {
        uuid: player.uuid(),
        name: player
            .name(host)
            .map(str::to_owned)
            .unwrap_or_else(|| "Player".to_owned()),
        entity_id: Some(entity_id(entity) as i32),
        incarnation,
        container,
        sneaking: entity.is_shift_key_down(host).unwrap_or(false),
        spectator: player.is_spectator(host).unwrap_or(false),
        main_hand: None,
        off_hand: None,
    };
    let level = entity.level(host);
    let seen = level.map(|level| Seen {
        level,
        dimension: level.dimension_id().to_owned(),
        position: facts.position,
        eye: facts.eye_position,
        name: data.name.clone(),
        entity_id: entity_id(entity) as i32,
    });
    PlayerRead {
        facts,
        data,
        dimension: level.map(|level| level.dimension_id().to_owned()),
        seen,
    }
}

/// A player whose `ServerPlayer` is gone (they left, or a respawn replaced the dead one), as
/// last seen: removed (and disconnected, for a disconnect), with no inventory to read (such a
/// close drops what it hands back).
fn departed_read(
    seen: &Seen,
    uuid: u128,
    incarnation: Option<(u32, u32)>,
    removal: Removal,
) -> PlayerRead {
    PlayerRead {
        facts: MenuPlayerFacts {
            eye_position: seen.eye,
            position: seen.position,
            removed: removal != Removal::Live,
            removed_for_dimension_change: removal == Removal::ChangedDimension,
            disconnected: removal == Removal::Disconnected,
            carried: Some(StdHost::empty_item_stack()),
            ..MenuPlayerFacts::default()
        },
        data: BlockUsePlayerData {
            uuid,
            name: seen.name.clone(),
            entity_id: Some(seen.entity_id),
            incarnation,
            container: PlayerContainer::Inventory,
            sneaking: false,
            spectator: false,
            main_hand: None,
            off_hand: None,
        },
        dimension: Some(seen.dimension.clone()),
        seen: Some(seen.clone()),
    }
}

/// The raw block state at the held menu's access position, as Sunrise spells it.
fn access_block_now(
    host: &dyn ServerHost,
    entity: mod_api::EntityRef,
    pos: [i32; 3],
) -> Option<String> {
    let level = entity.level(host)?;
    let state = level.block_state(host, pos)?;
    host.block_state_string(state)
}

/// Run `call` on the Java menu window `window` that a jar holds for the player, under the state
/// lock: what Sunrise should mirror. `None` when no jar holds that window.
///
/// Everything the call reads of Sunrise is read first; the Java call then runs with the player's
/// level's live random stream lent (`level_random.rs`), so `level.getRandom()` draws from it.
pub(crate) fn prepare(
    state: &mut State,
    host: &mut dyn ServerHost,
    uuid: u128,
    window: i32,
    call: Call,
    departed: Option<Seen>,
) -> Option<Prepared> {
    let jar_index = state.jars.iter().position(|jar| {
        jar.host
            .player_open_menu(uuid)
            .is_some_and(|open| open.container_id == window)
    })?;
    let incarnation = state.lives.get(&uuid).copied();
    let access_pos = state.jars[jar_index]
        .host
        .player_open_menu(uuid)?
        .access_pos;
    let live = host
        .player(uuid)
        .and_then(|player| player_entity(player, host).map(|entity| (player, entity)));
    let gone = departed.is_some() || live.is_none();
    let read = match (live, &call) {
        // The old `ServerPlayer` of a respawn, where it was (`event.original`). The End's
        // return keeps everything (`restoreFrom(old, true)`): the new player's inventory is the
        // old one's, read live below.
        (player, Call::Close(removal))
            if departed.is_some()
                && (*removal != Removal::ChangedDimension || player.is_none()) =>
        {
            departed_read(departed.as_ref()?, uuid, incarnation, *removal)
        }
        (Some((player, entity)), _) => {
            let jar = &mut state.jars[jar_index];
            // `ServerPlayer.containerCounter` is Sunrise's, read fresh: whatever opened since
            // (a crafting table, a merchant, another mod) moved it, and a Java `openMenu` this
            // call makes takes the id Sunrise's next open takes.
            if let Some(counter) = player.container_counter(&*host) {
                jar.host.server_player_container_opened(uuid, Some(counter));
            }
            let menu = player
                .container_menu(&*host)
                .filter(|menu| menu.container_id(&*host) == Some(window));
            let (container, cursor) = match call {
                // Sunrise already put the cursor back into the inventory (or dropped it).
                Call::Close(_) => (PlayerContainer::Inventory, Some(None)),
                _ => (PlayerContainer::Open(window), menu.map(Some)),
            };
            let mut read = read_player(
                &*host,
                &mut jar.host,
                incarnation,
                (player, entity),
                access_pos,
                container,
                cursor,
            );
            match call {
                // `Player.remove(KILLED)`: removed, for a reason other than a dimension change.
                Call::Close(Removal::Killed) => read.facts.removed = true,
                // `Player.remove(CHANGED_DIMENSION)` of the old player, in its level and where
                // it stood (`event.original`); what it throws is spawned there.
                Call::Close(Removal::ChangedDimension) => {
                    read.facts.removed = true;
                    read.facts.removed_for_dimension_change = true;
                    if let Some(original) = &departed {
                        read.facts.position = original.position;
                        read.facts.eye_position = original.eye;
                        read.dimension = Some(original.dimension.clone());
                        read.seen = Some(original.clone());
                    }
                }
                Call::Close(Removal::Disconnected) => {
                    read.facts.removed = true;
                    read.facts.disconnected = true;
                }
                _ => {}
            }
            // Where the old player stood is not where the new one is seen.
            if departed.is_none()
                && let Some(seen) = read.seen.clone()
            {
                state.live_menus.seen.insert(uuid, seen);
            }
            read
        }
        (None, Call::Close(removal)) => match state.live_menus.seen.get(&uuid) {
            Some(seen) => departed_read(seen, uuid, incarnation, *removal),
            None => {
                state.jars[jar_index]
                    .host
                    .note_unknown_game_hook("sunrise#live_menu:departed_unseen");
                return None;
            }
        },
        (None, _) => {
            state.jars[jar_index]
                .host
                .note_unknown_game_hook("sunrise#live_menu:player_unavailable");
            return None;
        }
    };
    let jar = &mut state.jars[jar_index];
    // The menu's own slots, the only ones Sunrise's `menu_slot_take` hears a take from.
    let owned_slots = jar
        .host
        .held_menu_layout(uuid)
        .map(|layout| layout.owned_slots())
        .ok();
    let Some(dimension) = read.dimension.clone() else {
        jar.host
            .note_unknown_game_hook("sunrise#live_menu:unknown_level");
        return None;
    };
    let budget = ExecutionBudget::within(JAR_BUDGET);
    let label = format!("{} menu {window}", jar.row.id);
    // The level Java is handed (`dimension`) is the one the player was read in.
    let level = read.seen.as_ref().map(|seen| seen.level);
    // The server sounds the call plays go out on Sunrise after it, in call order, each seed
    // drawn from Sunrise's own sound-seed stream (`sound.rs`), as a command's do. These are the
    // streams as they stood before the call.
    let mut sound_streams = jar.host.unknown_sound_streams().clone();
    jar.host.set_host_deferred_server_sound_seeds(true);
    let native = &jar.jar;
    let ran = run_with_level_random(host, level, &dimension, &mut jar.host, |jar_host| {
        caught(&label, || match &call {
            Call::Click(click) => native.click_player_menu(
                jar_host,
                &read.data,
                &dimension,
                &read.facts,
                click,
                &budget,
            ),
            Call::Tick => native.tick_player_menu(
                jar_host,
                &read.data,
                &dimension,
                &read.facts,
                window,
                &budget,
            ),
            Call::Validity => native.check_player_menu_valid(
                jar_host,
                &read.data,
                &dimension,
                &read.facts,
                window,
                &budget,
            ),
            Call::Close(_) => native.close_player_menu_live(
                jar_host,
                &read.data,
                &dimension,
                &read.facts,
                window,
                &budget,
            ),
        })
    });
    jar.host.set_host_deferred_server_sound_seeds(false);
    let sounds = jar.host.take_sound_records();
    for line in jar.host.take_stdout().lines() {
        log::info!("{LOG}: {}: {line}", jar.row.id);
    }
    let outcome = match ran {
        Ok(Ok(Some(outcome))) => Some(outcome),
        Ok(Ok(None)) => None,
        Ok(Err(error)) => {
            jar.row
                .block_use
                .note_failure(format!("menu call: {error}"), &BTreeMap::new());
            log::warn!("{LOG}: {}: menu {window} call failed: {error}", jar.row.id);
            None
        }
        Err(panic) => {
            jar.row
                .block_use
                .note_failure(format!("menu call: panicked: {panic}"), &BTreeMap::new());
            log::warn!(
                "{LOG}: {}: menu {window} call panicked: {panic}",
                jar.row.id
            );
            None
        }
    };
    let Some(outcome) = outcome else {
        // Nothing of the call is carried out, its sounds included: each is counted, but the
        // seeds Java drew for them are drawn from Sunrise all the same, in call order, so the
        // stream stays in step (#661's rule, as a failed game hook's are).
        crate::sound::replay_unplayed_server_sounds(
            host,
            &sounds,
            &mut sound_streams,
            |reason| jar.host.note_unknown_game_hook(reason),
            "live menu sound of a call that did not finish",
        );
        crate::sound::share_unknown_sound_streams([&mut jar.host], &sound_streams);
        return None;
    };
    // A menu this call opened (a click's, or a `removed` that opens another) is checked before
    // its window opens, as a block use's is, with the initial data its `initMenu` sent.
    let opening_effects = outcome
        .menu_effects
        .iter()
        .any(|effect| matches!(effect, MenuEffect::Opened(_)))
        .then(|| outcome.effects.clone());
    let mut prepared = mirror(
        jar,
        &*host,
        jar_index,
        uuid,
        window,
        &read.facts,
        outcome,
        owned_slots,
    );
    prepared.seen = read.seen;
    prepared.sounds = sounds;
    prepared.sound_streams = sound_streams;
    prepared.throws_from_player = !gone
        && !read.facts.dead
        && !matches!(call, Call::Close(Removal::Killed | Removal::Disconnected));
    if let Some(effects) = opening_effects {
        prepared.openings = opening_check(state, jar_index, uuid, &effects)
            .into_iter()
            .collect();
    }
    Some(prepared)
}

/// Turn a call's outcome into what Sunrise shows and does: the state Java left, converted to
/// mod API stacks, and its effects.
#[allow(clippy::too_many_arguments)]
fn mirror(
    jar: &mut LoadedJar,
    host: &dyn ServerHost,
    jar_index: usize,
    uuid: u128,
    window: i32,
    facts: &MenuPlayerFacts,
    outcome: LiveMenuOutcome,
    owned_slots: Option<usize>,
) -> Prepared {
    let mut counted = Vec::new();
    let desired = |value: &Value, before: Option<&Value>, counted: &mut Vec<&'static str>| {
        if before == Some(value) {
            // The very Java object the call started from: unchanged.
            return Desired::Keep;
        }
        match jar.host.item_stack_is_empty(value) {
            Some(true) => Desired::Stack(None),
            _ => match crate::client::api_stack(host, &jar.host, value) {
                Some(stack) => Desired::Stack(Some(stack)),
                None => {
                    counted.push("sunrise#live_menu:unconvertible_stack");
                    Desired::Unconvertible
                }
            },
        }
    };
    let slots = outcome
        .slots
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|stack| desired(stack, None, &mut counted))
        .collect();
    let cursor = match &outcome.carried {
        Some(carried) => desired(carried, facts.carried.as_ref(), &mut counted),
        // The menu is no longer held: its `removed` cleared the cursor
        // (`AbstractContainerMenu.removed` offsets 23-38).
        None => Desired::Stack(None),
    };
    let inventory = match (&outcome.inventory, &facts.inventory) {
        (Some(after), Some(before)) => after
            .iter()
            .enumerate()
            .map(|(slot, stack)| (slot as u32, desired(stack, before.get(slot), &mut counted)))
            .filter(|(_, desired)| *desired != Desired::Keep)
            .collect(),
        _ => Vec::new(),
    };
    let mut effects = Vec::new();
    for effect in &outcome.effects {
        match effect {
            // The packets of vanilla's synchronizer and inventory send: the state above is
            // what they carried, and Sunrise syncs its own window.
            LiveMenuEffect::InitialData { .. }
            | LiveMenuEffect::SlotChanged { .. }
            | LiveMenuEffect::CarriedChanged { .. }
            | LiveMenuEffect::InventorySlotSent { .. }
            // `closeContainer`'s packet: the close is one of `menu_effects`.
            | LiveMenuEffect::Closed { .. } => {}
            // `CriteriaTriggers.INVENTORY_CHANGED` for a changed inventory slot: Sunrise fires
            // its own `inventory_changed` whenever the inventory changes, which the writes do.
            LiveMenuEffect::InventoryChangedCriterion { .. } => {}
            LiveMenuEffect::DataChanged { index, value, .. } => match usize::try_from(*index) {
                Ok(index) => effects.push(SideEffect::Data {
                    index,
                    value: *value,
                }),
                Err(_) => counted.push("sunrise#live_menu:data_slot"),
            },
            LiveMenuEffect::Drop {
                stack,
                retain_ownership,
                prediction: _,
            } => {
                // `drop_stack` throws as `Player.drop` does, but whether it swings for the
                // player's own client (`Prediction`) and awards `ITEM_DROPPED`/`DROP` for a
                // retained drop (`ServerPlayer.drop` offsets 9-62) isn't in its contract: the
                // stack goes out (it must not vanish) and the drop is counted.
                counted.push("sunrise#live_menu:drop");
                match api_from_components(host, stack) {
                    Some(stack) => effects.push(SideEffect::Drop {
                        stack,
                        retain_ownership: *retain_ownership,
                    }),
                    None => counted.push("sunrise#live_menu:unconvertible_stack"),
                }
            }
            LiveMenuEffect::AwardStat {
                stat_type,
                value,
                amount,
            } => match stat_type_of(stat_type) {
                Some(stat_type) => effects.push(SideEffect::AwardStat {
                    stat_type,
                    key: value.clone(),
                    amount: *amount,
                }),
                None => counted.push("sunrise#live_menu:stat_type"),
            },
            // `CriteriaTriggers.RECIPE_CRAFTED`: Sunrise lends mods their own triggers only
            // (`trigger_criterion` refuses `minecraft:`), so vanilla's can't be fired.
            LiveMenuEffect::RecipeCrafted { .. } => {
                counted.push("sunrise#live_menu:recipe_crafted_trigger")
            }
            LiveMenuEffect::AwardRecipes { recipes } => {
                effects.push(SideEffect::AwardRecipes(recipes.clone()))
            }
            // `Slot.onTake` on one of the menu's own slots: where Sunrise would tell
            // `menu_slot_take` parts of the take (it never tells takes from the player's
            // inventory). The engine dispatches that hook (a mod can't), and this click is the
            // Java menu's, so no part hears it: counted per take, so the gap shows. A take from
            // a slot Decaf can't place is counted too.
            LiveMenuEffect::SlotTaken { slot } => {
                let own = match (slot, owned_slots) {
                    (Some(slot), Some(owned)) => usize::try_from(*slot).is_ok_and(|s| s < owned),
                    _ => true,
                };
                if own {
                    counted.push("sunrise#live_menu:menu_slot_take_not_dispatched");
                }
            }
        }
    }
    Prepared {
        jar_index,
        jar_id: jar.row.id.clone(),
        uuid,
        window,
        slots,
        cursor,
        inventory,
        effects,
        menu_effects: outcome.menu_effects,
        counted,
        unknown_host_calls: outcome.unknown_host_calls,
        stopped_at_counted_step: outcome.stopped_at_counted_step,
        failure: outcome.failure,
        seen: None,
        throws_from_player: true,
        openings: Vec::new(),
        sounds: Vec::new(),
        sound_streams: BTreeSet::new(),
    }
}

/// A stack an effect reported (`StackComponents`) as a mod API stack.
fn api_from_components(
    host: &dyn ServerHost,
    stack: &runtime::StackComponents,
) -> Option<ItemStack> {
    if stack.opaque_components || stack.count <= 0 {
        return None;
    }
    let mut scratch = StdHost::new();
    let value = scratch.make_host_item_stack_with_components(
        None,
        &stack.item_id,
        stack.count,
        stack.patch.clone(),
        false,
        Vec::new(),
    );
    crate::client::api_stack(host, &scratch, &value)
}

/// A vanilla `StatType` registry id as Sunrise's [`StatType`].
pub(crate) fn stat_type_of(id: &str) -> Option<StatType> {
    Some(match id {
        "minecraft:mined" => StatType::Mined,
        "minecraft:crafted" => StatType::Crafted,
        "minecraft:used" => StatType::Used,
        "minecraft:broken" => StatType::Broken,
        "minecraft:picked_up" => StatType::PickedUp,
        "minecraft:dropped" => StatType::Dropped,
        "minecraft:killed" => StatType::Killed,
        "minecraft:killed_by" => StatType::KilledBy,
        "minecraft:custom" => StatType::Custom,
        _ => return None,
    })
}

/// Carry a [`Prepared`] out on Sunrise without the state lock (the writes fire hooks this mod
/// listens to): the menu's owned slots and cursor, then the inventory, then the side effects, in
/// one transaction, then the opens and closes the Java call made.
pub(crate) fn apply(host: &mut dyn ServerHost, prepared: &Prepared) -> Applied {
    let mut applied = Applied::default();
    let player = host.player(prepared.uuid);
    let menu = player
        .and_then(|player| player.container_menu(&*host))
        .filter(|menu| menu.container_id(&*host) == Some(prepared.window));
    let written = host.transaction(|host, tx| {
        let mut counted = Vec::new();
        if let Some(menu) = menu {
            for (slot, desired) in prepared.slots.iter().enumerate() {
                // Only the menu's own slots: the player's are written as the inventory below.
                if !matches!(
                    menu.slot_backing(&*host, slot),
                    Some(MenuSlotBacking::Owned(_))
                ) {
                    continue;
                }
                let place = ItemPlace::MenuSlot { menu, slot };
                write_place(host, tx, &place, desired, &mut counted);
            }
            write_place(
                host,
                tx,
                &ItemPlace::PlayerCursor { menu },
                &prepared.cursor,
                &mut counted,
            );
        }
        for (slot, desired) in &prepared.inventory {
            let Desired::Stack(stack) = desired else {
                continue;
            };
            let written = player.is_some_and(|player| {
                player
                    .set_inventory_slot(host, *slot, stack.clone())
                    .is_ok()
            });
            if !written {
                counted.push("sunrise#live_menu:inventory_write_refused");
            }
        }
        for effect in &prepared.effects {
            match effect {
                SideEffect::Drop {
                    stack,
                    retain_ownership,
                } => match drop_in_world(
                    host,
                    player.filter(|_| prepared.throws_from_player),
                    prepared.seen.as_ref(),
                    stack,
                    *retain_ownership,
                ) {
                    Dropped::Thrown => {}
                    Dropped::Spawned => counted.push("sunrise#live_menu:drop_without_player_throw"),
                    Dropped::Refused(back) => {
                        counted.push("sunrise#live_menu:drop_refused");
                        let left = player
                            .filter(|player| alive(&*host, *player))
                            .map_or(Some(back.clone()), |player| {
                                place_back(host, tx, player, &back)
                            });
                        if let Some(left) = left {
                            match spawn_where_seen(host, prepared.seen.as_ref(), &left) {
                                true => counted.push("sunrise#live_menu:drop_refused_spawned"),
                                false => counted.push("sunrise#live_menu:drop_lost"),
                            }
                        }
                    }
                    Dropped::Nowhere => counted.push("sunrise#live_menu:drop_lost"),
                },
                SideEffect::AwardStat {
                    stat_type,
                    key,
                    amount,
                } => {
                    if !player
                        .is_some_and(|player| player.award_stat(host, *stat_type, key, *amount))
                    {
                        counted.push("sunrise#live_menu:award_stat_refused");
                    }
                }
                SideEffect::AwardRecipes(recipes) => {
                    let ids: Vec<&str> = recipes.iter().map(String::as_str).collect();
                    if !player.is_some_and(|player| player.award_recipes(host, &ids).is_some()) {
                        counted.push("sunrise#live_menu:award_recipes_refused");
                    }
                }
                SideEffect::Data { index, value } => match menu {
                    Some(menu) if menu.set_data_slot(host, *index, *value).is_ok() => {}
                    _ => counted.push("sunrise#live_menu:data_slot_refused"),
                },
            }
        }
        Ok::<_, ()>(counted)
    });
    match written {
        Ok(counted) => applied.counted.extend(counted),
        Err(_) => applied
            .counted
            .push("sunrise#live_menu:transaction_refused"),
    }
    // Vanilla sends a sound at the call; Sunrise's seeds come from their own stream, which no
    // write above draws directly, and each Java sound takes its seed here in Java's order. Not
    // claimed: a write above may make Sunrise play a sound of its own (an advancement reward's,
    // a level-up's) that takes its seed at the transaction's commit, before these, where
    // vanilla may have played it after one of them.
    let mut sound_streams = prepared.sound_streams.clone();
    crate::sound::apply_server_sounds(host, &prepared.sounds, &mut sound_streams, |reason| {
        applied.sounds_counted.push(reason.to_owned())
    });
    applied.sound_streams = sound_streams;
    applied.menu_applied = block_use::apply_menu_effects(
        host,
        prepared.uuid,
        &prepared.menu_effects,
        &prepared.openings,
    );
    applied
}

/// How a Java drop went out.
enum Dropped {
    /// The player threw it (`drop_stack`).
    Thrown,
    /// Sunrise refused the throw and handed the stack back, untouched (`drop_stack`'s
    /// `Some`): a mod cancelled the toss (`item_toss`), or the player died, went stale or left
    /// the level in place since the call was read. The caller puts it back
    /// ([`place_back`]), so a refused drop never loses items.
    Refused(ItemStack),
    /// The player is dead or gone, so nothing can throw it: spawned where they were.
    Spawned,
    /// Nowhere to put it.
    Nowhere,
}

/// `ServerPlayer.drop(stack, false, SERVER_ONLY)` for a Java drop. A live player throws it
/// through Sunrise's `drop_stack` (`player` given); what Sunrise refuses comes back
/// ([`Dropped::Refused`]) for the caller to put back. A dead or departed player (`player`
/// `None`) has no throw: vanilla's `createItemStackToDrop` would give the item a velocity from
/// the player's rotation and three `nextFloat`s of the player's random, which no fact here
/// carries, so it is spawned at the player's last known `(x, eyeY - 0.3, z)` with the 40-tick
/// pickup delay a player's throw has, its own motion (counted by the caller), so nothing is
/// lost.
fn drop_in_world(
    host: &mut dyn ServerHost,
    player: Option<PlayerRef>,
    seen: Option<&Seen>,
    stack: &ItemStack,
    retain_ownership: bool,
) -> Dropped {
    if let Some(player) = player {
        return match player.drop_stack(host, stack.clone(), retain_ownership) {
            Ok(None) => Dropped::Thrown,
            Ok(Some(back)) => Dropped::Refused(back),
            // `drop_stack` refuses only with the stack back; an error is put back as the stack
            // the drop was given, which Sunrise did not take.
            Err(_) => Dropped::Refused(stack.clone()),
        };
    }
    if spawn_where_seen(host, seen, stack) {
        Dropped::Spawned
    } else {
        Dropped::Nowhere
    }
}

/// Spawn `stack` at the player's last known `(x, eyeY - 0.3, z)` with a player throw's 40-tick
/// pickup delay (see [`drop_in_world`]). False when where they were is unknown or Sunrise
/// refuses the spawn.
fn spawn_where_seen(host: &mut dyn ServerHost, seen: Option<&Seen>, stack: &ItemStack) -> bool {
    let Some((level, position, eye)) =
        seen.and_then(|seen| Some((seen.level, seen.position?, seen.eye?)))
    else {
        return false;
    };
    matches!(
        level.spawn_item(
            host,
            position[0],
            eye[1] - 0.3,
            position[2],
            stack.clone(),
            40
        ),
        Ok(Some(_))
    )
}

/// Whether `player` is on the server and alive: a stack Sunrise refused to throw for them can
/// go back into their inventory. A dead player's inventory has already dropped its loot, so
/// a refused drop of theirs is spawned where they were instead.
fn alive(host: &dyn ServerHost, player: PlayerRef) -> bool {
    player_entity(player, host)
        .and_then(|entity| host.living(entity))
        .and_then(|living| living.health(host))
        .is_some_and(|health| health > 0.0)
}

/// `ItemPlace::PlayerSlot`'s number for the off hand (`Inventory` slot 40).
const OFFHAND_PLACE: i32 = -106;

/// `Inventory.placeItemBackInInventory(stack)` for a drop Sunrise refused: the stack joins the
/// first stack with room for it (`getSlotWithRemainingSpace`: the selected hotbar slot, the off
/// hand, then main slots 0..36, each only when it holds the same item and components with room
/// left), then the first empty main slot (`getFreeSlot`), until it is all placed. The joins go
/// through Sunrise's item places, so the stack size and component rules are Sunrise's. What
/// fits nowhere is returned: vanilla throws it (`player.drop(stack, false)`), which is the toss
/// Sunrise just refused, so the caller spawns it where the player stands instead (counted).
fn place_back(
    host: &mut dyn ServerHost,
    tx: &TransactionContext,
    player: PlayerRef,
    stack: &ItemStack,
) -> Option<ItemStack> {
    let resource = ItemResource::of(stack);
    let mut left = stack.count();
    let uuid = player.uuid();
    let selected = player
        .selected_slot(&*host)
        .and_then(|slot| i32::try_from(slot).ok());
    let joining = selected
        .into_iter()
        .chain([OFFHAND_PLACE])
        .chain(0..MAIN_SLOTS);
    for slot in joining {
        if left == 0 {
            break;
        }
        let place = ItemPlace::PlayerSlot { player: uuid, slot };
        let joins = place
            .with_stack(host, |view| view.project())
            .flatten()
            .is_some_and(|held| resource.matches(&held));
        if joins {
            left -= place
                .insert(host, tx, &resource, left)
                .unwrap_or(0)
                .min(left);
        }
    }
    for slot in 0..MAIN_SLOTS {
        if left == 0 {
            break;
        }
        let place = ItemPlace::PlayerSlot { player: uuid, slot };
        if place.amount(host) == 0 {
            left -= place
                .insert(host, tx, &resource, left)
                .unwrap_or(0)
                .min(left);
        }
    }
    (left > 0).then(|| resource.to_stack(left)).flatten()
}

/// `Inventory.items`' size: the main slots `placeItemBackInInventory` fills (0..9 the hotbar).
const MAIN_SLOTS: i32 = 36;

/// Make `place` hold `desired`: take out what is there (unless it is already that stack), then
/// put the stack in. A write Sunrise takes only in part is counted.
fn write_place(
    host: &mut dyn ServerHost,
    tx: &TransactionContext,
    place: &ItemPlace,
    desired: &Desired,
    counted: &mut Vec<&'static str>,
) {
    let want = match desired {
        Desired::Stack(stack) => stack.as_ref(),
        Desired::Keep | Desired::Unconvertible => return,
    };
    let held = place.amount(host);
    let have = place.with_stack(host, |view| view.project()).flatten();
    if held > 0 && have.is_none() {
        counted.push("sunrise#live_menu:unreadable_slot");
        return;
    }
    if have.as_ref() == want {
        return;
    }
    if let Some(have) = &have {
        let taken = place.extract(host, tx, &ItemResource::of(have), have.count());
        if !matches!(taken, Ok(count) if count == have.count()) {
            counted.push("sunrise#live_menu:slot_write_refused");
            return;
        }
    }
    if let Some(want) = want {
        let put = place.insert(host, tx, &ItemResource::of(want), want.count());
        if !matches!(put, Ok(count) if count == want.count()) {
            counted.push("sunrise#live_menu:slot_write_refused");
        }
    }
}

/// [`apply`], then what a window the call's opens showed must hold ([`opened_window_contents`],
/// [`show_contents`]). `lock` takes the state lock, which neither step holds while Sunrise runs
/// (its writes and closes fire hooks this mod listens to).
fn apply_and_show<G: std::ops::DerefMut<Target = State>>(
    host: &mut dyn ServerHost,
    prepared: &Prepared,
    lock: impl Fn() -> G,
) -> Applied {
    let mut applied = apply(host, prepared);
    let contents = opened_window_contents(
        &mut lock(),
        &*host,
        prepared.jar_index,
        &prepared.jar_id,
        prepared.uuid,
        &applied.menu_applied,
    );
    if let Some(contents) = contents {
        applied.counted.extend(show_contents(
            host,
            &prepared.jar_id,
            prepared.uuid,
            contents,
        ));
    }
    applied
}

/// Under the state lock: what a window Sunrise just opened for the Java menu the jar now holds
/// must show. Vanilla's `openMenu` runs `initMenu`, whose `setSynchronizer` sends everything
/// (`sendAllDataToRemote`: every slot, the carried stack, every data slot); the data slots went
/// with the open ([`block_use::Opening`]), and the slots and cursor are these: what the Java
/// menu holds when the call ends, which is what the client has once the call's own
/// `broadcastChanges` follow the initial send. `None` when no open of the call went out, or
/// the window shown is not the jar's held menu.
pub(crate) fn opened_window_contents(
    state: &mut State,
    host: &dyn ServerHost,
    jar_index: usize,
    jar_id: &str,
    uuid: u128,
    applied: &[MenuApplied],
) -> Option<(Prepared, Vec<MenuSlotRole>)> {
    let opened = applied.iter().any(|applied| {
        matches!(
            applied,
            MenuApplied::Opened {
                attempt: block_use::SunriseMenuAttempt::Opened(_),
                ..
            }
        )
    });
    let Some(MenuApplied::Shown(PlayerContainer::Open(window))) = applied.last() else {
        return None;
    };
    if !opened {
        return None;
    }
    let jar = state
        .jars
        .get_mut(jar_index)
        .filter(|jar| jar.row.id == jar_id)?;
    opening_contents(jar, host, jar_index, uuid, *window)
}

/// Without the state lock: check that Sunrise's new window lays the Java menu out as Java does
/// (the bake declared it from the same constructor; a mismatch closes the window, whose close
/// then runs the Java close), then write what the Java menu holds into it
/// ([`opened_window_contents`]). The hook tags to count.
pub(crate) fn show_contents(
    host: &mut dyn ServerHost,
    jar_id: &str,
    uuid: u128,
    (prepared, roles): (Prepared, Vec<MenuSlotRole>),
) -> Vec<&'static str> {
    let window = prepared.window;
    let menu = host
        .player(uuid)
        .and_then(|player| player.container_menu(&*host))
        .filter(|menu| menu.container_id(&*host) == Some(window));
    if !menu.is_some_and(|menu| window_matches(&*host, menu, &roles)) {
        log::warn!(
            "{LOG}: {jar_id}: Sunrise's window {window} does not lay out the Java menu's {} slots as Java does; closing it",
            roles.len()
        );
        if let Some(menu) = menu {
            menu.close_container(host);
        }
        return vec!["sunrise#openModMenu:layout_mismatch"];
    }
    let mut counted = prepared.counted.clone();
    counted.extend(apply(host, &prepared).counted);
    counted
}

/// Record a carried-out call on its jar: tallies, counted calls and hooks, and what Sunrise did
/// with the call's opens and closes.
pub(crate) fn record(state: &mut State, prepared: Prepared, applied: Applied) {
    let Some(jar) = state
        .jars
        .get_mut(prepared.jar_index)
        .filter(|jar| jar.row.id == prepared.jar_id)
    else {
        return;
    };
    jar.row.block_use.menu_calls += 1;
    crate::level_random::note_call_counts_stopped(
        &mut jar.row,
        &format!("menu {}", prepared.window),
        &prepared.unknown_host_calls,
        prepared.stopped_at_counted_step.as_deref(),
    );
    if let Some(failure) = &prepared.failure {
        // Vanilla's handler would throw too (`ReportedException("Container click")`); what the
        // Java menu did before it is mirrored all the same. The counted calls it made are
        // reported with it: one may have steered it.
        jar.row.block_use.note_failure(
            format!("menu call: {failure}"),
            &prepared.unknown_host_calls,
        );
        log::warn!(
            "{LOG}: {}: menu {} call threw: {failure}",
            jar.row.id,
            prepared.window
        );
    }
    for tag in prepared.counted.into_iter().chain(applied.counted) {
        jar.host.note_unknown_game_hook(tag);
    }
    for reason in &applied.sounds_counted {
        jar.host.note_unknown_game_hook(reason);
    }
    // A sound Sunrise refused leaves its stream unknown for this jar's next draw.
    crate::sound::share_unknown_sound_streams([&mut jar.host], &applied.sound_streams);
    for applied in applied.menu_applied {
        block_use::record_menu_outcome(jar, prepared.uuid, applied);
    }
}

/// The window a jar holds a Java menu in for the player, if any.
pub(crate) fn held_window(state: &State, uuid: u128) -> Option<i32> {
    state.jars.iter().find_map(|jar| {
        jar.host
            .player_open_menu(uuid)
            .map(|open| open.container_id)
    })
}

/// Whether any jar holds a Java menu for any player. `entity_tick_pre`/`_post` are told for every
/// ticking entity, so a player's tick looks nothing else up while no menu is held.
pub(crate) fn any_held(java: &crate::HorizonJava) -> bool {
    let state = java.lock();
    state.jars.iter().any(|jar| {
        state
            .lives
            .keys()
            .any(|uuid| jar.host.player_open_menu(*uuid).is_some())
    })
}

/// Run `call` on the player's held Java menu and carry it out: `false` when none is held.
fn run_held(java: &crate::HorizonJava, host: &mut dyn ServerHost, uuid: u128, call: Call) -> bool {
    let prepared = {
        let mut state = java.lock();
        let Some(window) = held_window(&state, uuid) else {
            return false;
        };
        prepare(&mut state, host, uuid, window, call, None)
    };
    if let Some(prepared) = prepared {
        let applied = apply_and_show(host, &prepared, || java.lock());
        record(&mut java.lock(), prepared, applied);
    }
    true
}

/// What a `stillValid` may read of the player and the menu's block, as Sunrise has it: compared
/// before and after the player's tick (`entity_tick_pre` / `entity_tick_post`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TickFacts {
    access_block: Option<String>,
    inventory: Option<Vec<Option<ItemStack>>>,
    selected: Option<usize>,
    position: Option<[f64; 3]>,
    eye: Option<[f64; 3]>,
    reach: Option<f64>,
    instabuild: Option<bool>,
    health: Option<f32>,
}

fn tick_facts(host: &dyn ServerHost, player: PlayerRef, access_pos: Option<[i32; 3]>) -> TickFacts {
    let entity = player_entity(player, host);
    let living = entity.and_then(|entity| host.living(entity));
    TickFacts {
        access_block: access_pos.and_then(|pos| access_block_now(host, entity?, pos)),
        inventory: player
            .with_inventory(host, |view| {
                (0..INVENTORY_SLOTS)
                    .map(|slot| match view.get(slot) {
                        None => Some(None),
                        Some(stack) => stack.project().map(Some),
                    })
                    .collect::<Option<Vec<Option<ItemStack>>>>()
            })
            .flatten(),
        selected: player.selected_slot(host),
        position: entity.and_then(|entity| entity.position(host)),
        eye: entity.and_then(|entity| entity.eye_position(host)),
        reach: living.and_then(|living| living.attribute_value(host, BLOCK_INTERACTION_RANGE)),
        instabuild: player.has_infinite_materials(host),
        health: living.and_then(|living| living.health(host)),
    }
}

/// `entity_tick_pre` for players about to tick: `ServerPlayer.tick`'s `broadcastChanges` and
/// first `stillValid` (offsets 38-65), with the facts the check read kept for
/// [`entity_tick_post`].
pub(crate) fn entity_tick_pre(
    java: &crate::HorizonJava,
    host: &mut dyn ServerHost,
    entity: u32,
    kind: &str,
) {
    // Nothing to check for other entities, or while no Java menu is held.
    if kind != "minecraft:player" || !any_held(java) {
        return;
    }
    if let Some(uuid) = ticking_player(host, entity, kind) {
        let access = {
            let state = java.lock();
            state
                .jars
                .iter()
                .find_map(|jar| jar.host.player_open_menu(uuid).map(|open| open.access_pos))
        };
        let (Some(access), Some(player)) = (access, host.player(uuid)) else {
            return;
        };
        let before = tick_facts(&*host, player, access);
        java.lock().live_menus.tick_facts.insert(uuid, before);
        run_held(java, host, uuid, Call::Tick);
    }
}

/// `entity_tick_post` for players that ticked: vanilla checks `stillValid` after `gameMode.tick`,
/// which the check at `entity_tick_pre` ran before. If anything it may read changed during the
/// tick (the block at the menu's position, a delayed break; the inventory or a held item, which
/// a jar `stillValid` override may read; the player's position, reach, mode or health), the
/// check may have answered differently: counted.
pub(crate) fn entity_tick_post(
    java: &crate::HorizonJava,
    host: &mut dyn ServerHost,
    entity: u32,
    kind: &str,
) {
    if let Some(uuid) = ticking_player(host, entity, kind) {
        let mut state = java.lock();
        let Some(before) = state.live_menus.tick_facts.remove(&uuid) else {
            return;
        };
        let Some(jar_index) = state
            .jars
            .iter()
            .position(|jar| jar.host.player_open_menu(uuid).is_some())
        else {
            return;
        };
        let access = state.jars[jar_index]
            .host
            .player_open_menu(uuid)
            .and_then(|open| open.access_pos);
        let Some(player) = host.player(uuid) else {
            return;
        };
        if tick_facts(&*host, player, access) != before {
            state.jars[jar_index]
                .host
                .note_unknown_game_hook("sunrise#live_menu:still_valid_before_game_mode_tick");
        }
    }
}

/// The ticking entity's UUID when it is a server player (`entity_tick_pre`/`_post` v5 tell one
/// entity per call, for every observed entity family, so the kind is checked before anything
/// else is looked up).
fn ticking_player(host: &dyn ServerHost, entity: u32, kind: &str) -> Option<u128> {
    if kind != "minecraft:player" {
        return None;
    }
    host.players()
        .server_players()
        .iter()
        .find(|player| player_entity(**player, host).map(entity_id) == Some(entity))
        .map(|player| player.uuid())
}

/// `ServerPlayer.doTick`'s second `stillValid` (offsets 18-38), from `player_tick_post`.
pub(crate) fn player_tick(java: &crate::HorizonJava, host: &mut dyn ServerHost, player: PlayerRef) {
    run_held(java, host, player.uuid(), Call::Validity);
}

/// Sunrise closed window `window` (the player closed it, walked away, died, or left): the jar
/// that holds its Java menu runs `doCloseContainer` with the flags vanilla would see. A player
/// whose logout was told, or whom Sunrise no longer has, left (Sunrise tells the close after
/// the logout, as `Player.remove` follows `PlayerList.remove`'s logout event); a player it still
/// has is a live close, or a killed one when they are dying (Sunrise closes a dead player's menu
/// with `MenuRemoval::Killed`). `false` when no jar holds that window.
pub(crate) fn close_held(
    java: &dyn crate::game_dispatch::LockState,
    host: &mut dyn ServerHost,
    uuid: u128,
    window: i32,
) -> bool {
    let disconnecting = java
        .lock_state()
        .live_menus
        .disconnecting
        .contains_key(&uuid);
    let removal = match host.player(uuid).and_then(|p| player_entity(p, host)) {
        // A player whose logout was told: `Player.remove` after `PlayerList.remove`'s logout,
        // whether or not Sunrise can still read them.
        _ if disconnecting => Removal::Disconnected,
        None => Removal::Disconnected,
        Some(entity) => {
            let dying = host
                .living(entity)
                .and_then(|living| living.health(&*host))
                .is_some_and(|health| health <= 0.0);
            if dying {
                Removal::Killed
            } else {
                Removal::Live
            }
        }
    };
    let prepared = {
        let mut state = java.lock_state();
        if held_window(&state, uuid) != Some(window) {
            return false;
        }
        prepare(&mut state, host, uuid, window, Call::Close(removal), None)
    };
    if let Some(prepared) = prepared {
        let applied = apply_and_show(host, &prepared, || java.lock_state());
        record(&mut java.lock_state(), prepared, applied);
    }
    if disconnecting {
        finish_disconnect(&mut java.lock_state(), uuid);
    }
    true
}

/// A logged-out player's menu closed: their old `ServerPlayer` is gone now, and so is what the
/// jars kept for it (its game objects, its menus), as `player_logged_out` does for a player who
/// held no Java menu.
pub(crate) fn finish_disconnect(state: &mut State, uuid: u128) {
    let Some(objects) = state.live_menus.disconnecting.remove(&uuid) else {
        return;
    };
    for object in &objects {
        crate::game_hooks::forget(state, object);
    }
    for jar in &mut state.jars {
        jar.host.server_player_removed(uuid);
    }
}

/// The player's `ServerPlayer` is going (a logout, a respawn's new player): a Java menu a jar
/// still holds for them is closed first, as vanilla's `Player.remove` does (`doCloseContainer`),
/// so what it holds goes back or drops instead of vanishing with the old object. `original` is
/// where the old object was (a respawn's `event.original`: its level and position), when
/// Sunrise's player handle already names the new one.
pub(crate) fn close_for_removal(
    java: &crate::HorizonJava,
    host: &mut dyn ServerHost,
    uuid: u128,
    removal: Removal,
    original: Option<(LevelRef, [f64; 3])>,
) {
    let window = held_window(&java.lock(), uuid);
    if let Some(window) = window {
        let departed = original.map(|(level, position)| {
            let state = java.lock();
            let last = state.live_menus.seen.get(&uuid);
            // The old player's eye height, as last seen (the original lends no eye position).
            let eye = last
                .and_then(|seen| Some((seen.eye?, seen.position?)))
                .map(|(eye, at)| [position[0], position[1] + (eye[1] - at[1]), position[2]]);
            Seen {
                level,
                dimension: level.dimension_id().to_owned(),
                position: Some(position),
                eye,
                name: last.map_or_else(|| "Player".to_owned(), |seen| seen.name.clone()),
                entity_id: last.map_or(0, |seen| seen.entity_id),
            }
        });
        let prepared = prepare(
            &mut java.lock(),
            host,
            uuid,
            window,
            Call::Close(removal),
            departed,
        );
        if let Some(prepared) = prepared {
            let applied = apply_and_show(host, &prepared, || java.lock());
            record(&mut java.lock(), prepared, applied);
        }
    }
}

/// Whether the Java menu a block use left held can open as its Sunrise menu type, under the
/// state lock: its live layout must be its type's declared one (built here as the bake builds
/// it, once per jar and type), and the window opens with its initial data slot values (what
/// `ServerPlayer$1.sendInitialData` sent after the contents). `None` when no menu is held.
pub(crate) fn opening_check(
    state: &mut State,
    jar_index: usize,
    uuid: u128,
    live_effects: &[LiveMenuEffect],
) -> Option<block_use::Opening> {
    let jar = &mut state.jars[jar_index];
    let open = jar.host.player_open_menu(uuid)?;
    let container_id = open.container_id;
    let checked = match open.menu_type_id.clone() {
        None => Err("its MenuType is not registered".to_owned()),
        Some(menu_type) => {
            let layouts = state
                .live_menus
                .layouts
                .entry(jar.row.id.clone())
                .or_insert_with(|| {
                    jar.jar
                        .menu_type_declarations(&mut jar.host.clone())
                        .into_iter()
                        .map(|declaration| (declaration.id, declaration.layout))
                        .collect()
                });
            match layouts.get(&menu_type) {
                None => Err(format!("`{menu_type}` is not a menu type of this jar")),
                Some(Err(reason)) => Err(format!("`{menu_type}` has no declaration: {reason}")),
                Some(Ok(declared)) => match jar.host.held_menu_layout(uuid) {
                    Err(reason) => Err(format!("the open `{menu_type}` menu's layout: {reason}")),
                    Ok(live) if live != *declared => Err(format!(
                        "the open `{menu_type}` menu's layout is not its type's declared one"
                    )),
                    Ok(live) => initial_data(live_effects, container_id, live.data_slots),
                },
            }
        }
    };
    Some(block_use::Opening {
        container_id,
        data: checked,
    })
}

/// The data slot values `sendInitialData` sent for window `container_id`: one `DataChanged` per
/// data slot, in order, right after the contents.
fn initial_data(
    effects: &[LiveMenuEffect],
    container_id: i32,
    count: usize,
) -> Result<Vec<i32>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let start = effects
        .iter()
        .position(|effect| {
            matches!(effect, LiveMenuEffect::InitialData { container_id: id, .. } if *id == container_id)
        })
        .ok_or_else(|| "its initial data slot values were not sent (no player facts)".to_owned())?;
    let values: Vec<i32> = effects[start + 1..]
        .iter()
        .map_while(|effect| match effect {
            LiveMenuEffect::DataChanged {
                container_id: id,
                value,
                ..
            } if *id == container_id => Some(*value),
            _ => None,
        })
        .collect();
    if values.len() == count {
        Ok(values)
    } else {
        Err("its initial data slot values are not all known".to_owned())
    }
}

/// What a window just opened for a held Java menu should show: the Java menu's slots and cursor
/// (`ServerPlayer$1.sendInitialData`), and its layout for the check of Sunrise's window, under
/// the state lock. `None` when the jar holds no menu for that window, or its contents aren't
/// Decaf's to read.
pub(crate) fn opening_contents(
    jar: &mut LoadedJar,
    host: &dyn ServerHost,
    jar_index: usize,
    uuid: u128,
    window: i32,
) -> Option<(Prepared, Vec<MenuSlotRole>)> {
    let open = jar.host.player_open_menu(uuid)?;
    if open.container_id != window {
        return None;
    }
    let layout = jar.host.held_menu_layout(uuid).ok()?;
    let (carried, slots) = jar.host.held_menu_contents(uuid)?;
    let outcome = LiveMenuOutcome {
        container_id: window,
        effects: Vec::new(),
        menu_effects: Vec::new(),
        inventory: None,
        carried: Some(carried),
        slots: Some(slots),
        handled: true,
        unknown_host_calls: BTreeMap::new(),
        unknown_host_call_count: 0,
        stopped_at_counted_step: None,
        failure: None,
    };
    let facts = MenuPlayerFacts::default();
    let owned = layout.owned_slots();
    Some((
        mirror(
            jar,
            host,
            jar_index,
            uuid,
            window,
            &facts,
            outcome,
            Some(owned),
        ),
        layout.slots,
    ))
}

/// Whether Sunrise's window shows each of the Java menu's slots where Java has it: owned slot
/// `i` at index `i`, then the player's slots by `Inventory` number.
pub(crate) fn window_matches(host: &dyn ServerHost, menu: MenuRef, roles: &[MenuSlotRole]) -> bool {
    menu.slot_count(host) == Some(roles.len())
        && roles.iter().enumerate().all(|(index, role)| {
            match (role, menu.slot_backing(host, index)) {
                (MenuSlotRole::Owned { .. }, Some(MenuSlotBacking::Owned(owned))) => owned == index,
                (MenuSlotRole::Player(slot), Some(MenuSlotBacking::Player(held))) => {
                    usize::try_from(*slot).is_ok_and(|slot| slot == held)
                }
                _ => false,
            }
        })
}

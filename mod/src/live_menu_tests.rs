//! The live Java menu bridge (`live_menu.rs`) driven through Sunrise's own hook dispatch: a
//! block's `use_without_item` (the real `BlockPart`), `menu_clicked` (`mod_api::dispatch_menu_clicked`
//! over the installed `MenuPart`), `player_tick_post` and `player_container_close` (`dispatch_*`
//! over the installed mod) and `menu_removed` (over the menu type's `MenuPart`), on a test host
//! that keeps a player, their inventory, their container counter and one blockless owned mod
//! menu the way Sunrise's are described: owned slots written through `ItemPlace::MenuSlot`, the
//! cursor through `ItemPlace::PlayerCursor`, the inventory through `PlayerRef::set_inventory_slot`,
//! all journalled, and a window close that puts the cursor back into the inventory before the
//! close is heard.
//!
//! The menus are the jar's own: a javac-built two-input combiner (`demo.BenchMenu`, the same
//! sources as `crates/horizon-native-java/tests/fixtures/live_menu`, whose Java 25 oracle pins
//! its click semantics), and the real Runes 1.3.2 altar (`RUNES_JAR`).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use mod_api::__private::game::Fields;
use mod_api::testing::{FakeHost, FakeJournal};
use mod_api::{
    Backend, BackendMut, BlockClick, BlockHit, BlockKey, BlockState, EntityRef, Hand, Hooks, Host,
    HostSide, Identifier, InteractionResult, InventoryView, ItemKey, ItemPlace, ItemResource,
    ItemStack, ItemStackView, LevelDimension, LevelRef, LivingRef, LogicalSide, MenuDataRefusal,
    MenuKey, MenuRef, MenuSlotBacking, ModEntry, ModMenuOpen, OpenMenuError, PlayerDataRefusal,
    PlayerRef, PlayerTickPostEvent, Registrar, RegistrationContext, ServerHost, StackWriteError,
    StatType, Text, TransactionContext, TransactionScopeError, TransactionUnavailable, WorldEpoch,
};
use mod_api::{EntityTickPostEvent, EntityTickPreEvent, Flow, Players};
use zip::write::SimpleFileOptions;

use crate::block_use::{FailedCall, JavaBlockUsePart};
use crate::live_menu::JavaMenuPart;
use crate::runtime::{NativeJar, StdHost};
use crate::sunrise_compat::{entity_id, player_entity, test_entity, test_player};
use crate::{HorizonJava, LoadedJar, State};

pub(crate) const UUID: u128 = 0x00c0_ffee_0000_0000_0000_0000_0000_0042;
/// The second online player of [`MenuTestHost::with_guest`].
pub(crate) const GUEST: u128 = 0x00c0_ffee_0000_0000_0000_0000_0000_0043;
/// The seed of the test level's `Level.random` (`MenuTestHost::level_random`).
const LEVEL_RANDOM_SEED: i64 = 0x5eed_1e7e1;
/// The seed of the server's sound-seed stream (`MenuTestHost::sound_seeds`).
const SOUND_SEED_STREAM: i64 = 0x50_5eed;
const ENTITY_ID: u32 = 9;
const GUEST_ENTITY_ID: u32 = 10;
const POS: [i32; 3] = [12, 65, -7];
/// The menu's own slots come first, then the player's 27 main slots, then the hotbar.
fn hotbar(container_slots: i32, slot: i32) -> i32 {
    container_slots + 27 + slot
}

// ---------------------------------------------------------------------------
// The test host
// ---------------------------------------------------------------------------

/// The one mod menu the player has open: its window id, the generation its handles carry, its
/// type, its owned slots and its cursor.
#[derive(Clone, Debug)]
struct OpenMenu {
    window: i32,
    generation: u64,
    menu: String,
    owned: Vec<Option<ItemStack>>,
    cursor: Option<ItemStack>,
    /// The data slot values the window opened with.
    data: Vec<i32>,
}

/// Everything a transaction may change, so an abort can put it back.
#[derive(Clone, Debug, Default)]
struct World {
    /// `Inventory` by `PlayerRef::with_inventory` number: 0-35, 36-39 armour, 40 offhand, 41, 42.
    inventory: Vec<Option<ItemStack>>,
    counter: i32,
    generation: u64,
    menu: Option<OpenMenu>,
    stats: Vec<(StatType, String, i32)>,
    recipes: Vec<String>,
    /// Stacks the player threw (`drop_stack`).
    drops: Vec<ItemStack>,
    /// Stacks spawned in the level (`LevelRef::spawn_item`), and where.
    spawned: Vec<(ItemStack, [f64; 3])>,
}

/// Why `drop_stack` hands a toss back (see `MenuTestHost::toss_refusal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TossRefusal {
    /// A mod cancelled it (`item_toss`).
    Cancel,
    /// The player died after the call read them alive.
    Die,
    /// The player left (a stale handle) after the call read them.
    Vanish,
}

/// A vanilla menu open on the test host when no mod menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VanillaMenu {
    /// MC 26.3 `ChestMenu.threeRows` (`minecraft:generic_9x3`):
    /// `0..=26` chest, `27..=53` main inventory (`9..=35`), `54..=62` hotbar (`0..=8`).
    Chest3 { window: i32 },
    /// MC 26.3 `AbstractFurnaceMenu` (`minecraft:furnace`):
    /// `0` input, `1` fuel, `2` result, `3..=29` main inventory (`9..=35`), `30..=38` hotbar (`0..=8`).
    Furnace { window: i32 },
    /// MC 26.3 `CraftingMenu` (`minecraft:crafting`):
    /// `0` result, `1..=9` 3×3 grid, `10..=36` main inventory (`9..=35`), `37..=45` hotbar (`0..=8`).
    Crafting { window: i32 },
    /// Upstream Sunrise #6694 (`player.container_menu()` returns `None` while a crafting table or
    /// workstation menu is lifted/open).
    MenuUnavailable,
    /// Sunrise `3d34bbe63d` crafting-table / workstation bug (`lan_crafting.rs`, `lan_stations.rs`):
    /// `guest.menu` is `None` while the table/station is open, so `player.container_menu()` falls
    /// back to window 0 (`InventoryMenu`) and `slot_backing(slot)` answers with `InventoryMenu`'s
    /// layout (`CraftingMenu` hotbar 4 = slot 41 -> `Player(5)`; `Stonecutter`/`Enchanting`
    /// hotbar 4 = slot 33 -> `Player(33)`; `Anvil`/`Grindstone`/`Cartography` slot 34 ->
    /// `Player(34)`; `Smithing`/`Loom` slot 35 -> `Player(35)`; main inv 9 = slots 2..=4 ->
    /// `CraftGrid`).
    LiftedToWindow0,
    /// A station menu whose `slot_backing(slot)` wrongly returns `Player(slot)` (identity: the
    /// menu slot itself), matching the pattern reported in `BUGS-3d34-round6.md` Bug F.
    StationIdentity { window: i32, kind: &'static str },
    /// A vanilla workstation menu with its real MC 26.3 slot layout (`own_slots` station slots,
    /// followed by `27` main inventory slots and `9` hotbar slots), as client prediction models it
    /// in Sunrise #6835.
    Station {
        window: i32,
        kind: &'static str,
        own_slots: usize,
    },
    /// A non-vanilla mod menu (`menu.kind` not starting with `minecraft:`), which must be declined
    /// on both server and client.
    CustomMod { window: i32, kind: &'static str },
}

/// How `MenuTestHost` answers `MenusBackend::menu_slot_backing`, `menu_slot_holds`, and
/// `menu_slot_gives` when simulating client-side prediction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ClientSlotRulesMode {
    /// Server test default: `menu_slot_backing`, `menu_slot_holds`, and `menu_slot_gives` all
    /// answer as on the server.
    #[default]
    ServerDefault,
    /// Upstream Sunrise #6835 client: `menu_slot_backing` is server-only (`None`), while
    /// `menu_slot_holds` and `menu_slot_gives` answer from the open menu's real slot layout.
    ClientWithSlotRules,
    /// Pre-#6835 Sunrise (`3d34bbe63d`) client: `menu_slot_backing`, `menu_slot_holds`, and
    /// `menu_slot_gives` all return `None`.
    ClientWithoutSlotRules,
    /// Upstream Sunrise #6835 client with a `menu_slot_rules` listener restricting the clicked
    /// slot (`slot_gives` / `slot_holds`).
    ClientRestricted { gives: bool, holds: u32 },
}

struct MenuTestHost {
    fake: FakeHost,
    #[cfg(decaf_sunrise_main)]
    body_lookups: std::cell::Cell<usize>,
    world: World,
    journal: FakeJournal<World>,
    /// Declared mod menu types, their owned slot count and their data slot count
    /// (`data/<ns>/sunrise/menu/*.json`).
    menu_types: Vec<(String, usize, usize)>,
    /// Optional open vanilla menu (when `world.menu` is `None`).
    vanilla_menu: Option<VanillaMenu>,
    /// Client slot-rule simulation mode (defaults to `ServerDefault` for server tests).
    client_slot_rules: ClientSlotRulesMode,
    /// Next entity id assigned to dropped/spawned item entities when firing `entity_join_level`.
    next_entity_id: u32,
    /// Whether the player is on the server's list (`false` once they left).
    present: bool,
    /// The player and a guest, when both are online ([`MenuTestHost::with_guest`]).
    pair: Option<PlayerPair>,
    /// The shift-key flag of the player's body and of the guest's.
    shift_keys: [Option<bool>; 2],
    /// `Entity.blockPosition` of the player's body and of the guest's.
    block_positions: [Option<[i32; 3]>; 2],
    /// `is_spectator` and `is_invisible` of the player and of the guest.
    spectators: [Option<bool>; 2],
    invisible: [Option<bool>; 2],
    /// `is_creative` of the player.
    creative: Option<bool>,
    crouching: Option<bool>,
    /// The saved `Tags` of the player's body; `None` as for a stale handle.
    tags: Option<Vec<mod_api::Tag>>,
    /// The scoreboard; `None` as one the game cannot read.
    board: Option<TestBoard>,
    selected: Option<usize>,
    unreadable: Option<u32>,
    /// The player's `connection_type` and `announced_channels`; `None` as with no connection.
    peer: Option<mod_api::ConnectionType>,
    announced: Option<Arc<[String]>>,
    health: f32,
    /// How `drop_stack` refuses the player's tosses, if it does: the stack comes back.
    toss_refusal: Option<TossRefusal>,
    /// The block at every position, as `/setblock` spells it.
    block: String,
    /// Every position whose block was read, and in which level.
    block_reads: RefCell<Vec<(LevelRef, [i32; 3])>>,
    tick_count: i32,
    eye: [f64; 3],
    /// Closes waiting for the game to tell them, as Sunrise queues them: the menu type, window,
    /// generation and the owned slots' final values.
    closes: RefCell<VecDeque<(String, i32, u64, Vec<Option<ItemStack>>)>>,
    /// The window and generation of the menu being told closed: its handle still reads during
    /// `player_container_close`, as the game's does.
    closing: Option<(i32, u64)>,
    /// Whether a close is also told through `player_container_close` (the game always does;
    /// a test that checks the menu part's own `menu_removed` alone turns it off).
    tell_container_close: bool,
    /// Every `open_mod_menu` request the bridge made: (menu, title as JSON, pos).
    opens: Vec<(String, Option<[i32; 3]>)>,
    /// The level's live `Level.random`, Sunrise's own `LegacyRandomSource`, which
    /// `LevelRef::with_random` lends; `None` declines every lend, as a level that is not
    /// resident does.
    level_random: Option<mod_api::LegacyRandomSource>,
    /// The server's sound-seed stream (`LevelRef::next_sound_seed`), its own stream as Sunrise's
    /// is, never the level's `random`.
    sound_seeds: mod_api::LegacyRandomSource,
    /// Every level sound Sunrise queued: (sound, position, volume, pitch, seed).
    sounds: Vec<(String, [f64; 3], f32, f32, i64)>,
    /// Every client local sound Sunrise queued (`EffectsClientHost::play_local_sound`).
    local_sounds: RefCell<Vec<(mod_api::SoundPlay, u32)>>,
}

impl MenuTestHost {
    fn new(items: &[&str], menu_types: &[(&str, usize, usize)]) -> Self {
        let mut fake = FakeHost::new();
        fake.registries
            .resolve_items(
                items
                    .iter()
                    .map(|id| Identifier::parse(id).unwrap())
                    .collect::<Vec<_>>(),
            )
            .expect("resolve test items");
        mod_api::__private::resolve_menus(menu_types.iter().map(|(id, _, _)| *id))
            .expect("resolve test menus");
        Self {
            fake,
            #[cfg(decaf_sunrise_main)]
            body_lookups: std::cell::Cell::new(0),
            world: World {
                inventory: vec![None; 43],
                ..World::default()
            },
            journal: FakeJournal::default(),
            menu_types: menu_types
                .iter()
                .map(|(id, slots, data)| ((*id).to_owned(), *slots, *data))
                .collect(),
            vanilla_menu: None,
            client_slot_rules: ClientSlotRulesMode::ServerDefault,
            next_entity_id: 1000,
            present: true,
            pair: None,
            shift_keys: [Some(false); 2],
            block_positions: [None; 2],
            spectators: [Some(false); 2],
            invisible: [Some(false); 2],
            creative: Some(false),
            crouching: None,
            tags: None,
            board: None,
            selected: Some(0),
            unreadable: None,
            peer: None,
            announced: None,
            health: 20.0,
            toss_refusal: None,
            block: String::new(),
            block_reads: RefCell::default(),
            tick_count: 1200,
            eye: [12.5, 66.62, -5.5],
            closes: RefCell::default(),
            closing: None,
            tell_container_close: true,
            opens: Vec::new(),
            level_random: None,
            sound_seeds: mod_api::LegacyRandomSource::new(SOUND_SEED_STREAM),
            sounds: Vec::new(),
            local_sounds: RefCell::default(),
        }
    }

    /// A host with a second player online, whose bodies give these shift-key flags.
    fn with_guest(shift_keys: [Option<bool>; 2]) -> Self {
        let mut host = Self::new(&[], &[]);
        let guest = test_player(test_entity(WorldEpoch::new(1), GUEST_ENTITY_ID), GUEST);
        host.pair = Some(PlayerPair([host.player_ref(), guest]));
        host.shift_keys = shift_keys;
        host
    }

    fn stack(&self, id: &str, count: u32) -> ItemStack {
        let key = mod_api::prelude::ItemsHost::item_key(self, &Identifier::parse(id).unwrap())
            .unwrap_or_else(|| panic!("unknown test item {id}"));
        ItemStack::new(key, count).unwrap()
    }

    fn text(&self, stack: &Option<ItemStack>) -> String {
        match stack {
            None => "empty".to_owned(),
            Some(stack) => format!("{} {}", stack.count(), stack.item().id(self).unwrap()),
        }
    }

    fn owned(&self) -> Vec<String> {
        let menu = self.world.menu.as_ref().expect("a menu is open");
        menu.owned.iter().map(|stack| self.text(stack)).collect()
    }

    fn cursor(&self) -> String {
        self.text(&self.world.menu.as_ref().expect("a menu is open").cursor)
    }

    /// How many of item `id` exist anywhere: the inventory, the open menu's slots and cursor,
    /// thrown drops and spawned items. A refused drop must leave it unchanged.
    fn total(&self, id: &str) -> u32 {
        let count = |stack: &Option<ItemStack>| match stack {
            Some(stack) if stack.item().id(self).is_some_and(|item| item == id) => stack.count(),
            _ => 0,
        };
        let menu = self.world.menu.iter().flat_map(|open| {
            open.owned
                .iter()
                .map(count)
                .chain(std::iter::once(count(&open.cursor)))
        });
        self.world.inventory.iter().map(count).sum::<u32>()
            + menu.sum::<u32>()
            + self
                .world
                .drops
                .iter()
                .map(|stack| count(&Some(stack.clone())))
                .sum::<u32>()
            + self
                .world
                .spawned
                .iter()
                .map(|(stack, _)| count(&Some(stack.clone())))
                .sum::<u32>()
    }

    /// The non-empty inventory slots, sorted.
    fn held(&self) -> Vec<String> {
        let mut held: Vec<String> = self
            .world
            .inventory
            .iter()
            .filter(|stack| stack.is_some())
            .map(|stack| self.text(stack))
            .collect();
        held.sort();
        held
    }

    fn player_ref(&self) -> PlayerRef {
        test_player(test_entity(WorldEpoch::new(1), ENTITY_ID), UUID)
    }

    fn menu_is(&self, menu: MenuRef) -> Option<&OpenMenu> {
        let fields = menu.fields();
        self.world
            .menu
            .as_ref()
            .filter(|open| open.window == fields.window && open.generation == fields.generation)
    }

    fn menu_mut(&mut self, menu: MenuRef) -> Option<&mut OpenMenu> {
        let fields = menu.fields();
        self.world
            .menu
            .as_mut()
            .filter(|open| open.window == fields.window && open.generation == fields.generation)
    }

    /// The slot a menu index shows: an owned slot, or an inventory slot.
    fn backing(&self, open: &OpenMenu, slot: usize) -> Option<MenuSlotBacking> {
        let owned = open.owned.len();
        if slot < owned {
            return Some(MenuSlotBacking::Owned(slot));
        }
        let player = slot - owned;
        match player {
            0..27 => Some(MenuSlotBacking::Player(player + 9)),
            27..36 => Some(MenuSlotBacking::Player(player - 27)),
            _ => None,
        }
    }

    /// Resolve `menu`'s slot backing using the test host's open mod or vanilla menu, independent
    /// of whether `menu_slot_backing` hides the answer in client test modes.
    fn resolved_slot_backing(&self, menu: MenuRef, slot: usize) -> Option<MenuSlotBacking> {
        if let Some(open) = self.menu_is(menu) {
            return self.backing(open, slot);
        }
        let fields = menu.fields();
        if fields.window == 0 {
            return inventory_menu_backing(slot);
        }
        vanilla_menu_backing(
            self.vanilla_menu?,
            fields.window,
            self.fake.level.level(),
            slot,
        )
    }

    /// `Inventory.placeItemBackInInventory` for the cursor at a close: the first stack of the
    /// same item with room, then the first empty main slot.
    fn place_back(&mut self, stack: ItemStack) {
        let same = (0..36).find(|&slot| {
            self.world.inventory[slot].as_ref().is_some_and(|held| {
                held.is_stackable_with(&stack) && held.count() + stack.count() <= 64
            })
        });
        match same {
            Some(slot) => {
                let held = self.world.inventory[slot].as_ref().unwrap();
                let merged = ItemResource::of(held)
                    .to_stack(held.count() + stack.count())
                    .unwrap();
                self.world.inventory[slot] = Some(merged);
            }
            None => {
                let free = (0..36)
                    .find(|&slot| self.world.inventory[slot].is_none())
                    .expect("room");
                self.world.inventory[free] = Some(stack);
            }
        }
    }

    /// The window closes as `ServerPlayer.doCloseContainer` does on Sunrise: the cursor goes
    /// back into the inventory, the menu is gone, and the menu part's `menu_removed` (with the
    /// generic owned menu's final slots) is queued.
    fn close_window(&mut self) -> bool {
        let Some(open) = self.world.menu.take() else {
            return false;
        };
        if let Some(cursor) = open.cursor.clone() {
            // `MenuRemoval::drops_items`: a killed or disconnected player's cursor drops.
            if self.present && self.health > 0.0 {
                self.place_back(cursor);
            } else {
                let at = [self.eye[0], self.eye[1] - 0.3, self.eye[2]];
                self.world.spawned.push((cursor, at));
            }
        }
        self.closes.borrow_mut().push_back((
            open.menu.clone(),
            open.window,
            open.generation,
            open.owned.clone(),
        ));
        true
    }

    /// Tell the queued closes as the game does: the menu type's part's `menu_removed` (asked
    /// only when the mod owns the menu type, which no test installation says here, so the
    /// close runs from the hook that follows), then `player_container_close` with the closing
    /// menu's handle. `player` is `None` in `menu_removed` once the player has gone.
    fn deliver_closes(&mut self) {
        loop {
            let next = self.closes.borrow_mut().pop_front();
            let Some((menu, window, generation, owned)) = next else {
                return;
            };
            let player = self.present.then(|| self.player_ref());
            mod_api::dispatch_menu_removed(
                self,
                mod_api::calls::MenuRemovedCall {
                    menu: &menu,
                    block: None,
                    player,
                    uuid: UUID,
                    window,
                    opening_hand: None,
                    owned_slots: &owned,
                },
            );
            if !self.tell_container_close {
                continue;
            }
            let player = self.player_ref();
            self.closing = Some((window, generation));
            mod_api::dispatch_player_container_close(
                self,
                player,
                &menu,
                None,
                Some(mod_api::__private::game::menu_ref(
                    player, window, generation,
                )),
            );
            self.closing = None;
        }
    }

    fn click(&mut self, slot: i32, button: i32, mode: i32) -> bool {
        let open = self.world.menu.as_ref().expect("a menu is open");
        let (menu, window) = (open.menu.clone(), open.window);
        let mut handled = false;
        mod_api::dispatch_menu_clicked(
            self,
            mod_api::calls::MenuClickedCall {
                menu: &menu,
                uuid: UUID,
                window,
                slot,
                button,
                mode,
                handled: &mut handled,
            },
        );
        handled
    }

    /// One server tick of the player: the level's entity tick (`entity_tick_pre`, the body of
    /// `ServerPlayer.tick`, in which `between` runs as `gameMode.tick` would, `entity_tick_post`),
    /// then the connection's `doTick` (`player_tick_post`), then queued closes.
    fn tick_with(&mut self, between: impl FnOnce(&mut Self)) {
        // `entity_tick_pre`/`_post` v5: told for each ticking entity, one per call.
        let mut canceled = false;
        mod_api::dispatch_entity_tick_pre(
            HostSide::Server(self),
            "minecraft:overworld",
            ENTITY_ID,
            "minecraft:player",
            &mut canceled,
        );
        between(self);
        if !canceled {
            mod_api::dispatch_entity_tick_post(
                HostSide::Server(self),
                "minecraft:overworld",
                ENTITY_ID,
                "minecraft:player",
            );
        }
        let player = self.player_ref();
        mod_api::dispatch_player_tick_post(
            HostSide::Server(self),
            mod_api::calls::PlayerTickPostCall { player },
        );
        self.deliver_closes();
    }

    fn tick(&mut self) {
        self.tick_with(|_| {});
    }

    /// The player disconnects: Sunrise takes them off the list, drops their cursor
    /// (`MenuRemoval::Disconnected`), closes the window and tells `menu_removed` after.
    fn disconnect(&mut self) {
        self.present = false;
        self.close_window();
        self.deliver_closes();
    }

    /// The player logs out as Sunrise tells it: `player_logged_out` at `PlayerList.remove`
    /// entry, with the player still there and their menu open, then `Player.remove`: Sunrise
    /// takes them off, closes the window and tells the close.
    fn log_out(&mut self) {
        mod_api::dispatch_player_logged_out(self, UUID, "Alex");
        self.disconnect();
    }

    fn place_stack(&self, place: &ItemPlace) -> Option<Option<ItemStack>> {
        match place {
            ItemPlace::MenuSlot { menu, slot } => {
                let open = self.menu_is(*menu)?;
                match self.backing(open, *slot)? {
                    MenuSlotBacking::Owned(index) => Some(open.owned[index].clone()),
                    _ => None,
                }
            }
            ItemPlace::PlayerCursor { menu } => Some(self.menu_is(*menu)?.cursor.clone()),
            ItemPlace::PlayerSlot { slot, .. } => {
                Some(self.world.inventory.get(inventory_index(*slot)?)?.clone())
            }
            _ => None,
        }
    }

    fn set_place(&mut self, place: &ItemPlace, stack: Option<ItemStack>) -> bool {
        match place {
            ItemPlace::MenuSlot { menu, slot } => {
                let slot = *slot;
                let Some(open) = self.menu_mut(*menu) else {
                    return false;
                };
                if slot >= open.owned.len() {
                    return false;
                }
                open.owned[slot] = stack;
                true
            }
            ItemPlace::PlayerCursor { menu } => match self.menu_mut(*menu) {
                Some(open) => {
                    open.cursor = stack;
                    true
                }
                None => false,
            },
            ItemPlace::PlayerSlot { slot, .. } => {
                match inventory_index(*slot).and_then(|index| self.world.inventory.get_mut(index)) {
                    Some(held) => {
                        *held = stack;
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }
}

impl Host for MenuTestHost {
    fn backend(&self) -> Option<mod_api::BackendRef<'_>> {
        Some(mod_api::__private::backend_ref(self))
    }
}
impl mod_api::prelude::BlockStatesHost for MenuTestHost {
    fn block_state_string(&self, _state: BlockState) -> Option<String> {
        Some(self.block.clone())
    }
}
impl mod_api::prelude::ItemsHost for MenuTestHost {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        mod_api::prelude::ItemsHost::item_key(&self.fake, id)
    }
    // The item-part bridge reads these (`item_parts.rs`: the clicked slot's rules, a stack's
    // prototype values).
    fn max_stack_size(&self, item: ItemKey) -> Option<u32> {
        mod_api::prelude::ItemsHost::max_stack_size(&self.fake, item)
    }
    fn max_damage(&self, item: ItemKey) -> Option<u32> {
        mod_api::prelude::ItemsHost::max_damage(&self.fake, item)
    }
    fn item_default_component(&self, item: ItemKey, component: &str) -> Option<mod_api::Tag> {
        mod_api::prelude::ItemsHost::item_default_component(&self.fake, item, component)
    }
}
impl mod_api::prelude::KeysHost for MenuTestHost {
    fn menu_keys(&self) -> Vec<MenuKey> {
        mod_api::__private::menu_keys()
    }
}
impl mod_api::prelude::PlayersHost for MenuTestHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        (uuid == UUID && self.present).then(|| self.player_ref())
    }
}

/// The server's player list: the one player while they are on it.
struct TestPlayers(Option<PlayerRef>);

impl Players for TestPlayers {
    fn server_players(&self) -> Vec<PlayerRef> {
        self.0.into_iter().collect()
    }
    fn acting_player(&self) -> Option<PlayerRef> {
        None
    }
}

/// A scoreboard with the teams `red` (1) and `blue` (2).
#[derive(Clone, Copy)]
struct TestBoard {
    /// The team of the player and of the guest.
    teams: [Option<u64>; 2],
    /// `canSeeFriendlyInvisibles` of both teams.
    sees: Option<bool>,
}

/// The server's player list while two are online.
struct PlayerPair([PlayerRef; 2]);

impl Players for PlayerPair {
    fn server_players(&self) -> Vec<PlayerRef> {
        self.0.to_vec()
    }
    fn acting_player(&self) -> Option<PlayerRef> {
        None
    }
}

/// [`MenuTestHost::with_guest`] for the HotSpot engine's tests.
#[cfg(decaf_hotspot)]
pub(crate) fn two_player_host(shift_keys: [Option<bool>; 2]) -> impl ServerHost {
    MenuTestHost::with_guest(shift_keys)
}

/// A server whose list a test sets, for the logins and logouts of the HotSpot engine's tests.
#[cfg(decaf_hotspot)]
pub(crate) trait ListedHost: ServerHost {
    /// The player [`UUID`] is listed with this entity id, beside the guest; `None` lists nobody.
    fn list(&mut self, entity: Option<u32>);
}

#[cfg(decaf_hotspot)]
impl ListedHost for MenuTestHost {
    fn list(&mut self, entity: Option<u32>) {
        self.present = entity.is_some();
        self.pair = entity.map(|id| {
            let player = |id, uuid| test_player(test_entity(WorldEpoch::new(1), id), uuid);
            PlayerPair([player(id, UUID), player(GUEST_ENTITY_ID, GUEST)])
        });
    }
}

#[cfg(decaf_hotspot)]
pub(crate) fn listed_host() -> impl ListedHost {
    MenuTestHost::with_guest([Some(false); 2])
}

/// The same two players in these blocks.
#[cfg(decaf_hotspot)]
pub(crate) fn two_player_host_in(blocks: [Option<[i32; 3]>; 2]) -> impl ServerHost {
    let mut host = MenuTestHost::with_guest([Some(false); 2]);
    host.block_positions = blocks;
    host
}

/// One player whose creative mode, pose and tags may be unavailable during a break.
#[cfg(decaf_hotspot)]
pub(crate) fn breaking_player_host(
    mode: Option<bool>,
    crouching: Option<bool>,
    tags: Option<&[&str]>,
) -> impl ServerHost {
    let mut host = MenuTestHost::new(&[], &[]);
    host.creative = mode;
    host.crouching = crouching;
    host.tags = tags.map(saved_tags);
    host
}

/// [`breaking_player_host`] with a worn iron axe in the selected slot and a torch in the off hand.
#[cfg(decaf_hotspot)]
pub(crate) fn breaking_axe_host() -> impl ServerHost {
    let mut host = axe_host();
    let mut axe = host.stack("minecraft:iron_axe", 1);
    axe.set_damage(7);
    host.world.inventory[0] = Some(axe);
    host.world.inventory[40] = Some(host.stack("minecraft:torch", 1));
    host
}

/// A host that knows an iron axe, as the item report describes it, and a torch.
fn axe_host() -> MenuTestHost {
    let mut host = MenuTestHost::new(&["minecraft:iron_axe", "minecraft:torch"], &[]);
    for (component, value) in [("minecraft:max_damage", 250), ("minecraft:damage", 0)] {
        host.fake.registries.item_component(
            "minecraft:iron_axe",
            component,
            mod_api::Tag::Int(value),
        );
    }
    host
}

fn saved_tags(tags: &[&str]) -> Vec<mod_api::Tag> {
    tags.iter()
        .map(|tag| mod_api::Tag::String((*tag).into()))
        .collect()
}

/// Two online players with these invisible flags, for the HotSpot engine's tests.
#[cfg(decaf_hotspot)]
pub(crate) fn invisible_players_host(invisible: [Option<bool>; 2]) -> impl ServerHost {
    let mut host = MenuTestHost::with_guest([Some(false); 2]);
    host.invisible = invisible;
    host
}

/// Two online players with these spectator modes, for the HotSpot engine's tests.
#[cfg(decaf_hotspot)]
pub(crate) fn spectating_players_host(spectators: [Option<bool>; 2]) -> impl ServerHost {
    let mut host = MenuTestHost::with_guest([Some(false); 2]);
    host.spectators = spectators;
    host
}

impl mod_api::prelude::TextHost for MenuTestHost {
    fn text_from_json(&self, json: &str) -> Result<Option<Text>, mod_api::TextFormError> {
        Ok(Some(Text::literal(json)))
    }
}
impl mod_api::prelude::LivingHost for MenuTestHost {
    fn living(&self, entity: EntityRef) -> Option<LivingRef> {
        (entity_id(entity) == ENTITY_ID).then(|| LivingRef::new(entity))
    }
}
impl mod_api::prelude::EntitiesHost for MenuTestHost {
    fn entity(&self, id: u32) -> Option<EntityRef> {
        Some(test_entity(WorldEpoch::new(1), id))
    }
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        mod_api::prelude::EntitiesHost::level(&self.fake, dimension)
    }
}
mod_api::impl_host_areas!(
    MenuTestHost,
    except(
        block_states,
        config,
        entities,
        items,
        keys,
        living,
        players,
        text
    )
);

/// The mod's `config/` folder as the server-stop report writes it (with `std::fs`, under
/// `ConfigHost::config_dir`): a folder of this test process's own, which the tests never read
/// back (they read the rows, [`report_row`]).
fn discarded_config_dir() -> &'static std::path::Path {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        std::env::temp_dir()
            .join(format!(
                "horizon-java-live-menu-test-{}",
                std::process::id()
            ))
            .join("config")
    })
}

impl mod_api::prelude::ConfigHost for MenuTestHost {
    fn dist(&self) -> mod_api::Dist {
        mod_api::Dist::Client
    }
    fn game_version(&self) -> &'static str {
        "26.3"
    }
    fn on(&self, _mod_id: &str) -> bool {
        true
    }
    fn config_dir(&self) -> &std::path::Path {
        discarded_config_dir()
    }
    fn dimension(&self) -> &'static str {
        "minecraft:overworld"
    }
    fn server_has_time(&self) -> bool {
        true
    }
    fn instance_dir(&self) -> PathBuf {
        PathBuf::from("live-menu-test-instance")
    }
}

impl ServerHost for MenuTestHost {
    fn backend_mut(&mut self) -> Option<mod_api::BackendMutRef<'_>> {
        Some(mod_api::__private::parts_installation::backend_mut_ref(
            self,
        ))
    }
    fn with_current_transaction_scope(
        &mut self,
        callback: &mut dyn for<'loan> FnMut(&'loan mut dyn ServerHost, &'loan TransactionContext),
    ) -> Result<(), TransactionUnavailable> {
        FakeJournal::with_current_scope(self, |host| &host.journal, callback)
    }
    fn with_transaction_scope(
        &mut self,
        callback: &mut dyn for<'loan> FnMut(
            &'loan mut dyn ServerHost,
            &'loan TransactionContext,
        ) -> bool,
    ) -> Result<bool, TransactionScopeError> {
        FakeJournal::with_scope(
            self,
            |host| &mut host.journal,
            |host| host.world.clone(),
            |host, world| host.world = world,
            callback,
        )
    }
    fn transaction_matches(&self, tx: Option<&TransactionContext>) -> bool {
        self.journal.matches(tx)
    }
}
impl mod_api::Levels for MenuTestHost {
    fn visit_levels(
        &self,
        visit: &mut dyn FnMut(LevelRef) -> std::ops::ControlFlow<()>,
    ) -> Result<std::ops::ControlFlow<()>, mod_api::ServerReadError> {
        Ok(visit(self.fake.level.level()))
    }
}
impl mod_api::prelude::ServicesServerHost for MenuTestHost {
    fn levels(&self) -> &dyn mod_api::Levels {
        self
    }
    fn players(&self) -> &dyn Players {
        if self.present
            && let Some(pair) = &self.pair
        {
            return pair;
        }
        // A list built for each ask, leaked once per distinct answer: the test host is short-lived.
        if self.present {
            static PRESENT: std::sync::OnceLock<TestPlayers> = std::sync::OnceLock::new();
            PRESENT.get_or_init(|| TestPlayers(Some(self.player_ref())))
        } else {
            &TestPlayers(None)
        }
    }
}
/// Whether a transaction is open, as the sound bridge asks before it draws a seed.
impl mod_api::prelude::ModStateServerHost for MenuTestHost {
    fn transaction_lifecycle(&self) -> mod_api::TransactionLifecycle {
        if self.journal.depth() > 0 {
            mod_api::TransactionLifecycle::Open
        } else {
            mod_api::TransactionLifecycle::None
        }
    }
}
mod_api::impl_server_host_areas!(MenuTestHost, except(mod_state, scoreboard, services));

impl mod_api::prelude::ScoreboardServerHost for MenuTestHost {
    fn visit_teams(
        &self,
        visit: &mut dyn FnMut(mod_api::TeamRef) -> std::ops::ControlFlow<()>,
    ) -> Result<std::ops::ControlFlow<()>, mod_api::ServerReadError> {
        if self.board.is_none() {
            return Err(mod_api::ServerReadError::Unavailable);
        }
        Ok(visit(test_team(1)))
    }
    fn holder_team(&self, holder: mod_api::ScoreHolder) -> Option<mod_api::TeamRef> {
        let index = match holder {
            mod_api::ScoreHolder::Name(name) if name == "Alex" => 0,
            mod_api::ScoreHolder::Name(name) if name == "Sam" => 1,
            other => panic!("not a listed player's name: {other:?}"),
        };
        self.board?.teams[index].map(test_team)
    }
}
impl mod_api::prelude::ScoreboardBackend for MenuTestHost {
    fn team_name(&self, team: mod_api::TeamRef) -> Option<&str> {
        self.board?;
        Some(if team == test_team(1) { "red" } else { "blue" })
    }
    fn team_see_friendly_invisibles(&self, _team: mod_api::TeamRef) -> Option<bool> {
        self.board?.sees
    }
}
impl mod_api::prelude::EntityFlagsBackend for MenuTestHost {
    fn entity_is_invisible(&self, entity: EntityRef) -> Option<bool> {
        self.invisible[usize::from(entity_id(entity) == GUEST_ENTITY_ID)]
    }
}

fn test_team(id: u64) -> mod_api::TeamRef {
    mod_api::__private::game::team_ref(WorldEpoch::new(1), id)
}

impl mod_api::ClientHost for MenuTestHost {}
mod_api::impl_client_host_areas!(MenuTestHost, except(effects, menus));
impl mod_api::prelude::MenusClientHost for MenuTestHost {
    fn local_player(&self) -> Option<PlayerRef> {
        self.present.then(|| self.player_ref())
    }
}
impl mod_api::prelude::EffectsClientHost for MenuTestHost {
    fn play_local_sound(
        &self,
        sound: &mod_api::SoundPlay,
        after: u32,
    ) -> Option<mod_api::SoundRef> {
        self.local_sounds.borrow_mut().push((sound.clone(), after));
        Some(mod_api::__private::game::sound_ref(
            self.local_sounds.borrow().len() as u64,
        ))
    }
}

impl mod_api::prelude::KeysBackend for MenuTestHost {
    fn item_key_id(&self, key: ItemKey) -> Option<&str> {
        mod_api::prelude::KeysBackend::item_key_id(&self.fake, key)
    }
    fn menu_key_id(&self, key: MenuKey) -> Option<mod_api::RegistryName> {
        mod_api::__private::menu_key_id(key)
    }
}
impl mod_api::prelude::PlayerSessionBackend for MenuTestHost {
    fn player_name(&self, player: PlayerRef) -> Option<&str> {
        Some(if player.uuid() == GUEST {
            "Sam"
        } else {
            "Alex"
        })
    }
    fn player_connection_type(&self, _player: PlayerRef) -> Option<mod_api::ConnectionType> {
        self.peer
    }
    fn player_announced_channels(&self, _player: PlayerRef) -> Option<Arc<[String]>> {
        self.announced.clone()
    }
}
impl mod_api::prelude::EntitiesBackend for MenuTestHost {
    #[cfg(decaf_sunrise_main)]
    fn player_body(&self, player: PlayerRef) -> Option<mod_api::PlayerBodyRef> {
        self.body_lookups.set(self.body_lookups.get() + 1);
        let paired = |pair: &PlayerPair| pair.0.contains(&player);
        let listed = player == self.player_ref() || self.pair.as_ref().is_some_and(paired);
        (self.present && listed).then(|| crate::sunrise_compat::test_body(player))
    }
}

/// A host that gives neither the server's profile nor a permission level settles nobody: there is
/// no entry, so the façade refuses `isOp` instead of answering false.
#[test]
fn a_host_without_the_permission_reads_settles_no_operator() {
    mod_api::testing::with_mods(Vec::<ModEntry>::new().into(), || {
        let host = MenuTestHost::new(&[], &[]);
        assert!(crate::server_facts::player_operators(&host).is_empty());
    });
}

/// `isShiftKeyDown`'s facts: each online player's own flag, and no entry (never `false`) for one
/// the game gives none for.
#[test]
fn shift_keys_are_each_online_players_own() {
    use crate::server_facts::player_shift_keys;
    use std::collections::BTreeMap;

    mod_api::testing::with_mods(Vec::<ModEntry>::new().into(), || {
        for keys in [
            [Some(true), Some(false)],
            [Some(false), Some(true)],
            [Some(true), None],
            [None, Some(false)],
            [None, None],
        ] {
            let mut host = MenuTestHost::with_guest(keys);
            let expected: BTreeMap<u128, bool> = [UUID, GUEST]
                .into_iter()
                .zip(keys)
                .filter_map(|(uuid, down)| Some((uuid, down?)))
                .collect();
            assert_eq!(player_shift_keys(&host), expected, "{keys:?}");
            // Both left.
            host.present = false;
            assert!(player_shift_keys(&host).is_empty());
        }
    });
}

/// `blockPosition`'s facts: each online player's own block, and no entry for one the game gives
/// none for.
#[test]
fn block_positions_are_each_online_players_own() {
    use crate::server_facts::player_block_positions;
    use std::collections::BTreeMap;

    mod_api::testing::with_mods(Vec::<ModEntry>::new().into(), || {
        for blocks in [
            [Some([1, 2, 3]), Some([-4, -5, -6])],
            [Some([1, 2, 3]), None],
            [None, None],
        ] {
            let mut host = MenuTestHost::with_guest([Some(false); 2]);
            host.block_positions = blocks;
            let expected: BTreeMap<u128, [i32; 3]> = [UUID, GUEST]
                .into_iter()
                .zip(blocks)
                .filter_map(|(uuid, pos)| Some((uuid, pos?)))
                .collect();
            assert_eq!(player_block_positions(&host), expected, "{blocks:?}");
            host.present = false;
            assert!(player_block_positions(&host).is_empty());
        }
    });
}

/// `isInvisibleTo`'s facts: each online player's own mode and flag, and their team once anybody is
/// invisible. What the game does not settle stays unsettled, never `false` or "no team".
#[test]
fn visibility_is_each_online_players_own() {
    use crate::runtime::events::{FacadeTeam, FacadeVisibility};
    use crate::server_facts::player_visibility;

    mod_api::testing::with_mods(Vec::<ModEntry>::new().into(), || {
        let read = |host: &MenuTestHost| {
            let facts = player_visibility(host);
            assert_eq!(facts.len(), 2);
            [&facts[&UUID], &facts[&GUEST]].map(FacadeVisibility::clone)
        };
        let board = |teams, sees| Some(TestBoard { teams, sees });
        let red = |sees_friendly_invisibles| FacadeTeam::On {
            name: "red".to_owned(),
            sees_friendly_invisibles,
        };
        let mut host = MenuTestHost::with_guest([Some(false); 2]);

        // A spectator's flag is set with no effect, so a `false` of theirs settles nothing.
        for (spectator, invisible, settled) in [
            (Some(false), Some(false), Some(false)),
            (Some(false), Some(true), Some(true)),
            (Some(true), Some(true), Some(true)),
            (Some(true), Some(false), None),
            (None, Some(false), None),
            (Some(false), None, None),
        ] {
            host.spectators = [Some(false), spectator];
            host.invisible = [Some(false), invisible];
            let [player, guest] = read(&host);
            assert_eq!(player.spectator, Some(false));
            assert_eq!(player.invisible, Some(false));
            assert_eq!((guest.spectator, guest.invisible), (spectator, settled));
        }
        host.spectators = [Some(false); 2];

        // The scoreboard is left alone while everybody is visible.
        host.invisible = [Some(false); 2];
        host.board = board([Some(1), Some(1)], Some(true));
        assert!(read(&host).iter().all(|v| v.team == FacadeTeam::Unsettled));

        host.invisible = [Some(true), Some(false)];
        for (board, expected) in [
            (host.board, [red(true), red(true)]),
            (
                board([Some(1), None], Some(false)),
                [red(false), FacadeTeam::NoTeam],
            ),
            // An option that does not read, and a board that does not.
            (
                board([Some(1), None], None),
                [FacadeTeam::Unsettled, FacadeTeam::NoTeam],
            ),
            (None, [FacadeTeam::Unsettled, FacadeTeam::Unsettled]),
        ] {
            host.board = board;
            assert_eq!(read(&host).map(|v| v.team), expected);
        }
        host.board = board([Some(1), Some(2)], Some(true));
        let [player, guest] = read(&host).map(|v| v.team);
        assert_eq!(player, red(true));
        assert!(matches!(guest, FacadeTeam::On { name, .. } if name == "blue"));

        // Both left.
        host.present = false;
        assert!(player_visibility(&host).is_empty());
    });
}

/// `canSend`'s facts through the handles the game answers: a player is listed only when both
/// reads settle it, and is gone with the player.
#[test]
fn client_channels_list_only_a_settled_connection() {
    use crate::server_facts::client_channels;
    use mod_api::ConnectionType::{Other, Sunrise};

    mod_api::testing::with_mods(Vec::<ModEntry>::new().into(), || {
        let mut host = MenuTestHost::new(&[], &[]);
        let none: Arc<[String]> = Arc::default();
        let listed: Arc<[String]> = ["demo:sync".to_owned()].into();
        for (peer, announced, settled) in [
            (Some(Sunrise), Some(&none), true),
            (Some(Sunrise), Some(&listed), false),
            (Some(Sunrise), None, false),
            (Some(Other), Some(&none), false),
            (None, Some(&none), false),
        ] {
            host.peer = peer;
            host.announced = announced.cloned();
            let facts = client_channels(&host);
            assert_eq!(facts.len(), usize::from(settled));
            assert_eq!(facts.get(&UUID).is_some_and(|c| c.is_empty()), settled);
        }
        host.peer = Some(Sunrise);
        host.announced = Some(none);
        host.present = false;
        assert!(client_channels(&host).is_empty());
    });
}

/// Sunrise tells `player_logged_out` while its own list still has the leaver. After it, no tick's
/// `getPlayers()` may name them: their connection's channels are gone from the facts, so Forge
/// Config API Port's end tick (`canSend` for every listed player) would be refused from then on.
#[test]
fn a_player_who_left_is_not_listed_without_a_connection() {
    let java = Arc::new(HorizonJava::default());
    // Exercise the actual logout dispatch without a booted jar. The menu
    // fixture checks failures on jar 0, which does not exist in this test.
    let mods: mod_api::Mods = vec![ModEntry::new(
        "horizon_java",
        Box::new(BridgeMod {
            java: Arc::clone(&java),
            menus: &[],
        }),
    )]
    .into();
    mod_api::testing::with_mods(mods, || {
        let mut host = MenuTestHost::new(&[], &[]);
        host.peer = Some(mod_api::ConnectionType::Sunrise);
        host.announced = Some(Arc::default());
        // Each online player the façade lists, and whether their connection's channels are known.
        let listed = |host: &MenuTestHost| -> Vec<(u128, bool)> {
            let mut state: std::sync::MutexGuard<'_, State> = java.state.lock().unwrap();
            state.refresh_client_channels(host);
            let facade = state.facade();
            facade
                .players
                .iter()
                .map(|player| {
                    let known = facade.server.client_channels.contains_key(&player.uuid);
                    (player.uuid, known)
                })
                .collect()
        };
        java.refresh_players(&host);
        assert_eq!(listed(&host), [(UUID, true)]);

        host.log_out();
        assert_eq!(listed(&host), []);
        {
            let state: std::sync::MutexGuard<'_, State> = java.state.lock().unwrap();
            assert!(state.departed.is_empty() && state.leavers.is_empty());
        }

        // The same player back: listed again, with the new connection's read.
        host.present = true;
        java.refresh_players(&host);
        assert_eq!(listed(&host), [(UUID, true)]);
    });
}

#[cfg(decaf_sunrise_main)]
#[test]
fn command_selection_resolves_each_body_once_and_distinguishes_incarnations() {
    use crate::{HostSelection, Selection};

    mod_api::testing::with_mods(Vec::<ModEntry>::new().into(), || {
        let mut host = MenuTestHost::new(&[], &[]);
        let player = host.player_ref();
        let entity = crate::sunrise_compat::test_body(player).entity();
        let next = EntityRef::new(
            entity.epoch(),
            entity.id(),
            mod_api::Incarnation::new(2).unwrap(),
        );
        let mut selection = HostSelection::new(&mut host);
        assert_eq!(selection.player_of(next), None);
        assert_eq!(selection.player_of(entity), Some(player));
        assert_eq!(selection.player_of(entity), Some(player));
        assert_eq!(host.body_lookups.get(), 1);

        host.present = false;
        assert_eq!(HostSelection::new(&mut host).player_of(entity), None);
    });
}

impl mod_api::prelude::EntityDataBackend for MenuTestHost {
    fn entity_tags(&self, entity: EntityRef) -> Option<mod_api::EntityTags<'_>> {
        let tags = self.tags.as_deref()?;
        (entity_id(entity) == ENTITY_ID).then(|| mod_api::__private::game::borrow_entity_tags(tags))
    }
}
impl mod_api::prelude::EntityDataClientBackend for MenuTestHost {}
impl mod_api::prelude::EntityStanceBackend for MenuTestHost {
    fn entity_is_crouching(&self, entity: EntityRef) -> Option<bool> {
        self.crouching.filter(|_| entity_id(entity) == ENTITY_ID)
    }
    fn entity_is_shift_key_down(&self, entity: EntityRef) -> Option<bool> {
        self.shift_keys[usize::from(entity_id(entity) == GUEST_ENTITY_ID)]
    }
}
impl mod_api::prelude::EntitySightBackend for MenuTestHost {
    fn entity_eye_position(&self, _entity: EntityRef) -> Option<[f64; 3]> {
        Some(self.eye)
    }
}
impl mod_api::prelude::EntityPositionBackend for MenuTestHost {
    fn entity_position(&self, _entity: EntityRef) -> Option<[f64; 3]> {
        Some([self.eye[0], self.eye[1] - 1.62, self.eye[2]])
    }
    fn entity_block_position(&self, entity: EntityRef) -> Option<[i32; 3]> {
        self.block_positions[usize::from(entity_id(entity) == GUEST_ENTITY_ID)]
    }
}
impl mod_api::prelude::EntityLifetimeBackend for MenuTestHost {
    fn entity_tick_count(&self, _entity: EntityRef) -> Option<i32> {
        Some(self.tick_count)
    }
}
impl mod_api::prelude::EntityIdentityBackend for MenuTestHost {
    fn entity_name(&self, _entity: EntityRef) -> Option<String> {
        Some("Alex".to_owned())
    }
    fn entity_level(&self, _entity: EntityRef) -> Option<LevelRef> {
        Some(self.fake.level.level())
    }
}
impl mod_api::prelude::LevelBlocksBackend for MenuTestHost {
    /// `None` above the world's height (320), as the game answers.
    fn level_block_state(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
        self.block_reads.borrow_mut().push((level, pos));
        (pos[1] < 320).then(test_block_state)
    }
}
impl mod_api::prelude::LivingBackend for MenuTestHost {
    fn living_health(&self, _living: LivingRef) -> Option<f32> {
        // A player who left has no living entity to read.
        self.present.then_some(self.health)
    }
    fn living_attribute_value(&self, living: LivingRef, id: &str) -> Option<f64> {
        assert_eq!(entity_id(living.entity()), ENTITY_ID);
        match id {
            "minecraft:block_interaction_range" => Some(4.5),
            "minecraft:entity_interaction_range" => Some(2.75),
            _ => None,
        }
    }
    fn living_attribute_base(&self, living: LivingRef, id: &str) -> Option<f64> {
        assert_eq!(entity_id(living.entity()), ENTITY_ID);
        // The entity range lacks a base. Its effective value alone is insufficient.
        (id == "minecraft:block_interaction_range").then_some(3.25)
    }
}
impl mod_api::prelude::LivingClientBackend for MenuTestHost {}
impl mod_api::prelude::LivingBackendMut for MenuTestHost {
    /// The player's main hand is the selected hotbar slot (`player_selected_slot`: 0).
    fn living_set_hand_item(
        &mut self,
        living: LivingRef,
        hand: Hand,
        stack: Option<ItemStack>,
    ) -> Result<bool, StackWriteError> {
        if entity_id(living.entity()) != ENTITY_ID || !self.present || hand != Hand::Main {
            return Ok(false);
        }
        self.world.inventory[0] = stack.filter(|stack| stack.count() > 0);
        Ok(true)
    }
}
impl mod_api::prelude::PlayerModesBackend for MenuTestHost {
    fn player_has_infinite_materials(&self, _player: PlayerRef) -> Option<bool> {
        Some(false)
    }
    fn player_is_creative(&self, _player: PlayerRef) -> Option<bool> {
        self.creative
    }
    fn player_abilities(&self, _player: PlayerRef) -> Option<mod_api::PlayerAbilities> {
        Some(
            mod_api::__private::built::PlayerAbilities {
                invulnerable: false,
                flying: false,
                may_fly: false,
                instabuild: false,
                may_build: true,
                fly_speed: 0.05,
                walk_speed: 0.1,
            }
            .into(),
        )
    }
    fn player_is_spectator(&self, player: PlayerRef) -> Option<bool> {
        self.spectators[usize::from(player.uuid() == GUEST)]
    }
}
impl mod_api::prelude::PlayerInventoryBackend for MenuTestHost {
    fn player_selected_slot(&self, _player: PlayerRef) -> Option<usize> {
        self.selected
    }
    fn player_inventory_slots(
        &self,
        _player: PlayerRef,
        read: &mut dyn for<'a> FnMut(InventoryView<'a>),
    ) -> Option<()> {
        let inventory = &self.world.inventory;
        let metadata = |slot: u32| {
            if self.unreadable == Some(slot) {
                return None;
            }
            let stack = inventory.get(slot as usize)?.as_ref()?;
            Some((
                stack.item(),
                NonZeroU32::new(stack.count())?,
                stack.damage_component(),
            ))
        };
        let project =
            |slot: u32, _: (ItemKey, NonZeroU32, Option<u32>)| inventory[slot as usize].clone();
        read(InventoryView::new(0..43, &metadata, &project));
        Some(())
    }
}
impl mod_api::prelude::PlayerMenusBackend for MenuTestHost {
    fn player_container_menu(&self, player: PlayerRef) -> Option<MenuRef> {
        if let Some(open) = &self.world.menu {
            return Some(mod_api::__private::game::menu_ref(
                player,
                open.window,
                open.generation,
            ));
        }
        match self.vanilla_menu {
            Some(
                VanillaMenu::Chest3 { window }
                | VanillaMenu::Furnace { window }
                | VanillaMenu::Crafting { window }
                | VanillaMenu::StationIdentity { window, .. }
                | VanillaMenu::Station { window, .. }
                | VanillaMenu::CustomMod { window, .. },
            ) => Some(mod_api::__private::game::menu_ref(player, window, 1)),
            Some(VanillaMenu::MenuUnavailable) => None,
            Some(VanillaMenu::LiftedToWindow0) | None => {
                Some(mod_api::__private::game::menu_ref(player, 0, 0))
            }
        }
    }
    fn player_container_counter(&self, _player: PlayerRef) -> Option<i32> {
        Some(self.world.counter)
    }
}
impl mod_api::prelude::MenusBackend for MenuTestHost {
    fn menu_container_id(&self, menu: MenuRef) -> Option<i32> {
        let fields = menu.fields();
        if fields.window == 0 {
            return Some(0);
        }
        if self.closing == Some((fields.window, fields.generation)) {
            return Some(fields.window);
        }
        if let Some(open) = self.menu_is(menu) {
            return Some(open.window);
        }
        match self.vanilla_menu {
            Some(
                VanillaMenu::Chest3 { window }
                | VanillaMenu::Furnace { window }
                | VanillaMenu::Crafting { window }
                | VanillaMenu::StationIdentity { window, .. }
                | VanillaMenu::Station { window, .. }
                | VanillaMenu::CustomMod { window, .. },
            ) if fields.window == window => Some(window),
            _ => None,
        }
    }
    fn menu_kind(&self, menu: MenuRef) -> Option<Option<String>> {
        if let Some(open) = self.menu_is(menu) {
            return Some(Some(open.menu.clone()));
        }
        let fields = menu.fields();
        if fields.window == 0 {
            return Some(None);
        }
        match self.vanilla_menu {
            Some(VanillaMenu::Chest3 { window }) if fields.window == window => {
                Some(Some("minecraft:generic_9x3".to_owned()))
            }
            Some(VanillaMenu::Furnace { window }) if fields.window == window => {
                Some(Some("minecraft:furnace".to_owned()))
            }
            Some(VanillaMenu::Crafting { window }) if fields.window == window => {
                Some(Some("minecraft:crafting".to_owned()))
            }
            Some(
                VanillaMenu::StationIdentity { window, kind }
                | VanillaMenu::Station { window, kind, .. }
                | VanillaMenu::CustomMod { window, kind },
            ) if fields.window == window => Some(Some(kind.to_owned())),
            _ => None,
        }
    }
    fn menu_slot_count(&self, menu: MenuRef) -> Option<usize> {
        if let Some(open) = self.menu_is(menu) {
            return Some(open.owned.len() + 36);
        }
        let fields = menu.fields();
        if fields.window == 0 {
            return Some(46);
        }
        match self.vanilla_menu {
            Some(VanillaMenu::Chest3 { window }) if fields.window == window => Some(63),
            Some(VanillaMenu::Furnace { window }) if fields.window == window => Some(39),
            Some(VanillaMenu::Crafting { window }) if fields.window == window => Some(46),
            Some(VanillaMenu::Station {
                window, own_slots, ..
            }) if fields.window == window => Some(own_slots + 36),
            Some(VanillaMenu::CustomMod { window, .. }) if fields.window == window => Some(39),
            Some(VanillaMenu::StationIdentity { window, kind }) if fields.window == window => {
                Some(match kind {
                    "minecraft:stonecutter" | "minecraft:enchantment" => 38,
                    "minecraft:anvil" | "minecraft:grindstone" | "minecraft:cartography_table" => {
                        39
                    }
                    "minecraft:smithing" | "minecraft:loom" => 40,
                    _ => 38,
                })
            }
            _ => None,
        }
    }
    fn menu_slot(&self, menu: MenuRef, slot: usize) -> Option<Option<ItemStack>> {
        let open = self.menu_is(menu)?;
        match self.backing(open, slot)? {
            MenuSlotBacking::Owned(index) => Some(open.owned[index].clone()),
            MenuSlotBacking::Player(index) => Some(self.world.inventory[index].clone()),
            _ => None,
        }
    }
    fn menu_carried(&self, menu: MenuRef) -> Option<Option<ItemStack>> {
        Some(self.menu_is(menu)?.cursor.clone())
    }
    fn menu_slot_backing(&self, menu: MenuRef, slot: usize) -> Option<MenuSlotBacking> {
        // Upstream Sunrise keeps `menu_slot_backing` `Side: server` even after #6835, so client
        // test modes always answer `None` here to prove client prediction never relies on it.
        if self.client_slot_rules != ClientSlotRulesMode::ServerDefault {
            return None;
        }
        self.resolved_slot_backing(menu, slot)
    }
    fn menu_slot_holds(&self, menu: MenuRef, slot: usize, stack: &ItemStack) -> Option<u32> {
        match self.client_slot_rules {
            ClientSlotRulesMode::ClientWithoutSlotRules => return None,
            ClientSlotRulesMode::ClientRestricted { holds, .. } => return Some(holds),
            ClientSlotRulesMode::ServerDefault | ClientSlotRulesMode::ClientWithSlotRules => {}
        }
        let backing = self.resolved_slot_backing(menu, slot)?;
        if matches!(backing, MenuSlotBacking::Player(_)) {
            // A plain `Slot` over `Inventory`: `min(99, the item's max)`.
            let max = mod_api::prelude::ItemsHost::max_stack_size(self, stack.item())?;
            return Some(max.min(99));
        }
        if matches!(backing, MenuSlotBacking::CraftResult) {
            return Some(0);
        }
        Some(99)
    }
    fn menu_slot_gives(&self, menu: MenuRef, slot: usize) -> Option<bool> {
        match self.client_slot_rules {
            ClientSlotRulesMode::ClientWithoutSlotRules => return None,
            ClientSlotRulesMode::ClientRestricted { gives, .. } => return Some(gives),
            ClientSlotRulesMode::ServerDefault | ClientSlotRulesMode::ClientWithSlotRules => {}
        }
        self.resolved_slot_backing(menu, slot).map(|_| true)
    }
}
impl mod_api::prelude::MenusClientBackend for MenuTestHost {}
mod_api::impl_backend_areas!(
    MenuTestHost,
    except(
        entities,
        entity_data,
        entity_flags,
        entity_identity,
        entity_lifetime,
        entity_position,
        entity_sight,
        entity_stance,
        keys,
        level_blocks,
        living,
        menus,
        player_inventory,
        player_menus,
        player_modes,
        player_session,
        scoreboard
    )
);
impl Backend for MenuTestHost {}

impl mod_api::prelude::ItemsBackendMut for MenuTestHost {
    fn game_stack(
        &mut self,
        place: &ItemPlace,
        read: &mut dyn for<'a> FnMut(ItemStackView<'a>),
    ) -> Option<()> {
        let stack = self.place_stack(place)??;
        read(ItemStackView::from_stack(&stack));
        Some(())
    }
    fn game_insert(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        amount: u32,
        tx: &TransactionContext,
    ) -> Result<u32, StackWriteError> {
        if !self.journal.matches(Some(tx)) {
            return Ok(0);
        }
        let Some(held) = self.place_stack(place) else {
            return Ok(0);
        };
        let stack = match held {
            None => resource.to_stack(amount),
            Some(held) if resource.matches(&held) => resource.to_stack(held.count() + amount),
            Some(_) => return Ok(0),
        };
        Ok(if self.set_place(place, stack) {
            amount
        } else {
            0
        })
    }
    fn game_extract(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        amount: u32,
        tx: &TransactionContext,
    ) -> Result<u32, StackWriteError> {
        if !self.journal.matches(Some(tx)) {
            return Ok(0);
        }
        let Some(Some(held)) = self.place_stack(place) else {
            return Ok(0);
        };
        if !resource.matches(&held) {
            return Ok(0);
        }
        let taken = amount.min(held.count());
        let left = held.count() - taken;
        let stack = (left > 0).then(|| resource.to_stack(left)).flatten();
        Ok(if self.set_place(place, stack) {
            taken
        } else {
            0
        })
    }
}
/// MC 26.3 `InventoryMenu` (window 0), matching Sunrise `native_menu_refs.rs`:
/// `0` craft result, `1..=4` 2×2 grid, `5..=8` armour (`Inventory` 39..=36),
/// `9..=35` main inventory (`9..=35`), `36..=44` hotbar (`0..=8`), `45` offhand (`40`).
fn inventory_menu_backing(slot: usize) -> Option<MenuSlotBacking> {
    match slot {
        0 => Some(MenuSlotBacking::CraftResult),
        1..=4 => Some(MenuSlotBacking::CraftGrid(slot - 1)),
        5..=8 => Some(MenuSlotBacking::Player(39 - (slot - 5))),
        9..=35 => Some(MenuSlotBacking::Player(slot)),
        36..=44 => Some(MenuSlotBacking::Player(slot - 36)),
        45 => Some(MenuSlotBacking::Player(40)),
        _ => None,
    }
}

/// MC 26.3 vanilla container menu slot layouts (verified with `javap` against `server-26.3.jar`):
/// - `ChestMenu.threeRows` (`minecraft:generic_9x3`): `0..=26` chest, `27..=53` main inv (`9..=35`), `54..=62` hotbar (`0..=8`).
/// - `AbstractFurnaceMenu` (`minecraft:furnace`): `0` input, `1` fuel, `2` result, `3..=29` main inv (`9..=35`), `30..=38` hotbar (`0..=8`).
/// - `CraftingMenu` (`minecraft:crafting`): `0` result, `1..=9` 3×3 grid, `10..=36` main inv (`9..=35`), `37..=45` hotbar (`0..=8`).
fn vanilla_menu_backing(
    vanilla: VanillaMenu,
    window: i32,
    level: LevelRef,
    slot: usize,
) -> Option<MenuSlotBacking> {
    match vanilla {
        VanillaMenu::Chest3 { window: open } if open == window => match slot {
            0..=26 => Some(MenuSlotBacking::BlockEntity {
                level,
                pos: POS,
                slot,
            }),
            27..=53 => Some(MenuSlotBacking::Player(slot - 27 + 9)),
            54..=62 => Some(MenuSlotBacking::Player(slot - 54)),
            _ => None,
        },
        VanillaMenu::Furnace { window: open } if open == window => match slot {
            0..=2 => Some(MenuSlotBacking::BlockEntity {
                level,
                pos: POS,
                slot,
            }),
            3..=29 => Some(MenuSlotBacking::Player(slot - 3 + 9)),
            30..=38 => Some(MenuSlotBacking::Player(slot - 30)),
            _ => None,
        },
        VanillaMenu::Crafting { window: open } if open == window => match slot {
            0 => Some(MenuSlotBacking::CraftResult),
            1..=9 => Some(MenuSlotBacking::CraftGrid(slot - 1)),
            10..=36 => Some(MenuSlotBacking::Player(slot - 10 + 9)),
            37..=45 => Some(MenuSlotBacking::Player(slot - 37)),
            _ => None,
        },
        VanillaMenu::StationIdentity { window: open, .. } if open == window => {
            Some(MenuSlotBacking::Player(slot))
        }
        VanillaMenu::Station {
            window: open,
            own_slots,
            ..
        } if open == window => {
            if slot < own_slots {
                Some(MenuSlotBacking::BlockEntity {
                    level,
                    pos: POS,
                    slot,
                })
            } else if slot < own_slots + 27 {
                Some(MenuSlotBacking::Player(slot - own_slots + 9))
            } else if slot < own_slots + 36 {
                Some(MenuSlotBacking::Player(slot - own_slots - 27))
            } else {
                None
            }
        }
        VanillaMenu::CustomMod { window: open, .. } if open == window => match slot {
            0..=2 => Some(MenuSlotBacking::Owned(slot)),
            3..=29 => Some(MenuSlotBacking::Player(slot - 3 + 9)),
            30..=38 => Some(MenuSlotBacking::Player(slot - 30)),
            _ => None,
        },
        _ => None,
    }
}

/// `ItemPlace::PlayerSlot`'s number as an `Inventory` index: main 0..36, armour 100..=103 as
/// 36..40, the off hand -106 as 40.
fn inventory_index(slot: i32) -> Option<usize> {
    match slot {
        0..36 => Some(slot as usize),
        100..=103 => Some(slot as usize - 64),
        -106 => Some(40),
        _ => None,
    }
}

impl mod_api::prelude::PlayerInventoryBackendMut for MenuTestHost {
    fn player_drop_stack(
        &mut self,
        _player: PlayerRef,
        stack: ItemStack,
        _thrown_by_player: bool,
    ) -> Result<Option<ItemStack>, StackWriteError> {
        // A dead player throws nothing, and a refused toss isn't thrown: the stack comes back.
        match self.toss_refusal {
            Some(TossRefusal::Cancel) => return Ok(Some(stack)),
            Some(TossRefusal::Die) => self.health = 0.0,
            Some(TossRefusal::Vanish) => self.present = false,
            None => {}
        }
        if self.health <= 0.0 || !self.present {
            return Ok(Some(stack));
        }
        // Sunrise spawns the dropped ItemEntity synchronously on the server thread and fires
        // `Hooks::entity_join_level`, which re-enters installed mods (including `HorizonJava`).
        let id = self.next_entity_id;
        self.next_entity_id += 1;
        let pos = [self.eye[0], self.eye[1] - 0.3, self.eye[2]];
        let mut canceled = false;
        mod_api::dispatch_entity_join_level(
            self,
            "minecraft:overworld",
            "minecraft:item",
            pos,
            false,
            test_entity(WorldEpoch::new(1), id),
            &mut canceled,
        );
        if canceled {
            return Ok(Some(stack));
        }
        self.world.drops.push(stack);
        Ok(None)
    }
    fn player_set_inventory_slot(
        &mut self,
        _player: PlayerRef,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PlayerDataRefusal> {
        let Some(held) = self.world.inventory.get_mut(slot as usize) else {
            return Err(PlayerDataRefusal::Stale);
        };
        *held = stack;
        Ok(())
    }
}
impl mod_api::prelude::PlayerMenusBackendMut for MenuTestHost {
    fn player_open_mod_menu(
        &mut self,
        player: PlayerRef,
        request: ModMenuOpen,
    ) -> Result<Option<MenuRef>, OpenMenuError> {
        let id = request
            .menu
            .id(&*self)
            .map(|id| id.to_string())
            .ok_or(OpenMenuError::NotModMenu)?;
        let (slots, data) = self
            .menu_types
            .iter()
            .find(|(menu, _, _)| *menu == id)
            .map(|(_, slots, data)| (*slots, *data))
            .ok_or(OpenMenuError::NotModMenu)?;
        if request.data.len() != data {
            return Err(OpenMenuError::DataCountMismatch);
        }
        // The old window closes as a close does, before the new one is built.
        self.close_window();
        self.world.counter = self.world.counter % 100 + 1;
        self.world.generation += 1;
        self.world.menu = Some(OpenMenu {
            window: self.world.counter,
            generation: self.world.generation,
            menu: id.clone(),
            owned: vec![None; slots],
            cursor: None,
            data: request.data.clone(),
        });
        self.opens.push((id, request.pos));
        Ok(Some(mod_api::__private::game::menu_ref(
            player,
            self.world.counter,
            self.world.generation,
        )))
    }
    fn player_next_container_counter(&mut self, _player: PlayerRef) -> Option<i32> {
        self.world.counter = self.world.counter % 100 + 1;
        Some(self.world.counter)
    }
}
impl mod_api::prelude::MenusBackendMut for MenuTestHost {
    fn menu_close_container(&mut self, menu: MenuRef) -> bool {
        self.menu_is(menu).is_some() && self.close_window()
    }
    fn menu_set_data_slot(
        &mut self,
        _menu: MenuRef,
        _index: usize,
        _value: i32,
    ) -> Result<bool, MenuDataRefusal> {
        Err(MenuDataRefusal::InvalidIndex)
    }
}
impl mod_api::prelude::PlayerProgressBackendMut for MenuTestHost {
    fn player_award_stat(
        &mut self,
        _player: PlayerRef,
        stat_type: StatType,
        key: &str,
        amount: i32,
    ) -> bool {
        self.world.stats.push((stat_type, key.to_owned(), amount));
        true
    }
}
impl mod_api::prelude::PlayerRecipesBackendMut for MenuTestHost {
    fn player_award_recipes(&mut self, _player: PlayerRef, recipes: &[&str]) -> Option<i32> {
        self.world
            .recipes
            .extend(recipes.iter().map(|recipe| (*recipe).to_owned()));
        Some(recipes.len() as i32)
    }
}
impl mod_api::prelude::LevelEntitiesBackendMut for MenuTestHost {
    fn level_spawn_item(
        &mut self,
        _level: LevelRef,
        x: f64,
        y: f64,
        z: f64,
        stack: ItemStack,
        _pickup_delay: i32,
    ) -> Result<Option<EntityRef>, StackWriteError> {
        let id = self.next_entity_id;
        self.next_entity_id += 1;
        let mut canceled = false;
        mod_api::dispatch_entity_join_level(
            self,
            "minecraft:overworld",
            "minecraft:item",
            [x, y, z],
            false,
            test_entity(WorldEpoch::new(1), id),
            &mut canceled,
        );
        if canceled {
            return Ok(None);
        }
        self.world.spawned.push((stack, [x, y, z]));
        Ok(Some(test_entity(WorldEpoch::new(1), id)))
    }
}
/// `LevelRef::with_random`: the level's live stream, lent for one draw closure.
impl mod_api::prelude::LevelTickingBackendMut for MenuTestHost {
    fn level_block_tick(&mut self, _level: LevelRef, _pos: [i32; 3]) -> bool {
        false
    }
    fn level_block_random_tick(&mut self, _level: LevelRef, _pos: [i32; 3]) -> bool {
        false
    }
    fn with_level_random(&mut self, level: LevelRef, draw: mod_api::RandomDraw<'_>) {
        if level == self.fake.level.level()
            && let Some(random) = self.level_random.as_mut()
        {
            draw.run(random);
        }
    }
}
/// The sound calls the bridge makes: `next_sound_seed` then `play_seeded_sound`.
impl mod_api::prelude::LevelEffectsBackendMut for MenuTestHost {
    fn level_next_sound_seed(&mut self, level: LevelRef) -> Option<i64> {
        use mod_api::RandomSource as _;
        (level == self.fake.level.level()).then(|| self.sound_seeds.next_long())
    }
    fn level_play_seeded_sound(
        &mut self,
        level: LevelRef,
        sound: &str,
        at: [f64; 3],
        _source: mod_api::SoundSource,
        volume: f32,
        pitch: f32,
        _except: Option<PlayerRef>,
        seed: i64,
    ) -> bool {
        if level != self.fake.level.level() {
            return false;
        }
        self.sounds
            .push((sound.to_owned(), at, volume, pitch, seed));
        true
    }
}
mod_api::impl_backend_mut_areas!(
    MenuTestHost,
    except(
        items,
        level_effects,
        level_entities,
        level_ticking,
        living,
        menus,
        player_inventory,
        player_menus,
        player_progress,
        player_recipes
    )
);
impl BackendMut for MenuTestHost {}

fn test_block_state() -> BlockState {
    let key: BlockKey = mod_api::__private::parts_installation::block_key(0);
    mod_api::__private::block_state_from_ordinal(key, 0)
}

#[test]
fn a_click_reads_the_online_players_base_and_effective_range_separately() {
    use crate::server_facts::interaction_ranges;
    let mut host = MenuTestHost::new(&[], &[]);
    let (block, entity) = interaction_ranges(&host, UUID);
    let block = block.unwrap();
    assert_eq!((block.value, block.base), (4.5, 3.25));
    assert!(entity.is_none());
    assert_eq!(interaction_ranges(&host, UUID + 1), (None, None));
    host.present = false;
    assert_eq!(interaction_ranges(&host, UUID), (None, None));
}

/// A missing pose stays unknown even when the key flag is present.
#[test]
fn a_break_pose_does_not_use_the_shift_key() {
    use crate::server_facts::player_crouching;
    let mut host = MenuTestHost::new(&[], &[]);
    for pose in [Some(true), Some(false), None] {
        host.crouching = pose;
        host.shift_keys[0] = Some(pose != Some(true));
        assert_eq!(player_crouching(&host, UUID), pose);
        assert_eq!(player_crouching(&host, UUID + 1), None);
    }
    host.crouching = Some(true);
    host.present = false;
    assert_eq!(player_crouching(&host, UUID), None);
}

/// An empty list is one that was read. Tags that cannot be told exactly are not made empty.
#[test]
fn a_break_reads_the_online_players_exact_tags() {
    use crate::server_facts::player_tags;
    use mod_api::{JavaString, Tag};
    use std::collections::BTreeSet;
    let mut host = MenuTestHost::new(&[], &[]);
    assert_eq!(player_tags(&host, UUID), None);
    let cases: [&[&str]; 3] = [&[], &["fallingtree-disabled"], &["b", "\u{1f680}", "b"]];
    for tags in cases {
        host.tags = Some(saved_tags(tags));
        let expected: BTreeSet<String> = tags.iter().map(ToString::to_string).collect();
        assert_eq!(player_tags(&host, UUID), Some(expected));
        assert_eq!(player_tags(&host, UUID + 1), None);
    }

    let unpaired = Tag::String(JavaString(vec![0xD800]));
    host.tags = Some(vec![Tag::String("a".into()), unpaired]);
    assert_eq!(player_tags(&host, UUID), None);

    let many: Vec<String> = (0..1025).map(|tag| tag.to_string()).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    host.tags = Some(saved_tags(&many));
    assert_eq!(player_tags(&host, UUID), None);
    host.tags = Some(saved_tags(&many[1..]));
    assert_eq!(player_tags(&host, UUID).unwrap().len(), 1024);

    host.present = false;
    assert_eq!(player_tags(&host, UUID), None);
}

#[test]
fn a_break_reads_the_online_players_mode() {
    use crate::server_facts::player_creative;
    let mut host = MenuTestHost::new(&[], &[]);
    for mode in [Some(true), Some(false), None] {
        host.creative = mode;
        assert_eq!(player_creative(&host, UUID), mode);
        assert_eq!(player_creative(&host, UUID + 1), None);
    }
    host.creative = Some(true);
    host.present = false;
    assert_eq!(player_creative(&host, UUID), None);
}

/// A block click's hands are the live inventory's selected slot and off hand. An empty hand is
/// one that was read; nothing stands in for hands that were not.
#[test]
fn a_block_click_reads_both_hands_of_the_live_inventory() {
    let mut host = MenuTestHost::new(&["minecraft:bread", "minecraft:torch"], &[]);
    let hands = |host: &MenuTestHost, uuid: u128, hand: Hand, stack: Option<&ItemStack>| {
        let held = crate::server_facts::clicked_hands(host, uuid, hand, stack)?;
        assert_eq!(held.creative, None);
        let text = |stack: Option<crate::runtime::events::FacadeStack>| {
            stack.map(|stack| format!("{} {}", stack.count, stack.item))
        };
        Some((text(held.main_hand), text(held.off_hand)))
    };
    assert_eq!(hands(&host, UUID, Hand::Main, None), Some((None, None)));
    let (bread, torch) = (
        host.stack("minecraft:bread", 2),
        host.stack("minecraft:torch", 64),
    );
    // Another hotbar slot and the armour beside the off hand are no hand.
    host.world.inventory[1] = Some(torch.clone());
    host.world.inventory[39] = Some(torch.clone());
    assert_eq!(hands(&host, UUID, Hand::Main, None), Some((None, None)));
    host.world.inventory[0] = Some(bread.clone());
    host.world.inventory[40] = Some(torch.clone());
    let both = Some((
        Some("2 minecraft:bread".to_owned()),
        Some("64 minecraft:torch".to_owned()),
    ));
    assert_eq!(hands(&host, UUID, Hand::Main, Some(&bread)), both);
    assert_eq!(hands(&host, UUID, Hand::Off, Some(&torch)), both);
    // The clicked hand no longer holds what the click came with.
    let one = host.stack("minecraft:bread", 1);
    for stack in [None, Some(&one), Some(&torch)] {
        assert_eq!(hands(&host, UUID, Hand::Main, stack), None, "{stack:?}");
    }
    // Another player, and one who left.
    assert_eq!(hands(&host, UUID + 1, Hand::Main, Some(&bread)), None);
    host.present = false;
    assert_eq!(hands(&host, UUID, Hand::Main, Some(&bread)), None);
}

#[test]
fn a_block_click_checks_selection_and_unreadable_slots() {
    use crate::server_facts::clicked_hands;
    let mut host = MenuTestHost::new(&["minecraft:bread", "minecraft:torch"], &[]);
    let bread = host.stack("minecraft:bread", 2);
    let torch = host.stack("minecraft:torch", 64);
    host.world.inventory[0] = Some(torch.clone());
    host.world.inventory[3] = Some(bread.clone());
    host.world.inventory[40] = Some(torch.clone());
    host.selected = Some(3);
    let both = clicked_hands(&host, UUID, Hand::Main, Some(&bread)).unwrap();
    assert_eq!(both.main_hand.as_ref().unwrap().item, "minecraft:bread");
    assert_eq!(both.off_hand.as_ref().unwrap().count, 64);
    host.unreadable = Some(40);
    let main = clicked_hands(&host, UUID, Hand::Main, Some(&bread)).unwrap();
    assert_eq!(main.main_hand, both.main_hand);
    assert!(main.off_hand.is_none());
    assert!(clicked_hands(&host, UUID, Hand::Off, Some(&torch)).is_none());
    host.unreadable = Some(3);
    let off = clicked_hands(&host, UUID, Hand::Off, Some(&torch)).unwrap();
    assert!(off.main_hand.is_none());
    assert_eq!(off.off_hand, both.off_hand);
    assert!(clicked_hands(&host, UUID, Hand::Main, Some(&bread)).is_none());
    host.unreadable = None;
    for selected in [None, Some(9)] {
        host.selected = selected;
        assert!(clicked_hands(&host, UUID, Hand::Off, Some(&torch)).is_none());
    }
}

/// An attack's main hand is the live selected slot. A slot that gives no stack proves nothing.
#[test]
fn an_attack_reads_only_a_main_hand_that_holds_something() {
    use crate::server_facts::attacking_hand;
    let mut host = MenuTestHost::new(&["minecraft:end_portal_frame", "minecraft:torch"], &[]);
    let torch = host.stack("minecraft:torch", 64);
    host.world.inventory[0] = Some(torch.clone());
    host.world.inventory[40] = Some(torch);
    host.selected = Some(3);
    assert_eq!(attacking_hand(&host, UUID), None);
    host.world.inventory[3] = Some(host.stack("minecraft:end_portal_frame", 2));
    let held = attacking_hand(&host, UUID).unwrap();
    let main = held.main_hand.unwrap();
    assert_eq!(
        (main.item.as_str(), main.count),
        ("minecraft:end_portal_frame", 2)
    );
    assert_eq!((held.off_hand, held.creative), (None, None));
    assert_eq!(attacking_hand(&host, UUID + 1), None);
    host.unreadable = Some(3);
    assert_eq!(attacking_hand(&host, UUID), None);
    host.unreadable = None;
    for selected in [None, Some(9)] {
        host.selected = selected;
        assert_eq!(attacking_hand(&host, UUID), None);
    }
    host.selected = Some(3);
    host.present = false;
    assert_eq!(attacking_hand(&host, UUID), None);
}

/// A break's main hand is the live selected slot, with what its own components say of its wear. The
/// tags and the block states this host does not serve stay unread, not empty.
#[test]
fn a_break_reads_the_selected_stack_and_its_wear() {
    use crate::runtime::events::{BreakHand, Durability, FacadeStack};
    use crate::server_facts::breaking_hand;
    use mod_api::{Compound, Tag};
    let mut host = axe_host();
    host.selected = Some(3);
    assert_eq!(breaking_hand(&host, UUID), None);
    let axe = host.stack("minecraft:iron_axe", 1);
    let worn = |damage| Durability::Worn { max: 250, damage };
    let mut hurt = axe.clone();
    hurt.set_damage(7);
    let mut cleared = hurt.clone();
    cleared.clear_damage();
    let patched = |id: &str, value: Tag| {
        let mut stack = axe.clone();
        stack
            .set_components([(id.into(), value)].into_iter().collect::<Compound>())
            .unwrap();
        stack
    };
    let unit = || Tag::Compound(Compound::default());
    for (stack, durability) in [
        (axe.clone(), worn(0)),
        (hurt, worn(7)),
        (cleared, Durability::None),
        (patched("minecraft:unbreakable", unit()), Durability::None),
        (patched("!minecraft:max_damage", unit()), Durability::None),
        (
            patched("minecraft:max_damage", Tag::Int(9)),
            Durability::Worn { max: 9, damage: 0 },
        ),
        (host.stack("minecraft:torch", 1), Durability::None),
    ] {
        let item = stack.item().id(&host).unwrap().to_owned();
        host.world.inventory[3] = Some(stack);
        let expected = BreakHand {
            stack: FacadeStack { item, count: 1 },
            tags: None,
            durability,
            cuts_oak_log: None,
        };
        assert_eq!(breaking_hand(&host, UUID), Some(expected));
    }
    assert_eq!(breaking_hand(&host, UUID + 1), None);
    host.unreadable = Some(3);
    assert_eq!(breaking_hand(&host, UUID), None);
    host.unreadable = None;
    for selected in [None, Some(9)] {
        host.selected = selected;
        assert_eq!(breaking_hand(&host, UUID), None);
    }
    host.selected = Some(3);
    host.present = false;
    assert_eq!(breaking_hand(&host, UUID), None);
}

/// A click's state is the live level's own at that position, whole, or none.
#[test]
fn a_clicked_state_is_the_live_levels() {
    let mut host = MenuTestHost::new(&[], &[]);
    host.block = "minecraft:snow[layers=3]".into();
    let overworld = mod_api::prelude::EntitiesHost::level(&host, "minecraft:overworld").unwrap();
    let state = crate::clicked_state(&host, "minecraft:overworld", [200, 68, 522]).unwrap();
    assert_eq!(state.block, "minecraft:snow");
    assert_eq!(state.properties, [("layers".into(), "3".into())].into());
    assert_eq!(host.block_reads.take(), [(overworld, [200, 68, 522])]);

    // A level the server has not loaded is never read, and no other stands in for it.
    assert!(crate::clicked_state(&host, "minecraft:the_nether", [200, 68, 522]).is_none());
    assert!(host.block_reads.take().is_empty());
    assert!(crate::clicked_state(&host, "minecraft:overworld", [200, 320, 522]).is_none());
    host.block = "minecraft:snow[layers".into();
    assert!(crate::clicked_state(&host, "minecraft:overworld", [200, 68, 522]).is_none());
}

fn right_click<'a>() -> BlockClick<'a> {
    mod_api::__private::built::BlockClick {
        side: LogicalSide::Server,
        dimension: LevelDimension::Overworld,
        pos: POS,
        hit: BlockHit::new([12.5, 66.0, -6.5], [0, 1, 0], false),
        hand: Hand::Main,
        stack: None,
        player: UUID,
        player_entity_id: ENTITY_ID as i32,
    }
    .into()
}

// ---------------------------------------------------------------------------
// The mod as Sunrise installs it
// ---------------------------------------------------------------------------

/// The bridge's hooks as the game installs them: `HorizonJava`'s entity and player ticks, and
/// the `JavaMenuPart` (clicks, `menu_removed`) its registration attaches to the menu type.
struct BridgeMod {
    java: Arc<HorizonJava>,
    menus: &'static [&'static str],
}

#[mod_api::__subscriptions]
impl Hooks for BridgeMod {
    fn register(&self, registrar: &mut dyn Registrar, _context: &RegistrationContext) {
        for menu in self.menus {
            registrar.menu_part(
                menu,
                JavaMenuPart::new(crate::game_dispatch::StateHandle::new(&self.java)),
            );
        }
    }
    fn entity_join_level(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::EntityJoinLevelEvent<'_>,
    ) -> mod_api::Flow {
        Hooks::entity_join_level(&*self.java, host, event)
    }
    fn entity_tick_pre(&self, host: HostSide<'_>, event: &mut EntityTickPreEvent<'_>) -> Flow {
        Hooks::entity_tick_pre(&*self.java, host, event)
    }
    fn entity_tick_post(&self, host: HostSide<'_>, event: &mut EntityTickPostEvent<'_>) {
        Hooks::entity_tick_post(&*self.java, host, event);
    }
    fn player_tick_post(&self, host: HostSide<'_>, event: &mut PlayerTickPostEvent) {
        Hooks::player_tick_post(&*self.java, host, event);
    }
    fn player_container_close(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerContainerCloseEvent<'_>,
    ) {
        Hooks::player_container_close(&*self.java, host, event);
    }
    fn player_logged_out(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerLoggedOutEvent<'_>,
    ) {
        Hooks::player_logged_out(&*self.java, host, event);
    }
    fn server_stopping(&self, host: &mut dyn ServerHost, event: &mut mod_api::ServerStoppingEvent) {
        Hooks::server_stopping(&*self.java, host, event);
    }
}

/// A jar run the way this mod runs one, held by a fresh `HorizonJava` whose player logged in.
fn java_with(jar: Arc<NativeJar>) -> Arc<HorizonJava> {
    let host = jar
        .try_seed_host(StdHost::new().with_game_version("26.3"))
        .expect("seed host");
    java_from(jar, host)
}

/// [`java_with`] for a server jar whose Mixins into the game's bootstrap run first, as the mod
/// boots one (a nested Bundle API registering its contents component type).
fn java_booted(jar: Arc<NativeJar>) -> Arc<HorizonJava> {
    let mut host = jar
        .try_seed_host(
            StdHost::new()
                .with_game_version("26.3")
                .with_environment_type("SERVER"),
        )
        .expect("seed host");
    assert_eq!(
        jar.run_bootstrap_static_injectors(&mut host, &crate::runtime::ExecutionBudget::UNBOUNDED),
        Vec::<String>::new()
    );
    java_from(jar, host)
}

fn java_from(jar: Arc<NativeJar>, mut host: StdHost) -> Arc<HorizonJava> {
    for entry in jar.discover_entrypoints("main") {
        jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
            .expect("run main");
    }
    // The player joined: their `ServerPlayer` is session 1, life 0.
    host.server_player_created(UUID, 1, 0);
    let java = Arc::new(HorizonJava::default());
    // A jar whose entrypoints ran clean: its start is over, so what it counts from here is the
    // bridge's.
    let mut row = crate::JarRow::refused("fixture.jar", "fixture".to_owned(), String::new());
    row.verdict = "ran-clean";
    row.reason = None;
    row.start_counting(&host);
    {
        let mut state: std::sync::MutexGuard<'_, State> = java.state.lock().unwrap();
        state.loaded = true;
        state.lives.insert(UUID, (1, 0));
        state.jars.push(LoadedJar {
            row,
            jar,
            host,
            listeners: Vec::new(),
            orderings: Vec::new(),
            commands: Vec::new(),
            native_commands: Vec::new(),
            commands_registered: false,
            stages_ran: 1,
            failures: Vec::new(),
            hooks: crate::runtime::GameHookRegistrations::default(),
            hook_state: crate::runtime::GameHookState::default(),
        });
    }
    java
}

fn with_bridge(java: &Arc<HorizonJava>, menus: &'static [&'static str], run: impl FnOnce()) {
    let mods: mod_api::Mods = vec![ModEntry::new(
        "horizon_java",
        Box::new(BridgeMod {
            java: Arc::clone(java),
            menus,
        }),
    )]
    .into();
    mod_api::testing::with_mods(mods.clone(), || {
        mod_api::__private::part_tests::install_parts_fixture(&mods).expect("install the parts");
        run();
    });
    // Every Java failure is one the test asserted and took ([`take_failures`]): a failed call
    // still moves items, so a test that reads only the items would pass with Java throwing.
    assert_eq!(
        take_failures(java),
        [],
        "a Java call failed that the test never examined"
    );
}

/// The jar's failed block-use and live-menu calls so far, each with the counted calls the same
/// call made (`block_use::Tally::failures`), taken: [`with_bridge`] fails a test that leaves
/// any unexamined.
fn take_failures(java: &HorizonJava) -> Vec<FailedCall> {
    let mut state: std::sync::MutexGuard<'_, State> = java.state.lock().unwrap();
    std::mem::take(&mut state.jars[0].row.block_use.failures)
}

/// The game stops the server: Sunrise's `server_stopping` dispatch reaches the mod, which logs
/// each jar's line and rewrites its report from the rows.
fn stop_server(host: &mut MenuTestHost) {
    mod_api::dispatch_server_stopping(host, false);
}

/// What the mod's report says of the jar, as the game's `server_stopping` left it.
fn report_row(java: &HorizonJava) -> serde_json::Value {
    let state: std::sync::MutexGuard<'_, State> = java.state.lock().unwrap();
    crate::report_json(&state, &java.lock_client())["jars"][0].clone()
}

/// The jar's counted calls and hooks so far, by name.
/// Round 18 (review17 F5): the rune crafting altar's `BlockItem` sets
/// `useBlockDescriptionPrefix()`, which its inferred declaration cannot carry, so every real Runes
/// boot counts its registration once.
const RUNES_DESCRIPTION: &str = "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry the item's description id";

/// What a real Runes boot has counted before anything else runs: [`RUNES_DESCRIPTION`] once.
fn runes_declared() -> Vec<(String, usize)> {
    vec![(RUNES_DESCRIPTION.to_owned(), 1)]
}

fn counted(java: &HorizonJava) -> Vec<(String, usize)> {
    let state: std::sync::MutexGuard<'_, State> = java.state.lock().unwrap();
    state.jars[0].host.unknown_host_calls()
}

/// Boot `jar` on `java.client` (with `CLIENT` environment, optional bootstrap static injectors,
/// and `"main"` entrypoints) so client-side `ItemPart` hooks run against the resident client jar.
fn attach_client_jar(java: &HorizonJava, jar: Arc<NativeJar>, bootstrap: bool) {
    let mut host = jar
        .try_seed_host(
            StdHost::new()
                .with_game_version("26.3")
                .with_environment_type("CLIENT"),
        )
        .expect("seed client host");
    if bootstrap {
        let mut units = vec![crate::runtime::BootstrapUnit {
            runner: jar.as_ref(),
            host: &mut host,
            sources: vec![jar.as_ref()],
        }];
        assert_eq!(
            crate::runtime::run_bootstrap_injectors(
                &mut units,
                &crate::runtime::ExecutionBudget::UNBOUNDED,
            ),
            Vec::<String>::new()
        );
    }
    for entry in jar.discover_entrypoints("main") {
        jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
            .expect("run client main");
    }
    java.lock_client()
        .push_test_jar("fixture.jar", "fixture", jar, host);
}

/// The client resident jar's counted calls so far, by name.
fn client_counted(java: &HorizonJava) -> Vec<(String, usize)> {
    java.lock_client().first_jar_counted()
}

fn on_a_big_stack(name: &str, run: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name(name.into())
        .stack_size(16 * 1024 * 1024)
        .spawn(run)
        .expect("spawn test thread")
        .join()
        .unwrap();
}

/// Like [`on_a_big_stack`], but panics if `run` does not finish within `timeout` so a re-entrant
/// lock deadlock fails fast instead of hanging the test runner.
fn on_a_big_stack_within(
    name: &str,
    timeout: std::time::Duration,
    run: impl FnOnce() + Send + 'static,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::Builder::new()
        .name(name.into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
            let _ = tx.send(result);
        })
        .expect("spawn test thread");
    match rx.recv_timeout(timeout) {
        Ok(Ok(())) => handle.join().expect("join test thread"),
        Ok(Err(payload)) => std::panic::resume_unwind(payload),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            panic!("{name}: timed out after {timeout:?} (likely re-entrant lock deadlock)");
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            panic!("{name}: worker thread exited without reporting a result");
        }
    }
}

// ---------------------------------------------------------------------------
// The javac fixture
// ---------------------------------------------------------------------------

/// `demo.Bench` opens `demo.BenchMenu` (cobblestone + amethyst shard make 4 stone bricks;
/// taking them shrinks each input; the second input refuses dirt), as in the runtime's
/// `fixtures/live_menu`, whose oracle pins these sources' click semantics on Java 25.
/// `BenchMenu.onTake` also prints the player's `tickCount`, the fact Sunrise supplies.
/// `demo.NullBench`'s provider builds no menu (`createMenu` answers `null`).
pub(crate) const DEMO_SOURCES: &[(&str, &str)] = &[
    (
        "demo/Probe.java",
        "package demo;\n\
         import net.fabricmc.api.ModInitializer;\n\
         import net.minecraft.core.Registry;\n\
         import net.minecraft.core.registries.BuiltInRegistries;\n\
         import net.minecraft.resources.Identifier;\n\
         import net.minecraft.world.level.block.Block;\n\
         import net.minecraft.world.level.block.state.BlockBehaviour;\n\
         public final class Probe implements ModInitializer {\n\
           public static Block BENCH;\n\
           public static Block CHAIN_BENCH;\n\
           public static Block DRAW_BENCH;\n\
           @Override public void onInitialize() {\n\
             Registry.register(BuiltInRegistries.MENU, Identifier.fromNamespaceAndPath(\"demo\", \"bench\"), BenchMenu.TYPE);\n\
             BENCH = new Bench(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.core.registries.Registries.BLOCK, net.minecraft.resources.Identifier.fromNamespaceAndPath(\"fixture\", \"block\"))));\n\
             Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath(\"demo\", \"bench\"), BENCH);\n\
             Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath(\"demo\", \"null_bench\"), new NullBench(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.core.registries.Registries.BLOCK, net.minecraft.resources.Identifier.fromNamespaceAndPath(\"fixture\", \"block\")))));\n\
             Registry.register(BuiltInRegistries.MENU, Identifier.fromNamespaceAndPath(\"demo\", \"data\"), DataMenu.TYPE);\n\
             Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath(\"demo\", \"data_bench\"), new DataBench(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.core.registries.Registries.BLOCK, net.minecraft.resources.Identifier.fromNamespaceAndPath(\"fixture\", \"block\")))));\n\
             Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath(\"demo\", \"odd_bench\"), new OddBench(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.core.registries.Registries.BLOCK, net.minecraft.resources.Identifier.fromNamespaceAndPath(\"fixture\", \"block\")))));\n\
             CHAIN_BENCH = new ChainBench(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.core.registries.Registries.BLOCK, net.minecraft.resources.Identifier.fromNamespaceAndPath(\"fixture\", \"block\"))));\n\
             Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath(\"demo\", \"chain_bench\"), CHAIN_BENCH);\n\
             DRAW_BENCH = new DrawBench(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.core.registries.Registries.BLOCK, net.minecraft.resources.Identifier.fromNamespaceAndPath(\"fixture\", \"block\"))));\n\
             Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath(\"demo\", \"draw_bench\"), DRAW_BENCH);\n\
           }\n\
         }",
    ),
    (
        "demo/Bench.java",
        "package demo;\n\
         import net.minecraft.core.BlockPos;\n\
         import net.minecraft.network.chat.Component;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.SimpleMenuProvider;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.level.Level;\n\
         import net.minecraft.world.level.block.Block;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         import net.minecraft.world.phys.BlockHitResult;\n\
         public class Bench extends Block {\n\
           public Bench(Properties properties) { super(properties); }\n\
           @Override protected InteractionResult useWithoutItem(BlockState state, Level level, BlockPos pos, Player player, BlockHitResult hit) {\n\
             if (level.isClientSide()) return InteractionResult.SUCCESS;\n\
             player.openMenu(new SimpleMenuProvider((id, inventory, p) -> new BenchMenu(id, inventory, ContainerLevelAccess.create(level, pos)), Component.translatable(\"container.demo.bench\")));\n\
             return InteractionResult.CONSUME;\n\
           }\n\
         }",
    ),
    (
        "demo/DrawBench.java",
        "package demo;\n\
         import net.minecraft.core.BlockPos;\n\
         import net.minecraft.network.chat.Component;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.SimpleMenuProvider;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.level.Level;\n\
         import net.minecraft.world.level.block.Block;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         import net.minecraft.world.phys.BlockHitResult;\n\
         public class DrawBench extends Block {\n\
           public DrawBench(Properties properties) { super(properties); }\n\
           @Override protected InteractionResult useWithoutItem(BlockState state, Level level, BlockPos pos, Player player, BlockHitResult hit) {\n\
             if (level.isClientSide()) return InteractionResult.SUCCESS;\n\
             player.openMenu(new SimpleMenuProvider((id, inventory, p) -> new DrawBenchMenu(id, inventory, ContainerLevelAccess.create(level, pos), level), Component.translatable(\"container.demo.bench\")));\n\
             return InteractionResult.CONSUME;\n\
           }\n\
         }",
    ),
    (
        // The bench, but its `removed` draws the level's random after vanilla's: on a
        // disconnect, `clearContainer` has dropped the inputs by then.
        "demo/DrawBenchMenu.java",
        "package demo;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.level.Level;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         public class DrawBenchMenu extends BenchMenu {\n\
           private final Level level;\n\
           public DrawBenchMenu(int id, Inventory inventory, ContainerLevelAccess access, Level level) {\n\
             super(id, inventory, access);\n\
             this.level = level;\n\
           }\n\
           @Override protected boolean isValidBlock(BlockState state) { return state.is(Probe.DRAW_BENCH); }\n\
           @Override public void removed(Player player) {\n\
             super.removed(player);\n\
             System.out.println(\"mod: removed drew \" + level.getRandom().nextInt());\n\
           }\n\
         }",
    ),
    (
        "demo/ChainBench.java",
        "package demo;\n\
         import net.minecraft.core.BlockPos;\n\
         import net.minecraft.network.chat.Component;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.SimpleMenuProvider;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.level.Level;\n\
         import net.minecraft.world.level.block.Block;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         import net.minecraft.world.phys.BlockHitResult;\n\
         public class ChainBench extends Block {\n\
           public ChainBench(Properties properties) { super(properties); }\n\
           @Override protected InteractionResult useWithoutItem(BlockState state, Level level, BlockPos pos, Player player, BlockHitResult hit) {\n\
             if (level.isClientSide()) return InteractionResult.SUCCESS;\n\
             player.openMenu(new SimpleMenuProvider((id, inventory, p) -> new ChainMenu(id, inventory, ContainerLevelAccess.create(level, pos)), Component.translatable(\"container.demo.bench\")));\n\
             return InteractionResult.CONSUME;\n\
           }\n\
         }",
    ),
    (
        "demo/ChainMenu.java",
        "package demo;\n\
         import net.minecraft.network.chat.Component;\n\
         import net.minecraft.world.SimpleMenuProvider;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.item.ItemStack;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         /** The bench whose shift-click on the base opens a fresh bench and moves the base into it:\n\
          *  the new window opens holding what the click's Java put there. */\n\
         public class ChainMenu extends BenchMenu {\n\
           public ChainMenu(int id, Inventory inventory, ContainerLevelAccess access) { super(id, inventory, access); }\n\
           @Override protected boolean isValidBlock(BlockState state) { return state.is(Probe.CHAIN_BENCH); }\n\
           @Override public ItemStack quickMoveStack(Player player, int index) {\n\
             if (index != 0) return ItemStack.EMPTY;\n\
             ItemStack base = inputSlots.getItem(0);\n\
             inputSlots.setItem(0, ItemStack.EMPTY);\n\
             ContainerLevelAccess where = access;\n\
             ChainMenu[] next = new ChainMenu[1];\n\
             player.openMenu(new SimpleMenuProvider((id, inventory, p) -> next[0] = new ChainMenu(id, inventory, where), Component.translatable(\"container.demo.bench\")));\n\
             next[0].inputSlots.setItem(0, base);\n\
             return ItemStack.EMPTY;\n\
           }\n\
         }",
    ),
    (
        "demo/NullBench.java",
        "package demo;\n\
         import net.minecraft.core.BlockPos;\n\
         import net.minecraft.network.chat.Component;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.SimpleMenuProvider;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.level.Level;\n\
         import net.minecraft.world.level.block.Block;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         import net.minecraft.world.phys.BlockHitResult;\n\
         public class NullBench extends Block {\n\
           public NullBench(Properties properties) { super(properties); }\n\
           @Override protected InteractionResult useWithoutItem(BlockState state, Level level, BlockPos pos, Player player, BlockHitResult hit) {\n\
             if (level.isClientSide()) return InteractionResult.SUCCESS;\n\
             player.openMenu(new SimpleMenuProvider((id, inventory, p) -> null, Component.translatable(\"container.demo.none\")));\n\
             return InteractionResult.CONSUME;\n\
           }\n\
         }",
    ),
    (
        "demo/BenchMenu.java",
        "package demo;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.inventory.ItemCombinerMenu;\n\
         import net.minecraft.world.inventory.ItemCombinerMenuSlotDefinition;\n\
         import net.minecraft.world.inventory.MenuType;\n\
         import net.minecraft.world.inventory.Slot;\n\
         import net.minecraft.world.item.ItemStack;\n\
         import net.minecraft.world.item.Items;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         public class BenchMenu extends ItemCombinerMenu {\n\
           public static final MenuType<BenchMenu> TYPE = Types.bench();\n\
           public BenchMenu(int id, Inventory inventory) { this(id, inventory, ContainerLevelAccess.NULL); }\n\
           public BenchMenu(int id, Inventory inventory, ContainerLevelAccess access) { super(TYPE, id, inventory, access, slots()); }\n\
           private static ItemCombinerMenuSlotDefinition slots() {\n\
             return ItemCombinerMenuSlotDefinition.create()\n\
                 .withSlot(0, 27, 47, stack -> true)\n\
                 .withSlot(1, 76, 47, stack -> !stack.is(Items.DIRT))\n\
                 .withResultSlot(2, 134, 47)\n\
                 .build();\n\
           }\n\
           @Override protected boolean isValidBlock(BlockState state) { return state.is(Probe.BENCH); }\n\
           @Override public void createResult() {\n\
             ItemStack base = inputSlots.getItem(0);\n\
             ItemStack addition = inputSlots.getItem(1);\n\
             if (base.is(Items.COBBLESTONE) && addition.is(Items.AMETHYST_SHARD)) {\n\
               resultSlots.setItem(0, new ItemStack(Items.STONE_BRICKS, 4));\n\
             } else {\n\
               resultSlots.setItem(0, ItemStack.EMPTY);\n\
             }\n\
           }\n\
           @Override protected void onTake(Player player, ItemStack stack) {\n\
             System.out.println(\"mod: onTake at tick \" + player.tickCount);\n\
             stack.onCraftedBy(player, stack.getCount());\n\
             shrink(0);\n\
             shrink(1);\n\
           }\n\
           private void shrink(int index) {\n\
             ItemStack stack = inputSlots.getItem(index);\n\
             if (!stack.isEmpty()) { stack.shrink(1); inputSlots.setItem(index, stack); }\n\
           }\n\
           @Override public boolean canTakeItemForPickAll(ItemStack stack, Slot slot) {\n\
             return slot.container != resultSlots && super.canTakeItemForPickAll(stack, slot);\n\
           }\n\
         }",
    ),
    (
        "demo/DataBench.java",
        "package demo;\n\
         import net.minecraft.core.BlockPos;\n\
         import net.minecraft.network.chat.Component;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.SimpleMenuProvider;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.level.Level;\n\
         import net.minecraft.world.level.block.Block;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         import net.minecraft.world.phys.BlockHitResult;\n\
         public class DataBench extends Block {\n\
           public DataBench(Properties properties) { super(properties); }\n\
           @Override protected InteractionResult useWithoutItem(BlockState state, Level level, BlockPos pos, Player player, BlockHitResult hit) {\n\
             if (level.isClientSide()) return InteractionResult.SUCCESS;\n\
             player.openMenu(new SimpleMenuProvider((id, inventory, p) -> new DataMenu(id, inventory, ContainerLevelAccess.create(level, pos)), Component.translatable(\"container.demo.data\")));\n\
             return InteractionResult.CONSUME;\n\
           }\n\
         }",
    ),
    (
        "demo/DataMenu.java",
        "package demo;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.flag.FeatureFlags;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.inventory.DataSlot;\n\
         import net.minecraft.world.inventory.ItemCombinerMenu;\n\
         import net.minecraft.world.inventory.ItemCombinerMenuSlotDefinition;\n\
         import net.minecraft.world.inventory.MenuType;\n\
         import net.minecraft.world.item.ItemStack;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         public class DataMenu extends ItemCombinerMenu {\n\
           public static final MenuType<DataMenu> TYPE = new MenuType<>(DataMenu::new, FeatureFlags.VANILLA_SET);\n\
           public DataMenu(int id, Inventory inventory) { this(id, inventory, ContainerLevelAccess.NULL); }\n\
           public DataMenu(int id, Inventory inventory, ContainerLevelAccess access) {\n\
             super(TYPE, id, inventory, access, slots());\n\
             addDataSlot(DataSlot.standalone()).set(7);\n\
           }\n\
           private static ItemCombinerMenuSlotDefinition slots() {\n\
             return ItemCombinerMenuSlotDefinition.create().withSlot(0, 27, 47, stack -> true).withSlot(1, 76, 47, stack -> true).withResultSlot(2, 134, 47).build();\n\
           }\n\
           @Override protected boolean isValidBlock(BlockState state) { return true; }\n\
           @Override public void createResult() {}\n\
           @Override protected void onTake(Player player, ItemStack stack) {}\n\
         }",
    ),
    (
        "demo/OddMenu.java",
        "package demo;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.inventory.ItemCombinerMenu;\n\
         import net.minecraft.world.inventory.ItemCombinerMenuSlotDefinition;\n\
         import net.minecraft.world.item.ItemStack;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         /** A menu of the bench's type with one input: not the layout the type declares. */\n\
         public class OddMenu extends ItemCombinerMenu {\n\
           public OddMenu(int id, Inventory inventory, ContainerLevelAccess access) {\n\
             super(BenchMenu.TYPE, id, inventory, access, ItemCombinerMenuSlotDefinition.create().withSlot(0, 27, 47, stack -> true).withResultSlot(1, 134, 47).build());\n\
           }\n\
           @Override protected boolean isValidBlock(BlockState state) { return true; }\n\
           @Override public void createResult() {}\n\
           @Override protected void onTake(Player player, ItemStack stack) {}\n\
         }",
    ),
    (
        "demo/OddBench.java",
        "package demo;\n\
         import net.minecraft.core.BlockPos;\n\
         import net.minecraft.network.chat.Component;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.SimpleMenuProvider;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.level.Level;\n\
         import net.minecraft.world.level.block.Block;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         import net.minecraft.world.phys.BlockHitResult;\n\
         public class OddBench extends Block {\n\
           public OddBench(Properties properties) { super(properties); }\n\
           @Override protected InteractionResult useWithoutItem(BlockState state, Level level, BlockPos pos, Player player, BlockHitResult hit) {\n\
             if (level.isClientSide()) return InteractionResult.SUCCESS;\n\
             player.openMenu(new SimpleMenuProvider((id, inventory, p) -> new OddMenu(id, inventory, ContainerLevelAccess.create(level, pos)), Component.translatable(\"container.demo.odd\")));\n\
             return InteractionResult.CONSUME;\n\
           }\n\
         }",
    ),
    (
        "demo/Types.java",
        "package demo;\n\
         import net.minecraft.world.flag.FeatureFlags;\n\
         import net.minecraft.world.inventory.MenuType;\n\
         final class Types {\n\
           static MenuType<BenchMenu> bench() { return new MenuType<>(BenchMenu::new, FeatureFlags.VANILLA_SET); }\n\
         }",
    ),
];

/// Build the fixture jar with `javac --release 21`, packing only `demo/` classes.
fn bench_jar() -> Vec<u8> {
    javac_jar(&[STUBS, DEMO_SOURCES], "demo.Probe")
}

/// Compile `sources` with `javac --release 21` and pack their `demo/` classes into a Fabric jar
/// whose `main` entrypoint is `entrypoint`.
fn javac_jar(sources: &[&[(&str, &str)]], entrypoint: &str) -> Vec<u8> {
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "horizon-java-mod-live-menu-{}-{unique}",
        std::process::id()
    ));
    let _cleanup = Cleanup(root.clone());
    let classes = root.join("classes");
    let javac = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| PathBuf::from("javac"));
    let mut command = Command::new(javac);
    command
        .args(["--release", "21", "-nowarn", "-d"])
        .arg(&classes);
    for (path, source) in sources.iter().flat_map(|set| set.iter()) {
        let file = root.join("src").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, source).unwrap();
        command.arg(file);
    }
    let output = command.output().expect("run javac");
    assert!(
        output.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut bytes = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut bytes);
        let options = SimpleFileOptions::default();
        zip.start_file("fabric.mod.json", options).unwrap();
        zip.write_all(
            format!(
                r#"{{"schemaVersion":1,"id":"demo","version":"1","entrypoints":{{"main":["{entrypoint}"]}}}}"#
            )
            .as_bytes(),
        )
        .unwrap();
        let mut files: Vec<PathBuf> = fs::read_dir(classes.join("demo"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        files.sort();
        for file in files {
            let name = format!("demo/{}", file.file_name().unwrap().to_string_lossy());
            zip.start_file(name, options).unwrap();
            zip.write_all(&fs::read(&file).unwrap()).unwrap();
        }
        zip.finish().unwrap();
    }
    bytes.into_inner()
}

/// The game classes the fixture compiles against: the runtime's `fixtures/live_menu` stubs,
/// with `Entity.tickCount` on `Player`.
pub(crate) const STUBS: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer.java",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "net/minecraft/resources/Identifier.java",
        "package net.minecraft.resources;\n\
         public final class Identifier {\n\
           public static Identifier fromNamespaceAndPath(String ns, String p) { return null; }\n\
         }",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core;\n\
         import net.minecraft.resources.Identifier;\n\
         public interface Registry<T> {\n\
           static <V, T extends V> T register(Registry<V> reg, Identifier id, T val) { return val; }\n\
         }",
    ),
    // Round 14 BL4: MC 26.3 `Block.<init>` throws NPE "Block id not set" unless the builder's
    // `setId` stored a key, so the fixture's blocks are built from keyed builders.
    (
        "net/minecraft/resources/ResourceKey.java",
        "package net.minecraft.resources; public final class ResourceKey<T> { public static <T> ResourceKey<T> create(ResourceKey<? extends net.minecraft.core.Registry<T>> r, Identifier id) { return null; } }",
    ),
    (
        "net/minecraft/core/registries/Registries.java",
        "package net.minecraft.core.registries; import net.minecraft.core.Registry; import net.minecraft.resources.ResourceKey; import net.minecraft.world.level.block.Block; public final class Registries { public static final ResourceKey<Registry<Block>> BLOCK = null; }",
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        "package net.minecraft.core.registries;\n\
         import net.minecraft.core.Registry;\n\
         import net.minecraft.world.inventory.MenuType;\n\
         import net.minecraft.world.level.block.Block;\n\
         public final class BuiltInRegistries {\n\
           public static final Registry<Block> BLOCK = null;\n\
           public static final Registry<MenuType<?>> MENU = null;\n\
         }",
    ),
    (
        "net/minecraft/core/BlockPos.java",
        "package net.minecraft.core; public class BlockPos {}",
    ),
    (
        "net/minecraft/world/phys/BlockHitResult.java",
        "package net.minecraft.world.phys; public class BlockHitResult {}",
    ),
    (
        "net/minecraft/world/InteractionResult.java",
        "package net.minecraft.world;\n\
         public interface InteractionResult {\n\
           InteractionResult SUCCESS = null;\n\
           InteractionResult CONSUME = null;\n\
           InteractionResult PASS = null;\n\
         }",
    ),
    (
        "net/minecraft/network/chat/Component.java",
        "package net.minecraft.network.chat;\n\
         public interface Component { static MutableComponent translatable(String key) { return null; } }",
    ),
    (
        "net/minecraft/network/chat/MutableComponent.java",
        "package net.minecraft.network.chat; public class MutableComponent implements Component {}",
    ),
    (
        "net/minecraft/world/flag/FeatureFlagSet.java",
        "package net.minecraft.world.flag; public class FeatureFlagSet {}",
    ),
    (
        "net/minecraft/world/flag/FeatureFlags.java",
        "package net.minecraft.world.flag;\n\
         public final class FeatureFlags { public static final FeatureFlagSet VANILLA_SET = null; }",
    ),
    (
        "net/minecraft/world/level/ItemLike.java",
        "package net.minecraft.world.level; public interface ItemLike {}",
    ),
    (
        "net/minecraft/world/item/Item.java",
        "package net.minecraft.world.item; public class Item implements net.minecraft.world.level.ItemLike {}",
    ),
    (
        "net/minecraft/world/item/Items.java",
        "package net.minecraft.world.item;\n\
         public final class Items {\n\
           public static final Item COBBLESTONE = null;\n\
           public static final Item AMETHYST_SHARD = null;\n\
           public static final Item STONE_BRICKS = null;\n\
           public static final Item DIRT = null;\n\
         }",
    ),
    (
        "net/minecraft/world/item/ItemStack.java",
        "package net.minecraft.world.item;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.level.ItemLike;\n\
         public final class ItemStack {\n\
           public static final ItemStack EMPTY = null;\n\
           public ItemStack(ItemLike item, int count) {}\n\
           public boolean isEmpty() { return true; }\n\
           public int getCount() { return 0; }\n\
           public void shrink(int amount) {}\n\
           public boolean is(Item item) { return false; }\n\
           public void onCraftedBy(Player player, int amount) {}\n\
         }",
    ),
    (
        "net/minecraft/world/Container.java",
        "package net.minecraft.world;\n\
         import net.minecraft.world.item.ItemStack;\n\
         public interface Container {\n\
           ItemStack getItem(int slot);\n\
           void setItem(int slot, ItemStack stack);\n\
         }",
    ),
    (
        "net/minecraft/world/entity/player/Player.java",
        "package net.minecraft.world.entity.player;\n\
         import java.util.OptionalInt;\n\
         import net.minecraft.world.MenuProvider;\n\
         public abstract class Player {\n\
           public int tickCount;\n\
           public final double getX() { return 0; }\n\
           public final double getY() { return 0; }\n\
           public final double getZ() { return 0; }\n\
           public OptionalInt openMenu(MenuProvider provider) { return OptionalInt.empty(); }\n\
         }",
    ),
    (
        "net/minecraft/world/entity/player/Inventory.java",
        "package net.minecraft.world.entity.player; public class Inventory {}",
    ),
    (
        "net/minecraft/world/level/Level.java",
        "package net.minecraft.world.level;\n\
         public abstract class Level {\n\
           public boolean isClientSide() { return false; }\n\
           public net.minecraft.util.RandomSource getRandom() { return null; }\n\
         }",
    ),
    (
        "net/minecraft/util/RandomSource.java",
        "package net.minecraft.util; public interface RandomSource { int nextInt(); }",
    ),
    (
        "net/minecraft/world/inventory/Slot.java",
        "package net.minecraft.world.inventory;\n\
         import net.minecraft.world.Container;\n\
         public class Slot { public final Container container = null; }",
    ),
    (
        "net/minecraft/world/inventory/ResultContainer.java",
        "package net.minecraft.world.inventory;\n\
         import net.minecraft.world.Container;\n\
         import net.minecraft.world.item.ItemStack;\n\
         public class ResultContainer implements Container {\n\
           public ItemStack getItem(int slot) { return null; }\n\
           public void setItem(int slot, ItemStack stack) {}\n\
         }",
    ),
    (
        "net/minecraft/world/inventory/AbstractContainerMenu.java",
        "package net.minecraft.world.inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.item.ItemStack;\n\
         public abstract class AbstractContainerMenu {\n\
           protected AbstractContainerMenu(MenuType<?> type, int id) {}\n\
           public void removed(Player player) {}\n\
           public ItemStack getCarried() { return null; }\n\
           protected DataSlot addDataSlot(DataSlot slot) { return slot; }\n\
           public boolean canTakeItemForPickAll(ItemStack stack, Slot slot) { return true; }\n\
         }",
    ),
    (
        "net/minecraft/world/inventory/DataSlot.java",
        "package net.minecraft.world.inventory;\n\
         public abstract class DataSlot {\n\
           public static DataSlot standalone() { return null; }\n\
           public abstract int get();\n\
           public abstract void set(int value);\n\
         }",
    ),
    (
        "net/minecraft/world/inventory/ContainerLevelAccess.java",
        "package net.minecraft.world.inventory;\n\
         import net.minecraft.core.BlockPos;\n\
         import net.minecraft.world.level.Level;\n\
         public interface ContainerLevelAccess {\n\
           ContainerLevelAccess NULL = null;\n\
           static ContainerLevelAccess create(Level level, BlockPos pos) { return null; }\n\
         }",
    ),
    (
        "net/minecraft/world/inventory/ItemCombinerMenuSlotDefinition.java",
        "package net.minecraft.world.inventory;\n\
         import java.util.function.Predicate;\n\
         import net.minecraft.world.item.ItemStack;\n\
         public class ItemCombinerMenuSlotDefinition {\n\
           public static Builder create() { return null; }\n\
           public static class Builder {\n\
             public Builder withSlot(int i, int x, int y, Predicate<ItemStack> p) { return this; }\n\
             public Builder withResultSlot(int i, int x, int y) { return this; }\n\
             public ItemCombinerMenuSlotDefinition build() { return null; }\n\
           }\n\
         }",
    ),
    (
        "net/minecraft/world/inventory/ItemCombinerMenu.java",
        "package net.minecraft.world.inventory;\n\
         import net.minecraft.world.Container;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.item.ItemStack;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         public abstract class ItemCombinerMenu extends AbstractContainerMenu {\n\
           protected final Container inputSlots = null;\n\
           protected final ResultContainer resultSlots = null;\n\
           protected final ContainerLevelAccess access = null;\n\
           public ItemCombinerMenu(MenuType<?> type, int id, Inventory inv, ContainerLevelAccess access, ItemCombinerMenuSlotDefinition def) {\n\
             super(type, id);\n\
           }\n\
           protected abstract void onTake(Player player, ItemStack stack);\n\
           public ItemStack quickMoveStack(Player player, int index) { return null; }\n\
           protected abstract boolean isValidBlock(BlockState state);\n\
           public abstract void createResult();\n\
         }",
    ),
    (
        "net/minecraft/world/inventory/MenuType.java",
        "package net.minecraft.world.inventory;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.flag.FeatureFlagSet;\n\
         public class MenuType<T extends AbstractContainerMenu> {\n\
           public interface MenuSupplier<T extends AbstractContainerMenu> { T create(int id, Inventory inv); }\n\
           public MenuType(MenuSupplier<T> supplier, FeatureFlagSet features) {}\n\
         }",
    ),
    (
        "net/minecraft/world/inventory/MenuConstructor.java",
        "package net.minecraft.world.inventory;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         public interface MenuConstructor {\n\
           AbstractContainerMenu createMenu(int id, Inventory inv, Player player);\n\
         }",
    ),
    (
        "net/minecraft/world/MenuProvider.java",
        "package net.minecraft.world;\n\
         import net.minecraft.world.inventory.MenuConstructor;\n\
         public interface MenuProvider extends MenuConstructor {}",
    ),
    (
        "net/minecraft/world/SimpleMenuProvider.java",
        "package net.minecraft.world;\n\
         import net.minecraft.network.chat.Component;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.AbstractContainerMenu;\n\
         import net.minecraft.world.inventory.MenuConstructor;\n\
         public final class SimpleMenuProvider implements MenuProvider {\n\
           public SimpleMenuProvider(MenuConstructor ctor, Component title) {}\n\
           public AbstractContainerMenu createMenu(int id, Inventory inv, Player p) { return null; }\n\
         }",
    ),
    (
        "net/minecraft/world/level/block/state/BlockBehaviour.java",
        "package net.minecraft.world.level.block.state;\n\
         import net.minecraft.core.BlockPos;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.level.Level;\n\
         import net.minecraft.world.phys.BlockHitResult;\n\
         public abstract class BlockBehaviour {\n\
           public static class Properties { public static Properties of() { return new Properties(); } public Properties setId(net.minecraft.resources.ResourceKey<?> k) { return this; } }\n\
           protected BlockBehaviour(Properties props) {}\n\
           protected InteractionResult useWithoutItem(BlockState state, Level level, BlockPos pos, Player player, BlockHitResult hit) {\n\
             return InteractionResult.PASS;\n\
           }\n\
           public static abstract class BlockStateBase {}\n\
         }",
    ),
    (
        "net/minecraft/world/level/block/state/BlockState.java",
        "package net.minecraft.world.level.block.state;\n\
         public class BlockState extends BlockBehaviour.BlockStateBase {\n\
           public boolean is(Object block) { return false; }\n\
         }",
    ),
    (
        "net/minecraft/world/level/block/Block.java",
        "package net.minecraft.world.level.block;\n\
         import net.minecraft.world.level.block.state.BlockBehaviour;\n\
         public class Block extends BlockBehaviour { public Block(Properties props) { super(props); } }",
    ),
];

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

fn held_window(java: &HorizonJava) -> Option<i32> {
    let state: std::sync::MutexGuard<'_, State> = java.state.lock().unwrap();
    state.jars[0]
        .host
        .player_open_menu(UUID)
        .map(|open| open.container_id)
}

/// The bench fixture's host and bridge: the jar run, its player logged in, its menus installed.
const BENCH_MENUS: &[&str] = &["demo:bench", "demo:data"];
const BENCH_ITEMS: &[&str] = &[
    "minecraft:cobblestone",
    "minecraft:amethyst_shard",
    "minecraft:stone_bricks",
    "minecraft:dirt",
];
const BENCH_TYPES: &[(&str, usize, usize)] = &[("demo:bench", 3, 0), ("demo:data", 3, 1)];

fn bench_part(java: &HorizonJava, block: &str) -> JavaBlockUsePart {
    JavaBlockUsePart::new(Arc::clone(&java.state), block.to_owned())
}

/// Open the bench with 5 cobblestone and 3 amethyst shards in the hotbar: the open window.
fn open_bench(java: &HorizonJava, host: &mut MenuTestHost) -> i32 {
    host.world.inventory[0] = Some(host.stack("minecraft:cobblestone", 5));
    host.world.inventory[1] = Some(host.stack("minecraft:amethyst_shard", 3));
    host.block = "demo:bench".to_owned();
    assert_eq!(
        bench_part(java, "demo:bench").dispatch(host, test_block_state(), &right_click(), false),
        Some(InteractionResult::Consume)
    );
    host.world
        .menu
        .as_ref()
        .expect("Sunrise opened the menu")
        .window
}

/// The whole click, counted when a step of it counted (`runtime/live_menu.rs`, `run_call`).
const CONTAINER_CLICK: &str = "net/minecraft/server/network/ServerGamePacketListenerImpl#handleContainerClick(Lnet/minecraft/network/protocol/game/ServerboundContainerClickPacket;)V";
const SLOT_TAKE: &str = "bridge: sunrise#live_menu:menu_slot_take_not_dispatched";

/// The two-input combiner from end to end through the hooks: a provider whose `createMenu`
/// answers `null` advances both counters; the bench opens as the Sunrise window the player's
/// `containerCounter` names; inputs placed by click and shift-click compute the result; taking
/// it consumes one of each input and awards the crafted stat (the take is the one counted
/// thing: Sunrise's `menu_slot_take` can't be raised by a mod); a tick keeps the menu; the close
/// hands the inputs back. A vanilla menu opened in between (no hook a mod hears moves the
/// counter, as a crafting table's) doesn't make the next window drift. Everything else is exact:
/// the take's `player.tickCount` read included (Sunrise's `tick_count` answers it).
#[test]
fn javac_bench_menu_opens_clicks_takes_and_closes_through_the_sunrise_hooks() {
    on_a_big_stack("live-menu-bench", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        let java = java_with(jar);
        with_bridge(&java, BENCH_MENUS, || {
            let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
            // The player opened 41 windows before: only Sunrise knows that.
            host.world.counter = 41;

            // 1. `createMenu` answers `null`: `ServerPlayer.openMenu` advanced the counter all
            //    the same, and Sunrise's follows (`next_container_counter`).
            host.block = "demo:null_bench".to_owned();
            assert_eq!(
                bench_part(&java, "demo:null_bench").dispatch(
                    &mut host,
                    test_block_state(),
                    &right_click(),
                    false
                ),
                Some(InteractionResult::Consume)
            );
            assert_eq!(host.world.counter, 42);
            assert!(host.world.menu.is_none());

            // 2. The bench opens window 43 on both sides; `initMenu` ran on Sunrise's facts.
            let window = open_bench(&java, &mut host);
            let open = host.world.menu.clone().unwrap();
            assert_eq!((window, open.menu.as_str()), (43, "demo:bench"));
            assert_eq!(host.opens, [("demo:bench".to_owned(), Some(POS))]);
            assert_eq!(held_window(&java), Some(43));
            assert_eq!(counted(&java), []);

            // 3. Pick up the cobblestone, right-click one into the base, put the rest back.
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert_eq!(host.cursor(), "5 minecraft:cobblestone");
            assert_eq!(host.world.inventory[0], None);
            assert!(host.click(0, 1, 0));
            assert_eq!(host.owned(), ["1 minecraft:cobblestone", "empty", "empty"]);
            assert_eq!(host.cursor(), "4 minecraft:cobblestone");
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert_eq!(host.cursor(), "empty");
            assert_eq!(
                host.text(&host.world.inventory[0]),
                "4 minecraft:cobblestone"
            );

            // 4. Shift-click the shards into the addition: `createResult` fills the result.
            assert!(host.click(hotbar(3, 1), 0, 1));
            assert_eq!(
                host.owned(),
                [
                    "1 minecraft:cobblestone",
                    "3 minecraft:amethyst_shard",
                    "4 minecraft:stone_bricks"
                ]
            );
            assert_eq!(host.world.inventory[1], None);
            assert_eq!(counted(&java), []);

            // 5. Take the result: `onTake` shrinks both inputs; `onCraftedBy` awards the stat.
            assert!(host.click(2, 0, 0));
            assert_eq!(host.cursor(), "4 minecraft:stone_bricks");
            assert_eq!(
                host.owned(),
                ["empty", "2 minecraft:amethyst_shard", "empty"]
            );
            assert_eq!(
                host.world.stats,
                [(StatType::Crafted, "minecraft:stone_bricks".to_owned(), 4)]
            );
            assert_eq!(counted(&java), [(SLOT_TAKE.to_owned(), 1)]);

            // 6. A tick: the bench is still there and in reach, so the menu stays.
            host.tick();
            assert_eq!(host.world.menu.as_ref().map(|open| open.window), Some(43));
            assert_eq!(held_window(&java), Some(43));

            // 7. The player closes it: Sunrise puts the cursor back, then the Java close
            //    (`ItemCombinerMenu.removed` → `clearContainer`) hands the shards back.
            assert!(host.close_window());
            host.deliver_closes();
            assert_eq!(
                host.held(),
                [
                    "2 minecraft:amethyst_shard",
                    "4 minecraft:cobblestone",
                    "4 minecraft:stone_bricks"
                ]
            );
            assert_eq!(held_window(&java), None);
            assert_eq!(counted(&java), [(SLOT_TAKE.to_owned(), 1)]);

            // 8. Two vanilla windows open and close (a crafting table: no hook a mod hears
            //    carries their ids), then the bench again: its window is the counter's next.
            host.world.counter += 2;
            assert_eq!(
                bench_part(&java, "demo:bench").dispatch(
                    &mut host,
                    test_block_state(),
                    &right_click(),
                    false
                ),
                Some(InteractionResult::Consume)
            );
            assert_eq!(host.world.menu.as_ref().map(|open| open.window), Some(46));
            assert_eq!(held_window(&java), Some(46));

            // 9. Put a cobblestone in, walk out of reach with three on the cursor:
            //    `ServerPlayer.tick`'s `stillValid` fails, the Java close returns both, and the
            //    window closes with an empty cursor, so nothing comes back twice.
            let cobble = (0..36)
                .find(|&slot| host.text(&host.world.inventory[slot]) == "4 minecraft:cobblestone")
                .unwrap() as i32;
            let menu_slot = if cobble < 9 {
                hotbar(3, cobble)
            } else {
                3 + cobble - 9
            };
            assert!(host.click(menu_slot, 0, 0));
            assert!(host.click(0, 1, 0));
            assert_eq!(host.cursor(), "3 minecraft:cobblestone");
            host.eye = [100.5, 66.62, 100.5];
            host.tick();
            assert!(host.world.menu.is_none());
            assert_eq!(held_window(&java), None);
            assert_eq!(
                host.held(),
                [
                    "2 minecraft:amethyst_shard",
                    "4 minecraft:cobblestone",
                    "4 minecraft:stone_bricks"
                ]
            );
            assert_eq!(counted(&java), [(SLOT_TAKE.to_owned(), 1)]);
        });
    });
}

/// BUGS-3d34 #3: a counted call of a bridge (here the live menu's `Slot.onTake` tag) reaches the
/// jar's log line and its report by name through the game's own `server_stopping`, the summary
/// stops reading `ran-clean`, and the next server counts only its own calls.
#[test]
fn a_bridges_counted_call_reaches_the_jars_line_and_report() {
    on_a_big_stack("live-menu-counted-report", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        let java = java_with(jar);
        // This server is the process's first, and it has started.
        java.state.lock().unwrap().servers_started = 1;
        with_bridge(&java, BENCH_MENUS, || {
            let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
            open_bench(&java, &mut host);
            stop_server(&mut host);
            let row = report_row(&java);
            assert_eq!(row["summary"], "ran-clean");
            assert_eq!(row["counted"]["since_start_count"], 0);

            // One cobblestone into the base, the shards shift-clicked in, the result taken.
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert!(host.click(0, 1, 0));
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert!(host.click(hotbar(3, 1), 0, 1));
            assert!(host.click(2, 0, 0));
            assert_eq!(host.cursor(), "4 minecraft:stone_bricks");
            assert_eq!(counted(&java), [(SLOT_TAKE.to_owned(), 1)]);

            stop_server(&mut host);
            let row = report_row(&java);
            assert_eq!(row["verdict"], "ran-clean");
            assert_eq!(row["summary"], "ran-clean, 1 counted call since start");
            assert_eq!(row["unknown_host_call_count"], 0, "the start's");
            assert_eq!(row["counted"]["at_start"], serde_json::json!({}));
            assert_eq!(
                row["counted"]["since_start"],
                serde_json::json!({ SLOT_TAKE: 1 })
            );
            assert_eq!(row["counted"]["since_start_count"], 1);
            let line = java.state.lock().unwrap().jars[0].row.to_string();
            assert_eq!(
                line,
                format!(
                    "fixture.jar (fixture) ran-clean, 1 counted call since start (0 host calls, \
                     0 unknown host calls; counted since start: {SLOT_TAKE} x1)"
                )
            );

            // The next server counts from its own start: world 1's calls are not in it, and the
            // one thing it counts is that it is a second server on the same jar host (r22 second
            // read B10), so it never reads clean.
            java.state.lock().unwrap().reset_server();
            stop_server(&mut host);
            let row = report_row(&java);
            let second = format!("bridge: {}", crate::runtime::SECOND_SERVER);
            assert_eq!(row["summary"], "ran-clean, 1 counted call since start");
            assert_eq!(
                row["counted"]["since_start"],
                serde_json::json!({ second.as_str(): 1 })
            );
            // The bench's use still dispatches to the jar and answers (`open_bench` asserts
            // `Consume`), and the marker stays one count however much the server runs.
            open_bench(&java, &mut host);
            stop_server(&mut host);
            let row = report_row(&java);
            assert_eq!(row["counted"]["since_start"][second.as_str()], 1);
        });
    });
}

/// `ServerPlayer.tick`'s check runs at `entity_tick_pre`, before `gameMode.tick`; a block change
/// at the menu's position during the player's tick (a delayed break) is one that vanilla's
/// check would have seen there: counted. `doTick`'s check, after it, closes the menu.
#[test]
fn a_block_change_during_the_players_tick_is_counted_and_closes_at_do_tick() {
    on_a_big_stack("live-menu-tick-phase", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        let java = java_with(jar);
        with_bridge(&java, BENCH_MENUS, || {
            let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
            open_bench(&java, &mut host);
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert!(host.click(0, 1, 0));
            assert!(host.click(hotbar(3, 0), 0, 0));
            // Another block replaces the bench while the player ticks.
            host.tick_with(|host| host.block = "demo:null_bench".to_owned());
            assert!(host.world.menu.is_none());
            assert_eq!(held_window(&java), None);
            assert_eq!(
                host.held(),
                ["3 minecraft:amethyst_shard", "5 minecraft:cobblestone"]
            );
            assert_eq!(
                counted(&java),
                [(
                    "bridge: sunrise#live_menu:still_valid_before_game_mode_tick".to_owned(),
                    1
                )]
            );
        });
    });
}

/// A window a Java click opens shows what the click's Java put in its menu, as vanilla's
/// `initMenu` sends it (`sendAllDataToRemote`): a shift-click on the chain bench's base opens
/// a fresh bench and moves the base into it, so Sunrise's new window holds the base, and not a
/// single item is lost or made on the way.
#[test]
fn a_menu_a_click_opens_shows_what_java_put_in_it() {
    on_a_big_stack("live-menu-chain", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        let java = java_with(jar);
        with_bridge(&java, BENCH_MENUS, || {
            let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
            host.world.inventory[0] = Some(host.stack("minecraft:cobblestone", 5));
            host.block = "demo:chain_bench".to_owned();
            assert_eq!(
                bench_part(&java, "demo:chain_bench").dispatch(
                    &mut host,
                    test_block_state(),
                    &right_click(),
                    false
                ),
                Some(InteractionResult::Consume)
            );
            let first = host.world.menu.as_ref().expect("the bench opened").window;
            // Three cobblestone into the base (all picked up, three right-clicked in, the rest
            // put back).
            assert!(host.click(hotbar(3, 0), 0, 0));
            for _ in 0..3 {
                assert!(host.click(0, 1, 0));
            }
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert_eq!(host.owned()[0], "3 minecraft:cobblestone");
            // Shift-click the base: a new bench opens with it.
            assert!(host.click(0, 0, 1));
            let second = host
                .world
                .menu
                .as_ref()
                .expect("the next bench opened")
                .window;
            assert_ne!(second, first);
            assert_eq!(held_window(&java), Some(second));
            assert_eq!(host.owned(), ["3 minecraft:cobblestone", "empty", "empty"]);
            assert_eq!(host.cursor(), "empty");
            assert_eq!(host.held(), ["2 minecraft:cobblestone"]);
            assert_eq!(host.total("minecraft:cobblestone"), 5);
            assert!(counted(&java).is_empty(), "{:?}", counted(&java));
        });
    });
}

/// A menu with a data slot opens with the values `sendInitialData` sent (`ModMenuOpen::data`;
/// Sunrise refuses another count with `DataCountMismatch`). A menu whose live layout is not its
/// type's declared one (a provider building a one-input menu of the bench's type) never opens.
#[test]
fn data_slots_open_with_their_values_and_a_mismatched_layout_never_opens() {
    on_a_big_stack("live-menu-data", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        let java = java_with(jar);
        with_bridge(&java, BENCH_MENUS, || {
            let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
            host.block = "demo:data_bench".to_owned();
            assert_eq!(
                bench_part(&java, "demo:data_bench").dispatch(
                    &mut host,
                    test_block_state(),
                    &right_click(),
                    false
                ),
                Some(InteractionResult::Consume)
            );
            let open = host.world.menu.clone().expect("the data menu opened");
            assert_eq!(
                (open.menu.as_str(), open.data.as_slice()),
                ("demo:data", &[7][..])
            );
            assert_eq!(counted(&java), []);
            assert!(host.close_window());
            host.deliver_closes();

            host.block = "demo:odd_bench".to_owned();
            assert_eq!(
                bench_part(&java, "demo:odd_bench").dispatch(
                    &mut host,
                    test_block_state(),
                    &right_click(),
                    false
                ),
                Some(InteractionResult::Consume)
            );
            assert!(host.world.menu.is_none());
            assert_eq!(held_window(&java), None);
            assert_eq!(host.opens.len(), 1, "only the data menu opened");
            assert_eq!(
                counted(&java),
                [(
                    "bridge: sunrise#openModMenu:layout_unverified".to_owned(),
                    1
                )]
            );
        });
    });
}

/// A disconnect or a death while an input sits in the menu: vanilla's `dropOrPlaceInInventory`
/// drops it (`isRemoved` for `KILLED`, `hasDisconnected`), as Sunrise drops its cursor
/// (`MenuRemoval::drops_items`). Nothing is lost or doubled: the stacks in the world and the
/// inventory are the ones the player had. A dead player throws nothing (`drop_stack` refuses), so
/// the stack is spawned where `Player.drop` puts it; a player Sunrise no longer has, at their last
/// known position. A logout, told before the close, ends the same way.
#[test]
fn a_disconnect_or_a_death_drops_what_the_menu_held() {
    on_a_big_stack("live-menu-removal", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        for how in ["disconnect", "death", "logout"] {
            let java = java_with(Arc::clone(&jar));
            with_bridge(&java, BENCH_MENUS, || {
                let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
                open_bench(&java, &mut host);
                // All five cobblestone picked up, one right-clicked into the base.
                assert!(host.click(hotbar(3, 0), 0, 0));
                assert!(host.click(0, 1, 0));
                // A tick, so the bridge has seen the player where they stand.
                host.tick();
                match how {
                    "disconnect" => host.disconnect(),
                    "death" => {
                        host.health = 0.0;
                        assert!(host.close_window());
                        host.deliver_closes();
                    }
                    _ => {
                        // The logout is told first, with the menu still held; the close
                        // follows it (`Player.remove`).
                        host.log_out();
                    }
                }
                assert_eq!(held_window(&java), None, "{how}");
                let mut spawned: Vec<String> = host
                    .world
                    .spawned
                    .iter()
                    .map(|(stack, at)| {
                        format!("{} at y {:.2}", host.text(&Some(stack.clone())), at[1])
                    })
                    .collect();
                spawned.sort();
                assert_eq!(
                    spawned,
                    [
                        "1 minecraft:cobblestone at y 66.32",
                        "4 minecraft:cobblestone at y 66.32"
                    ],
                    "{how}"
                );
                assert_eq!(host.held(), ["3 minecraft:amethyst_shard"], "{how}");
                assert!(host.world.drops.is_empty(), "{how}");
                // The input's drop had no player to throw it: spawned with its own motion, where
                // vanilla's throw velocity comes from the player's rotation and random. Counted.
                assert_eq!(
                    counted(&java),
                    [
                        ("bridge: sunrise#live_menu:drop".to_owned(), 1),
                        (
                            "bridge: sunrise#live_menu:drop_without_player_throw".to_owned(),
                            1
                        ),
                    ],
                    "{how}"
                );
            });
        }
    });
}

/// A logout drops the inputs in the menu's slot order (BUGS-3d34 #4). In 26.3,
/// `ServerGamePacketListenerImpl.removePlayerFromWorld` runs `ServerPlayer.disconnect` (setting
/// `disconnected`) and then `PlayerList.remove`, which saves the player (offset 14) before
/// `removePlayerImmediately` (115) reaches `Player.remove` → `doCloseContainer` →
/// `containerMenu.removed`. There `dropOrPlaceInInventory` sees `hasDisconnected()` and throws
/// each stack (`ServerPlayer.drop(stack, false, SERVER_ONLY)`): nothing goes back into the
/// inventory, and `clearContainer` walks the container's slots in order, so slot 0's stack lands
/// in the world first. Which slot the player's rejoin pickup puts them in is the world's
/// (its entity order and pickup), not this bridge's.
#[test]
fn a_disconnect_drops_the_inputs_in_slot_order() {
    on_a_big_stack("live-menu-disconnect-order", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        let java = java_with(jar);
        with_bridge(&java, BENCH_MENUS, || {
            let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
            open_bench(&java, &mut host);
            // One cobblestone into the base (slot 0), the shards into the addition (slot 1),
            // the rest of the cobblestone back into the inventory.
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert!(host.click(0, 1, 0));
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert!(host.click(hotbar(3, 1), 0, 1));
            assert_eq!(host.cursor(), "empty");
            host.tick();
            host.disconnect();
            assert_eq!(held_window(&java), None);
            let spawned: Vec<String> = host
                .world
                .spawned
                .iter()
                .map(|(stack, _)| host.text(&Some(stack.clone())))
                .collect();
            assert_eq!(
                spawned,
                ["1 minecraft:cobblestone", "3 minecraft:amethyst_shard"]
            );
            assert!(host.world.drops.is_empty());
            assert_eq!(
                counted(&java),
                [
                    ("bridge: sunrise#live_menu:drop".to_owned(), 2),
                    (
                        "bridge: sunrise#live_menu:drop_without_player_throw".to_owned(),
                        2
                    ),
                ]
            );
        });
    });
}

/// A bench whose menu's `removed` records that it ran, and a Fabric `ServerPlayerEvents.LEAVE`
/// listener that reads that record: `PlayerList.remove` posts the logout before
/// `Player.remove` closes the menu, so in Java the listener sees `removed=false` and the menu is
/// removed after it.
const LEAVE_SOURCES: &[(&str, &str)] = &[
    (
        "net/fabricmc/fabric/api/event/Event.java",
        "package net.fabricmc.fabric.api.event; \
         public abstract class Event<T> { public abstract void register(T listener); }",
    ),
    (
        "net/minecraft/server/level/ServerPlayer.java",
        "package net.minecraft.server.level; \
         public class ServerPlayer extends net.minecraft.world.entity.player.Player {}",
    ),
    (
        "net/fabricmc/fabric/api/entity/event/v1/ServerPlayerEvents.java",
        "package net.fabricmc.fabric.api.entity.event.v1; \
         import net.fabricmc.fabric.api.event.Event; \
         import net.minecraft.server.level.ServerPlayer; \
         public final class ServerPlayerEvents { \
           public static Event<Leave> LEAVE; \
           public interface Leave { void onLeave(ServerPlayer player); } }",
    ),
    (
        "demo/LeaveProbe.java",
        "package demo;\n\
         import net.fabricmc.api.ModInitializer;\n\
         import net.fabricmc.fabric.api.entity.event.v1.ServerPlayerEvents;\n\
         import net.minecraft.core.Registry;\n\
         import net.minecraft.core.registries.BuiltInRegistries;\n\
         import net.minecraft.resources.Identifier;\n\
         import net.minecraft.world.level.block.state.BlockBehaviour;\n\
         public final class LeaveProbe implements ModInitializer {\n\
           @Override public void onInitialize() {\n\
             new Probe().onInitialize();\n\
             Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath(\"demo\", \"flag_bench\"), new FlagBench(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.core.registries.Registries.BLOCK, net.minecraft.resources.Identifier.fromNamespaceAndPath(\"fixture\", \"block\")))));\n\
             ServerPlayerEvents.LEAVE.register(player -> System.out.println(\"mod: leave saw removed=\" + FlagMenu.REMOVED));\n\
           }\n\
         }",
    ),
    (
        "demo/FlagBench.java",
        "package demo;\n\
         import net.minecraft.core.BlockPos;\n\
         import net.minecraft.network.chat.Component;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.SimpleMenuProvider;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.level.Level;\n\
         import net.minecraft.world.level.block.Block;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         import net.minecraft.world.phys.BlockHitResult;\n\
         public class FlagBench extends Block {\n\
           public FlagBench(Properties properties) { super(properties); }\n\
           @Override protected InteractionResult useWithoutItem(BlockState state, Level level, BlockPos pos, Player player, BlockHitResult hit) {\n\
             if (level.isClientSide()) return InteractionResult.SUCCESS;\n\
             player.openMenu(new SimpleMenuProvider((id, inventory, p) -> new FlagMenu(id, inventory, ContainerLevelAccess.create(level, pos)), Component.translatable(\"container.demo.bench\")));\n\
             return InteractionResult.CONSUME;\n\
           }\n\
         }",
    ),
    (
        "demo/FlagMenu.java",
        "package demo;\n\
         import net.minecraft.world.entity.player.Inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ContainerLevelAccess;\n\
         import net.minecraft.world.level.block.state.BlockState;\n\
         public class FlagMenu extends BenchMenu {\n\
           public static boolean REMOVED;\n\
           public FlagMenu(int id, Inventory inventory, ContainerLevelAccess access) { super(id, inventory, access); }\n\
           @Override protected boolean isValidBlock(BlockState state) { return true; }\n\
           @Override public void removed(Player player) {\n\
             super.removed(player);\n\
             REMOVED = true;\n\
             System.out.println(\"mod: removed\");\n\
           }\n\
         }",
    ),
];

/// A logout is heard while the player's Java menu is still open: `player_logged_out` v3 is told
/// at `PlayerList.remove` entry, and the menu's `removed` runs from the close Sunrise tells
/// after it (`Player.remove`), as Java orders them.
#[test]
fn a_logout_is_heard_before_the_menu_is_removed() {
    crate::test_log::install();
    on_a_big_stack("live-menu-logout-order", || {
        let jar = Arc::new(
            NativeJar::from_bytes(&javac_jar(
                &[STUBS, DEMO_SOURCES, LEAVE_SOURCES],
                "demo.LeaveProbe",
            ))
            .expect("load the fixture jar"),
        );
        let java = java_with(jar);
        {
            let mut state: std::sync::MutexGuard<'_, State> = java.state.lock().unwrap();
            let loaded = &mut state.jars[0];
            let listeners = loaded.host.game_listeners(&loaded.jar, true).listeners;
            assert_eq!(listeners.len(), 1, "the LEAVE listener");
            loaded.listeners = listeners;
            state.players = vec![crate::runtime::events::FacadePlayer {
                uuid: UUID,
                name: "Alex".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(ENTITY_ID as i32),
                session: 1,
                life: 0,
            }];
        }
        with_bridge(&java, BENCH_MENUS, || {
            let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
            host.block = "demo:flag_bench".to_owned();
            assert_eq!(
                bench_part(&java, "demo:flag_bench").dispatch(
                    &mut host,
                    test_block_state(),
                    &right_click(),
                    false
                ),
                Some(InteractionResult::Consume)
            );
            assert!(held_window(&java).is_some());
            // A tick, so the bridge has seen the player where they stand.
            host.tick();
            host.log_out();
            assert_eq!(held_window(&java), None);
            // What Java printed, in order: the logged lines, then whatever is still unlogged.
            let ours = |line: &str| line.starts_with("mod: leave saw") || line == "mod: removed";
            let mut printed = crate::test_log::take_printed("fixture", ours);
            printed.extend(
                (java.state.lock().unwrap().jars[0]
                    .host
                    .take_stdout()
                    .lines())
                .filter(|line| ours(line))
                .map(str::to_owned),
            );
            assert_eq!(printed, ["mod: leave saw removed=false", "mod: removed"]);
        });
    });
}

/// When this mod owns the menu type (its baked package is `served_by` this mod), Sunrise asks
/// the menu's part (`MenuPart::menu_removed`) at its teardown: that alone runs the Java close.
/// The `player_container_close` that follows finds the window closed and does nothing, so the
/// close runs once: the same drops, counted the same, with or without it.
#[test]
fn a_menu_part_that_owns_the_menu_type_closes_it_once() {
    on_a_big_stack("live-menu-owned-close", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        for tell_container_close in [false, true] {
            let java = java_with(Arc::clone(&jar));
            with_bridge(&java, BENCH_MENUS, || {
                mod_api::__private::install_content_owners(
                    std::iter::empty::<(&str, &str)>(),
                    std::iter::empty::<&str>(),
                    std::iter::empty::<(&str, &str)>(),
                    BENCH_MENUS.iter().map(|menu| (*menu, "horizon_java")),
                );
                let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
                host.tell_container_close = tell_container_close;
                open_bench(&java, &mut host);
                assert!(host.click(hotbar(3, 0), 0, 0));
                assert!(host.click(0, 1, 0));
                assert!(host.click(hotbar(3, 0), 0, 0));
                assert!(host.click(hotbar(3, 1), 0, 1));
                host.tick();
                host.disconnect();
                assert_eq!(held_window(&java), None, "{tell_container_close}");
                let spawned: Vec<String> = host
                    .world
                    .spawned
                    .iter()
                    .map(|(stack, _)| host.text(&Some(stack.clone())))
                    .collect();
                assert_eq!(
                    spawned,
                    ["1 minecraft:cobblestone", "3 minecraft:amethyst_shard"],
                    "{tell_container_close}"
                );
                assert_eq!(
                    counted(&java),
                    [
                        ("bridge: sunrise#live_menu:drop".to_owned(), 2),
                        (
                            "bridge: sunrise#live_menu:drop_without_player_throw".to_owned(),
                            2
                        ),
                    ],
                    "{tell_container_close}"
                );
            });
        }
    });
}

/// A Java `removed` that draws `level.getRandom()` after vanilla's `removed` has handed the
/// inputs on (`clearContainer`, `dropOrPlaceInInventory`). On a disconnect they drop: a drop is
/// an effect Sunrise carries out after the call, and Sunrise's drop runs other mods' listeners
/// (`item_toss`, `entity_join_level`, the swing) that may draw the level stream, after Java's
/// draw where vanilla runs them before it (`runtime/live_menu.rs` `draws_no_level_random`), so
/// vanilla's order of the two isn't claimed: the draw is still Sunrise's live stream, but
/// counted. A live close puts them back into the inventory instead, which draws nothing of the
/// level's before Java's draw in vanilla either (`INVENTORY_CHANGED` waits for
/// `broadcastChanges`), and the same draw is exact.
#[test]
fn a_level_random_draw_after_a_deferred_drop_is_counted() {
    use mod_api::RandomSource as _;
    on_a_big_stack("live-menu-draw-after-drop", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        for how in ["close", "disconnect"] {
            let java = java_with(Arc::clone(&jar));
            with_bridge(&java, BENCH_MENUS, || {
                let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
                host.level_random = Some(mod_api::LegacyRandomSource::new(LEVEL_RANDOM_SEED));
                host.world.inventory[0] = Some(host.stack("minecraft:cobblestone", 5));
                host.block = "demo:draw_bench".to_owned();
                assert_eq!(
                    bench_part(&java, "demo:draw_bench").dispatch(
                        &mut host,
                        test_block_state(),
                        &right_click(),
                        false
                    ),
                    Some(InteractionResult::Consume)
                );
                // One cobblestone into the base; the other four put back.
                assert!(host.click(hotbar(3, 0), 0, 0));
                assert!(host.click(0, 1, 0));
                assert!(host.click(hotbar(3, 0), 0, 0));
                host.tick();
                assert_eq!(counted(&java), [], "{how}");
                if how == "disconnect" {
                    host.disconnect();
                } else {
                    assert!(host.close_window());
                    host.deliver_closes();
                }
                assert_eq!(held_window(&java), None, "{how}");
                // `removed` drew exactly one `nextInt()` from the live stream.
                let mut expected = mod_api::LegacyRandomSource::new(LEVEL_RANDOM_SEED);
                expected.next_int();
                assert_eq!(
                    host.level_random.as_mut().unwrap().next_long(),
                    expected.next_long(),
                    "{how}"
                );
                let counted = counted(&java);
                eprintln!("{how} counted: {counted:?}");
                // A counted level-stream draw is no unmodelled host call (`level_random.rs`).
                assert_eq!(
                    java.state.lock().unwrap().jars[0]
                        .row
                        .block_use
                        .unknown_host_calls,
                    0,
                    "{how}"
                );
                let after = (crate::runtime::DRAW_AFTER_DEFERRED_EFFECT.to_owned(), 1);
                match how {
                    "disconnect" => {
                        assert_eq!(host.world.spawned.len(), 1);
                        assert_eq!(
                            counted,
                            [
                                ("bridge: sunrise#live_menu:drop".to_owned(), 1),
                                (
                                    "bridge: sunrise#live_menu:drop_without_player_throw"
                                        .to_owned(),
                                    1
                                ),
                                after,
                            ]
                        );
                    }
                    _ => {
                        assert!(host.world.spawned.is_empty());
                        assert_eq!(host.held(), ["5 minecraft:cobblestone"]);
                        assert_eq!(counted, []);
                    }
                }
            });
        }
    });
}

/// The End's return replaces the player (`PlayerList.respawn` removes the old one with
/// `CHANGED_DIMENSION` first): the Java menu closes as that old player, removed but for a
/// dimension change, so what it held goes back into the inventory the new player kept, and
/// nothing drops.
#[test]
fn the_ends_return_places_back_as_the_old_player() {
    on_a_big_stack("live-menu-end-return", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        let java = java_with(jar);
        with_bridge(&java, BENCH_MENUS, || {
            let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
            open_bench(&java, &mut host);
            // One cobblestone into the base, the rest back.
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert!(host.click(0, 1, 0));
            assert!(host.click(hotbar(3, 0), 0, 0));
            host.tick();
            let level = player_entity(host.player_ref(), &host)
                .expect("the player's body")
                .level(&host)
                .expect("the player's level");
            crate::live_menu::close_for_removal(
                &java,
                &mut host,
                UUID,
                crate::live_menu::Removal::ChangedDimension,
                Some((level, [100.5, 70.0, 100.5])),
            );
            assert_eq!(held_window(&java), None);
            host.close_window();
            host.deliver_closes();
            assert_eq!(
                host.held(),
                ["3 minecraft:amethyst_shard", "5 minecraft:cobblestone"]
            );
            assert!(host.world.spawned.is_empty());
            assert!(host.world.drops.is_empty());
            assert!(counted(&java).is_empty(), "{:?}", counted(&java));
        });
    });
}

/// A throw Sunrise refuses (`drop_stack` handing the stack back) never loses items: a cancelled
/// toss (`item_toss`) puts it back as `Inventory.placeItemBackInInventory` would, joining the
/// stack it came from, and a player who died or left since the call read them has it spawned
/// where they stood. The total count of the item stays what it was.
#[test]
fn a_refused_toss_keeps_every_item() {
    on_a_big_stack("live-menu-toss", || {
        let jar = Arc::new(NativeJar::from_bytes(&bench_jar()).expect("load the fixture jar"));
        let refusals = [
            None,
            Some(TossRefusal::Cancel),
            Some(TossRefusal::Die),
            Some(TossRefusal::Vanish),
        ];
        for refusal in refusals {
            let java = java_with(Arc::clone(&jar));
            with_bridge(&java, BENCH_MENUS, || {
                let mut host = MenuTestHost::new(BENCH_ITEMS, BENCH_TYPES);
                open_bench(&java, &mut host);
                // A tick, so the bridge has seen the player where they stand.
                host.tick();
                let before = host.total("minecraft:cobblestone");
                assert_eq!(before, 5);
                // One cobblestone into the base, the rest back; then throw it (`THROW`, Q).
                assert!(host.click(hotbar(3, 0), 0, 0));
                assert!(host.click(0, 1, 0));
                assert!(host.click(hotbar(3, 0), 0, 0));
                host.toss_refusal = refusal;
                assert!(host.click(0, 0, 4));
                assert_eq!(host.owned()[0], "empty", "{refusal:?}");
                assert_eq!(
                    host.total("minecraft:cobblestone"),
                    before,
                    "{refusal:?}: no item lost or made"
                );
                let tags: Vec<String> = counted(&java).into_iter().map(|(tag, _)| tag).collect();
                let spawned: Vec<String> = host
                    .world
                    .spawned
                    .iter()
                    .map(|(stack, at)| {
                        format!("{} at y {:.2}", host.text(&Some(stack.clone())), at[1])
                    })
                    .collect();
                match refusal {
                    None => {
                        assert_eq!(host.world.drops.len(), 1);
                        assert_eq!(
                            host.text(&Some(host.world.drops[0].clone())),
                            "1 minecraft:cobblestone"
                        );
                        assert!(spawned.is_empty());
                        assert_eq!(tags, ["bridge: sunrise#live_menu:drop", SLOT_TAKE]);
                    }
                    Some(TossRefusal::Cancel) => {
                        // Back onto the four it came from, in the selected hotbar slot.
                        assert!(host.world.drops.is_empty());
                        assert!(spawned.is_empty());
                        assert_eq!(
                            host.text(&host.world.inventory[0]),
                            "5 minecraft:cobblestone"
                        );
                        assert_eq!(
                            tags,
                            [
                                "bridge: sunrise#live_menu:drop",
                                "bridge: sunrise#live_menu:drop_refused",
                                SLOT_TAKE,
                            ]
                        );
                    }
                    Some(_) => {
                        // No live player to take it back: where they stood, as a dead player's
                        // drop is.
                        assert!(host.world.drops.is_empty());
                        assert_eq!(spawned, ["1 minecraft:cobblestone at y 66.32"]);
                        assert_eq!(
                            host.text(&host.world.inventory[0]),
                            "4 minecraft:cobblestone"
                        );
                        assert_eq!(
                            tags,
                            [
                                "bridge: sunrise#live_menu:drop",
                                "bridge: sunrise#live_menu:drop_refused",
                                "bridge: sunrise#live_menu:drop_refused_spawned",
                                SLOT_TAKE,
                            ]
                        );
                    }
                }
            });
        }
    });
}

/// The real Runes 1.3.2 altar (`RUNES_JAR`): right-clicking `runes:crafting_altar` through the
/// block's `use_without_item` opens `runes:crafting` as the Sunrise window the player's
/// `containerCounter` names; cobblestone and an ender pearl clicked in make 16 arcane stones;
/// taking them consumes one of each and unlocks the recipe; the close hands the rest back.
#[test]
fn real_runes_altar_crafts_arcane_stones_through_the_sunrise_hooks() {
    let Some(jar_path) = std::env::var_os("RUNES_JAR") else {
        eprintln!("RUNES_JAR is unset; real Runes live-menu bridge test skipped");
        return;
    };
    on_a_big_stack("live-menu-runes", move || {
        let jar = Arc::new(NativeJar::from_path(Path::new(&jar_path)).expect("load RUNES_JAR"));
        let java = java_with(jar);
        with_bridge(&java, &["runes:crafting"], || {
            let mut host = MenuTestHost::new(
                &[
                    "minecraft:cobblestone",
                    "minecraft:ender_pearl",
                    "runes:arcane_stone",
                ],
                &[("runes:crafting", 3, 0)],
            );
            host.world.inventory[0] = Some(host.stack("minecraft:cobblestone", 5));
            host.world.inventory[1] = Some(host.stack("minecraft:ender_pearl", 3));
            host.world.counter = 7;
            host.block = "runes:crafting_altar[facing=north]".to_owned();
            // The level's live `Level.random`, which Sunrise lends for each Java call.
            host.level_random = Some(mod_api::LegacyRandomSource::new(LEVEL_RANDOM_SEED));

            let altar =
                JavaBlockUsePart::new(Arc::clone(&java.state), "runes:crafting_altar".to_owned());
            assert_eq!(
                altar.dispatch(&mut host, test_block_state(), &right_click(), false),
                Some(InteractionResult::Consume)
            );
            let open = host
                .world
                .menu
                .clone()
                .expect("Sunrise opened the altar's menu");
            assert_eq!((open.window, open.menu.as_str()), (8, "runes:crafting"));
            assert_eq!(held_window(&java), Some(8));
            let opened = counted(&java);
            eprintln!("opening the altar counted: {opened:?}");
            assert_eq!(opened, runes_declared());

            // Cobblestone into the base, one at a time; the pearls shift-clicked in.
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert!(host.click(0, 1, 0));
            assert!(host.click(hotbar(3, 0), 0, 0));
            assert!(host.click(hotbar(3, 1), 0, 1));
            assert_eq!(
                host.owned(),
                [
                    "1 minecraft:cobblestone",
                    "3 minecraft:ender_pearl",
                    "16 runes:arcane_stone"
                ]
            );
            assert_eq!(counted(&java), runes_declared());
            // A tick (both of `ServerPlayer`'s checks) keeps the altar's menu.
            host.tick();
            assert_eq!(held_window(&java), Some(8));

            // Take the stones: Runes' `onTake` consumes one of each input.
            assert!(host.click(2, 0, 0));
            assert_eq!(host.cursor(), "16 runes:arcane_stone");
            assert_eq!(host.owned(), ["empty", "2 minecraft:ender_pearl", "empty"]);
            assert_eq!(
                host.world.stats,
                [(StatType::Crafted, "runes:arcane_stone".to_owned(), 16)]
            );
            assert_eq!(host.world.recipes, ["runes:arcane_rune_medium_altar"]);
            let taken = counted(&java);
            eprintln!("taking the arcane stones counted: {taken:?}");
            // Runes' `RuneCrafter` cooldown read the player's `tickCount` and position (Sunrise's
            // facts, so exact) and went on to its crafting sound, whose volume is
            // `0.9f + 0.1f * world.getRandom().nextFloat()` (`onTake` +82..+99): the level's
            // live stream, lent for the call, answers it. `RecipeCraftingHolder.awardUsedRecipes`'
            // `RECIPE_CRAFTED` trigger has no Sunrise call (vanilla triggers aren't lent), and
            // the take's `menu_slot_take` is the engine's to raise: both counted.
            //
            //
            // With `getRandom()` answered, `onTake` runs to its end (no `NullPointerException` at
            // +89, no `ReportedException`): the sound plays and `onPlayedRuneCraftingSound` runs.
            // Its draw comes after `awardUsedRecipes` in `onTake` (+18 against +86), and Sunrise
            // carries the recipe unlock out after the call: in vanilla an unlock can complete an
            // advancement whose reward loot draws `level.random` first, so the draw's order
            // isn't claimed (`DRAW_AFTER_DEFERRED_EFFECT`, `runtime/level_random.rs`). A counted
            // draw counts as any counted call does: the `onTake` override's `vcall` sees it and
            // the click stops there, counted (`CONTAINER_CLICK`). What that skips: `doClick`'s
            // trailing `slot.setChanged()` (the result slot's `ResultContainer.setChanged` is
            // empty in 26.3), and `handleContainerClick`'s `resumeRemoteUpdates` and
            // `broadcastChanges` (the slot and cursor packets, which Sunrise sends for its own
            // window; no inventory or data slot changed). The take itself, its stat, the recipe,
            // the sound and `onPlayedRuneCraftingSound` all ran inside `onTake`, before it.
            assert_eq!(take_failures(&java), []);
            // The draw is a counted call, never an unmodelled one, and so is the whole click it
            // stopped (`CONTAINER_CLICK`, the outcome's `stopped_at_counted_step`): `block_use`'s
            // unmodelled tally holds neither (BUGS-3d34-round4 #6: it held the click).
            assert_eq!(
                java.state.lock().unwrap().jars[0]
                    .row
                    .block_use
                    .unknown_host_calls,
                0
            );
            assert_eq!(
                taken,
                [
                    (SLOT_TAKE.to_owned(), 1),
                    (
                        "bridge: sunrise#live_menu:recipe_crafted_trigger".to_owned(),
                        1
                    ),
                    (RUNES_DESCRIPTION.to_owned(), 1),
                    (CONTAINER_CLICK.to_owned(), 1),
                    (crate::runtime::DRAW_AFTER_DEFERRED_EFFECT.to_owned(), 1),
                ]
            );
            // The sound went out on Sunrise once, seeded from the server's sound-seed stream,
            // at the player, with the volume drawn from the lent `Level.random` (its first draw:
            // nothing earlier in this session drew it).
            let mut level_random = mod_api::LegacyRandomSource::new(LEVEL_RANDOM_SEED);
            let mut sound_seeds = mod_api::LegacyRandomSource::new(SOUND_SEED_STREAM);
            let volume = {
                use mod_api::RandomSource as _;
                level_random.next_float() * 0.1 + 0.9
            };
            let seed = {
                use mod_api::RandomSource as _;
                sound_seeds.next_long()
            };
            assert_eq!(host.sounds.len(), 1, "{:?}", host.sounds);
            let (sound, at, played_volume, pitch, played_seed) = host.sounds[0].clone();
            eprintln!("the crafting sound: {sound} at {at:?}, volume {played_volume}");
            assert!(sound.starts_with("runes:"), "{sound}");
            // `Player.getX/Y/Z()`: the feet (`MenuTestHost::entity_position`).
            assert_eq!(at, [host.eye[0], host.eye[1] - 1.62, host.eye[2]]);
            assert_eq!(played_volume.to_bits(), volume.to_bits());
            assert_eq!(pitch, 1.0);
            assert_eq!(played_seed, seed);
            // The live stream moved by exactly that one draw.
            {
                use mod_api::RandomSource as _;
                assert_eq!(
                    host.level_random.as_mut().unwrap().next_long(),
                    level_random.next_long()
                );
            }

            // Close: the stones (Sunrise's cursor return) and the pearls (Runes' `removed`).
            assert!(host.close_window());
            host.deliver_closes();
            assert_eq!(
                host.held(),
                [
                    "16 runes:arcane_stone",
                    "2 minecraft:ender_pearl",
                    "4 minecraft:cobblestone"
                ]
            );
            assert_eq!(held_window(&java), None);
            assert_eq!(counted(&java), taken, "the close counted nothing more");

            // The game stops the server: the jar's line and report say what the session leaned
            // on (BUGS-3d34 #3: they read `ran-clean`, 0 unknown host calls).
            stop_server(&mut host);
            let row = report_row(&java);
            assert_eq!(row["summary"], "ran-clean, 4 counted calls since start");
            assert_eq!(
                row["counted"]["since_start"],
                serde_json::json!({
                    SLOT_TAKE: 1,
                    "bridge: sunrise#live_menu:recipe_crafted_trigger": 1,
                    CONTAINER_CLICK: 1,
                    crate::runtime::DRAW_AFTER_DEFERRED_EFFECT: 1,
                })
            );
        });
    });
}

/// Jar items with overrides of their own, against stubs of the 26.3 signatures the item-part
/// bridge looks up (`runtime/item_parts.rs` `ItemHook::method`): `demo:thrower`, whose
/// `overrideStackedOnOther` throws; `demo:fitter`, whose `overrideStackedOnOther` answers the
/// clicked slot's item's `canFitInsideContainerItems()`; `demo:breaker`, whose `onDestroyed`
/// throws.
const ITEM_PART_SOURCES: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer.java",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "net/minecraft/resources/Identifier.java",
        "package net.minecraft.resources;\n\
         public final class Identifier {\n\
           public static Identifier fromNamespaceAndPath(String ns, String p) { return null; }\n\
         }",
    ),
    (
        "net/minecraft/resources/ResourceKey.java",
        "package net.minecraft.resources;\n\
         import net.minecraft.core.Registry;\n\
         public final class ResourceKey<T> {\n\
           public static <T> ResourceKey<T> create(ResourceKey<? extends Registry<T>> registry, Identifier id) { return null; }\n\
         }",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core;\n\
         import net.minecraft.resources.Identifier;\n\
         public interface Registry<T> {\n\
           static <V, T extends V> T register(Registry<V> reg, Identifier id, T val) { return val; }\n\
         }",
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        "package net.minecraft.core.registries;\n\
         import net.minecraft.core.Registry;\n\
         import net.minecraft.world.item.Item;\n\
         public final class BuiltInRegistries { public static final Registry<Item> ITEM = null; }",
    ),
    (
        "net/minecraft/core/registries/Registries.java",
        "package net.minecraft.core.registries;\n\
         import net.minecraft.core.Registry;\n\
         import net.minecraft.resources.ResourceKey;\n\
         import net.minecraft.world.item.Item;\n\
         public final class Registries { public static final ResourceKey<Registry<Item>> ITEM = null; }",
    ),
    (
        "net/minecraft/world/level/ItemLike.java",
        "package net.minecraft.world.level; public interface ItemLike {}",
    ),
    (
        "net/minecraft/world/InteractionHand.java",
        "package net.minecraft.world; public enum InteractionHand { MAIN_HAND, OFF_HAND }",
    ),
    (
        "net/minecraft/world/InteractionResult.java",
        "package net.minecraft.world;\n\
         public interface InteractionResult {\n\
           InteractionResult SUCCESS = null;\n\
           InteractionResult CONSUME = null;\n\
           InteractionResult PASS = null;\n\
           InteractionResult FAIL = null;\n\
         }",
    ),
    (
        "net/minecraft/util/RandomSource.java",
        "package net.minecraft.util;\n\
         public interface RandomSource { float nextFloat(); }",
    ),
    (
        "net/minecraft/server/MinecraftServer.java",
        "package net.minecraft.server;\n\
         public class MinecraftServer {}",
    ),
    (
        "net/minecraft/sounds/SoundEvent.java",
        "package net.minecraft.sounds;\n\
         public final class SoundEvent {}",
    ),
    (
        "net/minecraft/sounds/SoundEvents.java",
        "package net.minecraft.sounds;\n\
         public final class SoundEvents { public static final SoundEvent BUNDLE_INSERT = null; }",
    ),
    (
        "net/minecraft/world/level/Level.java",
        "package net.minecraft.world.level;\n\
         import net.minecraft.server.MinecraftServer;\n\
         import net.minecraft.util.RandomSource;\n\
         public abstract class Level {\n\
           public boolean isClientSide() { return false; }\n\
           public MinecraftServer getServer() { return null; }\n\
           public RandomSource getRandom() { return null; }\n\
         }",
    ),
    (
        "net/minecraft/util/Prediction.java",
        "package net.minecraft.util; public enum Prediction { PREDICTED, SERVER_ONLY }",
    ),
    (
        "net/minecraft/world/entity/SlotAccess.java",
        "package net.minecraft.world.entity;\n\
         import net.minecraft.world.item.ItemStack;\n\
         public interface SlotAccess {\n\
           ItemStack get();\n\
           boolean set(ItemStack stack);\n\
         }",
    ),
    (
        "net/minecraft/world/item/Item.java",
        "package net.minecraft.world.item;\n\
         import net.minecraft.resources.ResourceKey;\n\
         import net.minecraft.world.InteractionHand;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.entity.SlotAccess;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.*;\n\
         import net.minecraft.world.level.ItemLike;\n\
         import net.minecraft.world.level.Level;\n\
         public class Item implements ItemLike {\n\
           public static class Properties {\n\
             public Properties setId(ResourceKey<Item> key) { return this; }\n\
           }\n\
           public Item(Properties p) {}\n\
           public boolean overrideStackedOnOther(ItemStack me, Slot s, ClickAction a, Player p) { return false; }\n\
           public boolean overrideOtherStackedOnMe(ItemStack me, ItemStack other, Slot s, ClickAction a, Player p, SlotAccess access) { return false; }\n\
           public InteractionResult use(Level level, Player player, InteractionHand hand) { return InteractionResult.PASS; }\n\
           public boolean canFitInsideContainerItems() { return true; }\n\
           public void onDestroyed(net.minecraft.world.entity.item.ItemEntity entity) {}\n\
         }",
    ),
    (
        "net/minecraft/world/item/Items.java",
        "package net.minecraft.world.item;\n\
         public final class Items {\n\
           public static final Item COBBLESTONE = null;\n\
           public static final Item DIAMOND = null;\n\
         }",
    ),
    (
        "net/minecraft/world/item/ItemStack.java",
        "package net.minecraft.world.item;\n\
         import net.minecraft.world.level.ItemLike;\n\
         public final class ItemStack {\n\
           public static final ItemStack EMPTY = null;\n\
           public ItemStack(ItemLike item, int count) {}\n\
           public Item getItem() { return null; }\n\
           public boolean isEmpty() { return false; }\n\
           public int getCount() { return 0; }\n\
           public ItemStack copyWithCount(int count) { return null; }\n\
           public void shrink(int amount) {}\n\
         }",
    ),
    (
        "net/minecraft/world/inventory/Slot.java",
        "package net.minecraft.world.inventory;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.item.ItemStack;\n\
         public class Slot {\n\
           public ItemStack getItem() { return null; }\n\
           public boolean allowModification(Player player) { return true; }\n\
           public ItemStack safeTake(int count, int limit, Player player) { return null; }\n\
         }",
    ),
    (
        "net/minecraft/world/entity/item/ItemEntity.java",
        "package net.minecraft.world.entity.item; public class ItemEntity {}",
    ),
    (
        "net/minecraft/world/inventory/ClickAction.java",
        "package net.minecraft.world.inventory; public enum ClickAction { PRIMARY, SECONDARY }",
    ),
    (
        "net/minecraft/world/entity/player/Player.java",
        "package net.minecraft.world.entity.player;\n\
         import net.minecraft.sounds.SoundEvent;\n\
         import net.minecraft.util.Prediction;\n\
         import net.minecraft.world.InteractionHand;\n\
         import net.minecraft.world.entity.item.ItemEntity;\n\
         import net.minecraft.world.item.ItemStack;\n\
         import net.minecraft.world.level.Level;\n\
         public abstract class Player {\n\
           public Level level() { return null; }\n\
           public void playSound(SoundEvent sound, float volume, float pitch) {}\n\
           public ItemStack getItemInHand(InteractionHand hand) { return null; }\n\
           public ItemEntity drop(ItemStack stack, boolean retainOwnership, Prediction prediction) { return null; }\n\
         }",
    ),
    (
        "demo/ItemProbe.java",
        "package demo;\n\
         import net.fabricmc.api.ModInitializer;\n\
         import net.minecraft.core.Registry;\n\
         import net.minecraft.core.registries.BuiltInRegistries;\n\
         import net.minecraft.core.registries.Registries;\n\
         import net.minecraft.resources.Identifier;\n\
         import net.minecraft.resources.ResourceKey;\n\
         import net.minecraft.world.item.Item;\n\
         public final class ItemProbe implements ModInitializer {\n\
           @Override public void onInitialize() {\n\
             Identifier id = Identifier.fromNamespaceAndPath(\"demo\", \"thrower\");\n\
             Registry.register(BuiltInRegistries.ITEM, id,\n\
                 new Thrower(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, id))));\n\
             Identifier fitter = Identifier.fromNamespaceAndPath(\"demo\", \"fitter\");\n\
             Registry.register(BuiltInRegistries.ITEM, fitter,\n\
                 new Fitter(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, fitter))));\n\
             Identifier breaker = Identifier.fromNamespaceAndPath(\"demo\", \"breaker\");\n\
             Registry.register(BuiltInRegistries.ITEM, breaker,\n\
                 new Breaker(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, breaker))));\n\
             Identifier dropper = Identifier.fromNamespaceAndPath(\"demo\", \"dropper\");\n\
             Registry.register(BuiltInRegistries.ITEM, dropper,\n\
                 new Dropper(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, dropper))));\n\
             Identifier noop = Identifier.fromNamespaceAndPath(\"demo\", \"noop_clicker\");\n\
             Registry.register(BuiltInRegistries.ITEM, noop,\n\
                 new NoopClicker(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, noop))));\n\
             Identifier side = Identifier.fromNamespaceAndPath(\"demo\", \"side_probe\");\n\
             Registry.register(BuiltInRegistries.ITEM, side,\n\
                 new SideProbe(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, side))));\n\
             Identifier pouch = Identifier.fromNamespaceAndPath(\"demo\", \"client_pouch\");\n\
             Registry.register(BuiltInRegistries.ITEM, pouch,\n\
                 new ClientPouch(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, pouch))));\n\
             Identifier sound = Identifier.fromNamespaceAndPath(\"demo\", \"sound_clicker\");\n\
             Registry.register(BuiltInRegistries.ITEM, sound,\n\
                 new SoundClicker(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, sound))));\n\
           }\n\
         }",
    ),
    (
        "demo/Dropper.java",
        "package demo;\n\
         import net.minecraft.util.Prediction;\n\
         import net.minecraft.world.InteractionHand;\n\
         import net.minecraft.world.InteractionResult;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.item.Item;\n\
         import net.minecraft.world.item.ItemStack;\n\
         import net.minecraft.world.item.Items;\n\
         import net.minecraft.world.level.Level;\n\
         /** An item whose `use` drops two stacks and shrinks the held stack. */\n\
         public class Dropper extends Item {\n\
           public Dropper(Properties properties) { super(properties); }\n\
           @Override public InteractionResult use(Level level, Player player, InteractionHand hand) {\n\
             if (!level.isClientSide()) {\n\
               player.drop(new ItemStack(Items.COBBLESTONE, 3), true, Prediction.SERVER_ONLY);\n\
               player.drop(new ItemStack(Items.DIAMOND, 2), true, Prediction.SERVER_ONLY);\n\
               player.getItemInHand(hand).shrink(1);\n\
             }\n\
             return InteractionResult.CONSUME;\n\
           }\n\
         }",
    ),
    (
        "demo/NoopClicker.java",
        "package demo;\n\
         import net.minecraft.world.entity.SlotAccess;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ClickAction;\n\
         import net.minecraft.world.inventory.Slot;\n\
         import net.minecraft.world.item.Item;\n\
         import net.minecraft.world.item.ItemStack;\n\
         /** An item whose click overrides inspect the slot and return false without mutating anything. */\n\
         public class NoopClicker extends Item {\n\
           public NoopClicker(Properties properties) { super(properties); }\n\
           @Override public boolean overrideStackedOnOther(ItemStack me, Slot slot, ClickAction action, Player player) {\n\
             slot.getItem();\n\
             return false;\n\
           }\n\
           @Override public boolean overrideOtherStackedOnMe(ItemStack me, ItemStack other, Slot slot, ClickAction action, Player player, SlotAccess access) {\n\
             slot.getItem();\n\
             return false;\n\
           }\n\
         }",
    ),
    (
        "demo/Thrower.java",
        "package demo;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ClickAction;\n\
         import net.minecraft.world.inventory.Slot;\n\
         import net.minecraft.world.item.Item;\n\
         import net.minecraft.world.item.ItemStack;\n\
         /** An item whose click override throws before it answers. */\n\
         public class Thrower extends Item {\n\
           public Thrower(Properties properties) { super(properties); }\n\
           @Override public boolean overrideStackedOnOther(ItemStack me, Slot slot, ClickAction action, Player player) {\n\
             throw new IllegalStateException(\"the override threw\");\n\
           }\n\
         }",
    ),
    (
        "demo/Fitter.java",
        "package demo;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ClickAction;\n\
         import net.minecraft.world.inventory.Slot;\n\
         import net.minecraft.world.item.Item;\n\
         import net.minecraft.world.item.ItemStack;\n\
         /** Handles a click exactly when the clicked slot's item fits inside a container item. */\n\
         public class Fitter extends Item {\n\
           public Fitter(Properties properties) { super(properties); }\n\
           @Override public boolean overrideStackedOnOther(ItemStack me, Slot slot, ClickAction action, Player player) {\n\
             return slot.getItem().getItem().canFitInsideContainerItems();\n\
           }\n\
         }",
    ),
    (
        "demo/Breaker.java",
        "package demo;\n\
         import net.minecraft.world.entity.item.ItemEntity;\n\
         import net.minecraft.world.item.Item;\n\
         /** An item whose `onDestroyed` throws. */\n\
         public class Breaker extends Item {\n\
           public Breaker(Properties properties) { super(properties); }\n\
           @Override public void onDestroyed(ItemEntity entity) {\n\
             throw new IllegalStateException(\"onDestroyed threw\");\n\
           }\n\
         }",
    ),
    (
        "demo/SideProbe.java",
        "package demo;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ClickAction;\n\
         import net.minecraft.world.inventory.Slot;\n\
         import net.minecraft.world.item.Item;\n\
         import net.minecraft.world.item.ItemStack;\n\
         /** Returns true iff `player.level()` is a client level (`isClientSide() && getServer() == null`). */\n\
         public class SideProbe extends Item {\n\
           public SideProbe(Properties properties) { super(properties); }\n\
           @Override public boolean overrideStackedOnOther(ItemStack me, Slot slot, ClickAction action, Player player) {\n\
             return player.level().isClientSide() && player.level().getServer() == null;\n\
           }\n\
         }",
    ),
    (
        "demo/ClientPouch.java",
        "package demo;\n\
         import net.minecraft.world.entity.SlotAccess;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ClickAction;\n\
         import net.minecraft.world.inventory.Slot;\n\
         import net.minecraft.world.item.Item;\n\
         import net.minecraft.world.item.ItemStack;\n\
         /** Deterministic pouch-like override exercising `safeTake` (`Take(1)`) and `SlotAccess.set`. */\n\
         public class ClientPouch extends Item {\n\
           public ClientPouch(Properties properties) { super(properties); }\n\
           @Override public boolean overrideStackedOnOther(ItemStack me, Slot slot, ClickAction action, Player player) {\n\
             if (action != ClickAction.SECONDARY || !slot.allowModification(player)) { return false; }\n\
             ItemStack target = slot.getItem();\n\
             if (target.isEmpty() || !target.getItem().canFitInsideContainerItems()) { return false; }\n\
             slot.safeTake(1, 1, player);\n\
             return true;\n\
           }\n\
           @Override public boolean overrideOtherStackedOnMe(ItemStack me, ItemStack other, Slot slot, ClickAction action, Player player, SlotAccess access) {\n\
             if (action != ClickAction.SECONDARY || !slot.allowModification(player)) { return false; }\n\
             if (other.isEmpty() || !other.getItem().canFitInsideContainerItems()) { return false; }\n\
             if (other.getCount() > 1) {\n\
               access.set(other.copyWithCount(other.getCount() - 1));\n\
             } else {\n\
               access.set(ItemStack.EMPTY);\n\
             }\n\
             return true;\n\
           }\n\
         }",
    ),
    (
        "demo/SoundClicker.java",
        "package demo;\n\
         import net.minecraft.sounds.SoundEvents;\n\
         import net.minecraft.world.entity.player.Player;\n\
         import net.minecraft.world.inventory.ClickAction;\n\
         import net.minecraft.world.inventory.Slot;\n\
         import net.minecraft.world.item.Item;\n\
         import net.minecraft.world.item.ItemStack;\n\
         /** Plays a bundle sound: primary uses a constant pitch, secondary draws `level.getRandom().nextFloat()`. */\n\
         public class SoundClicker extends Item {\n\
           public SoundClicker(Properties properties) { super(properties); }\n\
           @Override public boolean overrideStackedOnOther(ItemStack me, Slot slot, ClickAction action, Player player) {\n\
             if (action == ClickAction.PRIMARY) {\n\
               player.playSound(SoundEvents.BUNDLE_INSERT, 0.8f, 1.0f);\n\
               return true;\n\
             }\n\
             player.playSound(SoundEvents.BUNDLE_INSERT, 0.8f, 0.8f + player.level().getRandom().nextFloat() * 0.4f);\n\
             return true;\n\
           }\n\
         }",
    ),
];

/// BUGS-3d34-round4 #3: a jar item's click override that fails (here it throws; in game it was a
/// host call the runtime refused) has no answer, neither its `true` nor its `false`. The bridge
/// counts and logs it and refuses the click (handled, nothing moves), as a Java menu's failed
/// click is cancelled. It never falls through to Sunrise's vanilla click, whose plain swap
/// would answer as if the override had returned `false`: the swap the round-4 report saw,
/// silently, with nothing counted.
#[test]
fn a_failing_click_override_refuses_the_click_instead_of_swapping() {
    use crate::live_menu_tests::click_compat::{
        ClickCompat, ClickedStackResult, StackedOnOther, StackedOnOtherResult,
    };
    use mod_api::{Flow, StackResult};
    on_a_big_stack("item-part-failing-click", || {
        let jar = Arc::new(
            NativeJar::from_bytes(&javac_jar(&[ITEM_PART_SOURCES], "demo.ItemProbe"))
                .expect("load the fixture jar"),
        );
        let java = java_with(jar);
        with_bridge(&java, &[], || {
            let mut host = MenuTestHost::new(&["demo:thrower", "minecraft:cobblestone"], &[]);
            host.world.inventory[7] = Some(host.stack("minecraft:cobblestone", 10));
            let carried = host.stack("demo:thrower", 1);
            let part = crate::item_parts::JavaItemPart::new(
                Arc::clone(&java.state),
                Arc::clone(&java.client),
                "demo:thrower".to_owned(),
            );
            // A right click with the item carried on hotbar slot 7 of the player's own inventory
            // menu (window 0): menu slot 36 + 7.
            let click = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                43,
                0,
                7,
                false,
                Some(carried),
                host.world.inventory[7].clone(),
            );
            let mut result = StackedOnOtherResult::default();
            let flow = part.server_click_compat(
                &mut host,
                &click,
                &mut result,
                crate::runtime::ItemClickDirection::CarriedOnOther,
            );
            assert!(matches!(flow, Flow::Cancel), "the click is refused");
            assert!(result.handled);
            assert_eq!(result.carried, StackResult::Keep);
            assert_eq!(result.clicked, ClickedStackResult::Keep);
            assert_eq!(
                host.text(&host.world.inventory[7]),
                "10 minecraft:cobblestone"
            );
            // Counted, and kept with what Java said.
            assert_eq!(
                counted(&java),
                [("bridge: item_stacked_on_other:failed".to_owned(), 1)]
            );
            let failures = take_failures(&java);
            assert_eq!(failures.len(), 1, "{failures:?}");
            assert!(
                failures[0].failure.contains("IllegalStateException")
                    && failures[0].failure.contains("the override threw"),
                "{failures:?}"
            );
            // The game stops the server: the jar's line and report say it.
            stop_server(&mut host);
            assert_eq!(
                report_row(&java)["summary"],
                "ran-clean, 1 block-use/menu failure, 1 counted call since start"
            );
        });
    });
}

/// BUGS-3d34-round4 #2 end to end: a filled Runes pouch used in the air, through the mod's
/// `use_item` bridge on the real jar. Bundle API's `use` clears the contents, drops each stack
/// (`Player.drop(stack, true, PREDICTED)`), then draws `level.getRandom().nextFloat()` for its
/// drop-contents sound's pitch, then counts the use. Sunrise carries the drops out after the
/// call, through listeners that may draw the level stream (`runtime/live_menu.rs`
/// `draws_no_level_random`), so that draw counts, and the use stops there (rule (b),
/// `item_parts.rs` `server_use`): the pouch empties, the stacks drop with their stats, in
/// order, and the sound, the `ITEM_USED` stat and the result after the draw aren't carried out
/// (round 4 saw none of it: the bridge threw the whole use away). Expected values: `javap -c
/// -p` of `CustomBundleItem.use` / `dropAllBundledItems` / `playDropContentsSound` and 26.3's
/// `ServerPlayer.drop` (`fixture_item_parts_runes.rs` spells them out).
#[test]
fn real_runes_pouch_use_drops_its_contents_through_the_sunrise_hooks() {
    use mod_api::{JavaString, RandomSource as _, Tag};
    let Some(jar_path) = std::env::var_os("RUNES_JAR") else {
        eprintln!("RUNES_JAR is unset; real Runes pouch use test skipped");
        return;
    };
    const POUCH: &str = "runes:small_rune_pouch";
    const FROST: &str = "runes:frost_stone";
    const FIRE: &str = "runes:fire_stone";
    on_a_big_stack_within(
        "item-part-runes-pouch-use",
        std::time::Duration::from_secs(30),
        move || {
            let jar = Arc::new(NativeJar::from_path(Path::new(&jar_path)).expect("load RUNES_JAR"));
            let java = java_booted(jar);
            with_bridge(&java, &[], || {
                let mut host = MenuTestHost::new(&[POUCH, FROST, FIRE], &[]);
                host.level_random = Some(mod_api::LegacyRandomSource::new(LEVEL_RANDOM_SEED));
                let rune = |id: &str, count: i32| {
                    Tag::compound([
                        ("id", Tag::String(JavaString::from(id))),
                        ("count", Tag::Int(count)),
                    ])
                };
                let contents = Tag::compound([
                    ("content", Tag::List(vec![rune(FROST, 10), rune(FIRE, 40)])),
                    ("size_multiplier", Tag::Int(4)),
                ]);
                let Tag::Compound(patch) =
                    Tag::compound([("bundleapi:custom_bundle_contents", contents)])
                else {
                    unreachable!()
                };
                let mut pouch = host.stack(POUCH, 1);
                pouch.set_components(patch).expect("the pouch's contents");
                host.world.inventory[0] = Some(pouch.clone());
                let part = crate::item_parts::JavaItemPart::new(
                    Arc::clone(&java.state),
                    Arc::clone(&java.client),
                    POUCH.to_owned(),
                );

                // `drop_stack` synchronously fires `Hooks::entity_join_level`, which acquires
                // `java.state`. Holding `self.lock()` across `drop_stack` deadlocks here and hits
                // the timeout guard.
                let result = part.server_use(&mut host, UUID, Hand::Main, &pouch);
                // Stopped before `use` answered: the click ends.
                assert_eq!(result, Some(InteractionResult::Fail));
                // Thrown by the player, in the contents' order.
                let thrown: Vec<String> = host
                    .world
                    .drops
                    .iter()
                    .map(|stack| host.text(&Some(stack.clone())))
                    .collect();
                assert_eq!(thrown, ["10 runes:frost_stone", "40 runes:fire_stone"]);
                // Re-entrant `entity_join_level` ran for both dropped item entities without
                // deadlocking.
                {
                    let state = java.state.lock().unwrap();
                    assert!(state.entity_incarnation(1000).is_some());
                    assert!(state.entity_incarnation(1001).is_some());
                }
                // `ServerPlayer.drop`'s stats after each throw; `ITEM_USED` came after the draw.
                assert_eq!(
                    host.world.stats,
                    [
                        (StatType::Dropped, FROST.to_owned(), 10),
                        (StatType::Custom, "minecraft:drop".to_owned(), 1),
                        (StatType::Dropped, FIRE.to_owned(), 40),
                        (StatType::Custom, "minecraft:drop".to_owned(), 1),
                    ]
                );
                // No sound: its pitch was the counted draw. The live stream still moved by exactly
                // that one draw, which Java made.
                assert_eq!(host.sounds, []);
                let mut level_random = mod_api::LegacyRandomSource::new(LEVEL_RANDOM_SEED);
                level_random.next_float();
                assert_eq!(
                    host.level_random.as_mut().unwrap().next_long(),
                    level_random.next_long()
                );
                // The pouch in the hand is empty again: its cleared contents equal the prototype's,
                // so no component patch is left.
                let held = host.world.inventory[0]
                    .clone()
                    .expect("the pouch is still held");
                assert_eq!(host.text(&Some(held.clone())), "1 runes:small_rune_pouch");
                assert!(held.components().is_none(), "{:?}", held.components());
                // Counted: the SDK's `drop_stack` takes no `Prediction` (each throw), and the draw.
                assert_eq!(
                    counted(&java),
                    [
                        ("bridge: use_item:drop prediction".to_owned(), 2),
                        (RUNES_DESCRIPTION.to_owned(), 1),
                        (crate::runtime::DRAW_AFTER_DEFERRED_EFFECT.to_owned(), 1),
                    ]
                );
                assert_eq!(take_failures(&java), []);
            });
        },
    );
}

/// The item-part fixture jar's `HorizonJava` and the `JavaItemPart` of its item `id`.
fn item_part(id: &str) -> (Arc<HorizonJava>, crate::item_parts::JavaItemPart) {
    let jar = Arc::new(
        NativeJar::from_bytes(&javac_jar(&[ITEM_PART_SOURCES], "demo.ItemProbe"))
            .expect("load the fixture jar"),
    );
    let java = java_with(jar);
    let part = crate::item_parts::JavaItemPart::new(
        Arc::clone(&java.state),
        Arc::clone(&java.client),
        id.to_owned(),
    );
    (java, part)
}

/// BUGS-3d34-round4 #3's missing call, through the real dispatch: a jar override that answers
/// the clicked slot's vanilla item's `Item.canFitInsideContainerItems()` (`invoke_helper`,
/// `runtime/item_parts.rs`). 26.3 answers `true` for cobblestone (`Item`'s `iconst_1`) and
/// `false` for a shulker box (`BlockItem`'s `getBlock() instanceof ShulkerBoxBlock`), as the
/// Java 25 capture over every registered item has it
/// (`vanilla_can_fit_inside_container_items_java25.txt`). `true` handles the click (nothing
/// moves: the fitter changes nothing); `false` leaves Sunrise's vanilla click to run. Nothing
/// counts either way.
#[test]
fn a_click_override_reads_a_vanilla_items_can_fit_inside_container_items() {
    use crate::live_menu_tests::click_compat::{
        ClickCompat, ClickedStackResult, StackedOnOther, StackedOnOtherResult,
    };
    use mod_api::{Flow, StackResult};
    on_a_big_stack("item-part-can-fit", || {
        let (java, part) = item_part("demo:fitter");
        with_bridge(&java, &[], || {
            // One host: the load's item table is resolved once.
            let mut host = MenuTestHost::new(
                &[
                    "demo:fitter",
                    "minecraft:cobblestone",
                    "minecraft:shulker_box",
                ],
                &[],
            );
            for (target, fits) in [
                ("minecraft:cobblestone", true),
                ("minecraft:shulker_box", false),
            ] {
                host.world.inventory[7] = Some(host.stack(target, 1));
                let carried = host.stack("demo:fitter", 1);
                // Hotbar slot 7 of the player's own inventory menu (window 0): menu slot 43.
                let click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    43,
                    0,
                    7,
                    false,
                    Some(carried),
                    host.world.inventory[7].clone(),
                );
                let mut result = StackedOnOtherResult::default();
                let flow = part.server_click_compat(
                    &mut host,
                    &click,
                    &mut result,
                    crate::runtime::ItemClickDirection::CarriedOnOther,
                );
                assert_eq!(matches!(flow, Flow::Cancel), fits, "{target}");
                assert_eq!(result.handled, fits, "{target}");
                assert_eq!(result.carried, StackResult::Keep, "{target}");
                assert_eq!(result.clicked, ClickedStackResult::Keep, "{target}");
                assert_eq!(counted(&java), [], "{target}");
            }
        });
    });
}

/// A jar item's `onDestroyed` that throws (`mod/src/item_parts.rs` `server_destroyed`): logged,
/// kept with what Java said, counted as `item_destroyed:failed`, and Sunrise's baseline of what
/// the destroyed item spills is left as it was (the item entity is gone either way).
#[test]
fn a_failing_on_destroyed_keeps_sunrises_baseline_and_counts() {
    on_a_big_stack("item-part-failing-on-destroyed", || {
        let (java, part) = item_part("demo:breaker");
        with_bridge(&java, &[], || {
            let mut host = MenuTestHost::new(&["demo:breaker", "minecraft:cobblestone"], &[]);
            let stack = host.stack("demo:breaker", 1);
            let baseline = vec![host.stack("minecraft:cobblestone", 3)];
            let mut drops = baseline.clone();
            let item = mod_api::ItemEntityRef::new(test_entity(WorldEpoch::new(1), 77));
            crate::live_menu_tests::click_compat::with_drop_list(&mut drops, |drops| {
                part.server_destroyed(&mut host, item, &stack, drops)
            });
            assert_eq!(drops, baseline);
            assert_eq!(
                counted(&java),
                [("bridge: item_destroyed:failed".to_owned(), 1)]
            );
            let failures = take_failures(&java);
            assert_eq!(failures.len(), 1, "{failures:?}");
            assert!(
                failures[0].failure.contains("IllegalStateException")
                    && failures[0].failure.contains("onDestroyed threw"),
                "{failures:?}"
            );
        });
    });
}

/// BUGS-3d34-round5 Bug A: `use_item` must drop the mod's state lock before calling
/// `player.drop_stack` (and other mutating host operations). On Sunrise, `drop_stack` spawns the
/// item entity synchronously on the server thread and fires `Hooks::entity_join_level`, which
/// re-enters `HorizonJava::entity_join_level` and takes the same state lock. Before the fix this
/// deadlocked immediately; the timeout guard turns a deadlock into a fast test failure.
#[test]
fn item_use_drops_reentering_entity_join_level_do_not_deadlock() {
    on_a_big_stack_within(
        "item-part-use-reentrant-drop",
        std::time::Duration::from_secs(15),
        || {
            let (java, part) = item_part("demo:dropper");
            with_bridge(&java, &[], || {
                let mut host = MenuTestHost::new(
                    &["demo:dropper", "minecraft:cobblestone", "minecraft:diamond"],
                    &[],
                );
                let held = host.stack("demo:dropper", 2);
                host.world.inventory[0] = Some(held.clone());

                let result = part.server_use(&mut host, UUID, Hand::Main, &held);
                assert_eq!(result, Some(InteractionResult::Consume));
                assert_eq!(
                    host.text(&host.world.inventory[0]),
                    "1 demo:dropper",
                    "held stack shrunk by 1"
                );
                let dropped: Vec<String> = host
                    .world
                    .drops
                    .iter()
                    .map(|stack| host.text(&Some(stack.clone())))
                    .collect();
                assert_eq!(dropped, ["3 minecraft:cobblestone", "2 minecraft:diamond"]);
                assert_eq!(
                    host.world.stats,
                    [
                        (StatType::Dropped, "minecraft:cobblestone".to_owned(), 3),
                        (StatType::Custom, "minecraft:drop".to_owned(), 1),
                        (StatType::Dropped, "minecraft:diamond".to_owned(), 2),
                        (StatType::Custom, "minecraft:drop".to_owned(), 1),
                    ]
                );
                // Both synchronous `entity_join_level` dispatches acquired the lock and registered
                // their dropped item entities.
                {
                    let state = java.state.lock().unwrap();
                    assert!(state.entity_incarnation(1000).is_some());
                    assert!(state.entity_incarnation(1001).is_some());
                }
                assert_eq!(
                    counted(&java),
                    [("bridge: use_item:drop prediction".to_owned(), 2)]
                );
            });
        },
    );
}

/// BUGS-3d34-round5 Bug B & round6 Bug F: item click overrides across Inventory, Chest, Furnace,
/// Crafting Table, and all 7 workstations using MC 26.3's `javap`-verified slot layouts
/// (`AbstractContainerMenu.addStandardInventorySlots` adds plain `Slot`s over `Inventory.items`
/// `0..36`):
/// - `InventoryMenu` (window 0): `9..=35` main inv (`9..=35`), `36..=44` hotbar (`0..=8`),
///   `5..=8` armour (`39..=36`), `45` offhand (`40`).
/// - `CraftingMenu` (`minecraft:crafting`): `0` result, `1..=9` 3×3 grid, `10..=36` main inv
///   (`9..=35`), `37..=45` hotbar (`0..=8`).
/// - `ChestMenu.threeRows` (`minecraft:generic_9x3`): `0..=26` chest, `27..=53` main inv
///   (`9..=35`), `54..=62` hotbar (`0..=8`).
/// - `AbstractFurnaceMenu` (`minecraft:furnace`): `0` input, `1` fuel, `2` result, `3..=29` main
///   inv (`9..=35`), `30..=38` hotbar (`0..=8`).
/// - `StonecutterMenu`, `EnchantmentMenu`: 2 own slots, `2..=28` main inv, `29..=37` hotbar.
/// - `AnvilMenu`, `GrindstoneMenu`, `CartographyTableMenu`: 3 own slots, `3..=29` main inv,
///   `30..=38` hotbar.
/// - `SmithingMenu`, `LoomMenu`: 4 own slots, `4..=30` main inv, `31..=39` hotbar.
///
/// Verifies:
/// 1. Valid clicks in Inventory, Chest, Furnace, and fixed CraftingMenu resolve the exact right
///    inventory slot with 0 counted calls.
/// 2. When Java returns `false` without mutating either stack (even with an opaque vanilla
///    component on the stack), the bridge sends `Keep`/`Keep` and never writes back.
/// 3. Under Sunrise `3d34bbe63d` (`LiftedToWindow0`), upstream Sunrise #6694 (`MenuUnavailable`),
///    and `StationIdentity` (`slot_backing(slot) == Player(slot)`), player-inventory clicks
///    (`container == 0`, `container_slot < 36`) in the crafting table and all 7 stations resolve
///    directly from `click.container_slot` with 0 counted calls.
/// 4. Non-inventory slots (`container != 0`: station inputs/results, crafting grid) and
///    armor/offhand (`container == 0`, `36..=40`) are declined and counted as `clicked slot rules`,
///    never reading `inventory[0]` even when its stack matches `click.clicked`.
/// 5. When `inventory[container_slot]` disagrees with `click.clicked` (whether `slot_backing`
///    agrees, is lifted, or is unavailable), the bridge refuses (`Flow::Cancel`, `handled: true`,
///    `Keep`/`Keep`) and counts `item_stacked_on_other:clicked slot mismatch`.
#[test]
fn item_clicks_in_inventory_chest_furnace_and_crafting_table_respect_menu_layouts() {
    use crate::live_menu_tests::click_compat::{
        ClickCompat, ClickedStackResult, StackedOnOther, StackedOnOtherResult,
    };
    use mod_api::{Flow, JavaString, StackResult, Tag};
    on_a_big_stack("item-part-menu-layouts", || {
        let jar = Arc::new(
            NativeJar::from_bytes(&javac_jar(&[ITEM_PART_SOURCES], "demo.ItemProbe"))
                .expect("load the fixture jar"),
        );
        let java = java_with(jar);
        with_bridge(&java, &[], || {
            let mut host = MenuTestHost::new(
                &[
                    "demo:fitter",
                    "demo:noop_clicker",
                    "minecraft:cobblestone",
                    "minecraft:shulker_box",
                    "minecraft:diamond",
                ],
                &[],
            );
            let fitter = crate::item_parts::JavaItemPart::new(
                Arc::clone(&java.state),
                Arc::clone(&java.client),
                "demo:fitter".to_owned(),
            );
            let noop = crate::item_parts::JavaItemPart::new(
                Arc::clone(&java.state),
                Arc::clone(&java.client),
                "demo:noop_clicker".to_owned(),
            );

            // Place cobblestone at hotbar 4, shulker_box at hotbar 5, cobblestone at inv 35,
            // shulker_box at inv 0 (hotbar 0), and cobblestone at hotbar 8. Because `demo:fitter`
            // returns `true` for cobblestone and `false` for shulker_box, an off-by-one into the
            // adjacent slot flips the return value!
            host.world.inventory[4] = Some(host.stack("minecraft:cobblestone", 1));
            host.world.inventory[5] = Some(host.stack("minecraft:shulker_box", 1));
            host.world.inventory[35] = Some(host.stack("minecraft:cobblestone", 1));
            host.world.inventory[0] = Some(host.stack("minecraft:shulker_box", 1));
            host.world.inventory[8] = Some(host.stack("minecraft:cobblestone", 1));

            // 1. Valid clicks in all four menus (MC 26.3 javap layouts):
            //    (label, vanilla_menu, menu_slot_for_hotbar_4, menu_slot_for_inv_35, menu_slot_for_hotbar_8)
            let menus = [
                ("inventory", None, 40usize, 35usize, 44usize),
                (
                    "crafting",
                    Some(VanillaMenu::Crafting { window: 2 }),
                    41,
                    36,
                    45,
                ),
                (
                    "chest_9x3",
                    Some(VanillaMenu::Chest3 { window: 3 }),
                    58,
                    53,
                    62,
                ),
                (
                    "furnace",
                    Some(VanillaMenu::Furnace { window: 4 }),
                    34,
                    29,
                    38,
                ),
            ];
            for (name, menu, hb4, inv35, hb8) in menus {
                host.vanilla_menu = menu;
                for (slot, container_slot) in [(hb4, 4usize), (inv35, 35), (hb8, 8)] {
                    let click = StackedOnOther::new(
                        Some(UUID),
                        Some(ENTITY_ID as i32),
                        slot,
                        0,
                        container_slot,
                        false,
                        Some(host.stack("demo:fitter", 1)),
                        host.world.inventory[container_slot].clone(),
                    );
                    let mut result = StackedOnOtherResult::default();
                    let flow = fitter.server_click_compat(
                        &mut host,
                        &click,
                        &mut result,
                        crate::runtime::ItemClickDirection::CarriedOnOther,
                    );
                    assert!(
                        matches!(flow, Flow::Cancel) && result.handled,
                        "{name} slot {slot} -> inv {container_slot} must read cobblestone (fits=true)"
                    );
                    assert_eq!(result.clicked, ClickedStackResult::Keep, "{name}");
                    assert_eq!(result.carried, StackResult::Keep, "{name}");
                }
            }
            assert_eq!(counted(&java), []);

            // 2. Untouched stack with an opaque vanilla component (`minecraft:custom_name`) sends
            //    Keep/Keep when Java returns `false` without mutating it.
            host.vanilla_menu = None;
            let mut named_noop = host.stack("demo:noop_clicker", 1);
            let Tag::Compound(patch) = Tag::compound([(
                "minecraft:custom_name",
                Tag::String(JavaString::from("Bag")),
            )]) else {
                unreachable!()
            };
            named_noop.set_components(patch).expect("custom_name patch");
            host.world.inventory[4] = Some(named_noop.clone());
            let mut named_diamond = host.stack("minecraft:diamond", 2);
            let Tag::Compound(dpatch) = Tag::compound([(
                "minecraft:custom_name",
                Tag::String(JavaString::from("Gem")),
            )]) else {
                unreachable!()
            };
            named_diamond
                .set_components(dpatch)
                .expect("diamond custom_name patch");
            let click = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                40,
                0,
                4,
                true,
                Some(named_diamond),
                Some(named_noop.clone()),
            );
            let mut result = StackedOnOtherResult::default();
            let flow = noop.server_click_compat(
                &mut host,
                &click,
                &mut result,
                crate::runtime::ItemClickDirection::OtherStackedOnMe,
            );
            assert!(matches!(flow, Flow::Continue) && !result.handled);
            assert_eq!(result.clicked, ClickedStackResult::Keep);
            assert_eq!(result.carried, StackResult::Keep);
            assert_eq!(counted(&java), []);

            // 3. BUGS-3d34-round6 Bug F: player-inventory clicks (`container == 0`,
            //    `container_slot < 36`) resolve directly from the event across the crafting table
            //    and all 7 workstations even when `player.container_menu()` returns window 0
            //    (`LiftedToWindow0`, Sunrise `3d34bbe63d`), returns `None` (`MenuUnavailable`,
            //    upstream Sunrise #6694), or answers identity `Player(slot)` (`StationIdentity`).
            //    MC 26.3 javap menu layouts (`addStandardInventorySlots` after `own_slots`):
            //    - CraftingMenu: 10 own (0 result, 1..=9 grid), 10..=36 inv 9..=35, 37..=45 hb 0..=8
            //    - StonecutterMenu / EnchantmentMenu: 2 own, 2..=28 inv 9..=35, 29..=37 hb 0..=8
            //    - AnvilMenu / GrindstoneMenu / CartographyTableMenu: 3 own, 3..=29 inv 9..=35, 30..=38 hb 0..=8
            //    - SmithingMenu / LoomMenu: 4 own, 4..=30 inv 9..=35, 31..=39 hb 0..=8
            host.world.inventory[4] = Some(host.stack("minecraft:cobblestone", 1));
            host.world.inventory[5] = Some(host.stack("minecraft:shulker_box", 1));
            host.world.inventory[9] = Some(host.stack("minecraft:cobblestone", 1));
            host.world.inventory[12] = Some(host.stack("minecraft:cobblestone", 1));
            host.world.inventory[35] = Some(host.stack("minecraft:cobblestone", 1));
            host.world.inventory[0] = Some(host.stack("minecraft:shulker_box", 1));
            host.world.inventory[8] = Some(host.stack("minecraft:cobblestone", 1));

            let broken_backing_menus = [
                ("crafting_lifted", VanillaMenu::LiftedToWindow0, 10usize),
                ("crafting_unavailable", VanillaMenu::MenuUnavailable, 10),
                ("stonecutter_lifted", VanillaMenu::LiftedToWindow0, 2),
                (
                    "stonecutter_identity",
                    VanillaMenu::StationIdentity {
                        window: 10,
                        kind: "minecraft:stonecutter",
                    },
                    2,
                ),
                ("enchanting_lifted", VanillaMenu::LiftedToWindow0, 2),
                (
                    "enchanting_identity",
                    VanillaMenu::StationIdentity {
                        window: 11,
                        kind: "minecraft:enchantment",
                    },
                    2,
                ),
                ("anvil_lifted", VanillaMenu::LiftedToWindow0, 3),
                (
                    "anvil_identity",
                    VanillaMenu::StationIdentity {
                        window: 12,
                        kind: "minecraft:anvil",
                    },
                    3,
                ),
                ("grindstone_lifted", VanillaMenu::LiftedToWindow0, 3),
                (
                    "grindstone_identity",
                    VanillaMenu::StationIdentity {
                        window: 13,
                        kind: "minecraft:grindstone",
                    },
                    3,
                ),
                ("cartography_lifted", VanillaMenu::LiftedToWindow0, 3),
                (
                    "cartography_identity",
                    VanillaMenu::StationIdentity {
                        window: 14,
                        kind: "minecraft:cartography_table",
                    },
                    3,
                ),
                ("smithing_lifted", VanillaMenu::LiftedToWindow0, 4),
                (
                    "smithing_identity",
                    VanillaMenu::StationIdentity {
                        window: 15,
                        kind: "minecraft:smithing",
                    },
                    4,
                ),
                ("loom_lifted", VanillaMenu::LiftedToWindow0, 4),
                (
                    "loom_identity",
                    VanillaMenu::StationIdentity {
                        window: 16,
                        kind: "minecraft:loom",
                    },
                    4,
                ),
            ];
            for (name, menu, own_slots) in broken_backing_menus {
                host.vanilla_menu = Some(menu);
                // Check main inv 9 (`own_slots`, maps to CraftGrid in window 0 for stations),
                // main inv 12 (`own_slots + 3`, maps to armor 39 in window 0 for 2-slot stations),
                // main inv 35 (`own_slots + 26`, wraps to inv 0 in window 0 for CraftingMenu),
                // hotbar 4 (`own_slots + 31`, cobblestone -> fits=true),
                // hotbar 5 (`own_slots + 32`, shulker_box -> fits=false, distinguishes Java's
                // false from `refuse_click`'s Flow::Cancel),
                // hotbar 8 (`own_slots + 35`, maps to offhand 40 in window 0 for CraftingMenu).
                for (slot, container_slot, expected_fits) in [
                    (own_slots, 9usize, true),
                    (own_slots + 3, 12, true),
                    (own_slots + 26, 35, true),
                    (own_slots + 31, 4, true),
                    (own_slots + 32, 5, false),
                    (own_slots + 35, 8, true),
                ] {
                    let click = StackedOnOther::new(
                        Some(UUID),
                        Some(ENTITY_ID as i32),
                        slot,
                        0,
                        container_slot,
                        false,
                        Some(host.stack("demo:fitter", 1)),
                        host.world.inventory[container_slot].clone(),
                    );
                    let mut result = StackedOnOtherResult::default();
                    let flow = fitter.server_click_compat(
                        &mut host,
                        &click,
                        &mut result,
                        crate::runtime::ItemClickDirection::CarriedOnOther,
                    );
                    assert_eq!(
                        matches!(flow, Flow::Cancel),
                        expected_fits,
                        "{name} slot {slot} -> inv {container_slot} must read fits={expected_fits}"
                    );
                    assert_eq!(result.handled, expected_fits, "{name}");
                    assert_eq!(result.clicked, ClickedStackResult::Keep, "{name}");
                    assert_eq!(result.carried, StackResult::Keep, "{name}");
                }
            }
            assert_eq!(counted(&java), []);

            // 4. Non-inventory slots (a station's own input slot `container=1`, result slot
            //    `container=3`, crafting grid `container=2`) and armor/offhand (`container=0`,
            //    `container_slot` 36..=40) are declined and counted as `clicked slot rules`, even
            //    when `inventory[0]` holds the exact same stack as `click.clicked`.
            host.world.inventory[0] = Some(host.stack("minecraft:cobblestone", 1));
            let declined_cases = [
                (
                    "station input slot 0 (window 0)",
                    VanillaMenu::LiftedToWindow0,
                    0usize,
                    1usize,
                    0usize,
                ),
                (
                    "station result slot 1 (window 0)",
                    VanillaMenu::LiftedToWindow0,
                    1,
                    3,
                    0,
                ),
                (
                    "station input slot 0 (identity)",
                    VanillaMenu::StationIdentity {
                        window: 10,
                        kind: "minecraft:stonecutter",
                    },
                    0,
                    1,
                    0,
                ),
                (
                    "crafting grid slot 5 (window 0)",
                    VanillaMenu::LiftedToWindow0,
                    5,
                    2,
                    4,
                ),
                (
                    "armor helmet (inv 39)",
                    VanillaMenu::LiftedToWindow0,
                    5,
                    0,
                    39,
                ),
                ("offhand (inv 40)", VanillaMenu::LiftedToWindow0, 45, 0, 40),
            ];
            for (case, menu, slot, container, container_slot) in declined_cases {
                host.vanilla_menu = Some(menu);
                let click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    slot,
                    container,
                    container_slot,
                    false,
                    Some(host.stack("demo:fitter", 1)),
                    Some(host.stack("minecraft:cobblestone", 1)),
                );
                let mut result = StackedOnOtherResult::default();
                let flow = fitter.server_click_compat(
                    &mut host,
                    &click,
                    &mut result,
                    crate::runtime::ItemClickDirection::CarriedOnOther,
                );
                assert!(
                    matches!(flow, Flow::Continue) && !result.handled,
                    "{case}: must be declined"
                );
                assert_eq!(result.clicked, ClickedStackResult::Keep, "{case}");
                assert_eq!(result.carried, StackResult::Keep, "{case}");
            }

            // 5. Clicked stack disagrees with `inventory[container_slot]` (both when `slot_backing`
            //    agrees in InventoryMenu and when `slot_backing` is lifted/unavailable in a
            //    station): bridge refuses (`Flow::Cancel`, `handled: true`, `Keep`/`Keep`) and
            //    counts `clicked slot mismatch`.
            host.world.inventory[4] = Some(host.stack("demo:noop_clicker", 1));
            for (case, menu, slot) in [
                ("inventory mismatch", None, 40usize),
                (
                    "station lifted mismatch",
                    Some(VanillaMenu::LiftedToWindow0),
                    33,
                ),
                (
                    "station unavailable mismatch",
                    Some(VanillaMenu::MenuUnavailable),
                    33,
                ),
            ] {
                host.vanilla_menu = menu;
                let stale_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    slot,
                    0,
                    4,
                    true,
                    None,
                    Some(host.stack("minecraft:diamond", 2)),
                );
                let mut result = StackedOnOtherResult::default();
                let flow = noop.server_click_compat(
                    &mut host,
                    &stale_click,
                    &mut result,
                    crate::runtime::ItemClickDirection::OtherStackedOnMe,
                );
                assert!(
                    matches!(flow, Flow::Cancel) && result.handled,
                    "{case}: must refuse on stack mismatch"
                );
                assert_eq!(result.clicked, ClickedStackResult::Keep, "{case}");
                assert_eq!(result.carried, StackResult::Keep, "{case}");
            }
            assert_eq!(
                counted(&java),
                [
                    (
                        "bridge: item_stacked_on_other:clicked slot mismatch".to_owned(),
                        3
                    ),
                    (
                        "bridge: item_stacked_on_other:clicked slot rules".to_owned(),
                        6
                    ),
                ]
            );
        });
    });
}

/// BUGS-3d34-round6 Bug F end-to-end with the real Runes 1.3.2 jar:
/// - In Inventory (`window 0`), Chest (`minecraft:generic_9x3`), Furnace (`minecraft:furnace`),
///   Crafting Table (both fixed, Sunrise `3d34bbe63d` `LiftedToWindow0`, and upstream Sunrise
///   #6694 `MenuUnavailable`), and all 7 workstations (`Stonecutter`, `Enchanting`, `Anvil`,
///   `Grindstone`, `Cartography`, `Smithing`, `Loom`) with Sunrise's wrong `slot_backing`
///   (`LiftedToWindow0` and `StationIdentity`):
///   - left-clicking empty cursor on the pouch passes cleanly (`Flow::Continue`, `Keep`/`Keep`),
///     never touching the adjacent diamonds/wool;
///   - right-clicking `10 runes:fire_stone` onto the pouch inserts them identically to Inventory;
///   - right-clicking empty cursor onto the filled pouch takes `10 runes:fire_stone` back out and
///     clears the pouch's component patch identically to Inventory;
///   - right-clicking the carried filled pouch onto an empty inventory slot empties the stack into
///     the slot identically to Inventory (`CarriedOnOther`), all with 0 counted calls.
/// - Clicking a station's own input slot (`container = 1`) or result slot (`container = 3`) is
///   declined and counted as `clicked slot rules` (never touching `inventory[0]`).
/// - A clicked-stack mismatch (`inventory[container_slot] != click.clicked`) is refused
///   (`Flow::Cancel`, `handled: true`, `Keep`/`Keep`) and counted as `clicked slot mismatch`.
#[test]
fn real_runes_pouch_clicks_across_crafting_table_inventory_chest_and_furnace() {
    use crate::live_menu_tests::click_compat::{
        ClickCompat, ClickedStackResult, StackedOnOther, StackedOnOtherResult,
    };
    use mod_api::{Flow, StackResult};
    let Some(jar_path) = std::env::var_os("RUNES_JAR") else {
        eprintln!("RUNES_JAR is unset; real Runes pouch menu-click test skipped");
        return;
    };
    const POUCH: &str = "runes:small_rune_pouch";
    const FIRE: &str = "runes:fire_stone";
    on_a_big_stack("item-part-runes-menu-clicks", move || {
        let jar = Arc::new(NativeJar::from_path(Path::new(&jar_path)).expect("load RUNES_JAR"));
        let java = java_booted(jar);
        with_bridge(&java, &[], || {
            let mut host = MenuTestHost::new(
                &[POUCH, FIRE, "minecraft:diamond", "minecraft:white_wool"],
                &[],
            );
            host.level_random = Some(mod_api::LegacyRandomSource::new(LEVEL_RANDOM_SEED));
            let part = crate::item_parts::JavaItemPart::new(
                Arc::clone(&java.state),
                Arc::clone(&java.client),
                POUCH.to_owned(),
            );
            let empty_pouch = host.stack(POUCH, 1);

            // Capture the InventoryMenu oracle answers first, then verify every menu matches them
            // byte-for-byte (components, counts, and Keep/Set shapes) with 0 counted calls.
            // Each entry is (label, vanilla_menu, menu_slot_of_hotbar_4, menu_slot_of_inv_35).
            let menus = [
                ("inventory", None, 40usize, 35usize),
                ("chest_9x3", Some(VanillaMenu::Chest3 { window: 3 }), 58, 53),
                ("furnace", Some(VanillaMenu::Furnace { window: 4 }), 34, 29),
                (
                    "crafting_fixed",
                    Some(VanillaMenu::Crafting { window: 2 }),
                    41,
                    36,
                ),
                // Crafting table + 7 workstations reproducing Sunrise `3d34bbe63d` (`LiftedToWindow0`)
                // and `StationIdentity` (`slot_backing(slot) == Player(slot)`) plus #6694 (`None`).
                (
                    "crafting_lifted",
                    Some(VanillaMenu::LiftedToWindow0),
                    41,
                    36,
                ),
                (
                    "crafting_unavailable",
                    Some(VanillaMenu::MenuUnavailable),
                    41,
                    36,
                ),
                (
                    "stonecutter_lifted",
                    Some(VanillaMenu::LiftedToWindow0),
                    33,
                    28,
                ),
                (
                    "stonecutter_identity",
                    Some(VanillaMenu::StationIdentity {
                        window: 10,
                        kind: "minecraft:stonecutter",
                    }),
                    33,
                    28,
                ),
                (
                    "enchanting_lifted",
                    Some(VanillaMenu::LiftedToWindow0),
                    33,
                    28,
                ),
                (
                    "enchanting_identity",
                    Some(VanillaMenu::StationIdentity {
                        window: 11,
                        kind: "minecraft:enchantment",
                    }),
                    33,
                    28,
                ),
                ("anvil_lifted", Some(VanillaMenu::LiftedToWindow0), 34, 29),
                (
                    "anvil_identity",
                    Some(VanillaMenu::StationIdentity {
                        window: 12,
                        kind: "minecraft:anvil",
                    }),
                    34,
                    29,
                ),
                (
                    "grindstone_lifted",
                    Some(VanillaMenu::LiftedToWindow0),
                    34,
                    29,
                ),
                (
                    "grindstone_identity",
                    Some(VanillaMenu::StationIdentity {
                        window: 13,
                        kind: "minecraft:grindstone",
                    }),
                    34,
                    29,
                ),
                (
                    "cartography_lifted",
                    Some(VanillaMenu::LiftedToWindow0),
                    34,
                    29,
                ),
                (
                    "cartography_identity",
                    Some(VanillaMenu::StationIdentity {
                        window: 14,
                        kind: "minecraft:cartography_table",
                    }),
                    34,
                    29,
                ),
                (
                    "smithing_lifted",
                    Some(VanillaMenu::LiftedToWindow0),
                    35,
                    30,
                ),
                (
                    "smithing_identity",
                    Some(VanillaMenu::StationIdentity {
                        window: 15,
                        kind: "minecraft:smithing",
                    }),
                    35,
                    30,
                ),
                ("loom_lifted", Some(VanillaMenu::LiftedToWindow0), 35, 30),
                (
                    "loom_identity",
                    Some(VanillaMenu::StationIdentity {
                        window: 16,
                        kind: "minecraft:loom",
                    }),
                    35,
                    30,
                ),
            ];
            let mut oracle_filled_pouch: Option<ItemStack> = None;
            for (name, menu, hb4_slot, inv35_slot) in menus {
                host.vanilla_menu = menu;
                host.world.inventory[0] = Some(host.stack("minecraft:white_wool", 61));
                host.world.inventory[4] = Some(empty_pouch.clone());
                host.world.inventory[5] = Some(host.stack("minecraft:diamond", 2));
                host.world.inventory[35] = None;

                // 1. Left-click empty cursor on the pouch at hotbar 4: Java returns false, nothing
                //    changes -> Keep/Keep.
                let left_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    hb4_slot,
                    0,
                    4,
                    true,
                    None,
                    Some(empty_pouch.clone()),
                );
                let mut left_result = StackedOnOtherResult::default();
                let left_flow = part.server_click_compat(
                    &mut host,
                    &left_click,
                    &mut left_result,
                    crate::runtime::ItemClickDirection::OtherStackedOnMe,
                );
                assert!(
                    matches!(left_flow, Flow::Continue) && !left_result.handled,
                    "{name}: left click on empty pouch should pass to vanilla pickup"
                );
                assert_eq!(left_result.clicked, ClickedStackResult::Keep, "{name}");
                assert_eq!(left_result.carried, StackResult::Keep, "{name}");

                // 2. Right-click 10 fire stones onto the pouch at hotbar 4: inserted into pouch.
                let right_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    hb4_slot,
                    0,
                    4,
                    false,
                    Some(host.stack(FIRE, 10)),
                    Some(empty_pouch.clone()),
                );
                let mut right_result = StackedOnOtherResult::default();
                let right_flow = part.server_click_compat(
                    &mut host,
                    &right_click,
                    &mut right_result,
                    crate::runtime::ItemClickDirection::OtherStackedOnMe,
                );
                assert!(
                    matches!(right_flow, Flow::Cancel) && right_result.handled,
                    "{name}: right-click inserting fire stones into pouch should succeed"
                );
                assert_eq!(right_result.carried, StackResult::Set(None), "{name}");
                let ClickedStackResult::Set(Some(filled_pouch)) = right_result.clicked else {
                    panic!(
                        "{name}: expected updated pouch stack, got {:?}",
                        right_result.clicked
                    );
                };
                assert_eq!(host.text(&Some(filled_pouch.clone())), format!("1 {POUCH}"));
                assert!(
                    filled_pouch.components().is_some(),
                    "{name}: pouch must carry bundleapi:custom_bundle_contents"
                );
                match &oracle_filled_pouch {
                    None => oracle_filled_pouch = Some(filled_pouch.clone()),
                    Some(expected) => assert_eq!(
                        &filled_pouch, expected,
                        "{name}: inserted pouch must match InventoryMenu exactly"
                    ),
                }

                // 3. Right-click empty cursor onto the filled pouch at hotbar 4: takes 10 fire
                //    stones onto the cursor and empties the pouch (`OtherStackedOnMe`).
                host.world.inventory[4] = Some(filled_pouch.clone());
                let take_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    hb4_slot,
                    0,
                    4,
                    false,
                    None,
                    Some(filled_pouch.clone()),
                );
                let mut take_result = StackedOnOtherResult::default();
                let take_flow = part.server_click_compat(
                    &mut host,
                    &take_click,
                    &mut take_result,
                    crate::runtime::ItemClickDirection::OtherStackedOnMe,
                );
                assert!(
                    matches!(take_flow, Flow::Cancel) && take_result.handled,
                    "{name}: right-click taking from filled pouch should succeed"
                );
                assert_eq!(
                    take_result.carried,
                    StackResult::Set(Some(host.stack(FIRE, 10))),
                    "{name}"
                );
                assert_eq!(
                    take_result.clicked,
                    ClickedStackResult::Set(Some(empty_pouch.clone())),
                    "{name}"
                );

                // 4. Right-click carried filled pouch onto empty main inventory slot 35: takes
                //    10 fire stones into slot 35 (`CarriedOnOther`, where CraftingMenu slot 36
                //    would wrap to inv 0's 61 wool under window-0 backing!).
                let unload_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    inv35_slot,
                    0,
                    35,
                    false,
                    Some(filled_pouch.clone()),
                    None,
                );
                let mut unload_result = StackedOnOtherResult::default();
                let unload_flow = part.server_click_compat(
                    &mut host,
                    &unload_click,
                    &mut unload_result,
                    crate::runtime::ItemClickDirection::CarriedOnOther,
                );
                assert!(
                    matches!(unload_flow, Flow::Cancel) && unload_result.handled,
                    "{name}: right-click unloading carried pouch into inv 35 should succeed"
                );
                assert_eq!(
                    unload_result.carried,
                    StackResult::Set(Some(empty_pouch.clone())),
                    "{name}"
                );
                assert_eq!(
                    unload_result.clicked,
                    ClickedStackResult::Set(Some(host.stack(FIRE, 10))),
                    "{name}"
                );
            }
            assert_eq!(counted(&java), runes_declared());

            // 5. Clicking a station's own input slot (`container = 1`) or result slot
            //    (`container = 3`) is declined and counted (`clicked slot rules`), never touching
            //    `inventory[0]` even when `inventory[0]` holds the same stack.
            let filled_pouch = oracle_filled_pouch.expect("inventory oracle ran");
            host.world.inventory[0] = Some(empty_pouch.clone());
            for (case, menu, slot, container) in [
                (
                    "stonecutter input 0",
                    VanillaMenu::LiftedToWindow0,
                    0usize,
                    1usize,
                ),
                ("stonecutter result 1", VanillaMenu::LiftedToWindow0, 1, 3),
                (
                    "anvil input 0 (identity)",
                    VanillaMenu::StationIdentity {
                        window: 12,
                        kind: "minecraft:anvil",
                    },
                    0,
                    1,
                ),
                ("crafting result 0", VanillaMenu::LiftedToWindow0, 0, 3),
            ] {
                host.vanilla_menu = Some(menu);
                let click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    slot,
                    container,
                    0,
                    false,
                    Some(host.stack(FIRE, 10)),
                    Some(empty_pouch.clone()),
                );
                let mut result = StackedOnOtherResult::default();
                let flow = part.server_click_compat(
                    &mut host,
                    &click,
                    &mut result,
                    crate::runtime::ItemClickDirection::OtherStackedOnMe,
                );
                assert!(
                    matches!(flow, Flow::Continue) && !result.handled,
                    "{case}: station's own slot must be declined"
                );
                assert_eq!(result.clicked, ClickedStackResult::Keep, "{case}");
                assert_eq!(result.carried, StackResult::Keep, "{case}");
            }

            // 6. Clicked-stack mismatch in a station is refused and counted.
            host.vanilla_menu = Some(VanillaMenu::LiftedToWindow0);
            host.world.inventory[4] = Some(empty_pouch.clone());
            let mismatch = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                33,
                0,
                4,
                false,
                None,
                Some(filled_pouch),
            );
            let mut result = StackedOnOtherResult::default();
            let flow = part.server_click_compat(
                &mut host,
                &mismatch,
                &mut result,
                crate::runtime::ItemClickDirection::OtherStackedOnMe,
            );
            assert!(
                matches!(flow, Flow::Cancel) && result.handled,
                "clicked-stack mismatch must be refused"
            );
            assert_eq!(result.clicked, ClickedStackResult::Keep);
            assert_eq!(result.carried, StackResult::Keep);
            assert_eq!(
                counted(&java),
                [
                    (
                        "bridge: item_stacked_on_other:clicked slot mismatch".to_owned(),
                        1
                    ),
                    (
                        "bridge: item_stacked_on_other:clicked slot rules".to_owned(),
                        4
                    ),
                    (RUNES_DESCRIPTION.to_owned(), 1),
                ]
            );
        });
    });
}

/// Client-side prediction for `ItemPart::item_stacked_on_other` (upstream Sunrise #6835, where
/// `MenuRef::slot_holds` and `slot_gives` answer on the client while `slot_backing` stays
/// server-only).
///
/// Exercises:
/// 1. `demo:side_probe`: `player.level().isClientSide() == true` and `getServer() == null` on
///    `HostSide::Client`, versus `false` on `HostSide::Server`.
/// 2. `demo:fitter` and `demo:client_pouch` (`CarriedOnOther` with `Take(1)`, `OtherStackedOnMe`
///    with `Set(Some)` and `Set(None)`) across Inventory, Chest, Furnace, Crafting Table, and all
///    7 workstations under `ClientWithSlotRules` (`slot_backing == None`), verifying exact parity
///    with the server and 0 counted calls.
/// 3. Refusal/decline gates: armour (`36..=39`), offhand (`40`), station/crafting/chest own slots
///    (`container != 0`), non-vanilla mod menu (`VanillaMenu::CustomMod`), and restricted slot
///    rules (`gives = false` or `holds = 1`) all decline with `Flow::Continue` and count
///    `item_stacked_on_other:clicked slot rules`.
/// 4. Unavailable-rules fallbacks: pre-#6835 Sunrise (`ClientWithoutSlotRules`, `slot_holds`/
///    `slot_gives == None`) and missing container menu (`VanillaMenu::MenuUnavailable`) decline
///    with `Flow::Continue` and count `item_stacked_on_other:client prediction`.
/// 5. Clicked-stack mismatch (`inventory[container_slot] != click.clicked`) refuses
///    (`Flow::Cancel`, `handled: true`, `Keep`/`Keep`) and counts
///    `item_stacked_on_other:clicked slot mismatch`, matching the server.
/// 6. Genuine throwing override (`demo:thrower`) refuses and counts
///    `item_stacked_on_other:failed`.
/// 7. Sound-playing overrides (`demo:sound_clicker`, both constant-pitch `playSound` and
///    `level.getRandom().nextFloat() + playSound`): Sunrise has no client `ClientLevel.random`
///    lend and no seeded `play_local_sound`, so both count honestly, play no mis-seeded local
///    sound, and fall back to `Flow::Continue` without recording a failure.
#[test]
fn client_click_prediction_covers_all_vanilla_menus_refusals_and_fallbacks() {
    use crate::live_menu_tests::click_compat::{
        ClickedStackResult, StackedOnOther, StackedOnOtherResult,
    };
    use mod_api::{Flow, StackResult, StackedOnOtherDirection};
    struct ItemPartBridge {
        java: Arc<HorizonJava>,
        items: &'static [&'static str],
    }
    #[mod_api::__subscriptions]
    impl Hooks for ItemPartBridge {
        fn register(&self, registrar: &mut dyn Registrar, _context: &RegistrationContext) {
            for item in self.items {
                let key = registrar.item_key(item);
                registrar.item_part(
                    key,
                    crate::item_parts::JavaItemPart::new(
                        Arc::clone(&self.java.state),
                        Arc::clone(&self.java.client),
                        (*item).to_owned(),
                    ),
                );
            }
        }
    }
    const ITEMS: &[&str] = &[
        "demo:fitter",
        "demo:side_probe",
        "demo:client_pouch",
        "demo:thrower",
        "demo:sound_clicker",
    ];
    on_a_big_stack("item-part-client-prediction", || {
        let jar = Arc::new(
            NativeJar::from_bytes(&javac_jar(&[ITEM_PART_SOURCES], "demo.ItemProbe"))
                .expect("load the fixture jar"),
        );
        let java = java_with(Arc::clone(&jar));
        attach_client_jar(&java, jar, false);
        let mods: mod_api::Mods = vec![ModEntry::new(
            "horizon_java",
            Box::new(ItemPartBridge {
                java: Arc::clone(&java),
                items: ITEMS,
            }),
        )]
        .into();
        mod_api::testing::with_mods(mods.clone(), || {
            mod_api::__private::part_tests::install_parts_fixture(&mods)
                .expect("install item parts");
            let mut host = MenuTestHost::new(
                &[
                    "demo:fitter",
                    "demo:side_probe",
                    "demo:client_pouch",
                    "demo:thrower",
                    "demo:sound_clicker",
                    "minecraft:cobblestone",
                    "minecraft:shulker_box",
                    "minecraft:diamond",
                ],
                &[],
            );
            let dispatch = |host: &mut MenuTestHost,
                            client: bool,
                            part_key: &str,
                            direction: StackedOnOtherDirection,
                            click: StackedOnOther| {
                let side = if client {
                    HostSide::Client(host)
                } else {
                    HostSide::Server(host)
                };
                let mut canceled = false;
                let result: StackedOnOtherResult = click.run(direction, |v7| {
                    mod_api::dispatch_item_stacked_on_other_part(side, part_key, v7, &mut canceled);
                    if canceled {
                        Flow::Cancel
                    } else {
                        Flow::Continue
                    }
                });
                let flow = if result.handled {
                    Flow::Cancel
                } else {
                    Flow::Continue
                };
                (flow, result)
            };

            // 1. Side check: `demo:side_probe` sees `ClientLevel` on client and `ServerLevel` on server.
            host.world.inventory[4] = Some(host.stack("minecraft:cobblestone", 1));
            let probe_click = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                40,
                0,
                4,
                false,
                Some(host.stack("demo:side_probe", 1)),
                host.world.inventory[4].clone(),
            );
            host.client_slot_rules = ClientSlotRulesMode::ServerDefault;
            let (server_flow, server_res) = dispatch(
                &mut host,
                false,
                "demo:side_probe",
                StackedOnOtherDirection::CarriedOnOther,
                probe_click.clone(),
            );
            assert!(matches!(server_flow, Flow::Continue) && !server_res.handled);
            host.client_slot_rules = ClientSlotRulesMode::ClientWithSlotRules;
            let (client_flow, client_res) = dispatch(
                &mut host,
                true,
                "demo:side_probe",
                StackedOnOtherDirection::CarriedOnOther,
                probe_click,
            );
            assert!(matches!(client_flow, Flow::Cancel) && client_res.handled);
            assert_eq!(counted(&java), []);
            assert_eq!(client_counted(&java), []);

            // 2. Inventory, Chest, Furnace, Crafting Table, and all 7 workstations under #6835
            //    client rules (`slot_backing == None`, `slot_gives` / `slot_holds` answering):
            //    verify both `CarriedOnOther` (`Take(1)`) and `OtherStackedOnMe` (`Set(Some)` and
            //    `Set(None)`), plus exact parity with server_click and 0 counted calls.
            let menus = [
                ("inventory", None, 9usize, 36usize),
                ("chest_9x3", Some(VanillaMenu::Chest3 { window: 3 }), 27, 54),
                ("furnace", Some(VanillaMenu::Furnace { window: 4 }), 3, 30),
                (
                    "crafting",
                    Some(VanillaMenu::Crafting { window: 2 }),
                    10,
                    37,
                ),
                (
                    "stonecutter",
                    Some(VanillaMenu::Station {
                        window: 10,
                        kind: "minecraft:stonecutter",
                        own_slots: 2,
                    }),
                    2,
                    29,
                ),
                (
                    "enchantment",
                    Some(VanillaMenu::Station {
                        window: 11,
                        kind: "minecraft:enchantment",
                        own_slots: 2,
                    }),
                    2,
                    29,
                ),
                (
                    "anvil",
                    Some(VanillaMenu::Station {
                        window: 12,
                        kind: "minecraft:anvil",
                        own_slots: 3,
                    }),
                    3,
                    30,
                ),
                (
                    "grindstone",
                    Some(VanillaMenu::Station {
                        window: 13,
                        kind: "minecraft:grindstone",
                        own_slots: 3,
                    }),
                    3,
                    30,
                ),
                (
                    "cartography_table",
                    Some(VanillaMenu::Station {
                        window: 14,
                        kind: "minecraft:cartography_table",
                        own_slots: 3,
                    }),
                    3,
                    30,
                ),
                (
                    "smithing",
                    Some(VanillaMenu::Station {
                        window: 15,
                        kind: "minecraft:smithing",
                        own_slots: 4,
                    }),
                    4,
                    31,
                ),
                (
                    "loom",
                    Some(VanillaMenu::Station {
                        window: 16,
                        kind: "minecraft:loom",
                        own_slots: 4,
                    }),
                    4,
                    31,
                ),
            ];
            for (name, menu, main_start, hotbar_start) in menus {
                host.vanilla_menu = menu;
                // Hotbar 4 = cobblestone x5 (`Take(1)`), Hotbar 5 = shulker_box x1 (refused by item),
                // Main inv 9 = client_pouch x1 (`OtherStackedOnMe` `Set(Some)` and `Set(None)`).
                host.world.inventory[4] = Some(host.stack("minecraft:cobblestone", 5));
                host.world.inventory[5] = Some(host.stack("minecraft:shulker_box", 1));
                host.world.inventory[9] = Some(host.stack("demo:client_pouch", 1));

                let take_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    hotbar_start + 4,
                    0,
                    4,
                    false,
                    Some(host.stack("demo:client_pouch", 1)),
                    host.world.inventory[4].clone(),
                );
                host.client_slot_rules = ClientSlotRulesMode::ServerDefault;
                let (s_flow, s_res) = dispatch(
                    &mut host,
                    false,
                    "demo:client_pouch",
                    StackedOnOtherDirection::CarriedOnOther,
                    take_click.clone(),
                );
                host.client_slot_rules = ClientSlotRulesMode::ClientWithSlotRules;
                let (c_flow, c_res) = dispatch(
                    &mut host,
                    true,
                    "demo:client_pouch",
                    StackedOnOtherDirection::CarriedOnOther,
                    take_click,
                );
                assert!(matches!(c_flow, Flow::Cancel) && c_res.handled, "{name}");
                assert_eq!(c_res.clicked, ClickedStackResult::Take(1), "{name}");
                assert_eq!(c_res.carried, StackResult::Keep, "{name}");
                assert_eq!(
                    (matches!(c_flow, Flow::Cancel), c_res),
                    (matches!(s_flow, Flow::Cancel), s_res),
                    "{name}: client Take(1) must match server"
                );

                // Shulker box at hotbar 5: Java returns `false` -> Flow::Continue, Keep/Keep.
                let shulker_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    hotbar_start + 5,
                    0,
                    5,
                    false,
                    Some(host.stack("demo:client_pouch", 1)),
                    host.world.inventory[5].clone(),
                );
                let (c_flow, c_res) = dispatch(
                    &mut host,
                    true,
                    "demo:client_pouch",
                    StackedOnOtherDirection::CarriedOnOther,
                    shulker_click,
                );
                assert!(matches!(c_flow, Flow::Continue) && !c_res.handled, "{name}");
                assert_eq!(c_res.clicked, ClickedStackResult::Keep, "{name}");
                assert_eq!(c_res.carried, StackResult::Keep, "{name}");

                // `OtherStackedOnMe` on main inv 9 with 3 diamonds -> cursor shrinks to 2 diamonds.
                let partial_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    main_start,
                    0,
                    9,
                    false,
                    Some(host.stack("minecraft:diamond", 3)),
                    host.world.inventory[9].clone(),
                );
                let (c_flow, c_res) = dispatch(
                    &mut host,
                    true,
                    "demo:client_pouch",
                    StackedOnOtherDirection::OtherStackedOnMe,
                    partial_click,
                );
                assert!(matches!(c_flow, Flow::Cancel) && c_res.handled, "{name}");
                assert_eq!(
                    c_res.carried,
                    StackResult::Set(Some(host.stack("minecraft:diamond", 2))),
                    "{name}"
                );
                assert_eq!(c_res.clicked, ClickedStackResult::Keep, "{name}");

                // `OtherStackedOnMe` with 1 diamond -> cursor becomes empty (`Set(None)`).
                let empty_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    main_start,
                    0,
                    9,
                    false,
                    Some(host.stack("minecraft:diamond", 1)),
                    host.world.inventory[9].clone(),
                );
                let (c_flow, c_res) = dispatch(
                    &mut host,
                    true,
                    "demo:client_pouch",
                    StackedOnOtherDirection::OtherStackedOnMe,
                    empty_click,
                );
                assert!(matches!(c_flow, Flow::Cancel) && c_res.handled, "{name}");
                assert_eq!(c_res.carried, StackResult::Set(None), "{name}");
                assert_eq!(c_res.clicked, ClickedStackResult::Keep, "{name}");
            }
            assert_eq!(counted(&java), []);
            assert_eq!(client_counted(&java), []);

            // 3. Refusal/decline gates -> `Flow::Continue`, `!handled`, counted as
            //    `item_stacked_on_other:clicked slot rules`.
            host.client_slot_rules = ClientSlotRulesMode::ClientWithSlotRules;
            host.world.inventory[0] = Some(host.stack("minecraft:cobblestone", 1));
            host.world.inventory[4] = Some(host.stack("minecraft:cobblestone", 1));
            let slot_rule_declines = [
                ("armor helmet (inv 39)", None, 5usize, 0usize, 39usize),
                ("armor boots (inv 36)", None, 8, 0, 36),
                ("offhand (inv 40)", None, 45, 0, 40),
                (
                    "chest slot 0",
                    Some(VanillaMenu::Chest3 { window: 3 }),
                    0,
                    1,
                    0,
                ),
                (
                    "crafting result 0",
                    Some(VanillaMenu::Crafting { window: 2 }),
                    0,
                    3,
                    0,
                ),
                (
                    "stonecutter input 0",
                    Some(VanillaMenu::Station {
                        window: 10,
                        kind: "minecraft:stonecutter",
                        own_slots: 2,
                    }),
                    0,
                    1,
                    0,
                ),
                (
                    "non-vanilla mod menu",
                    Some(VanillaMenu::CustomMod {
                        window: 20,
                        kind: "demo:bench",
                    }),
                    34,
                    0,
                    4,
                ),
            ];
            for (case, menu, slot, container, container_slot) in slot_rule_declines {
                host.vanilla_menu = menu;
                let click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    slot,
                    container,
                    container_slot,
                    false,
                    Some(host.stack("demo:fitter", 1)),
                    Some(host.stack("minecraft:cobblestone", 1)),
                );
                let (flow, res) = dispatch(
                    &mut host,
                    true,
                    "demo:fitter",
                    StackedOnOtherDirection::CarriedOnOther,
                    click,
                );
                assert!(
                    matches!(flow, Flow::Continue) && !res.handled,
                    "{case}: must be declined"
                );
                assert_eq!(res.clicked, ClickedStackResult::Keep, "{case}");
                assert_eq!(res.carried, StackResult::Keep, "{case}");
            }
            // Restricted slot rules (`gives = false`, then `holds = 1` on stackable cobblestone).
            host.vanilla_menu = None;
            for (case, mode) in [
                (
                    "slot_gives false",
                    ClientSlotRulesMode::ClientRestricted {
                        gives: false,
                        holds: 64,
                    },
                ),
                (
                    "slot_holds restricted to 1",
                    ClientSlotRulesMode::ClientRestricted {
                        gives: true,
                        holds: 1,
                    },
                ),
            ] {
                host.client_slot_rules = mode;
                let click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    40,
                    0,
                    4,
                    false,
                    Some(host.stack("demo:fitter", 1)),
                    host.world.inventory[4].clone(),
                );
                let (flow, res) = dispatch(
                    &mut host,
                    true,
                    "demo:fitter",
                    StackedOnOtherDirection::CarriedOnOther,
                    click,
                );
                assert!(
                    matches!(flow, Flow::Continue) && !res.handled,
                    "{case}: must be declined"
                );
            }

            // 4. Unavailable-rules fallbacks (pre-#6835 `ClientWithoutSlotRules` and
            //    `MenuUnavailable`) -> `Flow::Continue`, counted as `client prediction`.
            for (case, menu, mode) in [
                (
                    "pre-#6835 slot rules None",
                    None,
                    ClientSlotRulesMode::ClientWithoutSlotRules,
                ),
                (
                    "container_menu None",
                    Some(VanillaMenu::MenuUnavailable),
                    ClientSlotRulesMode::ClientWithSlotRules,
                ),
            ] {
                host.vanilla_menu = menu;
                host.client_slot_rules = mode;
                let click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    40,
                    0,
                    4,
                    false,
                    Some(host.stack("demo:fitter", 1)),
                    host.world.inventory[4].clone(),
                );
                let (flow, res) = dispatch(
                    &mut host,
                    true,
                    "demo:fitter",
                    StackedOnOtherDirection::CarriedOnOther,
                    click,
                );
                assert!(
                    matches!(flow, Flow::Continue) && !res.handled,
                    "{case}: must fall back to vanilla prediction"
                );
            }

            // 5. Clicked-stack mismatch -> refused (`Flow::Cancel`, `handled: true`, Keep/Keep),
            //    counted as `clicked slot mismatch`.
            host.vanilla_menu = None;
            host.client_slot_rules = ClientSlotRulesMode::ClientWithSlotRules;
            let mismatch_click = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                40,
                0,
                4,
                false,
                Some(host.stack("demo:fitter", 1)),
                Some(host.stack("minecraft:diamond", 2)),
            );
            let (flow, res) = dispatch(
                &mut host,
                true,
                "demo:fitter",
                StackedOnOtherDirection::CarriedOnOther,
                mismatch_click,
            );
            assert!(matches!(flow, Flow::Cancel) && res.handled);
            assert_eq!(res.clicked, ClickedStackResult::Keep);
            assert_eq!(res.carried, StackResult::Keep);

            // 6. Genuine throwing override (`demo:thrower`) -> refused (`Flow::Cancel`, `handled`),
            //    counted as `item_stacked_on_other:failed`.
            let throw_click = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                40,
                0,
                4,
                false,
                Some(host.stack("demo:thrower", 1)),
                host.world.inventory[4].clone(),
            );
            let (flow, res) = dispatch(
                &mut host,
                true,
                "demo:thrower",
                StackedOnOtherDirection::CarriedOnOther,
                throw_click,
            );
            assert!(matches!(flow, Flow::Cancel) && res.handled);
            assert_eq!(res.clicked, ClickedStackResult::Keep);
            assert_eq!(res.carried, StackResult::Keep);

            // 7. Sound-playing override (`demo:sound_clicker`):
            //    - Primary (constant-pitch `playSound`): `ClientLevel.random` is unseeded on the
            //      client, so `LocalPlayer.playSound` counts and falls back to `Flow::Continue`
            //      with no mis-seeded local sound played.
            //    - Secondary (`level.getRandom().nextFloat() + playSound`, as `BundleItem` and
            //      Runes `CustomBundleItem` do): `Level#getRandom()` counts and returns null,
            //      causing an NPE after a counted host call; client prediction falls back cleanly
            //      to `Flow::Continue` without recording `item_stacked_on_other:failed`.
            for (label, primary) in [
                ("constant-pitch sound", true),
                ("random-pitch sound", false),
            ] {
                let sound_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    40,
                    0,
                    4,
                    primary,
                    Some(host.stack("demo:sound_clicker", 1)),
                    host.world.inventory[4].clone(),
                );
                let (flow, res) = dispatch(
                    &mut host,
                    true,
                    "demo:sound_clicker",
                    StackedOnOtherDirection::CarriedOnOther,
                    sound_click,
                );
                assert!(
                    matches!(flow, Flow::Continue) && !res.handled,
                    "{label}: must fall back cleanly to vanilla prediction"
                );
                assert_eq!(res.clicked, ClickedStackResult::Keep, "{label}");
                assert_eq!(res.carried, StackResult::Keep, "{label}");
            }
            assert!(
                host.local_sounds.borrow().is_empty(),
                "no mis-seeded local sound may be played without ClientLevel.random / seeded play_local_sound"
            );

            let counts = client_counted(&java);
            assert!(
                counts.contains(&(
                    "bridge: item_stacked_on_other:clicked slot rules".to_owned(),
                    9
                )),
                "{counts:?}"
            );
            assert!(
                counts.contains(&(
                    "bridge: item_stacked_on_other:client prediction".to_owned(),
                    2
                )),
                "{counts:?}"
            );
            assert!(
                counts.contains(&(
                    "bridge: item_stacked_on_other:clicked slot mismatch".to_owned(),
                    1
                )),
                "{counts:?}"
            );
            assert!(
                counts.contains(&("bridge: item_stacked_on_other:failed".to_owned(), 1)),
                "only demo:thrower should record failed, not sound_clicker's counted-call NPE: {counts:?}"
            );
            assert!(
                counts
                    .iter()
                    .any(|(name, _)| name.contains("Level#getRandom")),
                "random-pitch sound click must count Level#getRandom(): {counts:?}"
            );
        });
    });
}

/// Real Runes 1.3.2 jar client-side click prediction across Inventory, Chest, Furnace, Crafting
/// Table, and all 7 workstations under upstream Sunrise #6835's client slot-rule model
/// (`slot_backing == None`, `slot_holds`/`slot_gives` answering):
/// - Deterministic paths that do not call `level.getRandom()` (left-click on pouch, right-click
///   non-rune cobblestone onto pouch, right-click carried pouch onto cobblestone or shulker box,
///   right-click empty cursor onto empty pouch) predict identically to the server with 0 counted
///   calls, preventing vanilla swap flicker.
/// - Insert/remove paths (`10 runes:fire_stone` into pouch, empty cursor taking from filled
///   pouch) call `CustomBundleItem.playInsertSound` / `playRemoveOneSound`, which draw
///   `entity.level().getRandom().nextFloat()` before mutating the stack; because Sunrise does not
///   lend `ClientLevel.random` on the client (and `play_local_sound` is unseeded), client
///   prediction counts `Level#getRandom()`, plays no mis-seeded local sound, and falls back
///   cleanly to `Flow::Continue` without recording `item_stacked_on_other:failed` (Bug E).
/// - Armor/offhand, station own slots, clicked-stack mismatch, and pre-#6835 `slot_rules == None`
///   behave identically to the javac suite.
#[test]
fn real_runes_pouch_client_click_prediction_across_all_menus() {
    use crate::live_menu_tests::click_compat::{
        ClickCompat, ClickedStackResult, StackedOnOther, StackedOnOtherResult,
    };
    use mod_api::{Flow, JavaString, StackResult, Tag};
    let Some(jar_path) = std::env::var_os("RUNES_JAR") else {
        eprintln!("RUNES_JAR is unset; real Runes pouch client prediction test skipped");
        return;
    };
    const POUCH: &str = "runes:small_rune_pouch";
    const FIRE: &str = "runes:fire_stone";
    on_a_big_stack("item-part-runes-client-prediction", move || {
        let jar = Arc::new(NativeJar::from_path(Path::new(&jar_path)).expect("load RUNES_JAR"));
        let java = java_booted(Arc::clone(&jar));
        attach_client_jar(&java, jar, true);
        with_bridge(&java, &[], || {
            let mut host = MenuTestHost::new(
                &[
                    POUCH,
                    FIRE,
                    "minecraft:cobblestone",
                    "minecraft:shulker_box",
                ],
                &[],
            );
            host.level_random = Some(mod_api::LegacyRandomSource::new(LEVEL_RANDOM_SEED));
            let part = crate::item_parts::JavaItemPart::new(
                Arc::clone(&java.state),
                Arc::clone(&java.client),
                POUCH.to_owned(),
            );
            let empty_pouch = host.stack(POUCH, 1);

            let menus = [
                ("inventory", None, 40usize),
                ("chest_9x3", Some(VanillaMenu::Chest3 { window: 3 }), 58),
                ("furnace", Some(VanillaMenu::Furnace { window: 4 }), 34),
                ("crafting", Some(VanillaMenu::Crafting { window: 2 }), 41),
                (
                    "stonecutter",
                    Some(VanillaMenu::Station {
                        window: 10,
                        kind: "minecraft:stonecutter",
                        own_slots: 2,
                    }),
                    33,
                ),
                (
                    "enchantment",
                    Some(VanillaMenu::Station {
                        window: 11,
                        kind: "minecraft:enchantment",
                        own_slots: 2,
                    }),
                    33,
                ),
                (
                    "anvil",
                    Some(VanillaMenu::Station {
                        window: 12,
                        kind: "minecraft:anvil",
                        own_slots: 3,
                    }),
                    34,
                ),
                (
                    "grindstone",
                    Some(VanillaMenu::Station {
                        window: 13,
                        kind: "minecraft:grindstone",
                        own_slots: 3,
                    }),
                    34,
                ),
                (
                    "cartography_table",
                    Some(VanillaMenu::Station {
                        window: 14,
                        kind: "minecraft:cartography_table",
                        own_slots: 3,
                    }),
                    34,
                ),
                (
                    "smithing",
                    Some(VanillaMenu::Station {
                        window: 15,
                        kind: "minecraft:smithing",
                        own_slots: 4,
                    }),
                    35,
                ),
                (
                    "loom",
                    Some(VanillaMenu::Station {
                        window: 16,
                        kind: "minecraft:loom",
                        own_slots: 4,
                    }),
                    35,
                ),
            ];

            for (name, menu, hb4_slot) in menus {
                host.vanilla_menu = menu;
                host.client_slot_rules = ClientSlotRulesMode::ClientWithSlotRules;
                host.world.inventory[4] = Some(empty_pouch.clone());
                host.world.inventory[5] = Some(host.stack("minecraft:cobblestone", 1));
                host.world.inventory[6] = Some(host.stack("minecraft:shulker_box", 1));

                // 1. Left-click empty cursor on pouch -> Flow::Continue, !handled, Keep/Keep.
                let left_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    hb4_slot,
                    0,
                    4,
                    true,
                    None,
                    Some(empty_pouch.clone()),
                );
                let mut res = StackedOnOtherResult::default();
                let flow = part.client_click_compat(
                    &mut host,
                    &left_click,
                    &mut res,
                    crate::runtime::ItemClickDirection::OtherStackedOnMe,
                );
                assert!(matches!(flow, Flow::Continue) && !res.handled, "{name}");
                assert_eq!(res.clicked, ClickedStackResult::Keep, "{name}");
                assert_eq!(res.carried, StackResult::Keep, "{name}");

                // 2. Right-click non-rune cobblestone onto pouch -> CustomBundleItem returns true
                //    (rejecting non-rune without swapping), handled, Keep/Keep, 0 counted calls.
                let non_rune_click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    hb4_slot,
                    0,
                    4,
                    false,
                    Some(host.stack("minecraft:cobblestone", 4)),
                    Some(empty_pouch.clone()),
                );
                let mut res = StackedOnOtherResult::default();
                let flow = part.client_click_compat(
                    &mut host,
                    &non_rune_click,
                    &mut res,
                    crate::runtime::ItemClickDirection::OtherStackedOnMe,
                );
                assert!(matches!(flow, Flow::Cancel) && res.handled, "{name}");
                assert_eq!(res.clicked, ClickedStackResult::Keep, "{name}");
                assert_eq!(res.carried, StackResult::Keep, "{name}");

                // 3. Right-click empty cursor onto empty pouch -> CustomBundleItem returns true,
                //    handled, Keep/Keep, 0 counted calls (no vanilla half-stack pickup flicker).
                let empty_on_empty = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    hb4_slot,
                    0,
                    4,
                    false,
                    None,
                    Some(empty_pouch.clone()),
                );
                let mut res = StackedOnOtherResult::default();
                let flow = part.client_click_compat(
                    &mut host,
                    &empty_on_empty,
                    &mut res,
                    crate::runtime::ItemClickDirection::OtherStackedOnMe,
                );
                assert!(matches!(flow, Flow::Cancel) && res.handled, "{name}");
                assert_eq!(res.clicked, ClickedStackResult::Keep, "{name}");
                assert_eq!(res.carried, StackResult::Keep, "{name}");

                // 4. Right-click carried pouch onto cobblestone (hb 5) & shulker_box (hb 6) ->
                //    CustomBundleItem rejects both with `true` and Keep/Keep, 0 counted calls.
                for (offset, inv_slot) in [(1usize, 5usize), (2, 6)] {
                    let carried_click = StackedOnOther::new(
                        Some(UUID),
                        Some(ENTITY_ID as i32),
                        hb4_slot + offset,
                        0,
                        inv_slot,
                        false,
                        Some(empty_pouch.clone()),
                        host.world.inventory[inv_slot].clone(),
                    );
                    let mut res = StackedOnOtherResult::default();
                    let flow = part.client_click_compat(
                        &mut host,
                        &carried_click,
                        &mut res,
                        crate::runtime::ItemClickDirection::CarriedOnOther,
                    );
                    assert!(matches!(flow, Flow::Cancel) && res.handled, "{name}");
                    assert_eq!(res.clicked, ClickedStackResult::Keep, "{name}");
                    assert_eq!(res.carried, StackResult::Keep, "{name}");
                }
            }
            assert_eq!(client_counted(&java), runes_declared());

            // 5. Bug E check: inserting 10 fire stones and removing them from a filled pouch both
            //    call `playInsertSound` / `playRemoveOneSound` -> `level.getRandom().nextFloat()`.
            //    Because Sunrise has no client `ClientLevel.random` lend (and no seeded
            //    `play_local_sound`), both count `Level#getRandom()`, play no mis-seeded local
            //    sound, and fall back to `Flow::Continue` without recording `failed`.
            host.vanilla_menu = None;
            host.client_slot_rules = ClientSlotRulesMode::ClientWithSlotRules;
            host.world.inventory[4] = Some(empty_pouch.clone());
            let insert_click = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                40,
                0,
                4,
                false,
                Some(host.stack(FIRE, 10)),
                Some(empty_pouch.clone()),
            );
            let mut insert_res = StackedOnOtherResult::default();
            let insert_flow = part.client_click_compat(
                &mut host,
                &insert_click,
                &mut insert_res,
                crate::runtime::ItemClickDirection::OtherStackedOnMe,
            );
            assert!(matches!(insert_flow, Flow::Continue) && !insert_res.handled);

            let rune = Tag::compound([
                ("id", Tag::String(JavaString::from(FIRE))),
                ("count", Tag::Int(10)),
            ]);
            let contents = Tag::compound([
                ("content", Tag::List(vec![rune])),
                ("size_multiplier", Tag::Int(4)),
            ]);
            let Tag::Compound(patch) =
                Tag::compound([("bundleapi:custom_bundle_contents", contents)])
            else {
                unreachable!()
            };
            let mut filled_pouch = host.stack(POUCH, 1);
            filled_pouch.set_components(patch).expect("pouch contents");
            host.world.inventory[4] = Some(filled_pouch.clone());
            let remove_click = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                40,
                0,
                4,
                false,
                None,
                Some(filled_pouch.clone()),
            );
            let mut remove_res = StackedOnOtherResult::default();
            let remove_flow = part.client_click_compat(
                &mut host,
                &remove_click,
                &mut remove_res,
                crate::runtime::ItemClickDirection::OtherStackedOnMe,
            );
            assert!(matches!(remove_flow, Flow::Continue) && !remove_res.handled);
            assert!(host.local_sounds.borrow().is_empty());

            // 6. Armor/offhand refusal, station-slot refusal, mismatch refusal, and pre-#6835
            //    fallback on the real Runes pouch.
            host.world.inventory[0] = Some(empty_pouch.clone());
            for (case, menu, slot, container, container_slot) in [
                ("armor helmet", None, 5usize, 0usize, 39usize),
                ("offhand", None, 45, 0, 40),
                (
                    "stonecutter input 0",
                    Some(VanillaMenu::Station {
                        window: 10,
                        kind: "minecraft:stonecutter",
                        own_slots: 2,
                    }),
                    0,
                    1,
                    0,
                ),
            ] {
                host.vanilla_menu = menu;
                let click = StackedOnOther::new(
                    Some(UUID),
                    Some(ENTITY_ID as i32),
                    slot,
                    container,
                    container_slot,
                    false,
                    Some(host.stack(FIRE, 10)),
                    Some(empty_pouch.clone()),
                );
                let mut res = StackedOnOtherResult::default();
                let flow = part.client_click_compat(
                    &mut host,
                    &click,
                    &mut res,
                    crate::runtime::ItemClickDirection::OtherStackedOnMe,
                );
                assert!(matches!(flow, Flow::Continue) && !res.handled, "{case}");
            }

            host.vanilla_menu = None;
            host.world.inventory[4] = Some(empty_pouch.clone());
            let mismatch = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                40,
                0,
                4,
                false,
                None,
                Some(filled_pouch),
            );
            let mut res = StackedOnOtherResult::default();
            let flow = part.client_click_compat(
                &mut host,
                &mismatch,
                &mut res,
                crate::runtime::ItemClickDirection::OtherStackedOnMe,
            );
            assert!(matches!(flow, Flow::Cancel) && res.handled);

            host.client_slot_rules = ClientSlotRulesMode::ClientWithoutSlotRules;
            let pre6835 = StackedOnOther::new(
                Some(UUID),
                Some(ENTITY_ID as i32),
                40,
                0,
                4,
                false,
                Some(host.stack("minecraft:cobblestone", 1)),
                Some(empty_pouch),
            );
            let mut res = StackedOnOtherResult::default();
            let flow = part.client_click_compat(
                &mut host,
                &pre6835,
                &mut res,
                crate::runtime::ItemClickDirection::OtherStackedOnMe,
            );
            assert!(matches!(flow, Flow::Continue) && !res.handled);

            let counts = client_counted(&java);
            assert!(
                !counts
                    .iter()
                    .any(|(name, _)| name == "bridge: item_stacked_on_other:failed"),
                "counted-call fallback must not record failed: {counts:?}"
            );
            assert!(
                counts.contains(&(
                    "bridge: item_stacked_on_other:clicked slot rules".to_owned(),
                    3
                )),
                "{counts:?}"
            );
            assert!(
                counts.contains(&(
                    "bridge: item_stacked_on_other:clicked slot mismatch".to_owned(),
                    1
                )),
                "{counts:?}"
            );
            assert!(
                counts.contains(&(
                    "bridge: item_stacked_on_other:client prediction".to_owned(),
                    1
                )),
                "{counts:?}"
            );
            assert!(
                counts
                    .iter()
                    .any(|(name, n)| name.contains("Level#getRandom") && *n == 2),
                "insert + remove must count Level#getRandom() twice: {counts:?}"
            );
        });
    });
}

/// The item-click tests' view of a click, as they were written against the SDK before
/// `item_stacked_on_other` v7: the click's stacks going in, and the answer coming out as one
/// cursor result, one slot result and whether the part took the click. Since v7 the part edits
/// the click's working stacks (`mod_api::item::menu::StackedOnOther`); [`StackedOnOther::run`]
/// lends them and reads the edits the part made back into that answer.
pub(crate) mod click_compat {
    use mod_api::item::menu::{StackedEdit, StackedEdits};
    use mod_api::{ClickAction, Flow, ItemStack, ServerHost, StackResult, StackedOnOtherDirection};

    use crate::item_parts::JavaItemPart;
    use crate::runtime::ItemClickDirection;

    /// What the part did to the clicked slot.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub(crate) enum ClickedStackResult {
        #[default]
        Keep,
        Set(Option<ItemStack>),
        Take(u32),
    }

    /// The part's answer: whether it took the click (`Flow::Cancel`), and its edits.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub(crate) struct StackedOnOtherResult {
        pub(crate) handled: bool,
        pub(crate) carried: StackResult,
        pub(crate) clicked: ClickedStackResult,
    }

    /// One pickup click going in.
    #[derive(Clone, Debug)]
    pub(crate) struct StackedOnOther {
        player: Option<u128>,
        player_entity_id: Option<i32>,
        slot: usize,
        container: usize,
        container_slot: usize,
        primary: bool,
        carried: Option<ItemStack>,
        clicked: Option<ItemStack>,
    }

    impl StackedOnOther {
        #[allow(clippy::too_many_arguments)]
        pub(crate) fn new(
            player: Option<u128>,
            player_entity_id: Option<i32>,
            slot: usize,
            container: usize,
            container_slot: usize,
            primary: bool,
            carried: Option<ItemStack>,
            clicked: Option<ItemStack>,
        ) -> Self {
            Self {
                player,
                player_entity_id,
                slot,
                container,
                container_slot,
                primary,
                carried,
                clicked,
            }
        }

        /// Run `call` on the v7 click over this click's stacks, and read its edits back.
        pub(crate) fn run(
            &self,
            direction: StackedOnOtherDirection,
            call: impl FnOnce(&mut mod_api::item::menu::StackedOnOther<'_>) -> Flow,
        ) -> StackedOnOtherResult {
            let mut edits = StackedEdits::new(self.carried.clone(), self.clicked.clone());
            let flow = {
                let mut click = mod_api::item::menu::StackedOnOther::new(
                    self.player,
                    self.player_entity_id,
                    self.slot,
                    self.container,
                    self.container_slot,
                    if self.primary {
                        ClickAction::Primary
                    } else {
                        ClickAction::Secondary
                    },
                    direction,
                    &mut edits,
                );
                call(&mut click)
            };
            let mut result = StackedOnOtherResult {
                handled: matches!(flow, Flow::Cancel),
                ..StackedOnOtherResult::default()
            };
            let journal = edits.since(0).to_vec();
            for edit in &journal {
                match edit {
                    StackedEdit::Carried(stack) => result.carried = StackResult::Set(stack.clone()),
                    StackedEdit::Clicked(stack) => {
                        result.clicked = ClickedStackResult::Set(stack.clone())
                    }
                    StackedEdit::Take(count) => result.clicked = ClickedStackResult::Take(*count),
                }
            }
            // The two-part answer stands for the whole ordered journal only when the journal is
            // exactly its edits, slot first: anything else (a second slot or cursor edit, the
            // cursor first) fails here instead of collapsing into a later edit.
            let expected: Vec<StackedEdit> = [
                match &result.clicked {
                    ClickedStackResult::Keep => None,
                    ClickedStackResult::Set(stack) => Some(StackedEdit::Clicked(stack.clone())),
                    ClickedStackResult::Take(count) => Some(StackedEdit::Take(*count)),
                },
                match &result.carried {
                    StackResult::Keep => None,
                    StackResult::Set(stack) => Some(StackedEdit::Carried(stack.clone())),
                },
            ]
            .into_iter()
            .flatten()
            .collect();
            assert_eq!(journal, expected, "the click's whole edit journal");
            result
        }
    }

    fn direction(direction: ItemClickDirection) -> StackedOnOtherDirection {
        match direction {
            ItemClickDirection::CarriedOnOther => StackedOnOtherDirection::CarriedOnOther,
            ItemClickDirection::OtherStackedOnMe => StackedOnOtherDirection::OtherStackedOnMe,
        }
    }

    /// The part's server and client clicks with the tests' two-part answer.
    pub(crate) trait ClickCompat {
        fn server_click_compat(
            &self,
            host: &mut dyn ServerHost,
            click: &StackedOnOther,
            result: &mut StackedOnOtherResult,
            direction: ItemClickDirection,
        ) -> Flow;
        fn client_click_compat(
            &self,
            host: &mut dyn mod_api::ClientHost,
            click: &StackedOnOther,
            result: &mut StackedOnOtherResult,
            direction: ItemClickDirection,
        ) -> Flow;
    }

    impl ClickCompat for JavaItemPart {
        fn server_click_compat(
            &self,
            host: &mut dyn ServerHost,
            click: &StackedOnOther,
            result: &mut StackedOnOtherResult,
            which: ItemClickDirection,
        ) -> Flow {
            let mut flow = Flow::Continue;
            *result = click.run(direction(which), |v7| {
                flow = self.server_click(host, v7, which);
                flow
            });
            flow
        }
        fn client_click_compat(
            &self,
            host: &mut dyn mod_api::ClientHost,
            click: &StackedOnOther,
            result: &mut StackedOnOtherResult,
            which: ItemClickDirection,
        ) -> Flow {
            let mut flow = Flow::Continue;
            *result = click.run(direction(which), |v7| {
                flow = self.client_click(host, v7, which);
                flow
            });
            flow
        }
    }

    /// A drop list lent over `drops`, as the game lends `item_destroyed`'s.
    pub(crate) fn with_drop_list<R>(
        drops: &mut Vec<ItemStack>,
        body: impl FnOnce(&mut mod_api::HookList<'_, ItemStack, mod_api::StackWriteError>) -> R,
    ) -> R {
        let mut journal = mod_api::HookListJournal::new(
            mod_api::HookListStorage::Resizable(drops),
            |stack: &ItemStack| Some(stack.clone()),
            |stack: &ItemStack| Ok::<_, mod_api::StackWriteError>(stack.clone()),
        );
        let mut list = mod_api::HookList::new(&mut journal, "item_destroyed", "drops");
        body(&mut list)
    }
}

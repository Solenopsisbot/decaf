//! What the clicking player holds, for a block click's listeners: `getMainHandItem()` and
//! `getOffhandItem()` of a `UseBlock` firing.
//!
//! Carry On's `PickupHandler.canCarryGeneral` starts with both, and asks each stack `isEmpty()`.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar): `LivingEntity` alone declares both. Each is
//! `getItemBySlot(MAINHAND)` or `(OFFHAND)`, which is `equipment.get(slot)`; a player's `equipment`
//! is the `PlayerEquipment` that `Player.createEquipment` makes.
//!
//! **What the façade does:**
//!
//! - **The facts** are both hands as the game's inventory held them when the firing started
//!   (`mod/src/server_facts.rs`, `clicked_hands`). The SDK returns no stack for both unreadable
//!   and empty slots. Only the hand corroborated by the click can be proven empty.
//! - **The player** is the firing's own, and only the object of their current life.
//! - **A stack** belongs to its click (`game/stack/<uuid>/click/<n>/<main|off>`), so one a mod
//!   keeps never answers from a later click's hand. It answers what
//!   [`crate::runtime::facade_world::stack_member`] does: whether it is empty, its count, its item and its
//!   text. Its components are not carried, so every read of them, and every write, refuses.
//! - **A write the game never saw.** Once the running listener has made a call that may have
//!   changed a hand and got no real answer, or anything of its own was refused, neither the hands
//!   nor their stacks answer until the next listener ([`StdHost::note_unanswered_world_call`]).
//! - **Mixins.** Decaf weaves none into a game class, so the methods above, `PlayerEquipment`'s
//!   and `ItemStack`'s are asked about ([`StdHost::game_method_untouched`]). Better Combat 3.2.2
//!   injects at `getItemBySlot`'s head: it answers `EMPTY` for the off hand when either hand holds
//!   a two-handed weapon, and otherwise changes nothing. Known by its SHA-256, it leaves the main
//!   hand and an empty off hand as they are. Which weapons are two-handed is not known here, so
//!   an off hand that holds something refuses beside it.
//! - `getItemInHand` and `isCreative` still refuse at a block click, as before.

use crate::runtime::events::{EventFiring, GameEvent};
use crate::runtime::facade_world::{FacadeStack, STACK, filled, identity, stack_member};
use crate::runtime::game_object::handle_key;
use crate::runtime::{MethodRef, NativeError, StdHost, Value};

const LIVING: &str = "net/minecraft/world/entity/LivingEntity";
/// `ServerPlayer` and its superclasses down to the class that declares the methods.
const RECEIVERS: [&str; 4] = [
    "net/minecraft/server/level/ServerPlayer",
    "net/minecraft/world/entity/player/Player",
    "net/minecraft/world/entity/Avatar",
    LIVING,
];
const INVENTORY: &str = "net/minecraft/world/entity/player/Inventory";
const ITEM_STACK: &str = "net/minecraft/world/item/ItemStack";
const MAIN: &str = "getMainHandItem";
const OFF: &str = "getOffhandItem";
const READ: &str = "()Lnet/minecraft/world/item/ItemStack;";
const BY_SLOT: &str =
    "(Lnet/minecraft/world/entity/EquipmentSlot;)Lnet/minecraft/world/item/ItemStack;";

/// Whether `r` is one of the two reads, through any class a server player's handle can name.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    r.descriptor == READ
        && matches!(r.name.as_str(), MAIN | OFF)
        && RECEIVERS.contains(&r.owner.as_str())
}

/// Whether the firing is a block click that carries what its player holds.
pub(crate) fn holds_hands(firing: &EventFiring) -> bool {
    firing.event == GameEvent::UseBlock && firing.context.held.is_some()
}

/// Whether `class` is an item's or a container's: a method on one, or one that takes one, can
/// change what a hand holds. (The player's own inventory is one of `net/minecraft/world/entity/`.)
pub(crate) fn item_class(class: &str) -> bool {
    class.starts_with("net/minecraft/world/item/")
        || class.starts_with("net/minecraft/world/inventory/")
        || matches!(
            class,
            "net/minecraft/world/Container"
                | "net/minecraft/world/ContainerHelper"
                | "net/minecraft/world/SimpleContainer"
        )
}

/// The player, the click and whether it is the off hand, of a stack made here.
fn parts(text: &str) -> Option<(u128, u64, bool)> {
    let (uuid, rest) = text.strip_prefix(STACK)?.split_once("/click/")?;
    let (click, hand) = rest.split_once('/')?;
    let off = match hand {
        "main" => false,
        "off" => true,
        _ => return None,
    };
    Some((
        u128::from_str_radix(uuid, 16).ok()?,
        click.parse().ok()?,
        off,
    ))
}

impl StdHost {
    /// What the running block click's player holds in one hand (`Some(None)`: nothing). `None`
    /// for any other firing or player, or once the listener may have changed it.
    fn clicked_hand(&self, uuid: u128, off: bool) -> Option<Option<&FacadeStack>> {
        let firing = self.game_event.as_deref()?;
        let held = firing.context.held.as_ref()?;
        let current = holds_hands(firing)
            && firing.context.player == Some(uuid)
            && !firing.hand_call_unanswered;
        let hand = if off { &held.off_hand } else { &held.main_hand };
        let stack = filled(hand.as_ref());
        // The click independently identifies its own stack. A missing stack for the
        // other hand might be a failed slot read, even if the inventory was available.
        let known = stack.is_some() || firing.context.off_hand == Some(off);
        (current && known).then_some(stack)
    }

    /// The answer to a read [`is_read`] accepts on the player object `receiver` in a block click,
    /// or `None` when it must refuse (module docs).
    pub(crate) fn clicked_hand_item(
        &self,
        receiver: &Value,
        uuid: u128,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        if !is_read(r) || !args.is_empty() || self.unavailable_server_read(receiver, r) {
            return None;
        }
        let firing = self.game_event.as_deref()?;
        let player = firing.facade.players.iter().find(|p| p.uuid == uuid)?;
        let current = crate::runtime::game_object::listed_player(player);
        if player.session == 0 || handle_key(&current) != Some(handle_key(receiver)?) {
            return None;
        }
        let off = r.name == OFF;
        let stack = self.clicked_hand(uuid, off)?;
        self.hand_read_kept(off, stack.is_none()).then(|| {
            let hand = if off { "off" } else { "main" };
            crate::runtime::game_object::server_value(format!(
                "{STACK}{uuid:032x}/click/{}/{hand}",
                firing.click
            ))
        })
    }

    /// A call on a stack [`Self::clicked_hand_item`] gave, or `None` when `text` names no such
    /// stack.
    pub(crate) fn clicked_stack_call(
        &self,
        text: &str,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let (uuid, click, off) = parts(text)?;
        if let Some(value) = identity(text, r, args) {
            return Some(Ok(value));
        }
        let same = self
            .game_event
            .as_deref()
            .is_some_and(|firing| firing.click == click);
        let kept = same && self.stack_read_kept(r);
        Some(match self.clicked_hand(uuid, off).filter(|_| kept) {
            Some(stack) => stack_member(stack, r),
            None => Err(NativeError::UnknownHostCall(r.clone())),
        })
    }

    /// Whether no Mixin of the launch may change what the read of one hand answers for a server
    /// player; `empty` is whether the hand holds nothing.
    fn hand_read_kept(&self, off: bool, empty: bool) -> bool {
        let none = |_: &str| false;
        let better_combat = |mixin: &str| (!off || empty) && self.better_combat_known(mixin);
        let name = if off { OFF } else { MAIN };
        RECEIVERS.iter().all(|owner| {
            let known: &dyn Fn(&str) -> bool = if *owner == LIVING {
                &better_combat
            } else {
                &none
            };
            self.game_method_untouched(owner, name, READ, &none)
                && self.game_method_untouched(owner, "getItemBySlot", BY_SLOT, known)
                && self.game_method_untouched(
                    owner,
                    "createEquipment",
                    "()Lnet/minecraft/world/entity/EntityEquipment;",
                    &none,
                )
        }) && [
            "net/minecraft/world/entity/EntityEquipment",
            "net/minecraft/world/entity/player/PlayerEquipment",
        ]
        .iter()
        .all(|owner| self.game_method_untouched(owner, "get", BY_SLOT, &none))
            && (off || self.game_method_untouched(INVENTORY, "getSelectedItem", READ, &none))
    }

    /// Whether no Mixin of the launch may change what `r` answers on a stack. `getCount`,
    /// `getItem` and `toString` ask `isEmpty` in turn.
    fn stack_read_kept(&self, r: &MethodRef) -> bool {
        [
            (r.name.as_str(), r.descriptor.as_str()),
            ("isEmpty", "()Z"),
            ("getCount", "()I"),
            ("getItem", "()Lnet/minecraft/world/item/Item;"),
            ("typeHolder", "()Lnet/minecraft/core/Holder;"),
        ]
        .iter()
        .all(|(name, descriptor)| {
            self.game_method_untouched(ITEM_STACK, name, descriptor, &|_| false)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, FacadePlayer, GameListener, HeldItems};
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, Host, HostKind, HostRef, Selection};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const PLAYER: &str = RECEIVERS[0];
    const IS_EMPTY: (&str, &str) = ("isEmpty", "()Z");
    const COUNT: (&str, &str) = ("getCount", "()I");

    fn method(owner: &str, (name, descriptor): (&str, &str)) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn player(life: &str) -> Value {
        Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/player/{ALEX:032x}/{life}/7"),
        ))
    }

    fn stack(item: &str, count: i32) -> Option<FacadeStack> {
        Some(FacadeStack {
            item: item.into(),
            count,
        })
    }

    /// A block click by Alex (session 2, life 1) with these hands, `None` when the game gave none.
    fn click(hands: Option<[Option<FacadeStack>; 2]>) -> EventFiring {
        let facade = EventFacade {
            players: vec![FacadePlayer {
                uuid: ALEX,
                name: "Alex".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(7),
                session: 2,
                life: 1,
            }],
            ..EventFacade::default()
        };
        let context = EventContext {
            level: Some("minecraft:overworld".into()),
            player: Some(ALEX),
            pos: Some([1, 64, 2]),
            face: Some([0, 1, 0]),
            off_hand: Some(false),
            held: hands.map(|[main_hand, off_hand]| HeldItems {
                main_hand,
                off_hand,
                creative: Some(true),
            }),
            ..EventContext::default()
        };
        EventFiring::new(GameEvent::UseBlock, facade.into(), context)
    }

    fn host_with(firing: EventFiring) -> StdHost {
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(firing));
        host
    }

    /// `receiver.<call>()` as a mod calls it, `None` when refused.
    fn ask(host: &mut StdHost, receiver: &Value, owner: &str, call: (&str, &str)) -> Option<Value> {
        let r = method(owner, call);
        match host.invoke_instance(&r, receiver, &[]) {
            Ok(value) => Some(value),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn hand(host: &mut StdHost, life: &str, name: &str) -> Option<Value> {
        ask(host, &player(life), PLAYER, (name, READ))
    }

    #[test]
    fn a_block_click_reads_each_hand_on_its_own() {
        for (main, off) in [
            (None, None),
            (stack("minecraft:bread", 2), None),
            (None, stack("minecraft:torch", 64)),
            (stack("minecraft:bread", 2), stack("minecraft:torch", 64)),
        ] {
            for (name, held) in [(MAIN, main.clone()), (OFF, off.clone())] {
                let mut firing = click(Some([main.clone(), off.clone()]));
                firing.context.off_hand = Some(name == OFF);
                let mut host = host_with(firing);
                let read = hand(&mut host, "2.1", name).unwrap();
                assert_eq!(hand(&mut host, "2.1", name).as_ref(), Some(&read));
                let empty = Value::Int(i32::from(held.is_none()));
                let count = Value::Int(held.as_ref().map_or(0, |held| held.count));
                assert_eq!(ask(&mut host, &read, ITEM_STACK, IS_EMPTY), Some(empty));
                assert_eq!(ask(&mut host, &read, ITEM_STACK, COUNT), Some(count));
                let item = held.map_or("minecraft:air".to_owned(), |held| held.item);
                let get = ("getItem", "()Lnet/minecraft/world/item/Item;");
                assert_eq!(
                    ask(&mut host, &read, ITEM_STACK, get),
                    crate::runtime::game_object::value(&format!("game/item/{item}"))
                );
                assert_eq!(host.unknown_host_call_count(), 0);
            }
        }
        for owner in RECEIVERS {
            assert!(is_read(&method(owner, (MAIN, READ))), "{owner}");
        }
        assert!(!is_read(&method(ITEM_STACK, (MAIN, READ))));
    }

    #[test]
    fn an_unread_hand_refuses_alone() {
        for (clicked, other) in [(MAIN, OFF), (OFF, MAIN)] {
            for held in [None, stack("minecraft:bread", 2)] {
                let mut slots = [None, None];
                slots[usize::from(clicked == OFF)] = held.clone();
                let mut firing = click(Some(slots));
                firing.context.off_hand = Some(clicked == OFF);
                let mut host = host_with(firing);
                assert_eq!(hand(&mut host, "2.1", other), None);
                let known = hand(&mut host, "2.1", clicked).unwrap();
                let empty = Value::Int(i32::from(held.is_none()));
                assert_eq!(ask(&mut host, &known, ITEM_STACK, IS_EMPTY), Some(empty));
                // The direct host call returns UnknownHostCall. No counted substitute was returned.
                assert_eq!(host.unknown_host_call_count(), 0);
            }
        }
        let mut firing = click(Some([None, None]));
        firing.context.off_hand = None;
        let mut host = host_with(firing);
        assert_eq!(hand(&mut host, "2.1", MAIN), None);
        assert_eq!(hand(&mut host, "2.1", OFF), None);
    }

    #[test]
    fn a_stack_kept_from_use_item_cannot_read_a_later_block_click() {
        let mut firing = click(Some([stack("minecraft:bread", 2), None]));
        firing.event = GameEvent::UseItem;
        let mut host = host_with(firing);
        let older = hand(&mut host, "2.1", OFF).unwrap();
        assert_eq!(
            ask(&mut host, &older, ITEM_STACK, COUNT),
            Some(Value::Int(0))
        );
        for other in [None, stack("minecraft:torch", 1)] {
            host.set_game_event_firing(Some(click(Some([None, other]))));
            assert_eq!(ask(&mut host, &older, ITEM_STACK, COUNT), None);
        }
    }

    #[test]
    fn hands_the_game_did_not_give_refuse() {
        let bread = || click(Some([stack("minecraft:bread", 2), None]));
        let mut theirs = bread();
        theirs.context.player = Some(7);
        let mut unlisted = bread();
        unlisted.facade = EventFacade::default().into();
        for firing in [click(None), theirs, unlisted] {
            for name in [MAIN, OFF] {
                let mut host = host_with(firing.clone());
                assert_eq!(hand(&mut host, "2.1", name), None, "{name}");
            }
        }
        // The object from before a respawn, another login's, and a life not lived yet.
        for life in ["2.0", "1.1", "2.2"] {
            let mut host = host_with(bread());
            assert_eq!(hand(&mut host, life, MAIN), None, "{life}");
        }
        // Outside a firing.
        assert_eq!(hand(&mut StdHost::new(), "2.1", MAIN), None);
        // What a block click still does not answer, though the firing could say.
        let mut host = host_with(bread());
        assert_eq!(
            ask(&mut host, &player("2.1"), PLAYER, ("isCreative", "()Z")),
            None
        );
    }

    /// A stack kept from one click is not the next click's hand, whatever that hand holds.
    #[test]
    fn a_stack_ends_with_its_click() {
        let mut host = host_with(click(Some([stack("minecraft:bread", 2), None])));
        let old = hand(&mut host, "2.1", MAIN).unwrap();
        host.set_game_event_firing(Some(click(Some([None, stack("minecraft:torch", 1)]))));
        let new = hand(&mut host, "2.1", MAIN).unwrap();
        assert_ne!(old, new);
        assert_eq!(
            ask(&mut host, &new, ITEM_STACK, IS_EMPTY),
            Some(Value::Int(1))
        );
        assert_eq!(ask(&mut host, &old, ITEM_STACK, IS_EMPTY), None);
        // Nor does it answer in another kind of firing, or in none.
        let mut other = click(Some([stack("minecraft:bread", 2), None]));
        other.event = GameEvent::UseItem;
        host.set_game_event_firing(Some(other));
        assert_eq!(ask(&mut host, &old, ITEM_STACK, COUNT), None);
        host.set_game_event_firing(None);
        assert_eq!(ask(&mut host, &old, ITEM_STACK, COUNT), None);
    }

    /// A stack's components are not carried, so asking for them is refused: no answer says that
    /// it has none.
    #[test]
    fn a_stacks_components_refuse() {
        for (name, descriptor) in [
            (
                "getComponents",
                "()Lnet/minecraft/core/component/DataComponentMap;",
            ),
            (
                "getComponentsPatch",
                "()Lnet/minecraft/core/component/DataComponentPatch;",
            ),
            ("getDamageValue", "()I"),
            ("isDamaged", "()Z"),
            ("copy", "()Lnet/minecraft/world/item/ItemStack;"),
        ] {
            let mut host = host_with(click(Some([stack("demo:pouch", 1), None])));
            let read = hand(&mut host, "2.1", MAIN).unwrap();
            assert_eq!(
                ask(&mut host, &read, ITEM_STACK, (name, descriptor)),
                None,
                "{name}"
            );
        }
    }

    /// The game never saw a write the host refused, so the listener that made it reads no hand
    /// after it, and no stack it already had. The next listener does.
    #[test]
    fn an_unanswered_write_ends_that_listeners_hands() {
        let listener = GameListener::fabric_in_jvm(
            GameEvent::UseBlock,
            crate::runtime::game_object::server_value("game/server".into()),
        )
        .unwrap();
        let mut firing = click(Some([
            stack("minecraft:bread", 2),
            stack("minecraft:torch", 1),
        ]));
        let mut host = StdHost::with_counted_history();
        let set = "(Lnet/minecraft/world/InteractionHand;Lnet/minecraft/world/item/ItemStack;)V";
        for (owner, name, descriptor, on_stack, ends) in [
            (ITEM_STACK, "shrink", "(I)V", true, true),
            (ITEM_STACK, "setCount", "(I)V", true, true),
            (PLAYER, "setItemInHand", set, false, true),
            // By the declared type alone.
            (
                "demo/Helper",
                "take",
                "(Lnet/minecraft/world/item/ItemStack;)V",
                false,
                true,
            ),
            (
                INVENTORY,
                "setItem",
                "(ILnet/minecraft/world/item/ItemStack;)V",
                false,
                true,
            ),
            (
                "net/minecraft/world/Container",
                "clearContent",
                "()V",
                false,
                true,
            ),
            // Reads, though refused, and a call on nothing of the game's.
            (ITEM_STACK, "getMaxStackSize", "()I", true, false),
            (PLAYER, "getHealth", "()F", false, false),
            ("demo/Helper", "run", "()V", false, false),
        ] {
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            assert!(host.holds_clicked_state());
            let read = hand(&mut host, "2.1", MAIN).unwrap();
            let r = method(owner, (name, descriptor));
            host.note_unanswered_world_call(&r, on_stack.then_some(&read), &[]);
            assert_eq!(
                ask(&mut host, &read, ITEM_STACK, COUNT).is_none(),
                ends,
                "{r:?}"
            );
            assert_eq!(hand(&mut host, "2.1", MAIN).is_none(), ends, "{r:?}");
            assert_eq!(hand(&mut host, "2.1", OFF).is_none(), ends, "{r:?}");
            listener.leave(call, &mut firing, &mut host);
        }
        // As a mod makes the call, and any refusal at all.
        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        let read = hand(&mut host, "2.1", MAIN).unwrap();
        let shrink = method(ITEM_STACK, ("shrink", "(I)V"));
        assert!(matches!(
            host.invoke_instance(&shrink, &read, &[Value::Int(1)]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(ask(&mut host, &read, ITEM_STACK, COUNT), None);
        listener.leave(call, &mut firing, &mut host);
        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        assert!(hand(&mut host, "2.1", MAIN).is_some());
        host.note_refused_call();
        assert_eq!(hand(&mut host, "2.1", MAIN), None);
        listener.leave(call, &mut firing, &mut host);
    }

    /// A Mixin on the way to a hand or on the stack's own reads refuses. Better Combat's, known by
    /// its files alone, keeps the main hand and an empty off hand, and never excuses another.
    #[test]
    fn a_mixin_on_the_way_refuses_and_better_combat_is_known() {
        const HEAD: &str = "import org.spongepowered.asm.mixin.*; \
             import org.spongepowered.asm.mixin.injection.*; \
             import org.spongepowered.asm.mixin.injection.callback.*; ";
        const EQUIPMENT: &str = "net/minecraft/world/entity/player/PlayerEquipment";
        let files = crate::runtime::facade_attributes::BETTER_COMBAT_FILES;
        let better = files[0].0;
        let mixins = [
            ("demo/Tick", LIVING, "baseTick"),
            ("demo/Slot", LIVING, "getItemBySlot"),
            ("demo/Main", LIVING, MAIN),
            ("demo/Off", LIVING, OFF),
            ("demo/Gear", EQUIPMENT, "get"),
            ("demo/Chosen", INVENTORY, "getSelectedItem"),
            ("demo/Empty", ITEM_STACK, "isEmpty"),
            (better, LIVING, "getItemBySlot"),
        ];
        let sources: Vec<(String, String)> = mixins
            .iter()
            .map(|(name, target, on)| {
                let (package, class) = name.rsplit_once('/').unwrap();
                (
                    format!("{name}.java"),
                    format!(
                        "package {}; {HEAD}@Mixin(targets = \"{}\") public class {class} {{ \
                         @Inject(method = \"{on}\", at = @At(\"HEAD\")) \
                         private void h(CallbackInfo ci) {{}} }}",
                        package.replace('/', "."),
                        target.replace('/', "."),
                    ),
                )
            })
            .collect();
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(compiled) = javac("clicked-hands", &sources) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = compiled
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let select = |rows: &[(&str, &str)], pinned: bool| {
            let rows: BTreeMap<String, BTreeSet<String>> = rows
                .iter()
                .map(|(mixin, target)| ((*mixin).to_owned(), [(*target).to_owned()].into()))
                .collect();
            let mut selection = Selection::build(&rows, vec![], &|name| classes.get(name));
            let mut launch = LaunchClasses::default();
            for (file, digest) in files {
                let edges = MixinInterfaces {
                    is_interface: false,
                    accessor: false,
                    declared: vec![],
                    soft: vec![],
                };
                let digest = if pinned { digest } else { [0; 32] };
                launch.mixins.insert(file.to_owned(), (digest, edges));
            }
            selection.launch_classes = Some(launch);
            GameMixins::Selected(Arc::new(selection))
        };
        // Whether each hand is read, and whether the main one's stack then says if it is empty.
        let torch = || stack("minecraft:torch", 1);
        let answers = |mixins: GameMixins, off: Option<FacadeStack>| {
            let mut host = StdHost::new();
            host.install_game_mixins(mixins);
            host.set_game_event_firing(Some(click(Some([None, off]))));
            let main = hand(&mut host, "2.1", MAIN);
            let off = hand(&mut host, "2.1", OFF).is_some();
            let empty = main
                .as_ref()
                .is_some_and(|main| ask(&mut host, main, ITEM_STACK, IS_EMPTY).is_some());
            (main.is_some(), off, empty)
        };
        for (name, expected) in [
            ("demo/Tick", (true, true, true)),
            ("demo/Slot", (false, false, false)),
            ("demo/Main", (false, true, false)),
            ("demo/Off", (true, false, true)),
            ("demo/Gear", (false, false, false)),
            ("demo/Chosen", (false, true, false)),
            ("demo/Empty", (true, true, false)),
        ] {
            let target = mixins.iter().find(|mixin| mixin.0 == name).unwrap().1;
            let found = answers(select(&[(name, target)], true), torch());
            assert_eq!(found, expected, "{name}");
        }
        let on = [(better, LIVING)];
        assert_eq!(answers(select(&on, true), None), (true, false, true));
        let mut empty_off = click(Some([None, None]));
        empty_off.context.off_hand = Some(true);
        let mut host = host_with(empty_off);
        host.install_game_mixins(select(&on, true));
        let known = hand(&mut host, "2.1", OFF).unwrap();
        assert_eq!(
            ask(&mut host, &known, ITEM_STACK, IS_EMPTY),
            Some(Value::Int(1))
        );
        assert_eq!(answers(select(&on, true), torch()), (true, false, true));
        assert_eq!(answers(select(&on, false), None), (false, false, false));
        let both = [(better, LIVING), ("demo/Slot", LIVING)];
        assert_eq!(answers(select(&both, true), None), (false, false, false));
        // Before the launch says which Mixins it has.
        assert_eq!(answers(GameMixins::Pending, None), (false, false, false));
    }
}

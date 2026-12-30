//! What the clicking player holds, for a block click's listeners: `getMainHandItem()`,
//! `getOffhandItem()` and `getItemInHand(hand)` of a `UseBlock` firing.
//!
//! Carry On's `PickupHandler.canCarryGeneral` starts with both, and asks each stack `isEmpty()`.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar): `LivingEntity` declares all three. Each is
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
//! - **`is(TagKey)` is counted.** The game server's tags are not the ones Fabric binds (its `c:`
//!   tags are NeoForge's, and mods' additions and Fabric's tag aliases are not in them), so the
//!   game reads none. The nonempty clicked stack answers only from facts proven to be Fabric's
//!   ([`crate::runtime::events::EventContext::tags_proven`]), which no embedder can show yet. A tag not in
//!   such facts may simply be missing from them and refuses.
//! - **A write the game never saw.** Once the running listener has made a call that may have
//!   changed a hand and got no real answer, or anything of its own was refused, neither the hands
//!   nor their stacks answer until the next listener ([`StdHost::note_unanswered_world_call`]).
//! - **Mixins.** Decaf weaves none into a game class, so the methods above, `PlayerEquipment`'s
//!   and `ItemStack`'s are asked about ([`StdHost::game_method_untouched`]). Better Combat 3.2.2
//!   injects at `getItemBySlot`'s head: it answers `EMPTY` for the off hand when either hand holds
//!   a two-handed weapon, and otherwise changes nothing. Known by its SHA-256, it leaves the main
//!   hand and an empty off hand as they are. Which weapons are two-handed is not known here, so
//!   an off hand that holds something refuses beside it.
//! - `isCreative` still refuses at a block click.
//!
//! **An attack** (`AttackEntity`) reads the main hand by the same rules, through
//! `getItemInHand(MAIN_HAND)` too: `LivingEntity` declares it, as `getItemBySlot(MAINHAND)`. The
//! hook names no stack to check an empty slot against, so only a hand that holds something is
//! known. The off hand is not read. Kiwi's `KUtil.onAttackEntity` then asks the stack
//! `is(Items.END_PORTAL_FRAME)`, which is `TypedInstance.is(T)`: `typeHolder().value() == value`.
//! It answers for an item the host names; any other object refuses.
//!
//! **A block break** (`BlockBreakBefore`) is `facade_break_hand.rs`'s: only a listener that is
//! proven to keep no stack reads the main hand there.

use crate::runtime::events::{EventFiring, GameEvent};
use crate::runtime::facade_world::{
    FacadeStack, HAND_ENUM, ITEM, STACK, event_stack_identity, filled, stack_member,
};
use crate::runtime::game_object::handle_key;
use crate::runtime::{MethodRef, NativeError, StdHost, Value, expect_ref};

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
const IN_HAND: &str = "getItemInHand";
const BY_HAND: &str = "(Lnet/minecraft/world/InteractionHand;)Lnet/minecraft/world/item/ItemStack;";
/// `TypedInstance.is(T)`, erased. `ItemStack` inherits it through `ItemInstance`.
const IS: (&str, &str) = ("is", "(Ljava/lang/Object;)Z");
const IN_TAG: (&str, &str) = ("is", "(Lnet/minecraft/tags/TagKey;)Z");
const TYPED: [&str; 2] = [
    "net/minecraft/world/item/ItemInstance",
    "net/minecraft/core/TypedInstance",
];

/// Whether `r` is one of the two reads, through any class a server player's handle can name.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    r.descriptor == READ
        && matches!(r.name.as_str(), MAIN | OFF)
        && RECEIVERS.contains(&r.owner.as_str())
}

/// Whether the hands and stacks of this event's firing are this module's to answer.
pub(crate) fn owns(event: GameEvent) -> bool {
    matches!(event, GameEvent::UseBlock | GameEvent::AttackEntity)
}

/// Whether `r` reads a hand here in a firing of `event`.
pub(crate) fn reads(event: GameEvent, r: &MethodRef) -> bool {
    owns(event) && (is_read(r) || is_in_hand(r))
}

fn is_in_hand(r: &MethodRef) -> bool {
    r.name == IN_HAND && r.descriptor == BY_HAND && RECEIVERS.contains(&r.owner.as_str())
}

/// Whether a read [`reads`] accepts is of the off hand; `None` for a hand it doesn't name.
fn hand_of(r: &MethodRef, args: &[Value]) -> Option<bool> {
    match (is_in_hand(r), args) {
        (false, []) => Some(r.name == OFF),
        (true, [hand]) => match expect_ref(hand)?.strip_prefix(HAND_ENUM)? {
            "MAIN_HAND" => Some(false),
            "OFF_HAND" => Some(true),
            _ => None,
        },
        _ => None,
    }
}

fn is_typed(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == IS
}

/// `stack.is(value)`: whether `value` is the very item the stack holds, by the host's identity of
/// the two. `None` when `value` is no item the host names.
fn holds_item(stack: &FacadeStack, args: &[Value]) -> Option<bool> {
    let [value] = args else {
        return None;
    };
    if *value == Value::Ref(None) {
        return Some(false);
    }
    let item = crate::runtime::game_object::server_value(format!("{ITEM}{}", stack.item));
    match (&item, value) {
        (Value::Host(item), Value::Host(other)) if other.key().starts_with(ITEM) => {
            item.same_object(other)
        }
        _ => None,
    }
}

/// Whether the firing is a block click or an attack that carries what its player holds.
pub(crate) fn holds_hands(firing: &EventFiring) -> bool {
    owns(firing.event) && firing.context.held.is_some()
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
pub(crate) fn parts(text: &str) -> Option<(u128, u64, bool)> {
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
    /// What the running firing's player holds in one hand (`Some(None)`: nothing). `None`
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
        // other hand might be a failed slot read, even if the inventory was available. An
        // attack identifies no stack.
        let clicked = firing.event == GameEvent::UseBlock && firing.context.off_hand == Some(off);
        let known = stack.is_some() || clicked;
        (current && known).then_some(stack)
    }

    /// The answer to a read [`reads`] accepts on the player object `receiver` in a block click or
    /// an attack, or `None` when it must refuse (module docs).
    pub(crate) fn clicked_hand_item(
        &self,
        receiver: &Value,
        uuid: u128,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        let firing = self.game_event.as_deref()?;
        if !reads(firing.event, r) || self.unavailable_server_read(receiver, r) {
            return None;
        }
        let off = hand_of(r, args)?;
        let player = firing.facade.players.iter().find(|p| p.uuid == uuid)?;
        let current = crate::runtime::game_object::listed_player(player);
        if player.session == 0 || handle_key(&current) != Some(handle_key(receiver)?) {
            return None;
        }
        let stack = self.clicked_hand(uuid, off)?;
        self.hand_read_kept(r, off, stack.is_none()).then(|| {
            let hand = if off { "off" } else { "main" };
            let key = format!("{STACK}{uuid:032x}/click/{}/{hand}", firing.click);
            match stack {
                Some(stack) => Value::Host(crate::runtime::HostRef::event_stack(key, &stack.item)),
                None => crate::runtime::game_object::server_value(key),
            }
        })
    }

    /// A nonempty stack can cross as ItemStack only during the firing that read it.
    #[doc(hidden)]
    pub fn held_stack_in_firing(&self, handle: &crate::runtime::HostRef) -> bool {
        let Some((uuid, click, off)) = parts(handle.key()) else {
            return false;
        };
        self.game_event.as_deref().is_some_and(|f| f.click == click)
            && self
                .clicked_hand(uuid, off)
                .flatten()
                .or_else(|| self.break_stack_of(uuid).filter(|_| !off))
                .is_some_and(|stack| handle.event_stack_item() == Some(stack.item.as_str()))
    }

    /// A call on a stack [`Self::clicked_hand_item`] gave, or `None` when `receiver` names no such
    /// stack.
    pub(crate) fn clicked_stack_call(
        &self,
        receiver: &Value,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let text = crate::runtime::game_object::text(receiver)?;
        let (uuid, click, off) = parts(text)?;
        if let Some(result) = event_stack_identity(text, r, args) {
            return Some(result);
        }
        let firing = self
            .game_event
            .as_deref()
            .filter(|firing| firing.click == click);
        let attack = firing.is_some_and(|firing| firing.event == GameEvent::AttackEntity);
        let kept = firing.is_some() && self.stack_read_kept(r);
        Some(match self.clicked_hand(uuid, off).filter(|_| kept) {
            Some(Some(_)) if (r.name.as_str(), r.descriptor.as_str()) == IN_TAG => firing
                .and_then(|f| self.clicked_item_in_tag(f, receiver, off, r, args))
                .ok_or_else(|| NativeError::UnknownHostCall(r.clone())),
            Some(Some(stack)) if attack && is_typed(r) => holds_item(stack, args)
                .map(|same| Value::Int(i32::from(same)))
                .ok_or_else(|| NativeError::UnknownHostCall(r.clone())),
            Some(stack) => stack_member(stack, r),
            None => Err(NativeError::UnknownHostCall(r.clone())),
        })
    }

    /// In 26.3 TypedInstance.is(TagKey) asks typeHolder().is(tag). On a nonempty
    /// ItemStack, typeHolder reads the item holder field directly. Empty stacks
    /// take a separate Items.AIR path for which the click provides no tag facts.
    fn clicked_item_in_tag(
        &self,
        firing: &EventFiring,
        receiver: &Value,
        off: bool,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        let (Value::Host(stack), [key]) = (receiver, args) else {
            return None;
        };
        if firing.event != GameEvent::UseBlock
            || firing.context.off_hand != Some(off)
            || (r.owner != ITEM_STACK && !TYPED.contains(&r.owner.as_str()))
            || !self.held_stack_in_firing(stack)
            || self.failed_server_attempt()
        {
            return None;
        }
        let (registry, tag) = crate::runtime::recipe_models::tag_key_parts(key)?;
        if registry != "minecraft:item" || !firing.context.tags_proven {
            return None;
        }
        let member = *firing.context.clicked_item_tags.as_ref()?.get(&tag)?;
        let holder = "Lnet/minecraft/core/Holder;";
        (TYPED
            .iter()
            .all(|owner| self.game_method_untouched(owner, IN_TAG.0, IN_TAG.1, &|_| false))
            && self.holder_tag_reads_kept()
            && self.game_field_untouched(ITEM_STACK, "item", holder)
            && self.game_initializers_leave(ITEM_STACK, "item", holder))
        .then(|| Value::Int(i32::from(member)))
    }

    /// Whether no Mixin of the launch may change what `r`, the read of one hand, answers for a
    /// server player; `empty` is whether the hand holds nothing.
    pub(crate) fn hand_read_kept(&self, r: &MethodRef, off: bool, empty: bool) -> bool {
        let none = |_: &str| false;
        let better_combat = |mixin: &str| (!off || empty) && self.better_combat_known(mixin);
        RECEIVERS.iter().all(|owner| {
            let known: &dyn Fn(&str) -> bool = if *owner == LIVING {
                &better_combat
            } else {
                &none
            };
            self.game_method_untouched(owner, &r.name, &r.descriptor, &none)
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
    pub(crate) fn stack_read_kept(&self, r: &MethodRef) -> bool {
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
        }) && (!is_typed(r)
            || TYPED
                .iter()
                .all(|owner| self.game_method_untouched(owner, IS.0, IS.1, &|_| false)))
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
    fn event_stacks_share_a_slot_but_never_guess_across_attacks() {
        let mut host = host_with(attack(stack("minecraft:stick", 2)));
        let Value::Host(one) = hand(&mut host, "2.1", MAIN).unwrap() else {
            panic!()
        };
        let Value::Host(again) = in_hand(&mut host, "2.1", "MAIN_HAND").unwrap() else {
            panic!()
        };
        assert!(host.held_stack_in_firing(&one));
        assert_eq!(one.same_object(&again), Some(true));
        let raw = crate::runtime::HostRef::new(crate::runtime::HostKind::GameTransient, one.key());
        assert!(!host.held_stack_in_firing(&raw));
        assert_eq!(one.same_object(&raw), None);
        host.set_game_event_firing(Some(attack(stack("minecraft:stick", 3))));
        let Value::Host(two) = hand(&mut host, "2.1", MAIN).unwrap() else {
            panic!()
        };
        assert_eq!(one.same_object(&two), None);
        let receiver = Value::Host(two.clone());
        let eq = method(ITEM_STACK, ("equals", "(Ljava/lang/Object;)Z"));
        assert_eq!(
            host.clicked_stack_call(&receiver, &eq, &[Value::Host(two.clone())])
                .unwrap()
                .unwrap(),
            Value::Int(1)
        );
        assert!(
            host.clicked_stack_call(&receiver, &eq, &[Value::Host(one.clone())])
                .unwrap()
                .is_err()
        );
        assert!(
            host.clicked_stack_call(&receiver, &method(ITEM_STACK, ("hashCode", "()I")), &[])
                .unwrap()
                .is_err()
        );
        assert!(!host.held_stack_in_firing(&one));
        assert!(host.held_stack_in_firing(&two));
        host.set_game_event_firing(Some(attack(stack("minecraft:apple", 1))));
        let Value::Host(apple) = hand(&mut host, "2.1", MAIN).unwrap() else {
            panic!()
        };
        assert_eq!(one.same_object(&apple), Some(false));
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
                let which = if name == MAIN {
                    "MAIN_HAND"
                } else {
                    "OFF_HAND"
                };
                for owner in RECEIVERS {
                    let arg = Value::Ref(Some(format!("{HAND_ENUM}{which}")));
                    let by_hand = host
                        .invoke_instance(&method(owner, (IN_HAND, BY_HAND)), &player("2.1"), &[arg])
                        .unwrap();
                    assert_eq!(by_hand, read, "{owner}");
                }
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

    /// An attack by Alex, whose main hand the game read as `main` (`None`: empty or unreadable).
    fn attack(main: Option<FacadeStack>) -> EventFiring {
        let from = click(Some([main, None]));
        let context = EventContext {
            pos: None,
            face: None,
            off_hand: None,
            ..from.context.clone()
        };
        EventFiring::new(GameEvent::AttackEntity, from.facade, context)
    }

    /// `player.getItemInHand(InteractionHand.<name>)`.
    fn in_hand(host: &mut StdHost, life: &str, name: &str) -> Option<Value> {
        let hand = Value::Ref(Some(format!("{HAND_ENUM}{name}")));
        host.invoke_instance(&method(LIVING, (IN_HAND, BY_HAND)), &player(life), &[hand])
            .ok()
    }

    /// `stack.is(value)`, through the class that declares it.
    fn is(host: &mut StdHost, stack: &Value, value: Value) -> Option<bool> {
        match host.invoke_instance(&method(TYPED[1], IS), stack, &[value]) {
            Ok(Value::Int(same)) => Some(same != 0),
            Err(NativeError::UnknownHostCall(_)) => None,
            other => panic!("{other:?}"),
        }
    }

    fn item(id: &str) -> Value {
        crate::runtime::game_object::server_value(format!("{ITEM}{id}"))
    }

    fn tagged_click(off: bool, member: bool) -> EventFiring {
        let mut firing = click(Some([
            stack("minecraft:bread", 1),
            stack("minecraft:torch", 2),
        ]));
        firing.context.off_hand = Some(off);
        firing.context.clicked_item_tags =
            Some(Arc::new([("minecraft:axes".into(), member)].into()));
        // As an embedder that had proven them would say, so that what else refuses is seen.
        firing.context.tags_proven = true;
        firing
    }

    fn axes() -> Value {
        crate::runtime::vanilla_values::captured_tag_static(&method(
            "net/minecraft/tags/ItemTags",
            ("AXES", "Lnet/minecraft/tags/TagKey;"),
        ))
        .unwrap()
    }

    fn member(host: &mut StdHost, receiver: &Value, key: Value) -> Option<Value> {
        let r = method(ITEM_STACK, IN_TAG);
        match host.invoke_instance(&r, receiver, &[key]) {
            Ok(answer) => Some(answer),
            Err(NativeError::UnknownHostCall(refused)) if refused == r => None,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn only_the_clicked_stack_reads_the_current_bound_tag() {
        for (off, clicked, other) in [(false, MAIN, OFF), (true, OFF, MAIN)] {
            let mut host = host_with(tagged_click(off, false));
            let old = hand(&mut host, "2.1", clicked).unwrap();
            assert_eq!(member(&mut host, &old, axes()), Some(Value::Int(0)));
            assert_eq!(hand(&mut host, "2.1", clicked).unwrap(), old);
            let unread = hand(&mut host, "2.1", other).unwrap();
            assert_eq!(member(&mut host, &unread, axes()), None);
            // Reloading data can change membership even with the same item and player.
            host.set_game_event_firing(Some(tagged_click(off, true)));
            let new = hand(&mut host, "2.1", clicked).unwrap();
            assert_eq!(member(&mut host, &new, axes()), Some(Value::Int(1)));
            assert_eq!(member(&mut host, &old, axes()), None);
        }
    }

    /// The facts a game server's own tags give, which are not Fabric's: the clicked stack of
    /// either hand is counted whether they list it in the tag or not.
    #[test]
    fn tags_not_proven_fabrics_are_counted() {
        for (off, clicked) in [(false, MAIN), (true, OFF)] {
            for listed in [false, true] {
                let mut firing = tagged_click(off, listed);
                firing.context.tags_proven = false;
                let mut host = host_with(firing);
                let read = hand(&mut host, "2.1", clicked).unwrap();
                assert_eq!(member(&mut host, &read, axes()), None);
            }
        }
    }

    #[test]
    fn missing_tag_facts_or_a_different_registry_never_answer_false() {
        let mut unbound = tagged_click(false, false);
        unbound.context.clicked_item_tags = Some(Arc::default());
        let mut empty = tagged_click(false, false);
        empty.context.held.as_mut().unwrap().main_hand = None;
        for f in [
            unbound,
            empty,
            click(Some([stack("minecraft:bread", 1), None])),
            attack(stack("minecraft:bread", 1)),
        ] {
            let mut host = host_with(f);
            let read = hand(&mut host, "2.1", MAIN).unwrap();
            assert_eq!(member(&mut host, &read, axes()), None);
        }
        let block = crate::runtime::vanilla_values::captured_tag_static(&method(
            "net/minecraft/tags/BlockTags",
            ("DRAGON_IMMUNE", "Lnet/minecraft/tags/TagKey;"),
        ))
        .unwrap();
        let mut f = tagged_click(false, false);
        f.context.clicked_item_tags =
            Some(Arc::new([("minecraft:dragon_immune".into(), true)].into()));
        let mut host = host_with(f);
        let read = hand(&mut host, "2.1", MAIN).unwrap();
        assert_eq!(member(&mut host, &read, block), None);

        let mut host = host_with(tagged_click(false, false));
        let Value::Host(read) = hand(&mut host, "2.1", MAIN).unwrap() else {
            panic!()
        };
        let raw = Value::Host(HostRef::new(HostKind::GameTransient, read.key()));
        assert_eq!(member(&mut host, &raw, axes()), None);
    }

    /// Kiwi's `KUtil.onAttackEntity`: `player.getItemInHand(hand).is(Items.END_PORTAL_FRAME)`.
    #[test]
    fn an_attack_reads_the_main_hand_and_its_item() {
        const FRAME: &str = "minecraft:end_portal_frame";
        for (held, same) in [(FRAME, true), ("minecraft:stick", false)] {
            let mut host = host_with(attack(stack(held, 3)));
            let read = in_hand(&mut host, "2.1", "MAIN_HAND").unwrap();
            assert_eq!(hand(&mut host, "2.1", MAIN).as_ref(), Some(&read));
            let field = host
                .get_static(&MethodRef {
                    owner: "net/minecraft/world/item/Items".into(),
                    name: "END_PORTAL_FRAME".into(),
                    descriptor: "Lnet/minecraft/world/item/Item;".into(),
                })
                .unwrap();
            assert_eq!(is(&mut host, &read, field), Some(same), "{held}");
            assert_eq!(is(&mut host, &read, Value::Ref(None)), Some(false));
            assert_eq!(
                ask(&mut host, &read, ITEM_STACK, COUNT),
                Some(Value::Int(3))
            );
            assert_eq!(host.unknown_host_call_count(), 0);
        }
    }

    #[test]
    fn an_attack_refuses_what_the_game_did_not_prove() {
        let bread = || stack("minecraft:bread", 2);
        // An empty slot and an unreadable one look alike, and the off hand is not read.
        let mut host = host_with(attack(None));
        assert_eq!(in_hand(&mut host, "2.1", "MAIN_HAND"), None);
        let mut host = host_with(attack(bread()));
        assert_eq!(in_hand(&mut host, "2.1", "OFF_HAND"), None);
        assert_eq!(hand(&mut host, "2.1", OFF), None);
        // The body from before a respawn, and another login's.
        for life in ["2.0", "1.1"] {
            assert_eq!(in_hand(&mut host, life, "MAIN_HAND"), None, "{life}");
        }
        assert_eq!(
            ask(&mut host, &player("2.1"), PLAYER, ("isCreative", "()Z")),
            None
        );
        // Another player's attack.
        let mut theirs = attack(bread());
        theirs.context.player = Some(7);
        assert_eq!(in_hand(&mut host_with(theirs), "2.1", "MAIN_HAND"), None);
        // An object the host can't name as an item.
        let mut host = host_with(attack(bread()));
        let read = in_hand(&mut host, "2.1", "MAIN_HAND").unwrap();
        let other = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
        assert_eq!(is(&mut host, &read, other), None);
        // That refused call may have changed the hand, as any call on a stack may.
        assert_eq!(in_hand(&mut host, "2.1", "MAIN_HAND"), None);
        // A stack kept from one attack is not the next one's.
        host.set_game_event_firing(Some(attack(bread())));
        let old = in_hand(&mut host, "2.1", "MAIN_HAND").unwrap();
        host.set_game_event_firing(Some(attack(bread())));
        assert_ne!(in_hand(&mut host, "2.1", "MAIN_HAND").unwrap(), old);
        assert_eq!(is(&mut host, &old, item("minecraft:bread")), None);
        // A block click can read the stack, but still cannot compare its type.
        let mut host = host_with(click(Some([bread(), None])));
        let read = in_hand(&mut host, "2.1", "MAIN_HAND").unwrap();
        assert_eq!(is(&mut host, &read, item("minecraft:bread")), None);
    }

    /// A Mixin on `getItemInHand` or on the inherited `is` refuses that read.
    #[test]
    fn a_mixin_on_an_attacks_reads_refuses() {
        let source = |class: &str, target: &str, on: &str| {
            let (field, store) = if class == "Store" {
                ("@Shadow private java.util.Set<?> tags;", "tags = null;")
            } else {
                ("", "")
            };
            format!(
                "package demo; import org.spongepowered.asm.mixin.*; \
                 import org.spongepowered.asm.mixin.injection.*; \
                 import org.spongepowered.asm.mixin.injection.callback.*; \
                 @Mixin(targets = \"{}\") public class {class} {{ {field} \
                 @Inject(method = \"{on}\", at = @At(\"HEAD\")) \
                 private void h(CallbackInfo ci) {{ {store} }} }}",
                target.replace('/', ".")
            )
        };
        let cases = [
            ("InHand", LIVING, IN_HAND, (false, false)),
            ("Typed", TYPED[1], IS.0, (true, false)),
            ("Instance", TYPED[0], IS.0, (true, false)),
            (
                "Bind",
                "net/minecraft/core/Holder$Reference",
                "bindTags",
                (true, true),
            ),
            (
                "Tag",
                ITEM_STACK,
                "is(Lnet/minecraft/tags/TagKey;)Z",
                (true, true),
            ),
            (
                "Store",
                "net/minecraft/core/Holder$Reference",
                "bindValue",
                (true, true),
            ),
            ("Tick", LIVING, "baseTick", (true, true)),
        ];
        let sources = cases.map(|(class, target, on, _)| {
            (format!("demo/{class}.java"), source(class, target, on))
        });
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(compiled) = javac("attack-hand", &sources) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = compiled
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        for (class, target, _, expected) in cases {
            let rows: BTreeMap<String, BTreeSet<String>> =
                [(format!("demo/{class}"), [target.to_owned()].into())].into();
            let selection = Selection::build(&rows, vec![], &|name| classes.get(name));
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            host.set_game_event_firing(Some(attack(stack("minecraft:bread", 2))));
            let read = in_hand(&mut host, "2.1", "MAIN_HAND");
            let same = read
                .as_ref()
                .and_then(|read| is(&mut host, read, item("minecraft:bread")));
            assert_eq!((read.is_some(), same == Some(true)), expected, "{class}");
            host.set_game_event_firing(Some(tagged_click(false, true)));
            let read = in_hand(&mut host, "2.1", "MAIN_HAND");
            assert_eq!(read.is_some(), expected.0, "{class}");
            let answer = read.and_then(|read| member(&mut host, &read, axes()));
            assert_eq!(
                answer,
                (class == "Tick").then_some(Value::Int(1)),
                "{class}"
            );
        }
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
                let unread = if other == OFF {
                    "OFF_HAND"
                } else {
                    "MAIN_HAND"
                };
                assert_eq!(in_hand(&mut host, "2.1", unread), None);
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
            assert_eq!(
                in_hand(&mut host_with(firing.clone()), "2.1", "MAIN_HAND"),
                None
            );
            for name in [MAIN, OFF] {
                let mut host = host_with(firing.clone());
                assert_eq!(hand(&mut host, "2.1", name), None, "{name}");
            }
        }
        // The object from before a respawn, another login's, and a life not lived yet.
        for life in ["2.0", "1.1", "2.2"] {
            let mut host = host_with(bread());
            assert_eq!(hand(&mut host, life, MAIN), None, "{life}");
            assert_eq!(in_hand(&mut host, life, "MAIN_HAND"), None, "{life}");
        }
        for arg in [
            Value::Ref(None),
            Value::Ref(Some(format!("{HAND_ENUM}OTHER"))),
        ] {
            let mut host = host_with(bread());
            let read = method(PLAYER, (IN_HAND, BY_HAND));
            assert!(matches!(
                host.invoke_instance(&read, &player("2.1"), &[arg]),
                Err(NativeError::UnknownHostCall(_))
            ));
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
            assert_eq!(
                in_hand(&mut host, "2.1", "MAIN_HAND").is_none(),
                ends,
                "{r:?}"
            );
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

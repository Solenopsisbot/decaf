//! What the player breaking a block holds (`Player.getMainHandItem()`), for a Fabric
//! `PlayerBlockBreakEvents.BEFORE` listener that is proven to keep no stack.
//!
//! FallingTree's `isPlayerInRightState` asks the main hand on every break: `getItem()`,
//! `is(ItemTags.AXES)`, and for anything else `isCorrectToolForDrops` of an oak log. For an axe it
//! goes on to `isDamageableItem()`, `getMaxDamage()` and `getDamageValue()`.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar): `getMainHandItem` is `facade_held.rs`'
//! subject. `is(TagKey)` is `TypedInstance`'s, `typeHolder().is(tag)`. `isDamageableItem` is
//! `has(MAX_DAMAGE) && !has(UNBREAKABLE) && has(DAMAGE)`, `getMaxDamage` the first of those or 0,
//! `getDamageValue` the last, clamped to it. `isCorrectToolForDrops` is
//! `getItem().isCorrectToolForDrops(this, state)`, which no vanilla item overrides: the stack's
//! `Tool` answers.
//!
//! **What the façade does:**
//!
//! - **Opt-in.** The hand answers only while [`StdHost::admit_break_hand`] is on, which the JVM
//!   bridge sets for a listener whose classes are known to let no stack escape
//!   (`decaf.rt.StackCallbacks`, `bridge/stack_window.rs`). Every other listener is refused as
//!   before, whatever the game read, and so is the interpreter. The admission is on the host's own
//!   copy of the firing, so it ends with the listener.
//! - **The facts** are [`BreakHand`], read by the game as the firing starts
//!   (`mod/src/server_facts.rs`). An empty slot and an unreadable one look alike there, so neither
//!   answers. A part of it the game did not give refuses alone.
//! - **One stack per break**, `game/stack/<uuid>/click/<n>/main`, with the identity rules of
//!   `facade_held.rs`: the same object within the break, unknown against another break's.
//! - **What it answers.** `isEmpty`, `getCount`, `getItem`, `toString` and the damage reads.
//! - **`is(TagKey)` and `isCorrectToolForDrops` are counted.** Both are decided by tags, and the
//!   game server's tags are not the ones Fabric binds, so the game reads neither fact. They answer
//!   only from facts proven to be Fabric's ([`crate::runtime::events::EventContext::tags_proven`]), which
//!   no embedder can show yet. Such a tool is judged against the default oak log state alone,
//!   and only for a vanilla item, since a mod's `Item` may override the method.
//! - **When it refuses** (counted): the off hand, another player, life, login or event, every
//!   other call, and everything after a call that may have changed the hand and had no answer
//!   ([`StdHost::note_unanswered_world_call`]).
//! - **Mixins.** None may touch the methods above or the component reads beneath them.

use crate::runtime::events::{EventFiring, GameEvent};
use crate::runtime::facade_held::{is_read, parts};
use crate::runtime::facade_world::{FacadeStack, STACK, event_stack_identity, filled, stack_member};
use crate::runtime::game_object::handle_key;
use crate::runtime::server_values::DEFAULT_BLOCK_STATE;
use crate::runtime::{MethodRef, NativeError, StdHost, Value};
use std::collections::BTreeSet;

/// The main hand of the player breaking a block, as the game read it when the firing started.
#[derive(Clone, Debug, PartialEq)]
pub struct BreakHand {
    /// Never empty: a slot that gave no stack proves nothing.
    pub stack: FacadeStack,
    /// Every item tag bound to the item now (`minecraft:axes`). `None`: not read. An answer
    /// only under [`crate::runtime::events::EventContext::tags_proven`].
    pub tags: Option<BTreeSet<String>>,
    pub durability: Durability,
    /// `ItemStack.isCorrectToolForDrops` of the default oak log state, which the tool's rules
    /// decide by block tags. `None`: not read. Answered as `tags` is.
    pub cuts_oak_log: Option<bool>,
}

/// Whether a stack takes damage, and how much it has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Durability {
    #[default]
    Unknown,
    /// `isDamageableItem()` is false.
    None,
    /// `getMaxDamage()`, and the stored damage before `getDamageValue()` clamps it.
    Worn { max: i32, damage: i32 },
}

const ITEM_STACK: &str = "net/minecraft/world/item/ItemStack";
const TYPED: &str = "net/minecraft/core/TypedInstance";
const HOLDER: &str = "net/minecraft/core/Holder$Reference";
const ITEM_REGISTRY: &str = "minecraft:item";
const OAK_LOG: &str = "minecraft:oak_log";

const IN_TAG: (&str, &str) = ("is", "(Lnet/minecraft/tags/TagKey;)Z");
const DAMAGEABLE: (&str, &str) = ("isDamageableItem", "()Z");
const MAX_DAMAGE: (&str, &str) = ("getMaxDamage", "()I");
const DAMAGE: (&str, &str) = ("getDamageValue", "()I");
const CORRECT: (&str, &str) = (
    "isCorrectToolForDrops",
    "(Lnet/minecraft/world/level/block/state/BlockState;)Z",
);

type Method = (&'static str, &'static str, &'static str);

/// What `stack.is(tag)` runs besides `ItemStack.typeHolder`.
const TAG_READS: &[Method] = &[
    (TYPED, IN_TAG.0, IN_TAG.1),
    ("net/minecraft/world/item/ItemInstance", IN_TAG.0, IN_TAG.1),
    (HOLDER, IN_TAG.0, IN_TAG.1),
    (HOLDER, "boundTags", "()Ljava/util/Set;"),
];

/// What reads one of a stack's components.
const COMPONENT_READS: &[Method] = {
    const PARTS: &str = "net/minecraft/core/component/DataComponentHolder";
    const GETTER: &str = "net/minecraft/core/component/DataComponentGetter";
    const MAP: &str = "net/minecraft/core/component/DataComponentMap";
    const PATCHED: &str = "net/minecraft/core/component/PatchedDataComponentMap";
    const GET: (&str, &str) = (
        "get",
        "(Lnet/minecraft/core/component/DataComponentType;)Ljava/lang/Object;",
    );
    const HAS: (&str, &str) = ("has", "(Lnet/minecraft/core/component/DataComponentType;)Z");
    const OR: (&str, &str) = (
        "getOrDefault",
        "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Ljava/lang/Object;",
    );
    &[
        (
            ITEM_STACK,
            "getComponents",
            "()Lnet/minecraft/core/component/DataComponentMap;",
        ),
        (ITEM_STACK, GET.0, GET.1),
        (ITEM_STACK, HAS.0, HAS.1),
        (ITEM_STACK, OR.0, OR.1),
        (PARTS, GET.0, GET.1),
        (PARTS, HAS.0, HAS.1),
        (PARTS, OR.0, OR.1),
        (GETTER, OR.0, OR.1),
        (MAP, HAS.0, HAS.1),
        (MAP, OR.0, OR.1),
        (PATCHED, GET.0, GET.1),
        (PATCHED, HAS.0, HAS.1),
        (PATCHED, OR.0, OR.1),
    ]
};

const DURABILITY_READS: &[Method] = &[
    (ITEM_STACK, DAMAGEABLE.0, DAMAGEABLE.1),
    (ITEM_STACK, MAX_DAMAGE.0, MAX_DAMAGE.1),
    (ITEM_STACK, DAMAGE.0, DAMAGE.1),
];

/// What judges a tool, besides its components.
const TOOL_READS: &[Method] = &[
    (
        "net/minecraft/world/item/Item",
        "isCorrectToolForDrops",
        "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/block/state/BlockState;)Z",
    ),
    (
        "net/minecraft/world/item/component/Tool",
        "isCorrectForDrops",
        CORRECT.1,
    ),
    (TYPED, "is", "(Lnet/minecraft/core/HolderSet;)Z"),
];

/// Whether the firing carries what a breaking player holds, for a listener that may read it.
pub(crate) fn holds_hand(firing: &EventFiring) -> bool {
    firing.event == GameEvent::BlockBreakBefore && firing.context.break_hand.is_some()
}

fn boolean(value: bool) -> Value {
    Value::Int(i32::from(value))
}

impl StdHost {
    /// Let the running `BlockBreakBefore` listener read the breaking player's main hand, or stop
    /// it. Only for a listener that is known to keep none of the stacks it reads. It ends with the
    /// listener in any case.
    #[doc(hidden)]
    pub fn admit_break_hand(&mut self, admitted: bool) {
        if let Some(firing) = self.game_event.as_deref_mut() {
            firing.break_hand_admitted = admitted && holds_hand(firing);
        }
    }

    /// The running break, if its listener may read the hand.
    fn admitted_break(&self) -> Option<&EventFiring> {
        self.game_event
            .as_deref()
            .filter(|firing| firing.break_hand_admitted && holds_hand(firing))
    }

    /// Whether `r` reads the main hand in a firing whose listener may.
    pub(crate) fn reads_break_hand(&self, r: &MethodRef) -> bool {
        is_read(r) && r.name == "getMainHandItem" && self.admitted_break().is_some()
    }

    /// What `uuid` breaks the block with, while it is as the game read it.
    fn break_hand_of(&self, uuid: u128) -> Option<&BreakHand> {
        let firing = self.admitted_break()?;
        let hand = firing.context.break_hand.as_ref()?;
        let current = firing.context.player == Some(uuid)
            && !firing.hand_call_unanswered
            && !self.failed_server_attempt();
        (current && filled(Some(&hand.stack)).is_some()).then_some(hand)
    }

    /// The stack [`Self::break_hand_of`] says `uuid` holds.
    pub(crate) fn break_stack_of(&self, uuid: u128) -> Option<&FacadeStack> {
        self.break_hand_of(uuid).map(|hand| &hand.stack)
    }

    /// The answer to a call [`Self::reads_break_hand`] accepts on the player object `receiver`, or
    /// `None` when it must refuse (module docs).
    pub(crate) fn breaking_hand_item(
        &self,
        receiver: &Value,
        uuid: u128,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        if !args.is_empty() || self.unavailable_server_read(receiver, r) {
            return None;
        }
        let firing = self.admitted_break()?;
        let player = firing.facade.players.iter().find(|p| p.uuid == uuid)?;
        let current = crate::runtime::game_object::listed_player(player);
        if player.session == 0 || handle_key(&current) != Some(handle_key(receiver)?) {
            return None;
        }
        let stack = self.break_stack_of(uuid)?;
        self.hand_read_kept(r, false, false).then(|| {
            let key = format!("{STACK}{uuid:032x}/click/{}/main", firing.click);
            Value::Host(crate::runtime::HostRef::event_stack(key, &stack.item))
        })
    }

    /// A call on the stack of the running break, or `None` when `text` names no such stack.
    pub(crate) fn breaking_stack_call(
        &self,
        text: &str,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let (uuid, click, off) = parts(text)?;
        if off || self.admitted_break()?.click != click {
            return None;
        }
        if let Some(result) = event_stack_identity(text, r, args) {
            return Some(result);
        }
        let answer = self
            .break_hand_of(uuid)
            .filter(|_| self.stack_read_kept(r))
            .and_then(|hand| self.break_stack_answer(hand, r, args));
        Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())))
    }

    fn break_stack_answer(&self, hand: &BreakHand, r: &MethodRef, args: &[Value]) -> Option<Value> {
        // The tag facts answer only when they are Fabric's (module docs).
        let proven = self
            .admitted_break()
            .is_some_and(|firing| firing.context.tags_proven);
        let kept = |reads: &[Method]| {
            reads.iter().all(|(owner, name, descriptor)| {
                self.game_method_untouched(owner, name, descriptor, &|_| false)
            })
        };
        let call = (r.name.as_str(), r.descriptor.as_str());
        match args {
            [tag] if call == IN_TAG => {
                let (registry, tag) = crate::runtime::recipe_models::tag_key_parts(tag)?;
                let tags = hand.tags.as_ref()?;
                (registry == ITEM_REGISTRY && proven && kept(TAG_READS))
                    .then(|| boolean(tags.contains(&tag)))
            }
            [state] if call == CORRECT => {
                let oak =
                    crate::runtime::game_object::text(state)?.strip_prefix(DEFAULT_BLOCK_STATE)? == OAK_LOG;
                let vanilla = hand.stack.item.starts_with("minecraft:");
                let correct = hand.cuts_oak_log?;
                (oak && vanilla && proven && kept(COMPONENT_READS) && kept(TOOL_READS))
                    .then(|| boolean(correct))
            }
            [] if [DAMAGEABLE, MAX_DAMAGE, DAMAGE].contains(&call) => {
                if !kept(COMPONENT_READS) || !kept(DURABILITY_READS) {
                    return None;
                }
                match hand.durability {
                    Durability::Unknown => None,
                    Durability::None => (call == DAMAGEABLE).then(|| boolean(false)),
                    Durability::Worn { max, damage } => Some(match call {
                        DAMAGEABLE => boolean(true),
                        MAX_DAMAGE => Value::Int(max),
                        _ => Value::Int(damage.clamp(0, max.max(0))),
                    }),
                }
            }
            [] => stack_member(Some(&hand.stack), r).ok(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, FacadePlayer, GameListener};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, Host, HostKind, HostRef, Selection};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const PLAYER: &str = "net/minecraft/world/entity/player/Player";
    const LIVING: &str = "net/minecraft/world/entity/LivingEntity";
    const MAIN: (&str, &str) = ("getMainHandItem", "()Lnet/minecraft/world/item/ItemStack;");
    const OFF: (&str, &str) = ("getOffhandItem", MAIN.1);
    const COUNT: (&str, &str) = ("getCount", "()I");
    const EQUALS: (&str, &str) = ("equals", "(Ljava/lang/Object;)Z");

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

    fn holding(item: &str, tags: &[&str], durability: Durability, cuts: bool) -> BreakHand {
        BreakHand {
            stack: FacadeStack {
                item: item.into(),
                count: 1,
            },
            tags: Some(tags.iter().map(ToString::to_string).collect()),
            durability,
            cuts_oak_log: Some(cuts),
        }
    }

    fn axe() -> BreakHand {
        let worn = Durability::Worn {
            max: 250,
            damage: 7,
        };
        holding("minecraft:iron_axe", &["minecraft:axes"], worn, true)
    }

    /// Alex (session 2, life 1) in a firing of `event` with `hand`.
    fn firing(event: GameEvent, hand: Option<BreakHand>) -> EventFiring {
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
            block: Some("minecraft:oak_log".into()),
            break_hand: hand,
            ..EventContext::default()
        };
        EventFiring::new(event, facade.into(), context)
    }

    fn breaking(hand: BreakHand) -> EventFiring {
        let mut firing = firing(GameEvent::BlockBreakBefore, Some(hand));
        // As an embedder that had proven the tags would say, so that what else refuses is seen.
        firing.context.tags_proven = true;
        firing
    }

    fn admitted(firing: EventFiring) -> StdHost {
        // Object methods go through host_object_method before the event facade.
        // A counted unknown must raise here, even when its result is primitive.
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.set_game_event_firing(Some(firing));
        host.admit_break_hand(true);
        host
    }

    /// The answer, or `None` for a refusal, which names the call.
    fn ask(
        host: &mut StdHost,
        receiver: &Value,
        owner: &str,
        call: (&str, &str),
        args: &[Value],
    ) -> Option<Value> {
        let r = method(owner, call);
        match host.invoke_instance(&r, receiver, args) {
            Ok(answer) => Some(answer),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn hand(host: &mut StdHost) -> Option<Value> {
        ask(host, &player("2.1"), PLAYER, MAIN, &[])
    }

    fn on(host: &mut StdHost, stack: &Value, call: (&str, &str), args: &[Value]) -> Option<i32> {
        match ask(host, stack, ITEM_STACK, call, args)? {
            Value::Int(answer) => Some(answer),
            other => panic!("{other:?}"),
        }
    }

    fn tag(owner: &str, name: &str) -> Value {
        crate::runtime::vanilla_values::captured_tag_static(&MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "Lnet/minecraft/tags/TagKey;".into(),
        })
        .unwrap()
    }

    fn axes() -> Value {
        tag("net/minecraft/tags/ItemTags", "AXES")
    }

    /// `Blocks.<field>.defaultBlockState()`, as a mod reads it.
    fn default_state(host: &mut StdHost, field: &str) -> Value {
        let block = host
            .get_static(&MethodRef {
                owner: "net/minecraft/world/level/block/Blocks".into(),
                name: field.into(),
                descriptor: "Lnet/minecraft/world/level/block/Block;".into(),
            })
            .unwrap();
        let call = (
            "defaultBlockState",
            "()Lnet/minecraft/world/level/block/state/BlockState;",
        );
        ask(
            host,
            &block,
            "net/minecraft/world/level/block/Block",
            call,
            &[],
        )
        .unwrap()
    }

    /// FallingTree's own calls, in its order, for an axe and for a pickaxe.
    #[test]
    fn an_admitted_listener_reads_the_tool() {
        let worn = Durability::Worn {
            max: 250,
            damage: 0,
        };
        let pick = holding(
            "minecraft:iron_pickaxe",
            &["minecraft:pickaxes"],
            worn,
            false,
        );
        for (held, is_axe, damage) in [(axe(), 1, 7), (pick, 0, 0)] {
            let item = format!("game/item/{}", held.stack.item);
            let mut host = admitted(breaking(held));
            let stack = hand(&mut host).unwrap();
            assert_eq!(hand(&mut host).as_ref(), Some(&stack));
            let Value::Host(handle) = &stack else {
                panic!("{stack:?}")
            };
            assert!(host.held_stack_in_firing(handle));
            let get = ("getItem", "()Lnet/minecraft/world/item/Item;");
            assert_eq!(
                ask(&mut host, &stack, ITEM_STACK, get, &[]),
                crate::runtime::game_object::value(&item)
            );
            assert_eq!(on(&mut host, &stack, IN_TAG, &[axes()]), Some(is_axe));
            let through = ask(&mut host, &stack, TYPED, IN_TAG, &[axes()]);
            assert_eq!(through, Some(Value::Int(is_axe)));
            let oak = default_state(&mut host, "OAK_LOG");
            assert_eq!(on(&mut host, &stack, CORRECT, &[oak]), Some(is_axe));
            assert_eq!(on(&mut host, &stack, DAMAGEABLE, &[]), Some(1));
            assert_eq!(on(&mut host, &stack, MAX_DAMAGE, &[]), Some(250));
            assert_eq!(on(&mut host, &stack, DAMAGE, &[]), Some(damage));
            assert_eq!(on(&mut host, &stack, ("isEmpty", "()Z"), &[]), Some(0));
            assert_eq!(on(&mut host, &stack, COUNT, &[]), Some(1));
            assert_eq!(host.unknown_host_call_count(), 0);
        }
    }

    /// The game's read alone opens nothing: only the admission does, for its own listener.
    #[test]
    fn a_listener_that_is_not_admitted_is_refused() {
        let server = crate::runtime::game_object::server_value("game/server".into());
        let listener = GameListener::fabric_in_jvm(GameEvent::BlockBreakBefore, server).unwrap();
        let mut host = StdHost::with_counted_history();
        let mut before = breaking(axe());
        let call = listener.enter(&mut before, &mut host).unwrap().unwrap();
        assert!(host.holds_clicked_state());
        assert_eq!(hand(&mut host), None);
        listener.leave(call, &mut before, &mut host);

        let call = listener.enter(&mut before, &mut host).unwrap().unwrap();
        host.admit_break_hand(true);
        let stack = hand(&mut host).unwrap();
        host.admit_break_hand(false);
        assert_eq!(hand(&mut host), None);
        assert_eq!(on(&mut host, &stack, COUNT, &[]), None);
        host.admit_break_hand(true);
        listener.leave(call, &mut before, &mut host);
        assert_eq!(on(&mut host, &stack, COUNT, &[]), None);

        // The next listener of the same break is not admitted with it.
        let call = listener.enter(&mut before, &mut host).unwrap().unwrap();
        assert_eq!(hand(&mut host), None);
        assert_eq!(on(&mut host, &stack, COUNT, &[]), None);
        listener.leave(call, &mut before, &mut host);
    }

    #[test]
    fn hands_the_game_did_not_prove_refuse() {
        // Empty and unreadable are one.
        let mut host = admitted(firing(GameEvent::BlockBreakBefore, None));
        assert_eq!(hand(&mut host), None);
        let mut nothing = axe();
        nothing.stack.count = 0;
        assert_eq!(hand(&mut admitted(breaking(nothing))), None);
        for event in [
            GameEvent::BlockBreakAfter,
            GameEvent::BlockBreakCanceled,
            GameEvent::AttackBlock,
            GameEvent::AttackEntity,
        ] {
            let mut host = admitted(firing(event, Some(axe())));
            assert!(!host.reads_break_hand(&method(PLAYER, MAIN)), "{event:?}");
            assert_eq!(hand(&mut host), None, "{event:?}");
        }
        // Another player's break, a player who is not listed, an old life and an old login.
        let mut theirs = breaking(axe());
        theirs.context.player = Some(7);
        assert_eq!(hand(&mut admitted(theirs)), None);
        let mut unlisted = breaking(axe());
        unlisted.facade = EventFacade::default().into();
        assert_eq!(hand(&mut admitted(unlisted)), None);
        for life in ["2.0", "1.1", "2.2"] {
            let mut host = admitted(breaking(axe()));
            let answer = ask(&mut host, &player(life), PLAYER, MAIN, &[]);
            assert_eq!(answer, None, "{life}");
        }
        let mut host = admitted(breaking(axe()));
        assert_eq!(ask(&mut host, &player("2.1"), PLAYER, OFF, &[]), None);
    }

    /// The tags a game server's own facts hold are not Fabric's, so neither the tag nor the tool
    /// answers from them, whether they would say yes or no. The rest of the stack does.
    #[test]
    fn tags_not_proven_fabrics_are_counted() {
        for (held, listed) in [
            (axe(), true),
            (
                holding(
                    "minecraft:iron_pickaxe",
                    &["minecraft:pickaxes"],
                    Durability::None,
                    false,
                ),
                false,
            ),
        ] {
            assert_eq!(
                held.tags.as_ref().unwrap().contains("minecraft:axes"),
                listed
            );
            for call in [IN_TAG, CORRECT] {
                let mut unproven = breaking(held.clone());
                unproven.context.tags_proven = false;
                let mut host = admitted(unproven);
                let stack = hand(&mut host).unwrap();
                let args = if call == IN_TAG {
                    vec![axes()]
                } else {
                    vec![default_state(&mut host, "OAK_LOG")]
                };
                assert_eq!(on(&mut host, &stack, call, &args), None, "{call:?}");
            }
            let mut unproven = breaking(held);
            unproven.context.tags_proven = false;
            let mut host = admitted(unproven);
            let stack = hand(&mut host).unwrap();
            assert_eq!(on(&mut host, &stack, COUNT, &[]), Some(1));
        }
    }

    /// Each part the game left out refuses, and none reads as false or zero.
    #[test]
    fn an_unread_part_refuses_alone() {
        let hands = [
            BreakHand {
                tags: None,
                ..axe()
            },
            BreakHand {
                durability: Durability::Unknown,
                ..axe()
            },
            BreakHand {
                cuts_oak_log: None,
                ..axe()
            },
        ];
        for (missing, held) in hands.into_iter().enumerate() {
            let calls = [IN_TAG, DAMAGEABLE, CORRECT];
            for (asked, call) in calls.into_iter().enumerate() {
                let mut host = admitted(breaking(held.clone()));
                let stack = hand(&mut host).unwrap();
                let args = match call {
                    IN_TAG => vec![axes()],
                    CORRECT => vec![default_state(&mut host, "OAK_LOG")],
                    _ => vec![],
                };
                let answer = on(&mut host, &stack, call, &args);
                assert_eq!(answer.is_none(), asked == missing, "{missing} {call:?}");
            }
        }
        // Not damageable: how much it would take is not carried.
        let mut stick = axe();
        stick.durability = Durability::None;
        let mut host = admitted(breaking(stick));
        let stack = hand(&mut host).unwrap();
        assert_eq!(on(&mut host, &stack, DAMAGEABLE, &[]), Some(0));
        assert_eq!(on(&mut host, &stack, MAX_DAMAGE, &[]), None);
        // `getDamageValue` clamps.
        let mut spent = axe();
        spent.durability = Durability::Worn {
            max: 250,
            damage: 999,
        };
        let mut host = admitted(breaking(spent));
        let stack = hand(&mut host).unwrap();
        assert_eq!(on(&mut host, &stack, DAMAGE, &[]), Some(250));
    }

    #[test]
    fn what_the_stack_cannot_prove_refuses() {
        let block_tag = tag("net/minecraft/tags/BlockTags", "DRAGON_IMMUNE");
        let oak = "game/default-block-state/minecraft:oak_log";
        let stone = "game/default-block-state/minecraft:stone";
        let state = |key: &str| crate::runtime::game_object::server_value(key.into());
        for (held, call, args) in [
            (axe(), IN_TAG, vec![block_tag]),
            (axe(), IN_TAG, vec![Value::Ref(None)]),
            (axe(), CORRECT, vec![state(stone)]),
            (axe(), CORRECT, vec![Value::Ref(None)]),
            (
                holding("demo:axe", &["minecraft:axes"], Durability::None, true),
                CORRECT,
                vec![state(oak)],
            ),
            (axe(), ("isEnchanted", "()Z"), vec![]),
            (axe(), ("getMaxStackSize", "()I"), vec![]),
            (axe(), ("hashCode", "()I"), vec![]),
        ] {
            let mut host = admitted(breaking(held));
            let stack = hand(&mut host).unwrap();
            assert_eq!(
                on(&mut host, &stack, call, &args),
                None,
                "{call:?} {args:?}"
            );
        }
    }

    /// One object in its break. Against another break's stack of the same item, unknown.
    #[test]
    fn a_stack_is_its_own_breaks() {
        let mut host = admitted(breaking(axe()));
        let old = hand(&mut host).unwrap();
        host.set_game_event_firing(Some(breaking(axe())));
        host.admit_break_hand(true);
        let new = hand(&mut host).unwrap();
        let (Value::Host(a), Value::Host(b)) = (&old, &new) else {
            panic!("{old:?} {new:?}")
        };
        assert_eq!(a.same_object(b), None);
        assert!(!host.held_stack_in_firing(a) && host.held_stack_in_firing(b));
        assert_eq!(on(&mut host, &old, COUNT, &[]), None);
        assert_eq!(
            on(&mut host, &new, EQUALS, std::slice::from_ref(&new)),
            Some(1)
        );
        assert_eq!(on(&mut host, &new, EQUALS, &[old]), None);
    }

    /// The live hand never got the write, so the listener that made it reads no hand after it.
    #[test]
    fn an_unanswered_write_ends_the_hand() {
        let hurt = "(ILnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/world/entity/EquipmentSlot;)V";
        for (owner, name, descriptor, ends) in [
            (ITEM_STACK, "hurtAndBreak", hurt, true),
            (ITEM_STACK, "shrink", "(I)V", true),
            (
                PLAYER,
                "setItemInHand",
                "(Lnet/minecraft/world/InteractionHand;Lnet/minecraft/world/item/ItemStack;)V",
                true,
            ),
            (PLAYER, "getHealth", "()F", false),
        ] {
            let mut host = admitted(breaking(axe()));
            let stack = hand(&mut host).unwrap();
            let r = method(owner, (name, descriptor));
            host.note_unanswered_world_call(&r, None, &[]);
            assert_eq!(hand(&mut host).is_none(), ends, "{name}");
            let tagged = on(&mut host, &stack, IN_TAG, &[axes()]);
            assert_eq!(tagged.is_none(), ends, "{name}");
        }
        // As a mod makes the call, and any refusal at all.
        let mut host = admitted(breaking(axe()));
        let stack = hand(&mut host).unwrap();
        let shrink = ("shrink", "(I)V");
        assert_eq!(
            ask(&mut host, &stack, ITEM_STACK, shrink, &[Value::Int(1)]),
            None
        );
        assert_eq!(hand(&mut host), None);
        let mut host = admitted(breaking(axe()));
        host.note_refused_call();
        assert_eq!(hand(&mut host), None);
    }

    /// A Mixin on a read, or on what it reads, refuses that read and no other.
    #[test]
    fn a_mixin_on_the_way_refuses() {
        const PATCHED: &str = "net/minecraft/core/component/PatchedDataComponentMap";
        // Whether the hand, its tag, its durability and its use on a log still answer.
        let cases = [
            ("Tick", LIVING, "baseTick", [true; 4]),
            ("Hand", LIVING, "getItemBySlot", [false; 4]),
            ("Typed", TYPED, "is", [true, false, true, false]),
            ("Held", HOLDER, "is", [true, false, true, true]),
            (
                "Wear",
                ITEM_STACK,
                "getMaxDamage",
                [true, true, false, true],
            ),
            ("Parts", PATCHED, "get", [true, true, false, false]),
            (
                "Tool",
                "net/minecraft/world/item/component/Tool",
                "isCorrectForDrops",
                [true, true, true, false],
            ),
        ];
        let sources = cases.map(|(class, target, on, _)| {
            (
                format!("demo/{class}.java"),
                format!(
                    "package demo; import org.spongepowered.asm.mixin.*; \
                     import org.spongepowered.asm.mixin.injection.*; \
                     import org.spongepowered.asm.mixin.injection.callback.*; \
                     @Mixin(targets = \"{}\") public class {class} {{ \
                     @Inject(method = \"{on}\", at = @At(\"HEAD\")) \
                     private void h(CallbackInfo ci) {{}} }}",
                    target.replace('/', ".")
                ),
            )
        });
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(compiled) = javac("break-hand", &sources) else {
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
            let mixins = GameMixins::Selected(Arc::new(selection));
            // A refused read may have been a write, so each is asked in a break of its own.
            let reads = [None, Some(IN_TAG), Some(DAMAGEABLE), Some(CORRECT)].map(|call| {
                let mut host = StdHost::new();
                host.install_game_mixins(mixins.clone());
                host.set_game_event_firing(Some(breaking(axe())));
                host.admit_break_hand(true);
                let Some(stack) = hand(&mut host) else {
                    return false;
                };
                let args = match call {
                    None => return true,
                    Some(IN_TAG) => vec![axes()],
                    Some(CORRECT) => vec![crate::runtime::game_object::server_value(
                        "game/default-block-state/minecraft:oak_log".into(),
                    )],
                    Some(_) => vec![],
                };
                on(&mut host, &stack, call.unwrap(), &args).is_some()
            });
            assert_eq!(reads, expected, "{class}");
        }
    }
}

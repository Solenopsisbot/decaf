//! The item frame, plain or glow, a player attacks: which class it is, four of its getters, and
//! `setInvisible`.
//!
//! Kiwi's `KUtil.onAttackEntity` asks an attacked entity `instanceof ItemFrame`, then
//! `getItem().isEmpty()`, `isNoGravity()`, `isInvulnerable()`, and later
//! `setInvisible(!isInvisible())` before it answers `SUCCESS`.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar): `ItemFrame` alone declares `getItem()`,
//! the entity data's `DATA_ITEM`, which is `ItemStack.EMPTY` in an empty frame. `Entity` alone
//! declares the others: `isNoGravity()` is `DATA_NO_GRAVITY`, `isInvisible()` is
//! `getSharedFlag(5)`, and `isInvulnerable()` is `isPermanentlyInvulnerable()` or
//! `isTemporarilyInvulnerable()`. `setInvisible(on)` is `setSharedFlag(5, on)`, which sets a byte
//! of the entity data; that calls `onSyncedDataUpdated`, which does nothing for this byte on a
//! frame. `GlowItemFrame` extends `ItemFrame` and overrides its five sounds and
//! `getFrameItemStack()` only, so all of this is its own too.
//!
//! **What the façade does:**
//!
//! - **The class.** The entity a firing names with the kind `minecraft:item_frame` is an
//!   `ItemFrame` itself, one of `minecraft:glow_item_frame` a `GlowItemFrame`
//!   ([`StdHost::attacked_frame_class`]). Only its tracked incarnation is, so an id the game gave
//!   to another entity since is never taken for it. A call through `GlowItemFrame` on a plain
//!   frame refuses.
//! - **The facts** are [`FacadeFrame`], read from the game as the attack starts
//!   (`mod/src/server_facts.rs`). A fact it did not settle refuses (counted).
//! - **The stack** is one object for the whole firing, as every listener gets the one object the
//!   entity data holds. An empty frame's is `ItemStack.EMPTY`. A held one answers what
//!   [`crate::runtime::facade_world::stack_member`] does; its components are not carried and refuse.
//! - **`setInvisible`** is accepted while the frame's flag is settled and the embedder can deliver
//!   it ([`FacadeFrame::writable`]). `isInvisible()` answers the new value at once, to this
//!   listener and the later ones. The game gets it when the listener returns, before its answer
//!   can cancel the attack ([`EventFiring::frame_write`], `mod/src/frame_write.rs`). The server
//!   thread waits for the listener, so nothing in the game can look in between.
//! - **A `setInvisible` that is refused**, or that the game does not take, voids the listener's
//!   answer: the attack is not cancelled for an effect that did not happen.
//! - **A write the game never saw** (`setItem`, a refused `setInvisible`) ends the reads until the next
//!   listener ([`StdHost::note_unanswered_world_call`]).
//! - **Mixins.** Decaf weaves none into a game class, so the methods an answer rests on are asked
//!   about ([`StdHost::game_method_untouched`]), on the frame's own class and every one above it.
//!   Two pack Mixins inject into `Entity.isInvulnerable` and return at once for a frame:
//!   Traveler's Backpack's acts on an `ItemEntity` only, LibJF's on a `LivingEntity` only. Each
//!   is known by its SHA-256.
//!   Debugify's MC-123450 gates only the sound in `setItem(stack, updateNeighbours)`.
//!   The stack has already been stored when that handler runs.

use crate::runtime::events::{EventFacade, EventFiring, FacadeFrame, FrameWrite, GameEvent};
use crate::runtime::facade_world::{STACK, event_stack_identity, filled, stack_member};
use crate::runtime::game_object::{entity_value, handle_key};
use crate::runtime::{HostRef, MethodRef, NativeError, StdHost, Value};

const KIND: &str = "minecraft:item_frame";
const GLOW_KIND: &str = "minecraft:glow_item_frame";
const FRAME: &str = "net/minecraft/world/entity/decoration/ItemFrame";
const GLOW_FRAME: &str = "net/minecraft/world/entity/decoration/GlowItemFrame";
const ENTITY: &str = "net/minecraft/world/entity/Entity";
const ITEM_STACK: &str = "net/minecraft/world/item/ItemStack";
/// `ItemFrame` and its superclasses.
const RECEIVERS: [&str; 4] = [
    FRAME,
    "net/minecraft/world/entity/decoration/HangingEntity",
    "net/minecraft/world/entity/decoration/BlockAttachedEntity",
    ENTITY,
];
/// `GlowItemFrame` and its superclasses.
const GLOW_RECEIVERS: [&str; 5] = [GLOW_FRAME, FRAME, RECEIVERS[1], RECEIVERS[2], ENTITY];

type Method = (&'static str, &'static str);
const GET_ITEM: Method = ("getItem", "()Lnet/minecraft/world/item/ItemStack;");
const NO_GRAVITY: Method = ("isNoGravity", "()Z");
const INVISIBLE: Method = ("isInvisible", "()Z");
const INVULNERABLE: Method = ("isInvulnerable", "()Z");
const SET_INVISIBLE: Method = ("setInvisible", "(Z)V");

/// The `setItem` that stores the stack; the other one calls it.
const STORE_ITEM: Method = ("setItem", "(Lnet/minecraft/world/item/ItemStack;Z)V");

/// What reads and writes the fact behind each getter.
const ITEM_BEHIND: &[Method] = &[
    GET_ITEM,
    ("setItem", "(Lnet/minecraft/world/item/ItemStack;)V"),
    STORE_ITEM,
];
const NO_GRAVITY_BEHIND: &[Method] = &[NO_GRAVITY, ("setNoGravity", "(Z)V")];
const INVISIBLE_BEHIND: &[Method] = &[
    INVISIBLE,
    ("getSharedFlag", "(I)Z"),
    ("setSharedFlag", "(IZ)V"),
    SET_INVISIBLE,
];
/// What `setSharedFlag` runs on the entity besides [`INVISIBLE_BEHIND`].
const DATA_UPDATED: Method = (
    "onSyncedDataUpdated",
    "(Lnet/minecraft/network/syncher/EntityDataAccessor;)V",
);
/// And in its data, besides `get`, which every read asks about.
const DATA_WRITE: &[(&str, Method)] = &[
    (
        "net/minecraft/network/syncher/SynchedEntityData",
        (
            "set",
            "(Lnet/minecraft/network/syncher/EntityDataAccessor;Ljava/lang/Object;)V",
        ),
    ),
    (
        "net/minecraft/network/syncher/SynchedEntityData",
        (
            "set",
            "(Lnet/minecraft/network/syncher/EntityDataAccessor;Ljava/lang/Object;Z)V",
        ),
    ),
    (
        "net/minecraft/network/syncher/SynchedEntityData",
        (
            "getItem",
            "(Lnet/minecraft/network/syncher/EntityDataAccessor;)Lnet/minecraft/network/syncher/SynchedEntityData$DataItem;",
        ),
    ),
    (
        "net/minecraft/network/syncher/SynchedEntityData$DataItem",
        ("getValue", "()Ljava/lang/Object;"),
    ),
    (
        "net/minecraft/network/syncher/SynchedEntityData$DataItem",
        ("setValue", "(Ljava/lang/Object;)V"),
    ),
    (
        "net/minecraft/network/syncher/SynchedEntityData$DataItem",
        ("setDirty", "(Z)V"),
    ),
];
const INVULNERABLE_BEHIND: &[Method] = &[
    INVULNERABLE,
    ("isPermanentlyInvulnerable", "()Z"),
    ("isTemporarilyInvulnerable", "()Z"),
    ("setPermanentlyInvulnerable", "(Z)V"),
];

/// The two Mixins on `Entity.isInvulnerable` that change nothing for a frame (module docs).
const NOT_FOR_FRAMES: [(&str, [u8; 32]); 2] = [
    (
        "com/tiviacz/travelersbackpack/mixin/entity/item/EntityMixin",
        [
            0xeb, 0xfa, 0x92, 0x95, 0xbe, 0x3f, 0xa5, 0xc5, 0xb8, 0x71, 0x00, 0x45, 0x8b, 0xe8,
            0xa5, 0x58, 0x2c, 0x07, 0x9d, 0x79, 0x7d, 0x47, 0xff, 0x4c, 0xd0, 0xa4, 0x21, 0x3b,
            0x57, 0x1b, 0xe1, 0xed,
        ],
    ),
    (
        "dev/jfronny/libjf/data/mixin/EntityMixin",
        [
            0x7c, 0x03, 0x9b, 0xe8, 0xea, 0x3e, 0x38, 0x13, 0x6d, 0xc2, 0xbf, 0x66, 0x86, 0xee,
            0x7a, 0x07, 0x78, 0xc3, 0x1e, 0x3b, 0xe8, 0xa5, 0xe4, 0x51, 0x5a, 0xd0, 0xb5, 0x1b,
            0xdd, 0x30, 0xf0, 0x48,
        ],
    ),
];

/// The exact class of an entity of the type `kind`, then its superclasses. `None` for a type that
/// is no item frame.
fn classes(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        KIND => Some(&RECEIVERS),
        GLOW_KIND => Some(&GLOW_RECEIVERS),
        _ => None,
    }
}

/// Whether entities of the type `kind` are item frames.
pub(crate) fn is_frame(kind: &str) -> bool {
    classes(kind).is_some()
}

/// The Mixin on `ItemFrame.setItem(ItemStack, boolean)` that only decides whether it makes a sound
/// (module docs).
const SOUND_ONLY: [(&str, [u8; 32]); 1] = [(
    "dev/isxander/debugify/mixins/basic/mc123450/ItemFrameMixin",
    [
        0xa6, 0xc2, 0x77, 0x21, 0x00, 0xed, 0x26, 0xc0, 0x76, 0x97, 0x9e, 0x66, 0x77, 0xb7, 0x8b,
        0x69, 0x6a, 0xf1, 0xdd, 0x65, 0xc6, 0x41, 0xa7, 0x12, 0x52, 0x91, 0xf2, 0xe5, 0xa3, 0xba,
        0xe8, 0x06,
    ],
)];

/// The key of the frame the firing names, when its incarnation is tracked.
fn frame_key(firing: &EventFiring) -> Option<String> {
    let entity = firing.context.entity.as_ref()?;
    tracked_key(&firing.facade, entity.id, &entity.kind)
}

fn tracked_key(facade: &EventFacade, id: i32, kind: &str) -> Option<String> {
    if !is_frame(kind) || !facade.entity_incarnations.contains_key(&id) {
        return None;
    }
    // A listed player of that id would be the player's object, never a frame.
    let value = entity_value(facade, id);
    let key = handle_key(&value)?;
    key.starts_with("game/entity/").then(|| key.to_owned())
}

/// The one object `getItem()` answers in the firing about to start, `None` when the frame is not
/// tracked or the game did not settle its item. `attack` tells one attack's stack from another's.
pub(crate) fn attacked_stack(
    facade: &EventFacade,
    entity: Option<&crate::runtime::events::FacadeEntity>,
    frame: Option<&FacadeFrame>,
    attack: impl FnOnce() -> u64,
) -> Option<Value> {
    let entity = entity?;
    let key = tracked_key(facade, entity.id, &entity.kind)?;
    let item = frame?.item.as_ref()?;
    let Some(stack) = filled(item.as_ref()) else {
        return Some(crate::runtime::menu_models::empty_stack());
    };
    let life = key.strip_prefix("game/entity/")?;
    Some(Value::Host(HostRef::event_stack(
        format!("{STACK}frame/{life}/{}", attack()),
        &stack.item,
    )))
}

/// The getter `r` names and the methods its answer rests on, through any class of either frame.
fn read(r: &MethodRef) -> Option<(Method, &'static [Method])> {
    let owner = r.owner.as_str();
    let (method, behind) = match (r.name.as_str(), r.descriptor.as_str()) {
        GET_ITEM if matches!(owner, FRAME | GLOW_FRAME) => (GET_ITEM, ITEM_BEHIND),
        NO_GRAVITY => (NO_GRAVITY, NO_GRAVITY_BEHIND),
        INVISIBLE => (INVISIBLE, INVISIBLE_BEHIND),
        INVULNERABLE => (INVULNERABLE, INVULNERABLE_BEHIND),
        _ => return None,
    };
    GLOW_RECEIVERS.contains(&owner).then_some((method, behind))
}

/// Whether `r` is one of the four getters.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    read(r).is_some()
}

/// Whether `r` is `setInvisible`, through any class of either frame.
pub(crate) fn is_write(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == SET_INVISIBLE
        && GLOW_RECEIVERS.contains(&r.owner.as_str())
}

impl StdHost {
    /// The exact class of `handle` where the running firing proves it: `ItemFrame` or
    /// `GlowItemFrame` for the item frame it is about, `ItemStack` for what that frame holds. An
    /// embedder that makes real Java objects asks this before it makes one.
    pub fn attacked_frame_class(&self, handle: &HostRef) -> Option<&'static str> {
        let firing = self.game_event.as_deref()?;
        let key = handle.key();
        if matches!(firing.frame_stack.as_ref(), Some(Value::Host(h)) if h.same_object(handle) == Some(true))
        {
            return Some(ITEM_STACK);
        }
        let class = *classes(&firing.context.entity.as_ref()?.kind)?.first()?;
        (frame_key(firing).as_deref() == Some(key)).then_some(class)
    }

    /// Whether `receiver` is the item frame of the running attack.
    pub(crate) fn is_attacked_frame(&self, receiver: &Value) -> bool {
        self.attacked_frame_classes(receiver).is_some()
    }

    /// The exact class of `receiver`, then its superclasses, when it is the item frame of the
    /// running attack.
    fn attacked_frame_classes(&self, receiver: &Value) -> Option<&'static [&'static str]> {
        let firing = self.game_event.as_deref()?;
        let key = handle_key(receiver)?;
        if firing.event != GameEvent::AttackEntity || frame_key(firing).as_deref() != Some(key) {
            return None;
        }
        classes(&firing.context.entity.as_ref()?.kind)
    }

    /// The answer to a getter [`is_read`] accepts on the attacked frame `receiver`, or `None`
    /// when it must refuse (module docs).
    pub(crate) fn attacked_frame_read(
        &self,
        receiver: &Value,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        let (method, behind) = read(r)?;
        let owners = self.attacked_frame_classes(receiver)?;
        if !args.is_empty()
            || !owners.contains(&r.owner.as_str())
            || self.unavailable_server_read(receiver, r)
            || !self.players_settled()
        {
            return None;
        }
        let firing = self.game_event.as_deref()?;
        let frame = firing.context.frame.as_ref()?;
        let flag = |fact: Option<bool>| fact.map(|on| Value::Int(i32::from(on)));
        let answer = match method {
            GET_ITEM => firing.frame_stack.clone(),
            NO_GRAVITY => flag(frame.no_gravity),
            INVISIBLE => flag(frame.invisible),
            _ => flag(frame.invulnerable),
        }?;
        self.frame_read_kept(owners, method, behind)
            .then_some(answer)
    }

    /// `setInvisible` on the attacked frame `receiver`: recorded for the embedder and read back
    /// from here on, or `None` when it must refuse (module docs). The caller's
    /// [`Self::note_unanswered_world_call`] records the refusal.
    pub(crate) fn attacked_frame_write(
        &mut self,
        receiver: &Value,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        let on = match args {
            [Value::Int(0)] => false,
            [Value::Int(1)] => true,
            _ => return None,
        };
        let owners = self.attacked_frame_classes(receiver)?;
        if !is_write(r)
            || !owners.contains(&r.owner.as_str())
            || self.unavailable_server_read(receiver, r)
            || !self.players_settled()
        {
            return None;
        }
        let firing = self.game_event.as_deref()?;
        let frame = firing.context.frame.as_ref()?;
        if !frame.writable
            || frame.invisible.is_none()
            || firing.frame_write == FrameWrite::Refused
            || !self.frame_write_kept(owners)
        {
            return None;
        }
        let firing = self.game_event.as_deref_mut()?;
        firing.context.frame.as_mut()?.invisible = Some(on);
        firing.frame_write = FrameWrite::Invisible(on);
        Some(Value::Void)
    }

    /// Whether no Mixin of the launch may change what `setInvisible` does to a frame of the class
    /// and superclasses `owners`, or what `isInvisible` answers after it.
    fn frame_write_kept(&self, owners: &[&str]) -> bool {
        let none = |_: &str| false;
        let (updated, descriptor) = DATA_UPDATED;
        self.frame_read_kept(owners, INVISIBLE, INVISIBLE_BEHIND)
            && owners
                .iter()
                .all(|owner| self.game_method_untouched(owner, updated, descriptor, &none))
            && DATA_WRITE.iter().all(|&(owner, (name, descriptor))| {
                self.game_method_untouched(owner, name, descriptor, &none)
            })
    }

    /// Whether no Mixin of the launch may change what the getter answers for a frame of the class
    /// and superclasses `owners`.
    fn frame_read_kept(&self, owners: &[&str], method: Method, behind: &[Method]) -> bool {
        let none = |_: &str| false;
        let pinned = |files: &[(&str, [u8; 32])], mixin: &str| {
            files
                .iter()
                .any(|(name, digest)| *name == mixin && self.launch_mixin_is(name, digest))
        };
        let not_for_frames = |mixin: &str| pinned(&NOT_FOR_FRAMES, mixin);
        let sound_only = |mixin: &str| pinned(&SOUND_ONLY, mixin);
        let on_frame = owners.iter().all(|owner| {
            behind.iter().all(|&(name, descriptor)| {
                let known: &dyn Fn(&str) -> bool =
                    if *owner == ENTITY && (name, descriptor) == INVULNERABLE {
                        &not_for_frames
                    } else if *owner == FRAME && (name, descriptor) == STORE_ITEM {
                        &sound_only
                    } else {
                        &none
                    };
                self.game_method_untouched(owner, name, descriptor, known)
            })
        });
        // The other three rest on the entity's data; its invulnerability is two plain fields.
        on_frame
            && (method == INVULNERABLE
                || (owners.iter().all(|owner| {
                    self.game_method_untouched(
                        owner,
                        "getEntityData",
                        "()Lnet/minecraft/network/syncher/SynchedEntityData;",
                        &none,
                    )
                }) && self.game_method_untouched(
                    "net/minecraft/network/syncher/SynchedEntityData",
                    "get",
                    "(Lnet/minecraft/network/syncher/EntityDataAccessor;)Ljava/lang/Object;",
                    &none,
                )))
    }

    /// A call on a stack [`attacked_stack`] made, or `None` when `text` names no such stack
    /// (`ItemStack.EMPTY` has its own model).
    pub(crate) fn frame_stack_call(
        &self,
        text: &str,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        text.strip_prefix(STACK)?.strip_prefix("frame/")?;
        if let Some(result) = event_stack_identity(text, r, args) {
            return Some(result);
        }
        let held = self.game_event.as_deref().and_then(|firing| {
            let current = firing.frame_stack.as_ref().and_then(handle_key) == Some(text)
                && self.players_settled()
                && !firing.hand_call_unanswered;
            let item = firing.context.frame.as_ref()?.item.as_ref()?.as_ref();
            item.filter(|_| current)
        });
        Some(match held {
            Some(stack) if args.is_empty() && self.stack_read_kept(r) => {
                stack_member(Some(stack), r)
            }
            _ => Err(NativeError::UnknownHostCall(r.clone())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, FacadeEntity, FacadeStack, GameListener};
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, Host, HostKind, Selection};
    use std::collections::BTreeMap;

    const IS_EMPTY: Method = ("isEmpty", "()Z");
    const COUNT: Method = ("getCount", "()I");
    const FLAGS: [Method; 3] = [NO_GRAVITY, INVISIBLE, INVULNERABLE];
    /// Each frame's type, its class and what a mod may name its methods through.
    const FRAMES: [(&str, &str, &[&str]); 2] = [
        (KIND, FRAME, &RECEIVERS),
        (GLOW_KIND, GLOW_FRAME, &GLOW_RECEIVERS),
    ];

    fn method(owner: &str, (name, descriptor): Method) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn entity(key: &str) -> Value {
        Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/entity/{key}"),
        ))
    }

    fn held(item: &str) -> Option<Option<FacadeStack>> {
        Some(Some(FacadeStack {
            item: item.into(),
            count: 1,
        }))
    }

    fn frame(item: Option<Option<FacadeStack>>, flags: [Option<bool>; 3]) -> FacadeFrame {
        FacadeFrame {
            item,
            no_gravity: flags[0],
            invisible: flags[1],
            invulnerable: flags[2],
            writable: true,
        }
    }

    fn settled() -> FacadeFrame {
        frame(
            held("minecraft:map"),
            [Some(false), Some(true), Some(false)],
        )
    }

    /// `event` about entity 9 of `kind`, whose incarnation is 4.
    fn firing(event: GameEvent, kind: &str, frame: Option<FacadeFrame>) -> EventFiring {
        let facade = EventFacade {
            entity_incarnations: [(9, 4)].into(),
            ..EventFacade::default()
        };
        let context = EventContext {
            entity: Some(FacadeEntity {
                id: 9,
                kind: kind.into(),
                level: None,
            }),
            frame,
            ..EventContext::default()
        };
        EventFiring::new(event, facade.into(), context)
    }

    fn host(frame: FacadeFrame) -> StdHost {
        host_of(KIND, frame)
    }

    fn host_of(kind: &str, frame: FacadeFrame) -> StdHost {
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(firing(GameEvent::AttackEntity, kind, Some(frame))));
        host
    }

    /// `receiver.<call>()` as a mod calls it, `None` when refused.
    fn ask(host: &mut StdHost, receiver: &Value, owner: &str, call: Method) -> Option<Value> {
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

    fn class(host: &StdHost, value: &Value) -> Option<&'static str> {
        let Value::Host(handle) = value else {
            panic!("{value:?}");
        };
        host.attacked_frame_class(handle)
    }

    #[test]
    fn an_attacked_frame_answers_its_own_facts() {
        for on in 0..3 {
            let flags = [0, 1, 2].map(|index| Some(index == on));
            let mut host = host(frame(held("minecraft:map"), flags));
            for owner in RECEIVERS {
                for (index, call) in FLAGS.into_iter().enumerate() {
                    let expected = Value::Int(i32::from(index == on));
                    assert_eq!(ask(&mut host, &entity("9/4"), owner, call), Some(expected));
                }
            }
            assert_eq!(host.unknown_host_call_count(), 0);
        }
        assert!(is_read(&method(FRAME, GET_ITEM)));
        assert!(is_read(&method(GLOW_FRAME, GET_ITEM)));
        assert!(!is_read(&method(ENTITY, GET_ITEM)));
        assert!(!is_read(&method("demo/Frame", INVISIBLE)));
        assert!(!is_read(&method(FRAME, ("setInvisible", "(Z)V"))));
    }

    /// Kiwi's reads and its write, on a glow frame, through every class it has.
    #[test]
    fn a_glow_frame_is_its_own_class_and_answers_as_a_frame() {
        let target = entity("9/4");
        for on in 0..3 {
            let flags = [0, 1, 2].map(|index| Some(index == on));
            let mut host = host_of(GLOW_KIND, frame(held("minecraft:map"), flags));
            assert_eq!(class(&host, &target), Some(GLOW_FRAME));
            for owner in GLOW_RECEIVERS {
                for (index, call) in FLAGS.into_iter().enumerate() {
                    let expected = Value::Int(i32::from(index == on));
                    assert_eq!(ask(&mut host, &target, owner, call), Some(expected));
                }
            }
            assert_eq!(host.unknown_host_call_count(), 0);
        }
        for (item, is_empty) in [(held("minecraft:map"), 0), (Some(None), 1)] {
            let mut host = host_of(GLOW_KIND, frame(item, [Some(false); 3]));
            let stack = ask(&mut host, &target, FRAME, GET_ITEM).unwrap();
            assert_eq!(class(&host, &stack), Some(ITEM_STACK));
            let again = ask(&mut host, &target, GLOW_FRAME, GET_ITEM);
            assert_eq!(again, Some(stack.clone()));
            let empty = ask(&mut host, &stack, ITEM_STACK, IS_EMPTY);
            assert_eq!(empty, Some(Value::Int(is_empty)));
        }
        for owner in GLOW_RECEIVERS {
            let mut host = host_of(GLOW_KIND, settled());
            for on in [0, 1] {
                assert!(set(&mut host, &target, owner, Value::Int(on)), "{owner}");
                assert_eq!(pending(&host), FrameWrite::Invisible(on == 1));
                let answer = ask(&mut host, &target, GLOW_FRAME, INVISIBLE);
                assert_eq!(answer, Some(Value::Int(on)), "{owner}");
            }
        }
    }

    /// What a glow frame has not settled, or may not write, refuses as on a plain one.
    #[test]
    fn a_glow_frame_refuses_what_a_frame_refuses() {
        let target = entity("9/4");
        let mut unsettled = host_of(GLOW_KIND, FacadeFrame::default());
        assert_eq!(class(&unsettled, &target), Some(GLOW_FRAME));
        for call in FLAGS.into_iter().chain([GET_ITEM]) {
            assert_eq!(ask(&mut unsettled, &target, FRAME, call), None);
        }
        assert!(!set(&mut unsettled, &target, FRAME, Value::Int(1)));
        assert_eq!(pending(&unsettled), FrameWrite::Refused);
        let unwritable = FacadeFrame {
            writable: false,
            ..settled()
        };
        let mut unwritable = host_of(GLOW_KIND, unwritable);
        assert!(!set(&mut unwritable, &target, FRAME, Value::Int(0)));
        assert_eq!(pending(&unwritable), FrameWrite::Refused);
        // Another incarnation, no incarnation, another entity.
        for key in ["9/3", "9/5", "9", "8/4"] {
            let mut host = host_of(GLOW_KIND, settled());
            assert_eq!(class(&host, &entity(key)), None, "{key}");
            assert_eq!(ask(&mut host, &entity(key), FRAME, INVISIBLE), None);
            assert!(!set(&mut host, &entity(key), FRAME, Value::Int(0)));
            assert_eq!(pending(&host), FrameWrite::None, "{key}");
        }
    }

    /// A plain frame is no `GlowItemFrame`: Java cannot make that call on it.
    #[test]
    fn a_plain_frame_answers_nothing_through_the_glow_class() {
        let mut host = host(settled());
        let target = entity("9/4");
        for call in FLAGS.into_iter().chain([GET_ITEM]) {
            assert_eq!(ask(&mut host, &target, GLOW_FRAME, call), None);
        }
        assert!(!set(&mut host, &target, GLOW_FRAME, Value::Int(0)));
        assert_eq!(pending(&host), FrameWrite::Refused);
    }

    #[test]
    fn a_frames_stack_is_one_object_for_the_firing() {
        let mut host = host(settled());
        let stack = ask(&mut host, &entity("9/4"), FRAME, GET_ITEM).unwrap();
        assert_eq!(class(&host, &stack), Some(ITEM_STACK));
        assert_eq!(
            ask(&mut host, &entity("9/4"), FRAME, GET_ITEM),
            Some(stack.clone())
        );
        let empty = ask(&mut host, &stack, ITEM_STACK, IS_EMPTY);
        assert_eq!(empty, Some(Value::Int(0)));
        let count = ask(&mut host, &stack, ITEM_STACK, COUNT);
        assert_eq!(count, Some(Value::Int(1)));
        // Its components are not known.
        let damaged = ("isDamaged", "()Z");
        assert_eq!(ask(&mut host, &stack, ITEM_STACK, damaged), None);
        // The next attack has a stack of its own, and a kept one never answers from it.
        let next = firing(GameEvent::AttackEntity, KIND, Some(settled()));
        host.set_game_event_firing(Some(next));
        assert_eq!(class(&host, &stack), None);
        assert_eq!(ask(&mut host, &stack, ITEM_STACK, IS_EMPTY), None);
        let other = ask(&mut host, &entity("9/4"), FRAME, GET_ITEM).unwrap();
        assert_ne!(handle_key(&other), handle_key(&stack));
    }

    #[test]
    fn an_empty_frame_holds_the_empty_stack() {
        let mut host = host(frame(Some(None), [Some(false); 3]));
        let stack = ask(&mut host, &entity("9/4"), FRAME, GET_ITEM).unwrap();
        assert_eq!(stack, crate::runtime::menu_models::empty_stack());
        assert_eq!(class(&host, &stack), Some(ITEM_STACK));
        let empty = ask(&mut host, &stack, ITEM_STACK, IS_EMPTY);
        assert_eq!(empty, Some(Value::Int(1)));
        // Only while the frame is what hands it out.
        host.set_game_event_firing(None);
        assert_eq!(class(&host, &stack), None);
    }

    #[test]
    fn a_fact_the_game_did_not_give_refuses() {
        let mut unsettled = host(FacadeFrame::default());
        for call in FLAGS.into_iter().chain([GET_ITEM]) {
            assert_eq!(ask(&mut unsettled, &entity("9/4"), FRAME, call), None);
        }
        // Its class does not rest on them.
        assert_eq!(class(&unsettled, &entity("9/4")), Some(FRAME));
        let mut unread = StdHost::new();
        unread.set_game_event_firing(Some(firing(GameEvent::AttackEntity, KIND, None)));
        assert_eq!(ask(&mut unread, &entity("9/4"), FRAME, INVISIBLE), None);
    }

    #[test]
    fn only_the_attacked_frame_itself_is_one() {
        let mut first = host(settled());
        // Another incarnation, no incarnation, another entity.
        for key in ["9/3", "9/5", "9", "8/4"] {
            assert_eq!(class(&first, &entity(key)), None, "{key}");
            assert!(!first.is_attacked_frame(&entity(key)), "{key}");
            assert_eq!(ask(&mut first, &entity(key), FRAME, INVISIBLE), None);
        }
        for kind in [
            "minecraft:painting",
            "demo:item_frame",
            "demo:glow_item_frame",
        ] {
            let mut host = StdHost::new();
            let other = firing(GameEvent::AttackEntity, kind, Some(settled()));
            assert_eq!(other.frame_stack, None, "{kind}");
            host.set_game_event_firing(Some(other));
            assert_eq!(class(&host, &entity("9/4")), None, "{kind}");
            assert_eq!(ask(&mut host, &entity("9/4"), FRAME, INVISIBLE), None);
        }
        // An entity the façade tracks no incarnation of.
        let context = firing(GameEvent::AttackEntity, KIND, Some(settled())).context;
        let untracked = EventFiring::new(
            GameEvent::AttackEntity,
            EventFacade::default().into(),
            context,
        );
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(untracked));
        assert_eq!(class(&host, &entity("9")), None);
        assert_eq!(ask(&mut host, &entity("9"), FRAME, INVISIBLE), None);
        // A right click names the frame too, but reads none of its facts.
        for (kind, exact, _) in FRAMES {
            host.set_game_event_firing(Some(firing(GameEvent::UseEntity, kind, Some(settled()))));
            assert_eq!(class(&host, &entity("9/4")), Some(exact));
            assert_eq!(ask(&mut host, &entity("9/4"), FRAME, INVISIBLE), None);
        }
        // Outside a firing nothing is known.
        host.set_game_event_firing(None);
        assert_eq!(class(&host, &entity("9/4")), None);
    }

    /// `receiver.setInvisible(on)` as a mod calls it: whether it was answered.
    fn set(host: &mut StdHost, receiver: &Value, owner: &str, on: Value) -> bool {
        let counted = host.unknown_host_call_count();
        let answer = host.invoke_instance(&method(owner, SET_INVISIBLE), receiver, &[on]);
        answer.is_ok() && host.unknown_host_call_count() == counted
    }

    fn pending(host: &StdHost) -> FrameWrite {
        host.game_event.as_deref().unwrap().frame_write
    }

    /// Kiwi's `setInvisible(!isInvisible())`, through every class of a frame.
    #[test]
    fn a_visibility_write_is_read_back_at_once() {
        for owner in RECEIVERS {
            let mut host = host(settled());
            let target = entity("9/4");
            for on in [0, 1, 1, 0] {
                assert!(set(&mut host, &target, owner, Value::Int(on)), "{owner}");
                assert_eq!(pending(&host), FrameWrite::Invisible(on == 1));
                for reader in RECEIVERS {
                    let answer = ask(&mut host, &target, reader, INVISIBLE);
                    assert_eq!(answer, Some(Value::Int(on)), "{owner} {reader}");
                }
            }
            // It says nothing about the other facts, which still answer.
            let gravity = ask(&mut host, &target, FRAME, NO_GRAVITY);
            assert_eq!(gravity, Some(Value::Int(0)));
            assert!(ask(&mut host, &target, FRAME, GET_ITEM).is_some());
        }
    }

    #[test]
    fn a_visibility_write_the_game_could_not_take_is_refused() {
        let unwritable = FacadeFrame {
            writable: false,
            ..settled()
        };
        let unread = FacadeFrame {
            invisible: None,
            ..settled()
        };
        for frame in [unwritable, unread, FacadeFrame::default()] {
            let mut host = host(frame);
            assert!(!set(&mut host, &entity("9/4"), FRAME, Value::Int(1)));
            assert_eq!(pending(&host), FrameWrite::Refused);
        }
        // Not a boolean.
        let mut odd = host(settled());
        assert!(!set(&mut odd, &entity("9/4"), FRAME, Value::Int(2)));
        assert_eq!(pending(&odd), FrameWrite::Refused);
        // Another incarnation, no incarnation, another entity: the frame itself is left alone.
        for key in ["9/3", "9/5", "9", "8/4"] {
            let mut other = host(settled());
            assert!(
                !set(&mut other, &entity(key), FRAME, Value::Int(0)),
                "{key}"
            );
            assert_eq!(pending(&other), FrameWrite::None, "{key}");
        }
        for (event, kind) in [
            (GameEvent::AttackEntity, "minecraft:painting"),
            (GameEvent::UseEntity, KIND),
            (GameEvent::UseEntity, GLOW_KIND),
        ] {
            let mut host = StdHost::new();
            host.set_game_event_firing(Some(firing(event, kind, Some(settled()))));
            assert!(!set(&mut host, &entity("9/4"), FRAME, Value::Int(0)));
            assert_eq!(pending(&host), FrameWrite::None, "{kind}");
        }
    }

    /// One refusal decides for the listener: an accepted write before it is not delivered, and
    /// none is accepted after it.
    #[test]
    fn a_refused_write_stays_refused() {
        let mut host = host(settled());
        let target = entity("9/4");
        assert!(set(&mut host, &target, FRAME, Value::Int(0)));
        assert!(!set(&mut host, &target, FRAME, Value::Int(2)));
        assert_eq!(pending(&host), FrameWrite::Refused);
        assert!(!set(&mut host, &target, FRAME, Value::Int(0)));
        assert_eq!(pending(&host), FrameWrite::Refused);
    }

    /// A call that could have changed the frame got no answer: the listener's world is no longer
    /// the live one, so a write computed from it is refused too.
    #[test]
    fn no_write_follows_an_unanswered_one() {
        let mut host = host(settled());
        let target = entity("9/4");
        let discard = method(FRAME, ("discard", "()V"));
        host.note_unanswered_world_call(&discard, Some(&target), &[]);
        assert_eq!(pending(&host), FrameWrite::None);
        assert!(!set(&mut host, &target, FRAME, Value::Int(0)));
        assert_eq!(pending(&host), FrameWrite::Refused);
    }

    #[test]
    fn the_next_listener_reads_what_this_one_wrote() {
        let handler = crate::runtime::game_object::server_value("game/server".into());
        let listener = GameListener::fabric_in_jvm(GameEvent::AttackEntity, handler).unwrap();
        let mut firing = firing(GameEvent::AttackEntity, KIND, Some(settled()));
        let mut host = StdHost::new();
        let target = entity("9/4");
        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        assert!(set(&mut host, &target, FRAME, Value::Int(0)));
        listener.leave(call, &mut firing, &mut host);
        assert_eq!(firing.frame_write, FrameWrite::Invisible(false));
        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        let answer = ask(&mut host, &target, FRAME, INVISIBLE);
        assert_eq!(answer, Some(Value::Int(0)));
        listener.leave(call, &mut firing, &mut host);
        assert_eq!(firing.frame_write, FrameWrite::Invisible(false));
    }

    /// The write rests on more than the read does: the data's setter and its callback.
    #[test]
    fn a_mixin_that_may_change_the_write_refuses_it() {
        for (kind, _, owners) in FRAMES {
            let written = |mixins: GameMixins| {
                let mut host = host_of(kind, settled());
                host.install_game_mixins(mixins);
                set(&mut host, &entity("9/4"), FRAME, Value::Int(0))
            };
            assert!(written(GameMixins::Absent));
            assert!(!written(GameMixins::Pending));
            // One on `GlowItemFrame` changes glow frames alone.
            for (target, expected) in GLOW_RECEIVERS
                .into_iter()
                .map(|owner| (owner, !owners.contains(&owner)))
                .chain([
                    ("net/minecraft/network/syncher/SynchedEntityData", false),
                    (
                        "net/minecraft/network/syncher/SynchedEntityData$DataItem",
                        false,
                    ),
                    ("net/minecraft/world/item/Item", true),
                ])
            {
                let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
                let selected = Selection::build(&rows, vec![], &|_| None);
                let answer = written(GameMixins::Selected(selected.into()));
                assert_eq!(answer, expected, "{kind} {target}");
            }
        }
    }

    /// The live game never got the write, so the listener that made it reads nothing after it.
    #[test]
    fn an_unanswered_write_ends_that_listeners_reads() {
        let handler = crate::runtime::game_object::server_value("game/server".into());
        let listener = GameListener::fabric_in_jvm(GameEvent::AttackEntity, handler).unwrap();
        let mut firing = firing(GameEvent::AttackEntity, KIND, Some(settled()));
        let mut host = StdHost::with_counted_history();
        let target = entity("9/4");
        for write in [
            ("setInvisible", "(Z)V"),
            ("setItem", "(Lnet/minecraft/world/item/ItemStack;)V"),
        ] {
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            assert!(
                call.arguments
                    .iter()
                    .any(|a| handle_key(a) == handle_key(&target))
            );
            let stack = host.attacked_frame_read(&target, &method(FRAME, GET_ITEM), &[]);
            let stack = stack.unwrap();
            host.note_unanswered_world_call(&method(FRAME, write), Some(&target), &[]);
            for read in FLAGS.into_iter().chain([GET_ITEM]) {
                let answer = host.attacked_frame_read(&target, &method(FRAME, read), &[]);
                assert_eq!(answer, None, "{write:?} {read:?}");
            }
            let text = handle_key(&stack).unwrap();
            let answer = host.frame_stack_call(text, &method(ITEM_STACK, IS_EMPTY), &[]);
            assert!(matches!(answer, Some(Err(_))), "{write:?}");
            listener.leave(call, &mut firing, &mut host);
        }
    }

    /// A Mixin that cannot be read refuses what rests on its class.
    #[test]
    fn a_mixin_that_may_change_the_read_refuses_it() {
        for (kind, _, owners) in FRAMES {
            let answers = |mixins: GameMixins| {
                let mut host = host_of(kind, settled());
                host.install_game_mixins(mixins);
                [GET_ITEM, NO_GRAVITY, INVISIBLE, INVULNERABLE]
                    .map(|call| ask(&mut host, &entity("9/4"), FRAME, call).is_some())
            };
            assert_eq!(answers(GameMixins::Absent), [true; 4]);
            assert_eq!(answers(GameMixins::Pending), [false; 4]);
            let data = "net/minecraft/network/syncher/SynchedEntityData";
            // One on `GlowItemFrame` changes glow frames alone.
            let rows = GLOW_RECEIVERS
                .into_iter()
                .map(|owner| (owner, [!owners.contains(&owner); 4]))
                .chain([
                    (data, [false, false, false, true]),
                    ("net/minecraft/world/item/Item", [true; 4]),
                ]);
            for (target, expected) in rows {
                let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
                let selected = Selection::build(&rows, vec![], &|_| None);
                let answer = answers(GameMixins::Selected(selected.into()));
                assert_eq!(answer, expected, "{kind} {target}");
            }
        }
    }

    /// The launch's selection when `name`, compiled from `source`, is its one Mixin on `target`
    /// and `found` is its file's digest there. `None` without a javac.
    fn one_mixin(
        name: &str,
        target: &str,
        source: &str,
        found: Option<[u8; 32]>,
    ) -> Option<GameMixins> {
        let path = format!("{name}.java");
        let classes = javac(
            "frame-one-mixin",
            &[
                (
                    "com/llamalad7/mixinextras/injector/v2/WrapWithCondition.java",
                    "package com.llamalad7.mixinextras.injector.v2; \
                     import java.lang.annotation.*; \
                     @Retention(RetentionPolicy.RUNTIME) public @interface WrapWithCondition { \
                     String[] method(); org.spongepowered.asm.mixin.injection.At[] at(); }",
                ),
                (path.as_str(), source),
            ],
        )?;
        let classes: BTreeMap<String, ClassFile> = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let rows = [(name.to_owned(), [target.to_owned()].into())].into();
        let mut selection = Selection::build(&rows, vec![], &|name| classes.get(name));
        let mut launch = LaunchClasses::default();
        if let Some(found) = found {
            let edges = MixinInterfaces {
                is_interface: false,
                accessor: false,
                declared: vec![],
                soft: vec![],
            };
            launch.mixins.insert(name.to_owned(), (found, edges));
        }
        selection.launch_classes = Some(launch);
        Some(GameMixins::Selected(selection.into()))
    }

    /// Debugify's MC-123450 fix, re-declared, on `method` of a frame.
    fn sound_mixin(name: &str, method: &str) -> String {
        let (package, simple) = name.rsplit_once('/').unwrap();
        format!(
            "package {}; import org.spongepowered.asm.mixin.*; \
             import org.spongepowered.asm.mixin.injection.*; \
             import com.llamalad7.mixinextras.injector.v2.WrapWithCondition; \
             @Mixin(targets = \"net.minecraft.world.entity.decoration.ItemFrame\") \
             public class {simple} {{ @WrapWithCondition(method = \"{method}\", \
             at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/world/entity/decoration/\
             ItemFrame;playSound(Lnet/minecraft/sounds/SoundEvent;FF)V\")) \
             private boolean playSound(boolean updateNeighbours) {{ return updateNeighbours; }} }}",
            package.replace('/', ".")
        )
    }

    /// Debugify's Mixin passes by its file, in the one `setItem` it was read in.
    #[test]
    fn the_known_sound_mixin_leaves_the_frames_item() {
        let [(known, digest)] = SOUND_ONLY;
        let other = "demo/ItemFrameMixin";
        let store = format!("{}{}", STORE_ITEM.0, STORE_ITEM.1);
        let hand_on = "setItem(Lnet/minecraft/world/item/ItemStack;)V";
        for (name, method, found, expected) in [
            (known, store.as_str(), Some(digest), true),
            (known, store.as_str(), Some([0; 32]), false),
            (known, store.as_str(), None, false),
            // Another Mixin there, whatever its file.
            (other, store.as_str(), Some(digest), false),
            // The same name and file in any other method behind the getter.
            (known, "getItem", Some(digest), false),
            (known, hand_on, Some(digest), false),
            // A name alone selects both `setItem`s.
            (known, "setItem", Some(digest), false),
        ] {
            for kind in [KIND, GLOW_KIND] {
                let Some(mixins) = one_mixin(name, FRAME, &sound_mixin(name, method), found) else {
                    return;
                };
                let mut host = host_of(kind, settled());
                host.install_game_mixins(mixins);
                let stack = ask(&mut host, &entity("9/4"), FRAME, GET_ITEM);
                assert_eq!(stack.is_some(), expected, "{name} {method} {found:?}");
                if let Some(stack) = stack {
                    assert_eq!(
                        ask(&mut host, &stack, ITEM_STACK, IS_EMPTY),
                        Some(Value::Int(0))
                    );
                }
                // It is in no other getter.
                for call in FLAGS {
                    assert!(ask(&mut host, &entity("9/4"), FRAME, call).is_some());
                }
            }
        }
    }

    /// The known Mixin settles nothing the game did not, and an empty frame stays empty under it.
    #[test]
    fn the_known_sound_mixin_makes_no_item_up() {
        let [(known, digest)] = SOUND_ONLY;
        let store = format!("{}{}", STORE_ITEM.0, STORE_ITEM.1);
        for (item, expected) in [
            (None, None),
            (Some(None), Some(crate::runtime::menu_models::empty_stack())),
        ] {
            let source = sound_mixin(known, &store);
            let Some(mixins) = one_mixin(known, FRAME, &source, Some(digest)) else {
                return;
            };
            let mut host = host(frame(item, [Some(false); 3]));
            host.install_game_mixins(mixins);
            let stack = ask(&mut host, &entity("9/4"), FRAME, GET_ITEM);
            assert_eq!(stack, expected);
        }
    }

    /// Only the two pinned files pass: either name with other content refuses.
    #[test]
    fn the_two_known_invulnerability_mixins_pass_by_their_files() {
        for (name, digest) in NOT_FOR_FRAMES {
            let (package, simple) = name.rsplit_once('/').unwrap();
            let source = format!(
                "package {}; import org.spongepowered.asm.mixin.*; \
                 import org.spongepowered.asm.mixin.injection.*; \
                 import org.spongepowered.asm.mixin.injection.callback.*; \
                 @Mixin(targets = \"net.minecraft.world.entity.Entity\") public class {simple} {{ \
                 @Inject(method = \"isInvulnerable\", at = @At(\"HEAD\"), cancellable = true) \
                 public void hook(CallbackInfo ci) {{}} }}",
                package.replace('/', ".")
            );
            for (kind, found, expected) in [
                (KIND, Some(digest), true),
                (KIND, Some([0; 32]), false),
                (KIND, None, false),
                (GLOW_KIND, Some(digest), true),
                (GLOW_KIND, Some([0; 32]), false),
            ] {
                let Some(mixins) = one_mixin(name, ENTITY, &source, found) else {
                    return;
                };
                let mut host = host_of(kind, settled());
                host.install_game_mixins(mixins);
                let answer = ask(&mut host, &entity("9/4"), FRAME, INVULNERABLE);
                assert_eq!(answer.is_some(), expected, "{kind} {name} {found:?}");
                // It is in no other getter.
                assert!(ask(&mut host, &entity("9/4"), FRAME, INVISIBLE).is_some());
            }
        }
    }
}
